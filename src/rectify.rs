//! Nắn trang: đo độ nghiêng của dòng chữ ở từng vùng, rồi kéo mọi dòng về nằm ngang.
use crate::img::Gray;
use crate::mosaic::robust_fit;
use rayon::prelude::*;

pub struct Rectified {
    pub img: Gray,
    /// Tỉ lệ phóng ngang so với dọc còn tuỳ chọn khi đọc chữ.
    pub slope_range: (f64, f64),
    pub pose: Pose,
}

/// Mỗi điểm của trang đã nắn lấy từ đâu trên ảnh trước khi nắn; dùng để nắn lại bản màu y như vậy.
pub struct Pose {
    /// Hoành độ (trên ảnh thu nhỏ) của từng cột; rỗng nghĩa là không nắn gì.
    xs: Vec<f64>,
    maps: Vec<Map>,
    shift: f64,
    f: f64,
    off: (usize, usize),
}

impl Pose {
    fn row(maps: &[Map], shift: f64, x: f64, v: f64) -> f64 {
        maps.iter().rev().fold(if maps.len() == 1 { v + shift } else { v }, |v, mp| mp.at(x, v))
    }

    pub fn at(&self, u: f64, v: f64) -> (f64, f64) {
        let (u, v) = (u + self.off.0 as f64, v + self.off.1 as f64);
        if self.xs.is_empty() {
            return (u, v);
        }
        let i = (u.max(0.0) as usize).min(self.xs.len() - 2);
        let x = self.xs[i] + (self.xs[i + 1] - self.xs[i]) * (u - i as f64);
        (x / self.f, Pose::row(&self.maps, self.shift, x, v * self.f) / self.f)
    }
}

/// Trường độ nghiêng dạng đa thức theo (x, y) đã chuẩn hoá.
struct Slope {
    /// Hiệu chỉnh cục bộ trên lưới, dùng ở các vòng cuối thay cho đa thức.
    grid: Vec<f64>,
    c: Vec<f64>,
    dx: usize,
    dy: usize,
    w: f64,
    h: f64,
}

const GX: usize = 48;
const GY: usize = 32;

/// Trung bình có trọng số quanh từng nút lưới. Nơi không có chữ thì kéo về 0 (không đổi gì).
fn local(t: &[(f64, f64, f64, f64)], w: f64, h: f64) -> Slope {
    let (bx, by) = (w / 26.0, h / 14.0);
    let mean = t.iter().map(|p| p.3).sum::<f64>() / t.len().max(1) as f64;
    let grid = (0..GX * GY)
        .into_par_iter()
        .map(|k| {
            let (x, y) = ((k % GX) as f64 / (GX - 1) as f64 * w, (k / GX) as f64 / (GY - 1) as f64 * h);
            let near: Vec<(f64, f64)> = t
                .iter()
                .filter_map(|p| {
                    let d = ((p.0 - x) / bx).powi(2) + ((p.1 - y) / by).powi(2);
                    (d < 9.0).then(|| (p.2, p.3 * (-0.5 * d).exp()))
                })
                .collect();
            // Hai lượt: lượt sau giảm ảnh hưởng của ô đo lạc.
            let avg = |c: Option<f64>| {
                let (mut s, mut n) = (0.0, 0.35 * mean);
                for (v, wt) in &near {
                    let wt = c.map_or(*wt, |c| wt / (1.0 + ((v - c) / 0.03).powi(2)));
                    s += v * wt;
                    n += wt;
                }
                s / n
            };
            avg(Some(avg(None)))
        })
        .collect();
    Slope { grid, c: Vec::new(), dx: 0, dy: 0, w, h }
}

fn mono(x: f64, y: f64, dx: usize, dy: usize) -> Vec<f64> {
    let mut v = Vec::with_capacity((dx + 1) * (dy + 1));
    for j in 0..=dy {
        for i in 0..=dx {
            v.push(x.powi(i as i32) * y.powi(j as i32));
        }
    }
    v
}

impl Slope {
    fn at(&self, x: f64, y: f64) -> f64 {
        if !self.grid.is_empty() {
            let fx = (x / self.w * (GX - 1) as f64).clamp(0.0, (GX - 1) as f64 - 1e-6);
            let fy = (y / self.h * (GY - 1) as f64).clamp(0.0, (GY - 1) as f64 - 1e-6);
            let (i, j) = (fx as usize, fy as usize);
            let (a, b) = (fx - i as f64, fy - j as f64);
            let g = |i: usize, j: usize| self.grid[j * GX + i];
            return (g(i, j) * (1.0 - a) + g(i + 1, j) * a) * (1.0 - b) + (g(i, j + 1) * (1.0 - a) + g(i + 1, j + 1) * a) * b;
        }
        // Ngoài vùng có chữ thì giữ giá trị ở mép, tránh đa thức vọt lên.
        let (u, v) = ((x / self.w * 2.0 - 1.0).clamp(-1.0, 1.0), (y / self.h * 2.0 - 1.0).clamp(-1.05, 1.05));
        mono(u, v, self.dx, self.dy).iter().zip(&self.c).map(|(a, b)| a * b).sum()
    }
}

