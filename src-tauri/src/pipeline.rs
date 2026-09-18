use crate::contracts::run_retention;
use crate::crypto::{protect_text, unprotect_text};
use crate::domain::{
    CurrentContext, DurableCandidate, Episode, FeedbackEvent, SafeAction, WidgetState,
    is_nvidia_free_model,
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
    perceptual_hash_png, spawn_inbox, uia_visible_text, BrowserFrameIn,
};
use crate::storage::Store;
use crate::supermemory::{sm_budget_state, SuperMemory};
use chrono::Utc;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct App {
    pub store: Store,
    pub builder: Mutex<EpisodeBuilder>,
    pub last_phash: Mutex<Option<u64>>,
    pub browser: Arc<Mutex<Option<BrowserFrameIn>>>,
    pub widget: Mutex<WidgetState>,
    pub last_episode: Mutex<Option<Episode>>,
    pub last_retrieved: Mutex<Vec<crate::domain::RetrievedMemory>>,
    pub profile: Mutex<Option<String>>,
    pub pending_candidates: Mutex<Vec<DurableCandidate>>,
    pub now_app: Mutex<String>,
    pub now_title: Mutex<String>,
    pub last_capture_at: Mutex<String>,
    pub capture_note: Mutex<String>,
}

impl App {
    pub fn open(data_dir: PathBuf) -> Self {
        let store = Store::open(&data_dir.join("state.db")).expect("db");
        let browser = Arc::new(Mutex::new(None));
        spawn_inbox(browser.clone());
        Self {
            store,
            builder: Mutex::new(EpisodeBuilder::new()),
            last_phash: Mutex::new(None),
            browser,
            widget: Mutex::new(WidgetState {
                capturing: false,
                consented: false,
                provider: "none".into(),
                quota_note: String::new(),
                sm_usage_ratio: 0.0,
                suggestion: None,
                reminders: vec![],
                pending_contracts: vec![],
                denylist: vec![],
                now_app: String::new(),
                now_title: String::new(),
                last_capture_at: String::new(),
                capture_note: "waiting for first window".into(),
                episodes_stored: 0,
            }),
            last_episode: Mutex::new(None),
            last_retrieved: Mutex::new(vec![]),
            profile: Mutex::new(None),
            pending_candidates: Mutex::new(vec![]),
            now_app: Mutex::new(String::new()),
            now_title: Mutex::new(String::new()),
            last_capture_at: Mutex::new(String::new()),
            capture_note: Mutex::new("waiting for first window".into()),
        }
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
        a.contains("secondmemory") || t == "second memory"
    }

