//! Tray, popup and panel windows for the Nimbus shell.
use crate::AppState;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::image::Image;
use tauri::{
    tray::{MouseButton, MouseButtonState, TrayIconEvent},
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

pub static QUIT: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrayKind {
    Idle,
    Waiting,
    Paused,
}

/// Screen a newly built panel should open on ("settings"). Cleared by `place_panel`
/// only once the panel window exists, and read by `on_destroyed` for a deferred reopen.
static PANEL_OPEN_AS: Mutex<Option<&'static str>> = Mutex::new(None);

pub struct Ui {
    ignored_id: Mutex<Option<String>>,
    shown_id: Mutex<Option<String>>,
    shown_at: Mutex<Option<Instant>>,
    copied_at: Mutex<Option<Instant>>,
    tray: Mutex<TrayKind>,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            ignored_id: Mutex::new(None),
            shown_id: Mutex::new(None),
            shown_at: Mutex::new(None),
            copied_at: Mutex::new(None),
            tray: Mutex::new(TrayKind::Idle),
        }
    }
}

const POPUP_IGNORE_MS: u64 = 12_000;
const COPIED_HIDE_MS: u64 = 1_800;

/// Read the deadline in a separate statement so its guard is dropped before
/// the expired value is cleared by locking the same mutex again.
fn clear_expired(deadline: &Mutex<Option<Instant>>, timeout: Duration) -> bool {
    let at = *deadline.lock().unwrap();
    if at.is_some_and(|at| at.elapsed() >= timeout) {
        *deadline.lock().unwrap() = None;
        true
    } else {
        false
    }
}

fn current_id(state: &AppState) -> Option<String> {
    let w = state.0.widget.lock().unwrap();
    if let Some(r) = &w.recall {
        return Some(format!("local:{}", r.memory.id));
    }
    if let Some(s) = &w.suggestion {
        return Some(format!("cloud:{}", s.memory_id));
    }
    None
}

fn visible(app: &AppHandle, label: &str) -> bool {
    app.get_webview_window(label)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

/// A window is only "hidden" while it exists. Destroyed windows read as not visible.
fn hide(app: &AppHandle, label: &str) {
    if let Some(w) = app.get_webview_window(label) {
        #[cfg(windows)]
        {
            use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
            if let Ok(hwnd) = w.hwnd() {
                // Match show_no_activate: apply visibility immediately instead of
                // relying on a queued webview command while dismissal is returning.
                unsafe {
                    let _ = ShowWindow(windows::Win32::Foundation::HWND(hwnd.0), SW_HIDE);
                }
                return;
            }
        }
        let _ = w.hide();
    }
}

/// Hide, then hand the webview back to the OS. Each Tauri window is its own WebView
/// renderer process (about 60 MB PSS on Linux WebKitGTK, measured), so a window the
/// user is not looking at should not keep one alive. The popup is the exception: it
/// must appear without delay and never take focus, so it stays warm once created.
fn release(app: &AppHandle, label: &str) {
    if label == "popup" {
        hide(app, label);
        return;
    }
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.hide();
        // destroy() is queued. Remember the label until the Destroyed event, so a
        // reopen in between does not reuse the dying window.
        CLOSING.lock().unwrap().insert(label.to_owned());
        PENDING.lock().unwrap().remove(label);
        if w.destroy().is_err() {
            CLOSING.lock().unwrap().remove(label);
        }
    }
}

/// Labels whose destroy() was requested but whose Destroyed event has not arrived.
static CLOSING: std::sync::LazyLock<Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(|| Mutex::new(Default::default()));
/// Reopen requests that arrived while the old window was still closing.
static PENDING: std::sync::LazyLock<Mutex<std::collections::HashMap<String, Option<PhysicalPosition<f64>>>>> =
    std::sync::LazyLock::new(|| Mutex::new(Default::default()));

/// Release by label, for window events in lib.rs.
pub fn release_label(app: &AppHandle, label: &str) {
    release(app, label);
}

/// The old window is gone. If it was asked to reopen meanwhile, open it now.
pub fn on_destroyed(app: &AppHandle, label: &str) {
    CLOSING.lock().unwrap().remove(label);
    let pending = PENDING.lock().unwrap().remove(label);
    let Some(cursor) = pending else { return };
    match label {
        "menu" => place_menu(app, cursor.unwrap_or(PhysicalPosition::new(80.0, 80.0))),
        "welcome" => show_welcome(app),
        "panel" => {
            let ui = app.state::<Ui>();
            let state = app.state::<AppState>();
            let settings = PANEL_OPEN_AS.lock().unwrap().is_some();
            open_panel_inner(app, &ui, &state, settings);
        }
        _ => {}
    }
}

