use chrono::NaiveDateTime;
use regex::Regex;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::OnceLock;
use sysinfo::{ProcessesToUpdate, System};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameState {
    Menus,
    Pregame,
    Loading,
    InGame,
}

impl GameState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Menus => "MENUS",
            Self::Pregame => "PREGAME",
            Self::Loading => "LOADING",
            Self::InGame => "INGAME",
        }
    }
}

pub fn valorant_log_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("VALORANT")
        .join("Saved")
        .join("Logs")
        .join("ShooterGame.log")
}

/// Returns (pid, start_time_unix_secs) if VALORANT-Win64-Shipping.exe is running.
pub fn find_valorant_process(sys: &mut System) -> Option<(u32, u64)> {
    sys.refresh_processes(ProcessesToUpdate::All, true);
    for (pid, proc_) in sys.processes() {
        if proc_
            .name()
            .to_string_lossy()
            .eq_ignore_ascii_case("VALORANT-Win64-Shipping.exe")
        {
            return Some((pid.as_u32(), proc_.start_time()));
        }
    }
    None
}

fn timestamp_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\[(\d{4}\.\d{2}\.\d{2}-\d{2}\.\d{2}\.\d{2}):\d+\]").unwrap()
    })
}

fn parse_unreal_utc(line: &str) -> Option<u64> {
    let caps = timestamp_regex().captures(line)?;
    let dt = NaiveDateTime::parse_from_str(&caps[1], "%Y.%m.%d-%H.%M.%S").ok()?;
    Some(dt.and_utc().timestamp().max(0) as u64)
}

enum LineMatch {
    State(GameState),
    OlderThanStart,
    Ignore,
}

/// Reads ShooterGame.log backwards in 256KB chunks to detect the latest game state.
pub fn read_valorant_state_from_log(started_at: u64) -> Option<GameState> {
    let path = valorant_log_path();
    let mut file = File::open(path).ok()?;
    let mut offset = file.seek(SeekFrom::End(0)).ok()?;
    let mut carry: Vec<u8> = Vec::new();
    const CHUNK: u64 = 262_144;

    while offset > 0 {
        let size = offset.min(CHUNK);
        offset -= size;
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut buf = vec![0u8; size as usize];
        file.read_exact(&mut buf).ok()?;
        buf.extend_from_slice(&carry);

        let mut parts = buf.split(|&b| b == b'\n').collect::<Vec<_>>();
        carry = parts.first().copied().unwrap_or_default().to_vec();

        for raw in parts.drain(1..).rev() {
            match classify_line(raw, started_at) {
                LineMatch::State(state) => return Some(state),
                LineMatch::OlderThanStart => return None,
                LineMatch::Ignore => {}
            }
        }
    }
    match classify_line(&carry, started_at) {
        LineMatch::State(state) => Some(state),
        _ => None,
    }
}

fn classify_line(raw: &[u8], started_at: u64) -> LineMatch {
    let line = String::from_utf8_lossy(raw);
    if started_at > 0 {
        if let Some(event_ts) = parse_unreal_utc(&line) {
            // Allow 5s tolerance for process start_time vs Unreal log timestamp rounding.
            if event_ts < started_at.saturating_sub(5) {
                return LineMatch::OlderThanStart;
            }
        }
    }
    if !line.contains("Loopstate changed from")
        && !line.contains("PlayerCameraReady: TRUE")
        && !line.contains("Gameplay started at local time")
    {
        return LineMatch::Ignore;
    }
    if started_at > 0 && parse_unreal_utc(&line).is_none() {
        return LineMatch::Ignore;
    }
    if line.contains("Loopstate changed from") && line.contains("to MENUS") {
        return LineMatch::State(GameState::Menus);
    }
    if line.contains("Loopstate changed from") && line.contains("to PREGAME") {
        return LineMatch::State(GameState::Pregame);
    }
    if line.contains("PlayerCameraReady: TRUE") || line.contains("Gameplay started at local time") {
        return LineMatch::State(GameState::InGame);
    }
    if line.contains("Loopstate changed from") && line.contains("to INGAME") {
        return LineMatch::State(GameState::Loading);
    }
    LineMatch::Ignore
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_respects_cutoff_and_stops_early() {
        let old = b"[2025.01.01-10.00.00:000][  1]LogShooter: Loopstate changed from PREGAME to INGAME";
        let ts = parse_unreal_utc(std::str::from_utf8(old).unwrap()).unwrap();
        assert!(matches!(classify_line(old, ts + 10), LineMatch::OlderThanStart));
        assert!(matches!(classify_line(old, ts + 2), LineMatch::State(GameState::Loading)));
        assert!(matches!(classify_line(old, 0), LineMatch::State(GameState::Loading)));
    }
}
