use crate::domain::{AppConfig, FeedbackEvent, Reminder, StoredSnapshot};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::Digest;
use std::path::Path;
use std::sync::Mutex;

pub struct Store {
    pub(crate) conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let mut conn = Connection::open(path)?;
        for (name, transform) in [
            ("seal", crate::crypto::protect_text as fn(&str) -> Result<String,String>),
            ("reveal", crate::crypto::unprotect_text),
        ] {
            conn.create_scalar_function(name, 1, rusqlite::functions::FunctionFlags::SQLITE_DIRECTONLY, move |ctx| {
                ctx.get::<Option<String>>(0)?.map(|value| transform(&value)
                    .map_err(|e| rusqlite::Error::UserFunctionError(e.into()))).transpose()
            })?;
        }
        conn.execute_batch(
            "
            PRAGMA journal_mode=WAL; PRAGMA secure_delete=ON; PRAGMA foreign_keys=ON;
            CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS episodes (
                id TEXT PRIMARY KEY,
                started_at TEXT NOT NULL,
                ended_at TEXT NOT NULL,
                app TEXT NOT NULL,
                window_title TEXT NOT NULL,
                url TEXT,
                domain TEXT,
                text TEXT NOT NULL,
                headings TEXT NOT NULL,
                observation_ids TEXT NOT NULL,
                content_hash TEXT NOT NULL,
                summary TEXT,
                ingested INTEGER NOT NULL DEFAULT 0,
                collection_id TEXT,
                processing_attempts INTEGER NOT NULL DEFAULT 0,
                retry_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS graph_sync (
                episode_id TEXT PRIMARY KEY REFERENCES episodes(id) ON DELETE CASCADE,
                state TEXT NOT NULL CHECK(state IN ('uploaded','excluded','failed')),
                attempts INTEGER NOT NULL DEFAULT 0, retry_at INTEGER NOT NULL DEFAULT 0,
                legacy INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS ingest_queue (
                id TEXT PRIMARY KEY,
                payload TEXT NOT NULL,
                attempts INTEGER NOT NULL DEFAULT 0,
                last_error TEXT,
                collection_id TEXT
            );
            CREATE TABLE IF NOT EXISTS reminders (
                id TEXT PRIMARY KEY,
                episode_id TEXT NOT NULL,
                text TEXT NOT NULL,
                when_iso TEXT NOT NULL,
                created_at TEXT NOT NULL,
                fired INTEGER NOT NULL DEFAULT 0,
                undone INTEGER NOT NULL DEFAULT 0,
                source TEXT NOT NULL,
                collection_id TEXT
            );
            CREATE TABLE IF NOT EXISTS feedback (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                memory_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                at TEXT NOT NULL,
                app TEXT,
                domain TEXT
            );
            CREATE TABLE IF NOT EXISTS cooldowns (
                context_key TEXT PRIMARY KEY,
                until_iso TEXT NOT NULL,
                ms INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS recent_suggestions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                text TEXT NOT NULL,
                memory_id TEXT NOT NULL,
                at TEXT NOT NULL,
                collection_id TEXT
            );
            CREATE TABLE IF NOT EXISTS quota (
                provider TEXT PRIMARY KEY,
                day TEXT NOT NULL,
                requests INTEGER NOT NULL,
                exhausted INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS sm_usage (
                month TEXT PRIMARY KEY,
                tokens INTEGER NOT NULL,
                usd REAL NOT NULL
            );
            CREATE TABLE IF NOT EXISTS denylist (entry TEXT PRIMARY KEY);
            CREATE TABLE IF NOT EXISTS contracts (
                id TEXT PRIMARY KEY,
                version INTEGER NOT NULL,
                json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_ep_hash ON episodes(content_hash);
            CREATE INDEX IF NOT EXISTS idx_ep_time ON episodes(started_at DESC);
            CREATE TABLE IF NOT EXISTS local_evidence (
                episode_id TEXT PRIMARY KEY REFERENCES episodes(id) ON DELETE CASCADE,
                topic TEXT,
                payload TEXT,
                forgotten INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_evidence_topic ON local_evidence(topic);
            CREATE TABLE IF NOT EXISTS ai_evidence (
                episode_id TEXT PRIMARY KEY REFERENCES episodes(id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS memory_nodes (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS memory_edges (
                src TEXT NOT NULL,
                dst TEXT NOT NULL,
                rel TEXT NOT NULL,
                episode_id TEXT NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
                weight REAL NOT NULL,
                seen_at TEXT NOT NULL,
                PRIMARY KEY (src, dst, rel, episode_id)
            );
            CREATE INDEX IF NOT EXISTS idx_memory_edges_src ON memory_edges(src);
            CREATE INDEX IF NOT EXISTS idx_memory_edges_dst ON memory_edges(dst);
            CREATE INDEX IF NOT EXISTS idx_memory_edges_episode ON memory_edges(episode_id);
            CREATE TABLE IF NOT EXISTS memory_graph_indexed (
                episode_id TEXT PRIMARY KEY REFERENCES episodes(id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS tasks (
                id TEXT PRIMARY KEY,
                collection_id TEXT NOT NULL,
                task_key TEXT NOT NULL,
                text TEXT NOT NULL,
                status TEXT NOT NULL,
                evidence_id TEXT NOT NULL,
                owner TEXT NOT NULL,
                due_at TEXT,
                time_zone TEXT,
                next_check_at TEXT,
                snoozed_until TEXT,
                estimated_minutes INTEGER,
                manual_status TEXT,
                manual_due INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(collection_id, task_key)
            );
            CREATE INDEX IF NOT EXISTS idx_tasks_due ON tasks(collection_id,status,next_check_at);
            CREATE TABLE IF NOT EXISTS task_evidence (
                task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                evidence_id TEXT NOT NULL,
                PRIMARY KEY(task_id,evidence_id)
            );
            INSERT OR IGNORE INTO task_evidence(task_id,evidence_id)
                SELECT id,evidence_id FROM tasks;
            CREATE TABLE IF NOT EXISTS task_corrections (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                action TEXT NOT NULL,
                until_iso TEXT,
                at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS memory_uploads (
                episode_id TEXT PRIMARY KEY REFERENCES episodes(id) ON DELETE CASCADE,
                collection_id TEXT NOT NULL,
                document_id TEXT NOT NULL,
                upload_state TEXT NOT NULL,
                indexing_state TEXT NOT NULL,
                attempts INTEGER NOT NULL DEFAULT 0,
                retry_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_memory_uploads_retry
                ON memory_uploads(collection_id,upload_state,retry_at);
            DROP TRIGGER IF EXISTS refresh_local_summary;
            CREATE TRIGGER refresh_local_summary AFTER UPDATE OF summary ON episodes
            WHEN NOT EXISTS (SELECT 1 FROM ai_evidence WHERE episode_id=NEW.id)
            BEGIN
                DELETE FROM local_evidence WHERE episode_id=NEW.id AND forgotten=0;
                DELETE FROM memory_edges WHERE episode_id=NEW.id;
                DELETE FROM memory_graph_indexed WHERE episode_id=NEW.id;
            END;
            ",
        )?;
        // Additive migrations keep historical rows readable while making the new
        // collection boundary explicit. Untagged rows are never processed.
        for (table, column, declaration) in [
            ("tasks", "revision", "INTEGER NOT NULL DEFAULT 0"),
            ("task_evidence", "claim", "TEXT"),
            ("episodes", "collection_id", "TEXT"),
            ("episodes", "processing_attempts", "INTEGER NOT NULL DEFAULT 0"),
            ("episodes", "retry_at", "INTEGER NOT NULL DEFAULT 0"),
            ("ingest_queue", "collection_id", "TEXT"),
            ("reminders", "collection_id", "TEXT"),
            ("recent_suggestions", "collection_id", "TEXT"),
        ] {
            ensure_column(&conn, table, column, declaration)?;
        }
        let active_collection = conn
            .query_row("SELECT v FROM kv WHERE k='active_collection_id'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| format!("secondmemory-{}", uuid::Uuid::new_v4()));
        conn.execute(
            "INSERT OR IGNORE INTO kv(k,v) VALUES('active_collection_id',?1)",
            [&active_collection],
        )?;
        // Encrypt existing content atomically. Keep lookup IDs and timestamps indexable.
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if tx.pragma_query_value(None, "user_version", |row| row.get::<_,i64>(0))? == 0 {
            tx.execute_batch("
                UPDATE episodes SET app=seal(app), window_title=seal(window_title),
                    url=seal(url), domain=seal(domain), text=seal(text),
                    headings=seal(headings), summary=seal(summary);
                UPDATE reminders SET text=seal(text), source=seal(source);
                UPDATE recent_suggestions SET text=seal(text);
                UPDATE contracts SET json=seal(json);
                UPDATE ingest_queue SET payload=seal(payload), last_error=NULL;
                PRAGMA user_version=1;
            ")?;
        }
        tx.commit()?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn get_kv(&self, k: &str) -> rusqlite::Result<Option<String>> {
        self.conn
            .lock()
            .unwrap()
            .query_row("SELECT v FROM kv WHERE k=?1", [k], |r| r.get(0))
            .optional()
    }

    pub fn set_kv(&self, k: &str, v: &str) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO kv(k,v) VALUES(?1,?2) ON CONFLICT(k) DO UPDATE SET v=excluded.v",
            params![k, v],
        )?;
        Ok(())
    }

    /// Persistent namespace and cutoff for the new capture/recall pipeline.
    /// Existing rows have a NULL collection ID and remain archival only.
    pub fn active_collection_id(&self) -> String {
        self.get_kv("active_collection_id")
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn consented(&self) -> bool {
        self.get_kv("consented")
            .ok()
            .flatten()
            .as_deref()
            == Some("1")
    }

    pub fn capturing(&self) -> bool {
        if !self.consented() {
            return false;
        }
        self.get_kv("paused").ok().flatten().as_deref() == Some("0")
    }

    pub fn load_config(&self) -> AppConfig {
        self.get_kv("config")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_config(&self, cfg: &AppConfig) -> rusqlite::Result<()> {
        self.set_kv("config", &serde_json::to_string(cfg).unwrap())
    }

    pub fn episode_count(&self) -> u32 {
        self.conn
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM episodes", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as u32
    }

    pub fn denylist(&self) -> Vec<String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT entry FROM denylist").unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .filter_map(|x| x.ok())
            .collect()
    }

    pub fn add_denylist(&self, entry: &str) -> rusqlite::Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("INSERT OR IGNORE INTO denylist(entry) VALUES(?1)", [entry])?;
        Ok(())
    }

    pub fn remove_denylist(&self, entry: &str) -> rusqlite::Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM denylist WHERE entry=?1", [entry])?;
        Ok(())
    }

    pub fn insert_episode_json(&self, json: &str) -> rusqlite::Result<()> {
        let ep: crate::domain::Episode = serde_json::from_str(json).unwrap();
        self.insert_episode(&ep)
    }

    pub fn insert_episode(&self, ep: &crate::domain::Episode) -> rusqlite::Result<()> {
        let collection = self.active_collection_id();
        #[cfg(test)]
        let evidence = crate::memory::extract(ep);
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO episodes(id,started_at,ended_at,app,window_title,url,domain,text,headings,observation_ids,content_hash,summary,ingested,collection_id)
             VALUES(?1,?2,?3,seal(?4),seal(?5),seal(?6),seal(?7),seal(?8),seal(?9),?10,?11,seal(?12),?13,?14)",
            params![
                ep.id,
                ep.started_at,
                ep.ended_at,
                ep.app,
                ep.window_title,
                ep.url,
                ep.domain,
                ep.text,
                serde_json::to_string(&ep.headings).unwrap(),
                serde_json::to_string(&ep.observation_ids).unwrap(),
                ep.content_hash,
                ep.summary.as_ref().map(|s| serde_json::to_string(s).unwrap()),
                ep.ingested as i64,
                collection,
            ],
        )?;
        // Archive tests exercise the retired indexer explicitly. Production capture
        // never feeds the local graph or its recommendation engine.
        #[cfg(test)]
        crate::memory::record(&tx, &ep.id, evidence.as_ref())?;
        tx.commit()
    }

    pub fn active_episode_by_hash(&self, hash: &str) -> Option<crate::domain::Episode> {
        self.lookup_active_episode("content_hash", hash)
    }

    pub fn active_episode_by_id(&self, id: &str) -> Option<crate::domain::Episode> {
        self.lookup_active_episode("id", id)
    }

    fn lookup_active_episode(&self, column: &str, value: &str) -> Option<crate::domain::Episode> {
        self.conn
            .lock()
            .unwrap()
            .query_row(
                &format!("{ACTIVE_EPISODES} AND {column}=?1
                          ORDER BY summary IS NOT NULL DESC,started_at DESC LIMIT 1"),
                [value],
                row_to_episode,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn active_episode_exists_hash(&self, hash: &str) -> bool {
        self.conn.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM episodes WHERE content_hash=?1
             AND collection_id=(SELECT v FROM kv WHERE k='active_collection_id'))",
            [hash],
            |row| row.get(0),
        ).unwrap_or(false)
    }

    pub fn forget_active_memory_source(&self, id: &str) -> rusqlite::Result<bool> {
        let changed = self.conn.lock().unwrap().execute(
            "INSERT INTO graph_sync(episode_id,state,legacy)
             SELECT id,'excluded',0 FROM episodes WHERE id=?1
               AND collection_id=(SELECT v FROM kv WHERE k='active_collection_id')
             ON CONFLICT(episode_id) DO UPDATE SET state='excluded'",
            [id],
        )?;
        Ok(changed > 0)
    }

    pub fn pending_task_evidence(&self) -> rusqlite::Result<bool> {
        Ok(!self.pending_eligible_episodes(1, None)?.is_empty())
    }

    // Reconnect checks include delayed retries, whereas the worker only takes
    // rows whose backoff has elapsed. Both apply the same eligibility filter.
    pub fn pending_eligible_episodes(
        &self,
        limit: usize,
        now: Option<chrono::DateTime<chrono::Utc>>,
    ) -> rusqlite::Result<Vec<crate::domain::Episode>> {
        let denied = self.denylist();
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "{ACTIVE_EPISODES} AND summary IS NULL AND processing_attempts<8
             AND (?1 IS NULL OR retry_at<=?1) ORDER BY started_at DESC"
        ))?;
        let rows = stmt.query_map([now.map(|time| time.timestamp())], row_to_episode)?;
        rows.filter_map(|row| match row {
            Ok(episode) if !crate::graph::eligible(&episode, &denied) => None,
            result => Some(result),
        })
        .take(limit)
        .collect()
    }

    #[cfg(test)]
    pub fn pending_unsummarized(&self, limit: usize) -> Vec<crate::domain::Episode> {
        self.pending_unsummarized_at(limit, chrono::Utc::now())
    }

    #[cfg(test)]
    pub fn pending_unsummarized_at(
        &self,
        limit: usize,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Vec<crate::domain::Episode> {
        let collection = self.active_collection_id();
        let conn = self.conn.lock().unwrap();
        let now = now.timestamp();
        let mut stmt = conn
            .prepare(
                "SELECT id,started_at,ended_at,reveal(app),reveal(window_title),reveal(url),reveal(domain),reveal(text),reveal(headings),observation_ids,content_hash,reveal(summary),ingested
                 FROM episodes WHERE summary IS NULL AND collection_id=?2
                 AND processing_attempts<8 AND retry_at<=?3 AND NOT EXISTS
                (SELECT 1 FROM graph_sync WHERE episode_id=episodes.id AND state='excluded')
                AND NOT EXISTS (SELECT 1 FROM local_evidence WHERE episode_id=episodes.id AND forgotten=1)
                ORDER BY started_at DESC LIMIT ?1",
            )
            .unwrap();
        stmt.query_map(params![limit as i64, collection, now], row_to_episode)
            .unwrap()
            .filter_map(|x| x.ok())
            .collect()
    }

    pub fn note_processing_failure(&self, ids: &[String], now: chrono::DateTime<chrono::Utc>) {
        if ids.is_empty() {
            return;
        }
        let conn = self.conn.lock().unwrap();
        for id in ids {
            // Retry with a bounded exponential backoff. Rows remain local after the
            // final attempt; no raw fallback is uploaded in their place.
            let _ = conn.execute(
                "UPDATE episodes SET processing_attempts=processing_attempts+1,
                 retry_at=?2+MIN(86400,30*(1<<MIN(processing_attempts,8))) WHERE id=?1",
                params![id, now.timestamp()],
            );
        }
    }

    pub fn pending_ingest(&self) -> Vec<crate::domain::Episode> {
        self.pending_ingest_at(chrono::Utc::now())
    }

    pub fn pending_ingest_at(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Vec<crate::domain::Episode> {
        let collection = self.active_collection_id();
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT id,started_at,ended_at,reveal(app),reveal(window_title),reveal(url),reveal(domain),reveal(text),reveal(headings),observation_ids,content_hash,reveal(summary),ingested
                 FROM episodes WHERE ingested=0 AND summary IS NOT NULL AND collection_id=?1
                 AND NOT EXISTS(SELECT 1 FROM graph_sync WHERE episode_id=episodes.id AND state='excluded')
                 AND (NOT EXISTS(SELECT 1 FROM memory_uploads u WHERE u.episode_id=episodes.id)
                 OR EXISTS(SELECT 1 FROM memory_uploads u WHERE u.episode_id=episodes.id
                 AND u.upload_state='failed' AND u.attempts<8 AND u.retry_at<=?2)) ORDER BY started_at",
            )
            .unwrap();
        stmt.query_map(params![collection, now.timestamp()], row_to_episode)
            .unwrap()
            .filter_map(|x| x.ok())
            .collect()
    }

    pub fn recent_snapshots(&self, limit: usize) -> rusqlite::Result<Vec<StoredSnapshot>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id,started_at,ended_at,reveal(app),reveal(window_title),reveal(url),reveal(domain),reveal(text),reveal(summary),ingested
             FROM episodes ORDER BY started_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit.clamp(1, 100) as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, i64>(9)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, started_at, ended_at, app, window_title, url, domain, text, summary_raw, ingested) = row?;
            let summary = summary_raw
                .map(|raw| {
                    if let Ok(parsed) = serde_json::from_str::<crate::domain::EpisodeSummary>(&raw) {
                        parsed.summary
                    } else {
                        raw
                    }
                })
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            out.push(StoredSnapshot {
                id,
                started_at,
                ended_at,
                app,
                window_title,
                url,
                domain,
                summary,
                excerpt: summarize_excerpt(&text, 220),
                chars: text.chars().count() as u32,
                ingested: ingested != 0,
            });
        }
        Ok(out)
    }

    pub fn mark_ingested(&self, id: &str) -> rusqlite::Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("UPDATE episodes SET ingested=1 WHERE id=?1", [id])?;
        tx.execute("DELETE FROM ingest_queue WHERE id=?1", [id])?;
        tx.commit()
    }

    pub fn update_summary(
        &self,
        id: &str,
        summary: &crate::domain::EpisodeSummary,
    ) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE episodes SET summary=seal(?1) WHERE id=?2",
            params![serde_json::to_string(summary).unwrap(), id],
        )?;
        Ok(())
    }

    pub fn enqueue_ingest(&self, id: &str, payload: &str) -> rusqlite::Result<()> {
        let collection = self.active_collection_id();
        self.conn.lock().unwrap().execute(
            "INSERT OR IGNORE INTO ingest_queue(id,payload,attempts,last_error,collection_id) VALUES(?1,seal(?2),0,NULL,?3)",
            params![id, payload, collection],
        )?;
        Ok(())
    }

    pub fn queued_ingest(&self) -> Vec<(String, String, i64)> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT id,reveal(payload),attempts FROM ingest_queue")
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .filter_map(|x| x.ok())
            .collect()
    }

    pub fn dequeue_ingest(&self, id: &str) -> rusqlite::Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM ingest_queue WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn bump_ingest_attempt(&self, id: &str, err: &str) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE ingest_queue SET attempts=attempts+1, last_error=seal(?1) WHERE id=?2",
            params![err, id],
        )?;
        Ok(())
    }

    #[cfg(test)]
    pub fn add_reminder(&self, r: &Reminder) -> rusqlite::Result<()> {
        let collection = self.active_collection_id();
        self.conn.lock().unwrap().execute(
            "INSERT OR IGNORE INTO reminders(id,episode_id,text,when_iso,created_at,fired,undone,source,collection_id)
             VALUES(?1,?2,seal(?3),?4,?5,?6,?7,seal(?8),?9)",
            params![
                r.id,
                r.episode_id,
                r.text,
                r.when_iso,
                r.created_at,
                r.fired as i64,
                r.undone as i64,
                r.source,
                collection
            ],
        )?;
        Ok(())
    }

    #[cfg(test)]
    pub fn reminder_exists(&self, text: &str, when_iso: &str) -> bool {
        self.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT 1 FROM reminders WHERE when_iso=?2 AND reveal(text)=?1 AND undone=0 LIMIT 1",
                params![text, when_iso],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    pub fn reminders(&self) -> Vec<Reminder> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT id,episode_id,reveal(text),when_iso,created_at,fired,undone,reveal(source) FROM reminders ORDER BY when_iso")
            .unwrap();
        stmt.query_map([], |r| {
            Ok(Reminder {
                id: r.get(0)?,
                episode_id: r.get(1)?,
                text: r.get(2)?,
                when_iso: r.get(3)?,
                created_at: r.get(4)?,
                fired: r.get::<_, i64>(5)? != 0,
                undone: r.get::<_, i64>(6)? != 0,
                source: r.get(7)?,
            })
        })
        .unwrap()
        .filter_map(|x| x.ok())
        .collect()
    }

    #[cfg(test)]
    pub fn active_reminders(&self) -> Vec<Reminder> {
        let collection = self.active_collection_id();
        self.reminders()
            .into_iter()
            .filter(|r| {
                self.conn.lock().unwrap().query_row(
                    "SELECT EXISTS(SELECT 1 FROM reminders WHERE id=?1 AND collection_id=?2)",
                    params![r.id, collection],
                    |row| row.get::<_, bool>(0),
                ).unwrap_or(false)
            })
            .collect()
    }

    pub fn undo_reminder(&self, id: &str) -> rusqlite::Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("UPDATE reminders SET undone=1 WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn list_tasks(&self) -> rusqlite::Result<Vec<crate::domain::TrackedTask>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!("{ACTIVE_TASKS} ORDER BY created_at DESC"))?;
        let rows = stmt.query_map([], row_to_task)?;
        rows.collect()
    }

    #[cfg(test)]
    pub fn task(&self, id: &str) -> rusqlite::Result<Option<crate::domain::TrackedTask>> {
        Ok(self.task_with_revision(id)?.map(|(task, _)| task))
    }

    pub fn task_with_revision(&self, id: &str) -> rusqlite::Result<Option<(crate::domain::TrackedTask, i64)>> {
        self.conn.lock().unwrap().query_row(
            &format!("{ACTIVE_TASKS} AND id=?1"),
            [id],
            row_to_task_with_revision,
        ).optional()
    }

    #[cfg(test)]
    pub fn due_tasks(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> rusqlite::Result<Vec<crate::domain::TrackedTask>> {
        Ok(self.due_tasks_with_revisions(now)?.into_iter().map(|(task, _)| task).collect())
    }

    pub fn due_tasks_with_revisions(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> rusqlite::Result<Vec<(crate::domain::TrackedTask, i64)>> {
        Ok(self.open_tasks_with_revisions(now)?.into_iter().filter(|(task, _)| {
            task.next_check_at.as_deref().is_some_and(|at| time_not_after(at, &now))
        }).collect())
    }

    pub fn open_tasks_with_revisions(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> rusqlite::Result<Vec<(crate::domain::TrackedTask, i64)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "{ACTIVE_TASKS} AND status='open' AND owner='user' ORDER BY created_at DESC"
        ))?;
        let rows = stmt.query_map([], row_to_task_with_revision)?;
        let tasks = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(tasks.into_iter().filter(|(task, _)| {
            task.due_at.as_deref().is_none_or(|at| !task_expired(at, &now))
                && task.snoozed_until.as_deref().is_none_or(|at| time_not_after(at, &now))
        }).collect())
    }

    /// Tasks the extraction model may match new messages against: open ones and
    /// those closed recently, so a repeated message is not tracked twice.
    pub fn tasks_for_extraction(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> rusqlite::Result<Vec<crate::domain::TrackedTask>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "{ACTIVE_TASKS} AND (status='open' OR updated_at>=?1)
             ORDER BY status='open' DESC, updated_at DESC LIMIT 20"
        ))?;
        let since = (now - chrono::Duration::days(14)).to_rfc3339();
        let rows = stmt.query_map([since], row_to_task)?;
        let mut tasks = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        tasks.retain(|task| !crate::memory::SECRET.is_match(&task.text));
        Ok(tasks)
    }

    pub fn apply_extracted_task(
        &self,
        extracted: &crate::domain::ExtractedTask,
        evidence_id: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> rusqlite::Result<()> {
        let hashed_key = hex::encode(sha2::Sha256::digest(extracted.key.as_bytes()));
        let claim = task_claim(extracted);
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let collection: String = tx.query_row(
            "SELECT v FROM kv WHERE k='active_collection_id'",
            [],
            |row| row.get(0),
        )?;
        let existing = tx.query_row(
            // The key is a known task's ID when the model matched an existing task.
            &format!("{ACTIVE_TASKS} AND (id=?1 OR task_key=?2) ORDER BY id=?1 DESC LIMIT 1"),
            params![extracted.key, hashed_key],
            row_to_task,
        ).optional()?;
        let task_key = existing.as_ref().map_or(hashed_key, |task| task.task_key.clone());
        let status = match extracted.status.as_str() {
            "done" => "done",
            "cancelled" => "cancelled",
            _ => "open",
        };
        let mut due_at = extracted.due_at.as_deref();
        let mut time_zone = extracted.time_zone.as_deref();
        if let Some(old) = &existing {
            // The same message is captured again under a new ID on every visit.
            let seen: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM task_evidence WHERE task_id=?1 AND claim=?2)",
                params![old.id, claim],
                |row| row.get(0),
            )?;
            let is_new = tx.execute(
                "INSERT OR IGNORE INTO task_evidence(task_id,evidence_id,claim) VALUES(?1,?2,?3)",
                params![old.id, evidence_id, claim],
            )? != 0;
            // Only the user reopens a closed task. A new request gets a new key.
            let reopens = old.status != "open" && status == "open";
            if !is_new
                || seen
                || reopens
                || matches!(old.manual_status.as_deref(), Some("done" | "not_mine"))
            {
                return tx.commit();
            }
            // Evidence without a deadline does not cancel a known one.
            if old.manual_due || due_at.is_none() {
                due_at = old.due_at.as_deref();
                time_zone = old.time_zone.as_deref();
            }
        }
        let next_check_at = if status == "open" {
            let kept = existing.as_ref().and_then(|old| old.next_check_at.clone());
            let snoozed = existing.as_ref().is_some_and(|old| {
                old.snoozed_until.as_deref().is_some_and(|until| !time_not_after(until, &now))
            });
            match due_at {
                Some(due) if !snoozed => task_next_check(due, extracted.estimated_minutes, now),
                _ => kept,
            }
        } else {
            None
        };
        let id = existing
            .as_ref()
            .map(|task| task.id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let now_iso = now.to_rfc3339();
        tx.execute(
            "INSERT INTO tasks(id,collection_id,task_key,text,status,evidence_id,owner,due_at,
             time_zone,next_check_at,snoozed_until,estimated_minutes,created_at,updated_at)
             VALUES(?1,?2,?3,seal(?4),?5,?6,?7,?8,?9,?10,NULL,?11,?12,?12)
             ON CONFLICT(collection_id,task_key) DO UPDATE SET
             text=excluded.text,status=excluded.status,evidence_id=excluded.evidence_id,
             owner=excluded.owner,due_at=excluded.due_at,time_zone=excluded.time_zone,
             next_check_at=excluded.next_check_at,estimated_minutes=excluded.estimated_minutes,
             updated_at=excluded.updated_at,revision=tasks.revision+1",
            params![
                id,
                collection,
                task_key,
                extracted.text,
                status,
                evidence_id,
                extracted.owner,
                due_at,
                time_zone,
                next_check_at,
                extracted.estimated_minutes.map(i64::from),
                now_iso,
            ],
        )?;
        if existing.is_none() {
            tx.execute(
                "INSERT INTO task_evidence(task_id,evidence_id,claim) VALUES(?1,?2,?3)",
                params![id, evidence_id, claim],
            )?;
        }
        tx.commit()
    }

    pub fn task_action(
        &self,
        id: &str,
        action: &str,
        until: Option<&str>,
        now: chrono::DateTime<chrono::Utc>,
    ) -> rusqlite::Result<bool> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let Some(task) = tx.query_row(
            &format!("{ACTIVE_TASKS} AND id=?1"),
            [id],
            row_to_task,
        ).optional()? else {
            return Ok(false);
        };
        let mut status = task.status.clone();
        let mut manual_status = task.manual_status.clone();
        let mut manual_due = task.manual_due;
        let mut due_at = task.due_at.clone();
        let snoozed_until;
        let default_snooze = (now + chrono::Duration::hours(1)).to_rfc3339();
        match action {
            "done" | "not_mine" => {
                status = action.into();
                manual_status = Some(action.into());
                snoozed_until = None;
            }
            "snooze" => {
                snoozed_until = Some(until.unwrap_or(&default_snooze).to_string());
            }
            "reopen" => {
                status = "open".into();
                manual_status = Some("reopen".into());
                snoozed_until = None;
            }
            "reschedule" => {
                let Some(until) = until else {
                    return Ok(false);
                };
                due_at = Some(until.to_string());
                manual_due = true;
                status = "open".into();
                manual_status = Some("reopen".into());
                snoozed_until = None;
            }
            _ => return Ok(false),
        }
        let next_check_at = if action == "snooze" && status == "open" {
            // Come back when the snooze ends, with or without a deadline.
            snoozed_until.clone()
        } else if status == "open" {
            due_at
                .as_deref()
                .and_then(|due| task_next_check(due, task.estimated_minutes, now))
        } else {
            None
        };
        tx.execute(
            "UPDATE tasks SET status=?2,manual_status=?3,manual_due=?4,due_at=?5,
             snoozed_until=?6,next_check_at=?7,updated_at=?8,revision=revision+1 WHERE id=?1",
            params![
                id,
                status,
                manual_status,
                manual_due as i64,
                due_at,
                snoozed_until,
                next_check_at,
                now.to_rfc3339()
            ],
        )?;
        tx.execute(
            "INSERT INTO task_corrections(task_id,action,until_iso,at) VALUES(?1,?2,?3,?4)",
            params![id, action, until, now.to_rfc3339()],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn note_task_check(
        &self,
        id: &str,
        revision: i64,
        shown: bool,
        now: chrono::DateTime<chrono::Utc>,
    ) -> rusqlite::Result<bool> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let row: Option<Option<String>> = tx.query_row(
            "SELECT due_at FROM tasks WHERE id=?1 AND revision=?2 AND status='open'
             AND collection_id=(SELECT v FROM kv WHERE k='active_collection_id')",
            params![id, revision],
            |row| row.get(0),
        ).optional()?;
        let Some(due) = row else {
            return Ok(false);
        };
        let due = due
            .and_then(|due| chrono::DateTime::parse_from_rfc3339(&due).ok())
            .map(|due| due.with_timezone(&chrono::Utc));
        let next = match due {
            Some(due) if due > now => {
                // Leave time for the pipeline's polling interval before the deadline.
                let lead = chrono::Duration::seconds(30).min((due - now) / 2);
                Some((now + chrono::Duration::minutes(30)).min(due - lead))
            }
            // Overdue: at most one check a day until the task expires.
            Some(_) => Some(now + chrono::Duration::days(1)),
            // An undated task is only due after a snooze. Retry until it is shown once.
            None if shown => None,
            None => Some(now + chrono::Duration::hours(1)),
        };
        tx.execute(
            "UPDATE tasks SET next_check_at=?2,revision=revision+1 WHERE id=?1",
            params![id, next.map(|next| next.to_rfc3339())],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn mark_memory_upload(
        &self,
        episode_id: &str,
        document_id: &str,
        indexed: bool,
    ) -> rusqlite::Result<()> {
        self.mark_memory_upload_with_indexing(
            episode_id,
            document_id,
            if indexed { "indexed" } else { "pending" },
        )
    }

    pub fn mark_memory_upload_with_indexing(
        &self,
        episode_id: &str,
        document_id: &str,
        indexing_state: &str,
    ) -> rusqlite::Result<()> {
        let collection = self.active_collection_id();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO memory_uploads(episode_id,collection_id,document_id,upload_state,indexing_state,attempts,retry_at)
             VALUES(?1,?2,?3,'uploaded',?4,0,0)
             ON CONFLICT(episode_id) DO UPDATE SET document_id=excluded.document_id,
             upload_state='uploaded',indexing_state=excluded.indexing_state,retry_at=0",
            params![episode_id, collection, document_id, indexing_state],
        )?;
        tx.execute("UPDATE episodes SET ingested=1 WHERE id=?1", [episode_id])?;
        tx.execute("DELETE FROM ingest_queue WHERE id=?1", [episode_id])?;
        tx.commit()
    }

    pub fn pending_memory_indexing(&self) -> rusqlite::Result<Vec<(String, String, bool)>> {
        let collection = self.active_collection_id();
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT episode_id,document_id,indexing_state='reprocessed' FROM memory_uploads
             WHERE collection_id=?1 AND upload_state='uploaded' AND indexing_state IN ('pending','reprocessed')
             AND NOT EXISTS(SELECT 1 FROM graph_sync WHERE episode_id=memory_uploads.episode_id AND state='excluded')",
        )?;
        let rows = stmt.query_map([collection], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
        rows.collect()
    }

    pub fn set_memory_indexing(&self, episode_id: &str, state: &str) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE memory_uploads SET indexing_state=?2 WHERE episode_id=?1",
            params![episode_id, state],
        )?;
        Ok(())
    }

    #[cfg(test)]
    pub fn memory_upload_state(&self, episode_id: &str) -> Option<(String, String)> {
        self.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT upload_state,indexing_state FROM memory_uploads WHERE episode_id=?1",
                [episode_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok()
    }

    pub fn note_memory_upload_failure(&self, episode_id: &str) -> rusqlite::Result<()> {
        self.note_memory_upload_failure_at(episode_id, chrono::Utc::now())
    }

    pub fn note_memory_upload_failure_at(
        &self,
        episode_id: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> rusqlite::Result<()> {
        let collection = self.active_collection_id();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO memory_uploads(episode_id,collection_id,document_id,upload_state,indexing_state,attempts,retry_at)
             VALUES(?1,?2,?3,'failed','pending',1,?4)
             ON CONFLICT(episode_id) DO UPDATE SET upload_state='failed',attempts=attempts+1,
             retry_at=?4+MIN(86400,30*(1<<MIN(attempts,8)))",
            params![episode_id, collection, format!("memory:{episode_id}"), now.timestamp() + 30],
        )?;
        conn.execute("UPDATE episodes SET ingested=0 WHERE id=?1", [episode_id])?;
        Ok(())
    }

    pub fn add_feedback(&self, memory_id: &str, ev: &FeedbackEvent) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO feedback(memory_id,kind,at,app,domain) VALUES(?1,?2,?3,?4,?5)",
            params![memory_id, ev.kind, ev.at, ev.app, ev.domain],
        )?;
        Ok(())
    }

    pub fn recent_feedback(&self, app: &str, domain: Option<&str>, n: usize) -> Vec<(String, String)> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT kind, memory_id FROM feedback WHERE app=?1 AND (domain IS ?2 OR ?2 IS NULL) ORDER BY id DESC LIMIT ?3",
            )
            .unwrap();
        stmt.query_map(params![app, domain, n as i64], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .filter_map(|x| x.ok())
            .collect()
    }

    pub fn wrong_votes(&self, memory_id: &str) -> u32 {
        self.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM feedback WHERE memory_id=?1 AND kind='wrong'",
                [memory_id],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0) as u32
    }

    pub fn cooldown_until(&self, key: &str) -> Option<(String, i64)> {
        self.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT until_iso, ms FROM cooldowns WHERE context_key=?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_cooldown(&self, key: &str, until_iso: &str, ms: i64) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO cooldowns(context_key,until_iso,ms) VALUES(?1,?2,?3)
             ON CONFLICT(context_key) DO UPDATE SET until_iso=excluded.until_iso, ms=excluded.ms",
            params![key, until_iso, ms],
        )?;
        Ok(())
    }

    pub fn push_recent_suggestion(&self, text: &str, memory_id: &str, at: &str) -> rusqlite::Result<()> {
        let collection = self.active_collection_id();
        self.conn.lock().unwrap().execute(
            "INSERT INTO recent_suggestions(text,memory_id,at,collection_id) VALUES(seal(?1),?2,?3,?4)",
            params![text, memory_id, at, collection],
        )?;
        Ok(())
    }

    pub fn recent_suggestion_texts(&self, n: usize) -> Vec<String> {
        let collection = self.active_collection_id();
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT reveal(text) FROM recent_suggestions WHERE collection_id=?2 ORDER BY id DESC LIMIT ?1")
            .unwrap();
        stmt.query_map(params![n as i64, collection], |r| r.get(0))
            .unwrap()
            .filter_map(|x| x.ok())
            .collect()
    }

    pub fn add_sm_tokens(&self, month: &str, tokens: u32, usd: f64) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO sm_usage(month,tokens,usd) VALUES(?1,?2,?3)
             ON CONFLICT(month) DO UPDATE SET tokens=tokens+excluded.tokens, usd=usd+excluded.usd",
            params![month, tokens as i64, usd],
        )?;
        Ok(())
    }

    pub fn sm_usage(&self, month: &str) -> (u32, f64) {
        self.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT tokens, usd FROM sm_usage WHERE month=?1",
                [month],
                |r| Ok((r.get::<_, i64>(0)? as u32, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or((0, 0.0))
    }

    pub fn quota_get(&self, provider: &str, day: &str) -> (u32, bool) {
        let row = self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT requests, exhausted, day FROM quota WHERE provider=?1",
                [provider],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)),
            )
            .optional()
            .ok()
            .flatten();
        match row {
            Some((n, ex, d)) if d == day => (n as u32, ex != 0),
            _ => (0, false),
        }
    }

    pub fn quota_set(&self, provider: &str, day: &str, requests: u32, exhausted: bool) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO quota(provider,day,requests,exhausted) VALUES(?1,?2,?3,?4)
             ON CONFLICT(provider) DO UPDATE SET day=excluded.day, requests=excluded.requests, exhausted=excluded.exhausted",
            params![provider, day, requests as i64, exhausted as i64],
        )?;
        Ok(())
    }

    pub fn save_contract(&self, id: &str, version: u32, json: &str) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO contracts(id,version,json) VALUES(?1,?2,seal(?3))
             ON CONFLICT(id) DO UPDATE SET version=excluded.version, json=excluded.json",
            params![id, version as i64, json],
        )?;
        Ok(())
    }

    pub fn delete_contract(&self, id: &str) -> rusqlite::Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM contracts WHERE id=?1", [id])?;
        Ok(())
    }

    /// Expired episodes in the active collection, and whether an upload of each
    /// was ever attempted. An attempt that looked failed may still have arrived.
    pub fn old_episode_ids(&self, before_iso: &str) -> Vec<(String, bool)> {
        let collection = self.active_collection_id();
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT id,EXISTS(SELECT 1 FROM memory_uploads u WHERE u.episode_id=episodes.id)
                 FROM episodes WHERE started_at < ?1 AND collection_id=?2",
            )
            .unwrap();
        stmt.query_map(params![before_iso, collection], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .filter_map(|x| x.ok())
            .collect()
    }

    pub fn delete_episodes(&self, ids: &[String]) -> rusqlite::Result<()> {
        let conn = self.conn.lock().unwrap();
        for id in ids {
            conn.execute("DELETE FROM ingest_queue WHERE id=?1", [id])?;
            conn.execute("DELETE FROM episodes WHERE id=?1", [id])?;
        }
        Ok(())
    }
}

