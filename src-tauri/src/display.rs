use std::collections::BTreeSet;

#[cfg(windows)]
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplaySettingsW, CDS_TYPE, CDS_UPDATEREGISTRY, DEVMODEW,
    DISP_CHANGE_SUCCESSFUL, DM_PELSHEIGHT, DM_PELSWIDTH, ENUM_CURRENT_SETTINGS,
    ENUM_DISPLAY_SETTINGS_MODE,
};

pub fn parse_resolution(value: &str) -> Result<(u32, u32), String> {
    let clean = value.split_whitespace().next().unwrap_or("");
    let mut parts = clean.split(['x', 'X']);
    let w: u32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("Độ phân giải không hợp lệ: {value}"))?;
    let h: u32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("Độ phân giải không hợp lệ: {value}"))?;
    if parts.next().is_some() {
        return Err(format!("Độ phân giải không hợp lệ: {value}"));
    }
    if !(640..=16384).contains(&w) || !(480..=16384).contains(&h) {
        return Err(format!("Kích thước màn hình ngoài phạm vi: {w}x{h}"));
    }
    Ok((w, h))
}

#[cfg(windows)]
pub fn get_current_resolution() -> Result<(u32, u32), String> {
    unsafe {
        let mut devmode = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if !EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut devmode).as_bool() {
            return Err("Không đọc được độ phân giải hiện tại.".into());
        }
        Ok((devmode.dmPelsWidth, devmode.dmPelsHeight))
    }
}

#[cfg(windows)]
pub fn get_supported_resolutions() -> Vec<String> {
    let mut modes = BTreeSet::new();
    unsafe {
        let mut devmode = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let mut i = 0u32;
        while EnumDisplaySettingsW(None, ENUM_DISPLAY_SETTINGS_MODE(i), &mut devmode).as_bool() {
            if devmode.dmPelsWidth >= 800 && devmode.dmPelsHeight >= 600 {
                modes.insert((devmode.dmPelsWidth, devmode.dmPelsHeight));
            }
            i += 1;
        }
    }
    if modes.is_empty() {
        return vec![
            "1080x1080".into(),
            "1280x960".into(),
            "1440x1080".into(),
            "1568x1080".into(),
            "1920x1080".into(),
        ];
    }
    modes.into_iter().map(|(w, h)| format!("{w}x{h}")).collect()
}

#[cfg(windows)]
pub fn set_windows_resolution(width: u32, height: u32, temporary: bool) -> Result<String, String> {
    unsafe {
        let mut devmode = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if !EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut devmode).as_bool() {
            return Err("Không đọc được cấu hình màn hình hiện tại.".into());
        }
        devmode.dmPelsWidth = width;
        devmode.dmPelsHeight = height;
        devmode.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;

        let flags = if temporary {
            CDS_TYPE(0)
        } else {
            CDS_UPDATEREGISTRY
        };
        let ret = ChangeDisplaySettingsExW(None, Some(&devmode), None, flags, None);
        if ret == DISP_CHANGE_SUCCESSFUL {
            Ok(format!("Đã đổi độ phân giải sang {width}x{height}."))
        } else {
            Err(format!("Đổi độ phân giải thất bại (mã lỗi Win32: {}).", ret.0))
        }
    }
}

#[cfg(not(windows))]
pub fn get_current_resolution() -> Result<(u32, u32), String> {
    Ok((1920, 1080))
}

#[cfg(not(windows))]
pub fn get_supported_resolutions() -> Vec<String> {
    vec!["1080x1080".into(), "1568x1080".into(), "1920x1080".into()]
}

#[cfg(not(windows))]
pub fn set_windows_resolution(width: u32, height: u32, _temporary: bool) -> Result<String, String> {
    Ok(format!("Simulated switch to {width}x{height}"))
}

#[cfg(test)]
mod tests {
    use super::parse_resolution;

    #[test]
    fn parse_resolution_rejects_malformed() {
        assert_eq!(parse_resolution("1080x1080").unwrap(), (1080, 1080));
        assert_eq!(parse_resolution("1920X1080 (Native)").unwrap(), (1920, 1080));
        assert!(parse_resolution("1080x1080x999").is_err());
        assert!(parse_resolution("320x240").is_err());
    }
}
