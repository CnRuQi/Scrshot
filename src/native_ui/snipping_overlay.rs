use crate::core::char_edit::{
    analyze_char_font, find_char_unit_at, inpaint_char, segment_all_lines, SingleCharUnit,
};
use crate::core::clipboard::{set_clipboard_bgra, set_clipboard_text};
use crate::core::config::{AppConfig, HotkeyConfigData};
use crate::core::hotkey::{
    current_mods, format_hotkey, matches_hotkey, parse_hotkey, MOD_CONTROL, MOD_SHIFT, MOD_WIN,
};
use crate::core::image_exporter::save_bgra_image;
use crate::core::ocr::recognize_auto;
use crate::core::save_path::{image_filter_pairs, save_with_policy};
use crate::core::screen_capturer::{
    capture_virtual_screen, cursor_pos_physical, enumerate_monitors, trim_working_set, MonitorInfo,
    ScreenSnapshot,
};
use crate::core::smart_snapper::{RectI, SmartSnapper};
use crate::core::theme::{is_dark_mode, palette_for, MiuixPalette};
use crate::native_ui::annotations::{
    build_mosaic_patch, composite_annotations_bgra, d2d_color, draw_annotations_d2d,
    draw_single_annotation_d2d, Annotation, AnnotationManager, ToolAction,
};
use crate::native_ui::gif_recorder::start_gif_recorder;
use crate::native_ui::save_toast::show_save_toast;
use crate::native_ui::scroll_capture::start_scroll_capture;
use crate::native_ui::svg_render::render_svg_bgra;
use chrono::Local;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

pub trait OverlayCallbacks: Send + Sync + 'static {
    fn on_pin(&self, snap: ScreenSnapshot, global_rect: RectI, dpr: f64);
    fn on_ocr(&self, bgra: Vec<u8>, width: u32, height: u32, dpr: f64);
    fn on_formula(&self, bgra: Vec<u8>, width: u32, height: u32, dpr: f64);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SnippingState {
    Idle,
    Selecting,
    Selected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandleType {
    None,
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
    Inside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverlayCursor {
    Arrow,
    Cross,
    IBeam,
    Wait,
    SizeAll,
    SizeNWSE,
    SizeNESW,
    SizeNS,
    SizeWE,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TbAction {
    Tool(ToolAction),
    Ocr,
    Formula,
    Scroll,
    Gif,
    Undo,
    Pin,
    Save,
    Cancel,
    Confirm,
}

struct TbButton {
    action: TbAction,
    icon_name: &'static str,
    tooltip: &'static str,
    rect: RectI,
}

const COLOR_PRESETS: [u32; 8] = [
    0xEB1E1E, 0xFF8800, 0xFADB14, 0x52C41A, 0x1677FF, 0x722ED1, 0xFFFFFF, 0x141414,
];
const STROKE_PRESETS: [(f32, f32, &str); 3] = [
    (2.0, 13.0, "tool_stroke_thin"),
    (4.0, 17.0, "tool_stroke_medium"),
    (8.0, 24.0, "tool_stroke_thick"),
];

pub const WM_OVERLAY_CHARS_READY: u32 = 0x8000 + 21;

static OCR_GEN: AtomicU64 = AtomicU64::new(0);
static PENDING_CHARS: std::sync::Mutex<Option<(u64, Vec<SingleCharUnit>)>> =
    std::sync::Mutex::new(None);

#[cfg(windows)]
#[derive(Default)]
struct TextFormatCache {
    scale_bits: u32,
    size_badge: Option<windows::Win32::Graphics::DirectWrite::IDWriteTextFormat>,
    tooltip: Option<windows::Win32::Graphics::DirectWrite::IDWriteTextFormat>,
    char_bar: Option<windows::Win32::Graphics::DirectWrite::IDWriteTextFormat>,
    magnifier: Option<windows::Win32::Graphics::DirectWrite::IDWriteTextFormat>,
}

#[cfg(windows)]
struct OverlayState {
    hwnd: windows::Win32::Foundation::HWND,
    d2d: windows::Win32::Graphics::Direct2D::ID2D1Factory,
    dw: windows::Win32::Graphics::DirectWrite::IDWriteFactory,
    rt: Option<windows::Win32::Graphics::Direct2D::ID2D1HwndRenderTarget>,
    bg_bmp: Option<windows::Win32::Graphics::Direct2D::ID2D1Bitmap>,
    icon_cache: HashMap<(&'static str, u32, u32), windows::Win32::Graphics::Direct2D::ID2D1Bitmap>,
    text_fmts: TextFormatCache,

    snapshot: ScreenSnapshot,
    monitors: Vec<MonitorInfo>,
    snapper: SmartSnapper,
    smart_enabled: bool,
    smart_candidates: Vec<RectI>,
    candidate_idx: usize,
    cfg: AppConfig,
    is_dark: bool,
    reduce_transparency: bool,
    scale: f32,

    state: SnippingState,
    selection: RectI,
    resize_anchor: RectI,
    drag_start: (i32, i32),
    cursor_pos: (i32, i32),
    active_handle: HandleType,
    move_offset: (i32, i32),

    annot_mgr: AnnotationManager,
    current_tool: ToolAction,
    annot_color: u32,
    annot_stroke: f32,
    annot_font_size: f32,
    is_drawing: bool,
    annot_start: (i32, i32),
    annot_curr: (i32, i32),
    pencil_pts: Vec<(f32, f32)>,

    // Floating toolbar hitboxes
    tb_rect: RectI,
    tb_row1_rect: RectI,
    tb_row2_rect: RectI,
    tb_buttons: Vec<TbButton>,
    tb_color_rects: Vec<(u32, RectI)>,
    tb_custom_color_rect: RectI,
    tb_stroke_rects: Vec<(f32, f32, &'static str, RectI)>,
    copy_failed: bool,
    tb_hover_idx: Option<usize>,
    tb_pressed_idx: Option<usize>,
    tb_hover_color_idx: Option<usize>,
    tb_hover_custom_color: bool,
    tb_hover_stroke_idx: Option<usize>,
    char_bar_hover_id: Option<i32>,

    // Native IME multiline EDIT for Text tool
    text_edit_hwnd: Option<windows::Win32::Foundation::HWND>,
    text_edit_font: Option<windows::Win32::Graphics::Gdi::HFONT>,
    text_edit_pos: (i32, i32),

    // Char edit state
    char_units: Vec<SingleCharUnit>,
    hovered_char: Option<usize>,
    ocr_running: bool,
    editing_char: Option<usize>,
    char_edit_hwnd: Option<windows::Win32::Foundation::HWND>,
    char_edit_font: Option<windows::Win32::Graphics::Gdi::HFONT>,
    char_font_family: String,
    char_font_size: f32,
    char_bold: bool,
    char_color: u32,
    char_bar_rect: RectI,
    char_bar_btns: Vec<(i32, &'static str, RectI)>, // id: 1 font, 2 bold, 3 size-, 4 size+, 5 color, 6 erase, 7 ok, 8 cancel

    callbacks: Arc<dyn OverlayCallbacks>,
}

#[cfg(windows)]
thread_local! {
    static OVERLAY: RefCell<Option<OverlayState>> = const { RefCell::new(None) };
}

#[cfg(windows)]
pub fn is_overlay_active() -> bool {
    OVERLAY.with(|c| c.borrow().is_some())
}

#[cfg(windows)]
fn monitor_bounds_and_scale(
    monitors: &[MonitorInfo],
    snap_rect: RectI,
    full: RectI,
    rel_rect: RectI,
) -> (RectI, f32) {
    let gx = snap_rect.x + rel_rect.x;
    let gy = snap_rect.y + rel_rect.y;
    let target = RectI::new(gx, gy, rel_rect.w.max(1), rel_rect.h.max(1));
    let mut best: Option<(&MonitorInfo, i64)> = None;
    for m in monitors {
        let inter = m.physical_rect.intersected(target);
        if !inter.is_empty() {
            let area = inter.w as i64 * inter.h as i64;
            if best.is_none_or(|(_, ba)| area > ba) {
                best = Some((m, area));
            }
        }
    }
    if let Some((m, _)) = best.or_else(|| monitors.first().map(|m| (m, 0))) {
        let rel = RectI::new(
            m.physical_rect.x - snap_rect.x,
            m.physical_rect.y - snap_rect.y,
            m.physical_rect.w,
            m.physical_rect.h,
        )
        .intersected(full);
        let bounds = if rel.is_empty() { full } else { rel };
        (bounds, m.scale() as f32)
    } else {
        (full, 1.0)
    }
}

#[cfg(windows)]
fn active_monitor_bounds_and_scale(st: &OverlayState, use_selection: bool) -> (RectI, f32) {
    let full = RectI::new(0, 0, st.snapshot.width as i32, st.snapshot.height as i32);
    let norm = st.selection.normalized();
    let probe = if use_selection && !norm.is_empty() && norm != full {
        norm
    } else {
        RectI::new(st.cursor_pos.0, st.cursor_pos.1, 1, 1)
    };
    monitor_bounds_and_scale(&st.monitors, st.snapshot.physical_rect, full, probe)
}

#[cfg(windows)]
fn take_char_editor_handles(
    st: &mut OverlayState,
) -> (
    Option<windows::Win32::Foundation::HWND>,
    Option<windows::Win32::Graphics::Gdi::HFONT>,
) {
    st.editing_char = None;
    st.char_bar_btns.clear();
    st.char_bar_rect = RectI::default();
    st.char_bar_hover_id = None;
    (st.char_edit_hwnd.take(), st.char_edit_font.take())
}

#[cfg(windows)]
fn reset_char_state(
    st: &mut OverlayState,
) -> (
    Option<windows::Win32::Foundation::HWND>,
    Option<windows::Win32::Graphics::Gdi::HFONT>,
) {
    OCR_GEN.fetch_add(1, Ordering::SeqCst);
    st.ocr_running = false;
    st.char_units.clear();
    st.hovered_char = None;
    take_char_editor_handles(st)
}

#[cfg(windows)]
fn destroy_editor_handles(
    eh_opt: Option<windows::Win32::Foundation::HWND>,
    hf_opt: Option<windows::Win32::Graphics::Gdi::HFONT>,
) {
    use windows::Win32::Graphics::Gdi::DeleteObject;
    use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
    unsafe {
        if let Some(eh) = eh_opt {
            let _ = DestroyWindow(eh);
        }
        if let Some(hf) = hf_opt {
            let _ = DeleteObject(hf.into());
        }
    }
}

#[cfg(windows)]
pub fn start_snipping(callbacks: Arc<dyn OverlayCallbacks>) {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Direct2D::{
        D2D1CreateFactory, ID2D1Factory, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    };
    use windows::Win32::Graphics::DirectWrite::{
        DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, LoadCursorW, RegisterClassW, SetForegroundWindow, SetWindowPos,
        ShowWindow, CS_DBLCLKS, HWND_TOPMOST, IDC_CROSS, SWP_SHOWWINDOW, SW_SHOW, WNDCLASSW,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    if is_overlay_active() {
        return;
    }

    let snapshot = capture_virtual_screen();
    if !snapshot.is_valid() {
        crate::log_warn!("[SnippingOverlay] 快照截取失败");
        return;
    }

    let cfg = AppConfig::load();
    let is_dark = is_dark_mode(cfg.theme_mode);
    let (cx_phys, cy_phys) = cursor_pos_physical();
    let monitors = enumerate_monitors();
    let full = RectI::new(0, 0, snapshot.width as i32, snapshot.height as i32);
    let rel_cursor = (
        cx_phys - snapshot.physical_rect.x,
        cy_phys - snapshot.physical_rect.y,
    );
    let (_, scale) = monitor_bounds_and_scale(
        &monitors,
        snapshot.physical_rect,
        full,
        RectI::new(rel_cursor.0, rel_cursor.1, 1, 1),
    );

    let mut snapper = SmartSnapper::default();
    if cfg.enable_smart_snapping {
        snapper.process_bgra(&snapshot.bgra, snapshot.width, snapshot.height, 1.0);
    }
    let candidates = if cfg.enable_smart_snapping {
        snapper.find_candidates_at(rel_cursor.0, rel_cursor.1)
    } else {
        Vec::new()
    };

    let Ok(d2d) =
        (unsafe { D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) })
    else {
        return;
    };
    let Ok(dw) = (unsafe { DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) })
    else {
        return;
    };

    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let cls: Vec<u16> = "ScrshotSnippingOverlay\0".encode_utf16().collect();
    unsafe {
        let _ = RegisterClassW(&WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        });
    }

    let pr = snapshot.physical_rect;
    if pr.w <= 0 || pr.h <= 0 {
        return;
    }
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(cls.as_ptr()),
            PCWSTR(cls.as_ptr()),
            WS_POPUP,
            pr.x,
            pr.y,
            pr.w,
            pr.h,
            None,
            None,
            Some(hinst.into()),
            None,
        )
    }) else {
        return;
    };

    OCR_GEN.fetch_add(1, Ordering::SeqCst);

    let st = OverlayState {
        hwnd,
        d2d,
        dw,
        rt: None,
        bg_bmp: None,
        icon_cache: HashMap::new(),
        text_fmts: TextFormatCache::default(),
        snapshot,
        monitors,
        snapper,
        smart_enabled: cfg.enable_smart_snapping,
        smart_candidates: candidates,
        candidate_idx: 0,
        cfg,
        is_dark,
        reduce_transparency: crate::core::theme::detect_reduce_transparency(),
        scale,
        state: SnippingState::Idle,
        selection: RectI::default(),
        resize_anchor: RectI::default(),
        drag_start: (0, 0),
        cursor_pos: rel_cursor,
        active_handle: HandleType::None,
        move_offset: (0, 0),
        annot_mgr: AnnotationManager::default(),
        current_tool: ToolAction::None,
        annot_color: 0xEB1E1E,
        annot_stroke: 4.0,
        annot_font_size: 17.0,
        is_drawing: false,
        annot_start: (0, 0),
        annot_curr: (0, 0),
        pencil_pts: Vec::new(),
        tb_rect: RectI::default(),
        tb_row1_rect: RectI::default(),
        tb_row2_rect: RectI::default(),
        tb_buttons: Vec::new(),
        tb_color_rects: Vec::new(),
        tb_custom_color_rect: RectI::default(),
        tb_stroke_rects: Vec::new(),
        copy_failed: false,
        tb_hover_idx: None,
        tb_pressed_idx: None,
        tb_hover_color_idx: None,
        tb_hover_custom_color: false,
        tb_hover_stroke_idx: None,
        char_bar_hover_id: None,
        text_edit_hwnd: None,
        text_edit_font: None,
        text_edit_pos: (0, 0),
        char_units: Vec::new(),
        hovered_char: None,
        ocr_running: false,
        editing_char: None,
        char_edit_hwnd: None,
        char_edit_font: None,
        char_font_family: "Microsoft YaHei".into(),
        char_font_size: 14.0,
        char_bold: false,
        char_color: 0x141414,
        char_bar_rect: RectI::default(),
        char_bar_btns: Vec::new(),
        callbacks,
    };

    OVERLAY.with(|c| {
        *c.borrow_mut() = Some(st);
    });

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            pr.x,
            pr.y,
            pr.w,
            pr.h,
            SWP_SHOWWINDOW,
        );
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
    paint_overlay();
}

#[cfg(windows)]
pub fn close_overlay() {
    OCR_GEN.fetch_add(1, Ordering::SeqCst);
    let taken = OVERLAY.with(|c| c.borrow_mut().take());
    if let Some(mut st) = taken {
        unsafe {
            use windows::Win32::Graphics::Gdi::DeleteObject;
            use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
            if let Some(eh) = st.text_edit_hwnd.take() {
                let _ = DestroyWindow(eh);
            }
            if let Some(hf) = st.text_edit_font.take() {
                let _ = DeleteObject(hf.into());
            }
            if let Some(ch) = st.char_edit_hwnd.take() {
                let _ = DestroyWindow(ch);
            }
            if let Some(hf) = st.char_edit_font.take() {
                let _ = DeleteObject(hf.into());
            }
            st.icon_cache.clear();
            st.bg_bmp = None;
            st.rt = None;
            let _ = DestroyWindow(st.hwnd);
        }
        drop(st);
        trim_working_set();
    }
}

