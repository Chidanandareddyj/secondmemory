#[cfg(any(windows, test))]
use crate::sources::browser::private_marker_text;
use crate::sources::browser::{
    BrowserContentProbe, BrowserIdentityProbe, PreparedText, ScreenLine,
    ScreenRect,
};

/// UI Automation control type IDs.
#[cfg(any(windows, test))]
mod control_type {
    pub const CT_BUTTON: i32 = 50000;
    pub const CT_COMBOBOX: i32 = 50003;
    pub const CT_EDIT: i32 = 50004;
    pub const CT_HYPERLINK: i32 = 50005;
    pub const CT_IMAGE: i32 = 50006;
    pub const CT_LISTITEM: i32 = 50007;
    pub const CT_MENUITEM: i32 = 50011;
    pub const CT_SLIDER: i32 = 50015;
    pub const CT_SPINNER: i32 = 50016;
    pub const CT_TAB: i32 = 50018;
    pub const CT_TABITEM: i32 = 50019;
    pub const CT_TEXT: i32 = 50020;
    pub const CT_TREEITEM: i32 = 50024;
    pub const CT_DATAITEM: i32 = 50029;
    pub const CT_DOCUMENT: i32 = 50030;
    pub const CT_WINDOW: i32 = 50032;
    pub const CT_HEADERITEM: i32 = 50035;
    pub const CT_TITLEBAR: i32 = 50037;
}
#[cfg(any(windows, test))]
use control_type::*;

/// Visible UI Automation content for a native (non-browser) window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiaWindowProbe {
    pub complete: bool,
    pub document_rect: Option<ScreenRect>,
    pub lines: Vec<ScreenLine>,
    pub headings: Vec<String>,
    pub sensitive_rects: Vec<ScreenRect>,
}

