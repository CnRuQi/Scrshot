use crate::core::config::AppConfig;
use crate::core::image_exporter::save_multi_frame_gif;
use crate::core::save_path::{
    build_base_dir, build_unique_save_path, is_auto_save_enabled, pick_save_file_dialog,
    remember_saved_path,
};
use crate::core::screen_capturer::{capture_rect_physical, monitor_at_rect, trim_working_set};
use crate::core::smart_snapper::RectI;
use crate::core::theme::{current_is_dark, palette_for};
use crate::native_ui::save_toast::show_save_toast;
use chrono::Local;
use std::sync::Mutex;
use std::time::Instant;

const TIMER_GIF: usize = 2;
const HK_ESC: i32 = 9102;
const MAX_FRAMES: usize = 500;
const MAX_GIF_BYTES: usize = 256 * 1024 * 1024;
const SHADOW_M: i32 = 8;

struct GifSession {
    capture_rect: RectI,
    outline_hwnd: isize,
    bar_hwnd: isize,
    bar_w: i32,
    bar_h: i32,
    action_rect: RectI,
    cancel_rect: RectI,
    hover_btn: i32,
    pressed_btn: i32,
    recording: bool,
    started_at: Option<Instant>,
    frames: Vec<Vec<u8>>,
    total_bytes: usize,
    frame_w: usize,
    frame_h: usize,
    scale: f32,
    dark: bool,
}

static GIF_STATE: Mutex<Option<GifSession>> = Mutex::new(None);

#[cfg(windows)]
pub fn start_gif_recorder(capture_rect: RectI) {
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, HOT_KEY_MODIFIERS};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, LoadCursorW, RegisterClassW, SetWindowDisplayAffinity, ShowWindow,
        IDC_ARROW, SW_SHOWNOACTIVATE, WINDOW_DISPLAY_AFFINITY, WNDCLASSW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };
    const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;

    stop_gif_recorder();
    let norm = capture_rect.normalized();
    if norm.w < 20 || norm.h < 20 {
        return;
    }
    let mon = monitor_at_rect(norm);
    let scale = mon.as_ref().map_or(1.0, |m| m.scale()) as f32;
    let work = mon
        .map(|m| m.work_rect)
        .unwrap_or(RectI::new(0, 0, 1920, 1080));
    let dark = current_is_dark();

    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let out_cls: Vec<u16> = "ScrshotGifOutline\0".encode_utf16().collect();
    let bar_cls: Vec<u16> = "ScrshotGifBar\0".encode_utf16().collect();
    unsafe {
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(gif_outline_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(out_cls.as_ptr()),
            ..Default::default()
        });
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(gif_bar_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(bar_cls.as_ptr()),
            ..Default::default()
        });
    }

    let Ok(outline_hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            PCWSTR(out_cls.as_ptr()),
            PCWSTR(out_cls.as_ptr()),
            WS_POPUP,
            norm.x - 4,
            norm.y - 4,
            norm.w + 8,
            norm.h + 8,
            None,
            None,
            Some(hinst.into()),
            None,
        )
    }) else {
        return;
    };

    let bar_w = (380.0 * scale).round() as i32 + SHADOW_M * 2;
    let bar_h = (40.0 * scale).round() as i32 + SHADOW_M * 2;
    let mut bx = norm.center().0 - bar_w / 2;
    let mut by = norm.bottom() + (12.0 * scale).round() as i32;
    if by + bar_h > work.bottom() - 10 {
        by = norm.y - bar_h - (12.0 * scale).round() as i32;
    }
    bx = bx.clamp(work.x + 10, (work.right() - bar_w - 10).max(work.x + 10));
    by = by.clamp(work.y + 10, (work.bottom() - bar_h - 10).max(work.y + 10));

    let Ok(bar_hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(bar_cls.as_ptr()),
            PCWSTR(bar_cls.as_ptr()),
            WS_POPUP,
            bx,
            by,
            bar_w,
            bar_h,
            None,
            None,
            Some(hinst.into()),
            None,
        )
    }) else {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(outline_hwnd);
        }
        return;
    };

    unsafe {
        let _ = SetWindowDisplayAffinity(
            outline_hwnd,
            WINDOW_DISPLAY_AFFINITY(WDA_EXCLUDEFROMCAPTURE),
        );
        let _ = SetWindowDisplayAffinity(bar_hwnd, WINDOW_DISPLAY_AFFINITY(WDA_EXCLUDEFROMCAPTURE));
        let _ = RegisterHotKey(Some(bar_hwnd), HK_ESC, HOT_KEY_MODIFIERS(0), 0x1B);
    }

    let cancel_w = (54.0 * scale).round() as i32;
    let action_w = (88.0 * scale).round() as i32;
    let btn_h = (26.0 * scale).round() as i32;
    let btn_y = (bar_h - btn_h) / 2;
    let cancel_x = bar_w - SHADOW_M - (8.0 * scale).round() as i32 - cancel_w;
    let action_x = cancel_x - (8.0 * scale).round() as i32 - action_w;

    {
        let mut g = GIF_STATE.lock().unwrap_or_else(|e| e.into_inner());
        *g = Some(GifSession {
            capture_rect: norm,
            outline_hwnd: outline_hwnd.0 as isize,
            bar_hwnd: bar_hwnd.0 as isize,
            bar_w,
            bar_h,
            action_rect: RectI::new(action_x, btn_y, action_w, btn_h),
            cancel_rect: RectI::new(cancel_x, btn_y, cancel_w, btn_h),
            hover_btn: 0,
            pressed_btn: 0,
            recording: false,
            started_at: None,
            frames: Vec::new(),
            total_bytes: 0,
            frame_w: 0,
            frame_h: 0,
            scale,
            dark,
        });
    }

    render_gif_outline(
        outline_hwnd,
        norm.w + 8,
        norm.h + 8,
        norm.x - 4,
        norm.y - 4,
        false,
        dark,
    );
    render_gif_bar(bar_hwnd, bx, by);
    unsafe {
        let _ = ShowWindow(outline_hwnd, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(bar_hwnd, SW_SHOWNOACTIVATE);
    }
}

