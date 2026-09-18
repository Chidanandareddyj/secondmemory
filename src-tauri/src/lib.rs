mod actions;
mod contracts;
mod corpus;
mod crypto;
mod domain;
mod episodes;
mod filter;
mod models;
mod pipeline;
mod recommend;
mod reminders;
mod sources;
mod storage;
mod supermemory;

use pipeline::App;
use std::sync::Arc;
use tauri::State;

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
    state.0.refresh_widget();
    Ok(())
}

#[tauri::command]
fn set_paused(state: State<AppState>, paused: bool) -> Result<(), String> {
    state
        .0
        .store
        .set_kv("paused", if paused { "1" } else { "0" })
        .map_err(|e| e.to_string())?;
    state.0.refresh_widget();
    Ok(())
}

#[tauri::command]
fn save_keys(
    state: State<AppState>,
    zen: Option<String>,
    gemini: Option<String>,
    supermemory: Option<String>,
) -> Result<(), String> {
    if let Some(z) = zen.filter(|s| !s.is_empty()) {
        state.0.save_key("zen", &z)?;
    }
    if let Some(g) = gemini.filter(|s| !s.is_empty()) {
        state.0.save_key("gemini", &g)?;
    }
    if let Some(s) = supermemory.filter(|s| !s.is_empty()) {
        state.0.save_key("sm", &s)?;
    }
    Ok(())
}

#[tauri::command]
fn add_denylist(state: State<AppState>, entry: String) -> Result<(), String> {
    state.0.store.add_denylist(&entry).map_err(|e| e.to_string())?;
    state.0.refresh_widget();
    Ok(())
}

#[tauri::command]
fn remove_denylist(state: State<AppState>, entry: String) -> Result<(), String> {
    state.0.store.remove_denylist(&entry).map_err(|e| e.to_string())?;
    state.0.refresh_widget();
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
fn config(state: State<AppState>) -> domain::AppConfig {
    state.0.store.load_config()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let data = dirs_data();
    let app = Arc::new(App::open(data));
    let bg = app.clone();
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .manage(AppState(app))
        .setup(move |_app| {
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
            config
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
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
            std::process::Command::new("cmd")
                .args(["/C", "start", "", url])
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
