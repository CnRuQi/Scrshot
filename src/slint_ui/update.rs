use crate::core::config::{
    AppConfig, ProxyProtocol, ProxyType, APP_VERSION, MAX_DOWNLOAD_THREADS, MIN_DOWNLOAD_THREADS,
};
use crate::core::downloader::DownloadPhase;
use crate::core::ipc::{notify_daemon, WM_IPC_QUIT_FOR_UPDATE};
use crate::core::theme::is_dark_mode;
use crate::core::updater::{
    check_install_dir_writable, download_and_launch_installer_in_place, download_update_zip,
    execute_updater_and_restart, UpdateInfo,
};
use crate::slint_ui::{
    arg_value, cli_theme_override, open_url_in_browser, run_window, TempFileGuard,
};
use crate::{Theme, UpdateWindow};
use slint::ComponentHandle;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

fn apply_download_cli_overrides(cfg: &mut AppConfig, args: &[String]) {
    if let Some(t) = arg_value(args, "--proxy-type").and_then(|s| s.parse::<i32>().ok()) {
        cfg.proxy_type = ProxyType::from_i32(t.clamp(0, 2));
    }
    if let Some(p) = arg_value(args, "--proxy-proto").and_then(|s| s.parse::<i32>().ok()) {
        cfg.proxy_protocol = ProxyProtocol::from_i32(p.clamp(0, 1));
    }
    if let Some(h) = arg_value(args, "--proxy-host") {
        let trimmed = h.trim();
        if !trimmed.is_empty() {
            cfg.proxy_host = trimmed.to_string();
        }
    }
    if let Some(port) = arg_value(args, "--proxy-port").and_then(|s| s.parse::<u16>().ok()) {
        if port >= 1 {
            cfg.proxy_port = port;
        }
    }
    if let Some(threads) = arg_value(args, "--download-threads").and_then(|s| s.parse::<i32>().ok())
    {
        cfg.download_threads =
            threads.clamp(MIN_DOWNLOAD_THREADS as i32, MAX_DOWNLOAD_THREADS as i32) as u8;
    }
    if let Some(raw) = arg_value(args, "--auto-reconnect") {
        match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => cfg.download_auto_reconnect = true,
            "0" | "false" | "no" | "off" => cfg.download_auto_reconnect = false,
            _ => {}
        }
    }
}

