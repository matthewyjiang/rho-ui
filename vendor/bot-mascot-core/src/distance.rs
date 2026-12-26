//! Distance from points to the nearest edge of a set of polygons.
//! Matches Open Bot Avatar's distance.ts.

use crate::path::{Bounds, EdgeBands, Point};

const SLACK: f64 = 1e-6;
const CELL: f64 = 4.0;
const TILE: usize = 16;

#[inline]
pub fn seg_dist2(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let dx = bx - ax;
    let dy = by - ay;
    let len = dx * dx + dy * dy;
    let mut t = if len > 0.0 {
        ((px - ax) * dx + (py - ay) * dy) / len
    } else {
        0.0
    };
    t = t.clamp(0.0, 1.0);
    let ex = ax + t * dx - px;
    let ey = ay + t * dy - py;
    ex * ex + ey * ey
}

#[derive(Debug, Clone, Copy)]
pub struct SampleGrid {
    pub x0: f64,
    pub y0: f64,
    pub step: f64,
    pub nx: usize,
    pub ny: usize,
}

#[derive(Debug, Clone)]
pub struct EdgeIndex {
    e: Vec<f64>,
    start: Vec<usize>,
    items: Vec<usize>,
    ox: f64,
    oy: f64,
    span: usize,
    count: usize,
}

struct WalkScratch {
    stamp: Vec<u32>,
    tags: u32,
    lists: Vec<usize>,
    d2: Vec<f64>,
    vx: Vec<f64>,
    vy: Vec<f64>,
    bx: f64,
    by: f64,
}

impl WalkScratch {
    fn new(count: usize) -> Self {
        let cap = (2 * count).max(16);
        let levels = 2 + (TILE as f64).log2().ceil() as usize;
        Self {
            stamp: vec![0; cap],
            tags: 0,
            lists: vec![0; levels * cap],
            d2: vec![0.0; cap],
            vx: vec![0.0; cap],
            vy: vec![0.0; cap],
            bx: 0.0,
            by: 0.0,
        }
    }
}

fn radius_of(step: f64, i0: usize, i1: usize, j0: usize, j1: usize) -> f64 {
    let im = (i0 + i1) >> 1;
    let jm = (j0 + j1) >> 1;
    step * ((im - i0).max(i1 - im) as f64).hypot((jm - j0).max(j1 - jm) as f64)
}

impl EdgeIndex {
    pub fn new(polys: &[Vec<Point>], b: Bounds) -> Self {
        let count: usize = polys.iter().map(|p| p.len()).sum();
        let mut e = vec![0.0; 5 * count];
        let ox = b.min_x - 4.0;
        let oy = b.min_y - 4.0;
        let span = (((b.max_x - b.min_x).max(b.max_y - b.min_y) + 8.0) / CELL).ceil() as usize + 1;

        let cx_of = |x: f64| -> usize {
            let q = ((x - ox) / CELL).floor();
            if q <= 0.0 {
                0
            } else if q >= (span - 1) as f64 {
                span - 1
            } else {
                q as usize
            }
        };
        let cy_of = |y: f64| -> usize {
            let q = ((y - oy) / CELL).floor();
            if q <= 0.0 {
                0
            } else if q >= (span - 1) as f64 {
                span - 1
            } else {
                q as usize
            }
        };

        let mut start = vec![0usize; span * span + 1];
        let mut items = Vec::new();
        let mut next = Vec::new();

        for place in [false, true] {
            if place {
                for q in 0..(span * span) {
                    start[q + 1] += start[q];
                }
                items = vec![0usize; start[span * span]];
                next = start[0..(span * span)].to_vec();
            }
            let mut k = 0usize;
            for poly in polys {
                let len = poly.len();
                if len == 0 {
                    continue;
                }
                let mut j = len - 1;
                for i in 0..len {
                    let ax = poly[j][0];
                    let ay = poly[j][1];
                    let bx = poly[i][0];
                    let by = poly[i][1];
                    let dx = bx - ax;
                    let dy = by - ay;
                    e[k] = ax;
                    e[k + 1] = ay;
                    e[k + 2] = dx;
                    e[k + 3] = dy;
                    e[k + 4] = dx * dx + dy * dy;

                    let cy0 = cy_of(ay.min(by));
                    let cy1 = cy_of(ay.max(by));
                    for cy in cy0..=cy1 {
                        let mut x0 = ax.min(bx);
                        let mut x1 = ax.max(bx);
                        if cy0 < cy1 && cy > 0 && cy < span - 1 {
                            let t0 = ((oy + cy as f64 * CELL - SLACK - ay) / dy).clamp(0.0, 1.0);
                            let t1 =
                                ((oy + (cy + 1) as f64 * CELL + SLACK - ay) / dy).clamp(0.0, 1.0);
                            x0 = (ax + t0 * dx).min(ax + t1 * dx) - SLACK;
                            x1 = (ax + t0 * dx).max(ax + t1 * dx) + SLACK;
                        }
                        let cx0 = cx_of(x0);
                        let cx1 = cx_of(x1);
                        for cx in cx0..=cx1 {
                            if place {
                                let cell = cy * span + cx;
                                items[next[cell]] = k;
                                next[cell] += 1;
                            } else {
                                start[cy * span + cx + 1] += 1;
                            }
                        }
                    }
                    j = i;
                    k += 5;
                }
            }
        }
        Self {
            e,
            start,
            items,
            ox,
            oy,
            span,
            count,
        }
    }

