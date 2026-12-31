use crate::core::smart_snapper::RectI;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolAction {
    None,
    Rect,
    Arrow,
    Pencil,
    Text,
    Mosaic,
    CharEdit,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ArrowGeometry {
    pub tip: (f32, f32),
    pub wing1: (f32, f32),
    pub wing2: (f32, f32),
    pub shaft: Option<((f32, f32), (f32, f32))>,
}

/// Computes arrow triangle head and shortened shaft endpoints so a flat-capped
/// shaft terminates strictly inside the arrow head without overshooting the tip.
pub(crate) fn compute_arrow_geometry(
    start: (f32, f32),
    end: (f32, f32),
    width: f32,
) -> Option<ArrowGeometry> {
    if !start.0.is_finite()
        || !start.1.is_finite()
        || !end.0.is_finite()
        || !end.1.is_finite()
        || !width.is_finite()
        || width <= 0.0
    {
        return None;
    }
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let len = (dx * dx + dy * dy).sqrt();
    if !len.is_finite() || len < 2.0 {
        return None;
    }
    let angle = dy.atan2(dx);
    let arrow_sz = 12.0f32.max(width * 3.5);
    let a_ang = 0.5f32;
    let base_depth = arrow_sz * a_ang.cos();
    let shaft_trim = base_depth * 0.85;
    let ux = dx / len;
    let uy = dy / len;

    let wing1 = (
        end.0 - arrow_sz * (angle - a_ang).cos(),
        end.1 - arrow_sz * (angle - a_ang).sin(),
    );
    let wing2 = (
        end.0 - arrow_sz * (angle + a_ang).cos(),
        end.1 - arrow_sz * (angle + a_ang).sin(),
    );
    let shaft = if len > shaft_trim {
        Some((start, (end.0 - ux * shaft_trim, end.1 - uy * shaft_trim)))
    } else {
        None
    };
    Some(ArrowGeometry {
        tip: end,
        wing1,
        wing2,
        shaft,
    })
}

#[derive(Debug, Clone)]
pub enum Annotation {
    Rect {
        rect: RectI,
        color: u32,
        width: f32,
    },
    Arrow {
        start: (f32, f32),
        end: (f32, f32),
        color: u32,
        width: f32,
    },
    Pencil {
        points: Vec<(f32, f32)>,
        color: u32,
        width: f32,
    },
    Text {
        pos: (i32, i32),
        text: String,
        color: u32,
        font_size: f32,
        font_family: String,
        bold: bool,
    },
    Mosaic {
        rect: RectI,
        patch_bgra: Vec<u8>,
        width: usize,
        height: usize,
    },
    SingleCharEdit {
        logical_box: RectI,
        patch_rect: RectI,
        patch_bgra: Vec<u8>,
        patch_w: usize,
        patch_h: usize,
        replacement: String,
        color: u32,
        font_size: f32,
        font_family: String,
        bold: bool,
    },
}

pub fn build_mosaic_patch(
    src_bgra: &[u8],
    src_w: usize,
    src_h: usize,
    rect: RectI,
    block_size: usize,
) -> Option<(RectI, Vec<u8>, usize, usize)> {
    if src_w == 0 || src_h == 0 {
        return None;
    }
    let expected = src_w.checked_mul(src_h)?.checked_mul(4)?;
    if src_bgra.len() < expected {
        return None;
    }
    let max_w = i32::try_from(src_w).ok()?;
    let max_h = i32::try_from(src_h).ok()?;
    let valid = rect
        .normalized()
        .intersected(RectI::new(0, 0, max_w, max_h));
    if valid.is_empty() {
        return None;
    }
    let bs = block_size.max(4);
    let pw = valid.w as usize;
    let ph = valid.h as usize;
    let out_len = pw.checked_mul(ph)?.checked_mul(4)?;
    let mut out = vec![255u8; out_len];

    let mut y = 0usize;
    while y < ph {
        let bh = bs.min(ph - y);
        let mut x = 0usize;
        while x < pw {
            let bw = bs.min(pw - x);
            let sx = (valid.x as usize + x + bw / 2).min(src_w - 1);
            let sy = (valid.y as usize + y + bh / 2).min(src_h - 1);
            let si = (sy * src_w + sx) * 4;
            let b = src_bgra[si];
            let g = src_bgra[si + 1];
            let r = src_bgra[si + 2];
            for by in y..y + bh {
                for bx in x..x + bw {
                    let di = (by * pw + bx) * 4;
                    out[di] = b;
                    out[di + 1] = g;
                    out[di + 2] = r;
                    out[di + 3] = 255;
                }
            }
            x += bs;
        }
        y += bs;
    }
    Some((valid, out, pw, ph))
}

#[derive(Debug, Default)]
pub struct AnnotationManager {
    pub items: Vec<Annotation>,
}

impl AnnotationManager {
    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn push(&mut self, item: Annotation) {
        self.items.push(item);
    }

    pub fn undo(&mut self) -> bool {
        self.items.pop().is_some()
    }
}

#[cfg(windows)]
pub(crate) fn with_d2d_dw<R>(
    f: impl FnOnce(
        &windows::Win32::Graphics::Direct2D::ID2D1Factory,
        &windows::Win32::Graphics::DirectWrite::IDWriteFactory,
    ) -> R,
) -> Option<R> {
    use std::cell::RefCell;
    use windows::Win32::Graphics::Direct2D::{
        D2D1CreateFactory, ID2D1Factory, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
    };

    thread_local! {
        static CACHE: RefCell<Option<(ID2D1Factory, IDWriteFactory)>> = const { RefCell::new(None) };
    }

    CACHE.with(|cell| {
        let mut guard = cell.borrow_mut();
        if guard.is_none() {
            let d2d = unsafe {
                D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
            }
            .ok()?;
            let dw = unsafe { DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) }
                .ok()?;
            *guard = Some((d2d, dw));
        }
        guard.as_ref().map(|(d2d, dw)| f(d2d, dw))
    })
}

