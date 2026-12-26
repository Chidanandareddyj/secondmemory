//! Extension-free browser page verification and visible-text preparation.
//!
//! The browser policy is pure so it can be verified with synthetic probes:
//! 1. Verify the active site and private/protected state before any page text
//!    is extracted or OCR is run.
//! 2. Validate the same surface again after extraction/OCR to discard results
//!    from a tab or window switch.
//! 3. Never retain content from unidentified, private, protected or denied
//!    pages.

use crate::domain::{domain_from_url, Observation, THIN_TEXT_CHARS};
use crate::filter::{denylist_hit, merge_ocr_text, normalize_line};
use crate::episodes::hash_text;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ScreenRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }

    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn area(&self) -> i64 {
        self.width() as i64 * self.height() as i64
    }

    pub fn is_valid(&self) -> bool {
        self.width() > 0 && self.height() > 0
    }

    pub fn center(&self) -> (i32, i32) {
        ((self.left + self.right) / 2, (self.top + self.bottom) / 2)
    }

    pub fn contains_center(&self, other: &Self) -> bool {
        let (x, y) = other.center();
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }

    pub fn intersects(&self, other: &Self) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    pub fn intersect(&self, other: &Self) -> Option<Self> {
        let r = Self::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        );
        r.is_valid().then_some(r)
    }

    /// Intersection area relative to the smaller rectangle. Used to detect
    /// duplicate/overlapping UI Automation text.
    pub fn overlap_of_smaller(&self, other: &Self) -> f64 {
        let Some(inter) = self.intersect(other) else {
            return 0.0;
        };
        let min_area = self.area().min(other.area());
        if min_area <= 0 {
            return 0.0;
        }
        inter.area() as f64 / min_area as f64
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScreenLine {
    pub text: String,
    pub rect: ScreenRect,
    pub heading: bool,
    pub in_document: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserKind {
    Chrome,
    Edge,
}

/// Native Chromium browsers whose active URL and private state can be verified
/// through Windows UI Automation without the companion extension.
pub fn native_browser_kind(app: &str) -> Option<BrowserKind> {
    match app.trim().to_ascii_lowercase().as_str() {
        "chrome.exe" => Some(BrowserKind::Chrome),
        "msedge.exe" => Some(BrowserKind::Edge),
        _ => None,
    }
}

pub fn is_native_browser(app: &str) -> bool {
    native_browser_kind(app).is_some()
}

/// Result of the lightweight pre-extraction UIA probe. It never contains page
/// body text; only toolbar identity metadata and the document viewport rect.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrowserIdentityProbe {
    pub address_values: Vec<String>,
    /// Private-mode indicator in trusted browser chrome UI.
    pub private_marker: bool,
    pub protected_marker: bool,
    /// Positive normal-mode indicator in trusted browser chrome UI. Absence of
    /// a private marker is not proof of normal mode.
    pub normal_marker: bool,
    /// Address bar currently has keyboard focus (user may be editing it).
    pub address_editing: bool,
    /// Visible document viewport seen while validating browser chrome. Capture
    /// fails closed when this is missing.
    pub document_rect: Option<ScreenRect>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedBrowserPage {
    pub kind: BrowserKind,
    pub app: String,
    pub hwnd: isize,
    pub title: String,
    pub url: String,
    pub canonical_url: String,
    pub domain: Option<String>,
    pub document_rect: ScreenRect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserSkip {
    NotBrowser,
    NotForeground,
    Unidentified,
    Private,
    Protected,
    Denied,
    Changed,
    Empty,
}

impl BrowserSkip {
    /// Local reason safe to show/log: never contains page text or URLs.
    pub fn reason(self) -> &'static str {
        match self {
            Self::NotBrowser => "Skipped unclear browser page",
            Self::NotForeground => "Skipped background browser page",
            Self::Unidentified => "Skipped unidentified browser page",
            Self::Private => "Skipped private browsing page",
            Self::Protected => "Skipped protected browser page",
            Self::Denied => "Skipped denied browser page",
            Self::Changed => "Discarded capture after page changed",
            Self::Empty => "Skipped empty browser page",
        }
    }
}

pub fn private_marker_text(text: &str) -> bool {
    let l = text.to_lowercase();
    const MARKERS: &[&str] = &[
        "incognito",
        "incógnito",
        "inkognito",
        "inprivate",
        "private browsing",
        "private window",
        "private tab",
        "navigation privée",
        "navigation privee",
        "fenêtre privée",
        "fenetre privee",
        "navegación privada",
        "navegacion privada",
        "ventana privada",
        "ventana de incógnito",
        "navegação anônima",
        "navegacao anonima",
        "janela anônima",
        "janela anonima",
        "finestra privata",
        "finestra in incognito",
        "privates fenster",
        "privater modus",
        "modo privado",
        "modo privada",
        "okno prywatne",
        "无痕",
        "無痕",
        "隐身",
        "隱身",
        "隐私浏览",
        "隱私瀏覽",
        "シークレット",
        "プライベート",
        "시크릿",
        "비공개",
    ];
    MARKERS.iter().any(|m| l.contains(m))
}

/// True when window title indicates private browsing. Kept deliberately
/// specific so ordinary pages that contain the word "private" are not blocked.
pub fn title_is_private(title: &str) -> bool {
    private_marker_text(title)
}

fn protected_scheme(scheme: &str) -> bool {
    matches!(
        scheme,
        "chrome"
            | "edge"
            | "about"
            | "view-source"
            | "chrome-extension"
            | "edge-extension"
            | "extension"
            | "devtools"
            | "file"
            | "data"
            | "javascript"
            | "blob"
            | "ftp"
            | "filesystem"
            | "chrome-search"
            | "chrome-untrusted"
            | "edge-untrusted"
    )
}

/// Normalize and verify an active page URL. Only ordinary http(s) pages are
/// permitted; internal browser pages, local files, data URLs and credentials
/// in URLs are treated as protected/unidentified.
pub fn normalize_browser_url(raw: &str) -> Result<String, BrowserSkip> {
    let raw = raw.trim();
    if raw.is_empty() || raw.chars().any(|c| c.is_control()) {
        return Err(BrowserSkip::Unidentified);
    }
    // Chrome's omnibox often displays URLs without the scheme.
    let (candidate, prefixed) = if let Some(idx) = raw.find("://") {
        let scheme_part = &raw[..idx];
        let valid_scheme = !scheme_part.is_empty()
            && scheme_part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if valid_scheme {
            (raw.to_string(), false)
        } else {
            return Err(BrowserSkip::Unidentified);
        }
    } else if let Some(colon) = raw.find(':') {
        let maybe_scheme = &raw[..colon];
        let after = &raw[colon + 1..];
        let scheme_like = !maybe_scheme.is_empty()
            && maybe_scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        let host_port_like = after
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
            && (maybe_scheme.contains('.') || maybe_scheme.eq_ignore_ascii_case("localhost"));
        if scheme_like && !host_port_like {
            // URL without // such as "about:blank" or "javascript:...".
            // Only bare "http:"/"https:" are unidentified; every other
            // non-http scheme is treated as protected.
            let lower = maybe_scheme.to_ascii_lowercase();
            if lower != "http" && lower != "https" {
                return Err(BrowserSkip::Protected);
            }
            return Err(BrowserSkip::Unidentified);
        }
        // Otherwise treat a colon as a port; fall through without scheme.
        (format!("https://{raw}"), true)
    } else {
        (format!("https://{raw}"), true)
    };
    if raw.chars().any(|c| c.is_whitespace()) {
        return Err(BrowserSkip::Unidentified);
    }
    let parsed = url::Url::parse(&candidate).map_err(|_| BrowserSkip::Unidentified)?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    if protected_scheme(&scheme) {
        return Err(BrowserSkip::Protected);
    }
    if scheme != "http" && scheme != "https" {
        return Err(BrowserSkip::Unidentified);
    }
    if parsed.host_str().is_none() {
        return Err(BrowserSkip::Unidentified);
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(BrowserSkip::Protected);
    }
    // An unschemed omnibox value must look like an address, not a search query
    // or a random word containing a dot.
    if prefixed {
        let host = parsed.host_str().unwrap_or_default();
        let looks_local = host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok();
        if !looks_local && !host.contains('.') {
            return Err(BrowserSkip::Unidentified);
        }
    }
    Ok(parsed.to_string())
}

/// Canonical URL used for stale/tab-switch comparisons: ignore fragment and
/// a trailing slash difference only; query/path changes count as a new page.
pub fn canonical_url(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut u) => {
            u.set_fragment(None);
            let s = u.to_string();
            s.strip_suffix('?').unwrap_or(&s).to_string()
        }
        Err(_) => url.trim().to_string(),
    }
}

