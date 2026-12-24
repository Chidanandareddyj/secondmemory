mod foreground;
mod native_inbox;
mod ocr;
mod screenshot;
mod uia;

pub use foreground::{foreground_probe, foreground_window};
pub use native_inbox::{Inbox, spawn_inbox};
pub use ocr::ocr_png;
pub use screenshot::{capture_foreground_png, perceptual_hash_png};
pub use uia::uia_visible_text;

use crate::domain::Observation;
use crate::episodes::hash_text;
use crate::filter::{denylist_hit, should_skip_dom_node};
use chrono::Utc;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct BrowserFrameIn {
    pub session: Option<String>,
    pub url: Option<String>,
    pub title: Option<String>,
    pub headings: Option<Vec<String>>,
    pub roles: Option<Vec<String>>,
    pub visible_text: Option<String>,
    pub nodes: Option<Vec<DomNode>>,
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
    let url = frame.url.clone();
    let app = "browser".to_string();
    if denylist_hit(denylist, &app, url.as_deref()) {
        return None;
    }
    let mut text = String::new();
    if let Some(nodes) = frame.nodes {
        for n in nodes {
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
                let t = t.trim();
                if !t.is_empty() {
                    text.push_str(t);
                    text.push('\n');
                }
            }
        }
    } else if let Some(t) = frame.visible_text {
        text = t;
    }
    let text = text.trim().to_string();
    if text.is_empty() && frame.title.is_none() {
        return None;
    }
    Some(Observation {
        id: uuid::Uuid::new_v4().to_string(),
        captured_at: Utc::now().to_rfc3339(),
        app,
        window_title: frame.title.unwrap_or_default(),
        domain: url.as_deref().and_then(crate::domain::domain_from_url),
        url,
        visible_text: text.clone(),
        headings: frame.headings.unwrap_or_default(),
        roles: frame.roles.unwrap_or_default(),
        screenshot_png: None,
        ocr_text: None,
        content_hash: hash_text(&text),
        perceptual_hash: None,
    })
}

pub fn observation_from_native(
    app: String,
    title: String,
    uia_text: String,
    ocr: Option<String>,
    png: Option<Vec<u8>>,
    phash: Option<u64>,
    denylist: &[String],
) -> Option<Observation> {
    if denylist_hit(denylist, &app, None) {
        return None;
    }
    let mut text = uia_text;
    if text.chars().count() < crate::domain::THIN_TEXT_CHARS {
        if let Some(o) = &ocr {
            if !o.is_empty() {
                text.push('\n');
                text.push_str(o);
            }
        }
    }
    let text = text.trim().to_string();
    Some(Observation {
        id: uuid::Uuid::new_v4().to_string(),
        captured_at: Utc::now().to_rfc3339(),
        app,
        window_title: title,
        url: None,
        domain: None,
        visible_text: text.clone(),
        headings: vec![],
        roles: vec![],
        screenshot_png: png,
        ocr_text: ocr,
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
}
