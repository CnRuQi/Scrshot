use std::path::PathBuf;
use std::process::Command;

use super::paths::exe_path;

pub const DEFAULT_INSTANCE_NAME: &str = "Scrshot_SingleInstance_Mutex_Unique";

// IPC messages sent from --ui child processes to daemon hidden window
pub const WM_IPC_CONFIG_CHANGED: u32 = 0x8000 + 10; // WM_APP + 10
pub const WM_IPC_PLUGINS_CHANGED: u32 = 0x8000 + 11;
pub const WM_IPC_OPEN_PLUGINS: u32 = 0x8000 + 13;
pub const WM_IPC_QUIT_FOR_UPDATE: u32 = 0x8000 + 14;
pub const WM_IPC_CLEAR_UPDATE_BADGE: u32 = 0x8000 + 16;
pub const WM_IPC_SWITCH_SETTINGS_PLUGINS: u32 = 0x8000 + 17;

pub fn ipc_window_class(instance_name: &str) -> String {
    format!("{instance_name}_IPC")
}

pub fn settings_ipc_window_class(instance_name: &str) -> String {
    format!("{instance_name}_SettingsIPC")
}

#[cfg(windows)]
pub fn notify_window_class(class_name: &str, msg: u32) {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

    let cls: Vec<u16> = class_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR(cls.as_ptr()), None) {
            if !hwnd.is_invalid() {
                let _ = PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0));
            }
        }
    }
}

#[cfg(windows)]
pub fn notify_daemon(instance_name: &str, msg: u32) {
    notify_window_class(&ipc_window_class(instance_name), msg);
}

#[cfg(not(windows))]
pub fn notify_window_class(_class_name: &str, _msg: u32) {}

#[cfg(not(windows))]
pub fn notify_daemon(_instance_name: &str, _msg: u32) {}

#[cfg(windows)]
pub fn find_daemon_pid(instance_name: &str) -> u32 {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};

    let cls: Vec<u16> = ipc_window_class(instance_name)
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR(cls.as_ptr()), None) {
            if !hwnd.is_invalid() {
                let mut pid = 0u32;
                let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
                return pid;
            }
        }
    }
    0
}

#[cfg(not(windows))]
pub fn find_daemon_pid(_instance_name: &str) -> u32 {
    0
}

#[cfg(windows)]
pub fn focus_window_by_title(title: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    let w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if let Ok(hwnd) = FindWindowW(None, PCWSTR(w.as_ptr())) {
            if !hwnd.is_invalid() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
                return true;
            }
        }
    }
    false
}

#[cfg(not(windows))]
pub fn focus_window_by_title(_title: &str) -> bool {
    false
}

pub fn spawn_ui_child(
    mode: &str,
    instance_name: &str,
    extra_args: &[(&str, String)],
) -> Option<std::process::Child> {
    let mut cmd = Command::new(exe_path());
    cmd.arg("--ui")
        .arg(mode)
        .arg("--instance-name")
        .arg(instance_name);
    for (k, v) in extra_args {
        cmd.arg(k).arg(v);
    }
    cmd.spawn().ok()
}

pub fn make_temp_handoff_path(prefix: &str, ext: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    super::paths::temp_dir().join(format!(
        "scrshot_{prefix}_{}_{stamp}.{ext}",
        std::process::id()
    ))
}
