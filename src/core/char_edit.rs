use super::smart_snapper::RectI;

#[derive(Debug, Clone)]
pub struct OcrWord {
    pub text: String,
    pub confidence: f32,
    pub bounding_box: RectI,
    pub logical_box: RectI,
}

#[derive(Debug, Clone)]
pub struct OcrLine {
    pub text: String,
    pub confidence: f32,
    pub bounding_box: RectI,
    pub logical_box: RectI,
    pub words: Vec<OcrWord>,
}

#[derive(Debug, Clone, Default)]
pub struct OcrResult {
    pub success: bool,
    pub error_message: String,
    pub full_text: String,
    pub lines: Vec<OcrLine>,
    pub dpr: f64,
}

#[derive(Debug, Clone)]
pub struct SingleCharUnit {
    pub character: String,
    pub char_index_in_line: usize,
    pub physical_box: RectI,
    pub logical_box: RectI,
    pub estimated_fg: [u8; 3],
    pub estimated_bg: [u8; 3],
    pub estimated_font_size: i32,
    pub estimated_font_family: String,
    pub is_bold: bool,
}

#[derive(Debug, Clone)]
pub struct CharFontAttributes {
    pub fg_color: [u8; 3],
    pub bg_color: [u8; 3],
    pub font_size_pt: i32,
    pub font_family: String,
    pub is_bold: bool,
}

#[derive(Debug, Clone)]
pub struct CharInpaintResult {
    pub success: bool,
    pub patch_rect: RectI,
    pub patch_bgra: Vec<u8>,
    pub width: usize,
    pub height: usize,
    pub estimated_bg: [u8; 3],
}

fn is_full_width(ch: char) -> bool {
    let u = ch as u32;
    (0x2E80..=0x9FFF).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
        || (0xFF01..=0xFF60).contains(&u)
}

fn color_dist(a: [u8; 3], b: [u8; 3]) -> i32 {
    let dr = a[0] as i32 - b[0] as i32;
    let dg = a[1] as i32 - b[1] as i32;
    let db = a[2] as i32 - b[2] as i32;
    ((dr * dr + dg * dg + db * db) as f64).sqrt() as i32
}

fn valid_bgra_dims(bgra: &[u8], img_w: usize, img_h: usize) -> bool {
    img_w > 0
        && img_h > 0
        && img_w
            .checked_mul(img_h)
            .and_then(|n| n.checked_mul(4))
            .is_some_and(|need| bgra.len() >= need)
}

fn pixel_rgb(bgra: &[u8], img_w: usize, x: usize, y: usize) -> [u8; 3] {
    let Some(i) = y
        .checked_mul(img_w)
        .and_then(|n| n.checked_add(x))
        .and_then(|n| n.checked_mul(4))
    else {
        return [255, 255, 255];
    };
    if i + 2 >= bgra.len() {
        return [255, 255, 255];
    }
    [bgra[i + 2], bgra[i + 1], bgra[i]]
}

fn lum(c: [u8; 3]) -> u32 {
    (c[0] as u32 * 11 + c[1] as u32 * 16 + c[2] as u32 * 5) / 32
}

fn estimate_crop_bg(bgra: &[u8], img_w: usize, box_r: RectI) -> [u8; 3] {
    if box_r.w <= 0 || box_r.h <= 0 || box_r.x < 0 || box_r.y < 0 {
        return [255, 255, 255];
    }
    let mut rs = 0i64;
    let mut gs = 0i64;
    let mut bs = 0i64;
    let mut cnt = 0i64;
    let btm_y = (box_r.bottom().saturating_sub(1)).max(box_r.y) as usize;
    for dx in 0..box_r.w {
        let px = (box_r.x + dx) as usize;
        let top = pixel_rgb(bgra, img_w, px, box_r.y as usize);
        let btm = pixel_rgb(bgra, img_w, px, btm_y);
        rs += top[0] as i64 + btm[0] as i64;
        gs += top[1] as i64 + btm[1] as i64;
        bs += top[2] as i64 + btm[2] as i64;
        cnt += 2;
    }
    if cnt == 0 {
        [255, 255, 255]
    } else {
        [(rs / cnt) as u8, (gs / cnt) as u8, (bs / cnt) as u8]
    }
}