    #[inline]
    fn cx(&self, x: f64) -> usize {
        let q = ((x - self.ox) / CELL).floor();
        if q <= 0.0 {
            0
        } else if q >= (self.span - 1) as f64 {
            self.span - 1
        } else {
            q as usize
        }
    }

    #[inline]
    fn cy(&self, y: f64) -> usize {
        let q = ((y - self.oy) / CELL).floor();
        if q <= 0.0 {
            0
        } else if q >= (self.span - 1) as f64 {
            self.span - 1
        } else {
            q as usize
        }
    }

    pub fn distance(&self, x: f64, y: f64) -> f64 {
        let bx = self.cx(x) as isize;
        let by = self.cy(y) as isize;
        let span = self.span as isize;
        let mut best = f64::INFINITY;
        for r in 0..span {
            let mut cy = by - r;
            while cy <= by + r {
                if cy >= 0 && cy < span {
                    let edge_row = cy == by - r || cy == by + r;
                    let step = if edge_row || r == 0 { 1 } else { 2 * r };
                    let mut cx = bx - r;
                    while cx <= bx + r {
                        if cx >= 0 && cx < span {
                            let b = (cy * span + cx) as usize;
                            for q in self.start[b]..self.start[b + 1] {
                                let k = self.items[q];
                                let ax = self.e[k];
                                let ay = self.e[k + 1];
                                let dx = self.e[k + 2];
                                let dy = self.e[k + 3];
                                let len = self.e[k + 4];
                                let mut t = if len > 0.0 {
                                    ((x - ax) * dx + (y - ay) * dy) / len
                                } else {
                                    0.0
                                };
                                t = t.clamp(0.0, 1.0);
                                let ex = ax + t * dx - x;
                                let ey = ay + t * dy - y;
                                let d = ex * ex + ey * ey;
                                if d < best {
                                    best = d;
                                }
                            }
                        }
                        cx += step;
                    }
                }
                cy += 1;
            }
            let reach = r as f64 * CELL - SLACK;
            if reach > 0.0 && best <= reach * reach {
                break;
            }
        }
        best.sqrt()
    }

    pub fn distances(&self, g: SampleGrid) -> Vec<f64> {
        let mut out = vec![0.0; g.nx * g.ny];
        let mut scratch = WalkScratch::new(self.count);
        let mut j0 = 0;
        while j0 < g.ny {
            let mut i0 = 0;
            while i0 < g.nx {
                let i1 = g.nx.min(i0 + TILE) - 1;
                let j1 = g.ny.min(j0 + TILE) - 1;
                let im = (i0 + i1) >> 1;
                let jm = (j0 + j1) >> 1;
                let x = g.x0 + im as f64 * g.step;
                let y = g.y0 + jm as f64 * g.step;
                let reach = self.distance(x, y) + 2.0 * radius_of(g.step, i0, i1, j0, j1) + SLACK;
                let hi = self.collect(&mut scratch, x, y, reach);
                self.fill(&mut scratch, &g, &mut out, i0, i1, j0, j1, 0, hi);
                i0 += TILE;
            }
            j0 += TILE;
        }
        out
    }

