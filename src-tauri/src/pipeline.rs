use crate::contracts::run_retention;
use crate::crypto::{protect_text, unprotect_text};
use crate::domain::{
    DurableCandidate, Episode, FeedbackEvent, ModelEntry, OpenRouterModel, SafeAction, WidgetState,
    is_nvidia_free_model,
};
use crate::episodes::{frame_change, meaningful_frame_change, EpisodeBuilder, FrameChange};
use crate::models::quota::Quota;
use crate::models::{OpenAiCompat, ProviderChain};
use crate::recommend::next_cooldown_ms;
use crate::sources::{
    build_browser_observation, capture_foreground_png_region, foreground_probe, foreground_window,
    frame_matches_verified, is_native_browser, is_window_protected, observation_from_browser,
    observation_from_native, ocr_png, perceptual_hash_png, prepare_browser_content,
    revalidate_browser_identity, spawn_inbox, title_is_private, window_title_matches,
    uia_browser_content, uia_browser_identity, uia_window_probe, verify_browser_identity,
    BrowserFrameIn, BrowserSkip, Inbox,
};
use crate::storage::Store;
use crate::supermemory::{sm_budget_state, SuperMemory};
use chrono::{DateTime, Utc};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const RECALL_METER: &str = "recall_decisions";

struct OcrFrame {
    hwnd: isize,
    scope: String,
    digest: [u8; 32],
    phash: u64,
    text: String,
}

pub struct App {
    pub store: Store,
    pub graph_search: Mutex<String>,
    pub graph_sync: Mutex<String>,
    pub profile_at: Mutex<Option<std::time::Instant>>,
    pub intelligence: crate::intelligence::Agent,
    pub builder: Mutex<EpisodeBuilder>,
    last_ocr: Mutex<Option<OcrFrame>>,
    pub browser: Arc<Mutex<Inbox>>,
    pub changes: tokio::sync::watch::Sender<()>,
    pub widget: Mutex<WidgetState>,
    focus: Mutex<String>,
    /// Text of the screen that the current activity describes. Memory only.
    last_frame: Mutex<String>,
    current_since: Mutex<Option<DateTime<Utc>>>,
    last_cloud_check: Mutex<String>,
    context_revision: std::sync::atomic::AtomicU64,
    pub last_episode: Mutex<Option<Episode>>,
    pub last_retrieved: Mutex<Vec<crate::domain::RetrievedMemory>>,
    pub profile: Mutex<Option<String>>,
    pub pending_candidates: Mutex<Vec<DurableCandidate>>,
    pub now_app: Mutex<String>,
    pub now_title: Mutex<String>,
    pub last_capture_at: Mutex<String>,
    pub capture_note: Mutex<String>,
    /// Wakes the window manager when a card appears or disappears.
    pub ui_wake: tokio::sync::Notify,
    /// Serializes recall evaluation, including synthetic replay.
    pub recall_lock: tokio::sync::Mutex<()>,
    pub(crate) cloud_write_lock: tokio::sync::Mutex<()>,
    #[cfg(test)]
    replay_supermemory_url: Mutex<Option<String>>,
    #[cfg(test)]
    last_recall_rejection: Mutex<Option<&'static str>>,
}

#[cfg(test)]
#[derive(Debug, Clone)]
pub(crate) struct ReplayDecisionSnapshot {
    pub shown: Option<crate::domain::VisibleSuggestion>,
    pub reason_code: &'static str,
}

fn grounded_recall_text(source: &str, excerpt: &str) -> bool {
    let normalize = |text: &str| {
        text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
    };
    normalize(source).contains(&normalize(excerpt))
}

fn contextual_recall_detail<'a>(
    decision: &'a crate::models::schema::RecallDecision,
    activity: &str,
    visible_text: &str,
    memory_content: &str,
) -> Result<(&'a str, &'a str), &'static str> {
    let (text, why_now) = contextual_decision_evidence(decision, activity, memory_content)?;
    if grounded_recall_text(activity, text) || grounded_recall_text(visible_text, text) {
        return Err("rejected_repeats_current_activity");
    }
    Ok((text, why_now))
}

fn contextual_decision_evidence<'a>(
    decision: &'a crate::models::schema::RecallDecision,
    activity: &str,
    prior_content: &str,
) -> Result<(&'a str, &'a str), &'static str> {
    use crate::models::schema::RecallUtility;
    if decision.confidence < 0.75 {
        return Err("rejected_low_confidence");
    }
    if !matches!(decision.utility, Some(ref utility) if !matches!(utility, RecallUtility::Unspecified)) {
        return Err("rejected_missing_utility");
    }
    let text = decision.text.as_deref().ok_or("rejected_missing_text")?.trim();
    let current_evidence = decision
        .current_evidence
        .as_deref()
        .ok_or("rejected_missing_current_evidence")?
        .trim();
    let next_action = decision
        .next_action
        .as_deref()
        .ok_or("rejected_missing_next_action")?
        .trim();
    let why_now = decision.why_now.as_deref().ok_or("rejected_missing_why_now")?.trim();
    let has_detail = |value: &str, max_len: usize| {
        value.chars().count() <= max_len
            && value
                .split_whitespace()
                .filter(|word| word.chars().any(char::is_alphanumeric))
                .take(2)
                .count()
                == 2
            && !crate::memory::SECRET.is_match(value)
    };
    for (value, max_len, reason) in [
        (text, 500, "rejected_invalid_text"),
        (current_evidence, 120, "rejected_invalid_current_evidence"),
        (next_action, 160, "rejected_invalid_next_action"),
        (why_now, 500, "rejected_invalid_why_now"),
    ] {
        if !has_detail(value, max_len) {
            return Err(reason);
        }
    }
    let supplied_content: String = prior_content.chars().take(700).collect();
    if !grounded_recall_text(&supplied_content, text) {
        return Err("rejected_ungrounded_text");
    }
    if !grounded_recall_text(activity, current_evidence) {
        return Err("rejected_ungrounded_current_evidence");
    }
    Ok((text, why_now))
}

fn memory_indexing_state(status: &str, reprocessed: bool) -> &'static str {
    if matches!(
        status,
        "done" | "completed" | "indexed" | "ready" | "success"
    ) {
        "indexed"
    } else if status == "failed" {
        "failed"
    } else if reprocessed {
        "reprocessed"
    } else {
        "pending"
    }
}

async fn reprocess_failed_document(
    sm: &SuperMemory,
    document_id: &str,
    payload: serde_json::Value,
) -> &'static str {
    match sm.reprocess_document(document_id, payload).await {
        Ok(receipt) => memory_indexing_state(&receipt.indexing_status, true),
        // The document was already accepted. A reprocessing transport failure
        // is not an upload failure and must not take recall offline.
        Err(_) => "failed",
    }
}