#[cfg(windows)]
fn ensure_rt(st: &mut OverlayState) -> bool {
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_PROPERTIES, D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE,
        D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
        D2D1_RENDER_TARGET_USAGE_NONE,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

    if st.rt.is_some() && st.bg_bmp.is_some() {
        return true;
    }
    if st.snapshot.width == 0 || st.snapshot.height == 0 {
        return false;
    }
    let Some(expected) = st
        .snapshot
        .width
        .checked_mul(st.snapshot.height)
        .and_then(|v| v.checked_mul(4))
    else {
        return false;
    };
    if st.snapshot.bgra.len() < expected {
        return false;
    }
    let w = st.snapshot.width as u32;
    let h = st.snapshot.height as u32;
    let rtp = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        ..Default::default()
    };
    let hrtp = D2D1_HWND_RENDER_TARGET_PROPERTIES {
        hwnd: st.hwnd,
        pixelSize: D2D_SIZE_U {
            width: w,
            height: h,
        },
        presentOptions: D2D1_PRESENT_OPTIONS_NONE,
    };
    let Ok(rt) = (unsafe { st.d2d.CreateHwndRenderTarget(&rtp, &hrtp) }) else {
        return false;
    };
    let bmp_props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: windows::Win32::Graphics::Direct2D::Common::D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let Ok(bmp) = (unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: w,
                height: h,
            },
            Some(st.snapshot.bgra.as_ptr().cast()),
            (st.snapshot.width * 4) as u32,
            &bmp_props,
        )
    }) else {
        return false;
    };
    st.bg_bmp = Some(bmp);
    st.rt = Some(rt);
    true
}

#[cfg(windows)]
fn get_or_render_icon(
    st: &mut OverlayState,
    name: &'static str,
    size_px: u32,
    rgb: u32,
) -> Option<windows::Win32::Graphics::Direct2D::ID2D1Bitmap> {
    let key = (name, size_px, rgb);
    if let Some(bmp) = st.icon_cache.get(&key) {
        return Some(bmp.clone());
    }
    let rt = st.rt.as_ref()?;
    let bgra = render_svg_bgra(name, size_px, rgb)?;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
    };
    use windows::Win32::Graphics::Direct2D::D2D1_BITMAP_PROPERTIES;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let bmp = unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: size_px,
                height: size_px,
            },
            Some(bgra.as_ptr().cast()),
            size_px * 4,
            &props,
        )
        .ok()?
    };
    st.icon_cache.insert(key, bmp.clone());
    Some(bmp)
}

