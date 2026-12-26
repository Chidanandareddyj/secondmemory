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

#[cfg(test)]
const SKIP_UIA: &[&str] = &[
    "edit",
    "document",
    "password",
    "combobox",
    "spinner",
    "slider",
];

/// Known Windows secure/protected surfaces that must never be captured.
const PROTECTED_APPS: &[&str] = &[
    "logonui.exe",
    "lockapp.exe",
    "consent.exe",
    "credentialui.exe",
    "credentialuibroker.exe",
    "securityhealthhost.exe",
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

#[cfg(test)]
pub fn should_skip_uia(control_type: &str, is_password: bool) -> bool {
    if is_password {
        return true;
    }
    SKIP_UIA.contains(&control_type.to_lowercase().as_str())
}

/// True for Windows surfaces (lock screen, UAC, credential prompts) that are
/// protected by the OS and must not be captured or read.
pub fn is_protected_app(app: &str) -> bool {
    PROTECTED_APPS.contains(&app.to_lowercase().as_str())
}

/// Kept for the capture filter; not wired into the pipeline yet.
#[allow(dead_code)]
pub fn looks_like_typed_secret(text: &str) -> bool {
    let t = text.trim();
    if t.len() < 4 {
        return false;
    }
    let lower = t.to_lowercase();
    lower.contains("password") && t.len() < 40
}

pub fn normalize_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Trim, collapse whitespace per line, and remove empty/adjacent duplicate
/// lines. Used for companion frames, OCR output and native UIA text.
pub fn dedupe_lines(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for raw in text.lines() {
        let line = normalize_line(raw);
        if line.is_empty() {
            continue;
        }
        if out.last().is_some_and(|last| last.eq_ignore_ascii_case(&line)) {
            continue;
        }
        out.push(line);
    }
    out.join("\n")
}

/// Add OCR lines that are not already present in the UI Automation text. This
/// avoids duplicating overlapping text and repeated OCR lines without dropping
/// genuinely new lines from an image-only region.
pub fn merge_ocr_text(base: &str, ocr: &str) -> String {
    let mut out = base.trim().to_string();
    let known = out.to_lowercase();
    let mut seen: Vec<String> = out.lines().map(|l| normalize_line(l).to_lowercase()).filter(|l| !l.is_empty()).collect();
    for raw in ocr.lines() {
        let line = normalize_line(raw);
        if line.is_empty() {
            continue;
        }
        let lower = line.to_lowercase();
        if known.contains(&lower) || seen.iter().any(|s| s == &lower) {
            continue;
        }
        // Ignore single-character OCR noise fragments.
        if line.chars().count() < 2 {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&line);
        seen.push(lower);
    }
    out
}

pub fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        text.chars().take(max).collect()
    }
}

pub fn denylist_hit(denylist: &[String], app: &str, url: Option<&str>) -> bool {
    denylist.iter().any(|e| {
        let e = e.trim().to_lowercase();
        if e.is_empty() {
            return false;
        }
        app.to_lowercase().contains(&e)
            || url.is_some_and(|u| u.to_lowercase().contains(&e))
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
        assert!(should_skip_uia("Document", false));
        assert!(!should_skip_uia("Text", false));
    }

    #[test]
    fn denylist_matches_app_or_url() {
        let d = vec!["secret-app".into(), "bank.test".into()];
        assert!(denylist_hit(&d, "Secret-App.exe", None));
        assert!(denylist_hit(&d, "edge", Some("https://bank.test/login")));
        assert!(!denylist_hit(&d, "edge", Some("https://news.test")));
    }

    #[test]
    fn protected_surfaces_are_explicitly_skipped() {
        assert!(is_protected_app("LogonUI.exe"));
        assert!(is_protected_app("LOCKAPP.EXE"));
        assert!(is_protected_app("consent.exe"));
        assert!(!is_protected_app("chrome.exe"));
    }

    #[test]
    fn ocr_merge_removes_overlap_and_repeats() {
        let base = "Quarterly report\nRevenue grew 12%";
        let ocr = "revenue grew 12%\nQuarterly report\nQuarterly report\nNew footnote";
        let merged = merge_ocr_text(base, ocr);
        assert_eq!(merged, "Quarterly report\nRevenue grew 12%\nNew footnote");
        assert_eq!(dedupe_lines(" a   b \n\na b\nc"), "a b\nc");
    }
}
