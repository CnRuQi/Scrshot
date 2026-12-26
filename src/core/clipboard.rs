#[cfg(any(windows, test))]
const MAX_CLIPBOARD_PIXELS: usize = 100_000_000;

#[cfg(any(windows, test))]
fn extract_channel(pixel: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max_val = mask >> shift;
    if max_val == 0 {
        return 0;
    }
    let raw = (pixel & mask) >> shift;
    ((raw as u64 * 255 + (max_val as u64 / 2)) / max_val as u64).min(255) as u8
}

#[cfg(any(windows, test))]
pub(crate) fn parse_dib_to_bgra(bytes: &[u8]) -> Option<(Vec<u8>, usize, usize)> {
    const MIN_HDR: usize = 40;
    const BI_RGB_VAL: u32 = 0;
    const BI_BITFIELDS_VAL: u32 = 3;

    if bytes.len() < MIN_HDR {
        return None;
    }
    let read_u32 = |off: usize| -> Option<u32> {
        let s = bytes.get(off..off + 4)?;
        Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    };
    let read_i32 = |off: usize| -> Option<i32> {
        let s = bytes.get(off..off + 4)?;
        Some(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    };
    let read_u16 = |off: usize| -> Option<u16> {
        let s = bytes.get(off..off + 2)?;
        Some(u16::from_le_bytes([s[0], s[1]]))
    };

    let hdr_size = read_u32(0)? as usize;
    let width = read_i32(4)?;
    let height = read_i32(8)?;
    let bpp = read_u16(14)?;
    let compression = read_u32(16)?;
    let clr_used = read_u32(32)? as usize;

    if hdr_size < MIN_HDR || hdr_size > bytes.len() {
        return None;
    }
    if width <= 0 || height == 0 || height == i32::MIN {
        return None;
    }

    let w = width as usize;
    let h = height.unsigned_abs() as usize;
    let pixels = w.checked_mul(h)?;
    if pixels == 0 || pixels > MAX_CLIPBOARD_PIXELS {
        return None;
    }
    let out_bytes = pixels.checked_mul(4)?;
    let top_down = height < 0;

    let extra_masks = if compression == BI_BITFIELDS_VAL && hdr_size == MIN_HDR {
        12usize
    } else {
        0usize
    };
    let palette_bytes = clr_used.checked_mul(4)?;
    let offset = hdr_size
        .checked_add(extra_masks)?
        .checked_add(palette_bytes)?;

    if bpp == 32 && (compression == BI_RGB_VAL || compression == BI_BITFIELDS_VAL) {
        let needed = offset.checked_add(out_bytes)?;
        if needed > bytes.len() {
            return None;
        }
        let masks = if compression == BI_BITFIELDS_VAL {
            let r_mask = read_u32(40)?;
            let g_mask = read_u32(44)?;
            let b_mask = read_u32(48)?;
            if r_mask == 0x00FF_0000 && g_mask == 0x0000_FF00 && b_mask == 0x0000_00FF {
                None
            } else {
                Some((r_mask, g_mask, b_mask))
            }
        } else {
            None
        };

        let mut out = Vec::new();
        out.try_reserve_exact(out_bytes).ok()?;
        out.resize(out_bytes, 255);
        let stride = w * 4;
        for y in 0..h {
            let sy = if top_down { y } else { h - 1 - y };
            let s_off = offset + sy * stride;
            let d_off = y * stride;
            if let Some((rm, gm, bm)) = masks {
                for x in 0..w {
                    let si = s_off + x * 4;
                    let di = d_off + x * 4;
                    let px = u32::from_le_bytes([
                        bytes[si],
                        bytes[si + 1],
                        bytes[si + 2],
                        bytes[si + 3],
                    ]);
                    out[di] = extract_channel(px, bm);
                    out[di + 1] = extract_channel(px, gm);
                    out[di + 2] = extract_channel(px, rm);
                    out[di + 3] = 255;
                }
            } else {
                out[d_off..d_off + stride].copy_from_slice(&bytes[s_off..s_off + stride]);
                for px in out[d_off..d_off + stride].as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            }
        }
        Some((out, w, h))
    } else if bpp == 24 && compression == BI_RGB_VAL {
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
        let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), size);
        parse_dib_to_bgra(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_hdr(w: i32, h: i32, bpp: u16, comp: u32) -> Vec<u8> {
        let mut buf = vec![0u8; 40];
        buf[0..4].copy_from_slice(&40u32.to_le_bytes());
        buf[4..8].copy_from_slice(&w.to_le_bytes());
        buf[8..12].copy_from_slice(&h.to_le_bytes());
        buf[12..14].copy_from_slice(&1u16.to_le_bytes());
        buf[14..16].copy_from_slice(&bpp.to_le_bytes());
        buf[16..20].copy_from_slice(&comp.to_le_bytes());
        buf
    }

    #[test]
    fn test_parse_dib_32bpp_bitfields_and_bounds() {
        assert!(parse_dib_to_bgra(&[]).is_none());
        assert!(parse_dib_to_bgra(&make_hdr(1, i32::MIN, 32, 0)).is_none());

        // Bottom-up 32bpp RGBA bitfields (R=low byte, B=byte 2)
        let mut dib = make_hdr(1, 2, 32, 3);
        dib.extend_from_slice(&0x0000_00FFu32.to_le_bytes()); // R
        dib.extend_from_slice(&0x0000_FF00u32.to_le_bytes()); // G
        dib.extend_from_slice(&0x00FF_0000u32.to_le_bytes()); // B
        dib.extend_from_slice(&[10, 20, 30, 0]); // bottom row (y=1): R=10,G=20,B=30
        dib.extend_from_slice(&[40, 50, 60, 0]); // top row (y=0): R=40,G=50,B=60
        let (out, w, h) = parse_dib_to_bgra(&dib).unwrap();
        assert_eq!((w, h), (1, 2));
        assert_eq!(&out[0..4], &[60, 50, 40, 255]); // BGRA top
        assert_eq!(&out[4..8], &[30, 20, 10, 255]); // BGRA bottom

        // Top-down 24bpp 1x2 with 4-byte padded rows (stride=4)
        let mut dib24 = make_hdr(1, -2, 24, 0);
        dib24.extend_from_slice(&[1, 2, 3, 0, 4, 5, 6, 0]);
        let (out24, w24, h24) = parse_dib_to_bgra(&dib24).unwrap();
        assert_eq!((w24, h24), (1, 2));
        assert_eq!(&out24[0..8], &[1, 2, 3, 255, 4, 5, 6, 255]);
    }
}