#[cfg(windows)]
fn ensure_text_formats(st: &mut OverlayState) {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    };
    let bits = st.scale.to_bits();
    if st.text_fmts.scale_bits == bits && st.text_fmts.size_badge.is_some() {
        return;
    }
    let sc = st.scale;
    let loc: Vec<u16> = "zh-CN\0".encode_utf16().collect();
    let consolas: Vec<u16> = "Consolas\0".encode_utf16().collect();
    let yahei: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
    unsafe {
        let size_badge = st
            .dw
            .CreateTextFormat(
                PCWSTR(consolas.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                11.5 * sc,
                PCWSTR(loc.as_ptr()),
            )
            .ok();
        if let Some(f) = &size_badge {
            let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }
        let tooltip = st
            .dw
            .CreateTextFormat(
                PCWSTR(yahei.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                11.5 * sc,
                PCWSTR(loc.as_ptr()),
            )
            .ok();
        if let Some(f) = &tooltip {
            let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        let char_bar = st
            .dw
            .CreateTextFormat(
                PCWSTR(yahei.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                11.0 * sc,
                PCWSTR(loc.as_ptr()),
            )
            .ok();
        if let Some(f) = &char_bar {
            let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }
        let magnifier = st
            .dw
            .CreateTextFormat(
                PCWSTR(consolas.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                10.5 * sc,
                PCWSTR(loc.as_ptr()),
            )
            .ok();
        if let Some(f) = &magnifier {
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        st.text_fmts = TextFormatCache {
            scale_bits: bits,
            size_badge,
            tooltip,
            char_bar,
            magnifier,
        };
    }
}

#[cfg(windows)]
fn shows_color_bar(tool: ToolAction) -> bool {
    matches!(
        tool,
        ToolAction::Rect | ToolAction::Arrow | ToolAction::Pencil | ToolAction::Text
    )
}

#[cfg(windows)]
fn compute_toolbar_layout(st: &mut OverlayState) {
    st.tb_buttons.clear();
    st.tb_color_rects.clear();
    st.tb_stroke_rects.clear();
    st.tb_custom_color_rect = RectI::default();
    st.tb_row2_rect = RectI::default();
    if st.state != SnippingState::Selected || st.selection.is_empty() {
        st.copy_failed = false;
        st.tb_row1_rect = RectI::default();
        st.tb_rect = RectI::default();
        return;
    }
    let sc = st.scale;
    let btn_sz = (32.0 * sc).round() as i32;
    let gap = (3.0 * sc).round() as i32;
    let sep_w = (9.0 * sc).round() as i32;
    // Exact concentric radii: panel 12px = button 8px + padding 4px
    let pad = (4.0 * sc).round() as i32;

    let defs: &[Option<(TbAction, &'static str, &'static str)>] = &[
        Some((TbAction::Tool(ToolAction::Rect), "tool_rect", "矩形标注")),
        Some((TbAction::Tool(ToolAction::Arrow), "tool_arrow", "箭头标注")),
        Some((
            TbAction::Tool(ToolAction::Pencil),
            "tool_pencil",
            "自由画笔",
        )),
        Some((TbAction::Tool(ToolAction::Text), "tool_text", "文字标注")),
        Some((
            TbAction::Tool(ToolAction::Mosaic),
            "tool_mosaic",
            "马赛克遮罩",
        )),
        Some((
            TbAction::Tool(ToolAction::CharEdit),
            "tool_char_edit",
            "单字修改",
        )),
        None,
        Some((TbAction::Ocr, "tool_ocr", "提取图中文字")),
        Some((TbAction::Formula, "tool_formula", "数学公式识别")),
        Some((TbAction::Scroll, "tool_scroll_capture", "长截图")),
        Some((TbAction::Gif, "tool_gif", "GIF 动图录屏")),
        None,
        Some((TbAction::Undo, "tool_undo", "撤销上一步")),
        Some((TbAction::Pin, "tool_pin", "贴图置顶")),
        Some((TbAction::Save, "tool_save", "保存到文件")),
        Some((TbAction::Cancel, "tool_cancel", "取消截屏")),
        Some((TbAction::Confirm, "tool_confirm", "完成并复制")),
    ];

    let mut row1_w = pad * 2;
    for d in defs {
        if d.is_some() {
            row1_w += btn_sz + gap;
        } else {
            row1_w += sep_w;
        }
    }
    row1_w -= gap;
    let row1_h = btn_sz + pad * 2;
    let row2_on = shows_color_bar(st.current_tool);
    let row2_h = if row2_on {
        (32.0 * sc).round() as i32
    } else {
        0
    };
    let row_gap = if row2_on {
        (6.0 * sc).round() as i32
    } else {
        0
    };

    // Determine boundary monitor from cached monitor list (no EnumDisplayMonitors per move)
    let norm = st.selection.normalized();
    let (boundary, _) = active_monitor_bounds_and_scale(st, true);

    let total_h = row1_h + row_gap + row2_h;
    let mut x = (norm.right() - row1_w).max(boundary.x + 8);
    if x + row1_w > boundary.right() - 8 {
        x = (boundary.right() - row1_w - 8).max(boundary.x + 8);
    }
    let margin = (10.0 * sc).round() as i32;
    let mut y = norm.bottom() + margin;
    if y + total_h > boundary.bottom() - 8 {
        y = norm.y - total_h - margin;
    }
    if y < boundary.y + 8 {
        let max_y = (boundary.bottom() - total_h - 8).max(boundary.y + 8);
        y = (norm.bottom() - total_h - margin).clamp(boundary.y + 8, max_y);
    }

    st.tb_row1_rect = RectI::new(x, y, row1_w, row1_h);
    st.tb_rect = RectI::new(x, y, row1_w, total_h);

    let mut cx = x + pad;
    let cy = y + pad;
    for d in defs {
        if let Some((action, icon_name, tooltip)) = d {
            st.tb_buttons.push(TbButton {
                action: *action,
                icon_name,
                tooltip,
                rect: RectI::new(cx, cy, btn_sz, btn_sz),
            });
            cx += btn_sz + gap;
        } else {
            cx += sep_w;
        }
    }

    if row2_on {
        let ry = y + row1_h + row_gap;
        let row2_w = ((360.0 * sc).round() as i32).min((boundary.w - 16).max(200));
        let rx = (x + row1_w - row2_w).clamp(
            boundary.x + 8,
            (boundary.right() - row2_w - 8).max(boundary.x + 8),
        );
        st.tb_row2_rect = RectI::new(rx, ry, row2_w, row2_h);

        let dot_sz = (20.0 * sc).round() as i32;
        let dot_gap = (7.0 * sc).round() as i32;
        let mut dx = rx + (10.0 * sc).round() as i32;
        let dy = ry + (row2_h - dot_sz) / 2;
        for &c in &COLOR_PRESETS {
            st.tb_color_rects
                .push((c, RectI::new(dx, dy, dot_sz, dot_sz)));
            dx += dot_sz + dot_gap;
        }
        let custom_sz = (24.0 * sc).round() as i32;
        st.tb_custom_color_rect = RectI::new(
            dx + (2.0 * sc).round() as i32,
            ry + (row2_h - custom_sz) / 2,
            custom_sz,
            custom_sz,
        );
        let mut sx = st.tb_custom_color_rect.right() + (14.0 * sc).round() as i32;
        for &(sw, fs, icon) in &STROKE_PRESETS {
            st.tb_stroke_rects.push((
                sw,
                fs,
                icon,
                RectI::new(sx, ry + (row2_h - custom_sz) / 2, custom_sz, custom_sz),
            ));
            sx += custom_sz + (5.0 * sc).round() as i32;
        }
    }
}

// Match WM_KEYDOWN priority so a reserved or shadowed key is never advertised for a tool.
#[cfg(windows)]
fn toolbar_tooltip(button: &TbButton, hk: &HotkeyConfigData) -> String {
    use TbAction::{Cancel, Confirm, Ocr, Pin, Save, Tool, Undo};
    let bindings: [(Option<TbAction>, &str, &str); 16] = [
        (Some(Cancel), &hk.snipping_cancel, "Esc"),
        (Some(Undo), &hk.snipping_undo, "Ctrl+Z"),
        (Some(Pin), &hk.snipping_pin, "F3"),
        (Some(Confirm), &hk.snipping_confirm, "Enter"),
        (Some(Save), &hk.snipping_save, "Ctrl+S"),
        (Some(Ocr), &hk.snipping_ocr, "Ctrl+O"),
        (Some(Ocr), "", "O"),
        (None, &hk.snipping_select_all, "Ctrl+A"),
        (None, "", "C"),
        (None, "", "Tab"),
        (Some(Tool(ToolAction::Rect)), &hk.tool_rect, ""),
        (Some(Tool(ToolAction::Arrow)), &hk.tool_arrow, ""),
        (Some(Tool(ToolAction::Pencil)), &hk.tool_pencil, ""),
        (Some(Tool(ToolAction::Text)), &hk.tool_text, ""),
        (Some(Tool(ToolAction::Mosaic)), &hk.tool_mosaic, ""),
        (Some(Tool(ToolAction::CharEdit)), &hk.tool_char_edit, ""),
    ];
    let target = Some(button.action);
    for &(_, configured, builtin) in bindings.iter().filter(|(action, _, _)| *action == target) {
        for key in [configured, builtin].into_iter().filter_map(parse_hotkey) {
            let mods = if matches!(key.vk, 0x1B | 0x72 | 0x0D | 0x09) {
                0
            } else {
                key.modifiers
            };
            let first = bindings.iter().find(|(_, custom, default)| {
                matches_hotkey(key.vk, key.modifiers, custom)
                    || matches_hotkey(key.vk, mods, default)
            });
            if key.modifiers & MOD_WIN == 0 && first.is_some_and(|(action, _, _)| *action == target)
            {
                let label = format_hotkey(key).replace("Return", "Enter");
                return format!("{}   {}", button.tooltip, label);
            }
        }
    }
    button.tooltip.into()
}

#[cfg(all(test, windows))]
#[test]
fn toolbar_hints_respect_custom_keys_and_reserved_shortcuts() {
    let mut keys = HotkeyConfigData::default();
    let mut button = TbButton {
        action: TbAction::Tool(ToolAction::Rect),
        icon_name: "tool_rect",
        tooltip: "矩形标注",
        rect: RectI::default(),
    };
    keys.tool_rect = "Ctrl+Shift+R".into();
    assert!(toolbar_tooltip(&button, &keys).ends_with("Ctrl+Shift+R"));
    for conflict in ["", "Ctrl+A", "Ctrl+S", "Shift+F3", "Alt+Enter"] {
        keys.tool_rect = conflict.into();
        assert_eq!(toolbar_tooltip(&button, &keys), button.tooltip);
    }
    button.action = TbAction::Confirm;
    button.tooltip = "完成并复制";
    keys.snipping_confirm = "".into();
    assert!(toolbar_tooltip(&button, &keys).ends_with("Enter"));
}

#[cfg(windows)]
fn tooltip_layout(
    st: &OverlayState,
    button: &TbButton,
    max_width: f32,
    height: f32,
) -> Option<(
    windows::Win32::Graphics::DirectWrite::IDWriteTextLayout,
    f32,
)> {
    let fmt = st.text_fmts.tooltip.as_ref()?;
    let tip = if st.copy_failed {
        "复制失败，点击完成重试".to_owned()
    } else {
        toolbar_tooltip(button, &st.cfg.hotkeys)
    };
    let text: Vec<u16> = tip.encode_utf16().collect();
    unsafe {
        let layout = st.dw.CreateTextLayout(&text, fmt, max_width, height).ok()?;
        let mut metrics = windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut metrics).ok()?;
        let width = (metrics.width.ceil() + 18.0 * st.scale)
            .max(52.0 * st.scale)
            .min(max_width);
        layout.SetMaxWidth(width).ok()?;
        Some((layout, width))
    }
}

#[cfg(windows)]
fn paint_overlay() {
    use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
        D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
    };
    use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;
    use windows_numerics::Vector2;

    OVERLAY.with(|cell| {
        let Ok(mut opt) = cell.try_borrow_mut() else {
            return;
        };
        let Some(st) = opt.as_mut() else { return };
        if !ensure_rt(st) {
            return;
        }
        let (mon_bounds, mon_scale) =
            active_monitor_bounds_and_scale(st, st.state == SnippingState::Selected);
        st.scale = mon_scale;
        ensure_text_formats(st);
        compute_toolbar_layout(st);
        let pal = palette_for(st.is_dark);
        let sc = st.scale;
        let fw = st.snapshot.width as f32;
        let fh = st.snapshot.height as f32;
        let norm = st.selection.normalized();
        let has_sel = !norm.is_empty();

        // Pre-render needed SVG icons before borrowing rt mutably/immutably
        let icon_px = (18.0 * sc).round().max(12.0) as u32;
        let mut btn_bitmaps = Vec::with_capacity(st.tb_buttons.len());
        let btn_meta: Vec<(usize, TbAction, &'static str, RectI)> = st
            .tb_buttons
            .iter()
            .enumerate()
            .map(|(i, b)| (i, b.action, b.icon_name, b.rect))
            .collect();
        for (i, action, icon_name, _rect) in &btn_meta {
            let hovered = st.tb_hover_idx == Some(*i);
            let active = matches!(action, TbAction::Tool(t) if *t == st.current_tool);
            let fg = match action {
                TbAction::Cancel => {
                    if hovered {
                        0xFFFFFF
                    } else {
                        pal.danger_text
                    }
                }
                TbAction::Confirm => {
                    if hovered {
                        0xFFFFFF
                    } else {
                        pal.success_text
                    }
                }
                _ => {
                    if active {
                        0xFFFFFF
                    } else if hovered {
                        pal.primary_soft_text
                    } else {
                        pal.text_primary
                    }
                }
            };
            btn_bitmaps.push(get_or_render_icon(st, icon_name, icon_px, fg));
        }
        let palette_bmp = if shows_color_bar(st.current_tool) {
            get_or_render_icon(
                st,
                "tool_palette",
                (15.0 * sc).round() as u32,
                pal.text_primary,
            )
        } else {
            None
        };
        let mut stroke_bmps = Vec::new();
        for &(sw, _, icon, _) in &st.tb_stroke_rects.clone() {
            let active = (st.annot_stroke - sw).abs() < 0.5;
            let fg = if active { 0xFFFFFF } else { pal.text_primary };
            stroke_bmps.push(get_or_render_icon(st, icon, (15.0 * sc).round() as u32, fg));
        }

        let Some(rt) = st.rt.as_ref() else { return };
        let Some(bg_bmp) = st.bg_bmp.as_ref() else {
            return;
        };

        unsafe {
            rt.BeginDraw();
            // 1. Original crisp screenshot 1:1
            rt.DrawBitmap(
                bg_bmp,
                Some(&D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: fw,
                    bottom: fh,
                }),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                None,
            );

            // 2. Dim mask outside selection
            if let Ok(mask_b) = rt.CreateSolidColorBrush(&d2d_color(0x000000, 0.42), None) {
                if has_sel {
                    let sx = norm.x as f32;
                    let sy = norm.y as f32;
                    let sr = norm.right() as f32;
                    let sb = norm.bottom() as f32;
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: 0.0,
                            top: 0.0,
                            right: fw,
                            bottom: sy,
                        },
                        &mask_b,
                    );
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: 0.0,
                            top: sb,
                            right: fw,
                            bottom: fh,
                        },
                        &mask_b,
                    );
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: 0.0,
                            top: sy,
                            right: sx,
                            bottom: sb,
                        },
                        &mask_b,
                    );
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: sr,
                            top: sy,
                            right: fw,
                            bottom: sb,
                        },
                        &mask_b,
                    );
                } else {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: 0.0,
                            top: 0.0,
                            right: fw,
                            bottom: fh,
                        },
                        &mask_b,
                    );
                }
            }

            // 3. Smart snap candidate highlight (Idle state)
            if st.state == SnippingState::Idle && st.smart_enabled {
                if let Some(&cand) = st.smart_candidates.get(st.candidate_idx) {
                    let cr = D2D_RECT_F {
                        left: cand.x as f32,
                        top: cand.y as f32,
                        right: cand.right() as f32,
                        bottom: cand.bottom() as f32,
                    };
                    rt.DrawBitmap(
                        bg_bmp,
                        Some(&cr),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                        Some(&cr),
                    );
                    if let (Ok(fill), Ok(stroke)) = (
                        rt.CreateSolidColorBrush(&d2d_color(pal.primary, 0.14), None),
                        rt.CreateSolidColorBrush(&d2d_color(pal.primary, 0.95), None),
                    ) {
                        rt.FillRectangle(&cr, &fill);
                        rt.DrawRectangle(&cr, &stroke, 2.5, None);
                    }
                }
            }

            // 4. Committed annotations + live preview
            draw_annotations_d2d(rt, &st.dw, &st.annot_mgr.items, 0.0, 0.0);
            if st.is_drawing {
                match st.current_tool {
                    ToolAction::Rect => {
                        let r = RectI::new(
                            st.annot_start.0,
                            st.annot_start.1,
                            st.annot_curr.0 - st.annot_start.0,
                            st.annot_curr.1 - st.annot_start.1,
                        );
                        let item = Annotation::Rect {
                            rect: r,
                            color: st.annot_color,
                            width: st.annot_stroke,
                        };
                        draw_single_annotation_d2d(rt, &st.dw, &item, 0.0, 0.0);
                    }
                    ToolAction::Arrow => {
                        let item = Annotation::Arrow {
                            start: (st.annot_start.0 as f32, st.annot_start.1 as f32),
                            end: (st.annot_curr.0 as f32, st.annot_curr.1 as f32),
                            color: st.annot_color,
                            width: st.annot_stroke,
                        };
                        draw_single_annotation_d2d(rt, &st.dw, &item, 0.0, 0.0);
                    }
                    ToolAction::Pencil => {
                        let item = Annotation::Pencil {
                            points: st.pencil_pts.clone(),
                            color: st.annot_color,
                            width: st.annot_stroke,
                        };
                        draw_single_annotation_d2d(rt, &st.dw, &item, 0.0, 0.0);
                    }
                    ToolAction::Mosaic => {
                        let r = RectI::new(
                            st.annot_start.0,
                            st.annot_start.1,
                            st.annot_curr.0 - st.annot_start.0,
                            st.annot_curr.1 - st.annot_start.1,
                        )
                        .normalized();
                        if let Ok(b) = rt.CreateSolidColorBrush(&d2d_color(pal.primary, 0.9), None)
                        {
                            rt.DrawRectangle(
                                &D2D_RECT_F {
                                    left: r.x as f32,
                                    top: r.y as f32,
                                    right: r.right() as f32,
                                    bottom: r.bottom() as f32,
                                },
                                &b,
                                1.5,
                                None,
                            );
                        }
                    }
                    _ => {}
                }
            }

            // 5. CharEdit hover boxes
            if st.current_tool == ToolAction::CharEdit {
                if let (Ok(hb), Ok(hf), Ok(sf)) = (
                    rt.CreateSolidColorBrush(&d2d_color(pal.primary, 0.55), None),
                    rt.CreateSolidColorBrush(&d2d_color(pal.primary, 0.14), None),
                    rt.CreateSolidColorBrush(&d2d_color(pal.primary, 1.0), None),
                ) {
                    for (i, u) in st.char_units.iter().enumerate() {
                        let r = D2D_RECT_F {
                            left: u.logical_box.x as f32,
                            top: u.logical_box.y as f32,
                            right: u.logical_box.right() as f32,
                            bottom: u.logical_box.bottom() as f32,
                        };
                        if st.hovered_char == Some(i) || st.editing_char == Some(i) {
                            rt.FillRectangle(&r, &hf);
                            rt.DrawRectangle(&r, &sf, 2.0, None);
                        } else {
                            rt.DrawRectangle(&r, &hb, 0.8, None);
                        }
                    }
                }
            }

            // 6. Selection border, 8 handles, and size badge
            if has_sel {
                if let (Ok(accent), Ok(white)) = (
                    rt.CreateSolidColorBrush(&d2d_color(pal.primary, 1.0), None),
                    rt.CreateSolidColorBrush(&d2d_color(0xFFFFFF, 1.0), None),
                ) {
                    let sr = D2D_RECT_F {
                        left: norm.x as f32,
                        top: norm.y as f32,
                        right: norm.right() as f32,
                        bottom: norm.bottom() as f32,
                    };
                    rt.DrawRectangle(&sr, &accent, 1.8, None);

                    let hs = 4.0 * sc;
                    let (cx, cy) = norm.center();
                    for (hx, hy) in [
                        (norm.x, norm.y),
                        (cx, norm.y),
                        (norm.right(), norm.y),
                        (norm.right(), cy),
                        (norm.right(), norm.bottom()),
                        (cx, norm.bottom()),
                        (norm.x, norm.bottom()),
                        (norm.x, cy),
                    ] {
                        let e = D2D1_ELLIPSE {
                            point: Vector2 {
                                X: hx as f32,
                                Y: hy as f32,
                            },
                            radiusX: hs,
                            radiusY: hs,
                        };
                        rt.FillEllipse(&e, &white);
                        rt.DrawEllipse(&e, &accent, 1.5, None);
                    }

                    // Keep the size label on the display containing the selection's top-left corner.
                    let bounds = if mon_bounds.contains(norm.x, norm.y) {
                        mon_bounds
                    } else {
                        let full =
                            RectI::new(0, 0, st.snapshot.width as i32, st.snapshot.height as i32);
                        let corner = RectI::new(norm.x, norm.y, 1, 1);
                        monitor_bounds_and_scale(
                            &st.monitors,
                            st.snapshot.physical_rect,
                            full,
                            corner,
                        )
                        .0
                    };
                    let badge_txt = format!("{} × {}", norm.w, norm.h);
                    let inset = 4.0 * sc;
                    let min_x = bounds.x as f32 + inset;
                    let min_y = bounds.y as f32 + inset;
                    let bw = ((badge_txt.chars().count() as f32 * 7.0 + 16.0).max(84.0) * sc)
                        .min((bounds.w as f32 - 2.0 * inset).max(1.0));
                    let bh = 22.0 * sc;
                    let bx = (norm.x as f32)
                        .clamp(min_x, (bounds.right() as f32 - bw - inset).max(min_x));
                    let above = norm.y as f32 - bh - 6.0 * sc;
                    let by = if above >= min_y {
                        above
                    } else {
                        norm.y as f32 + 6.0 * sc
                    };
                    let by = by.clamp(min_y, (bounds.bottom() as f32 - bh - inset).max(min_y));
                    let br = D2D_RECT_F {
                        left: bx,
                        top: by,
                        right: bx + bw,
                        bottom: by + bh,
                    };
                    let alpha = if st.reduce_transparency { 1.0 } else { 0.85 };
                    if let Ok(bg_badge) =
                        rt.CreateSolidColorBrush(&d2d_color(0x141416, alpha), None)
                    {
                        rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: br,
                                radiusX: 6.0 * sc,
                                radiusY: 6.0 * sc,
                            },
                            &bg_badge,
                        );
                    }
                    if let Some(fmt) = st.text_fmts.size_badge.as_ref() {
                        let tw: Vec<u16> = badge_txt.encode_utf16().collect();
                        rt.DrawText(
                            &tw,
                            fmt,
                            &br,
                            &white,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
            }

            // 7. Magnifier (Idle or Selecting)
            if st.state == SnippingState::Idle || st.state == SnippingState::Selecting {
                draw_magnifier(
                    rt,
                    &pal,
                    st.text_fmts.magnifier.as_ref(),
                    &st.snapshot,
                    bg_bmp,
                    (mon_bounds, st.cursor_pos, sc, st.reduce_transparency),
                );
            }

            // 8. Floating glass-inspired Toolbar (Selected)
            if st.state == SnippingState::Selected && !st.tb_rect.is_empty() {
                let panel_alpha = if st.reduce_transparency { 1.0 } else { 0.94 };
                let hl_alpha = if st.is_dark { 0.10 } else { 0.68 };
                let r1 = st.tb_row1_rect;
                let tr1 = D2D_RECT_F {
                    left: r1.x as f32,
                    top: r1.y as f32,
                    right: r1.right() as f32,
                    bottom: r1.bottom() as f32,
                };
                for step in (1..=3).rev() {
                    let expand = step as f32 * 1.6 * sc;
                    let a = (if st.is_dark { 0.12 } else { 0.055 }) * (1.0 - step as f32 / 4.0);
                    if let Ok(sh) = rt.CreateSolidColorBrush(&d2d_color(0x000000, a), None) {
                        rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: tr1.left - expand,
                                    top: tr1.top - expand * 0.4 + 1.8 * sc,
                                    right: tr1.right + expand,
                                    bottom: tr1.bottom + expand + 1.8 * sc,
                                },
                                radiusX: 12.0 * sc + expand * 0.45,
                                radiusY: 12.0 * sc + expand * 0.45,
                            },
                            &sh,
                        );
                    }
                }
                if let (Ok(bg), Ok(bd), Ok(hl)) = (
                    rt.CreateSolidColorBrush(&d2d_color(pal.card, panel_alpha), None),
                    rt.CreateSolidColorBrush(&d2d_color(pal.card_border, 0.95), None),
                    rt.CreateSolidColorBrush(&d2d_color(0xFFFFFF, hl_alpha), None),
                ) {
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: tr1,
                            radiusX: 12.0 * sc,
                            radiusY: 12.0 * sc,
                        },
                        &bg,
                    );
                    rt.DrawLine(
                        Vector2 {
                            X: tr1.left + 12.0 * sc,
                            Y: tr1.top + 1.0,
                        },
                        Vector2 {
                            X: tr1.right - 12.0 * sc,
                            Y: tr1.top + 1.0,
                        },
                        &hl,
                        1.0,
                        None,
                    );
                    rt.DrawRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: tr1,
                            radiusX: 12.0 * sc,
                            radiusY: 12.0 * sc,
                        },
                        &bd,
                        1.0,
                        None,
                    );
                }

                // Group separators
                if let Ok(div) = rt.CreateSolidColorBrush(&d2d_color(pal.divider, 1.0), None) {
                    for idx in [5usize, 9usize] {
                        if let Some(b) = st.tb_buttons.get(idx) {
                            let sx = b.rect.right() as f32 + 6.0 * sc;
                            rt.DrawLine(
                                Vector2 {
                                    X: sx,
                                    Y: r1.y as f32 + 8.0 * sc,
                                },
                                Vector2 {
                                    X: sx,
                                    Y: r1.bottom() as f32 - 8.0 * sc,
                                },
                                &div,
                                1.0,
                                None,
                            );
                        }
                    }
                }

                for (i, action, _name, rect) in &btn_meta {
                    let hovered = st.tb_hover_idx == Some(*i);
                    let pressed = st.tb_pressed_idx == Some(*i) && hovered;
                    let active = matches!(action, TbAction::Tool(t) if *t == st.current_tool);
                    let bg_hex = match action {
                        TbAction::Cancel => Some(if pressed {
                            pal.danger_hover
                        } else if hovered {
                            pal.danger
                        } else {
                            pal.danger_soft
                        }),
                        TbAction::Confirm => Some(if pressed {
                            pal.success_pressed
                        } else if hovered {
                            pal.success
                        } else {
                            pal.success_soft
                        }),
                        _ => {
                            if active {
                                Some(if pressed {
                                    pal.primary_pressed
                                } else {
                                    pal.primary
                                })
                            } else if pressed {
                                Some(pal.control_pressed)
                            } else if hovered {
                                Some(pal.control)
                            } else {
                                None
                            }
                        }
                    };
                    let br = D2D_RECT_F {
                        left: rect.x as f32,
                        top: rect.y as f32,
                        right: rect.right() as f32,
                        bottom: rect.bottom() as f32,
                    };
                    if let Some(hex) = bg_hex {
                        if let Ok(bb) = rt.CreateSolidColorBrush(&d2d_color(hex, 1.0), None) {
                            rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: br,
                                    radiusX: 8.0 * sc,
                                    radiusY: 8.0 * sc,
                                },
                                &bb,
                            );
                        }
                    }
                    if let Some(Some(bmp)) = btn_bitmaps.get(*i) {
                        let pad_i = (rect.w as f32 - icon_px as f32) * 0.5;
                        let ir = D2D_RECT_F {
                            left: br.left + pad_i,
                            top: br.top + pad_i,
                            right: br.right - pad_i,
                            bottom: br.bottom - pad_i,
                        };
                        rt.DrawBitmap(
                            bmp,
                            Some(&ir),
                            1.0,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                    }
                }

                // A failed copy stays attached to the retry button even when invoked by keyboard.
                let tip_button = if st.copy_failed {
                    st.tb_buttons.iter().find(|b| b.action == TbAction::Confirm)
                } else {
                    st.tb_hover_idx.and_then(|i| st.tb_buttons.get(i))
                };
                if let Some(hb) = tip_button {
                    let max_width = (mon_bounds.w as f32 - 8.0).max(1.0);
                    let th_px = 24.0 * sc;
                    if let Some((layout, tw_px)) = tooltip_layout(st, hb, max_width, th_px) {
                        let min_x = mon_bounds.x as f32 + 4.0;
                        let max_x = (mon_bounds.right() as f32 - tw_px - 4.0).max(min_x);
                        let tx = (hb.rect.center().0 as f32 - tw_px * 0.5).clamp(min_x, max_x);
                        let mut ty = r1.y as f32 - th_px - 6.0 * sc;
                        if ty < mon_bounds.y as f32 + 4.0 {
                            let max_y = (mon_bounds.bottom() as f32 - th_px - 4.0)
                                .max(mon_bounds.y as f32 + 4.0);
                            ty = (st.tb_rect.bottom() as f32 + 6.0 * sc).min(max_y);
                        }
                        let tr = D2D_RECT_F {
                            left: tx,
                            top: ty,
                            right: tx + tw_px,
                            bottom: ty + th_px,
                        };
                        let bg_color = if st.copy_failed {
                            pal.danger_soft
                        } else {
                            pal.card
                        };
                        let fg_color = if st.copy_failed {
                            pal.danger_text
                        } else {
                            pal.text_primary
                        };
                        if let (Ok(bg), Ok(bd), Ok(hl), Ok(fg)) = (
                            rt.CreateSolidColorBrush(&d2d_color(bg_color, panel_alpha), None),
                            rt.CreateSolidColorBrush(&d2d_color(pal.card_border, 0.95), None),
                            rt.CreateSolidColorBrush(&d2d_color(0xFFFFFF, hl_alpha), None),
                            rt.CreateSolidColorBrush(&d2d_color(fg_color, 1.0), None),
                        ) {
                            rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: tr,
                                    radiusX: 7.0 * sc,
                                    radiusY: 7.0 * sc,
                                },
                                &bg,
                            );
                            rt.DrawLine(
                                Vector2 {
                                    X: tr.left + 7.0 * sc,
                                    Y: tr.top + 1.0,
                                },
                                Vector2 {
                                    X: tr.right - 7.0 * sc,
                                    Y: tr.top + 1.0,
                                },
                                &hl,
                                1.0,
                                None,
                            );
                            rt.DrawRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: tr,
                                    radiusX: 7.0 * sc,
                                    radiusY: 7.0 * sc,
                                },
                                &bd,
                                1.0,
                                None,
                            );
                            rt.DrawTextLayout(
                                Vector2 { X: tx, Y: ty },
                                &layout,
                                &fg,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            );
                        }
                    }
                }

                // Row 2: Color palette + custom picker + stroke presets
                if !st.tb_row2_rect.is_empty() {
                    let r2 = st.tb_row2_rect;
                    let tr2 = D2D_RECT_F {
                        left: r2.x as f32,
                        top: r2.y as f32,
                        right: r2.right() as f32,
                        bottom: r2.bottom() as f32,
                    };
                    if let (Ok(bg), Ok(bd), Ok(hl)) = (
                        rt.CreateSolidColorBrush(&d2d_color(pal.card, panel_alpha), None),
                        rt.CreateSolidColorBrush(&d2d_color(pal.card_border, 0.95), None),
                        rt.CreateSolidColorBrush(&d2d_color(0xFFFFFF, hl_alpha), None),
                    ) {
                        rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: tr2,
                                radiusX: 10.0 * sc,
                                radiusY: 10.0 * sc,
                            },
                            &bg,
                        );
                        rt.DrawLine(
                            Vector2 {
                                X: tr2.left + 10.0 * sc,
                                Y: tr2.top + 1.0,
                            },
                            Vector2 {
                                X: tr2.right - 10.0 * sc,
                                Y: tr2.top + 1.0,
                            },
                            &hl,
                            1.0,
                            None,
                        );
                        rt.DrawRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: tr2,
                                radiusX: 10.0 * sc,
                                radiusY: 10.0 * sc,
                            },
                            &bd,
                            1.0,
                            None,
                        );
                    }
                    for (ci, &(col, cr)) in st.tb_color_rects.iter().enumerate() {
                        let (cx, cy) = cr.center();
                        let rad = cr.w as f32 * 0.42;
                        if st.tb_hover_color_idx == Some(ci) && col != st.annot_color {
                            if let Ok(hr) =
                                rt.CreateSolidColorBrush(&d2d_color(pal.control_hover, 1.0), None)
                            {
                                rt.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: Vector2 {
                                            X: cx as f32,
                                            Y: cy as f32,
                                        },
                                        radiusX: rad + 3.0,
                                        radiusY: rad + 3.0,
                                    },
                                    &hr,
                                );
                            }
                        }
                        if let Ok(cb) = rt.CreateSolidColorBrush(&d2d_color(col, 1.0), None) {
                            rt.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 {
                                        X: cx as f32,
                                        Y: cy as f32,
                                    },
                                    radiusX: rad,
                                    radiusY: rad,
                                },
                                &cb,
                            );
                        }
                        if col == st.annot_color {
                            if let Ok(ring) =
                                rt.CreateSolidColorBrush(&d2d_color(pal.primary, 1.0), None)
                            {
                                rt.DrawEllipse(
                                    &D2D1_ELLIPSE {
                                        point: Vector2 {
                                            X: cx as f32,
                                            Y: cy as f32,
                                        },
                                        radiusX: rad + 2.5,
                                        radiusY: rad + 2.5,
                                    },
                                    &ring,
                                    2.0,
                                    None,
                                );
                            }
                        } else if col == 0xFFFFFF || col == 0x141414 {
                            if let Ok(ring) =
                                rt.CreateSolidColorBrush(&d2d_color(pal.control_border, 1.0), None)
                            {
                                rt.DrawEllipse(
                                    &D2D1_ELLIPSE {
                                        point: Vector2 {
                                            X: cx as f32,
                                            Y: cy as f32,
                                        },
                                        radiusX: rad,
                                        radiusY: rad,
                                    },
                                    &ring,
                                    1.0,
                                    None,
                                );
                            }
                        }
                    }
                    if st.tb_hover_custom_color {
                        let cr = st.tb_custom_color_rect;
                        let hbr = D2D_RECT_F {
                            left: cr.x as f32,
                            top: cr.y as f32,
                            right: cr.right() as f32,
                            bottom: cr.bottom() as f32,
                        };
                        if let Ok(hb) = rt.CreateSolidColorBrush(&d2d_color(pal.control, 1.0), None)
                        {
                            rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: hbr,
                                    radiusX: 6.0 * sc,
                                    radiusY: 6.0 * sc,
                                },
                                &hb,
                            );
                        }
                    }
                    if let Some(bmp) = palette_bmp.as_ref() {
                        let cr = st.tb_custom_color_rect;
                        let ir = D2D_RECT_F {
                            left: cr.x as f32 + 4.0 * sc,
                            top: cr.y as f32 + 4.0 * sc,
                            right: cr.right() as f32 - 4.0 * sc,
                            bottom: cr.bottom() as f32 - 4.0 * sc,
                        };
                        rt.DrawBitmap(
                            bmp,
                            Some(&ir),
                            1.0,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                    }
                    for (si, &(sw, _, _, sr)) in st.tb_stroke_rects.iter().enumerate() {
                        let active = (st.annot_stroke - sw).abs() < 0.5;
                        let hovered = st.tb_hover_stroke_idx == Some(si);
                        let br = D2D_RECT_F {
                            left: sr.x as f32,
                            top: sr.y as f32,
                            right: sr.right() as f32,
                            bottom: sr.bottom() as f32,
                        };
                        if active {
                            if let Ok(ab) =
                                rt.CreateSolidColorBrush(&d2d_color(pal.primary, 1.0), None)
                            {
                                rt.FillRoundedRectangle(
                                    &D2D1_ROUNDED_RECT {
                                        rect: br,
                                        radiusX: 6.0 * sc,
                                        radiusY: 6.0 * sc,
                                    },
                                    &ab,
                                );
                            }
                        } else if hovered {
                            if let Ok(hb) =
                                rt.CreateSolidColorBrush(&d2d_color(pal.control, 1.0), None)
                            {
                                rt.FillRoundedRectangle(
                                    &D2D1_ROUNDED_RECT {
                                        rect: br,
                                        radiusX: 6.0 * sc,
                                        radiusY: 6.0 * sc,
                                    },
                                    &hb,
                                );
                            }
                        }
                        if let Some(Some(bmp)) = stroke_bmps.get(si) {
                            let ir = D2D_RECT_F {
                                left: br.left + 4.0 * sc,
                                top: br.top + 4.0 * sc,
                                right: br.right - 4.0 * sc,
                                bottom: br.bottom - 4.0 * sc,
                            };
                            rt.DrawBitmap(
                                bmp,
                                Some(&ir),
                                1.0,
                                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                None,
                            );
                        }
                    }
                }
            }

            // 9. CharEdit floating style bar when editing a char
            if st.editing_char.is_some() && !st.char_bar_rect.is_empty() {
                let cr = st.char_bar_rect;
                let tr = D2D_RECT_F {
                    left: cr.x as f32,
                    top: cr.y as f32,
                    right: cr.right() as f32,
                    bottom: cr.bottom() as f32,
                };
                let char_alpha = if st.reduce_transparency { 1.0 } else { 0.94 };
                let char_hl_alpha = if st.is_dark { 0.10 } else { 0.68 };
                if let (Ok(bg), Ok(bd), Ok(hl)) = (
                    rt.CreateSolidColorBrush(&d2d_color(pal.card, char_alpha), None),
                    rt.CreateSolidColorBrush(&d2d_color(pal.card_border, 0.95), None),
                    rt.CreateSolidColorBrush(&d2d_color(0xFFFFFF, char_hl_alpha), None),
                ) {
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: tr,
                            radiusX: 8.0 * sc,
                            radiusY: 8.0 * sc,
                        },
                        &bg,
                    );
                    rt.DrawLine(
                        Vector2 {
                            X: tr.left + 8.0 * sc,
                            Y: tr.top + 1.0,
                        },
                        Vector2 {
                            X: tr.right - 8.0 * sc,
                            Y: tr.top + 1.0,
                        },
                        &hl,
                        1.0,
                        None,
                    );
                    rt.DrawRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: tr,
                            radiusX: 8.0 * sc,
                            radiusY: 8.0 * sc,
                        },
                        &bd,
                        1.0,
                        None,
                    );
                }
                if let Some(fmt) = st.text_fmts.char_bar.as_ref() {
                    for &(id, lbl, br) in &st.char_bar_btns {
                        let hovered = st.char_bar_hover_id == Some(id);
                        let dbr = D2D_RECT_F {
                            left: br.x as f32,
                            top: br.y as f32,
                            right: br.right() as f32,
                            bottom: br.bottom() as f32,
                        };
                        let fill = if id == 7 {
                            if hovered {
                                pal.primary_hover
                            } else {
                                pal.primary
                            }
                        } else if id == 2 && st.char_bold {
                            pal.primary_soft
                        } else if hovered {
                            pal.control_hover
                        } else {
                            pal.control
                        };
                        let txt_c = if id == 7 {
                            0xFFFFFF
                        } else if id == 2 && st.char_bold {
                            pal.primary_soft_text
                        } else if id == 6 {
                            pal.danger_text
                        } else {
                            pal.text_primary
                        };
                        if let (Ok(bb), Ok(tb)) = (
                            rt.CreateSolidColorBrush(&d2d_color(fill, 1.0), None),
                            rt.CreateSolidColorBrush(&d2d_color(txt_c, 1.0), None),
                        ) {
                            rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: dbr,
                                    radiusX: 5.0 * sc,
                                    radiusY: 5.0 * sc,
                                },
                                &bb,
                            );
                            let wtxt: Vec<u16> = lbl.encode_utf16().collect();
                            rt.DrawText(
                                &wtxt,
                                fmt,
                                &dbr,
                                &tb,
                                D2D1_DRAW_TEXT_OPTIONS_NONE,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }
                }
            }

            let end_res = rt.EndDraw(None, None);
            if end_res.is_err() {
                st.rt = None;
                st.bg_bmp = None;
                st.icon_cache.clear();
            }
        }
    });
}

