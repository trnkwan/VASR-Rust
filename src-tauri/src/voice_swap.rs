use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use sysinfo::System;

use crate::config::app_data_dir;
use crate::watcher::find_valorant_process;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct SwapStateFile {
    active_locale: Option<String>,
    #[serde(default)]
    text_locale: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LocaleOption {
    pub code: String,
    pub label: String,
    pub has_voice: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct VoiceSwapStatus {
    pub paks_dir: String,
    pub paks_found: bool,
    pub detected_locales: Vec<String>,
    pub supported_locales: Vec<LocaleOption>,
    pub backed_up_text_locales: Vec<String>,
    pub en_backup_ready: bool,
    pub en_backup_files: usize,
    pub active_locale: Option<String>,
    pub active_text_locale: Option<String>,
    pub vng_files_present: usize,
    pub vng_backup_files: usize,
    pub zh_cn_unlocked: bool,
    pub yaml_backup_ready: bool,
    pub message: String,
}

// (locale_code, display_name, has_agent_voice_dubbing)
// Note: vi_VN, th_TH, id_ID are text-only in VALORANT (they use English voice lines).
const RIOT_LOCALES: &[(&str, &str, bool)] = &[
    ("en_US", "English (US)", true),
    ("en_GB", "English (UK)", true),
    ("ja_JP", "Japanese (日本語)", true),
    ("ko_KR", "Korean (한국어)", true),
    ("zh_CN", "Chinese Simplified (简体中文)", true),
    ("zh_TW", "Chinese Traditional (繁體中文)", true),
    ("fr_FR", "French (Français)", true),
    ("de_DE", "German (Deutsch)", true),
    ("es_ES", "Spanish - Spain (Español)", true),
    ("es_MX", "Spanish - LATAM (Español)", true),
    ("pt_BR", "Portuguese - Brazil (Português)", true),
    ("it_IT", "Italian (Italiano)", true),
    ("ru_RU", "Russian (Русский)", true),
    ("tr_TR", "Turkish (Türkçe)", true),
    ("pl_PL", "Polish (Polski)", true),
    ("ar_AE", "Arabic (العربية)", true),
    ("vi_VN", "Vietnamese (Tiếng Việt - Text only)", false),
    ("th_TH", "Thai (ไทย - Text only)", false),
    ("id_ID", "Indonesian (Text only)", false),
];

fn swap_root() -> PathBuf {
    app_data_dir().join("voice_swap")
}

fn text_backup_dir(text_locale: &str) -> PathBuf {
    swap_root().join(format!("{text_locale}_text"))
}

fn orig_backup_dir(locale: &str) -> PathBuf {
    swap_root().join(format!("orig_{locale}_text"))
}

fn vng_backup_dir() -> PathBuf {
    swap_root().join("vng_logo_backup")
}

fn product_settings_path() -> PathBuf {
    PathBuf::from(r"C:\ProgramData\Riot Games\Metadata\valorant.live\valorant.live.product_settings.yaml")
}

fn product_settings_backup_path() -> PathBuf {
    swap_root().join("product_settings.yaml.bak")
}

fn ensure_riot_closed() -> Result<(), String> {
    ensure_valorant_closed()?;
    let mut sys = System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let riot_running = sys.processes().values().any(|p| {
        let name = p.name().to_string_lossy().to_ascii_lowercase();
        name == "riotclientservices.exe" || name == "riotclientux.exe"
    });
    if riot_running {
        return Err("Riot Client đang chạy — hãy thoát hẳn Riot Client (ở System Tray) trước khi chỉnh YAML.".into());
    }
    Ok(())
}

fn patch_product_settings_yaml(content: &str, locale: &str) -> String {
    let entry = format!("- \"{locale}\"");
    let has_entry = content.lines().any(|l| l.trim() == entry);
    let mut out = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed == "available_locales:" {
            out.push(line.to_string());
            if !has_entry {
                let indent = &line[..line.len() - line.trim_start().len()];
                out.push(format!("{indent}- \"{locale}\""));
            }
        } else if trimmed.starts_with("default_locale:") {
            let indent = &line[..line.len() - line.trim_start().len()];
            out.push(format!("{indent}default_locale: \"{locale}\""));
        } else if trimmed.starts_with("locale:") {
            let indent = &line[..line.len() - line.trim_start().len()];
            out.push(format!("{indent}locale: \"{locale}\""));
        } else {
            out.push(line.to_string());
        }
    }
    out.join("\r\n")
}

fn state_file_path() -> PathBuf {
    swap_root().join("state.json")
}

fn load_state() -> SwapStateFile {
    fs::read_to_string(state_file_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_state(st: &SwapStateFile) -> Result<(), String> {
    fs::create_dir_all(swap_root()).map_err(|e| format!("Không tạo được thư mục state: {e}"))?;
    let json = serde_json::to_string_pretty(st).map_err(|e| format!("Lỗi serialize state: {e}"))?;
    fs::write(state_file_path(), json).map_err(|e| format!("Không ghi được state: {e}"))
}

fn validate_locale(locale: &str) -> Result<&str, String> {
    let trimmed = locale.trim();
    // Accept all official Riot locales or any safe `xx_XX` / `xx_XXXX` code detected in Paks.
    let valid_shape = trimmed.len() >= 5
        && trimmed.len() <= 10
        && trimmed.contains('_')
        && trimmed.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if valid_shape {
        Ok(trimmed)
    } else {
        Err(format!("Mã ngôn ngữ không hợp lệ: '{locale}' (ví dụ: ja_JP, ko_KR, en_US, vi_VN)."))
    }
}

fn build_supported_locales(detected: &[String]) -> Vec<LocaleOption> {
    let mut out: Vec<LocaleOption> = RIOT_LOCALES
        .iter()
        .map(|(code, label, has_voice)| LocaleOption {
            code: (*code).to_string(),
            label: format!("{label} [{code}]"),
            has_voice: *has_voice,
        })
        .collect();
    for loc in detected {
        if !out.iter().any(|o| o.code == *loc) && validate_locale(loc).is_ok() {
            out.push(LocaleOption {
                code: loc.clone(),
                label: format!("Detected [{loc}]"),
                has_voice: true,
            });
        }
    }
    out
}

fn list_backed_up_text_locales() -> Vec<String> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(swap_root()) else {
        return out;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if let Some(loc) = name.strip_suffix("_text") {
                if !loc.starts_with("orig_") && validate_locale(loc).is_ok() {
                    let files = collect_prefix_files(&p, &format!("{loc}_Text-WindowsClient"));
                    if !files.is_empty() {
                        out.push(loc.to_string());
                    }
                }
            }
        }
    }
    out.sort();
    out
}

fn ensure_valorant_closed() -> Result<(), String> {
    let mut sys = System::new();
    if find_valorant_process(&mut sys).is_some() {
        return Err("VALORANT đang chạy — hãy đóng game trước khi Backup / Apply / Restore.".into());
    }
    Ok(())
}

/// Auto-detect VALORANT's `ShooterGame\Content\Paks` directory.
pub fn resolve_paks_dir(configured: &str) -> Option<PathBuf> {
    let trimmed = configured.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_dir() {
            return Some(p);
        }
    }

    // 1. Check RiotClientInstalls.json or common install roots across drives C..=G
    for drive in ['C', 'D', 'E', 'F', 'G'] {
        for rel in [
            "Riot Games\\VALORANT\\live\\ShooterGame\\Content\\Paks",
            "Games\\Riot Games\\VALORANT\\live\\ShooterGame\\Content\\Paks",
            "Program Files\\Riot Games\\VALORANT\\live\\ShooterGame\\Content\\Paks",
        ] {
            let candidate = PathBuf::from(format!("{drive}:\\{rel}"));
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }

    // 2. Parse Base Directory from ShooterGame.log as fallback
    let log_path = dirs::data_local_dir()?
        .join("VALORANT")
        .join("Saved")
        .join("Logs")
        .join("ShooterGame.log");
    if let Ok(content) = fs::read_to_string(log_path) {
        for line in content.lines().take(200) {
            if let Some(idx) = line.find("Base Directory:") {
                let raw = line[idx + "Base Directory:".len()..].trim();
                // .../ShooterGame/Binaries/Win64/ -> .../ShooterGame/Content/Paks
                let p = PathBuf::from(raw);
                if let Some(shooter_game) = p.parent().and_then(|x| x.parent()) {
                    let paks = shooter_game.join("Content").join("Paks");
                    if paks.is_dir() {
                        return Some(paks);
                    }
                }
            }
        }
    }

    None
}

/// Collect all files in `dir` matching `<prefix>.*` (e.g. `en_US_Text-WindowsClient.pak`, `.sig`, `.ucas`, `.utoc`).
fn collect_prefix_files(dir: &Path, prefix: &str) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    let dot_prefix = format!("{prefix}.");
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if let Some(ext) = name.strip_prefix(&dot_prefix) {
                if !ext.is_empty() {
                    out.push((ext.to_string(), path));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn detect_locales_in_paks(paks_dir: &Path) -> Vec<String> {
    let mut locales = BTreeSet::new();
    let Ok(entries) = fs::read_dir(paks_dir) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        if let Some(name) = entry.file_name().to_str() {
            if let Some(loc) = name.strip_suffix("_Audio-WindowsClient.pak")
                .or_else(|| name.strip_suffix("_Audio-WindowsClient.ucas"))
            {
                if !loc.is_empty() {
                    locales.insert(loc.to_string());
                }
            }
        }
    }
    locales.into_iter().collect()
}

pub fn get_status(configured_paks: &str) -> VoiceSwapStatus {
    let paks = resolve_paks_dir(configured_paks);
    let en_files = collect_prefix_files(&text_backup_dir("en_US"), "en_US_Text-WindowsClient");
    let backed_up = list_backed_up_text_locales();
    let vng_backup = collect_prefix_files(&vng_backup_dir(), "VNGLogo-WindowsClient");
    let yaml_content = fs::read_to_string(product_settings_path()).unwrap_or_default();
    let zh_cn_unlocked = yaml_content.contains("\"zh_CN\"");
    let yaml_backup_ready = product_settings_backup_path().is_file();
    let st = load_state();

    match paks {
        Some(dir) => {
            let locales = detect_locales_in_paks(&dir);
            let supported = build_supported_locales(&locales);
            let vng_present = collect_prefix_files(&dir, "VNGLogo-WindowsClient").len();
            let text_loc = st.text_locale.as_deref().unwrap_or("en_US");
            let msg = if let Some(ref active) = st.active_locale {
                format!("Đang bật: Voice {active} + Text {text_loc}.")
            } else if backed_up.is_empty() {
                "Chưa backup gói Text nào. Để game ở ngôn ngữ Text muốn giữ (vd: en_US) rồi bấm BACKUP TEXT.".into()
            } else {
                format!("Sẵn sàng (đã backup Text: {}).", backed_up.join(", "))
            };
            VoiceSwapStatus {
                paks_dir: dir.to_string_lossy().into_owned(),
                paks_found: true,
                detected_locales: locales,
                supported_locales: supported,
                backed_up_text_locales: backed_up,
                en_backup_ready: !en_files.is_empty(),
                en_backup_files: en_files.len(),
                active_locale: st.active_locale,
                active_text_locale: st.text_locale,
                vng_files_present: vng_present,
                vng_backup_files: vng_backup.len(),
                zh_cn_unlocked,
                yaml_backup_ready,
                message: msg,
            }
        }
        None => VoiceSwapStatus {
            paks_dir: configured_paks.trim().to_string(),
            paks_found: false,
            detected_locales: Vec::new(),
            supported_locales: build_supported_locales(&[]),
            backed_up_text_locales: backed_up,
            en_backup_ready: !en_files.is_empty(),
            en_backup_files: en_files.len(),
            active_locale: st.active_locale,
            active_text_locale: st.text_locale,
            vng_files_present: 0,
            vng_backup_files: vng_backup.len(),
            zh_cn_unlocked,
            yaml_backup_ready,
            message: "Không tự tìm thấy thư mục ShooterGame\\Content\\Paks. Hãy nhập đường dẫn thủ công.".into(),
        },
    }
}

pub fn backup_text(configured_paks: &str, text_locale: &str) -> Result<VoiceSwapStatus, String> {
    let text_locale = validate_locale(text_locale)?;
    ensure_valorant_closed()?;
    let paks = resolve_paks_dir(configured_paks)
        .ok_or_else(|| "Không tìm thấy thư mục VALORANT Paks.".to_string())?;
    let prefix = format!("{text_locale}_Text-WindowsClient");
    let files = collect_prefix_files(&paks, &prefix);
    if files.is_empty() {
        return Err(format!(
            "Không thấy file {prefix}.* trong Paks — hãy chuyển Riot Client sang {text_locale} để tải trước."
        ));
    }

    let dst_dir = text_backup_dir(text_locale);
    if dst_dir.exists() {
        let _ = fs::remove_dir_all(&dst_dir);
    }
    fs::create_dir_all(&dst_dir).map_err(|e| format!("Không tạo được thư mục backup: {e}"))?;

    for (ext, src) in &files {
        let dst = dst_dir.join(format!("{prefix}.{ext}"));
        fs::copy(src, &dst).map_err(|e| format!("Lỗi copy {ext}: {e}"))?;
    }

    Ok(get_status(configured_paks))
}

pub fn apply_swap(
    configured_paks: &str,
    voice_locale: &str,
    text_locale: &str,
) -> Result<VoiceSwapStatus, String> {
    let locale = validate_locale(voice_locale)?;
    let text_loc = validate_locale(text_locale)?;
    if locale == text_loc {
        return Err("Ngôn ngữ Voice và Text đang giống nhau — không cần swap.".into());
    }
    ensure_valorant_closed()?;
    let paks = resolve_paks_dir(configured_paks)
        .ok_or_else(|| "Không tìm thấy thư mục VALORANT Paks.".to_string())?;

    let src_prefix = format!("{text_loc}_Text-WindowsClient");
    let src_files = collect_prefix_files(&text_backup_dir(text_loc), &src_prefix);
    if src_files.is_empty() {
        return Err(format!(
            "Chưa có backup {text_loc}_Text. Hãy bấm BACKUP TEXT khi game đang ở {text_loc} trước."
        ));
    }

    let target_audio = collect_prefix_files(&paks, &format!("{locale}_Audio-WindowsClient"));
    if target_audio.is_empty() {
        return Err(format!(
            "Chưa thấy gói voice {locale} trong Paks — hãy đổi ngôn ngữ Riot Client sang {locale} để tải về rồi đóng game."
        ));
    }

    let target_prefix = format!("{locale}_Text-WindowsClient");
    let target_text_files = collect_prefix_files(&paks, &target_prefix);
    if target_text_files.is_empty() {
        return Err(format!("Không thấy file {target_prefix}.* trong thư mục Paks."));
    }

    // Never overwrite the original target backup if this locale is already swapped.
    let mut st = load_state();
    let orig_dir = orig_backup_dir(locale);
    if st.active_locale.as_deref() != Some(locale) {
        if orig_dir.exists() {
            let _ = fs::remove_dir_all(&orig_dir);
        }
        fs::create_dir_all(&orig_dir).map_err(|e| format!("Không tạo được backup gốc {locale}: {e}"))?;
        for (ext, src) in &target_text_files {
            let dst = orig_dir.join(format!("{target_prefix}.{ext}"));
            fs::copy(src, &dst).map_err(|e| format!("Lỗi backup file gốc {locale}.{ext}: {e}"))?;
        }
    }

    // Copy each backed-up <text_loc>_Text.* over <voice_locale>_Text.*
    for (ext, src) in &src_files {
        let dst = paks.join(format!("{target_prefix}.{ext}"));
        fs::copy(src, &dst).map_err(|e| format!("Lỗi ghi đè {target_prefix}.{ext}: {e}"))?;
    }

    st.active_locale = Some(locale.to_string());
    st.text_locale = Some(text_loc.to_string());
    save_state(&st)?;
    Ok(get_status(configured_paks))
}

pub fn restore_original(configured_paks: &str, locale_hint: Option<&str>) -> Result<VoiceSwapStatus, String> {
    ensure_valorant_closed()?;
    let paks = resolve_paks_dir(configured_paks)
        .ok_or_else(|| "Không tìm thấy thư mục VALORANT Paks.".to_string())?;

    let mut st = load_state();
    let locale = st
        .active_locale
        .as_deref()
        .or(locale_hint)
        .ok_or_else(|| "Chưa có bản swap nào để khôi phục.".to_string())?;
    let locale = validate_locale(locale)?.to_string();

    let orig_dir = orig_backup_dir(&locale);
    let target_prefix = format!("{locale}_Text-WindowsClient");
    let orig_files = collect_prefix_files(&orig_dir, &target_prefix);
    if orig_files.is_empty() {
        return Err(format!("Không tìm thấy bản backup gốc của {locale}. Hãy dùng nút Repair trong Riot Client."));
    }

    for (ext, src) in &orig_files {
        let dst = paks.join(format!("{target_prefix}.{ext}"));
        fs::copy(src, &dst).map_err(|e| format!("Lỗi khôi phục {target_prefix}.{ext}: {e}"))?;
    }

    st.active_locale = None;
    st.text_locale = None;
    save_state(&st)?;
    Ok(get_status(configured_paks))
}

fn remove_vng_in_dir(paks: &Path, backup_dir: &Path) -> Result<usize, String> {
    let files = collect_prefix_files(paks, "VNGLogo-WindowsClient");
    if files.is_empty() {
        return Err("Không thấy file VNGLogo-WindowsClient.* trong thư mục Paks (đã xóa hoặc bản quốc tế).".into());
    }
    fs::create_dir_all(backup_dir).map_err(|e| format!("Không tạo được thư mục backup VNGLogo: {e}"))?;
    // Copy all present files to backup first without wiping prior backups.
    for (ext, src) in &files {
        let dst = backup_dir.join(format!("VNGLogo-WindowsClient.{ext}"));
        fs::copy(src, &dst).map_err(|e| format!("Lỗi backup VNGLogo.{ext}: {e}"))?;
    }
    let mut removed: Vec<(&str, &PathBuf)> = Vec::with_capacity(files.len());
    for (ext, src) in &files {
        if let Err(e) = fs::remove_file(src) {
            // Roll back any files deleted earlier in this attempt so Paks is never half-deleted.
            for (r_ext, r_dst) in removed {
                let bak_src = backup_dir.join(format!("VNGLogo-WindowsClient.{r_ext}"));
                let _ = fs::copy(&bak_src, r_dst);
            }
            return Err(format!("Lỗi xóa VNGLogo.{ext}: {e}"));
        }
        removed.push((ext.as_str(), src));
    }
    Ok(files.len())
}

fn restore_vng_in_dir(paks: &Path, backup_dir: &Path) -> Result<usize, String> {
    let files = collect_prefix_files(backup_dir, "VNGLogo-WindowsClient");
    if files.is_empty() {
        return Err("Không tìm thấy bản backup VNGLogo. Hãy dùng Repair trong Riot Client.".into());
    }
    for (ext, src) in &files {
        let dst = paks.join(format!("VNGLogo-WindowsClient.{ext}"));
        fs::copy(src, &dst).map_err(|e| format!("Lỗi khôi phục VNGLogo.{ext}: {e}"))?;
    }
    Ok(files.len())
}

pub fn remove_vng_logo(configured_paks: &str) -> Result<VoiceSwapStatus, String> {
    // Allow clicking right after Riot Client's Play button (before UE5 mounts VNGLogo).
    let paks = resolve_paks_dir(configured_paks)
        .ok_or_else(|| "Không tìm thấy thư mục VALORANT Paks.".to_string())?;
    remove_vng_in_dir(&paks, &vng_backup_dir())?;
    Ok(get_status(configured_paks))
}

pub fn remove_vng_logo_if_present(configured_paks: &str) -> Result<usize, String> {
    let Some(paks) = resolve_paks_dir(configured_paks) else {
        return Ok(0);
    };
    if collect_prefix_files(&paks, "VNGLogo-WindowsClient").is_empty() {
        return Ok(0);
    }
    remove_vng_in_dir(&paks, &vng_backup_dir())
}

pub fn restore_vng_logo(configured_paks: &str) -> Result<VoiceSwapStatus, String> {
    ensure_valorant_closed()?;
    let paks = resolve_paks_dir(configured_paks)
        .ok_or_else(|| "Không tìm thấy thư mục VALORANT Paks.".to_string())?;
    restore_vng_in_dir(&paks, &vng_backup_dir())?;
    Ok(get_status(configured_paks))
}

pub fn restore_vng_logo_if_backed_up(configured_paks: &str) -> Result<usize, String> {
    let Some(paks) = resolve_paks_dir(configured_paks) else {
        return Ok(0);
    };
    let backup = collect_prefix_files(&vng_backup_dir(), "VNGLogo-WindowsClient");
    if backup.is_empty() {
        return Ok(0);
    }
    let present = collect_prefix_files(&paks, "VNGLogo-WindowsClient");
    if present.len() >= backup.len() {
        return Ok(0);
    }
    restore_vng_in_dir(&paks, &vng_backup_dir())
}

pub fn detect_riot_vng_processes(sys: &System) -> (bool, bool, bool) {
    let mut riot_ux = false;
    let mut riot_services = false;
    let mut val_any = false;
    for p in sys.processes().values() {
        let name = p.name().to_string_lossy().to_ascii_lowercase();
        match name.as_str() {
            "riotclientux.exe" => riot_ux = true,
            "riotclientservices.exe" => riot_services = true,
            "valorant.exe" | "valorant-win64-shipping.exe" => val_any = true,
            _ => {}
        }
    }
    (riot_ux, riot_services, val_any)
}

pub fn should_trigger_vng_remove(
    saw_riot_ux: bool,
    riot_ux: bool,
    riot_services: bool,
    prev_val_any: bool,
    val_any: bool,
) -> bool {
    (!prev_val_any && val_any) || (saw_riot_ux && !riot_ux && riot_services)
}

fn set_readonly(path: &Path, readonly: bool) -> Result<(), String> {
    let mut perms = fs::metadata(path)
        .map_err(|e| format!("Không đọc được thuộc tính file: {e}"))?
        .permissions();
    perms.set_readonly(readonly);
    fs::set_permissions(path, perms).map_err(|e| format!("Không đổi được thuộc tính Read-only: {e}"))
}

#[cfg(windows)]
fn set_write_deny_acl(path: &Path, deny: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // *S-1-1-0 = Everyone (Users, Administrators, current user); *S-1-5-18 = SYSTEM.
    // Use (WD,AD,WEA,WA) instead of (W): shorthand (W) also denies SYNCHRONIZE and blocks reads.
    let mut cmd = Command::new("icacls");
    cmd.arg(path).creation_flags(CREATE_NO_WINDOW);
    if deny {
        cmd.args(["/deny", "*S-1-1-0:(WD,AD,WEA,WA)", "*S-1-5-18:(WD,AD,WEA,WA)"]);
    } else {
        cmd.args(["/remove:d", "*S-1-1-0", "*S-1-5-18"]);
    }
    let out = cmd.output().map_err(|e| format!("Không chạy được icacls: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let detail = if !stderr.trim().is_empty() { stderr.trim() } else { stdout.trim() };
        Err(format!("icacls thất bại (hãy chạy VASR bằng Admin): {detail}"))
    }
}

#[cfg(not(windows))]
fn set_write_deny_acl(_path: &Path, _deny: bool) -> Result<(), String> {
    Ok(())
}

pub fn unlock_zh_cn(configured_paks: &str) -> Result<VoiceSwapStatus, String> {
    ensure_riot_closed()?;
    let yaml_path = product_settings_path();
    if !yaml_path.is_file() {
        return Err("Không tìm thấy C:\\ProgramData\\Riot Games\\Metadata\\valorant.live\\valorant.live.product_settings.yaml.".into());
    }
    // Clear any prior Deny ACL before reading (fixes files locked with old (W) mask).
    let _ = set_write_deny_acl(&yaml_path, false);
    let content = fs::read_to_string(&yaml_path)
        .map_err(|e| format!("Không đọc được product_settings.yaml: {e}"))?;

    let bak = product_settings_backup_path();
    if !bak.is_file() {
        fs::create_dir_all(swap_root()).map_err(|e| format!("Không tạo được thư mục backup: {e}"))?;
        fs::write(&bak, &content).map_err(|e| format!("Không backup được YAML gốc: {e}"))?;
    }

    let patched = patch_product_settings_yaml(&content, "zh_CN");
    set_readonly(&yaml_path, false)?;
    fs::write(&yaml_path, patched)
        .map_err(|e| format!("Không ghi được product_settings.yaml (hãy chạy VASR bằng Admin): {e}"))?;
    set_readonly(&yaml_path, true)?;
    set_write_deny_acl(&yaml_path, true)?;
    Ok(get_status(configured_paks))
}

pub fn restore_product_settings(configured_paks: &str) -> Result<VoiceSwapStatus, String> {
    ensure_riot_closed()?;
    let yaml_path = product_settings_path();
    let bak = product_settings_backup_path();
    if !bak.is_file() {
        return Err("Chưa có bản backup product_settings.yaml để khôi phục.".into());
    }
    let orig = fs::read_to_string(&bak).map_err(|e| format!("Không đọc được backup YAML: {e}"))?;
    if yaml_path.is_file() {
        set_write_deny_acl(&yaml_path, false)?;
        set_readonly(&yaml_path, false)?;
    }
    fs::write(&yaml_path, orig)
        .map_err(|e| format!("Không khôi phục được product_settings.yaml (hãy chạy VASR bằng Admin): {e}"))?;
    Ok(get_status(configured_paks))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_prefix_files_handles_ue4_and_ue5_extensions() {
        let tmp = std::env::temp_dir().join(format!("vasr_vs_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        for f in [
            "en_US_Text-WindowsClient.pak",
            "en_US_Text-WindowsClient.sig",
            "en_US_Text-WindowsClient.ucas",
            "en_US_Text-WindowsClient.utoc",
            "ja_JP_Audio-WindowsClient.pak",
        ] {
            fs::write(tmp.join(f), b"test").unwrap();
        }
        let found = collect_prefix_files(&tmp, "en_US_Text-WindowsClient");
        let exts: Vec<&str> = found.iter().map(|(e, _)| e.as_str()).collect();
        assert_eq!(exts, vec!["pak", "sig", "ucas", "utoc"]);
        assert_eq!(detect_locales_in_paks(&tmp), vec!["ja_JP".to_string()]);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn validate_locale_accepts_riot_locales_and_rejects_traversal() {
        assert!(validate_locale("ja_JP").is_ok());
        assert!(validate_locale("ko_KR").is_ok());
        assert!(validate_locale("en_US").is_ok());
        assert!(validate_locale("vi_VN").is_ok());
        assert!(validate_locale("zh_TW").is_ok());
        assert!(validate_locale("../evil").is_err());
        assert!(validate_locale("bad").is_err());
    }

    #[test]
    fn vng_logo_remove_and_restore_round_trip() {
        let root = std::env::temp_dir().join(format!("vasr_vng_test_{}", std::process::id()));
        let paks = root.join("paks");
        let bak = root.join("bak");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&paks).unwrap();
        for ext in ["pak", "sig", "ucas", "utoc"] {
            fs::write(paks.join(format!("VNGLogo-WindowsClient.{ext}")), ext.as_bytes()).unwrap();
        }
        assert_eq!(remove_vng_in_dir(&paks, &bak).unwrap(), 4);
        assert!(collect_prefix_files(&paks, "VNGLogo-WindowsClient").is_empty());
        assert_eq!(collect_prefix_files(&bak, "VNGLogo-WindowsClient").len(), 4);
        assert_eq!(restore_vng_in_dir(&paks, &bak).unwrap(), 4);
        assert_eq!(collect_prefix_files(&paks, "VNGLogo-WindowsClient").len(), 4);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn patch_product_settings_adds_zh_cn_once() {
        let sample = "locale_data:\n    available_locales:\n    - \"en_US\"\n    default_locale: \"en_US\"\nsettings:\n    locale: \"en_US\"";
        let once = patch_product_settings_yaml(sample, "zh_CN");
        assert!(once.contains("    - \"zh_CN\""));
        assert!(once.contains("    default_locale: \"zh_CN\""));
        assert!(once.contains("    locale: \"zh_CN\""));
        let twice = patch_product_settings_yaml(&once, "zh_CN");
        assert_eq!(twice.matches("- \"zh_CN\"").count(), 1);
    }

    #[test]
    fn vng_trigger_fires_on_valorant_spawn_or_riot_ux_close() {
        assert!(!should_trigger_vng_remove(false, false, false, false, false));
        assert!(!should_trigger_vng_remove(true, true, true, false, false));
        assert!(!should_trigger_vng_remove(true, false, false, false, false));
        // Already running VALORANT must not trigger mid-session.
        assert!(!should_trigger_vng_remove(false, false, true, true, true));
        assert!(should_trigger_vng_remove(true, false, true, false, false));
        assert!(should_trigger_vng_remove(false, false, false, false, true));
    }
}
