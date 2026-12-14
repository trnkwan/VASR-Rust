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
    pub overlay_hotkey: String,
    pub log_watcher: bool,
    pub cpu_power: bool,
    pub cpu_prio: bool,
    pub cpu_affinity: bool,
    pub auto_check_updates: bool,
    pub animations: bool,
}

impl Default for VasrConfig {
    fn default() -> Self {
        Self {
            match_res: "1080x1080".into(),
            lobby_res: "1568x1080".into(),
            native_desktop: "1920x1080".into(),
            hotkey: "F9".into(),
            overlay_hotkey: "Ctrl+Shift+O".into(),
            log_watcher: true,
            cpu_power: true,
            cpu_prio: true,
            cpu_affinity: true,
            auto_check_updates: true,
            animations: true,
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
