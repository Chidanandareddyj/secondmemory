use crate::contracts::run_retention;
use crate::crypto::{protect_text, unprotect_text};
use crate::domain::{
    CurrentContext, DurableCandidate, Episode, FeedbackEvent, ModelEntry, OpenRouterModel,
    SafeAction, WidgetState, is_nvidia_free_model,
};
use crate::episodes::{meaningful_frame_change, EpisodeBuilder};
use crate::models::quota::Quota;
use crate::models::{OpenAiCompat, ProviderChain};
use crate::recommend::{
    apply_gates, context_key, next_cooldown_ms, retrieval_gate, retrieval_only_suggestion,
};
use crate::reminders::{due_reminders, maybe_create_reminders};
use crate::sources::{
    capture_foreground_png, foreground_window, observation_from_native, ocr_png,
    perceptual_hash_png, spawn_inbox, uia_visible_text, Inbox,
};
use crate::storage::Store;
use crate::supermemory::{sm_budget_state, SuperMemory};
use chrono::Utc;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct App {
    pub store: Store,
    pub graph_search: Mutex<String>,
    pub graph_sync: Mutex<String>,
    pub profile_at: Mutex<Option<std::time::Instant>>,
    pub intelligence: crate::intelligence::Agent,
    pub builder: Mutex<EpisodeBuilder>,
    pub last_phash: Mutex<Option<u64>>,
    pub browser: Arc<Mutex<Inbox>>,
    pub changes: tokio::sync::watch::Sender<()>,
    pub widget: Mutex<WidgetState>,
    focus: Mutex<String>,
    last_cloud_check: Mutex<String>,
    pub last_episode: Mutex<Option<Episode>>,
    pub last_retrieved: Mutex<Vec<crate::domain::RetrievedMemory>>,
    pub profile: Mutex<Option<String>>,
    pub pending_candidates: Mutex<Vec<DurableCandidate>>,
    pub now_app: Mutex<String>,
    pub now_title: Mutex<String>,
    pub last_capture_at: Mutex<String>,
    pub capture_note: Mutex<String>,
    /// Last time retained history was scanned for local memories.
    last_index_at: Mutex<Option<std::time::Instant>>,
    /// Wakes the window manager when a card appears or disappears.
    pub ui_wake: tokio::sync::Notify,
    /// Context (app, title, URL) that already got a proactive heads-up from its
    /// first observation, so the stable-screen pass does not repeat the lookup.
    heads_up: Mutex<Option<String>>,
}

fn browser_process(app: &str) -> bool {
    matches!(app.to_ascii_lowercase().as_str(), "chrome.exe" | "msedge.exe" | "firefox.exe" |
        "brave.exe" | "vivaldi.exe" | "opera.exe" | "opera_gx.exe" | "chromium.exe" |
        "arc.exe" | "zen.exe" | "waterfox.exe" | "librewolf.exe" | "iexplore.exe" | "browser.exe")
}

impl App {
    pub fn open(data_dir: PathBuf) -> Self {
        let store = Store::open(&data_dir.join("state.db")).expect("db");
        let browser = Arc::new(Mutex::new(Inbox::default()));
        browser.lock().unwrap().reset(store.capturing());
        let inbox_error = if cfg!(test) { None } else { spawn_inbox(browser.clone()).err() };
        Self {
            store,
            graph_search: Mutex::new(String::new()),
            graph_sync: Mutex::new(String::new()),
            profile_at: Mutex::new(None),
            intelligence: Default::default(),
            builder: Mutex::new(EpisodeBuilder::new()),
            last_phash: Mutex::new(None),
            browser,
            changes: tokio::sync::watch::channel(()).0,
            widget: Mutex::new(WidgetState {
                capturing: false,
                last_error: inbox_error.map(|_| "Browser connection unavailable. Check port 17331.".to_string()).unwrap_or_default(),
                consented: false,
                provider: "none".into(),
                quota_note: String::new(),
                sm_usage_ratio: 0.0,
                suggestion: None,
                recall: None,
                reminders: vec![],
                pending_contracts: vec![],
                denylist: vec![],
                now_app: String::new(),
                now_title: String::new(),
                last_capture_at: String::new(),
                capture_note: "waiting for first window".into(),
                episodes_stored: 0,
                retrieved_count: 0,
            }),
            focus: Mutex::new(String::new()),
            last_cloud_check: Mutex::new(String::new()),
            last_episode: Mutex::new(None),
            last_retrieved: Mutex::new(vec![]),
            profile: Mutex::new(None),
            pending_candidates: Mutex::new(vec![]),
            now_app: Mutex::new(String::new()),
            now_title: Mutex::new(String::new()),
            last_capture_at: Mutex::new(String::new()),
            last_index_at: Mutex::new(None),
            ui_wake: tokio::sync::Notify::new(),
            capture_note: Mutex::new("waiting for first window".into()),
            heads_up: Mutex::new(None),
        }
    }

    pub fn reset_capture(&self) {
        self.changes.send_replace(());
        self.browser.lock().unwrap().reset(self.store.capturing());
        *self.builder.lock().unwrap() = EpisodeBuilder::new();
        *self.last_phash.lock().unwrap() = None;
        self.leave_context();
        self.last_cloud_check.lock().unwrap().clear();
        *self.profile.lock().unwrap()=None;
        *self.profile_at.lock().unwrap()=None;
        self.last_retrieved.lock().unwrap().clear();
        self.widget.lock().unwrap().suggestion = None;
        self.ui_wake.notify_one();
        self.widget.lock().unwrap().retrieved_count = 0;
        self.note("", "", if self.store.capturing() {"Waiting for activity"} else {"Paused"});
        self.refresh_widget();
    }

    fn report(&self, message: &str) {
        eprintln!("{message}");
        self.widget.lock().unwrap().last_error = message.to_owned();
    }

    fn leave_context(&self) {
        self.focus.lock().unwrap().clear();
        *self.last_episode.lock().unwrap() = None;
        let mut w = self.widget.lock().unwrap();
        w.recall = None;
        w.suggestion = None;
        drop(w);
        self.ui_wake.notify_one();
    }