#[cfg(windows)]
unsafe fn draw_magnifier(
    rt: &windows::Win32::Graphics::Direct2D::ID2D1HwndRenderTarget,
    pal: &MiuixPalette,
    fmt: Option<&windows::Win32::Graphics::DirectWrite::IDWriteTextFormat>,
    snap: &ScreenSnapshot,
    bg_bmp: &windows::Win32::Graphics::Direct2D::ID2D1Bitmap,
    view: (RectI, (i32, i32), f32, bool),
) {
    let (mon_bounds, cursor, sc, reduce_transparency) = view;
    use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_DRAW_TEXT_OPTIONS_NONE,
        D2D1_ROUNDED_RECT,
    };
    use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;
    use windows_numerics::Vector2;

    if snap.width == 0 || snap.height == 0 {
        return;
    }

    const GRID: i32 = 15;
    const RADIUS: i32 = 7;
    let cell = (8.0 * sc).round();
    let prev = cell * GRID as f32;
    let pad = (8.0 * sc).round();
    let box_w = prev + pad * 2.0;
    let box_h = prev + (60.0 * sc).round();

    let min_tx = mon_bounds.x as f32 + 2.0;
    let min_ty = mon_bounds.y as f32 + 2.0;
    let mut tx = cursor.0 as f32 + 20.0 * sc;
    let mut ty = cursor.1 as f32 + 20.0 * sc;
    if tx + box_w > mon_bounds.right() as f32 {
        tx = cursor.0 as f32 - box_w - 20.0 * sc;
    }
    if ty + box_h > mon_bounds.bottom() as f32 {
        ty = cursor.1 as f32 - box_h - 20.0 * sc;
    }
    tx = tx.clamp(
        min_tx,
        (mon_bounds.right() as f32 - box_w - 2.0).max(min_tx),
    );
    ty = ty.clamp(
        min_ty,
        (mon_bounds.bottom() as f32 - box_h - 2.0).max(min_ty),
    );

    let bg_r = D2D_RECT_F {
        left: tx,
        top: ty,
        right: tx + box_w,
        bottom: ty + box_h,
    };
    let mag_alpha = if reduce_transparency { 1.0 } else { 0.94 };
    let mag_hl_alpha = if pal.is_dark { 0.10 } else { 0.68 };
    for step in (1..=3).rev() {
        let expand = step as f32 * 1.6 * sc;
        let a = (if pal.is_dark { 0.12 } else { 0.055 }) * (1.0 - step as f32 / 4.0);
        if let Ok(sh) = rt.CreateSolidColorBrush(&d2d_color(0x000000, a), None) {
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bg_r.left - expand,
                        top: bg_r.top - expand * 0.4 + 1.8 * sc,
                        right: bg_r.right + expand,
                        bottom: bg_r.bottom + expand + 1.8 * sc,
                    },
                    radiusX: 12.0 * sc + expand * 0.45,
                    radiusY: 12.0 * sc + expand * 0.45,
                },
                &sh,
            );
        }
    }
    if let (Ok(bg), Ok(bd), Ok(hl)) = (
        rt.CreateSolidColorBrush(&d2d_color(pal.card, mag_alpha), None),
        rt.CreateSolidColorBrush(&d2d_color(pal.card_border, 0.95), None),
        rt.CreateSolidColorBrush(&d2d_color(0xFFFFFF, mag_hl_alpha), None),
    ) {
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: bg_r,
                radiusX: 12.0 * sc,
                radiusY: 12.0 * sc,
            },
            &bg,
        );
        rt.DrawLine(
            Vector2 {
                X: bg_r.left + 12.0 * sc,
                Y: bg_r.top + 1.0,
            },
            Vector2 {
                X: bg_r.right - 12.0 * sc,
                Y: bg_r.top + 1.0,
            },
            &hl,
            1.0,
            None,
        );
        rt.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: bg_r,
                radiusX: 12.0 * sc,
                radiusY: 12.0 * sc,
            },
            &bd,
            1.0,
            None,
        );
    }

    let gx = tx + pad;
    let gy = ty + pad;
    let max_x = (snap.width as i32 - 1).max(0);
    let max_y = (snap.height as i32 - 1).max(0);
    let grid_r = D2D_RECT_F {
        left: gx,
        top: gy,
        right: gx + prev,
        bottom: gy + prev,
    };
    if let Ok(edge_bg) = rt.CreateSolidColorBrush(
        &d2d_color(if pal.is_dark { 0x101012 } else { 0xE8E8EC }, 1.0),
        None,
    ) {
        rt.FillRectangle(&grid_r, &edge_bg);
    }
    let ideal_left = cursor.0 - RADIUS;
    let ideal_top = cursor.1 - RADIUS;
    let src_left = ideal_left.clamp(0, snap.width as i32);
    let src_top = ideal_top.clamp(0, snap.height as i32);
    let src_right = (cursor.0 + RADIUS + 1).clamp(0, snap.width as i32);
    let src_bottom = (cursor.1 + RADIUS + 1).clamp(0, snap.height as i32);
    if src_right > src_left && src_bottom > src_top {
        let src_r = D2D_RECT_F {
            left: src_left as f32,
            top: src_top as f32,
            right: src_right as f32,
            bottom: src_bottom as f32,
        };
        let dst_r = D2D_RECT_F {
            left: gx + (src_left - ideal_left) as f32 * cell,
            top: gy + (src_top - ideal_top) as f32 * cell,
            right: gx + (src_right - ideal_left) as f32 * cell,
            bottom: gy + (src_bottom - ideal_top) as f32 * cell,
        };
        rt.DrawBitmap(
            bg_bmp,
            Some(&dst_r),
            1.0,
            D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            Some(&src_r),
        );
    }

    if let Ok(grid_b) = rt.CreateSolidColorBrush(
        &d2d_color(if pal.is_dark { 0xFFFFFF } else { 0x000000 }, 0.14),
        None,
    ) {
        for i in 0..=GRID {
            let off = i as f32 * cell;
            rt.DrawLine(
                Vector2 { X: gx + off, Y: gy },
                Vector2 {
                    X: gx + off,
                    Y: gy + prev,
                },
                &grid_b,
                0.8,
                None,
            );
            rt.DrawLine(
                Vector2 { X: gx, Y: gy + off },
                Vector2 {
                    X: gx + prev,
                    Y: gy + off,
                },
                &grid_b,
                0.8,
                None,
            );
        }
    }
    if let Ok(frame_b) = rt.CreateSolidColorBrush(&d2d_color(pal.control_border, 1.0), None) {
        rt.DrawRectangle(&grid_r, &frame_b, 1.0, None);
    }

    let rgb = snap.pixel_rgb(cursor.0.clamp(0, max_x), cursor.1.clamp(0, max_y));
    let lum = (rgb[0] as u32 * 11 + rgb[1] as u32 * 16 + rgb[2] as u32 * 5) / 32;
    let cross_col = if lum > 128 { 0x1A1A1A } else { pal.primary };
    if let Ok(cb) = rt.CreateSolidColorBrush(&d2d_color(cross_col, 1.0), None) {
        let cx = gx + RADIUS as f32 * cell;
        let cy = gy + RADIUS as f32 * cell;
        rt.DrawRectangle(
            &D2D_RECT_F {
                left: cx,
                top: cy,
                right: cx + cell,
                bottom: cy + cell,
            },
            &cb,
            2.0,
            None,
        );
    }

    if let Some(fmt) = fmt {
        let mut ly = gy + prev + 6.0 * sc;
        if let Ok(tb) = rt.CreateSolidColorBrush(&d2d_color(pal.text_secondary, 1.0), None) {
            let s1: Vec<u16> = format!("POS: ({}, {})", cursor.0, cursor.1)
                .encode_utf16()
                .collect();
            rt.DrawText(
                &s1,
                fmt,
                &D2D_RECT_F {
                    left: gx,
                    top: ly,
                    right: gx + prev,
                    bottom: ly + 15.0 * sc,
                },
                &tb,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            ly += 15.0 * sc;
            let s2: Vec<u16> = format!("RGB: ({}, {}, {})", rgb[0], rgb[1], rgb[2])
                .encode_utf16()
                .collect();
            rt.DrawText(
                &s2,
                fmt,
                &D2D_RECT_F {
                    left: gx,
                    top: ly,
                    right: gx + prev,
                    bottom: ly + 15.0 * sc,
                },
                &tb,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            ly += 16.0 * sc;
        }
        let hex_u32 = ((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | (rgb[2] as u32);
        if let (Ok(sw), Ok(bd), Ok(ac_b)) = (
            rt.CreateSolidColorBrush(&d2d_color(hex_u32, 1.0), None),
            rt.CreateSolidColorBrush(&d2d_color(pal.control_border, 1.0), None),
            rt.CreateSolidColorBrush(&d2d_color(pal.primary_soft_text, 1.0), None),
        ) {
            let sr = D2D_RECT_F {
                left: gx,
                top: ly + 1.0 * sc,
                right: gx + 10.0 * sc,
                bottom: ly + 11.0 * sc,
            };
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: sr,
                    radiusX: 2.5 * sc,
                    radiusY: 2.5 * sc,
                },
                &sw,
            );
            rt.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: sr,
                    radiusX: 2.5 * sc,
                    radiusY: 2.5 * sc,
                },
                &bd,
                1.0,
                None,
            );
            let s3: Vec<u16> = format!("#{:06X} (C:复制)", hex_u32)
                .encode_utf16()
                .collect();
            rt.DrawText(
                &s3,
                fmt,
                &D2D_RECT_F {
                    left: gx + 15.0 * sc,
                    top: ly - 1.0 * sc,
                    right: gx + prev,
                    bottom: ly + 15.0 * sc,
                },
                &ac_b,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}

#[cfg(windows)]
fn handle_at(sel: RectI, px: i32, py: i32, scale: f32) -> HandleType {
    if sel.is_empty() {
        return HandleType::None;
    }
    let n = sel.normalized();
    let half = (6.0 * scale).round() as i32;
    let hit = |hx: i32, hy: i32| (px - hx).abs() <= half && (py - hy).abs() <= half;
    let (cx, cy) = n.center();
    if hit(n.x, n.y) {
        return HandleType::TopLeft;
    }
    if hit(cx, n.y) {
        return HandleType::Top;
    }
    if hit(n.right(), n.y) {
        return HandleType::TopRight;
    }
    if hit(n.right(), cy) {
        return HandleType::Right;
    }
    if hit(n.right(), n.bottom()) {
        return HandleType::BottomRight;
    }
    if hit(cx, n.bottom()) {
        return HandleType::Bottom;
    }
    if hit(n.x, n.bottom()) {
        return HandleType::BottomLeft;
    }
    if hit(n.x, cy) {
        return HandleType::Left;
    }
    if n.contains(px, py) {
        return HandleType::Inside;
    }
    HandleType::None
}

#[cfg(windows)]
fn render_selected_area() -> Option<(ScreenSnapshot, RectI)> {
    OVERLAY.with(|c| {
        let opt = c.borrow();
        let st = opt.as_ref()?;
        let full = RectI::new(0, 0, st.snapshot.width as i32, st.snapshot.height as i32);
        let norm = st.selection.normalized().intersected(full);
        if norm.is_empty() {
            return None;
        }
        let crop = st.snapshot.crop(norm);
        if !crop.is_valid() {
            return None;
        }
        let comp = composite_annotations_bgra(&crop.bgra, norm, &st.annot_mgr.items);
        let global_rect = RectI::new(
            st.snapshot.physical_rect.x + norm.x,
            st.snapshot.physical_rect.y + norm.y,
            norm.w,
            norm.h,
        );
        Some((
            ScreenSnapshot {
                physical_rect: global_rect,
                width: crop.width,
                height: crop.height,
                bgra: comp,
            },
            global_rect,
        ))
    })
}

#[cfg(windows)]
fn trigger_action(action: TbAction) {
    match action {
        TbAction::Tool(t) => {
            commit_text_editor();
            commit_char_editor();
            let trigger_ocr_chars = OVERLAY.with(|c| {
                let mut opt = c.borrow_mut();
                let Some(st) = opt.as_mut() else { return false };
                st.current_tool = if st.current_tool == t {
                    ToolAction::None
                } else {
                    t
                };
                st.current_tool == ToolAction::CharEdit
                    && st.char_units.is_empty()
                    && !st.ocr_running
            });
            if trigger_ocr_chars {
                start_char_detection();
            }
            paint_overlay();
        }
        TbAction::Undo => {
            OVERLAY.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    let _ = st.annot_mgr.undo();
                }
            });
            paint_overlay();
        }
        TbAction::Confirm => {
            commit_text_editor();
            commit_char_editor();
            if let Some((snap, _)) = render_selected_area() {
                if !set_clipboard_bgra(&snap.bgra, snap.width, snap.height) {
                    OVERLAY.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.copy_failed = true;
                        }
                    });
                    paint_overlay();
                    return;
                }
            }
            close_overlay();
        }
        TbAction::Cancel => {
            close_overlay();
        }
        TbAction::Pin => {
            commit_text_editor();
            commit_char_editor();
            let cb = OVERLAY.with(|c| {
                c.borrow()
                    .as_ref()
                    .map(|s| (s.callbacks.clone(), s.scale as f64))
            });
            if let (Some((snap, global_rect)), Some((callbacks, dpr))) =
                (render_selected_area(), cb)
            {
                close_overlay();
                callbacks.on_pin(snap, global_rect, dpr);
            } else {
                close_overlay();
            }
        }
        TbAction::Save => {
            commit_text_editor();
            commit_char_editor();
            let owner = OVERLAY.with(|c| c.borrow().as_ref().map(|s| s.hwnd.0 as isize));
            if let Some((snap, _)) = render_selected_area() {
                let default_name = format!("Scrshot_{}.png", Local::now().format("%Y%m%d_%H%M%S"));
                let res = save_with_policy(
                    &default_name,
                    "保存截图",
                    image_filter_pairs(),
                    "png",
                    owner,
                    |p| save_bgra_image(&snap.bgra, snap.width as u32, snap.height as u32, p),
                );
                if res.saved {
                    close_overlay();
                    if res.auto_saved {
                        show_save_toast("已自动保存截图", &res.file_path);
                    }
                } else if !res.error.is_empty() {
                    show_save_toast("保存失败", &res.error);
                }
            }
        }
        TbAction::Ocr => {
            commit_text_editor();
            commit_char_editor();
            let cb = OVERLAY.with(|c| {
                c.borrow()
                    .as_ref()
                    .map(|s| (s.callbacks.clone(), s.scale as f64))
            });
            if let (Some((snap, _)), Some((callbacks, dpr))) = (render_selected_area(), cb) {
                close_overlay();
                callbacks.on_ocr(snap.bgra, snap.width as u32, snap.height as u32, dpr);
            }
        }
        TbAction::Formula => {
            commit_text_editor();
            commit_char_editor();
            let cb = OVERLAY.with(|c| {
                c.borrow()
                    .as_ref()
                    .map(|s| (s.callbacks.clone(), s.scale as f64))
            });
            if let (Some((snap, _)), Some((callbacks, dpr))) = (render_selected_area(), cb) {
                close_overlay();
                callbacks.on_formula(snap.bgra, snap.width as u32, snap.height as u32, dpr);
            }
        }
        TbAction::Scroll => {
            commit_text_editor();
            commit_char_editor();
            if let Some((snap, global_rect)) = render_selected_area() {
                close_overlay();
                start_scroll_capture(global_rect, snap.bgra, snap.width, snap.height);
            }
        }
        TbAction::Gif => {
            commit_text_editor();
            commit_char_editor();
            if let Some((_, global_rect)) = render_selected_area() {
                close_overlay();
                start_gif_recorder(global_rect);
            }
        }
    }
}

