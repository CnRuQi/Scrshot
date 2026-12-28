use crate::core::clipboard::set_clipboard_text;
use crate::core::config::AppConfig;
use crate::core::formula::{
    is_offline_formula_ready, recognize_formula, render_formula_png, to_block_markdown,
    to_word_mathml,
};
use crate::core::image_exporter::{bgra_to_rgba, load_image_to_bgra};
use crate::core::ipc::{notify_daemon, WM_IPC_OPEN_PLUGINS};
use crate::core::theme::is_dark_mode;
use crate::slint_ui::{arg_value, cli_theme_override, rgba_to_slint_image, run_window, TempFileGuard};
use crate::{FormulaWindow, Theme};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

pub fn run(args: &[String], instance_name: &str, smoke_test: bool) -> i32 {
    let image_path = arg_value(args, "--image").map(PathBuf::from);
    let delete_img = arg_value(args, "--delete-image").as_deref() == Some("1");
    // RAII guard ensures --delete-image temp handoff file is always deleted even on early error return.
    let mut img_guard = TempFileGuard::new(if delete_img { image_path.clone() } else { None });

    let cfg = AppConfig::load();
    let dark = cli_theme_override(is_dark_mode(cfg.theme_mode));
    let Ok(win) = FormulaWindow::new() else {
        return 1;
    };
    win.global::<Theme>().invoke_sync_palette(dark);
    win.global::<Theme>().set_reduce_motion(crate::core::theme::detect_reduce_motion());
    win.set_token_input(cfg.simple_tex_token.clone().into());
    win.set_no_token_banner(cfg.simple_tex_token.trim().is_empty());

    let offline_ready = is_offline_formula_ready();
    let channels = vec![
        SharedString::from("在线云端通道"),
        SharedString::from(if offline_ready { "本地离线插件 (就绪)" } else { "本地离线插件 (未安装)" }),
    ];
    win.set_channel_names(ModelRc::from(Rc::new(VecModel::from(channels))));
    let init_ch = if cfg.formula_preferred_mode == "Offline" && offline_ready { 1 } else { 0 };
    win.set_channel_index(init_ch);
    win.set_show_online_render_btn(init_ch == 1);

    let loaded = image_path.as_ref().and_then(|p| load_image_to_bgra(p).ok());
    img_guard.cleanup_now();

    let img_arc = Arc::new(loaded);
    if let Some((bgra, w, h)) = img_arc.as_ref() {
        let rgba = bgra_to_rgba(bgra);
        win.set_source_image(rgba_to_slint_image(&rgba, *w, *h));
    }

    let req_seq = Arc::new(AtomicU64::new(0));

    let trigger_render = {
        let seq_r = req_seq.clone();
        move |w_weak: slint::Weak<FormulaWindow>, latex: String, my_seq: u64| {
            if latex.trim().is_empty() {
                return;
            }
            let cfg_now = AppConfig::load();
            let seq_t = seq_r.clone();
            std::thread::spawn(move || {
                let res = render_formula_png(&latex, &cfg_now);
                if seq_t.load(Ordering::SeqCst) != my_seq {
                    return;
                }
                match res {
                    Ok(png) => match image::load_from_memory(&png) {
                        Ok(img) => {
                            let rgba = img.to_rgba8();
                            let (rw, rh) = rgba.dimensions();
                            let raw = rgba.into_raw();
                            let _ = slint::invoke_from_event_loop(move || {
                                if seq_t.load(Ordering::SeqCst) != my_seq {
                                    return;
                                }
                                if let Some(w) = w_weak.upgrade() {
                                    w.set_rendered_image(rgba_to_slint_image(&raw, rw, rh));
                                    w.set_has_rendered_image(true);
                                }
                            });
                        }
                        Err(e) => {
                            let _ = slint::invoke_from_event_loop(move || {
                                if seq_t.load(Ordering::SeqCst) != my_seq {
                                    return;
                                }
                                if let Some(w) = w_weak.upgrade() {
                                    w.set_has_rendered_image(false);
                                    w.set_render_placeholder(format!("预览图像解码失败：{e}").into());
                                }
                            });
                        }
                    },
                    Err(e) => {
                        let _ = slint::invoke_from_event_loop(move || {
                            if seq_t.load(Ordering::SeqCst) != my_seq {
                                return;
                            }
                            if let Some(w) = w_weak.upgrade() {
                                w.set_has_rendered_image(false);
                                w.set_render_placeholder(format!("在线预览渲染失败：{e}").into());
                            }
                        });
                    }
                }
            });
        }
    };

    let start_rec = {
        let img_c = img_arc.clone();
        let seq_c = req_seq.clone();
        let tr = trigger_render.clone();
        move |w_weak: slint::Weak<FormulaWindow>, mode: &'static str| {
            let Some((bgra, iw, ih)) = img_c.as_ref().clone() else {
                if let Some(w) = w_weak.upgrade() {
                    w.set_is_loading(false);
                    w.set_error_kind(3);
                    w.set_status_text("未加载公式图像".into());
                    w.set_render_placeholder("未能加载选区原图，请重新截图".into());
                }
                return;
            };
            let my_seq = seq_c.fetch_add(1, Ordering::SeqCst) + 1;
            if let Some(w) = w_weak.upgrade() {
                w.set_is_loading(true);
                w.set_error_kind(0);
                w.set_status_text("正在识别数学公式…".into());
                w.set_has_rendered_image(false);
                w.set_render_placeholder("识别中…".into());
                w.set_show_online_render_btn(mode == "Offline");
            }
            let seq_t = seq_c.clone();
            let tr_t = tr.clone();
            let cfg_now = AppConfig::load();
            std::thread::spawn(move || {
                let res = recognize_formula(&bgra, iw, ih, mode, &cfg_now);
                if seq_t.load(Ordering::SeqCst) != my_seq {
                    return; // Stale request guard
                }
                let w_ui = w_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if seq_t.load(Ordering::SeqCst) != my_seq {
                        return;
                    }
                    if let Some(w) = w_ui.upgrade() {
                        w.set_is_loading(false);
                        if res.success {
                            w.set_error_kind(0);
                            w.set_latex_text(res.latex.clone().into());
                            w.set_status_text(format!("{} · {} ms", res.engine_name, res.elapsed_ms).into());
                            if res.is_offline {
                                w.set_channel_index(1);
                                w.set_no_token_banner(false);
                                w.set_error_kind(2);
                                w.set_render_placeholder("离线模式已禁用自动外发，可点击右上角「在线渲染预览」".into());
                                w.set_show_online_render_btn(true);
                            } else {
                                tr_t(w_weak.clone(), res.latex, my_seq);
                            }
                        } else {
                            let show_tok = res.is_auth_error
                                || (cfg_now.simple_tex_token.trim().is_empty() && mode == "Online");
                            if res.is_auth_error {
                                w.set_no_token_banner(true);
                            }
                            w.set_error_kind(if show_tok { 1 } else { 3 });
                            w.set_status_text(res.engine_name.into());
                            w.set_render_placeholder(res.error_message.into());
                        }
                    }
                });
            });
        }
    };

    if !smoke_test && img_arc.is_some() {
        start_rec(win.as_weak(), if init_ch == 1 { "Offline" } else { "Online" });
    } else if smoke_test {
        win.set_is_loading(false);
        win.set_latex_text(r"\int_0^\infty e^{-x^2} dx = \frac{\sqrt{\pi}}{2}".into());
        win.set_status_text("烟雾测试".into());
    } else {
        win.set_is_loading(false);
        win.set_status_text("等待选区图像".into());
    }

    {
        let weak = win.as_weak();
        let inst = instance_name.to_string();
        let sr = start_rec.clone();
        win.on_channel_changed(move |idx| {
            let safe_idx = idx.max(0);
            if safe_idx == 1 && !is_offline_formula_ready() {
                notify_daemon(&inst, WM_IPC_OPEN_PLUGINS);
                if let Some(w) = weak.upgrade() {
                    w.set_channel_index(0);
                }
                return;
            }
            let mode = if safe_idx == 1 { "Offline" } else { "Online" };
            let mut c = AppConfig::load();
            c.formula_preferred_mode = mode.into();
            let _ = c.save();
            sr(weak.clone(), mode);
        });
    }

    {
        let weak = win.as_weak();
        let sr = start_rec.clone();
        win.on_retry_clicked(move || {
            let mode = if let Some(w) = weak.upgrade() {
                if w.get_channel_index().max(0) == 1 { "Offline" } else { "Online" }
            } else {
                "Online"
            };
            sr(weak.clone(), mode);
        });
    }

    {
        let weak = win.as_weak();
        let sr = start_rec.clone();
        win.on_save_token(move |tok| {
            let trimmed = tok.trim().to_string();
            let mut c = AppConfig::load();
            c.simple_tex_token = trimmed.clone();
            let _ = c.save();
            let mode = if let Some(w) = weak.upgrade() {
                w.set_no_token_banner(trimmed.is_empty());
                if w.get_channel_index().max(0) == 1 { "Offline" } else { "Online" }
            } else {
                "Online"
            };
            sr(weak.clone(), mode);
        });
    }

    {
        let inst = instance_name.to_string();
        win.on_open_plugins_clicked(move || {
            notify_daemon(&inst, WM_IPC_OPEN_PLUGINS);
        });
    }

    {
        let weak = win.as_weak();
        let tr = trigger_render.clone();
        let seq_c = req_seq.clone();
        win.on_online_render_clicked(move |latex| {
            if !latex.trim().is_empty() {
                let cur_seq = seq_c.load(Ordering::SeqCst);
                tr(weak.clone(), latex.to_string(), cur_seq);
            }
        });
    }

    {
        let weak = win.as_weak();
        win.on_copy_latex_clicked(move |txt| {
            let _ = set_clipboard_text(txt.trim());
            if let Some(w) = weak.upgrade() {
                w.set_copy_latex_label("已复制".into());
                let w2 = weak.clone();
                slint::Timer::single_shot(std::time::Duration::from_millis(1400), move || {
                    if let Some(ww) = w2.upgrade() { ww.set_copy_latex_label("复制 LaTeX".into()); }
                });
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_copy_md_clicked(move |txt| {
            let _ = set_clipboard_text(&to_block_markdown(txt.as_str()));
            if let Some(w) = weak.upgrade() {
                w.set_copy_md_label("已复制".into());
                let w2 = weak.clone();
                slint::Timer::single_shot(std::time::Duration::from_millis(1400), move || {
                    if let Some(ww) = w2.upgrade() { ww.set_copy_md_label("复制 Markdown".into()); }
                });
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_copy_word_clicked(move |txt| {
            let _ = set_clipboard_text(&to_word_mathml(txt.as_str()));
            if let Some(w) = weak.upgrade() {
                w.set_copy_word_label("已复制".into());
                let w2 = weak.clone();
                slint::Timer::single_shot(std::time::Duration::from_millis(1400), move || {
                    if let Some(ww) = w2.upgrade() { ww.set_copy_word_label("复制 Word 公式".into()); }
                });
            }
        });
    }

    {
        let weak = win.as_weak();
        win.on_close_clicked(move || {
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
            let _ = slint::quit_event_loop();
        });
    }

    run_window(&win, dark, smoke_test)
}
