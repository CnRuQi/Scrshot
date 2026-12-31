/// Stores images as premultiplied BGRA (width * height * 4 bytes).
#[derive(Debug, Default)]
pub struct ScrollStitcher {
    width: usize,
    height: usize,
    stitched: Vec<u8>,
    last_w: usize,
    last_h: usize,
    last_frame: Vec<u8>,
    frame_count: usize,
}

const MAX_STITCH_HEIGHT: usize = 35_000;
const MAX_STITCH_PIXELS: usize = 100_000_000;
const MAX_RESIZE_BYTES: usize = 512 * 1024 * 1024;

impl ScrollStitcher {
    pub fn reset(&mut self, bgra: Vec<u8>, width: usize, height: usize) {
        let valid = width > 0
            && height > 0
            && width
                .checked_mul(height)
                .filter(|&p| p <= MAX_STITCH_PIXELS)
                .and_then(|n| n.checked_mul(4))
                .is_some_and(|need| bgra.len() == need);
        if !valid {
            *self = Self::default();
            return;
        }
        self.width = width;
        self.height = height;
        self.stitched = bgra.clone();
        self.last_w = width;
        self.last_h = height;
        self.last_frame = bgra;
        self.frame_count = 1;
    }

    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0 || self.stitched.is_empty()
    }

    pub fn total_height(&self) -> usize {
        self.height
    }

    pub fn frame_count(&self) -> usize {
        self.frame_count
    }

    pub fn take_image(self) -> (Vec<u8>, usize, usize) {
        (self.stitched, self.width, self.height)
    }

    fn eval_offset_mse(
        prev: &[u8],
        curr: &[u8],
        d: usize,
        p: (usize, usize, usize, usize, usize),
        best_mse: f64,
    ) -> f64 {
        let (w, h, side_margin, row_step, col_step) = p;
        let overlap_h = h - d;
        let est_rows = overlap_h.div_ceil(row_step);
        let est_cols = (w - 2 * side_margin).div_ceil(col_step);
        let max_count = est_rows.saturating_mul(est_cols).max(1) as f64;
        let cutoff = best_mse * max_count * 3.0;

        let mut sum_diff = 0f64;
        let mut count = 0usize;
        let mut ry = 0usize;
        while ry < overlap_h {
            let prev_off = (d + ry) * w * 4;
            let curr_off = ry * w * 4;
            let mut x = side_margin;
            while x < w - side_margin {
                let pi = prev_off + x * 4;
                let ci = curr_off + x * 4;
                let db = (prev[pi] as i32 - curr[ci] as i32).abs();
                let dg = (prev[pi + 1] as i32 - curr[ci + 1] as i32).abs();
                let dr = (prev[pi + 2] as i32 - curr[ci + 2] as i32).abs();
                sum_diff += (dr + dg + db) as f64;
                count += 1;
                x += col_step;
            }
            if sum_diff >= cutoff {
                return 1e9;
            }
            ry += row_step;
        }
        if count > 0 {
            sum_diff / (count as f64 * 3.0)
        } else {
            1e9
        }
    }

    fn compute_vertical_offset(
        prev: &[u8],
        curr: &[u8],
        w: usize,
        h: usize,
    ) -> Option<(usize, f64)> {
        if w < 40 || h < 60 {
            return None;
        }
        let expected = w.checked_mul(h)?.checked_mul(4)?;
        if prev.len() < expected || curr.len() < expected {
            return None;
        }
        let side_margin = (w / 20).clamp(8, 24);
        if w <= 2 * side_margin + 20 {
            return None;
        }

        // 1. Static frame check via MAD
        let mut diff_zero = 0f64;
        let mut zero_count = 0usize;
        let mut y = 0usize;
        while y < h {
            let row_off = y * w * 4;
            let mut x = side_margin;
            while x < w - side_margin {
                let i = row_off + x * 4;
                let db = (prev[i] as i32 - curr[i] as i32).abs();
                let dg = (prev[i + 1] as i32 - curr[i + 1] as i32).abs();
                let dr = (prev[i + 2] as i32 - curr[i + 2] as i32).abs();
                diff_zero += (dr + dg + db) as f64;
                zero_count += 1;
                x += 4;
            }
            y += 4;
        }
        let avg_diff_zero = if zero_count > 0 {
            diff_zero / (zero_count as f64 * 3.0)
        } else {
            0.0
        };
        if avg_diff_zero < 3.5 {
            return None;
        }

        // 2. Coarse-to-fine alignment search with early-out
        let valid_w = w - 2 * side_margin;
        let min_d = 8usize;
        let max_d = (h.saturating_sub(30)).min((h as f64 * 0.85) as usize);
        if max_d < min_d {
            return None;
        }

        let coarse_step = if h > 400 { 4 } else { 2 };
        let coarse_row = if h > 500 { 4 } else { 2 };
        let coarse_col = if valid_w > 400 { 4 } else { 2 };

        let mut coarse_best_mse = 1e9f64;
        let mut coarse_best_d = min_d;
        let mut d = min_d;
        while d <= max_d {
            let mse = Self::eval_offset_mse(
                prev,
                curr,
                d,
                (w, h, side_margin, coarse_row, coarse_col),
                coarse_best_mse,
            );
            if mse < coarse_best_mse {
                coarse_best_mse = mse;
                coarse_best_d = d;
            }
            d += coarse_step;
        }

        let fine_start = coarse_best_d.saturating_sub(8).max(min_d);
        let fine_end = coarse_best_d.saturating_add(8).min(max_d);
        let fine_row = if h > 500 { 2 } else { 1 };
        let fine_col = if valid_w > 400 { 2 } else { 1 };
        let mut best_mse = 1e9f64;
        let mut best_d: Option<usize> = None;

        for fd in fine_start..=fine_end {
            let mse = Self::eval_offset_mse(
                prev,
                curr,
                fd,
                (w, h, side_margin, fine_row, fine_col),
                best_mse,
            );
            if mse < best_mse {
                best_mse = mse;
                best_d = Some(fd);
            }
        }

        if let Some(d) = best_d {
            if best_mse < 16.0 && best_mse < avg_diff_zero * 0.70 {
                return Some((d, best_mse));
            }
        }
        None
    }

    pub fn append_frame(&mut self, mut frame_bgra: Vec<u8>, fw: usize, fh: usize) -> Option<usize> {
        if self.is_empty() || fw == 0 || fh == 0 || self.height >= MAX_STITCH_HEIGHT {
            return None;
        }
        let in_need = fw.checked_mul(fh)?.checked_mul(4)?;
        if frame_bgra.len() < in_need {
            return None;
        }
        if fw != self.last_w || fh != self.last_h {
            frame_bgra =
                resize_bgra_bilinear(&frame_bgra[..in_need], fw, fh, self.last_w, self.last_h);
            if frame_bgra.is_empty() {
                return None;
            }
        }

        let (delta_y, _err) =
            Self::compute_vertical_offset(&self.last_frame, &frame_bgra, self.last_w, self.last_h)?;
        if delta_y == 0 || delta_y > self.last_h {
            return None;
        }
        let new_h = self.height.checked_add(delta_y)?;
        if new_h > MAX_STITCH_HEIGHT
            || self
                .width
                .checked_mul(new_h)
                .is_none_or(|p| p > MAX_STITCH_PIXELS)
        {
            return None;
        }
        let stride = self.width.checked_mul(4)?;
        let src_start_row = self.last_h - delta_y;
        let start_off = src_start_row.checked_mul(stride)?;
        let add_bytes = delta_y.checked_mul(stride)?;
        let end_off = start_off.checked_add(add_bytes)?;
        if end_off > frame_bgra.len() {
            return None;
        }
        self.stitched.try_reserve(add_bytes).ok()?;
        self.stitched
            .extend_from_slice(&frame_bgra[start_off..end_off]);
        self.height = new_h;
        self.last_frame = frame_bgra;
        self.frame_count += 1;
        Some(delta_y)
    }
}

