use crate::domain::{Episode, RetrievedMemory, SafeAction};

pub fn validate_action(action: &SafeAction, episode: Option<&Episode>, retrieved: &[RetrievedMemory]) -> Result<SafeAction, String> {
    match action {
        SafeAction::CreateReminder { text, when_iso } => {
            if text.trim().is_empty() {
                return Err("empty reminder".into());
            }
            chrono::DateTime::parse_from_rfc3339(when_iso).map_err(|_| "bad when_iso")?;
            Ok(action.clone())
        }
        SafeAction::OpenSource { url } => {
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err("url must be http(s)".into());
            }
            let ok = retrieved.iter().any(|m| m.url.as_deref() == Some(url.as_str()) || m.content.contains(url))
                || episode
                    .and_then(|e| e.url.as_deref())
                    .map(|u| u == url)
                    .unwrap_or(false);
            if !ok {
                return Err("url not in source".into());
            }
            Ok(action.clone())
        }
        SafeAction::CopyValue { value } => {
            if value.trim().is_empty() {
                return Err("empty value".into());
            }
            let ok = retrieved.iter().any(|m| m.content.contains(value))
                || episode.map(|e| e.text.contains(value)).unwrap_or(false);
            if !ok {
                return Err("value not in source".into());
            }
            if looks_secret(value) {
                return Err("refusing secret-looking value".into());
            }
            Ok(action.clone())
        }
    }
}

fn looks_secret(v: &str) -> bool {
    let l = v.to_lowercase();
    l.contains("otp")
        || l.contains("password")
        || (v.chars().all(|c| c.is_ascii_digit()) && v.len() >= 4 && v.len() <= 8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::RetrievedMemory;

    #[test]
    fn validates_against_source_and_rejects_otp() {
        let mem = RetrievedMemory {
            id: "1".into(),
            custom_id: None,
            content: "code ABC-99 at https://ok.test".into(),
            score: 1.0,
            url: Some("https://ok.test".into()),
            captured_at: None,
        };
        assert!(validate_action(
            &SafeAction::OpenSource {
                url: "https://ok.test".into()
            },
            None,
            std::slice::from_ref(&mem)
        )
        .is_ok());
        assert!(validate_action(
            &SafeAction::OpenSource {
                url: "https://evil.test".into()
            },
            None,
            std::slice::from_ref(&mem)
        )
        .is_err());
        assert!(validate_action(
            &SafeAction::CopyValue {
                value: "ABC-99".into()
            },
            None,
            std::slice::from_ref(&mem)
        )
        .is_ok());
        assert!(validate_action(
            &SafeAction::CopyValue {
                value: "123456".into()
            },
            None,
            &[mem]
        )
        .is_err());
    }
}