fn ensure_column(
    conn: &Connection,
    table: &str,
    column: &str,
    declaration: &str,
) -> rusqlite::Result<()> {
    let sql = format!("PRAGMA table_info({table})");
    let mut stmt = conn.prepare(&sql)?;
    let exists = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .filter_map(|row| row.ok())
        .any(|name| name == column);
    if !exists {
        conn.execute(
            &format!("ALTER TABLE {table} ADD COLUMN {column} {declaration}"),
            [],
        )?;
    }
    Ok(())
}

const ACTIVE_EPISODES: &str = "SELECT id,started_at,ended_at,reveal(app),reveal(window_title),
    reveal(url),reveal(domain),reveal(text),reveal(headings),observation_ids,content_hash,
    reveal(summary),ingested
    FROM episodes WHERE collection_id=(SELECT v FROM kv WHERE k='active_collection_id')
    AND NOT EXISTS (SELECT 1 FROM graph_sync WHERE episode_id=episodes.id AND state='excluded')
    AND NOT EXISTS (SELECT 1 FROM local_evidence WHERE episode_id=episodes.id AND forgotten=1)";

const ACTIVE_TASKS: &str = "SELECT id,task_key,reveal(text),status,evidence_id,owner,due_at,
    time_zone,next_check_at,snoozed_until,estimated_minutes,manual_status,manual_due,revision
    FROM tasks WHERE collection_id=(SELECT v FROM kv WHERE k='active_collection_id')";