struct InkRegion {
    ox: usize,
    oy: usize,
    x1: i32,
    x2: i32,
    y1: i32,
    y2: i32,
}

fn extract_core_ink(bgra: &[u8], img_w: usize, reg: InkRegion, bg: [u8; 3]) -> [u8; 3] {
    let mut pixels = Vec::new();
    let mut max_d = 0i32;
    for y in reg.y1.max(0)..=reg.y2.max(0) {
        for x in reg.x1.max(0)..=reg.x2.max(0) {
            let p = pixel_rgb(bgra, img_w, reg.ox + x as usize, reg.oy + y as usize);
            let d = color_dist(p, bg);
            if d > 26 {
                pixels.push((p, d));
                if d > max_d {
                    max_d = d;
                }
            }
        }
    }
    if pixels.is_empty() || max_d < 20 {
        return if lum(bg) > 128 {
            [20, 20, 20]
        } else {
            [240, 240, 240]
        };
    }
    let thresh = (max_d as f64 * 0.78) as i32;
    let mut rs = Vec::new();
    let mut gs = Vec::new();
    let mut bs = Vec::new();
    for (p, d) in &pixels {
        if *d >= thresh {
            rs.push(p[0]);
            gs.push(p[1]);
            bs.push(p[2]);
        }
    }
    if rs.is_empty() {
        for (p, _) in &pixels {
            rs.push(p[0]);
            gs.push(p[1]);
            bs.push(p[2]);
        }
    }
    rs.sort();
    gs.sort();
    bs.sort();
    let mid = rs.len() / 2;
    [rs[mid], gs[mid], bs[mid]]
}

