//! Turns the native `ytm-rs` window itself into a toggleable Always-On-Top
//! translucent In-Game Overlay (Borderless Windowed safe, zero DLL injection).

use std::collections::HashSet;
use std::sync::Mutex;

#[derive(Default)]
struct InnerState {
    active: bool,
    ytm_hwnd: isize,
    prev_hwnd: isize,
    had_layered: bool,
}

pub struct YtmOverlayState {
    inner: Mutex<InnerState>,
}

impl YtmOverlayState {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(InnerState::default()),
        }
    }

    /// Returns (shown, exe path of the ytm-rs process seen, if any).
    /// `known_exe`: remembered path to launch when ytm-rs is not running.
    pub fn toggle(&self, known_exe: &str) -> Result<(bool, Option<String>), String> {
        #[cfg(windows)]
        {
            win_impl::toggle_impl(&self.inner, known_exe)
        }
        #[cfg(not(windows))]
        {
            let _ = known_exe;
            let mut st = self.inner.lock().unwrap();
            st.active = !st.active;
            Ok((st.active, None))
        }
    }

    pub fn restore(&self) {
        #[cfg(windows)]
        {
            win_impl::restore_impl(&self.inner);
        }
        #[cfg(not(windows))]
        {
            self.inner.lock().unwrap().active = false;
        }
    }
}

#[cfg(windows)]
mod win_impl {
    use super::{HashSet, InnerState, Mutex};
    use sysinfo::{ProcessesToUpdate, System};
    use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowTextLengthW,
        GetWindowThreadProcessId, IsWindow, IsWindowVisible, SetForegroundWindow,
        SetLayeredWindowAttributes, SetWindowLongW, SetWindowPos, ShowWindow, GWL_EXSTYLE,
        GW_OWNER, HWND_NOTOPMOST, HWND_TOPMOST, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW, SW_MINIMIZE, SW_RESTORE, SW_SHOW, WS_EX_LAYERED,
    };

    struct SearchCtx {
        pids: HashSet<u32>,
        visible_match: Option<HWND>,
        any_match: Option<HWND>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut SearchCtx);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if !ctx.pids.contains(&pid) {
            return BOOL(1);
        }
        // Skip owned tool/popup windows
        if GetWindow(hwnd, GW_OWNER).map(|h| !h.0.is_null()).unwrap_or(false) {
            return BOOL(1);
        }
        let title_len = GetWindowTextLengthW(hwnd);
        if title_len <= 0 {
            return BOOL(1);
        }
        if IsWindowVisible(hwnd).as_bool() {
            ctx.visible_match = Some(hwnd);
            return BOOL(0);
        }
        if ctx.any_match.is_none() {
            ctx.any_match = Some(hwnd);
        }
        BOOL(1)
    }

    /// (window, exe path of a ytm-rs process if one is running)
    fn find_ytm_hwnd() -> (Option<HWND>, Option<String>) {
        let mut sys = System::new();
        sys.refresh_processes(ProcessesToUpdate::All, true);
        let mut pids = HashSet::new();
        let mut exe = None;
        for (pid, proc_) in sys.processes() {
            let name = proc_.name().to_string_lossy().to_lowercase();
            if name.contains("ytm-rs") || name.contains("ytm_rs") {
                pids.insert(pid.as_u32());
                if exe.is_none() {
                    exe = proc_.exe().map(|p| p.to_string_lossy().into_owned());
                }
            }
        }
        if pids.is_empty() {
            return (None, None);
        }
        let mut ctx = SearchCtx {
            pids,
            visible_match: None,
            any_match: None,
        };
        unsafe {
            let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut SearchCtx as isize));
        }
        // Only visible windows: a tray-hidden WebView window shown externally renders as a black box.
        (ctx.visible_match, exe)
    }

    fn unapply_window(hwnd: HWND, had_layered: bool, minimize: bool) {
        unsafe {
            if !hwnd.0.is_null() && IsWindow(hwnd).as_bool() {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                if !had_layered {
                    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
                    let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as i32));
                }
                let _ = SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                if minimize {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                }
            }
        }
    }

    pub fn restore_impl(lock: &Mutex<InnerState>) {
        let mut st = lock.lock().unwrap();
        if !st.active {
            return;
        }
        let hwnd = HWND(st.ytm_hwnd as *mut core::ffi::c_void);
        unapply_window(hwnd, st.had_layered, false);
        st.active = false;
    }

    pub fn toggle_impl(lock: &Mutex<InnerState>, known_exe: &str) -> Result<(bool, Option<String>), String> {
        let mut st = lock.lock().unwrap();

        if st.active {
            let hwnd = HWND(st.ytm_hwnd as *mut core::ffi::c_void);
            let prev = HWND(st.prev_hwnd as *mut core::ffi::c_void);
            let still_alive = unsafe { !hwnd.0.is_null() && IsWindow(hwnd).as_bool() };
            st.active = false;
            if still_alive {
                unapply_window(hwnd, st.had_layered, true);
                unsafe {
                    if !prev.0.is_null() && IsWindow(prev).as_bool() {
                        let _ = SetForegroundWindow(prev);
                    }
                }
                return Ok((false, None));
            }
            // Window was closed externally — fall through to locate any new ytm-rs window.
        }

        let (mut found, mut exe) = find_ytm_hwnd();
        let prev_fg = unsafe { GetForegroundWindow() }; // before launch steals focus
        let mut launched = false;
        // Not running, or hidden in tray: launch it (its single-instance handler shows the window itself).
        let launch = exe.clone().filter(|e| !e.is_empty()).unwrap_or_else(|| known_exe.to_string());
        if found.is_none() && !launch.is_empty() && std::path::Path::new(&launch).is_file() {
            std::process::Command::new(&launch)
                .spawn()
                .map_err(|e| format!("Không mở được ytm-rs ({launch}): {e}"))?;
            launched = true;
            // Wait up to ~10s for its window to appear.
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(250));
                (found, exe) = find_ytm_hwnd();
                if found.is_some() {
                    break;
                }
            }
        }
        let exe = exe.filter(|e| !e.is_empty());
        let Some(hwnd) = found else {
            return Err("Chưa thấy cửa sổ ytm-rs đang chạy. Hãy mở ytm-rs trước.".into());
        };

        unsafe {
            let prev = prev_fg;
            st.prev_hwnd = if prev != hwnd { prev.0 as isize } else { 0 };
            st.ytm_hwnd = hwnd.0 as isize;

            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = ShowWindow(hwnd, SW_SHOW);

            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            st.had_layered = (ex & (WS_EX_LAYERED.0 as i32)) != 0;
            let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, ex | (WS_EX_LAYERED.0 as i32));
            // Freshly shown WebView paints black for 1-3s: keep it invisible until it has content.
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), if launched { 0 } else { 238 }, LWA_ALPHA);

            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = SetForegroundWindow(hwnd);
        }

        if launched {
            // shortcut: fixed 3s guess for WebView paint time, poll pixels if it still flashes black.
            std::thread::sleep(std::time::Duration::from_millis(3000));
            unsafe {
                if IsWindow(hwnd).as_bool() {
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 238, LWA_ALPHA);
                }
            }
        }

        st.active = true;
        Ok((true, exe))
    }
}
