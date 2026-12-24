mod actions;
mod contracts;
mod corpus;
mod crypto;
mod domain;
mod memory;
mod memory_graph;
mod local_rank;
mod learning;
mod intelligence;
mod graph;
mod episodes;
mod filter;
mod models;
mod pipeline;
mod recommend;
mod reminders;
mod sources;
mod storage;
mod supermemory;
mod ui;

use pipeline::App;
use std::sync::Arc;
use tauri::{Manager, State};

pub struct AppState(pub Arc<App>);

#[tauri::command]
fn widget_state(state: State<AppState>) -> domain::WidgetState {
    state.0.refresh_widget();
    state.0.widget.lock().unwrap().clone()
}

#[tauri::command]
fn consent(state: State<AppState>) -> Result<(), String> {
    state.0.store.set_kv("consented", "1").map_err(|e| e.to_string())?;
    state.0.store.set_kv("paused", "0").map_err(|e| e.to_string())?;
    state.0.reset_capture();
    Ok(())
}

#[tauri::command]
fn set_paused(state: State<AppState>, paused: bool) -> Result<(), String> {
    state
        .0
        .store
        .set_kv("paused", if paused { "1" } else { "0" })
        .map_err(|e| e.to_string())?;
    state.0.reset_capture();
    Ok(())
}

#[tauri::command]
fn save_keys(
    state: State<AppState>,
    zen: Option<String>,
    gemini: Option<String>,
    openrouter: Option<String>,
    supermemory: Option<String>,
) -> Result<(), String> {
    if let Some(z) = zen.filter(|s| !s.is_empty()) {
        state.0.save_key("zen", &z)?;
    }
    if let Some(g) = gemini.filter(|s| !s.is_empty()) {
        state.0.save_key("gemini", &g)?;
    }
    if let Some(o) = openrouter.filter(|s| !s.is_empty()) {
        state.0.save_key("openrouter", &o)?;
    }
    if let Some(s) = supermemory.filter(|s| !s.is_empty()) {
        state.0.save_key("sm", &s)?;
    }
    *state.0.profile.lock().unwrap() = None;
    state.0.reset_capture();
    Ok(())
}

#[tauri::command]
fn add_denylist(state: State<AppState>, entry: String) -> Result<(), String> {
    if entry.trim().is_empty() { return Err("Enter a site or application name.".into()); }
    state.0.store.add_denylist(entry.trim()).map_err(|e| e.to_string())?;
    state.0.reset_capture();
    Ok(())
}

#[tauri::command]
fn remove_denylist(state: State<AppState>, entry: String) -> Result<(), String> {
    state.0.store.remove_denylist(&entry).map_err(|e| e.to_string())?;
    state.0.reset_capture();
    Ok(())
}

#[tauri::command]
fn feedback(state: State<AppState>, kind: String, memory_id: String) {
    state.0.feedback(&kind, &memory_id);
}

#[tauri::command]
fn undo_reminder(state: State<AppState>, id: String) -> Result<(), String> {
    state.0.store.undo_reminder(&id).map_err(|e| e.to_string())?;
    state.0.refresh_widget();
    Ok(())
}

#[tauri::command]
fn open_source(state: State<AppState>, url: String) -> Result<(), String> {
    let action = domain::SafeAction::OpenSource { url: url.clone() };
    state.0.validate_and_copy_ok(action)?;
    open::that(&url).map_err(|e| e.to_string())
}

#[tauri::command]
fn copy_value(state: State<AppState>, value: String) -> Result<String, String> {
    let action = domain::SafeAction::CopyValue { value: value.clone() };
    state.0.validate_and_copy_ok(action)?;
    Ok(value)
}

#[tauri::command]
async fn approve_memory(state: State<'_, AppState>, content: String, kind: String, confidence: f64, triggers: Vec<String>) -> Result<(), String> {
    state
        .0
        .approve_contract(domain::DurableCandidate {
            content,
            kind,
            confidence,
            triggers,
        })
        .await
}

#[tauri::command]
fn local_memories(state: State<AppState>) -> Result<Vec<memory::Memory>, String> {
    if !state.0.store.consented() {return Ok(vec![]);}
    state.0.store.local_library().map_err(|e| e.to_string())
}

