use crate::core::config::{
    AppConfig, HotkeyConfigData, ProxyProtocol, ProxyType, ThemeMode, APP_VERSION,
};
use crate::core::hotkey::{
    format_hotkey, parse_hotkey, KeyCombo, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN,
};
use crate::core::ipc::{
    find_daemon_pid, focus_window_by_title, make_temp_handoff_path, notify_daemon,
    settings_ipc_window_class, spawn_ui_child, WM_IPC_CLEAR_UPDATE_BADGE, WM_IPC_CONFIG_CHANGED,
    WM_IPC_SWITCH_SETTINGS_PLUGINS,
};
use crate::core::proxy::{parse_proxy_string, test_connection_with_config};
use crate::core::save_path::pick_folder_dialog;
use crate::core::startup::{
    is_auto_start_enabled, set_auto_start_enabled, set_silent_start_enabled,
};
use crate::core::theme::is_dark_mode;
use crate::core::updater::{check_for_updates, CheckOutcome, UpdateInfo};
use crate::slint_ui::plugins::attach_plugins_tab;
use crate::slint_ui::{
    apply_window_theme, arg_value, cli_tab_override, cli_theme_override, run_window, TempFileGuard,
};
use crate::{HotkeyRow, SettingsWindow, Theme};
use slint::platform::Key;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, PartialEq, Eq)]
pub enum HotkeyKeyAction {
    Cancel,
    Ignore,
    Set(String),
}

pub fn normalize_recorded_hotkey(
    text: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
) -> HotkeyKeyAction {
    let mut chars = text.chars();
    let Some(ch) = chars.next() else {
        return HotkeyKeyAction::Ignore;
    };
    if chars.next().is_some() {
        return HotkeyKeyAction::Ignore;
    }

    if ch == char::from(Key::Escape) {
        return HotkeyKeyAction::Cancel;
    }
    if ch == char::from(Key::Shift)
        || ch == char::from(Key::ShiftR)
        || ch == char::from(Key::Control)
        || ch == char::from(Key::ControlR)
        || ch == char::from(Key::Alt)
        || (ch == char::from(Key::AltGr) && !(ctrl && !alt))
        || ch == char::from(Key::Meta)
        || ch == char::from(Key::MetaR)
    {
        return HotkeyKeyAction::Ignore;
    }

    let key_name: Option<String> = if ch == char::from(Key::Return) || ch == '\r' || ch == '\n' {
        Some("Return".into())
    } else if ch == char::from(Key::Tab) || ch == '\t' {
        Some("Tab".into())
    } else if ch == char::from(Key::Backspace) || ch == '\u{0008}' {
        Some("Backspace".into())
    } else if ch == char::from(Key::Delete) || ch == '\u{007f}' {
        Some("Delete".into())
    } else if ch == char::from(Key::Insert) {
        Some("Insert".into())
    } else if ch == char::from(Key::Home) {
        Some("Home".into())
    } else if ch == char::from(Key::End) {
        Some("End".into())
    } else if ch == char::from(Key::PageUp) {
        Some("PgUp".into())
    } else if ch == char::from(Key::PageDown) {
        Some("PgDown".into())
    } else if ch == char::from(Key::LeftArrow) {
        Some("Left".into())
    } else if ch == char::from(Key::UpArrow) {
        Some("Up".into())
    } else if ch == char::from(Key::RightArrow) {
        Some("Right".into())
    } else if ch == char::from(Key::DownArrow) {
        Some("Down".into())
    } else if ch == ' ' {
        Some("Space".into())
    } else if ch == char::from(Key::F1) {
        Some("F1".into())
    } else if ch == char::from(Key::F2) {
        Some("F2".into())
    } else if ch == char::from(Key::F3) {
        Some("F3".into())
    } else if ch == char::from(Key::F4) {
        Some("F4".into())
    } else if ch == char::from(Key::F5) {
        Some("F5".into())
    } else if ch == char::from(Key::F6) {
        Some("F6".into())
    } else if ch == char::from(Key::F7) {
        Some("F7".into())
    } else if ch == char::from(Key::F8) {
        Some("F8".into())
    } else if ch == char::from(Key::F9) {
        Some("F9".into())
    } else if ch == char::from(Key::F10) {
        Some("F10".into())
    } else if ch == char::from(Key::F11) {
        Some("F11".into())
    } else if ch == char::from(Key::F12) {
        Some("F12".into())
    } else {
        let code = ch as u32;
        if (1..=26).contains(&code) && ctrl {
            Some(((b'A' + (code as u8 - 1)) as char).to_string())
        } else if ch.is_ascii_alphabetic() {
            Some(ch.to_ascii_uppercase().to_string())
        } else if ch.is_ascii_digit() || matches!(ch, '-' | '=' | ',' | '.' | '/') {
            Some(ch.to_string())
        } else {
            None
        }
    };

    let Some(kn) = key_name else {
        return HotkeyKeyAction::Ignore;
    };

    let mut mods = 0u32;
    if ctrl {
        mods |= MOD_CONTROL;
    }
    if alt {
        mods |= MOD_ALT;
    }
    if shift {
        mods |= MOD_SHIFT;
    }
    if meta {
        mods |= MOD_WIN;
    }

    let raw_seq = {
        let mut parts = Vec::new();
        if ctrl {
            parts.push("Ctrl");
        }
        if alt {
            parts.push("Alt");
        }
        if shift {
            parts.push("Shift");
        }
        if meta {
            parts.push("Meta");
        }
        parts.push(kn.as_str());
        parts.join("+")
    };

    if let Some(combo) = parse_hotkey(&raw_seq) {
        HotkeyKeyAction::Set(format_hotkey(KeyCombo {
            modifiers: mods,
            vk: combo.vk,
        }))
    } else {
        HotkeyKeyAction::Ignore
    }
}

