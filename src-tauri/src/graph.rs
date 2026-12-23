//! Durable Supermemory outbox. The episode is the source of truth. Rebuild
//! payloads instead of replaying legacy encrypted v3 requests.
use crate::{
    domain::Episode,
    memory::SECRET,
    pipeline::App,
    storage::{row_to_episode, Store},
    supermemory::SuperMemory,
    AppState,
};
use chrono::Utc;
use rusqlite::{params, Result};
use serde::Serialize;
use std::{sync::Arc, time::Duration};

#[derive(Serialize)]
pub struct GraphStatus {
    connected: bool,
    enabled: bool,
    uploaded: u64,
    pending: u64,
    excluded: u64,
    legacy: u64,
    failed: u64,
    status: String,
    search_status: String,
}

pub(crate) fn eligible(ep: &Episode, denied: &[String]) -> bool {
    !crate::filter::denylist_hit(denied, &ep.app, ep.url.as_deref())
        && ep.text.trim().chars().count() >= 18
        && !SECRET.is_match(&ep.window_title)
        && !SECRET.is_match(&ep.text)
        && !ep
            .summary
            .as_ref()
            .is_some_and(|s| SECRET.is_match(&s.summary))
}

fn local_digest(text: &str) -> String {
    let mut sentences: Vec<_> = text
        .split_inclusive(['.', '!', '?', '\n'])
        .map(str::trim)
        .filter(|s| s.chars().count() >= 20 && !s.contains("://"))
        .enumerate()
        .collect();
    // Prefer sentences with useful detail; keep their original reading order.
    sentences.sort_by_key(|(_, s)| std::cmp::Reverse(crate::memory::terms(s).len().min(28)));
    sentences.truncate(3);
    sentences.sort_by_key(|(pos, _)| *pos);
    let selected = sentences
        .into_iter()
        .map(|(_, s)| s)
        .collect::<Vec<_>>()
        .join(" ");
    let value = if selected.is_empty() { text } else { &selected };
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(500)
        .collect()
}

impl Store {
    /// Extractive fallback, deliberately labelled and never overwriting a model answer.
    pub(crate) fn summarize_locally(&self, ep: &Episode) -> Result<()> {
        let summary = local_digest(&ep.text);
        let value = serde_json::json!({"summary":format!("Local excerpt · {summary}"),
            "entities":[],"time_commitments":[],"durable_candidates":[]});
        self.conn.lock().unwrap().execute(
            "UPDATE episodes SET summary=seal(?1) WHERE id=?2 AND summary IS NULL",
            params![value.to_string(), ep.id],
        )?;
        Ok(())
    }

