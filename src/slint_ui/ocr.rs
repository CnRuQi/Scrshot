use crate::core::char_edit::OcrResult;
use crate::core::clipboard::set_clipboard_text;
use crate::core::config::AppConfig;
use crate::core::fund_sniffer::sniff_fund;
use crate::core::image_exporter::{bgra_to_rgba, load_image_to_bgra};
use crate::core::ipc::{notify_daemon, WM_IPC_OPEN_PLUGINS};
use crate::core::ocr::{
    format_ocr_text, is_rapidocr_ready, is_windows_ocr_ready, recognize_with_engine,
    select_ocr_engine,
};
use crate::core::theme::is_dark_mode;
use crate::core::translation::{
    is_offline_translation_exe_ready, is_offline_translation_ready, language_pairs,
    translate_offline, translate_online,
};
use crate::slint_ui::{
    arg_value, cli_theme_override, copy_handler, open_url_in_browser, rgba_to_slint_image,
    run_window, TempFileGuard,
};
use crate::{OcrBox, OcrWindow, Theme};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

fn set_engine_list(win: &OcrWindow, rapid_ok: bool) {
    let engines = if rapid_ok {
        vec![
            SharedString::from("RapidOCR (离线)"),
            SharedString::from("Windows 原生"),
        ]
    } else {
        vec![
            SharedString::from("Windows 原生"),
            SharedString::from("RapidOCR (未安装)"),
        ]
    };
    win.set_engine_names(ModelRc::from(Rc::new(VecModel::from(engines))));
}

fn apply_trans_badge(w: &OcrWindow, mode_idx: i32, offline_ready: bool) {
    if mode_idx == 1 {
        // Offline tab uses local Ollama when the user runs it; otherwise seamlessly falls back online.
        w.set_trans_badge(
            if offline_ready {
                "Ollama本地"
            } else {
                "在线兜底"
            }
            .into(),
        );
        w.set_trans_badge_ok(true);
    } else {
        w.set_trans_badge("在线直连".into());
        w.set_trans_badge_ok(true);
    }
}

fn source_changed(w: &OcrWindow, text: &str) {
    let chars = text.chars().filter(|c| !c.is_whitespace()).count();
    let lines = if chars == 0 { 0 } else { text.lines().count() };
    w.set_stats_text(format!("字数: {chars}  |  行数: {lines}").into());

    // Keep an editable translation intact, but retire any pending result for the old source.
    w.set_is_translating(false);
    w.set_trans_error("".into());
    let hint = if w.get_translated_text().is_empty() {
        ""
    } else {
        "原文已更新，请重新翻译"
    };
    w.set_trans_elapsed(hint.into());
}

fn apply_ocr_result(
    w: &OcrWindow,
    res: &OcrResult,
    used_engine: &str,
    raw_slot: &Arc<Mutex<SharedString>>,
    fund_slot: &Arc<Mutex<String>>,
) {
    w.set_is_ocr_loading(false);
    let boxes: Vec<OcrBox> = if res.success {
        res.lines
            .iter()
            .map(|l| OcrBox {
                x: l.bounding_box.x.max(0) as f32,
                y: l.bounding_box.y.max(0) as f32,
                w: l.bounding_box.w.max(0) as f32,
                h: l.bounding_box.h.max(0) as f32,
            })
            .collect()
    } else {
        Vec::new()
    };
    w.set_boxes(ModelRc::from(Rc::new(VecModel::from(boxes))));

    if res.success {
        w.set_ocr_error("".into());
        w.set_ocr_error_action_label("".into());
        *raw_slot.lock().unwrap_or_else(|e| e.into_inner()) = res.full_text.as_str().into();
        let formatted = format_ocr_text(
            &res.full_text,
            w.get_merge_paragraphs(),
            w.get_remove_spaces(),
        );
        w.set_recognized_text(formatted.as_str().into());
        source_changed(w, &formatted);
        let sniff = sniff_fund(&formatted);
        if sniff.matched && !sniff.code.is_empty() {
            *fund_slot.lock().unwrap_or_else(|e| e.into_inner()) = sniff.code.clone();
            let lbl = if sniff.name.is_empty() {
                format!("查询基金 {}", sniff.code)
            } else {
                format!("{} ({})", sniff.name, sniff.code)
            };
            w.set_fund_label(lbl.into());
        } else {
            w.set_fund_label("".into());
        }
    } else {
        *raw_slot.lock().unwrap_or_else(|e| e.into_inner()) = SharedString::default();
        w.set_recognized_text("".into());
        w.set_ocr_error(format!("识别失败：{}", res.error_message).into());
        let rapid_now = is_rapidocr_ready();
        let action_lbl = if used_engine == "WindowsMedia" && rapid_now {
            "切换 RapidOCR"
        } else if !rapid_now {
            "安装 RapidOCR"
        } else {
            ""
        };
        w.set_ocr_error_action_label(action_lbl.into());
        source_changed(w, "");
        w.set_fund_label("".into());
    }
}