    pub fn handle_recall(&self, id: &str, forget: bool) -> Result<(), String> {
        let _capture = self.builder.lock().unwrap();
        if forget {
            self.store.forget_topic(id)
        } else {
            let _ = self.store.note_local_feedback(id, "dismissed");
            self.store.snooze_topic(id, Utc::now(), chrono::Duration::days(1))
        }.map_err(|e| e.to_string())?;
        let mut w = self.widget.lock().unwrap();
        if w.recall.as_ref().is_some_and(|r| r.memory.id == id) {
            w.recall = None;
        }
        drop(w);
        self.ui_wake.notify_one();
        Ok(())
    }

    pub fn refresh_widget(&self) {
        let month = Utc::now().format("%Y-%m").to_string();
        let cfg = self.store.load_config();
        let (_, usd) = self.store.sm_usage(&month);
        let (ratio, _, _) = sm_budget_state(usd, cfg.sm_monthly_usd);
        let mut w = self.widget.lock().unwrap();
        w.consented = self.store.consented();
        w.capturing = self.store.capturing();
        w.sm_usage_ratio = ratio;
        w.denylist = self.store.denylist();
        w.reminders = self.store.reminders().into_iter().filter(|r| !r.undone).collect();
        w.pending_contracts = self.pending_candidates.lock().unwrap().clone();
        w.now_app = self.now_app.lock().unwrap().clone();
        w.now_title = self.now_title.lock().unwrap().clone();
        w.last_capture_at = self.last_capture_at.lock().unwrap().clone();
        w.capture_note = self.capture_note.lock().unwrap().clone();
        w.episodes_stored = self.store.episode_count();
    }

    fn note(&self, app: &str, title: &str, msg: &str) {
        *self.now_app.lock().unwrap() = app.into();
        *self.now_title.lock().unwrap() = title.into();
        *self.last_capture_at.lock().unwrap() = Utc::now().to_rfc3339();
        *self.capture_note.lock().unwrap() = msg.into();
    }

    pub fn is_self_window(app: &str, title: &str) -> bool {
        let a = app.to_lowercase();
        let t = title.to_lowercase();
        a.contains("secondmemory") || t == "second memory" || t.starts_with("second memory")
    }

