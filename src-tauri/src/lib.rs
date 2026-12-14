mod color;
mod config;
mod display;
mod instalock;
mod media;
mod optimizer;
mod updater;
mod watcher;

use color::{ColorStatus, DesktopColorEngine};
use config::{load_config, save_config, VasrConfig};
use instalock::{AgentEntry, InstalockState, InstalockStatus};
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use sysinfo::System;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, State, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use updater::{AgentSyncStatus, GamePatchStatus, ReleaseStatus};
use watcher::{find_valorant_process, read_valorant_state_from_log, GameState};

struct AppState {
    config: Arc<Mutex<VasrConfig>>,
    color: Arc<Mutex<DesktopColorEngine>>,
    instalock: Arc<InstalockState>,
}

#[derive(Debug, Clone, Serialize)]
struct TelemetryPayload {
    resolution: String,
    valorant_online: bool,
    valorant_pid: Option<u32>,
    game_state: String,
    cpu_threads: usize,
    ram_gb: f64,
}

#[derive(Debug, Clone, Serialize)]
struct LogPayload {
    level: String,
    message: String,
}

#[derive(Debug, Clone, Serialize)]
struct OsdPayload {
    title: String,
    label: String,
    value: String,
    color: String,
}

static OSD_SEQ: AtomicU64 = AtomicU64::new(0);

fn show_osd(app: &AppHandle, title: &str, label: &str, value: &str, color: &str) {
    let seq = OSD_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    let payload = OsdPayload {
        title: title.into(),
        label: label.into(),
        value: value.into(),
        color: color.into(),
    };
    if let Some(osd) = app.get_webview_window("osd") {
        let _ = osd.set_ignore_cursor_events(true);
        if let Ok(Some(mon)) = osd.current_monitor() {
            let size = mon.size();
            let osd_w = osd.outer_size().map(|s| s.width as i32).unwrap_or(320);
            let x = (size.width as i32 - osd_w - 24).max(16);
            let _ = osd.set_position(PhysicalPosition::new(x, 24));
        }
        let _ = osd.emit("vasr://osd", payload);
        let _ = osd.show();
        let app_clone = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(2600)).await;
            if OSD_SEQ.load(Ordering::SeqCst) == seq {
                if let Some(w) = app_clone.get_webview_window("osd") {
                    let _ = w.hide();
                }
            }
        });
    }
}

fn toggle_quick_overlay(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("overlay") {
        let visible = win.is_visible().unwrap_or(false);
        if visible {
            let _ = win.hide();
        } else {
            let _ = win.center();
            let _ = win.show();
            let _ = win.set_focus();
        }
    }
}

fn emit_log(app: &AppHandle, level: &str, message: impl Into<String>) {
    let _ = app.emit(
        "vasr://log",
        LogPayload {
            level: level.into(),
            message: message.into(),
        },
    );
}

fn apply_profile_internal(app: &AppHandle, cfg: &VasrConfig, profile: &str) -> Result<String, String> {
    let target = match profile {
        "MATCH_RES" => &cfg.match_res,
        "LOBBY_RES" => &cfg.lobby_res,
        "NATIVE_DESKTOP" => &cfg.native_desktop,
        other => other,
    };
    let (w, h) = display::parse_resolution(target)?;
    let msg = display::set_windows_resolution(w, h, false)?;
    emit_log(app, "ok", format!("[{profile}] {msg}"));
    show_osd(app, &format!("VASR // {profile}"), "RESOLUTION", &format!("{w}x{h}"), "#10b981");
    Ok(msg)
}

