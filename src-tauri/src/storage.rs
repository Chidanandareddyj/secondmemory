use crate::domain::{AppConfig, FeedbackEvent, Reminder, StoredSnapshot};
use rusqlite::{params, Connection, OptionalExtension};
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
                ingested INTEGER NOT NULL DEFAULT 0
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
                last_error TEXT
            );
            CREATE TABLE IF NOT EXISTS reminders (
                id TEXT PRIMARY KEY,
                episode_id TEXT NOT NULL,
                text TEXT NOT NULL,
                when_iso TEXT NOT NULL,
                created_at TEXT NOT NULL,
                fired INTEGER NOT NULL DEFAULT 0,
                undone INTEGER NOT NULL DEFAULT 0,
                source TEXT NOT NULL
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
                at TEXT NOT NULL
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
        let evidence = crate::memory::extract(ep);
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO episodes(id,started_at,ended_at,app,window_title,url,domain,text,headings,observation_ids,content_hash,summary,ingested)
             VALUES(?1,?2,?3,seal(?4),seal(?5),seal(?6),seal(?7),seal(?8),seal(?9),?10,?11,seal(?12),?13)",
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
            ],
        )?;
        crate::memory::record(&tx, &ep.id, evidence.as_ref())?;
        tx.commit()
    }

    pub fn episode_exists_hash(&self, hash: &str) -> bool {
        self.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT 1 FROM episodes WHERE content_hash=?1 LIMIT 1",
                [hash],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    pub fn pending_unsummarized(&self, limit: usize) -> Vec<crate::domain::Episode> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT id,started_at,ended_at,reveal(app),reveal(window_title),reveal(url),reveal(domain),reveal(text),reveal(headings),observation_ids,content_hash,reveal(summary),ingested
                 FROM episodes WHERE summary IS NULL AND NOT EXISTS
                (SELECT 1 FROM graph_sync WHERE episode_id=episodes.id AND state='excluded')
                AND NOT EXISTS (SELECT 1 FROM local_evidence WHERE episode_id=episodes.id AND forgotten=1)
                ORDER BY started_at DESC LIMIT ?1",
            )
            .unwrap();
        stmt.query_map([limit as i64], row_to_episode)
            .unwrap()
            .filter_map(|x| x.ok())
            .collect()
    }

    pub fn pending_ingest(&self) -> Vec<crate::domain::Episode> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT id,started_at,ended_at,reveal(app),reveal(window_title),reveal(url),reveal(domain),reveal(text),reveal(headings),observation_ids,content_hash,reveal(summary),ingested
                 FROM episodes WHERE ingested=0 AND summary IS NOT NULL ORDER BY started_at",
            )
            .unwrap();
        stmt.query_map([], row_to_episode)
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
        self.conn.lock().unwrap().execute(
            "INSERT OR IGNORE INTO ingest_queue(id,payload,attempts,last_error) VALUES(?1,seal(?2),0,NULL)",
            params![id, payload],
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

    pub fn add_reminder(&self, r: &Reminder) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT OR IGNORE INTO reminders(id,episode_id,text,when_iso,created_at,fired,undone,source)
             VALUES(?1,?2,seal(?3),?4,?5,?6,?7,seal(?8))",
            params![
                r.id,
                r.episode_id,
                r.text,
                r.when_iso,
                r.created_at,
                r.fired as i64,
                r.undone as i64,
                r.source
            ],
        )?;
        Ok(())
    }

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

    pub fn undo_reminder(&self, id: &str) -> rusqlite::Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("UPDATE reminders SET undone=1 WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn mark_fired(&self, id: &str) -> rusqlite::Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("UPDATE reminders SET fired=1 WHERE id=?1", [id])?;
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
        self.conn.lock().unwrap().execute(
            "INSERT INTO recent_suggestions(text,memory_id,at) VALUES(seal(?1),?2,?3)",
            params![text, memory_id, at],
        )?;
        Ok(())
    }

    pub fn recent_suggestion_texts(&self, n: usize) -> Vec<String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT reveal(text) FROM recent_suggestions ORDER BY id DESC LIMIT ?1")
            .unwrap();
        stmt.query_map([n as i64], |r| r.get(0))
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

    pub fn old_episode_ids(&self, before_iso: &str) -> Vec<String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT id FROM episodes WHERE started_at < ?1")
            .unwrap();
        stmt.query_map([before_iso], |r| r.get(0))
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
    use crate::domain::Episode;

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
        assert!(store.episode_exists_hash("abc"));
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
}