fn row_to_task_with_revision(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<(crate::domain::TrackedTask, i64)> {
    Ok((row_to_task(row)?, row.get(13)?))
}

fn row_to_task(row: &rusqlite::Row<'_>) -> rusqlite::Result<crate::domain::TrackedTask> {
    Ok(crate::domain::TrackedTask {
        id: row.get(0)?,
        task_key: row.get(1)?,
        text: row.get(2)?,
        status: row.get(3)?,
        evidence_id: row.get(4)?,
        owner: row.get(5)?,
        due_at: row.get(6)?,
        time_zone: row.get(7)?,
        next_check_at: row.get(8)?,
        snoozed_until: row.get(9)?,
        estimated_minutes: row.get::<_, Option<i64>>(10)?.map(|v| v.max(0) as u32),
        manual_status: row.get(11)?,
        manual_due: row.get::<_, i64>(12)? != 0,
    })
}

pub(crate) fn time_not_after(value: &str, now: &chrono::DateTime<chrono::Utc>) -> bool {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .is_some_and(|value| value.with_timezone(&chrono::Utc) <= *now)
}

/// Overdue tasks can still be raised for a week. Older ones only stay in the list.
pub(crate) fn task_expired(due: &str, now: &chrono::DateTime<chrono::Utc>) -> bool {
    time_not_after(due, &(*now - chrono::Duration::days(7)))
}

/// Identifies what a message said about a task, independent of the capture.
/// Hashed because the quote is private text.
fn task_claim(task: &crate::domain::ExtractedTask) -> String {
    let quote = task
        .evidence
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let due = task
        .due_at
        .as_deref()
        .and_then(|due| chrono::DateTime::parse_from_rfc3339(due).ok())
        .map(|due| due.timestamp());
    hex::encode(sha2::Sha256::digest(format!("{quote}|{}|{due:?}", task.status)))
}

fn task_next_check(
    due: &str,
    estimated_minutes: Option<u32>,
    _now: chrono::DateTime<chrono::Utc>,
) -> Option<String> {
    let due = chrono::DateTime::parse_from_rfc3339(due).ok()?;
    let effort = i64::from(estimated_minutes.unwrap_or(30).clamp(5, 480));
    let lead = if effort >= 120 {
        chrono::Duration::hours(24) + chrono::Duration::minutes(effort)
    } else {
        chrono::Duration::hours(2).max(chrono::Duration::minutes(effort * 2))
    };
    Some((due - lead).to_rfc3339())
}

fn summarize_excerpt(text: &str, max_chars: usize) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = normalized.chars().take(max_chars).collect();
    if normalized.chars().count() > max_chars {
        out.push('…');
    }
    out
}