    pub fn capture_tick(&self) -> Option<Episode> {
        if !self.store.capturing() {
            self.note("", "", "paused or not consented");
            return None;
        }
        let generation = self.changes.subscribe();
        // Indexing retained history is housekeeping, not something every capture needs.
        // New captures index themselves when saved; this only catches older rows.
        let due = {
            let mut last = self.last_index_at.lock().unwrap();
            let due = last.is_none_or(|t| t.elapsed() >= Duration::from_secs(30));
            if due {
                *last = Some(std::time::Instant::now());
            }
            due
        };
        if due && self.store.index_history(300).is_err() {
            self.report("Could not index local history.");
        }
        if due && self.store.graph_backfill(300).is_err() {
            self.report("Could not update the local memory graph.");
        }
        let denylist = self.store.denylist();
        let frame = self.browser.lock().unwrap().latest.take();
        let Some((app, title, hwnd)) = foreground_window() else {
            self.note("", "", "no foreground window");
            return None;
        };
        if Self::is_self_window(&app, &title) {
            return None;
        }
        if app.starts_with("pid-") || crate::filter::denylist_hit(&denylist, &app, None) {
            self.leave_context();
            *self.builder.lock().unwrap() = EpisodeBuilder::new();
            self.note("", "", "Skipped window");
            return None;
        }
        // Narrow live integration tests to a single fixture. No native window text or OCR.
        #[cfg(debug_assertions)]
        let frame = match std::env::var("SECOND_MEMORY_TEST_URL") {
            Ok(url) => {
                if !browser_process(&app) { return None; }
                frame.filter(|f| f.url.as_deref() == Some(url.as_str()))
            }
            Err(_) => frame,
        };
        if browser_process(&app) {
            // URL rules cannot be enforced by UI Automation or OCR.
            if let Some(f) = frame {
                let Some(obs) = crate::sources::observation_from_browser(f, &denylist) else {
                    self.leave_context();
                    *self.builder.lock().unwrap() = EpisodeBuilder::new();
                    self.note(&app, "", "Skipped browser page");
                    return None;
                };
                self.note(&app, &obs.window_title, &format!("browser - {} chars", obs.visible_text.chars().count()));
                return self.push_obs(obs, generation);
            }
            self.note(&app, "", "Waiting for an allowed page from the browser companion");
            let mut b = self.builder.lock().unwrap();
            if generation.has_changed().unwrap_or(true) || !self.store.capturing() { return None; }
            return b.flush_if_stable(Utc::now()).and_then(|ep| self.persist(ep, true));
        }
        let uia = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| uia_visible_text(hwnd)))
            .unwrap_or_default();
        let mut ocr = None;
        let mut png = None;
        let mut phash = None;
        if uia.chars().count() < crate::domain::THIN_TEXT_CHARS {
            if let Some(bytes) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                capture_foreground_png(hwnd)
            }))
            .ok()
            .flatten()
            {
                if let Some(h) = perceptual_hash_png(&bytes) {
                    let prev = *self.last_phash.lock().unwrap();
                    if meaningful_frame_change(prev, h, 8) {
                        ocr = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ocr_png(&bytes)))
                            .ok()
                            .flatten();
                        png = Some(bytes);
                        phash = Some(h);
                        *self.last_phash.lock().unwrap() = Some(h);
                    }
                }
            }
        }
        let Some(obs) = observation_from_native(app.clone(), title.clone(), uia, ocr, png, phash, &denylist)
        else {
            self.note(&app, &title, "empty observation");
            return None;
        };
        self.note(
            &obs.app,
            &obs.window_title,
            &format!("{} chars from window", obs.visible_text.chars().count()),
        );
        self.push_obs(obs, generation)
    }

    fn push_obs(&self, obs: crate::domain::Observation, generation: tokio::sync::watch::Receiver<()>) -> Option<Episode> {
        self.observe_at(obs, generation, Utc::now())
    }

    fn observe_at(&self, obs: crate::domain::Observation, generation: tokio::sync::watch::Receiver<()>, now:chrono::DateTime<Utc>) -> Option<Episode> {
        let mut b = self.builder.lock().unwrap();
        if generation.has_changed().unwrap_or(true) || !self.store.capturing() { return None; }
        let scope = crate::episodes::hash_text(&format!("{}|{}|{:?}", obs.app, obs.window_title, obs.url));
        if *self.focus.lock().unwrap() != scope {
            self.leave_context();
            *self.focus.lock().unwrap() = scope.clone();
            // Proactive heads-up: a newly opened app, window or page is checked
            // against memory straight away, from its first observation. It does
            // not wait for typing, and not for the 1.5 s stability window.
            self.heads_up_for(&obs, &scope, now);
        }
        if let Some(ep) = b.ingest(obs, now) {
            // The old screen is evidence, not the user's current task.
            return self.persist(ep, false);
        }
        b.flush_if_stable(now).and_then(|ep| self.persist(ep, true))
    }

    /// Look up memory for a context the user just opened.
    fn heads_up_for(&self, obs: &crate::domain::Observation, scope: &str, now: chrono::DateTime<Utc>) {
        *self.heads_up.lock().unwrap() = None;
        if obs.window_title.trim().is_empty() && obs.url.is_none() {
            return;
        }
        let ep = Episode {
            id: format!("context:{}", obs.id),
            started_at: now.to_rfc3339(),
            ended_at: now.to_rfc3339(),
            app: obs.app.clone(),
            window_title: obs.window_title.clone(),
            url: obs.url.clone(),
            domain: obs.domain.clone(),
            text: obs.visible_text.clone(),
            headings: obs.headings.clone(),
            observation_ids: vec![obs.id.clone()],
            content_hash: obs.content_hash.clone(),
            summary: None,
            ingested: false,
        };
        if let Some(recall) = self.lookup(&ep, now) {
            self.widget.lock().unwrap().recall = Some(recall);
            *self.heads_up.lock().unwrap() = Some(scope.to_owned());
            self.ui_wake.notify_one();
        }
    }

    /// Word matching first, then the local memory graph.
    fn lookup(&self, ep: &Episode, now: chrono::DateTime<Utc>) -> Option<crate::memory::Recall> {
        self.store.recommend_local(ep, now).unwrap_or_else(|_| {
            self.report("Could not read local memories.");
            None
        })
    }

    fn persist(&self, ep: Episode, current: bool) -> Option<Episode> {
        if !self.store.capturing() {return None;}
        let legacy = crate::episodes::hash_text(&format!("{}|{}|{}", ep.app, ep.domain.as_deref().unwrap_or_default(), ep.text));
        let duplicate = self.store.episode_exists_hash(&ep.content_hash) || self.store.episode_exists_hash(&legacy);
        let scope = crate::episodes::hash_text(&format!("{}|{}|{:?}", ep.app, ep.window_title, ep.url));
        let already = current
            && self.heads_up.lock().unwrap().as_deref() == Some(scope.as_str())
            && self.widget.lock().unwrap().recall.is_some();
        if current && already {
            // The heads-up card for this context is still showing; keep it.
        } else if current {
            let unchanged = self.last_episode.lock().unwrap().as_ref()
                .is_some_and(|last| last.content_hash == ep.content_hash);
            if unchanged { return None; }
            // Look up prior evidence before indexing this screen to prevent self-matches.
            let recall = self.lookup(&ep, Utc::now());
            let mut w = self.widget.lock().unwrap();
            w.suggestion = None;
            w.recall = recall;
            drop(w);
            self.ui_wake.notify_one();
        }
        if !duplicate && self.store.insert_episode(&ep).is_err() {
            self.report("Could not encrypt or save captured activity.");
            return None;
        }
        if current {
            *self.last_episode.lock().unwrap() = Some(ep.clone());
        }
        Some(ep)
    }

    pub(crate) fn keys(&self) -> (Option<String>, Option<String>, Option<String>) {
        let zen = self
            .store
            .get_kv("zen_key")
            .ok()
            .flatten()
            .and_then(|s| unprotect_text(&s).ok());
        let gemini = self
            .store
            .get_kv("gemini_key")
            .ok()
            .flatten()
            .and_then(|s| unprotect_text(&s).ok());
        let sm = self
            .store
            .get_kv("sm_key")
            .ok()
            .flatten()
            .and_then(|s| unprotect_text(&s).ok());
        (zen, gemini, sm)
    }

    pub(crate) fn openrouter_key(&self) -> Option<String> {
        self.store
            .get_kv("openrouter_key")
            .ok()
            .flatten()
            .and_then(|s| unprotect_text(&s).ok())
    }

    pub fn save_key(&self, which: &str, raw: &str) -> Result<(), String> {
        let enc = protect_text(raw)?;
        self.store.set_kv(&format!("{which}_key"), &enc).map_err(|e| e.to_string())
    }

    pub fn set_openrouter_model(
        &self,
        model_id: &str,
        supports_images: Option<bool>,
    ) -> Result<(), String> {
        let id = model_id.trim();
        if id.is_empty() {
            return Err("Choose an OpenRouter model first.".into());
        }
        let mut cfg = self.store.load_config();
        if let Some(existing) = cfg.openrouter_models.iter_mut().find(|m| m.id == id) {
            if let Some(v) = supports_images {
                existing.supports_images = v;
            }
        } else {
            cfg.openrouter_models.push(ModelEntry {
                id: id.to_string(),
                supports_images: supports_images.unwrap_or(false),
            });
        }
        cfg.selected_openrouter_model = Some(id.to_string());
        self.store.save_config(&cfg).map_err(|e| e.to_string())?;
        let day = Utc::now().format("%Y-%m-%d").to_string();
        let _ = self.store.quota_set("openrouter", &day, 0, false);
        let mut w = self.widget.lock().unwrap();
        w.provider = "openrouter".into();
        w.quota_note = format!("OpenRouter model: {id}");
        Ok(())
    }

    pub async fn fetch_openrouter_models(&self) -> Result<Vec<OpenRouterModel>, String> {
        let Some(key) = self.openrouter_key().filter(|s| !s.is_empty()) else {
            return Err("Save an OpenRouter key first.".into());
        };
        let cfg = self.store.load_config();
        match crate::models::fetch_openrouter_models(&cfg.openrouter_base_url, &key).await {
            Ok(models) => Ok(models),
            Err(e) => {
                let body: String = e.body.chars().take(200).collect();
                if e.status == 0 {
                    Err(format!("Could not reach OpenRouter: {body}"))
                } else {
                    Err(format!(
                        "OpenRouter request failed (status {}): {body}",
                        e.status
                    ))
                }
            }
        }
    }

    fn chain(&self) -> ProviderChain {
        let cfg = self.store.load_config();
        let (zen_key, gemini_key, _) = self.keys();
        let openrouter_key = self.openrouter_key();
        let mut providers = vec![];
        let mut quotas = vec![];
        let day = Utc::now().format("%Y-%m-%d").to_string();
        if let Some(k) = openrouter_key.filter(|s| !s.is_empty()) {
            let selected = cfg
                .selected_openrouter_model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let models: Vec<ModelEntry> = match selected {
                Some(id) => {
                    let supports_images = cfg
                        .openrouter_models
                        .iter()
                        .find(|m| m.id == id)
                        .map(|m| m.supports_images)
                        .unwrap_or(false);
                    vec![ModelEntry {
                        id: id.to_string(),
                        supports_images,
                    }]
                }
                None => cfg.openrouter_models.clone(),
            };
            if !models.is_empty() {
                providers.push(
                    OpenAiCompat::new("openrouter", &cfg.openrouter_base_url, &k, models)
                        .with_header("HTTP-Referer", "https://github.com/secondmemory")
                        .with_header("X-Title", "Second Memory"),
                );
                let (n, ex) = self.store.quota_get("openrouter", &day);
                quotas.push(Quota::new("openrouter", &day, n, ex));
            }
        }
        if let Some(k) = zen_key.filter(|s| !s.is_empty()) {
            let models: Vec<_> = cfg
                .zen_models
                .iter()
                .filter(|m| !is_nvidia_free_model(&m.id))
                .cloned()
                .collect();
            providers.push(OpenAiCompat::new("zen", &cfg.zen_base_url, &k, models));
            let (n, ex) = self.store.quota_get("zen", &day);
            quotas.push(Quota::new("zen", &day, n, ex));
        }
        if let Some(k) = gemini_key.filter(|s| !s.is_empty()) {
            providers.push(OpenAiCompat::new(
                "gemini",
                &cfg.gemini_base_url,
                &k,
                cfg.gemini_models.clone(),
            ));
            let (n, ex) = self.store.quota_get("gemini", &day);
            quotas.push(Quota::new("gemini", &day, n, ex));
        }
        ProviderChain { providers, quotas }
    }

    fn persist_quotas(&self, chain: &ProviderChain) {
        for q in &chain.quotas {
            let _ = self.store.quota_set(&q.provider, &q.day, q.requests, q.exhausted);
        }
        let mut w = self.widget.lock().unwrap();
        w.provider = chain.active_name();
        w.quota_note = chain.note();
    }

    pub async fn summarize_and_ingest(&self) {
        let denied = self.store.denylist();
        let cutoff=crate::contracts::retention_cutoff(self.store.load_config().retention_days,Utc::now());
        let mut pending: Vec<_> = self.store.pending_unsummarized(48).into_iter()
            .filter(|ep|ep.started_at>=cutoff && crate::graph::eligible(ep,&denied)).collect();
        // Make old observations useful locally without spending a burst of model requests.
        let oldest=(Utc::now()-chrono::Duration::minutes(15)).to_rfc3339();
        pending.retain(|ep|{
            if ep.started_at<oldest {
                let _=self.store.summarize_locally(ep);
                return false;
            }
            true
        });
        pending.truncate(6);
        for ep in &mut pending { ep.text=ep.text.chars().take(2200).collect(); }
        if pending.is_empty() {
            return;
        }
        let now = Utc::now();
        let mut chain = self.chain();
        if chain.providers.is_empty() {
            self.widget.lock().unwrap().quota_note = "No LLM key; retrieval-only".into();
            return;
        }
        if self.store.cooling("summary/retry",now) {return;}
        match chain.summarize(&pending, now).await {
            Ok(summaries) => {
                for (id, sum) in summaries {
                    if !pending.iter().any(|ep| ep.id==id) {continue;}
                    if self.store.update_summary(&id, &sum).is_err() {
                        self.report("Could not save the summary. Retrying later.");
                        continue;
                    }
                    let created = maybe_create_reminders(&self.store, &id, &sum.time_commitments, now);
                    if !created.is_empty() {
                        self.refresh_widget();
                    }
                    for c in sum.durable_candidates {
                        if c.confidence >= 0.8 {
                            self.pending_candidates.lock().unwrap().push(c);
                        }
                    }
                }
            }
            Err(e) => {
                let _=self.store.snooze_topic("summary/retry",Utc::now(),chrono::Duration::seconds(90));
                if e.status == 401 {
                    self.report("Model API key rejected. Replace it under API keys.");
                } else {
                    self.report(&format!("Summary failed (status {}). Check the model and API key.", e.status));
                }
            }
        }
        // Partial responses, timeouts and provider limits cannot starve the queue.
        for ep in &pending {
            if self.store.summarize_locally(ep).is_err() {self.report("Unable to save local summary.");}
        }
        self.persist_quotas(&chain);
    }

    pub async fn recommend_for_latest(&self) {
        use crate::recommend::{graph_candidate, source_allowed};
        let Some(ep) = self.last_episode.lock().unwrap().clone() else {
            return;
        };
        if !self.graph_enabled() || !self.store.capturing() {
            return;
        }
        let Some(sm_key) = self.keys().2.filter(|s| !s.is_empty()) else {
            return;
        };
        let denied = self.store.denylist();
        if !crate::graph::eligible(&ep, &denied) {
            *self.graph_search.lock().unwrap() = "Skipped excluded or sensitive screen".into();
            return;
        }
        let now = Utc::now();
        if self.store.cooling("graph/retry", now) {
            return;
        }
        {
            let mut checked = self.last_cloud_check.lock().unwrap();
            if *checked == ep.content_hash {
                return;
            }
            *checked = ep.content_hash.clone();
        }
        let cfg = self.store.load_config();
        let ctx = CurrentContext {
            app: ep.app.clone(),
            domain: ep.domain.clone(),
            url: ep.url.clone(),
            title: ep.window_title.chars().take(160).collect(),
            activity: ep
                .summary
                .as_ref()
                .map(|s| s.summary.as_str())
                .unwrap_or(&ep.text)
                .chars()
                .take(400)
                .collect(),
        };
        let sm = SuperMemory::new(&sm_key, &cfg.container_tag);
        let query = format!("{}\n{}", ctx.title, ctx.activity);
        *self.graph_search.lock().unwrap() = "Searching related memories".into();
        let results = match sm.search(&query).await {
            Ok(v) => v,
            Err(_) => {
                self.last_cloud_check.lock().unwrap().clear();
                let _ = self.store.snooze_topic(
                    "graph/retry",
                    Utc::now(),
                    chrono::Duration::minutes(1),
                );
                *self.graph_search.lock().unwrap() =
                    "Search unavailable. Retrying in one minute".into();
                return;
            }
        };
        if !self.graph_current(&ep.id) {
            return;
        }
        let now = Utc::now();
        let mut retrieved: Vec<_> = results
            .into_iter()
            .filter(|m| {
                graph_candidate(m, &ep.id, &ep.text, &denied, cfg.retention_days, now)
                    && source_allowed(&self.store, m, &denied, now)
            })
            .collect();
        retrieved.sort_by(|a, b| b.score.total_cmp(&a.score));
        retrieved.truncate(8);
        self.widget.lock().unwrap().retrieved_count = retrieved.len();
        *self.last_retrieved.lock().unwrap() = retrieved.clone();
        *self.graph_search.lock().unwrap() = "Checked current screen".into();
        // Search even when local recall was immediate, but avoid a second interruption.
        if !self.still_current(&ep.id) || self.store.cooling("all", now) {
            return;
        }
        let best = retrieved.first();
        if !retrieval_gate(best) {
            return;
        }
        let key = context_key(&ctx);
        let cd = self.store.cooldown_until(&key);
        if crate::recommend::cooldown_active(cd.as_ref().map(|c| c.0.as_str()), now) {
            return;
        }
        let recent = self.store.recent_suggestion_texts(8);
        let few = self
            .store
            .recent_feedback(&ctx.app, ctx.domain.as_deref(), 6);
        let mut chain = self.chain();
        let llm_ok = chain
            .quotas
            .iter()
            .any(|q| q.allow(now, Some(cfg.judge_daily_budget)));
        if llm_ok {
            let refresh = self
                .profile_at
                .lock()
                .unwrap()
                .as_ref()
                .is_none_or(|last| last.elapsed().as_secs() >= 600);
            if refresh {
                let clean = sm
                    .profile()
                    .await
                    .ok()
                    .flatten()
                    .filter(|s| {
                        !crate::memory::SECRET.is_match(s)
                            && !crate::filter::denylist_hit(&denied, s, None)
                    })
                    .map(|s| s.chars().take(1800).collect());
                *self.profile.lock().unwrap() = clean;
                *self.profile_at.lock().unwrap() = Some(std::time::Instant::now());
            }
            if !self.still_current(&ep.id) {
                return;
            }
            let profile = self.profile.lock().unwrap().clone();
            let result = chain
                .judge(
                    &ctx,
                    profile.as_deref(),
                    &retrieved,
                    &few,
                    cfg.judge_daily_budget,
                    now,
                )
                .await;
            self.persist_quotas(&chain);
            if !self.still_current(&ep.id) {
                return;
            }
            match result {
                Ok(decision) => {
                    for c in &decision.durable_candidates {
                        if c.confidence >= 0.8 {
                            self.pending_candidates.lock().unwrap().push(c.clone());
                        }
                    }
                    let wrong = decision
                        .cited_memory_id
                        .as_deref()
                        .map(|id| self.store.wrong_votes(id))
                        .unwrap_or(0);
                    if let Ok(vis) = apply_gates(
                        decision,
                        &retrieved,
                        &recent,
                        cd.as_ref().map(|(u, _)| u.as_str()),
                        wrong,
                        Utc::now(),
                    ) {
                        self.present_graph(&ep.id, vis);
                    }
                }
                Err(_) => {
                    *self.graph_search.lock().unwrap() =
                        "Model unavailable. Checking strong matches only".into();
                    if let Some(b) = best {
                        self.show_retrieved(&ep.id, b, &recent);
                    }
                }
            }
        } else if let Some(b) = best {
            self.show_retrieved(&ep.id, b, &recent);
        }
        self.refresh_widget();
    }

    fn graph_current(&self, id: &str) -> bool {
        self.graph_enabled()
            && self.store.capturing()
            && self
                .last_episode
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|ep| ep.id == id)
    }

    fn still_current(&self, id: &str) -> bool {
        self.graph_current(id) && self.widget.lock().unwrap().recall.is_none()
    }

    fn present_graph(&self, id: &str, mut vis: crate::domain::VisibleSuggestion) {
        let _capture = self.builder.lock().unwrap();
        let now = Utc::now();
        if !self.still_current(id)
            || self.store.cooling("all", now)
            || crate::memory::SECRET.is_match(&vis.text)
            || crate::memory::SECRET.is_match(&vis.why_now)
            || vis.text.trim().is_empty()
        {
            return;
        }
        let allowed = self
            .last_retrieved
            .lock()
            .unwrap()
            .iter()
            .find(|m| m.id == vis.memory_id)
            .is_some_and(|m| {
                crate::recommend::source_allowed(&self.store, m, &self.store.denylist(), now)
            });
        if !allowed {
            return;
        }
        if let Some(source)=vis.source_id.as_deref().and_then(|id|id.strip_prefix("graph:").or_else(||id.strip_prefix("episode:"))) {
            vis.source_label=self.store.conn.lock().unwrap().query_row(
                "SELECT reveal(app),reveal(window_title) FROM episodes WHERE id=?1",[source],|r| {
                    let app:String=r.get(0)?;
                    let title:String=r.get(1)?;
                    Ok(format!("{} · {}",app,title.chars().take(120).collect::<String>()))
                }).ok();
        }
        let _ = self
            .store
            .push_recent_suggestion(&vis.text, &vis.memory_id, &now.to_rfc3339());
        let _ = self.store.snooze_topic(
            &format!("graph/{}", vis.memory_id),
            now,
            chrono::Duration::hours(4),
        );
        let _ = self
            .store
            .snooze_topic("all", now, chrono::Duration::minutes(5));
        self.widget.lock().unwrap().suggestion = Some(vis);
        self.ui_wake.notify_one();
    }

    fn show_retrieved(&self, id: &str, memory: &crate::domain::RetrievedMemory, recent: &[String]) {
        if let Some(vis) = retrieval_only_suggestion(memory) {
            if crate::recommend::novelty_ok(&vis.text, recent)
                && self.store.wrong_votes(&vis.memory_id) == 0
            {
                self.present_graph(id, vis);
            }
        }
    }

    pub fn feedback(&self, kind: &str, memory_id: &str) {
        let _capture = self.builder.lock().unwrap();
        if !matches!(kind, "useful" | "wrong" | "stale" | "forget" | "not_now")
            || !self
                .widget
                .lock()
                .unwrap()
                .suggestion
                .as_ref()
                .is_some_and(|s| s.memory_id == memory_id)
        {
            return;
        }
        let now = Utc::now();
        let ep = self.last_episode.lock().unwrap().clone();
        let ev = FeedbackEvent {
            kind: kind.into(),
            at: now.to_rfc3339(),
            app: ep.as_ref().map(|e| e.app.clone()),
            domain: ep.as_ref().and_then(|e| e.domain.clone()),
        };
        let _ = self.store.add_feedback(memory_id, &ev);
        if let Some(ep) = ep {
            let key = format!(
                "{}|{}",
                ep.app.to_lowercase(),
                ep.domain.clone().unwrap_or_default().to_lowercase()
            );
            let current = self
                .store
                .cooldown_until(&key)
                .map(|(_, ms)| ms)
                .unwrap_or(15 * 60 * 1000);
            let next = next_cooldown_ms(current, kind);
            let until = now + chrono::Duration::milliseconds(next);
            let _ = self.store.set_cooldown(&key, &until.to_rfc3339(), next);
        }
        if kind == "not_now" {
            let _ = self.store.snooze_topic(
                &format!("graph/{memory_id}"),
                now,
                chrono::Duration::days(1),
            );
        }
        // A hybrid search result can be a chunk or fact. Hiding a result never
        // authorizes removal of its entire parent document or related facts.
        self.widget.lock().unwrap().suggestion = None;
        self.ui_wake.notify_one();
        self.refresh_widget();
    }

    pub fn fire_due_reminders(&self) -> Vec<crate::domain::Reminder> {
        let due = due_reminders(&self.store, Utc::now());
        for r in &due {

            #[cfg(windows)]
            {
                if winrt_notification::Toast::new(winrt_notification::Toast::POWERSHELL_APP_ID)
                    .title("Second Memory")
                    .text1(&r.text)
                    .show().is_err() {
                    self.report("Windows could not display a reminder.");
                    continue;
                }
            }
            if self.store.mark_fired(&r.id).is_err() {
                self.report("Could not save reminder status.");
            }
        }
        due
    }

    pub async fn approve_contract(&self, candidate: DurableCandidate) -> Result<(), String> {
        let cfg = self.store.load_config();
        if !self.graph_enabled() {return Err("Enable Supermemory graph first.".into());}
        let key = self.keys().2.ok_or("no supermemory key")?;
        let sm = SuperMemory::new(&key, &cfg.container_tag);
        let ep = self.last_episode.lock().unwrap().clone();
        let c = crate::contracts::contract_from_candidate(
            &candidate.content,
            &candidate.kind,
            candidate.confidence,
            candidate.triggers.clone(),
            &ep.map(|e| e.id).unwrap_or_default(),
        );
        sm.add(SuperMemory::contract_payload(&c, &cfg.container_tag)).await?;
        self.store
            .save_contract(&c.id, c.version, &serde_json::to_string(&c).unwrap())
            .map_err(|e| e.to_string())?;
        self.pending_candidates
            .lock()
            .unwrap()
            .retain(|x| x.content != candidate.content);
        Ok(())
    }

    pub fn validate_and_copy_ok(&self, action: SafeAction) -> Result<SafeAction, String> {
        let ep = self.last_episode.lock().unwrap().clone();
        let retrieved = self.last_retrieved.lock().unwrap().clone();
        crate::actions::validate_action(&action, ep.as_ref(), &retrieved)
    }

    pub async fn retention_job(&self) {
        let cfg = self.store.load_config();
        let sm = self.keys().2.map(|k| SuperMemory::new(&k, &cfg.container_tag));
        if run_retention(&self.store, sm.as_ref(), cfg.retention_days).await.is_err() {
            self.report("Could not remove expired activity.");
        }
    }
}