/// True when the label is closing; records the reopen so it happens after Destroyed.
fn defer_if_closing(label: &str, cursor: Option<PhysicalPosition<f64>>) -> bool {
    if CLOSING.lock().unwrap().contains(label) {
        PENDING.lock().unwrap().insert(label.to_owned(), cursor);
        return true;
    }
    false
}

struct WindowSpec {
    view: &'static str,
    width: f64,
    height: f64,
    focus: bool,
}

fn spec(label: &str) -> WindowSpec {
    match label {
        "panel" => WindowSpec { view: "panel", width: 424.0, height: 820.0, focus: true },
        "popup" => WindowSpec { view: "popup", width: 510.0, height: 280.0, focus: false },
        "welcome" => WindowSpec { view: "welcome", width: 800.0, height: 540.0, focus: true },
        _ => WindowSpec { view: "menu", width: 228.0, height: 248.0, focus: true },
    }
}

/// Returns the window, creating it on first use. `fresh` is true when it was just built.
fn ensure_window(app: &AppHandle, label: &str) -> Option<(WebviewWindow, bool)> {
    ensure_window_as(app, label, None)
}

fn ensure_window_as(
    app: &AppHandle,
    label: &str,
    open_as: Option<&str>,
) -> Option<(WebviewWindow, bool)> {
    if defer_if_closing(label, None) {
        return None;
    }
    if let Some(w) = app.get_webview_window(label) {
        return Some((w, false));
    }
    let s = spec(label);
    let view = open_as.unwrap_or(s.view);
    match build_window(app, label, view, s.width, s.height, s.focus) {
        Ok(w) => Some((w, true)),
        Err(e) => {
            eprintln!("Could not open the {label} window: {e}");
            None
        }
    }
}

fn tray_bytes(kind: TrayKind) -> &'static [u8] {
    match kind {
        TrayKind::Idle => include_bytes!("../icons/tray-idle.png"),
        TrayKind::Waiting => include_bytes!("../icons/tray-waiting.png"),
        TrayKind::Paused => include_bytes!("../icons/tray-paused.png"),
    }
}

fn apply_tray(app: &AppHandle, ui: &Ui, kind: TrayKind) {
    let mut cur = ui.tray.lock().unwrap();
    if *cur == kind {
        return;
    }
    *cur = kind;
    drop(cur);
    if let Some(tray) = app.tray_by_id("main") {
        if let Ok(icon) = Image::from_bytes(tray_bytes(kind)) {
            let _ = tray.set_icon(Some(icon));
        }
        let tip = match kind {
            TrayKind::Idle => "Second Memory",
            TrayKind::Waiting => "Second Memory — a suggestion is waiting",
            TrayKind::Paused => "Second Memory — paused",
        };
        let _ = tray.set_tooltip(Some(tip));
    }
}

fn monitor_of(app: &AppHandle, win: &WebviewWindow) -> Option<tauri::Monitor> {
    match win.current_monitor() {
        Ok(Some(m)) => Some(m),
        _ => app.primary_monitor().ok().flatten(),
    }
}

fn clamp_to_monitor(app: &AppHandle, win: &WebviewWindow, mut x: i32, mut y: i32) -> PhysicalPosition<i32> {
    let size = win.outer_size().unwrap_or(PhysicalSize::new(420, 200));
    if let Some(monitor) = monitor_of(app, win) {
        let pos = monitor.position();
        let area = monitor.size();
        let max_x = pos.x + area.width as i32 - size.width as i32 - 8;
        let max_y = pos.y + area.height as i32 - size.height as i32 - 8;
        x = x.clamp(pos.x + 8, max_x.max(pos.x + 8));
        y = y.clamp(pos.y + 8, max_y.max(pos.y + 8));
    }
    PhysicalPosition::new(x, y)
}

