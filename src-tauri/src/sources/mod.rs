pub(crate) mod browser;
mod foreground;
mod native_inbox;
#[cfg(all(test, windows))]
mod native_capture_smoke;
mod ocr;
mod screenshot;
mod uia;

pub use browser::{
    build_browser_observation, frame_matches_verified, is_native_browser, prepare_browser_content,
    revalidate_browser_identity, title_is_private, verify_browser_identity, window_title_matches,
    BrowserSkip,
};
pub use foreground::{foreground_probe, foreground_window, is_window_protected};
pub use native_inbox::{Inbox, spawn_inbox};
pub use ocr::ocr_png;
pub use screenshot::{capture_foreground_png_region, perceptual_hash_png};
pub use uia::{uia_browser_content, uia_browser_identity, uia_window_probe};

use crate::domain::Observation;
use crate::episodes::hash_text;
use crate::filter::{
    clip_chars, dedupe_lines, denylist_hit, merge_ocr_text, normalize_line, should_skip_dom_node,
};
use chrono::Utc;
use serde::Deserialize;

const MAX_COMPANION_NODES: usize = 5_000;
const MAX_COMPANION_CHARS: usize = 16_000;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct BrowserFrameIn {
    pub session: Option<String>,
    pub url: Option<String>,
    pub title: Option<String>,
    pub headings: Option<Vec<String>>,
    pub roles: Option<Vec<String>>,
    pub visible_text: Option<String>,
    pub nodes: Option<Vec<DomNode>>,
    #[serde(default)]
    pub private: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct DomNode {
    pub tag: Option<String>,
    pub role: Option<String>,
    pub input_type: Option<String>,
    pub content_editable: Option<bool>,
    pub text: Option<String>,
}

pub fn observation_from_browser(frame: BrowserFrameIn, denylist: &[String]) -> Option<Observation> {
    let app = "browser".to_string();
    // Explicit normal-mode confirmation from the browser API is required;
    // missing/unknown privacy status is not accepted.
    if frame.private != Some(false) {
        return None;
    }
    if frame.title.as_deref().is_some_and(title_is_private) {
        return None;
    }
    // Companion frames are only trusted for ordinary http(s) sites. This
    // rejects file/data/chrome/edge pages and unidentified URLs.
    let raw_url = frame.url.as_deref()?;
    let url = crate::sources::browser::normalize_browser_url(raw_url).ok()?;
    if denylist_hit(denylist, &app, Some(&url)) {
        return None;
    }
    let mut text = String::new();
    if let Some(nodes) = frame.nodes {
        for n in nodes.into_iter().take(MAX_COMPANION_NODES) {
            let tag = n.tag.unwrap_or_default();
            if should_skip_dom_node(
                &tag,
                n.role.as_deref(),
                n.input_type.as_deref(),
                n.content_editable.unwrap_or(false),
            ) {
                continue;
            }
            if let Some(t) = n.text {
                let t = normalize_line(&t);
                if !t.is_empty() && text.chars().count() < MAX_COMPANION_CHARS {
                    let room = MAX_COMPANION_CHARS.saturating_sub(text.chars().count());
                    let t: String = t.chars().take(room).collect();
                    text.push_str(&t);
                    text.push('\n');
                }
            }
        }
        text = dedupe_lines(&text);
    } else if let Some(t) = frame.visible_text {
        text = clip_chars(&dedupe_lines(&t), MAX_COMPANION_CHARS);
    }
    let text = text.trim().to_string();
    if text.is_empty() && frame.title.is_none() {
        return None;
    }
    let headings: Vec<String> = frame
        .headings
        .unwrap_or_default()
        .into_iter()
        .map(|h| normalize_line(&h))
        .filter(|h| !h.is_empty())
        .take(12)
        .collect();
    Some(Observation {
        id: uuid::Uuid::new_v4().to_string(),
        captured_at: Utc::now().to_rfc3339(),
        app,
        window_title: frame.title.unwrap_or_default(),
        domain: crate::domain::domain_from_url(&url),
        url: Some(url),
        visible_text: text.clone(),
        headings,
        roles: frame.roles.unwrap_or_default(),
        screenshot_png: None,
        ocr_text: None,
        content_hash: hash_text(&text),
        perceptual_hash: None,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn observation_from_native(
    app: String,
    title: String,
    uia_text: String,
    headings: Vec<String>,
    ocr: Option<String>,
    png: Option<Vec<u8>>,
    phash: Option<u64>,
    denylist: &[String],
) -> Option<Observation> {
    if denylist_hit(denylist, &app, None) {
        return None;
    }
    let base = dedupe_lines(&uia_text);
    let ocr_clean = ocr.map(|o| dedupe_lines(&o)).filter(|o| !o.is_empty());
    let text = match &ocr_clean {
        Some(o) => merge_ocr_text(&base, o),
        None => base,
    };
    let text = text.trim().to_string();
    Some(Observation {
        id: uuid::Uuid::new_v4().to_string(),
        captured_at: Utc::now().to_rfc3339(),
        app,
        window_title: title,
        url: None,
        domain: None,
        visible_text: text.clone(),
        headings,
        roles: vec![],
        screenshot_png: png,
        ocr_text: ocr_clean,
        content_hash: hash_text(&text),
        perceptual_hash: phash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_drops_input_nodes() {
        let frame = BrowserFrameIn {
            session: None,
            url: Some("https://ok.test/login".into()),
            title: Some("Login".into()),
            headings: Some(vec!["Sign in".into()]),
            roles: None,
            visible_text: None,
            private: Some(false),
            nodes: Some(vec![
                DomNode {
                    tag: Some("h1".into()),
                    text: Some("Sign in".into()),
                    ..Default::default()
                },
                DomNode {
                    tag: Some("input".into()),
                    input_type: Some("password".into()),
                    text: Some("hunter2".into()),
                    ..Default::default()
                },
                DomNode {
                    tag: Some("p".into()),
                    text: Some("Welcome back".into()),
                    ..Default::default()
                },
            ]),
        };
        assert!(observation_from_browser(frame.clone(), &["ok.test".into()]).is_none());
        let obs = observation_from_browser(frame, &[]).unwrap();
        assert!(obs.visible_text.contains("Sign in"));
        assert!(obs.visible_text.contains("Welcome back"));
        assert!(!obs.visible_text.contains("hunter2"));
    }

    #[test]
    fn browser_rejects_private_protected_and_unidentified_frames() {
        let base = |url: Option<&str>, title: &str| BrowserFrameIn {
            url: url.map(str::to_string),
            title: Some(title.into()),
            visible_text: Some("Visible page text".into()),
            private: Some(false),
            ..Default::default()
        };
        assert!(observation_from_browser(base(Some("chrome://settings"), "Settings"), &[]).is_none());
        assert!(observation_from_browser(base(Some("file:///C:/secret.txt"), "Secret"), &[]).is_none());
        assert!(observation_from_browser(base(Some("data:text/html,hi"), "Data"), &[]).is_none());
        assert!(observation_from_browser(base(None, "Unknown"), &[]).is_none());
        assert!(observation_from_browser(base(Some("https://ok.test"), "Secret - Incognito"), &[]).is_none());
        let mut private = base(Some("https://ok.test"), "Docs");
        private.private = Some(true);
        assert!(observation_from_browser(private, &[]).is_none());
        // Unknown privacy status is rejected, not assumed normal.
        let mut unknown = base(Some("https://ok.test"), "Docs");
        unknown.private = None;
        assert!(observation_from_browser(unknown, &[]).is_none());
        assert!(observation_from_browser(base(Some("https://ok.test"), "Docs"), &["ok.test".into()]).is_none());
        let ok = observation_from_browser(base(Some("https://ok.test/a"), "Docs"), &[]).unwrap();
        assert_eq!(ok.domain.as_deref(), Some("ok.test"));
        assert_eq!(ok.url.as_deref(), Some("https://ok.test/a"));
    }

    #[test]
    fn native_observation_merges_dedupes_and_caps_ocr() {
        let obs = observation_from_native(
            "notepad.exe".into(),
            "Notes".into(),
            "Quarterly report\nRevenue grew 12%".into(),
            vec!["Report".into()],
            Some("Revenue grew 12%\nQuarterly report\nNew footnote".into()),
            None,
            None,
            &[],
        )
        .unwrap();
        assert_eq!(obs.visible_text, "Quarterly report\nRevenue grew 12%\nNew footnote");
        assert_eq!(obs.ocr_text.as_deref(), Some("Revenue grew 12%\nQuarterly report\nNew footnote"));
        assert!(observation_from_native(
            "notepad.exe".into(),
            "Notes".into(),
            "text".into(),
            vec![],
            None,
            None,
            None,
            &["notepad.exe".into()],
        )
        .is_none());
    }
}