pub fn segment_all_lines(
    bgra: &[u8],
    img_w: usize,
    img_h: usize,
    lines: &[OcrLine],
    dpr: f64,
) -> Vec<SingleCharUnit> {
    if !valid_bgra_dims(bgra, img_w, img_h) {
        return Vec::new();
    }
    let dpr = if dpr.is_finite() && dpr > 0.0 {
        dpr
    } else {
        1.0
    };
    let img_rect = RectI::new(
        0,
        0,
        img_w.min(i32::MAX as usize) as i32,
        img_h.min(i32::MAX as usize) as i32,
    );
    let mut out = Vec::new();

    for line in lines {
        if line.text.trim().is_empty() || line.bounding_box.is_empty() {
            continue;
        }
        let fallback;
        let words: &[OcrWord] = if line.words.is_empty() {
            fallback = [OcrWord {
                text: line.text.clone(),
                confidence: line.confidence,
                bounding_box: line.bounding_box,
                logical_box: line.logical_box,
            }];
            &fallback
        } else {
            &line.words
        };

        for word in words {
            if word.text.trim().is_empty() {
                continue;
            }
            let wb = word.bounding_box.intersected(img_rect);
            if wb.w < 2 || wb.h < 2 {
                continue;
            }
            let chars: Vec<char> = word.text.chars().filter(|c| !c.is_whitespace()).collect();
            if chars.is_empty() {
                continue;
            }
            let w = wb.w as usize;
            let h = wb.h as usize;
            let ox = wb.x as usize;
            let oy = wb.y as usize;
            let bg = estimate_crop_bg(bgra, img_w, wb);

            let mut col_ink = vec![0i32; w];
            let mut min_x = w;
            let mut max_x = 0usize;
            let mut min_y = h;
            let mut max_y = 0usize;
            let mut any_ink = false;
            for y in 0..h {
                for (x, ink) in col_ink.iter_mut().enumerate().take(w) {
                    if color_dist(pixel_rgb(bgra, img_w, ox + x, oy + y), bg) > 26 {
                        *ink += 1;
                        any_ink = true;
                        min_x = min_x.min(x);
                        max_x = max_x.max(x);
                        min_y = min_y.min(y);
                        max_y = max_y.max(y);
                    }
                }
            }
            if !any_ink {
                min_x = 0;
                max_x = w - 1;
                min_y = 0;
                max_y = h - 1;
            }
            let line_top = min_y.saturating_sub(1);
            let line_h = ((max_y.saturating_sub(min_y) + 1) + 2)
                .min(h.saturating_sub(line_top))
                .max(1);

            if chars.len() == 1 {
                let cx = min_x.saturating_sub(1);
                let cw = ((max_x.saturating_sub(min_x) + 1) + 2)
                    .min(w.saturating_sub(cx))
                    .max(1);
                let phys = RectI::new(
                    wb.x + cx as i32,
                    wb.y + line_top as i32,
                    cw.max(4) as i32,
                    line_h.max(4) as i32,
                );
                let log = RectI::new(
                    (phys.x as f64 / dpr).round() as i32,
                    (phys.y as f64 / dpr).round() as i32,
                    (phys.w as f64 / dpr).round() as i32,
                    (phys.h as f64 / dpr).round() as i32,
                );
                let fg = extract_core_ink(
                    bgra,
                    img_w,
                    InkRegion {
                        ox,
                        oy,
                        x1: cx as i32,
                        x2: (cx + cw).saturating_sub(1) as i32,
                        y1: line_top as i32,
                        y2: (line_top + line_h).saturating_sub(1) as i32,
                    },
                    bg,
                );
                let idx = out.len();
                out.push(SingleCharUnit {
                    character: chars[0].to_string(),
                    char_index_in_line: idx,
                    physical_box: phys,
                    logical_box: log,
                    estimated_fg: fg,
                    estimated_bg: bg,
                    estimated_font_size: 14,
                    estimated_font_family: "Microsoft YaHei".into(),
                    is_bold: false,
                });
                continue;
            }

            let active_w = max_x.saturating_sub(min_x) + 1;
            let weights: Vec<f64> = chars
                .iter()
                .map(|c| if is_full_width(*c) { 1.0 } else { 0.55 })
                .collect();
            let total_w: f64 = weights.iter().sum::<f64>().max(1e-6);
            let mut splits = vec![min_x];
            let mut accum = 0.0;
            for weight in weights.iter().take(chars.len() - 1) {
                accum += *weight;
                let ideal = min_x + (active_w as f64 * (accum / total_w)).round() as usize;
                let avg_cw = (active_w / chars.len()).max(4);
                let win = (avg_cw as f64 * 0.45).round().max(3.0) as usize;
                let lb =
                    (splits.last().copied().unwrap_or(min_x) + 2).max(ideal.saturating_sub(win));
                let rb = max_x.saturating_sub(2).min(ideal.saturating_add(win));
                let mut best_x = ideal.min(w.saturating_sub(1));
                let mut best_cost = i32::MAX;
                if lb <= rb {
                    for (sx, &ink) in col_ink
                        .iter()
                        .enumerate()
                        .take(rb.min(w.saturating_sub(1)) + 1)
                        .skip(lb)
                    {
                        let cost = ink * 200 + (sx as i32 - ideal as i32).abs();
                        if cost < best_cost {
                            best_cost = cost;
                            best_x = sx;
                        }
                    }
                }
                splits.push(best_x);
            }
            splits.push((max_x + 1).min(w));

            for (i, ch) in chars.iter().enumerate() {
                let s1 = splits[i].min(w.saturating_sub(1));
                let s2 = splits[i + 1].max((s1 + 1).min(w)).min(w);
                let mut cmx1 = s2;
                let mut cmx2 = s1;
                let mut found = false;
                for y in min_y..=max_y.min(h.saturating_sub(1)) {
                    for x in s1..s2 {
                        if color_dist(pixel_rgb(bgra, img_w, ox + x, oy + y), bg) > 26 {
                            found = true;
                            cmx1 = cmx1.min(x);
                            cmx2 = cmx2.max(x);
                        }
                    }
                }
                let (cfx, cfw) = if found && cmx1 <= cmx2 {
                    let x0 = cmx1.saturating_sub(1);
                    (x0, ((cmx2 - cmx1 + 1) + 2).min(w.saturating_sub(x0)).max(1))
                } else {
                    (s1, s2.saturating_sub(s1).max(1))
                };
                let phys = RectI::new(
                    wb.x + cfx as i32,
                    wb.y + line_top as i32,
                    cfw.max(4) as i32,
                    line_h.max(4) as i32,
                );
                let log = RectI::new(
                    (phys.x as f64 / dpr).round() as i32,
                    (phys.y as f64 / dpr).round() as i32,
                    (phys.w as f64 / dpr).round() as i32,
                    (phys.h as f64 / dpr).round() as i32,
                );
                let fg = extract_core_ink(
                    bgra,
                    img_w,
                    InkRegion {
                        ox,
                        oy,
                        x1: cfx as i32,
                        x2: (cfx + cfw).saturating_sub(1) as i32,
                        y1: line_top as i32,
                        y2: (line_top + line_h).saturating_sub(1) as i32,
                    },
                    bg,
                );
                let idx = out.len();
                out.push(SingleCharUnit {
                    character: ch.to_string(),
                    char_index_in_line: idx,
                    physical_box: phys,
                    logical_box: log,
                    estimated_fg: fg,
                    estimated_bg: bg,
                    estimated_font_size: 14,
                    estimated_font_family: "Microsoft YaHei".into(),
                    is_bold: false,
                });
            }
        }
    }
    out
}

