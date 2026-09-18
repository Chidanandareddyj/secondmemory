use crate::domain::{AppConfig, FeedbackEvent, Reminder};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::Mutex;

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode=WAL;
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
            ",
        )?;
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
        self.get_kv("paused").ok().flatten().as_deref() != Some("1")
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
        self.conn.lock().unwrap().execute(
            "INSERT OR REPLACE INTO episodes(id,started_at,ended_at,app,window_title,url,domain,text,headings,observation_ids,content_hash,summary,ingested)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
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
        Ok(())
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
                "SELECT id,started_at,ended_at,app,window_title,url,domain,text,headings,observation_ids,content_hash,summary,ingested
                 FROM episodes WHERE summary IS NULL ORDER BY started_at LIMIT ?1",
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
                "SELECT id,started_at,ended_at,app,window_title,url,domain,text,headings,observation_ids,content_hash,summary,ingested
                 FROM episodes WHERE ingested=0 AND summary IS NOT NULL ORDER BY started_at",
            )
            .unwrap();
        stmt.query_map([], row_to_episode)
            .unwrap()
            .filter_map(|x| x.ok())
            .collect()
    }

    pub fn mark_ingested(&self, id: &str) -> rusqlite::Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("UPDATE episodes SET ingested=1 WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn update_summary(
        &self,
        id: &str,
        summary: &crate::domain::EpisodeSummary,
    ) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE episodes SET summary=?1 WHERE id=?2",
            params![serde_json::to_string(summary).unwrap(), id],
        )?;
        Ok(())
    }

    pub fn enqueue_ingest(&self, id: &str, payload: &str) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT OR REPLACE INTO ingest_queue(id,payload,attempts,last_error) VALUES(?1,?2,0,NULL)",
            params![id, payload],
        )?;
        Ok(())
    }

    pub fn queued_ingest(&self) -> Vec<(String, String, i64)> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT id,payload,attempts FROM ingest_queue")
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
            "UPDATE ingest_queue SET attempts=attempts+1, last_error=?1 WHERE id=?2",
            params![err, id],
        )?;
        Ok(())
    }

    pub fn add_reminder(&self, r: &Reminder) -> rusqlite::Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT OR IGNORE INTO reminders(id,episode_id,text,when_iso,created_at,fired,undone,source)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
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
                "SELECT 1 FROM reminders WHERE text=?1 AND when_iso=?2 AND undone=0 LIMIT 1",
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
            .prepare("SELECT id,episode_id,text,when_iso,created_at,fired,undone,source FROM reminders ORDER BY when_iso")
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
            "INSERT INTO recent_suggestions(text,memory_id,at) VALUES(?1,?2,?3)",
            params![text, memory_id, at],
        )?;
        Ok(())
    }

    pub fn recent_suggestion_texts(&self, n: usize) -> Vec<String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT text FROM recent_suggestions ORDER BY id DESC LIMIT ?1")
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
            "INSERT INTO contracts(id,version,json) VALUES(?1,?2,?3)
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
            conn.execute("DELETE FROM episodes WHERE id=?1", [id])?;
        }
        Ok(())
    }
}

fn row_to_episode(r: &rusqlite::Row) -> rusqlite::Result<crate::domain::Episode> {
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
        store.enqueue_ingest("e1", "{}").unwrap();
        assert_eq!(store.queued_ingest().len(), 1);
        store.bump_ingest_attempt("e1", "429").unwrap();
        store.dequeue_ingest("e1").unwrap();
        assert!(store.queued_ingest().is_empty());
    }
}