pub fn run(args: &[String], instance_name: &str, smoke_test: bool) -> i32 {
    let info_path = arg_value(args, "--info").map(PathBuf::from);
    // RAII guard ensures the temp --info handoff file is always deleted on any return path.
    let _info_guard = TempFileGuard::new(info_path.clone());
    let parsed_parent_pid = arg_value(args, "--parent-pid")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let parent_pid = if parsed_parent_pid != 0 {
        parsed_parent_pid
    } else {
        crate::core::ipc::find_daemon_pid(instance_name)
    };

    let info: UpdateInfo = info_path
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| UpdateInfo {
            version: String::new(),
            tag_name: format!("v{APP_VERSION}"),
            title: format!("Scrshot v{APP_VERSION}"),
            release_notes: if smoke_test {
                "烟雾测试更新日志：界面、快捷键与稳定性检查通过。".into()
            } else {
                String::new()
            },
            asset_name: String::new(),
            size_bytes: 0,
            download_url: String::new(),
            has_update: false,
            published_at: String::new(),
            sha256: String::new(),
        });

    let cfg = AppConfig::load();
    let dark = cli_theme_override(is_dark_mode(cfg.theme_mode));
    let Ok(win) = UpdateWindow::new() else {
        return 1;
    };

    let has_remote_ver = info.has_update && !info.version.trim().is_empty();
    let has_download_url = !info.download_url.trim().is_empty();
    let can_update = has_remote_ver && has_download_url;

    win.global::<Theme>().invoke_sync_palette(dark);
    win.global::<Theme>()
        .set_reduce_motion(crate::core::theme::detect_reduce_motion());
    win.set_current_version(APP_VERSION.into());
    win.set_remote_version(if has_remote_ver {
        info.version.trim().into()
    } else {
        "".into()
    });
    win.set_can_update(can_update);
    win.set_asset_name(info.asset_name.clone().into());
    win.set_size_mb(format!("{:.1}", info.size_bytes as f64 / (1024.0 * 1024.0)).into());
    win.set_release_notes(
        if info.release_notes.trim().is_empty() {
            if has_remote_ver {
                format!("Scrshot v{} 更新。", info.version.trim())
            } else {
                format!("当前已安装最新版本 v{APP_VERSION}，暂无需要更新的内容。")
            }
        } else {
            info.release_notes.clone()
        }
        .into(),
    );

    let active_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>> = Arc::new(Mutex::new(None));
    let dl_seq = Arc::new(AtomicU64::new(0));
    let downloaded_zip: Arc<Mutex<Option<(PathBuf, TempFileGuard)>>> = Arc::new(Mutex::new(None));

    win.on_open_github(|| {
        open_url_in_browser("https://github.com/CnRuQi/Scrshot/releases");
    });

    {
        let weak = win.as_weak();
        let ac = active_cancel.clone();
        let seq_c = dl_seq.clone();
        win.on_cancel_clicked(move || {
            if let Some(w) = weak.upgrade() {
                if w.get_show_confirm() {
                    w.set_show_confirm(false);
                } else if w.get_is_downloading() {
                    seq_c.fetch_add(1, Ordering::SeqCst);
                    if let Some(flag) = ac.lock().unwrap_or_else(|e| e.into_inner()).take() {
                        flag.store(true, Ordering::Relaxed);
                    }
                    w.set_is_downloading(false);
                    w.set_progress_status("已取消下载".into());
                } else {
                    let _ = w.hide();
                    let _ = slint::quit_event_loop();
                }
            }
        });
    }

    {
        let weak = win.as_weak();
        win.on_start_update(move || {
            if let Some(w) = weak.upgrade() {
                if !has_download_url || !has_remote_ver {
                    w.set_error_text(
                        "当前更新缺少有效下载链接，请前往 GitHub 发布页手动下载。".into(),
                    );
                    return;
                }
                w.set_error_text("".into());
                w.set_show_confirm(true);
            }
        });
    }

    {
        let weak = win.as_weak();
        let info_c = info.clone();
        let args_c = args.to_vec();
        let ac = active_cancel.clone();
        let seq_c = dl_seq.clone();
        let dz = downloaded_zip.clone();
        win.on_confirm_download(move || {
            if info_c.download_url.trim().is_empty() {
                if let Some(w) = weak.upgrade() {
                    w.set_error_text("缺少更新包下载链接，请前往 GitHub 发布页手动下载。".into());
                }
                return;
            }
            if let Some(prev) = ac.lock().unwrap_or_else(|e| e.into_inner()).take() {
                prev.store(true, Ordering::Relaxed);
            }
            let my_flag = Arc::new(AtomicBool::new(false));
            *ac.lock().unwrap_or_else(|e| e.into_inner()) = Some(my_flag.clone());
            let my_seq = seq_c.fetch_add(1, Ordering::SeqCst) + 1;
            *dz.lock().unwrap_or_else(|e| e.into_inner()) = None;

            if let Some(w) = weak.upgrade() {
                w.set_is_downloading(true);
                w.set_is_downloaded(false);
                w.set_error_text("".into());
                w.set_progress(0.0);
                w.set_progress_status("正在建立连接…".into());
            }
            let weak_t = weak.clone();
            let info_t = info_c.clone();
            let mut cfg_t = AppConfig::load();
            apply_download_cli_overrides(&mut cfg_t, &args_c);
            let seq_t = seq_c.clone();
            let dz_t = dz.clone();
            std::thread::spawn(move || {
                let res = download_update_zip(&info_t, &cfg_t, my_flag, |prog| {
                    if seq_t.load(Ordering::SeqCst) != my_seq {
                        return;
                    }
                    let got = prog.downloaded_bytes;
                    let total = prog.total_bytes;
                    let pct = if total > 0 {
                        (got as f32 / total as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let msg = match prog.phase {
                        DownloadPhase::Connecting => "正在建立连接…".to_string(),
                        DownloadPhase::Reconnecting => prog.message.clone(),
                        DownloadPhase::Downloading => {
                            let got_mb = got as f64 / (1024.0 * 1024.0);
                            if total > 0 {
                                let total_mb = total as f64 / (1024.0 * 1024.0);
                                if prog.active_threads > 1 {
                                    format!(
                                        "正在下载 {got_mb:.1} / {total_mb:.1} MB ({:.2} MB/s · {} 线程)",
                                        prog.speed_mbs, prog.active_threads
                                    )
                                } else {
                                    format!(
                                        "正在下载 {got_mb:.1} / {total_mb:.1} MB ({:.2} MB/s)",
                                        prog.speed_mbs
                                    )
                                }
                            } else {
                                format!("正在下载 {got_mb:.1} MB ({:.2} MB/s)", prog.speed_mbs)
                            }
                        }
                    };
                    let w_ui = weak_t.clone();
                    let seq_cb = seq_t.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if seq_cb.load(Ordering::SeqCst) != my_seq {
                            return;
                        }
                        if let Some(w) = w_ui.upgrade() {
                            w.set_progress(pct);
                            w.set_progress_status(msg.into());
                        }
                    });
                });
                let w_ui = weak_t.clone();
                match res {
                    Ok(path) => {
                        let guard = TempFileGuard::from_path(path.clone());
                        if seq_t.load(Ordering::SeqCst) != my_seq {
                            drop(guard);
                            return;
                        }
                        *dz_t.lock().unwrap_or_else(|e| e.into_inner()) = Some((path, guard));
                        let seq_cb = seq_t.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if seq_cb.load(Ordering::SeqCst) != my_seq {
                                return;
                            }
                            if let Some(w) = w_ui.upgrade() {
                                w.set_is_downloading(false);
                                w.set_is_downloaded(true);
                                w.set_progress(1.0);
                                w.set_progress_status("下载完成，点击「重启并更新」即可自动完成升级".into());
                            }
                        });
                    }
                    Err(err) => {
                        if seq_t.load(Ordering::SeqCst) != my_seq {
                            return;
                        }
                        let seq_cb = seq_t.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if seq_cb.load(Ordering::SeqCst) != my_seq {
                                return;
                            }
                            if let Some(w) = w_ui.upgrade() {
                                w.set_is_downloading(false);
                                w.set_error_text(err.into());
                            }
                        });
                    }
                }
            });
        });
    }

    {
        let weak = win.as_weak();
        let dz = downloaded_zip.clone();
        let inst = instance_name.to_string();
        let tag_name = info.tag_name.clone();
        win.on_restart_and_update(move || {
            if !check_install_dir_writable() {
                let cfg_now = AppConfig::load();
                let tag = tag_name.clone();
                let dir_now = crate::core::paths::exe_dir();
                if let Some(w) = weak.upgrade() {
                    w.set_is_downloading(true);
                    w.set_error_text("".into());
                    w.set_progress_status(
                        "正在下载官方安装包并在当前目录覆盖升级（SHA-256 校验）…".into(),
                    );
                }
                let w_weak = weak.clone();
                std::thread::spawn(move || {
                    let res = download_and_launch_installer_in_place(&cfg_now, &tag, &dir_now);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w_weak.upgrade() {
                            w.set_is_downloading(false);
                            match res {
                                Ok(()) => {
                                    let _ = w.hide();
                                    let _ = slint::quit_event_loop();
                                }
                                Err(err) => w.set_error_text(err.into()),
                            }
                        }
                    });
                });
                return;
            }
            let zip_opt = dz
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|(p, _)| p.clone());
            let Some(zip_path) = zip_opt else { return };
            match execute_updater_and_restart(&zip_path, parent_pid) {
                Ok(()) => {
                    if let Some((_, mut guard)) =
                        dz.lock().unwrap_or_else(|e| e.into_inner()).take()
                    {
                        guard.disarm();
                    }
                    notify_daemon(&inst, WM_IPC_QUIT_FOR_UPDATE);
                    if let Some(w) = weak.upgrade() {
                        let _ = w.hide();
                    }
                    let _ = slint::quit_event_loop();
                }
                Err(err) => {
                    if let Some(w) = weak.upgrade() {
                        w.set_error_text(err.into());
                    }
                }
            }
        });
    }

    let rc = run_window(&win, dark, smoke_test);
    dl_seq.fetch_add(1, Ordering::SeqCst);
    if let Some(flag) = active_cancel
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    {
        flag.store(true, Ordering::Relaxed);
    }
    rc
}
