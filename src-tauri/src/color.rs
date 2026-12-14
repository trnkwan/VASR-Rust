//! Desktop saturation via documented Windows Magnification API (`Magnification.dll`).
//! Does not touch GPU driver vibrance/gamma settings and safely restores on exit.

use serde::Serialize;

#[cfg(windows)]
use std::ffi::c_int;
#[cfg(windows)]
use windows::core::s;
#[cfg(windows)]
use windows::Win32::Foundation::HMODULE;
#[cfg(windows)]
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

pub type ColorMatrix = [[f32; 5]; 5];

#[derive(Debug, Clone, Serialize)]
pub struct ColorStatus {
    pub percent: u32,
    pub focus_only: bool,
    pub active: bool,
    pub message: String,
}

pub fn saturation_matrix(percent: u32) -> ColorMatrix {
    let factor = (percent as f32 / 100.0).clamp(1.0, 2.0);
    let weights = [0.2126_f32, 0.7152_f32, 0.0722_f32];
    let mut m = [[0.0_f32; 5]; 5];
    for i in 0..5 {
        m[i][i] = 1.0;
    }
    for row in 0..3 {
        for col in 0..3 {
            m[row][col] = (1.0 - factor) * weights[row] + if row == col { factor } else { 0.0 };
        }
    }
    m
}

fn multiply(a: &ColorMatrix, b: &ColorMatrix) -> ColorMatrix {
    let mut out = [[0.0_f32; 5]; 5];
    for r in 0..5 {
        for c in 0..5 {
            let mut sum = 0.0;
            for k in 0..5 {
                sum += a[r][k] * b[k][c];
            }
            out[r][c] = sum;
        }
    }
    out
}

fn matrices_equal(a: &ColorMatrix, b: &ColorMatrix) -> bool {
    for r in 0..5 {
        for c in 0..5 {
            if (a[r][c] - b[r][c]).abs() > 1e-4 {
                return false;
            }
        }
    }
    true
}

#[cfg(windows)]
type FnMagInit = unsafe extern "system" fn() -> c_int;
#[cfg(windows)]
type FnMagMatrix = unsafe extern "system" fn(*mut ColorMatrix) -> c_int;

pub struct DesktopColorEngine {
    #[cfg(windows)]
    module: Option<HMODULE>,
    initialized: bool,
    original: Option<ColorMatrix>,
    last_applied: Option<ColorMatrix>,
    pub target_percent: u32,
    pub focus_only: bool,
    pub active: bool,
}

// HMODULE is only accessed behind a Mutex.
unsafe impl Send for DesktopColorEngine {}

