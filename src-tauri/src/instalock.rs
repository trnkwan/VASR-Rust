//! Opt-in VALORANT agent selection via local Riot lockfile + unofficial client API.
//! Single-attempt per (subject, match_id) with delay countdown and readback verification.

use crate::config::app_data_dir;
use crate::updater::APP_VERSION;
use crate::watcher::valorant_log_path;
use base64::Engine as _;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const AGENT_ITEM_TYPE: &str = "01bb38e1-da47-4e6a-9b3d-945fe4655707";

#[derive(Debug, Clone, Serialize)]
pub struct AgentEntry {
    pub name: String,
    pub uuid: String,
    pub icon_url: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstalockStatus {
    pub running: bool,
    pub agent_name: String,
    pub agent_id: String,
    pub delay_seconds: u32,
    pub stage: String,
    pub countdown: String,
    pub message: String,
}

pub fn builtin_agents() -> Vec<(&'static str, &'static str)> {
    vec![
        ("Jett", "add6443a-41bd-e414-f6ad-e58d267f4e95"),
        ("Reyna", "a3bfb853-43b2-7238-a4f1-ad90e9e46bcc"),
        ("Raze", "f94c3b30-42be-e959-889c-5aa313dba261"),
        ("Neon", "bb2a4828-46eb-8cd1-e765-15848195d751"),
        ("Omen", "8e253930-4c05-31dd-1b6c-968525494517"),
        ("Clove", "1dbf2edd-4729-0984-3115-daa5eed44993"),
        ("Sova", "320b2a48-4d9b-a075-30f1-1f93a9b638fa"),
        ("Sage", "569fdd95-4d10-43ab-ca70-79becc718b46"),
        ("Cypher", "117ed9e3-49f3-6512-3ccf-0cada7e3823b"),
        ("Killjoy", "1e58de9c-4950-5125-93e9-a0aee9f98746"),
        ("Astra", "41fb69c1-4189-7b37-f117-bcaf1e96f1bf"),
        ("Breach", "5f8d3a7f-467b-97f3-062c-13acf203c006"),
        ("Brimstone", "9f0d8ba9-4140-b941-57d3-a7ad57c6b417"),
        ("Chamber", "22697a3d-45bf-8dd7-4fec-84a9e28c69d7"),
        ("Deadlock", "cc8b64c8-4b25-4ff9-6e7f-37b4da43d235"),
        ("Fade", "dade69b4-4f5a-8528-247b-219e5a1facd6"),
        ("Gekko", "e370fa57-4757-3604-3648-499e1f642d3f"),
        ("Harbor", "95b78ed7-4637-86d9-7e41-71ba8c293152"),
        ("Iso", "0e38b510-41a8-5780-5e8f-568b2a4f2d6c"),
        ("KAY/O", "601dbbe7-43ce-be57-2a40-4abd24953621"),
        ("Miks", "7c8a4701-4de6-9355-b254-e09bc2a34b72"),
        ("Phoenix", "eb93336a-449b-9c1b-0a54-a891f7921d69"),
        ("Skye", "6f2a04ca-43e0-be17-7f36-b3908627744d"),
        ("Tejo", "b444168c-4e35-8076-db47-ef9bf368f384"),
        ("Veto", "92eeef5d-43b5-1d4a-8d03-b3927a09034b"),
        ("Viper", "707eab51-4836-f488-046a-cda6bf494859"),
        ("Vyse", "efba5359-4016-a1e5-7626-b1ae76895940"),
        ("Waylay", "df1cb487-4902-002e-5c17-d28e83e78588"),
        ("Yoru", "7f94d92c-4234-0a36-9646-3a87eb8b5c89"),
    ]
}

pub fn load_agent_catalog() -> Vec<AgentEntry> {
    let mut map: BTreeMap<String, String> = builtin_agents()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();

    let cache_file = app_data_dir().join("game_cache").join("agents.json");
    if let Ok(raw) = fs::read_to_string(cache_file) {
        if let Ok(json) = serde_json::from_str::<Value>(&raw) {
            if let Some(obj) = json.get("agents").and_then(|v| v.as_object()) {
                for (name, uid) in obj {
                    if let Some(u) = uid.as_str() {
                        map.insert(name.clone(), u.to_string());
                    }
                }
            }
        }
    }

    let priority = [
        "Jett", "Reyna", "Raze", "Neon", "Omen", "Clove", "Sova", "Sage", "Cypher", "Killjoy",
    ];
    let mut out = Vec::with_capacity(map.len());
    for name in priority {
        if let Some(uid) = map.remove(name) {
            out.push(AgentEntry {
                icon_url: format!("https://media.valorant-api.com/agents/{uid}/displayicon.png"),
                name: name.to_string(),
                uuid: uid,
            });
        }
    }
    for (name, uid) in map {
        out.push(AgentEntry {
            icon_url: format!("https://media.valorant-api.com/agents/{uid}/displayicon.png"),
            name,
            uuid: uid,
        });
    }
    out
}

fn free_agents() -> HashSet<&'static str> {
    HashSet::from([
        "9f0d8ba9-4140-b941-57d3-a7ad57c6b417", // Brimstone
        "add6443a-41bd-e414-f6ad-e58d267f4e95", // Jett
        "eb93336a-449b-9c1b-0a54-a891f7921d69", // Phoenix
        "569fdd95-4d10-43ab-ca70-79becc718b46", // Sage
        "320b2a48-4d9b-a075-30f1-1f93a9b638fa", // Sova
    ])
}