#[cfg(windows)]
fn start_char_detection() {
    let info = OVERLAY.with(|c| {
        let mut opt = c.borrow_mut();
        let st = opt.as_mut()?;
        let full = RectI::new(0, 0, st.snapshot.width as i32, st.snapshot.height as i32);
        let norm = st.selection.normalized().intersected(full);
        if norm.is_empty() {
            return None;
        }
        let crop = st.snapshot.crop(norm);
        if !crop.is_valid() {
            return None;
        }
        st.ocr_running = true;
        let gen = OCR_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        Some((
            gen,
            st.hwnd.0 as isize,
            crop,
            norm,
            st.cfg.ocr_preferred_engine.clone(),
        ))
    });
    let Some((gen, hwnd_raw, crop, norm, pref)) = info else {
        return;
    };

    std::thread::spawn(move || {
        let (res, _eng) = recognize_auto(
            &crop.bgra,
            crop.width as u32,
            crop.height as u32,
            1.0,
            &pref,
        );
        let mut units = if res.success {
            segment_all_lines(&crop.bgra, crop.width, crop.height, &res.lines, 1.0)
        } else {
            Vec::new()
        };
        for u in &mut units {
            u.physical_box.x += norm.x;
            u.physical_box.y += norm.y;
            u.logical_box = u.physical_box;
        }
        if OCR_GEN.load(Ordering::SeqCst) == gen {
            *PENDING_CHARS.lock().unwrap_or_else(|e| e.into_inner()) = Some((gen, units));
            unsafe {
                use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
                use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as _)),
                    WM_OVERLAY_CHARS_READY,
                    WPARAM(gen as usize),
                    LPARAM(0),
                );
            }
        }
    });
}

#[cfg(windows)]
fn pick_custom_color(owner: Option<windows::Win32::Foundation::HWND>, current: u32) -> Option<u32> {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::UI::Controls::Dialogs::{
        ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW,
    };
    let r = (current >> 16) & 0xFF;
    let g = (current >> 8) & 0xFF;
    let b = current & 0xFF;
    let mut custom = [COLORREF(0xFFFFFF); 16];
    let mut cc = CHOOSECOLORW {
        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: owner.unwrap_or_default(),
        rgbResult: COLORREF(r | (g << 8) | (b << 16)),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    if unsafe { ChooseColorW(&mut cc) }.as_bool() {
        let cr = cc.rgbResult.0;
        let nr = cr & 0xFF;
        let ng = (cr >> 8) & 0xFF;
        let nb = (cr >> 16) & 0xFF;
        Some((nr << 16) | (ng << 8) | nb)
    } else {
        None
    }
}

#[cfg(windows)]
fn open_text_editor(px: i32, py: i32) {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{
        CreateFontW, DeleteObject, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
        DEFAULT_PITCH, FF_DONTCARE, OUT_DEFAULT_PRECIS,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, SendMessageW, SetWindowLongPtrW, ES_AUTOVSCROLL, ES_MULTILINE,
        ES_WANTRETURN, GWLP_USERDATA, GWLP_WNDPROC, WM_SETFONT, WS_BORDER, WS_CHILD, WS_VISIBLE,
    };

    commit_text_editor();
    let params = OVERLAY.with(|c| {
        let opt = c.try_borrow().ok()?;
        let st = opt.as_ref()?;
        Some((
            st.hwnd,
            st.snapshot.width as i32,
            st.snapshot.height as i32,
            st.scale,
            st.annot_font_size,
        ))
    });
    let Some((parent_hwnd, snap_w, snap_h, scale, annot_font_size)) = params else {
        return;
    };

    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let cls: Vec<u16> = "EDIT\0".encode_utf16().collect();
    let max_w = snap_w.max(16);
    let max_h = snap_h.max(16);
    let w = (240.0 * scale).round().max(32.0) as i32;
    let h = (64.0 * scale).round().max(24.0) as i32;
    let cx = px.clamp(0, (max_w - w).max(0));
    let cy = py.clamp(0, (max_h - h).max(0));
    let ew = w.min(max_w);
    let eh_px = h.min(max_h);
    let Ok(eh) = (unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(cls.as_ptr()),
            PCWSTR::null(),
            WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32,
                ),
            cx,
            cy,
            ew,
            eh_px,
            Some(parent_hwnd),
            None,
            Some(hinst.into()),
            None,
        )
    }) else {
        return;
    };
    let fam: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
    let font_h = -(annot_font_size * 96.0 / 72.0).round() as i32;
    let hfont = unsafe {
        let hf = CreateFontW(
            font_h,
            0,
            0,
            0,
            700,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(fam.as_ptr()),
        );
        let _ = SendMessageW(
            eh,
            WM_SETFONT,
            Some(windows::Win32::Foundation::WPARAM(hf.0 as usize)),
            Some(windows::Win32::Foundation::LPARAM(1)),
        );
        let orig = SetWindowLongPtrW(
            eh,
            GWLP_WNDPROC,
            text_edit_subclass_proc as *const () as isize,
        );
        let _ = SetWindowLongPtrW(eh, GWLP_USERDATA, orig);
        hf
    };
    let installed = OVERLAY.with(|c| {
        let Ok(mut opt) = c.try_borrow_mut() else {
            return Err(());
        };
        let Some(st) = opt.as_mut() else {
            return Err(());
        };
        if st.hwnd != parent_hwnd {
            return Err(());
        }
        let old_f = st.text_edit_font.replace(hfont);
        st.text_edit_hwnd = Some(eh);
        st.text_edit_pos = (cx, cy);
        Ok(old_f)
    });
    match installed {
        Ok(old_f) => unsafe {
            if let Some(f) = old_f {
                let _ = DeleteObject(f.into());
            }
            let _ = SetFocus(Some(eh));
        },
        Err(()) => destroy_editor_handles(Some(eh), Some(hfont)),
    }
}

