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

fn hide(app: &AppHandle, label: &str) {
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.hide();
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

fn show_no_activate(window: &WebviewWindow) {
    // Keep the user's typing window focused; the builder sets focused(false).
    #[cfg(windows)]
    {
        use tauri::Manager as _;
        use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
        if let Ok(hwnd) = window.hwnd() {
            unsafe {
                let _ = ShowWindow(
                    windows::Win32::Foundation::HWND(hwnd.0),
                    SW_SHOWNOACTIVATE,
                );
            }
            return;
        }
    }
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
    let Some(win) = app.get_webview_window("popup") else {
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
}

fn place_panel(app: &AppHandle) {
    let Some(win) = app.get_webview_window("panel") else {
        return;
    };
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
}

fn place_menu(app: &AppHandle, cursor: PhysicalPosition<f64>) {
    let Some(win) = app.get_webview_window("menu") else {
        return;
    };
    let size = win.outer_size().unwrap_or(PhysicalSize::new(228, 260));
    let x = cursor.x as i32 - size.width as i32 + 12;
    let y = cursor.y as i32 - size.height as i32 - 8;
    let pos = clamp_to_monitor(app, &win, x, y);
    let _ = win.set_position(pos);
    let _ = win.show();
    let _ = win.set_focus();
}

fn show_welcome(app: &AppHandle) {
    hide(app, "panel");
    hide(app, "popup");
    hide(app, "menu");
    if let Some(win) = app.get_webview_window("welcome") {
        let _ = win.center();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn open_panel_inner(app: &AppHandle, ui: &Ui, state: &AppState, settings: bool) {
    hide(app, "popup");
    hide(app, "menu");
    *ui.ignored_id.lock().unwrap() = None;
    *ui.shown_at.lock().unwrap() = None;
    if !state.0.store.consented() {
        show_welcome(app);
        return;
    }
    place_panel(app);
    if let Some(win) = app.get_webview_window("panel") {
        let msg = if settings { "settings" } else { "panel" };
        let _ = win.emit("nimbus-open", msg);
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

    if let Some(at) = *ui.copied_at.lock().unwrap() {
        if at.elapsed() >= Duration::from_millis(COPIED_HIDE_MS) {
            *ui.copied_at.lock().unwrap() = None;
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

    if let Some(at) = *ui.shown_at.lock().unwrap() {
        if at.elapsed() >= Duration::from_millis(POPUP_IGNORE_MS) {
            *ui.ignored_id.lock().unwrap() = Some(id);
            *ui.shown_at.lock().unwrap() = None;
            hide(app, "popup");
            apply_tray(app, &ui, TrayKind::Waiting);
            return;
        }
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
    app: &mut tauri::App,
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
        .initialization_script(format!("window.__NIMBUS_VIEW = '{view}';"))
        .build()
}

pub fn setup(app: &mut tauri::App) -> tauri::Result<()> {
    build_window(app, "panel", "panel", 424.0, 820.0, true)?;
    build_window(app, "popup", "popup", 510.0, 180.0, false)?;
    build_window(app, "welcome", "welcome", 800.0, 540.0, true)?;
    build_window(app, "menu", "menu", 228.0, 248.0, true)?;

    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(700)).await;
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
pub fn ui_ignore_popup(app: AppHandle, ui: State<Ui>, state: State<AppState>) {
    if let Some(id) = current_id(&state) {
        *ui.ignored_id.lock().unwrap() = Some(id);
    }
    *ui.shown_at.lock().unwrap() = None;
    hide(&app, "popup");
    apply_tray(&app, &ui, TrayKind::Waiting);
}

#[tauri::command]
pub fn ui_popup_copied(ui: State<Ui>) {
    *ui.copied_at.lock().unwrap() = Some(Instant::now());
    *ui.ignored_id.lock().unwrap() = None;
}

#[tauri::command]
pub fn ui_open_panel(app: AppHandle, ui: State<Ui>, state: State<AppState>) {
    open_panel_inner(&app, &ui, &state, false);
}

#[tauri::command]
pub fn ui_close_panel(app: AppHandle) {
    hide(&app, "panel");
}

#[tauri::command]
pub fn ui_open_settings(app: AppHandle, ui: State<Ui>, state: State<AppState>) {
    open_panel_inner(&app, &ui, &state, true);
}

#[tauri::command]
pub fn ui_close_welcome(app: AppHandle) {
    hide(&app, "welcome");
}

#[tauri::command]
pub fn ui_after_consent(app: AppHandle) {
    hide(&app, "welcome");
}

#[tauri::command]
pub fn ui_hide_menu(app: AppHandle) {
    hide(&app, "menu");
}

#[tauri::command]
pub fn ui_quit(app: AppHandle) {
    QUIT.store(true, Ordering::SeqCst);
    app.exit(0);
}
