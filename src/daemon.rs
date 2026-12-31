use crate::core::clipboard::{get_clipboard_bgra, set_clipboard_bgra};
use crate::core::config::{AppConfig, APP_VERSION};
use crate::core::hotkey::parse_hotkey;
use crate::core::image_exporter::save_bgra_image;
use crate::core::ipc::{
    focus_window_by_title, ipc_window_class, make_temp_handoff_path, notify_window_class,
    settings_ipc_window_class, spawn_ui_child, WM_IPC_CLEAR_UPDATE_BADGE, WM_IPC_CONFIG_CHANGED,
    WM_IPC_OPEN_PLUGINS, WM_IPC_PLUGINS_CHANGED, WM_IPC_QUIT_FOR_UPDATE,
    WM_IPC_SWITCH_SETTINGS_PLUGINS,
};
use crate::core::logger::init_file_logger;
use crate::core::screen_capturer::{
    capture_virtual_screen, cursor_pos_physical, enumerate_monitors, physical_virtual_geometry,
    trim_working_set, ScreenSnapshot,
};
use crate::core::smart_snapper::RectI;
use crate::core::startup::{is_silent_start_enabled, sync_auto_start_command_if_enabled};
use crate::core::updater::{check_for_updates, CheckOutcome, UpdateInfo};
use crate::native_ui::pin_window::{create_pin, PinCallback};
use crate::native_ui::save_toast::show_save_toast;
use crate::native_ui::snipping_overlay::{is_overlay_active, start_snipping, OverlayCallbacks};
use crate::native_ui::tray::{
    show_tray_context_menu, TrayIcon, CMD_ABOUT, CMD_FULLSCREEN, CMD_PIN, CMD_PLUGINS, CMD_QUIT,
    CMD_SETTINGS, CMD_SNIP, CMD_UPDATE, WM_TRAY_CALLBACK,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

const HK_SNIP: i32 = 1;
const HK_FULLSCREEN: i32 = 2;
const HK_PIN: i32 = 3;

const WM_UPDATE_RESULT: u32 = 0x8000 + 30;
const TIMER_AUTO_UPDATE: usize = 100;

struct DaemonCallbacks {
    instance_name: String,
}

impl DaemonCallbacks {
    fn launch_image_ui(&self, mode: &str, bgra: &[u8], width: u32, height: u32, dpr: f64) {
        let p = make_temp_handoff_path(mode, "png");
        if save_bgra_image(bgra, width, height, &p).is_ok() {
            let spawned = spawn_ui_child(
                mode,
                &self.instance_name,
                &[
                    ("--image", p.to_string_lossy().to_string()),
                    ("--dpr", format!("{dpr:.3}")),
                    ("--delete-image", "1".to_string()),
                ],
            );
            if spawned.is_none() {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
}

impl OverlayCallbacks for DaemonCallbacks {
    fn on_pin(&self, snap: ScreenSnapshot, global_rect: RectI, dpr: f64) {
        create_pin(
            snap,
            global_rect,
            dpr,
            Arc::new(DaemonCallbacks {
                instance_name: self.instance_name.clone(),
            }),
        );
    }

    fn on_ocr(&self, bgra: Vec<u8>, width: u32, height: u32, dpr: f64) {
        self.launch_image_ui("ocr", &bgra, width, height, dpr);
    }

    fn on_formula(&self, bgra: Vec<u8>, width: u32, height: u32, dpr: f64) {
        self.launch_image_ui("formula", &bgra, width, height, dpr);
    }
}

impl PinCallback for DaemonCallbacks {
    fn trigger_ocr(&self, bgra: Vec<u8>, width: u32, height: u32, dpr: f64) {
        self.launch_image_ui("ocr", &bgra, width, height, dpr);
    }
}

struct DaemonState {
    hwnd: isize,
    instance_name: String,
    cfg: AppConfig,
    tray: TrayIcon,
    pending_update: Option<UpdateInfo>,
    singletons: HashMap<&'static str, std::process::Child>,
}

static UPDATE_CHECK_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static PENDING_UPDATE_RESULT: Mutex<Option<(bool, Result<CheckOutcome, String>)>> =
    Mutex::new(None);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
static DEFERRED_CONFIG_RELOAD: AtomicBool = AtomicBool::new(false);
thread_local! {
    static DAEMON: std::cell::RefCell<Option<DaemonState>> = const { std::cell::RefCell::new(None) };
}

#[cfg(windows)]
fn unregister_hotkeys(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey;
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), HK_SNIP);
        let _ = UnregisterHotKey(Some(hwnd), HK_FULLSCREEN);
        let _ = UnregisterHotKey(Some(hwnd), HK_PIN);
    }
}

#[cfg(windows)]
fn register_hotkeys(hwnd: windows::Win32::Foundation::HWND, cfg: &AppConfig) -> Vec<String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, HOT_KEY_MODIFIERS};
    let mut failed = Vec::new();
    unregister_hotkeys(hwnd);
    unsafe {
        let reg = |id: i32, seq: &str, failed: &mut Vec<String>| {
            let trimmed = seq.trim();
            if trimmed.is_empty() {
                return;
            }
            let Some(combo) = parse_hotkey(trimmed) else {
                failed.push(trimmed.to_string());
                return;
            };
            if RegisterHotKey(Some(hwnd), id, HOT_KEY_MODIFIERS(combo.modifiers), combo.vk).is_err()
            {
                crate::log_warn!("[HotkeyManager] RegisterHotKey 失败: {trimmed}");
                failed.push(trimmed.to_string());
            } else {
                crate::log_debug!("[HotkeyManager] 全局热键注册成功: {trimmed} ID:{id}");
            }
        };

        reg(HK_SNIP, &cfg.hotkeys.global_snipping, &mut failed);
        reg(HK_PIN, &cfg.hotkeys.global_pin, &mut failed);
        reg(HK_FULLSCREEN, &cfg.hotkeys.global_full_screen, &mut failed);
    }
    failed
}

