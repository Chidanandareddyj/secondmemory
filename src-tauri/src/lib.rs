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
mod instance;
mod graph;
mod episodes;
mod filter;
mod models;
mod pipeline;
mod recommend;
#[cfg(test)]
mod recall_replay;
#[cfg(test)]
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
fn cloud_memory_settings(state: State<AppState>) -> (bool, bool) {
    (state.0.graph_enabled(), state.0.keys().2.is_some_and(|key| !key.trim().is_empty()))
}

#[tauri::command]
fn use_standard_providers(state: State<AppState>, confirmed: bool) -> Result<(), String> {
    if !confirmed {
        return Err("Confirm switching to the saved model providers.".into());
    }
    let mut cfg = state.0.store.load_config();
    cfg.custom_model_url.clear();
    cfg.custom_model_id.clear();
    state.0.store.save_config(&cfg).map_err(|e| e.to_string())?;
    state.0.reset_capture();
    Ok(())
}

#[tauri::command]
fn custom_model_get(state: State<AppState>) -> domain::CustomModelSettings {
    let cfg = state.0.store.load_config();
    let has_key = state
        .0
        .custom_model_key_for(&cfg.custom_model_url)
        .is_some_and(|key| !key.is_empty());
    domain::CustomModelSettings {
        url: cfg.custom_model_url,
        model: cfg.custom_model_id,
        has_key,
    }
}

fn custom_model_url(raw: &str) -> Result<String, String> {
    let url = url::Url::parse(raw.trim()).map_err(|_| "Enter a full chat completions URL.")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err("Use an HTTP(S) chat completions URL without embedded credentials.".into());
    }
    let loopback = match url.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    };
    if url.scheme() == "http" && !loopback {
        return Err("Use HTTPS for remote model endpoints; HTTP is allowed only on loopback.".into());
    }
    Ok(url.to_string())
}

fn custom_model_key(
    saved_url: &str,
    url: &str,
    api_key: String,
    saved_key: Option<String>,
) -> Result<String, String> {
    if !api_key.is_empty() {
        return Ok(api_key);
    }
    let saved_key = saved_key
        .filter(|key| !key.is_empty())
        .ok_or("Enter an API key.")?;
    let same_origin = match (url::Url::parse(saved_url.trim()), url::Url::parse(url)) {
        (Ok(saved), Ok(new)) => saved.origin() == new.origin(),
        _ => false,
    };
    if !same_origin {
        return Err("Enter a new API key when changing the provider origin.".into());
    }
    Ok(saved_key)
}

fn custom_model_key_name(url: &str) -> Result<String, String> {
    let url = custom_model_url(url)?;
    let origin = url::Url::parse(&url)
        .map_err(|_| "Enter a full chat completions URL.")?
        .origin()
        .ascii_serialization();
    Ok(format!("custom_model_key:{origin}"))
}

fn custom_model_provider(
    url: &str,
    model: String,
    key: &str,
) -> Result<models::OpenAiCompat, String> {
    let url = custom_model_url(url)?;
    let mut provider = models::OpenAiCompat::new(
        "custom",
        &url,
        key,
        vec![domain::ModelEntry {
            id: model,
            supports_images: false,
        }],
    )
    .with_chat_completions_url(&url);
    provider.client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| format!("Could not create custom model client: {error}"))?;
    Ok(provider)
}

#[tauri::command]
fn custom_model_save(
    state: State<AppState>,
    url: String,
    model: String,
    api_key: String,
) -> Result<(), String> {
    let url = custom_model_url(&url)?;
    let model = model.trim().to_string();
    if model.is_empty() {
        return Err("Enter a model ID.".into());
    }
    let mut cfg = state.0.store.load_config();
    let key = custom_model_key(
        &cfg.custom_model_url,
        &url,
        api_key,
        state.0.custom_model_key_for(&cfg.custom_model_url),
    )?;
    state.0.save_custom_model_key(&url, &key)?;
    cfg.custom_model_url = url;
    cfg.custom_model_id = model;
    state.0.store.save_config(&cfg).map_err(|e| e.to_string())?;
    state.0.reset_capture();
    Ok(())
}