fn sync_theme(win: &SettingsWindow, dark: bool) {
    win.global::<Theme>().invoke_sync_palette(dark);
    win.global::<Theme>()
        .set_reduce_motion(crate::core::theme::detect_reduce_motion());
}

fn row(id: &str, title: &str, desc: &str, value: &str) -> HotkeyRow {
    HotkeyRow {
        id: id.into(),
        title: title.into(),
        desc: desc.into(),
        value: value.into(),
    }
}

fn push_hotkeys_to_ui(win: &SettingsWindow, hk: &HotkeyConfigData) {
    let g = vec![
        row(
            "global_snipping",
            "开始截屏",
            "唤醒全景截屏覆盖层",
            &hk.global_snipping,
        ),
        row(
            "global_full_screen",
            "一键全屏截图",
            "直接捕捉整个虚拟桌面并复制",
            &hk.global_full_screen,
        ),
        row(
            "global_pin",
            "桌面贴图",
            "剪贴板图像或选区置顶贴图",
            &hk.global_pin,
        ),
    ];
    let s = vec![
        row(
            "snipping_select_all",
            "全屏选择",
            "截屏时一键选中整个屏幕区域",
            &hk.snipping_select_all,
        ),
        row(
            "snipping_undo",
            "撤销标注",
            "撤销上一步绘制的标注图元",
            &hk.snipping_undo,
        ),
        row(
            "snipping_pin",
            "选区贴图",
            "将当前选区转为置顶贴图",
            &hk.snipping_pin,
        ),
        row(
            "snipping_confirm",
            "完成复制",
            "复制截图内容到剪贴板并退出",
            &hk.snipping_confirm,
        ),
        row(
            "snipping_save",
            "保存截图",
            "另存为图片文件",
            &hk.snipping_save,
        ),
        row(
            "snipping_ocr",
            "文字识别",
            "提取选区中的文字内容",
            &hk.snipping_ocr,
        ),
        row(
            "snipping_cancel",
            "取消截屏",
            "放弃当前截屏并退出",
            &hk.snipping_cancel,
        ),
    ];
    let t = vec![
        row("tool_rect", "矩形框", "绘制矩形框标注", &hk.tool_rect),
        row("tool_arrow", "箭头", "绘制指示箭头矢量", &hk.tool_arrow),
        row("tool_pencil", "画笔", "自由涂鸦笔迹", &hk.tool_pencil),
        row("tool_text", "文字", "原地多行文字输入", &hk.tool_text),
        row("tool_mosaic", "马赛克", "局部打码脱敏遮罩", &hk.tool_mosaic),
        row(
            "tool_char_edit",
            "单字修改",
            "字符就地改字与修图",
            &hk.tool_char_edit,
        ),
    ];
    let p = vec![
        row(
            "pin_ocr",
            "文字识别",
            "识别当前贴图窗口中的文字",
            &hk.pin_ocr,
        ),
        row("pin_copy", "复制图片", "复制贴图到系统剪贴板", &hk.pin_copy),
        row(
            "pin_save",
            "保存图片",
            "保存贴图为独立图像文件",
            &hk.pin_save,
        ),
        row(
            "pin_close",
            "关闭贴图",
            "关闭销毁当前置顶贴图窗口",
            &hk.pin_close,
        ),
    ];
    win.set_global_hotkeys(ModelRc::from(Rc::new(VecModel::from(g))));
    win.set_snip_hotkeys(ModelRc::from(Rc::new(VecModel::from(s))));
    win.set_tool_hotkeys(ModelRc::from(Rc::new(VecModel::from(t))));
    win.set_pin_hotkeys(ModelRc::from(Rc::new(VecModel::from(p))));
}