impl DesktopColorEngine {
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            module: None,
            initialized: false,
            original: None,
            last_applied: None,
            target_percent: 100,
            focus_only: true,
            active: false,
        }
    }

    #[cfg(windows)]
    fn ensure_init(&mut self) -> Result<(), String> {
        if self.initialized {
            return Ok(());
        }
        unsafe {
            let hmod = LoadLibraryA(s!("Magnification.dll"))
                .map_err(|e| format!("Không nạp được Magnification.dll: {e}"))?;
            let init_ptr = GetProcAddress(hmod, s!("MagInitialize"))
                .ok_or_else(|| "Thiếu MagInitialize trong Magnification.dll".to_string())?;
            let init_fn: FnMagInit = std::mem::transmute(init_ptr);
            if init_fn() == 0 {
                return Err("Windows từ chối khởi tạo Magnification API.".into());
            }
            self.module = Some(hmod);
            self.initialized = true;
            Ok(())
        }
    }

    #[cfg(windows)]
    fn read_matrix(&self) -> Result<ColorMatrix, String> {
        let hmod = self.module.ok_or_else(|| "Magnification chưa khởi tạo.".to_string())?;
        unsafe {
            let ptr = GetProcAddress(hmod, s!("MagGetFullscreenColorEffect"))
                .ok_or_else(|| "Thiếu MagGetFullscreenColorEffect".to_string())?;
            let get_fn: FnMagMatrix = std::mem::transmute(ptr);
            let mut m = [[0.0_f32; 5]; 5];
            if get_fn(&mut m) == 0 {
                return Err("Không đọc được màu màn hình hiện tại.".into());
            }
            Ok(m)
        }
    }

    #[cfg(windows)]
    fn write_matrix(&self, m: &ColorMatrix) -> Result<(), String> {
        let hmod = self.module.ok_or_else(|| "Magnification chưa khởi tạo.".to_string())?;
        unsafe {
            let ptr = GetProcAddress(hmod, s!("MagSetFullscreenColorEffect"))
                .ok_or_else(|| "Thiếu MagSetFullscreenColorEffect".to_string())?;
            let set_fn: FnMagMatrix = std::mem::transmute(ptr);
            let mut copy = *m;
            if set_fn(&mut copy) == 0 {
                return Err("Windows từ chối áp dụng Desktop Saturation.".into());
            }
            Ok(())
        }
    }

    #[cfg(windows)]
    pub fn apply_now(&mut self, percent: u32) -> Result<String, String> {
        let pct = percent.clamp(100, 200);
        if pct == 100 {
            return self.restore_now();
        }
        self.ensure_init()?;
        let current = self.read_matrix()?;
        if let Some(ref last) = self.last_applied {
            if !matrices_equal(&current, last) {
                return Err("Một app màu khác đã thay đổi hiệu ứng màn hình. Hãy tắt hiệu ứng này trước khi thử lại.".into());
            }
        }
        let orig = *self.original.get_or_insert(current);
        let target = multiply(&orig, &saturation_matrix(pct));
        self.write_matrix(&target)?;
        self.last_applied = Some(target);
        self.active = true;
        Ok(format!("Desktop Saturation: {pct}% (Magnification API)."))
    }

    #[cfg(windows)]
    pub fn restore_now(&mut self) -> Result<String, String> {
        let Some(last) = self.last_applied else {
            self.original = None;
            self.active = false;
            return Ok("Desktop Saturation: OFF".into());
        };
        let current = self.read_matrix()?;
        if !matrices_equal(&current, &last) {
            self.last_applied = None;
            self.original = None;
            self.active = false;
            return Ok("Giữ nguyên màu của ứng dụng khác.".into());
        }
        if let Some(orig) = self.original {
            self.write_matrix(&orig)?;
        }
        self.last_applied = None;
        self.original = None;
        self.active = false;
        Ok("Desktop Saturation: OFF (đã khôi phục màu gốc).".into())
    }

    #[cfg(windows)]
    pub fn close(&mut self) {
        let _ = self.restore_now();
        if self.initialized {
            if let Some(hmod) = self.module {
                unsafe {
                    if let Some(ptr) = GetProcAddress(hmod, s!("MagUninitialize")) {
                        let uninit_fn: FnMagInit = std::mem::transmute(ptr);
                        let _ = uninit_fn();
                    }
                }
            }
            self.initialized = false;
        }
    }

    #[cfg(not(windows))]
    pub fn apply_now(&mut self, percent: u32) -> Result<String, String> {
        self.active = percent > 100;
        Ok(format!("Simulated saturation {percent}%"))
    }

    #[cfg(not(windows))]
    pub fn restore_now(&mut self) -> Result<String, String> {
        self.active = false;
        Ok("Simulated saturation OFF".into())
    }

    #[cfg(not(windows))]
    pub fn close(&mut self) {
        self.active = false;
    }

    pub fn set_preference(&mut self, percent: u32, focus_only: bool) -> Result<ColorStatus, String> {
        self.target_percent = percent.clamp(100, 200);
        self.focus_only = focus_only;
        let msg = if self.target_percent == 100 {
            self.restore_now()?
        } else if !self.focus_only {
            self.apply_now(self.target_percent)?
        } else {
            // Focus-only mode will engage automatically when VALORANT is foreground.
            if self.active && !is_valorant_foreground(None) {
                self.restore_now()?
            } else {
                format!("Chờ VALORANT ở phía trước để bật Saturation {}%.", self.target_percent)
            }
        };
        Ok(self.status(msg))
    }

    pub fn tick_focus(&mut self, valorant_pid: Option<u32>) -> Option<String> {
        if self.target_percent <= 100 || !self.focus_only {
            return None;
        }
        let focused = is_valorant_foreground(valorant_pid);
        if focused && !self.active {
            match self.apply_now(self.target_percent) {
                Ok(m) => Some(m),
                Err(e) => Some(format!("[-] COLOR: {e}")),
            }
        } else if !focused && self.active {
            match self.restore_now() {
                Ok(m) => Some(m),
                Err(e) => Some(format!("[-] COLOR: {e}")),
            }
        } else {
            None
        }
    }

    pub fn status(&self, message: String) -> ColorStatus {
        ColorStatus {
            percent: self.target_percent,
            focus_only: self.focus_only,
            active: self.active,
            message,
        }
    }
}

#[cfg(windows)]
pub fn is_valorant_foreground(valorant_pid: Option<u32>) -> bool {
    let Some(target_pid) = valorant_pid else {
        return false;
    };
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return false;
        }
        let mut fg_pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut fg_pid));
        fg_pid == target_pid
    }
}

#[cfg(not(windows))]
pub fn is_valorant_foreground(_valorant_pid: Option<u32>) -> bool {
    false
}
