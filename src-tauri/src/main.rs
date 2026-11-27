#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod convert;
mod engine;
#[cfg(windows)]
mod port;
mod update;

use config::Settings;
use engine::Engine;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tauri::{Emitter, Manager};

struct AppState {
    engine: Arc<Engine>,
    settings: Mutex<Settings>,
    path: PathBuf,
}

#[tauri::command]
fn bootstrap(state: tauri::State<'_, AppState>) -> Value {
    json!({"settings":state.settings.lock().unwrap().clone(),"settingsPath":state.path.to_string_lossy(),"status":state.engine.status(),"logs":state.engine.logs(),"version":env!("CARGO_PKG_VERSION"),"headerPreset":engine::header_preset()})
}

#[tauri::command]
fn save_settings(state: tauri::State<'_, AppState>, settings: Settings) -> Result<(), String> {
    {
        let mut current = state.settings.lock().unwrap();
        config::write(&state.path, &settings)?;
        *current = settings;
    }
    state.engine.log("success", "配置已保存。", None);
    Ok(())
}

#[tauri::command]
async fn apply_settings(
    state: tauri::State<'_, AppState>,
    settings: Settings,
) -> Result<engine::Status, String> {
    {
        let mut current = state.settings.lock().unwrap();
        config::write(&state.path, &settings)?;
        *current = settings.clone();
    }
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
    id: String,
    prompt: String,
) -> Result<Value, String> {
    state.engine.probe(id, prompt).await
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
) -> Result<(), String> {
    if state.engine.status().active > 0 {
        return Err("仍有请求正在回答，请结束后再安装更新。".into());
    }
    let path = update::download().await?;
    if state.engine.status().active > 0 {
        return Err("出现了新的活跃请求，请结束后再安装更新。".into());
    }
    state.engine.stop().await;
    update::launch_replacement(path)?;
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
            app.manage(AppState {
                engine,
                settings: Mutex::new(settings),
                path,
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
            save_settings,
            apply_settings,
            stop_proxy,
            fetch_models,
            fetch_ip,
            probe_stream,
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
            "probe" => {
                engine
                    .probe(
                        id.to_string(),
                        message["prompt"].as_str().unwrap_or("").into(),
                    )
                    .await
            }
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