const DOWNLOAD_THREAD_PRESETS: [u8; 5] = [1, 2, 4, 8, 16];

fn download_threads_to_index(threads: u8) -> i32 {
    DOWNLOAD_THREAD_PRESETS
        .iter()
        .enumerate()
        .min_by_key(|(_, &p)| p.abs_diff(threads))
        .map(|(i, _)| i as i32)
        .unwrap_or(2)
}

fn download_index_to_threads(idx: i32) -> u8 {
    let clamped = idx.clamp(0, (DOWNLOAD_THREAD_PRESETS.len() - 1) as i32) as usize;
    DOWNLOAD_THREAD_PRESETS[clamped]
}

fn load_ui_from_cfg(win: &SettingsWindow, cfg: &AppConfig) {
    win.set_auto_start(cfg.auto_start);
    win.set_silent_start(cfg.silent_start);
    win.set_theme_index(match cfg.theme_mode {
        ThemeMode::Auto => 0,
        ThemeMode::Light => 1,
        ThemeMode::Dark => 2,
    });
    win.set_smart_snapping(cfg.enable_smart_snapping);
    win.set_text_commit_index(cfg.text_commit_mode.clamp(0, 1));
    win.set_simple_tex_token(cfg.simple_tex_token.clone().into());
    win.set_custom_save_dir(cfg.custom_save_dir.clone().into());
    win.set_remember_last_dir(cfg.remember_last_dir);
    win.set_proxy_type_index((cfg.proxy_type as i32).clamp(0, 2));
    win.set_proxy_proto_index((cfg.proxy_protocol as i32).clamp(0, 1));
    win.set_proxy_host(cfg.proxy_host.clone().into());
    win.set_proxy_port(cfg.proxy_port.to_string().into());
    win.set_download_threads_index(download_threads_to_index(cfg.download_threads));
    win.set_download_auto_reconnect(cfg.download_auto_reconnect);
    win.set_auto_check_update(cfg.auto_check_update);
    push_hotkeys_to_ui(win, &cfg.hotkeys);
}

fn set_hotkey_field(hk: &mut HotkeyConfigData, id: &str, val: String) {
    match id {
        "global_snipping" => hk.global_snipping = val,
        "global_full_screen" => hk.global_full_screen = val,
        "global_pin" => hk.global_pin = val,
        "snipping_select_all" => hk.snipping_select_all = val,
        "snipping_undo" => hk.snipping_undo = val,
        "snipping_pin" => hk.snipping_pin = val,
        "snipping_confirm" => hk.snipping_confirm = val,
        "snipping_save" => hk.snipping_save = val,
        "snipping_ocr" => hk.snipping_ocr = val,
        "snipping_cancel" => hk.snipping_cancel = val,
        "tool_rect" => hk.tool_rect = val,
        "tool_arrow" => hk.tool_arrow = val,
        "tool_pencil" => hk.tool_pencil = val,
        "tool_text" => hk.tool_text = val,
        "tool_mosaic" => hk.tool_mosaic = val,
        "tool_char_edit" => hk.tool_char_edit = val,
        "pin_ocr" => hk.pin_ocr = val,
        "pin_copy" => hk.pin_copy = val,
        "pin_save" => hk.pin_save = val,
        "pin_close" => hk.pin_close = val,
        _ => {}
    }
}