    pub fn capture_tick(&self) -> Option<Episode> {
        if !self.store.capturing() {
            self.note("", "", "paused or not consented");
            return None;
        }
        let denylist = self.store.denylist();
        if let Some(obs) = crate::sources::observation_if_any(&self.browser, &denylist) {
            self.note(
                &obs.app,
                &obs.window_title,
                &format!("browser · {} chars", obs.visible_text.chars().count()),
            );
            return self.push_obs(obs);
        }
        let Some((app, title, hwnd)) = foreground_window() else {
            self.note("", "", "no foreground window");
            return None;
        };
        if Self::is_self_window(&app, &title) {
            self.note(&app, &title, "skipped this widget — click a mail/app so it is focused");
            return None;
        }
        if crate::filter::denylist_hit(&denylist, &app, None) {
            self.note(&app, &title, "denylisted");
            return None;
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
        self.push_obs(obs)
    }

    fn push_obs(&self, obs: crate::domain::Observation) -> Option<Episode> {
        let now = Utc::now();
        let mut b = self.builder.lock().unwrap();
        if let Some(ep) = b.ingest(obs, now) {
            return self.persist(ep);
        }
        if let Some(ep) = b.flush_if_stable(now) {
            return self.persist(ep);
        }
        None
    }

    fn persist(&self, ep: Episode) -> Option<Episode> {
        if self.store.episode_exists_hash(&ep.content_hash) {
            return None;
        }
        self.store.insert_episode(&ep).ok()?;
        *self.last_episode.lock().unwrap() = Some(ep.clone());
        Some(ep)
    }

    fn keys(&self) -> (Option<String>, Option<String>, Option<String>) {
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

    pub fn save_key(&self, which: &str, raw: &str) -> Result<(), String> {
        let enc = protect_text(raw)?;
        self.store.set_kv(&format!("{which}_key"), &enc).map_err(|e| e.to_string())
    }

    fn chain(&self) -> ProviderChain {
        let cfg = self.store.load_config();
        let (zen_key, gemini_key, _) = self.keys();
        let mut providers = vec![];
        let mut quotas = vec![];
        let day = Utc::now().format("%Y-%m-%d").to_string();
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
        let pending = self.store.pending_unsummarized(6);
        if pending.is_empty() {
            self.flush_ingest_queue().await;
            return;
        }
        let now = Utc::now();
        let mut chain = self.chain();
        if chain.providers.is_empty() {
            self.widget.lock().unwrap().quota_note = "No LLM key; retrieval-only".into();
            return;
        }
        match chain.summarize(&pending, now).await {
            Ok(summaries) => {
                for (id, sum) in summaries {
                    let _ = self.store.update_summary(&id, &sum);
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
                self.widget.lock().unwrap().quota_note = format!("summarizer: {}", e.body);
            }
        }
        self.persist_quotas(&chain);
        self.flush_ingest_queue().await;
    }

    async fn flush_ingest_queue(&self) {
        let cfg = self.store.load_config();
        let month = Utc::now().format("%Y-%m").to_string();
        let (_, usd) = self.store.sm_usage(&month);
        let (ratio, warn, stop) = sm_budget_state(usd, cfg.sm_monthly_usd);
        self.widget.lock().unwrap().sm_usage_ratio = ratio;
        if warn {
            self.widget.lock().unwrap().quota_note = format!("Supermemory at {:.0}% of free budget", ratio * 100.0);
        }
        let Some(sm_key) = self.keys().2.filter(|s| !s.is_empty()) else {
            return;
        };
        let sm = SuperMemory::new(&sm_key, &cfg.container_tag);
        if stop {
            for ep in self.store.pending_ingest() {
                let payload = SuperMemory::episode_payload(&ep);
                let _ = self.store.enqueue_ingest(&ep.id, &payload.to_string());
            }
            return;
        }
        let mut queued = self.store.queued_ingest();
        for ep in self.store.pending_ingest() {
            queued.push((ep.id.clone(), SuperMemory::episode_payload(&ep).to_string(), 0));
        }
        for (id, payload, _attempts) in queued {
            let (_, usd) = self.store.sm_usage(&month);
            if sm_budget_state(usd, cfg.sm_monthly_usd).2 {
                let _ = self.store.enqueue_ingest(&id, &payload);
                continue;
            }
            let val: serde_json::Value = serde_json::from_str(&payload).unwrap_or(serde_json::json!({}));
            let cost = SuperMemory::token_cost(&val);
            match sm.add(val).await {
                Ok(()) => {
                    let _ = self.store.add_sm_tokens(&month, cost.tokens, cost.usd);
                    let _ = self.store.mark_ingested(&id);
                    let _ = self.store.dequeue_ingest(&id);
                }
                Err(e) => {
                    let _ = self.store.enqueue_ingest(&id, &payload);
                    let _ = self.store.bump_ingest_attempt(&id, &e);
                }
            }
        }
    }

    pub async fn recommend_for_latest(&self) {
        let Some(ep) = self.last_episode.lock().unwrap().clone() else {
            return;
        };
        let ctx = CurrentContext {
            app: ep.app.clone(),
            domain: ep.domain.clone(),
            url: ep.url.clone(),
            title: ep.window_title.clone(),
            activity: ep
                .summary
                .as_ref()
                .map(|s| s.summary.clone())
                .unwrap_or_else(|| ep.text.chars().take(400).collect()),
        };
        let cfg = self.store.load_config();
        let Some(sm_key) = self.keys().2.filter(|s| !s.is_empty()) else {
            return;
        };
        let sm = SuperMemory::new(&sm_key, &cfg.container_tag);
        if self.profile.lock().unwrap().is_none() {
            *self.profile.lock().unwrap() = sm.profile().await.ok().flatten();
        }
        let retrieved = sm
            .search(&ctx.activity, Some(&ctx.app), ctx.domain.as_deref())
            .await
            .unwrap_or_default();
        *self.last_retrieved.lock().unwrap() = retrieved.clone();
        let best = retrieved.iter().max_by(|a, b| a.score.partial_cmp(&b.score).unwrap());
        let mut chain = self.chain();
        let now = Utc::now();
        let key = context_key(&ctx);
        let cd = self.store.cooldown_until(&key);
        let recent = self.store.recent_suggestion_texts(8);
        let few = self.store.recent_feedback(&ctx.app, ctx.domain.as_deref(), 6);
        let llm_ok = chain.quotas.iter().any(|q| q.allow(now, Some(cfg.judge_daily_budget)));
        if llm_ok && retrieval_gate(best) {
            let profile = self.profile.lock().unwrap().clone();
            match chain
                .judge(
                    &ctx,
                    profile.as_deref(),
                    &retrieved,
                    &few,
                    cfg.judge_daily_budget,
                    now,
                )
                .await
            {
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
                        now,
                    ) {
                        let _ = self.store.push_recent_suggestion(&vis.text, &vis.memory_id, &now.to_rfc3339());
                        self.widget.lock().unwrap().suggestion = Some(vis);
                    }
                }
                Err(_) => {
                    if let Some(b) = best {
                        self.widget.lock().unwrap().suggestion = retrieval_only_suggestion(b);
                    }
                }
            }
        } else if let Some(b) = best {
            self.widget.lock().unwrap().suggestion = retrieval_only_suggestion(b);
        }
        self.persist_quotas(&chain);
        self.refresh_widget();
    }

    pub fn feedback(&self, kind: &str, memory_id: &str) {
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
            let key = format!("{}|{}", ep.app.to_lowercase(), ep.domain.clone().unwrap_or_default());
            let current = self.store.cooldown_until(&key).map(|(_, ms)| ms).unwrap_or(15 * 60 * 1000);
            let next = next_cooldown_ms(current, kind);
            let until = now + chrono::Duration::milliseconds(next);
            let _ = self.store.set_cooldown(&key, &until.to_rfc3339(), next);
        }
        if kind == "forget" {
            if let Some(k) = self.keys().2 {
                let cfg = self.store.load_config();
                let sm = SuperMemory::new(&k, &cfg.container_tag);
                let id = memory_id.to_string();
                tauri::async_runtime::spawn(async move {
                    let _ = sm.forget_custom_id(&id).await;
                });
            }
            self.widget.lock().unwrap().suggestion = None;
        }
        if kind == "wrong" || kind == "not_now" {
            self.widget.lock().unwrap().suggestion = None;
        }
        self.refresh_widget();
    }