/// Đo độ nghiêng: chiếu mực theo nhiều hướng, hướng đúng cho biểu đồ nhấp nhô mạnh nhất.
fn measure(ink: &Gray, win: usize, step: usize, lo: f64, hi: f64, ds: f64) -> Vec<(f64, f64, f64, f64)> {
    let (w, h) = (ink.w, ink.h);
    let centers: Vec<(usize, usize)> = (step / 2..h).step_by(step).flat_map(|y| (step / 2..w).step_by(step).map(move |x| (x, y))).collect();
    centers
        .par_iter()
        .filter_map(|&(cx, cy)| {
            let r = win as i32 / 2;
            let mut px: Vec<(f32, f32, f32)> = Vec::new();
            let mut mass = 0.0f32;
            for j in -r..=r {
                let y = cy as i32 + j;
                if y < 0 || y >= h as i32 {
                    continue;
                }
                for i in -r..=r {
                    let x = cx as i32 + i;
                    if x < 0 || x >= w as i32 {
                        continue;
                    }
                    let v = ink.at(x as usize, y as usize);
                    if v > 0.05 {
                        let wt = (1.0 - (i as f32 / r as f32).powi(2)) * (1.0 - (j as f32 / r as f32).powi(2));
                        px.push((i as f32, j as f32, v * wt));
                        mass += v * wt;
                    }
                }
            }
            if mass < (win * win) as f32 * 0.008 {
                return None;
            }
            let n = (hi - lo) / ds;
            let n = n.round() as usize + 1;
            let mut prof = vec![0.0f32; 4 * win + 8];
            let mut sc = Vec::with_capacity(n);
            for k in 0..n {
                let m = (lo + k as f64 * ds) as f32;
                prof.fill(0.0);
                for &(i, j, v) in &px {
                    let t = j - m * i + (2 * win) as f32;
                    let t = t.clamp(0.0, (4 * win + 6) as f32);
                    let f = t.floor();
                    prof[f as usize] += v * (1.0 - (t - f));
                    prof[f as usize + 1] += v * (t - f);
                }
                sc.push(prof.windows(3).map(|p| (p[2] - p[0]).powi(2)).sum::<f32>() as f64);
            }
            let b = (0..n).max_by(|&i, &j| sc[i].total_cmp(&sc[j]))?;
            if b == 0 || b == n - 1 {
                return None;
            }
            let mut srt = sc.clone();
            srt.sort_by(f64::total_cmp);
            let med = srt[n / 2].max(1e-9);
            let conf = (sc[b] / med - 1.0).min(6.0);
            if conf < 0.25 {
                return None;
            }
            let (l, c, r2) = (sc[b - 1], sc[b], sc[b + 1]);
            let off = 0.5 * (l - r2) / (l - 2.0 * c + r2).min(-1e-12);
            Some((cx as f64, cy as f64, lo + (b as f64 + off) * ds, conf * (mass as f64).sqrt()))
        })
        .collect()
}

fn fit(t: &[(f64, f64, f64, f64)], w: f64, h: f64, dx: usize, dy: usize, scale: f64) -> Option<Slope> {
    if t.len() < 3 {
        return None;
    }
    let pts: Vec<_> = t.iter().map(|p| (mono(p.0 / w * 2.0 - 1.0, p.1 / h * 2.0 - 1.0, dx, dy), p.2, p.3)).collect();
    let mut ridge = Vec::new();
    for j in 0..=dy {
        for i in 0..=dx {
            // Phạt nhẹ theo chiều ngang (gáy sách cong gắt), nặng hơn theo chiều dọc.
            ridge.push(if i + j == 0 { 0.0 } else { 6e-5 * 2.2f64.powi(i as i32) * 5f64.powi(j as i32) });
        }
    }
    Some(Slope { grid: Vec::new(), c: robust_fit(&pts, &ridge, scale)?, dx, dy, w, h })
}

/// Lưới ánh xạ: hàng `v` ở cột tham chiếu -> tung độ thật tại mỗi cột.
struct Map {
    step: f64,
    nx: usize,
    nv: usize,
    v0: f64,
    y: Vec<f64>,
}