fn find_verified_url(values: &[String]) -> Result<String, BrowserSkip> {
    let mut urls: Vec<String> = Vec::new();
    let mut saw_protected = false;
    for value in values {
        let value = value.trim();
        // Explicit empty candidates are malformed/uncertain: never ignore
        // them and trust a different address candidate.
        if value.is_empty() {
            return Err(BrowserSkip::Unidentified);
        }
        match normalize_browser_url(value) {
            Ok(url) => urls.push(url),
            Err(BrowserSkip::Protected) => saw_protected = true,
            // Any non-URL / malformed value next to the address bar means the
            // identity is uncertain (placeholder, edit in progress or spoof).
            Err(_) => return Err(BrowserSkip::Unidentified),
        }
    }
    if saw_protected {
        return Err(BrowserSkip::Protected);
    }
    let Some(first) = urls.first() else {
        return Err(BrowserSkip::Unidentified);
    };
    let canonical = canonical_url(first);
    if urls.iter().skip(1).any(|u| canonical_url(u) != canonical) {
        // Conflicting address candidates: never pick one arbitrarily.
        return Err(BrowserSkip::Unidentified);
    }
    Ok(first.clone())
}

/// Verify the active browser page before page text is extracted or OCR runs.
pub fn verify_browser_identity(
    app: &str,
    hwnd: isize,
    title: &str,
    probe: &BrowserIdentityProbe,
    denylist: &[String],
    window_protected: bool,
) -> Result<VerifiedBrowserPage, BrowserSkip> {
    let kind = native_browser_kind(app).ok_or(BrowserSkip::NotBrowser)?;
    if window_protected || probe.protected_marker {
        return Err(BrowserSkip::Protected);
    }
    if probe.private_marker || title_is_private(title) {
        return Err(BrowserSkip::Private);
    }
    // A missing private marker is not proof of normal browsing. Require a
    // positive normal-mode signal from trusted browser chrome UI.
    if !probe.normal_marker || probe.address_editing {
        return Err(BrowserSkip::Unidentified);
    }
    let document_rect = probe
        .document_rect
        .filter(ScreenRect::is_valid)
        .ok_or(BrowserSkip::Unidentified)?;
    let url = find_verified_url(&probe.address_values)?;
    if denylist_hit(denylist, app, Some(&url)) {
        return Err(BrowserSkip::Denied);
    }
    let canonical = canonical_url(&url);
    let domain = domain_from_url(&url);
    Ok(VerifiedBrowserPage {
        kind,
        app: app.to_string(),
        hwnd,
        title: title.trim().to_string(),
        url,
        canonical_url: canonical,
        domain,
        document_rect,
    })
}

