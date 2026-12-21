mod color;
mod config;
mod display;
mod instalock;
mod media;
mod optimizer;
mod smtc;
mod updater;
mod voice_swap;
mod watcher;
mod ytm_overlay;

use color::{ColorStatus, DesktopColorEngine};
use config::{load_config, save_config, VasrConfig};
use instalock::{AgentEntry, InstalockState, InstalockStatus};
use voice_swap::VoiceSwapStatus;
use ytm_overlay::YtmOverlayState;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use sysinfo::System;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, RunEvent, State, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use updater::{AgentSyncStatus, GamePatchStatus, ReleaseStatus};
use watcher::{find_valorant_process, read_valorant_state_from_log, GameState};

struct TrayHotkeyItems {
    match_item: MenuItem<tauri::Wry>,
    overlay_item: MenuItem<tauri::Wry>,
    ytm_item: MenuItem<tauri::Wry>,
}

struct AppState {
    config: Arc<Mutex<VasrConfig>>,
    color: Arc<Mutex<DesktopColorEngine>>,
    instalock: Arc<InstalockState>,
    ytm_overlay: Arc<YtmOverlayState>,
    res_dirty: Arc<AtomicBool>,
    hotkeys_paused: Arc<AtomicBool>,
    tray_items: Arc<OnceLock<TrayHotkeyItems>>,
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
            let pos = mon.position();
            let size = mon.size();
            let osd_w = osd.outer_size().map(|s| s.width as i32).unwrap_or(320);
            let x = pos.x + (size.width as i32 - osd_w - 24).max(16);
            let y = pos.y + 24;
            let _ = osd.set_position(PhysicalPosition::new(x, y));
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

fn toggle_ytm_window(app: &AppHandle, ytm: &Arc<YtmOverlayState>) {
    // Own thread: auto-launching ytm-rs may wait several seconds for its window.
    let (app, ytm) = (app.clone(), ytm.clone());
    std::thread::spawn(move || toggle_ytm_window_blocking(&app, &ytm));
}

fn toggle_ytm_window_blocking(app: &AppHandle, ytm: &Arc<YtmOverlayState>) {
    let cfg = app.state::<AppState>().config.clone();
    let known = cfg.lock().unwrap().ytm_exe_path.clone();
    match ytm.toggle(&known) {
        Ok((shown, exe)) => {
            // Remember where ytm-rs lives so we can relaunch it next time.
            if let Some(exe) = exe.filter(|e| *e != known) {
                let mut c = cfg.lock().unwrap();
                c.ytm_exe_path = exe;
                let _ = save_config(&c);
            }
            emit_log(
                app,
                "info",
                if shown {
                    "[YTM-RS] Đã hiện cửa sổ ytm-rs ở chế độ Overlay."
                } else {
                    "[YTM-RS] Đã ẩn ytm-rs và trả focus về game."
                },
            );
        }
        Err(err) => {
            emit_log(app, "err", format!("[YTM-RS] {err}"));
            show_osd(app, "VASR // YTM-RS", "OVERLAY", "NOT RUNNING", "#f43f5e");
        }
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

fn apply_profile_internal(
    app: &AppHandle,
    cfg: &VasrConfig,
    res_dirty: &AtomicBool,
    profile: &str,
) -> Result<String, String> {
    let target = match profile {
        "MATCH_RES" => &cfg.match_res,
        "LOBBY_RES" => &cfg.lobby_res,
        "NATIVE_DESKTOP" => &cfg.native_desktop,
        other => other,
    };
    let (w, h) = display::parse_resolution(target)?;
    // Use temporary mode (CDS_TYPE(0)) so crashes/reboots never leave registry stuck in stretch res.
    let msg = display::set_windows_resolution(w, h, true)?;
    res_dirty.store(profile != "NATIVE_DESKTOP", Ordering::SeqCst);
    emit_log(app, "ok", format!("[{profile}] {msg}"));
    show_osd(app, &format!("VASR // {profile}"), "RESOLUTION", &format!("{w}x{h}"), "#10b981");
    Ok(msg)
}

fn toggle_match_native(
    app: &AppHandle,
    cfg_lock: &Arc<Mutex<VasrConfig>>,
    res_dirty: &Arc<AtomicBool>,
) {
    let cfg = cfg_lock.lock().unwrap().clone();
    let curr = display::get_current_resolution().unwrap_or((1920, 1080));
    let target_match = display::parse_resolution(&cfg.match_res).unwrap_or((1080, 1080));
    let profile = if curr == target_match {
        "NATIVE_DESKTOP"
    } else {
        "MATCH_RES"
    };
    if let Err(err) = apply_profile_internal(app, &cfg, res_dirty, profile) {
        emit_log(app, "err", format!("[HOTKEY] {err}"));
    }
}

fn register_match_hotkey(
    app: &AppHandle,
    hk: &str,
    cfg_arc: Arc<Mutex<VasrConfig>>,
    res_dirty: Arc<AtomicBool>,
) -> Result<(), String> {
    if hk.trim().is_empty() {
        return Ok(());
    }
    let app_clone = app.clone();
    app.global_shortcut()
        .on_shortcut(hk, move |_app, _sc, ev| {
            if ev.state == ShortcutState::Pressed {
                toggle_match_native(&app_clone, &cfg_arc, &res_dirty);
            }
        })
        .map_err(|e| format!("Không đăng ký được hotkey '{hk}': {e}"))
}

fn register_overlay_hotkey(app: &AppHandle, hk: &str) -> Result<(), String> {
    if hk.trim().is_empty() {
        return Ok(());
    }
    let app_clone = app.clone();
    app.global_shortcut()
        .on_shortcut(hk, move |_app, _sc, ev| {
            if ev.state == ShortcutState::Pressed {
                toggle_quick_overlay(&app_clone);
            }
        })
        .map_err(|e| format!("Không đăng ký được overlay hotkey '{hk}': {e}"))
}

fn register_ytm_hotkey(
    app: &AppHandle,
    hk: &str,
    ytm_arc: Arc<YtmOverlayState>,
) -> Result<(), String> {
    if hk.trim().is_empty() {
        return Ok(());
    }
    let app_clone = app.clone();
    app.global_shortcut()
        .on_shortcut(hk, move |_app, _sc, ev| {
            if ev.state == ShortcutState::Pressed {
                toggle_ytm_window(&app_clone, &ytm_arc);
            }
        })
        .map_err(|e| format!("Không đăng ký được ytm-rs hotkey '{hk}': {e}"))
}

fn register_all_hotkeys(
    app: &AppHandle,
    cfg: &VasrConfig,
    cfg_arc: &Arc<Mutex<VasrConfig>>,
    res_dirty: &Arc<AtomicBool>,
    ytm_arc: &Arc<YtmOverlayState>,
) -> Result<(), String> {
    let _ = app.global_shortcut().unregister_all();
    register_match_hotkey(app, cfg.hotkey.trim(), cfg_arc.clone(), res_dirty.clone())?;
    if let Err(e) = register_overlay_hotkey(app, cfg.overlay_hotkey.trim()) {
        let _ = app.global_shortcut().unregister_all();
        return Err(e);
    }
    if let Err(e) = register_ytm_hotkey(app, cfg.ytm_hotkey.trim(), ytm_arc.clone()) {
        let _ = app.global_shortcut().unregister_all();
        return Err(e);
    }
    Ok(())
}

#[tauri::command]
fn set_hotkeys_paused(
    app: AppHandle,
    state: State<'_, AppState>,
    paused: bool,
) -> Result<(), String> {
    state.hotkeys_paused.store(paused, Ordering::SeqCst);
    if paused {
        let _ = app.global_shortcut().unregister_all();
        Ok(())
    } else {
        let cfg = state.config.lock().unwrap().clone();
        register_all_hotkeys(&app, &cfg, &state.config, &state.res_dirty, &state.ytm_overlay)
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
    mut new_cfg: VasrConfig,
) -> Result<VasrConfig, String> {
    new_cfg.hotkey = new_cfg.hotkey.trim().to_string();
    new_cfg.overlay_hotkey = new_cfg.overlay_hotkey.trim().to_string();
    new_cfg.ytm_hotkey = new_cfg.ytm_hotkey.trim().to_string();

    let mut cfg_guard = state.config.lock().unwrap();
    let old_cfg = cfg_guard.clone();
    // UI does not know this field; keep the auto-remembered path if it sent none.
    if new_cfg.ytm_exe_path.is_empty() {
        new_cfg.ytm_exe_path = old_cfg.ytm_exe_path.clone();
    }
    let was_paused = state.hotkeys_paused.swap(false, Ordering::SeqCst);
    let restore_old = || {
        let _ = register_all_hotkeys(
            &app,
            &old_cfg,
            &state.config,
            &state.res_dirty,
            &state.ytm_overlay,
        );
    };

    if new_cfg.hotkey.is_empty() {
        if was_paused {
            restore_old();
        }
        return Err("Hotkey chính không được để trống.".into());
    }
    let non_empty: Vec<String> = [
        new_cfg.hotkey.as_str(),
        new_cfg.overlay_hotkey.as_str(),
        new_cfg.ytm_hotkey.as_str(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .map(|s| s.to_ascii_lowercase())
    .collect();
    if (0..non_empty.len()).any(|i| non_empty[i + 1..].contains(&non_empty[i])) {
        if was_paused {
            restore_old();
        }
        return Err("Các phím tắt không được trùng nhau.".into());
    }

    let hotkeys_changed = old_cfg.hotkey != new_cfg.hotkey
        || old_cfg.overlay_hotkey != new_cfg.overlay_hotkey
        || old_cfg.ytm_hotkey != new_cfg.ytm_hotkey;

    if hotkeys_changed || was_paused {
        if let Err(e) = register_all_hotkeys(
            &app,
            &new_cfg,
            &state.config,
            &state.res_dirty,
            &state.ytm_overlay,
        ) {
            restore_old();
            return Err(e);
        }
    }

    if let Err(e) = save_config(&new_cfg) {
        if hotkeys_changed {
            restore_old();
        }
        return Err(e);
    }
    *cfg_guard = new_cfg.clone();
    drop(cfg_guard);
    if hotkeys_changed {
        if let Some(items) = state.tray_items.get() {
            let _ = items.match_item.set_text(format!("Toggle Match / Native ({})", new_cfg.hotkey));
            let _ = items.overlay_item.set_text(format!("Quick Overlay ({})", new_cfg.overlay_hotkey));
            let _ = items.ytm_item.set_text(format!("Full ytm-rs Overlay ({})", new_cfg.ytm_hotkey));
        }
    }
    let _ = app.emit("vasr://config", new_cfg.clone());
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
    apply_profile_internal(&app, &cfg, &state.res_dirty, &profile)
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
    let handled_by_smtc = matches!(action.as_str(), "play_pause" | "next" | "prev")
        && smtc::control_session(&action).unwrap_or(false);
    let msg = if handled_by_smtc {
        let label = match action.as_str() {
            "play_pause" => "Play / Pause",
            "next" => "Next Track",
            "prev" => "Previous Track",
            _ => &action,
        };
        format!("Media (SMTC): {label}")
    } else {
        media::dispatch_media(&action)?
    };
    show_osd(
        &app,
        "VASR // MEDIA",
        "ACTION",
        &msg.replace("Media (SMTC): ", "").replace("Media: ", ""),
        "#00e5ff",
    );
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

#[tauri::command]
fn toggle_ytm_overlay_cmd(app: AppHandle, state: State<'_, AppState>) {
    toggle_ytm_window(&app, &state.ytm_overlay);
}

#[tauri::command]
async fn voice_swap_status(state: State<'_, AppState>) -> Result<VoiceSwapStatus, String> {
    let paks = state.config.lock().unwrap().valorant_paks_dir.clone();
    tokio::task::spawn_blocking(move || voice_swap::get_status(&paks))
        .await
        .map_err(|e| format!("Voice swap task failed: {e}"))
}

#[tauri::command]
async fn voice_swap_backup_en(
    app: AppHandle,
    state: State<'_, AppState>,
    text_locale: Option<String>,
) -> Result<VoiceSwapStatus, String> {
    let paks = state.config.lock().unwrap().valorant_paks_dir.clone();
    let loc = text_locale.unwrap_or_else(|| "en_US".into());
    let loc_log = loc.clone();
    let st = tokio::task::spawn_blocking(move || voice_swap::backup_text(&paks, &loc))
        .await
        .map_err(|e| format!("Backup task failed: {e}"))??;
    emit_log(&app, "ok", format!("[VOICE] Đã backup gói Text {loc_log}."));
    Ok(st)
}

#[tauri::command]
async fn voice_swap_apply(
    app: AppHandle,
    state: State<'_, AppState>,
    locale: String,
    text_locale: Option<String>,
) -> Result<VoiceSwapStatus, String> {
    let paks = state.config.lock().unwrap().valorant_paks_dir.clone();
    let text_loc = text_locale.unwrap_or_else(|| "en_US".into());
    let loc_log = locale.clone();
    let text_log = text_loc.clone();
    let st = tokio::task::spawn_blocking(move || voice_swap::apply_swap(&paks, &locale, &text_loc))
        .await
        .map_err(|e| format!("Apply swap task failed: {e}"))??;
    emit_log(&app, "ok", format!("[VOICE] Đã bật Voice {loc_log} + Text {text_log}."));
    Ok(st)
}

#[tauri::command]
async fn voice_swap_restore(
    app: AppHandle,
    state: State<'_, AppState>,
    locale: Option<String>,
) -> Result<VoiceSwapStatus, String> {
    let paks = state.config.lock().unwrap().valorant_paks_dir.clone();
    let st = tokio::task::spawn_blocking(move || {
        voice_swap::restore_original(&paks, locale.as_deref())
    })
    .await
    .map_err(|e| format!("Restore task failed: {e}"))??;
    emit_log(&app, "info", "[VOICE] Đã khôi phục file text gốc của VALORANT.");
    Ok(st)
}

#[tauri::command]
async fn vng_logo_remove(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<VoiceSwapStatus, String> {
    let paks = state.config.lock().unwrap().valorant_paks_dir.clone();
    let st = tokio::task::spawn_blocking(move || voice_swap::remove_vng_logo(&paks))
        .await
        .map_err(|e| format!("Remove VNGLogo task failed: {e}"))??;
    emit_log(&app, "ok", "[VNG] Đã backup & xóa 4 file VNGLogo-WindowsClient.* (xóa logo VNG / bật máu cam).");
    Ok(st)
}

#[tauri::command]
async fn vng_logo_restore(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<VoiceSwapStatus, String> {
    let paks = state.config.lock().unwrap().valorant_paks_dir.clone();
    let st = tokio::task::spawn_blocking(move || voice_swap::restore_vng_logo(&paks))
        .await
        .map_err(|e| format!("Restore VNGLogo task failed: {e}"))??;
    emit_log(&app, "info", "[VNG] Đã khôi phục lại 4 file VNGLogo-WindowsClient.* gốc.");
    Ok(st)
}

#[tauri::command]
async fn zh_cn_unlock(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<VoiceSwapStatus, String> {
    let paks = state.config.lock().unwrap().valorant_paks_dir.clone();
    let st = tokio::task::spawn_blocking(move || voice_swap::unlock_zh_cn(&paks))
        .await
        .map_err(|e| format!("Unlock zh_CN task failed: {e}"))??;
    emit_log(&app, "ok", "[VOICE] Đã mở khóa zh_CN trong product_settings.yaml (Read-only). Mở Riot Client để tải gói tiếng Trung.");
    Ok(st)
}

#[tauri::command]
async fn zh_cn_restore(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<VoiceSwapStatus, String> {
    let paks = state.config.lock().unwrap().valorant_paks_dir.clone();
    let st = tokio::task::spawn_blocking(move || voice_swap::restore_product_settings(&paks))
        .await
        .map_err(|e| format!("Restore YAML task failed: {e}"))??;
    emit_log(&app, "info", "[VOICE] Đã khôi phục product_settings.yaml gốc (bỏ Read-only).");
    Ok(st)
}

fn position_music_window(win: &tauri::WebviewWindow, corner: &str) {
    let Ok(Some(mon)) = win.current_monitor() else { return };
    let pos = mon.position();
    let size = mon.size();
    let (w, h) = win
        .outer_size()
        .map(|s| (s.width as i32, s.height as i32))
        .unwrap_or((324, 86));
    let sw = size.width as i32;
    let sh = size.height as i32;
    let (dx, dy) = match corner {
        "top-left" => (24, 24),
        "bottom-left" => (24, (sh - h - 72).max(24)),
        "bottom-right" => ((sw - w - 24).max(16), (sh - h - 72).max(24)),
        _ => ((sw - w - 24).max(16), 132), // top-right below OSD/killfeed
    };
    let _ = win.set_position(PhysicalPosition::new(pos.x + dx, pos.y + dy));
}

fn spawn_smtc_loop(
    app: AppHandle,
    cfg_lock: Arc<Mutex<VasrConfig>>,
    val_pid_shared: Arc<AtomicU32>,
    in_match: Arc<AtomicBool>,
) {
    tauri::async_runtime::spawn(async move {
        let mut cached_key = (String::new(), String::new());
        let mut cached_cover: Option<String> = None;
        let mut last_corner = String::new();
        let mut was_visible = false;
        let mut last_track_sig = String::new();
        let mut popup_until: Option<Instant> = None;
        let mut tick: u64 = 0;
        let mut last_now = smtc::NowPlaying::default();

        loop {
            let (enabled, corner, mode) = {
                let c = cfg_lock.lock().unwrap();
                (c.music_overlay, c.music_corner.clone(), c.music_mode.clone())
            };

            // Poll SMTC every ~800ms (every 2nd tick); check foreground game every 400ms for instant Alt-Tab hide
            if tick.is_multiple_of(2) {
                let (now, next_key, next_cover) = tokio::task::spawn_blocking(move || {
                    let mut k = cached_key;
                    let mut cov = cached_cover;
                    let np = smtc::poll_now_playing(&mut k, &mut cov);
                    (np, k, cov)
                })
                .await
                .unwrap_or_else(|_| {
                    (
                        smtc::NowPlaying::default(),
                        (String::new(), String::new()),
                        None,
                    )
                });
                cached_key = next_key;
                cached_cover = next_cover;

                let sig = format!("{}|{}|{}", now.title, now.artist, now.playing);
                if now.active && sig != last_track_sig {
                    last_track_sig = sig;
                    popup_until = Some(Instant::now() + Duration::from_secs(5));
                }
                last_now = now;
                let _ = app.emit("vasr://music", &last_now);
            }
            tick = tick.wrapping_add(1);

            let vpid_raw = val_pid_shared.load(Ordering::Relaxed);
            let vpid = if vpid_raw > 0 { Some(vpid_raw) } else { None };

            if let Some(win) = app.get_webview_window("music") {
                let mode_allows = match mode.as_str() {
                    "always" => true,
                    "popup" => popup_until.map(|t| Instant::now() < t).unwrap_or(false),
                    _ => color::is_game_foreground(vpid) && in_match.load(Ordering::Relaxed), // default: "ingame" (in-match only)
                };
                let should_show = enabled && last_now.active && mode_allows;
                if should_show {
                    let _ = win.set_ignore_cursor_events(true);
                    if !was_visible || last_corner != corner {
                        position_music_window(&win, &corner);
                        last_corner = corner;
                    }
                    if !was_visible {
                        let _ = win.show();
                        was_visible = true;
                    }
                } else if was_visible {
                    let _ = win.hide();
                    was_visible = false;
                }
            }

            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    });
}

fn spawn_watcher_loop(
    app: AppHandle,
    cfg_lock: Arc<Mutex<VasrConfig>>,
    color_lock: Arc<Mutex<DesktopColorEngine>>,
    val_pid_shared: Arc<AtomicU32>,
    in_match: Arc<AtomicBool>,
    res_dirty: Arc<AtomicBool>,
) {
    tauri::async_runtime::spawn(async move {
        let mut sys = System::new_all();
        let cpu_threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(8);
        let ram_gb = (sys.total_memory() as f64 / (1024.0 * 1024.0 * 1024.0) * 10.0).round() / 10.0;

        let mut prev_pid: Option<u32> = None;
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
                    let is_new_proc = prev_pid != Some(pid)
                        || (started_at != 0 && started_at != prev_start);
                    if is_new_proc {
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
                            let _ = apply_profile_internal(&app, &cfg, &res_dirty, target_profile);
                            last_state = Some(st.clone());
                        }
                    }
                    prev_pid = Some(pid);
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
                    if prev_pid.is_some() {
                        emit_log(&app, "warn", "[WATCHER] VALORANT đã đóng → Khôi phục Native Desktop.");
                        let _ = apply_profile_internal(&app, &cfg, &res_dirty, "NATIVE_DESKTOP");
                        prev_pid = None;
                        prev_start = 0;
                        last_state = None;
                    }
                    (false, None, "OFFLINE".into())
                }
            };

            val_pid_shared.store(pid.unwrap_or(0), Ordering::Relaxed);
            in_match.store(last_state == Some(GameState::InGame), Ordering::Relaxed);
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
    let ytm_state = Arc::new(YtmOverlayState::new());
    let res_dirty = Arc::new(AtomicBool::new(false));
    let tray_items = Arc::new(OnceLock::new());
    let setup_cfg = initial_cfg.clone();
    let setup_color = color_engine.clone();
    let setup_ytm = ytm_state.clone();
    let setup_res_dirty = res_dirty.clone();
    let setup_tray_items = tray_items.clone();
    let exit_cfg = initial_cfg.clone();
    let exit_color = color_engine.clone();
    let exit_instalock = instalock_state.clone();
    let exit_ytm = ytm_state.clone();
    let exit_res_dirty = res_dirty.clone();

    let app = tauri::Builder::default()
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
            ytm_overlay: ytm_state,
            res_dirty,
            hotkeys_paused: Arc::new(AtomicBool::new(false)),
            tray_items,
        })
        .setup(move |app| {
            let handle = app.handle().clone();

            // Register initial global hotkeys (Match/Native + Quick Overlay + Full ytm-rs Overlay)
            let (hk, ov_hk, ytm_hk) = {
                let c = setup_cfg.lock().unwrap();
                (c.hotkey.clone(), c.overlay_hotkey.clone(), c.ytm_hotkey.clone())
            };
            if let Err(e) = register_match_hotkey(&handle, &hk, setup_cfg.clone(), setup_res_dirty.clone()) {
                emit_log(&handle, "warn", format!("[HOTKEY] {e}"));
            }
            if let Err(e) = register_overlay_hotkey(&handle, &ov_hk) {
                emit_log(&handle, "warn", format!("[HOTKEY] {e}"));
            }
            if let Err(e) = register_ytm_hotkey(&handle, &ytm_hk, setup_ytm.clone()) {
                emit_log(&handle, "warn", format!("[HOTKEY] {e}"));
            }

            // Ensure OSD and Music HUD are strictly click-through
            if let Some(osd) = app.get_webview_window("osd") {
                let _ = osd.set_ignore_cursor_events(true);
            }
            if let Some(music_win) = app.get_webview_window("music") {
                let _ = music_win.set_ignore_cursor_events(true);
            }

            // System Tray
            let open_i = MenuItem::with_id(app, "open", "Open VASR", true, None::<&str>)?;
            let overlay_i = MenuItem::with_id(app, "overlay", format!("Quick Overlay ({ov_hk})"), true, None::<&str>)?;
            let ytm_i = MenuItem::with_id(app, "ytm_toggle", format!("Full ytm-rs Overlay ({ytm_hk})"), true, None::<&str>)?;
            let music_i = MenuItem::with_id(app, "music_toggle", "Mini Music HUD ON / OFF", true, None::<&str>)?;
            let toggle_i = MenuItem::with_id(app, "toggle", format!("Toggle Match / Native ({hk})"), true, None::<&str>)?;
            let _ = setup_tray_items.set(TrayHotkeyItems {
                match_item: toggle_i.clone(),
                overlay_item: overlay_i.clone(),
                ytm_item: ytm_i.clone(),
            });
            let native_i = MenuItem::with_id(app, "native", "Return Native", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "Exit VASR", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_i, &overlay_i, &ytm_i, &music_i, &toggle_i, &native_i, &quit_i])?;

            let tray_cfg = setup_cfg.clone();
            let tray_ytm = setup_ytm.clone();
            let tray_res_dirty = setup_res_dirty.clone();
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
                    "ytm_toggle" => toggle_ytm_window(app, &tray_ytm),
                    "music_toggle" => {
                        let mut c = tray_cfg.lock().unwrap();
                        c.music_overlay = !c.music_overlay;
                        let enabled = c.music_overlay;
                        let _ = save_config(&c);
                        let snapshot = c.clone();
                        drop(c);
                        let _ = app.emit("vasr://config", snapshot);
                        show_osd(app, "VASR // MUSIC HUD", "YTM-RS OVERLAY", if enabled { "ON" } else { "OFF" }, "#00e5ff");
                    }
                    "toggle" => toggle_match_native(app, &tray_cfg, &tray_res_dirty),
                    "native" => {
                        let c = tray_cfg.lock().unwrap().clone();
                        let _ = apply_profile_internal(app, &c, &tray_res_dirty, "NATIVE_DESKTOP");
                    }
                    "quit" => {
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
                            let _ = w.unminimize();
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                })
                .build(app)?;

            let shared_val_pid = Arc::new(AtomicU32::new(0));
            let shared_in_match = Arc::new(AtomicBool::new(false));
            spawn_watcher_loop(
                handle.clone(),
                setup_cfg.clone(),
                setup_color,
                shared_val_pid.clone(),
                shared_in_match.clone(),
                setup_res_dirty,
            );
            spawn_smtc_loop(handle, setup_cfg, shared_val_pid, shared_in_match);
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
            set_hotkeys_paused,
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
            toggle_ytm_overlay_cmd,
            voice_swap_status,
            voice_swap_backup_en,
            voice_swap_apply,
            voice_swap_restore,
            vng_logo_remove,
            vng_logo_restore,
            zh_cn_unlock,
            zh_cn_restore,
        ])
        .build(tauri::generate_context!())
        .expect("error while building VASR Tauri application");

    app.run(move |_app, event| {
        if let RunEvent::Exit = event {
            exit_instalock.stop();
            exit_ytm.restore();
            exit_color.lock().unwrap().close();
            if exit_res_dirty.swap(false, Ordering::SeqCst) {
                let native = exit_cfg.lock().unwrap().native_desktop.clone();
                if let Ok((w, h)) = display::parse_resolution(&native) {
                    let _ = display::set_windows_resolution(w, h, true);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;
    use tauri_plugin_global_shortcut::Shortcut;

    #[test]
    fn code_to_tauri_key_all_supported_by_shortcut_parser() {
        let mut keys: Vec<String> = Vec::new();
        for c in 'A'..='Z' {
            keys.push(c.to_string());
        }
        for d in '0'..='9' {
            keys.push(d.to_string());
        }
        for f in 1..=24 {
            keys.push(format!("F{f}"));
        }
        let direct = [
            "Space", "Tab", "Enter", "Backspace", "Delete", "Insert",
            "Home", "End", "PageUp", "PageDown",
            "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight",
            "Backquote", "Minus", "Equal", "BracketLeft", "BracketRight",
            "Backslash", "Semicolon", "Quote", "Comma", "Period", "Slash",
            "PrintScreen", "Pause", "ScrollLock", "CapsLock", "NumLock",
            "Numpad0", "Numpad1", "Numpad2", "Numpad3", "Numpad4",
            "Numpad5", "Numpad6", "Numpad7", "Numpad8", "Numpad9",
            "NumpadAdd", "NumpadSubtract", "NumpadMultiply", "NumpadDivide",
            "NumpadDecimal", "NumpadEnter",
        ];
        keys.extend(direct.into_iter().map(String::from));

        let mut failed = Vec::new();
        for k in &keys {
            if Shortcut::from_str(k).is_err() {
                failed.push(k.clone());
            }
            let combo = format!("Ctrl+Shift+Alt+Super+{k}");
            if Shortcut::from_str(&combo).is_err() {
                failed.push(combo);
            }
        }
        assert!(failed.is_empty(), "Unsupported shortcut strings: {failed:?}");
    }
}