impl UiaWindowProbe {
    pub fn prepare_text(&self) -> PreparedText {
        crate::sources::browser::prepare_visible_lines(&self.lines, &self.headings)
    }
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RawUiaElement {
    pub control_type: i32,
    pub name: String,
    pub automation_id: String,
    pub localized_type: String,
    pub aria_role: String,
    pub class_name: String,
    pub offscreen: bool,
    pub is_password: bool,
    pub has_keyboard_focus: bool,
    pub rect: ScreenRect,
    pub value: Option<String>,
}

#[cfg(any(windows, test))]
fn is_sensitive_control(control_type: i32) -> bool {
    matches!(control_type, CT_EDIT | CT_COMBOBOX | CT_SPINNER | CT_SLIDER)
}

#[cfg(any(windows, test))]
fn is_content_control(control_type: i32) -> bool {
    matches!(
        control_type,
        CT_TEXT | CT_HYPERLINK | CT_LISTITEM | CT_DATAITEM | CT_HEADERITEM | CT_TREEITEM
    )
}

#[cfg(any(windows, test))]
fn visible_in_window(rect: ScreenRect, window: ScreenRect) -> bool {
    rect.is_valid() && window.intersects(&rect) && window.contains_center(&rect)
}

#[cfg(any(windows, test))]
fn contained_in_window(rect: ScreenRect, window: ScreenRect) -> bool {
    rect.is_valid()
        && rect.left >= window.left
        && rect.top >= window.top
        && rect.right <= window.right
        && rect.bottom <= window.bottom
}

#[cfg(any(windows, test))]
fn find_document_rect(raw: &[RawUiaElement], window: ScreenRect) -> Option<ScreenRect> {
    raw.iter()
        .filter(|e| {
            e.control_type == CT_DOCUMENT
                && !e.offscreen
                && visible_in_window(e.rect, window)
                // An unsafe/malformed document viewport extending outside the
                // window cannot bound OCR; fail closed instead of using it.
                && contained_in_window(e.rect, window)
        })
        .map(|e| e.rect)
        .max_by_key(|r| r.area())
}

#[cfg(any(windows, test))]
fn inside_document(rect: ScreenRect, doc_rect: Option<ScreenRect>) -> bool {
    doc_rect.is_some_and(|d| d.contains_center(&rect))
}

#[cfg(any(windows, test))]
fn is_page_controlled_control_type(control_type: i32) -> bool {
    matches!(
        control_type,
        CT_DOCUMENT | CT_TAB | CT_TABITEM | CT_WINDOW | CT_TITLEBAR
    )
}

#[cfg(any(windows, test))]
fn is_trusted_browser_chrome(
    e: &RawUiaElement,
    window: ScreenRect,
    doc_rect: Option<ScreenRect>,
) -> bool {
    !e.offscreen
        && visible_in_window(e.rect, window)
        && !inside_document(e.rect, doc_rect)
        && !is_page_controlled_control_type(e.control_type)
}

#[cfg(any(windows, test))]
fn has_private_marker(e: &RawUiaElement) -> bool {
    let combined = format!(
        "{} {} {} {}",
        e.name, e.automation_id, e.localized_type, e.class_name
    );
    private_marker_text(&combined)
}

#[cfg(any(windows, test))]
fn has_normal_marker(e: &RawUiaElement) -> bool {
    // Normal Chrome/Edge windows expose a profile/account/avatar control in
    // browser chrome; private windows replace it with an Incognito/InPrivate
    // indicator. Only interactive/icon chrome controls can prove normal mode:
    // page-controlled tab/document/window/title text and plain text nodes must
    // never satisfy this signal.
    if !matches!(e.control_type, CT_BUTTON | CT_IMAGE | CT_MENUITEM) {
        return false;
    }
    const NORMAL_MARKERS: &[&str] = &[
        "profile",
        "account",
        "avatar",
        "identity",
        "profil",
        "perfil",
        "cuenta",
        "compte",
        "conta",
        "konto",
        "профиль",
        "配置文件",
        "設定檔",
        "プロフィール",
        "프로필",
    ];
    let combined = format!("{} {} {}", e.name, e.automation_id, e.class_name).to_lowercase();
    NORMAL_MARKERS.iter().any(|m| combined.contains(m))
}

#[cfg(any(windows, test))]
fn has_protected_marker(e: &RawUiaElement) -> bool {
    let combined = format!("{} {} {}", e.name, e.automation_id, e.localized_type).to_lowercase();
    combined.contains("protected content")
        || combined.contains("drm protected")
        || combined.contains("content protection")
}

#[cfg(any(windows, test))]
fn is_address_candidate(
    e: &RawUiaElement,
    window: ScreenRect,
    doc_rect: Option<ScreenRect>,
) -> bool {
    let Some(doc) = doc_rect else {
        return false;
    };
    if e.control_type != CT_EDIT
        || e.is_password
        || e.offscreen
        || !visible_in_window(e.rect, window)
        || inside_document(e.rect, doc_rect)
        // Omnibox sits above the page viewport, never inside/over it.
        || e.rect.bottom > doc.top + 8
    {
        return false;
    }
    let id = e.automation_id.to_lowercase();
    let name = e.name.to_lowercase();
    let id_marker = id == "addresseditbox"
        || id.contains("omnibox")
        || id.contains("addressedit")
        || id.contains("addressbar")
        || id.contains("address_bar");
    let name_marker = (name.contains("address")
        && (name.contains("bar") || name.contains("search") || name.contains("url")))
        || name.contains("omnibox")
        || name.contains("search or enter")
        || name.contains("enter web address");
    id_marker || name_marker
}

#[cfg(any(windows, test))]
fn heading_element(e: &RawUiaElement) -> bool {
    let l = e.localized_type.to_lowercase();
    let aria = e.aria_role.to_lowercase();
    l.contains("heading") || aria == "heading" || aria.contains("heading")
}

#[cfg(any(windows, test))]
pub(crate) fn build_browser_identity_probe(
    window: ScreenRect,
    raw: &[RawUiaElement],
) -> BrowserIdentityProbe {
    let doc_rect = find_document_rect(raw, window);
    let mut probe = BrowserIdentityProbe {
        document_rect: doc_rect,
        ..Default::default()
    };
    for e in raw {
        // Only trusted browser chrome (outside the page document and not tab
        // strip/window title text) may contribute privacy or address signals.
        if !is_trusted_browser_chrome(e, window, doc_rect) {
            continue;
        }
        if has_private_marker(e) {
            probe.private_marker = true;
        }
        if has_protected_marker(e) {
            probe.protected_marker = true;
        }
        if has_normal_marker(e) {
            probe.normal_marker = true;
        }
        if is_address_candidate(e, window, doc_rect) {
            if e.has_keyboard_focus {
                probe.address_editing = true;
            }
            match e.value.as_ref().map(|v| v.trim().to_string()) {
                Some(value) if !value.is_empty() => probe.address_values.push(value),
                // An unreadable or empty address bar is uncertain, not proof
                // that another address candidate is the active one.
                _ => probe.address_editing = true,
            }
        }
    }
    probe.address_values.sort();
    probe.address_values.dedup();
    probe
}

#[cfg(any(windows, test))]
pub(crate) fn build_browser_content_probe(
    window: ScreenRect,
    raw: &[RawUiaElement],
) -> BrowserContentProbe {
    // Fail closed when the active document viewport cannot be established:
    // never fall back to the whole client area for browser OCR.
    let Some(doc_rect) = find_document_rect(raw, window) else {
        return BrowserContentProbe::default();
    };
    let mut probe = BrowserContentProbe {
        document_rect: Some(doc_rect),
        ..Default::default()
    };
    for e in raw {
        if e.offscreen || !visible_in_window(e.rect, window) {
            continue;
        }
        if !e.rect.intersects(&doc_rect) {
            continue;
        }
        if e.is_password || is_sensitive_control(e.control_type) {
            probe.sensitive_rects.push(e.rect);
        }
    }
    let mut lines: Vec<ScreenLine> = Vec::new();
    for e in raw {
        if e.offscreen || !visible_in_window(e.rect, window) {
            continue;
        }
        // Browser page content comes only from the document viewport, never
        // from browser chrome/toolbars.
        if !inside_document(e.rect, Some(doc_rect)) {
            continue;
        }
        if e.is_password || is_sensitive_control(e.control_type) {
            continue;
        }
        if !is_content_control(e.control_type) {
            continue;
        }
        let text = crate::filter::normalize_line(&e.name);
        if text.is_empty() {
            continue;
        }
        if probe.sensitive_rects.iter().any(|s| s.intersects(&e.rect)) {
            continue;
        }
        let heading = heading_element(e);
        if heading && probe.headings.len() < 12 {
            let truncated: String = text.chars().take(200).collect();
            if !probe
                .headings
                .iter()
                .any(|h| h.eq_ignore_ascii_case(&truncated))
            {
                probe.headings.push(truncated);
            }
        }
        lines.push(ScreenLine {
            text,
            rect: e.rect,
            heading,
            in_document: true,
        });
    }
    probe.lines = lines;
    probe
}

#[cfg(any(windows, test))]
pub(crate) fn build_window_probe(window: ScreenRect, raw: &[RawUiaElement]) -> UiaWindowProbe {
    let doc_rect = find_document_rect(raw, window);
    let mut probe = UiaWindowProbe {
        complete: true,
        document_rect: doc_rect,
        ..Default::default()
    };
    for e in raw {
        if e.offscreen || !visible_in_window(e.rect, window) {
            continue;
        }
        if e.is_password || is_sensitive_control(e.control_type) {
            probe.sensitive_rects.push(e.rect);
        }
    }
    for e in raw {
        if e.offscreen || !visible_in_window(e.rect, window) {
            continue;
        }
        if e.is_password || is_sensitive_control(e.control_type) {
            continue;
        }
        if !is_content_control(e.control_type) {
            continue;
        }
        if probe
            .sensitive_rects
            .iter()
            .any(|s| s.contains_center(&e.rect))
        {
            continue;
        }
        let text = crate::filter::normalize_line(&e.name);
        if text.is_empty() {
            continue;
        }
        let heading = heading_element(e);
        let in_document = doc_rect.is_none_or(|d| d.contains_center(&e.rect));
        if heading && probe.headings.len() < 12 {
            let truncated: String = text.chars().take(200).collect();
            if !probe
                .headings
                .iter()
                .any(|h| h.eq_ignore_ascii_case(&truncated))
            {
                probe.headings.push(truncated);
            }
        }
        probe.lines.push(ScreenLine {
            text,
            rect: e.rect,
            heading,
            in_document,
        });
    }
    probe
}

#[cfg(windows)]
use windows::core::VARIANT;
#[cfg(windows)]
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCacheRequest, IUIAutomationCondition,
    IUIAutomationElement, IUIAutomationElementArray, IUIAutomationValuePattern, TreeScope_Subtree,
    UIA_AriaRolePropertyId, UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId,
    UIA_ClassNamePropertyId, UIA_ControlTypePropertyId, UIA_HasKeyboardFocusPropertyId,
    UIA_IsOffscreenPropertyId, UIA_IsPasswordPropertyId, UIA_LocalizedControlTypePropertyId,
    UIA_NamePropertyId, UIA_ValuePatternId, UIA_PROPERTY_ID,
};