#[cfg(windows)]
pub(crate) fn show_popup_hwnd(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

fn show_no_activate(window: &WebviewWindow) {
    // Keep the user's typing window focused; the builder sets focused(false).
    #[cfg(windows)]
    {
        if let Ok(hwnd) = window.hwnd() {
            show_popup_hwnd(windows::Win32::Foundation::HWND(hwnd.0));
        }
    }
    #[cfg(not(windows))]
    let _ = window.show();
}

#[cfg(windows)]
fn suggestion_anchor() -> Option<(i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetGUIThreadInfo, GUITHREADINFO};
    unsafe {
        let mut info: GUITHREADINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(0, &mut info).is_ok() && !info.hwndCaret.is_invalid() {
            let mut pt = POINT {
                x: info.rcCaret.left,
                y: info.rcCaret.bottom,
            };
            let _ = ClientToScreen(info.hwndCaret, &mut pt);
            return Some((pt.x, pt.y));
        }
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).ok()?;
        Some((pt.x, pt.y))
    }
}

#[cfg(not(windows))]
fn suggestion_anchor() -> Option<(i32, i32)> {
    None
}

fn place_popup(app: &AppHandle) {
    let Some((win, _)) = ensure_window(app, "popup") else {
        return;
    };
    let scale = win
        .current_monitor()
        .ok()
        .flatten()
        .map(|m| m.scale_factor())
        .unwrap_or(1.0);
    let (ax, ay) = suggestion_anchor().unwrap_or_else(|| {
        if let Ok(Some(m)) = app.primary_monitor() {
            let p = m.position();
            let s = m.size();
            (
                p.x + s.width as i32 / 2,
                p.y + s.height as i32 - (120.0 * scale) as i32,
            )
        } else {
            (80, 80)
        }
    });
    let x = ax - (70.0 * scale) as i32;
    let y = ay + (13.0 * scale) as i32;
    let pos = clamp_to_monitor(app, &win, x, y);
    let _ = win.set_position(pos);
    show_no_activate(&win);
    let _ = win.emit("shown", ());
}

/// Returns true when the panel was just created (its page reads the requested screen itself).
fn place_panel(app: &AppHandle) -> bool {
    // Read the requested screen without clearing it: if the old panel is still
    // closing, the reopen is deferred and `on_destroyed` must still see the request.
    let Some((win, fresh)) = ensure_window_as(app, "panel", *PANEL_OPEN_AS.lock().unwrap()) else {
        return false;
    };
    // The window exists now, so the request has been delivered.
    *PANEL_OPEN_AS.lock().unwrap() = None;
    let scale = win
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten())
        .map(|m| m.scale_factor())
        .unwrap_or(1.0);
    let size = win.outer_size().unwrap_or(PhysicalSize::new(
        (424.0 * scale) as u32,
        (820.0 * scale) as u32,
    ));
    if let Ok(Some(monitor)) = app.primary_monitor() {
        let pos = monitor.position();
        let area = monitor.size();
        let x = pos.x + area.width as i32 - size.width as i32 - (12.0 * scale) as i32;
        let y = pos.y + area.height as i32 - size.height as i32 - (58.0 * scale) as i32;
        let _ = win.set_position(PhysicalPosition::new(x.max(pos.x), y.max(pos.y)));
    }
    let _ = win.show();
    let _ = win.set_focus();
    let _ = win.emit("shown", ());
    fresh
}

fn place_menu(app: &AppHandle, cursor: PhysicalPosition<f64>) {
    if defer_if_closing("menu", Some(cursor)) {
        return;
    }
    let Some((win, _)) = ensure_window(app, "menu") else {
        return;
    };
    let size = win.outer_size().unwrap_or(PhysicalSize::new(228, 260));
    let x = cursor.x as i32 - size.width as i32 + 12;
    let y = cursor.y as i32 - size.height as i32 - 8;
    let pos = clamp_to_monitor(app, &win, x, y);
    let _ = win.set_position(pos);
    let _ = win.show();
    let _ = win.set_focus();
    let _ = win.emit("shown", ());
}

fn show_welcome(app: &AppHandle) {
    release(app, "panel");
    hide(app, "popup");
    release(app, "menu");
    let _ = ensure_window(app, "welcome");
    if let Some(win) = app.get_webview_window("welcome") {
        let _ = win.center();
        let _ = win.show();
        let _ = win.set_focus();
        let _ = win.emit("shown", ());
    }
}