    pub fn widest(&self, g: SampleGrid, rows: &EdgeBands) -> f64 {
        let mut scratch = WalkScratch::new(self.count);
        let mut tiles: Vec<(usize, usize, usize, usize)> = Vec::new();
        let mut j0 = 0;
        while j0 < g.ny {
            let mut i0 = 0;
            while i0 < g.nx {
                tiles.push((i0, g.nx.min(i0 + TILE) - 1, j0, g.ny.min(j0 + TILE) - 1));
                i0 += TILE;
            }
            j0 += TILE;
        }
        let mut middles = vec![0.0; tiles.len()];
        let mut best = 0.0f64;
        for (idx, &(i0, i1, j0, j1)) in tiles.iter().enumerate() {
            let x = g.x0 + ((i0 + i1) >> 1) as f64 * g.step;
            let y = g.y0 + ((j0 + j1) >> 1) as f64 * g.step;
            let d = self.distance(x, y);
            middles[idx] = d;
            if d > best && rows.inside_row_at(x, y) {
                best = d;
            }
        }
        for (idx, &(i0, i1, j0, j1)) in tiles.iter().enumerate() {
            let x = g.x0 + ((i0 + i1) >> 1) as f64 * g.step;
            let y = g.y0 + ((j0 + j1) >> 1) as f64 * g.step;
            let d = middles[idx];
            let radius = radius_of(g.step, i0, i1, j0, j1);
            if d + radius + SLACK < best {
                continue;
            }
            let whole = d > radius + SLACK;
            if whole && !rows.inside_row_at(x, y) {
                continue;
            }
            let hi = self.collect(&mut scratch, x, y, d + 2.0 * radius + SLACK);
            best = self.peak(&mut scratch, &g, rows, best, whole, i0, i1, j0, j1, 0, hi);
        }
        best
    }

    fn collect(&self, s: &mut WalkScratch, x: f64, y: f64, reach: f64) -> usize {
        if s.tags >= 0x7fff_ff00 {
            s.stamp.fill(0);
            s.tags = 0;
        }
        s.tags += 1;
        let tag = s.tags;
        let mut n = 0;
        let cx0 = self.cx(x - reach);
        let cx1 = self.cx(x + reach);
        let cy0 = self.cy(y - reach);
        let cy1 = self.cy(y + reach);
        for cy in cy0..=cy1 {
            for cx in cx0..=cx1 {
                let b = cy * self.span + cx;
                for q in self.start[b]..self.start[b + 1] {
                    let k = self.items[q];
                    let edge_idx = k / 5;
                    if s.stamp[edge_idx] == tag {
                        continue;
                    }
                    s.stamp[edge_idx] = tag;
                    s.lists[n] = k;
                    n += 1;
                }
            }
        }
        n
    }

    fn nearest(&self, s: &WalkScratch, lo: usize, hi: usize, x: f64, y: f64) -> f64 {
        let mut best = f64::INFINITY;
        for q in lo..hi {
            let k = s.lists[q];
            let ax = self.e[k];
            let ay = self.e[k + 1];
            let dx = self.e[k + 2];
            let dy = self.e[k + 3];
            let len = self.e[k + 4];
            let mut t = if len > 0.0 {
                ((x - ax) * dx + (y - ay) * dy) / len
            } else {
                0.0
            };
            t = t.clamp(0.0, 1.0);
            let ex = ax + t * dx - x;
            let ey = ay + t * dy - y;
            let d = ex * ex + ey * ey;
            if d < best {
                best = d;
            }
        }
        best
    }

    fn survey(&self, s: &mut WalkScratch, lo: usize, hi: usize, x: f64, y: f64) -> f64 {
        let mut best = f64::INFINITY;
        for q in lo..hi {
            let k = s.lists[q];
            let ax = self.e[k];
            let ay = self.e[k + 1];
            let dx = self.e[k + 2];
            let dy = self.e[k + 3];
            let len = self.e[k + 4];
            let mut t = if len > 0.0 {
                ((x - ax) * dx + (y - ay) * dy) / len
            } else {
                0.0
            };
            t = t.clamp(0.0, 1.0);
            let ex = ax + t * dx - x;
            let ey = ay + t * dy - y;
            let d = ex * ex + ey * ey;
            let idx = q - lo;
            s.d2[idx] = d;
            s.vx[idx] = ex;
            s.vy[idx] = ey;
            if d < best {
                best = d;
                s.bx = ex;
                s.by = ey;
            }
        }
        best
    }

