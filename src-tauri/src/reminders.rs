use crate::domain::{Reminder, TimeCommitment, REMINDER_AUTO_CONFIDENCE};
use crate::storage::Store;
use chrono::{DateTime, Utc};
use uuid::Uuid;

pub fn maybe_create_reminders(
    store: &Store,
    episode_id: &str,
    commitments: &[TimeCommitment],
    now: DateTime<Utc>,
) -> Vec<Reminder> {
    let mut created = Vec::new();
    for c in commitments {
        if c.confidence < REMINDER_AUTO_CONFIDENCE {
            continue;
        }
        let Some(when) = c.when_iso.as_deref() else {
            continue;
        };
        if DateTime::parse_from_rfc3339(when).is_err() {
            continue;
        }
        if store.reminder_exists(&c.text, when) {
            continue;
        }
        let r = Reminder {
            id: Uuid::new_v4().to_string(),
            episode_id: episode_id.into(),
            text: c.text.clone(),
            when_iso: when.into(),
            created_at: now.to_rfc3339(),
            fired: false,
            undone: false,
            source: "auto".into(),
        };
        store.add_reminder(&r).ok();
        created.push(r);
    }
    created
}

pub fn due_reminders(store: &Store, now: DateTime<Utc>) -> Vec<Reminder> {
    store
        .active_reminders()
        .into_iter()
        .filter(|r| {
            if r.fired || r.undone {
                return false;
            }
            DateTime::parse_from_rfc3339(&r.when_iso)
                .ok()
                .map(|t| t.with_timezone(&Utc) <= now)
                .unwrap_or(false)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Store;
    use chrono::TimeZone;

    #[test]
    fn dedups_and_skips_low_confidence() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("t.db")).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        let items = vec![
            TimeCommitment {
                text: "Pay rent".into(),
                when_iso: Some("2026-01-05T09:00:00Z".into()),
                kind: "deadline".into(),
                confidence: 0.9,
            },
            TimeCommitment {
                text: "Pay rent".into(),
                when_iso: Some("2026-01-05T09:00:00Z".into()),
                kind: "deadline".into(),
                confidence: 0.9,
            },
            TimeCommitment {
                text: "Maybe later".into(),
                when_iso: Some("2026-01-06T09:00:00Z".into()),
                kind: "deadline".into(),
                confidence: 0.2,
            },
        ];
        let created = maybe_create_reminders(&store, "e1", &items, now);
        assert_eq!(created.len(), 1);
        assert!(due_reminders(&store, now).is_empty());
        let later = Utc.with_ymd_and_hms(2026, 1, 6, 0, 0, 0).unwrap();
        assert_eq!(due_reminders(&store, later).len(), 1);
    }
}