pub fn run(args: &[String], instance_name: &str, smoke_test: bool) -> i32 {
    let image_path = arg_value(args, "--image").map(PathBuf::from);
    let dpr = arg_value(args, "--dpr")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(1.0)
        .max(1.0);
    let delete_img = arg_value(args, "--delete-image").as_deref() == Some("1");
    // RAII guard ensures --delete-image temp handoff file is always deleted even on early error return.
    let mut img_guard = TempFileGuard::new(if delete_img { image_path.clone() } else { None });

    let mut cfg = AppConfig::load();
    let dark = cli_theme_override(is_dark_mode(cfg.theme_mode));
    let Ok(win) = OcrWindow::new() else {
        return 1;
    };
    win.global::<Theme>().invoke_sync_palette(dark);
    win.global::<Theme>()
        .set_reduce_motion(crate::core::theme::detect_reduce_motion());

    let rapid_ok = is_rapidocr_ready();
    let win_ocr_ok = if smoke_test {
        true
    } else {
        is_windows_ocr_ready()
    };
    let rapid_state = Arc::new(AtomicBool::new(rapid_ok));
    set_engine_list(&win, rapid_ok);
    let init_eng = select_ocr_engine(&cfg.ocr_preferred_engine, rapid_ok, win_ocr_ok);
    if !smoke_test && init_eng == "RapidOCR" && cfg.ocr_preferred_engine == "WindowsMedia" {
        cfg.ocr_preferred_engine = "RapidOCR".into();
        let _ = cfg.save();
    }
    win.set_engine_index(if rapid_ok && init_eng == "WindowsMedia" {
        1
    } else {
        0
    });

    let pairs: Vec<SharedString> = language_pairs()
        .iter()
        .map(|(_, _, label)| SharedString::from(*label))
        .collect();
    win.set_lang_pair_names(ModelRc::from(Rc::new(VecModel::from(pairs))));
    win.set_lang_pair_index(0);

    let loaded_img = image_path.as_ref().and_then(|p| load_image_to_bgra(p).ok());
    img_guard.cleanup_now();

    let img_data = loaded_img.map(|(pixels, w, h)| (Arc::new(pixels), w, h));
    if let Some((bgra, w, h)) = img_data.as_ref() {
        let rgba = bgra_to_rgba(bgra);
        win.set_preview_image(rgba_to_slint_image(&rgba, *w, *h));
        win.set_img_w((*w).max(1) as f32);
        win.set_img_h((*h).max(1) as f32);
    }

    // Fast non-blocking exe check for initial paint; probe Ollama asynchronously below.
    let exe_trans_ready = is_offline_translation_exe_ready();
    let trans_offline_state = Arc::new(AtomicBool::new(exe_trans_ready));
    let user_touched_trans_mode = Arc::new(AtomicBool::new(false));
    let init_trans_idx = 0; // 在线为主：默认进入在线直连 + 缓存通道
    win.set_trans_mode_index(init_trans_idx);
    apply_trans_badge(&win, init_trans_idx, exe_trans_ready);

    if !smoke_test && !exe_trans_ready {
        let w_probe = win.as_weak();
        let trans_st = trans_offline_state.clone();
        let touched = user_touched_trans_mode.clone();
        let prefer_offline = cfg.translation_preferred_mode == "Offline";
        std::thread::spawn(move || {
            let ready = is_offline_translation_ready();
            if !ready {
                return;
            }
            trans_st.store(true, Ordering::Release);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(w) = w_probe.upgrade() {
                    if prefer_offline && !touched.load(Ordering::Acquire) {
                        w.set_trans_mode_index(1);
                    }
                    let cur_mode = w.get_trans_mode_index().max(0);
                    apply_trans_badge(&w, cur_mode, true);
                }
            });
        });
    }

    let cache: Arc<Mutex<HashMap<String, OcrResult>>> = Arc::new(Mutex::new(HashMap::new()));
    let current_raw = Arc::new(Mutex::new(SharedString::default()));
    let fund_code: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let req_seq = Arc::new(AtomicU64::new(0));

    let launch_ocr = {
        let img_c = img_data.clone();
        let cache_c = cache.clone();
        let raw_c = current_raw.clone();
        let fund_c = fund_code.clone();
        let seq_c = req_seq.clone();
        let rapid_c = rapid_state.clone();
        move |w_weak: slint::Weak<OcrWindow>,
              engine_key: String,
              force_refresh: bool,
              allow_fallback: bool| {
            let my_seq = seq_c.fetch_add(1, Ordering::SeqCst) + 1;
            if !force_refresh {
                if let Some(hit) = cache_c
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&engine_key)
                    .cloned()
                {
                    if let Some(w) = w_weak.upgrade() {
                        apply_ocr_result(&w, &hit, &engine_key, &raw_c, &fund_c);
                    }
                    return;
                }
            }
            let Some((bgra, iw, ih)) = img_c.clone() else {
                if let Some(w) = w_weak.upgrade() {
                    w.set_is_ocr_loading(false);
                    w.set_ocr_error("未能加载截图图像数据".into());
                    w.set_ocr_error_action_label("".into());
                }
                return;
            };
            if let Some(w) = w_weak.upgrade() {
                w.set_is_ocr_loading(true);
                w.set_ocr_error("".into());
                w.set_ocr_error_action_label("".into());
                w.set_recognized_text("正在识别文字中…".into());
                w.set_fund_label("".into());
                source_changed(&w, "");
            }
            let cache_t = cache_c.clone();
            let raw_t = raw_c.clone();
            let fund_t = fund_c.clone();
            let seq_t = seq_c.clone();
            let rapid_t = rapid_c.clone();
            std::thread::spawn(move || {
                let (mut res, mut used) = recognize_with_engine(&engine_key, &bgra, iw, ih, dpr);
                if !res.success && allow_fallback {
                    if engine_key == "WindowsMedia" && is_rapidocr_ready() {
                        let (fb, fb_used) = recognize_with_engine("RapidOCR", &bgra, iw, ih, dpr);
                        if fb.success {
                            res = fb;
                            used = fb_used;
                        }
                    } else if engine_key == "RapidOCR" && is_windows_ocr_ready() {
                        let (fb, fb_used) =
                            recognize_with_engine("WindowsMedia", &bgra, iw, ih, dpr);
                        if fb.success {
                            res = fb;
                            used = fb_used;
                        }
                    }
                }
                if res.success {
                    cache_t
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(used.clone(), res.clone());
                }
                if seq_t.load(Ordering::SeqCst) != my_seq {
                    return;
                }
                let req_key = engine_key;
                let _ = slint::invoke_from_event_loop(move || {
                    if seq_t.load(Ordering::SeqCst) != my_seq {
                        return;
                    }
                    if let Some(w) = w_weak.upgrade() {
                        if res.success && used != req_key {
                            let now_ready = is_rapidocr_ready();
                            let prev_ready = rapid_t.swap(now_ready, Ordering::AcqRel);
                            if prev_ready != now_ready {
                                set_engine_list(&w, now_ready);
                            }
                            w.set_engine_index(if now_ready && used == "WindowsMedia" {
                                1
                            } else {
                                0
                            });
                        }
                        apply_ocr_result(&w, &res, &used, &raw_t, &fund_t);
                    }
                });
            });
        }
    };

    if !smoke_test && img_data.is_some() {
        launch_ocr(win.as_weak(), init_eng.to_string(), false, true);
    } else if smoke_test {
        win.set_is_ocr_loading(false);
        let text: SharedString =
            format!("Scrshot v{} OCR 烟雾测试", crate::core::config::APP_VERSION).into();
        *current_raw.lock().unwrap_or_else(|e| e.into_inner()) = text.clone();
        source_changed(&win, &text);
        win.set_recognized_text(text);
    } else {
        win.set_is_ocr_loading(false);
        win.set_recognized_text("".into());
    }

    {
        let weak = win.as_weak();
        let inst = instance_name.to_string();
        let launch_c = launch_ocr.clone();
        let rapid_c = rapid_state.clone();
        win.on_engine_changed(move |idx| {
            let now_ready = is_rapidocr_ready();
            let prev_ready = rapid_c.swap(now_ready, Ordering::AcqRel);
            if prev_ready != now_ready {
                if let Some(w) = weak.upgrade() {
                    set_engine_list(&w, now_ready);
                }
            }
            let safe_idx = idx.max(0);
            let key = if now_ready {
                if !prev_ready {
                    if let Some(w) = weak.upgrade() {
                        w.set_engine_index(0);
                    }
                    "RapidOCR"
                } else if safe_idx == 0 {
                    "RapidOCR"
                } else {
                    "WindowsMedia"
                }
            } else if safe_idx == 0 {
                "WindowsMedia"
            } else {
                notify_daemon(&inst, WM_IPC_OPEN_PLUGINS);
                if let Some(w) = weak.upgrade() {
                    w.set_engine_index(0);
                }
                return;
            };
            let mut c = AppConfig::load();
            c.ocr_preferred_engine = key.into();
            let _ = c.save();
            launch_c(weak.clone(), key.to_string(), false, false);
        });
    }

    {
        let weak = win.as_weak();
        let launch_c = launch_ocr.clone();
        let rapid_c = rapid_state.clone();
        win.on_retry_ocr_clicked(move || {
            let Some(w) = weak.upgrade() else { return };
            let now_ready = is_rapidocr_ready();
            let prev_ready = rapid_c.swap(now_ready, Ordering::AcqRel);
            if prev_ready != now_ready {
                set_engine_list(&w, now_ready);
                w.set_engine_index(0);
            }
            let safe_idx = w.get_engine_index().max(0);
            let key = if now_ready {
                if safe_idx == 0 {
                    "RapidOCR"
                } else {
                    "WindowsMedia"
                }
            } else {
                "WindowsMedia"
            };
            launch_c(weak.clone(), key.to_string(), true, false);
        });
    }

    {
        let weak = win.as_weak();
        let inst = instance_name.to_string();
        let launch_c = launch_ocr.clone();
        let rapid_c = rapid_state.clone();
        win.on_ocr_error_action_clicked(move || {
            if is_rapidocr_ready() {
                let prev_ready = rapid_c.swap(true, Ordering::AcqRel);
                if let Some(w) = weak.upgrade() {
                    if !prev_ready {
                        set_engine_list(&w, true);
                    }
                    w.set_engine_index(0);
                }
                let mut c = AppConfig::load();
                c.ocr_preferred_engine = "RapidOCR".into();
                let _ = c.save();
                launch_c(weak.clone(), "RapidOCR".to_string(), false, false);
            } else {
                notify_daemon(&inst, WM_IPC_OPEN_PLUGINS);
            }
        });
    }

    {
        let weak = win.as_weak();
        let raw_c = current_raw.clone();
        win.on_original_edited(move |text| {
            let Some(w) = weak.upgrade() else { return };
            source_changed(&w, &text);
            // Subsequent formatting should use the edited text, not the initial OCR result.
            *raw_c.lock().unwrap_or_else(|e| e.into_inner()) = text;
        });
    }

    {
        let weak = win.as_weak();
        win.on_format_changed(move |merge, strip| {
            let Some(w) = weak.upgrade() else { return };
            let source = current_raw
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if w.get_is_ocr_loading() || source.is_empty() {
                return;
            }
            let formatted = format_ocr_text(&source, merge, strip);
            if formatted != w.get_recognized_text().as_str() {
                source_changed(&w, &formatted);
                w.set_recognized_text(formatted.into());
            }
        });
    }

    {
        let weak = win.as_weak();
        let trans_st = trans_offline_state.clone();
        let touched = user_touched_trans_mode.clone();
        win.on_trans_mode_changed(move |idx| {
            touched.store(true, Ordering::Release);
            let safe_idx = idx.max(0);
            let mut c = AppConfig::load();
            c.translation_preferred_mode = if safe_idx == 1 {
                "Offline".into()
            } else {
                "Online".into()
            };
            let _ = c.save();
            let exe_ok = is_offline_translation_exe_ready();
            let cached_ok = exe_ok || trans_st.load(Ordering::Acquire);
            if let Some(w) = weak.upgrade() {
                apply_trans_badge(&w, safe_idx, cached_ok);
            }
            if safe_idx == 1 && !exe_ok {
                let w_probe = weak.clone();
                let trans_t = trans_st.clone();
                std::thread::spawn(move || {
                    let ready = is_offline_translation_ready();
                    trans_t.store(ready, Ordering::Release);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = w_probe.upgrade() {
                            if w.get_trans_mode_index().max(0) == 1 {
                                apply_trans_badge(&w, 1, ready);
                            }
                        }
                    });
                });
            }
        });
    }

    {
        let weak = win.as_weak();
        let translation_seq = Arc::new(AtomicU64::new(0));
        let mut active_pair = None;
        win.on_translate_clicked(move || {
            let Some(w) = weak.upgrade() else { return };
            let src_text = w.get_recognized_text();
            if src_text.trim().is_empty() || w.get_is_ocr_loading() {
                return;
            }
            let pairs_slice = language_pairs();
            let pair_idx = w.get_lang_pair_index().max(0) as usize;
            let Some(&(src_l, tgt_l, _)) =
                pairs_slice.get(pair_idx).or_else(|| pairs_slice.first())
            else {
                w.set_trans_error("无可用语言对配置".into());
                return;
            };
            let mode_idx = w.get_trans_mode_index().max(0);
            if w.get_is_translating() && active_pair == Some((mode_idx, pair_idx)) {
                return;
            }
            active_pair = Some((mode_idx, pair_idx));
            user_touched_trans_mode.store(true, Ordering::Release);
            let seq = translation_seq.clone();
            let request = seq.fetch_add(1, Ordering::SeqCst) + 1;
            let previous_translation = w.get_translated_text();
            w.set_is_translating(true);
            w.set_trans_error("".into());
            let w_weak = weak.clone();
            let cfg_now = AppConfig::load();
            std::thread::spawn(move || {
                let res = if mode_idx == 1 {
                    translate_offline(&src_text, src_l, tgt_l)
                } else {
                    translate_online(&src_text, src_l, tgt_l, &cfg_now)
                };
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(w) = w_weak.upgrade() else { return };
                    if seq.load(Ordering::SeqCst) != request || !w.get_is_translating() {
                        return;
                    }
                    w.set_is_translating(false);
                    if w.get_recognized_text() != src_text
                        || w.get_trans_mode_index().max(0) != mode_idx
                        || w.get_lang_pair_index().max(0) as usize != pair_idx
                    {
                        return;
                    }
                    if w.get_translated_text() != previous_translation {
                        w.set_trans_elapsed("已保留手动编辑的译文".into());
                        return;
                    }
                    if res.success {
                        w.set_translated_text(res.translated_text.into());
                        if res.already_target {
                            w.set_trans_elapsed(res.engine_name.into());
                        } else {
                            w.set_trans_elapsed(
                                format!("{} · {} ms", res.engine_name, res.elapsed_ms).into(),
                            );
                        }
                    } else {
                        w.set_trans_error(format!("翻译失败：{}", res.error_message).into());
                        w.set_trans_elapsed("".into());
                    }
                });
            });
        });
    }

    win.on_copy_orig_clicked(copy_handler(
        &win,
        win.get_copy_orig_label(),
        OcrWindow::set_copy_orig_label,
        set_clipboard_text,
    ));
    win.on_copy_trans_clicked(copy_handler(
        &win,
        win.get_copy_trans_label(),
        OcrWindow::set_copy_trans_label,
        set_clipboard_text,
    ));

    {
        let fc = fund_code.clone();
        win.on_fund_clicked(move || {
            let code = fc.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if !code.is_empty() {
                let _ = set_clipboard_text(&code);
                open_url_in_browser(&format!(
                    "https://www.baidu.com/s?wd={code}%E5%9F%BA%E9%87%91"
                ));
            }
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
        win.on_close_clicked(move || {
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
            let _ = slint::quit_event_loop();
        });
    }

    run_window(&win, dark, smoke_test)
}