    fn narrow(&self, s: &mut WalkScratch, lo: usize, hi: usize, d: f64, radius: f64) -> usize {
        let ball = d + 2.0 * radius + SLACK;
        let bend = if d > 0.0 {
            (radius * radius) / (2.0 * d)
        } else {
            f64::INFINITY
        };
        let ux = if d > 0.0 { s.bx / d } else { 0.0 };
        let uy = if d > 0.0 { s.by / d } else { 0.0 };
        let mut end = hi;
        for q in lo..hi {
            let idx = q - lo;
            let far2 = s.d2[idx];
            if far2 > ball * ball {
                continue;
            }
            if bend < 2.0 * radius {
                let far = far2.sqrt();
                let wx = s.vx[idx] / far - ux;
                let wy = s.vy[idx] / far - uy;
                if far - d > (wx * wx + wy * wy).sqrt() * radius + bend + SLACK {
                    continue;
                }
            }
            if end >= s.lists.len() {
                s.lists.resize(s.lists.len() * 2, 0);
            }
            s.lists[end] = s.lists[q];
            end += 1;
        }
        end
    }

    #[allow(clippy::too_many_arguments)]
    fn fill(
        &self,
        s: &mut WalkScratch,
        g: &SampleGrid,
        out: &mut [f64],
        i0: usize,
        i1: usize,
        j0: usize,
        j1: usize,
        lo: usize,
        hi: usize,
    ) {
        if (i1 - i0 < 2 && j1 - j0 < 2) || hi - lo < 2 {
            for j in j0..=j1 {
                for i in i0..=i1 {
                    out[j * g.nx + i] = self
                        .nearest(
                            s,
                            lo,
                            hi,
                            g.x0 + i as f64 * g.step,
                            g.y0 + j as f64 * g.step,
                        )
                        .sqrt();
                }
            }
            return;
        }
        let im = (i0 + i1) >> 1;
        let jm = (j0 + j1) >> 1;
        let d = self
            .survey(
                s,
                lo,
                hi,
                g.x0 + im as f64 * g.step,
                g.y0 + jm as f64 * g.step,
            )
            .sqrt();
        out[jm * g.nx + im] = d;
        let end = self.narrow(s, lo, hi, d, radius_of(g.step, i0, i1, j0, j1));
        self.fill(s, g, out, i0, im, j0, jm, hi, end);
        if im < i1 {
            self.fill(s, g, out, im + 1, i1, j0, jm, hi, end);
        }
        if jm < j1 {
            self.fill(s, g, out, i0, im, jm + 1, j1, hi, end);
            if im < i1 {
                self.fill(s, g, out, im + 1, i1, jm + 1, j1, hi, end);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn peak(
        &self,
        s: &mut WalkScratch,
        g: &SampleGrid,
        rows: &EdgeBands,
        mut best: f64,
        mut whole: bool,
        i0: usize,
        i1: usize,
        j0: usize,
        j1: usize,
        lo: usize,
        hi: usize,
    ) -> f64 {
        if (i1 - i0 < 2 && j1 - j0 < 2) || hi - lo < 2 {
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let x = g.x0 + i as f64 * g.step;
                    let y = g.y0 + j as f64 * g.step;
                    let d = self.nearest(s, lo, hi, x, y).sqrt();
                    if d > best && (whole || rows.inside_row_at(x, y)) {
                        best = d;
                    }
                }
            }
            return best;
        }
        let im = (i0 + i1) >> 1;
        let jm = (j0 + j1) >> 1;
        let x = g.x0 + im as f64 * g.step;
        let y = g.y0 + jm as f64 * g.step;
        let d = self.survey(s, lo, hi, x, y).sqrt();
        let radius = radius_of(g.step, i0, i1, j0, j1);
        if d + radius + SLACK < best {
            return best;
        }
        if !whole && d > radius + SLACK {
            if !rows.inside_row_at(x, y) {
                return best;
            }
            whole = true;
        }
        if d > best && (whole || rows.inside_row_at(x, y)) {
            best = d;
        }
        let end = self.narrow(s, lo, hi, d, radius);
        best = self.peak(s, g, rows, best, whole, i0, im, j0, jm, hi, end);
        if im < i1 {
            best = self.peak(s, g, rows, best, whole, im + 1, i1, j0, jm, hi, end);
        }
        if jm < j1 {
            best = self.peak(s, g, rows, best, whole, i0, im, jm + 1, j1, hi, end);
            if im < i1 {
                best = self.peak(s, g, rows, best, whole, im + 1, i1, jm + 1, j1, hi, end);
            }
        }
        best
    }
}
