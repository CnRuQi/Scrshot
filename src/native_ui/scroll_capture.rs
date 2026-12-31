use crate::core::clipboard::set_clipboard_bgra;
use crate::core::image_exporter::save_bgra_image;
use crate::core::save_path::{image_filter_pairs, save_with_policy};
use crate::core::screen_capturer::{capture_rect_physical, monitor_at_rect, trim_working_set};
use crate::core::scroll_stitcher::ScrollStitcher;
use crate::core::smart_snapper::RectI;
use crate::core::theme::{current_is_dark, palette_for};
use crate::native_ui::save_toast::show_save_toast;
use chrono::Local;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

const HK_ESC: i32 = 9101;
const WM_SCROLL_UPDATED: u32 = 0x8000 + 41;
const SHADOW_M: i32 = 8;

struct ScrollSession {
    outline_hwnd: isize,
    pill_hwnd: isize,
    pill_w: i32,
    pill_h: i32,
    save_rect: RectI,
    cancel_rect: RectI,
    hover_btn: i32,   // 0 none, 1 save, 2 cancel
    pressed_btn: i32, // 0 none, 1 save, 2 cancel
    scale: f32,
    dark: bool,
    stop_flag: Arc<AtomicBool>,
    total_h: Arc<AtomicUsize>,
    frame_count: Arc<AtomicUsize>,
    worker: Option<JoinHandle<ScrollStitcher>>,
}

static SCROLL_STATE: Mutex<Option<ScrollSession>> = Mutex::new(None);

#[cfg(windows)]
pub fn start_scroll_capture(
    capture_rect: RectI,
    initial_bgra: Vec<u8>,
    init_w: usize,
    init_h: usize,
) {
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, HOT_KEY_MODIFIERS};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, LoadCursorW, RegisterClassW, SetWindowDisplayAffinity, ShowWindow,
        IDC_ARROW, SW_SHOWNOACTIVATE, WINDOW_DISPLAY_AFFINITY, WNDCLASSW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };
    const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;

    stop_scroll_capture();
    let norm = capture_rect.normalized();
    if norm.w < 40 || norm.h < 60 {
        return;
    }
    let mon = monitor_at_rect(norm);
    let scale = mon.as_ref().map_or(1.0, |m| m.scale()) as f32;
    let work = mon
        .map(|m| m.work_rect)
        .unwrap_or(RectI::new(0, 0, 1920, 1080));
    let dark = current_is_dark();

    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let out_cls: Vec<u16> = "ScrshotScrollOutline\0".encode_utf16().collect();
    let pill_cls: Vec<u16> = "ScrshotScrollPill\0".encode_utf16().collect();
    unsafe {
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(outline_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(out_cls.as_ptr()),
            ..Default::default()
        });
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(pill_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(pill_cls.as_ptr()),
            ..Default::default()
        });
    }

    let ok_out = unsafe {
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
    };
    let Ok(outline_hwnd) = ok_out else { return };

    let pill_w = (360.0 * scale).round() as i32 + SHADOW_M * 2;
    let pill_h = (40.0 * scale).round() as i32 + SHADOW_M * 2;
    let mut px = norm.center().0 - pill_w / 2;
    let mut py = norm.bottom() + (12.0 * scale).round() as i32;
    if py + pill_h > work.bottom() - 10 {
        py = norm.y - pill_h - (12.0 * scale).round() as i32;
    }
    px = px.clamp(work.x + 10, (work.right() - pill_w - 10).max(work.x + 10));
    py = py.clamp(work.y + 10, (work.bottom() - pill_h - 10).max(work.y + 10));

    let ok_pill = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(pill_cls.as_ptr()),
            PCWSTR(pill_cls.as_ptr()),
            WS_POPUP,
            px,
            py,
            pill_w,
            pill_h,
            None,
            None,
            Some(hinst.into()),
            None,
        )
    };
    let Ok(pill_hwnd) = ok_pill else {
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
        let _ =
            SetWindowDisplayAffinity(pill_hwnd, WINDOW_DISPLAY_AFFINITY(WDA_EXCLUDEFROMCAPTURE));
        let _ = RegisterHotKey(Some(pill_hwnd), HK_ESC, HOT_KEY_MODIFIERS(0), 0x1B);
    }

    let mut stitcher = ScrollStitcher::default();
    stitcher.reset(initial_bgra, init_w, init_h);
    let total_h = Arc::new(AtomicUsize::new(stitcher.total_height()));
    let frame_count = Arc::new(AtomicUsize::new(stitcher.frame_count()));
    let stop_flag = Arc::new(AtomicBool::new(false));

    let stop_t = stop_flag.clone();
    let th_t = total_h.clone();
    let fc_t = frame_count.clone();
    let pill_raw = pill_hwnd.0 as isize;
    let worker = std::thread::spawn(move || {
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

        while !stop_t.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(50));
            if stop_t.load(Ordering::Acquire) {
                break;
            }
            let frame = capture_rect_physical(norm);
            if frame.is_valid()
                && stitcher
                    .append_frame(frame.bgra, frame.width, frame.height)
                    .is_some()
            {
                th_t.store(stitcher.total_height(), Ordering::Relaxed);
                fc_t.store(stitcher.frame_count(), Ordering::Relaxed);
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(pill_raw as _)),
                        WM_SCROLL_UPDATED,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
        stitcher
    });

    let save_w = (58.0 * scale).round() as i32;
    let cancel_w = (58.0 * scale).round() as i32;
    let btn_h = (26.0 * scale).round() as i32;
    let btn_y = (pill_h - btn_h) / 2;
    let cancel_x = pill_w - SHADOW_M - (8.0 * scale).round() as i32 - cancel_w;
    let save_x = cancel_x - (8.0 * scale).round() as i32 - save_w;

    {
        let mut g = SCROLL_STATE.lock().unwrap_or_else(|e| e.into_inner());
        *g = Some(ScrollSession {
            outline_hwnd: outline_hwnd.0 as isize,
            pill_hwnd: pill_raw,
            pill_w,
            pill_h,
            save_rect: RectI::new(save_x, btn_y, save_w, btn_h),
            cancel_rect: RectI::new(cancel_x, btn_y, cancel_w, btn_h),
            hover_btn: 0,
            pressed_btn: 0,
            scale,
            dark,
            stop_flag,
            total_h,
            frame_count,
            worker: Some(worker),
        });
    }

    render_outline(
        outline_hwnd,
        norm.w + 8,
        norm.h + 8,
        norm.x - 4,
        norm.y - 4,
        dark,
    );
    render_pill(pill_hwnd, px, py);
    unsafe {
        let _ = ShowWindow(outline_hwnd, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(pill_hwnd, SW_SHOWNOACTIVATE);
    }
}