#[tauri::command]
async fn custom_model_test(
    state: State<'_, AppState>,
    url: String,
    model: String,
    api_key: String,
) -> Result<String, String> {
    let url = custom_model_url(&url)?;
    let model = model.trim().to_string();
    if model.is_empty() {
        return Err("Enter a model ID.".into());
    }
    let saved_url = state.0.store.load_config().custom_model_url;
    let key = custom_model_key(
        &saved_url,
        &url,
        api_key,
        state.0.custom_model_key_for(&saved_url),
    )?;
    let provider = custom_model_provider(&url, model, &key)?;
    let response = provider
        .complete(&[
            models::ChatMessage {
                role: "system".into(),
                content: "Reply with OK to this synthetic connectivity test.".into(),
            },
            models::ChatMessage {
                role: "user".into(),
                content: "Synthetic test message. No user activity is included.".into(),
            },
        ])
        .await
        .map_err(|error| format!("Model test failed (status {}): {}", error.status, error.body))?;
    if response.text.trim().is_empty() {
        return Err("Model returned an empty response.".into());
    }
    Ok("Connection successful.".into())
}

#[cfg(test)]
mod custom_model_security_tests {
    use super::*;

    #[test]
    fn custom_model_url_requires_https_except_on_loopback() {
        for url in [
            "https://models.example/v1/chat/completions",
            "http://localhost:11434/v1/chat/completions",
            "http://127.0.0.2:11434/v1/chat/completions",
            "http://[::1]:11434/v1/chat/completions",
        ] {
            assert!(custom_model_url(url).is_ok(), "should accept {url}");
        }
        assert!(custom_model_url("http://models.example/v1/chat/completions").is_err());
        assert!(
            custom_model_url("https://user:secret@models.example/v1/chat/completions").is_err()
        );
        assert!(custom_model_url("file:///tmp/model").is_err());
    }

    #[test]
    fn saved_custom_model_key_is_limited_to_its_origin() {
        let saved = Some("saved-secret".to_string());
        assert_eq!(
            custom_model_key(
                "https://models.example/v1/chat/completions",
                "https://models.example:443/v2/chat/completions",
                String::new(),
                saved.clone(),
            )
            .unwrap(),
            "saved-secret"
        );
        assert!(custom_model_key(
            "https://models.example/v1/chat/completions",
            "https://unrelated.example/v1/chat/completions",
            String::new(),
            saved.clone(),
        )
        .is_err());
        assert_eq!(
            custom_model_key(
                "https://models.example/v1/chat/completions",
                "https://unrelated.example/v1/chat/completions",
                "fresh-secret".into(),
                saved,
            )
            .unwrap(),
            "fresh-secret"
        );
    }

    #[test]
    fn custom_model_runtime_key_stays_with_its_configured_origin() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::open(dir.path().into());
        let old_url = "http://127.0.0.1:41001/v1/chat/completions";
        let new_url = "http://127.0.0.1:41002/v1/chat/completions";
        let mut cfg = app.store.load_config();
        cfg.custom_model_url = old_url.into();
        cfg.custom_model_id = "old-model".into();
        app.store.save_config(&cfg).unwrap();

        // An unscoped legacy key is not safe to associate with any origin.
        app.save_key("custom_model", "legacy-unscoped-secret")
            .unwrap();
        assert!(app.chain().providers.is_empty());
        app.save_custom_model_key(old_url, "old-secret").unwrap();

        // Simulate a save that stores the new key but fails before saving its
        // config. The old provider must keep using only its own key.
        app.save_custom_model_key(new_url, "new-secret").unwrap();
        let chain = app.chain();
        assert_eq!(chain.providers.len(), 1);
        assert_eq!(chain.providers[0].api_key, "old-secret");
        assert_eq!(chain.providers[0].chat_url.as_deref(), Some(old_url));

