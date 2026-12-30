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

fn allow_bg_path(app: &AppHandle, bg_path: &str) {
    let trimmed = bg_path.trim();
    if trimmed.is_empty() {
        return;
    }
    let p = std::path::Path::new(trimmed);
    if !p.is_file() {
        return;
    }
    let scope = app.asset_protocol_scope();
    let _ = scope.allow_file(p);
    if let Some(parent) = p.parent() {
        let _ = scope.allow_directory(parent, false);
    }
}

#[tauri::command]
fn get_config(app: AppHandle, state: State<'_, AppState>) -> VasrConfig {
    let cfg = state.config.lock().unwrap().clone();
    allow_bg_path(&app, &cfg.bg_path);
    cfg
}

#[tauri::command]
fn update_config(
    app: AppHandle,
    state: State<'_, AppState>,
    mut new_cfg: VasrConfig,
) -> Result<VasrConfig, String> {
    new_cfg.hotkey = new_cfg.hotkey.trim().to_string();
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

    new_cfg.bg_dim = new_cfg.bg_dim.min(95);
    new_cfg.bg_blur = new_cfg.bg_blur.min(16);
    allow_bg_path(&app, &new_cfg.bg_path);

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
            let _ = items.ytm_item.set_text(format!("Full ytm-rs Overlay ({})", new_cfg.ytm_hotkey));
        }
    }
    let _ = app.emit("vasr://config", new_cfg.clone());
    emit_log(&app, "info", "Đã lưu cấu hình VASR.");
    Ok(new_cfg)
}

#[cfg(windows)]
fn open_bg_file_dialog() -> Option<String> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let filter: Vec<u16> = "Media (*.png;*.jpg;*.jpeg;*.webp;*.gif;*.mp4;*.webm)\0*.png;*.jpg;*.jpeg;*.webp;*.gif;*.mp4;*.webm\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<u16> = "Chọn ảnh / GIF / video nền cho VASR\0"
        .encode_utf16()
        .collect();
    let mut file_buf = vec![0u16; 4096];

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    let ok = unsafe { GetOpenFileNameW(&mut ofn) }.as_bool();
    if !ok {
        return None;
    }
    let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    let path = String::from_utf16_lossy(&file_buf[..end]);
    if path.is_empty() { None } else { Some(path) }
}

#[cfg(not(windows))]
fn open_bg_file_dialog() -> Option<String> {
    None
}

#[tauri::command]
async fn pick_background_file(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<VasrConfig>, String> {
    let picked = tokio::task::spawn_blocking(open_bg_file_dialog)
        .await
        .map_err(|e| format!("Dialog task failed: {e}"))?;
    let Some(path) = picked else {
        return Ok(None);
    };
    let p = std::path::Path::new(&path);
    if !p.is_file() {
        return Err("File không tồn tại.".into());
    }
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "mp4" | "webm") {
        return Err("Định dạng không hỗ trợ (chỉ nhận png, jpg, webp, gif, mp4, webm).".into());
    }
    allow_bg_path(&app, &path);

    let updated = {
        let mut cfg = state.config.lock().unwrap();
        cfg.bg_path = path.clone();
        save_config(&cfg)?;
        cfg.clone()
    };
    let _ = app.emit("vasr://config", updated.clone());
    emit_log(&app, "ok", format!("[BG] Đã đặt nền: {}", p.file_name().and_then(|n| n.to_str()).unwrap_or(&path)));
    Ok(Some(updated))
}

#[derive(Debug, Clone, Serialize)]
struct WorkshopItem {
    id: String,
    title: String,
    kind: String,
    file_path: String,
    preview_path: String,
}

fn is_supported_bg_ext(path: &std::path::Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "mp4" | "webm")
}

fn parse_steam_library_paths(vdf: &str) -> Vec<std::path::PathBuf> {
    let Ok(re) = regex::Regex::new(r#""path"\s+"([^"]+)""#) else {
        return Vec::new();
    };
    re.captures_iter(vdf)
        .filter_map(|cap| cap.get(1).map(|m| m.as_str().replace("\\\\", "\\")))
        .map(std::path::PathBuf::from)
        .collect()
}