#[derive(Deserialize)]
struct LockToken {
    subject: String,
    #[serde(rename = "accessToken")]
    access_token: String,
    token: String,
}

#[derive(Clone)]
struct RiotSession {
    subject: String,
    glz: String,
    pd: String,
    access_token: String,
    entitlement: String,
    client_version: String,
    connected_at: Instant,
}

async fn connect_riot() -> Result<RiotSession, String> {
    let local_app = dirs::data_local_dir().ok_or("Không tìm thấy LOCALAPPDATA.")?;
    let lockfile = local_app
        .join("Riot Games")
        .join("Riot Client")
        .join("Config")
        .join("lockfile");
    let raw = fs::read_to_string(&lockfile)
        .map_err(|_| "Chưa đọc được Riot lockfile. Hãy mở Riot Client và VALORANT.".to_string())?;
    let parts: Vec<&str> = raw.trim().split(':').collect();
    if parts.len() != 5 || parts[4] != "https" {
        return Err("Lockfile Riot không hợp lệ.".into());
    }
    let port: u16 = parts[2].parse().map_err(|_| "Port lockfile không hợp lệ.")?;
    let basic = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("riot:{}", parts[3]))
    );

    // Self-signed TLS exemption ONLY for 127.0.0.1 Riot Client loopback.
    let local_client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .no_proxy()
        .timeout(Duration::from_secs(4))
        .user_agent(format!("VASR/{APP_VERSION}"))
        .build()
        .map_err(|e| format!("Local HTTP client error: {e}"))?;

    let base = format!("https://127.0.0.1:{port}");
    let tok: LockToken = local_client
        .get(format!("{base}/entitlements/v1/token"))
        .header("Authorization", &basic)
        .send()
        .await
        .map_err(|_| "Không kết nối được Riot Client nội bộ.".to_string())?
        .json()
        .await
        .map_err(|_| "Token Riot không hợp lệ.".to_string())?;

    let (glz_host, pd_region, client_version) = tokio::task::spawn_blocking(move || {
        static HOST_RE: OnceLock<Regex> = OnceLock::new();
        static VER_RE: OnceLock<Regex> = OnceLock::new();
        let host_re = HOST_RE.get_or_init(|| {
            Regex::new(r"https://(glz-(?:na|latam|br|eu|ap|kr)-1\.(na|pbe|eu|ap|kr)\.a\.pvp\.net)").unwrap()
        });
        let ver_re = VER_RE.get_or_init(|| Regex::new(r"CI server version:\s*(\S+)").unwrap());

        let log_text = fs::read_to_string(valorant_log_path())
            .map_err(|_| "Chưa tìm thấy ShooterGame.log.".to_string())?;
        let host_cap = host_re
            .captures_iter(&log_text)
            .last()
            .ok_or_else(|| "Chưa tìm thấy máy chủ GLZ trong log hiện tại.".to_string())?;
        let ver_cap = ver_re
            .captures_iter(&log_text)
            .last()
            .ok_or_else(|| "Chưa tìm thấy CI server version trong log hiện tại.".to_string())?;
        Ok::<_, String>((host_cap[1].to_string(), host_cap[2].to_string(), ver_cap[1].to_string()))
    })
    .await
    .map_err(|e| format!("Log read task error: {e}"))??;

    Ok(RiotSession {
        subject: tok.subject,
        glz: format!("https://{glz_host}"),
        pd: format!("https://pd.{pd_region}.a.pvp.net"),
        access_token: tok.access_token,
        entitlement: tok.token,
        client_version,
        connected_at: Instant::now(),
    })
}