#[cfg(windows)]
fn cache_request(
    auto: &IUIAutomation,
    properties: &[UIA_PROPERTY_ID],
) -> Option<IUIAutomationCacheRequest> {
    unsafe {
        let request = auto.CreateCacheRequest().ok()?;
        for property in properties {
            request.AddProperty(*property).ok()?;
        }
        Some(request)
    }
}

#[cfg(windows)]
fn structure_cache(auto: &IUIAutomation) -> Option<IUIAutomationCacheRequest> {
    cache_request(
        auto,
        &[
            UIA_ControlTypePropertyId,
            UIA_IsOffscreenPropertyId,
            UIA_BoundingRectanglePropertyId,
            UIA_IsPasswordPropertyId,
        ],
    )
}

#[cfg(windows)]
fn cached_structure(el: &IUIAutomationElement) -> Option<(i32, bool, bool, ScreenRect)> {
    unsafe {
        let control_type = el.CachedControlType().ok()?.0;
        let offscreen = el.CachedIsOffscreen().ok()?.as_bool();
        let is_password = el.CachedIsPassword().ok()?.as_bool();
        let rect = el.CachedBoundingRectangle().ok()?;
        Some((
            control_type,
            offscreen,
            is_password,
            ScreenRect::new(rect.left, rect.top, rect.right, rect.bottom),
        ))
    }
}

