#[cfg(windows)]
const MAX_CLIPBOARD_PIXELS: usize = 100_000_000;

#[cfg(windows)]
fn open_clipboard_with_retry() -> bool {
    use windows::Win32::System::DataExchange::OpenClipboard;
    for attempt in 0..5 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            return true;
        }
        if attempt < 4 {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }
    false
}

#[cfg(windows)]
struct ClipboardGuard;

#[cfg(windows)]
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        use windows::Win32::System::DataExchange::CloseClipboard;
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

#[cfg(windows)]
pub fn set_clipboard_text(text: &str) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let Some(bytes) = wide.len().checked_mul(std::mem::size_of::<u16>()) else {
        return false;
    };

    unsafe {
        if !open_clipboard_with_retry() {
            return false;
        }
        let _clip = ClipboardGuard;
        if EmptyClipboard().is_err() {
            return false;
        }
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) else {
            return false;
        };
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr().cast::<u8>(), ptr.cast::<u8>(), bytes);
        let _ = GlobalUnlock(hmem);
        if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0))).is_ok() {
            true
        } else {
            let _ = GlobalFree(Some(hmem));
            false
        }
    }
}

#[cfg(windows)]
pub fn set_clipboard_bgra(bgra: &[u8], width: usize, height: usize) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB};
    use windows::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    const CF_DIB: u32 = 8;
    if width == 0
        || height == 0
        || width > i32::MAX as usize
        || height > i32::MAX as usize
    {
        return false;
    }
    let Some(pixels) = width.checked_mul(height) else {
        return false;
    };
    if pixels > MAX_CLIPBOARD_PIXELS {
        return false;
    }
    let Some(img_bytes) = pixels.checked_mul(4) else {
        return false;
    };
    if img_bytes > u32::MAX as usize || bgra.len() < img_bytes {
        return false;
    }

    let hdr_size = std::mem::size_of::<BITMAPINFOHEADER>();
    let Some(total) = hdr_size.checked_add(img_bytes) else {
        return false;
    };

    unsafe {
        if !open_clipboard_with_retry() {
            return false;
        }
        let _clip = ClipboardGuard;
        if EmptyClipboard().is_err() {
            return false;
        }
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, total) else {
            return false;
        };
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }

        // Write bottom-up BI_RGB DIB for maximum compatibility across Win32/Office/WeChat/Chrome.
        let header_bu = BITMAPINFOHEADER {
            biSize: hdr_size as u32,
            biWidth: width as i32,
            biHeight: height as i32,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: img_bytes as u32,
            ..Default::default()
        };
        std::ptr::copy_nonoverlapping(
            (&header_bu as *const BITMAPINFOHEADER).cast::<u8>(),
            ptr.cast::<u8>(),
            hdr_size,
        );
        let dst = ptr.cast::<u8>().add(hdr_size);
        let stride = width * 4;
        for y in 0..height {
            let src_row = (height - 1 - y) * stride;
            let dst_row = y * stride;
            std::ptr::copy_nonoverlapping(bgra.as_ptr().add(src_row), dst.add(dst_row), stride);
        }

        let _ = GlobalUnlock(hmem);
        if SetClipboardData(CF_DIB, Some(HANDLE(hmem.0))).is_ok() {
            true
        } else {
            let _ = GlobalFree(Some(hmem));
            false
        }
    }
}

#[cfg(windows)]
pub fn get_clipboard_bgra() -> Option<(Vec<u8>, usize, usize)> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_BITFIELDS, BI_RGB};
    use windows::Win32::System::DataExchange::GetClipboardData;
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    const CF_DIB: u32 = 8;
    unsafe {
        if !open_clipboard_with_retry() {
            return None;
        }
        let _clip = ClipboardGuard;
        let Ok(handle) = GetClipboardData(CF_DIB) else {
            return None;
        };
        let hmem = HGLOBAL(handle.0);
        let size = GlobalSize(hmem);
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            return None;
        }
        struct LockGuard(HGLOBAL);
        impl Drop for LockGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = GlobalUnlock(self.0);
                }
            }
        }
        let _lock = LockGuard(hmem);

        let min_hdr = std::mem::size_of::<BITMAPINFOHEADER>();
        if size < min_hdr {
            return None;
        }

        let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), size);
        let hdr = std::ptr::read_unaligned(bytes.as_ptr().cast::<BITMAPINFOHEADER>());
        let hdr_size = hdr.biSize as usize;
        if hdr_size < min_hdr || hdr_size > bytes.len() {
            return None;
        }
        if hdr.biWidth <= 0 || hdr.biHeight == 0 || hdr.biHeight == i32::MIN {
            return None;
        }

        let w = hdr.biWidth as usize;
        let h = hdr.biHeight.unsigned_abs() as usize;
        let pixels = w.checked_mul(h)?;
        if pixels == 0 || pixels > MAX_CLIPBOARD_PIXELS {
            return None;
        }
        let out_bytes = pixels.checked_mul(4)?;

        let top_down = hdr.biHeight < 0;
        let bpp = hdr.biBitCount;
        let extra_masks = if hdr.biCompression == BI_BITFIELDS.0 && hdr_size == min_hdr {
            12usize
        } else {
            0usize
        };
        let palette_bytes = (hdr.biClrUsed as usize).checked_mul(4)?;
        let offset = hdr_size
            .checked_add(extra_masks)?
            .checked_add(palette_bytes)?;

        if bpp == 32 && (hdr.biCompression == BI_RGB.0 || hdr.biCompression == BI_BITFIELDS.0) {
            let needed = offset.checked_add(out_bytes)?;
            if needed > bytes.len() {
                return None;
            }
            let mut out = Vec::new();
            out.try_reserve_exact(out_bytes).ok()?;
            out.resize(out_bytes, 255);
            let stride = w * 4;
            for y in 0..h {
                let sy = if top_down { y } else { h - 1 - y };
                let s_off = offset + sy * stride;
                let d_off = y * stride;
                out[d_off..d_off + stride].copy_from_slice(&bytes[s_off..s_off + stride]);
                for px in out[d_off..d_off + stride].as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            }
            Some((out, w, h))
        } else if bpp == 24 && hdr.biCompression == BI_RGB.0 {
            let src_stride = w.checked_mul(3)?.div_ceil(4).checked_mul(4)?;
            let src_bytes = src_stride.checked_mul(h)?;
            let needed = offset.checked_add(src_bytes)?;
            if needed > bytes.len() {
                return None;
            }
            let mut out = Vec::new();
            out.try_reserve_exact(out_bytes).ok()?;
            out.resize(out_bytes, 255);
            for y in 0..h {
                let sy = if top_down { y } else { h - 1 - y };
                for x in 0..w {
                    let s = offset + sy * src_stride + x * 3;
                    let d = (y * w + x) * 4;
                    out[d] = bytes[s];
                    out[d + 1] = bytes[s + 1];
                    out[d + 2] = bytes[s + 2];
                    out[d + 3] = 255;
                }
            }
            Some((out, w, h))
        } else {
            None
        }
    }
}
