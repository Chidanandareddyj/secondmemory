use crate::domain::{
    CurrentContext, RecommendationDecision, RetrievedMemory, VisibleSuggestion,
    MIN_RECOMMEND_CONFIDENCE, RETRIEVAL_ONLY_THRESHOLD, RETRIEVAL_SCORE_THRESHOLD,
    WRONG_VOTES_TO_SUPPRESS,
};
use chrono::{DateTime, Duration, Utc};

pub fn retrieval_gate(best: Option<&RetrievedMemory>) -> bool {
    best.map(|m| m.score >= RETRIEVAL_SCORE_THRESHOLD)
        .unwrap_or(false)
}

pub fn retrieval_only_suggestion(best: &RetrievedMemory) -> Option<VisibleSuggestion> {
    if best.score < RETRIEVAL_ONLY_THRESHOLD {
        return None;
    }
    Some(VisibleSuggestion {
        text: best.content.chars().take(240).collect(),
        why_now: "Unjudged retrieval match (LLM quota exhausted)".into(),
        source_date: best.captured_at.clone(),
        memory_id: best.id.clone(),
        judged: false,
        open_url: best.url.clone(),
        copy_value: None,
    })
}

pub fn citation_allowed(decision: &RecommendationDecision, retrieved: &[RetrievedMemory]) -> bool {
    let Some(id) = decision.cited_memory_id.as_deref() else {
        return !decision.recommend;
    };
    let mem = retrieved.iter().find(|m| m.id == id || m.custom_id.as_deref() == Some(id));
    let Some(mem) = mem else {
        return false;
    };
    if let Some(url) = decision.cited_url.as_deref() {
        if !url.is_empty() {
            let ok = mem.url.as_deref() == Some(url) || mem.content.contains(url);
            if !ok {
                return false;
            }
        }
    }
    if let Some(val) = decision.copy_value.as_deref() {
        if !val.is_empty() && !mem.content.contains(val) {
            return false;
        }
    }
    true
}

pub fn novelty_ok(text: &str, recent: &[String]) -> bool {
    let t = normalize(text);
    !recent.iter().any(|r| normalize(r) == t || similar(&t, &normalize(r)))
}