fn find_workshop_431960_dirs() -> Vec<std::path::PathBuf> {
    let mut roots: Vec<std::path::PathBuf> = vec![
        std::path::PathBuf::from(r"C:\Program Files (x86)\Steam"),
        std::path::PathBuf::from(r"C:\Program Files\Steam"),
        std::path::PathBuf::from(r"D:\Steam"),
        std::path::PathBuf::from(r"D:\SteamLibrary"),
        std::path::PathBuf::from(r"E:\Steam"),
        std::path::PathBuf::from(r"E:\SteamLibrary"),
    ];

    let mut extra = Vec::new();
    for root in &roots {
        let vdf_path = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = std::fs::read_to_string(&vdf_path) {
            extra.extend(parse_steam_library_paths(&text));
        }
    }
    roots.extend(extra);

    let mut dirs = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for root in roots {
        let candidate = root.join("steamapps").join("workshop").join("content").join("431960");
        if candidate.is_dir() {
            let key = candidate.to_string_lossy().to_ascii_lowercase();
            if seen.insert(key) {
                dirs.push(candidate);
            }
        }
    }
    dirs
}

fn parse_workshop_project(item_dir: &std::path::Path, json_str: &str) -> Option<WorkshopItem> {
    let v: serde_json::Value = serde_json::from_str(json_str).ok()?;
    let id = item_dir.file_name()?.to_string_lossy().to_string();
    let title = v
        .get("title")
        .and_then(|t| t.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&id)
        .to_string();
    let wp_type = v
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let preview_path = v
        .get("preview")
        .and_then(|f| f.as_str())
        .map(|rel| item_dir.join(rel))
        .filter(|p| p.is_file())
        .or_else(|| {
            ["preview.jpg", "preview.png", "preview.gif", "preview.webp"]
                .iter()
                .map(|name| item_dir.join(name))
                .find(|p| p.is_file())
        })
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    if let Some(file_rel) = v.get("file").and_then(|f| f.as_str()) {
        let full = item_dir.join(file_rel);
        if full.is_file() && is_supported_bg_ext(&full) {
            let ext = full
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let kind = if ext == "mp4" || ext == "webm" || wp_type == "video" {
                "VIDEO"
            } else {
                "IMAGE"
            };
            return Some(WorkshopItem {
                id,
                title,
                kind: kind.into(),
                file_path: full.to_string_lossy().to_string(),
                preview_path,
            });
        }
    }

    // Scene wallpapers use proprietary scene.pkg; fall back to preview image/gif so they remain selectable.
    if !preview_path.is_empty() {
        let prev = std::path::Path::new(&preview_path);
        if prev.is_file() && is_supported_bg_ext(prev) {
            let is_gif = prev
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.eq_ignore_ascii_case("gif"))
                .unwrap_or(false);
            return Some(WorkshopItem {
                id,
                title,
                kind: if is_gif { "GIF" } else { "IMAGE" }.into(),
                file_path: preview_path.clone(),
                preview_path,
            });
        }
    }
    None
}

#[tauri::command]
async fn scan_wallpaper_workshop(app: AppHandle) -> Result<Vec<WorkshopItem>, String> {
    let (dirs, items) = tokio::task::spawn_blocking(|| {
        let dirs = find_workshop_431960_dirs();
        let mut items = Vec::new();
        for base in &dirs {
            let Ok(entries) = std::fs::read_dir(base) else { continue };
            for entry in entries.flatten() {
                let dir = entry.path();
                if !dir.is_dir() {
                    continue;
                }
                let proj = dir.join("project.json");
                if let Ok(content) = std::fs::read_to_string(&proj) {
                    if let Some(item) = parse_workshop_project(&dir, &content) {
                        items.push(item);
                    }
                }
            }
        }
        items.sort_by(|a, b| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()));
        (dirs, items)
    })
    .await
    .map_err(|e| format!("Workshop scan failed: {e}"))?;

    for base in dirs {
        let _ = app.asset_protocol_scope().allow_directory(&base, true);
    }
    Ok(items)
}

#[tauri::command]
fn set_background_path(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<VasrConfig, String> {
    let trimmed = path.trim().to_string();
    if !trimmed.is_empty() {
        let p = std::path::Path::new(&trimmed);
        if !p.is_file() {
            return Err("File không tồn tại.".into());
        }
        if !is_supported_bg_ext(p) {
            return Err("Định dạng không hỗ trợ (chỉ nhận png, jpg, webp, gif, mp4, webm).".into());
        }
        allow_bg_path(&app, &trimmed);
    }
    let updated = {
        let mut cfg = state.config.lock().unwrap();
        cfg.bg_path = trimmed.clone();
        save_config(&cfg)?;
        cfg.clone()
    };
    let _ = app.emit("vasr://config", updated.clone());
    if !trimmed.is_empty() {
        let name = std::path::Path::new(&trimmed)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&trimmed);
        emit_log(&app, "ok", format!("[BG] Đã đặt nền Workshop: {name}"));
    }
    Ok(updated)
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
    emit_log(&app, "ok", "[VOICE] Đã mở khóa zh_CN (Read-only + Deny Write). Mở Riot Client → bấm Repair (1 lần) để tải gói tiếng Trung.");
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
    emit_log(&app, "info", "[VOICE] Đã khôi phục product_settings.yaml gốc (gỡ Read-only & Deny Write).");
    Ok(st)
}