#[cfg(windows)]
fn reap_exited_singletons(st: &mut DaemonState) {
    st.singletons.retain(|_mode, child| match child.try_wait() {
        Ok(None) => true,
        Ok(Some(_)) | Err(_) => false,
    });
}

#[cfg(windows)]
fn shutdown_daemon(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::UI::WindowsAndMessaging::KillTimer;
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_AUTO_UPDATE);
    }
    unregister_hotkeys(hwnd);
    DAEMON.with(|c| {
        if let Ok(mut guard) = c.try_borrow_mut() {
            let _ = guard.take();
        }
    });
}

#[cfg(windows)]
fn open_singleton_ui(st: &mut DaemonState, mode: &'static str, extra: &[(&str, String)]) -> bool {
    reap_exited_singletons(st);
    // Check if existing child process is still alive; if so, bring its window to front
    if let Some(child) = st.singletons.get_mut(mode) {
        if matches!(child.try_wait(), Ok(None)) {
            let title_hint = match mode {
                "settings" => "设置 - Scrshot",
                "update" => "检查更新 - Scrshot",
                "about" => "关于 Scrshot",
                _ => "Scrshot",
            };
            focus_window_by_title(title_hint);
            return false;
        }
        st.singletons.remove(mode);
    }
    if let Some(child) = spawn_ui_child(mode, &st.instance_name, extra) {
        st.singletons.insert(mode, child);
        return true;
    }
    false
}

