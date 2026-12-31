use crate::core::clipboard::set_clipboard_bgra;
use crate::core::config::AppConfig;
use crate::core::hotkey::{current_mods, matches_hotkey, MOD_CONTROL};
use crate::core::image_exporter::save_bgra_image;
use crate::core::save_path::{image_filter_pairs, save_with_policy};
use crate::core::screen_capturer::ScreenSnapshot;
use crate::core::smart_snapper::RectI;
use crate::core::theme::{apply_uxtheme_menu_mode, is_dark_mode, palette_for};
use crate::native_ui::save_toast::show_save_toast;
use chrono::Local;
use std::collections::HashMap;
use std::sync::Mutex;

const SHADOW_MARGIN: i32 = 10;

pub trait PinCallback: Send + Sync + 'static {
    fn trigger_ocr(&self, bgra: Vec<u8>, width: u32, height: u32, dpr: f64);
}

struct PinState {
    orig_bgra: Vec<u8>,
    orig_w: usize,
    orig_h: usize,
    scale_factor: f64,
    opacity: f64,
    is_hovered: bool,
    is_dragging: bool,
    drag_offset: (i32, i32),
    win_x: i32,
    win_y: i32,
    win_w: i32,
    win_h: i32,
    dpr: f64,
    dark: bool,
    cb: std::sync::Arc<dyn PinCallback>,
}

static PINS: Mutex<Option<HashMap<isize, Box<PinState>>>> = Mutex::new(None);

fn with_pins<R>(f: impl FnOnce(&mut HashMap<isize, Box<PinState>>) -> R) -> R {
    let mut g = PINS.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    f(map)
}

#[cfg(windows)]
pub fn create_pin(
    snap: ScreenSnapshot,
    global_rect: RectI,
    dpr: f64,
    cb: std::sync::Arc<dyn PinCallback>,
) {
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, LoadCursorW, RegisterClassW, ShowWindow, CS_DBLCLKS, IDC_SIZEALL, SW_SHOW,
        WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    if !snap.is_valid() {
        return;
    }
    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let cls_name: Vec<u16> = "ScrshotPinWindow\0".encode_utf16().collect();
    unsafe {
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(pin_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_SIZEALL).unwrap_or_default(),
            lpszClassName: PCWSTR(cls_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
    }

    let win_x = global_rect.x - SHADOW_MARGIN;
    let win_y = global_rect.y - SHADOW_MARGIN;
    let win_w = global_rect.w.max(20) + SHADOW_MARGIN * 2;
    let win_h = global_rect.h.max(20) + SHADOW_MARGIN * 2;

    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(cls_name.as_ptr()),
            PCWSTR(cls_name.as_ptr()),
            WS_POPUP,
            win_x,
            win_y,
            win_w,
            win_h,
            None,
            None,
            Some(hinst.into()),
            None,
        )
    }) else {
        return;
    };

    let state = Box::new(PinState {
        orig_bgra: snap.bgra,
        orig_w: snap.width,
        orig_h: snap.height,
        scale_factor: 1.0,
        opacity: 1.0,
        is_hovered: false,
        is_dragging: false,
        drag_offset: (0, 0),
        win_x,
        win_y,
        win_w,
        win_h,
        dpr: if dpr > 0.0 { dpr } else { 1.0 },
        dark: is_dark_mode(AppConfig::load().theme_mode),
        cb,
    });
    with_pins(|m| {
        m.insert(hwnd.0 as isize, state);
    });
    render_pin_layered(hwnd);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
    }
}

