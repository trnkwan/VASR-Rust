use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VasrConfig {
    #[serde(rename = "MATCH_RES")]
    pub match_res: String,
    #[serde(rename = "LOBBY_RES")]
    pub lobby_res: String,
    #[serde(rename = "NATIVE_DESKTOP")]
    pub native_desktop: String,
    pub hotkey: String,
    pub ytm_hotkey: String,
    pub log_watcher: bool,
    pub cpu_power: bool,
    pub cpu_prio: bool,
    pub cpu_affinity: bool,
    pub auto_check_updates: bool,
    pub animations: bool,
    pub music_overlay: bool,
    pub music_corner: String,
    pub music_mode: String,
    pub valorant_paks_dir: String,
    pub auto_vng_bypass: bool,
    /// Auto-remembered from the running ytm-rs process; used to relaunch it on hotkey.
    pub ytm_exe_path: String,
    /// Optional local image/GIF/video path for main-window custom background.
    pub bg_path: String,
    /// Dark overlay opacity (0..=95) to preserve Wallhack Terminal text contrast.
    pub bg_dim: u8,
    /// Background blur radius in pixels (0..=16).
    pub bg_blur: u8,
    /// Apply grayscale filter to custom background.
    pub bg_mono: bool,
    /// Background aspect-ratio fit mode: "cover", "contain", or "fill" (stretch).
    pub bg_fit: String,
    /// Background alignment position: "center", "top", "bottom", "left", "right".
    pub bg_pos: String,
}

impl Default for VasrConfig {
    fn default() -> Self {
        Self {
            match_res: "1080x1080".into(),
            lobby_res: "1568x1080".into(),
            native_desktop: "1920x1080".into(),
            hotkey: "F9".into(),
            ytm_hotkey: "Ctrl+Shift+M".into(),
            log_watcher: true,
            cpu_power: true,
            cpu_prio: true,
            cpu_affinity: true,
            auto_check_updates: true,
            animations: true,
            music_overlay: true,
            music_corner: "top-right".into(),
            music_mode: "ingame".into(),
            valorant_paks_dir: String::new(),
            auto_vng_bypass: false,
            ytm_exe_path: String::new(),
            bg_path: String::new(),
            bg_dim: 75,
            bg_blur: 0,
            bg_mono: false,
            bg_fit: "cover".into(),
            bg_pos: "center".into(),
        }
    }
}

pub fn app_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("VASR")
}

pub fn config_path() -> PathBuf {
    app_data_dir().join("config.json")
}

pub fn load_config() -> VasrConfig {
    let path = config_path();
    match fs::read_to_string(&path) {
        Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
        Err(_) => VasrConfig::default(),
    }
}

pub fn save_config(cfg: &VasrConfig) -> Result<(), String> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create config dir: {e}"))?;
    }
    let tmp = path.with_extension("tmp");
    let json = serde_json::to_string_pretty(cfg).map_err(|e| format!("Serialize error: {e}"))?;
    fs::write(&tmp, json).map_err(|e| format!("Write temp config failed: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("Atomic replace config failed: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_hotkeys_round_trip() {
        let cfg = VasrConfig {
            hotkey: "Ctrl+Alt+F9".into(),
            ytm_hotkey: "Ctrl+Shift+Y".into(),
            bg_path: r"C:\Walls\cyber.mp4".into(),
            bg_dim: 80,
            bg_blur: 4,
            bg_mono: true,
            bg_fit: "contain".into(),
            bg_pos: "top".into(),
            ..VasrConfig::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let parsed: VasrConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.hotkey, "Ctrl+Alt+F9");
        assert_eq!(parsed.ytm_hotkey, "Ctrl+Shift+Y");
        assert_eq!(parsed.bg_path, r"C:\Walls\cyber.mp4");
        assert_eq!(parsed.bg_dim, 80);
        assert_eq!(parsed.bg_blur, 4);
        assert!(parsed.bg_mono);
        assert_eq!(parsed.bg_fit, "contain");
        assert_eq!(parsed.bg_pos, "top");
    }
}