impl Map {
    fn build(s: &Slope, xref: f64) -> Map {
        let step = 6.0;
        let nx = (s.w / step).ceil() as usize + 2;
        let v0 = -0.6 * s.h;
        let nv = (2.2 * s.h / step).ceil() as usize + 2;
        let ir = (xref / step).round() as usize;
        let mut y = vec![0.0; nx * nv];
        y.par_chunks_mut(nx).enumerate().for_each(|(k, row)| {
            let v = v0 + k as f64 * step;
            row[ir.min(nx - 1)] = v;
            let mut go = |from: usize, to: usize, d: f64| {
                let x = from as f64 * step;
                let y0 = row[from];
                let k1 = s.at(x, y0);
                let k2 = s.at(x + d * step * 0.5, y0 + d * step * 0.5 * k1);
                row[to] = y0 + d * step * k2;
            };
            for i in ir..nx - 1 {
                go(i, i + 1, 1.0);
            }
            for i in (1..=ir).rev() {
                go(i, i - 1, -1.0);
            }
        });
        Map { step, nx, nv, v0, y }
    }

    fn at(&self, x: f64, v: f64) -> f64 {
        let fx = (x / self.step).clamp(0.0, (self.nx - 2) as f64);
        let fv = ((v - self.v0) / self.step).clamp(0.0, (self.nv - 2) as f64);
        let (i, j) = (fx as usize, fv as usize);
        let (a, b) = (fx - i as f64, fv - j as f64);
        let g = |i: usize, j: usize| self.y[j * self.nx + i];
        (g(i, j) * (1.0 - a) + g(i + 1, j) * a) * (1.0 - b) + (g(i, j + 1) * (1.0 - a) + g(i + 1, j + 1) * a) * b
    }
}

fn ink_of(g: &Gray) -> Gray {
    Gray { w: g.w, h: g.h, d: g.d.iter().map(|v| ((0.82 - v) / 0.35).clamp(0.0, 1.0)).collect() }
}

pub fn rectify(m: &Gray) -> Rectified {
    // Đo trên ảnh thu nhỏ cho nhanh, nắn trên ảnh đầy đủ.
    let f = (1100.0 / m.w as f64).min(1.0);
    let (w, h) = ((m.w as f64 * f) as usize, (m.h as f64 * f) as usize);
    let small = if f < 0.99 { m.resize(w, h) } else { m.clone() };
    let mut ink = ink_of(&small);
    crate::clean::strip_big(&mut ink);
    let (wf, hf) = (w as f64, h as f64);
    let win = w / 6;
    let t = measure(&ink, win, w / 18, -0.9, 0.9, 0.025);
    let Some(s1) = fit(&t, wf, hf, 2, 3, 0.05) else {
        return Rectified { img: m.clone(), slope_range: (0.0, 0.0), pose: Pose { xs: Vec::new(), maps: Vec::new(), shift: 0.0, f: 1.0, off: (0, 0) } };
    };
    let range = t.iter().fold((f64::MAX, f64::MIN), |a, p| {
        let v = s1.at(p.0, p.1);
        (a.0.min(v), a.1.max(v))
    });
    let xref = wf * 0.5;
    let m1 = Map::build(&s1, xref);

    // Vòng sau nắn nốt phần cong còn sót trên ảnh đã gần thẳng.
    let mut maps = vec![m1];
    let sample_y = |maps: &[Map], x: f64, v: f64| maps.iter().rev().fold(v, |v, mp| mp.at(x, v));
    let (v_lo, v_hi) = ink_extent(&ink, |x, v| sample_y(&maps, x, v), hf);
    let shift0 = v_lo;
    let hh = (v_hi - v_lo).max(32.0) as usize;
    for (k, (dx, dy, lim)) in [(3usize, 4usize, 0.20), (4, 6, 0.16), (0, 0, 0.12), (0, 0, 0.10), (0, 0, 0.08)].into_iter().enumerate() {
        let cur = remap(&ink, w, hh, |x, v| {
            let vv = if k == 0 { v + shift0 } else { v };
            sample_y(&maps, x, vv)
        });
        let t = measure(&cur, w / [7, 9, 11, 12, 12][k], w / [24, 28, 36, 36, 36][k], -lim, lim, lim / 24.0);
        if t.len() < 3 {
            break;
        }
        let s = if k < 2 {
            let Some(s) = fit(&t, wf, hh as f64, dx, dy, [0.03, 0.025][k]) else { break };
            s
        } else {
            local(&t, wf, hh as f64)
        };
        let mut mp = Map::build(&s, xref);
        if k == 0 {
            mp.y.iter_mut().for_each(|y| *y += shift0);
        }
        maps.push(mp);
    }
    let base = |x: f64, v: f64| Pose::row(&maps, shift0, x, v);

    // Bên xa máy ảnh bị co ngang theo bình phương độ co dọc: kéo giãn lại.
    let (v1, v2) = (hh as f64 * 0.2, hh as f64 * 0.8);
    let n = 64;
    let sc: Vec<f64> = (0..=n).map(|i| {
        let x = wf * i as f64 / n as f64;
        ((base(x, v2) - base(x, v1)) / (v2 - v1)).clamp(0.45, 2.2)
    }).collect();
    let mut cum = vec![0.0f64];
    for i in 0..n {
        let s = (sc[i] + sc[i + 1]) * 0.5;
        cum.push(cum[i] + wf / n as f64 / (s * s));
    }
    let total = cum[n];
    let x_of = |u: f64| -> f64 {
        let i = cum.partition_point(|c| *c <= u).clamp(1, n);
        let a = (u - cum[i - 1]) / (cum[i] - cum[i - 1]).max(1e-9);
        (i as f64 - 1.0 + a) * wf / n as f64
    };
    let ow = (total / f) as usize;
    let oh = (hh as f64 / f) as usize;
    let xs: Vec<f64> = (0..ow).map(|u| x_of(u as f64 * f)).collect();
    let img = remap_white(m, ow, oh, |u, v| {
        let x = xs[u];
        (x / f, base(x, v as f64 * f) / f)
    });
    let (img, off) = crop(&img);
    Rectified { img, slope_range: range, pose: Pose { xs, maps, shift: shift0, f, off } }
}

