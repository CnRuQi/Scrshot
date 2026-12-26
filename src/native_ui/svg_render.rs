use std::sync::OnceLock;
use tiny_skia::{Pixmap, Transform};

pub const APP_ICON_PNG: &[u8] = include_bytes!("../../resources/app_icon_256.png");

pub fn svg_bytes(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "tool_rect" => include_bytes!("../../resources/icons/toolbar/tool_rect.svg"),
        "tool_arrow" => include_bytes!("../../resources/icons/toolbar/tool_arrow.svg"),
        "tool_pencil" => include_bytes!("../../resources/icons/toolbar/tool_pencil.svg"),
        "tool_text" => include_bytes!("../../resources/icons/toolbar/tool_text.svg"),
        "tool_mosaic" => include_bytes!("../../resources/icons/toolbar/tool_mosaic.svg"),
        "tool_char_edit" => include_bytes!("../../resources/icons/toolbar/tool_char_edit.svg"),
        "tool_ocr" => include_bytes!("../../resources/icons/toolbar/tool_ocr.svg"),
        "tool_formula" => include_bytes!("../../resources/icons/toolbar/tool_formula.svg"),
        "tool_scroll_capture" => include_bytes!("../../resources/icons/toolbar/tool_scroll_capture.svg"),
        "tool_gif" => include_bytes!("../../resources/icons/toolbar/tool_gif.svg"),
        "tool_undo" => include_bytes!("../../resources/icons/toolbar/tool_undo.svg"),
        "tool_pin" => include_bytes!("../../resources/icons/toolbar/tool_pin.svg"),
        "tool_save" => include_bytes!("../../resources/icons/toolbar/tool_save.svg"),
        "tool_cancel" => include_bytes!("../../resources/icons/toolbar/tool_cancel.svg"),
        "tool_confirm" => include_bytes!("../../resources/icons/toolbar/tool_confirm.svg"),
        "tool_palette" => include_bytes!("../../resources/icons/toolbar/tool_palette.svg"),
        "tool_stroke_thin" => include_bytes!("../../resources/icons/toolbar/tool_stroke_thin.svg"),
        "tool_stroke_medium" => include_bytes!("../../resources/icons/toolbar/tool_stroke_medium.svg"),
        "tool_stroke_thick" => include_bytes!("../../resources/icons/toolbar/tool_stroke_thick.svg"),
        "ui_check" => include_bytes!("../../resources/icons/ui/ui_check.svg"),
        "ui_copy" => include_bytes!("../../resources/icons/ui/ui_copy.svg"),
        "ui_download" => include_bytes!("../../resources/icons/ui/ui_download.svg"),
        "ui_folder" => include_bytes!("../../resources/icons/ui/ui_folder.svg"),
        "ui_fullscreen" => include_bytes!("../../resources/icons/ui/ui_fullscreen.svg"),
        "ui_globe" => include_bytes!("../../resources/icons/ui/ui_globe.svg"),
        "ui_info" => include_bytes!("../../resources/icons/ui/ui_info.svg"),
        "ui_keyboard" => include_bytes!("../../resources/icons/ui/ui_keyboard.svg"),
        "ui_plugin" => include_bytes!("../../resources/icons/ui/ui_plugin.svg"),
        "ui_quit" => include_bytes!("../../resources/icons/ui/ui_quit.svg"),
        "ui_settings" => include_bytes!("../../resources/icons/ui/ui_settings.svg"),
        "ui_snap" => include_bytes!("../../resources/icons/ui/ui_snap.svg"),
        "ui_snip" => include_bytes!("../../resources/icons/ui/ui_snip.svg"),
        "ui_spark" => include_bytes!("../../resources/icons/ui/ui_spark.svg"),
        "ui_startup" => include_bytes!("../../resources/icons/ui/ui_startup.svg"),
        "ui_stop" => include_bytes!("../../resources/icons/ui/ui_stop.svg"),
        "ui_theme" => include_bytes!("../../resources/icons/ui/ui_theme.svg"),
        "ui_tip" => include_bytes!("../../resources/icons/ui/ui_tip.svg"),
        "ui_trash" => include_bytes!("../../resources/icons/ui/ui_trash.svg"),
        "ui_update" => include_bytes!("../../resources/icons/ui/ui_update.svg"),
        _ => return None,
    })
}