fn spawn_vng_bypass_loop(
    app: AppHandle,
    cfg_lock: Arc<Mutex<VasrConfig>>,
    vng_bypass_active: Arc<AtomicBool>,
) {
    tauri::async_runtime::spawn(async move {
        let mut sys = System::new();
        sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        let (init_ux, _, init_val) = voice_swap::detect_riot_vng_processes(&sys);
        let mut saw_riot_ux = init_ux;
        let mut prev_val_any = init_val;
        let mut saw_val_running = false;
        let mut session_failed = init_val;
        let mut removed_at: Option<std::time::Instant> = None;

        loop {
            let (enabled, paks_dir) = {
                let c = cfg_lock.lock().unwrap();
                (c.auto_vng_bypass, c.valorant_paks_dir.clone())
            };
            let active = vng_bypass_active.load(Ordering::SeqCst);

            if !enabled && !active {
                saw_riot_ux = false;
                prev_val_any = false;
                saw_val_running = false;
                session_failed = false;
                removed_at = None;
                tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
                continue;
            }

            sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
            let (riot_ux, riot_services, val_any) = voice_swap::detect_riot_vng_processes(&sys);

            if !val_any && !active {
                session_failed = false;
            }

            if !active {
                if enabled
                    && !session_failed
                    && voice_swap::should_trigger_vng_remove(
                        saw_riot_ux,
                        riot_ux,
                        riot_services,
                        prev_val_any,
                        val_any,
                    )
                {
                    let paks_clone = paks_dir.clone();
                    match tokio::task::spawn_blocking(move || {
                        voice_swap::remove_vng_logo_if_present(&paks_clone)
                    })
                    .await
                    {
                        Ok(Ok(n)) if n > 0 => {
                            vng_bypass_active.store(true, Ordering::SeqCst);
                            saw_val_running = val_any;
                            removed_at = Some(std::time::Instant::now());
                            emit_log(
                                &app,
                                "ok",
                                format!("[VNG] Đã tự xóa {n} file VNGLogo đúng lúc vào game (sẽ tự khôi phục khi tắt game)."),
                            );
                            show_osd(&app, "VASR // VNG BYPASS", "VNG LOGO", "REMOVED", "#10b981");
                            let _ = app.emit("vasr://voice_swap_refresh", ());
                        }
                        Ok(Err(err)) => {
                            session_failed = true;
                            emit_log(
                                &app,
                                "warn",
                                format!("[VNG] Bỏ qua phiên này (file đang bị game khóa): {err}"),
                            );
                        }
                        _ => {}
                    }
                }
                saw_riot_ux = riot_ux;
                prev_val_any = val_any;
            } else {
                if val_any {
                    saw_val_running = true;
                }
                let timed_out = removed_at
                    .map(|t| t.elapsed() >= std::time::Duration::from_secs(45))
                    .unwrap_or(true);
                if !val_any && (saw_val_running || timed_out) {
                    let paks_clone = paks_dir.clone();
                    if let Ok(Ok(n)) = tokio::task::spawn_blocking(move || {
                        voice_swap::restore_vng_logo_if_backed_up(&paks_clone)
                    })
                    .await
                    {
                        if n > 0 {
                            emit_log(
                                &app,
                                "info",
                                format!("[VNG] VALORANT đã đóng → Tự khôi phục {n} file VNGLogo (tránh Repair lần sau)."),
                            );
                        }
                    }
                    vng_bypass_active.store(false, Ordering::SeqCst);
                    saw_val_running = false;
                    session_failed = false;
                    saw_riot_ux = riot_ux;
                    prev_val_any = val_any;
                    removed_at = None;
                    let _ = app.emit("vasr://voice_swap_refresh", ());
                }
            }

            let delay_ms = if !vng_bypass_active.load(Ordering::SeqCst)
                && !session_failed
                && !val_any
                && (riot_ux || riot_services)
            {
                150
            } else {
                1500
            };
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        }
    });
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
        let mut sys = System::new();
        sys.refresh_memory();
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
    let vng_bypass_active = Arc::new(AtomicBool::new(false));
    let tray_items = Arc::new(OnceLock::new());
    let setup_cfg = initial_cfg.clone();
    let setup_color = color_engine.clone();
    let setup_ytm = ytm_state.clone();
    let setup_res_dirty = res_dirty.clone();
    let setup_vng_bypass = vng_bypass_active.clone();
    let setup_tray_items = tray_items.clone();
    let exit_cfg = initial_cfg.clone();
    let exit_color = color_engine.clone();
    let exit_instalock = instalock_state.clone();
    let exit_ytm = ytm_state.clone();
    let exit_res_dirty = res_dirty.clone();
    let exit_vng_bypass = vng_bypass_active.clone();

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

            // Register initial global hotkeys (Match/Native + Full ytm-rs Overlay)
            let (hk, ytm_hk, bg_path) = {
                let c = setup_cfg.lock().unwrap();
                (c.hotkey.clone(), c.ytm_hotkey.clone(), c.bg_path.clone())
            };
            allow_bg_path(&handle, &bg_path);
            if let Err(e) = register_match_hotkey(&handle, &hk, setup_cfg.clone(), setup_res_dirty.clone()) {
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
            let ytm_i = MenuItem::with_id(app, "ytm_toggle", format!("Full ytm-rs Overlay ({ytm_hk})"), true, None::<&str>)?;
            let music_i = MenuItem::with_id(app, "music_toggle", "Mini Music HUD ON / OFF", true, None::<&str>)?;
            let toggle_i = MenuItem::with_id(app, "toggle", format!("Toggle Match / Native ({hk})"), true, None::<&str>)?;
            let _ = setup_tray_items.set(TrayHotkeyItems {
                match_item: toggle_i.clone(),
                ytm_item: ytm_i.clone(),
            });
            let native_i = MenuItem::with_id(app, "native", "Return Native", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "Exit VASR", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_i, &ytm_i, &music_i, &toggle_i, &native_i, &quit_i])?;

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
                            let _ = w.emit("vasr://window_hidden", false);
                            let _ = w.emit("vasr://window_active", true);
                        }
                    }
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
                            let _ = w.emit("vasr://window_hidden", false);
                            let _ = w.emit("vasr://window_active", true);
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
            spawn_vng_bypass_loop(handle.clone(), setup_cfg.clone(), setup_vng_bypass);
            spawn_smtc_loop(handle, setup_cfg, shared_val_pid, shared_in_match);
            Ok(())
        })
        .on_window_event(|window, event| {
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    let _ = window.hide();
                    if window.label() == "main" {
                        let _ = window.emit("vasr://window_hidden", true);
                        let _ = window.emit("vasr://window_active", false);
                        #[cfg(windows)]
                        unsafe {
                            use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
                            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
                        }
                    }
                    api.prevent_close();
                }
                WindowEvent::Focused(focused) if window.label() == "main" => {
                    let _ = window.emit("vasr://window_active", *focused);
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            update_config,
            pick_background_file,
            scan_wallpaper_workshop,
            set_background_path,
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
            if exit_vng_bypass.swap(false, Ordering::SeqCst) {
                let paks = exit_cfg.lock().unwrap().valorant_paks_dir.clone();
                let _ = voice_swap::restore_vng_logo_if_backed_up(&paks);
            }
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
    use super::{parse_steam_library_paths, parse_workshop_project};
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

    #[test]
    fn steam_vdf_and_workshop_project_parsing() {
        let vdf = r#"
        "libraryfolders" {
            "0" { "path" "C:\\Program Files (x86)\\Steam" }
            "1" { "path" "D:\\SteamLibrary" }
        }
        "#;
        let libs = parse_steam_library_paths(vdf);
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[1], std::path::PathBuf::from(r"D:\SteamLibrary"));

        let tmp = std::env::temp_dir().join("vasr_ws_test_431960");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("loop.mp4"), b"fake").unwrap();
        let vid = parse_workshop_project(&tmp, r#"{"title":"Cyber 2K","type":"video","file":"loop.mp4"}"#).unwrap();
        assert_eq!(vid.kind, "VIDEO");
        assert_eq!(vid.title, "Cyber 2K");

        std::fs::write(tmp.join("preview.gif"), b"GIF89a").unwrap();
        let scene = parse_workshop_project(&tmp, r#"{"title":"Scene FX","type":"scene","file":"scene.pkg","preview":"preview.gif"}"#).unwrap();
        assert_eq!(scene.kind, "GIF");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
