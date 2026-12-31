#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RectI {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl RectI {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(self) -> i32 {
        self.x.saturating_add(self.w)
    }

    pub fn bottom(self) -> i32 {
        self.y.saturating_add(self.h)
    }

    pub fn is_empty(self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }

    pub fn normalized(self) -> Self {
        let x = if self.w < 0 {
            self.x.saturating_add(self.w)
        } else {
            self.x
        };
        let y = if self.h < 0 {
            self.y.saturating_add(self.h)
        } else {
            self.y
        };
        Self {
            x,
            y,
            w: self.w.saturating_abs(),
            h: self.h.saturating_abs(),
        }
    }

    pub fn intersected(self, other: Self) -> Self {
        let a = self.normalized();
        let b = other.normalized();
        let x1 = a.x.max(b.x);
        let y1 = a.y.max(b.y);
        let x2 = a.right().min(b.right());
        let y2 = a.bottom().min(b.bottom());
        if x2 <= x1 || y2 <= y1 {
            Self::default()
        } else {
            Self::new(x1, y1, x2.saturating_sub(x1), y2.saturating_sub(y1))
        }
    }

    pub fn united(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let x1 = self.x.min(other.x);
        let y1 = self.y.min(other.y);
        let x2 = self.right().max(other.right());
        let y2 = self.bottom().max(other.bottom());
        Self::new(x1, y1, x2.saturating_sub(x1), y2.saturating_sub(y1))
    }

    pub fn adjusted(self, dx1: i32, dy1: i32, dx2: i32, dy2: i32) -> Self {
        let x = self.x.saturating_add(dx1);
        let y = self.y.saturating_add(dy1);
        let r = self.right().saturating_add(dx2);
        let b = self.bottom().saturating_add(dy2);
        Self::new(x, y, r.saturating_sub(x), b.saturating_sub(y))
    }

    pub fn area(self) -> i64 {
        (self.w.max(0) as i64) * (self.h.max(0) as i64)
    }

    pub fn center(self) -> (i32, i32) {
        (
            self.x.saturating_add(self.w / 2),
            self.y.saturating_add(self.h / 2),
        )
    }
}

/// 1:1 port of legacy-qt/src/core/smart_snapper.cpp:
/// 1/2 downsample + Sobel threshold 28 + step-2 BFS connected boxes + dedup + area sort.
#[derive(Debug, Default)]
pub struct SmartSnapper {
    boxes: Vec<RectI>,
}

impl SmartSnapper {
    pub fn clear(&mut self) {
        self.boxes.clear();
    }

