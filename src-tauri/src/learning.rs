//! Local ranking preferences. Persist bounded counters only, never the text of a suggestion.
use crate::storage::Store;
use rusqlite::Result;
use std::{collections::BTreeMap, sync::Mutex};

const KEY: &str = "recall_kind_weights_v1";
const KINDS: &[&str] = &["Decision", "Plan", "Preference", "Project", "Reference"];
// Serialize the read/modify/write across overlapping widget commands.
static UPDATE: Mutex<()> = Mutex::new(());

impl Store {
    fn read_weights(&self) -> Result<BTreeMap<String, i32>> {
        let mut weights: BTreeMap<String, i32> = self
            .get_kv(KEY)?
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default();
        weights.retain(|kind, vote| KINDS.contains(&kind.as_str()) && (-2..=2).contains(&*vote));
        Ok(weights)
    }

    pub fn learning(&self) -> BTreeMap<String, i32> {
        self.read_weights().unwrap_or_default()
    }

    pub fn learn_kind(&self, kind: &str, useful: bool) -> Result<()> {
        if !KINDS.contains(&kind) {
            return Err(rusqlite::Error::InvalidParameterName("memory kind".into()));
        }
        let _guard = UPDATE.lock().unwrap();
        let mut weights = self.read_weights()?;
        let score = weights.get(kind).copied().unwrap_or(0);
        let updated = (score + if useful { 1 } else { -1 }).clamp(-2, 2);
        if updated == 0 {
            weights.remove(kind);
        } else {
            weights.insert(kind.to_owned(), updated);
        }
        self.set_kv(
            KEY,
            &serde_json::to_string(&weights).expect("serialize bounded counters"),
        )
    }

    pub fn reset_learning(&self) -> Result<()> {
        let _guard = UPDATE.lock().unwrap();
        self.set_kv(KEY, "{}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_are_bounded_reversible_and_persistent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        {
            let store = Store::open(&path).unwrap();
            assert!(store.learn_kind("arbitrary text", true).is_err());
            for _ in 0..5 {
                store.learn_kind("Project", true).unwrap();
                store.learn_kind("Plan", false).unwrap();
            }
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.learning()["Project"], 2);
        assert_eq!(store.learning()["Plan"], -2);
        store.learn_kind("Plan", true).unwrap();
        store.learn_kind("Plan", true).unwrap();
        assert!(!store.learning().contains_key("Plan"));
        store.reset_learning().unwrap();
        drop(store);
        assert!(Store::open(&path).unwrap().learning().is_empty());
    }
}