pub async fn background_loop(app: Arc<App>) {
    tauri::async_runtime::spawn(crate::intelligence::run(app.clone()));
    crate::graph::spawn_workers(app.clone());
    let background = app.clone();
    // Cloud latency must not delay local recall, capture or scheduled reminders.
    tauri::async_runtime::spawn(async move {
        let mut rounds = 0u64;
        loop {
            tokio::time::sleep(Duration::from_millis(9600)).await;
            let mut changes = background.changes.subscribe();
            if !background.store.capturing() {continue;}
            rounds += 1;
            tokio::select! {
                biased;
                _ = changes.changed() => {},
                _ = async {
                    background.summarize_and_ingest().await;
                    if rounds.is_multiple_of(250) {background.retention_job().await;}
                } => {}
            }
        }
    });
    // Adaptive capture. Every 1.2 s the loop asks two cheap questions: which window
    // is in front, and how long since the last keyboard or mouse input. A full
    // capture (UI Automation walk, sometimes a screenshot and OCR) only runs when
    // the foreground window changed, the browser companion delivered a new page,
    // or the refresh interval for the current activity level has passed:
    //   active (input in the last 30 s)      every 1.2 s, as before
    //   quiet  (no input for 30 s to 5 min)  every 4.8 s
    //   away   (no input for over 5 min)     every 14.4 s
    // Reminders are checked about every 24 s regardless.
    const TICK: Duration = Duration::from_millis(1200);
    let mut last_hwnd: Option<isize> = None;
    let mut last_seq = app.browser.lock().unwrap().seq;
    let mut since_capture = Duration::ZERO;
    let mut since_reminder = Duration::ZERO;
    loop {
        tokio::time::sleep(TICK).await;
        since_capture += TICK;
        since_reminder += TICK;
        if app.store.capturing() {
            let probe = crate::sources::foreground_probe();
            let hwnd = probe.map(|p| p.0);
            // No probe result means no interactive desktop (locked screen, UAC
            // prompt) or a platform without one. Treat that as away, not active.
            let idle_ms = probe.map(|p| p.1).unwrap_or(u64::MAX);
            let switched = hwnd != last_hwnd;
            let refresh_every = if idle_ms >= 5 * 60 * 1000 {
                Duration::from_millis(14_400)
            } else if idle_ms >= 30 * 1000 {
                Duration::from_millis(4800)
            } else {
                TICK
            };
            // Only a newly arrived frame forces a capture. A frame left behind by a
            // capture that returned early must not keep capture running every tick.
            let seq = app.browser.lock().unwrap().seq;
            let browser_frame = seq != last_seq;
            last_seq = seq;
            if switched || browser_frame || since_capture >= refresh_every {
                last_hwnd = hwnd;
                since_capture = Duration::ZERO;
                let capture = app.clone();
                if tokio::task::spawn_blocking(move || capture.capture_tick())
                    .await
                    .is_err()
                {
                    app.report("Window capture failed.");
                }
            }
        } else {
            last_hwnd = None;
        }
        if since_reminder >= Duration::from_secs(24) {
            since_reminder = Duration::ZERO;
            app.fire_due_reminders();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::domain::is_nvidia_free_model;

    #[test]
    fn browsers_require_companion() {
        assert!(super::browser_process("CHROME.EXE"));
        assert!(super::browser_process("msedge.exe"));
        assert!(!super::browser_process("notepad.exe"));
    }

    #[test]
    fn nvidia_models_excluded() {
        assert!(is_nvidia_free_model("nemotron-3-ultra-free"));
        assert!(!is_nvidia_free_model("mimo-v2.5-free"));
    }

    #[test]
    fn skips_own_widget() {
        assert!(crate::pipeline::App::is_self_window("secondmemory.exe", "Inbox"));
        assert!(crate::pipeline::App::is_self_window("msedge.exe", "Second Memory"));
        assert!(!crate::pipeline::App::is_self_window("OUTLOOK.EXE", "Inbox"));
    }

    #[test]
    fn browser_to_local_widget_after_restart_without_keys() {
        use crate::sources::{observation_from_browser, BrowserFrameIn};
        use chrono::Duration;
        let dir = tempfile::tempdir().unwrap();
        let start = chrono::Utc::now() - Duration::minutes(4);
        let frame = |title: &str, text: &str, url: &str| {
            observation_from_browser(BrowserFrameIn {
                title: Some(title.into()), url: Some(url.into()),
                visible_text: Some(text.into()), ..Default::default()
            }, &[]).unwrap()
        };
        {
            let app = super::App::open(dir.path().into());
            let source = frame("Project Beacon - README", "Beacon helps stores forecast inventory and prevent supply shortages.", "https://github.com/fixture/beacon");
            app.observe_at(source.clone(), app.changes.subscribe(), start);
            assert_eq!(app.store.episode_count(),0);
            app.store.set_kv("consented","1").unwrap();
            app.store.set_kv("paused","0").unwrap();
            app.observe_at(source.clone(), app.changes.subscribe(), start);
            app.observe_at(source.clone(), app.changes.subscribe(), start+Duration::seconds(2));
            app.observe_at(source.clone(), app.changes.subscribe(), start+Duration::seconds(3));
            app.observe_at(source, app.changes.subscribe(), start+Duration::seconds(5));
            assert_eq!(app.store.episode_count(),1);
            assert!(app.widget.lock().unwrap().recall.is_none());
        }
        let app = super::App::open(dir.path().into());
        let compose = frame("New message - Gmail", "Cold email to stores about supply shortages and inventory", "https://mail.example/");
        app.observe_at(compose.clone(),app.changes.subscribe(),start+Duration::minutes(2));
        // A newly opened page is checked straight away (proactive heads-up).
        assert!(app.widget.lock().unwrap().recall.is_some());
        app.observe_at(compose.clone(),app.changes.subscribe(),start+Duration::seconds(123));
        let hit = app.widget.lock().unwrap().recall.clone().unwrap();
        assert_eq!(hit.memory.name,"beacon");
        assert!(hit.memory.sources[0].detail.contains("forecast inventory"));
        app.handle_recall(&hit.memory.id,false).unwrap();
        assert!(app.widget.lock().unwrap().recall.is_none());
        app.leave_context();
        app.observe_at(compose.clone(),app.changes.subscribe(),start+Duration::seconds(130));
        app.observe_at(compose,app.changes.subscribe(),start+Duration::seconds(133));
        assert!(app.widget.lock().unwrap().recall.is_none());
        assert_eq!(app.store.local_library().unwrap().len(),1);
        assert_eq!(app.store.episode_count(),2);
        assert!(app.store.queued_ingest().is_empty());
        assert!(app.chain().providers.is_empty());
    }

    #[tokio::test]
    async fn openrouter_fetch_select_and_summarize_end_to_end() {
        use crate::domain::Episode;
        use std::sync::{Arc, Mutex};

        #[derive(Clone, Debug)]
        struct Captured {
            method: String,
            url: String,
            headers: Vec<(String, String)>,
            body: String,
        }

        let dir = tempfile::tempdir().unwrap();
        let app = super::App::open(dir.path().to_path_buf());
        assert_eq!(
            app.fetch_openrouter_models().await.unwrap_err(),
            "Save an OpenRouter key first."
        );

        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let port = server.server_addr().to_ip().unwrap().port();
        let captured = Arc::new(Mutex::new(Vec::<Captured>::new()));
        let server_thread = server.clone();
        let cap = captured.clone();
        let handle = std::thread::spawn(move || {
            for _ in 0..2 {
                let Ok(Some(mut req)) =
                    server_thread.recv_timeout(std::time::Duration::from_secs(15))
                else {
                    break;
                };
                let method = req.method().as_str().to_string();
                let url = req.url().to_string();
                let headers = req
                    .headers()
                    .iter()
                    .map(|h| {
                        (
                            h.field.as_str().as_str().to_ascii_lowercase(),
                            h.value.as_str().to_string(),
                        )
                    })
                    .collect::<Vec<_>>();
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                cap.lock().unwrap().push(Captured {
                    method: method.clone(),
                    url: url.clone(),
                    headers,
                    body,
                });
                let payload = if method == "GET" && url == "/api/v1/models" {
                    serde_json::json!({
                        "data": [
                            {"id": "mock/text-only", "context_length": 4096,
                             "architecture": {"modality": "text->text"}},
                            {"id": "mock/audio-only", "name": "Audio",
                             "architecture": {"output_modalities": ["audio"]}},
                            {"id": "mock/vision", "name": "Vision", "context_length": 8192,
                             "architecture": {"modality": "text+image->text",
                                              "input_modalities": ["text", "image"],
                                              "output_modalities": ["text"]}}
                        ]
                    })
                    .to_string()
                } else {
                    let summaries = serde_json::json!({
                        "episodes": [{
                            "id": "e1",
                            "summary": "e2e summary",
                            "entities": [],
                            "time_commitments": [],
                            "durable_candidates": []
                        }]
                    })
                    .to_string();
                    serde_json::json!({
                        "choices": [{"message": {"role": "assistant", "content": summaries}}]
                    })
                    .to_string()
                };
                let ct = tiny_http::Header::from_bytes(
                    &b"Content-Type"[..],
                    &b"application/json"[..],
                )
                .unwrap();
                let _ = req.respond(
                    tiny_http::Response::from_string(payload).with_header(ct),
                );
            }
        });

        let cfg = crate::domain::AppConfig {
            openrouter_base_url: format!("http://127.0.0.1:{port}/api/v1"),
            ..Default::default()
        };
        app.store.save_config(&cfg).unwrap();
        app.save_key("openrouter", "sk-or-test").unwrap();

        assert_eq!(
            app.set_openrouter_model("   ", None).unwrap_err(),
            "Choose an OpenRouter model first."
        );
        // Selecting an existing entry without supports_images preserves its flag.
        app.set_openrouter_model("openai/gpt-4o-mini", None).unwrap();
        let preserved = app.store.load_config();
        assert_eq!(
            preserved.selected_openrouter_model.as_deref(),
            Some("openai/gpt-4o-mini")
        );
        assert!(preserved
            .openrouter_models
            .iter()
            .find(|m| m.id == "openai/gpt-4o-mini")
            .unwrap()
            .supports_images);

        app.set_openrouter_model("mock/chosen-model", Some(false))
            .unwrap();
        let saved = app.store.load_config();
        assert_eq!(
            saved.selected_openrouter_model.as_deref(),
            Some("mock/chosen-model")
        );
        let entry = saved
            .openrouter_models
            .iter()
            .find(|m| m.id == "mock/chosen-model")
            .expect("chosen model persisted");
        assert!(!entry.supports_images);
        {
            let w = app.widget.lock().unwrap();
            assert_eq!(w.provider, "openrouter");
            assert_eq!(w.quota_note, "OpenRouter model: mock/chosen-model");
        }

        app.store
            .insert_episode(&Episode {
                id: "e1".into(),
                started_at: chrono::Utc::now().to_rfc3339(),
                ended_at: chrono::Utc::now().to_rfc3339(),
                app: "chrome.exe".into(),
                window_title: "Example".into(),
                url: None,
                domain: None,
                text: "Working on the quarterly report".into(),
                headings: vec![],
                observation_ids: vec![],
                content_hash: "e1-hash".into(),
                summary: None,
                ingested: false,
            })
            .unwrap();

        let models = app.fetch_openrouter_models().await.unwrap();
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["mock/text-only", "mock/vision"]);
        assert!(!models[0].supports_images);
        assert!(models[1].supports_images);
        assert_eq!(models[1].context_length, Some(8192));

        app.summarize_and_ingest().await;
        handle.join().unwrap();

        let pending = app.store.pending_ingest();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, "e1");
        assert_eq!(
            pending[0].summary.as_ref().unwrap().summary,
            "e2e summary"
        );

        let cap = captured.lock().unwrap();
        assert_eq!(cap.len(), 2, "expected models fetch and one chat completion");
        let hdr = |req: &Captured, name: &str| {
            req.headers
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(cap[0].method, "GET");
        assert_eq!(cap[0].url, "/api/v1/models");
        assert_eq!(hdr(&cap[0], "authorization").as_deref(), Some("Bearer sk-or-test"));
        assert_eq!(
            hdr(&cap[0], "http-referer").as_deref(),
            Some("https://github.com/secondmemory")
        );
        assert_eq!(hdr(&cap[0], "x-title").as_deref(), Some("Second Memory"));

        assert_eq!(cap[1].method, "POST");
        assert_eq!(cap[1].url, "/api/v1/chat/completions");
        assert_eq!(hdr(&cap[1], "authorization").as_deref(), Some("Bearer sk-or-test"));
        assert_eq!(
            hdr(&cap[1], "http-referer").as_deref(),
            Some("https://github.com/secondmemory")
        );
        assert_eq!(hdr(&cap[1], "x-title").as_deref(), Some("Second Memory"));
        let body: serde_json::Value = serde_json::from_str(&cap[1].body).unwrap();
        assert_eq!(body["model"], "mock/chosen-model");
        let prompt = body["messages"][0]["content"].as_str().unwrap();
        assert!(prompt.contains("e1"));
    }

    #[test]
    fn opening_a_related_page_pops_a_heads_up_without_typing_or_waiting_for_stability() {
        use crate::sources::{observation_from_browser, BrowserFrameIn};
        use chrono::Duration;
        let dir = tempfile::tempdir().unwrap();
        let app = super::App::open(dir.path().into());
        app.store.set_kv("consented","1").unwrap();
        app.store.set_kv("paused","0").unwrap();
        let frame = |title: &str, text: &str, url: &str| {
            observation_from_browser(BrowserFrameIn {
                title: Some(title.into()), url: Some(url.into()),
                visible_text: Some(text.into()), ..Default::default()
            }, &[]).unwrap()
        };
        let now = chrono::Utc::now();
        let notes = frame("Project Atlas notes", "Project Atlas helps clinics automate patient intake. Next step: finish the intake form.", "https://wiki.harbor.test/atlas");
        app.observe_at(notes.clone(), app.changes.subscribe(), now - Duration::days(2));
        app.observe_at(notes, app.changes.subscribe(), now - Duration::days(2) + Duration::seconds(3));
        assert_eq!(app.store.episode_count(), 1);
        app.leave_context();

        // Opening another page on the same wiki, with no shared words, is enough.
        let board = frame("Weekly board", "Columns are ready for the standup agenda and the rota.", "https://wiki.harbor.test/board");
        app.observe_at(board.clone(), app.changes.subscribe(), now);
        let hit = app.widget.lock().unwrap().recall.clone().expect("heads-up on open");
        assert_eq!(hit.memory.name, "Atlas");

        // The stable-screen pass keeps the card instead of clearing it.
        app.observe_at(board.clone(), app.changes.subscribe(), now + Duration::seconds(2));
        assert!(app.widget.lock().unwrap().recall.is_some());

        // An unrelated site in the same browser does not pop anything.
        app.handle_recall(&hit.memory.id, false).unwrap();
        let weather = frame("Weather", "Light rain expected in the afternoon near the coast.", "https://forecast.example/today");
        app.observe_at(weather.clone(), app.changes.subscribe(), now + Duration::minutes(10));
        app.observe_at(weather, app.changes.subscribe(), now + Duration::minutes(10) + Duration::seconds(2));
        assert!(app.widget.lock().unwrap().recall.is_none());
    }
}