fn build_live_network_cfg(win: &SettingsWindow) -> AppConfig {
    let mut cfg = AppConfig::load();
    cfg.proxy_type = ProxyType::from_i32(win.get_proxy_type_index().clamp(0, 2));
    cfg.proxy_protocol = ProxyProtocol::from_i32(win.get_proxy_proto_index().clamp(0, 1));
    let host = win.get_proxy_host().trim().to_string();
    if !host.is_empty() {
        cfg.proxy_host = host;
    }
    if let Ok(port) = win.get_proxy_port().trim().parse::<u16>() {
        if port >= 1 {
            cfg.proxy_port = port;
        }
    }
    cfg.download_threads = download_index_to_threads(win.get_download_threads_index());
    cfg.download_auto_reconnect = win.get_download_auto_reconnect();
    cfg
}

fn open_or_focus_update_window(instance_name: &str, info: &UpdateInfo, cfg: &AppConfig) {
    if focus_window_by_title("检查更新 - Scrshot") {
        return;
    }
    let p = make_temp_handoff_path("update_info", "json");
    if let Ok(json) = serde_json::to_string(info) {
        if std::fs::write(&p, json.as_bytes()).is_ok() {
            let pid = find_daemon_pid(instance_name).to_string();
            let spawned = spawn_ui_child(
                "update",
                instance_name,
                &[
                    ("--info", p.to_string_lossy().to_string()),
                    ("--parent-pid", pid),
                    ("--proxy-type", (cfg.proxy_type as i32).to_string()),
                    ("--proxy-proto", (cfg.proxy_protocol as i32).to_string()),
                    ("--proxy-host", cfg.proxy_host.clone()),
                    ("--proxy-port", cfg.proxy_port.to_string()),
                    ("--download-threads", cfg.download_threads.to_string()),
                    (
                        "--auto-reconnect",
                        if cfg.download_auto_reconnect {
                            "1"
                        } else {
                            "0"
                        }
                        .to_string(),
                    ),
                ],
            );
            if spawned.is_none() {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
}

#[cfg(windows)]
fn start_settings_ipc_listener(
    instance_name: &str,
    weak: slint::Weak<SettingsWindow>,
) -> Option<(isize, std::thread::JoinHandle<()>)> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        PostQuitMessage, RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG, WM_CLOSE, WM_DESTROY,
        WNDCLASSW,
    };

    thread_local! {
        static TAB_SWITCH_CB: std::cell::RefCell<Option<Box<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
    }

    unsafe extern "system" fn settings_ipc_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_IPC_SWITCH_SETTINGS_PLUGINS => {
                TAB_SWITCH_CB.with(|c| {
                    if let Some(cb) = c.borrow().as_ref() {
                        cb();
                    }
                });
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                TAB_SWITCH_CB.with(|c| {
                    *c.borrow_mut() = None;
                });
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    let cls_name = settings_ipc_window_class(instance_name);
    let (tx, rx) = std::sync::mpsc::sync_channel::<isize>(1);
    let handle = std::thread::spawn(move || {
        let cls: Vec<u16> = cls_name.encode_utf16().chain(std::iter::once(0)).collect();
        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        unsafe {
            let _ = RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(settings_ipc_proc),
                hInstance: hinst.into(),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            });
        }
        let Ok(hwnd) = (unsafe {
            CreateWindowExW(
                Default::default(),
                PCWSTR(cls.as_ptr()),
                PCWSTR(cls.as_ptr()),
                Default::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinst.into()),
                None,
            )
        }) else {
            let _ = tx.send(0);
            return;
        };
        TAB_SWITCH_CB.with(|c| {
            *c.borrow_mut() = Some(Box::new(move || {
                let w_ui = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w_ui.upgrade() {
                        w.set_recording_id("".into());
                        w.set_active_tab(2);
                    }
                });
            }));
        });
        let _ = tx.send(hwnd.0 as isize);
        let mut msg = MSG::default();
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    });
    let raw = rx.recv().unwrap_or(0);
    if raw == 0 {
        let _ = handle.join();
        None
    } else {
        Some((raw, handle))
    }
}