/// Recheck the browser after extraction/OCR. Any window, tab, URL, title or
/// privacy change discards the captured result.
pub fn revalidate_browser_identity(
    before: &VerifiedBrowserPage,
    app: &str,
    hwnd: isize,
    title: &str,
    probe: &BrowserIdentityProbe,
    denylist: &[String],
    window_protected: bool,
) -> Result<VerifiedBrowserPage, BrowserSkip> {
    let after = verify_browser_identity(app, hwnd, title, probe, denylist, window_protected)?;
    if after.hwnd != before.hwnd || after.app != before.app || after.kind != before.kind {
        return Err(BrowserSkip::NotForeground);
    }
    if after.canonical_url != before.canonical_url
        || after.title != before.title
        || after.document_rect != before.document_rect
    {
        return Err(BrowserSkip::Changed);
    }
    Ok(after)
}

/// Whether a companion frame describes the same verified active page. Stale
/// frames from other tabs/windows are not used.
pub fn frame_matches_verified(
    url: Option<&str>,
    title: Option<&str>,
    private: Option<bool>,
    page: &VerifiedBrowserPage,
) -> bool {
    // Unknown privacy status is not accepted; the extension must report an
    // explicit boolean from the browser API.
    if private != Some(false) {
        return false;
    }
    let Some(title) = title.filter(|t| !t.trim().is_empty()) else {
        return false;
    };
    if title_is_private(title) || !window_title_matches(&page.app, title, &page.title) {
        return false;
    }
    let Some(url) = url.and_then(|u| normalize_browser_url(u).ok()) else {
        return false;
    };
    canonical_url(&url) == page.canonical_url
}

