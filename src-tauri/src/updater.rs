use crate::config::app_data_dir;
use crate::watcher::valorant_log_path;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_REPO: &str = "trnkwan/VASR-Rust";
const VALORANT_VERSION_URL: &str = "https://valorant-api.com/v1/version";
const VALORANT_AGENTS_URL: &str = "https://valorant-api.com/v1/agents?isPlayableCharacter=true";

#[derive(Debug, Clone, Serialize)]
pub struct GamePatchStatus {
    pub live_version: String,
    pub local_version: String,
    pub patch_mismatch: bool,
    pub log_markers_ok: bool,
    pub log_message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentSyncStatus {
    pub total_agents: usize,
    pub added_agents: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReleaseStatus {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub html_url: String,
    pub notes: String,
}

#[derive(Deserialize)]
struct ValVersionResp {
    data: ValVersionData,
}

#[derive(Deserialize)]
struct ValVersionData {
    #[serde(rename = "riotClientVersion")]
    riot_client_version: Option<String>,
    version: Option<String>,
}

#[derive(Deserialize)]
struct ValAgentsResp {
    data: Vec<ValAgentItem>,
}

#[derive(Deserialize)]
struct ValAgentItem {
    uuid: String,
    #[serde(rename = "displayName")]
    display_name: String,
    #[serde(rename = "isPlayableCharacter")]
    is_playable: Option<bool>,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    body: Option<String>,
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("VASR/{APP_VERSION}"))
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))
}

pub fn parse_semver(tag: &str) -> Vec<u32> {
    let re = Regex::new(r"\d+").unwrap();
    let nums: Vec<u32> = re
        .find_iter(tag)
        .filter_map(|m| m.as_str().parse().ok())
        .collect();
    if nums.is_empty() {
        vec![0]
    } else {
        nums
    }
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    let mut a = parse_semver(latest);
    let mut b = parse_semver(current);
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    a > b
}

pub fn inspect_local_log() -> (String, bool, String) {
    let path = valorant_log_path();
    let Ok(text) = fs::read_to_string(&path) else {
        return (
            String::new(),
            true,
            "Chưa tìm thấy ShooterGame.log (hãy mở VALORANT ít nhất 1 lần).".into(),
        );
    };
    let ver_re = Regex::new(r"CI server version:\s*(\S+)").unwrap();
    let local_ver = ver_re
        .captures_iter(&text)
        .last()
        .map(|c| c[1].to_string())
        .unwrap_or_default();
    let has_loop = text.contains("Loopstate changed from");
    if local_ver.is_empty() {
        return (
            String::new(),
            false,
            "Log hiện tại chưa có CI server version.".into(),
        );
    }
    if !has_loop {
        return (
            local_ver,
            false,
            "Cảnh báo: Không thấy 'Loopstate changed from' — Riot có thể đã đổi format log.".into(),
        );
    }
    (
        local_ver,
        true,
        "Log Watcher tương thích tốt với phiên bản VALORANT hiện tại.".into(),
    )
}

pub async fn check_game_patch() -> Result<GamePatchStatus, String> {
    let client = http_client()?;
    let resp: ValVersionResp = client
        .get(VALORANT_VERSION_URL)
        .send()
        .await
        .map_err(|e| format!("Không kết nối được Valorant-API: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Valorant-API lỗi HTTP: {e}"))?
        .json()
        .await
        .map_err(|e| format!("JSON Valorant-API lỗi: {e}"))?;

    let live = resp
        .data
        .riot_client_version
        .or(resp.data.version)
        .unwrap_or_else(|| "Unknown".into());
    let (local, ok, msg) = tokio::task::spawn_blocking(inspect_local_log)
        .await
        .map_err(|e| format!("Task join error: {e}"))?;
    let mismatch = !live.is_empty() && !local.is_empty() && live != local;

    Ok(GamePatchStatus {
        live_version: live,
        local_version: if local.is_empty() {
            "Chưa phát hiện".into()
        } else {
            local
        },
        patch_mismatch: mismatch,
        log_markers_ok: ok,
        log_message: msg,
    })
}

pub async fn sync_agents() -> Result<AgentSyncStatus, String> {
    let client = http_client()?;
    let resp: ValAgentsResp = client
        .get(VALORANT_AGENTS_URL)
        .send()
        .await
        .map_err(|e| format!("Không tải được danh sách Agent: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Valorant-API Agents lỗi HTTP: {e}"))?
        .json()
        .await
        .map_err(|e| format!("JSON Agent lỗi: {e}"))?;

    let cache_dir = app_data_dir().join("game_cache");
    let cache_file = cache_dir.join("agents.json");

    let mut existing: BTreeMap<String, String> = fs::read_to_string(&cache_file)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| serde_json::from_value(v.get("agents")?.clone()).ok())
        .unwrap_or_default();

    let mut added = Vec::new();
    for item in resp.data {
        if !item.is_playable.unwrap_or(true) {
            continue;
        }
        if !existing.contains_key(&item.display_name) {
            added.push(item.display_name.clone());
        }
        existing.insert(item.display_name, item.uuid);
    }

    fs::create_dir_all(&cache_dir).map_err(|e| format!("Tạo thư mục cache lỗi: {e}"))?;
    let payload = serde_json::json!({ "version": 1, "agents": existing });
    let tmp = cache_file.with_extension("tmp");
    let json = serde_json::to_string_pretty(&payload)
        .map_err(|e| format!("Serialize cache lỗi: {e}"))?;
    fs::write(&tmp, json).map_err(|e| format!("Ghi cache lỗi: {e}"))?;
    fs::rename(&tmp, &cache_file).map_err(|e| format!("Lưu cache lỗi: {e}"))?;

    Ok(AgentSyncStatus {
        total_agents: existing.len(),
        added_agents: added,
    })
}

pub async fn check_github_release() -> Result<ReleaseStatus, String> {
    let client = http_client()?;
    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let rel: GhRelease = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Không kết nối được GitHub: {e}"))?
        .error_for_status()
        .map_err(|e| format!("GitHub API lỗi HTTP: {e}"))?
        .json()
        .await
        .map_err(|e| format!("JSON GitHub lỗi: {e}"))?;

    Ok(ReleaseStatus {
        current_version: APP_VERSION.into(),
        update_available: is_newer(&rel.tag_name, APP_VERSION),
        latest_version: rel.tag_name,
        html_url: rel.html_url,
        notes: rel.body.unwrap_or_default().chars().take(1000).collect(),
    })
}