#[cfg(windows)]
pub fn stop_gif_recorder() {
    let taken = GIF_STATE.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(s) = taken {
        unsafe {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey;
            use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, KillTimer};
            let bh = HWND(s.bar_hwnd as _);
            let _ = UnregisterHotKey(Some(bh), HK_ESC);
            let _ = KillTimer(Some(bh), TIMER_GIF);
            let _ = DestroyWindow(bh);
            let _ = DestroyWindow(HWND(s.outline_hwnd as _));
        }
        trim_working_set();
    }
}

#[cfg(windows)]
fn render_gif_outline(
    hwnd: windows::Win32::Foundation::HWND,
    w: i32,
    h: i32,
    x: i32,
    y: i32,
    recording: bool,
    dark: bool,
) {
    use windows::Win32::Foundation::{COLORREF, POINT, SIZE};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
        AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

    if w <= 0 || h <= 0 {
        return;
    }
    let Some(buf_len) = (w as usize)
        .checked_mul(h as usize)
        .and_then(|v| v.checked_mul(4))
    else {
        return;
    };
    let pal = palette_for(dark);
    let color = if recording { pal.danger } else { pal.warning };
    let a = 235u16;
    let cr = ((((color >> 16) & 0xFF) as u16 * a + 127) / 255) as u8;
    let cg = ((((color >> 8) & 0xFF) as u16 * a + 127) / 255) as u8;
    let cb = (((color & 0xFF) as u16 * a + 127) / 255) as u8;
    let mut buf = vec![0u8; buf_len];
    for py in 0..h as usize {
        for px in 0..w as usize {
            let on_tb = py < 2 || py >= h as usize - 2;
            let on_lr = px < 2 || px >= w as usize - 2;
            let dash = if on_tb {
                (px / 6) % 2 == 0
            } else if on_lr {
                (py / 6) % 2 == 0
            } else {
                false
            };
            if dash {
                let i = (py * w as usize + px) * 4;
                buf[i] = cb;
                buf[i + 1] = cg;
                buf[i + 2] = cr;
                buf[i + 3] = a as u8;
            }
        }
    }
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        if let Ok(hbm) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bits.is_null() {
                let old = SelectObject(dc, hbm.into());
                std::ptr::copy_nonoverlapping(buf.as_ptr(), bits.cast::<u8>(), buf.len());
                let dst = POINT { x, y };
                let src = POINT { x: 0, y: 0 };
                let sz = SIZE { cx: w, cy: h };
                let bf = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    hwnd,
                    None,
                    Some(&dst),
                    Some(&sz),
                    Some(dc),
                    Some(&src),
                    COLORREF(0),
                    Some(&bf),
                    ULW_ALPHA,
                );
                SelectObject(dc, old);
            }
            let _ = DeleteObject(hbm.into());
        }
        let _ = DeleteDC(dc);
    }
}