pub(crate) fn row_to_episode(r: &rusqlite::Row) -> rusqlite::Result<crate::domain::Episode> {
    let headings: String = r.get(8)?;
    let obs: String = r.get(9)?;
    let summary: Option<String> = r.get(11)?;
    Ok(crate::domain::Episode {
        id: r.get(0)?,
        started_at: r.get(1)?,
        ended_at: r.get(2)?,
        app: r.get(3)?,
        window_title: r.get(4)?,
        url: r.get(5)?,
        domain: r.get(6)?,
        text: r.get(7)?,
        headings: serde_json::from_str(&headings).unwrap_or_default(),
        observation_ids: serde_json::from_str(&obs).unwrap_or_default(),
        content_hash: r.get(10)?,
        summary: summary.and_then(|s| serde_json::from_str(&s).ok()),
        ingested: r.get::<_, i64>(12)? != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Episode, EpisodeSummary, ExtractedTask};
    use chrono::{TimeZone, Utc};

    fn episode(id: &str, text: &str, summary: Option<EpisodeSummary>) -> Episode {
        Episode {
            id: id.into(),
            started_at: "2026-01-01T09:00:00Z".into(),
            ended_at: "2026-01-01T09:01:00Z".into(),
            app: "outlook.exe".into(),
            window_title: "Inbox".into(),
            url: None,
            domain: None,
            text: text.into(),
            headings: vec![],
            observation_ids: vec![format!("observation-{id}")],
            content_hash: format!("hash-{id}"),
            summary,
            ingested: false,
        }
    }

    fn structured(summary: &str) -> EpisodeSummary {
        EpisodeSummary {
            summary: summary.into(),
            entities: vec![],
            time_commitments: vec![],
            durable_candidates: vec![],
            search_description: Some(summary.into()),
            inferred_intent: None,
            facts: vec![],
            tasks: vec![],
        }
    }

    fn extracted(
        status: &str,
        due_at: Option<&str>,
        estimated_minutes: u32,
    ) -> ExtractedTask {
        ExtractedTask {
            key: "send-friday-build".into(),
            text: "Send the Friday build".into(),
            evidence: "Please send the build by Friday.".into(),
            observation_ids: vec!["observation-source".into()],
            owner: "user".into(),
            status: status.into(),
            due_at: due_at.map(str::to_owned),
            time_zone: Some("UTC".into()),
            estimated_minutes: Some(estimated_minutes),
            confidence: 0.97,
        }
    }

    #[test]
    fn capture_requires_explicit_consent_and_unpaused_state() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state.db")).unwrap();
        assert!(!store.capturing());
        store.set_kv("consented","1").unwrap();
        assert!(!store.capturing());
        store.set_kv("paused","0").unwrap();
        assert!(store.capturing());
        store.set_kv("paused","1").unwrap();
        assert!(!store.capturing());
    }

    #[test]
    fn migrate_plaintext_once_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch("CREATE TABLE ingest_queue(id TEXT PRIMARY KEY,payload TEXT NOT NULL,attempts INTEGER DEFAULT 0,last_error TEXT);
            INSERT INTO ingest_queue(id,payload) VALUES('one','legacy personal text');").unwrap();
        drop(old);
        for _ in 0..2 {
            let store = Store::open(&path).unwrap();
            assert_eq!(store.queued_ingest()[0].1, "legacy personal text");
        }
        let bytes = std::fs::read(path).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("legacy personal text"));
    }

    #[test]
    fn episode_hash_dedup_and_ingest_queue() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("t.db")).unwrap();
        let ep = Episode {
            id: "e1".into(),
            started_at: "2026-01-01T00:00:00Z".into(),
            ended_at: "2026-01-01T00:01:00Z".into(),
            app: "edge".into(),
            window_title: "Portal".into(),
            url: Some("https://ex.test/a".into()),
            domain: Some("ex.test".into()),
            text: "hello".into(),
            headings: vec!["H".into()],
            observation_ids: vec!["o1".into()],
            content_hash: "abc".into(),
            summary: None,
            ingested: false,
        };
        store.insert_episode(&ep).unwrap();
        assert!(store.active_episode_exists_hash("abc"));
        assert_eq!(store.pending_unsummarized(1)[0].text, "hello");
        let raw: String = store.conn.lock().unwrap().query_row("SELECT text FROM episodes", [], |r| r.get(0)).unwrap();
        assert_ne!(raw, "hello");
        store.enqueue_ingest("e1", "{}").unwrap();
        assert_eq!(store.queued_ingest().len(), 1);
        store.bump_ingest_attempt("e1", "429").unwrap();
        store.enqueue_ingest("e1", "{}").unwrap();
        assert_eq!(store.queued_ingest()[0].2, 1);
        store.mark_ingested("e1").unwrap();
        assert!(store.queued_ingest().is_empty());
    }

    #[test]
    fn episode_lookup_stays_inside_active_collection_and_excludes_denied_content() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let original = episode("original", "Original captured activity", None);
        store.insert_episode(&original).unwrap();
        assert_eq!(
            store.active_episode_by_hash(&original.content_hash).unwrap().id,
            original.id
        );
        assert!(store.pending_task_evidence().unwrap());

        assert!(store.forget_active_memory_source(&original.id).unwrap());
        assert!(store.active_episode_exists_hash(&original.content_hash));
        assert!(store.active_episode_by_hash(&original.content_hash).is_none());
        assert!(store.active_episode_by_id(&original.id).is_none());
        assert!(!store.pending_task_evidence().unwrap());

        store.set_kv("active_collection_id", "new-collection").unwrap();
        assert!(!store.active_episode_exists_hash(&original.content_hash));
        assert!(!store.forget_active_memory_source(&original.id).unwrap());
    }

    #[test]
    fn reconnect_ignores_ineligible_rows_but_keeps_eligible_delayed_evidence() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let eligible = episode("eligible", "Visible message about the project deadline.", None);
        for i in 0..8 {
            let mut noise = episode(&format!("noise-{i}"), "tiny", None);
            noise.started_at = "2026-12-25T12:00:00Z".into();
            store.insert_episode(&noise).unwrap();
        }
        assert!(!store.pending_task_evidence().unwrap());
        store.insert_episode(&eligible).unwrap();
        let now = Utc::now();
        assert_eq!(
            store.pending_eligible_episodes(1, Some(now)).unwrap()[0].id,
            eligible.id
        );
        store.note_processing_failure(&[eligible.id], now);
        assert!(store.pending_eligible_episodes(1, Some(now)).unwrap().is_empty());
        assert!(store.pending_task_evidence().unwrap());
    }

    #[test]
    fn recent_snapshots_describe_captured_episodes_newest_first() {
        use crate::domain::EpisodeSummary;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("t.db")).unwrap();
        let long_text = "word ".repeat(80);
        let old = Episode {
            id: "e1".into(),
            started_at: "2026-01-01T00:00:00Z".into(),
            ended_at: "2026-01-01T00:01:00Z".into(),
            app: "edge".into(),
            window_title: "Invoices".into(),
            url: Some("https://billing.example/invoice".into()),
            domain: Some("billing.example".into()),
            text: long_text.clone(),
            headings: vec![],
            observation_ids: vec![],
            content_hash: "h1".into(),
            summary: Some(EpisodeSummary {
                summary: "Paid invoice from Acme".into(),
                entities: vec![],
                time_commitments: vec![],
                durable_candidates: vec![],
                search_description: None,
                inferred_intent: None,
                facts: vec![],
                tasks: vec![],
            }),
            ingested: true,
        };
        let new = Episode {
            id: "e2".into(),
            started_at: "2026-01-02T00:00:00Z".into(),
            ended_at: "2026-01-02T00:01:00Z".into(),
            app: "notepad".into(),
            window_title: "Notes".into(),
            url: None,
            domain: None,
            text: "  hello   world  ".into(),
            headings: vec![],
            observation_ids: vec![],
            content_hash: "h2".into(),
            summary: None,
            ingested: false,
        };
        store.insert_episode(&old).unwrap();
        store.insert_episode(&new).unwrap();

        let snapshots = store.recent_snapshots(10).unwrap();
        assert_eq!(snapshots.len(), 2);
        assert_eq!(snapshots[0].id, "e2");
        assert_eq!(snapshots[0].app, "notepad");
        assert_eq!(snapshots[0].window_title, "Notes");
        assert_eq!(snapshots[0].summary, None);
        assert_eq!(snapshots[0].excerpt, "hello world");
        assert_eq!(snapshots[0].chars, 17);
        assert!(!snapshots[0].ingested);

        assert_eq!(snapshots[1].id, "e1");
        assert_eq!(snapshots[1].domain.as_deref(), Some("billing.example"));
        assert_eq!(snapshots[1].summary.as_deref(), Some("Paid invoice from Acme"));
        assert!(snapshots[1].excerpt.ends_with('…'));
        assert_eq!(snapshots[1].chars, long_text.chars().count() as u32);
        assert!(snapshots[1].ingested);

        assert_eq!(store.recent_snapshots(1).unwrap().len(), 1);
    }

    #[test]
    fn fresh_collection_survives_restart_and_excludes_all_historical_work() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("state.db");
        let collection;
        {
            let store = Store::open(&path).unwrap();
            collection = store.active_collection_id();
            let old_summary = episode(
                "old-structured",
                "Atlas decision from the old collection",
                Some(structured("old Atlas decision")),
            );
            let old_pending = episode("old-pending", "Atlas pending from the old collection", None);
            let fresh = episode("fresh", "Atlas new evidence", None);
            store.insert_episode(&old_summary).unwrap();
            store.insert_episode(&old_pending).unwrap();
            store.insert_episode(&fresh).unwrap();
            store.enqueue_ingest("old-structured", "legacy raw payload").unwrap();
            let reminder = crate::domain::Reminder {
                id: "old-reminder".into(),
                episode_id: "old-pending".into(),
                text: "Old alert".into(),
                when_iso: "2020-01-01T00:00:00Z".into(),
                created_at: "2019-01-01T00:00:00Z".into(),
                fired: false,
                undone: false,
                source: "legacy".into(),
            };
            store.add_reminder(&reminder).unwrap();
            let conn = store.conn.lock().unwrap();
            conn.execute(
                "UPDATE episodes SET collection_id=NULL WHERE id IN ('old-structured','old-pending')",
                [],
            )
            .unwrap();
            conn.execute(
                "UPDATE ingest_queue SET collection_id=NULL WHERE id='old-structured'",
                [],
            )
            .unwrap();
            conn.execute(
                "UPDATE reminders SET collection_id=NULL WHERE id='old-reminder'",
                [],
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.active_collection_id(), collection);
        assert_eq!(
            store
                .pending_unsummarized_at(10, Utc::now())
                .iter()
                .map(|episode| episode.id.as_str())
                .collect::<Vec<_>>(),
            vec!["fresh"]
        );
        assert!(store.pending_ingest_at(Utc::now()).is_empty());
        assert!(store.active_reminders().is_empty());
        // History and the legacy encrypted outbox remain readable, not deleted.
        assert_eq!(store.recent_snapshots(10).unwrap().len(), 3);
        assert_eq!(store.queued_ingest().len(), 1);
    }

    #[test]
    fn task_clock_prioritizes_effort_and_supports_snooze_offsets() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 1, 1, 9, 0, 0).unwrap();
        let due = "2026-01-02T17:00:00Z";
        let mut substantial = extracted("open", Some(due), 240);
        substantial.key = "substantial".into();
        substantial.text = "Send the substantial build".into();
        let mut quick = extracted("open", Some(due), 15);
        quick.key = "quick".into();
        quick.text = "Send the quick reply".into();
        store.apply_extracted_task(&substantial, "source", now).unwrap();
        store.apply_extracted_task(&quick, "source", now).unwrap();
        let tasks = store.list_tasks().unwrap();
        let substantial_task = tasks.iter().find(|task| task.task_key == substantial.key || task.text == substantial.text).unwrap();
        let substantial_check = substantial_task.next_check_at.clone().unwrap();
        let quick_check = tasks
            .iter()
            .find(|task| task.id != substantial_task.id)
            .unwrap()
            .next_check_at
            .clone()
            .unwrap();
        assert!(substantial_check < quick_check);
        let check = chrono::DateTime::parse_from_rfc3339(&substantial_check)
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(store.due_tasks(check - chrono::Duration::minutes(1)).unwrap().len(), 0);
        assert_eq!(store.due_tasks(check).unwrap().len(), 1);
        let snooze = "2026-01-01T19:00:00+05:00"; // 14:00Z, not 19:00Z.
        store
            .task_action(&substantial_task.id, "snooze", Some(snooze), check)
            .unwrap();
        assert!(store.due_tasks(check).unwrap().is_empty());
        assert_eq!(
            store
                .due_tasks(Utc.with_ymd_and_hms(2026, 1, 1, 14, 1, 0).unwrap())
                .unwrap()
                .len(),
            1
        );
        let unknown = extracted("open", None, 30);
        store.apply_extracted_task(&unknown, "source-2", now).unwrap();
        let unknown = store
            .list_tasks()
            .unwrap()
            .into_iter()
            .find(|task| task.text == unknown.text)
            .unwrap();
        assert!(unknown.next_check_at.is_none());
    }

    #[test]
    fn manual_task_corrections_survive_replayed_and_revised_evidence() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 1, 1, 9, 0, 0).unwrap();
        let due = "2026-01-02T17:00:00Z";
        let open = extracted("open", Some(due), 60);
        store.apply_extracted_task(&open, "email-1", now).unwrap();
        let id = store.list_tasks().unwrap()[0].id.clone();
        store.task_action(&id, "done", None, now).unwrap();
        store.apply_extracted_task(&open, "email-1", now).unwrap();
        assert_eq!(store.task(&id).unwrap().unwrap().status, "done");

        store.task_action(&id, "reopen", None, now).unwrap();
        let done = extracted("done", Some(due), 60);
        store.apply_extracted_task(&done, "email-1", now).unwrap();
        assert_eq!(store.task(&id).unwrap().unwrap().status, "open");
        store.apply_extracted_task(&done, "email-2", now).unwrap();
        assert_eq!(store.task(&id).unwrap().unwrap().status, "done");

        store.task_action(&id, "reopen", None, now).unwrap();
        let revised = extracted("open", Some("2026-01-03T17:00:00Z"), 60);
        let corrected = "2026-01-04T18:00:00+00:00";
        store
            .task_action(&id, "reschedule", Some(corrected), now)
            .unwrap();
        store.apply_extracted_task(&revised, "email-3", now).unwrap();
        let task = store.task(&id).unwrap().unwrap();
        assert_eq!(task.due_at.as_deref(), Some(corrected));
        assert_eq!(task.status, "open");

        let draft = extracted("in_progress", Some(due), 60);
        store.task_action(&id, "reopen", None, now).unwrap();
        store.apply_extracted_task(&draft, "email-4", now).unwrap();
        assert_eq!(store.task(&id).unwrap().unwrap().status, "open");
        store.task_action(&id, "done", None, now).unwrap();
        store.apply_extracted_task(&open, "email-4", now).unwrap();
        assert_eq!(store.task(&id).unwrap().unwrap().status, "done");
        let corrections: i64 = store
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM task_corrections", [], |row| row.get(0))
            .unwrap();
        assert!(corrections >= 6);
    }

    #[test]
    fn task_evidence_replay_does_not_override_later_updates() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 1, 1, 9, 0, 0).unwrap();
        let open = extracted("open", Some("2026-01-01T09:10:00Z"), 30);
        let done = extracted("done", None, 30);
        store.apply_extracted_task(&open, "request", now).unwrap();
        let id = store.list_tasks().unwrap()[0].id.clone();
        store.apply_extracted_task(&done, "completion", now).unwrap();
        store.apply_extracted_task(&open, "request", now).unwrap();
        assert_eq!(store.task(&id).unwrap().unwrap().status, "done");

        store.task_action(&id, "reopen", None, now).unwrap();
        store.apply_extracted_task(&open, "new-context", now).unwrap();
        store.apply_extracted_task(&done, "completion", now).unwrap();
        assert_eq!(store.task(&id).unwrap().unwrap().status, "open");
    }

    #[test]
    fn task_check_preserves_newer_schedule_and_checks_by_deadline() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 1, 1, 9, 0, 0).unwrap();
        let initial_deadline = "2026-01-01T09:10:00Z";
        let deadline = "2026-01-01T09:15:00Z";
        store.apply_extracted_task(&extracted("open", Some(initial_deadline), 30), "request", now).unwrap();
        let (task, original_revision) = store.due_tasks_with_revisions(now).unwrap().remove(0);
        store.task_action(&task.id, "reschedule", Some(deadline), now).unwrap();
        assert!(!store.note_task_check(&task.id, original_revision, false, now).unwrap());

        let (_, revision) = store.task_with_revision(&task.id).unwrap().unwrap();
        assert!(store.note_task_check(&task.id, revision, false, now).unwrap());
        assert!(!store.note_task_check(&task.id, revision, false, now).unwrap());
        let due = chrono::DateTime::parse_from_rfc3339(deadline).unwrap().with_timezone(&Utc);
        assert!(store.due_tasks(due - chrono::Duration::seconds(31)).unwrap().is_empty());
        assert_eq!(store.due_tasks(due - chrono::Duration::seconds(30)).unwrap().len(), 1);
    }

    #[test]
    fn task_contract_exposes_only_frontend_fields() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        store
            .apply_extracted_task(
                &extracted("open", Some("2026-01-02T17:00:00Z"), 30),
                "email-1",
                Utc::now(),
            )
            .unwrap();
        let value = serde_json::to_value(store.list_tasks().unwrap().remove(0)).unwrap();
        assert!(value.get("dueAt").is_some());
        assert!(value.get("snoozedUntil").is_some());
        assert!(value.get("taskKey").is_none());
        assert!(value.get("evidenceId").is_none());
        assert!(value.get("nextCheckAt").is_none());
    }
}