pub fn find_char_unit_at(
    units: &[SingleCharUnit],
    px: i32,
    py: i32,
    tolerance: i32,
) -> Option<usize> {
    let dist2 = |u: &SingleCharUnit| -> i64 {
        let (cx, cy) = u.logical_box.center();
        let dx = (cx as i64).saturating_sub(px as i64);
        let dy = (cy as i64).saturating_sub(py as i64);
        dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy))
    };
    let mut best: Option<(usize, i64)> = None;
    for (i, u) in units.iter().enumerate() {
        let exp = u
            .logical_box
            .adjusted(-tolerance, -tolerance, tolerance, tolerance);
        if exp.contains(px, py) {
            let d2 = dist2(u);
            if best.is_none_or(|(_, bd)| d2 < bd) {
                best = Some((i, d2));
            }
        }
    }
    if best.is_some() {
        return best.map(|(i, _)| i);
    }
    let tol2 = tolerance.saturating_add(6);
    for (i, u) in units.iter().enumerate() {
        let exp = u.logical_box.adjusted(-tol2, -tol2, tol2, tol2);
        if exp.contains(px, py) {
            let d2 = dist2(u);
            if best.is_none_or(|(_, bd)| d2 < bd) {
                best = Some((i, d2));
            }
        }
    }
    best.map(|(i, _)| i)
}

