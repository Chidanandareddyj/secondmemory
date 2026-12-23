use crate::domain::MemoryContract;
use crate::storage::Store;
use crate::supermemory::SuperMemory;
use chrono::{Duration, Utc};

pub fn contract_from_candidate(
    content: &str,
    kind: &str,
    confidence: f64,
    triggers: Vec<String>,
    provenance: &str,
) -> MemoryContract {
    let id = uuid::Uuid::new_v4().to_string();
    MemoryContract {
        custom_id: format!("contract:{id}"),
        id,
        version: 1,
        content: format!("[{kind}] {content}"),
        triggers,
        provenance: provenance.into(),
        confidence,
        expiry: None,
        feedback: vec![],
    }
}

#[cfg(test)]
pub fn bump_version(mut c: MemoryContract, content: String) -> MemoryContract {
    c.version += 1;
    c.content = content;
    c
}

pub fn retention_cutoff(days: i64, now: chrono::DateTime<Utc>) -> String {
    (now - Duration::days(days)).to_rfc3339()
}

pub async fn run_retention(store: &Store, sm: Option<&SuperMemory>, days: i64) -> Result<usize, String> {
    let cutoff = retention_cutoff(days, Utc::now());
    let ids = store.old_episode_ids(&cutoff);
    if let Some(sm) = sm {
        let custom: Vec<String> = ids.iter().flat_map(|id| [format!("episode:{id}"),format!("graph:{id}")]).collect();
        sm.delete_ids(&custom).await?;
    }
    let n = ids.len();
    store.delete_episodes(&ids).map_err(|e| e.to_string())?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Episode;
    use crate::storage::Store;
    use chrono::TimeZone;

    #[test]
    fn deletes_old_episodes_locally() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("t.db")).unwrap();
        let old = Episode {
            id: "old".into(),
            started_at: "2020-01-01T00:00:00Z".into(),
            ended_at: "2020-01-01T00:01:00Z".into(),
            app: "edge".into(),
            window_title: "x".into(),
            url: None,
            domain: None,
            text: "old".into(),
            headings: vec![],
            observation_ids: vec![],
            content_hash: "h1".into(),
            summary: None,
            ingested: true,
        };
        let new = Episode {
            id: "new".into(),
            started_at: Utc::now().to_rfc3339(),
            ended_at: Utc::now().to_rfc3339(),
            app: "edge".into(),
            window_title: "x".into(),
            url: None,
            domain: None,
            text: "new".into(),
            headings: vec![],
            observation_ids: vec![],
            content_hash: "h2".into(),
            summary: None,
            ingested: true,
        };
        store.insert_episode(&old).unwrap();
        store.insert_episode(&new).unwrap();
        let cutoff = retention_cutoff(90, Utc.with_ymd_and_hms(2026, 9, 10, 0, 0, 0).unwrap());
        let ids = store.old_episode_ids(&cutoff);
        assert!(ids.contains(&"old".into()));
        assert!(!ids.contains(&"new".into()));
        store.delete_episodes(&ids).unwrap();
        assert!(store.old_episode_ids(&cutoff).is_empty());
    }

    #[test]
    fn versions_contracts() {
        let c = contract_from_candidate("use dark mode", "preference", 0.9, vec!["settings".into()], "e1");
        assert_eq!(c.version, 1);
        let c2 = bump_version(c, "use light mode".into());
        assert_eq!(c2.version, 2);
    }
}