#[cfg(windows)]
fn cached_elements(
    elements: &IUIAutomationElementArray,
    fail_closed: bool,
) -> Option<Vec<IUIAutomationElement>> {
    unsafe {
        let n = elements.Length().ok()?;
        let mut refs = Vec::new();
        for i in 0..n {
            match elements.GetElement(i) {
                Ok(el) => refs.push(el),
                // Only a query which excludes every sensitive control may skip
                // an element that disappeared while its snapshot was read.
                Err(_) if !fail_closed => continue,
                Err(_) => return None,
            }
        }
        Some(refs)
    }
}

#[cfg(windows)]
fn visible_condition(auto: &IUIAutomation) -> Option<IUIAutomationCondition> {
    unsafe {
        auto.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false))
            .ok()
    }
}

#[cfg(windows)]
fn content_condition(auto: &IUIAutomation) -> Option<IUIAutomationCondition> {
    unsafe {
        let mut types = Vec::new();
        for control_type in [
            CT_TEXT,
            CT_HYPERLINK,
            CT_LISTITEM,
            CT_DATAITEM,
            CT_HEADERITEM,
            CT_TREEITEM,
            CT_DOCUMENT,
        ] {
            types.push(Some(
                auto.CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(control_type),
                )
                .ok()?,
            ));
        }
        let content_types = auto.CreateOrConditionFromNativeArray(&types).ok()?;
        let visible = visible_condition(auto)?;
        let not_password = auto
            .CreatePropertyCondition(UIA_IsPasswordPropertyId, &VARIANT::from(false))
            .ok()?;
        auto.CreateAndConditionFromNativeArray(&[
            Some(visible),
            Some(not_password),
            Some(content_types),
        ])
        .ok()
    }
}

#[cfg(windows)]
fn sensitive_condition(auto: &IUIAutomation) -> Option<IUIAutomationCondition> {
    unsafe {
        let password = auto
            .CreatePropertyCondition(UIA_IsPasswordPropertyId, &VARIANT::from(true))
            .ok()?;
        let mut conditions = vec![Some(password)];
        for control_type in [CT_EDIT, CT_COMBOBOX, CT_SPINNER, CT_SLIDER] {
            conditions.push(Some(
                auto.CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(control_type),
                )
                .ok()?,
            ));
        }
        auto.CreateOrConditionFromNativeArray(&conditions).ok()
    }
}