#[tauri::command]
fn recall_feedback(state: State<AppState>, id: String, forget: bool) -> Result<(), String> {
    state.0.handle_recall(&id, forget)
}

#[tauri::command]
fn list_snapshots(state: State<AppState>, limit: Option<u32>) -> Result<Vec<domain::StoredSnapshot>, String> {
    state
        .0
        .store
        .recent_snapshots(limit.unwrap_or(25) as usize)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn clear_error(state: State<AppState>) {
    state.0.widget.lock().unwrap().last_error.clear();
}

#[tauri::command]
fn config(state: State<AppState>) -> domain::AppConfig {
    state.0.store.load_config()
}

#[tauri::command]
async fn fetch_openrouter_models(
    state: State<'_, AppState>,
) -> Result<Vec<domain::OpenRouterModel>, String> {
    App::fetch_openrouter_models(&state.0).await
}

#[tauri::command]
fn set_openrouter_model(
    state: State<AppState>,
    model_id: String,
    supports_images: Option<bool>,
) -> Result<(), String> {
    App::set_openrouter_model(&state.0, &model_id, supports_images)?;
    state.0.changes.send_replace(());
    state.0.refresh_widget();
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let data = dirs_data();
    let app = Arc::new(App::open(data));
    let bg = app.clone();
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .manage(AppState(app))
        .manage(ui::Ui::default())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                // Alt+F4 or the system close button releases the webview like the
                // in-app close buttons, instead of leaving a hidden webview alive.
                ui::release_label(window.app_handle(), window.label());
            }
            if let tauri::WindowEvent::Focused(false) = event {
                if window.label() == "menu" {
                    // The tray menu is only useful while focused; release its webview.
                    ui::release_label(window.app_handle(), "menu");
                }
            }
            if let tauri::WindowEvent::Destroyed = event {
                ui::on_destroyed(window.app_handle(), window.label());
            }
        })
        .on_tray_icon_event(ui::on_tray)
        .setup(move |app| {
            ui::setup(app)?;
            tauri::async_runtime::spawn(pipeline::background_loop(bg));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            widget_state,
            consent,
            set_paused,
            save_keys,
            add_denylist,
            remove_denylist,
            feedback,
            undo_reminder,
            open_source,
            copy_value,
            approve_memory,
            list_snapshots,
            local_memories,
            recall_feedback,
            clear_error,
            config,
            fetch_openrouter_models,
            intelligence::preview_recall,
            graph::set_graph_enabled,
            graph::remove_graph_source,
            intelligence::intelligence_status,
            intelligence::set_intelligence,
            intelligence::test_intelligence,
            intelligence::rate_recall,
            intelligence::reset_learning,
            set_openrouter_model,
            ui::ui_ignore_popup,
            ui::ui_popup_copied,
            ui::ui_open_panel,
            ui::ui_close_panel,
            ui::ui_open_settings,
            ui::ui_close_welcome,
            ui::ui_after_consent,
            ui::ui_hide_menu,
            ui::ui_quit
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, event| {
            // Windows are destroyed when hidden, so closing the last one makes
            // Tauri ask to exit with no code. That is not a quit: the tray app
            // keeps running. A real quit goes through ui_quit (code Some), and an
            // OS session end arrives as Exit, which is never prevented.
            if let tauri::RunEvent::ExitRequested { code: None, api, .. } = event {
                if !ui::QUIT.load(std::sync::atomic::Ordering::SeqCst) {
                    api.prevent_exit();
                }
            }
        });
}

fn dirs_data() -> std::path::PathBuf {
    let base = std::env::var("LOCALAPPDATA")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".into());
    let p = std::path::PathBuf::from(base).join("secondmemory");
    std::fs::create_dir_all(&p).ok();
    p
}

// tiny opener without extra crate
mod open {
    pub fn that(url: &str) -> std::io::Result<()> {
        #[cfg(windows)]
        {
            std::process::Command::new("explorer.exe")
                .arg(url)
                .spawn()?;
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = url;
            Ok(())
        }
    }
}