fn browser_window_names(app: &str) -> &'static [&'static str] {
    match app.trim().to_ascii_lowercase().as_str() {
        "chrome.exe" => &["google chrome", "chrome"],
        "msedge.exe" => &["microsoft edge", "edge"],
        "firefox.exe" => &["mozilla firefox", "firefox"],
        "waterfox.exe" => &["waterfox"],
        "librewolf.exe" => &["librewolf"],
        "brave.exe" => &["brave", "brave browser"],
        "vivaldi.exe" => &["vivaldi"],
        "opera.exe" => &["opera"],
        "opera_gx.exe" => &["opera gx", "opera"],
        "chromium.exe" => &["chromium"],
        "arc.exe" => &["arc"],
        "zen.exe" => &["zen", "zen browser"],
        "iexplore.exe" => &["internet explorer", "windows internet explorer"],
        "browser.exe" => &["browser"],
        _ => &[],
    }
}

/// Strict companion/window title matching: the foreground window title must be
/// the frame title itself or the frame title with that browser's own suffix.
/// Loose substring checks let a stale frame from another page pass.
pub fn window_title_matches(app: &str, frame_title: &str, window_title: &str) -> bool {
    let frame = frame_title.trim().to_lowercase();
    let window = window_title.trim().to_lowercase();
    if frame.is_empty() || window.is_empty() {
        return false;
    }
    if frame == window {
        return true;
    }
    browser_window_names(app).iter().any(|name| {
        [" - ", " — ", " – ", " | "]
            .iter()
            .any(|sep| window == format!("{frame}{sep}{name}"))
    })
}