    // Independent from model latency and the newest-first model queue. Keep the six
    // newest eligible rows available for AI enrichment until their normal timeout.
    fn backfill_summaries(&self) -> Result<()> {
        let now = Utc::now();
        let cutoff = crate::contracts::retention_cutoff(self.load_config().retention_days, now);
        let rows = {
            let db = self.conn.lock().unwrap();
            let mut stmt=db.prepare("SELECT e.id,e.started_at,e.ended_at,reveal(e.app),reveal(e.window_title),
                reveal(e.url),reveal(e.domain),reveal(e.text),reveal(e.headings),e.observation_ids,e.content_hash,
                NULL,e.ingested FROM episodes e JOIN graph_sync g ON g.episode_id=e.id
                LEFT JOIN local_evidence l ON l.episode_id=e.id
                WHERE e.summary IS NULL AND g.state='uploaded' AND e.started_at>=?1
                AND coalesce(l.forgotten,0)=0 ORDER BY e.started_at ASC LIMIT 32")?;
            let rows = stmt.query_map([cutoff], row_to_episode)?;
            rows.collect::<Result<Vec<_>>>()?
        };
        let denied = self.denylist();
        let max_age = (now - chrono::Duration::minutes(15)).to_rfc3339();
        let count = rows.len();
        for (index, ep) in rows.iter().enumerate() {
            if !self.capturing() {
                break;
            }
            if (index + 6 < count || ep.started_at < max_age) && eligible(ep, &denied) {
                self.summarize_locally(ep)?;
            }
        }
        Ok(())
    }
    fn graph_batch(&self) -> Result<Vec<(Episode, bool)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt=conn.prepare("SELECT e.id,e.started_at,e.ended_at,reveal(e.app),reveal(e.window_title),
            reveal(e.url),reveal(e.domain),reveal(e.text),reveal(e.headings),e.observation_ids,e.content_hash,
            reveal(e.summary),e.ingested,COALESCE(l.forgotten,0)
            FROM episodes e LEFT JOIN graph_sync g ON g.episode_id=e.id
            LEFT JOIN local_evidence l ON l.episode_id=e.id
            WHERE g.state IS NULL OR (g.state='failed' AND g.retry_at<=?1)
            ORDER BY e.started_at ASC LIMIT 24")?;
        let rows = stmt.query_map([Utc::now().timestamp()], |r| {
            Ok((row_to_episode(r)?, r.get(13)?))
        })?;
        rows.collect()
    }

    fn graph_result(
        &self,
        ep: &Episode,
        state: &str,
        usage: Option<(&str, u32, f64)>,
    ) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO graph_sync(episode_id,state,attempts,retry_at,legacy)
            VALUES(?1,?2,1,?3+60,?4) ON CONFLICT(episode_id) DO UPDATE SET
            state=excluded.state,attempts=attempts+1,retry_at=?3+min(3600,60*(1 << min(attempts,6)))",
            params![ep.id,state,Utc::now().timestamp(),ep.ingested])?;
        if let Some((month, tokens, usd)) = usage {
            tx.execute("UPDATE episodes SET ingested=1 WHERE id=?1", [&ep.id])?;
            tx.execute(
                "INSERT INTO sm_usage(month,tokens,usd) VALUES(?1,?2,?3)
            ON CONFLICT(month) DO UPDATE SET tokens=tokens+excluded.tokens,usd=usd+excluded.usd",
                params![month, tokens, usd],
            )?;
        }
        tx.execute("DELETE FROM ingest_queue WHERE id=?1", [&ep.id])?;
        tx.commit()
    }
}
impl App {
    pub fn graph_enabled(&self) -> bool {
        self.store
            .get_kv("graph_enabled")
            .is_ok_and(|v| v.as_deref().unwrap_or("1") == "1")
    }
    pub fn graph_status(&self) -> GraphStatus {
        let enabled = self.graph_enabled();
        let connected = self
            .store
            .get_kv("sm_key")
            .ok()
            .flatten()
            .is_some_and(|key| !key.is_empty());
        let (uploaded,pending,excluded,legacy,failed)=self.store.conn.lock().unwrap().query_row(
            "SELECT count(*) FILTER(WHERE state='uploaded'),count(*) FILTER(WHERE state IS NULL OR state='failed'),
            count(*) FILTER(WHERE state='excluded'),count(*) FILTER(WHERE COALESCE(legacy,ingested)=1),
            count(*) FILTER(WHERE state='failed') FROM episodes e LEFT JOIN graph_sync g ON g.episode_id=e.id",[],
            |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?))).unwrap_or_default();
        GraphStatus {
            connected,
            enabled,
            uploaded,
            pending,
            excluded,
            legacy,
            failed,
            status: self.graph_sync.lock().unwrap().clone(),
            search_status: self.graph_search.lock().unwrap().clone(),
        }
    }

    async fn sync_graph(&self) -> Result<u64> {
        let Some(key) = self.keys().2.filter(|v| !v.is_empty()) else {
            return Ok(20);
        };
        let cfg = self.store.load_config();
        let sm = SuperMemory::new(&key, &cfg.container_tag);
        let cutoff = crate::contracts::retention_cutoff(cfg.retention_days, Utc::now());
        let mut failures = 0;
        for (ep, forgotten) in self.store.graph_batch()? {
            if !self.graph_enabled() || !self.store.capturing() {
                break;
            }
            if forgotten || ep.started_at < cutoff || !eligible(&ep, &self.store.denylist()) {
                self.store.graph_result(&ep, "excluded", None)?;
                continue;
            }
            let payload = SuperMemory::episode_payload(&ep, &cfg.container_tag);
            let cost = SuperMemory::token_cost(&payload);
            let month = Utc::now().format("%Y-%m").to_string();
            if self.store.sm_usage(&month).1 + cost.usd > cfg.sm_monthly_usd {
                *self.graph_sync.lock().unwrap() =
                    "Monthly estimate reached. Remaining activity stays local.".into();
                return Ok(300);
            }
            // A reconciliation GET and POST share capacity with searches and profile reads.
            // Pace the backlog rather than exhausting that capacity in one burst.
            let started = tokio::time::Instant::now();
            match sm.add(payload).await {
                Ok(()) => {
                    self.store.graph_result(
                        &ep,
                        "uploaded",
                        Some((&month, cost.tokens, cost.usd)),
                    )?;
                    *self.graph_sync.lock().unwrap() =
                        "Synced eligible activity · processing continues in Supermemory".into();
                }
                Err(error) => {
                    failures += 1;
                    self.store.graph_result(&ep, "failed", None)?;
                    let code = [
                        "400", "401", "402", "403", "404", "409", "422", "429", "500", "503",
                    ]
                    .into_iter()
                    .find(|c| error.contains(c))
                    .unwrap_or("connection or service error");
                    *self.graph_sync.lock().unwrap() =
                        format!("Sync failed ({code}). Saved locally for retry.");
                    if failures >= 3 || matches!(code, "401" | "402" | "403" | "429") {
                        return Ok(90);
                    }
                }
            }
            tokio::time::sleep_until(started + Duration::from_millis(3000)).await;
        }
        Ok(3)
    }
}