#[cfg(windows)]
fn commit_text_editor() {
    use windows::Win32::Graphics::Gdi::DeleteObject;
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GetWindowTextLengthW, GetWindowTextW,
    };
    let taken = OVERLAY.with(|c| {
        let mut opt = c.borrow_mut();
        let st = opt.as_mut()?;
        let eh = st.text_edit_hwnd.take()?;
        let hf = st.text_edit_font.take();
        Some((eh, hf, st.text_edit_pos, st.annot_color, st.annot_font_size))
    });
    let Some((eh, hf, pos, color, font_size)) = taken else {
        return;
    };
    let text = unsafe {
        let len = GetWindowTextLengthW(eh);
        if len > 0 {
            let mut buf = vec![0u16; (len + 1) as usize];
            let got = GetWindowTextW(eh, &mut buf);
            String::from_utf16_lossy(&buf[..got as usize]).replace("\r\n", "\n")
        } else {
            String::new()
        }
    };
    unsafe {
        let _ = DestroyWindow(eh);
        if let Some(f) = hf {
            let _ = DeleteObject(f.into());
        }
    }
    if !text.trim().is_empty() {
        OVERLAY.with(|c| {
            if let Some(st) = c.borrow_mut().as_mut() {
                st.annot_mgr.push(Annotation::Text {
                    pos,
                    text,
                    color,
                    font_size,
                    font_family: "Microsoft YaHei UI".into(),
                    bold: true,
                });
            }
        });
    }
}

#[cfg(windows)]
fn cancel_text_editor() {
    use windows::Win32::Graphics::Gdi::DeleteObject;
    use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
    let taken = OVERLAY.with(|c| {
        let mut opt = c.borrow_mut();
        let st = opt.as_mut()?;
        Some((st.text_edit_hwnd.take(), st.text_edit_font.take()))
    });
    if let Some((eh_opt, hf_opt)) = taken {
        unsafe {
            if let Some(eh) = eh_opt {
                let _ = DestroyWindow(eh);
            }
            if let Some(hf) = hf_opt {
                let _ = DeleteObject(hf.into());
            }
        }
    }
}