#[cfg(windows)]
fn teardown_session(mut s: ScrollSession) -> Option<ScrollStitcher> {
    s.stop_flag.store(true, Ordering::Release);
    unsafe {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey;
        use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
        let ph = HWND(s.pill_hwnd as _);
        let oh = HWND(s.outline_hwnd as _);
        let _ = UnregisterHotKey(Some(ph), HK_ESC);
        let _ = DestroyWindow(ph);
        let _ = DestroyWindow(oh);
    }
    s.worker.take().and_then(|h| h.join().ok())
}

#[cfg(windows)]
pub fn stop_scroll_capture() {
    let taken = SCROLL_STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(s) = taken {
        drop(teardown_session(s));
        trim_working_set();
    }
}

#[cfg(windows)]
fn render_outline(
    hwnd: windows::Win32::Foundation::HWND,
    w: i32,
    h: i32,
    x: i32,
    y: i32,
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
    let a = 235u16;
    let pr = ((((pal.primary >> 16) & 0xFF) as u16 * a + 127) / 255) as u8;
    let pg = ((((pal.primary >> 8) & 0xFF) as u16 * a + 127) / 255) as u8;
    let pb = (((pal.primary & 0xFF) as u16 * a + 127) / 255) as u8;
    let mut buf = vec![0u8; buf_len];
    for py in 0..h as usize {
        for px in 0..w as usize {
            let edge = px < 2 || px >= w as usize - 2 || py < 2 || py >= h as usize - 2;
            if edge {
                let i = (py * w as usize + px) * 4;
                buf[i] = pb;
                buf[i + 1] = pg;
                buf[i + 2] = pr;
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
fn render_pill(hwnd: windows::Win32::Foundation::HWND, x: i32, y: i32) {
    use crate::native_ui::annotations::{d2d_color, with_d2d_dw};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{COLORREF, POINT, RECT, SIZE};
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_RECT_F,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
        D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_WORD_WRAPPING_NO_WRAP,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
        AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

    let info = {
        let g = SCROLL_STATE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(s) = g.as_ref() else { return };
        (
            s.pill_w,
            s.pill_h,
            s.save_rect,
            s.cancel_rect,
            s.hover_btn,
            s.pressed_btn,
            s.total_h.load(Ordering::Relaxed),
            s.frame_count.load(Ordering::Relaxed),
            s.scale,
            s.dark,
        )
    };
    let (w, h, sr, cr, hover, pressed, total_h, frames, sc, dark) = info;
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
                            let btn_rad = (11.0 * sc).min((sr.h as f32) * 0.5);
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
                                    windows_numerics::Vector2 {
                                        X: pr.left + rad,
                                        Y: pr.top + 1.0,
                                    },
                                    windows_numerics::Vector2 {
                                        X: pr.right - rad,
                                        Y: pr.top + 1.0,
                                    },
                                    &hl,
                                    1.0,
                                    None,
                                );
                                rt.DrawRoundedRectangle(&rr, &bd, 1.0, None);
                            }
                            let fam: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
                            let loc: Vec<u16> = "zh-CN\0".encode_utf16().collect();
                            let label = format!("长截图 · 高度 {total_h}px ({frames}帧)");
                            if let (Ok(tf), Ok(tb)) = (
                                dw.CreateTextFormat(
                                    PCWSTR(fam.as_ptr()),
                                    None,
                                    DWRITE_FONT_WEIGHT_NORMAL,
                                    DWRITE_FONT_STYLE_NORMAL,
                                    DWRITE_FONT_STRETCH_NORMAL,
                                    12.0 * sc,
                                    PCWSTR(loc.as_ptr()),
                                ),
                                rt.CreateSolidColorBrush(&d2d_color(pal.text_primary, 1.0), None),
                            ) {
                                let _ = tf.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                                let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                                let lw: Vec<u16> = label.encode_utf16().collect();
                                rt.DrawText(
                                    &lw,
                                    &tf,
                                    &D2D_RECT_F {
                                        left: pr.left + 14.0 * sc,
                                        top: pr.top,
                                        right: sr.x as f32 - 6.0 * sc,
                                        bottom: pr.bottom,
                                    },
                                    &tb,
                                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                                    DWRITE_MEASURING_MODE_NATURAL,
                                );
                            }
                            let save_bg = if pressed == 1 && hover == 1 {
                                pal.primary_pressed
                            } else if hover == 1 {
                                pal.primary_hover
                            } else {
                                pal.primary
                            };
                            if let (Ok(sb), Ok(wb)) = (
                                rt.CreateSolidColorBrush(&d2d_color(save_bg, 1.0), None),
                                rt.CreateSolidColorBrush(&d2d_color(0xFFFFFF, 1.0), None),
                            ) {
                                let br = D2D_RECT_F {
                                    left: sr.x as f32,
                                    top: sr.y as f32,
                                    right: sr.right() as f32,
                                    bottom: sr.bottom() as f32,
                                };
                                rt.FillRoundedRectangle(
                                    &D2D1_ROUNDED_RECT {
                                        rect: br,
                                        radiusX: btn_rad,
                                        radiusY: btn_rad,
                                    },
                                    &sb,
                                );
                                if let Ok(bf) = dw.CreateTextFormat(
                                    PCWSTR(fam.as_ptr()),
                                    None,
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    DWRITE_FONT_STYLE_NORMAL,
                                    DWRITE_FONT_STRETCH_NORMAL,
                                    12.0 * sc,
                                    PCWSTR(loc.as_ptr()),
                                ) {
                                    let _ = bf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                                    let _ =
                                        bf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                                    let tw: Vec<u16> = "保存".encode_utf16().collect();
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
                            let (cancel_bg, cancel_fg) = if pressed == 2 && hover == 2 {
                                (pal.danger_hover, 0xFFFFFF)
                            } else if hover == 2 {
                                (pal.danger, 0xFFFFFF)
                            } else {
                                (pal.danger_soft, pal.danger_text)
                            };
                            if let (Ok(cb), Ok(tb)) = (
                                rt.CreateSolidColorBrush(&d2d_color(cancel_bg, 1.0), None),
                                rt.CreateSolidColorBrush(&d2d_color(cancel_fg, 1.0), None),
                            ) {
                                let br = D2D_RECT_F {
                                    left: cr.x as f32,
                                    top: cr.y as f32,
                                    right: cr.right() as f32,
                                    bottom: cr.bottom() as f32,
                                };
                                rt.FillRoundedRectangle(
                                    &D2D1_ROUNDED_RECT {
                                        rect: br,
                                        radiusX: btn_rad,
                                        radiusY: btn_rad,
                                    },
                                    &cb,
                                );
                                if let Ok(bf) = dw.CreateTextFormat(
                                    PCWSTR(fam.as_ptr()),
                                    None,
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    DWRITE_FONT_STYLE_NORMAL,
                                    DWRITE_FONT_STRETCH_NORMAL,
                                    12.0 * sc,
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
unsafe extern "system" fn outline_wnd_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg(windows)]
unsafe extern "system" fn pill_wnd_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::{LRESULT, POINT, RECT};
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::Controls::WM_MOUSELEAVE;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        ReleaseCapture, SetCapture, TrackMouseEvent, UnregisterHotKey, TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetCursorPos, GetWindowRect, LoadCursorW, SetCursor, IDC_ARROW, IDC_HAND,
        WM_CAPTURECHANGED, WM_DESTROY, WM_HOTKEY, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
        WM_SETCURSOR,
    };

    match msg {
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == 1 {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(hwnd, &mut pt);
                let over_btn = {
                    let g = SCROLL_STATE.lock().unwrap_or_else(|e| e.into_inner());
                    g.as_ref().is_some_and(|s| {
                        s.save_rect.contains(pt.x, pt.y) || s.cancel_rect.contains(pt.x, pt.y)
                    })
                };
                if let Ok(cur) = LoadCursorW(None, if over_btn { IDC_HAND } else { IDC_ARROW }) {
                    SetCursor(Some(cur));
                }
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SCROLL_UPDATED => {
            let mut rc = RECT::default();
            let _ = GetWindowRect(hwnd, &mut rc);
            render_pill(hwnd, rc.left, rc.top);
            LRESULT(0)
        }
        WM_HOTKEY if wparam.0 as i32 == HK_ESC => {
            stop_scroll_capture();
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
                let mut g = SCROLL_STATE.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = g.as_mut() {
                    let h = if s.save_rect.contains(mx, my) {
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
                render_pill(hwnd, rc.left, rc.top);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let changed = {
                let mut g = SCROLL_STATE.lock().unwrap_or_else(|e| e.into_inner());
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
                render_pill(hwnd, rc.left, rc.top);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            let changed = {
                let mut g = SCROLL_STATE.lock().unwrap_or_else(|e| e.into_inner());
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
                render_pill(hwnd, rc.left, rc.top);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = UnregisterHotKey(Some(hwnd), HK_ESC);
            let taken = {
                let mut g = SCROLL_STATE.lock().unwrap_or_else(|e| e.into_inner());
                if g.as_ref().is_some_and(|s| s.pill_hwnd == hwnd.0 as isize) {
                    g.take()
                } else {
                    None
                }
            };
            if let Some(mut s) = taken {
                s.stop_flag.store(true, Ordering::Release);
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(
                    windows::Win32::Foundation::HWND(s.outline_hwnd as _),
                );
                drop(s.worker.take());
                trim_working_set();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let hit = {
                let mut g = SCROLL_STATE.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = g.as_mut() {
                    let h = if s.save_rect.contains(mx, my) {
                        1
                    } else if s.cancel_rect.contains(mx, my) {
                        2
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
                render_pill(hwnd, rc.left, rc.top);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let action = {
                let mut g = SCROLL_STATE.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = g.as_mut() {
                    let p = s.pressed_btn;
                    s.pressed_btn = 0;
                    let over = if s.save_rect.contains(mx, my) {
                        1
                    } else if s.cancel_rect.contains(mx, my) {
                        2
                    } else {
                        0
                    };
                    s.hover_btn = over;
                    if p != 0 && p == over {
                        p
                    } else {
                        0
                    }
                } else {
                    0
                }
            };
            let _ = ReleaseCapture();
            if action == 2 {
                stop_scroll_capture();
            } else if action == 1 {
                let taken = SCROLL_STATE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                if let Some(s) = taken {
                    if let Some(stitcher) = teardown_session(s) {
                        let (pixels, w, h) = stitcher.take_image();
                        if w > 0 && h > 0 && !pixels.is_empty() {
                            let pix_arc = Arc::new(pixels);
                            let p2 = pix_arc.clone();
                            let default_name = format!(
                                "Scrshot_Long_{}.png",
                                Local::now().format("%Y%m%d_%H%M%S")
                            );
                            let res = save_with_policy(
                                &default_name,
                                "保存长截图",
                                image_filter_pairs(),
                                "png",
                                None,
                                |p| save_bgra_image(&p2, w as u32, h as u32, p),
                            );
                            if res.saved {
                                let _ = set_clipboard_bgra(&pix_arc, w, h);
                                if res.auto_saved {
                                    show_save_toast("已自动保存长截图", &res.file_path);
                                }
                            } else if !res.error.is_empty() {
                                show_save_toast("保存长截图失败", &res.error);
                            }
                        }
                    }
                    trim_working_set();
                }
            } else {
                let mut rc = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rc);
                render_pill(hwnd, rc.left, rc.top);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