    /// Processes BGRA pixel buffer (length = width * height * 4) in physical pixels.
    pub fn process_bgra(&mut self, bgra: &[u8], width: usize, height: usize, dpr: f64) {
        self.clear();
        if width < 32 || height < 32 || width > 32_768 || height > 32_768 {
            return;
        }
        let Some(needed) = width.checked_mul(height).and_then(|n| n.checked_mul(4)) else {
            return;
        };
        if bgra.len() < needed {
            return;
        }
        let dpr = if dpr.is_finite() && dpr > 0.0 {
            dpr
        } else {
            1.0
        };

        const SCALE: usize = 2;
        let w = width / SCALE;
        let h = height / SCALE;
        if w < 16 || h < 16 {
            return;
        }

        // 1. 1/2 fast downsample to grayscale (BT.601 integer approximation matching qGray)
        let mut gray = vec![0u8; w * h];
        for y in 0..h {
            let src_y = y * SCALE;
            let row_off = src_y * width * 4;
            let out_row = &mut gray[y * w..(y + 1) * w];
            for (x, out) in out_row.iter_mut().enumerate().take(w) {
                let idx = row_off + x * SCALE * 4;
                let b = bgra[idx] as u32;
                let g = bgra[idx + 1] as u32;
                let r = bgra[idx + 2] as u32;
                *out = ((r * 11 + g * 16 + b * 5) / 32) as u8;
            }
        }

        // 2. Sobel gradient & edge threshold (EDGE_THRESH = 28)
        let mut edges = vec![0u8; w * h];
        const EDGE_THRESH: i32 = 28;
        for y in 1..h - 1 {
            let prev = (y - 1) * w;
            let curr = y * w;
            let next = (y + 1) * w;
            for x in 1..w - 1 {
                let gx = (gray[prev + x + 1] as i32
                    + 2 * gray[curr + x + 1] as i32
                    + gray[next + x + 1] as i32)
                    - (gray[prev + x - 1] as i32
                        + 2 * gray[curr + x - 1] as i32
                        + gray[next + x - 1] as i32);
                let gy = (gray[next + x - 1] as i32
                    + 2 * gray[next + x] as i32
                    + gray[next + x + 1] as i32)
                    - (gray[prev + x - 1] as i32
                        + 2 * gray[prev + x] as i32
                        + gray[prev + x + 1] as i32);
                if gx.abs() + gy.abs() > EDGE_THRESH {
                    edges[curr + x] = 255;
                }
            }
        }

        // 3. Connected-region bounding box detection (step 2 BFS)
        let mut visited = vec![false; w * h];
        let mut raw_boxes = Vec::new();
        let mut queue: Vec<(usize, usize)> = Vec::with_capacity(1024);

        let mut y = 2usize;
        while y < h - 2 {
            let mut x = 2usize;
            while x < w - 2 {
                let idx = y * w + x;
                if !visited[idx] && edges[idx] == 0 {
                    let mut min_x = x;
                    let mut max_x = x;
                    let mut min_y = y;
                    let mut max_y = y;
                    queue.clear();
                    queue.push((x, y));
                    visited[idx] = true;

                    let mut head = 0usize;
                    let mut truncated = false;
                    while head < queue.len() {
                        if queue.len() >= 15_000 {
                            truncated = true;
                            break;
                        }
                        let (cx, cy) = queue[head];
                        head += 1;
                        if cx < min_x {
                            min_x = cx;
                        }
                        if cx > max_x {
                            max_x = cx;
                        }
                        if cy < min_y {
                            min_y = cy;
                        }
                        if cy > max_y {
                            max_y = cy;
                        }

                        let neighbors = [
                            (cx, cy.wrapping_sub(2)),
                            (cx, cy + 2),
                            (cx.wrapping_sub(2), cy),
                            (cx + 2, cy),
                        ];
                        for (nx, ny) in neighbors {
                            if nx < w && ny < h {
                                let nidx = ny * w + nx;
                                if !visited[nidx] && edges[nidx] == 0 {
                                    visited[nidx] = true;
                                    queue.push((nx, ny));
                                }
                            }
                        }
                    }

                    let bw = max_x - min_x + 1;
                    let bh = max_y - min_y + 1;
                    if !truncated && bw >= 12 && bh >= 10 && bw < w - 4 && bh < h - 4 {
                        let lx = ((min_x * SCALE) as f64 / dpr).round() as i32;
                        let ly = ((min_y * SCALE) as f64 / dpr).round() as i32;
                        let lw = ((bw * SCALE) as f64 / dpr).round() as i32;
                        let lh = ((bh * SCALE) as f64 / dpr).round() as i32;
                        raw_boxes.push(RectI::new(lx, ly, lw, lh));
                    }
                }
                x += 4;
            }
            y += 4;
        }

        // 4. Deduplicate boxes
        for b in raw_boxes {
            let duplicate = self.boxes.iter().any(|e| {
                (b.x - e.x).abs() < 6
                    && (b.y - e.y).abs() < 6
                    && (b.w - e.w).abs() < 10
                    && (b.h - e.h).abs() < 10
            });
            if !duplicate {
                self.boxes.push(b);
            }
        }

        let root_w = (width as f64 / dpr).round() as i32;
        let root_h = (height as f64 / dpr).round() as i32;
        self.boxes.push(RectI::new(0, 0, root_w, root_h));
    }

    pub fn find_candidates_at(&self, px: i32, py: i32) -> Vec<RectI> {
        let mut matched: Vec<RectI> = self
            .boxes
            .iter()
            .copied()
            .filter(|b| b.contains(px, py))
            .collect();
        matched.sort_by_key(|b| b.area());
        matched
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_snapper_detects_rectangle() {
        let w = 200;
        let h = 200;
        let mut bgra = vec![240u8; w * h * 4];
        // Draw a sharp dark rectangle inside [40..140, 50..130]
        for y in 50..130 {
            for x in 40..140 {
                let off = (y * w + x) * 4;
                bgra[off] = 30;
                bgra[off + 1] = 30;
                bgra[off + 2] = 30;
                bgra[off + 3] = 255;
            }
        }
        let mut snapper = SmartSnapper::default();
        snapper.process_bgra(&bgra, w, h, 1.0);
        let cands = snapper.find_candidates_at(90, 90);
        assert!(cands.len() >= 2, "expected inner box + root, got {cands:?}");
        assert!(cands[0].w >= 80 && cands[0].w <= 120);
        assert_eq!(cands.last().copied(), Some(RectI::new(0, 0, 200, 200)));
    }

    #[test]
    fn test_rect_and_snapper_edge_bounds() {
        let extreme = RectI::new(i32::MAX - 2, i32::MAX - 2, 100, 100);
        assert_eq!(extreme.right(), i32::MAX);
        assert_eq!(extreme.bottom(), i32::MAX);
        let neg = RectI::new(10, 10, i32::MIN, -20).normalized();
        assert!(neg.w >= 0 && neg.h >= 0);

        let mut snapper = SmartSnapper::default();
        snapper.process_bgra(&[], 0, 0, f64::NAN);
        assert!(snapper.find_candidates_at(0, 0).is_empty());
        snapper.process_bgra(&[0u8; 16], 100, 100, -1.0);
        assert!(snapper.find_candidates_at(10, 10).is_empty());

        // Solid large canvas must NOT generate truncated ghost boxes
        let solid = vec![200u8; 800 * 600 * 4];
        snapper.process_bgra(&solid, 800, 600, 1.0);
        let cands = snapper.find_candidates_at(400, 300);
        assert_eq!(cands, vec![RectI::new(0, 0, 800, 600)]);
    }
}