#[cfg(windows)]
fn collect_identity_elements(
    auto: &IUIAutomation,
    root: &IUIAutomationElement,
    window: ScreenRect,
    read_address_values: bool,
) -> Option<Vec<RawUiaElement>> {
    unsafe {
        // No Name/AutomationId/ClassName is cached here: before verification,
        // even bulk-fetching those strings for the page would read page text.
        let visible = visible_condition(auto)?;
        let structure = structure_cache(auto)?;
        let elements = root
            .FindAllBuildCache(TreeScope_Subtree, &visible, &structure)
            .ok()?;
        // Any unreadable visible element could be a private-mode marker, so
        // identity remains fail closed rather than skipping it.
        let refs = cached_elements(&elements, true)?;
        let mut meta = Vec::with_capacity(refs.len());
        let mut doc_rect = None;
        for el in &refs {
            let (control_type, offscreen, _, rect) = cached_structure(el)?;
            if control_type == CT_DOCUMENT
                && !offscreen
                && visible_in_window(rect, window)
                && doc_rect.is_none_or(|d: ScreenRect| rect.area() > d.area())
            {
                doc_rect = Some(rect);
            }
            meta.push((control_type, offscreen, rect));
        }

        // This second cache is applied only to trusted browser chrome. Page,
        // tab and window-title strings are never fetched during identity.
        let metadata = cache_request(
            auto,
            &[
                UIA_NamePropertyId,
                UIA_AutomationIdPropertyId,
                UIA_LocalizedControlTypePropertyId,
                UIA_AriaRolePropertyId,
                UIA_ClassNamePropertyId,
                UIA_HasKeyboardFocusPropertyId,
                UIA_IsPasswordPropertyId,
            ],
        )?;
        let mut raw = Vec::with_capacity(refs.len());
        for (el, (control_type, offscreen, rect)) in refs.iter().zip(meta) {
            let inside = inside_document(rect, doc_rect);
            if inside || doc_rect.is_none() || is_page_controlled_control_type(control_type) {
                raw.push(RawUiaElement {
                    control_type,
                    offscreen,
                    rect,
                    ..Default::default()
                });
                continue;
            }
            let cached = el.BuildUpdatedCache(&metadata).ok()?;
            let name = cached.CachedName().ok()?.to_string();
            let automation_id = cached
                .CachedAutomationId()
                .map(|s| s.to_string())
                .unwrap_or_default();
            let localized_type = cached.CachedLocalizedControlType().ok()?.to_string();
            let aria_role = cached
                .CachedAriaRole()
                .map(|s| s.to_string())
                .unwrap_or_default();
            let class_name = cached
                .CachedClassName()
                .map(|s| s.to_string())
                .unwrap_or_default();
            let is_password = cached.CachedIsPassword().ok()?.as_bool();
            let mut item = RawUiaElement {
                control_type,
                name,
                automation_id,
                localized_type,
                aria_role,
                class_name,
                offscreen,
                is_password,
                has_keyboard_focus: cached
                    .CachedHasKeyboardFocus()
                    .map(|b| b.as_bool())
                    .unwrap_or(true),
                rect,
                value: None,
            };
            // The value pattern is requested only for the recognized omnibox
            // candidate, never for a page edit or password control.
            if read_address_values && is_address_candidate(&item, window, doc_rect) {
                if let Ok(pattern) =
                    el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                {
                    if let Ok(value) = pattern.CurrentValue() {
                        item.value = Some(value.to_string());
                    }
                }
            }
            raw.push(item);
        }
        Some(raw)
    }
}

#[cfg(windows)]
fn collect_content_elements(
    auto: &IUIAutomation,
    root: &IUIAutomationElement,
) -> Option<Vec<RawUiaElement>> {
    unsafe {
        let content_cache = cache_request(
            auto,
            &[
                UIA_ControlTypePropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsPasswordPropertyId,
                UIA_NamePropertyId,
                UIA_AutomationIdPropertyId,
                UIA_LocalizedControlTypePropertyId,
                UIA_AriaRolePropertyId,
                UIA_ClassNamePropertyId,
            ],
        )?;
        let content = content_condition(auto)?;
        let elements = root
            .FindAllBuildCache(TreeScope_Subtree, &content, &content_cache)
            .ok()?;
        // This query includes only visible, non-password content/document
        // controls. A vanished member cannot conceal a sensitive field.
        let refs = cached_elements(&elements, false)?;
        let mut raw = Vec::with_capacity(refs.len());
        for el in refs {
            let Some((control_type, offscreen, is_password, rect)) = cached_structure(&el) else {
                continue;
            };
            raw.push(RawUiaElement {
                control_type,
                name: el.CachedName().map(|s| s.to_string()).unwrap_or_default(),
                automation_id: el
                    .CachedAutomationId()
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                localized_type: el
                    .CachedLocalizedControlType()
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                aria_role: el
                    .CachedAriaRole()
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                class_name: el
                    .CachedClassName()
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                offscreen,
                is_password,
                rect,
                ..Default::default()
            });
        }

        // Scan the entire subtree for every sensitive control, including
        // offscreen ones. There is deliberately no element-count truncation:
        // a partial sensitive scan could make page text or OCR unsafe.
        let sensitive = sensitive_condition(auto)?;
        let structure = structure_cache(auto)?;
        let elements = root
            .FindAllBuildCache(TreeScope_Subtree, &sensitive, &structure)
            .ok()?;
        let refs = cached_elements(&elements, true)?;
        raw.reserve(refs.len());
        for el in refs {
            let (control_type, offscreen, is_password, rect) = cached_structure(&el)?;
            raw.push(RawUiaElement {
                control_type,
                offscreen,
                is_password,
                rect,
                ..Default::default()
            });
        }
        Some(raw)
    }
}

#[cfg(windows)]
fn collect_elements(
    hwnd: isize,
    include_document_text: bool,
    read_address_values: bool,
) -> Option<(ScreenRect, Vec<RawUiaElement>)> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let auto: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let hwnd = windows::Win32::Foundation::HWND(hwnd as *mut _);
        let root = auto.ElementFromHandle(hwnd).ok()?;
        let root_rect = root.CurrentBoundingRectangle().ok()?;
        let window = ScreenRect::new(
            root_rect.left,
            root_rect.top,
            root_rect.right,
            root_rect.bottom,
        );
        if !window.is_valid() {
            return None;
        }
        let raw = if include_document_text {
            collect_content_elements(&auto, &root)?
        } else {
            collect_identity_elements(&auto, &root, window, read_address_values)?
        };
        Some((window, raw))
    }
}

