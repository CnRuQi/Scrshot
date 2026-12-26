use super::smart_snapper::RectI;

#[derive(Debug, Clone)]
pub struct MonitorInfo {
    pub name: String,
    pub physical_rect: RectI,
    pub work_rect: RectI,
    pub dpi: u32,
    pub is_primary: bool,
}

impl MonitorInfo {
    pub fn scale(&self) -> f64 {
        (self.dpi as f64 / 96.0).max(1.0)
    }
}

#[derive(Debug, Clone, Default)]
pub struct ScreenSnapshot {
    pub physical_rect: RectI,
    pub width: usize,
    pub height: usize,
    /// Premultiplied BGRA pixels with alpha forced to 255.
    pub bgra: Vec<u8>,
}

impl ScreenSnapshot {
    pub fn is_valid(&self) -> bool {
        self.width > 0
            && self.height > 0
            && self
                .width
                .checked_mul(self.height)
                .and_then(|n| n.checked_mul(4))
                .is_some_and(|need| self.bgra.len() == need)
    }

    pub fn crop(&self, rel_rect: RectI) -> ScreenSnapshot {
        if !self.is_valid() {
            return ScreenSnapshot::default();
        }
        let max_w = self.width.min(i32::MAX as usize) as i32;
        let max_h = self.height.min(i32::MAX as usize) as i32;
        let valid = rel_rect.intersected(RectI::new(0, 0, max_w, max_h));
        if valid.is_empty() {
            return ScreenSnapshot::default();
        }
        let cw = valid.w as usize;
        let ch = valid.h as usize;
        let Some(out_bytes) = cw.checked_mul(ch).and_then(|n| n.checked_mul(4)) else {
            return ScreenSnapshot::default();
        };
        let mut out = Vec::new();
        if out.try_reserve_exact(out_bytes).is_err() {
            return ScreenSnapshot::default();
        }
        out.resize(out_bytes, 0);
        let src_stride = self.width * 4;
        let dst_stride = cw * 4;
        for y in 0..ch {
            let src_off = (valid.y as usize + y) * src_stride + valid.x as usize * 4;
            let dst_off = y * dst_stride;
            out[dst_off..dst_off + dst_stride]
                .copy_from_slice(&self.bgra[src_off..src_off + dst_stride]);
        }
        ScreenSnapshot {
            physical_rect: RectI::new(
                self.physical_rect.x.saturating_add(valid.x),
                self.physical_rect.y.saturating_add(valid.y),
                valid.w,
                valid.h,
            ),
            width: cw,
            height: ch,
            bgra: out,
        }
    }

    pub fn pixel_rgb(&self, x: i32, y: i32) -> [u8; 3] {
        if !self.is_valid()
            || x < 0
            || y < 0
            || x as usize >= self.width
            || y as usize >= self.height
        {
            return [0, 0, 0];
        }
        let Some(i) = (y as usize)
            .checked_mul(self.width)
            .and_then(|n| n.checked_add(x as usize))
            .and_then(|n| n.checked_mul(4))
        else {
            return [0, 0, 0];
        };
        if i + 2 >= self.bgra.len() {
            return [0, 0, 0];
        }
        [self.bgra[i + 2], self.bgra[i + 1], self.bgra[i]]
    }
}

#[cfg(windows)]
pub fn physical_virtual_geometry() -> RectI {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        RectI::new(x, y, w, h)
    }
}

#[cfg(windows)]
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

    unsafe extern "system" fn enum_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        _lprect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let list = &mut *(lparam.0 as *mut Vec<MonitorInfo>);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, (&mut mi.monitorInfo) as *mut _).as_bool() {
            let r = mi.monitorInfo.rcMonitor;
            let wr = mi.monitorInfo.rcWork;
            let mut dpi_x = 96u32;
            let mut dpi_y = 96u32;
            let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
            let name_len = mi
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(mi.szDevice.len());
            let name = String::from_utf16_lossy(&mi.szDevice[..name_len]);
            list.push(MonitorInfo {
                name,
                physical_rect: RectI::new(r.left, r.top, r.right - r.left, r.bottom - r.top),
                work_rect: RectI::new(wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top),
                dpi: if dpi_x > 0 { dpi_x } else { 96 },
                is_primary: (mi.monitorInfo.dwFlags & 1) != 0,
            });
        }
        BOOL(1)
    }

    let mut list: Vec<MonitorInfo> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_proc),
            LPARAM(&mut list as *mut _ as isize),
        );
    }
    list
}