#[cfg(windows)]
fn render_pin_layered(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::Foundation::{COLORREF, POINT, SIZE};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
        AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

    let key = hwnd.0 as isize;
    let snapshot = with_pins(|m| {
        let s = m.get(&key)?;
        Some((
            s.orig_bgra.clone(),
            s.orig_w,
            s.orig_h,
            s.win_x,
            s.win_y,
            s.win_w,
            s.win_h,
            s.opacity,
            s.is_hovered,
            s.dark,
        ))
    });
    let Some((orig_bgra, ow, oh, wx, wy, ww, wh, opacity, hovered, dark)) = snapshot else {
        return;
    };
    if ww <= 0 || wh <= 0 {
        return;
    }

    let pal = palette_for(dark);
    let content_w = (ww - SHADOW_MARGIN * 2).max(1) as usize;
    let content_h = (wh - SHADOW_MARGIN * 2).max(1) as usize;

    // Resize image if scaled
    let scaled_bgra = if content_w == ow && content_h == oh {
        orig_bgra
    } else {
        crate::core::scroll_stitcher::resize_bgra_bilinear(&orig_bgra, ow, oh, content_w, content_h)
    };

    // Compose premultiplied BGRA surface with soft shadow, rounded clip, Miuix tonal border and inner highlight
    let Some(canvas_len) = (ww as usize)
        .checked_mul(wh as usize)
        .and_then(|v| v.checked_mul(4))
    else {
        return;
    };
    let Some(scaled_len) = content_w
        .checked_mul(content_h)
        .and_then(|v| v.checked_mul(4))
    else {
        return;
    };
    if scaled_bgra.len() < scaled_len {
        return;
    }
    let mut canvas = vec![0u8; canvas_len];
    let corner_r = 10.0f32.min((content_w.min(content_h) as f32) * 0.25);
    let base_shadow_a = if dark { 38.0f32 } else { 24.0f32 };
    let border_rgb = if hovered {
        pal.primary
    } else {
        pal.card_border
    };
    let (br, bg, bb) = (
        ((border_rgb >> 16) & 0xFF) as f32,
        ((border_rgb >> 8) & 0xFF) as f32,
        (border_rgb & 0xFF) as f32,
    );
    let border_a = if hovered { 0.94 } else { 0.85 };
    let border_w = if hovered { 1.6f32 } else { 1.0f32 };
    let hl_a = if dark { 32.0 / 255.0 } else { 88.0 / 255.0 };

    let cx0 = SHADOW_MARGIN as f32;
    let cy0 = SHADOW_MARGIN as f32;
    let cx1 = (SHADOW_MARGIN + content_w as i32) as f32;
    let cy1 = (SHADOW_MARGIN + content_h as i32) as f32;
    let half_w = content_w as f32 * 0.5;
    let half_h = content_h as f32 * 0.5;
    let mid_x = cx0 + half_w;
    let mid_y = cy0 + half_h;

    let sdf_round_rect = |px: f32, py: f32, ox: f32, oy: f32, hw: f32, hh: f32, r: f32| -> f32 {
        let dx = (px - ox).abs() - (hw - r);
        let dy = (py - oy).abs() - (hh - r);
        dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r
    };

    for y in 0..wh as usize {
        let py = y as f32 + 0.5;
        for x in 0..ww as usize {
            let px = x as f32 + 0.5;
            let d = sdf_round_rect(px, py, mid_x, mid_y, half_w, half_h, corner_r);
            let idx = (y * ww as usize + x) * 4;

            // Shadow outside rect (offset +2px down)
            let d_sh = sdf_round_rect(px, py - 2.0, mid_x, mid_y, half_w, half_h, corner_r);
            let mut sa = 0.0f32;
            if d_sh > 0.0 && d_sh < SHADOW_MARGIN as f32 {
                let ratio = 1.0 - d_sh / SHADOW_MARGIN as f32;
                sa = (base_shadow_a * ratio * ratio) / 255.0;
            }
            let mut out_r = 0.0f32;
            let mut out_g = 0.0f32;
            let mut out_b = 0.0f32;
            let mut out_a = sa;

            if d < 0.75 && px >= cx0 && px < cx1 && py >= cy0 && py < cy1 {
                let cov = (0.5 - d).clamp(0.0, 1.0);
                let sx = ((px - cx0) as usize).min(content_w - 1);
                let sy = ((py - cy0) as usize).min(content_h - 1);
                let si = (sy * content_w + sx) * 4;
                let ia = cov * opacity as f32;
                let ir = scaled_bgra[si + 2] as f32 / 255.0;
                let ig = scaled_bgra[si + 1] as f32 / 255.0;
                let ib = scaled_bgra[si] as f32 / 255.0;
                // SourceOver premul
                out_r = ir * ia + out_r * (1.0 - ia);
                out_g = ig * ia + out_g * (1.0 - ia);
                out_b = ib * ia + out_b * (1.0 - ia);
                out_a = ia + out_a * (1.0 - ia);

                // Inner 1px highlight
                if d > -2.2 && d <= -1.0 {
                    let ha = hl_a * cov;
                    out_r = ha + out_r * (1.0 - ha);
                    out_g = ha + out_g * (1.0 - ha);
                    out_b = ha + out_b * (1.0 - ha);
                    out_a = ha + out_a * (1.0 - ha);
                }
            }

            // Outer accent border stroke
            let bd = (d + 0.5).abs();
            if bd <= border_w * 0.65 {
                let cov = (1.0 - bd / (border_w * 0.65 + 0.35)).clamp(0.0, 1.0);
                let ba = border_a * cov;
                out_r = (br / 255.0) * ba + out_r * (1.0 - ba);
                out_g = (bg / 255.0) * ba + out_g * (1.0 - ba);
                out_b = (bb / 255.0) * ba + out_b * (1.0 - ba);
                out_a = ba + out_a * (1.0 - ba);
            }

            canvas[idx] = (out_b * 255.0).round().clamp(0.0, 255.0) as u8;
            canvas[idx + 1] = (out_g * 255.0).round().clamp(0.0, 255.0) as u8;
            canvas[idx + 2] = (out_r * 255.0).round().clamp(0.0, 255.0) as u8;
            canvas[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    unsafe {
        let mem_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: ww,
                biHeight: -wh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        if let Ok(hbm) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bits.is_null() {
                let old = SelectObject(mem_dc, hbm.into());
                std::ptr::copy_nonoverlapping(canvas.as_ptr(), bits.cast::<u8>(), canvas.len());
                let dst = POINT { x: wx, y: wy };
                let src = POINT { x: 0, y: 0 };
                let sz = SIZE { cx: ww, cy: wh };
                let blend = BLENDFUNCTION {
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
                    Some(mem_dc),
                    Some(&src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                SelectObject(mem_dc, old);
            }
            let _ = DeleteObject(hbm.into());
        }
        let _ = DeleteDC(mem_dc);
    }
}

#[cfg(windows)]
fn save_pin(key: isize, hwnd: windows::Win32::Foundation::HWND) {
    let data = with_pins(|m| {
        m.get(&key)
            .map(|s| (s.orig_bgra.clone(), s.orig_w as u32, s.orig_h as u32))
    });
    let Some((bgra, w, h)) = data else { return };
    let default_name = format!("Scrshot_Pin_{}.png", Local::now().format("%Y%m%d_%H%M%S"));
    let res = save_with_policy(
        &default_name,
        "保存贴图",
        image_filter_pairs(),
        "png",
        Some(hwnd.0 as isize),
        |p| save_bgra_image(&bgra, w, h, p),
    );
    if res.saved && res.auto_saved {
        show_save_toast("已自动保存贴图", &res.file_path);
    } else if !res.saved && !res.error.is_empty() {
        show_save_toast("保存贴图失败", &res.error);
    }
}

#[cfg(windows)]
unsafe extern "system" fn pin_wnd_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LRESULT, POINT};
    use windows::Win32::UI::Controls::WM_MOUSELEAVE;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DefWindowProcW, DestroyMenu, DestroyWindow, GetCursorPos,
        LoadCursorW, PostMessageW, SetCursor, SetForegroundWindow, SetWindowPos, TrackPopupMenu,
        IDC_SIZEALL, MF_SEPARATOR, MF_STRING, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
        TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_CAPTURECHANGED,
        WM_CONTEXTMENU, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NULL, WM_SETCURSOR,
    };

    let key = hwnd.0 as isize;
    match msg {
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == 1 {
                if let Ok(cur) = LoadCursorW(None, IDC_SIZEALL) {
                    SetCursor(Some(cur));
                }
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            with_pins(|m| {
                if let Some(s) = m.get_mut(&key) {
                    s.is_dragging = true;
                    s.drag_offset = (pt.x - s.win_x, pt.y - s.win_y);
                }
            });
            SetCapture(hwnd);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let mut moved_to = None;
            let mut enter_hover = false;
            with_pins(|m| {
                if let Some(s) = m.get_mut(&key) {
                    if !s.is_hovered {
                        s.is_hovered = true;
                        enter_hover = true;
                    }
                    if s.is_dragging {
                        s.win_x = pt.x - s.drag_offset.0;
                        s.win_y = pt.y - s.drag_offset.1;
                        moved_to = Some((s.win_x, s.win_y));
                    }
                }
            });
            if enter_hover {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                render_pin_layered(hwnd);
            } else if let Some((nx, ny)) = moved_to {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    nx,
                    ny,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with_pins(|m| {
                if let Some(s) = m.get_mut(&key) {
                    s.is_dragging = false;
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            with_pins(|m| {
                if let Some(s) = m.get_mut(&key) {
                    s.is_dragging = false;
                }
            });
            let _ = ReleaseCapture();
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_pins(|m| {
                if let Some(s) = m.get_mut(&key) {
                    s.is_hovered = false;
                }
            });
            render_pin_layered(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as i32;
            let steps = delta / 120;
            if steps == 0 {
                return LRESULT(0);
            }
            let mods = current_mods();
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let changed = with_pins(|m| {
                let Some(s) = m.get_mut(&key) else {
                    return false;
                };
                if mods & MOD_CONTROL != 0 {
                    s.opacity = (s.opacity + steps as f64 * 0.05).clamp(0.10, 1.0);
                    return true;
                }
                let factor = if steps > 0 { 1.10f64 } else { 0.90f64 };
                let max_bytes = 128usize * 1024 * 1024;
                let max_side_scale =
                    (8192.0 / s.orig_w.max(1) as f64).min(8192.0 / s.orig_h.max(1) as f64);
                let max_mem_scale = ((max_bytes as f64)
                    / (4.0 * s.orig_w.max(1) as f64 * s.orig_h.max(1) as f64))
                    .sqrt();
                let upper = 5.0f64.min(max_side_scale).min(max_mem_scale).max(0.20);
                let new_scale = (s.scale_factor * factor.powi(steps.abs())).clamp(0.20, upper);
                if (new_scale - s.scale_factor).abs() > 1e-4 {
                    let rx = (pt.x - s.win_x) as f64 / s.win_w.max(1) as f64;
                    let ry = (pt.y - s.win_y) as f64 / s.win_h.max(1) as f64;
                    s.scale_factor = new_scale;
                    s.win_w =
                        (s.orig_w as f64 * new_scale).round().max(20.0) as i32 + SHADOW_MARGIN * 2;
                    s.win_h =
                        (s.orig_h as f64 * new_scale).round().max(20.0) as i32 + SHADOW_MARGIN * 2;
                    s.win_x = pt.x - (s.win_w as f64 * rx) as i32;
                    s.win_y = pt.y - (s.win_h as f64 * ry) as i32;
                    return true;
                }
                false
            });
            if changed {
                render_pin_layered(hwnd);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            let mods = current_mods();
            let cfg = AppConfig::load();
            let hk = &cfg.hotkeys;
            if matches_hotkey(vk, mods, &hk.pin_close) || vk == 0x1B {
                let _ = DestroyWindow(hwnd);
            } else if matches_hotkey(vk, mods, &hk.pin_ocr)
                || (mods == MOD_CONTROL && vk == b'O' as u32)
                || (mods == 0 && vk == b'O' as u32)
            {
                let data = with_pins(|m| {
                    m.get(&key).map(|s| {
                        (
                            s.orig_bgra.clone(),
                            s.orig_w as u32,
                            s.orig_h as u32,
                            s.dpr,
                            s.cb.clone(),
                        )
                    })
                });
                if let Some((bgra, w, h, dpr, cb)) = data {
                    cb.trigger_ocr(bgra, w, h, dpr);
                }
            } else if matches_hotkey(vk, mods, &hk.pin_copy)
                || (mods == MOD_CONTROL && vk == b'C' as u32)
            {
                let data = with_pins(|m| {
                    m.get(&key)
                        .map(|s| (s.orig_bgra.clone(), s.orig_w, s.orig_h))
                });
                if let Some((bgra, w, h)) = data {
                    let _ = set_clipboard_bgra(&bgra, w, h);
                }
            } else if matches_hotkey(vk, mods, &hk.pin_save)
                || (mods == MOD_CONTROL && vk == b'S' as u32)
            {
                save_pin(key, hwnd);
            }
            LRESULT(0)
        }
        WM_CONTEXTMENU => {
            let cfg = AppConfig::load();
            let hk = &cfg.hotkeys;
            apply_uxtheme_menu_mode(is_dark_mode(cfg.theme_mode));
            if let Ok(menu) = CreatePopupMenu() {
                let add = |id: usize, text: &str| {
                    let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                    let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(w.as_ptr()));
                };
                add(
                    1,
                    &format!(
                        "识别图中文字 ({})",
                        if hk.pin_ocr.is_empty() {
                            "Ctrl+O"
                        } else {
                            &hk.pin_ocr
                        }
                    ),
                );
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                add(
                    2,
                    &format!(
                        "复制图片 ({})",
                        if hk.pin_copy.is_empty() {
                            "Ctrl+C"
                        } else {
                            &hk.pin_copy
                        }
                    ),
                );
                add(
                    3,
                    &format!(
                        "保存图片为... ({})",
                        if hk.pin_save.is_empty() {
                            "Ctrl+S"
                        } else {
                            &hk.pin_save
                        }
                    ),
                );
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                add(
                    4,
                    &format!(
                        "关闭贴图 ({} / 双击)",
                        if hk.pin_close.is_empty() {
                            "Esc"
                        } else {
                            &hk.pin_close
                        }
                    ),
                );

                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = SetForegroundWindow(hwnd);
                let cmd = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_LEFTALIGN,
                    pt.x,
                    pt.y,
                    Some(0),
                    hwnd,
                    None,
                );
                let _ = PostMessageW(
                    Some(hwnd),
                    WM_NULL,
                    windows::Win32::Foundation::WPARAM(0),
                    windows::Win32::Foundation::LPARAM(0),
                );
                let _ = DestroyMenu(menu);
                match cmd.0 {
                    1 => {
                        let data = with_pins(|m| {
                            m.get(&key).map(|s| {
                                (
                                    s.orig_bgra.clone(),
                                    s.orig_w as u32,
                                    s.orig_h as u32,
                                    s.dpr,
                                    s.cb.clone(),
                                )
                            })
                        });
                        if let Some((bgra, w, h, dpr, cb)) = data {
                            cb.trigger_ocr(bgra, w, h, dpr);
                        }
                    }
                    2 => {
                        let data = with_pins(|m| {
                            m.get(&key)
                                .map(|s| (s.orig_bgra.clone(), s.orig_w, s.orig_h))
                        });
                        if let Some((bgra, w, h)) = data {
                            let _ = set_clipboard_bgra(&bgra, w, h);
                        }
                    }
                    3 => save_pin(key, hwnd),
                    4 => {
                        let _ = DestroyWindow(hwnd);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            with_pins(|m| {
                m.remove(&key);
            });
            crate::core::screen_capturer::trim_working_set();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