fn remap(g: &Gray, w: usize, h: usize, y_of: impl Fn(f64, f64) -> f64 + Sync) -> Gray {
    let mut d = vec![0.0f32; w * h];
    d.par_chunks_mut(w).enumerate().for_each(|(v, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            let y = y_of(x as f64, v as f64);
            if y >= 0.0 && y < (g.h - 1) as f64 {
                *o = g.sample(x as f32, y as f32);
            }
        }
    });
    Gray { w, h, d }
}

fn remap_white(g: &Gray, w: usize, h: usize, at: impl Fn(usize, usize) -> (f64, f64) + Sync) -> Gray {
    let mut d = vec![1.0f32; w * h];
    d.par_chunks_mut(w).enumerate().for_each(|(v, row)| {
        for (u, o) in row.iter_mut().enumerate() {
            let (x, y) = at(u, v);
            if x >= 0.0 && y >= 0.0 && x < (g.w - 1) as f64 && y < (g.h - 1) as f64 {
                *o = g.sample(x as f32, y as f32);
            }
        }
    });
    Gray { w, h, d }
}

/// Khoảng hàng (sau khi nắn) có chứa mực.
fn ink_extent(ink: &Gray, y_of: impl Fn(f64, f64) -> f64 + Sync, h: f64) -> (f64, f64) {
    let n = (2.0 * h) as usize;
    let rows: Vec<f32> = (0..n)
        .into_par_iter()
        .map(|k| {
            let v = k as f64 - 0.5 * h;
            (0..ink.w).step_by(3).map(|x| {
                let y = y_of(x as f64, v);
                if y >= 0.0 && y < (ink.h - 1) as f64 { ink.sample(x as f32, y as f32) } else { 0.0 }
            }).sum()
        })
        .collect();
    let a = rows.iter().position(|r| *r > 1.0).unwrap_or(0) as f64 - 0.5 * h;
    let b = rows.iter().rposition(|r| *r > 1.0).unwrap_or(n - 1) as f64 - 0.5 * h;
    (a - 20.0, b + 20.0)
}

/// Bỏ lề trống. Trả về cả góc trên trái của phần giữ lại.
fn crop(g: &Gray) -> (Gray, (usize, usize)) {
    let dark = |v: f32| if v < 0.6 { 1usize } else { 0 };
    let rows: Vec<usize> = (0..g.h).map(|y| g.d[y * g.w..(y + 1) * g.w].iter().map(|v| dark(*v)).sum()).collect();
    let cols: Vec<usize> = (0..g.w).map(|x| (0..g.h).step_by(2).map(|y| dark(g.at(x, y))).sum()).collect();
    let span = |v: &[usize]| Some((v.iter().position(|c| *c > 2)?, v.iter().rposition(|c| *c > 2)?));
    let (Some((y0, y1)), Some((x0, x1))) = (span(&rows), span(&cols)) else { return (g.clone(), (0, 0)) };
    let p = (g.w / 60).max(12);
    let (x0, y0) = (x0.saturating_sub(p), y0.saturating_sub(p));
    let (x1, y1) = ((x1 + p).min(g.w - 1), (y1 + p).min(g.h - 1));
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    let mut out = Vec::with_capacity(w * h);
    for y in y0..=y1 {
        out.extend_from_slice(&g.d[y * g.w + x0..y * g.w + x0 + w]);
    }
    (Gray { w, h, d: out }, (x0, y0))
}
