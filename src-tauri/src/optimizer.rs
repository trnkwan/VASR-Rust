use regex::Regex;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn run_powercfg(args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("powercfg");
    cmd.args(args);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd.output().map_err(|e| format!("PowerCfg error: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if out.status.success() {
        Ok(stdout)
    } else {
        Err(format!(
            "PowerCfg failed: {}",
            if !stderr.trim().is_empty() {
                stderr.trim()
            } else {
                stdout.trim()
            }
        ))
    }
}

pub fn set_ultimate_power_plan(enable: bool) -> Result<String, String> {
    let guid_re =
        Regex::new(r"(?i)[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}").unwrap();

    let activate = |guid: &str, msg: &str| -> Result<String, String> {
        run_powercfg(&["/setactive", guid])?;
        let active = run_powercfg(&["/getactivescheme"])?;
        let found = guid_re
            .find(&active)
            .map(|m| m.as_str().to_lowercase())
            .unwrap_or_default();
        if found != guid.to_lowercase() {
            return Err("Không thể xác minh Power Plan sau khi kích hoạt.".into());
        }
        Ok(msg.to_string())
    };

    if !enable {
        return activate(
            "381b4222-f694-41f0-9685-ff5bb560df2e",
            "Đã chuyển về Balanced Power Plan.",
        );
    }

    let list = run_powercfg(&["/list"])?;
    let ult_re = Regex::new(
        r"(?i)Power Scheme GUID:\s+([a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12})\s+\(Ultimate Performance\)",
    )
    .unwrap();
    if let Some(caps) = ult_re.captures(&list) {
        return activate(&caps[1], "Ultimate Performance đã được kích hoạt.");
    }
    if let Ok(dup) = run_powercfg(&["-duplicatescheme", "e9a42b02-d5df-448d-aa00-03f14749eb61"]) {
        if let Some(m) = guid_re.find(&dup) {
            return activate(m.as_str(), "Đã mở khóa & kích hoạt Ultimate Performance.");
        }
    }
    activate(
        "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c",
        "Đã kích hoạt High Performance (fallback).",
    )
}

#[cfg(windows)]
pub fn tune_valorant_process(pid: u32, high_prio: bool, skip_core_0: bool) -> Result<String, String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, SetPriorityClass, SetProcessAffinityMask, HIGH_PRIORITY_CLASS,
        NORMAL_PRIORITY_CLASS, PROCESS_SET_INFORMATION,
    };

    unsafe {
        let handle = OpenProcess(PROCESS_SET_INFORMATION, false, pid)
            .map_err(|_| "Bị Vanguard từ chối (Access Denied). Hãy chạy VASR với quyền Administrator.".to_string())?;

        let prio_flag = if high_prio {
            HIGH_PRIORITY_CLASS
        } else {
            NORMAL_PRIORITY_CLASS
        };
        let prio_res = SetPriorityClass(handle, prio_flag);

        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(64);
        let mask: usize = if skip_core_0 && cores > 1 {
            ((1usize << cores).wrapping_sub(1)) & !1usize
        } else {
            (1usize << cores).wrapping_sub(1)
        };
        let aff_res = SetProcessAffinityMask(handle, mask);
        let _ = CloseHandle(handle);

        prio_res.map_err(|e| format!("SetPriorityClass failed: {e}"))?;
        aff_res.map_err(|e| format!("SetProcessAffinityMask failed: {e}"))?;

        Ok(format!(
            "Priority: {} | Affinity: {}",
            if high_prio { "HIGH" } else { "NORMAL" },
            if skip_core_0 { "Skip Core 0" } else { "All Cores" }
        ))
    }
}

#[cfg(not(windows))]
pub fn tune_valorant_process(_pid: u32, high_prio: bool, skip_core_0: bool) -> Result<String, String> {
    Ok(format!("Simulated tune high={high_prio} skip0={skip_core_0}"))
}
