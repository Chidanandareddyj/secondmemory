#[cfg(windows)]
use crate::filter::should_skip_uia;

#[cfg(windows)]
pub fn uia_visible_text(hwnd: isize) -> String {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let auto: IUIAutomation = match CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
            Ok(a) => a,
            Err(_) => return String::new(),
        };
        let hwnd = windows::Win32::Foundation::HWND(hwnd as *mut _);
        let root = match auto.ElementFromHandle(hwnd) {
            Ok(e) => e,
            Err(_) => return String::new(),
        };
        walk(&auto, &root, 0)
    }
}

#[cfg(windows)]
fn walk(
    auto: &windows::Win32::UI::Accessibility::IUIAutomation,
    el: &windows::Win32::UI::Accessibility::IUIAutomationElement,
    depth: usize,
) -> String {
    if depth > 12 {
        return String::new();
    }
    unsafe {
        let mut out = String::new();
        let ctype = el.CurrentControlType().map(|id| id.0).unwrap_or(0);
        let is_password = el.CurrentIsPassword().ok().map(|b| b.as_bool()).unwrap_or(false);
        let name = el.CurrentName().map(|s| s.to_string()).unwrap_or_default();
        let type_name = control_name(ctype);
        if !should_skip_uia(&type_name, is_password) && !name.trim().is_empty() {
            out.push_str(name.trim());
            out.push('\n');
        }
        if let Ok(cond) = auto.CreateTrueCondition() {
            if let Ok(children) = el.FindAll(
                windows::Win32::UI::Accessibility::TreeScope_Subtree,
                &cond,
            ) {
                let n = children.Length().unwrap_or(0);
                for i in 0..n.min(200) {
                    if let Ok(child) = children.GetElement(i) {
                        let ctype = child.CurrentControlType().map(|id| id.0).unwrap_or(0);
                        let is_password = child
                            .CurrentIsPassword()
                            .ok()
                            .map(|b| b.as_bool())
                            .unwrap_or(false);
                        let name = child.CurrentName().map(|s| s.to_string()).unwrap_or_default();
                        let type_name = control_name(ctype);
                        if !should_skip_uia(&type_name, is_password) && !name.trim().is_empty() {
                            out.push_str(name.trim());
                            out.push('\n');
                        }
                    }
                }
            }
        }
        out
    }
}

#[cfg(windows)]
fn control_name(id: i32) -> String {
    match id {
        50004 => "Edit".into(),
        50030 => "Document".into(),
        50003 => "ComboBox".into(),
        50020 => "Text".into(),
        50000 => "Button".into(),
        50032 => "Hyperlink".into(),
        _ => format!("ctrl-{id}"),
    }
}

#[cfg(not(windows))]
pub fn uia_visible_text(_hwnd: isize) -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use crate::filter::should_skip_uia;

    #[test]
    fn uia_edit_is_skipped_at_filter() {
        assert!(should_skip_uia("Edit", false));
        assert!(!should_skip_uia("Text", false));
    }
}