/// Normalize a companion frame URL for privacy-safe acceptance.
pub fn companion_url_allowed(url: &str) -> Result<String, BrowserSkip> {
    normalize_browser_url(url)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrowserContentProbe {
    pub lines: Vec<ScreenLine>,
    pub headings: Vec<String>,
    pub sensitive_rects: Vec<ScreenRect>,
    pub document_rect: Option<ScreenRect>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreparedText {
    pub text: String,
    pub headings: Vec<String>,
    pub char_count: usize,
}

impl BrowserContentProbe {
    /// Only the verified document viewport may be sent to OCR.
    pub fn ocr_region(&self) -> Option<ScreenRect> {
        self.document_rect.filter(ScreenRect::is_valid)
    }
}

impl PreparedText {
    pub fn is_thin(&self) -> bool {
        self.char_count < THIN_TEXT_CHARS
    }
}

/// Deduplicate overlapping text elements, keep visible document order and
/// collect unique headings. Overlapping identical/contained text (common in
/// UI Automation tree ancestors) is collapsed; distinct sibling lines survive.
pub fn prepare_visible_lines(lines: &[ScreenLine], extra_headings: &[String]) -> PreparedText {
    let mut kept: Vec<ScreenLine> = Vec::new();
    let mut headings: Vec<String> = Vec::new();
    let mut chars = 0usize;
    const MAX_CHARS: usize = 16_000;

    for line in lines {
        if !line.in_document {
            continue;
        }
        let text = normalize_line(&line.text);
        if text.is_empty() {
            continue;
        }
        let text = if text.chars().count() > 2_000 {
            text.chars().take(2_000).collect()
        } else {
            text
        };
        let mut duplicate = false;
        if line.rect.is_valid() {
            for existing in kept.iter_mut() {
                if existing.rect.overlap_of_smaller(&line.rect) >= 0.5 {
                    let a = existing.text.to_lowercase();
                    let b = text.to_lowercase();
                    if a == b {
                        duplicate = true;
                        break;
                    }
                    if a.contains(&b) {
                        duplicate = true;
                        break;
                    }
                    if b.contains(&a) && b.len() > a.len() {
                        // Prefer the fuller text when both cover the same area.
                        chars -= existing.text.chars().count();
                        existing.text = text.clone();
                        existing.heading = existing.heading || line.heading;
                        chars += existing.text.chars().count();
                        duplicate = true;
                        break;
                    }
                }
            }
        }
        if duplicate {
            continue;
        }
        if chars + text.chars().count() > MAX_CHARS {
            continue;
        }
        chars += text.chars().count();
        if line.heading
            && headings.len() < 12
            && !headings.iter().any(|h| h.eq_ignore_ascii_case(&text))
        {
            headings.push(text.clone());
        }
        kept.push(ScreenLine {
            text,
            rect: line.rect,
            heading: line.heading,
            in_document: true,
        });
    }
    for h in extra_headings {
        let h = normalize_line(h);
        if h.is_empty() || h.chars().count() > 200 || headings.len() >= 12 {
            continue;
        }
        if !headings.iter().any(|x| x.eq_ignore_ascii_case(&h)) {
            headings.push(h);
        }
    }
    let text = kept
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    PreparedText {
        char_count: text.chars().count(),
        text,
        headings,
    }
}

pub fn prepare_browser_content(probe: &BrowserContentProbe) -> PreparedText {
    // Fail closed when the documented viewport is missing or invalid.
    let Some(doc_rect) = probe.ocr_region() else {
        return PreparedText::default();
    };
    // Defense in depth: even if a source probe contained a line outside the
    // viewport or overlapping a sensitive field rectangle, never let it into
    // the prepared text.
    let safe_lines: Vec<ScreenLine> = probe
        .lines
        .iter()
        .filter(|line| {
            line.in_document
                && line.rect.is_valid()
                && doc_rect.contains_center(&line.rect)
                && !probe
                    .sensitive_rects
                    .iter()
                    .any(|s| s.intersects(&line.rect))
        })
        .cloned()
        .collect();
    prepare_visible_lines(&safe_lines, &probe.headings)
}

/// Assemble a browser observation only after identity verification passed and
/// was rechecked. Sensitive nodes are already excluded by the source probe.
pub fn build_browser_observation(
    page: &VerifiedBrowserPage,
    prepared: &PreparedText,
    ocr: Option<String>,
    png: Option<Vec<u8>>,
    phash: Option<u64>,
) -> Option<Observation> {
    let ocr_clean = ocr.map(|o| crate::filter::dedupe_lines(&o)).filter(|o| !o.is_empty());
    let mut text = prepared.text.trim().to_string();
    if let Some(o) = &ocr_clean {
        let merged = merge_ocr_text(&text, o);
        text = merged.trim().to_string();
    }
    if text.is_empty() {
        return None;
    }
    let text = crate::filter::clip_chars(&text, crate::domain::MAX_EPISODE_CHARS * 2);
    Some(Observation {
        id: uuid::Uuid::new_v4().to_string(),
        captured_at: chrono::Utc::now().to_rfc3339(),
        app: page.app.clone(),
        window_title: page.title.clone(),
        url: Some(page.url.clone()),
        domain: page.domain.clone(),
        visible_text: text.clone(),
        headings: prepared.headings.clone(),
        roles: vec!["Document".into()],
        screenshot_png: png,
        ocr_text: ocr_clean,
        content_hash: hash_text(&text),
        perceptual_hash: phash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(url: &str) -> BrowserIdentityProbe {
        BrowserIdentityProbe {
            address_values: vec![url.into()],
            private_marker: false,
            protected_marker: false,
            normal_marker: true,
            address_editing: false,
            document_rect: Some(ScreenRect::new(0, 120, 1000, 800)),
        }
    }

    fn line(text: &str, rect: ScreenRect, in_document: bool) -> ScreenLine {
        ScreenLine {
            text: text.into(),
            rect,
            heading: false,
            in_document,
        }
    }

    #[test]
    fn verifies_chrome_and_edge_pages_and_normalizes_scheme() {
        let p = verify_browser_identity(
            "chrome.exe",
            7,
            "Docs - Google Chrome",
            &identity("https://docs.example/guide"),
            &[],
            false,
        )
        .unwrap();
        assert_eq!(p.kind, BrowserKind::Chrome);
        assert_eq!(p.domain.as_deref(), Some("docs.example"));
        assert_eq!(p.canonical_url, "https://docs.example/guide");

        let e = verify_browser_identity(
            "MSEDGE.EXE",
            8,
            "Docs - Microsoft Edge",
            &identity("docs.example/guide#part"),
            &[],
            false,
        )
        .unwrap();
        assert_eq!(e.kind, BrowserKind::Edge);
        assert_eq!(e.canonical_url, "https://docs.example/guide");

        assert_eq!(
            verify_browser_identity("firefox.exe", 1, "Docs", &identity("https://docs.example"), &[], false),
            Err(BrowserSkip::NotBrowser)
        );
    }

    #[test]
    fn skips_private_protected_unknown_and_denied_pages() {
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Bank - Incognito - Google Chrome", &identity("https://bank.test"), &[], false),
            Err(BrowserSkip::Private)
        );
        assert_eq!(
            verify_browser_identity("msedge.exe", 1, "Bank - InPrivate - Microsoft Edge", &identity("https://bank.test"), &[], false),
            Err(BrowserSkip::Private)
        );
        let mut private_probe = identity("https://docs.example");
        private_probe.private_marker = true;
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Docs", &private_probe, &[], false),
            Err(BrowserSkip::Private)
        );
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Settings", &identity("chrome://settings"), &[], false),
            Err(BrowserSkip::Protected)
        );
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Settings", &identity("file:///C:/secret.txt"), &[], false),
            Err(BrowserSkip::Protected)
        );
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Docs", &identity("https://user:pw@docs.example"), &[], false),
            Err(BrowserSkip::Protected)
        );
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Docs", &identity("just some search words"), &[], false),
            Err(BrowserSkip::Unidentified)
        );
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Docs", &BrowserIdentityProbe::default(), &[], false),
            Err(BrowserSkip::Unidentified)
        );
        assert_eq!(
            verify_browser_identity("msedge.exe", 1, "Docs", &identity("https://bank.test/login"), &["bank.test".into()], false),
            Err(BrowserSkip::Denied)
        );
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Docs", &identity("https://docs.example"), &[], true),
            Err(BrowserSkip::Protected)
        );
    }

    #[test]
    fn ordinary_private_word_in_page_title_is_not_private_browsing() {
        let p = verify_browser_identity(
            "chrome.exe",
            1,
            "Private equity memo - Google Chrome",
            &identity("https://docs.example/memo"),
            &[],
            false,
        );
        assert!(p.is_ok());
    }

    #[test]
    fn recheck_discards_tab_and_window_switches() {
        let before = verify_browser_identity(
            "chrome.exe",
            10,
            "Docs - Google Chrome",
            &identity("https://docs.example/a"),
            &[],
            false,
        )
        .unwrap();
        assert!(revalidate_browser_identity(
            &before,
            "chrome.exe",
            10,
            "Docs - Google Chrome",
            &identity("https://docs.example/a#section"),
            &[],
            false
        )
        .is_ok());
        assert_eq!(
            revalidate_browser_identity(
                &before,
                "chrome.exe",
                10,
                "Other - Google Chrome",
                &identity("https://docs.example/b"),
                &[],
                false
            ),
            Err(BrowserSkip::Changed)
        );
        assert_eq!(
            revalidate_browser_identity(
                &before,
                "chrome.exe",
                11,
                "Docs - Google Chrome",
                &identity("https://docs.example/a"),
                &[],
                false
            ),
            Err(BrowserSkip::NotForeground)
        );
        let mut priv_probe = identity("https://docs.example/a");
        priv_probe.private_marker = true;
        assert_eq!(
            revalidate_browser_identity(&before, "chrome.exe", 10, "Docs - Google Chrome", &priv_probe, &[], false),
            Err(BrowserSkip::Private)
        );
        assert_eq!(
            revalidate_browser_identity(
                &before,
                "chrome.exe",
                10,
                "Docs - Google Chrome",
                &identity("https://docs.example/b"),
                &[],
                false
            ),
            Err(BrowserSkip::Changed)
        );
        let mut resized = identity("https://docs.example/a#section");
        resized.document_rect = Some(ScreenRect::new(0, 130, 1000, 800));
        assert_eq!(
            revalidate_browser_identity(
                &before,
                "chrome.exe",
                10,
                "Docs - Google Chrome",
                &resized,
                &[],
                false
            ),
            Err(BrowserSkip::Changed)
        );
    }

    #[test]
    fn companion_frames_must_match_the_verified_active_page() {
        let page = verify_browser_identity(
            "chrome.exe",
            4,
            "Docs - Google Chrome",
            &identity("https://docs.example/page"),
            &[],
            false,
        )
        .unwrap();
        assert!(frame_matches_verified(
            Some("https://docs.example/page#top"),
            Some("Docs"),
            Some(false),
            &page
        ));
        assert!(!frame_matches_verified(
            Some("https://docs.example/other"),
            Some("Other"),
            Some(false),
            &page
        ));
        assert!(!frame_matches_verified(
            Some("https://docs.example/page"),
            Some("Docs"),
            Some(true),
            &page
        ));
        // Unknown privacy is rejected even when the URL matches.
        assert!(!frame_matches_verified(
            Some("https://docs.example/page"),
            Some("Docs"),
            None,
            &page
        ));
        // Stale/mismatched document title is rejected.
        assert!(!frame_matches_verified(
            Some("https://docs.example/page"),
            Some("Other tab"),
            Some(false),
            &page
        ));
        // A loose substring of the window title must not match.
        assert!(!window_title_matches(
            "firefox.exe",
            "Docs",
            "Not Docs - Mozilla Firefox"
        ));
        assert!(window_title_matches(
            "firefox.exe",
            "Docs",
            "Docs - Mozilla Firefox"
        ));
        assert!(!frame_matches_verified(
            Some("chrome://settings"),
            Some("Settings"),
            Some(false),
            &page
        ));
        assert!(!frame_matches_verified(None, Some("Docs"), Some(false), &page));
    }

    #[test]
    fn unknown_normal_status_editing_and_conflicting_address_bars_are_rejected() {
        let mut uncertain = identity("https://docs.example/a");
        uncertain.normal_marker = false;
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Docs - Google Chrome", &uncertain, &[], false),
            Err(BrowserSkip::Unidentified)
        );

        let mut editing = identity("https://docs.example/a");
        editing.address_editing = true;
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Docs - Google Chrome", &editing, &[], false),
            Err(BrowserSkip::Unidentified)
        );

        let mut conflicting = identity("https://docs.example/a");
        conflicting.address_values.push("https://evil.example/b".into());
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Docs - Google Chrome", &conflicting, &[], false),
            Err(BrowserSkip::Unidentified)
        );

        let mut missing_viewport = identity("https://docs.example/a");
        missing_viewport.document_rect = None;
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Docs - Google Chrome", &missing_viewport, &[], false),
            Err(BrowserSkip::Unidentified)
        );

        let mut private_over_normal = identity("https://docs.example/a");
        private_over_normal.private_marker = true;
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Docs - Google Chrome", &private_over_normal, &[], false),
            Err(BrowserSkip::Private)
        );

        let mut empty_candidate = identity("https://docs.example/a");
        empty_candidate.address_values.push(String::new());
        assert_eq!(
            verify_browser_identity("chrome.exe", 1, "Docs - Google Chrome", &empty_candidate, &[], false),
            Err(BrowserSkip::Unidentified)
        );
    }

    #[test]
    fn missing_viewport_content_probe_cannot_prepare_or_ocr() {
        let content = BrowserContentProbe {
            lines: vec![line("Visible text", ScreenRect::new(10, 150, 200, 180), true)],
            headings: vec!["Heading".into()],
            sensitive_rects: vec![],
            document_rect: None,
        };
        assert!(content.ocr_region().is_none());
        let prepared = prepare_browser_content(&content);
        assert!(prepared.text.is_empty());
        assert!(prepared.headings.is_empty());

        let mut no_sensitive = BrowserContentProbe {
            lines: vec![line("secret", ScreenRect::new(10, 150, 200, 180), true)],
            headings: vec![],
            sensitive_rects: vec![ScreenRect::new(20, 150, 200, 180)],
            document_rect: Some(ScreenRect::new(0, 100, 800, 600)),
        };
        let prepared = prepare_browser_content(&no_sensitive);
        assert!(!prepared.text.contains("secret"));
        no_sensitive.sensitive_rects.clear();
        assert_eq!(
            prepare_browser_content(&no_sensitive).text,
            "secret"
        );
    }

    #[test]
    fn overlapping_text_is_deduplicated_and_headings_collected() {
        let lines = vec![
            ScreenLine { heading: true, ..line("Report", ScreenRect::new(0, 0, 200, 30), true) },
            line("Report", ScreenRect::new(0, 0, 200, 30), true),
            line("Revenue grew", ScreenRect::new(0, 40, 200, 70), true),
            // Repeated text in another visible location is kept.
            line("Revenue grew", ScreenRect::new(0, 80, 200, 110), true),
            // Offscreen / outside document content is ignored.
            line("Offscreen message", ScreenRect::new(0, 900, 200, 930), false),
        ];
        let prepared = prepare_visible_lines(&lines, &["Report".into(), "Summary".into()]);
        assert_eq!(prepared.text, "Report\nRevenue grew\nRevenue grew");
        assert_eq!(prepared.headings, vec!["Report", "Summary"]);
        assert_eq!(prepared.char_count, "Report\nRevenue grew\nRevenue grew".len());
    }

    #[test]
    fn observation_merges_only_new_ocr_and_keeps_sensitive_fields_out() {
        let page = verify_browser_identity(
            "chrome.exe",
            3,
            "Login - Google Chrome",
            &identity("https://ok.test/login"),
            &[],
            false,
        )
        .unwrap();
        let content = BrowserContentProbe {
            lines: vec![
                ScreenLine { heading: true, ..line("Sign in", ScreenRect::new(0, 0, 200, 30), true) },
                line("Welcome back", ScreenRect::new(0, 40, 200, 70), true),
                // Even a document line overlapping a sensitive field is excluded.
                line("hunter2", ScreenRect::new(0, 80, 200, 110), true),
            ],
            headings: vec![],
            sensitive_rects: vec![ScreenRect::new(0, 80, 200, 110)],
            document_rect: Some(ScreenRect::new(0, 0, 800, 600)),
        };
        let prepared = prepare_browser_content(&content);
        let obs = build_browser_observation(
            &page,
            &prepared,
            Some("Welcome back\nUse your passkey".into()),
            None,
            None,
        )
        .unwrap();
        assert_eq!(obs.visible_text, "Sign in\nWelcome back\nUse your passkey");
        assert_eq!(obs.url.as_deref(), Some("https://ok.test/login"));
        assert_eq!(obs.domain.as_deref(), Some("ok.test"));
        assert!(!obs.visible_text.contains("hunter2"));
        assert!(build_browser_observation(&page, &PreparedText::default(), None, None, None).is_none());
    }

    #[test]
    fn thin_body_text_is_flagged_for_ocr() {
        let only_toolbar = prepare_visible_lines(&[line("short", ScreenRect::new(0, 0, 10, 10), true)], &[]);
        assert!(only_toolbar.is_thin());
        let long = "This is a meaningful visible paragraph with plenty of text to prove the page body is readable for capture.";
        let body = prepare_visible_lines(&[line(long, ScreenRect::new(0, 0, 300, 30), true)], &[]);
        assert!(!body.is_thin());
    }
}
