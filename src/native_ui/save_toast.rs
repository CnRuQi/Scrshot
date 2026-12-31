use std::path::{Path, PathBuf};

/// Miuix emerald checkmark capsule toast (layered, non-activating).
/// Runs its fade-in -> hold -> fade-out animation on a dedicated lightweight Win32 thread
/// with a real message loop so file-save toasts can be hovered and clicked to reveal the file.
#[cfg(windows)]
pub fn show_save_toast(title: &str, subtitle: &str) {
    let title = title.to_string();
    let subtitle = subtitle.to_string();
    std::thread::spawn(move || unsafe {
        run_toast(&title, &subtitle);
    });
}

/// Returns `Some(path)` when `subtitle` refers to an existing file or directory.
/// Non-path subtitles (e.g. `"1920 × 1080 px"`) return `None` so the toast stays click-through.
pub(crate) fn resolve_openable_path(subtitle: &str) -> Option<PathBuf> {
    let trimmed = subtitle.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = Path::new(trimmed);
    if path.is_file() || path.is_dir() {
        Some(path.to_path_buf())
    } else {
        None
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn normalize_explorer_path(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('/', "\\");
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    stripped.replace('"', "")
}

/// Builds the raw argument string passed to `explorer.exe`.
/// Uses `/select,"<file>"` for existing files and falls back to the directory or parent folder.
pub(crate) fn build_explorer_open_arg(path: &Path) -> Option<String> {
    if path.is_file() {
        let clean = normalize_explorer_path(path);
        if clean.is_empty() {
            return None;
        }
        return Some(format!("/select,\"{clean}\""));
    }
    if path.is_dir() {
        let clean = normalize_explorer_path(path);
        if clean.is_empty() {
            return None;
        }
        return Some(format!("\"{clean}\""));
    }
    if let Some(parent) = path.parent() {
        if parent.is_dir() {
            let clean = normalize_explorer_path(parent);
            if !clean.is_empty() {
                return Some(format!("\"{clean}\""));
            }
        }
    }
    None
}

#[cfg(windows)]
fn open_path_in_explorer(path: &Path) {
    use std::os::windows::process::CommandExt;

    if let Some(arg) = build_explorer_open_arg(path) {
        let _ = std::process::Command::new("explorer.exe")
            .raw_arg(arg)
            .spawn();
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::sync::Once;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_RECT_F,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_LINE_JOIN_ROUND,
        D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING,
        DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    };
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
        AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
        HDC, HGDIOBJ,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Controls::WM_MOUSELEAVE;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        GetWindowLongPtrW, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassW, SetCursor,
        SetTimer, SetWindowLongPtrW, ShowWindow, TranslateMessage, UpdateLayeredWindow,
        GWLP_USERDATA, HTCLIENT, HTTRANSPARENT, IDC_HAND, MSG, SW_SHOWNOACTIVATE, ULW_ALPHA,
        WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_NCHITTEST,
        WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };
    use windows_numerics::Vector2;

    use super::{open_path_in_explorer, resolve_openable_path};
    use crate::core::screen_capturer::{cursor_pos_physical, monitor_at_rect};
    use crate::core::smart_snapper::RectI;
    use crate::core::theme::{current_is_dark, palette_for};
    use crate::native_ui::annotations::{d2d_color, with_d2d_dw};

    const TIMER_ID: usize = 1;
    const TICK_MS: u32 = 20;
    const FADE_IN_STEPS: u32 = 8;
    const FADE_OUT_STEPS: u32 = 16;
    const HOLD_CLICKABLE_MS: u32 = 3200;
    const HOLD_PASSIVE_MS: u32 = 2600;
    const HOLD_RESUME_MS: u32 = 2200;
    const SHADOW_STEPS: usize = 8;
    const OPEN_HINT_TEXT: &str = "点击打开位置 ›";

    #[derive(Clone, Copy)]
    pub(super) struct ToastLayout {
        pub scale: f32,
        pub pad_x: i32,
        pub pad_top: i32,
        pub pad_bottom: i32,
        pub shadow_spread: f32,
        pub shadow_y_off: f32,
        pub pad_h: f32,
        pub icon_sz: f32,
        pub gap: f32,
        pub radius: f32,
        pub total_w: i32,
        pub total_h: i32,
        pub pos_x: i32,
        pub pos_y: i32,
        pub clickable: bool,
    }

    impl ToastLayout {
        pub(super) fn compute(
            title: &str,
            subtitle: &str,
            clickable: bool,
            scale: f32,
            work: RectI,
        ) -> Self {
            let scale = scale.max(1.0);
            let shadow_spread = 10.0 * scale;
            let shadow_y_off = 2.5 * scale;
            let pad_x = (12.0 * scale).ceil() as i32;
            let pad_top = (10.0 * scale).ceil() as i32;
            let pad_bottom = (15.0 * scale).ceil() as i32;
            let pad_h = (16.0 * scale).round();
            let icon_sz = (26.0 * scale).round();
            let gap = (12.0 * scale).round();

            let max_sub_w = (520.0 * scale) as i32;
            let est_title_w = (title.chars().count() as f32 * 13.5 * scale) as i32 + 24;
            let hint_reserve = if clickable {
                (108.0 * scale).round() as i32
            } else {
                0
            };
            let est_sub_w = if subtitle.is_empty() {
                0
            } else {
                (subtitle.chars().count() as f32 * 7.8 * scale).min(max_sub_w as f32) as i32 + 24
            };
            let text_w = (est_title_w + hint_reserve)
                .max(est_sub_w)
                .max((140.0 * scale) as i32);

            let max_panel_w = (work.w - 48).max(240);
            let raw_panel_w = (pad_h * 2.0 + icon_sz + gap) as i32 + text_w;
            let panel_w = raw_panel_w.min(max_panel_w);
            let panel_h = (54.0 * scale).round() as i32;
            let radius = (18.0 * scale).min(panel_h as f32 / 2.0);

            let total_w = panel_w + pad_x * 2;
            let total_h = panel_h + pad_top + pad_bottom;
            let pos_x = work.x + (work.w - total_w) / 2;
            let pos_y = work.bottom() - total_h - (96.0 * scale).round() as i32;

            Self {
                scale,
                pad_x,
                pad_top,
                pad_bottom,
                shadow_spread,
                shadow_y_off,
                pad_h,
                icon_sz,
                gap,
                radius,
                total_w,
                total_h,
                pos_x,
                pos_y,
                clickable,
            }
        }

        pub(super) fn capsule_rect(&self) -> D2D_RECT_F {
            D2D_RECT_F {
                left: self.pad_x as f32,
                top: self.pad_top as f32,
                right: (self.total_w - self.pad_x) as f32,
                bottom: (self.total_h - self.pad_bottom) as f32,
            }
        }

        pub(super) fn point_in_capsule(&self, lx: i32, ly: i32) -> bool {
            let pr = self.capsule_rect();
            let x = lx as f32;
            let y = ly as f32;
            if x < pr.left || x > pr.right || y < pr.top || y > pr.bottom {
                return false;
            }
            let r = self.radius;
            let cx = if x < pr.left + r {
                pr.left + r
            } else if x > pr.right - r {
                pr.right - r
            } else {
                return true;
            };
            let cy = if y < pr.top + r {
                pr.top + r
            } else if y > pr.bottom - r {
                pr.bottom - r
            } else {
                return true;
            };
            let dx = x - cx;
            let dy = y - cy;
            dx * dx + dy * dy <= r * r
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ToastPhase {
        FadeIn,
        Hold,
        FadeOut,
    }

    struct ToastState {
        title: String,
        subtitle: String,
        target_path: Option<PathBuf>,
        dark: bool,
        layout: ToastLayout,
        mem_dc: HDC,
        hbm: HBITMAP,
        old_obj: HGDIOBJ,
        bits: *mut c_void,
        phase: ToastPhase,
        step: u32,
        hold_ms: u32,
        hold_duration_ms: u32,
        hovered: bool,
        alpha: u8,
    }

    impl ToastState {
        unsafe fn update_layered(&self, hwnd: HWND, alpha: u8) {
            let dst_pt = POINT {
                x: self.layout.pos_x,
                y: self.layout.pos_y,
            };
            let src_pt = POINT { x: 0, y: 0 };
            let sz = SIZE {
                cx: self.layout.total_w,
                cy: self.layout.total_h,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst_pt),
                Some(&sz),
                Some(self.mem_dc),
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }

        unsafe fn redraw(&self) {
            render_toast_dib(
                self.mem_dc,
                self.bits,
                &self.layout,
                self.dark,
                &self.title,
                &self.subtitle,
                self.hovered,
            );
        }
    }

    impl Drop for ToastState {
        fn drop(&mut self) {
            unsafe {
                if !self.mem_dc.is_invalid() {
                    if !self.old_obj.is_invalid() {
                        let _ = SelectObject(self.mem_dc, self.old_obj);
                    }
                    if !self.hbm.is_invalid() {
                        let _ = DeleteObject(self.hbm.into());
                    }
                    let _ = DeleteDC(self.mem_dc);
                } else if !self.hbm.is_invalid() {
                    let _ = DeleteObject(self.hbm.into());
                }
            }
        }
    }

    pub(super) unsafe fn render_toast_dib(
        mem_dc: HDC,
        bits: *mut c_void,
        layout: &ToastLayout,
        dark: bool,
        title: &str,
        subtitle: &str,
        hovered: bool,
    ) {
        if bits.is_null() || layout.total_w <= 0 || layout.total_h <= 0 {
            return;
        }
        let byte_len = (layout.total_w as usize)
            .saturating_mul(layout.total_h as usize)
            .saturating_mul(4);
        std::ptr::write_bytes(bits.cast::<u8>(), 0, byte_len);

        let pal = palette_for(dark);
        let scale = layout.scale;
        let pr = layout.capsule_rect();
        let radius = layout.radius;

        let _ = with_d2d_dw(|d2d, dw| {
            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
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
            let Ok(rt) = d2d.CreateDCRenderTarget(&rt_props) else {
                return;
            };
            let rc = RECT {
                left: 0,
                top: 0,
                right: layout.total_w,
                bottom: layout.total_h,
            };
            if rt.BindDC(mem_dc, &rc).is_err() {
                return;
            }
            rt.BeginDraw();
            rt.Clear(Some(&d2d_color(0x000000, 0.0)));

            // Fixed-step ambient shadow independent of DPI so high-DPI screens never build a dark ring.
            for i in (1..=SHADOW_STEPS).rev() {
                let frac = i as f32 / SHADOW_STEPS as f32;
                let expand = layout.shadow_spread * frac;
                let falloff = 1.0 - frac + (1.0 / SHADOW_STEPS as f32);
                let a = (if dark { 0.045 } else { 0.020 }) * falloff * falloff;
                if let Ok(sb) = rt.CreateSolidColorBrush(&d2d_color(0x000000, a), None) {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: pr.left - expand,
                            top: pr.top - expand + layout.shadow_y_off,
                            right: pr.right + expand,
                            bottom: pr.bottom + expand + layout.shadow_y_off,
                        },
                        radiusX: radius + expand * 0.45,
                        radiusY: radius + expand * 0.45,
                    };
                    rt.FillRoundedRectangle(&rr, &sb);
                }
            }

            // Capsule body + inset 0.5px hairline border (card_border, never control_border).
            let bg_hex = if hovered {
                if dark {
                    0x292E3A
                } else {
                    0xF0F6FF
                }
            } else {
                pal.card
            };
            let (bd_hex, bd_alpha) = if hovered {
                (pal.primary, 0.45)
            } else {
                (pal.card_border, 0.90)
            };
            if let (Ok(bg_b), Ok(bd_b)) = (
                rt.CreateSolidColorBrush(&d2d_color(bg_hex, 1.0), None),
                rt.CreateSolidColorBrush(&d2d_color(bd_hex, bd_alpha), None),
            ) {
                let fill_rr = D2D1_ROUNDED_RECT {
                    rect: pr,
                    radiusX: radius,
                    radiusY: radius,
                };
                rt.FillRoundedRectangle(&fill_rr, &bg_b);
                let border_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: pr.left + 0.5,
                        top: pr.top + 0.5,
                        right: pr.right - 0.5,
                        bottom: pr.bottom - 0.5,
                    },
                    radiusX: (radius - 0.5).max(1.0),
                    radiusY: (radius - 0.5).max(1.0),
                };
                rt.DrawRoundedRectangle(&border_rr, &bd_b, 1.0, None);
            }

            // Emerald checkmark circle
            let cy_f = (pr.top + pr.bottom) / 2.0;
            let icx = pr.left + layout.pad_h + layout.icon_sz / 2.0;
            if let (Ok(eb), Ok(wb)) = (
                rt.CreateSolidColorBrush(&d2d_color(pal.success, 1.0), None),
                rt.CreateSolidColorBrush(&d2d_color(0xFFFFFF, 1.0), None),
            ) {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: icx, Y: cy_f },
                        radiusX: layout.icon_sz / 2.0,
                        radiusY: layout.icon_sz / 2.0,
                    },
                    &eb,
                );
                let lx = pr.left + layout.pad_h;
                let ty = cy_f - layout.icon_sz / 2.0;
                let p1 = Vector2 {
                    X: lx + layout.icon_sz * 0.28,
                    Y: ty + layout.icon_sz * 0.52,
                };
                let p2 = Vector2 {
                    X: lx + layout.icon_sz * 0.44,
                    Y: ty + layout.icon_sz * 0.68,
                };
                let p3 = Vector2 {
                    X: lx + layout.icon_sz * 0.73,
                    Y: ty + layout.icon_sz * 0.34,
                };
                let style = d2d
                    .CreateStrokeStyle(
                        &D2D1_STROKE_STYLE_PROPERTIES {
                            startCap: D2D1_CAP_STYLE_ROUND,
                            endCap: D2D1_CAP_STYLE_ROUND,
                            dashCap: D2D1_CAP_STYLE_ROUND,
                            lineJoin: D2D1_LINE_JOIN_ROUND,
                            ..Default::default()
                        },
                        None,
                    )
                    .ok();
                rt.DrawLine(p1, p2, &wb, 2.2 * scale, style.as_ref());
                rt.DrawLine(p2, p3, &wb, 2.2 * scale, style.as_ref());
            }

            // Text layout
            let t_left = pr.left + layout.pad_h + layout.icon_sz + layout.gap;
            let t_right = pr.right - layout.pad_h;
            let hint_w = if layout.clickable { 92.0 * scale } else { 0.0 };
            let title_right = if layout.clickable {
                (t_right - hint_w - 8.0 * scale).max(t_left + 40.0 * scale)
            } else {
                t_right
            };
            let fam: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
            let loc: Vec<u16> = "zh-CN\0".encode_utf16().collect();

            if let (Ok(tf), Ok(tb)) = (
                dw.CreateTextFormat(
                    PCWSTR(fam.as_ptr()),
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    13.0 * scale,
                    PCWSTR(loc.as_ptr()),
                ),
                rt.CreateSolidColorBrush(&d2d_color(pal.text_primary, 1.0), None),
            ) {
                let _ = tf.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = tf.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    },
                    None,
                );
                let tw: Vec<u16> = title.encode_utf16().collect();
                let tr = if subtitle.is_empty() {
                    D2D_RECT_F {
                        left: t_left,
                        top: pr.top,
                        right: title_right,
                        bottom: pr.bottom,
                    }
                } else {
                    D2D_RECT_F {
                        left: t_left,
                        top: pr.top + 6.0 * scale,
                        right: title_right,
                        bottom: cy_f,
                    }
                };
                rt.DrawText(
                    &tw,
                    &tf,
                    &tr,
                    &tb,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            if layout.clickable {
                let hint_hex = if hovered {
                    pal.primary_soft_text
                } else {
                    pal.text_tertiary
                };
                if let (Ok(hf), Ok(hb)) = (
                    dw.CreateTextFormat(
                        PCWSTR(fam.as_ptr()),
                        None,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        11.0 * scale,
                        PCWSTR(loc.as_ptr()),
                    ),
                    rt.CreateSolidColorBrush(&d2d_color(hint_hex, 1.0), None),
                ) {
                    let _ = hf.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    let _ = hf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let _ = hf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                    let hw: Vec<u16> = OPEN_HINT_TEXT.encode_utf16().collect();
                    let hr = if subtitle.is_empty() {
                        D2D_RECT_F {
                            left: (t_right - hint_w).max(t_left),
                            top: pr.top,
                            right: t_right,
                            bottom: pr.bottom,
                        }
                    } else {
                        D2D_RECT_F {
                            left: (t_right - hint_w).max(t_left),
                            top: pr.top + 6.0 * scale,
                            right: t_right,
                            bottom: cy_f,
                        }
                    };
                    rt.DrawText(
                        &hw,
                        &hf,
                        &hr,
                        &hb,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            if !subtitle.is_empty() {
                if let (Ok(sf), Ok(sb)) = (
                    dw.CreateTextFormat(
                        PCWSTR(fam.as_ptr()),
                        None,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        11.5 * scale,
                        PCWSTR(loc.as_ptr()),
                    ),
                    rt.CreateSolidColorBrush(&d2d_color(pal.text_secondary, 1.0), None),
                ) {
                    let _ = sf.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    let _ = sf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let _ = sf.SetTrimming(
                        &DWRITE_TRIMMING {
                            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                            delimiter: 0,
                            delimiterCount: 0,
                        },
                        None,
                    );
                    let sw: Vec<u16> = subtitle.encode_utf16().collect();
                    let sr = D2D_RECT_F {
                        left: t_left,
                        top: cy_f,
                        right: t_right,
                        bottom: pr.bottom - 5.0 * scale,
                    };
                    rt.DrawText(
                        &sw,
                        &sf,
                        &sr,
                        &sb,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            let _ = rt.EndDraw(None, None);
        });
    }

    fn lp_x(l: LPARAM) -> i32 {
        (l.0 as i32 & 0xFFFF) as i16 as i32
    }

    fn lp_y(l: LPARAM) -> i32 {
        ((l.0 as i32 >> 16) & 0xFFFF) as i16 as i32
    }

    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ToastState;
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCHITTEST => {
                if !ptr.is_null() {
                    let state = &*ptr;
                    if state.target_path.is_some() {
                        let lx = lp_x(l) - state.layout.pos_x;
                        let ly = lp_y(l) - state.layout.pos_y;
                        if state.layout.point_in_capsule(lx, ly) {
                            return LRESULT(HTCLIENT as isize);
                        }
                    }
                }
                return LRESULT(HTTRANSPARENT as isize);
            }
            WM_SETCURSOR => {
                if !ptr.is_null() {
                    let state = &*ptr;
                    let hit = (l.0 & 0xFFFF) as u32;
                    if state.target_path.is_some() && hit == HTCLIENT {
                        if let Ok(cur) = LoadCursorW(None, IDC_HAND) {
                            SetCursor(Some(cur));
                            return LRESULT(1);
                        }
                    }
                }
            }
            WM_MOUSEMOVE => {
                if !ptr.is_null() {
                    let (should_track, redraw_alpha) = {
                        let state = &mut *ptr;
                        if state.target_path.is_some() {
                            let mut track = false;
                            let mut changed = false;
                            if !state.hovered {
                                state.hovered = true;
                                track = true;
                                changed = true;
                            }
                            if state.phase == ToastPhase::FadeOut {
                                state.phase = ToastPhase::Hold;
                                state.hold_ms = HOLD_RESUME_MS;
                                state.alpha = 255;
                                changed = true;
                            }
                            if changed {
                                state.redraw();
                            }
                            (track, if changed { Some(state.alpha) } else { None })
                        } else {
                            (false, None)
                        }
                    };
                    if should_track {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    if let Some(alpha) = redraw_alpha {
                        let state = &*ptr;
                        state.update_layered(hwnd, alpha);
                    }
                }
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                if !ptr.is_null() {
                    let alpha_opt = {
                        let state = &mut *ptr;
                        if state.hovered {
                            state.hovered = false;
                            state.redraw();
                            Some(state.alpha)
                        } else {
                            None
                        }
                    };
                    if let Some(alpha) = alpha_opt {
                        let state = &*ptr;
                        state.update_layered(hwnd, alpha);
                    }
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let open_target = if !ptr.is_null() {
                    let state = &*ptr;
                    if let Some(ref target) = state.target_path {
                        if state.layout.point_in_capsule(lp_x(l), lp_y(l)) {
                            Some(target.clone())
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(target) = open_target {
                    open_path_in_explorer(&target);
                    let _ = KillTimer(Some(hwnd), TIMER_ID);
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                let _ = KillTimer(Some(hwnd), TIMER_ID);
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            WM_TIMER if w.0 == TIMER_ID => {
                if ptr.is_null() {
                    return LRESULT(0);
                }
                let mut should_destroy = false;
                let alpha_to_apply = {
                    let state = &mut *ptr;
                    match state.phase {
                        ToastPhase::FadeIn => {
                            state.step = state.step.saturating_add(1);
                            let alpha = ((state.step as f32 / FADE_IN_STEPS as f32) * 255.0)
                                .clamp(0.0, 255.0) as u8;
                            state.alpha = alpha;
                            if state.step >= FADE_IN_STEPS {
                                state.phase = ToastPhase::Hold;
                                state.hold_ms = 0;
                            }
                            Some(alpha)
                        }
                        ToastPhase::Hold => {
                            if !state.hovered {
                                state.hold_ms = state.hold_ms.saturating_add(TICK_MS);
                                if state.hold_ms >= state.hold_duration_ms {
                                    state.phase = ToastPhase::FadeOut;
                                    state.step = FADE_OUT_STEPS;
                                }
                            }
                            None
                        }
                        ToastPhase::FadeOut => {
                            if state.step == 0 {
                                should_destroy = true;
                                None
                            } else {
                                state.step -= 1;
                                let alpha = ((state.step as f32 / FADE_OUT_STEPS as f32) * 255.0)
                                    .clamp(0.0, 255.0)
                                    as u8;
                                state.alpha = alpha;
                                if state.step == 0 {
                                    should_destroy = true;
                                }
                                Some(alpha)
                            }
                        }
                    }
                };
                if let Some(alpha) = alpha_to_apply {
                    let state = &*ptr;
                    state.update_layered(hwnd, alpha);
                }
                if should_destroy {
                    let _ = KillTimer(Some(hwnd), TIMER_ID);
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(hwnd), TIMER_ID);
                PostQuitMessage(0);
                return LRESULT(0);
            }
            WM_NCDESTROY => {
                if !ptr.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(ptr));
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, w, l)
    }

    fn register_toast_class() -> Vec<u16> {
        static REGISTER: Once = Once::new();
        let cls_name: Vec<u16> = "ScrshotSaveToastV2\0".encode_utf16().collect();
        REGISTER.call_once(|| unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: PCWSTR(cls_name.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
        });
        cls_name
    }

    unsafe fn disable_dwm_frame(hwnd: HWND) {
        let ncrp_disabled: i32 = 1; // DWMNCRP_DISABLED
        let corner_none: i32 = 1; // DWMWCP_DONOTROUND
        let border_none: u32 = 0xFFFFFFFE; // DWMWA_COLOR_NONE
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(2),
            (&ncrp_disabled as *const i32).cast::<c_void>(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(33),
            (&corner_none as *const i32).cast::<c_void>(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(34),
            (&border_none as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
    }

    pub(super) unsafe fn create_dib_surface(
        width: i32,
        height: i32,
    ) -> Option<(HDC, HBITMAP, HGDIOBJ, *mut c_void)> {
        let mem_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(hbm) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            return None;
        };
        if bits.is_null() {
            let _ = DeleteObject(hbm.into());
            let _ = DeleteDC(mem_dc);
            return None;
        }
        let old_obj = SelectObject(mem_dc, hbm.into());
        Some((mem_dc, hbm, old_obj, bits))
    }

    pub unsafe fn run_toast(title: &str, subtitle: &str) {
        let target_path = resolve_openable_path(subtitle);
        let clickable = target_path.is_some();
        let dark = current_is_dark();
        let (cx, cy) = cursor_pos_physical();
        let mon = monitor_at_rect(RectI::new(cx, cy, 1, 1));
        let scale = mon.as_ref().map_or(1.0, |m| m.scale()) as f32;
        let work = mon
            .map(|m| m.work_rect)
            .unwrap_or(RectI::new(0, 0, 1920, 1080));

        let layout = ToastLayout::compute(title, subtitle, clickable, scale, work);
        if layout.total_w <= 0 || layout.total_h <= 0 {
            return;
        }

        let Some((mem_dc, hbm, old_obj, bits)) = create_dib_surface(layout.total_w, layout.total_h)
        else {
            return;
        };

        let cls_name = register_toast_class();
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let mut ex_style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        if !clickable {
            ex_style |= WS_EX_TRANSPARENT;
        }

        let state = Box::new(ToastState {
            title: title.to_string(),
            subtitle: subtitle.to_string(),
            target_path,
            dark,
            layout,
            mem_dc,
            hbm,
            old_obj,
            bits,
            phase: ToastPhase::FadeIn,
            step: 0,
            hold_ms: 0,
            hold_duration_ms: if clickable {
                HOLD_CLICKABLE_MS
            } else {
                HOLD_PASSIVE_MS
            },
            hovered: false,
            alpha: 0,
        });

        let Ok(hwnd) = CreateWindowExW(
            ex_style,
            PCWSTR(cls_name.as_ptr()),
            PCWSTR(cls_name.as_ptr()),
            WS_POPUP,
            layout.pos_x,
            layout.pos_y,
            layout.total_w,
            layout.total_h,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            return;
        };

        disable_dwm_frame(hwnd);
        state.redraw();
        // Initialize the layered surface at alpha=0 BEFORE ShowWindow so DWM never flashes a black frame.
        state.update_layered(hwnd, 0);

        let raw = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);

        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if SetTimer(Some(hwnd), TIMER_ID, TICK_MS, None) == 0 {
            let _ = DestroyWindow(hwnd);
            return;
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(windows)]
use win::run_toast;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("scrshot_toast_{tag}_{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn test_resolve_openable_path() {
        let dir = make_temp_dir("resolve");
        let file = dir.join("截图 测试.png");
        fs::write(&file, b"png").expect("write temp file");

        assert_eq!(
            resolve_openable_path(&file.to_string_lossy()),
            Some(file.clone())
        );
        assert_eq!(
            resolve_openable_path(&dir.to_string_lossy()),
            Some(dir.clone())
        );
        assert_eq!(resolve_openable_path("1920 × 1080 px"), None);
        assert_eq!(resolve_openable_path("   "), None);
        assert_eq!(
            resolve_openable_path(&dir.join("missing.png").to_string_lossy()),
            None
        );

        let _ = fs::remove_file(&file);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_build_explorer_open_arg() {
        let dir = make_temp_dir("explorer");
        let file = dir.join("Scrshot 2026 中文.png");
        fs::write(&file, b"png").expect("write temp file");

        let file_arg = build_explorer_open_arg(&file).expect("file arg");
        assert!(file_arg.starts_with("/select,\""), "got {file_arg}");
        assert!(file_arg.ends_with('"'), "got {file_arg}");
        assert!(file_arg.contains("Scrshot 2026 中文.png"), "got {file_arg}");
        assert!(!file_arg.contains(r"\\?\"), "got {file_arg}");

        let extended = PathBuf::from(format!(
            r"\\?\{}",
            file.to_string_lossy().replace('/', "\\")
        ));
        let ext_arg = build_explorer_open_arg(&extended).expect("extended arg");
        assert!(!ext_arg.contains(r"\\?\"), "got {ext_arg}");

        let dir_arg = build_explorer_open_arg(&dir).expect("dir arg");
        assert!(
            dir_arg.starts_with('"') && dir_arg.ends_with('"'),
            "got {dir_arg}"
        );
        assert!(!dir_arg.starts_with("/select,"), "got {dir_arg}");

        // Fallback to parent directory if the file was deleted after the toast appeared
        fs::remove_file(&file).expect("remove temp file");
        let fallback_arg = build_explorer_open_arg(&file).expect("fallback arg");
        assert_eq!(fallback_arg, dir_arg);

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn test_render_toast_dib_no_dark_border_or_bottom_clip() {
        use crate::core::smart_snapper::RectI;
        use windows::Win32::Graphics::Gdi::{DeleteDC, DeleteObject, SelectObject};

        let work = RectI::new(0, 0, 1920, 1080);
        let subtitle = r"C:\Users\Demo\Pictures\Scrshot\Scrshot_20261225_160500.png";
        let layout = win::ToastLayout::compute("已自动保存截图", subtitle, true, 1.5, work);

        for (dark, hovered) in [(false, false), (false, true), (true, false), (true, true)] {
            unsafe {
                let (mem_dc, hbm, old_obj, bits) =
                    win::create_dib_surface(layout.total_w, layout.total_h).expect("dib");
                win::render_toast_dib(
                    mem_dc,
                    bits,
                    &layout,
                    dark,
                    "已自动保存截图",
                    subtitle,
                    hovered,
                );

                let w = layout.total_w as usize;
                let h = layout.total_h as usize;
                let px = std::slice::from_raw_parts(bits.cast::<u8>(), w * h * 4);
                let pixel = |x: usize, y: usize| -> (u8, u8, u8, u8) {
                    let i = (y * w + x) * 4;
                    (px[i], px[i + 1], px[i + 2], px[i + 3]) // B, G, R, A
                };

                // All outer DIB boundaries must stay soft/transparent (no clipped bottom shadow or black frame)
                for x in 0..w {
                    assert!(
                        pixel(x, 0).3 <= 12,
                        "top clip dark={dark} hovered={hovered} x={x}"
                    );
                    assert!(
                        pixel(x, h - 1).3 <= 12,
                        "bottom clip dark={dark} hovered={hovered} x={x} a={}",
                        pixel(x, h - 1).3
                    );
                }
                for y in 0..h {
                    assert!(
                        pixel(0, y).3 <= 12,
                        "left clip dark={dark} hovered={hovered} y={y}"
                    );
                    assert!(
                        pixel(w - 1, y).3 <= 12,
                        "right clip dark={dark} hovered={hovered} y={y}"
                    );
                }

                if !dark && !hovered {
                    let pr = layout.capsule_rect();
                    let mid_y = ((pr.top + pr.bottom) / 2.0) as usize;
                    let left_border_x = pr.left as usize;
                    let (b, g, r, a) = pixel(left_border_x, mid_y);
                    assert_eq!(a, 255, "capsule border pixel should be opaque");
                    assert!(
                        r >= 210 && g >= 210 && b >= 210,
                        "expected subtle light border, got rgb=({r},{g},{b})"
                    );
                    let outside_a = pixel(left_border_x.saturating_sub(2), mid_y).3;
                    assert!(
                        outside_a <= 45,
                        "expected soft outer shadow 2px outside capsule, got alpha={outside_a}"
                    );
                }

                let _ = SelectObject(mem_dc, old_obj);
                let _ = DeleteObject(hbm.into());
                let _ = DeleteDC(mem_dc);
            }
        }
    }
}