#[cfg(windows)]
fn render_gif_bar(hwnd: windows::Win32::Foundation::HWND, x: i32, y: i32) {
    use crate::native_ui::annotations::{d2d_color, with_d2d_dw};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{COLORREF, POINT, RECT, SIZE};
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_RECT_F,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_RENDER_TARGET_PROPERTIES,
        D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
        AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};
    use windows_numerics::Vector2;

    let info = {
        let g = GIF_STATE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(s) = g.as_ref() else { return };
        let secs = s.started_at.map_or(0, |t| t.elapsed().as_secs());
        (
            s.bar_w,
            s.bar_h,
            s.action_rect,
            s.cancel_rect,
            s.hover_btn,
            s.pressed_btn,
            s.recording,
            secs,
            s.frames.len(),
            s.capture_rect,
            s.scale,
            s.dark,
        )
    };
    let (w, h, ar, cr, hover, pressed, rec, secs, nf, cap_r, sc, dark) = info;
    if w <= 0 || h <= 0 {
        return;
    }
    let pal = palette_for(dark);

    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        if let Ok(hbm) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bits.is_null() {
                let old = SelectObject(dc, hbm.into());
                let drawn = with_d2d_dw(|d2d, dw| {
                    let rtp = D2D1_RENDER_TARGET_PROPERTIES {
                        r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                        },
                        dpiX: 96.0,
                        dpiY: 96.0,
                        usage: D2D1_RENDER_TARGET_USAGE_NONE,
                        ..Default::default()
                    };
                    if let Ok(rt) = d2d.CreateDCRenderTarget(&rtp) {
                        let rc = RECT {
                            left: 0,
                            top: 0,
                            right: w,
                            bottom: h,
                        };
                        if rt.BindDC(dc, &rc).is_ok() {
                            rt.BeginDraw();
                            rt.Clear(Some(&d2d_color(0, 0.0)));
                            let pr = D2D_RECT_F {
                                left: SHADOW_M as f32,
                                top: SHADOW_M as f32,
                                right: (w - SHADOW_M) as f32,
                                bottom: (h - SHADOW_M) as f32,
                            };
                            let rad = (18.0 * sc).min((pr.bottom - pr.top) * 0.5);
                            let btn_rad = (11.0 * sc).min((ar.h as f32) * 0.5);
                            for r in (1..=3).rev() {
                                let ratio = 1.0 - (r as f32 / 4.0);
                                let a = (if dark { 0.14 } else { 0.08 }) * ratio;
                                if let Ok(sb) = rt.CreateSolidColorBrush(&d2d_color(0, a), None) {
                                    let rf = r as f32 * 1.4;
                                    rt.FillRoundedRectangle(
                                        &D2D1_ROUNDED_RECT {
                                            rect: D2D_RECT_F {
                                                left: pr.left - rf,
                                                top: pr.top - rf * 0.5 + 1.5 * sc,
                                                right: pr.right + rf,
                                                bottom: pr.bottom + rf + 1.5 * sc,
                                            },
                                            radiusX: rad + rf * 0.5,
                                            radiusY: rad + rf * 0.5,
                                        },
                                        &sb,
                                    );
                                }
                            }
                            if let (Ok(bg), Ok(bd), Ok(hl)) = (
                                rt.CreateSolidColorBrush(&d2d_color(pal.card, 1.0), None),
                                rt.CreateSolidColorBrush(&d2d_color(pal.card_border, 0.95), None),
                                rt.CreateSolidColorBrush(
                                    &d2d_color(0xFFFFFF, if dark { 0.10 } else { 0.68 }),
                                    None,
                                ),
                            ) {
                                let rr = D2D1_ROUNDED_RECT {
                                    rect: pr,
                                    radiusX: rad,
                                    radiusY: rad,
                                };
                                rt.FillRoundedRectangle(&rr, &bg);
                                rt.DrawLine(
                                    Vector2 {
                                        X: pr.left + rad,
                                        Y: pr.top + 1.0,
                                    },
                                    Vector2 {
                                        X: pr.right - rad,
                                        Y: pr.top + 1.0,
                                    },
                                    &hl,
                                    1.0,
                                    None,
                                );
                                rt.DrawRoundedRectangle(&rr, &bd, 1.0, None);
                            }
                            if let Ok(db) = rt.CreateSolidColorBrush(
                                &d2d_color(if rec { pal.danger } else { pal.warning }, 1.0),
                                None,
                            ) {
                                let cy = (pr.top + pr.bottom) * 0.5;
                                rt.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: Vector2 {
                                            X: pr.left + 16.0 * sc,
                                            Y: cy,
                                        },
                                        radiusX: 4.5 * sc,
                                        radiusY: 4.5 * sc,
                                    },
                                    &db,
                                );
                            }
                            let fam: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
                            let loc: Vec<u16> = "zh-CN\0".encode_utf16().collect();
                            let status = if rec {
                                format!("录制中 {:02}:{:02} ({nf}帧)", secs / 60, secs % 60)
                            } else {
                                format!("录制区域: {}×{}", cap_r.w, cap_r.h)
                            };
                            if let (Ok(tf), Ok(tb)) = (
                                dw.CreateTextFormat(
                                    PCWSTR(fam.as_ptr()),
                                    None,
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    DWRITE_FONT_STYLE_NORMAL,
                                    DWRITE_FONT_STRETCH_NORMAL,
                                    12.0 * sc,
                                    PCWSTR(loc.as_ptr()),
                                ),
                                rt.CreateSolidColorBrush(&d2d_color(pal.text_primary, 1.0), None),
                            ) {
                                let _ = tf.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                                let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                                let sw: Vec<u16> = status.encode_utf16().collect();
                                rt.DrawText(
                                    &sw,
                                    &tf,
                                    &D2D_RECT_F {
                                        left: pr.left + 28.0 * sc,
                                        top: pr.top,
                                        right: ar.x as f32 - 6.0 * sc,
                                        bottom: pr.bottom,
                                    },
                                    &tb,
                                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                            let (act_bg, act_txt) = if rec {
                                (
                                    if pressed == 1 && hover == 1 {
                                        pal.primary_pressed
                                    } else if hover == 1 {
                                        pal.primary_hover
                                    } else {
                                        pal.primary
                                    },
                                    "停止并保存",
                                )
                            } else {
                                (
                                    if pressed == 1 && hover == 1 {
                                        pal.danger_pressed
                                    } else if hover == 1 {
                                        pal.danger_hover
                                    } else {
                                        pal.danger
                                    },
                                    "开始录制",
                                )
                            };
                            if let (Ok(ab), Ok(wb)) = (
                                rt.CreateSolidColorBrush(&d2d_color(act_bg, 1.0), None),
                                rt.CreateSolidColorBrush(&d2d_color(0xFFFFFF, 1.0), None),
                            ) {
                                let br = D2D_RECT_F {
                                    left: ar.x as f32,
                                    top: ar.y as f32,
                                    right: ar.right() as f32,
                                    bottom: ar.bottom() as f32,
                                };
                                rt.FillRoundedRectangle(
                                    &D2D1_ROUNDED_RECT {
                                        rect: br,
                                        radiusX: btn_rad,
                                        radiusY: btn_rad,
                                    },
                                    &ab,
                                );
                                if let Ok(bf) = dw.CreateTextFormat(
                                    PCWSTR(fam.as_ptr()),
                                    None,
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    DWRITE_FONT_STYLE_NORMAL,
                                    DWRITE_FONT_STRETCH_NORMAL,
                                    11.5 * sc,
                                    PCWSTR(loc.as_ptr()),
                                ) {
                                    let _ = bf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                                    let _ =
                                        bf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                                    let tw: Vec<u16> = act_txt.encode_utf16().collect();
                                    rt.DrawText(
                                        &tw,
                                        &bf,
                                        &br,
                                        &wb,
                                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                                        DWRITE_MEASURING_MODE_NATURAL,
                                    );
                                }
                            }
                            let cancel_bg = if pressed == 2 && hover == 2 {
                                pal.control_pressed
                            } else if hover == 2 {
                                pal.control_hover
                            } else {
                                pal.control
                            };
                            if let (Ok(cb), Ok(cbd), Ok(tb)) = (
                                rt.CreateSolidColorBrush(&d2d_color(cancel_bg, 1.0), None),
                                rt.CreateSolidColorBrush(&d2d_color(pal.card_border, 1.0), None),
                                rt.CreateSolidColorBrush(&d2d_color(pal.text_primary, 1.0), None),
                            ) {
                                let br = D2D_RECT_F {
                                    left: cr.x as f32,
                                    top: cr.y as f32,
                                    right: cr.right() as f32,
                                    bottom: cr.bottom() as f32,
                                };
                                let crr = D2D1_ROUNDED_RECT {
                                    rect: br,
                                    radiusX: btn_rad,
                                    radiusY: btn_rad,
                                };
                                rt.FillRoundedRectangle(&crr, &cb);
                                rt.DrawRoundedRectangle(&crr, &cbd, 1.0, None);
                                if let Ok(bf) = dw.CreateTextFormat(
                                    PCWSTR(fam.as_ptr()),
                                    None,
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    DWRITE_FONT_STYLE_NORMAL,
                                    DWRITE_FONT_STRETCH_NORMAL,
                                    11.5 * sc,
                                    PCWSTR(loc.as_ptr()),
                                ) {
                                    let _ = bf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                                    let _ =
                                        bf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                                    let tw: Vec<u16> = "取消".encode_utf16().collect();
                                    rt.DrawText(
                                        &tw,
                                        &bf,
                                        &br,
                                        &tb,
                                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                                        DWRITE_MEASURING_MODE_NATURAL,
                                    );
                                }
                            }
                            let _ = rt.EndDraw(None, None);
                            return true;
                        }
                    }
                    false
                });
                if drawn == Some(true) {
                    let dst = POINT { x, y };
                    let src = POINT { x: 0, y: 0 };
                    let sz = SIZE { cx: w, cy: h };
                    let bf = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };
                    let _ = UpdateLayeredWindow(
                        hwnd,
                        None,
                        Some(&dst),
                        Some(&sz),
                        Some(dc),
                        Some(&src),
                        COLORREF(0),
                        Some(&bf),
                        ULW_ALPHA,
                    );
                }
                SelectObject(dc, old);
            }
            let _ = DeleteObject(hbm.into());
        }
        let _ = DeleteDC(dc);
    }
}