    pub fn fire_due_reminders(&self) -> Vec<crate::domain::Reminder> {
        let due = due_reminders(&self.store, Utc::now());
        for r in &due {
            let _ = self.store.mark_fired(&r.id);
            #[cfg(windows)]
            {
                let _ = winrt_notification::Toast::new(winrt_notification::Toast::POWERSHELL_APP_ID)
                    .title("Second Memory")
                    .text1(&r.text)
                    .show();
            }
        }
        due
    }

    pub async fn approve_contract(&self, candidate: DurableCandidate) -> Result<(), String> {
        let cfg = self.store.load_config();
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
        let _ = run_retention(&self.store, sm.as_ref(), cfg.retention_days).await;
    }
}

pub async fn background_loop(app: Arc<App>) {
    let mut ticks = 0u64;
    loop {
        ticks += 1;
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| app.capture_tick()));
        if ticks % 8 == 0 {
            app.summarize_and_ingest().await;
            app.recommend_for_latest().await;
        }
        if ticks % 20 == 0 {
            let _ = app.fire_due_reminders();
        }
        if ticks % 2000 == 0 {
            app.retention_job().await;
        }
        tokio::time::sleep(Duration::from_millis(1200)).await;
    }
}

#[cfg(test)]
mod tests {
    use crate::domain::is_nvidia_free_model;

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
}
