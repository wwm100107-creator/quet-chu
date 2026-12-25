//! Điểm đặc trưng kiểu SIFT (Lowe 2004) viết thuần Rust: không mạng nơ-ron, chỉ đạo hàm ảnh.
use crate::img::Gray;
use std::f32::consts::TAU;

pub struct Feature {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub angle: f32,
    pub desc: [u8; 128],
}

const S: usize = 3;
const SIGMA: f32 = 1.6;
const CONTRAST: f32 = 0.010;
const EDGE: f32 = 10.0;

/// `mask` (cùng cỡ ảnh) chọn vùng được phép có điểm đặc trưng.
pub fn detect(g: &Gray, mask: &Gray, max_side: usize, max_features: usize) -> Vec<Feature> {
    let side = g.w.max(g.h);
    let f = (max_side as f32 / side as f32).min(2.0);
    let (w, h) = ((g.w as f32 * f) as usize, (g.h as f32 * f) as usize);
    let base = if (f - 1.0).abs() < 0.02 { g.clone() } else { g.resize(w, h) };
    let f = base.w as f32 / g.w as f32;
    let mut cur = base.blur((SIGMA * SIGMA - 0.25 * f.max(1.0).powi(2)).max(0.1).sqrt());
    let k = 2f32.powf(1.0 / S as f32);
    let mut raw: Vec<(f32, Feature)> = Vec::new();
    let mut oct = 0u32;
    while cur.w.min(cur.h) >= 32 && oct < 6 {
        let mut gs = vec![cur];
        let mut sig = SIGMA;
        for i in 1..S + 3 {
            let next = sig * k;
            let b = gs[i - 1].blur((next * next - sig * sig).sqrt());
            gs.push(b);
            sig = next;
        }
        let dog: Vec<Gray> = gs
            .windows(2)
            .map(|p| Gray { w: p[0].w, h: p[0].h, d: p[1].d.iter().zip(&p[0].d).map(|(a, b)| a - b).collect() })
            .collect();
        let up = (1u32 << oct) as f32 / f;
        // Đổi cỡ ảnh tính theo tâm điểm ảnh, nên toạ độ quy về ảnh gốc phải cộng thêm phần lệch tâm.
        extrema(&gs, &dog, up, 0.5 / f - 0.5, mask, &mut raw);
        let half = &gs[S];
        cur = Gray {
            w: half.w / 2,
            h: half.h / 2,
            d: (0..half.h / 2).flat_map(|y| (0..half.w / 2).map(move |x| half.at(x * 2, y * 2))).collect(),
        };
        oct += 1;
    }
    spread(raw, g.w as f32, g.h as f32, max_features)
}

/// Giữ điểm mạnh nhất nhưng rải đều trên ảnh, để một góc nhiều chữ không chiếm hết.
fn spread(mut raw: Vec<(f32, Feature)>, w: f32, h: f32, max: usize) -> Vec<Feature> {
    raw.sort_by(|a, b| b.0.total_cmp(&a.0));
    if raw.len() <= max {
        return raw.into_iter().map(|r| r.1).collect();
    }
    let (nx, ny) = (8usize, 16usize);
    let quota = max / (nx * ny) + 1;
    let mut cnt = vec![0usize; nx * ny];
    let (mut keep, mut rest) = (Vec::with_capacity(max), Vec::new());
    for (_, ft) in raw {
        let c = ((ft.y / h * ny as f32) as usize).min(ny - 1) * nx + ((ft.x / w * nx as f32) as usize).min(nx - 1);
        if cnt[c] < quota && keep.len() < max {
            cnt[c] += 1;
            keep.push(ft);
        } else {
            rest.push(ft);
        }
    }
    let need = max - keep.len();
    keep.extend(rest.into_iter().take(need));
    keep
}

