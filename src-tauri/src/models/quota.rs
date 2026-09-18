use chrono::{Duration, Utc};
use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct QuotaSnapshot {
    pub provider: String,
    pub requests_today: u32,
    pub exhausted: bool,
    pub backoff_until_unix: Option<i64>,
    pub note: String,
}

#[derive(Debug, Clone)]
pub struct Quota {
    pub provider: String,
    pub day: String,
    pub requests: u32,
    pub exhausted: bool,
    pub backoff_until: Option<chrono::DateTime<Utc>>,
    pub backoff_ms: u64,
}

impl Quota {
    pub fn new(provider: &str, day: &str, requests: u32, exhausted: bool) -> Self {
        Self {
            provider: provider.into(),
            day: day.into(),
            requests,
            exhausted,
            backoff_until: None,
            backoff_ms: 1000,
        }
    }

    pub fn allow(&self, now: chrono::DateTime<Utc>, daily_budget: Option<u32>) -> bool {
        if self.exhausted {
            return false;
        }
        if let Some(until) = self.backoff_until {
            if now < until {
                return false;
            }
        }
        if let Some(b) = daily_budget {
            if self.requests >= b {
                return false;
            }
        }
        true
    }

    pub fn record_ok(&mut self, now: chrono::DateTime<Utc>) {
        let day = now.format("%Y-%m-%d").to_string();
        if day != self.day {
            self.day = day;
            self.requests = 0;
            self.exhausted = false;
        }
        self.requests += 1;
        self.backoff_ms = 1000;
        self.backoff_until = None;
    }

    pub fn record_rate_limit(&mut self, retry_after_secs: Option<u64>, now: chrono::DateTime<Utc>) {
        let wait = retry_after_secs.unwrap_or(self.backoff_ms / 1000).max(1);
        self.backoff_until = Some(now + Duration::seconds(wait as i64));
        self.backoff_ms = (self.backoff_ms.saturating_mul(2)).min(3_600_000);
    }

    pub fn record_exhausted(&mut self, body: &str) {
        if is_exhausted_body(body) {
            self.exhausted = true;
        }
    }

    pub fn snapshot(&self) -> QuotaSnapshot {
        QuotaSnapshot {
            provider: self.provider.clone(),
            requests_today: self.requests,
            exhausted: self.exhausted,
            backoff_until_unix: self.backoff_until.map(|t| t.timestamp()),
            note: if self.exhausted {
                format!("{} exhausted; retrieval-only", self.provider)
            } else {
                format!("{} {} requests today", self.provider, self.requests)
            },
        }
    }
}

pub fn is_exhausted_body(body: &str) -> bool {
    let l = body.to_lowercase();
    l.contains("free usage exceeded")
        || l.contains("quota exceeded")
        || l.contains("resource_exhausted")
        || l.contains("daily limit")
        || l.contains("rate limit") && l.contains("day")
}

pub fn parse_retry_after(header: Option<&str>) -> Option<u64> {
    header.and_then(|h| h.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn budget_exhaustion_and_backoff() {
        let t = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
        let mut q = Quota::new("zen", "2026-01-01", 299, false);
        assert!(q.allow(t, Some(300)));
        q.record_ok(t);
        assert!(!q.allow(t, Some(300)));
        q.record_rate_limit(Some(30), t);
        assert!(!q.allow(t + Duration::seconds(5), None));
        assert!(q.allow(t + Duration::seconds(31), None));
        q.record_exhausted("Free usage exceeded, add credits");
        assert!(q.exhausted);
        assert!(!q.allow(t + Duration::hours(1), None));
    }

    #[test]
    fn day_rollover_resets() {
        let mut q = Quota::new("zen", "2026-01-01", 50, true);
        let t = Utc.with_ymd_and_hms(2026, 1, 2, 0, 1, 0).unwrap();
        q.record_ok(t);
        assert_eq!(q.day, "2026-01-02");
        assert_eq!(q.requests, 1);
        assert!(!q.exhausted);
    }
}
