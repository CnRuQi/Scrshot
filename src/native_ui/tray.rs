use crate::core::config::AppConfig;
use crate::core::theme::{apply_uxtheme_menu_mode, is_dark_mode};
use crate::native_ui::svg_render::create_tray_hicon;

pub const WM_TRAY_CALLBACK: u32 = 0x8000 + 1;

pub const CMD_SNIP: usize = 1001;
pub const CMD_FULLSCREEN: usize = 1002;
pub const CMD_PIN: usize = 1003;
pub const CMD_PLUGINS: usize = 1004;
pub const CMD_UPDATE: usize = 1005;
pub const CMD_SETTINGS: usize = 1006;
pub const CMD_ABOUT: usize = 1007;
pub const CMD_QUIT: usize = 1008;

#[cfg(windows)]
pub struct TrayIcon {
    hwnd: windows::Win32::Foundation::HWND,
    uid: u32,
    hicon_normal: windows::Win32::UI::WindowsAndMessaging::HICON,
    hicon_badge: windows::Win32::UI::WindowsAndMessaging::HICON,
    has_badge: bool,
    pending_version: String,
}

#[cfg(windows)]
impl TrayIcon {
    pub fn create(hwnd: windows::Win32::Foundation::HWND, cfg: &AppConfig) -> Self {
        use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NOTIFYICONDATAW};
        let hicon_normal = create_tray_hicon(false);
        let hicon_badge = create_tray_hicon(true);

        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: hicon_normal,
            ..Default::default()
        };
        let tip = format_tooltip(cfg, None);
        copy_wide(&tip, &mut nid.szTip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }

        Self {
            hwnd,
            uid: 1,
            hicon_normal,
            hicon_badge,
            has_badge: false,
            pending_version: String::new(),
        }
    }

    /// Re-registers the tray icon with current icon, badge, and tooltip (e.g. after `TaskbarCreated`).
    pub fn recreate(&self, cfg: &AppConfig) {
        use windows::Win32::UI::Shell::{
            Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_MODIFY, NOTIFYICONDATAW,
        };
        let ver = if self.has_badge && !self.pending_version.is_empty() {
            Some(self.pending_version.as_str())
        } else {
            None
        };
        let tip = format_tooltip(cfg, ver);
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: self.uid,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: if self.has_badge {
                self.hicon_badge
            } else {
                self.hicon_normal
            },
            ..Default::default()
        };
        copy_wide(&tip, &mut nid.szTip);
        unsafe {
            if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
            }
        }
    }

    pub fn update_tooltip(&self, cfg: &AppConfig) {
        use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_TIP, NIM_MODIFY, NOTIFYICONDATAW};
        let ver = if self.has_badge && !self.pending_version.is_empty() {
            Some(self.pending_version.as_str())
        } else {
            None
        };
        let tip = format_tooltip(cfg, ver);
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: self.uid,
            uFlags: NIF_ICON | NIF_TIP,
            hIcon: if self.has_badge { self.hicon_badge } else { self.hicon_normal },
            ..Default::default()
        };
        copy_wide(&tip, &mut nid.szTip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn set_update_badge(&mut self, version: Option<&str>, cfg: &AppConfig) {
        match version {
            Some(v) if !v.is_empty() => {
                self.has_badge = true;
                self.pending_version = v.to_string();
            }
            _ => {
                self.has_badge = false;
                self.pending_version.clear();
            }
        }
        self.update_tooltip(cfg);
    }

    pub fn show_balloon(&self, title: &str, msg: &str, is_warning: bool) {
        use windows::Win32::UI::Shell::{
            Shell_NotifyIconW, NIIF_INFO, NIIF_WARNING, NIF_INFO, NIM_MODIFY, NOTIFYICONDATAW,
        };
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: self.uid,
            uFlags: NIF_INFO,
            dwInfoFlags: if is_warning { NIIF_WARNING } else { NIIF_INFO },
            ..Default::default()
        };
        copy_wide(title, &mut nid.szInfoTitle);
        copy_wide(msg, &mut nid.szInfo);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn show_context_menu(&self, cfg: &AppConfig) -> Option<usize> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, SetForegroundWindow,
            TrackPopupMenu, MF_SEPARATOR, MF_STRING, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
            TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
        };

        let dark = is_dark_mode(cfg.theme_mode);
        apply_uxtheme_menu_mode(dark);

        let hk = &cfg.hotkeys;
        let snip_lbl = if hk.global_snipping.trim().is_empty() {
            "开始截屏".into()
        } else {
            format!("开始截屏 ({})", hk.global_snipping)
        };
        let fs_lbl = if hk.global_full_screen.trim().is_empty() {
            "一键全屏截图".into()
        } else {
            format!("一键全屏截图 ({})", hk.global_full_screen)
        };
        let pin_lbl = if hk.global_pin.trim().is_empty() {
            "桌面贴图".into()
        } else {
            format!("桌面贴图 ({})", hk.global_pin)
        };

        unsafe {
            let Ok(hmenu) = CreatePopupMenu() else {
                return None;
            };
            let append = |id: usize, text: &str| {
                let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                let _ = AppendMenuW(hmenu, MF_STRING, id, PCWSTR(w.as_ptr()));
            };
            append(CMD_SNIP, &snip_lbl);
            append(CMD_FULLSCREEN, &fs_lbl);
            append(CMD_PIN, &pin_lbl);
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            append(CMD_SETTINGS, "设置...");
            append(CMD_ABOUT, "关于 Scrshot...");
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            append(CMD_QUIT, "退出 Scrshot");

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                hmenu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                Some(0),
                self.hwnd,
                None,
            );
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(self.hwnd),
                windows::Win32::UI::WindowsAndMessaging::WM_NULL,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
            let _ = DestroyMenu(hmenu);
            if cmd.0 > 0 {
                Some(cmd.0 as usize)
            } else {
                None
            }
        }
    }
}

#[cfg(windows)]
impl Drop for TrayIcon {
    fn drop(&mut self) {
        use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIM_DELETE, NOTIFYICONDATAW};
        use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: self.uid,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            if !self.hicon_normal.is_invalid() {
                let _ = DestroyIcon(self.hicon_normal);
            }
            if !self.hicon_badge.is_invalid() {
                let _ = DestroyIcon(self.hicon_badge);
            }
        }
    }
}

fn format_tooltip(cfg: &AppConfig, new_ver: Option<&str>) -> String {
    if let Some(v) = new_ver {
        return format!("Scrshot 截贴图工具 — 发现新版本 v{v}，请在「设置」中查看更新");
    }
    let s = if cfg.hotkeys.global_snipping.trim().is_empty() { "未设置" } else { &cfg.hotkeys.global_snipping };
    let f = if cfg.hotkeys.global_full_screen.trim().is_empty() { "未设置" } else { &cfg.hotkeys.global_full_screen };
    let p = if cfg.hotkeys.global_pin.trim().is_empty() { "未设置" } else { &cfg.hotkeys.global_pin };
    format!("Scrshot 截贴图工具\n截屏: {s} | 全屏: {f} | 贴图: {p}")
}

fn copy_wide(text: &str, dst: &mut [u16]) {
    if dst.is_empty() {
        return;
    }
    let encoded: Vec<u16> = text.encode_utf16().collect();
    let mut n = encoded.len().min(dst.len() - 1);
    if n > 0 && (0xD800..=0xDBFF).contains(&encoded[n - 1]) {
        n -= 1;
    }
    dst[..n].copy_from_slice(&encoded[..n]);
    dst[n] = 0;
}
