use crate::domain::{Episode, Observation, MAX_EPISODE_CHARS, MAX_EPISODE_MINUTES, STABILITY_MS};
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};

pub fn hash_text(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    hex::encode(h.finalize())
}

pub fn perceptual_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

pub fn meaningful_frame_change(prev: Option<u64>, next: u64, threshold: u32) -> bool {
    match prev {
        None => true,
        Some(p) => perceptual_distance(p, next) >= threshold,
    }
}

/// Average-hash an 8x8 grayscale buffer (64 bits).
pub fn ahash_16(pixels: &[u8]) -> u64 {
    let n = pixels.len().min(64);
    let sum: u32 = pixels.iter().take(n).map(|p| *p as u32).sum();
    let avg = if n == 0 { 0 } else { sum / n as u32 };
    let mut h = 0u64;
    for (i, p) in pixels.iter().take(64).enumerate() {
        if *p as u32 >= avg {
            h |= 1u64 << i;
        }
    }
    h
}

#[derive(Default)]
pub struct EpisodeBuilder {
    current: Option<OpenEpisode>,
}

struct OpenEpisode {
    id: String,
    started_at: DateTime<Utc>,
    last_at: DateTime<Utc>,
    app: String,
    window_title: String,
    url: Option<String>,
    domain: Option<String>,
    texts: Vec<String>,
    headings: Vec<String>,
    observation_ids: Vec<String>,
}

impl EpisodeBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ingest(&mut self, obs: Observation, now: DateTime<Utc>) -> Option<Episode> {
        if let Some(cur) = &self.current {
            let same_context = cur.app == obs.app
                && cur.domain == obs.domain
                && cur.url == obs.url
                && cur.window_title == obs.window_title;
            let elapsed = now.signed_duration_since(cur.started_at);
            let chars: usize = cur.texts.iter().map(|t| t.len()).sum();
            let gap = now.signed_duration_since(cur.last_at);
            if !same_context
                || elapsed.num_minutes() >= MAX_EPISODE_MINUTES
                || chars >= MAX_EPISODE_CHARS
                || gap.num_milliseconds() > STABILITY_MS as i64 * 40
            {
                let closed = self.close(now);
                self.start(obs, now);
                return closed;
            }
            let cur = self.current.as_mut().unwrap();
            let changed = cur.texts.last().map(|t| t.as_str()) != Some(obs.visible_text.as_str());
            if changed {
                cur.texts.push(obs.visible_text);
                cur.last_at = now;
            }
            for h in obs.headings {
                if !cur.headings.contains(&h) {
                    cur.headings.push(h);
                }
            }
            cur.observation_ids.push(obs.id);
            return None;
        }
        self.start(obs, now);
        None
    }

    fn start(&mut self, obs: Observation, now: DateTime<Utc>) {
        self.current = Some(OpenEpisode {
            id: uuid::Uuid::new_v4().to_string(),
            started_at: now,
            last_at: now,
            app: obs.app,
            window_title: obs.window_title,
            url: obs.url,
            domain: obs.domain,
            texts: vec![obs.visible_text],
            headings: obs.headings,
            observation_ids: vec![obs.id],
        });
    }

    pub fn flush_if_stable(&mut self, now: DateTime<Utc>) -> Option<Episode> {
        let cur = self.current.as_ref()?;
        if now.signed_duration_since(cur.last_at).num_milliseconds() >= STABILITY_MS as i64 {
            return self.close(now);
        }
        None
    }

    fn close(&mut self, now: DateTime<Utc>) -> Option<Episode> {
        let cur = self.current.take()?;
        let text = clip_text(&cur.texts.join("\n\n"));
        let content_hash = hash_text(&format!("{}|{}|{}|{}", cur.app, cur.url.as_deref().unwrap_or_default(), cur.window_title, text));
        Some(Episode {
            id: cur.id,
            started_at: cur.started_at.to_rfc3339(),
            ended_at: now.to_rfc3339(),
            app: cur.app,
            window_title: cur.window_title,
            url: cur.url,
            domain: cur.domain,
            text,
            headings: cur.headings,
            observation_ids: cur.observation_ids,
            content_hash,
            summary: None,
            ingested: false,
        })
    }
}

fn clip_text(s: &str) -> String {
    s.chars().take(MAX_EPISODE_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Observation;
    use chrono::TimeZone;

    fn obs(id: &str, app: &str, title: &str, text: &str, at: &str) -> Observation {
        Observation {
            id: id.into(),
            captured_at: at.into(),
            app: app.into(),
            window_title: title.into(),
            url: None,
            domain: None,
            visible_text: text.into(),
            headings: vec![],
            roles: vec!["Text".into()],
            screenshot_png: None,
            ocr_text: None,
            content_hash: hash_text(text),
            perceptual_hash: None,
        }
    }

    #[test]
    fn groups_same_context_and_splits_on_app_change() {
        let mut b = EpisodeBuilder::new();
        let t0 = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        assert!(b.ingest(obs("1", "edge", "A", "one", "t"), t0).is_none());
        let t1 = t0 + chrono::Duration::milliseconds(200);
        assert!(b.ingest(obs("2", "edge", "A", "two", "t"), t1).is_none());
        let t2 = t1 + chrono::Duration::seconds(1);
        let closed = b.ingest(obs("3", "notepad", "B", "three", "t"), t2);
        assert!(closed.is_some());
        let ep = closed.unwrap();
        assert_eq!(ep.app, "edge");
        assert!(ep.text.contains("one"));
        assert!(ep.text.contains("two"));
        assert!(!ep.text.contains("three"));
    }

    #[test]
    fn flush_after_stability() {
        let mut b = EpisodeBuilder::new();
        let t0 = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        b.ingest(obs("1", "edge", "A", "one", "t"), t0);
        assert!(b.flush_if_stable(t0 + chrono::Duration::milliseconds(100)).is_none());
        let ep = b.flush_if_stable(t0 + chrono::Duration::seconds(2)).unwrap();
        assert_eq!(ep.text, "one");
    }

    #[test]
    fn identical_polls_do_not_block_flush() {
        let mut b = EpisodeBuilder::new();
        let t0 = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        b.ingest(obs("1", "outlook", "Inbox", "hello mail", "t"), t0);
        b.ingest(
            obs("2", "outlook", "Inbox", "hello mail", "t"),
            t0 + chrono::Duration::milliseconds(1500),
        );
        let ep = b
            .flush_if_stable(t0 + chrono::Duration::seconds(3))
            .expect("same-text polls must still flush");
        assert!(ep.text.contains("hello mail"));
    }

    #[test]
    fn ahash_distance_detects_change() {
        let a = [10u8; 64];
        let mut b = [10u8; 64];
        for v in b.iter_mut().take(20) {
            *v = 200;
        }
        let ha = ahash_16(&a);
        let hb = ahash_16(&b);
        assert!(!meaningful_frame_change(Some(ha), ha, 8));
        assert!(meaningful_frame_change(Some(ha), hb, 8));
    }

    #[test]
    fn clips_episode_text() {
        let huge = "x".repeat(MAX_EPISODE_CHARS + 50);
        assert_eq!(clip_text(&huge).chars().count(), MAX_EPISODE_CHARS);
    }
}