        // Once the matching config is visible, only that origin's key is used.
        cfg.custom_model_url = new_url.into();
        cfg.custom_model_id = "new-model".into();
        app.store.save_config(&cfg).unwrap();
        let chain = app.chain();
        assert_eq!(chain.providers.len(), 1);
        assert_eq!(chain.providers[0].api_key, "new-secret");
        assert_eq!(chain.providers[0].chat_url.as_deref(), Some(new_url));
    }

    #[tokio::test]
    async fn custom_model_runtime_client_does_not_follow_redirects() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        let destination = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let destination_url = format!("http://{}/destination", destination.server_addr());
        let destination_hits = Arc::new(AtomicUsize::new(0));
        let hits = destination_hits.clone();
        let destination_thread = std::thread::spawn(move || {
            if let Ok(Some(mut request)) =
                destination.recv_timeout(std::time::Duration::from_secs(2))
            {
                hits.fetch_add(1, Ordering::SeqCst);
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);
                request
                    .respond(tiny_http::Response::from_string(
                        r#"{"choices":[{"message":{"content":"OK"}}]}"#,
                    ))
                    .unwrap();
            }
        });
        let source = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let source_url = format!("http://{}/source", source.server_addr());
        let source_thread = std::thread::spawn(move || {
            let mut request = source.recv().unwrap();
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let location = tiny_http::Header::from_bytes("Location", destination_url).unwrap();
            request
                .respond(tiny_http::Response::empty(302).with_header(location))
                .unwrap();
        });

        let dir = tempfile::tempdir().unwrap();
        let app = App::open(dir.path().into());
        app.save_custom_model_key(&source_url, "secret").unwrap();
        let mut cfg = app.store.load_config();
        cfg.custom_model_url = source_url;
        cfg.custom_model_id = "synthetic-model".into();
        app.store.save_config(&cfg).unwrap();
        let provider = app.chain().providers.into_iter().next().unwrap();
        let result = provider
            .complete(&[models::ChatMessage {
                role: "user".into(),
                content: "Synthetic redirect test.".into(),
            }])
            .await;
        assert!(result.is_err(), "a redirect must not produce a successful test");
        source_thread.join().unwrap();
        destination_thread.join().unwrap();
        assert_eq!(destination_hits.load(Ordering::SeqCst), 0);
    }
}

#[tauri::command]
fn list_tasks(state: State<AppState>) -> Result<Vec<domain::TrackedTask>, String> {
    state.0.store.list_tasks().map_err(|e| e.to_string())
}

#[tauri::command]
fn task_action(
    state: State<AppState>,
    id: String,
    action: String,
    until: Option<String>,
) -> Result<(), String> {
    if !matches!(action.as_str(), "done" | "snooze" | "not_mine" | "reopen" | "reschedule") {
        return Err("Unknown task action.".into());
    }
    let until = until.filter(|value| !value.trim().is_empty());
    if action == "reschedule" && until.is_none() {
        return Err("Choose a new deadline.".into());
    }
    if let Some(value) = until.as_deref() {
        chrono::DateTime::parse_from_rfc3339(value)
            .map_err(|_| "Use an ISO 8601 deadline.".to_string())?;
    }
    let now = chrono::Utc::now();
    let default_snooze;
    let until = if action == "snooze" && until.is_none() {
        default_snooze = Some((now + chrono::Duration::hours(1)).to_rfc3339());
        default_snooze
    } else {
        until
    };
    let _capture = state.0.builder.lock().unwrap();
    if !state
        .0
        .store
        .task_action(&id, &action, until.as_deref(), now)
        .map_err(|e| e.to_string())?
    {
        return Err("This task is no longer available.".into());
    }
    let mut widget = state.0.widget.lock().unwrap();
    if widget.suggestion.as_ref().is_some_and(|card| card.task_id.as_deref() == Some(id.as_str())) {
        widget.suggestion = None;
    }
    drop(widget);
    state.0.ui_wake.notify_one();
    state.0.refresh_widget();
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
    // Only one process may open state, start capture or create a tray icon. The
    // guard lives until after the event loop exits, including sign-out/shutdown.
    let Ok(Some(_instance)) = instance::InstanceGuard::acquire(&data) else {
        return;
    };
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
            custom_model_get,
            cloud_memory_settings,
            use_standard_providers,
            custom_model_save,
            custom_model_test,
            list_tasks,
            task_action,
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
            ui::ui_connectivity_lost,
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
