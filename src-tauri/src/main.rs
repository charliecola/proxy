#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod convert;
mod engine;
#[cfg(windows)]
mod port;
mod probe_template;
mod prompt_updates;
mod prompts;
mod speed;
mod update;

use config::Settings;
use engine::Engine;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tauri::{Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

struct AppState {
    engine: Arc<Engine>,
    settings: Mutex<Settings>,
    path: PathBuf,
    update_lock: tokio::sync::Mutex<()>,
}

#[tauri::command]
fn bootstrap(state: tauri::State<'_, AppState>) -> Value {
    json!({"settings":state.settings.lock().unwrap().clone(),"settingsPath":state.path.to_string_lossy(),"status":state.engine.status(),"logs":state.engine.logs(),"version":env!("CARGO_PKG_VERSION"),"headerPreset":engine::header_preset()})
}

fn set_launch_on_login(app: &tauri::AppHandle, enabled: bool) -> Result<(), String> {
    let manager = app.autolaunch();
    let result = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };
    result.map_err(|error| format!("设置开机启动失败：{error}"))
}

fn persist_settings(
    app: &tauri::AppHandle,
    state: &AppState,
    settings: Settings,
) -> Result<(), String> {
    settings.validate()?;
    let mut current = state.settings.lock().unwrap();
    let previous = app
        .autolaunch()
        .is_enabled()
        .map_err(|error| format!("读取开机启动状态失败：{error}"))?;
    let changed = previous != settings.launch_on_login;
    if changed {
        set_launch_on_login(app, settings.launch_on_login)?;
    }
    if let Err(error) = config::write(&state.path, &settings) {
        if changed {
            set_launch_on_login(app, previous)
                .map_err(|rollback| format!("{error}；恢复开机启动设置失败：{rollback}"))?;
        }
        return Err(error);
    }
    *current = settings;
    Ok(())
}

#[tauri::command]
fn validate_profile(profile: config::Profile) -> Result<(), String> {
    profile.validate()
}

#[tauri::command]
fn save_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    settings: Settings,
) -> Result<(), String> {
    persist_settings(&app, &state, settings)?;
    state.engine.log("success", "配置已保存。", None);
    Ok(())
}

#[tauri::command]
async fn apply_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    settings: Settings,
) -> Result<engine::Status, String> {
    persist_settings(&app, &state, settings.clone())?;
    state
        .engine
        .start(&settings)
        .await
        .map_err(|error| format!("配置已保存，但应用失败：{error}"))
}

#[tauri::command]
async fn stop_proxy(state: tauri::State<'_, AppState>) -> Result<engine::Status, String> {
    Ok(state.engine.stop().await)
}

#[tauri::command]
async fn fetch_models(
    state: tauri::State<'_, AppState>,
    profile: config::Profile,
) -> Result<Vec<String>, String> {
    state.engine.models(&profile).await
}

#[tauri::command]
async fn fetch_ip(
    state: tauri::State<'_, AppState>,
    profile: config::Profile,
) -> Result<String, String> {
    state.engine.ip(&profile).await
}

#[tauri::command]
async fn probe_stream(
    state: tauri::State<'_, AppState>,
    profile: config::Profile,
    id: String,
    prompt: String,
) -> Result<Value, String> {
    state.engine.probe(profile, id, prompt).await
}

#[tauri::command]
fn profile_speed(
    state: tauri::State<'_, AppState>,
    profile_id: String,
) -> Option<speed::SpeedSnapshot> {
    state.engine.profile_speed(&profile_id)
}

#[tauri::command]
fn clear_logs(state: tauri::State<'_, AppState>) {
    state.engine.clear_logs();
}

#[tauri::command]
fn save_theme(state: tauri::State<'_, AppState>, theme: String) -> Result<(), String> {
    let mut settings = state.settings.lock().unwrap();
    let mut changed = settings.clone();
    changed.theme = theme;
    config::write(&state.path, &changed)?;
    *settings = changed;
    Ok(())
}

#[tauri::command]
async fn check_update() -> Result<Value, String> {
    update::check().await
}

#[tauri::command]
async fn install_update(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    on_progress: tauri::ipc::Channel<update::UpdateProgress>,
) -> Result<(), String> {
    let _update_guard = state
        .update_lock
        .try_lock()
        .map_err(|_| "更新已经在进行中，请等待当前更新完成。")?;
    if state.engine.status().active > 0 {
        return Err("仍有请求正在回答，请结束后再安装更新。".into());
    }
    let download = update::download(&on_progress).await?;
    if state.engine.status().active > 0 {
        return Err("出现了新的活跃请求，请结束后再安装更新。".into());
    }
    let _ = on_progress.send(update::UpdateProgress {
        phase: update::UpdatePhase::Installing,
        downloaded_bytes: download.size,
        total_bytes: Some(download.size),
    });
    state.engine.stop().await;
    update::launch_replacement(download.path)?;
    app.exit(0);
    Ok(())
}