/// Renders an embedded SVG icon tinted with `rgb` to a premultiplied RGBA tiny-skia Pixmap.
pub fn render_svg_rgba(name: &str, size_px: u32, rgb: u32) -> Option<Pixmap> {
    let raw = svg_bytes(name)?;
    let hex = format!("#{:06X}", rgb & 0xFFFFFF);
    let text = std::str::from_utf8(raw).ok()?.replace("currentColor", &hex);
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(text.as_bytes(), &opt).ok()?;
    let sz = tree.size();
    if !sz.width().is_finite()
        || !sz.height().is_finite()
        || sz.width() <= 0.0
        || sz.height() <= 0.0
        || size_px == 0
        || size_px > 4096
    {
        return None;
    }
    let mut pixmap = Pixmap::new(size_px, size_px)?;
    let sx = size_px as f32 / sz.width();
    let sy = size_px as f32 / sz.height();
    resvg::render(&tree, Transform::from_scale(sx, sy), &mut pixmap.as_mut());
    Some(pixmap)
}

/// Premultiplied RGBA -> premultiplied BGRA (for Direct2D & GDI 32bpp DIBs).
pub fn premul_rgba_to_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for px in rgba.as_chunks::<4>().0 {
        out.push(px[2]);
        out.push(px[1]);
        out.push(px[0]);
        out.push(px[3]);
    }
    out
}

pub fn render_svg_bgra(name: &str, size_px: u32, rgb: u32) -> Option<Vec<u8>> {
    let pm = render_svg_rgba(name, size_px, rgb)?;
    Some(premul_rgba_to_bgra(pm.data()))
}

pub fn app_icon_rgba(size_px: u32) -> Vec<u8> {
    if size_px == 0 {
        return Vec::new();
    }
    static BASE: OnceLock<image::RgbaImage> = OnceLock::new();
    let base = BASE.get_or_init(|| {
        image::load_from_memory(APP_ICON_PNG)
            .map(|i| i.to_rgba8())
            .unwrap_or_else(|_| image::RgbaImage::new(32, 32))
    });
    if base.width() == size_px && base.height() == size_px {
        base.as_raw().clone()
    } else {
        image::imageops::resize(base, size_px, size_px, image::imageops::FilterType::Lanczos3)
            .into_raw()
    }
}

/// Creates a Win32 HICON (32x32) from the embedded app icon, optionally adding a red update badge dot.
#[cfg(windows)]
pub fn create_tray_hicon(with_badge: bool) -> windows::Win32::UI::WindowsAndMessaging::HICON {
    use windows::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};

    let s = 32u32;
    let mut rgba = app_icon_rgba(s);

    if with_badge {
        // Draw crisp #FF3B30 red dot with white ring at top-right (center 25,7, outer r=6, inner r=4.5)
        for y in 0..s {
            for x in 0..s {
                let dx = x as f32 + 0.5 - 25.0;
                let dy = y as f32 + 0.5 - 7.0;
                let d = (dx * dx + dy * dy).sqrt();
                let idx = ((y * s + x) * 4) as usize;
                if d <= 4.3 {
                    rgba[idx] = 0xFF;
                    rgba[idx + 1] = 0x3B;
                    rgba[idx + 2] = 0x30;
                    rgba[idx + 3] = 0xFF;
                } else if d <= 6.0 {
                    rgba[idx] = 0xFF;
                    rgba[idx + 1] = 0xFF;
                    rgba[idx + 2] = 0xFF;
                    rgba[idx + 3] = 0xFF;
                }
            }
        }
    }

    let bgra = crate::core::image_exporter::rgba_to_bgra(&rgba);
    let expected = (s * s * 4) as usize;
    if bgra.len() < expected {
        return windows::Win32::UI::WindowsAndMessaging::HICON::default();
    }
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: s as i32,
                biHeight: -(s as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(color_bm) = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return windows::Win32::UI::WindowsAndMessaging::HICON::default();
        };
        if bits.is_null() {
            let _ = DeleteObject(color_bm.into());
            return windows::Win32::UI::WindowsAndMessaging::HICON::default();
        }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), expected);
        let mask_bm = CreateBitmap(s as i32, s as i32, 1, 1, None);
        if mask_bm.is_invalid() {
            let _ = DeleteObject(color_bm.into());
            return windows::Win32::UI::WindowsAndMessaging::HICON::default();
        }
        let ii = ICONINFO {
            fIcon: windows::core::BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bm,
            hbmColor: color_bm,
        };
        let hicon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(color_bm.into());
        let _ = DeleteObject(mask_bm.into());
        hicon
    }
}