fn toggle_match_native(app: &AppHandle, cfg_lock: &Arc<Mutex<VasrConfig>>) {
    let cfg = cfg_lock.lock().unwrap().clone();
    let curr = display::get_current_resolution().unwrap_or((1920, 1080));
    let target_match = display::parse_resolution(&cfg.match_res).unwrap_or((1080, 1080));
    let profile = if curr == target_match {
        "NATIVE_DESKTOP"
    } else {
        "MATCH_RES"
    };
    if let Err(err) = apply_profile_internal(app, &cfg, profile) {
        emit_log(app, "err", format!("[HOTKEY] {err}"));
    }
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> VasrConfig {
    state.config.lock().unwrap().clone()
}

#[tauri::command]
fn update_config(
    app: AppHandle,
    state: State<'_, AppState>,
    new_cfg: VasrConfig,
) -> Result<VasrConfig, String> {
    let old_hk = state.config.lock().unwrap().hotkey.clone();
    let old_ov_hk = state.config.lock().unwrap().overlay_hotkey.clone();
    if old_hk != new_cfg.hotkey {
        let _ = app.global_shortcut().unregister(old_hk.as_str());
        let cfg_arc = state.config.clone();
        let app_clone = app.clone();
        app.global_shortcut()
            .on_shortcut(new_cfg.hotkey.as_str(), move |_app, _sc, ev| {
                if ev.state == ShortcutState::Pressed {
                    toggle_match_native(&app_clone, &cfg_arc);
                }
            })
            .map_err(|e| format!("Không đăng ký được hotkey '{}': {e}", new_cfg.hotkey))?;
    }
    if old_ov_hk != new_cfg.overlay_hotkey && !new_cfg.overlay_hotkey.trim().is_empty() {
        let _ = app.global_shortcut().unregister(old_ov_hk.as_str());
        let app_clone = app.clone();
        app.global_shortcut()
            .on_shortcut(new_cfg.overlay_hotkey.as_str(), move |_app, _sc, ev| {
                if ev.state == ShortcutState::Pressed {
                    toggle_quick_overlay(&app_clone);
                }
            })
            .map_err(|e| format!("Không đăng ký được overlay hotkey '{}': {e}", new_cfg.overlay_hotkey))?;
    }
    save_config(&new_cfg)?;
    *state.config.lock().unwrap() = new_cfg.clone();
    emit_log(&app, "info", "Đã lưu cấu hình VASR.");
    Ok(new_cfg)
}

#[tauri::command]
fn list_resolutions() -> Vec<String> {
    display::get_supported_resolutions()
}

#[tauri::command]
fn get_current_res() -> Result<String, String> {
    let (w, h) = display::get_current_resolution()?;
    Ok(format!("{w}x{h}"))
}

#[tauri::command]
fn apply_profile(app: AppHandle, state: State<'_, AppState>, profile: String) -> Result<String, String> {
    let cfg = state.config.lock().unwrap().clone();
    apply_profile_internal(&app, &cfg, &profile)
}

#[tauri::command]
async fn set_power_plan(app: AppHandle, enable: bool) -> Result<String, String> {
    let res = tokio::task::spawn_blocking(move || optimizer::set_ultimate_power_plan(enable))
        .await
        .map_err(|e| format!("Task join error: {e}"))?;
    match &res {
        Ok(msg) => {
            emit_log(&app, "ok", format!("[POWER] {msg}"));
            show_osd(&app, "VASR // POWER", "SCHEME", if enable { "ULTIMATE" } else { "BALANCED" }, "#10b981");
        }
        Err(err) => {
            emit_log(&app, "err", format!("[POWER] {err}"));
            show_osd(&app, "VASR // POWER", "STATUS", "FAILED", "#f43f5e");
        }
    }
    res
}

#[tauri::command]
async fn tune_game(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    let cfg = state.config.lock().unwrap().clone();
    let res = tokio::task::spawn_blocking(move || {
        let mut sys = System::new();
        let Some((pid, _)) = find_valorant_process(&mut sys) else {
            return Err("VALORANT-Win64-Shipping.exe hiện chưa chạy.".into());
        };
        optimizer::tune_valorant_process(pid, cfg.cpu_prio, cfg.cpu_affinity)
    })
    .await
    .map_err(|e| format!("Task join error: {e}"))?;
    match &res {
        Ok(msg) => {
            emit_log(&app, "ok", format!("[TUNE] {msg}"));
            show_osd(&app, "VASR // ENGINE", "PRIORITY", "TUNED", "#10b981");
        }
        Err(err) => {
            emit_log(&app, "err", format!("[TUNE] {err}"));
            show_osd(&app, "VASR // ENGINE", "VALORANT", "OFFLINE", "#f43f5e");
        }
    }
    res
}

#[tauri::command]
async fn check_game_patch(app: AppHandle) -> Result<GamePatchStatus, String> {
    let status = updater::check_game_patch().await?;
    emit_log(
        &app,
        if status.patch_mismatch || !status.log_markers_ok { "warn" } else { "ok" },
        format!(
            "[GAME PATCH] Live: {} | Local: {} | {}",
            status.live_version, status.local_version, status.log_message
        ),
    );
    Ok(status)
}

#[tauri::command]
async fn sync_game_agents(app: AppHandle) -> Result<AgentSyncStatus, String> {
    let res = updater::sync_agents().await?;
    emit_log(
        &app,
        "ok",
        format!(
            "[SYNC] {} agents trong cache (mới: {}).",
            res.total_agents,
            if res.added_agents.is_empty() {
                "không có".into()
            } else {
                res.added_agents.join(", ")
            }
        ),
    );
    Ok(res)
}

#[tauri::command]
async fn check_tool_update(app: AppHandle) -> Result<ReleaseStatus, String> {
    let rel = updater::check_github_release().await?;
    emit_log(
        &app,
        if rel.update_available { "warn" } else { "ok" },
        format!(
            "[RELEASE] Hiện tại v{} | Mới nhất {}",
            rel.current_version, rel.latest_version
        ),
    );
    Ok(rel)
}

#[tauri::command]
fn set_desktop_color(
    app: AppHandle,
    state: State<'_, AppState>,
    percent: u32,
    focus_only: bool,
) -> Result<ColorStatus, String> {
    let mut engine = state.color.lock().unwrap();
    let status = engine.set_preference(percent, focus_only)?;
    emit_log(&app, "info", format!("[COLOR] {}", status.message));
    Ok(status)
}

#[tauri::command]
fn reset_desktop_color(app: AppHandle, state: State<'_, AppState>) -> Result<ColorStatus, String> {
    let mut engine = state.color.lock().unwrap();
    let focus_only = engine.focus_only;
    let status = engine.set_preference(100, focus_only)?;
    emit_log(&app, "ok", format!("[COLOR] {}", status.message));
    Ok(status)
}

#[tauri::command]
fn get_agents() -> Vec<AgentEntry> {
    instalock::load_agent_catalog()
}

#[tauri::command]
fn get_instalock_status(state: State<'_, AppState>) -> InstalockStatus {
    state.instalock.snapshot()
}

#[tauri::command]
fn arm_instalock(
    app: AppHandle,
    state: State<'_, AppState>,
    agent_name: String,
    agent_id: String,
    delay_seconds: u32,
) -> Result<InstalockStatus, String> {
    state.instalock.start(agent_name.clone(), agent_id, delay_seconds)?;
    emit_log(&app, "info", format!("[INSTALOCK] Armed {agent_name} (delay {delay_seconds}s)."));
    Ok(state.instalock.snapshot())
}

#[tauri::command]
fn disarm_instalock(app: AppHandle, state: State<'_, AppState>) -> InstalockStatus {
    state.instalock.stop();
    emit_log(&app, "info", "[INSTALOCK] Disarmed.");
    state.instalock.snapshot()
}

#[tauri::command]
fn media_control(app: AppHandle, action: String) -> Result<String, String> {
    let msg = media::dispatch_media(&action)?;
    show_osd(&app, "VASR // MEDIA", "ACTION", &msg.replace("Media: ", ""), "#00e5ff");
    Ok(msg)
}

#[tauri::command]
fn hide_overlay(app: AppHandle) {
    if let Some(w) = app.get_webview_window("overlay") {
        let _ = w.hide();
    }
}

#[tauri::command]
fn toggle_overlay_cmd(app: AppHandle) {
    toggle_quick_overlay(&app);
}

fn spawn_watcher_loop(
    app: AppHandle,
    cfg_lock: Arc<Mutex<VasrConfig>>,
    color_lock: Arc<Mutex<DesktopColorEngine>>,
) {
    tauri::async_runtime::spawn(async move {
        let mut sys = System::new_all();
        let cpu_threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(8);
        let ram_gb = (sys.total_memory() as f64 / (1024.0 * 1024.0 * 1024.0) * 10.0).round() / 10.0;

        let mut prev_start: u64 = 0;
        let mut last_state: Option<GameState> = None;

        loop {
            let proc_info = find_valorant_process(&mut sys);
            let cfg = cfg_lock.lock().unwrap().clone();
            let curr_res = display::get_current_resolution()
                .map(|(w, h)| format!("{w}x{h}"))
                .unwrap_or_else(|_| "Unknown".into());

            let (online, pid, state_label) = match proc_info {
                Some((pid, started_at)) => {
                    if started_at != prev_start {
                        last_state = None;
                        emit_log(&app, "ok", format!("[WATCHER] Phát hiện VALORANT (PID {pid})."));
                    }
                    let detected = if cfg.log_watcher {
                        read_valorant_state_from_log(started_at)
                    } else {
                        None
                    };
                    if let Some(ref st) = detected {
                        if last_state.as_ref() != Some(st) {
                            let target_profile = match st {
                                GameState::InGame => "MATCH_RES",
                                GameState::Menus | GameState::Pregame | GameState::Loading => "LOBBY_RES",
                            };
                            emit_log(
                                &app,
                                "info",
                                format!("[WATCHER] State {} → {}", st.as_str(), target_profile),
                            );
                            let _ = apply_profile_internal(&app, &cfg, target_profile);
                            last_state = Some(st.clone());
                        }
                    }
                    prev_start = started_at;
                    (
                        true,
                        Some(pid),
                        last_state
                            .as_ref()
                            .map(|s| s.as_str().to_string())
                            .unwrap_or_else(|| "ONLINE".into()),
                    )
                }
                None => {
                    if prev_start != 0 {
                        emit_log(&app, "warn", "[WATCHER] VALORANT đã đóng → Khôi phục Native Desktop.");
                        let _ = apply_profile_internal(&app, &cfg, "NATIVE_DESKTOP");
                        prev_start = 0;
                        last_state = None;
                    }
                    (false, None, "OFFLINE".into())
                }
            };

            if let Some(msg) = color_lock.lock().unwrap().tick_focus(pid) {
                emit_log(&app, "info", format!("[COLOR] {msg}"));
            }

            let _ = app.emit(
                "vasr://telemetry",
                TelemetryPayload {
                    resolution: curr_res,
                    valorant_online: online,
                    valorant_pid: pid,
                    game_state: state_label,
                    cpu_threads,
                    ram_gb,
                },
            );

            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let initial_cfg = Arc::new(Mutex::new(load_config()));
    let color_engine = Arc::new(Mutex::new(DesktopColorEngine::new()));
    let instalock_state = Arc::new(InstalockState::new());
    let setup_cfg = initial_cfg.clone();
    let setup_color = color_engine.clone();
    let exit_color = color_engine.clone();
    let exit_instalock = instalock_state.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState {
            config: initial_cfg,
            color: color_engine,
            instalock: instalock_state,
        })
        .setup(move |app| {
            let handle = app.handle().clone();

            // Register initial global hotkeys (Match/Native + Quick Overlay)
            let (hk, ov_hk) = {
                let c = setup_cfg.lock().unwrap();
                (c.hotkey.clone(), c.overlay_hotkey.clone())
            };
            let hk_cfg = setup_cfg.clone();
            let hk_app = handle.clone();
            let _ = app
                .global_shortcut()
                .on_shortcut(hk.as_str(), move |_app, _sc, ev| {
                    if ev.state == ShortcutState::Pressed {
                        toggle_match_native(&hk_app, &hk_cfg);
                    }
                });
            let ov_app = handle.clone();
            let _ = app
                .global_shortcut()
                .on_shortcut(ov_hk.as_str(), move |_app, _sc, ev| {
                    if ev.state == ShortcutState::Pressed {
                        toggle_quick_overlay(&ov_app);
                    }
                });

            // Ensure OSD is strictly click-through
            if let Some(osd) = app.get_webview_window("osd") {
                let _ = osd.set_ignore_cursor_events(true);
            }

            // System Tray
            let open_i = MenuItem::with_id(app, "open", "Open VASR", true, None::<&str>)?;
            let overlay_i = MenuItem::with_id(app, "overlay", "Quick Overlay (Ctrl+Shift+O)", true, None::<&str>)?;
            let toggle_i = MenuItem::with_id(app, "toggle", "Toggle Match / Native", true, None::<&str>)?;
            let native_i = MenuItem::with_id(app, "native", "Return Native", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "Exit VASR", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_i, &overlay_i, &toggle_i, &native_i, &quit_i])?;

            let tray_cfg = setup_cfg.clone();
            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("VASR // Stretch Res Driver (Rust)");
            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _tray = tray_builder
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "open" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.unminimize();
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "overlay" => toggle_quick_overlay(app),
                    "toggle" => toggle_match_native(app, &tray_cfg),
                    "native" => {
                        let c = tray_cfg.lock().unwrap().clone();
                        let _ = apply_profile_internal(app, &c, "NATIVE_DESKTOP");
                    }
                    "quit" => {
                        exit_instalock.stop();
                        exit_color.lock().unwrap().close();
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        if let Some(w) = tray.app_handle().get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                })
                .build(app)?;

            spawn_watcher_loop(handle, setup_cfg, setup_color);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let _ = window.hide();
                api.prevent_close();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            update_config,
            list_resolutions,
            get_current_res,
            apply_profile,
            set_power_plan,
            tune_game,
            check_game_patch,
            sync_game_agents,
            check_tool_update,
            set_desktop_color,
            reset_desktop_color,
            get_agents,
            get_instalock_status,
            arm_instalock,
            disarm_instalock,
            media_control,
            hide_overlay,
            toggle_overlay_cmd,
        ])
        .run(tauri::generate_context!())
        .expect("error while running VASR Tauri application");
}
