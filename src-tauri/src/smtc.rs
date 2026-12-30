//! Windows SMTC (System Media Transport Controls) reader & targeted controller.
//! Prioritizes `ytm-rs` sessions while gracefully falling back to any active media session.

use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct NowPlaying {
    pub active: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub source_app: String,
    pub position_secs: u64,
    pub duration_secs: u64,
    pub cover_data_url: Option<String>,
}

#[cfg(windows)]
mod win_smtc {
    use super::NowPlaying;
    use base64::Engine as _;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession,
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };
    use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};

    fn pick_session(
        mgr: &GlobalSystemMediaTransportControlsSessionManager,
    ) -> Option<GlobalSystemMediaTransportControlsSession> {
        // Only ytm-rs: never surface browser/other media sessions (privacy).
        let sessions = mgr.GetSessions().ok()?;
        {
            if let Ok(count) = sessions.Size() {
                for i in 0..count {
                    let Ok(sess) = sessions.GetAt(i) else { continue };
                    let app_id = sess
                        .SourceAppUserModelId()
                        .map(|s| s.to_string_lossy().to_lowercase())
                        .unwrap_or_default();
                    if app_id.contains("ytm") {
                        return Some(sess);
                    }
                }
            }
        }
        None
    }

    fn read_thumbnail(thumb_ref: &IRandomAccessStreamReference) -> Option<String> {
        let stream = thumb_ref.OpenReadAsync().ok()?.get().ok()?;
        let size = stream.Size().ok()?;
        if size == 0 || size > 4 * 1024 * 1024 {
            return None;
        }
        let len = size as u32;
        let reader = DataReader::CreateDataReader(&stream).ok()?;
        let loaded = reader.LoadAsync(len).ok()?.get().ok()?;
        if loaded == 0 {
            return None;
        }
        let mut buf = vec![0u8; loaded as usize];
        reader.ReadBytes(&mut buf).ok()?;
        let mime = if buf.starts_with(&[0xFF, 0xD8, 0xFF]) {
            "image/jpeg"
        } else if buf.starts_with(b"RIFF") {
            "image/webp"
        } else {
            "image/png"
        };
        let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
        Some(format!("data:{mime};base64,{b64}"))
    }

    fn clean_source_label(raw: &str) -> String {
        let lower = raw.to_lowercase();
        if lower.contains("ytm-rs") || lower.contains("ytm_rs") {
            return "YTM-RS".into();
        }
        if lower.contains("spotify") {
            return "SPOTIFY".into();
        }
        if lower.contains("youtube") {
            return "YT MUSIC".into();
        }
        let stem = raw
            .rsplit(['\\', '/', '.'])
            .find(|s| !s.is_empty() && !s.eq_ignore_ascii_case("exe"))
            .unwrap_or("MEDIA");
        stem.chars().take(12).collect::<String>().to_uppercase()
    }

    pub fn poll_now_playing(
        cached_key: &mut (String, String),
        cached_cover: &mut Option<String>,
    ) -> NowPlaying {
        let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() else {
            return NowPlaying::default();
        };
        let Ok(mgr) = op.get() else {
            return NowPlaying::default();
        };
        let Some(sess) = pick_session(&mgr) else {
            return NowPlaying::default();
        };

        let raw_source = sess
            .SourceAppUserModelId()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        let source_app = clean_source_label(&raw_source);

        let playing = sess
            .GetPlaybackInfo()
            .ok()
            .and_then(|i| i.PlaybackStatus().ok())
            .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
            .unwrap_or(false);

        let (title, artist, cover) = match sess
            .TryGetMediaPropertiesAsync()
            .ok()
            .and_then(|op| op.get().ok())
        {
            Some(props) => {
                let t = props.Title().map(|s| s.to_string_lossy()).unwrap_or_default();
                let a = props.Artist().map(|s| s.to_string_lossy()).unwrap_or_default();
                let key = (t.clone(), a.clone());
                if *cached_key != key {
                    *cached_key = key;
                    *cached_cover = props.Thumbnail().ok().and_then(|tr| read_thumbnail(&tr));
                }
                (t, a, cached_cover.clone())
            }
            None => (String::new(), String::new(), None),
        };

        if title.trim().is_empty() {
            return NowPlaying::default();
        }

        let (position_secs, duration_secs) = sess
            .GetTimelineProperties()
            .ok()
            .map(|tl| {
                let mut pos_ticks = tl.Position().map(|d| d.Duration.max(0)).unwrap_or(0);
                // Many players (ytm-rs included) only push Position on seek/track change; extrapolate from LastUpdatedTime.
                if playing {
                    if let Ok(last) = tl.LastUpdatedTime() {
                        // DateTime.UniversalTime = 100ns ticks since 1601-01-01
                        let now_ticks = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| (d.as_nanos() / 100) as i64 + 116_444_736_000_000_000)
                            .unwrap_or(0);
                        if last.UniversalTime > 0 && now_ticks > last.UniversalTime {
                            pos_ticks += now_ticks - last.UniversalTime;
                        }
                    }
                }
                let pos = (pos_ticks / 10_000_000) as u64;
                let end = tl.EndTime().map(|d| (d.Duration.max(0) / 10_000_000) as u64).unwrap_or(0);
                (if end > 0 { pos.min(end) } else { pos }, end)
            })
            .unwrap_or((0, 0));

        NowPlaying {
            active: true,
            playing,
            title,
            artist,
            source_app,
            position_secs,
            duration_secs,
            cover_data_url: cover,
        }
    }

    pub fn control_session(action: &str) -> Result<bool, String> {
        let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .map_err(|e| format!("SMTC init failed: {e}"))?
            .get()
            .map_err(|e| format!("SMTC manager failed: {e}"))?;
        let Some(sess) = pick_session(&mgr) else {
            return Ok(false);
        };
        let ok = match action {
            "play_pause" => sess
                .TryTogglePlayPauseAsync()
                .ok()
                .and_then(|o| o.get().ok())
                .unwrap_or(false),
            "next" => sess
                .TrySkipNextAsync()
                .ok()
                .and_then(|o| o.get().ok())
                .unwrap_or(false),
            "prev" => sess
                .TrySkipPreviousAsync()
                .ok()
                .and_then(|o| o.get().ok())
                .unwrap_or(false),
            _ => return Ok(false),
        };
        Ok(ok)
    }
}

#[cfg(windows)]
pub use win_smtc::{control_session, poll_now_playing};

#[cfg(not(windows))]
pub fn poll_now_playing(
    _cached_key: &mut (String, String),
    _cached_cover: &mut Option<String>,
) -> NowPlaying {
    NowPlaying::default()
}

#[cfg(not(windows))]
pub fn control_session(_action: &str) -> Result<bool, String> {
    Ok(false)
}