#[cfg(windows)]
fn finalize_and_save_gif() {
    let taken = GIF_STATE.lock().unwrap_or_else(|e| e.into_inner()).take();
    let Some(s) = taken else { return };
    unsafe {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey;
        use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, KillTimer};
        let bh = HWND(s.bar_hwnd as _);
        let _ = UnregisterHotKey(Some(bh), HK_ESC);
        let _ = KillTimer(Some(bh), TIMER_GIF);
        let _ = DestroyWindow(bh);
        let _ = DestroyWindow(HWND(s.outline_hwnd as _));
    }
    if s.frames.is_empty()
        || s.frame_w == 0
        || s.frame_h == 0
        || s.frame_w > u16::MAX as usize
        || s.frame_h > u16::MAX as usize
    {
        trim_working_set();
        return;
    }

    let default_name = format!(
        "Scrshot_Record_{}.gif",
        Local::now().format("%Y%m%d_%H%M%S")
    );
    let cfg = AppConfig::load();
    let (target_path, auto_saved) = if is_auto_save_enabled(&cfg) {
        (Some(build_unique_save_path(&cfg, &default_name)), true)
    } else {
        let initial_dir = build_base_dir(&cfg);
        (
            pick_save_file_dialog(
                "保存 GIF 动图",
                &initial_dir,
                &default_name,
                &[("GIF 动画图像 (*.gif)", "*.gif")],
                "gif",
                None,
            ),
            false,
        )
    };
    let Some(path) = target_path else {
        trim_working_set();
        return;
    };

    let frames = s.frames;
    let fw = s.frame_w as u16;
    let fh = s.frame_h as u16;
    let count = frames.len();
    show_save_toast(
        "正在编码保存 GIF",
        &format!("共 {count} 帧，完成后自动提示"),
    );
    std::thread::spawn(move || {
        match save_multi_frame_gif(&frames, fw, fh, 10, &path) {
            Ok(()) => {
                remember_saved_path(&path);
                let title = if auto_saved {
                    "已自动保存 GIF 动图".to_string()
                } else {
                    format!("GIF 录屏完成（共 {count} 帧）")
                };
                show_save_toast(&title, &path.to_string_lossy());
            }
            Err(err) => {
                show_save_toast("GIF 导出失败", &err);
            }
        }
        drop(frames);
        trim_working_set();
    });
}