fn open_panel_inner(app: &AppHandle, ui: &Ui, state: &AppState, settings: bool) {
    hide(app, "popup");
    release(app, "menu");
    *ui.ignored_id.lock().unwrap() = None;
    *ui.shown_at.lock().unwrap() = None;
    if !state.0.store.consented() {
        show_welcome(app);
        return;
    }
    *PANEL_OPEN_AS.lock().unwrap() = settings.then_some("settings");
    let fresh = place_panel(app);
    if let Some(win) = app.get_webview_window("panel") {
        let msg = if settings { "settings" } else { "panel" };
        // A freshly built panel loads the page after this call returns, so an event
        // sent now would be lost. It reads the request from __NIMBUS_OPEN instead.
        if !fresh {
            let _ = win.emit("nimbus-open", msg);
        }
    }
    apply_tray(
        app,
        ui,
        if state.0.store.capturing() {
            TrayKind::Idle
        } else {
            TrayKind::Paused
        },
    );
}

pub fn sync(app: &AppHandle) {
    let state = app.state::<AppState>();
    let ui = app.state::<Ui>();
    state.0.refresh_widget();
    let consented = state.0.store.consented();
    let capturing = state.0.store.capturing();
    let id = current_id(&state);

    if !consented {
        apply_tray(app, &ui, TrayKind::Idle);
        hide(app, "popup");
        return;
    }

    if !capturing {
        apply_tray(app, &ui, TrayKind::Paused);
        hide(app, "popup");
        *ui.shown_at.lock().unwrap() = None;
        return;
    }

    if state.0.widget.lock().unwrap().offline {
        hide(app, "popup");
        apply_tray(app, &ui, TrayKind::Idle);
        return;
    }

    let copied = ui.copied_at.lock().unwrap().is_some();
    if copied {
        if clear_expired(&ui.copied_at, Duration::from_millis(COPIED_HIDE_MS)) {
            hide(app, "popup");
            *ui.shown_at.lock().unwrap() = None;
        }
        apply_tray(app, &ui, TrayKind::Idle);
        return;
    }

    let ignored = ui.ignored_id.lock().unwrap().clone();
    if id.is_none() {
        *ui.ignored_id.lock().unwrap() = None;
        *ui.shown_id.lock().unwrap() = None;
        *ui.shown_at.lock().unwrap() = None;
        hide(app, "popup");
        apply_tray(app, &ui, TrayKind::Idle);
        return;
    }

    let id = id.unwrap();
    if ignored.as_deref() == Some(id.as_str()) {
        hide(app, "popup");
        apply_tray(app, &ui, TrayKind::Waiting);
        return;
    }

    if visible(app, "panel") {
        hide(app, "popup");
        apply_tray(app, &ui, TrayKind::Idle);
        return;
    }

    if clear_expired(&ui.shown_at, Duration::from_millis(POPUP_IGNORE_MS)) {
        if let Some(topic) = id.strip_prefix("local:") {
            let _ = state.0.store.note_local_feedback(topic, "ignored");
        }
        *ui.ignored_id.lock().unwrap() = Some(id);
        hide(app, "popup");
        apply_tray(app, &ui, TrayKind::Waiting);
        return;
    }

    let last = ui.shown_id.lock().unwrap().clone();
    if last.as_deref() != Some(id.as_str()) || !visible(app, "popup") {
        *ui.shown_id.lock().unwrap() = Some(id);
        *ui.shown_at.lock().unwrap() = Some(Instant::now());
        place_popup(app);
    }
    apply_tray(app, &ui, TrayKind::Idle);
}

fn build_window(
    app: &AppHandle,
    label: &str,
    view: &str,
    width: f64,
    height: f64,
    focus: bool,
) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .title("Second Memory")
        .inner_size(width, height)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .focused(focus)
        .resizable(false)
        .shadow(false)
        .initialization_script(format!(
            "window.__NIMBUS_VIEW = '{}';",
            if view == "settings" { "panel" } else { view }
        ))
        .initialization_script(if view == "settings" {
            "window.__NIMBUS_OPEN = 'settings';"
        } else {
            ""
        })
        .build()
}


pub fn setup(app: &mut tauri::App) -> tauri::Result<()> {
    // Windows are built on first use and released when hidden (see `release`).
    // At idle only the tray icon stays; the popup is kept warm after its first card.

    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        // Previously this ran every 700 ms forever. Now it sleeps until a card is
        // shown or cleared, and while a popup is on screen it checks every 700 ms
        // so the 12 s auto-hide and the copied state stay on time.
        loop {
            let state = handle.state::<AppState>();
            let popup_up = visible(&handle, "popup");
            let wait = if popup_up { 700 } else { 5000 };
            tokio::select! {
                _ = state.0.ui_wake.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(wait)) => {}
            }
            // A short settle lets the popup webview finish loading a new card.
            if !popup_up {
                tokio::time::sleep(Duration::from_millis(120)).await;
            }
            sync(&handle);
        }
    });

    let state = app.state::<AppState>();
    if !state.0.store.consented() {
        show_welcome(app.handle());
    }
    Ok(())
}

