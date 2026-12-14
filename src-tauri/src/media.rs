//! Universal Windows media playback & volume controls (Spotify, YouTube Music, Chrome, etc.)
//! using Win32 SendInput — zero external helper process needed.

#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_VOLUME_DOWN, VK_VOLUME_MUTE,
    VK_VOLUME_UP,
};

#[cfg(windows)]
fn tap_vk(vk: VIRTUAL_KEY) -> Result<(), String> {
    let down = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                ..Default::default()
            },
        },
    };
    let up = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: KEYEVENTF_KEYUP,
                ..Default::default()
            },
        },
    };
    let sent = unsafe { SendInput(&[down, up], std::mem::size_of::<INPUT>() as i32) };
    if sent != 2 {
        return Err("SendInput không gửi được phím media.".into());
    }
    Ok(())
}

#[cfg(windows)]
pub fn dispatch_media(action: &str) -> Result<String, String> {
    let (vk, label) = match action {
        "play_pause" => (VK_MEDIA_PLAY_PAUSE, "Play / Pause"),
        "next" => (VK_MEDIA_NEXT_TRACK, "Next Track"),
        "prev" => (VK_MEDIA_PREV_TRACK, "Previous Track"),
        "vol_up" => (VK_VOLUME_UP, "Volume +"),
        "vol_down" => (VK_VOLUME_DOWN, "Volume -"),
        "mute" => (VK_VOLUME_MUTE, "Mute Toggle"),
        other => return Err(format!("Lệnh media không hợp lệ: {other}")),
    };
    tap_vk(vk)?;
    Ok(format!("Media: {label}"))
}

#[cfg(not(windows))]
pub fn dispatch_media(action: &str) -> Result<String, String> {
    Ok(format!("Simulated media: {action}"))
}