pub fn analyze_char_font(
    bgra: &[u8],
    img_w: usize,
    img_h: usize,
    phys_box: RectI,
    ch_text: &str,
    dpr: f64,
) -> CharFontAttributes {
    let mut attrs = CharFontAttributes {
        fg_color: [20, 20, 20],
        bg_color: [255, 255, 255],
        font_size_pt: 14,
        font_family: "Microsoft YaHei".into(),
        is_bold: false,
    };
    if !valid_bgra_dims(bgra, img_w, img_h) {
        return attrs;
    }
    let dpr = if dpr.is_finite() && dpr > 0.0 {
        dpr
    } else {
        1.0
    };
    let vb = phys_box.intersected(RectI::new(
        0,
        0,
        img_w.min(i32::MAX as usize) as i32,
        img_h.min(i32::MAX as usize) as i32,
    ));
    if vb.w < 2 || vb.h < 2 {
        return attrs;
    }
    let ox = vb.x as usize;
    let oy = vb.y as usize;
    let w = vb.w as usize;
    let h = vb.h as usize;

    let mut br = 0i64;
    let mut bg = 0i64;
    let mut bb = 0i64;
    let mut cnt = 0i64;
    for x in 0..w {
        let c1 = pixel_rgb(bgra, img_w, ox + x, oy);
        let c2 = pixel_rgb(bgra, img_w, ox + x, oy + h - 1);
        br += c1[0] as i64 + c2[0] as i64;
        bg += c1[1] as i64 + c2[1] as i64;
        bb += c1[2] as i64 + c2[2] as i64;
        cnt += 2;
    }
    for y in 1..h.saturating_sub(1) {
        let c1 = pixel_rgb(bgra, img_w, ox, oy + y);
        let c2 = pixel_rgb(bgra, img_w, ox + w - 1, oy + y);
        br += c1[0] as i64 + c2[0] as i64;
        bg += c1[1] as i64 + c2[1] as i64;
        bb += c1[2] as i64 + c2[2] as i64;
        cnt += 2;
    }
    if cnt > 0 {
        attrs.bg_color = [(br / cnt) as u8, (bg / cnt) as u8, (bb / cnt) as u8];
    }

    let mut ink_count = 0usize;
    let mut top_ink = h - 1;
    let mut btm_ink = 0usize;
    let mut h_runs = Vec::new();
    let mut v_runs = Vec::new();

    for y in 0..h {
        let mut run = 0i32;
        for x in 0..w {
            if color_dist(pixel_rgb(bgra, img_w, ox + x, oy + y), attrs.bg_color) > 26 {
                ink_count += 1;
                top_ink = top_ink.min(y);
                btm_ink = btm_ink.max(y);
                run += 1;
            } else if run > 0 {
                h_runs.push(run);
                run = 0;
            }
        }
        if run > 0 {
            h_runs.push(run);
        }
    }
    for x in 0..w {
        let mut run = 0i32;
        for y in 0..h {
            if color_dist(pixel_rgb(bgra, img_w, ox + x, oy + y), attrs.bg_color) > 26 {
                run += 1;
            } else if run > 0 {
                v_runs.push(run);
                run = 0;
            }
        }
        if run > 0 {
            v_runs.push(run);
        }
    }

    attrs.fg_color = extract_core_ink(
        bgra,
        img_w,
        InkRegion {
            ox,
            oy,
            x1: 0,
            x2: w as i32 - 1,
            y1: 0,
            y2: h as i32 - 1,
        },
        attrs.bg_color,
    );
    let ink_h = if btm_ink >= top_ink {
        btm_ink - top_ink + 1
    } else {
        h
    };
    attrs.font_size_pt = ((ink_h as f64 / dpr) * 0.82).round().clamp(8.0, 72.0) as i32;
    attrs.is_bold = (ink_count as f64 / (w * h) as f64) > 0.38;

    if let Some(ch) = ch_text.chars().next() {
        if ch.is_ascii_alphanumeric() {
            attrs.font_family = "Consolas".into();
        } else {
            let avg_h = if h_runs.is_empty() {
                2.0
            } else {
                h_runs.iter().sum::<i32>() as f64 / h_runs.len() as f64
            };
            let avg_v = if v_runs.is_empty() {
                2.0
            } else {
                v_runs.iter().sum::<i32>() as f64 / v_runs.len() as f64
            };
            attrs.font_family = if avg_h > 0.0 && (avg_v / avg_h) >= 1.65 {
                "SimSun".into()
            } else {
                "Microsoft YaHei".into()
            };
        }
    }
    attrs
}