pub fn monitor_at_rect(target: RectI) -> Option<MonitorInfo> {
    let mons = enumerate_monitors();
    if mons.is_empty() {
        return None;
    }
    let mut best: Option<(i64, MonitorInfo)> = None;
    for m in &mons {
        let ov = m.physical_rect.intersected(target);
        let area = ov.area();
        if area > 0 && best.as_ref().is_none_or(|(ba, _)| area > *ba) {
            best = Some((area, m.clone()));
        }
    }
    if let Some((_, m)) = best {
        return Some(m);
    }
    let (cx, cy) = target.center();
    mons.into_iter().min_by_key(|m| {
        let dx = (m.physical_rect.x - cx)
            .max(cx - m.physical_rect.right())
            .max(0) as i64;
        let dy = (m.physical_rect.y - cy)
            .max(cy - m.physical_rect.bottom())
            .max(0) as i64;
        dx * dx + dy * dy
    })
}

#[cfg(windows)]
pub fn capture_rect_physical(rect: RectI) -> ScreenSnapshot {
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HBITMAP,
        HDC, HGDIOBJ, SRCCOPY,
    };

    const MAX_CAPTURE_BYTES: usize = 512 * 1024 * 1024;
    if rect.is_empty() {
        return ScreenSnapshot::default();
    }
    let w = rect.w as usize;
    let h = rect.h as usize;
    let Some(byte_len) = w.checked_mul(h).and_then(|n| n.checked_mul(4)) else {
        return ScreenSnapshot::default();
    };
    if byte_len == 0 || byte_len > MAX_CAPTURE_BYTES {
        return ScreenSnapshot::default();
    }

    struct ScreenDcGuard(HDC);
    impl Drop for ScreenDcGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    ReleaseDC(None, self.0);
                }
            }
        }
    }
    struct MemDcGuard(HDC);
    impl Drop for MemDcGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = DeleteDC(self.0);
                }
            }
        }
    }
    struct DibGuard {
        mem_dc: HDC,
        hbm: HBITMAP,
        old_obj: HGDIOBJ,
    }
    impl Drop for DibGuard {
        fn drop(&mut self) {
            unsafe {
                if !self.old_obj.is_invalid() {
                    let _ = SelectObject(self.mem_dc, self.old_obj);
                }
                if !self.hbm.is_invalid() {
                    let _ = DeleteObject(self.hbm.into());
                }
            }
        }
    }

    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return ScreenSnapshot::default();
        }
        let _screen_guard = ScreenDcGuard(screen_dc);

        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            return ScreenSnapshot::default();
        }
        let _mem_guard = MemDcGuard(mem_dc);

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: rect.w,
                biHeight: -rect.h, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(hbm) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
        else {
            return ScreenSnapshot::default();
        };
        if hbm.is_invalid() || bits_ptr.is_null() {
            if !hbm.is_invalid() {
                let _ = DeleteObject(hbm.into());
            }
            return ScreenSnapshot::default();
        }

        let old_obj = SelectObject(mem_dc, hbm.into());
        let _dib_guard = DibGuard {
            mem_dc,
            hbm,
            old_obj,
        };
        if old_obj.is_invalid() {
            return ScreenSnapshot::default();
        }

        let ok = BitBlt(
            mem_dc,
            0,
            0,
            rect.w,
            rect.h,
            Some(screen_dc),
            rect.x,
            rect.y,
            SRCCOPY | CAPTUREBLT,
        )
        .is_ok();
        if !ok {
            return ScreenSnapshot::default();
        }
        let _ = windows::Win32::Graphics::Gdi::GdiFlush();

        let mut bgra = Vec::new();
        if bgra.try_reserve_exact(byte_len).is_err() {
            return ScreenSnapshot::default();
        }
        let src = std::slice::from_raw_parts(bits_ptr.cast::<u8>(), byte_len);
        bgra.extend_from_slice(src);
        // Force opaque alpha = 255 to avoid transparent holes from layered windows
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }

        ScreenSnapshot {
            physical_rect: rect,
            width: w,
            height: h,
            bgra,
        }
    }
}

#[cfg(windows)]
pub fn capture_virtual_screen() -> ScreenSnapshot {
    let rect = physical_virtual_geometry();
    capture_rect_physical(rect)
}

#[cfg(windows)]
pub fn cursor_pos_physical() -> (i32, i32) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

#[cfg(windows)]
pub fn trim_working_set() {
    use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}