pub fn on_tray(app: &AppHandle, event: TrayIconEvent) {
    let TrayIconEvent::Click {
        button,
        button_state,
        position,
        ..
    } = event
    else {
        return;
    };
    if button_state != MouseButtonState::Up {
        return;
    }
    let ui = app.state::<Ui>();
    let state = app.state::<AppState>();
    match button {
        MouseButton::Left => open_panel_inner(app, &ui, &state, false),
        MouseButton::Right => place_menu(app, position),
        _ => {}
    }
}

#[tauri::command]
pub fn ui_connectivity_lost(app: AppHandle, state: State<AppState>) {
    let _capture = state.0.builder.lock().unwrap();
    state.0.recall_unavailable(chrono::Utc::now());
    hide(&app, "popup");
}

#[tauri::command]
pub fn ui_ignore_popup(app: AppHandle, ui: State<Ui>, state: State<AppState>) {
    let id = current_id(&state);
    if let Some(id) = id.as_ref() {
        *ui.ignored_id.lock().unwrap() = Some(id.clone());
    }
    *ui.shown_at.lock().unwrap() = None;
    // Dismissal must not wait on SQLite: hide first, then record feedback.
    hide(&app, "popup");
    apply_tray(&app, &ui, TrayKind::Waiting);
    if let Some(topic) = id.as_deref().and_then(|id| id.strip_prefix("local:")) {
        let _ = state.0.store.note_local_feedback(topic, "dismissed");
    }
}

#[tauri::command]
pub fn ui_popup_copied(ui: State<Ui>, state: State<AppState>) {
    if let Some(topic) = current_id(&state).as_deref().and_then(|id| id.strip_prefix("local:")) {
        let _ = state.0.store.note_local_feedback(topic, "copied");
    }
    *ui.copied_at.lock().unwrap() = Some(Instant::now());
    *ui.ignored_id.lock().unwrap() = None;
}

#[tauri::command]
pub fn ui_open_panel(app: AppHandle, ui: State<Ui>, state: State<AppState>) {
    open_panel_inner(&app, &ui, &state, false);
}

#[tauri::command]
pub fn ui_close_panel(app: AppHandle) {
    release(&app, "panel");
}

#[tauri::command]
pub fn ui_open_settings(app: AppHandle, ui: State<Ui>, state: State<AppState>) {
    open_panel_inner(&app, &ui, &state, true);
}

#[tauri::command]
pub fn ui_close_welcome(app: AppHandle) {
    release(&app, "welcome");
}

#[tauri::command]
pub fn ui_after_consent(app: AppHandle) {
    release(&app, "welcome");
}

#[tauri::command]
pub fn ui_hide_menu(app: AppHandle) {
    release(&app, "menu");
}

#[tauri::command]
pub fn ui_quit(app: AppHandle) {
    QUIT.store(true, Ordering::SeqCst);
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_deadline_is_cleared_and_can_be_locked_again() {
        let deadline = Mutex::new(Some(
            Instant::now() - Duration::from_millis(POPUP_IGNORE_MS),
        ));
        assert!(clear_expired(
            &deadline,
            Duration::from_millis(POPUP_IGNORE_MS)
        ));
        assert!(deadline.lock().unwrap().is_none());
    }

    #[test]
    fn active_deadline_is_preserved() {
        let deadline = Mutex::new(Some(Instant::now()));
        assert!(!clear_expired(
            &deadline,
            Duration::from_millis(POPUP_IGNORE_MS)
        ));
        assert!(deadline.lock().unwrap().is_some());
    }
}