#[tauri::command]
pub fn set_graph_enabled(
    state: tauri::State<AppState>,
    enabled: bool,
) -> std::result::Result<(), String> {
    let app = &state.0;
    app.store
        .set_kv("graph_enabled", if enabled { "1" } else { "0" })
        .map_err(|e| e.to_string())?;
    app.reset_capture();
    *app.profile.lock().unwrap() = None;
    *app.profile_at.lock().unwrap() = None;
    app.graph_search.lock().unwrap().clear();
    app.graph_sync.lock().unwrap().clear();
    Ok(())
}

/// Remove only a verified, locally owned source of the current card. A result ID
/// can point to a chunk or an inferred fact, so it is never a document ID.
#[tauri::command]
pub async fn remove_graph_source(
    state: tauri::State<'_, AppState>,
    memory_id: String,
    source_id: String,
) -> std::result::Result<(), String> {
    let app = &state.0;
    let selected = app
        .widget
        .lock()
        .unwrap()
        .suggestion
        .clone()
        .filter(|s| {
            s.memory_id == memory_id
                && s.source_label.is_some()
                && s.source_id.as_ref() == Some(&source_id)
        })
        .ok_or("This suggestion has changed.")?;
    let id = source_id
        .strip_prefix("graph:")
        .ok_or("Not a graph document.")?;
    let uploaded: bool = app
        .store
        .conn
        .lock()
        .unwrap()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM graph_sync WHERE episode_id=?1 AND state='uploaded')",
            [id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !uploaded {
        return Err("Source is not tracked on this device.".into());
    }
    let key = app.keys().2.ok_or("No Supermemory key.")?;
    SuperMemory::new(&key, &app.store.load_config().container_tag)
        .forget_custom_id(&source_id)
        .await?;
    {
        let mut db = app.store.conn.lock().unwrap();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE graph_sync SET state='excluded' WHERE episode_id=?1",
            [id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("UPDATE episodes SET ingested=(SELECT legacy FROM graph_sync WHERE episode_id=?1) WHERE id=?1",[id]).map_err(|e|e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
    }
    app.feedback("forget", &selected.memory_id);
    *app.profile.lock().unwrap() = None;
    *app.profile_at.lock().unwrap() = None;
    Ok(())
}

/// Presence check only: does not decrypt the key.
fn has_supermemory_key(app: &App) -> bool {
    app.store
        .get_kv("sm_key")
        .ok()
        .flatten()
        .is_some_and(|k| !k.is_empty())
}

pub fn spawn_workers(app: Arc<App>) {
    let backfill = app.clone();
    tauri::async_runtime::spawn(async move {
        // Local excerpt backfill only matters for rows already uploaded to Supermemory.
        // Without a key there is nothing to do, so check far less often.
        let mut wait = 8;
        loop {
            tokio::time::sleep(Duration::from_secs(wait)).await;
            if !has_supermemory_key(&backfill) {
                wait = 60;
                continue;
            }
            wait = 8;
            if !backfill.store.capturing() {
                wait = 60;
                continue;
            }
            let task = backfill.clone();
            if !matches!(
                tokio::task::spawn_blocking(move || task.store.backfill_summaries()).await,
                Ok(Ok(()))
            ) {
                *backfill.graph_sync.lock().unwrap() =
                    "Local excerpt processing failed. Retrying.".into();
            }
        }
    });
    for sync in [true, false] {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let mut delay = 1;
            loop {
                let mut changes = app.changes.subscribe();
                tokio::select! {
                    _=changes.changed()=>{},
                    _=tokio::time::sleep(Duration::from_secs(delay))=>{}
                }
                delay = 5;
                if !app.store.capturing() || !app.graph_enabled() {
                    delay = 60;
                    continue;
                }
                // Both cloud workers need a Supermemory key. Without one they only woke
                // the process every 5 s, so idle without a key they check once a minute.
                if !has_supermemory_key(&app) {
                    delay = 60;
                    continue;
                }
                tokio::select! {
                    biased;
                    _=changes.changed()=>{},
                    _=async{
                        if sync{
                            delay=app.sync_graph().await.unwrap_or_else(|_|{
                                *app.graph_sync.lock().unwrap()="Local queue unavailable · retrying".into();
                                30
                            });
                        }else{
                            app.recommend_for_latest().await;
                        }
                    }=>{}
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intelligence::fixture;
    #[test]
    fn graph_outbox_migrates_legacy_and_unsummarized_rows_without_replaying_raw_requests() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_owned();
        {
            let app = App::open(path.clone());
            let mut old = fixture(
                "old",
                "Atlas",
                "Atlas manages clinical appointment reminders.",
                20,
            );
            old.ingested = true;
            let new = fixture("new", "Maya", "Maya prefers oat milk with her coffee.", 5);
            app.store.insert_episode(&old).unwrap();
            app.store.insert_episode(&new).unwrap();
            app.store.enqueue_ingest("new", "v3 document").unwrap();
            assert_eq!(app.graph_status().pending, 2);
            assert_eq!(app.graph_status().legacy, 1);
            let batch = app.store.graph_batch().unwrap();
            assert_eq!(batch.len(), 2);
            assert!(batch[1].0.summary.is_none());
            app.store
                .graph_result(&old, "uploaded", Some(("2026-12", 7, 0.02)))
                .unwrap();
            app.store.graph_result(&new, "failed", None).unwrap();
            assert!(app.store.graph_batch().unwrap().is_empty());
            assert_eq!(app.graph_status().failed, 1);
            assert!(app.store.queued_ingest().is_empty());
        }
        let app = App::open(path);
        let s = app.graph_status();
        assert_eq!((s.pending, s.uploaded, s.legacy, s.failed), (1, 1, 1, 1));
        app.store
            .conn
            .lock()
            .unwrap()
            .execute("UPDATE graph_sync SET retry_at=0", [])
            .unwrap();
        let batch = app.store.graph_batch().unwrap();
        assert_eq!(batch[0].0.id, "new");
        app.store
            .graph_result(&batch[0].0, "uploaded", Some(("2026-12", 9, 0.01)))
            .unwrap();
        assert_eq!(app.store.sm_usage("2026-12").0, 16);
        assert_eq!(app.graph_status().pending, 0);
        app.store
            .delete_episodes(&["old".into(), "new".into()])
            .unwrap();
        assert_eq!(app.graph_status().uploaded, 0);
    }
    #[test]
    fn old_sources_make_progress_during_continuous_capture() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::open(dir.path().into());
        for i in 1..=9 {
            let ep = fixture(
                &i.to_string(),
                "Notes",
                "Maya prefers oat milk with coffee.",
                i,
            );
            app.store.insert_episode(&ep).unwrap();
            app.store
                .graph_result(&ep, "uploaded", Some(("2026-12", 9, 0.01)))
                .unwrap();
        }
        app.store.backfill_summaries().unwrap();
        assert_eq!(app.store.pending_unsummarized(20).len(), 9);
        app.store.set_kv("consented", "1").unwrap();
        app.store.set_kv("paused", "0").unwrap();
        app.store.backfill_summaries().unwrap();
        let remaining = app.store.pending_unsummarized(20);
        assert_eq!(remaining.len(), 6);
        assert_eq!(remaining[0].id, "1");
    }

    #[test]
    fn fallback_is_labelled_and_does_not_overwrite_a_model_summary() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::open(dir.path().into());
        let ep = fixture(
            "id",
            "Notes",
            "Maya usually orders oat milk with her morning coffee.",
            20,
        );
        app.store.insert_episode(&ep).unwrap();
        app.store.summarize_locally(&ep).unwrap();
        assert!(app.store.recent_snapshots(1).unwrap()[0]
            .summary
            .as_deref()
            .unwrap()
            .starts_with("Local excerpt"));
        let mut summary = app.store.pending_ingest().remove(0).summary.unwrap();
        summary.summary = "Model output".into();
        app.store.update_summary(&ep.id, &summary).unwrap();
        app.store.summarize_locally(&ep).unwrap();
        assert_eq!(
            app.store.recent_snapshots(1).unwrap()[0].summary.as_deref(),
            Some("Model output")
        );
    }

    #[test]
    fn graph_does_not_queue_sensitive_denied_or_forgotten_context() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::open(dir.path().into());
        let ep = fixture(
            "old",
            "Project Atlas",
            "Atlas helps clinics manage appointments.",
            5,
        );
        assert!(eligible(&ep, &[]));
        assert!(!eligible(&ep, &["browser".into()]));
        assert!(!eligible(
            &fixture("x", "My API key", "Some real-looking sensitive content", 1),
            &[]
        ));
        app.store.insert_episode(&ep).unwrap();
        app.store
            .forget_topic(&app.store.local_library().unwrap()[0].id)
            .unwrap();
        assert!(app.store.graph_batch().unwrap()[0].1);
        app.store.set_kv("graph_enabled", "0").unwrap();
        assert!(!app.graph_enabled());
    }
}
