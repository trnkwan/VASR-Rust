//! Desktop saturation via documented Windows Magnification API (`Magnification.dll`).
//! Does not touch GPU driver vibrance/gamma settings and safely restores on exit.

use serde::Serialize;

#[cfg(windows)]
use std::ffi::c_int;
#[cfg(windows)]
use std::sync::mpsc::{self, Sender};
#[cfg(windows)]
use windows::core::s;
#[cfg(windows)]
use windows::Win32::Foundation::FreeLibrary;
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
    for (i, row) in m.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    for (row, &w) in weights.iter().enumerate() {
        for (col, cell) in m[row].iter_mut().enumerate().take(3) {
            *cell = (1.0 - factor) * w + if row == col { factor } else { 0.0 };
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

#[cfg(windows)]
enum MagReq {
    Read(Sender<Result<ColorMatrix, String>>),
    Write(ColorMatrix, Sender<Result<(), String>>),
    Shutdown(Sender<()>),
}

// Magnification API is thread-affine: all Mag* calls must run on the thread that called MagInitialize.
#[cfg(windows)]
fn spawn_mag_worker() -> Result<Sender<MagReq>, String> {
    let (req_tx, req_rx) = mpsc::channel::<MagReq>();
    let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();

    std::thread::Builder::new()
        .name("vasr-mag-color".into())
        .spawn(move || unsafe {
            let hmod = match LoadLibraryA(s!("Magnification.dll")) {
                Ok(h) => h,
                Err(e) => {
                    let _ = init_tx.send(Err(format!("Không nạp được Magnification.dll: {e}")));
                    return;
                }
            };
            let Some(init_ptr) = GetProcAddress(hmod, s!("MagInitialize")) else {
                let _ = FreeLibrary(hmod);
                let _ = init_tx.send(Err("Thiếu MagInitialize trong Magnification.dll".into()));
                return;
            };
            let Some(get_ptr) = GetProcAddress(hmod, s!("MagGetFullscreenColorEffect")) else {
                let _ = FreeLibrary(hmod);
                let _ = init_tx.send(Err("Thiếu MagGetFullscreenColorEffect".into()));
                return;
            };
            let Some(set_ptr) = GetProcAddress(hmod, s!("MagSetFullscreenColorEffect")) else {
                let _ = FreeLibrary(hmod);
                let _ = init_tx.send(Err("Thiếu MagSetFullscreenColorEffect".into()));
                return;
            };
            let init_fn: FnMagInit = std::mem::transmute(init_ptr);
            let get_fn: FnMagMatrix = std::mem::transmute(get_ptr);
            let set_fn: FnMagMatrix = std::mem::transmute(set_ptr);
            let uninit_fn: Option<FnMagInit> = GetProcAddress(hmod, s!("MagUninitialize"))
                .map(|p| std::mem::transmute(p));

            if init_fn() == 0 {
                let _ = FreeLibrary(hmod);
                let _ = init_tx.send(Err("Windows từ chối khởi tạo Magnification API.".into()));
                return;
            }
            let _ = init_tx.send(Ok(()));

            while let Ok(req) = req_rx.recv() {
                match req {
                    MagReq::Read(reply) => {
                        let mut m = [[0.0_f32; 5]; 5];
                        let res = if get_fn(&mut m) == 0 {
                            Err("Không đọc được màu màn hình hiện tại.".into())
                        } else {
                            Ok(m)
                        };
                        let _ = reply.send(res);
                    }
                    MagReq::Write(mut m, reply) => {
                        let res = if set_fn(&mut m) == 0 {
                            Err("Windows từ chối áp dụng Desktop Saturation.".into())
                        } else {
                            Ok(())
                        };
                        let _ = reply.send(res);
                    }
                    MagReq::Shutdown(reply) => {
                        if let Some(f) = uninit_fn {
                            let _ = f();
                        }
                        let _ = FreeLibrary(hmod);
                        let _ = reply.send(());
                        return;
                    }
                }
            }
            if let Some(f) = uninit_fn {
                let _ = f();
            }
            let _ = FreeLibrary(hmod);
        })
        .map_err(|e| format!("Không tạo được luồng Magnification: {e}"))?;

    init_rx
        .recv()
        .map_err(|_| "Luồng Magnification bị đóng đột ngột.".to_string())??;
    Ok(req_tx)
}

pub struct DesktopColorEngine {
    #[cfg(windows)]
    worker: Option<Sender<MagReq>>,
    original: Option<ColorMatrix>,
    last_applied: Option<ColorMatrix>,
    last_tick_error: Option<String>,
    pub target_percent: u32,
    pub focus_only: bool,
    pub active: bool,
}

impl DesktopColorEngine {
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            worker: None,
            original: None,
            last_applied: None,
            last_tick_error: None,
            target_percent: 100,
            focus_only: true,
            active: false,
        }
    }

    #[cfg(windows)]
    fn ensure_init(&mut self) -> Result<(), String> {
        if self.worker.is_none() {
            self.worker = Some(spawn_mag_worker()?);
        }
        Ok(())
    }

    #[cfg(windows)]
    fn read_matrix(&self) -> Result<ColorMatrix, String> {
        let tx = self.worker.as_ref().ok_or_else(|| "Magnification chưa khởi tạo.".to_string())?;
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(MagReq::Read(reply_tx))
            .map_err(|_| "Luồng Magnification không phản hồi.".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "Luồng Magnification không trả kết quả.".to_string())?
    }

    #[cfg(windows)]
    fn write_matrix(&self, m: &ColorMatrix) -> Result<(), String> {
        let tx = self.worker.as_ref().ok_or_else(|| "Magnification chưa khởi tạo.".to_string())?;
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(MagReq::Write(*m, reply_tx))
            .map_err(|_| "Luồng Magnification không phản hồi.".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "Luồng Magnification không trả kết quả.".to_string())?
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
        if let Some(tx) = self.worker.take() {
            let (reply_tx, reply_rx) = mpsc::channel();
            if tx.send(MagReq::Shutdown(reply_tx)).is_ok() {
                let _ = reply_rx.recv_timeout(std::time::Duration::from_secs(2));
            }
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
        let res = if focused && !self.active {
            self.apply_now(self.target_percent)
        } else if !focused && self.active {
            self.restore_now()
        } else {
            return None;
        };
        match res {
            Ok(m) => {
                self.last_tick_error = None;
                Some(m)
            }
            Err(e) => {
                if self.last_tick_error.as_deref() == Some(e.as_str()) {
                    None
                } else {
                    self.last_tick_error = Some(e.clone());
                    Some(format!("[-] COLOR: {e}"))
                }
            }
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

#[cfg(windows)]
pub fn is_game_foreground(valorant_pid: Option<u32>) -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetSystemMetrics, GetWindowRect, SM_CXSCREEN, SM_CYSCREEN,
    };

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return false;
        }
        let mut fg_pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut fg_pid));
        if fg_pid == 0 || fg_pid == std::process::id() {
            return false;
        }
        if let Some(vpid) = valorant_pid {
            if fg_pid == vpid {
                return true;
            }
        }
        // Ignore Windows desktop / taskbar shell windows
        let mut class_buf = [0u16; 64];
        let len = GetClassNameW(hwnd, &mut class_buf) as usize;
        let class_name = String::from_utf16_lossy(&class_buf[..len]);
        if matches!(
            class_name.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }

        // Check if foreground window covers the full screen (Borderless/Fullscreen game)
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return false;
        }
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        if w < sw || h < sh {
            return false;
        }

        // Exclude common maximized/fullscreen non-game desktop apps
        let mut sys = sysinfo::System::new();
        let pid = sysinfo::Pid::from_u32(fg_pid);
        sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        if let Some(proc_) = sys.process(pid) {
            let name = proc_.name().to_string_lossy().to_lowercase();
            let non_games = [
                "explorer.exe",
                "chrome.exe",
                "msedge.exe",
                "firefox.exe",
                "brave.exe",
                "opera.exe",
                "floorp.exe",
                "discord.exe",
                "code.exe",
                "antigravity.exe",
                "ytm-rs.exe",
                "spotify.exe",
                "windowsterminal.exe",
                "powershell.exe",
                "cmd.exe",
                "applicationframehost.exe",
                "vasr-driver.exe",
                "vasr_driver.exe",
            ];
            if non_games.iter().any(|&n| name == n) {
                return false;
            }
        }
        true
    }
}

#[cfg(not(windows))]
pub fn is_valorant_foreground(_valorant_pid: Option<u32>) -> bool {
    false
}

#[cfg(not(windows))]
pub fn is_game_foreground(_valorant_pid: Option<u32>) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saturation_100_is_identity_and_preserves_original() {
        let id = saturation_matrix(100);
        let sat = saturation_matrix(175);
        assert!(matrices_equal(&multiply(&id, &sat), &sat));
        assert!(!matrices_equal(&id, &sat));
    }
}