#[cfg(all(test, windows))]
pub(crate) fn uia_subtree_element_count_for_test(hwnd: isize) -> Option<i32> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let auto: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = auto
            .ElementFromHandle(windows::Win32::Foundation::HWND(hwnd as *mut _))
            .ok()?;
        // Test-only proof that the large fixture really exceeds the old cap.
        // No properties or page text are fetched by this structural count.
        let all = auto.CreateTrueCondition().ok()?;
        root.FindAll(TreeScope_Subtree, &all).ok()?.Length().ok()
    }
}

#[cfg(windows)]
pub fn uia_browser_identity(hwnd: isize) -> BrowserIdentityProbe {
    match collect_elements(hwnd, false, true) {
        Some((window, raw)) => build_browser_identity_probe(window, &raw),
        None => BrowserIdentityProbe::default(),
    }
}

#[cfg(windows)]
pub fn uia_browser_content(hwnd: isize) -> BrowserContentProbe {
    match collect_elements(hwnd, true, false) {
        Some((window, raw)) => build_browser_content_probe(window, &raw),
        None => BrowserContentProbe::default(),
    }
}

#[cfg(windows)]
pub fn uia_window_probe(hwnd: isize) -> UiaWindowProbe {
    match collect_elements(hwnd, true, false) {
        Some((window, raw)) => build_window_probe(window, &raw),
        None => UiaWindowProbe::default(),
    }
}

#[cfg(not(windows))]
pub fn uia_browser_identity(_hwnd: isize) -> BrowserIdentityProbe {
    BrowserIdentityProbe::default()
}

#[cfg(not(windows))]
pub fn uia_browser_content(_hwnd: isize) -> BrowserContentProbe {
    BrowserContentProbe::default()
}