#[cfg(windows)]
fn open_settings_window(st: &mut DaemonState, initial_tab: Option<i32>) {
    reap_exited_singletons(st);
    if let Some(child) = st.singletons.get_mut("settings") {
        if matches!(child.try_wait(), Ok(None)) {
            if initial_tab == Some(2) {
                notify_window_class(
                    &settings_ipc_window_class(&st.instance_name),
                    WM_IPC_SWITCH_SETTINGS_PLUGINS,
                );
            }
            let _ = focus_window_by_title("设置 - Scrshot");
            return;
        }
        st.singletons.remove("settings");
    }
    let mut extra: Vec<(&str, String)> = Vec::new();
    if let Some(tab) = initial_tab {
        extra.push(("--tab", tab.to_string()));
    }
    let mut temp_info_path = None;
    if let Some(ref info) = st.pending_update {
        let p = make_temp_handoff_path("update_info", "json");
        if let Ok(json) = serde_json::to_string(info) {
            if std::fs::write(&p, json.as_bytes()).is_ok() {
                extra.push(("--pending-update", p.to_string_lossy().to_string()));
                temp_info_path = Some(p);
            }
        }
    }
    let spawned = open_singleton_ui(st, "settings", &extra);
    if !spawned {
        if let Some(p) = temp_info_path {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(windows)]
fn spawn_update_check(hwnd_raw: isize, cfg: AppConfig, silent: bool) {
    if UPDATE_CHECK_IN_FLIGHT.swap(true, Ordering::AcqRel) {
        crate::log_debug!("[Scrshot] 已有检查更新任务在执行，忽略重复请求");
        return;
    }
    struct InFlightGuard;
    impl Drop for InFlightGuard {
        fn drop(&mut self) {
            UPDATE_CHECK_IN_FLIGHT.store(false, Ordering::Release);
        }
    }
    std::thread::spawn(move || {
        let _guard = InFlightGuard;
        let outcome = check_for_updates(&cfg);
        *PENDING_UPDATE_RESULT
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some((silent, outcome));
        unsafe {
            use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
            let _ = PostMessageW(
                Some(HWND(hwnd_raw as _)),
                WM_UPDATE_RESULT,
                WPARAM(0),
                LPARAM(0),
            );
        }
    });
}

#[cfg(windows)]
fn do_clipboard_pin(instance_name: &str) {
    if let Some((bgra, w, h)) = get_clipboard_bgra() {
        if w == 0 || h == 0 || w > i32::MAX as usize || h > i32::MAX as usize {
            return;
        }
        let (cx, cy) = cursor_pos_physical();
        let rect = RectI::new(
            cx.saturating_sub((w as i32) / 2),
            cy.saturating_sub((h as i32) / 2),
            w as i32,
            h as i32,
        );
        let snap = ScreenSnapshot {
            physical_rect: rect,
            width: w,
            height: h,
            bgra,
        };
        create_pin(
            snap,
            rect,
            1.0,
            Arc::new(DaemonCallbacks {
                instance_name: instance_name.to_string(),
            }),
        );
    } else {
        DAEMON.with(|c| {
            if let Ok(guard) = c.try_borrow() {
                if let Some(st) = guard.as_ref() {
                    st.tray.show_balloon(
                        "贴图提示",
                        "剪贴板中未检测到有效图像数据，请先截图或复制图片。",
                        false,
                    );
                }
            }
        });
    }
}

#[cfg(windows)]
fn do_fullscreen_capture() {
    let snap = capture_virtual_screen();
    if snap.is_valid() {
        let _ = set_clipboard_bgra(&snap.bgra, snap.width, snap.height);
        crate::log_debug!("[Scrshot] 一键全屏截图完成: {}x{}", snap.width, snap.height);
        show_save_toast(
            "已复制全屏截图",
            &format!("{} × {} px", snap.width, snap.height),
        );
        drop(snap);
        trim_working_set();
    }
}

#[cfg(windows)]
fn open_update_dialog(st: &mut DaemonState) {
    if let Some(info) = st.pending_update.clone() {
        let p = make_temp_handoff_path("update_info", "json");
        if let Ok(json) = serde_json::to_string(&info) {
            if std::fs::write(&p, json.as_bytes()).is_ok() {
                let pid = std::process::id().to_string();
                let spawned = open_singleton_ui(
                    st,
                    "update",
                    &[
                        ("--info", p.to_string_lossy().to_string()),
                        ("--parent-pid", pid),
                    ],
                );
                if !spawned {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
    } else {
        spawn_update_check(st.hwnd, st.cfg.clone(), false);
    }
}

#[cfg(windows)]
fn handle_command(cmd: usize) {
    DAEMON.with(|c| {
        if let Ok(mut guard) = c.try_borrow_mut() {
            if let Some(st) = guard.as_mut() {
                reap_exited_singletons(st);
            }
        }
    });

    match cmd {
        CMD_SNIP => {
            if is_overlay_active() {
                crate::log_debug!("[Scrshot] 截图覆盖层已处于活动状态，忽略重复触发");
                return;
            }
            let inst = DAEMON.with(|c| {
                c.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|s| s.instance_name.clone()))
            });
            if let Some(name) = inst {
                start_snipping(Arc::new(DaemonCallbacks {
                    instance_name: name,
                }));
            }
        }
        CMD_FULLSCREEN => do_fullscreen_capture(),
        CMD_PIN => {
            let inst = DAEMON.with(|c| {
                c.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|s| s.instance_name.clone()))
            });
            if let Some(name) = inst {
                do_clipboard_pin(&name);
            }
        }
        CMD_PLUGINS => DAEMON.with(|c| {
            if let Ok(mut guard) = c.try_borrow_mut() {
                if let Some(st) = guard.as_mut() {
                    open_settings_window(st, Some(2));
                }
            }
        }),
        CMD_UPDATE => DAEMON.with(|c| {
            if let Ok(mut guard) = c.try_borrow_mut() {
                if let Some(st) = guard.as_mut() {
                    open_update_dialog(st);
                }
            }
        }),
        CMD_SETTINGS => DAEMON.with(|c| {
            if let Ok(mut guard) = c.try_borrow_mut() {
                if let Some(st) = guard.as_mut() {
                    open_settings_window(st, None);
                }
            }
        }),
        CMD_ABOUT => DAEMON.with(|c| {
            if let Ok(mut guard) = c.try_borrow_mut() {
                if let Some(st) = guard.as_mut() {
                    let _ = open_singleton_ui(st, "about", &[]);
                }
            }
        }),
        CMD_QUIT => {
            let hw = DAEMON.with(|c| c.try_borrow().ok().and_then(|g| g.as_ref().map(|s| s.hwnd)));
            if let Some(raw) = hw {
                let hwnd = windows::Win32::Foundation::HWND(raw as _);
                shutdown_daemon(hwnd);
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
                }
            }
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0);
            }
        }
        _ => {}
    }
}