/// Opt-in Win32 smoke test for the production native popup-show helper.
///
/// Run explicitly with:
/// `$env:SECOND_MEMORY_POPUP_FOCUS_SMOKE=1; cargo test native_popup_show_preserves_edit_focus --lib -- --ignored --exact --nocapture --test-threads=1`
///
/// All windows belong to this test on a newly-created desktop. The user's input
/// desktop is never switched, enumerated, or inspected, and no Tauri app or
/// application history is started.
#[cfg(all(test, windows))]
mod native_popup_focus_smoke {
    use super::show_popup_hwnd;
    use std::ffi::c_void;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{GetLastError, HINSTANCE, HWND};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetActiveWindow, SetFocus};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, ShowWindow, HMENU, SW_SHOW, WINDOW_EX_STYLE,
        WS_OVERLAPPEDWINDOW, WS_POPUP, WS_TABSTOP, WS_VISIBLE,
    };

    const OPT_IN: &str = "SECOND_MEMORY_POPUP_FOCUS_SMOKE";
    const DESKTOP_ALL_ACCESS: u32 = 0x000F_01FF;

    #[test]
    #[ignore = "opt-in native Windows integration; creates isolated test windows"]
    fn native_popup_show_preserves_edit_focus() {
        if std::env::var(OPT_IN).as_deref() != Ok("1") {
            eprintln!("native popup focus smoke skipped: set {OPT_IN}=1 to opt in");
            return;
        }

        let desktop = TestDesktop::create().expect("create isolated test desktop");
        let edit = TestWindow::create("EDIT", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_TABSTOP)
            .expect("create test-owned edit window");
        let popup = TestWindow::create("STATIC", WS_OVERLAPPEDWINDOW | WS_POPUP)
            .expect("create test-owned popup window");

        unsafe {
            // Activate and focus only windows created above. GetFocus is local to
            // this test thread, so this never queries a real user's window.
            let _ = ShowWindow(edit.0, SW_SHOW);
            let _ = SetActiveWindow(edit.0);
            let _ = SetFocus(edit.0);
            assert_eq!(GetFocus(), edit.0, "test edit did not acquire focus");

            for show in 1..=2 {
                show_popup_hwnd(popup.0);
                assert_eq!(
                    GetFocus(),
                    edit.0,
                    "production popup show {show} moved keyboard focus"
                );
            }
        }

        drop(popup);
        drop(edit);
        drop(desktop);
    }

    struct TestWindow(HWND);

    impl TestWindow {
        fn create(
            class: &str,
            style: windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE,
        ) -> Result<Self, String> {
            let class = wide(class);
            let title = wide("Second Memory synthetic focus test");
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    PCWSTR(class.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    style,
                    0,
                    0,
                    320,
                    120,
                    HWND::default(),
                    HMENU::default(),
                    HINSTANCE::default(),
                    None,
                )
            }
            .map_err(|error| format!("CreateWindowExW: {error}"))?;
            Ok(Self(hwnd))
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    struct TestDesktop {
        handle: *mut c_void,
        previous_thread_desktop: *mut c_void,
    }

    impl TestDesktop {
        fn create() -> Result<Self, String> {
            let name = wide(&format!(
                "second-memory-popup-focus-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4().simple()
            ));
            let handle = unsafe {
                CreateDesktopW(
                    name.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                    DESKTOP_ALL_ACCESS,
                    std::ptr::null(),
                )
            };
            if handle.is_null() {
                return Err(last_error("CreateDesktopW"));
            }
            unsafe {
                let previous = GetThreadDesktop(GetCurrentThreadId());
                if previous.is_null() || !SetThreadDesktop(handle).as_bool() {
                    let error = last_error("SetThreadDesktop");
                    let _ = CloseDesktop(handle);
                    return Err(error);
                }
                Ok(Self {
                    handle,
                    previous_thread_desktop: previous,
                })
            }
        }
    }

    impl Drop for TestDesktop {
        fn drop(&mut self) {
            unsafe {
                let _ = SetThreadDesktop(self.previous_thread_desktop);
                let _ = CloseDesktop(self.handle);
            }
        }
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn last_error(operation: &str) -> String {
        format!(
            "{operation} failed with Win32 error {}",
            unsafe { GetLastError() }.0
        )
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateDesktopW(
            desktop: *const u16,
            device: *const u16,
            devmode: *const c_void,
            flags: u32,
            desired_access: u32,
            security_attributes: *const c_void,
        ) -> *mut c_void;
        fn CloseDesktop(desktop: *mut c_void) -> windows::Win32::Foundation::BOOL;
        fn GetThreadDesktop(thread_id: u32) -> *mut c_void;
        fn SetThreadDesktop(desktop: *mut c_void) -> windows::Win32::Foundation::BOOL;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
}