#[cfg(windows)]
fn stop_settings_ipc_listener(listener: Option<(isize, std::thread::JoinHandle<()>)>) {
    if let Some((raw, handle)) = listener {
        unsafe {
            use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
            let _ = PostMessageW(Some(HWND(raw as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        let _ = handle.join();
    }
}

#[cfg(not(windows))]
fn start_settings_ipc_listener(
    _instance_name: &str,
    _weak: slint::Weak<SettingsWindow>,
) -> Option<(isize, std::thread::JoinHandle<()>)> {
    None
}

#[cfg(not(windows))]
fn stop_settings_ipc_listener(_listener: Option<(isize, std::thread::JoinHandle<()>)>) {}

pub fn run(
    args: &[String],
    instance_name: &str,
    initial_tab: Option<i32>,
    smoke_test: bool,
) -> i32 {
    let pending_path = arg_value(args, "--pending-update").map(PathBuf::from);
    let _pending_guard = TempFileGuard::new(pending_path.clone());
    let initial_pending: Option<UpdateInfo> = pending_path
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok());

    let cfg = AppConfig {
        auto_start: is_auto_start_enabled(),
        ..AppConfig::load()
    };
    let dark = cli_theme_override(is_dark_mode(cfg.theme_mode));
    let Ok(win) = SettingsWindow::new() else {
        return 1;
    };
    sync_theme(&win, dark);
    win.set_app_version(APP_VERSION.into());
    load_ui_from_cfg(&win, &cfg);

    let pending_update: Arc<Mutex<Option<UpdateInfo>>> = Arc::new(Mutex::new(None));
    let update_checking = Arc::new(AtomicBool::new(false));
    if let Some(info) = initial_pending {
        if info.has_update && !info.version.trim().is_empty() {
            let ver = info.version.trim().to_string();
            win.set_pending_remote_version(ver.clone().into());
            win.set_update_check_state(3);
            win.set_update_check_msg(
                format!("发现新版本 v{ver}，点击「立即更新」查看更新日志并升级。").into(),
            );
            *pending_update.lock().unwrap_or_else(|e| e.into_inner()) = Some(info);
        }
    }

    let cancel_all_plugins = {
        let w_cfg = win.as_weak();
        attach_plugins_tab(
            &win,
            instance_name,
            Rc::new(move || {
                w_cfg
                    .upgrade()
                    .map(|w| build_live_network_cfg(&w))
                    .unwrap_or_else(AppConfig::load)
            }),
        )
    };
    if let Some(tab) = initial_tab.or_else(cli_tab_override) {
        win.set_active_tab(tab.clamp(0, 3));
    }
    let ipc_listener = if smoke_test {
        None
    } else {
        start_settings_ipc_listener(instance_name, win.as_weak())
    };

    let hk_state = Arc::new(Mutex::new(cfg.hotkeys.clone()));

    {
        let weak = win.as_weak();
        win.on_theme_preview(move |idx| {
            let mode = match idx.clamp(0, 2) {
                1 => ThemeMode::Light,
                2 => ThemeMode::Dark,
                _ => ThemeMode::Auto,
            };
            let is_d = is_dark_mode(mode);
            if let Some(w) = weak.upgrade() {
                sync_theme(&w, is_d);
                apply_window_theme(&w, is_d);
            }
        });
    }

    {
        let weak = win.as_weak();
        win.on_browse_save_dir(move || {
            if let Some(dir) = pick_folder_dialog("选择截图保存目录") {
                if let Some(w) = weak.upgrade() {
                    w.set_custom_save_dir(dir.to_string_lossy().to_string().into());
                }
            }
        });
    }

    {
        let weak = win.as_weak();
        win.on_clear_save_dir(move || {
            if let Some(w) = weak.upgrade() {
                w.set_custom_save_dir("".into());
            }
        });
    }

    {
        let weak = win.as_weak();
        win.on_proxy_host_edited(move |txt| {
            if let Some((host, port, proto)) = parse_proxy_string(txt.as_str()) {
                if let Some(w) = weak.upgrade() {
                    w.set_proxy_host(host.into());
                    w.set_proxy_port(port.to_string().into());
                    w.set_proxy_proto_index((proto as i32).clamp(0, 1));
                }
            }
        });
    }

    {
        let weak = win.as_weak();
        win.on_test_proxy(move || {
            let Some(w) = weak.upgrade() else { return };
            let ptype = ProxyType::from_i32(w.get_proxy_type_index().clamp(0, 2));
            let proto = ProxyProtocol::from_i32(w.get_proxy_proto_index().clamp(0, 1));
            let host = w.get_proxy_host().trim().to_string();
            let port = w.get_proxy_port().trim().parse::<u16>().unwrap_or(0);
            if ptype == ProxyType::Custom && (host.is_empty() || port == 0) {
                w.set_proxy_test_state(3);
                w.set_proxy_test_msg("请输入有效的代理主机和端口 (1–65535)".into());
                return;
            }
            w.set_proxy_test_state(1);
            w.set_proxy_test_msg("正在连接 github.com…".into());
            let w_weak = weak.clone();
            std::thread::spawn(move || {
                let (ok, _ms, msg) =
                    test_connection_with_config(ptype, proto, &host, port, "https://github.com");
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ww) = w_weak.upgrade() {
                        if ww.get_proxy_test_state() != 1
                            || ww.get_proxy_host().trim() != host
                            || ww.get_proxy_port().trim().parse::<u16>() != Ok(port)
                            || ww.get_proxy_proto_index() != proto as i32
                        {
                            return;
                        }
                        ww.set_proxy_test_state(if ok { 2 } else { 3 });
                        ww.set_proxy_test_msg(msg.into());
                    }
                });
            });
        });
    }

    {
        let inst = instance_name.to_string();
        let weak = win.as_weak();
        let pu = pending_update.clone();
        let uc = update_checking.clone();
        let start_check: Rc<dyn Fn()> = Rc::new(move || {
            if uc.swap(true, Ordering::AcqRel) {
                return;
            }
            let Some(w) = weak.upgrade() else {
                uc.store(false, Ordering::Release);
                return;
            };
            let cfg_now = build_live_network_cfg(&w);
            let cfg_open = cfg_now.clone();
            w.set_update_check_state(1);
            w.set_update_check_msg("正在检查 GitHub 最新版本…".into());
            let w_weak = weak.clone();
            let pu_t = pu.clone();
            let uc_t = uc.clone();
            let inst_t = inst.clone();
            struct CheckGuard(Arc<AtomicBool>);
            impl Drop for CheckGuard {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::Release);
                }
            }
            std::thread::spawn(move || {
                let _guard = CheckGuard(uc_t);
                let outcome = check_for_updates(&cfg_now);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ww) = w_weak.upgrade() else { return };
                    match outcome {
                        Ok(CheckOutcome::UpdateAvailable(info)) => {
                            let ver = info.version.trim().to_string();
                            *pu_t.lock().unwrap_or_else(|e| e.into_inner()) = Some((*info).clone());
                            ww.set_pending_remote_version(ver.clone().into());
                            ww.set_update_check_state(3);
                            ww.set_update_check_msg(
                                format!("发现新版本 v{ver}，点击「立即更新」查看更新日志并升级。")
                                    .into(),
                            );
                            open_or_focus_update_window(&inst_t, &info, &cfg_open);
                        }
                        Ok(CheckOutcome::UpToDate) => {
                            *pu_t.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            ww.set_pending_remote_version("".into());
                            ww.set_update_check_state(2);
                            ww.set_update_check_msg(
                                format!("当前已是最新版本 (v{APP_VERSION})，无需更新。").into(),
                            );
                            notify_daemon(&inst_t, WM_IPC_CLEAR_UPDATE_BADGE);
                        }
                        Err(err) => {
                            ww.set_update_check_state(4);
                            ww.set_update_check_msg(err.into());
                        }
                    }
                });
            });
        });

        let sc_check = start_check.clone();
        let pu_click = pending_update.clone();
        let inst_click = instance_name.to_string();
        let weak_click = win.as_weak();
        win.on_check_update_clicked(move || {
            let existing = if let Some(w) = weak_click.upgrade() {
                if w.get_update_check_state() == 3 {
                    pu_click
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone()
                        .map(|info| (info, build_live_network_cfg(&w)))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((info, cfg_now)) = existing {
                open_or_focus_update_window(&inst_click, &info, &cfg_now);
            } else {
                sc_check();
            }
        });

        let sc_recheck = start_check;
        win.on_recheck_update_clicked(move || {
            sc_recheck();
        });
    }

    {
        let weak = win.as_weak();
        let hk_c = hk_state.clone();
        win.on_hotkey_clear(move |id| {
            let mut hk = hk_c.lock().unwrap_or_else(|e| e.into_inner());
            set_hotkey_field(&mut hk, id.as_str(), String::new());
            if let Some(w) = weak.upgrade() {
                push_hotkeys_to_ui(&w, &hk);
            }
        });
    }

    {
        let weak = win.as_weak();
        let hk_c = hk_state.clone();
        win.on_hotkey_key_pressed(move |id, text, ctrl, alt, shift, meta| {
            match normalize_recorded_hotkey(text.as_str(), ctrl, alt, shift, meta) {
                HotkeyKeyAction::Cancel => {
                    if let Some(w) = weak.upgrade() {
                        w.set_recording_id("".into());
                    }
                }
                HotkeyKeyAction::Ignore => {}
                HotkeyKeyAction::Set(seq) => {
                    let mut hk = hk_c.lock().unwrap_or_else(|e| e.into_inner());
                    set_hotkey_field(&mut hk, id.as_str(), seq);
                    if let Some(w) = weak.upgrade() {
                        push_hotkeys_to_ui(&w, &hk);
                        w.set_recording_id("".into());
                        w.set_error_banner("".into());
                    }
                }
            }
        });
    }

    {
        let weak = win.as_weak();
        let hk_c = hk_state.clone();
        win.on_reset_defaults(move || {
            let Some(w) = weak.upgrade() else { return };
            let defaults = AppConfig::default();
            load_ui_from_cfg(&w, &defaults);
            *hk_c.lock().unwrap_or_else(|e| e.into_inner()) = defaults.hotkeys;
            let dark = is_dark_mode(defaults.theme_mode);
            sync_theme(&w, dark);
            apply_window_theme(&w, dark);
            w.set_recording_id("".into());
            w.set_error_banner("".into());
            w.set_reset_pending(true);
        });
    }

    {
        let weak = win.as_weak();
        win.on_cancel_clicked(move || {
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
            let _ = slint::quit_event_loop();
        });
    }

    {
        let weak = win.as_weak();
        let hk_c = hk_state.clone();
        let inst = instance_name.to_string();
        win.on_save_clicked(move || {
            let Some(w) = weak.upgrade() else { return };
            let hk = hk_c.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if hk.global_snipping.trim().is_empty() {
                w.set_active_tab(1);
                w.set_hotkey_group(1);
                w.set_error_banner("全局截屏快捷键不能为空，请录制有效的快捷键。".into());
                return;
            }
            let g_snip = hk.global_snipping.trim();
            let g_pin = hk.global_pin.trim();
            let g_fs = hk.global_full_screen.trim();
            if (!g_pin.is_empty() && g_pin.eq_ignore_ascii_case(g_snip))
                || (!g_fs.is_empty() && g_fs.eq_ignore_ascii_case(g_snip))
                || (!g_fs.is_empty() && !g_pin.is_empty() && g_fs.eq_ignore_ascii_case(g_pin))
            {
                w.set_active_tab(1);
                w.set_hotkey_group(1);
                w.set_error_banner(
                    "全局截屏、全屏截图与桌面贴图快捷键不能重复，请调整后再保存。".into(),
                );
                return;
            }

            let ptype = ProxyType::from_i32(w.get_proxy_type_index().clamp(0, 2));
            let host = w.get_proxy_host().trim().to_string();
            let port_str = w.get_proxy_port().trim().to_string();
            let parsed_port = port_str.parse::<u16>().ok().filter(|&p| p >= 1);
            if ptype == ProxyType::Custom && (host.is_empty() || parsed_port.is_none()) {
                w.set_active_tab(3);
                w.set_error_banner("自定义代理需要填写有效的主机地址和端口 (1–65535)。".into());
                return;
            }

            let want_auto = w.get_auto_start();
            let want_silent = w.get_silent_start();

            // Only a confirmed reset also clears preferences edited outside this window.
            let mut new_cfg = if w.get_reset_pending() {
                AppConfig::default()
            } else {
                AppConfig::load()
            };
            new_cfg.theme_mode = match w.get_theme_index().clamp(0, 2) {
                1 => ThemeMode::Light,
                2 => ThemeMode::Dark,
                _ => ThemeMode::Auto,
            };
            new_cfg.enable_smart_snapping = w.get_smart_snapping();
            new_cfg.text_commit_mode = w.get_text_commit_index().clamp(0, 1);
            new_cfg.simple_tex_token = w.get_simple_tex_token().trim().to_string();
            new_cfg.custom_save_dir = w.get_custom_save_dir().trim().to_string();
            new_cfg.remember_last_dir = w.get_remember_last_dir();
            new_cfg.proxy_type = ptype;
            new_cfg.proxy_protocol = ProxyProtocol::from_i32(w.get_proxy_proto_index().clamp(0, 1));
            new_cfg.proxy_host = if host.is_empty() {
                "127.0.0.1".into()
            } else {
                host
            };
            if let Some(pt) = parsed_port {
                new_cfg.proxy_port = pt;
            }
            new_cfg.download_threads = download_index_to_threads(w.get_download_threads_index());
            new_cfg.download_auto_reconnect = w.get_download_auto_reconnect();
            new_cfg.auto_check_update = w.get_auto_check_update();
            new_cfg.silent_start = want_silent;
            new_cfg.auto_start = want_auto;
            new_cfg.hotkeys = hk;

            if let Err(e) = new_cfg.save() {
                w.set_error_banner(format!("保存配置文件失败：{e}").into());
                return;
            }

            if let Err(e) = set_auto_start_enabled(want_auto) {
                w.set_error_banner(format!("开机自启动设置失败：{e}").into());
                return;
            }
            set_silent_start_enabled(want_silent);

            notify_daemon(&inst, WM_IPC_CONFIG_CHANGED);
            let _ = w.hide();
            let _ = slint::quit_event_loop();
        });
    }

    let rc = run_window(&win, dark, smoke_test);
    cancel_all_plugins();
    stop_settings_ipc_listener(ipc_listener);
    rc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_recorded_hotkey() {
        assert_eq!(
            normalize_recorded_hotkey("\u{0013}", true, false, false, false),
            HotkeyKeyAction::Set("Ctrl+S".into())
        );
        assert_eq!(
            normalize_recorded_hotkey("a", true, false, true, false),
            HotkeyKeyAction::Set("Ctrl+Shift+A".into())
        );
        assert_eq!(
            normalize_recorded_hotkey(&char::from(Key::F1).to_string(), false, false, false, false),
            HotkeyKeyAction::Set("F1".into())
        );
        assert_eq!(
            normalize_recorded_hotkey(
                &char::from(Key::Escape).to_string(),
                false,
                false,
                false,
                false
            ),
            HotkeyKeyAction::Cancel
        );
        assert_eq!(
            normalize_recorded_hotkey(
                &char::from(Key::Control).to_string(),
                true,
                false,
                false,
                false
            ),
            HotkeyKeyAction::Ignore
        );
    }

    #[test]
    fn test_download_thread_preset_mapping() {
        assert_eq!(download_threads_to_index(1), 0);
        assert_eq!(download_threads_to_index(2), 1);
        assert_eq!(download_threads_to_index(4), 2);
        assert_eq!(download_threads_to_index(8), 3);
        assert_eq!(download_threads_to_index(16), 4);
        assert_eq!(download_threads_to_index(6), 2);
        assert_eq!(download_index_to_threads(-3), 1);
        assert_eq!(download_index_to_threads(2), 4);
        assert_eq!(download_index_to_threads(99), 16);
    }
}
