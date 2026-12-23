//! Never collect keystrokes or typed field values.

const SKIP_TAGS: &[&str] = &[
    "input",
    "textarea",
    "select",
    "option",
    "script",
    "style",
    "noscript",
];

const SKIP_ROLES: &[&str] = &[
    "textbox",
    "searchbox",
    "password",
    "combobox",
    "spinbutton",
    "slider",
];

#[cfg(any(windows, test))]
const SKIP_UIA: &[&str] = &[
    "edit",
    "document",
    "password",
    "combobox",
    "spinner",
    "slider",
];

pub fn should_skip_dom_node(tag: &str, role: Option<&str>, input_type: Option<&str>, content_editable: bool) -> bool {
    let tag = tag.to_lowercase();
    if SKIP_TAGS.contains(&tag.as_str()) {
        return true;
    }
    if content_editable {
        return true;
    }
    if let Some(t) = input_type {
        let t = t.to_lowercase();
        if t == "password" || t == "email" || t == "tel" || t == "number" || t == "text" || t == "search" {
            return true;
        }
    }
    if let Some(r) = role {
        if SKIP_ROLES.contains(&r.to_lowercase().as_str()) {
            return true;
        }
    }
    false
}

#[cfg(any(windows, test))]
pub fn should_skip_uia(control_type: &str, is_password: bool) -> bool {
    if is_password {
        return true;
    }
    SKIP_UIA.contains(&control_type.to_lowercase().as_str())
}

// Kept for the capture filter; not wired into the pipeline yet.
#[allow(dead_code)]
pub fn looks_like_typed_secret(text: &str) -> bool {
    let t = text.trim();
    if t.len() < 4 {
        return false;
    }
    let lower = t.to_lowercase();
    lower.contains("password") && t.len() < 40
}

pub fn denylist_hit(denylist: &[String], app: &str, url: Option<&str>) -> bool {
    denylist.iter().any(|e| {
        let e = e.to_lowercase();
        app.to_lowercase().contains(&e)
            || url
                .map(|u| u.to_lowercase().contains(&e))
                .unwrap_or(false)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_inputs_and_passwords() {
        assert!(should_skip_dom_node("input", None, Some("password"), false));
        assert!(should_skip_dom_node("textarea", None, None, false));
        assert!(should_skip_dom_node("div", Some("textbox"), None, false));
        assert!(should_skip_dom_node("div", None, None, true));
        assert!(!should_skip_dom_node("p", None, None, false));
        assert!(!should_skip_dom_node("h1", None, None, false));
        assert!(should_skip_uia("Edit", false));
        assert!(should_skip_uia("Text", true));
        assert!(!should_skip_uia("Text", false));
    }

    #[test]
    fn denylist_matches_app_or_url() {
        let d = vec!["secret-app".into(), "bank.test".into()];
        assert!(denylist_hit(&d, "Secret-App.exe", None));
        assert!(denylist_hit(&d, "edge", Some("https://bank.test/login")));
        assert!(!denylist_hit(&d, "edge", Some("https://news.test")));
    }
}