#[cfg(windows)]
unsafe extern "system" fn gif_outline_proc(
    h: windows::Win32::Foundation::HWND,
    m: u32,
    w: windows::Win32::Foundation::WPARAM,
    l: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(h, m, w, l)
}

#[cfg(windows)]
unsafe extern "system" fn gif_bar_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::{HWND, LRESULT, POINT, RECT};
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::Controls::WM_MOUSELEAVE;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        ReleaseCapture, SetCapture, TrackMouseEvent, UnregisterHotKey, TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetCursorPos, GetWindowRect, LoadCursorW, SetCursor, SetTimer, IDC_ARROW,
        IDC_HAND, WM_CAPTURECHANGED, WM_DESTROY, WM_HOTKEY, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_MOUSEMOVE, WM_SETCURSOR, WM_TIMER,
    };

    match msg {
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == 1 {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(hwnd, &mut pt);
                let over_btn = {
                    let g = GIF_STATE.lock().unwrap_or_else(|e| e.into_inner());
                    g.as_ref().is_some_and(|s| {
                        s.action_rect.contains(pt.x, pt.y) || s.cancel_rect.contains(pt.x, pt.y)
                    })
                };
                if let Ok(cur) = LoadCursorW(None, if over_btn { IDC_HAND } else { IDC_ARROW }) {
                    SetCursor(Some(cur));
                }
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_HOTKEY if wparam.0 as i32 == HK_ESC => {
            stop_gif_recorder();
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            let changed = {
                let mut g = GIF_STATE.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = g.as_mut() {
                    if s.pressed_btn != 0 {
                        s.pressed_btn = 0;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if changed {
                let mut rc = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rc);
                render_gif_bar(hwnd, rc.left, rc.top);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = UnregisterHotKey(Some(hwnd), HK_ESC);
            let taken = {
                let mut g = GIF_STATE.lock().unwrap_or_else(|e| e.into_inner());
                if g.as_ref().is_some_and(|s| s.bar_hwnd == hwnd.0 as isize) {
                    g.take()
                } else {
                    None
                }
            };
            if let Some(s) = taken {
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(
                    Some(HWND(s.bar_hwnd as _)),
                    TIMER_GIF,
                );
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(HWND(
                    s.outline_hwnd as _,
                ));
                trim_working_set();
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_GIF {
                let rect_opt = GIF_STATE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .filter(|s| s.recording)
                    .map(|s| s.capture_rect);
                if let Some(rect) = rect_opt {
                    let frame = capture_rect_physical(rect);
                    let hit_limit = if frame.is_valid() {
                        let expected = frame
                            .width
                            .checked_mul(frame.height)
                            .and_then(|v| v.checked_mul(4));
                        if expected.is_some_and(|e| frame.bgra.len() >= e)
                            && frame.width <= u16::MAX as usize
                            && frame.height <= u16::MAX as usize
                        {
                            let mut g = GIF_STATE.lock().unwrap_or_else(|e| e.into_inner());
                            if let Some(s) = g.as_mut() {
                                if s.frame_w == 0 {
                                    s.frame_w = frame.width;
                                    s.frame_h = frame.height;
                                }
                                if frame.width == s.frame_w && frame.height == s.frame_h {
                                    let frame_len = frame.bgra.len();
                                    let next_bytes = s.total_bytes.saturating_add(frame_len);
                                    if next_bytes <= MAX_GIF_BYTES && s.frames.len() < MAX_FRAMES {
                                        s.total_bytes = next_bytes;
                                        s.frames.push(frame.bgra);
                                    } else {
                                        drop(g);
                                        finalize_and_save_gif();
                                        return LRESULT(0);
                                    }
                                }
                                s.frames.len() >= MAX_FRAMES || s.total_bytes >= MAX_GIF_BYTES
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if hit_limit {
                        finalize_and_save_gif();
                    } else {
                        let mut rc = RECT::default();
                        let _ = GetWindowRect(hwnd, &mut rc);
                        render_gif_bar(hwnd, rc.left, rc.top);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let changed = {
                let mut g = GIF_STATE.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = g.as_mut() {
                    let h = if s.action_rect.contains(mx, my) {
                        1
                    } else if s.cancel_rect.contains(mx, my) {
                        2
                    } else {
                        0
                    };
                    if h != s.hover_btn {
                        s.hover_btn = h;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if changed {
                let mut rc = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rc);
                render_gif_bar(hwnd, rc.left, rc.top);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let changed = {
                let mut g = GIF_STATE.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = g.as_mut() {
                    if s.hover_btn != 0 {
                        s.hover_btn = 0;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if changed {
                let mut rc = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rc);
                render_gif_bar(hwnd, rc.left, rc.top);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let hit = {
                let mut g = GIF_STATE.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = g.as_mut() {
                    let h = if s.cancel_rect.contains(mx, my) {
                        2
                    } else if s.action_rect.contains(mx, my) {
                        1
                    } else {
                        0
                    };
                    s.pressed_btn = h;
                    s.hover_btn = h;
                    h
                } else {
                    0
                }
            };
            if hit != 0 {
                SetCapture(hwnd);
                let mut rc = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rc);
                render_gif_bar(hwnd, rc.left, rc.top);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let action = {
                let mut g = GIF_STATE.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = g.as_mut() {
                    let p = s.pressed_btn;
                    s.pressed_btn = 0;
                    let over = if s.cancel_rect.contains(mx, my) {
                        2
                    } else if s.action_rect.contains(mx, my) {
                        1
                    } else {
                        0
                    };
                    s.hover_btn = over;
                    if p == 2 && over == 2 {
                        3
                    } else if p == 1 && over == 1 {
                        if s.recording {
                            2
                        } else {
                            1
                        }
                    } else {
                        0
                    }
                } else {
                    0
                }
            };
            let _ = ReleaseCapture();
            match action {
                1 => {
                    let out_info = {
                        let mut g = GIF_STATE.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(s) = g.as_mut() {
                            s.recording = true;
                            s.started_at = Some(Instant::now());
                            s.frames.clear();
                            s.total_bytes = 0;
                            s.frame_w = 0;
                            s.frame_h = 0;
                            Some((s.outline_hwnd, s.capture_rect, s.dark))
                        } else {
                            None
                        }
                    };
                    if let Some((oh, r, dark)) = out_info {
                        render_gif_outline(
                            HWND(oh as _),
                            r.w + 8,
                            r.h + 8,
                            r.x - 4,
                            r.y - 4,
                            true,
                            dark,
                        );
                    }
                    let mut rc = RECT::default();
                    let _ = GetWindowRect(hwnd, &mut rc);
                    render_gif_bar(hwnd, rc.left, rc.top);
                    let _ = SetTimer(Some(hwnd), TIMER_GIF, 100, None);
                }
                2 => finalize_and_save_gif(),
                3 => stop_gif_recorder(),
                _ => {
                    let mut rc = RECT::default();
                    let _ = GetWindowRect(hwnd, &mut rc);
                    render_gif_bar(hwnd, rc.left, rc.top);
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