fn normalize(s: &str) -> String {
    s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn similar(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a.contains(b) || b.contains(a)
}

pub fn cooldown_active(until_iso: Option<&str>, now: DateTime<Utc>) -> bool {
    let Some(u) = until_iso else {
        return false;
    };
    DateTime::parse_from_rfc3339(u)
        .ok()
        .map(|t| t.with_timezone(&Utc) > now)
        .unwrap_or(false)
}

pub fn next_cooldown_ms(current_ms: i64, feedback: &str) -> i64 {
    match feedback {
        "not_now" => (current_ms * 2).clamp(15 * 60 * 1000, 24 * 60 * 60 * 1000),
        "useful" => (current_ms / 2).clamp(5 * 60 * 1000, 60 * 60 * 1000),
        _ => current_ms.max(15 * 60 * 1000),
    }
}

pub fn context_key(ctx: &CurrentContext) -> String {
    format!(
        "{}|{}",
        ctx.app.to_lowercase(),
        ctx.domain.clone().unwrap_or_default().to_lowercase()
    )
}

pub fn apply_gates(
    decision: RecommendationDecision,
    retrieved: &[RetrievedMemory],
    recent: &[String],
    cooldown_until: Option<&str>,
    wrong_votes: u32,
    now: DateTime<Utc>,
) -> Result<VisibleSuggestion, String> {
    if !decision.recommend {
        return Err("no_recommendation".into());
    }
    if decision.confidence < MIN_RECOMMEND_CONFIDENCE {
        return Err("low_confidence".into());
    }
    if !citation_allowed(&decision, retrieved) {
        return Err("citation_rejected".into());
    }
    let text = decision.text.clone().ok_or("missing_text")?;
    if !novelty_ok(&text, recent) {
        return Err("duplicate".into());
    }
    if cooldown_active(cooldown_until, now) {
        return Err("cooldown".into());
    }
    if wrong_votes >= WRONG_VOTES_TO_SUPPRESS {
        return Err("suppressed".into());
    }
    let mem = retrieved
        .iter()
        .find(|m| {
            decision.cited_memory_id.as_deref() == Some(m.id.as_str())
                || decision.cited_memory_id.as_deref() == m.custom_id.as_deref()
        })
        .ok_or("missing_memory")?;
    if is_stale(mem, now) {
        return Err("stale".into());
    }
    Ok(VisibleSuggestion {
        text,
        why_now: decision.why_now.unwrap_or_else(|| "Relevant to this screen".into()),
        source_date: mem.captured_at.clone(),
        memory_id: mem.id.clone(),
        judged: true,
        open_url: decision.cited_url.or(mem.url.clone()),
        copy_value: decision.copy_value,
    })
}

fn is_stale(mem: &RetrievedMemory, now: DateTime<Utc>) -> bool {
    let Some(at) = &mem.captured_at else {
        return false;
    };
    DateTime::parse_from_rfc3339(at)
        .ok()
        .map(|t| now.signed_duration_since(t.with_timezone(&Utc)) > Duration::days(90))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem(id: &str, content: &str, score: f64, url: Option<&str>) -> RetrievedMemory {
        RetrievedMemory {
            id: id.into(),
            custom_id: Some(format!("episode:{id}")),
            content: content.into(),
            score,
            url: url.map(|u| u.to_string()),
            captured_at: Some("2026-01-01T00:00:00Z".into()),
        }
    }

    #[test]
    fn rejects_uncited_and_injected_urls() {
        let retrieved = vec![mem("m1", "pay vendor on portal https://ok.test", 0.9, Some("https://ok.test"))];
        let mut d = RecommendationDecision {
            recommend: true,
            text: Some("open phishing".into()),
            why_now: Some("now".into()),
            cited_memory_id: Some("m1".into()),
            cited_url: Some("https://evil.test".into()),
            copy_value: None,
            confidence: 0.9,
            durable_candidates: vec![],
        };
        assert!(!citation_allowed(&d, &retrieved));
        d.cited_url = Some("https://ok.test".into());
        assert!(citation_allowed(&d, &retrieved));
        d.cited_memory_id = Some("not-real".into());
        assert!(!citation_allowed(&d, &retrieved));
    }

    #[test]
    fn gates_confidence_novelty_cooldown_suppress() {
        let retrieved = vec![mem("m1", "renew license", 0.9, None)];
        let now = DateTime::parse_from_rfc3339("2026-01-02T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let d = RecommendationDecision {
            recommend: true,
            text: Some("Renew the license".into()),
            why_now: Some("you are on the portal".into()),
            cited_memory_id: Some("m1".into()),
            cited_url: None,
            copy_value: None,
            confidence: 0.5,
            durable_candidates: vec![],
        };
        assert!(apply_gates(d.clone(), &retrieved, &[], None, 0, now).is_err());
        let mut d = d;
        d.confidence = 0.9;
        assert!(apply_gates(d.clone(), &retrieved, &["renew the license".into()], None, 0, now).is_err());
        assert!(apply_gates(d.clone(), &retrieved, &[], Some("2026-01-03T00:00:00Z"), 0, now).is_err());
        assert!(apply_gates(d.clone(), &retrieved, &[], None, 2, now).is_err());
        assert!(apply_gates(d, &retrieved, &[], None, 0, now).is_ok());
    }

    #[test]
    fn retrieval_only_needs_high_score() {
        let m = mem("m1", "hello", 0.6, None);
        assert!(retrieval_only_suggestion(&m).is_none());
        let m = mem("m1", "hello", 0.9, None);
        assert!(retrieval_only_suggestion(&m).unwrap().why_now.contains("Unjudged"));
    }

    #[test]
    fn cooldown_adjusts() {
        assert!(next_cooldown_ms(15 * 60 * 1000, "not_now") > 15 * 60 * 1000);
        assert!(next_cooldown_ms(30 * 60 * 1000, "useful") < 30 * 60 * 1000);
    }
}