fn clean_model_text(text: &str, max_chars: usize) -> String {
    let mut seen = std::collections::BTreeSet::new();
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !crate::memory::SECRET.is_match(line))
        .filter(|line| seen.insert((*line).to_string()))
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(max_chars)
        .collect()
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
            last_ocr: Mutex::new(None),
            browser,
            changes: tokio::sync::watch::channel(()).0,
            widget: Mutex::new(WidgetState {
                capturing: false,
                offline: false,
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
            last_frame: Mutex::new(String::new()),
            current_since: Mutex::new(None),
            last_cloud_check: Mutex::new(String::new()),
            context_revision: std::sync::atomic::AtomicU64::new(0),
            last_episode: Mutex::new(None),
            last_retrieved: Mutex::new(vec![]),
            profile: Mutex::new(None),
            pending_candidates: Mutex::new(vec![]),
            now_app: Mutex::new(String::new()),
            now_title: Mutex::new(String::new()),
            last_capture_at: Mutex::new(String::new()),
            ui_wake: tokio::sync::Notify::new(),
            recall_lock: tokio::sync::Mutex::new(()),
            cloud_write_lock: tokio::sync::Mutex::new(()),
            #[cfg(test)]
            replay_supermemory_url: Mutex::new(None),
            #[cfg(test)]
            last_recall_rejection: Mutex::new(None),
            capture_note: Mutex::new("waiting for first window".into()),
        }
    }

    pub fn reset_capture(&self) {
        self.changes.send_replace(());
        self.browser.lock().unwrap().reset(self.store.capturing());
        *self.builder.lock().unwrap() = EpisodeBuilder::new();
        *self.last_ocr.lock().unwrap() = None;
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

    fn record_recall_reason(&self, reason: &'static str) {
        // Reason codes are deliberately static: never log model, screen or memory text.
        eprintln!("Recall decision: {reason}");
        #[cfg(test)]
        {
            *self.last_recall_rejection.lock().unwrap() = Some(reason);
        }
    }

    fn leave_context(&self) {
        let old_focus = std::mem::take(&mut *self.focus.lock().unwrap());
        self.last_frame.lock().unwrap().clear();
        let old_episode = self.last_episode.lock().unwrap().take();
        if !old_focus.is_empty() || old_episode.is_some() {
            self.context_revision.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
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
        // Historical indexing and graph backfill are retired. Only observations
        // tagged with the active collection enter processing or recall.
        let denylist = self.store.denylist();
        let frame = self.browser.lock().unwrap().latest.take();
        let Some((app, title, hwnd)) = foreground_window() else {
            return self.skip_capture("", "no foreground window");
        };
        if Self::is_self_window(&app, &title) {
            return None;
        }
        if app.starts_with("pid-")
            || crate::filter::denylist_hit(&denylist, &app, None)
            || crate::filter::is_protected_app(&app)
        {
            return self.skip_capture(&app, "Skipped window");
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
        if is_window_protected(hwnd) {
            return self.skip_capture(&app, "Skipped protected window");
        }
        if browser_process(&app) {
            return self.capture_browser_tick(app, title, hwnd, frame, &denylist, generation);
        }
        self.capture_native_tick(app, title, hwnd, &denylist, generation)
    }

    fn skip_capture(&self, app: &str, reason: &str) -> Option<Episode> {
        // Clear pending context and queued episodes so a skipped private or
        // denied surface cannot be flushed or reused later.
        let mut builder = self.builder.lock().unwrap();
        self.leave_context();
        *builder = EpisodeBuilder::new();
        *self.last_ocr.lock().unwrap() = None;
        self.note(app, "", reason);
        None
    }

    // Stable image-only pages need a second observation to close an episode.
    // A perceptual match alone is insufficient: small text changes can collide.
    fn read_ocr_frame(
        &self,
        hwnd: isize,
        scope: (&str, &str, Option<&str>),
        bytes: &[u8],
        phash: u64,
        recognize: impl FnOnce(&[u8]) -> Option<String>,
    ) -> Option<String> {
        use sha2::{Digest, Sha256};
        let scope = crate::episodes::hash_text(&format!("{scope:?}"));
        let mut cache = self.last_ocr.lock().unwrap();
        if let Some(prev) = cache.as_ref() {
            if prev.hwnd == hwnd && prev.scope == scope
                && !meaningful_frame_change(Some(prev.phash), phash, 8)
                && prev.digest == <[u8; 32]>::from(Sha256::digest(bytes))
            {
                return Some(prev.text.clone());
            }
        }
        *cache = None;
        drop(cache);
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| recognize(bytes)))
            .ok().flatten()
    }

    // Cache only observations accepted after the foreground and privacy recheck.
    fn push_verified_obs(&self, hwnd: isize, obs: crate::domain::Observation, generation: tokio::sync::watch::Receiver<()>) -> Option<Episode> {
        use sha2::{Digest, Sha256};
        let mut cache = self.last_ocr.lock().unwrap();
        if generation.has_changed().unwrap_or(true) || !self.store.capturing() {
            return None;
        }
        *cache = match (&obs.ocr_text, &obs.screenshot_png, obs.perceptual_hash) {
            (Some(text), Some(bytes), Some(phash)) => Some(OcrFrame {
                hwnd,
                scope: crate::episodes::hash_text(&format!("{:?}", (&obs.app, &obs.window_title, obs.url.as_deref()))),
                digest: Sha256::digest(bytes).into(),
                phash,
                text: text.clone(),
            }),
            _ => None,
        };
        drop(cache);
        self.push_obs(obs, generation)
    }

    fn capture_browser_tick(
        &self,
        app: String,
        title: String,
        hwnd: isize,
        frame: Option<BrowserFrameIn>,
        denylist: &[String],
        generation: tokio::sync::watch::Receiver<()>,
    ) -> Option<Episode> {
        if is_native_browser(&app) {
            let protected = is_window_protected(hwnd);
            let id_before = std::panic::catch_unwind(|| uia_browser_identity(hwnd))
                .unwrap_or_default();
            // Verify active site and private status BEFORE extracting page text
            // or running OCR.
            let verified = match verify_browser_identity(
                &app, hwnd, &title, &id_before, denylist, protected,
            ) {
                Ok(v) => v,
                Err(skip) => return self.skip_capture(&app, skip.reason()),
            };

            // Optional companion frame: only usable when it matches the
            // verified active page (including explicit normal privacy), and
            // rechecked against the live foreground window before storing.
            let companion_obs = frame
                .filter(|f| {
                    frame_matches_verified(f.url.as_deref(), f.title.as_deref(), f.private, &verified)
                })
                .and_then(|f| observation_from_browser(f, denylist))
                .filter(|obs| !obs.visible_text.trim().is_empty());
            if let Some(obs) = companion_obs {
                let Some((cur_app, cur_title, cur_hwnd)) = foreground_window() else {
                    return self.skip_capture(&app, BrowserSkip::NotForeground.reason());
                };
                if cur_hwnd != hwnd || !cur_app.eq_ignore_ascii_case(&app) {
                    return self.skip_capture(&app, BrowserSkip::NotForeground.reason());
                }
                if foreground_probe().map(|p| p.0) != Some(hwnd) {
                    return self.skip_capture(&app, BrowserSkip::NotForeground.reason());
                }
                let after_protected = is_window_protected(hwnd);
                let after_id =
                    std::panic::catch_unwind(|| uia_browser_identity(hwnd))
                        .unwrap_or_default();
                if let Err(skip) = revalidate_browser_identity(
                    &verified,
                    &app,
                    hwnd,
                    &cur_title,
                    &after_id,
                    denylist,
                    after_protected,
                ) {
                    return self.skip_capture(&app, skip.reason());
                }
                self.note(
                    &app,
                    &obs.window_title,
                    &format!("browser - {} chars", obs.visible_text.chars().count()),
                );
                return self.push_verified_obs(hwnd, obs, generation);
            }

            // Extension-free native path: visible document text through UIA,
            // with local OCR only for thin, changed, permitted content regions.
            let content = std::panic::catch_unwind(|| uia_browser_content(hwnd))
                .unwrap_or_default();
            // Fail closed: never OCR the whole client area or an unverified
            // viewport when the content probe is incomplete/missing.
            let Some(content_rect) = content.ocr_region() else {
                return self.skip_capture(&app, BrowserSkip::Unidentified.reason());
            };
            if content_rect != verified.document_rect {
                return self.skip_capture(&app, BrowserSkip::Changed.reason());
            }
            let prepared = prepare_browser_content(&content);
            let mut ocr = None;
            let mut png = None;
            let mut phash = None;
            if prepared.is_thin() {
                if let Some(bytes) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    capture_foreground_png_region(
                        hwnd,
                        Some(content_rect),
                        &content.sensitive_rects,
                    )
                }))
                .ok()
                .flatten()
                {
                    if let Some(h) = perceptual_hash_png(&bytes) {
                        ocr = self.read_ocr_frame(hwnd, (&app, &title, Some(&verified.url)), &bytes, h, ocr_png);
                        png = Some(bytes);
                        phash = Some(h);
                    }
                }
            }
            // Re-read the foreground window and recheck identity after
            // extraction/OCR: discard results from a tab or window switch.
            let Some((cur_app, cur_title, cur_hwnd)) = foreground_window() else {
                return self.skip_capture(&app, BrowserSkip::NotForeground.reason());
            };
            if cur_hwnd != hwnd || !cur_app.eq_ignore_ascii_case(&app) {
                return self.skip_capture(&app, BrowserSkip::NotForeground.reason());
            }
            if foreground_probe().map(|p| p.0) != Some(hwnd) {
                return self.skip_capture(&app, BrowserSkip::NotForeground.reason());
            }
            let after_protected = is_window_protected(hwnd);
            let after_id = std::panic::catch_unwind(|| uia_browser_identity(hwnd))
                .unwrap_or_default();
            if let Err(skip) = revalidate_browser_identity(
                &verified,
                &app,
                hwnd,
                &cur_title,
                &after_id,
                denylist,
                after_protected,
            ) {
                return self.skip_capture(&app, skip.reason());
            }
            let Some(obs) = build_browser_observation(
                &verified, &prepared, ocr, png, phash,
            ) else {
                return self.skip_capture(&app, BrowserSkip::Empty.reason());
            };
            self.note(
                &app,
                &obs.window_title,
                &format!("browser - {} chars", obs.visible_text.chars().count()),
            );
            return self.push_verified_obs(hwnd, obs, generation);
        }

        // Non-Chrome/Edge browsers keep the optional companion path, but only
        // accept ordinary http(s) frames with explicit normal privacy matching
        // the live foreground window title, and never flush a previous page.
        let Some(f) = frame else {
            return self.skip_capture(&app, BrowserSkip::Unidentified.reason());
        };
        let title_matches = f
            .title
            .as_deref()
            .is_some_and(|ft| window_title_matches(&app, ft, &title));
        let obs = if !title_is_private(&title)
            && f.private == Some(false)
            && !f.title.as_deref().is_some_and(title_is_private)
            && title_matches
        {
            observation_from_browser(f, denylist)
        } else {
            None
        };
        let Some(obs) = obs else {
            return self.skip_capture(&app, BrowserSkip::Unidentified.reason());
        };
        if obs.visible_text.trim().is_empty() {
            return self.skip_capture(&app, BrowserSkip::Empty.reason());
        }
        let Some((cur_app, cur_title, cur_hwnd)) = foreground_window() else {
            return self.skip_capture(&app, BrowserSkip::NotForeground.reason());
        };
        if cur_hwnd != hwnd
            || !cur_app.eq_ignore_ascii_case(&app)
            || title_is_private(&cur_title)
            || !window_title_matches(&app, &obs.window_title, &cur_title)
        {
            return self.skip_capture(&app, BrowserSkip::NotForeground.reason());
        }
        if foreground_probe().map(|p| p.0) != Some(hwnd) {
            return self.skip_capture(&app, BrowserSkip::NotForeground.reason());
        }
        self.note(
            &app,
            &obs.window_title,
            &format!("browser - {} chars", obs.visible_text.chars().count()),
        );
        self.push_verified_obs(hwnd, obs, generation)
    }

    fn capture_native_tick(
        &self,
        app: String,
        title: String,
        hwnd: isize,
        denylist: &[String],
        generation: tokio::sync::watch::Receiver<()>,
    ) -> Option<Episode> {
        let probe = std::panic::catch_unwind(|| uia_window_probe(hwnd)).unwrap_or_default();
        if !probe.complete {
            return self.skip_capture(&app, "Skipped incomplete accessibility probe");
        }
        let prepared = probe.prepare_text();
        let mut ocr = None;
        let mut png = None;
        let mut phash = None;
        if prepared.is_thin() {
            if let Some(bytes) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                capture_foreground_png_region(hwnd, probe.document_rect, &probe.sensitive_rects)
            }))
            .ok()
            .flatten()
            {
                if let Some(h) = perceptual_hash_png(&bytes) {
                    ocr = self.read_ocr_frame(hwnd, (&app, &title, None), &bytes, h, ocr_png);
                    png = Some(bytes);
                    phash = Some(h);
                }
            }
        }
        if foreground_window().as_ref() != Some(&(app.clone(), title.clone(), hwnd))
            || is_window_protected(hwnd)
        {
            return self.skip_capture(&app, "Discarded capture after window changed");
        }
        let Some(obs) = observation_from_native(
            app.clone(),
            title.clone(),
            prepared.text,
            prepared.headings,
            ocr,
            png,
            phash,
            denylist,
        ) else {
            self.note(&app, &title, "empty observation");
            return None;
        };
        if obs.visible_text.trim().is_empty() {
            return self.skip_capture(&app, "No readable text");
        }
        self.note(
            &obs.app,
            &obs.window_title,
            &format!("{} chars from window", obs.visible_text.chars().count()),
        );
        self.push_verified_obs(hwnd, obs, generation)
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
        }
        let frame = obs.visible_text.clone();
        let surface = (obs.app.clone(), obs.window_title.clone(), obs.url.clone());
        let change = frame_change(&self.last_frame.lock().unwrap(), &frame);
        // A ticking clock or a small edit is still the same activity.
        if change == FrameChange::Major {
            *self.last_frame.lock().unwrap() = frame.clone();
            self.context_revision.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            *self.last_episode.lock().unwrap() = None;
            self.widget.lock().unwrap().suggestion = None;
            self.ui_wake.notify_one();
        }
        if let Some(ep) = b.ingest(obs, now) {
            // An episode closed by a size or time limit still describes this screen.
            // Any other closed screen is evidence, not the user's current task.
            let still_here = (&ep.app, &ep.window_title, &ep.url) == (&surface.0, &surface.1, &surface.2)
                && self.last_episode.lock().unwrap().is_none()
                && (change != FrameChange::Major || ep.text.contains(&frame));
            return self.persist(ep, still_here, now);
        }
        let has_current = self.last_episode.lock().unwrap().is_some();
        // Do not store another copy each time a number ticks. The builder keeps
        // the latest reading and still saves it when the user leaves the screen.
        if has_current
            && change == FrameChange::Numbers
            && self.current_since.lock().unwrap()
                .is_some_and(|since| now - since < chrono::Duration::minutes(5))
        {
            return None;
        }
        let mut closed = b.flush_if_stable(now);
        if closed.is_none() && !has_current {
            closed = b.flush_if_open_for(now, chrono::Duration::seconds(20));
        }
        let ep = closed?;
        *self.last_frame.lock().unwrap() = frame;
        self.persist(ep, true, now)
    }

    fn persist(&self, ep: Episode, current: bool, now: DateTime<Utc>) -> Option<Episode> {
        if !self.store.capturing() {return None;}
        if current && self.last_episode.lock().unwrap().as_ref()
            .is_some_and(|last| last.content_hash == ep.content_hash)
        {
            return None;
        }
        let ep = match self.store.active_episode_by_hash(&ep.content_hash) {
            Some(existing) => existing,
            None if self.store.active_episode_exists_hash(&ep.content_hash) => return None,
            None => {
                if self.store.insert_episode(&ep).is_err() {
                    self.report("Could not encrypt or save captured activity.");
                    return None;
                }
                ep
            }
        };
        if current {
            self.context_revision.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            *self.last_episode.lock().unwrap() = Some(ep.clone());
            *self.current_since.lock().unwrap() = Some(now);
            let mut widget = self.widget.lock().unwrap();
            widget.suggestion = None;
            widget.recall = None;
            drop(widget);
            self.ui_wake.notify_one();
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

    pub(crate) fn custom_model_key_for(&self, url: &str) -> Option<String> {
        let storage_key = crate::custom_model_key_name(url).ok()?;
        self.store
            .get_kv(&storage_key)
            .ok()
            .flatten()
            .and_then(|s| unprotect_text(&s).ok())
    }

    pub fn save_custom_model_key(&self, url: &str, raw: &str) -> Result<(), String> {
        let storage_key = crate::custom_model_key_name(url)?;
        let enc = protect_text(raw)?;
        self.store.set_kv(&storage_key, &enc).map_err(|e| e.to_string())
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

    #[cfg(test)]
    pub(crate) fn chain(&self) -> ProviderChain {
        self.chain_at(Utc::now())
    }

    fn chain_at(&self, now: DateTime<Utc>) -> ProviderChain {
        let cfg = self.store.load_config();
        let mut providers = vec![];
        let mut quotas = vec![];
        let day = now.format("%Y-%m-%d").to_string();
        if !cfg.custom_model_url.trim().is_empty() && !cfg.custom_model_id.trim().is_empty() {
            let key = self
                .custom_model_key_for(&cfg.custom_model_url)
                .filter(|s| !s.is_empty());
            let provider = key.and_then(|key| {
                crate::custom_model_provider(
                    &cfg.custom_model_url,
                    cfg.custom_model_id.clone(),
                    &key,
                )
                .ok()
            });
            let Some(provider) = provider else {
                self.report(
                    "Enter the custom model key and check the custom model URL. Activity remains queued locally; no other model provider will be used.",
                );
                return ProviderChain { providers, quotas };
            };
            providers.push(provider);
            let (n, ex) = self.store.quota_get("custom", &day);
            quotas.push(Quota::new("custom", &day, n, ex));
            return ProviderChain { providers, quotas };
        }
        let (zen_key, gemini_key, _) = self.keys();
        let openrouter_key = self.openrouter_key();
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

    fn supermemory(&self, key: &str, collection: &str) -> SuperMemory {
        #[allow(unused_mut)] // Mutable only when tests inject a loopback endpoint.
        let mut service = SuperMemory::new(key, collection);
        #[cfg(test)]
        if let Some(url) = self.replay_supermemory_url.lock().unwrap().clone() {
            service.base_url = url;
        }
        service
    }

    pub async fn summarize_and_ingest(&self) {
        self.summarize_and_ingest_at(Utc::now()).await;
    }

    async fn summarize_and_ingest_at(&self, now: DateTime<Utc>) {
        let mut pending = match self.store.pending_eligible_episodes(6, Some(now)) {
            Ok(episodes) => episodes,
            Err(_) => {
                self.recall_unavailable(now);
                self.report("Could not load queued activity.");
                return;
            }
        };
        for ep in &mut pending {
            ep.text = clean_model_text(&ep.text, 2200);
        }
        let mut chain = self.chain_at(now);
        if !pending.is_empty() && !chain.providers.is_empty() && !self.store.cooling("summary/retry", now) {
            let known_tasks = self.store.tasks_for_extraction(now).unwrap_or_default();
            match chain.summarize(&pending, &known_tasks, now).await {
                Ok(summaries) => {
                    // Back off only the episodes that failed validation or were omitted.
                    let failed = pending
                        .iter()
                        .map(|ep| ep.id.clone())
                        .filter(|id| !summaries.iter().any(|(done, _)| done == id))
                        .collect::<Vec<_>>();
                    if !failed.is_empty() {
                        self.store.note_processing_failure(&failed, now);
                        self.report("Some activity could not be verified. It remains local for retry.");
                    }
                    for (id, sum) in summaries {
                        if !pending.iter().any(|ep| ep.id == id) {
                            continue;
                        }
                        if self.store.update_summary(&id, &sum).is_err() {
                            self.report("Could not save the structured memory. Retrying later.");
                            continue;
                        }
                        for task in &sum.tasks {
                            let _capture = self.builder.lock().unwrap();
                            if self.store.apply_extracted_task(task, &id, now).is_err() {
                                self.report("Could not save an extracted task.");
                            }
                        }
                        if let Some(current) = self.last_episode.lock().unwrap().as_mut()
                            .filter(|episode| episode.id == id)
                        {
                            current.summary = Some(sum.clone());
                        }
                        for c in sum.durable_candidates {
                            if c.confidence >= 0.8 {
                                self.pending_candidates.lock().unwrap().push(c);
                            }
                        }
                    }
                }
                Err(e) => {
                    if e.status == 0 || e.status >= 500 {
                        self.recall_unavailable(now);
                    }
                    self.store.note_processing_failure(
                        &pending.iter().map(|ep| ep.id.clone()).collect::<Vec<_>>(),
                        now,
                    );
                    let _ = self.store.snooze_topic(
                        "summary/retry",
                        now,
                        chrono::Duration::seconds(90),
                    );
                    if e.status == 401 {
                        self.report("Model API key rejected. Replace it under API keys.");
                    } else {
                        self.report(&format!(
                            "Extraction failed (status {}). Activity remains local for retry.",
                            e.status
                        ));
                    }
                }
            }
        }
        self.persist_quotas(&chain);

        let cfg = self.store.load_config();
        let collection = self.store.active_collection_id();
        let Some(sm_key) = self.keys().2.filter(|key| !key.is_empty()) else {
            return;
        };
        if !self.graph_enabled() {
            return;
        }
        let _cloud_write = self.cloud_write_lock.lock().await;
        let sm = self.supermemory(&sm_key, &collection);
        let month = now.format("%Y-%m").to_string();
        for ep in self.store.pending_ingest_at(now).into_iter().take(6) {
            let Some(payload) = SuperMemory::episode_payload(&ep, &collection) else {
                continue;
            };
            let cost = SuperMemory::token_cost(&payload);
            if self.store.sm_usage(&month).1 + cost.usd > cfg.sm_monthly_usd {
                *self.graph_sync.lock().unwrap() = "Monthly estimate reached. Structured memories remain local.".into();
                break;
            }
            match sm.add_with_receipt(payload.clone()).await {
                Ok(receipt) => {
                    let document_id = format!("memory:{}", ep.id);
                    let state = memory_indexing_state(&receipt.indexing_status, false);
                    if self
                        .store
                        .mark_memory_upload_with_indexing(&ep.id, &document_id, state)
                        .and_then(|_| self.store.add_sm_tokens(&month, cost.tokens, cost.usd))
                        .is_err()
                    {
                        self.report("Could not record the structured upload.");
                        continue;
                    }
                    if state == "failed" {
                        // Persist consumption of the sole reprocessing attempt before
                        // doing network work, so a crash cannot create a retry loop.
                        if self.store.set_memory_indexing(&ep.id, "reprocessed").is_err() {
                            continue;
                        }
                        let state = reprocess_failed_document(&sm, &document_id, payload).await;
                        let _ = self.store.set_memory_indexing(&ep.id, state);
                    }
                }
                Err(_) => {
                    self.recall_unavailable(now);
                    let _ = self.store.note_memory_upload_failure_at(&ep.id, now);
                    *self.graph_sync.lock().unwrap() = "Upload unavailable. Structured memory remains local.".into();
                    break;
                }
            }
        }
        for (episode_id, document_id, reprocessed) in
            self.store.pending_memory_indexing().unwrap_or_default()
        {
            match sm.document_status(&document_id).await {
                Ok(Some(receipt)) => {
                    let state = memory_indexing_state(&receipt.indexing_status, reprocessed);
                    if state == "failed" && !reprocessed {
                        let payload = self.store.active_episode_by_id(&episode_id).and_then(|ep| {
                            SuperMemory::episode_payload(&ep, &collection)
                        });
                        let Some(payload) = payload else {
                            let _ = self.store.set_memory_indexing(&episode_id, "failed");
                            continue;
                        };
                        if self
                            .store
                            .set_memory_indexing(&episode_id, "reprocessed")
                            .is_err()
                        {
                            continue;
                        }
                        let state = reprocess_failed_document(&sm, &document_id, payload).await;
                        let _ = self.store.set_memory_indexing(&episode_id, state);
                    } else {
                        let _ = self.store.set_memory_indexing(&episode_id, state);
                    }
                }
                Ok(None) => {
                    // An accepted document can disappear only through an explicit
                    // remote deletion; keep the local structured memory queued.
                    let _ = self.store.note_memory_upload_failure_at(&episode_id, now);
                }
                Err(_) => {
                    self.recall_unavailable(now);
                    break;
                }
            }
        }
    }

    pub(crate) fn recall_unavailable(&self, now: DateTime<Utc>) {
        self.context_revision.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.last_cloud_check.lock().unwrap().clear();
        let _ = self.store.snooze_topic("recall/retry", now, chrono::Duration::minutes(1));
        let mut widget = self.widget.lock().unwrap();
        widget.offline = true;
        widget.suggestion = None;
        drop(widget);
        self.ui_wake.notify_one();
    }

    fn recall_online(&self) {
        let mut widget = self.widget.lock().unwrap();
        widget.offline = false;
        drop(widget);
        self.ui_wake.notify_one();
    }

    pub async fn recommend_for_latest(&self) {
        self.recommend_for_latest_at(Utc::now(), false).await;
    }

    async fn recommend_for_latest_at(&self, now: DateTime<Utc>, task_check_only: bool) {
        let Ok(_recall) = self.recall_lock.try_lock() else {
            self.record_recall_reason("recall_busy");
            return;
        };
        if !self.store.capturing() {
            self.record_recall_reason("capture_paused");
            return;
        }
        if self.store.cooling("recall/retry", now) {
            self.record_recall_reason("recall_cooling");
            return;
        }
        if self.store.cooling("all", now) {
            self.record_recall_reason("global_cooling");
            return;
        }
        let started = std::time::Instant::now();
        let foreground = crate::sources::foreground_probe().map(|probe| probe.0);
        let (context_revision, ep) = {
            let _capture = self.builder.lock().unwrap();
            if self.focus.lock().unwrap().is_empty() {
                self.record_recall_reason("no_verified_surface");
                return;
            }
            (
                self.context_revision.load(std::sync::atomic::Ordering::Relaxed),
                self.last_episode.lock().unwrap().clone(),
            )
        };
        let mut due = self.store.due_tasks_with_revisions(now).unwrap_or_default();
        if self.widget.lock().unwrap().offline
            && self.store.pending_task_evidence().unwrap_or(true)
        {
            self.record_recall_reason("offline_pending_task_evidence");
            return;
        }
        due.retain(|(task, _)| {
            !crate::memory::SECRET.is_match(&task.text)
                && !self.store.cooling(&format!("task/{}", task.id), now)
        });
        let due_tasks = due.iter().map(|(task, _)| task.clone()).collect::<Vec<_>>();
        let activity = ep.as_ref().and_then(|episode| {
            episode
                .summary
                .as_ref()
                .and_then(|summary| summary.search_description.as_deref())
                .filter(|description| !description.trim().is_empty())
        });
        let current_id = ep.as_ref().map(|episode| episode.id.as_str());
        let check_key = format!(
            "{context_revision}:{}",
            current_id.unwrap_or("")
        );
        let search_activity = activity.filter(|_| {
            !task_check_only && *self.last_cloud_check.lock().unwrap() != check_key
        });
        if due.is_empty() && search_activity.is_none() {
            self.record_recall_reason("no_recall_work");
            return;
        }

        // Recall has its own daily allowance. Background extraction must not use it.
        let day = now.format("%Y-%m-%d").to_string();
        let budget = self.store.load_config().judge_daily_budget;
        let used = self.store.quota_get(RECALL_METER, &day).0;
        if !Quota::new(RECALL_METER, &day, used, false).allow(now, Some(budget)) {
            self.record_recall_reason("recall_budget_reached");
            return;
        }

        let contextual = if search_activity.is_some() {
            self.store.open_tasks_with_revisions(now).unwrap_or_default()
                .into_iter()
                .filter(|(task, _)| {
                    !crate::memory::SECRET.is_match(&task.text)
                        && !due.iter().any(|(due, _)| due.id == task.id)
                        && !self.store.cooling(&format!("task/{}", task.id), now)
                })
                .take(8)
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let contextual_tasks = contextual.iter().map(|(task, _)| task.clone()).collect::<Vec<_>>();
        let mut retrieved = Vec::new();
        if !self.graph_enabled() {
            self.record_recall_reason("graph_disabled");
            return;
        }
        let Some(sm_key) = self.keys().2.filter(|key| !key.is_empty()) else {
            self.record_recall_reason("missing_supermemory_key");
            return;
        };
        if let Some(description) = search_activity {
            let collection = self.store.active_collection_id();
            let current_source = current_id.map(|id| format!("memory:{id}"));
            let sm = self.supermemory(&sm_key, &collection);
            match sm.search(description).await {
                Ok(results) => {
                    retrieved = results.into_iter()
                        .filter(|memory| memory.custom_id != current_source && self.recall_source_allowed(memory))
                        .take(8)
                        .collect();
                }
                Err(_) => {
                    self.recall_unavailable(now);
                    *self.graph_search.lock().unwrap() =
                        "Recall unavailable. Reminders paused until services return.".into();
                    self.record_recall_reason("memory_search_failed");
                    return;
                }
            }
        }
        if self.context_revision.load(std::sync::atomic::Ordering::Relaxed) != context_revision {
            self.record_recall_reason("context_changed_before_decision");
            return;
        }
        if search_activity.is_some() {
            self.widget.lock().unwrap().retrieved_count = retrieved.len();
            *self.last_retrieved.lock().unwrap() = retrieved.clone();
        }
        if retrieved.is_empty() && due.is_empty() && contextual.is_empty() {
            *self.last_cloud_check.lock().unwrap() = check_key;
            self.record_recall_reason("no_recall_candidates");
            return;
        }
        let recent = self.store.recent_suggestion_texts(8);
        let mut chain = self.chain_at(now);
        if chain.providers.is_empty() {
            self.record_recall_reason("no_model_provider");
            return;
        }
        let prompt = crate::models::schema::recall_prompt(now, activity, &retrieved, &due_tasks, &contextual_tasks);
        let _ = self.store.quota_set(RECALL_METER, &day, used + 1, false);
        let result = chain
            .complete(
                vec![crate::models::ChatMessage {
                    role: "user".into(),
                    content: prompt,
                }],
                now,
            )
            .await;
        self.persist_quotas(&chain);
        let now = now + chrono::Duration::from_std(started.elapsed()).unwrap_or_default();
        let raw = match result {
            Ok(raw) => raw,
            Err(error) => {
                self.recall_unavailable(now);
                self.record_recall_reason(match error.status {
                    0 | 408 => "model_transport_failed",
                    401 | 403 => "model_auth_failed",
                    429 => "model_rate_limited",
                    500..=599 => "model_service_failed",
                    _ => "model_request_failed",
                });
                return;
            }
        };
        let decision = match crate::models::schema::parse_recall_decision(&raw) {
            Ok(decision) => decision,
            Err(_) => {
                self.recall_unavailable(now);
                self.record_recall_reason(if raw.trim().is_empty() {
                    "model_response_empty"
                } else {
                    "model_response_invalid"
                });
                return;
            }
        };
        let _capture = self.builder.lock().unwrap();
        if foreground != crate::sources::foreground_probe().map(|probe| probe.0) {
            self.record_recall_reason("foreground_changed");
            return;
        }
        if self.focus.lock().unwrap().is_empty() {
            self.record_recall_reason("no_verified_surface");
            return;
        }
        if self.context_revision.load(std::sync::atomic::Ordering::Relaxed) != context_revision {
            self.record_recall_reason("context_changed_before_display");
            return;
        }
        if !self.store.capturing() {
            self.record_recall_reason("capture_paused");
            return;
        }
        if self.store.cooling("all", now) {
            self.record_recall_reason("global_cooling");
            return;
        }
        self.recall_online();
        if search_activity.is_some() {
            *self.last_cloud_check.lock().unwrap() = check_key;
        }
        let mut rejection = None;
        if decision.candidate_id.is_some() && decision.task_id.is_some() {
            rejection = Some("rejected_ambiguous_target");
        } else if let Some(task_id) = decision.task_id.as_deref() {
            if decision.confidence < 0.75 {
                rejection = Some("rejected_low_confidence");
            } else if let Some((task, revision)) = due.iter().find(|(task, _)| task.id == task_id) {
                match decision.why_now.as_deref().map(str::trim) {
                    None | Some("") => rejection = Some("rejected_missing_why_now"),
                    Some(why_now)
                        if why_now.chars().count() > 500
                            || crate::memory::SECRET.is_match(why_now) =>
                    {
                        rejection = Some("rejected_invalid_why_now");
                    }
                    Some(why_now) => {
                        self.present_task_at(task, *revision, why_now.to_owned(), now);
                    }
                }
            } else if let Some((task, revision, activity)) = search_activity.and_then(|activity| {
                contextual
                    .iter()
                    .find(|(task, _)| task.id == task_id)
                    .map(|(task, revision)| (task, revision, activity))
            }) {
                use crate::models::schema::RecallUtility;
                let visible_text = ep.as_ref().map(|episode| episode.text.as_str()).unwrap_or_default();
                match contextual_recall_detail(&decision, activity, visible_text, &task.text) {
                    Ok((_, why_now))
                        if matches!(
                            decision.utility.as_ref(),
                            Some(
                                RecallUtility::ResumeUnfinishedWork
                                    | RecallUtility::ActOnPriorCommitment
                            )
                        ) =>
                    {
                        self.present_task_at(task, *revision, why_now.to_owned(), now);
                    }
                    Ok(_) => rejection = Some("rejected_invalid_task_utility"),
                    Err(reason) => rejection = Some(reason),
                }
            } else {
                rejection = Some("rejected_unknown_task");
            }
        }
        for (task, revision) in &due {
            let shown = rejection.is_none() && decision.task_id.as_deref() == Some(task.id.as_str());
            let _ = self.store.note_task_check(&task.id, *revision, shown, now);
        }
        if let Some(reason) = rejection {
            self.record_recall_reason(reason);
            return;
        }
        if decision.task_id.is_some() {
            return;
        }
        let Some(memory_id) = decision.candidate_id.as_deref() else {
            self.record_recall_reason("model_chose_silence");
            return;
        };
        let Some(memory) = retrieved.iter().find(|memory| {
            memory.id == memory_id && self.recall_source_allowed(memory)
        }) else {
            self.record_recall_reason("rejected_unknown_memory");
            return;
        };
        let Some((activity, episode)) = activity.zip(ep.as_ref()) else {
            self.record_recall_reason("rejected_missing_activity");
            return;
        };
        let (text, why_now) = match contextual_recall_detail(
            &decision,
            activity,
            &episode.text,
            &memory.content,
        ) {
            Ok(detail) => detail,
            Err(reason) => {
                self.record_recall_reason(reason);
                return;
            }
        };
        if !crate::recommend::novelty_ok(text, &recent)
            || self.store.wrong_votes(&memory.id) >= crate::domain::WRONG_VOTES_TO_SUPPRESS
        {
            self.record_recall_reason("memory_novelty_or_feedback_suppressed");
            return;
        }
        let vis = crate::domain::VisibleSuggestion {
            source_id: memory.custom_id.clone(),
            source_label: Some("Earlier structured memory".into()),
            text: text.into(),
            why_now: why_now.into(),
            source_date: memory.captured_at.clone(),
            memory_id: memory.id.clone(),
            judged: true,
            open_url: None,
            copy_value: None,
            task_id: None,
        };
        if let Some(id) = current_id {
            self.present_graph_at(id, vis, now);
        } else {
            self.record_recall_reason("missing_current_episode");
        }
    }

    fn recall_source_allowed(&self, memory: &crate::domain::RetrievedMemory) -> bool {
        memory.custom_id.as_deref()
            .and_then(|source| source.strip_prefix("memory:"))
            .and_then(|id| self.store.active_episode_by_id(id))
            .is_some_and(|episode| {
                episode.summary.is_some() && crate::graph::eligible(&episode, &self.store.denylist())
            })
    }

    fn activity_current(&self, id: &str) -> bool {
        self.store.capturing()
            && self
                .last_episode
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|ep| ep.id == id)
    }

    fn graph_current(&self, id: &str) -> bool {
        self.graph_enabled() && self.activity_current(id)
    }

    fn still_current(&self, id: &str) -> bool {
        self.graph_current(id) && self.widget.lock().unwrap().recall.is_none()
    }

    fn present_graph_at(
        &self,
        id: &str,
        vis: crate::domain::VisibleSuggestion,
        now: DateTime<Utc>,
    ) {
        if !self.still_current(id) {
            self.record_recall_reason("graph_display_context_changed");
            return;
        }
        if self.store.cooling(&format!("graph/{}", vis.memory_id), now)
            || self.store.cooling("all", now)
        {
            self.record_recall_reason("graph_display_cooling");
            return;
        }
        if crate::memory::SECRET.is_match(&vis.text)
            || crate::memory::SECRET.is_match(&vis.why_now)
            || vis.text.trim().is_empty()
        {
            self.record_recall_reason("rejected_invalid_card_text");
            return;
        }
        let allowed = self
            .last_retrieved
            .lock()
            .unwrap()
            .iter()
            .any(|memory| memory.id == vis.memory_id);
        if !allowed {
            self.record_recall_reason("rejected_unverified_memory");
            return;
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

    fn present_task_at(
        &self,
        task: &crate::domain::TrackedTask,
        revision: i64,
        why_now: String,
        now: DateTime<Utc>,
    ) {
        let current = self.store.task_with_revision(&task.id).ok().flatten();
        if !self.store.capturing() {
            self.record_recall_reason("capture_paused");
            return;
        }
        if self.store.cooling("all", now)
            || self.store.cooling(&format!("task/{}", task.id), now)
        {
            self.record_recall_reason("task_display_cooling");
            return;
        }
        if why_now.trim().is_empty()
            || why_now.chars().count() > 500
            || crate::memory::SECRET.is_match(&why_now)
        {
            self.record_recall_reason("rejected_invalid_why_now");
            return;
        }
        if current.as_ref().is_none_or(|(current, current_revision)| {
            *current_revision != revision
                || current.status != "open"
                || current.due_at.as_deref().is_some_and(|due| {
                    crate::storage::task_expired(due, &now)
                })
                || current.snoozed_until.as_deref().is_some_and(|until| {
                    !crate::storage::time_not_after(until, &now)
                })
        }) {
            self.record_recall_reason("task_state_changed_before_display");
            return;
        }
        let vis = crate::domain::VisibleSuggestion {
            source_id: Some(task.evidence_id.clone()),
            source_label: Some("Unfinished task".into()),
            text: task.text.clone(),
            why_now,
            source_date: task.due_at.clone(),
            memory_id: format!("task:{}", task.id),
            judged: true,
            open_url: None,
            copy_value: None,
            task_id: Some(task.id.clone()),
        };
        let _ = self.store.snooze_topic(
            &format!("task/{}", task.id),
            now,
            chrono::Duration::minutes(30),
        );
        let _ = self.store.snooze_topic("all", now, chrono::Duration::minutes(5));
        self.widget.lock().unwrap().suggestion = Some(vis);
        self.ui_wake.notify_one();
    }

    #[cfg(test)]
    pub(crate) fn replay_skip_capture(&self, app: &str) {
        self.skip_capture(app, "Skipped synthetic denied surface");
    }

    #[cfg(test)]
    pub(crate) fn replay_set_supermemory_url(&self, url: String) {
        *self.replay_supermemory_url.lock().unwrap() = Some(url);
    }

    /// Feed a synthetic observation through the production builder at a stable
    /// simulated time, then attach the fixture's already-processed activity.
    /// This avoids conflating recall measurements with model summarization.
    #[cfg(test)]
    pub(crate) fn replay_observe_at(
        &self,
        observation: crate::domain::Observation,
        now: DateTime<Utc>,
        processed_activity: &str,
    ) -> Result<(), String> {
        self.observe_at(
            observation.clone(),
            self.changes.subscribe(),
            now - chrono::Duration::milliseconds(crate::domain::STABILITY_MS as i64),
        );
        let mut episode = self
            .observe_at(observation, self.changes.subscribe(), now)
            .ok_or("production observation did not produce a stable episode")?;
        let summary = crate::domain::EpisodeSummary {
            summary: processed_activity.into(),
            entities: vec![],
            time_commitments: vec![],
            durable_candidates: vec![],
            search_description: Some(processed_activity.into()),
            inferred_intent: None,
            facts: vec![],
            tasks: vec![],
        };
        self.store
            .update_summary(&episode.id, &summary)
            .map_err(|error| format!("could not seed processed replay activity: {error}"))?;
        episode.summary = Some(summary);
        *self.last_episode.lock().unwrap() = Some(episode);
        Ok(())
    }

    /// Observe the production decision through the same in-memory card sink used
    /// by the UI. An unchanged existing card is not a new presentation.
    #[cfg(test)]
    pub(crate) async fn replay_recommend_at(
        &self,
        now: DateTime<Utc>,
        task_check_only: bool,
    ) -> ReplayDecisionSnapshot {
        *self.last_recall_rejection.lock().unwrap() = None;
        let before = self.widget.lock().unwrap().suggestion.clone();
        self.recommend_for_latest_at(now, task_check_only).await;
        let after = self.widget.lock().unwrap().suggestion.clone();
        if after.is_some() && after != before {
            return ReplayDecisionSnapshot {
                shown: after,
                reason_code: "production_presented",
            };
        }
        let rejection = *self.last_recall_rejection.lock().unwrap();
        ReplayDecisionSnapshot {
            shown: None,
            reason_code: if let Some(reason) = rejection {
                reason
            } else if before.is_some() && after.is_none() {
                "production_cleared_card"
            } else if before == after && after.is_some() {
                "production_retained_card"
            } else {
                "production_no_card"
            },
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

    pub async fn approve_contract(&self, candidate: DurableCandidate) -> Result<(), String> {
        if !self.graph_enabled() {return Err("Enable Supermemory graph first.".into());}
        let key = self.keys().2.ok_or("no supermemory key")?;
        let sm = SuperMemory::new(&key, &self.store.active_collection_id());
        let ep = self.last_episode.lock().unwrap().clone();
        let c = crate::contracts::contract_from_candidate(
            &candidate.content,
            &candidate.kind,
            candidate.confidence,
            candidate.triggers.clone(),
            &ep.map(|e| e.id).unwrap_or_default(),
        );
        sm.add(SuperMemory::contract_payload(
            &c,
            &self.store.active_collection_id(),
        ))
        .await?;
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

    /// Expiry is a promise about stored data, so it also runs while capture is
    /// paused or Supermemory is turned off. It sends only document IDs.
    async fn retention_job_at(&self, now: DateTime<Utc>) {
        if !self.store.consented() {
            return;
        }
        let _cloud_write = self.cloud_write_lock.lock().await;
        let cfg = self.store.load_config();
        let collection = self.store.active_collection_id();
        let sm = self.keys().2.filter(|key| !key.is_empty()).map(|key| self.supermemory(&key, &collection));
        if run_retention(&self.store, sm.as_ref(), cfg.retention_days, now).await.is_err() {
            self.report("Could not remove all expired activity. Trying again in an hour.");
        }
    }
}

const RETENTION_EVERY: Duration = Duration::from_secs(60 * 60);

async fn retention_loop(app: Arc<App>) {
    // The first tick is immediate, so short sessions also remove expired activity.
    let mut timer = tokio::time::interval(RETENTION_EVERY);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        timer.tick().await;
        app.retention_job_at(Utc::now()).await;
    }
}

pub async fn background_loop(app: Arc<App>) {
    tauri::async_runtime::spawn(retention_loop(app.clone()));
    // The local intelligence worker, graph uploader and retrieval-only fallback
    // are retired. One fresh-collection worker owns extraction and recall.
    let background = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(9600)).await;
            let mut changes = background.changes.subscribe();
            if !background.store.capturing() {continue;}
            tokio::select! {
                biased;
                _ = changes.changed() => {},
                _ = async {
                    background.summarize_and_ingest().await;
                    // Reassess pending work after new evidence before showing a card.
                    background.recommend_for_latest().await;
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
    // The independent cloud worker checks reminders even on an unchanged screen.
    const TICK: Duration = Duration::from_millis(1200);
    let mut last_hwnd: Option<isize> = None;
    let mut last_seq = app.browser.lock().unwrap().seq;
    let mut since_capture = Duration::ZERO;
    loop {
        tokio::time::sleep(TICK).await;
        since_capture += TICK;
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
    }
}

#[cfg(test)]
mod tests {
    use crate::domain::is_nvidia_free_model;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    #[derive(Clone)]
    struct RecordedRequest {
        method: String,
        url: String,
        body: String,
    }

    struct Loopback {
        url: String,
        hits: Arc<AtomicUsize>,
        requests: Arc<Mutex<Vec<RecordedRequest>>>,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Loopback {
        fn new(status: u16) -> Self {
            Self::responding(status, chat_response(serde_json::json!({
                "candidate_id": null,
                "task_id": null,
                "text": null,
                "current_evidence": null,
                "utility": null,
                "next_action": null,
                "why_now": null,
                "confidence": 0.0
            })))
        }

        fn responding(status: u16, body: String) -> Self {
            Self::start(status, body, VecDeque::new())
        }

        fn scripted(replies: Vec<(u16, String)>) -> Self {
            Self::start(500, "{}".into(), replies.into())
        }

        fn start(status: u16, body: String, mut replies: VecDeque<(u16, String)>) -> Self {
            let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
            let url = format!("http://{}", server.server_addr());
            let hits = Arc::new(AtomicUsize::new(0));
            let requests = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let thread_hits = hits.clone();
            let thread_requests = requests.clone();
            let thread_stop = stop.clone();
            let thread = std::thread::spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    let mut request = match server.recv_timeout(std::time::Duration::from_millis(50)) {
                        Ok(Some(request)) => request,
                        Ok(None) => continue,
                        Err(_) => break,
                    };
                    thread_hits.fetch_add(1, Ordering::SeqCst);
                    let mut request_body = String::new();
                    let _ = request.as_reader().read_to_string(&mut request_body);
                    thread_requests.lock().unwrap().push(RecordedRequest {
                        method: request.method().as_str().to_string(),
                        url: request.url().to_string(),
                        body: request_body,
                    });
                    let (status, body) = replies.pop_front().unwrap_or_else(|| (status, body.clone()));
                    let _ = request.respond(tiny_http::Response::from_string(body).with_status_code(status));
                }
            });
            Self {
                url,
                hits,
                requests,
                stop,
                thread: Some(thread),
            }
        }

        fn hits(&self) -> usize {
            self.hits.load(Ordering::SeqCst)
        }

        fn requests(&self) -> Vec<RecordedRequest> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl Drop for Loopback {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(thread) = self.thread.take() {
                thread.join().unwrap();
            }
        }
    }

    fn chat_response(content: serde_json::Value) -> String {
        serde_json::json!({
            "choices": [{"message": {"role": "assistant", "content": content.to_string()}}]
        })
        .to_string()
    }

    fn custom_provider_app(
        custom_url: &str,
        fallback_url: &str,
        with_custom_key: bool,
    ) -> (super::App, tempfile::TempDir) {
        let directory = tempfile::tempdir().unwrap();
        let app = super::App::open(directory.path().into());
        let mut cfg = app.store.load_config();
        cfg.custom_model_url = custom_url.into();
        cfg.custom_model_id = "synthetic-custom-model".into();
        cfg.openrouter_base_url = format!("{fallback_url}/openrouter");
        cfg.openrouter_models = vec![crate::domain::ModelEntry {
            id: "fallback-openrouter".into(),
            supports_images: false,
        }];
        cfg.selected_openrouter_model = Some("fallback-openrouter".into());
        cfg.zen_base_url = format!("{fallback_url}/zen");
        cfg.zen_models = vec![crate::domain::ModelEntry {
            id: "fallback-zen".into(),
            supports_images: false,
        }];
        cfg.gemini_base_url = format!("{fallback_url}/gemini");
        cfg.gemini_models = vec![crate::domain::ModelEntry {
            id: "fallback-gemini".into(),
            supports_images: false,
        }];
        app.store.save_config(&cfg).unwrap();
        for provider in ["openrouter", "zen", "gemini", "sm"] {
            app.save_key(provider, "synthetic-key").unwrap();
        }
        if with_custom_key {
            app.save_custom_model_key(custom_url, "custom-key").unwrap();
        }
        app.store.set_kv("consented", "1").unwrap();
        app.store.set_kv("paused", "0").unwrap();
        app.store.set_kv("graph_enabled", "0").unwrap();
        (app, directory)
    }

    fn test_episode(id: &str, summarized: bool) -> crate::domain::Episode {
        crate::domain::Episode {
            id: id.into(),
            started_at: "2026-02-01T09:00:00Z".into(),
            ended_at: "2026-02-01T09:01:00Z".into(),
            app: "editor.exe".into(),
            window_title: "Synthetic notes".into(),
            url: Some("https://synthetic.invalid/raw".into()),
            domain: None,
            text: "Synthetic source text that must remain local".into(),
            headings: vec![],
            observation_ids: vec![],
            content_hash: format!("hash-{id}"),
            summary: summarized.then(|| crate::domain::EpisodeSummary {
                summary: "Reviewed a synthetic processing choice".into(),
                entities: vec![],
                time_commitments: vec![],
                durable_candidates: vec![],
                search_description: Some("synthetic processing choice".into()),
                inferred_intent: None,
                facts: vec![],
                tasks: vec![],
            }),
            ingested: false,
        }
    }

    fn add_due_task(app: &super::App, now: chrono::DateTime<chrono::Utc>) -> String {
        let task = crate::domain::ExtractedTask {
            key: "synthetic-reminder".into(),
            text: "Review the synthetic launch checklist".into(),
            evidence: "Please review the synthetic launch checklist.".into(),
            observation_ids: vec!["synthetic-observation".into()],
            owner: "user".into(),
            status: "open".into(),
            due_at: Some((now + chrono::Duration::minutes(30)).to_rfc3339()),
            time_zone: Some("UTC".into()),
            estimated_minutes: Some(30),
            confidence: 0.95,
        };
        app.store.apply_extracted_task(&task, "synthetic-email", now).unwrap();
        let id = app.store.list_tasks().unwrap()[0].id.clone();
        assert_eq!(app.store.due_tasks(now).unwrap().len(), 1);
        id
    }

    #[test]
    fn browsers_require_companion() {
        assert!(super::browser_process("CHROME.EXE"));
        assert!(super::browser_process("msedge.exe"));
        assert!(!super::browser_process("notepad.exe"));
        assert!(crate::sources::is_native_browser("chrome.exe"));
        assert!(crate::sources::is_native_browser("MSEDGE.EXE"));
        assert!(!crate::sources::is_native_browser("firefox.exe"));
    }

    #[test]
    fn unchanged_ocr_frames_reuse_accepted_text_for_native_and_browser() {
        let directory = tempfile::tempdir().unwrap();
        let app = super::App::open(directory.path().into());
        app.store.set_kv("consented", "1").unwrap();
        app.store.set_kv("paused", "0").unwrap();
        let bytes = b"synthetic masked image bytes";
        let calls = AtomicUsize::new(0);

        for native in [true, false] {
            *app.last_ocr.lock().unwrap() = None;
            let (app_name, title, url) = if native {
                ("notepad.exe", "Synthetic image", None)
            } else {
                ("chrome.exe", "Synthetic image", Some("https://example.org/image"))
            };
            let text = app
                .read_ocr_frame(42, (app_name, title, url), bytes, 7, |_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Some("Synthetic image-only text".into())
                })
                .unwrap();
            let observation = if native {
                crate::sources::observation_from_native(
                    app_name.into(),
                    title.into(),
                    String::new(),
                    vec![],
                    Some(text),
                    Some(bytes.to_vec()),
                    Some(7),
                    &[],
                )
                .unwrap()
            } else {
                let page = crate::sources::verify_browser_identity(
                    app_name,
                    42,
                    title,
                    &crate::sources::browser::BrowserIdentityProbe {
                        address_values: vec![url.unwrap().into()],
                        normal_marker: true,
                        document_rect: Some(crate::sources::browser::ScreenRect::new(0, 0, 100, 100)),
                        ..Default::default()
                    },
                    &[],
                    false,
                )
                .unwrap();
                crate::sources::build_browser_observation(
                    &page,
                    &crate::sources::browser::PreparedText::default(),
                    Some(text),
                    Some(bytes.to_vec()),
                    Some(7),
                )
                .unwrap()
            };
            app.push_verified_obs(42, observation, app.changes.subscribe());

            // The second poll needed for the 1.5 s stability flush must not rerun
            // OCR or replace the accepted image-only text with an empty frame.
            let reused = app
                .read_ocr_frame(42, (app_name, title, url), bytes, 7, |_| {
                    panic!("unchanged accepted frame ran OCR again")
                })
                .unwrap();
            assert_eq!(reused, "Synthetic image-only text");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn extension_free_browser_probe_builds_verified_observation() {
        use crate::sources::browser::{
            build_browser_observation, prepare_browser_content, revalidate_browser_identity,
            verify_browser_identity, BrowserContentProbe, BrowserIdentityProbe, BrowserSkip,
            ScreenLine, ScreenRect,
        };
        let doc = ScreenRect::new(0, 100, 800, 600);
        let probe = BrowserIdentityProbe {
            address_values: vec!["https://docs.example/guide".into()],
            normal_marker: true,
            document_rect: Some(doc),
            ..Default::default()
        };
        let page = verify_browser_identity(
            "msedge.exe",
            21,
            "Guide - Microsoft Edge",
            &probe,
            &[],
            false,
        )
        .unwrap();
        let content = BrowserContentProbe {
            lines: vec![
                ScreenLine {
                    text: "Install steps".into(),
                    rect: ScreenRect::new(10, 110, 300, 140),
                    heading: true,
                    in_document: true,
                },
                ScreenLine {
                    text: "Typed secret value".into(),
                    rect: ScreenRect::new(10, 150, 200, 180),
                    heading: false,
                    in_document: true,
                },
            ],
            headings: vec![],
            sensitive_rects: vec![ScreenRect::new(10, 150, 200, 180)],
            document_rect: Some(doc),
        };
        assert_eq!(content.ocr_region(), Some(doc));
        let prepared = prepare_browser_content(&content);
        let obs = build_browser_observation(
            &page,
            &prepared,
            Some("Run the installer".into()),
            None,
            None,
        )
        .unwrap();
        assert_eq!(obs.app, "msedge.exe");
        assert_eq!(obs.url.as_deref(), Some("https://docs.example/guide"));
        assert_eq!(obs.domain.as_deref(), Some("docs.example"));
        assert_eq!(obs.visible_text, "Install steps\nRun the installer");
        assert!(!obs.visible_text.contains("Typed secret"));

        // A missing viewport fails closed instead of OCRing the whole client.
        let incomplete = prepare_browser_content(&BrowserContentProbe::default());
        assert!(incomplete.text.is_empty());

        // A tab switch during extraction is rejected.
        let moved = BrowserIdentityProbe {
            address_values: vec!["https://docs.example/other".into()],
            normal_marker: true,
            document_rect: Some(doc),
            ..Default::default()
        };
        assert_eq!(
            revalidate_browser_identity(
                &page,
                "msedge.exe",
                21,
                "Guide - Microsoft Edge",
                &moved,
                &[],
                false
            ),
            Err(BrowserSkip::Changed)
        );
    }

    #[test]
    fn skipped_browser_pages_never_reach_storage_or_provider() {
        use crate::sources::{observation_from_browser, BrowserFrameIn};
        let dir = tempfile::tempdir().unwrap();
        let app = super::App::open(dir.path().into());
        app.store.set_kv("consented", "1").unwrap();
        app.store.set_kv("paused", "0").unwrap();
        let frame = |url: &str, title: &str| BrowserFrameIn {
            url: Some(url.into()),
            title: Some(title.into()),
            visible_text: Some("private page body".into()),
            private: Some(false),
            ..Default::default()
        };
        assert!(observation_from_browser(frame("https://bank.test", "Bank - Incognito"), &[]).is_none());
        assert!(observation_from_browser(frame("https://bank.test", "Bank"), &["bank.test".into()]).is_none());
        assert!(observation_from_browser(frame("chrome://settings", "Settings"), &[]).is_none());
        assert!(observation_from_browser(frame("file:///C:/secret.txt", "Secret"), &[]).is_none());
        let mut unknown_privacy = frame("https://ok.test", "OK");
        unknown_privacy.private = None;
        assert!(observation_from_browser(unknown_privacy, &[]).is_none());
        assert!(observation_from_browser(frame("https://ok.test", "OK"), &[]).is_some());

        app.skip_capture("chrome.exe", crate::sources::BrowserSkip::Private.reason());
        assert_eq!(app.store.episode_count(), 0);
        assert!(app.store.queued_ingest().is_empty());
        assert!(app.store.pending_ingest().is_empty());
        assert!(app.chain().providers.is_empty());
        assert_eq!(app.capture_note.lock().unwrap().as_str(), "Skipped private browsing page");
    }

    #[test]
    fn missing_companion_frame_does_not_flush_stale_browser_page() {
        use crate::sources::{observation_from_browser, BrowserFrameIn, BrowserSkip};
        let dir = tempfile::tempdir().unwrap();
        let app = super::App::open(dir.path().into());
        app.store.set_kv("consented", "1").unwrap();
        app.store.set_kv("paused", "0").unwrap();
        let stale = observation_from_browser(
            BrowserFrameIn {
                url: Some("https://stale.example/page".into()),
                title: Some("Stale page".into()),
                visible_text: Some("Previous page body that must not be flushed".into()),
                private: Some(false),
                ..Default::default()
            },
            &[],
        )
        .unwrap();
        let old = chrono::Utc::now() - chrono::Duration::seconds(5);
        app.builder
            .lock()
            .unwrap()
            .ingest(stale, old);
        assert!(
            app.capture_browser_tick(
                "firefox.exe".into(),
                "Stale page - Mozilla Firefox".into(),
                123,
                None,
                &[],
                app.changes.subscribe(),
            )
            .is_none()
        );
        assert_eq!(app.store.episode_count(), 0);
        assert_eq!(
            app.capture_note.lock().unwrap().as_str(),
            BrowserSkip::Unidentified.reason()
        );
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
    fn browser_capture_stays_silent_without_processed_model_recall() {
        use crate::sources::{observation_from_browser, BrowserFrameIn};
        use chrono::Duration;
        let dir = tempfile::tempdir().unwrap();
        let start = chrono::Utc::now() - Duration::minutes(4);
        let frame = |title: &str, text: &str, url: &str| {
            observation_from_browser(BrowserFrameIn {
                title: Some(title.into()), url: Some(url.into()),
                visible_text: Some(text.into()), private: Some(false),
                ..Default::default()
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
        // A related raw capture is not enough: recall waits for a processed task
        // description, fresh-namespace results and one model decision.
        assert!(app.widget.lock().unwrap().recall.is_none());
        assert!(app.widget.lock().unwrap().suggestion.is_none());
        app.observe_at(compose.clone(),app.changes.subscribe(),start+Duration::seconds(123));
        app.leave_context();
        app.observe_at(compose.clone(),app.changes.subscribe(),start+Duration::seconds(130));
        app.observe_at(compose,app.changes.subscribe(),start+Duration::seconds(133));
        assert!(app.widget.lock().unwrap().recall.is_none());
        assert!(app.widget.lock().unwrap().suggestion.is_none());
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
                            "search_description": "quarterly report activity",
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

    #[tokio::test]
    async fn missing_custom_key_keeps_summarization_local_without_fallback() {
        let fallback = Loopback::new(200);
        let custom = Loopback::new(200);
        let custom_url = format!("{}/chat/completions", custom.url);
        let (app, _directory) = custom_provider_app(&custom_url, &fallback.url, false);
        app.store.insert_episode(&test_episode("custom-missing-summary", false)).unwrap();
        let now = chrono::Utc::now();

        app.summarize_and_ingest_at(now).await;

        assert_eq!(custom.hits(), 0);
        assert_eq!(fallback.hits(), 0, "activity reached another model provider");
        assert_eq!(app.store.pending_eligible_episodes(10, Some(now)).unwrap().len(), 1);
        assert!(app.widget.lock().unwrap().last_error.contains("custom model key"));
    }

    #[tokio::test]
    async fn failing_custom_summarization_never_falls_back_and_retries_locally() {
        let fallback = Loopback::new(200);
        let custom = Loopback::new(500);
        let custom_url = format!("{}/chat/completions", custom.url);
        let (app, _directory) = custom_provider_app(&custom_url, &fallback.url, true);
        app.store.insert_episode(&test_episode("custom-failing-summary", false)).unwrap();
        let now = chrono::Utc::now();

        app.summarize_and_ingest_at(now).await;

        assert_eq!(custom.hits(), 1);
        assert_eq!(custom.requests()[0].url, "/chat/completions");
        assert_eq!(fallback.hits(), 0, "activity reached another model provider");
        assert!(app
            .store
            .pending_eligible_episodes(10, Some(now + chrono::Duration::seconds(61)))
            .unwrap()
            .iter()
            .any(|episode| episode.id == "custom-failing-summary"));
    }

    #[tokio::test]
    async fn missing_custom_key_keeps_recall_local_without_fallback() {
        let fallback = Loopback::new(200);
        let custom = Loopback::new(200);
        let custom_url = format!("{}/chat/completions", custom.url);
        let (app, _directory) = custom_provider_app(&custom_url, &fallback.url, false);
        app.store.set_kv("graph_enabled", "1").unwrap();
        let now = chrono::Utc::now();
        add_due_task(&app, now);
        *app.focus.lock().unwrap() = "verified-test-surface".into();

        app.recommend_for_latest_at(now, true).await;

        assert_eq!(custom.hits(), 0);
        assert_eq!(fallback.hits(), 0, "activity reached another model provider");
        assert!(app.widget.lock().unwrap().suggestion.is_none());
        assert!(app.widget.lock().unwrap().last_error.contains("custom model key"));
    }

    #[tokio::test]
    async fn failing_custom_recall_never_falls_back() {
        let fallback = Loopback::new(200);
        let custom = Loopback::new(500);
        let custom_url = format!("{}/chat/completions", custom.url);
        let (app, _directory) = custom_provider_app(&custom_url, &fallback.url, true);
        app.store.set_kv("graph_enabled", "1").unwrap();
        let now = chrono::Utc::now();
        add_due_task(&app, now);
        *app.focus.lock().unwrap() = "verified-test-surface".into();

        app.recommend_for_latest_at(now, true).await;

        assert_eq!(custom.hits(), 1);
        assert_eq!(fallback.hits(), 0, "activity reached another model provider");
        assert!(app.widget.lock().unwrap().suggestion.is_none());
        assert!(app.widget.lock().unwrap().offline);
    }

    #[tokio::test]
    async fn skipped_surface_cannot_show_due_tasks() {
        let fallback = Loopback::new(200);
        let custom = Loopback::new(200);
        let custom_url = format!("{}/chat/completions", custom.url);
        let (app, _directory) = custom_provider_app(&custom_url, &fallback.url, true);
        app.store.set_kv("graph_enabled", "1").unwrap();
        let now = chrono::Utc::now();
        add_due_task(&app, now);
        *app.focus.lock().unwrap() = "previous-verified-surface".into();

        app.replay_skip_capture("chrome.exe");
        let snapshot = app.replay_recommend_at(now, true).await;

        assert!(snapshot.shown.is_none());
        assert_eq!(snapshot.reason_code, "no_verified_surface");
        assert!(app.widget.lock().unwrap().suggestion.is_none());
        assert_eq!(custom.hits(), 0);
        assert_eq!(fallback.hits(), 0);
    }

    #[tokio::test]
    async fn replay_snapshot_exposes_non_sensitive_rejection_reason() {
        let fallback = Loopback::new(200);
        let now = chrono::Utc::now();
        let setup = Loopback::new(200);
        let custom_url = format!("{}/chat/completions", setup.url);
        let (app, _directory) = custom_provider_app(&custom_url, &fallback.url, true);
        app.store.set_kv("graph_enabled", "1").unwrap();
        let task_id = add_due_task(&app, now);
        *app.focus.lock().unwrap() = "verified-test-surface".into();
        let custom = Loopback::responding(200, chat_response(serde_json::json!({
            "candidate_id": null,
            "task_id": task_id,
            "text": null,
            "current_evidence": null,
            "utility": null,
            "next_action": null,
            "why_now": null,
            "confidence": 0.9
        })));
        let mut cfg = app.store.load_config();
        cfg.custom_model_url = format!("{}/chat/completions", custom.url);
        app.store.save_config(&cfg).unwrap();
        app.save_custom_model_key(&cfg.custom_model_url, "custom-key").unwrap();

        let snapshot = app.replay_recommend_at(now, true).await;

        assert!(snapshot.shown.is_none());
        assert_eq!(snapshot.reason_code, "rejected_missing_why_now");
        assert!(snapshot.reason_code.len() <= 64);
        assert!(snapshot
            .reason_code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.:-".contains(&byte)));
        assert_eq!(fallback.hits(), 0);
        assert_eq!(custom.hits(), 1);
    }

    #[tokio::test]
    async fn failed_indexing_stays_uploaded_does_not_block_or_retry_uploads() {
        let directory = tempfile::tempdir().unwrap();
        let app = super::App::open(directory.path().into());
        app.store.set_kv("consented", "1").unwrap();
        app.store.set_kv("paused", "0").unwrap();
        app.store.set_kv("graph_enabled", "1").unwrap();
        app.save_key("sm", "synthetic-key").unwrap();
        let first = test_episode("failed-indexing", true);
        let mut second = test_episode("next-upload", true);
        second.started_at = "2026-02-01T09:02:00Z".into();
        second.ended_at = "2026-02-01T09:03:00Z".into();
        app.store.insert_episode(&first).unwrap();
        app.store.insert_episode(&second).unwrap();
        let server = Loopback::scripted(vec![
            (404, "{}".into()),
            (200, serde_json::json!({"id":"memory:failed-indexing","status":"failed"}).to_string()),
            (200, serde_json::json!({"id":"memory:failed-indexing","status":"failed"}).to_string()),
            (404, "{}".into()),
            (200, serde_json::json!({"id":"memory:next-upload","status":"done"}).to_string()),
        ]);
        app.replay_set_supermemory_url(server.url.clone());
        let now = chrono::Utc::now();

        app.summarize_and_ingest_at(now).await;

        assert_eq!(app.store.memory_upload_state(&first.id).unwrap(), ("uploaded".into(), "failed".into()));
        assert_eq!(app.store.memory_upload_state(&second.id).unwrap(), ("uploaded".into(), "indexed".into()));
        assert!(!app.widget.lock().unwrap().offline);
        assert!(app.store.pending_memory_indexing().unwrap().is_empty());
        assert!(app.store.pending_ingest_at(now).is_empty());
        assert_eq!(server.hits(), 5);
        let requests = server.requests();
        assert_eq!(
            requests.iter().map(|request| request.method.as_str()).collect::<Vec<_>>(),
            vec!["GET", "POST", "PATCH", "GET", "POST"]
        );
        let patch: serde_json::Value = serde_json::from_str(&requests[2].body).unwrap();
        assert!(patch.get("id").is_none());
        assert_eq!(patch["content"], "Activity: Reviewed a synthetic processing choice");
        for request in &requests {
            assert!(!request.body.contains("Synthetic source text that must remain local"));
            assert!(!request.body.contains("Synthetic notes"));
            assert!(!request.body.contains("https://synthetic.invalid/raw"));
        }

        app.summarize_and_ingest_at(now + chrono::Duration::seconds(10)).await;
        assert_eq!(server.hits(), 5, "failed indexing re-entered an upload or polling loop");
    }

    #[tokio::test]
    async fn polling_reprocesses_failed_indexing_once_then_leaves_it_failed() {
        let directory = tempfile::tempdir().unwrap();
        let app = super::App::open(directory.path().into());
        app.store.set_kv("consented", "1").unwrap();
        app.store.set_kv("paused", "0").unwrap();
        app.store.set_kv("graph_enabled", "1").unwrap();
        app.save_key("sm", "synthetic-key").unwrap();
        let episode = test_episode("polled-indexing", true);
        app.store.insert_episode(&episode).unwrap();
        app.store
            .mark_memory_upload_with_indexing(&episode.id, "memory:polled-indexing", "pending")
            .unwrap();
        let server = Loopback::scripted(vec![
            (200, serde_json::json!({"id":"memory:polled-indexing","status":"failed"}).to_string()),
            (200, serde_json::json!({"id":"memory:polled-indexing","status":"queued"}).to_string()),
            (200, serde_json::json!({"id":"memory:polled-indexing","status":"failed"}).to_string()),
        ]);
        app.replay_set_supermemory_url(server.url.clone());
        let now = chrono::Utc::now();

        app.summarize_and_ingest_at(now).await;
        assert_eq!(app.store.memory_upload_state(&episode.id).unwrap(), ("uploaded".into(), "reprocessed".into()));
        assert_eq!(server.hits(), 2);
        assert!(!app.widget.lock().unwrap().offline);

        app.summarize_and_ingest_at(now + chrono::Duration::seconds(1)).await;
        assert_eq!(app.store.memory_upload_state(&episode.id).unwrap(), ("uploaded".into(), "failed".into()));
        assert_eq!(server.hits(), 3);
        assert_eq!(
            server.requests().iter().map(|request| request.method.as_str()).collect::<Vec<_>>(),
            vec!["GET", "PATCH", "GET"]
        );
        assert!(app.store.pending_memory_indexing().unwrap().is_empty());
        assert!(!app.widget.lock().unwrap().offline);

        app.summarize_and_ingest_at(now + chrono::Duration::seconds(2)).await;
        assert_eq!(server.hits(), 3, "a consumed reprocessing attempt ran again");
    }

    #[test]
    fn recall_text_must_quote_its_structured_source() {
        assert!(super::grounded_recall_text(
            "The decision: Rust for\nthe client.", "Rust for the client."
        ));
        assert!(!super::grounded_recall_text(
            "The decision: Rust for the client.", "Go for the client."
        ));
    }

    #[test]
    fn contextual_recall_requires_grounded_sources_without_cross_field_quoting() {
        use crate::models::schema::parse_recall_decision;
        let activity = "Troubleshooting a native build failure in the tray app";
        let visible_text = "cannot find DwmSetWindowAttribute";
        let memory = "Adding the Windows crate Dwm feature fixed the missing symbols.";
        let grounded = serde_json::json!({
            "candidate_id": "earlier",
            "text": memory,
            "current_evidence": "native build failure",
            // Unknown legacy fields remain harmless when a model sends them.
            "action_evidence": "ignored legacy field",
            "utility": "apply_prior_fix",
            "next_action": "Enable the window feature in the dependency settings.",
            "why_now": "That earlier dependency change directly addresses the symbols missing from your current build.",
            "confidence": 0.9
        });
        let validate = |decision: &serde_json::Value| {
            let decision = parse_recall_decision(&decision.to_string()).unwrap();
            super::contextual_recall_detail(&decision, activity, visible_text, memory).map(|_| ())
        };
        assert!(validate(&grounded).is_ok());
        for (field, value, reason) in [
            ("current_evidence", serde_json::json!("missing runtime dependency"), "rejected_ungrounded_current_evidence"),
            ("next_action", serde_json::json!("word"), "rejected_invalid_next_action"),
            ("why_now", serde_json::json!("short"), "rejected_invalid_why_now"),
            ("utility", serde_json::json!("general_similarity"), "rejected_missing_utility"),
            ("text", serde_json::json!("Updating the linker fixed the issue."), "rejected_ungrounded_text"),
            ("confidence", serde_json::json!(0.5), "rejected_low_confidence"),
        ] {
            let mut invalid = grounded.clone();
            invalid[field] = value;
            assert_eq!(validate(&invalid), Err(reason), "accepted unsupported {field}");
        }
        for (field, reason) in [
            ("current_evidence", "rejected_missing_current_evidence"),
            ("next_action", "rejected_missing_next_action"),
            ("why_now", "rejected_missing_why_now"),
            ("utility", "rejected_missing_utility"),
            ("text", "rejected_missing_text"),
            // action_evidence was removed from the contract and is not required.
        ] {
            let mut missing = grounded.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert_eq!(validate(&missing), Err(reason), "accepted an omitted {field}");
        }
        for (field, value) in [
            ("next_action", "Choose any concrete corrective step."),
            ("why_now", "This gives you a useful detail for the current problem."),
        ] {
            let mut natural = grounded.clone();
            natural[field] = value.into();
            assert!(validate(&natural).is_ok(), "required cross-field quoting in {field}");
        }
        let decision = parse_recall_decision(&grounded.to_string()).unwrap();
        assert_eq!(
            super::contextual_recall_detail(&decision, activity, memory, memory),
            Err("rejected_repeats_current_activity")
        );
    }

    #[test]
    fn returning_to_a_processed_episode_hydrates_its_summary() {
        let directory = tempfile::tempdir().unwrap();
        let app = super::App::open(directory.path().into());
        app.store.set_kv("consented", "1").unwrap();
        app.store.set_kv("paused", "0").unwrap();
        let now = chrono::Utc::now();
        let observation = crate::sources::observation_from_browser(
            crate::sources::BrowserFrameIn {
                url: Some("https://example.org/work".into()),
                title: Some("Project work".into()),
                visible_text: Some("Project status and implementation notes from the current sprint.".into()),
                private: Some(false),
                ..Default::default()
            },
            &[],
        ).unwrap();
        app.replay_observe_at(observation.clone(), now, "Review project status").unwrap();
        let original = app.last_episode.lock().unwrap().clone().unwrap();
        app.leave_context();
        let later = now + chrono::Duration::seconds(10);
        app.observe_at(observation.clone(), app.changes.subscribe(), later);
        let restored = app.observe_at(
            observation,
            app.changes.subscribe(),
            later + chrono::Duration::milliseconds(crate::domain::STABILITY_MS as i64),
        ).unwrap();
        assert_eq!(restored.id, original.id);
        assert_eq!(
            restored.summary.unwrap().search_description.as_deref(),
            Some("Review project status"),
        );
        assert_eq!(app.store.episode_count(), 1);
    }

    #[test]
    fn task_card_rechecks_done_and_snoozed_corrections_before_display() {
        let directory = tempfile::tempdir().unwrap();
        let app = super::App::open(directory.path().into());
        app.store.set_kv("consented", "1").unwrap();
        app.store.set_kv("paused", "0").unwrap();
        let now = chrono::Utc::now();
        let extracted = crate::domain::ExtractedTask {
            key: "send-build".into(),
            text: "Send the build".into(),
            evidence: "Please send the build by Friday.".into(),
            observation_ids: vec!["observation-1".into()],
            owner: "user".into(),
            status: "open".into(),
            due_at: Some((now + chrono::Duration::hours(4)).to_rfc3339()),
            time_zone: Some("UTC".into()),
            estimated_minutes: Some(60),
            confidence: 0.97,
        };
        app.store.apply_extracted_task(&extracted, "email-1", now).unwrap();
        let pending = app.store.list_tasks().unwrap().remove(0);
        let (_, revision) = app.store.task_with_revision(&pending.id).unwrap().unwrap();
        app.store.task_action(&pending.id, "done", None, now).unwrap();
        app.present_task_at(&pending, revision, "Deadline is close".into(), now);
        assert!(app.widget.lock().unwrap().suggestion.is_none());

        app.store.task_action(&pending.id, "reopen", None, now).unwrap();
        let snooze = (now + chrono::Duration::hours(1)).to_rfc3339();
        app.store
            .task_action(&pending.id, "snooze", Some(&snooze), now)
            .unwrap();
        app.present_task_at(&pending, revision, "Deadline is close".into(), now);
        assert!(app.widget.lock().unwrap().suggestion.is_none());

        app.store.task_action(&pending.id, "reopen", None, now).unwrap();
        let (pending, revision) = app.store.task_with_revision(&pending.id).unwrap().unwrap();
        app.present_task_at(&pending, revision, "Deadline is close".into(), now);
        let card = app.widget.lock().unwrap().suggestion.clone().unwrap();
        assert_eq!(card.task_id, Some(card.memory_id.trim_start_matches("task:").into()));
    }

    #[test]
    fn related_pages_stay_silent_before_structured_processing() {
        use crate::sources::{observation_from_browser, BrowserFrameIn};
        use chrono::Duration;
        let dir = tempfile::tempdir().unwrap();
        let app = super::App::open(dir.path().into());
        app.store.set_kv("consented","1").unwrap();
        app.store.set_kv("paused","0").unwrap();
        let frame = |title: &str, text: &str, url: &str| {
            observation_from_browser(BrowserFrameIn {
                title: Some(title.into()), url: Some(url.into()),
                visible_text: Some(text.into()), private: Some(false),
                ..Default::default()
            }, &[]).unwrap()
        };
        let now = chrono::Utc::now();
        let notes = frame("Project Atlas notes", "Project Atlas helps clinics automate patient intake. Next step: finish the intake form.", "https://wiki.harbor.test/atlas");
        app.observe_at(notes.clone(), app.changes.subscribe(), now - Duration::days(2));
        app.observe_at(notes, app.changes.subscribe(), now - Duration::days(2) + Duration::seconds(3));
        assert_eq!(app.store.episode_count(), 1);
        app.leave_context();

        // Neither domain similarity nor the retired graph can interrupt the user.
        let board = frame("Weekly board", "Columns are ready for the standup agenda and the rota.", "https://wiki.harbor.test/board");
        app.observe_at(board.clone(), app.changes.subscribe(), now);
        assert!(app.widget.lock().unwrap().recall.is_none());
        assert!(app.widget.lock().unwrap().suggestion.is_none());

        app.observe_at(board.clone(), app.changes.subscribe(), now + Duration::seconds(2));
        assert!(app.widget.lock().unwrap().recall.is_none());
        assert!(app.widget.lock().unwrap().suggestion.is_none());

        let weather = frame("Weather", "Light rain expected in the afternoon near the coast.", "https://forecast.example/today");
        app.observe_at(weather.clone(), app.changes.subscribe(), now + Duration::minutes(10));
        app.observe_at(weather, app.changes.subscribe(), now + Duration::minutes(10) + Duration::seconds(2));
        assert!(app.widget.lock().unwrap().recall.is_none());
    }

    // Regression tests for recall and task tracking.
    fn xtask(key: &str, status: &str, due: Option<String>) -> crate::domain::ExtractedTask {
        crate::domain::ExtractedTask {
            key: key.into(), text: "Send the build".into(),
            evidence: "Please send the build by Friday.".into(),
            observation_ids: vec!["o1".into()], owner: "user".into(), status: status.into(),
            due_at: due, time_zone: None, estimated_minutes: Some(30), confidence: 0.95,
        }
    }
    fn plain_app() -> (super::App, tempfile::TempDir) {
        let d = tempfile::tempdir().unwrap();
        let app = super::App::open(d.path().into());
        app.store.set_kv("consented", "1").unwrap();
        app.store.set_kv("paused", "0").unwrap();
        (app, d)
    }
    fn summary_json(id: &str, evidence: &str) -> serde_json::Value {
        serde_json::json!({"id": id, "summary": "Reviewed notes", "search_description": "reviewing notes",
            "facts": [{"text": "A supported fact", "evidence": evidence, "observation_ids": [id], "kind": "reference"}]})
    }

    #[tokio::test]
    async fn extraction_calls_must_not_use_up_recall_budget() {
        let fallback = Loopback::new(200);
        let custom = Loopback::scripted(vec![
            (200, chat_response(serde_json::json!({"episodes":[summary_json("e1", "Synthetic source text")]}))),
            (200, chat_response(serde_json::json!({"candidate_id":null,"task_id":null,"text":null,"current_evidence":null,"utility":null,"next_action":null,"why_now":null,"confidence":0.0}))),
        ]);
        let url = format!("{}/chat/completions", custom.url);
        let (app, _d) = custom_provider_app(&url, &fallback.url, true);
        app.store.set_kv("graph_enabled", "1").unwrap();
        app.save_key("sm", "").unwrap();
        let now = chrono::Utc::now();
        let day = now.format("%Y-%m-%d").to_string();
        app.store.quota_set("custom", &day, 299, false).unwrap();
        app.store.insert_episode(&test_episode("e1", false)).unwrap();
        app.summarize_and_ingest_at(now).await;
        assert_eq!(custom.hits(), 1);
        assert_eq!(app.store.quota_get("custom", &day).0, 300, "extraction shares the counter");
        app.save_key("sm", "synthetic-key").unwrap();
        add_due_task(&app, now);
        *app.focus.lock().unwrap() = "surface".into();
        app.replay_recommend_at(now, true).await;
        assert_eq!(custom.hits(), 2, "recall was never sent: extraction used the recall budget");
    }

    #[tokio::test]
    async fn one_bad_quote_must_not_discard_the_whole_batch() {
        let fallback = Loopback::new(200);
        let custom = Loopback::responding(200, chat_response(serde_json::json!({"episodes":[
            summary_json("good", "Synthetic source text"), summary_json("bad", "words that are not on the screen")]})));
        let url = format!("{}/chat/completions", custom.url);
        let (app, _d) = custom_provider_app(&url, &fallback.url, true);
        app.store.insert_episode(&test_episode("good", false)).unwrap();
        app.store.insert_episode(&test_episode("bad", false)).unwrap();
        let mut now = chrono::Utc::now();
        for _ in 0..12 { app.summarize_and_ingest_at(now).await; now += chrono::Duration::days(2); }
        assert!(app.store.active_episode_by_id("good").unwrap().summary.is_some());
    }

    #[test]
    fn sent_reply_closes_the_known_task_it_was_matched_to() {
        let (app, _d) = plain_app();
        let now = chrono::Utc::now();
        app.store.apply_extracted_task(&xtask("send-build", "open", None), "e1", now).unwrap();
        let known = app.store.tasks_for_extraction(now).unwrap();
        let mut ep = test_episode("e2", false);
        assert!(!crate::models::schema::summarizer_prompt(&[ep.clone()], &known).contains(&known[0].id));
        ep.app = "outlook.exe".into();
        ep.url = None;
        assert!(crate::models::schema::summarizer_prompt(&[ep], &known).contains(&known[0].id));
        let mut done = xtask(&known[0].id, "done", None);
        done.evidence = "Here is the build you asked for.".into();
        app.store.apply_extracted_task(&done, "e2", now).unwrap();
        let tasks = app.store.list_tasks().unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].status, "done");
    }

    #[test]
    fn snoozed_undated_task_should_come_back() {
        let (app, _d) = plain_app();
        let now = chrono::Utc::now();
        app.store.apply_extracted_task(&xtask("k", "open", None), "e1", now).unwrap();
        let id = app.store.list_tasks().unwrap()[0].id.clone();
        app.store.task_action(&id, "snooze", None, now).unwrap();
        assert!(app.store.due_tasks(now).unwrap().is_empty());
        let later = now + chrono::Duration::days(2);
        assert_eq!(app.store.due_tasks(later).unwrap().len(), 1);
        // Silence retries later; once shown, it does not keep returning.
        let (_, revision) = app.store.task_with_revision(&id).unwrap().unwrap();
        app.store.note_task_check(&id, revision, false, later).unwrap();
        assert!(app.store.due_tasks(later).unwrap().is_empty());
        let later = later + chrono::Duration::hours(1);
        assert_eq!(app.store.due_tasks(later).unwrap().len(), 1);
        app.store.note_task_check(&id, revision + 1, true, later).unwrap();
        assert!(app.store.due_tasks(later + chrono::Duration::days(9)).unwrap().is_empty());
    }

    #[test]
    fn overdue_open_task_stays_eligible() {
        let (app, _d) = plain_app();
        let now = chrono::Utc::now();
        app.store.apply_extracted_task(&xtask("k", "open", Some((now + chrono::Duration::hours(1)).to_rfc3339())), "e1", now).unwrap();
        let later = now + chrono::Duration::hours(2);
        assert_eq!(app.store.list_tasks().unwrap()[0].status, "open");
        assert_eq!(app.store.due_tasks(later).unwrap().len(), 1);
        let (task, revision) = app.store.open_tasks_with_revisions(later).unwrap().remove(0);
        app.present_task_at(&task, revision, "This was due an hour ago".into(), later);
        assert!(app.widget.lock().unwrap().suggestion.is_some());
        app.store.note_task_check(&task.id, revision, true, later).unwrap();
        assert!(app.store.due_tasks(later + chrono::Duration::hours(23)).unwrap().is_empty());
        assert_eq!(app.store.due_tasks(later + chrono::Duration::hours(24)).unwrap().len(), 1);
        assert!(app.store.due_tasks(later + chrono::Duration::days(8)).unwrap().is_empty());
    }

    #[test]
    fn page_with_changing_text_should_become_current_activity() {
        use crate::sources::{observation_from_browser, BrowserFrameIn};
        let (app, _d) = plain_app();
        let mut now = chrono::Utc::now();
        let mut seen = false;
        for i in 0..100 {
            let obs = observation_from_browser(BrowserFrameIn {
                title: Some("Live dashboard".into()), url: Some("https://dash.test/a".into()),
                visible_text: Some(format!("Project Atlas deployment status page with plenty of steady text. Updated {i} seconds ago")),
                private: Some(false), ..Default::default()
            }, &[]).unwrap();
            app.observe_at(obs, app.changes.subscribe(), now);
            seen |= app.last_episode.lock().unwrap().is_some();
            now += chrono::Duration::milliseconds(1200);
        }
        assert!(seen, "2 minutes on a page with one changing number never became the current activity");
        assert_eq!(app.store.episode_count(), 1, "each tick was stored as a new screen");
    }

    #[test]
    fn auto_completed_task_stays_closed_when_email_reappears() {
        let (app, _d) = plain_app();
        let now = chrono::Utc::now();
        app.store.apply_extracted_task(&xtask("k", "open", None), "e1", now).unwrap();
        app.store.apply_extracted_task(&xtask("k", "done", None), "e2", now).unwrap();
        assert_eq!(app.store.list_tasks().unwrap()[0].status, "done");
        app.store.apply_extracted_task(&xtask("k", "open", None), "e3", now).unwrap();
        assert_eq!(app.store.list_tasks().unwrap()[0].status, "done", "seeing the original email again reopened it");
    }

    #[test]
    fn older_email_must_not_undo_a_revised_deadline() {
        let (app, _d) = plain_app();
        let now = chrono::Utc::now();
        let fri = (now + chrono::Duration::days(2)).to_rfc3339();
        let mon = (now + chrono::Duration::days(5)).to_rfc3339();
        app.store.apply_extracted_task(&xtask("k", "open", Some(fri.clone())), "e1", now).unwrap();
        app.store.apply_extracted_task(&xtask("k", "open", Some(mon.clone())), "e2", now).unwrap();
        app.store.apply_extracted_task(&xtask("k", "open", Some(fri)), "e3", now).unwrap();
        assert_eq!(app.store.list_tasks().unwrap()[0].due_at, Some(mon));
    }

    #[test]
    fn live_feed_becomes_current_but_a_new_screen_still_clears_it() {
        use crate::sources::{observation_from_browser, BrowserFrameIn};
        let (app, _d) = plain_app();
        let mut now = chrono::Utc::now();
        let frame = |text: String| observation_from_browser(BrowserFrameIn {
            title: Some("Live chat".into()), url: Some("https://chat.test/a".into()),
            visible_text: Some(text), private: Some(false), ..Default::default()
        }, &[]).unwrap();
        let words = ["amber", "birch", "cedar", "delta", "ember", "fjord", "grove", "harbor", "indigo", "juniper"];
        let mut seen = false;
        for i in 0..20 {
            let text = format!("{} {} talks about {}", words[i % 10], words[(i * 3 + 1) % 10], words[(i * 7 + 2) % 10]);
            app.observe_at(frame(text), app.changes.subscribe(), now);
            seen |= app.last_episode.lock().unwrap().is_some();
            now += chrono::Duration::milliseconds(1200);
        }
        assert!(seen);
        app.observe_at(frame("Completely unrelated settings screen".into()), app.changes.subscribe(), now);
        assert!(app.last_episode.lock().unwrap().is_none());
    }

    #[test]
    fn long_page_with_a_changing_ticker_becomes_current() {
        use crate::sources::{observation_from_browser, BrowserFrameIn};
        let (app, _d) = plain_app();
        let mut now = chrono::Utc::now();
        let body = (0..400u32)
            .map(|i| ["a", "b", "c"].map(|s| format!("{s}{}", char::from(b'a' + (i % 26) as u8))).join(char::from(b'a' + (i / 26) as u8).to_string().as_str()))
            .collect::<Vec<_>>().join(" ");
        let words = ["amber", "birch", "cedar", "delta", "ember"];
        let mut seen = false;
        for i in 0..20 {
            let obs = observation_from_browser(BrowserFrameIn {
                title: Some("Long article".into()), url: Some("https://news.test/a".into()),
                visible_text: Some(format!("{body} {}", words[i % 5])), private: Some(false), ..Default::default()
            }, &[]).unwrap();
            app.observe_at(obs, app.changes.subscribe(), now);
            seen |= app.last_episode.lock().unwrap().is_some();
            now += chrono::Duration::milliseconds(1200);
        }
        assert!(seen);
    }

    fn expired_app(uploaded: &[&str], local: &[&str]) -> (super::App, tempfile::TempDir) {
        let (app, d) = plain_app();
        for id in uploaded.iter().chain(local) {
            let mut episode = test_episode(id, true);
            episode.started_at = (chrono::Utc::now() - chrono::Duration::days(91)).to_rfc3339();
            app.store.insert_episode(&episode).unwrap();
        }
        for id in uploaded {
            app.store.mark_memory_upload_with_indexing(id, &format!("memory:{id}"), "done").unwrap();
        }
        let mut fresh = test_episode("fresh", true);
        fresh.started_at = (chrono::Utc::now() - chrono::Duration::days(89)).to_rfc3339();
        app.store.insert_episode(&fresh).unwrap();
        (app, d)
    }
    fn kept(app: &super::App, id: &str) -> bool {
        app.store.active_episode_by_id(id).is_some()
    }

    #[tokio::test]
    async fn background_loop_removes_expired_activity_even_while_paused() {
        let (app, _d) = expired_app(&[], &["old"]);
        app.store.set_kv("paused", "1").unwrap();
        let app = Arc::new(app);
        let worker = tokio::spawn(super::background_loop(app.clone()));
        for _ in 0..200 {
            if !kept(&app, "old") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        worker.abort();
        assert!(!kept(&app, "old"), "nothing ran the retention job");
        assert!(kept(&app, "fresh"));
    }

    #[tokio::test]
    async fn retention_deletes_the_cloud_copy_before_the_local_one() {
        let cloud = Loopback::responding(200, r#"{"count":1}"#.into());
        let (app, _d) = expired_app(&["sent"], &["unsent"]);
        app.save_key("sm", "synthetic-key").unwrap();
        *app.replay_supermemory_url.lock().unwrap() = Some(cloud.url.clone());
        app.retention_job_at(chrono::Utc::now()).await;
        let requests = cloud.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, "DELETE");
        assert_eq!(requests[0].body, r#"{"ids":["memory:sent"]}"#);
        assert!(!kept(&app, "sent") && !kept(&app, "unsent") && kept(&app, "fresh"));
    }

    #[tokio::test]
    async fn retention_keeps_only_unconfirmed_uploads_when_the_cloud_fails() {
        let cloud = Loopback::new(500);
        let (app, _d) = expired_app(&["sent"], &["unsent"]);
        app.save_key("sm", "synthetic-key").unwrap();
        *app.replay_supermemory_url.lock().unwrap() = Some(cloud.url.clone());
        app.retention_job_at(chrono::Utc::now()).await;
        assert!(kept(&app, "sent"), "the document ID is needed for the retry");
        assert!(!kept(&app, "unsent") && kept(&app, "fresh"));
        assert!(app.widget.lock().unwrap().last_error.contains("expired activity"));
    }

    #[tokio::test]
    async fn a_document_that_is_already_gone_does_not_block_retention() {
        let cloud = Loopback::scripted(vec![(200, r#"{"count":0}"#.into()), (404, "{}".into())]);
        let (app, _d) = expired_app(&["sent"], &[]);
        app.save_key("sm", "synthetic-key").unwrap();
        *app.replay_supermemory_url.lock().unwrap() = Some(cloud.url.clone());
        app.retention_job_at(chrono::Utc::now()).await;
        assert_eq!(cloud.hits(), 2);
        assert!(!kept(&app, "sent"));
        assert!(app.widget.lock().unwrap().last_error.is_empty());
    }
}