#[cfg(windows)]
unsafe extern "system" fn text_edit_subclass_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, GetWindowLongPtrW, SetWindowLongPtrW, GWLP_USERDATA,
        GWLP_WNDPROC, WM_KEYDOWN, WM_NCDESTROY,
    };
    let orig = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if msg == WM_NCDESTROY {
        if orig != 0 {
            let _ = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, orig);
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        }
    } else if msg == WM_KEYDOWN {
        let commit_mode = OVERLAY.with(|c| {
            c.try_borrow()
                .ok()
                .and_then(|opt| opt.as_ref().map(|s| s.cfg.text_commit_mode))
                .unwrap_or(0)
        });
        let vk = wparam.0 as u32;
        let mods = current_mods();
        if vk == 0x1B {
            cancel_text_editor();
            paint_overlay();
            return windows::Win32::Foundation::LRESULT(0);
        }
        if vk == 0x0D {
            let should_commit = if commit_mode == 0 {
                (mods & MOD_SHIFT) == 0
            } else {
                (mods & MOD_CONTROL) != 0
            };
            if should_commit {
                commit_text_editor();
                paint_overlay();
                return windows::Win32::Foundation::LRESULT(0);
            }
        }
    }
    if orig != 0 {
        let proc_fn: unsafe extern "system" fn(
            windows::Win32::Foundation::HWND,
            u32,
            windows::Win32::Foundation::WPARAM,
            windows::Win32::Foundation::LPARAM,
        ) -> windows::Win32::Foundation::LRESULT = std::mem::transmute(orig);
        CallWindowProcW(Some(proc_fn), hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

#[cfg(windows)]
fn open_char_editor(idx: usize) {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{
        CreateFontW, DeleteObject, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
        DEFAULT_PITCH, FF_DONTCARE, OUT_DEFAULT_PRECIS,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, SendMessageW, SetWindowLongPtrW, SetWindowTextW, ES_AUTOHSCROLL,
        ES_CENTER, GWLP_USERDATA, GWLP_WNDPROC, WM_SETFONT, WS_BORDER, WS_CHILD, WS_VISIBLE,
    };

    commit_char_editor();
    let params = OVERLAY.with(|c| {
        let Ok(mut opt) = c.try_borrow_mut() else {
            return None;
        };
        let st = opt.as_mut()?;
        let unit = st.char_units.get(idx).cloned()?;
        let attrs = analyze_char_font(
            &st.snapshot.bgra,
            st.snapshot.width,
            st.snapshot.height,
            unit.physical_box,
            &unit.character,
            1.0,
        );
        st.char_font_family = attrs.font_family;
        st.char_font_size = (attrs.font_size_pt as f32).clamp(8.0, 96.0);
        st.char_bold = attrs.is_bold;
        st.char_color = ((attrs.fg_color[0] as u32) << 16)
            | ((attrs.fg_color[1] as u32) << 8)
            | (attrs.fg_color[2] as u32);
        st.editing_char = Some(idx);

        let sc = st.scale;
        let max_w = (st.snapshot.width as i32).max(16);
        let max_h = (st.snapshot.height as i32).max(16);
        let lb = unit.logical_box;
        let ew = (lb.w.max((32.0 * sc).round() as i32) + 8).min(max_w);
        let eh_px = (lb.h.max((28.0 * sc).round() as i32) + 4).min(max_h);
        let ex = (lb.x - 4).clamp(0, (max_w - ew).max(0));
        let ey = (lb.y - 2).clamp(0, (max_h - eh_px).max(0));

        // Build compact action bar below/above char
        let bw = (280.0 * sc).round() as i32;
        let bh = (30.0 * sc).round() as i32;
        let bx = lb.x.clamp(4, (st.snapshot.width as i32 - bw - 4).max(4));
        let by = if lb.bottom() + 6 + bh < st.snapshot.height as i32 {
            lb.bottom() + 6
        } else {
            (lb.y - bh - 6).max(4)
        };
        st.char_bar_rect = RectI::new(bx, by, bw, bh);
        let items: &[(i32, &'static str, i32)] = &[
            (1, "字体", 38),
            (2, "B", 26),
            (3, "A-", 26),
            (4, "A+", 26),
            (5, "色", 26),
            (6, "删", 26),
            (7, "确定", 40),
            (8, "×", 26),
        ];
        st.char_bar_btns.clear();
        let mut x = bx + (6.0 * sc).round() as i32;
        let btn_h = (22.0 * sc).round() as i32;
        let y = by + (bh - btn_h) / 2;
        for &(id, lbl, w0) in items {
            let w_px = (w0 as f32 * sc).round() as i32;
            st.char_bar_btns
                .push((id, lbl, RectI::new(x, y, w_px, btn_h)));
            x += w_px + (4.0 * sc).round() as i32;
        }
        Some((
            st.hwnd,
            ex,
            ey,
            ew,
            eh_px,
            unit.character,
            st.char_font_family.clone(),
            st.char_font_size,
            st.char_bold,
        ))
    });
    if let Some((parent_hwnd, ex, ey, ew, eh_px, ch_txt, family, font_size, bold)) = params {
        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        let cls: Vec<u16> = "EDIT\0".encode_utf16().collect();
        if let Ok(hwnd_e) = unsafe {
            CreateWindowExW(
                Default::default(),
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WS_CHILD
                    | WS_VISIBLE
                    | WS_BORDER
                    | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                        (ES_AUTOHSCROLL | ES_CENTER) as u32,
                    ),
                ex,
                ey,
                ew,
                eh_px,
                Some(parent_hwnd),
                None,
                Some(hinst.into()),
                None,
            )
        } {
            let txt: Vec<u16> = ch_txt.encode_utf16().chain(std::iter::once(0)).collect();
            let fam: Vec<u16> = family.encode_utf16().chain(std::iter::once(0)).collect();
            let font_h = -(font_size * 96.0 / 72.0).round() as i32;
            let weight = if bold { 700 } else { 400 };
            let hfont = unsafe {
                let hf = CreateFontW(
                    font_h,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                    PCWSTR(fam.as_ptr()),
                );
                let _ = SendMessageW(
                    hwnd_e,
                    WM_SETFONT,
                    Some(windows::Win32::Foundation::WPARAM(hf.0 as usize)),
                    Some(windows::Win32::Foundation::LPARAM(1)),
                );
                let _ = SetWindowTextW(hwnd_e, PCWSTR(txt.as_ptr()));
                let _ = SendMessageW(
                    hwnd_e,
                    0x00B1,
                    Some(windows::Win32::Foundation::WPARAM(0)),
                    Some(windows::Win32::Foundation::LPARAM(-1)),
                ); // EM_SETSEL all
                let orig = SetWindowLongPtrW(
                    hwnd_e,
                    GWLP_WNDPROC,
                    char_edit_subclass_proc as *const () as isize,
                );
                let _ = SetWindowLongPtrW(hwnd_e, GWLP_USERDATA, orig);
                hf
            };
            let installed = OVERLAY.with(|c| {
                let Ok(mut opt) = c.try_borrow_mut() else {
                    return Err(());
                };
                let Some(st) = opt.as_mut() else {
                    return Err(());
                };
                if st.hwnd != parent_hwnd || st.editing_char != Some(idx) {
                    return Err(());
                }
                let old_f = st.char_edit_font.replace(hfont);
                st.char_edit_hwnd = Some(hwnd_e);
                Ok(old_f)
            });
            match installed {
                Ok(old_f) => unsafe {
                    if let Some(f) = old_f {
                        let _ = DeleteObject(f.into());
                    }
                    let _ = SetFocus(Some(hwnd_e));
                },
                Err(()) => destroy_editor_handles(Some(hwnd_e), Some(hfont)),
            }
        }
    }
    paint_overlay();
}

#[cfg(windows)]
fn refresh_char_editor_font_outside_borrow() {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{
        CreateFontW, DeleteObject, InvalidateRect, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
        DEFAULT_CHARSET, DEFAULT_PITCH, FF_DONTCARE, OUT_DEFAULT_PRECIS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_SETFONT};
    let info = OVERLAY.with(|c| {
        let opt = c.try_borrow().ok()?;
        let st = opt.as_ref()?;
        let hwnd_e = st.char_edit_hwnd?;
        Some((
            hwnd_e,
            st.char_font_family.clone(),
            st.char_font_size,
            st.char_bold,
        ))
    });
    let Some((hwnd_e, family, font_size, bold)) = info else {
        return;
    };
    let fam: Vec<u16> = family.encode_utf16().chain(std::iter::once(0)).collect();
    let font_h = -(font_size * 96.0 / 72.0).round() as i32;
    let weight = if bold { 700 } else { 400 };
    let new_font = unsafe {
        let hf = CreateFontW(
            font_h,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(fam.as_ptr()),
        );
        let _ = SendMessageW(
            hwnd_e,
            WM_SETFONT,
            Some(windows::Win32::Foundation::WPARAM(hf.0 as usize)),
            Some(windows::Win32::Foundation::LPARAM(1)),
        );
        hf
    };
    let old_font = OVERLAY.with(|c| {
        let Ok(mut opt) = c.try_borrow_mut() else {
            return Err(());
        };
        let Some(st) = opt.as_mut() else {
            return Err(());
        };
        if st.char_edit_hwnd != Some(hwnd_e) {
            return Err(());
        }
        Ok(st.char_edit_font.replace(new_font))
    });
    unsafe {
        match old_font {
            Ok(Some(old_f)) => {
                let _ = DeleteObject(old_f.into());
            }
            Ok(None) => {}
            Err(()) => {
                let _ = DeleteObject(new_font.into());
                return;
            }
        }
        let _ = InvalidateRect(Some(hwnd_e), None, true);
    }
}

#[cfg(windows)]
fn commit_char_editor() {
    use windows::Win32::Graphics::Gdi::DeleteObject;
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GetWindowTextLengthW, GetWindowTextW,
    };
    let taken = OVERLAY.with(|c| {
        let mut opt = c.borrow_mut();
        let st = opt.as_mut()?;
        let idx = st.editing_char.take()?;
        let eh = st.char_edit_hwnd.take();
        let hf = st.char_edit_font.take();
        st.char_bar_btns.clear();
        st.char_bar_rect = RectI::default();
        st.char_bar_hover_id = None;
        let unit = st.char_units.get(idx).cloned();
        let bgra_info = unit.map(|u| {
            (
                u,
                st.char_color,
                st.char_font_size,
                st.char_font_family.clone(),
                st.char_bold,
            )
        });
        Some((eh, hf, bgra_info))
    });
    let Some((eh_opt, hf_opt, info_opt)) = taken else {
        return;
    };
    let replacement = if let Some(eh) = eh_opt {
        let s = unsafe {
            let len = GetWindowTextLengthW(eh);
            if len > 0 {
                let mut buf = vec![0u16; (len + 1) as usize];
                let got = GetWindowTextW(eh, &mut buf);
                String::from_utf16_lossy(&buf[..got as usize])
            } else {
                String::new()
            }
        };
        unsafe {
            let _ = DestroyWindow(eh);
        }
        s
    } else {
        String::new()
    };
    if let Some(hf) = hf_opt {
        unsafe {
            let _ = DeleteObject(hf.into());
        }
    }
    if let Some((unit, color, font_size, font_family, bold)) = info_opt {
        OVERLAY.with(|c| {
            if let Some(st) = c.borrow_mut().as_mut() {
                let patch = inpaint_char(
                    &st.snapshot.bgra,
                    st.snapshot.width,
                    st.snapshot.height,
                    unit.physical_box,
                    2,
                );
                st.annot_mgr.push(Annotation::SingleCharEdit {
                    logical_box: unit.logical_box,
                    patch_rect: patch.patch_rect,
                    patch_bgra: if patch.success {
                        patch.patch_bgra
                    } else {
                        Vec::new()
                    },
                    patch_w: patch.width,
                    patch_h: patch.height,
                    replacement,
                    color,
                    font_size,
                    font_family,
                    bold,
                });
            }
        });
    }
}

#[cfg(windows)]
fn cancel_char_editor() {
    use windows::Win32::Graphics::Gdi::DeleteObject;
    use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
    let taken = OVERLAY.with(|c| {
        let mut opt = c.borrow_mut();
        let st = opt.as_mut()?;
        st.editing_char = None;
        st.char_bar_btns.clear();
        st.char_bar_rect = RectI::default();
        st.char_bar_hover_id = None;
        Some((st.char_edit_hwnd.take(), st.char_edit_font.take()))
    });
    if let Some((eh_opt, hf_opt)) = taken {
        unsafe {
            if let Some(eh) = eh_opt {
                let _ = DestroyWindow(eh);
            }
            if let Some(hf) = hf_opt {
                let _ = DeleteObject(hf.into());
            }
        }
    }
}

#[cfg(windows)]
unsafe extern "system" fn char_edit_subclass_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, GetWindowLongPtrW, SetWindowLongPtrW, GWLP_USERDATA,
        GWLP_WNDPROC, WM_KEYDOWN, WM_NCDESTROY,
    };
    let orig = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if msg == WM_NCDESTROY {
        if orig != 0 {
            let _ = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, orig);
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        }
    } else if msg == WM_KEYDOWN {
        let vk = wparam.0 as u32;
        let mods = current_mods();
        if vk == 0x1B {
            cancel_char_editor();
            paint_overlay();
            return windows::Win32::Foundation::LRESULT(0);
        }
        if vk == 0x0D {
            commit_char_editor();
            paint_overlay();
            return windows::Win32::Foundation::LRESULT(0);
        }
        if vk == 0x09 {
            let nav = OVERLAY.with(|c| {
                let opt = c.try_borrow().ok()?;
                let st = opt.as_ref()?;
                let cur = st.editing_char?;
                if mods & MOD_SHIFT != 0 {
                    cur.checked_sub(1)
                } else if cur + 1 < st.char_units.len() {
                    Some(cur + 1)
                } else {
                    None
                }
            });
            commit_char_editor();
            if let Some(n) = nav {
                open_char_editor(n);
            }
            paint_overlay();
            return windows::Win32::Foundation::LRESULT(0);
        }
    }
    if orig != 0 {
        let proc_fn: unsafe extern "system" fn(
            windows::Win32::Foundation::HWND,
            u32,
            windows::Win32::Foundation::WPARAM,
            windows::Win32::Foundation::LPARAM,
        ) -> windows::Win32::Foundation::LRESULT = std::mem::transmute(orig);
        CallWindowProcW(Some(proc_fn), hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

#[cfg(windows)]
fn is_in_toolbar_ui(st: &OverlayState, mx: i32, my: i32) -> bool {
    if st.state == SnippingState::Selected {
        if !st.tb_row1_rect.is_empty() && st.tb_row1_rect.contains(mx, my) {
            return true;
        }
        if !st.tb_row2_rect.is_empty() && st.tb_row2_rect.contains(mx, my) {
            return true;
        }
        if st.editing_char.is_some()
            && !st.char_bar_rect.is_empty()
            && st.char_bar_rect.contains(mx, my)
        {
            return true;
        }
    }
    false
}

#[cfg(windows)]
fn cursor_for_handle(h: HandleType) -> OverlayCursor {
    match h {
        HandleType::TopLeft | HandleType::BottomRight => OverlayCursor::SizeNWSE,
        HandleType::TopRight | HandleType::BottomLeft => OverlayCursor::SizeNESW,
        HandleType::Top | HandleType::Bottom => OverlayCursor::SizeNS,
        HandleType::Left | HandleType::Right => OverlayCursor::SizeWE,
        HandleType::Inside => OverlayCursor::SizeAll,
        HandleType::None => OverlayCursor::Cross,
    }
}

#[cfg(windows)]
fn compute_overlay_cursor(st: &OverlayState, mx: i32, my: i32) -> OverlayCursor {
    if st.is_drawing {
        return if st.current_tool == ToolAction::Text {
            OverlayCursor::IBeam
        } else {
            OverlayCursor::Cross
        };
    }
    if st.active_handle != HandleType::None {
        return cursor_for_handle(st.active_handle);
    }
    if st.tb_pressed_idx.is_some() || is_in_toolbar_ui(st, mx, my) {
        return OverlayCursor::Arrow;
    }
    if st.state == SnippingState::Selected {
        return match st.current_tool {
            ToolAction::Text => {
                if st.selection.normalized().contains(mx, my) {
                    OverlayCursor::IBeam
                } else {
                    OverlayCursor::Arrow
                }
            }
            ToolAction::CharEdit => {
                if st.ocr_running {
                    OverlayCursor::Wait
                } else if st.hovered_char.is_some() {
                    OverlayCursor::IBeam
                } else {
                    OverlayCursor::Arrow
                }
            }
            ToolAction::None => cursor_for_handle(handle_at(st.selection, mx, my, st.scale)),
            _ => OverlayCursor::Cross,
        };
    }
    OverlayCursor::Cross
}

#[cfg(windows)]
fn set_overlay_cursor(cur: OverlayCursor) {
    use windows::Win32::UI::WindowsAndMessaging::{
        LoadCursorW, SetCursor, IDC_ARROW, IDC_CROSS, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW,
        IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDC_WAIT,
    };
    let id = match cur {
        OverlayCursor::Arrow => IDC_ARROW,
        OverlayCursor::Cross => IDC_CROSS,
        OverlayCursor::IBeam => IDC_IBEAM,
        OverlayCursor::Wait => IDC_WAIT,
        OverlayCursor::SizeAll => IDC_SIZEALL,
        OverlayCursor::SizeNWSE => IDC_SIZENWSE,
        OverlayCursor::SizeNESW => IDC_SIZENESW,
        OverlayCursor::SizeNS => IDC_SIZENS,
        OverlayCursor::SizeWE => IDC_SIZEWE,
    };
    unsafe {
        if let Ok(hcur) = LoadCursorW(None, id) {
            SetCursor(Some(hcur));
        }
    }
}

#[cfg(windows)]
unsafe extern "system" fn overlay_wnd_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::{COLORREF, LRESULT, POINT};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, EndPaint, GetStockObject, ScreenToClient, SetBkColor, SetTextColor, DC_BRUSH,
        HDC, PAINTSTRUCT,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetCursorPos, SetWindowTextW, WM_CAPTURECHANGED, WM_CTLCOLOREDIT,
        WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONDOWN, WM_SETCURSOR,
    };

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_CAPTURECHANGED => {
            let changed = OVERLAY.with(|c| {
                if let Ok(mut opt) = c.try_borrow_mut() {
                    if let Some(st) = opt.as_mut() {
                        let had = st.tb_pressed_idx.is_some()
                            || st.active_handle != HandleType::None
                            || st.is_drawing
                            || st.state == SnippingState::Selecting;
                        st.tb_pressed_idx = None;
                        st.active_handle = HandleType::None;
                        st.is_drawing = false;
                        st.pencil_pts.clear();
                        if st.state == SnippingState::Selecting {
                            st.state = SnippingState::Idle;
                            st.selection = RectI::default();
                        }
                        return had;
                    }
                }
                false
            });
            if changed {
                paint_overlay();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let taken = OVERLAY.with(|c| {
                let mut opt = c.borrow_mut();
                if opt.as_ref().is_some_and(|s| s.hwnd == hwnd) {
                    opt.take()
                } else {
                    None
                }
            });
            if let Some(mut st) = taken {
                OCR_GEN.fetch_add(1, Ordering::SeqCst);
                if let Some(hf) = st.text_edit_font.take() {
                    let _ = windows::Win32::Graphics::Gdi::DeleteObject(hf.into());
                }
                if let Some(hf) = st.char_edit_font.take() {
                    let _ = windows::Win32::Graphics::Gdi::DeleteObject(hf.into());
                }
                st.icon_cache.clear();
                st.bg_bmp = None;
                st.rt = None;
                drop(st);
                trim_working_set();
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == 1 {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(hwnd, &mut pt);
                let cur = OVERLAY.with(|c| {
                    c.try_borrow()
                        .ok()
                        .and_then(|opt| opt.as_ref().map(|s| compute_overlay_cursor(s, pt.x, pt.y)))
                        .unwrap_or(OverlayCursor::Cross)
                });
                set_overlay_cursor(cur);
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as _);
            let child = lparam.0;
            let color_opt = OVERLAY.with(|c| {
                let opt = c.try_borrow().ok()?;
                let st = opt.as_ref()?;
                if st.text_edit_hwnd.is_some_and(|h| h.0 as isize == child) {
                    Some(st.annot_color)
                } else if st.char_edit_hwnd.is_some_and(|h| h.0 as isize == child) {
                    Some(st.char_color)
                } else {
                    None
                }
            });
            if let Some(rgb) = color_opt {
                let r = (rgb >> 16) & 0xFF;
                let g = (rgb >> 8) & 0xFF;
                let b = rgb & 0xFF;
                let lum = (r * 299 + g * 587 + b * 114) / 1000;
                let bg = if lum > 200 {
                    COLORREF(0x001E1C1C)
                } else {
                    COLORREF(0x00FFFFFF)
                };
                SetTextColor(hdc, COLORREF(r | (g << 8) | (b << 16)));
                SetBkColor(hdc, bg);
                windows::Win32::Graphics::Gdi::SetDCBrushColor(hdc, bg);
                return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            paint_overlay();
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_OVERLAY_CHARS_READY => {
            let gen = wparam.0 as u64;
            let units_opt = {
                let mut guard = PENDING_CHARS.lock().unwrap_or_else(|e| e.into_inner());
                if guard
                    .as_ref()
                    .is_some_and(|(pg, _)| *pg == gen && OCR_GEN.load(Ordering::SeqCst) == gen)
                {
                    guard.take().map(|(_, u)| u)
                } else {
                    None
                }
            };
            if let Some(units) = units_opt {
                OVERLAY.with(|c| {
                    if let Ok(mut opt) = c.try_borrow_mut() {
                        if let Some(st) = opt.as_mut() {
                            st.ocr_running = false;
                            st.char_units = units;
                        }
                    }
                });
                paint_overlay();
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let action = OVERLAY.with(|c| {
                let opt = c.borrow();
                let Some(st) = opt.as_ref() else { return 0 };
                if st.text_edit_hwnd.is_some() {
                    1
                } else if st.char_edit_hwnd.is_some() {
                    2
                } else if st.state == SnippingState::Selected && st.current_tool != ToolAction::None
                {
                    3
                } else if st.state == SnippingState::Selected {
                    4
                } else {
                    5
                }
            });
            match action {
                1 => {
                    cancel_text_editor();
                    paint_overlay();
                }
                2 => {
                    cancel_char_editor();
                    paint_overlay();
                }
                3 => {
                    OVERLAY.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.current_tool = ToolAction::None;
                            st.is_drawing = false;
                            st.pencil_pts.clear();
                        }
                    });
                    let cur = OVERLAY.with(|c| {
                        c.borrow()
                            .as_ref()
                            .map(|s| compute_overlay_cursor(s, mx, my))
                            .unwrap_or(OverlayCursor::Cross)
                    });
                    set_overlay_cursor(cur);
                    paint_overlay();
                }
                4 => {
                    let handles = OVERLAY.with(|c| {
                        let mut opt = c.borrow_mut();
                        let st = opt.as_mut()?;
                        st.state = SnippingState::Idle;
                        st.selection = RectI::default();
                        st.resize_anchor = RectI::default();
                        st.annot_mgr.clear();
                        st.current_tool = ToolAction::None;
                        st.is_drawing = false;
                        st.pencil_pts.clear();
                        st.tb_hover_idx = None;
                        st.tb_pressed_idx = None;
                        st.tb_hover_color_idx = None;
                        st.tb_hover_custom_color = false;
                        st.tb_hover_stroke_idx = None;
                        if st.smart_enabled {
                            st.smart_candidates = st.snapper.find_candidates_at(mx, my);
                            st.candidate_idx = 0;
                        }
                        Some(reset_char_state(st))
                    });
                    if let Some((eh, hf)) = handles {
                        destroy_editor_handles(eh, hf);
                    }
                    set_overlay_cursor(OverlayCursor::Cross);
                    paint_overlay();
                }
                _ => close_overlay(),
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let should_confirm = OVERLAY.with(|c| {
                let opt = c.borrow();
                let Some(st) = opt.as_ref() else { return false };
                st.state == SnippingState::Selected
                    && st.current_tool == ToolAction::None
                    && !is_in_toolbar_ui(st, mx, my)
                    && st.selection.normalized().contains(mx, my)
            });
            if should_confirm {
                trigger_action(TbAction::Confirm);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;

            // Check char bar buttons first
            let char_btn = OVERLAY.with(|c| {
                let opt = c.borrow();
                let st = opt.as_ref()?;
                if st.editing_char.is_some() {
                    for &(id, _, r) in &st.char_bar_btns {
                        if r.contains(mx, my) {
                            return Some(id);
                        }
                    }
                }
                None
            });
            if let Some(id) = char_btn {
                match id {
                    1 => {
                        OVERLAY.with(|c| {
                            if let Some(st) = c.borrow_mut().as_mut() {
                                st.char_font_family = match st.char_font_family.as_str() {
                                    "Microsoft YaHei" => "SimSun".into(),
                                    "SimSun" => "Consolas".into(),
                                    _ => "Microsoft YaHei".into(),
                                };
                            }
                        });
                        refresh_char_editor_font_outside_borrow();
                    }
                    2 => {
                        OVERLAY.with(|c| {
                            if let Some(st) = c.borrow_mut().as_mut() {
                                st.char_bold = !st.char_bold;
                            }
                        });
                        refresh_char_editor_font_outside_borrow();
                    }
                    3 => {
                        OVERLAY.with(|c| {
                            if let Some(st) = c.borrow_mut().as_mut() {
                                st.char_font_size = (st.char_font_size - 1.0).max(8.0);
                            }
                        });
                        refresh_char_editor_font_outside_borrow();
                    }
                    4 => {
                        OVERLAY.with(|c| {
                            if let Some(st) = c.borrow_mut().as_mut() {
                                st.char_font_size = (st.char_font_size + 1.0).min(72.0);
                            }
                        });
                        refresh_char_editor_font_outside_borrow();
                    }
                    5 => {
                        let cur = OVERLAY.with(|c| {
                            c.borrow()
                                .as_ref()
                                .map(|s| s.char_color)
                                .unwrap_or(0x141414)
                        });
                        if let Some(nc) = pick_custom_color(Some(hwnd), cur) {
                            OVERLAY.with(|c| {
                                if let Some(st) = c.borrow_mut().as_mut() {
                                    st.char_color = nc;
                                    if let Some(eh) = st.char_edit_hwnd {
                                        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(
                                            Some(eh),
                                            None,
                                            true,
                                        );
                                    }
                                }
                            });
                        }
                    }
                    6 => {
                        OVERLAY.with(|c| {
                            if let Some(st) = c.borrow().as_ref() {
                                if let Some(eh) = st.char_edit_hwnd {
                                    let _ = SetWindowTextW(eh, windows::core::PCWSTR::null());
                                }
                            }
                        });
                        commit_char_editor();
                    }
                    7 => commit_char_editor(),
                    8 => cancel_char_editor(),
                    _ => {}
                }
                paint_overlay();
                return LRESULT(0);
            }

            // Check toolbar clicks
            enum Hit {
                Btn(usize),
                Color(u32),
                CustomColor,
                Stroke(f32, f32),
                None,
            }
            let hit = OVERLAY.with(|c| {
                let mut opt = c.borrow_mut();
                let Some(st) = opt.as_mut() else {
                    return Hit::None;
                };
                st.copy_failed = false;
                if st.state == SnippingState::Selected {
                    for (i, b) in st.tb_buttons.iter().enumerate() {
                        if b.rect.contains(mx, my) {
                            return Hit::Btn(i);
                        }
                    }
                    for &(col, cr) in &st.tb_color_rects {
                        if cr.contains(mx, my) {
                            return Hit::Color(col);
                        }
                    }
                    if !st.tb_custom_color_rect.is_empty()
                        && st.tb_custom_color_rect.contains(mx, my)
                    {
                        return Hit::CustomColor;
                    }
                    for &(sw, fs, _, sr) in &st.tb_stroke_rects {
                        if sr.contains(mx, my) {
                            return Hit::Stroke(sw, fs);
                        }
                    }
                }
                Hit::None
            });
            match hit {
                Hit::Btn(idx) => {
                    OVERLAY.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.tb_pressed_idx = Some(idx);
                            st.tb_hover_idx = Some(idx);
                        }
                    });
                    SetCapture(hwnd);
                    paint_overlay();
                    return LRESULT(0);
                }
                Hit::Color(col) => {
                    OVERLAY.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.annot_color = col;
                        }
                    });
                    paint_overlay();
                    return LRESULT(0);
                }
                Hit::CustomColor => {
                    let cur = OVERLAY.with(|c| {
                        c.borrow()
                            .as_ref()
                            .map(|s| s.annot_color)
                            .unwrap_or(0xEB1E1E)
                    });
                    if let Some(nc) = pick_custom_color(Some(hwnd), cur) {
                        OVERLAY.with(|c| {
                            if let Some(st) = c.borrow_mut().as_mut() {
                                st.annot_color = nc;
                            }
                        });
                    }
                    paint_overlay();
                    return LRESULT(0);
                }
                Hit::Stroke(sw, fs) => {
                    OVERLAY.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.annot_stroke = sw;
                            st.annot_font_size = fs;
                        }
                    });
                    paint_overlay();
                    return LRESULT(0);
                }
                Hit::None => {
                    let in_tb = OVERLAY.with(|c| {
                        c.borrow()
                            .as_ref()
                            .is_some_and(|s| is_in_toolbar_ui(s, mx, my))
                    });
                    if in_tb {
                        return LRESULT(0);
                    }
                }
            }

            // Otherwise handle selection / annotation press
            enum PostPress {
                Text(i32, i32),
                Char(usize),
                Capture(
                    Option<(
                        Option<windows::Win32::Foundation::HWND>,
                        Option<windows::Win32::Graphics::Gdi::HFONT>,
                    )>,
                ),
                None,
            }
            let post = OVERLAY.with(|c| {
                let mut opt = c.borrow_mut();
                let Some(st) = opt.as_mut() else {
                    return PostPress::None;
                };
                st.cursor_pos = (mx, my);
                match st.state {
                    SnippingState::Idle => {
                        st.state = SnippingState::Selecting;
                        st.drag_start = (mx, my);
                        st.selection = RectI::new(mx, my, 0, 0);
                        PostPress::Capture(Some(reset_char_state(st)))
                    }
                    SnippingState::Selected => {
                        if st.current_tool == ToolAction::Text {
                            return PostPress::Text(mx, my);
                        }
                        if st.current_tool == ToolAction::CharEdit {
                            if let Some(ci) = find_char_unit_at(&st.char_units, mx, my, 4) {
                                return PostPress::Char(ci);
                            }
                            return PostPress::None;
                        }
                        if st.current_tool != ToolAction::None {
                            st.is_drawing = true;
                            st.annot_start = (mx, my);
                            st.annot_curr = (mx, my);
                            if st.current_tool == ToolAction::Pencil {
                                st.pencil_pts = vec![(mx as f32, my as f32)];
                            }
                            return PostPress::Capture(None);
                        }
                        let h = handle_at(st.selection, mx, my, st.scale);
                        if h != HandleType::None {
                            st.active_handle = h;
                            let n = st.selection.normalized();
                            st.resize_anchor = n;
                            st.move_offset = (mx - n.x, my - n.y);
                            return PostPress::Capture(None);
                        }
                        st.state = SnippingState::Selecting;
                        st.drag_start = (mx, my);
                        st.selection = RectI::new(mx, my, 0, 0);
                        st.resize_anchor = RectI::default();
                        PostPress::Capture(Some(reset_char_state(st)))
                    }
                    SnippingState::Selecting => PostPress::None,
                }
            });
            match post {
                PostPress::Text(x, y) => open_text_editor(x, y),
                PostPress::Char(ci) => open_char_editor(ci),
                PostPress::Capture(handles) => {
                    if let Some((eh, hf)) = handles {
                        destroy_editor_handles(eh, hf);
                    }
                    SetCapture(hwnd);
                }
                PostPress::None => {}
            }
            paint_overlay();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut redraw = true;
            let cur = OVERLAY.with(|c| {
                let mut opt = c.borrow_mut();
                let Some(st) = opt.as_mut() else {
                    return OverlayCursor::Cross;
                };
                st.cursor_pos = (mx, my);
                match st.state {
                    SnippingState::Idle => {
                        if st.smart_enabled {
                            st.smart_candidates = st.snapper.find_candidates_at(mx, my);
                            st.candidate_idx = 0;
                        }
                    }
                    SnippingState::Selecting => {
                        st.selection = RectI::new(
                            st.drag_start.0,
                            st.drag_start.1,
                            mx - st.drag_start.0,
                            my - st.drag_start.1,
                        );
                    }
                    SnippingState::Selected => {
                        if st.tb_pressed_idx.is_some() {
                            st.tb_hover_idx =
                                st.tb_buttons.iter().position(|b| b.rect.contains(mx, my));
                        } else if st.is_drawing {
                            st.annot_curr = (mx, my);
                            if st.current_tool == ToolAction::Pencil {
                                let (fx, fy) = (mx as f32, my as f32);
                                let push = match st.pencil_pts.last() {
                                    Some(&(lx, ly)) => {
                                        (fx - lx) * (fx - lx) + (fy - ly) * (fy - ly) >= 2.25
                                    }
                                    None => true,
                                };
                                if push {
                                    st.pencil_pts.push((fx, fy));
                                }
                            }
                        } else if st.active_handle != HandleType::None {
                            let max_w = st.snapshot.width as i32;
                            let max_h = st.snapshot.height as i32;
                            let cx = mx.clamp(0, max_w);
                            let cy = my.clamp(0, max_h);
                            let a = st.resize_anchor;
                            let n = match st.active_handle {
                                HandleType::TopLeft => {
                                    RectI::new(cx, cy, a.right() - cx, a.bottom() - cy)
                                }
                                HandleType::Top => RectI::new(a.x, cy, a.w, a.bottom() - cy),
                                HandleType::TopRight => {
                                    RectI::new(a.x, cy, cx - a.x, a.bottom() - cy)
                                }
                                HandleType::Right => RectI::new(a.x, a.y, cx - a.x, a.h),
                                HandleType::BottomRight => RectI::new(a.x, a.y, cx - a.x, cy - a.y),
                                HandleType::Bottom => RectI::new(a.x, a.y, a.w, cy - a.y),
                                HandleType::BottomLeft => {
                                    RectI::new(cx, a.y, a.right() - cx, cy - a.y)
                                }
                                HandleType::Left => RectI::new(cx, a.y, a.right() - cx, a.h),
                                HandleType::Inside => RectI::new(
                                    (mx - st.move_offset.0).clamp(0, (max_w - a.w).max(0)),
                                    (my - st.move_offset.1).clamp(0, (max_h - a.h).max(0)),
                                    a.w,
                                    a.h,
                                ),
                                HandleType::None => a,
                            };
                            st.selection = n;
                        } else {
                            let hover = |s: &OverlayState| {
                                (
                                    s.tb_hover_idx,
                                    s.tb_hover_color_idx,
                                    s.tb_hover_custom_color,
                                    s.tb_hover_stroke_idx,
                                    s.char_bar_hover_id,
                                    s.hovered_char,
                                )
                            };
                            let previous = hover(st);
                            st.tb_hover_idx =
                                st.tb_buttons.iter().position(|b| b.rect.contains(mx, my));
                            st.tb_hover_color_idx = st
                                .tb_color_rects
                                .iter()
                                .position(|(_, r)| r.contains(mx, my));
                            st.tb_hover_custom_color = !st.tb_custom_color_rect.is_empty()
                                && st.tb_custom_color_rect.contains(mx, my);
                            st.tb_hover_stroke_idx = st
                                .tb_stroke_rects
                                .iter()
                                .position(|(_, _, _, r)| r.contains(mx, my));
                            st.char_bar_hover_id = if st.editing_char.is_some() {
                                st.char_bar_btns
                                    .iter()
                                    .find(|(_, _, r)| r.contains(mx, my))
                                    .map(|&(id, _, _)| id)
                            } else {
                                None
                            };
                            if st.current_tool == ToolAction::CharEdit
                                && !is_in_toolbar_ui(st, mx, my)
                            {
                                st.hovered_char = find_char_unit_at(&st.char_units, mx, my, 4);
                            } else {
                                st.hovered_char = None;
                            }
                            // Ctrl+A on multiple displays positions the toolbar on the cursor's monitor.
                            let full = RectI::new(
                                0,
                                0,
                                st.snapshot.width as i32,
                                st.snapshot.height as i32,
                            );
                            let changed = previous != hover(st);
                            if changed {
                                st.copy_failed = false;
                            }
                            redraw = changed
                                || st.rt.is_none()
                                || st.bg_bmp.is_none()
                                || st.text_edit_hwnd.is_some()
                                || st.char_edit_hwnd.is_some()
                                || (st.monitors.len() > 1
                                    && (st.selection == full || st.selection.is_empty()));
                        }
                    }
                }
                compute_overlay_cursor(st, mx, my)
            });
            set_overlay_cursor(cur);
            if redraw {
                paint_overlay();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let tb_action = OVERLAY.with(|c| {
                let mut opt = c.borrow_mut();
                let st = opt.as_mut()?;
                let pi = st.tb_pressed_idx.take()?;
                let hit = st
                    .tb_buttons
                    .get(pi)
                    .filter(|b| b.rect.contains(mx, my))
                    .map(|b| b.action);
                Some(hit)
            });
            if let Some(maybe_act) = tb_action {
                let _ = ReleaseCapture();
                if let Some(act) = maybe_act {
                    trigger_action(act);
                } else {
                    paint_overlay();
                }
                return LRESULT(0);
            }
            let char_handles = OVERLAY.with(|c| {
                let mut opt = c.borrow_mut();
                let st = opt.as_mut()?;
                let full = RectI::new(0, 0, st.snapshot.width as i32, st.snapshot.height as i32);
                if st.state == SnippingState::Selecting {
                    let norm = st.selection.normalized().intersected(full);
                    if norm.w < 6 && norm.h < 6 {
                        if st.smart_enabled {
                            if let Some(&cand) = st.smart_candidates.get(st.candidate_idx) {
                                let clamped = cand.normalized().intersected(full);
                                if !clamped.is_empty() {
                                    st.selection = clamped;
                                    st.state = SnippingState::Selected;
                                } else {
                                    st.state = SnippingState::Idle;
                                }
                            } else {
                                st.state = SnippingState::Idle;
                            }
                        } else {
                            st.state = SnippingState::Idle;
                        }
                    } else {
                        st.selection = norm;
                        st.state = SnippingState::Selected;
                    }
                    None
                } else if st.is_drawing {
                    st.is_drawing = false;
                    let r = RectI::new(
                        st.annot_start.0,
                        st.annot_start.1,
                        mx - st.annot_start.0,
                        my - st.annot_start.1,
                    )
                    .normalized();
                    match st.current_tool {
                        ToolAction::Rect if r.w >= 2 || r.h >= 2 => {
                            st.annot_mgr.push(Annotation::Rect {
                                rect: r,
                                color: st.annot_color,
                                width: st.annot_stroke,
                            });
                        }
                        ToolAction::Arrow => {
                            st.annot_mgr.push(Annotation::Arrow {
                                start: (st.annot_start.0 as f32, st.annot_start.1 as f32),
                                end: (mx as f32, my as f32),
                                color: st.annot_color,
                                width: st.annot_stroke,
                            });
                        }
                        ToolAction::Pencil if st.pencil_pts.len() >= 2 => {
                            let pts = std::mem::take(&mut st.pencil_pts);
                            st.annot_mgr.push(Annotation::Pencil {
                                points: pts,
                                color: st.annot_color,
                                width: st.annot_stroke,
                            });
                        }
                        ToolAction::Mosaic if r.w >= 2 && r.h >= 2 => {
                            if let Some((vr, patch, pw, ph)) = build_mosaic_patch(
                                &st.snapshot.bgra,
                                st.snapshot.width,
                                st.snapshot.height,
                                r,
                                10,
                            ) {
                                st.annot_mgr.push(Annotation::Mosaic {
                                    rect: vr,
                                    patch_bgra: patch,
                                    width: pw,
                                    height: ph,
                                });
                            }
                        }
                        _ => {}
                    }
                    None
                } else if st.active_handle != HandleType::None {
                    let norm = st.selection.normalized().intersected(full);
                    let changed = norm != st.resize_anchor;
                    if !norm.is_empty() {
                        st.selection = norm;
                    } else {
                        st.state = SnippingState::Idle;
                        st.selection = RectI::default();
                    }
                    st.active_handle = HandleType::None;
                    if changed {
                        Some(reset_char_state(st))
                    } else {
                        None
                    }
                } else {
                    None
                }
            });
            let _ = ReleaseCapture();
            if let Some((eh, hf)) = char_handles {
                destroy_editor_handles(eh, hf);
            }
            paint_overlay();
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            let mods = current_mods();
            let hk = OVERLAY.with(|c| c.borrow().as_ref().map(|s| s.cfg.hotkeys.clone()));
            let Some(hk) = hk else { return LRESULT(0) };

            if matches_hotkey(vk, mods, &hk.snipping_cancel) || vk == 0x1B {
                trigger_action(TbAction::Cancel);
            } else if matches_hotkey(vk, mods, &hk.snipping_undo)
                || (mods == MOD_CONTROL && vk == b'Z' as u32)
            {
                trigger_action(TbAction::Undo);
            } else if matches_hotkey(vk, mods, &hk.snipping_pin) || vk == 0x72 {
                trigger_action(TbAction::Pin);
            } else if matches_hotkey(vk, mods, &hk.snipping_confirm) || vk == 0x0D {
                trigger_action(TbAction::Confirm);
            } else if matches_hotkey(vk, mods, &hk.snipping_save)
                || (mods == MOD_CONTROL && vk == b'S' as u32)
            {
                trigger_action(TbAction::Save);
            } else if matches_hotkey(vk, mods, &hk.snipping_ocr)
                || (mods == MOD_CONTROL && vk == b'O' as u32)
                || (mods == 0 && vk == b'O' as u32)
            {
                trigger_action(TbAction::Ocr);
            } else if matches_hotkey(vk, mods, &hk.snipping_select_all)
                || (mods == MOD_CONTROL && vk == b'A' as u32)
            {
                let handles = OVERLAY.with(|c| {
                    let mut opt = c.borrow_mut();
                    let st = opt.as_mut()?;
                    st.selection =
                        RectI::new(0, 0, st.snapshot.width as i32, st.snapshot.height as i32);
                    st.state = SnippingState::Selected;
                    st.active_handle = HandleType::None;
                    st.resize_anchor = st.selection;
                    Some(reset_char_state(st))
                });
                if let Some((eh, hf)) = handles {
                    destroy_editor_handles(eh, hf);
                }
                paint_overlay();
            } else if vk == b'C' as u32 && mods == 0 {
                let rgb_opt = OVERLAY.with(|c| {
                    let opt = c.borrow();
                    let st = opt.as_ref()?;
                    if st.state == SnippingState::Idle || st.state == SnippingState::Selecting {
                        Some(st.snapshot.pixel_rgb(st.cursor_pos.0, st.cursor_pos.1))
                    } else {
                        None
                    }
                });
                if let Some(rgb) = rgb_opt {
                    let hex = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                    let _ = set_clipboard_text(&hex);
                }
            } else if vk == 0x09 {
                OVERLAY.with(|c| {
                    if let Some(st) = c.borrow_mut().as_mut() {
                        if st.state == SnippingState::Idle && !st.smart_candidates.is_empty() {
                            let len = st.smart_candidates.len();
                            if mods & MOD_SHIFT != 0 {
                                st.candidate_idx = (st.candidate_idx + len - 1) % len;
                            } else {
                                st.candidate_idx = (st.candidate_idx + 1) % len;
                            }
                        }
                    }
                });
                paint_overlay();
            } else {
                let selected = OVERLAY.with(|c| {
                    c.borrow()
                        .as_ref()
                        .is_some_and(|s| s.state == SnippingState::Selected)
                });
                if selected {
                    if matches_hotkey(vk, mods, &hk.tool_rect) {
                        trigger_action(TbAction::Tool(ToolAction::Rect));
                    } else if matches_hotkey(vk, mods, &hk.tool_arrow) {
                        trigger_action(TbAction::Tool(ToolAction::Arrow));
                    } else if matches_hotkey(vk, mods, &hk.tool_pencil) {
                        trigger_action(TbAction::Tool(ToolAction::Pencil));
                    } else if matches_hotkey(vk, mods, &hk.tool_text) {
                        trigger_action(TbAction::Tool(ToolAction::Text));
                    } else if matches_hotkey(vk, mods, &hk.tool_mosaic) {
                        trigger_action(TbAction::Tool(ToolAction::Mosaic));
                    } else if matches_hotkey(vk, mods, &hk.tool_char_edit) {
                        trigger_action(TbAction::Tool(ToolAction::CharEdit));
                    }
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