pub fn inpaint_char(
    bgra: &[u8],
    img_w: usize,
    img_h: usize,
    phys_box: RectI,
    padding: i32,
) -> CharInpaintResult {
    let empty_res = CharInpaintResult {
        success: false,
        patch_rect: RectI::default(),
        patch_bgra: Vec::new(),
        width: 0,
        height: 0,
        estimated_bg: [255, 255, 255],
    };
    if !valid_bgra_dims(bgra, img_w, img_h) {
        return empty_res;
    }
    let patch = phys_box
        .adjusted(-padding, -padding, padding, padding)
        .intersected(RectI::new(
            0,
            0,
            img_w.min(i32::MAX as usize) as i32,
            img_h.min(i32::MAX as usize) as i32,
        ));
    if patch.w < 2 || patch.h < 2 {
        return empty_res;
    }

    let pw = patch.w as usize;
    let ph = patch.h as usize;
    let Some(out_len) = pw.checked_mul(ph).and_then(|n| n.checked_mul(4)) else {
        return empty_res;
    };
    let mut tr = 0i64;
    let mut tg = 0i64;
    let mut tb = 0i64;
    let mut br = 0i64;
    let mut bg = 0i64;
    let mut bb = 0i64;
    for x in 0..pw {
        let tc = pixel_rgb(bgra, img_w, patch.x as usize + x, patch.y as usize);
        let bc = pixel_rgb(
            bgra,
            img_w,
            patch.x as usize + x,
            (patch.bottom() - 1) as usize,
        );
        tr += tc[0] as i64;
        tg += tc[1] as i64;
        tb += tc[2] as i64;
        br += bc[0] as i64;
        bg += bc[1] as i64;
        bb += bc[2] as i64;
    }
    let avg_top = [
        (tr / pw as i64) as u8,
        (tg / pw as i64) as u8,
        (tb / pw as i64) as u8,
    ];
    let avg_btm = [
        (br / pw as i64) as u8,
        (bg / pw as i64) as u8,
        (bb / pw as i64) as u8,
    ];
    let overall = [
        ((avg_top[0] as u16 + avg_btm[0] as u16) / 2) as u8,
        ((avg_top[1] as u16 + avg_btm[1] as u16) / 2) as u8,
        ((avg_top[2] as u16 + avg_btm[2] as u16) / 2) as u8,
    ];
    let has_grad = color_dist(avg_top, avg_btm) > 6;
    let mut out = Vec::new();
    if out.try_reserve_exact(out_len).is_err() {
        return empty_res;
    }
    out.resize(out_len, 0);
    for y in 0..ph {
        let v = if ph > 1 {
            y as f64 / (ph - 1) as f64
        } else {
            0.0
        };
        let (r, g, b) = if has_grad {
            (
                ((1.0 - v) * avg_top[0] as f64 + v * avg_btm[0] as f64).round() as u8,
                ((1.0 - v) * avg_top[1] as f64 + v * avg_btm[1] as f64).round() as u8,
                ((1.0 - v) * avg_top[2] as f64 + v * avg_btm[2] as f64).round() as u8,
            )
        } else {
            (overall[0], overall[1], overall[2])
        };
        for x in 0..pw {
            let i = (y * pw + x) * 4;
            out[i] = b;
            out[i + 1] = g;
            out[i + 2] = r;
            out[i + 3] = 255;
        }
    }

    CharInpaintResult {
        success: true,
        patch_rect: patch,
        patch_bgra: out,
        width: pw,
        height: ph,
        estimated_bg: overall,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_segment_and_inpaint() {
        let w = 60usize;
        let h = 24usize;
        let mut bgra = vec![255u8; w * h * 4];
        // Draw two dark blocks representing two characters
        for y in 6..18 {
            for x in 8..18 {
                let i = (y * w + x) * 4;
                bgra[i] = 10;
                bgra[i + 1] = 10;
                bgra[i + 2] = 10;
                bgra[i + 3] = 255;
            }
            for x in 30..40 {
                let i = (y * w + x) * 4;
                bgra[i] = 10;
                bgra[i + 1] = 10;
                bgra[i + 2] = 10;
                bgra[i + 3] = 255;
            }
        }
        let line = OcrLine {
            text: "你好".into(),
            confidence: 0.99,
            bounding_box: RectI::new(4, 2, 42, 20),
            logical_box: RectI::new(4, 2, 42, 20),
            words: vec![],
        };
        let units = segment_all_lines(&bgra, w, h, &[line], 1.0);
        assert_eq!(units.len(), 2);
        let patch = inpaint_char(&bgra, w, h, units[0].physical_box, 2);
        assert!(patch.success);
        assert_eq!(patch.estimated_bg, [255, 255, 255]);
    }

    #[test]
    fn test_char_edit_oob_and_empty_inputs() {
        let line = OcrLine {
            text: "AB".into(),
            confidence: 0.9,
            bounding_box: RectI::new(-100, -100, 200, 200),
            logical_box: RectI::new(-100, -100, 200, 200),
            words: vec![],
        };
        assert!(segment_all_lines(&[], 0, 0, std::slice::from_ref(&line), f64::NAN).is_empty());
        assert!(segment_all_lines(&[0u8; 4], 100, 100, &[line], -2.0).is_empty());
        assert!(!inpaint_char(&[0u8; 8], 10, 10, RectI::new(0, 0, 50, 50), 4).success);
        let attrs = analyze_char_font(&[0u8; 4], 20, 20, RectI::new(0, 0, 10, 10), "A", 0.0);
        assert_eq!(attrs.font_size_pt, 14);
    }
}