fn extrema(gs: &[Gray], dog: &[Gray], up: f32, shift: f32, mask: &Gray, out: &mut Vec<(f32, Feature)>) {
    let (w, h) = (dog[0].w, dog[0].h);
    let b = 6usize;
    if w <= 2 * b || h <= 2 * b {
        return;
    }
    for s in 1..=S {
        let (p, c, n) = (&dog[s - 1].d, &dog[s].d, &dog[s + 1].d);
        for y in b..h - b {
            for x in b..w - b {
                let i = y * w + x;
                let v = c[i];
                if v.abs() < CONTRAST * 0.6 {
                    continue;
                }
                let is_ext = {
                    let mut ok = true;
                    'o: for l in [c, p, n] {
                        for yy in [i - w, i, i + w] {
                            for j in yy - 1..=yy + 1 {
                                let q = l[j];
                                if (v > 0.0 && q > v) || (v < 0.0 && q < v) {
                                    ok = false;
                                    break 'o;
                                }
                            }
                        }
                    }
                    ok
                };
                if !is_ext {
                    continue;
                }
                let dx = (c[i + 1] - c[i - 1]) * 0.5;
                let dy = (c[i + w] - c[i - w]) * 0.5;
                let ds = (n[i] - p[i]) * 0.5;
                let dxx = c[i + 1] + c[i - 1] - 2.0 * v;
                let dyy = c[i + w] + c[i - w] - 2.0 * v;
                let dss = n[i] + p[i] - 2.0 * v;
                let dxy = (c[i + w + 1] - c[i + w - 1] - c[i - w + 1] + c[i - w - 1]) * 0.25;
                let (tr, det) = (dxx + dyy, dxx * dyy - dxy * dxy);
                if det <= 0.0 || tr * tr * EDGE >= (EDGE + 1.0).powi(2) * det {
                    continue;
                }
                let ox = (-(dyy * dx - dxy * dy) / det).clamp(-0.6, 0.6);
                let oy = (-(dxx * dy - dxy * dx) / det).clamp(-0.6, 0.6);
                let os = if dss.abs() > 1e-9 { (-ds / dss).clamp(-0.6, 0.6) } else { 0.0 };
                let val = v + 0.5 * (dx * ox + dy * oy + ds * os);
                if val.abs() < CONTRAST {
                    continue;
                }
                let (fx, fy) = (x as f32 + ox, y as f32 + oy);
                let (gx, gy) = (fx * up + shift, fy * up + shift);
                let (mx, my) = ((gx.max(0.0) as usize).min(mask.w - 1), (gy.max(0.0) as usize).min(mask.h - 1));
                if mask.at(mx, my) < 0.5 {
                    continue;
                }
                let sig = SIGMA * 2f32.powf((s as f32 + os) / S as f32);
                let im = &gs[s];
                for angle in orientations(im, fx, fy, sig) {
                    if let Some(desc) = describe(im, fx, fy, sig, angle) {
                        out.push((val.abs(), Feature { x: gx, y: gy, size: sig * up, angle, desc }));
                    }
                }
            }
        }
    }
}

#[inline]
fn grad(g: &Gray, x: i32, y: i32) -> Option<(f32, f32)> {
    if x < 1 || y < 1 || x >= g.w as i32 - 1 || y >= g.h as i32 - 1 {
        return None;
    }
    let i = y as usize * g.w + x as usize;
    Some((g.d[i + 1] - g.d[i - 1], g.d[i + g.w] - g.d[i - g.w]))
}

fn orientations(g: &Gray, x: f32, y: f32, sig: f32) -> Vec<f32> {
    let sw = 1.5 * sig;
    let r = (3.0 * sw).round() as i32;
    let mut hist = [0.0f32; 36];
    for j in -r..=r {
        for i in -r..=r {
            if let Some((dx, dy)) = grad(g, x.round() as i32 + i, y.round() as i32 + j) {
                let wt = (-((i * i + j * j) as f32) / (2.0 * sw * sw)).exp();
                let a = dy.atan2(dx).rem_euclid(TAU);
                hist[((a / TAU * 36.0) as usize) % 36] += wt * dx.hypot(dy);
            }
        }
    }
    for _ in 0..4 {
        let h = hist;
        for i in 0..36 {
            hist[i] = (h[(i + 35) % 36] + h[i] + h[(i + 1) % 36]) / 3.0;
        }
    }
    let mx = hist.iter().cloned().fold(0.0, f32::max);
    let mut out = Vec::new();
    for i in 0..36 {
        let (l, c, r) = (hist[(i + 35) % 36], hist[i], hist[(i + 1) % 36]);
        if c >= 0.8 * mx && c > l && c >= r && out.len() < 2 {
            let off = 0.5 * (l - r) / (l - 2.0 * c + r).min(-1e-12);
            out.push(((i as f32 + 0.5 + off) / 36.0 * TAU).rem_euclid(TAU));
        }
    }
    out
}

fn describe(g: &Gray, x: f32, y: f32, sig: f32, angle: f32) -> Option<[u8; 128]> {
    let cell = 3.0 * sig;
    let r = (cell * 2.5 * std::f32::consts::SQRT_2).round() as i32;
    let (sn, cs) = angle.sin_cos();
    let mut h = [0.0f32; 128];
    let mut total = 0.0;
    for j in -r..=r {
        for i in -r..=r {
            let (fi, fj) = (i as f32, j as f32);
            let u = (cs * fi + sn * fj) / cell;
            let v = (-sn * fi + cs * fj) / cell;
            let (bx, by) = (u + 1.5, v + 1.5);
            if bx <= -1.0 || by <= -1.0 || bx >= 4.0 || by >= 4.0 {
                continue;
            }
            let Some((dx, dy)) = grad(g, x.round() as i32 + i, y.round() as i32 + j) else { continue };
            let m = dx.hypot(dy) * (-(u * u + v * v) / 8.0).exp();
            let o = (dy.atan2(dx) - angle).rem_euclid(TAU) / TAU * 8.0;
            let (x0, y0, o0) = (bx.floor(), by.floor(), o.floor());
            let (dxf, dyf, dof) = (bx - x0, by - y0, o - o0);
            for (yy, wy) in [(y0 as i32, 1.0 - dyf), (y0 as i32 + 1, dyf)] {
                if !(0..4).contains(&yy) {
                    continue;
                }
                for (xx, wx) in [(x0 as i32, 1.0 - dxf), (x0 as i32 + 1, dxf)] {
                    if !(0..4).contains(&xx) {
                        continue;
                    }
                    for (oo, wo) in [(o0 as usize % 8, 1.0 - dof), ((o0 as usize + 1) % 8, dof)] {
                        h[(yy as usize * 4 + xx as usize) * 8 + oo] += m * wy * wx * wo;
                    }
                }
            }
            total += m;
        }
    }
    if total < 1e-6 {
        return None;
    }
    for clip in [0.2f32, 1.0] {
        let n = h.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
        h.iter_mut().for_each(|v| *v = (*v / n).min(clip));
    }
    Some(h.map(|v| (v * 512.0).min(255.0) as u8))
}