pub struct InstalockState {
    // 0 = stopped; non-zero = active generation ID so rapid stop->start cannot collide.
    active_run: Arc<AtomicU64>,
    next_run: AtomicU64,
    pub status: Arc<Mutex<InstalockStatus>>,
}

impl InstalockState {
    pub fn new() -> Self {
        Self {
            active_run: Arc::new(AtomicU64::new(0)),
            next_run: AtomicU64::new(1),
            status: Arc::new(Mutex::new(InstalockStatus {
                running: false,
                agent_name: String::new(),
                agent_id: String::new(),
                delay_seconds: 3,
                stage: "STANDBY".into(),
                countdown: "--".into(),
                message: "OFF — Chọn agent rồi bấm ARM INSTALOCK.".into(),
            })),
        }
    }

    pub fn snapshot(&self) -> InstalockStatus {
        self.status.lock().unwrap().clone()
    }

    pub fn stop(&self) {
        self.active_run.store(0, Ordering::SeqCst);
        let mut st = self.status.lock().unwrap();
        st.running = false;
        st.stage = "STANDBY".into();
        st.countdown = "--".into();
        st.message = "OFF".into();
    }

    pub fn start(&self, agent_name: String, agent_id: String, delay_seconds: u32) -> Result<(), String> {
        if delay_seconds > 60 {
            return Err("Thời gian chờ phải từ 0 đến 60 giây.".into());
        }
        let my_run = self.next_run.fetch_add(1, Ordering::SeqCst);
        if self
            .active_run
            .compare_exchange(0, my_run, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("Instalock đang chạy rồi.".into());
        }
        {
            let mut st = self.status.lock().unwrap();
            st.running = true;
            st.agent_name = agent_name;
            st.agent_id = agent_id.clone();
            st.delay_seconds = delay_seconds;
            st.stage = "ARMED".into();
            st.countdown = "--".into();
            st.message = "Đang kết nối Riot Client...".into();
        }

        let active_run = self.active_run.clone();
        let status = self.status.clone();

        tauri::async_runtime::spawn(async move {
            let platform_b64 = base64::engine::general_purpose::STANDARD.encode(
                r#"{"platformType":"PC","platformOS":"Windows","platformOSVersion":"10.0.19042.1.256.64bit","platformChipset":"Unknown"}"#,
            );
            let remote = match reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(4))
                .user_agent(format!("VASR/{APP_VERSION}"))
                .build()
            {
                Ok(c) => c,
                Err(e) => {
                    if active_run.compare_exchange(my_run, 0, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                        let mut st = status.lock().unwrap();
                        st.running = false;
                        st.stage = "STANDBY".into();
                        st.countdown = "--".into();
                        st.message = format!("HTTP client error: {e}");
                    }
                    return;
                }
            };

            let mut session: Option<RiotSession> = None;
            let mut attempted: HashSet<(String, String)> = HashSet::new();

            while active_run.load(Ordering::SeqCst) == my_run {
                if session.as_ref().map(|s| s.connected_at.elapsed() > Duration::from_secs(30)).unwrap_or(true) {
                    match connect_riot().await {
                        Ok(s) => session = Some(s),
                        Err(e) => {
                            if active_run.load(Ordering::SeqCst) == my_run {
                                let mut st = status.lock().unwrap();
                                st.stage = "ARMED".into();
                                st.message = e;
                            }
                            tokio::time::sleep(Duration::from_secs(3)).await;
                            continue;
                        }
                    }
                }
                let Some(s) = session.clone() else {
                    continue;
                };
                let req_get = |url: String| {
                    remote
                        .get(url)
                        .header("Authorization", format!("Bearer {}", s.access_token))
                        .header("X-Riot-Entitlements-JWT", &s.entitlement)
                        .header("X-Riot-ClientVersion", &s.client_version)
                        .header("X-Riot-ClientPlatform", &platform_b64)
                };

                let sess_val = match req_get(format!("{}/session/v1/sessions/{}", s.glz, s.subject)).send().await {
                    Ok(r) if r.status().is_success() => r.json::<Value>().await.ok(),
                    _ => {
                        session = None;
                        None
                    }
                };
                let Some(sess_json) = sess_val else {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                };

                if sess_json.get("loopState").and_then(|v| v.as_str()) != Some("PREGAME") {
                    if active_run.load(Ordering::SeqCst) == my_run {
                        let mut st = status.lock().unwrap();
                        st.stage = "ARMED".into();
                        st.countdown = "--".into();
                        st.message = "Đang chờ màn chọn agent (PREGAME)...".into();
                    }
                    tokio::time::sleep(Duration::from_millis(600)).await;
                    continue;
                }

                let Some(match_id) = sess_json.get("loopStateMetadata").and_then(|v| v.as_str()).map(String::from) else {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                };
                let key = (s.subject.clone(), match_id.clone());
                if attempted.contains(&key) {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
                attempted.insert(key);

                // Delay countdown
                for rem in (1..=delay_seconds).rev() {
                    if active_run.load(Ordering::SeqCst) != my_run {
                        break;
                    }
                    {
                        let mut st = status.lock().unwrap();
                        st.stage = "COUNTDOWN".into();
                        st.countdown = format!("{rem}s");
                        st.message = format!("Chờ {rem}s trước khi chọn agent...");
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                if active_run.load(Ordering::SeqCst) != my_run {
                    break;
                }

                // Ownership check (best-effort)
                let mut owned: HashSet<String> = free_agents().into_iter().map(String::from).collect();
                if let Ok(r) = req_get(format!("{}/store/v1/entitlements/{}/{AGENT_ITEM_TYPE}", s.pd, s.subject)).send().await {
                    if let Ok(v) = r.json::<Value>().await {
                        if let Some(arr) = v.get("Entitlements").and_then(|e| e.as_array()) {
                            for item in arr {
                                if let Some(id) = item.get("ItemID").and_then(|i| i.as_str()) {
                                    owned.insert(id.to_lowercase());
                                }
                            }
                        }
                    }
                }
                if !owned.contains(&agent_id.to_lowercase()) {
                    if active_run.load(Ordering::SeqCst) == my_run {
                        let mut st = status.lock().unwrap();
                        st.stage = "ARMED".into();
                        st.countdown = "--".into();
                        st.message = "Bỏ qua: chưa xác minh được quyền sở hữu agent này.".into();
                    }
                    continue;
                }

                // Select & Lock
                let req_post = |action: &str| {
                    remote
                        .post(format!("{}/pregame/v1/matches/{match_id}/{action}/{agent_id}", s.glz))
                        .header("Authorization", format!("Bearer {}", s.access_token))
                        .header("X-Riot-Entitlements-JWT", &s.entitlement)
                        .header("X-Riot-ClientVersion", &s.client_version)
                        .header("X-Riot-ClientPlatform", &platform_b64)
                        .body("")
                };

                if active_run.load(Ordering::SeqCst) == my_run {
                    let mut st = status.lock().unwrap();
                    st.stage = "LOCKING".into();
                    st.countdown = "--".into();
                    st.message = "Đang chọn & khóa agent...".into();
                }

                let _ = req_post("select").send().await;
                tokio::time::sleep(Duration::from_millis(250)).await;
                let lock_ok = req_post("lock")
                    .send()
                    .await
                    .map(|r| r.status().is_success())
                    .unwrap_or(false);

                if active_run.load(Ordering::SeqCst) == my_run {
                    let mut st = status.lock().unwrap();
                    if lock_ok {
                        st.stage = "VERIFIED".into();
                        st.message = "Đã khóa agent thành công! Chờ trận tiếp theo.".into();
                    } else {
                        st.stage = "ARMED".into();
                        st.message = "Chưa xác nhận khóa thành công; bỏ qua lượt này.".into();
                    }
                }
            }

            if active_run.compare_exchange(my_run, 0, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                let mut st = status.lock().unwrap();
                st.running = false;
                st.stage = "STANDBY".into();
                st.countdown = "--".into();
                st.message = "OFF".into();
            }
        });

        Ok(())
    }
}