/// Renders all annotations onto a cropped BGRA region via Direct2D/DirectWrite
/// directly onto a DIBSection so exported screenshots match the live Direct2D overlay 1:1.
#[cfg(windows)]
pub fn composite_annotations_bgra(
    base_bgra: &[u8],
    crop_rect: RectI,
    items: &[Annotation],
) -> Vec<u8> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::{
        ID2D1DCRenderTarget, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        D2D1_RENDER_TARGET_USAGE_NONE,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };

    if crop_rect.w <= 0 || crop_rect.h <= 0 || items.is_empty() {
        return base_bgra.to_vec();
    }
    let w = crop_rect.w as usize;
    let h = crop_rect.h as usize;
    let Some(byte_len) = w.checked_mul(h).and_then(|v| v.checked_mul(4)) else {
        return base_bgra.to_vec();
    };
    if base_bgra.len() < byte_len {
        return base_bgra.to_vec();
    }

    unsafe {
        let mem_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() {
            return base_bgra.to_vec();
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: crop_rect.w,
                biHeight: -crop_rect.h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(hbm) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            return base_bgra.to_vec();
        };
        if bits.is_null() {
            let _ = DeleteObject(hbm.into());
            let _ = DeleteDC(mem_dc);
            return base_bgra.to_vec();
        }
        let old = SelectObject(mem_dc, hbm.into());
        std::ptr::copy_nonoverlapping(base_bgra.as_ptr(), bits.cast::<u8>(), byte_len);

        with_d2d_dw(|d2d, dw| {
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
            if let Ok(rt) = d2d.CreateDCRenderTarget(&rt_props) {
                let rc = RECT {
                    left: 0,
                    top: 0,
                    right: crop_rect.w,
                    bottom: crop_rect.h,
                };
                if rt.BindDC(mem_dc, &rc).is_ok() {
                    rt.BeginDraw();
                    let ox = -(crop_rect.x as f32);
                    let oy = -(crop_rect.y as f32);
                    draw_annotations_d2d(&rt, dw, items, ox, oy);
                    let _ = rt.EndDraw(None, None);
                }
                let _: ID2D1DCRenderTarget = rt;
            }
        });

        let mut out = std::slice::from_raw_parts(bits.cast::<u8>(), byte_len).to_vec();
        for px in out.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        SelectObject(mem_dc, old);
        let _ = DeleteObject(hbm.into());
        let _ = DeleteDC(mem_dc);
        out
    }
}

/// Converts a `0xRRGGBB` color and alpha into a `D2D1_COLOR_F`.
///
/// # Safety
/// Pure value conversion; marked `unsafe` only for signature compatibility with Direct2D call sites.
#[cfg(windows)]
pub unsafe fn d2d_color(
    rgb: u32,
    a: f32,
) -> windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
    let alpha = if a.is_finite() {
        a.clamp(0.0, 1.0)
    } else {
        0.0
    };
    windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
        r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
        g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
        b: (rgb & 0xFF) as f32 / 255.0,
        a: alpha,
    }
}