#[inline(always)]
fn d2(a: &[u8; 128], b: &[u8; 128]) -> i32 {
    let mut s = 0i32;
    for i in 0..128 {
        let d = a[i] as i16 - b[i] as i16;
        s += d as i32 * d as i32;
    }
    s
}

/// Cặp điểm giống nhau nhất theo phép thử tỉ lệ của Lowe.
pub fn match_features(a: &[Feature], b: &[Feature], ratio: f32) -> Vec<(usize, usize)> {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: đã kiểm tra CPU có AVX2 ngay phía trên.
        return unsafe { match_avx2(a, b, ratio) };
    }
    match_impl(a, b, ratio)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn match_avx2(a: &[Feature], b: &[Feature], ratio: f32) -> Vec<(usize, usize)> {
    match_impl(a, b, ratio)
}

#[inline(always)]
fn match_impl(a: &[Feature], b: &[Feature], ratio: f32) -> Vec<(usize, usize)> {
    let r2 = ratio * ratio;
    let mut out = Vec::new();
    for (i, fa) in a.iter().enumerate() {
        let (mut b1, mut b2, mut bi) = (i32::MAX, i32::MAX, 0);
        for (j, fb) in b.iter().enumerate() {
            let d = d2(&fa.desc, &fb.desc);
            if d < b1 {
                // Hai hướng của cùng một điểm không được tính là đối thủ của nhau.
                if b1 != i32::MAX && (b[bi].x - fb.x).hypot(b[bi].y - fb.y) > 2.0 {
                    b2 = b1;
                }
                b1 = d;
                bi = j;
            } else if d < b2 && (b[bi].x - fb.x).hypot(b[bi].y - fb.y) > 2.0 {
                b2 = d;
            }
        }
        if b1 < 90_000 && (b1 as f32) < r2 * b2 as f32 {
            out.push((i, bi));
        }
    }
    out
}

/// Khớp có hướng dẫn: đã biết gần đúng `h` (a -> b), chỉ tìm quanh vị trí dự đoán.
/// Chữ lặp lại ở nơi khác không còn gây nhầm, nên được nhiều cặp đúng hơn hẳn.
pub fn guided(a: &[Feature], b: &[Feature], h: &crate::geom::Mat3, radius: f32) -> Vec<(usize, usize)> {
    let cell = radius.max(8.0);
    let mut grid: std::collections::HashMap<(i32, i32), Vec<usize>> = std::collections::HashMap::new();
    for (j, f) in b.iter().enumerate() {
        grid.entry(((f.x / cell) as i32, (f.y / cell) as i32)).or_default().push(j);
    }
    let mut out = Vec::new();
    for (i, f) in a.iter().enumerate() {
        let p = (f.x as f64, f.y as f64);
        let (q, s) = (h.apply(p), h.local_scale(p) as f32);
        let e = h.apply((p.0 + 4.0 * f.angle.cos() as f64, p.1 + 4.0 * f.angle.sin() as f64));
        let ang = ((e.1 - q.1) as f32).atan2((e.0 - q.0) as f32);
        let (qx, qy) = (q.0 as f32, q.1 as f32);
        let (cx, cy) = ((qx / cell).floor() as i32, (qy / cell).floor() as i32);
        let mut best = (120_000, usize::MAX);
        for gy in cy - 1..=cy + 1 {
            for gx in cx - 1..=cx + 1 {
                for &j in grid.get(&(gx, gy)).map(Vec::as_slice).unwrap_or(&[]) {
                    let g = &b[j];
                    let da = (g.angle - ang + 9.0 * std::f32::consts::PI).rem_euclid(TAU) - std::f32::consts::PI;
                    if (g.x - qx).hypot(g.y - qy) > radius || da.abs() > 0.45 || (g.size / (f.size * s)).ln().abs() > 0.4 {
                        continue;
                    }
                    let d = d2(&f.desc, &g.desc);
                    if d < best.0 {
                        best = (d, j);
                    }
                }
            }
        }
        if best.1 != usize::MAX {
            out.push((i, best.1));
        }
    }
    out
}