#[cfg(not(windows))]
pub fn uia_window_probe(_hwnd: isize) -> UiaWindowProbe {
    UiaWindowProbe::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::should_skip_uia;

    fn el(control_type: i32, name: &str, rect: ScreenRect) -> RawUiaElement {
        RawUiaElement {
            control_type,
            name: name.into(),
            rect,
            ..Default::default()
        }
    }

    #[test]
    fn uia_edit_is_skipped_at_filter() {
        assert!(should_skip_uia("Edit", false));
        assert!(!should_skip_uia("Text", false));
    }

    #[test]
    fn identity_probe_ignores_page_text_and_collects_address_and_private_marker() {
        let window = ScreenRect::new(0, 0, 1000, 800);
        let doc = ScreenRect::new(0, 120, 1000, 800);
        let mut address = el(
            CT_EDIT,
            "Address and search bar",
            ScreenRect::new(100, 20, 500, 50),
        );
        address.automation_id = "addressEditBox".into();
        address.value = Some("https://docs.example/page".into());
        let body = el(
            CT_TEXT,
            "Body secret text",
            ScreenRect::new(20, 160, 400, 190),
        );
        let raw = vec![
            address.clone(),
            el(CT_DOCUMENT, "Docs", doc),
            el(CT_BUTTON, "Profile", ScreenRect::new(900, 10, 960, 50)),
            body,
        ];
        let probe = build_browser_identity_probe(window, &raw);
        // Address and positive normal signal found; document text never enters
        // the identity result.
        assert_eq!(probe.address_values, vec!["https://docs.example/page"]);
        assert_eq!(probe.document_rect, Some(doc));
        assert!(probe.normal_marker);
        assert!(!probe.private_marker);
        assert!(!probe.address_editing);

        // A private marker is only inferred from trusted chrome outside the
        // document viewport, never from page-controlled tab titles.
        let raw2 = vec![
            el(CT_DOCUMENT, "Docs", doc),
            el(CT_TEXT, "InPrivate", ScreenRect::new(610, 20, 700, 50)),
            el(
                CT_TABITEM,
                "Incognito tab title",
                ScreenRect::new(20, 0, 200, 30),
            ),
        ];
        let probe2 = build_browser_identity_probe(window, &raw2);
        assert!(probe2.private_marker);
        assert!(!probe2.normal_marker);

        let tab_only = vec![
            el(CT_DOCUMENT, "Docs", doc),
            el(CT_TABITEM, "Incognito", ScreenRect::new(20, 0, 200, 30)),
        ];
        let probe3 = build_browser_identity_probe(window, &tab_only);
        assert!(!probe3.private_marker);

        let mut editing = address;
        editing.has_keyboard_focus = true;
        let probe4 = build_browser_identity_probe(
            window,
            &[
                editing,
                el(CT_DOCUMENT, "Docs", doc),
                el(CT_BUTTON, "Profile", ScreenRect::new(900, 10, 960, 50)),
            ],
        );
        assert!(probe4.address_editing);
    }

    #[test]
    fn synthetic_uia_normal_private_unknown_and_editing_identity_checks() {
        use crate::sources::browser::{verify_browser_identity, BrowserSkip};
        let window = ScreenRect::new(0, 0, 1000, 800);
        let doc = ScreenRect::new(0, 120, 1000, 800);
        let mut address = el(
            CT_EDIT,
            "Address and search bar",
            ScreenRect::new(100, 20, 500, 50),
        );
        address.automation_id = "addressEditBox".into();
        address.value = Some("https://docs.example/page".into());
        let profile = el(CT_BUTTON, "Profile", ScreenRect::new(900, 10, 960, 50));

        let normal = build_browser_identity_probe(
            window,
            &[
                address.clone(),
                el(CT_DOCUMENT, "Docs", doc),
                profile.clone(),
            ],
        );
        let page =
            verify_browser_identity("chrome.exe", 1, "Docs - Google Chrome", &normal, &[], false)
                .unwrap();
        assert_eq!(page.document_rect, doc);
        assert_eq!(page.canonical_url, "https://docs.example/page");

        let mut private_address = address.clone();
        private_address.value = Some("https://bank.test".into());
        let private = build_browser_identity_probe(
            window,
            &[
                private_address,
                el(CT_DOCUMENT, "Bank", doc),
                el(CT_TEXT, "Incognito", ScreenRect::new(610, 20, 700, 50)),
                profile.clone(),
            ],
        );
        assert_eq!(
            verify_browser_identity(
                "chrome.exe",
                1,
                "Bank - Google Chrome",
                &private,
                &[],
                false
            ),
            Err(BrowserSkip::Private)
        );

        // No private marker is not enough: missing positive normal signal is
        // skipped as unknown.
        let unknown =
            build_browser_identity_probe(window, &[address.clone(), el(CT_DOCUMENT, "Docs", doc)]);
        assert_eq!(
            verify_browser_identity(
                "chrome.exe",
                1,
                "Docs - Google Chrome",
                &unknown,
                &[],
                false
            ),
            Err(BrowserSkip::Unidentified)
        );

        let mut editing = address;
        editing.has_keyboard_focus = true;
        let editing_probe =
            build_browser_identity_probe(window, &[editing, el(CT_DOCUMENT, "Docs", doc), profile]);
        assert_eq!(
            verify_browser_identity(
                "chrome.exe",
                1,
                "Docs - Google Chrome",
                &editing_probe,
                &[],
                false
            ),
            Err(BrowserSkip::Unidentified)
        );
    }

    #[test]
    fn normal_signal_rejects_page_text_and_unsafe_viewports() {
        let window = ScreenRect::new(0, 0, 1000, 800);
        let doc = ScreenRect::new(0, 120, 1000, 800);
        let spoofed = vec![
            el(CT_DOCUMENT, "Docs", doc),
            el(CT_TEXT, "Profile", ScreenRect::new(900, 10, 960, 50)),
            el(
                CT_TITLEBAR,
                "Profile - Google Chrome",
                ScreenRect::new(0, 0, 1000, 30),
            ),
        ];
        let probe = build_browser_identity_probe(window, &spoofed);
        assert!(!probe.normal_marker);

        let profile = el(CT_BUTTON, "Profile", ScreenRect::new(900, 10, 960, 50));
        let mut unreadable = el(
            CT_EDIT,
            "Address and search bar",
            ScreenRect::new(100, 20, 500, 50),
        );
        unreadable.automation_id = "addressEditBox".into();
        let uncertain = build_browser_identity_probe(
            window,
            &[unreadable, el(CT_DOCUMENT, "Docs", doc), profile],
        );
        assert!(uncertain.normal_marker);
        assert!(uncertain.address_editing);
        assert!(uncertain.address_values.is_empty());

        // A document viewport extending outside the window is rejected rather
        // than used as an OCR bound.
        let outside = vec![el(
            CT_DOCUMENT,
            "Docs",
            ScreenRect::new(-10, 120, 1000, 800),
        )];
        assert_eq!(
            build_browser_identity_probe(window, &outside).document_rect,
            None
        );
        let content = build_browser_content_probe(window, &outside);
        assert!(content.ocr_region().is_none());
        assert!(content.lines.is_empty());
    }

    #[test]
    fn content_probe_without_document_viewport_fails_closed() {
        let window = ScreenRect::new(0, 0, 1000, 800);
        let raw = vec![
            el(
                CT_TEXT,
                "Visible toolbar text",
                ScreenRect::new(10, 20, 300, 50),
            ),
            el(
                CT_TEXT,
                "Page text without document",
                ScreenRect::new(20, 160, 300, 190),
            ),
        ];
        let content = build_browser_content_probe(window, &raw);
        assert_eq!(content.document_rect, None);
        assert!(content.lines.is_empty());
        assert!(content.ocr_region().is_none());
        let prepared = crate::sources::browser::prepare_browser_content(&content);
        assert!(prepared.text.is_empty());
    }

    #[test]
    fn browser_content_excludes_offscreen_messages_toolbars_and_password_fields() {
        let window = ScreenRect::new(0, 0, 1000, 800);
        let doc = ScreenRect::new(0, 120, 1000, 800);
        let raw = vec![
            el(
                CT_TEXT,
                "Chrome toolbar noise",
                ScreenRect::new(10, 20, 300, 50),
            ),
            el(CT_DOCUMENT, "Docs", doc),
            el(
                CT_TEXT,
                "Visible paragraph",
                ScreenRect::new(20, 160, 500, 190),
            ),
            // Toolbar edit field sits outside the document viewport, so it is
            // not added to OCR redaction rectangles.
            el(CT_EDIT, "Find", ScreenRect::new(10, 20, 300, 50)),
            // Offscreen messages scroll outside the document viewport.
            el(
                CT_TEXT,
                "Offscreen chat message",
                ScreenRect::new(20, 1200, 500, 1230),
            ),
            // Password field is excluded and its rectangle marked sensitive.
            {
                let mut p = el(CT_EDIT, "hunter2", ScreenRect::new(20, 220, 300, 250));
                p.is_password = true;
                p
            },
            el(CT_TEXT, "hunter2", ScreenRect::new(24, 224, 200, 246)),
            // Stale element marked offscreen even though rect overlaps viewport.
            {
                let mut hidden = el(
                    CT_TEXT,
                    "Hidden tab content",
                    ScreenRect::new(20, 300, 300, 330),
                );
                hidden.offscreen = true;
                hidden
            },
        ];
        let content = build_browser_content_probe(window, &raw);
        assert_eq!(content.document_rect, Some(doc));
        assert_eq!(content.ocr_region(), Some(doc));
        assert_eq!(
            content.sensitive_rects,
            vec![ScreenRect::new(20, 220, 300, 250)]
        );
        let prepared = crate::sources::browser::prepare_browser_content(&content);
        assert_eq!(prepared.text, "Visible paragraph");
        assert!(!prepared.text.contains("hunter2"));
        assert!(!prepared.text.contains("Offscreen"));
        assert!(!prepared.text.contains("toolbar"));
    }

    #[test]
    fn long_toolbar_does_not_suppress_native_ocr_check() {
        let window = ScreenRect::new(0, 0, 800, 600);
        let doc = ScreenRect::new(0, 100, 800, 600);
        let mut raw = vec![el(CT_DOCUMENT, "Image document", doc)];
        let toolbar = "File Edit View Insert Format Tools Table Window Help ".repeat(4);
        raw.push(el(CT_TEXT, &toolbar, ScreenRect::new(10, 20, 700, 50)));
        // Image-only document has no body text inside its document viewport.
        let probe = build_window_probe(window, &raw);
        let prepared = probe.prepare_text();
        assert!(prepared.text.is_empty());
        assert!(prepared.is_thin());
        // Adding meaningful body text clears the OCR need.
        raw.push(el(CT_TEXT, "A meaningful body paragraph that is long enough to count as readable content for capture.", ScreenRect::new(20, 140, 700, 180)));
        let probe = build_window_probe(window, &raw);
        let prepared = probe.prepare_text();
        assert!(!prepared.is_thin());
        assert!(prepared.text.contains("meaningful body paragraph"));
    }

    #[test]
    fn native_probe_filters_password_and_edit_values_but_keeps_labels() {
        let window = ScreenRect::new(0, 0, 800, 600);
        let raw = vec![
            el(CT_TEXT, "Sign in", ScreenRect::new(10, 10, 200, 40)),
            {
                let mut p = el(
                    CT_EDIT,
                    "secret typed value",
                    ScreenRect::new(10, 60, 300, 90),
                );
                p.is_password = true;
                p
            },
            el(CT_TEXT, "Welcome back", ScreenRect::new(10, 120, 300, 150)),
        ];
        let probe = build_window_probe(window, &raw);
        let prepared = probe.prepare_text();
        assert_eq!(prepared.text, "Sign in\nWelcome back");
        assert_eq!(probe.sensitive_rects.len(), 1);
    }
}