pub fn resize_bgra_bilinear(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return Vec::new();
    }
    let Some(src_len) = sw.checked_mul(sh).and_then(|n| n.checked_mul(4)) else {
        return Vec::new();
    };
    if src.len() < src_len {
        return Vec::new();
    }
    let Some(dst_len) = dw.checked_mul(dh).and_then(|n| n.checked_mul(4)) else {
        return Vec::new();
    };
    if dst_len > MAX_RESIZE_BYTES {
        return Vec::new();
    }
    let mut dst = Vec::new();
    if dst.try_reserve_exact(dst_len).is_err() {
        return Vec::new();
    }
    dst.resize(dst_len, 0);
    for y in 0..dh {
        let sy = (y as f64 + 0.5) * (sh as f64 / dh as f64) - 0.5;
        let y0 = sy.floor().clamp(0.0, (sh - 1) as f64) as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let fy = (sy - y0 as f64).clamp(0.0, 1.0);
        for x in 0..dw {
            let sx = (x as f64 + 0.5) * (sw as f64 / dw as f64) - 0.5;
            let x0 = sx.floor().clamp(0.0, (sw - 1) as f64) as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let fx = (sx - x0 as f64).clamp(0.0, 1.0);
            let i00 = (y0 * sw + x0) * 4;
            let i10 = (y0 * sw + x1) * 4;
            let i01 = (y1 * sw + x0) * 4;
            let i11 = (y1 * sw + x1) * 4;
            let di = (y * dw + x) * 4;
            for c in 0..4 {
                let top = src[i00 + c] as f64 * (1.0 - fx) + src[i10 + c] as f64 * fx;
                let btm = src[i01 + c] as f64 * (1.0 - fx) + src[i11 + c] as f64 * fx;
                dst[di + c] = (top * (1.0 - fy) + btm * fy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    dst
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scroll_stitch_vertical_shift() {
        let w = 100usize;
        let h = 100usize;
        let total_h = 130usize;
        let mut full = vec![255u8; w * total_h * 4];
        for y in 0..total_h {
            for x in 0..w {
                let off = (y * w + x) * 4;
                let v = ((y * 37 + x * 13 + (y ^ x) * 29) % 256) as u8;
                full[off] = v;
                full[off + 1] = v.wrapping_mul(3);
                full[off + 2] = v.wrapping_add(71);
                full[off + 3] = 255;
            }
        }
        let f1 = full[0..w * h * 4].to_vec();
        let f2 = full[30 * w * 4..(30 + h) * w * 4].to_vec();

        let mut stitcher = ScrollStitcher::default();
        stitcher.reset(f1.clone(), w, h);
        assert_eq!(stitcher.append_frame(f1, w, h), None);
        assert_eq!(stitcher.append_frame(f2, w, h), Some(30));
        assert_eq!(stitcher.total_height(), 130);
        assert_eq!(stitcher.frame_count(), 2);
        let (px, rw, rh) = stitcher.take_image();
        assert_eq!((rw, rh), (w, total_h));
        assert_eq!(px, full);
    }

    #[test]
    fn test_stitcher_and_resize_bounds_guards() {
        let mut stitcher = ScrollStitcher::default();
        stitcher.reset(vec![0u8; 4], 100, 100);
        assert!(stitcher.is_empty());
        assert_eq!(stitcher.append_frame(vec![0u8; 4], 100, 100), None);
        assert!(resize_bgra_bilinear(&[0u8; 4], 10, 10, 20, 20).is_empty());
        assert!(resize_bgra_bilinear(&[0u8; 16], 2, 2, 100_000, 100_000).is_empty());
    }
}