fn main() {
    if std::env::args().any(|value| value == "--headless") {
        let runtime = tokio::runtime::Runtime::new().expect("初始化运行时失败");
        runtime.block_on(headless());
        return;
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .app_name("代理")
                .build(),
        )
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let path = config::path().map_err(std::io::Error::other)?;
            let settings = config::read(&path).map_err(std::io::Error::other)?;
            let engine = Engine::new();
            let handle = app.handle().clone();
            engine.set_sink(Arc::new(move |event| {
                let _ = handle.emit("proxy:event", event);
            }));
            engine.log("info", "Rust 代理核心已就绪。", None);
            let catalog_engine = engine.clone();
            tauri::async_runtime::spawn(async move { catalog_engine.refresh_prompts().await });
            if settings.launch_on_login {
                if let Err(error) = set_launch_on_login(app.handle(), true) {
                    engine.log("error", &error, None);
                }
            }
            let startup_settings = settings.clone();
            app.manage(AppState {
                engine: engine.clone(),
                settings: Mutex::new(settings),
                path,
                update_lock: tokio::sync::Mutex::new(()),
            });
            let show = tauri::menu::MenuItem::with_id(app, "show", "打开代理", true, None::<&str>)?;
            let quit = tauri::menu::MenuItem::with_id(app, "quit", "退出代理", true, None::<&str>)?;
            let menu = tauri::menu::Menu::with_items(app, &[&show, &quit])?;
            tauri::tray::TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("代理 · AI API Gateway")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let tauri::tray::TrayIconEvent::DoubleClick { .. } = event {
                        if let Some(window) = tray.app_handle().get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                })
                .build(app)?;
            if startup_settings.auto_start_proxy {
                tauri::async_runtime::spawn(async move {
                    engine.log("info", "正在按已保存的配置自动开启代理。", None);
                    if let Err(error) = engine.start(&startup_settings).await {
                        engine.log("error", &format!("自动开启代理失败：{error}"), None);
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            validate_profile,
            save_settings,
            apply_settings,
            stop_proxy,
            fetch_models,
            fetch_ip,
            probe_stream,
            profile_speed,
            clear_logs,
            save_theme,
            check_update,
            install_update
        ])
        .run(tauri::generate_context!())
        .expect("无法启动代理桌面应用");
}

async fn headless() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let engine = Engine::new();
    engine.set_sink(Arc::new(|event| println!("{}", json!({"event":event}))));
    let catalog_engine = engine.clone();
    tokio::spawn(async move { catalog_engine.refresh_prompts().await });
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    println!(
        "{}",
        json!({"ready":true,"version":env!("CARGO_PKG_VERSION")})
    );
    while let Ok(Some(line)) = lines.next_line().await {
        let message: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let id = message["id"].clone();
        let result: Result<Value, String> = match message["op"].as_str().unwrap_or("") {
            "start" => match serde_json::from_value::<Settings>(message["settings"].clone()) {
                Ok(settings) => engine.start(&settings).await.map(|value| json!(value)),
                Err(error) => Err(error.to_string()),
            },
            "stop" => Ok(json!(engine.stop().await)),
            "status" => Ok(json!(engine.status())),
            "logs" => Ok(json!(engine.logs())),
            "clear_logs" => {
                engine.clear_logs();
                Ok(json!(engine.logs()))
            }
            "speed" => Ok(json!(
                engine.profile_speed(message["profileId"].as_str().unwrap_or(""))
            )),
            "probe" => match serde_json::from_value(message["profile"].clone()) {
                Ok(profile) => {
                    engine
                        .probe(
                            profile,
                            id.to_string(),
                            message["prompt"].as_str().unwrap_or("").into(),
                        )
                        .await
                }
                Err(error) => Err(error.to_string()),
            },
            "models" => match serde_json::from_value(message["profile"].clone()) {
                Ok(profile) => engine.models(&profile).await.map(|value| json!(value)),
                Err(error) => Err(error.to_string()),
            },
            "ip" => match serde_json::from_value(message["profile"].clone()) {
                Ok(profile) => engine.ip(&profile).await.map(|value| json!(value)),
                Err(error) => Err(error.to_string()),
            },
            _ => Err("未知操作".into()),
        };
        match result {
            Ok(value) => println!("{}", json!({"id":id,"ok":true,"result":value})),
            Err(error) => println!("{}", json!({"id":id,"ok":false,"error":error})),
        }
    }
    engine.stop().await;
}