#[cfg(windows)]
unsafe extern "system" fn daemon_wnd_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, DestroyWindow, EndMenu, KillTimer, PostMessageW, PostQuitMessage, WM_CLOSE,
        WM_DESTROY, WM_ENDSESSION, WM_HOTKEY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_QUERYENDSESSION,
        WM_RBUTTONUP, WM_TIMER,
    };

    match msg {
        WM_TRAY_CALLBACK => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            match ev {
                WM_RBUTTONUP => {
                    // Clone cfg and drop DAEMON borrow BEFORE TrackPopupMenu runs a nested loop.
                    let cfg_opt = DAEMON.with(|c| {
                        c.try_borrow()
                            .ok()
                            .and_then(|g| g.as_ref().map(|s| s.cfg.clone()))
                    });
                    let selected = cfg_opt.and_then(|cfg| show_tray_context_menu(hwnd, &cfg));
                    if DEFERRED_CONFIG_RELOAD.swap(false, Ordering::AcqRel) {
                        let _ =
                            PostMessageW(Some(hwnd), WM_IPC_CONFIG_CHANGED, WPARAM(0), LPARAM(0));
                    }
                    if PENDING_UPDATE_RESULT
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .is_some()
                    {
                        let _ = PostMessageW(Some(hwnd), WM_UPDATE_RESULT, WPARAM(0), LPARAM(0));
                    }
                    if let Some(cmd) = selected {
                        handle_command(cmd);
                    }
                }
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    handle_command(CMD_SNIP);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            match wparam.0 as i32 {
                HK_SNIP => handle_command(CMD_SNIP),
                HK_FULLSCREEN => handle_command(CMD_FULLSCREEN),
                HK_PIN => handle_command(CMD_PIN),
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_AUTO_UPDATE {
                let _ = KillTimer(Some(hwnd), TIMER_AUTO_UPDATE);
                let info = DAEMON.with(|c| {
                    c.try_borrow().ok().and_then(|g| {
                        g.as_ref()
                            .filter(|s| s.cfg.auto_check_update)
                            .map(|s| (s.hwnd, s.cfg.clone()))
                    })
                });
                if let Some((hw, cfg)) = info {
                    crate::log_debug!("[Scrshot] 触发启动静默检查更新");
                    spawn_update_check(hw, cfg, true);
                }
            }
            LRESULT(0)
        }
        WM_UPDATE_RESULT => {
            // Defer if DAEMON is currently borrowed by TrackPopupMenu; replayed on menu close.
            let can_borrow = DAEMON.with(|c| c.try_borrow_mut().is_ok());
            if !can_borrow {
                return LRESULT(0);
            }
            if let Some((silent, res)) = PENDING_UPDATE_RESULT
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
            {
                match res {
                    Ok(CheckOutcome::UpdateAvailable(info)) => {
                        let ver = info.version.clone();
                        DAEMON.with(|c| {
                            if let Ok(mut guard) = c.try_borrow_mut() {
                                if let Some(st) = guard.as_mut() {
                                    reap_exited_singletons(st);
                                    st.pending_update = Some(*info);
                                    st.tray.set_update_badge(Some(&ver), &st.cfg);
                                    if !silent {
                                        open_update_dialog(st);
                                    }
                                }
                            }
                        });
                    }
                    Ok(CheckOutcome::UpToDate) => {
                        DAEMON.with(|c| {
                            if let Ok(mut guard) = c.try_borrow_mut() {
                                if let Some(st) = guard.as_mut() {
                                    reap_exited_singletons(st);
                                    st.pending_update = None;
                                    st.tray.set_update_badge(None, &st.cfg);
                                }
                            }
                        });
                        if !silent {
                            show_save_toast(
                                "检查更新",
                                &format!("当前已是最新版本 (v{APP_VERSION})"),
                            );
                        }
                    }
                    Err(err) => {
                        if !silent {
                            DAEMON.with(|c| {
                                if let Ok(guard) = c.try_borrow() {
                                    if let Some(st) = guard.as_ref() {
                                        st.tray.show_balloon("检查更新失败", &err, true);
                                    }
                                }
                            });
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_IPC_CONFIG_CHANGED => {
            let can_borrow = DAEMON.with(|c| c.try_borrow_mut().is_ok());
            if !can_borrow {
                DEFERRED_CONFIG_RELOAD.store(true, Ordering::Release);
                return LRESULT(0);
            }
            let cfg = AppConfig::load();
            let failed = register_hotkeys(hwnd, &cfg);
            DAEMON.with(|c| {
                if let Ok(mut guard) = c.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        reap_exited_singletons(st);
                        st.cfg = cfg.clone();
                        st.tray.update_tooltip(&st.cfg);
                        if !failed.is_empty() {
                            st.tray.show_balloon(
                                "热键注册失败",
                                &format!("以下快捷键已被占用：{}", failed.join("、")),
                                true,
                            );
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_IPC_PLUGINS_CHANGED => {
            DAEMON.with(|c| {
                if let Ok(mut guard) = c.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        reap_exited_singletons(st);
                    }
                }
            });
            LRESULT(0)
        }
        WM_IPC_OPEN_PLUGINS => {
            handle_command(CMD_PLUGINS);
            LRESULT(0)
        }
        WM_IPC_CLEAR_UPDATE_BADGE => {
            DAEMON.with(|c| {
                if let Ok(mut guard) = c.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        st.pending_update = None;
                        st.tray.set_update_badge(None, &st.cfg);
                    }
                }
            });
            LRESULT(0)
        }
        WM_IPC_QUIT_FOR_UPDATE => {
            let _ = EndMenu();
            DAEMON.with(|c| {
                if let Ok(mut guard) = c.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        for (mode, mut child) in st.singletons.drain() {
                            if mode != "update" {
                                let _ = child.kill();
                                let _ = child.wait();
                            }
                        }
                    }
                }
            });
            shutdown_daemon(hwnd);
            let _ = DestroyWindow(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                let _ = EndMenu();
                shutdown_daemon(hwnd);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = EndMenu();
            shutdown_daemon(hwnd);
            let _ = DestroyWindow(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_DESTROY => {
            shutdown_daemon(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => {
            let tb_msg = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
            if tb_msg != 0 && msg == tb_msg {
                DAEMON.with(|c| {
                    if let Ok(guard) = c.try_borrow() {
                        if let Some(st) = guard.as_ref() {
                            st.tray.recreate(&st.cfg);
                        }
                    }
                });
                crate::log_info!("[Scrshot] 检测到 TaskbarCreated，已自动重建托盘图标");
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}

#[cfg(windows)]
pub fn run_daemon(instance_name: String, has_silent_arg: bool) -> i32 {
    crate::core::plugin_manager::cleanup_legacy_translation_plugins_once();
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, GetMessageW, MessageBoxW, RegisterClassW,
        RegisterWindowMessageW, SetTimer, TranslateMessage, MB_ICONINFORMATION, MB_OK, MB_TOPMOST,
        MSG, WNDCLASSW,
    };

    struct MutexGuard(HANDLE);
    impl Drop for MutexGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = ReleaseMutex(self.0);
                let _ = CloseHandle(self.0);
            }
        }
    }

    // Single-instance mutex
    let mutex_w: Vec<u16> = instance_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hmutex = unsafe { CreateMutexW(None, true, PCWSTR(mutex_w.as_ptr())) };
    let _mutex_guard = if let Ok(hm) = hmutex {
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                let _ = CloseHandle(hm);
            }
            if !has_silent_arg {
                let msg: Vec<u16> = "Scrshot 已经在后台运行中！\n可在任务栏右下角托盘图标中操作，或使用预设快捷键截屏。\0".encode_utf16().collect();
                let title: Vec<u16> = "Scrshot\0".encode_utf16().collect();
                unsafe {
                    let _ = MessageBoxW(
                        None,
                        PCWSTR(msg.as_ptr()),
                        PCWSTR(title.as_ptr()),
                        MB_OK | MB_ICONINFORMATION | MB_TOPMOST,
                    );
                }
            }
            return 0;
        }
        Some(MutexGuard(hm))
    } else {
        None
    };

    let tb_name: Vec<u16> = "TaskbarCreated\0".encode_utf16().collect();
    let tb_msg = unsafe { RegisterWindowMessageW(PCWSTR(tb_name.as_ptr())) };
    TASKBAR_CREATED_MSG.store(tb_msg, Ordering::Relaxed);

    init_file_logger();
    let mons = enumerate_monitors();
    crate::log_debug!("[Scrshot] 版本 {APP_VERSION} 显示器数量: {}", mons.len());
    for m in &mons {
        crate::log_debug!(
            "   - {} 物理矩形=({},{} {}x{}) DPI={} 缩放={:.2}",
            m.name,
            m.physical_rect.x,
            m.physical_rect.y,
            m.physical_rect.w,
            m.physical_rect.h,
            m.dpi,
            m.scale()
        );
    }
    crate::log_debug!("[Scrshot] 物理虚拟桌面: {:?}", physical_virtual_geometry());

    sync_auto_start_command_if_enabled();
    let silent_start = has_silent_arg || is_silent_start_enabled();
    crate::log_debug!(
        "[Scrshot] 启动模式: {}",
        if silent_start {
            "静默启动"
        } else {
            "常规启动"
        }
    );

    let cfg = AppConfig::load();
    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let cls_name = ipc_window_class(&instance_name);
    let cls_w: Vec<u16> = cls_name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(daemon_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(cls_w.as_ptr()),
            ..Default::default()
        });
    }

    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(cls_w.as_ptr()),
            PCWSTR(cls_w.as_ptr()),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        )
    }) else {
        return 1;
    };

    let tray = TrayIcon::create(hwnd, &cfg);
    let failed = register_hotkeys(hwnd, &cfg);
    if !failed.is_empty() {
        tray.show_balloon(
            "热键注册失败",
            &format!(
                "以下快捷键已被其他程序占用：{}\n请打开「设置」更换后重试。",
                failed.join("、")
            ),
            true,
        );
    } else if !silent_start {
        tray.show_balloon(
            "Scrshot 已启动",
            &format!(
                "截屏快捷键: {}，贴图快捷键: {}\n可在托盘右键个性化自定义快捷键。",
                cfg.hotkeys.global_snipping, cfg.hotkeys.global_pin
            ),
            false,
        );
    }

    DAEMON.with(|c| {
        *c.borrow_mut() = Some(DaemonState {
            hwnd: hwnd.0 as isize,
            instance_name,
            cfg,
            tray,
            pending_update: None,
            singletons: HashMap::new(),
        });
    });

    // Schedule silent update check 3.5s after startup
    unsafe {
        let _ = SetTimer(Some(hwnd), TIMER_AUTO_UPDATE, 3500, None);
    }
    trim_working_set();

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    shutdown_daemon(hwnd);
    0
}