/// Draws all annotations onto a Direct2D render target offset by `(ox, oy)`.
///
/// # Safety
/// Caller must ensure `rt` is inside an active `BeginDraw`/`EndDraw` block on its owning thread
/// and `dw` is a valid `IDWriteFactory`.
#[cfg(windows)]
pub unsafe fn draw_annotations_d2d<T>(
    rt: &T,
    dw: &windows::Win32::Graphics::DirectWrite::IDWriteFactory,
    items: &[Annotation],
    ox: f32,
    oy: f32,
) where
    T: windows::core::Interface,
{
    use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
    let Ok(rt_base) = rt.cast::<ID2D1RenderTarget>() else {
        return;
    };
    for item in items {
        draw_single_annotation_d2d(&rt_base, dw, item, ox, oy);
    }
}

/// Draws a single annotation onto a Direct2D render target offset by `(ox, oy)`.
///
/// # Safety
/// Caller must ensure `rt` is inside an active `BeginDraw`/`EndDraw` block on its owning thread
/// and `dw` is a valid `IDWriteFactory`.
#[cfg(windows)]
pub unsafe fn draw_single_annotation_d2d(
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    dw: &windows::Win32::Graphics::DirectWrite::IDWriteFactory,
    item: &Annotation,
    ox: f32,
    oy: f32,
) {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
        D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_FLAT,
        D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_LINE_JOIN_ROUND,
        D2D1_STROKE_STYLE_PROPERTIES,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
        DWRITE_FONT_WEIGHT_NORMAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows_numerics::Vector2;

    if !ox.is_finite() || !oy.is_finite() {
        return;
    }
    let Ok(factory) = rt.GetFactory() else {
        return;
    };
    let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        ..Default::default()
    };
    let round_style = factory.CreateStrokeStyle(&stroke_props, None).ok();

    match item {
        Annotation::Rect { rect, color, width } => {
            let n = rect.normalized();
            if n.is_empty() || !width.is_finite() || *width <= 0.0 {
                return;
            }
            if let Ok(brush) = rt.CreateSolidColorBrush(&d2d_color(*color, 1.0), None) {
                let r = D2D_RECT_F {
                    left: n.x as f32 + ox,
                    top: n.y as f32 + oy,
                    right: n.right() as f32 + ox,
                    bottom: n.bottom() as f32 + oy,
                };
                rt.DrawRectangle(&r, &brush, *width, None);
            }
        }
        Annotation::Arrow {
            start,
            end,
            color,
            width,
        } => {
            let Some(geom) = compute_arrow_geometry(
                (start.0 + ox, start.1 + oy),
                (end.0 + ox, end.1 + oy),
                *width,
            ) else {
                return;
            };
            if let Ok(brush) = rt.CreateSolidColorBrush(&d2d_color(*color, 1.0), None) {
                if let Some((s0, s1)) = geom.shaft {
                    let shaft_props = D2D1_STROKE_STYLE_PROPERTIES {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_FLAT,
                        dashCap: D2D1_CAP_STYLE_ROUND,
                        lineJoin: D2D1_LINE_JOIN_ROUND,
                        ..Default::default()
                    };
                    let shaft_style = factory.CreateStrokeStyle(&shaft_props, None).ok();
                    rt.DrawLine(
                        Vector2 { X: s0.0, Y: s0.1 },
                        Vector2 { X: s1.0, Y: s1.1 },
                        &brush,
                        *width,
                        shaft_style.as_ref(),
                    );
                }
                if let Ok(pg) = factory.CreatePathGeometry() {
                    if let Ok(sink) = pg.Open() {
                        sink.BeginFigure(
                            Vector2 {
                                X: geom.tip.0,
                                Y: geom.tip.1,
                            },
                            D2D1_FIGURE_BEGIN_FILLED,
                        );
                        sink.AddLine(Vector2 {
                            X: geom.wing1.0,
                            Y: geom.wing1.1,
                        });
                        sink.AddLine(Vector2 {
                            X: geom.wing2.0,
                            Y: geom.wing2.1,
                        });
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        if sink.Close().is_ok() {
                            rt.FillGeometry(&pg, &brush, None);
                        }
                    }
                }
            }
        }
        Annotation::Pencil {
            points,
            color,
            width,
        } => {
            if points.len() >= 2 && width.is_finite() && *width > 0.0 {
                if let Ok(brush) = rt.CreateSolidColorBrush(&d2d_color(*color, 1.0), None) {
                    for pair in points.windows(2) {
                        if !pair[0].0.is_finite()
                            || !pair[0].1.is_finite()
                            || !pair[1].0.is_finite()
                            || !pair[1].1.is_finite()
                        {
                            continue;
                        }
                        rt.DrawLine(
                            Vector2 {
                                X: pair[0].0 + ox,
                                Y: pair[0].1 + oy,
                            },
                            Vector2 {
                                X: pair[1].0 + ox,
                                Y: pair[1].1 + oy,
                            },
                            &brush,
                            *width,
                            round_style.as_ref(),
                        );
                    }
                }
            }
        }
        Annotation::Mosaic {
            rect,
            patch_bgra,
            width,
            height,
        } => {
            let n = rect.normalized();
            let Some(expected) = width.checked_mul(*height).and_then(|v| v.checked_mul(4)) else {
                return;
            };
            if n.is_empty() || *width == 0 || *height == 0 || patch_bgra.len() < expected {
                return;
            }
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let size = D2D_SIZE_U {
                width: *width as u32,
                height: *height as u32,
            };
            if let Ok(bmp) = rt.CreateBitmap(
                size,
                Some(patch_bgra.as_ptr().cast()),
                (*width * 4) as u32,
                &props,
            ) {
                let dst = D2D_RECT_F {
                    left: n.x as f32 + ox,
                    top: n.y as f32 + oy,
                    right: n.right() as f32 + ox,
                    bottom: n.bottom() as f32 + oy,
                };
                rt.DrawBitmap(
                    &bmp,
                    Some(&dst),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        }
        Annotation::Text {
            pos,
            text,
            color,
            font_size,
            font_family,
            bold,
        } => {
            if text.is_empty() || !font_size.is_finite() || *font_size <= 0.0 {
                return;
            }
            let fam_w: Vec<u16> = font_family
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let loc_w: Vec<u16> = "zh-CN\0".encode_utf16().collect();
            let txt_w: Vec<u16> = text.encode_utf16().collect();
            if let (Ok(fmt), Ok(brush)) = (
                dw.CreateTextFormat(
                    PCWSTR(fam_w.as_ptr()),
                    None,
                    if *bold {
                        DWRITE_FONT_WEIGHT_BOLD
                    } else {
                        DWRITE_FONT_WEIGHT_NORMAL
                    },
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    *font_size * 96.0 / 72.0,
                    PCWSTR(loc_w.as_ptr()),
                ),
                rt.CreateSolidColorBrush(&d2d_color(*color, 1.0), None),
            ) {
                let dst = D2D_RECT_F {
                    left: pos.0 as f32 + ox + 4.0,
                    top: pos.1 as f32 + oy + 3.0,
                    right: pos.0 as f32 + ox + 2000.0,
                    bottom: pos.1 as f32 + oy + 2000.0,
                };
                rt.DrawText(
                    &txt_w,
                    &fmt,
                    &dst,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
        Annotation::SingleCharEdit {
            logical_box,
            patch_rect,
            patch_bgra,
            patch_w,
            patch_h,
            replacement,
            color,
            font_size,
            font_family,
            bold,
        } => {
            let n = logical_box.normalized();
            let pr = patch_rect.normalized();
            if let Some(expected) = patch_w.checked_mul(*patch_h).and_then(|v| v.checked_mul(4)) {
                if !pr.is_empty() && *patch_w > 0 && *patch_h > 0 && patch_bgra.len() >= expected {
                    let props = D2D1_BITMAP_PROPERTIES {
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                        },
                        dpiX: 96.0,
                        dpiY: 96.0,
                    };
                    let size = D2D_SIZE_U {
                        width: *patch_w as u32,
                        height: *patch_h as u32,
                    };
                    if let Ok(bmp) = rt.CreateBitmap(
                        size,
                        Some(patch_bgra.as_ptr().cast()),
                        (*patch_w * 4) as u32,
                        &props,
                    ) {
                        let dst = D2D_RECT_F {
                            left: pr.x as f32 + ox,
                            top: pr.y as f32 + oy,
                            right: pr.right() as f32 + ox,
                            bottom: pr.bottom() as f32 + oy,
                        };
                        rt.DrawBitmap(
                            &bmp,
                            Some(&dst),
                            1.0,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                    }
                }
            }
            if !replacement.is_empty() && !n.is_empty() && font_size.is_finite() && *font_size > 0.0
            {
                let fam_w: Vec<u16> = font_family
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                let loc_w: Vec<u16> = "zh-CN\0".encode_utf16().collect();
                let txt_w: Vec<u16> = replacement.encode_utf16().collect();
                if let (Ok(fmt), Ok(brush)) = (
                    dw.CreateTextFormat(
                        PCWSTR(fam_w.as_ptr()),
                        None,
                        if *bold {
                            DWRITE_FONT_WEIGHT_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_NORMAL
                        },
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        *font_size * 96.0 / 72.0,
                        PCWSTR(loc_w.as_ptr()),
                    ),
                    rt.CreateSolidColorBrush(&d2d_color(*color, 1.0), None),
                ) {
                    let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let dst = D2D_RECT_F {
                        left: n.x as f32 + ox - 4.0,
                        top: n.y as f32 + oy - 4.0,
                        right: n.right() as f32 + ox + 4.0,
                        bottom: n.bottom() as f32 + oy + 4.0,
                    };
                    rt.DrawText(
                        &txt_w,
                        &fmt,
                        &dst,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                        windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point_in_triangle(p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> bool {
        let sign = |p1: (f32, f32), p2: (f32, f32), p3: (f32, f32)| -> f32 {
            (p1.0 - p3.0) * (p2.1 - p3.1) - (p2.0 - p3.0) * (p1.1 - p3.1)
        };
        let d1 = sign(p, a, b);
        let d2 = sign(p, b, c);
        let d3 = sign(p, c, a);
        let has_neg = d1 < -1e-4 || d2 < -1e-4 || d3 < -1e-4;
        let has_pos = d1 > 1e-4 || d2 > 1e-4 || d3 > 1e-4;
        !(has_neg && has_pos)
    }

    #[test]
    fn test_arrow_geometry_shaft_stays_inside_head_and_never_overshoots() {
        let start = (20.0f32, 30.0f32);
        let len = 120.0f32;
        for width in [2.0f32, 4.0, 8.0, 12.0] {
            for deg in [0.0f32, 37.0, 90.0, 135.0, -45.0, 180.0] {
                let rad = deg.to_radians();
                let end = (start.0 + len * rad.cos(), start.1 + len * rad.sin());
                let geom = compute_arrow_geometry(start, end, width).expect("valid arrow");
                let (_, s1) = geom.shaft.expect("shaft present for long arrow");

                let nx = -rad.sin();
                let ny = rad.cos();
                let half_w = width * 0.5;
                let corner1 = (s1.0 + nx * half_w, s1.1 + ny * half_w);
                let corner2 = (s1.0 - nx * half_w, s1.1 - ny * half_w);
                assert!(
                    point_in_triangle(corner1, geom.tip, geom.wing1, geom.wing2),
                    "corner1 outside triangle for width={width}, deg={deg}"
                );
                assert!(
                    point_in_triangle(corner2, geom.tip, geom.wing1, geom.wing2),
                    "corner2 outside triangle for width={width}, deg={deg}"
                );

                // Ensure shaft ends strictly inside base (no gap along axis).
                let base_mid = (
                    (geom.wing1.0 + geom.wing2.0) * 0.5,
                    (geom.wing1.1 + geom.wing2.1) * 0.5,
                );
                let shaft_proj = (s1.0 - start.0) * rad.cos() + (s1.1 - start.1) * rad.sin();
                let base_proj =
                    (base_mid.0 - start.0) * rad.cos() + (base_mid.1 - start.1) * rad.sin();
                assert!(
                    shaft_proj > base_proj && shaft_proj < len,
                    "shaft_proj={shaft_proj}, base_proj={base_proj}, len={len}"
                );
            }
        }

        // Very short arrow omits shaft so it never extends backward past start.
        let short = compute_arrow_geometry((10.0, 10.0), (16.0, 10.0), 8.0).expect("short arrow");
        assert!(short.shaft.is_none());
        assert!(compute_arrow_geometry((10.0, 10.0), (11.0, 10.0), 4.0).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn test_composite_arrow_no_pixels_past_tip() {
        let w = 160usize;
        let h = 100usize;
        let base = vec![255u8; w * h * 4];
        let items = vec![Annotation::Arrow {
            start: (20.0, 50.0),
            end: (120.0, 50.0),
            color: 0xFF0000,
            width: 8.0,
        }];
        let out = composite_annotations_bgra(&base, RectI::new(0, 0, w as i32, h as i32), &items);

        let mut head_red_pixels = 0usize;
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let (b, g, r) = (out[i], out[i + 1], out[i + 2]);
                if x >= 122 {
                    assert_eq!(
                        (r, g, b),
                        (255, 255, 255),
                        "arrow overshot past tip at ({x}, {y}): rgb=({r},{g},{b})"
                    );
                } else if (100..120).contains(&x) && r > 200 && g < 80 && b < 80 {
                    head_red_pixels += 1;
                }
            }
        }
        assert!(
            head_red_pixels > 50,
            "expected rendered red arrow head pixels, got {head_red_pixels}"
        );
    }
}
