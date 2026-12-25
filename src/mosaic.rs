//! Chồng trang chính và các hình sup lên một khung chung, lấy chỗ rõ nhất của mỗi ảnh.
use crate::geom::{Mat3, Pt, fit_homography, solve};
use crate::img::{Gray, paper_mask};
use image::RgbImage;
use rayon::prelude::*;
use std::sync::Arc;

pub struct Source {
    pub rgb: Arc<RgbImage>,
    pub overlay: Option<Arc<Gray>>,
    /// Toạ độ ảnh này -> toạ độ trang chính.
    pub to_main: Mat3,
}

pub struct Mosaic {
    /// Ảnh xám đã san đều ánh sáng, nền giấy = 1.
    pub ink: Gray,
    /// Khung ghép to gấp mấy lần ảnh trang chính.
    pub zoom: f64,
}

/// Giá trị "giấy nhưng bị nút bấm che".
const COVERED: f32 = 0.6;

struct Prepared {
    flat: Gray,
    /// Giấy = 1; nền bàn, tay, viền đen, nút bấm = 0.
    valid: Gray,
}

/// San ánh sáng: chia cho nền giấy ước lượng quanh từng điểm.
pub fn flatten(g: &Gray) -> Gray {
    let f = (g.w.max(g.h) as f32 / 240.0).max(1.0);
    let (w, h) = ((g.w as f32 / f) as usize, (g.h as f32 / f) as usize);
    // Nền = mức sáng cao (phân vị 85%) của từng ô, để chữ không kéo nền xuống.
    let mut small = Gray::new(w, h, 0.0);
    small.d.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            let r = (f * 1.6) as i32 + 1;
            let (cx, cy) = (((x as f32 + 0.5) * f) as i32, ((y as f32 + 0.5) * f) as i32);
            let mut v = Vec::with_capacity(64);
            let st = (r / 4).max(1);
            let mut j = -r;
            while j <= r {
                let mut i = -r;
                while i <= r {
                    let (xx, yy) = (cx + i, cy + j);
                    if xx >= 0 && yy >= 0 && xx < g.w as i32 && yy < g.h as i32 {
                        v.push(g.at(xx as usize, yy as usize));
                    }
                    i += st;
                }
                j += st;
            }
            let k = (v.len() * 85 / 100).min(v.len() - 1);
            *o = *v.select_nth_unstable_by(k, f32::total_cmp).1;
        }
    });
    let bg = small.blur(1.5);
    let mut d = vec![0.0f32; g.w * g.h];
    d.par_chunks_mut(g.w).enumerate().for_each(|(y, out)| {
        for (x, o) in out.iter_mut().enumerate() {
            let b = bg.sample((x as f32 + 0.5) / f - 0.5, (y as f32 + 0.5) / f - 0.5).max(0.05);
            *o = (g.at(x, y) / b).min(1.0);
        }
    });
    Gray { w: g.w, h: g.h, d }
}

/// Phần không phải giấy và dính vào mép ảnh là nền; con dấu, hình màu nằm trong trang thì giữ lại.
pub fn paper_region(im: &RgbImage) -> Gray {
    paper_from(paper_mask(im))
}

/// Như trên, với bản đồ giấy có sẵn.
pub fn paper_from(m: Gray) -> Gray {
    let (w, h) = (m.w, m.h);
    let mut out = vec![1.0f32; w * h];
    let mut st: Vec<usize> = (0..w).flat_map(|x| [x, (h - 1) * w + x]).chain((0..h).flat_map(|y| [y * w, y * w + w - 1])).collect();
    while let Some(i) = st.pop() {
        if out[i] == 0.0 || m.d[i] > 0.5 {
            continue;
        }
        out[i] = 0.0;
        let (x, y) = (i % w, i / w);
        if x > 0 { st.push(i - 1) }
        if x + 1 < w { st.push(i + 1) }
        if y > 0 { st.push(i - w) }
        if y + 1 < h { st.push(i + w) }
    }
    // Co vào một chút: mép giấy thường có bóng.
    let r = (w.max(h) / 400).max(2);
    let e = Gray { w, h, d: out }.box_mean(r);
    Gray { w, h, d: e.d.iter().map(|v| if *v > 0.96 { 1.0 } else { 0.0 }).collect() }
}

fn prepare(s: &Source) -> Prepared {
    let flat = flatten(&Gray::from_rgb(&s.rgb));
    let mut valid = paper_region(&s.rgb);
    if let Some(o) = &s.overlay {
        // Chỗ bị nút che: chỉ dùng khi không ảnh nào khác có.
        valid.d.iter_mut().zip(&o.d).for_each(|(v, o)| if *o > 0.5 && *v > 0.5 { *v = COVERED });
    }
    Prepared { flat, valid }
}

/// Độ lệch còn lại giữa hình sup và khung chung, dạng đa thức bậc 3 theo (x, y).
/// Trang sách cong nên một phép chiếu phẳng không khớp hết; phần dư này bù chỗ cong.
#[derive(Clone)]
struct Residual {
    cx: Vec<f64>,
    cy: Vec<f64>,
    n: f64,
    /// Bù thêm theo từng vùng nhỏ, cộng dồn: (số cột, số hàng, cạnh ô, độ lệch tại nút lưới).
    grids: Vec<(usize, usize, f64, Vec<Pt>)>,
}

fn basis(x: f64, y: f64, terms: usize) -> Vec<f64> {
    [1.0, x, y, x * x, x * y, y * y, x * x * x, x * x * y, x * y * y, y * y * y][..terms].to_vec()
}

impl Residual {
    fn zero(n: f64) -> Residual {
        Residual { cx: vec![0.0], cy: vec![0.0], n, grids: Vec::new() }
    }
    fn at(&self, p: Pt) -> Pt {
        let b = basis(p.0 / self.n - 0.5, p.1 / self.n - 0.5, self.cx.len());
        let mut o: Pt = (b.iter().zip(&self.cx).map(|(a, c)| a * c).sum(), b.iter().zip(&self.cy).map(|(a, c)| a * c).sum());
        for (nx, ny, step, g) in &self.grids {
            let fx = (p.0 / step).clamp(0.0, (*nx - 1) as f64 - 1e-6);
            let fy = (p.1 / step).clamp(0.0, (*ny - 1) as f64 - 1e-6);
            let (i, j) = (fx as usize, fy as usize);
            let (a, b) = (fx - i as f64, fy - j as f64);
            let v = |i: usize, j: usize| g[j * nx + i];
            let mix = |f: fn(&Pt) -> f64| (f(&v(i, j)) * (1.0 - a) + f(&v(i + 1, j)) * a) * (1.0 - b) + (f(&v(i, j + 1)) * (1.0 - a) + f(&v(i + 1, j + 1)) * a) * b;
            o.0 += mix(|p| p.0);
            o.1 += mix(|p| p.1);
        }
        o
    }

    /// Trung bình bền của độ lệch đo được quanh từng nút lưới, trừ đi phần mô hình chung đã có.
    fn with_local(mut self, found: &[(Pt, Pt, f64)], w: usize, h: usize) -> Residual {
        let step = 80.0;
        let (nx, ny) = ((w as f64 / step) as usize + 2, (h as f64 / step) as usize + 2);
        let left: Vec<(Pt, Pt, f64)> = found.iter().map(|t| { let q = self.at(t.0); (t.0, (t.1.0 - q.0, t.1.1 - q.1), t.2) }).collect();
        let g = (0..nx * ny)
            .into_par_iter()
            .map(|k| {
                let c = ((k % nx) as f64 * step, (k / nx) as f64 * step);
                let near: Vec<(Pt, f64)> = left
                    .iter()
                    .filter_map(|t| {
                        let d = ((t.0.0 - c.0) / 110.0).powi(2) + ((t.0.1 - c.1) / 80.0).powi(2);
                        (d < 9.0).then(|| (t.1, t.2 * (-0.5 * d).exp()))
                    })
                    .collect();
                let (mut cx, mut cy) = (0.0, 0.0);
                for pass in 0..4 {
                    let (mut sx, mut sy, mut n) = (0.0, 0.0, 0.25);
                    for (d, wt) in &near {
                        let r = if pass == 0 { 0.0 } else { crate::geom::dist(*d, (cx, cy)) };
                        let wt = wt / (1.0 + (r / 2.5).powi(2)).powi(2);
                        sx += d.0 * wt;
                        sy += d.1 * wt;
                        n += wt;
                    }
                    (cx, cy) = (sx / n, sy / n);
                }
                (cx, cy)
            })
            .collect();
        self.grids.push((nx, ny, step, g));
        self
    }
}

/// Khớp đa thức có trọng số bền: điểm lệch quá xa bị giảm dần ảnh hưởng.
pub fn robust_fit(pts: &[(Vec<f64>, f64, f64)], ridge: &[f64], scale: f64) -> Option<Vec<f64>> {
    let m = ridge.len();
    let mut w: Vec<f64> = pts.iter().map(|p| p.2).collect();
    let mut c = None;
    for _ in 0..12 {
        let mut a = vec![vec![0.0; m]; m];
        let mut b = vec![0.0; m];
        let tot: f64 = w.iter().sum::<f64>().max(1e-9);
        for (p, &wi) in pts.iter().zip(&w) {
            for i in 0..m {
                for j in 0..m {
                    a[i][j] += wi * p.0[i] * p.0[j];
                }
                b[i] += wi * p.0[i] * p.1;
            }
        }
        for i in 0..m {
            a[i][i] += ridge[i] * tot + 1e-9;
        }
        let s = solve(&mut a, &mut b)?;
        for (p, wi) in pts.iter().zip(&mut w) {
            let r = p.0.iter().zip(&s).map(|(x, y)| x * y).sum::<f64>() - p.1;
            *wi = p.2 / (1.0 + (r / scale).powi(2)).powi(2);
        }
        c = Some(s);
    }
    c
}

pub fn build(sources: &[Source], max_zoom: f64) -> Mosaic {
    let prep: Vec<Prepared> = sources.par_iter().map(prepare).collect();
    let (mw, mh) = (sources[0].rgb.width() as f64, sources[0].rgb.height() as f64);
    let zoom_of = |s: &Source| 1.0 / s.to_main.local_scale((s.rgb.width() as f64 / 2.0, s.rgb.height() as f64 / 2.0));
    let zoom = sources.iter().map(zoom_of).fold(1.0f64, f64::max).min(max_zoom);
    // Giữ khung dưới ~24 triệu điểm ảnh để máy yếu vẫn chạy được.
    let zoom = zoom.min((24.0e6 / (mw * mh)).sqrt()).max(0.2);
    let (w, h) = ((mw * zoom) as usize, (mh * zoom) as usize);

    // Ảnh phóng to nhất đặt trước, các ảnh sau căn theo phần đã có.
    let mut order: Vec<usize> = (0..sources.len()).collect();
    order.sort_by(|&a, &b| zoom_of(&sources[b]).total_cmp(&zoom_of(&sources[a])));
    // Trang chính (số 0) đặt đầu tiên: nó phủ cả trang nên làm mốc căn cho mọi hình sup.
    order.retain(|&k| k != 0);
    order.insert(0, 0);
    let mut guide: Option<(Gray, Vec<f32>)> = None;

    // Mỗi điểm giữ (độ sáng, log trọng số). Trọng số nhân lên rất gắt nên thực chất mỗi điểm chỉ
    // lấy từ một ảnh, chỉ hoà ở vài điểm ảnh quanh đường nối. Trộn hai ảnh lệch nhau 2 điểm là ra bóng đôi.
    let mut acc = vec![(1.0f32, f32::NEG_INFINITY); w * h];
    let mut placed: Option<Gray> = None;
    let mut cover: Vec<f32> = vec![0.0; w * h];
    for (rank, &k) in order.iter().enumerate() {
        let (s, p) = (&sources[k], &prep[k]);
        let Some(inv) = s.to_main.inverse() else { continue };
        let mut to_src = inv.mul(&Mat3::scale(1.0 / zoom));
        let z = zoom_of(s);
        // Ảnh to hơn khung thì làm mờ nhẹ trước khi thu.
        let sm = if z > zoom * 1.25 { p.flat.blur((0.45 * z / zoom) as f32) } else { p.flat.clone() };
        let mut wrong = Wrong::default();
        let mut res = Residual::zero(w as f64);
        if let (Some(b), Some((g, gc))) = (&placed, &guide) {
            let sf = soft(&sm, z);
            for turn in 0..3 {
                // Nấc 1: căn theo trang chính. Tầm tìm luôn nhỏ hơn nửa khoảng cách dòng,
                // nếu không sẽ bắt nhầm sang dòng bên cạnh.
                let zero = Residual::zero(w as f64);
                let first = align(g, gc, &sf, &p.valid, &to_src, &zero, (5.0 * zoom) as i32, 96, w, h).unwrap_or(zero);
                let first = align(g, gc, &sf, &p.valid, &to_src, &first, 8, 64, w, h).unwrap_or(first);
                // Nấc 2: tinh chỉnh theo phần nét hơn đã ghép.
                res = align(b, &cover, &sm, &p.valid, &to_src, &first, 6, 64, w, h).unwrap_or(first);
                // Nấc 3: soát lại. Có vùng lệch xa nghĩa là phép đặt cả tấm hình chưa đúng: tính lại rồi căn từ đầu.
                let (pairs, bad) = recheck(g, gc, &sf, &p.valid, &to_src, &res, zoom, w, h);
                wrong = bad;
                if wrong.far < 0.1 || turn == 2 {
                    break;
                }
                let Some(better) = refit(&pairs, 3.0 * z) else { break };
                to_src = better;
            }
        }
        let (sw, sh) = (sm.w as f64, sm.h as f64);
        let feather = 0.05 * sw.min(sh);
        acc.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, o) in row.iter_mut().enumerate() {
                let q = (x as f64, y as f64);
                let r = res.at(q);
                let u = to_src.apply((q.0 + r.0, q.1 + r.1));
                if u.0 < 1.0 || u.1 < 1.0 || u.0 > sw - 2.0 || u.1 > sh - 2.0 {
                    continue;
                }
                let v = p.valid.sample(u.0 as f32, u.1 as f32);
                if v < 0.5 {
                    continue;
                }
                let edge = (u.0.min(u.1).min(sw - 1.0 - u.0).min(sh - 1.0 - u.1) / feather).min(1.0);
                let base = (z / zoom).min(1.0) * (0.25 + 0.75 * edge) * (1.0 - 0.015 * rank as f64);
                // Chỗ hình sup không khớp trang chính thì chỉ dùng khi không còn ảnh nào khác.
                let covered = if v < 0.9 || wrong.at(x, y) { 2000.0 } else { 0.0 };
                let lw = (160.0 * base.max(1e-6).ln() - covered) as f32;
                let new = sm.sample(u.0 as f32, u.1 as f32);
                if o.1 == f32::NEG_INFINITY {
                    *o = (new, lw);
                } else {
                    let a = 1.0 / (1.0 + (o.1 - lw).clamp(-60.0, 60.0).exp());
                    *o = (o.0 * (1.0 - a) + new * a, o.1.max(lw));
                }
            }
        });
        let mut d = vec![1.0f32; w * h];
        d.par_iter_mut().zip(cover.par_iter_mut()).zip(acc.par_iter()).for_each(|((d, c), a)| {
            if a.1 > f32::NEG_INFINITY {
                *d = a.0;
                *c = 1.0;
            }
        });
        placed = Some(Gray { w, h, d });
        if guide.is_none() {
            guide = placed.clone().map(|g| (g, cover.clone()));
        }
    }
    Mosaic { ink: placed.unwrap_or(Gray::new(w, h, 1.0)), zoom }
}

/// Những ô mà hình sup không khớp với trang chính.
#[derive(Default)]
struct Wrong {
    nx: usize,
    step: usize,
    bad: Vec<bool>,
    /// Phần diện tích khớp được nhưng đang bị đặt lệch.
    far: f64,
}

impl Wrong {
    fn at(&self, x: usize, y: usize) -> bool {
        self.nx > 0 && self.bad.get((y + self.step / 2) / self.step * self.nx + ((x + self.step / 2) / self.step).min(self.nx - 1)).copied().unwrap_or(false)
    }
}

/// Một ô của trang chính để đem so với hình sup.
struct Probe {
    mid: Pt,
    ink: Vec<f32>,
    mean: f32,
    var: f32,
    sub: f64,
}

impl Probe {
    const N: usize = 24;

    /// Không có nếu ô nằm ngoài trang hoặc gần như không có chữ.
    fn new(base: &Gray, cover: &[f32], mid: Pt, tile: f64) -> Option<Probe> {
        let mut p = Probe { mid, ink: Vec::with_capacity(Self::N * Self::N), mean: 0.0, var: 0.0, sub: tile / Self::N as f64 };
        for k in 0..Self::N * Self::N {
            let q = p.spot(k);
            if q.0 < 0.0 || q.1 < 0.0 || q.0 >= base.w as f64 || q.1 >= base.h as f64 || cover[q.1 as usize * base.w + q.0 as usize] < 0.5 {
                return None;
            }
            p.ink.push(base.at(q.0 as usize, q.1 as usize));
        }
        let n = p.ink.len() as f32;
        p.mean = p.ink.iter().sum::<f32>() / n;
        p.var = p.ink.iter().map(|v| (v - p.mean).powi(2)).sum();
        ((p.var / n).sqrt() > 0.08).then_some(p)
    }

    fn spot(&self, k: usize) -> Pt {
        let at = |i: usize| (i as f64 - Self::N as f64 / 2.0 + 0.5) * self.sub;
        (self.mid.0 + at(k % Self::N), self.mid.1 + at(k / Self::N))
    }

    /// Hình sup giống tới đâu nếu dời một đoạn `off`; None nếu ô rơi ra ngoài hình sup.
    fn score(&self, src: &Gray, valid: &Gray, to_src: &Mat3, off: Pt) -> Option<f32> {
        let (mut s, mut ss, mut st) = (0.0f32, 0.0f32, 0.0f32);
        for (k, t) in self.ink.iter().enumerate() {
            let p = self.spot(k);
            let u = to_src.apply((p.0 + off.0, p.1 + off.1));
            if u.0 < 0.0 || u.1 < 0.0 || u.0 >= src.w as f64 || u.1 >= src.h as f64 || valid.sample(u.0 as f32, u.1 as f32) < 0.5 {
                return None;
            }
            let v = src.sample(u.0 as f32, u.1 as f32);
            s += v;
            ss += v * v;
            st += v * (t - self.mean);
        }
        let vs = ss - s * s / self.ink.len() as f32;
        // Hình sup trắng trơn ở chỗ trang chính có chữ: không khớp.
        Some(if vs < 0.1 * self.var { 0.0 } else { st / (vs * self.var).sqrt() })
    }

    /// Dò quanh `from` để tìm chỗ khớp nhất.
    fn search(&self, src: &Gray, valid: &Gray, to_src: &Mat3, from: Pt, reach: f64) -> Option<(f32, Pt)> {
        let mut best: Option<(f32, Pt)> = None;
        for (r, step) in [(reach, 3.0f64), (2.0, 1.0)] {
            let c = best.map_or(from, |b| b.1);
            let n = (r / step).ceil() as i32;
            for j in -n..=n {
                for i in -n..=n {
                    let q = (c.0 + i as f64 * step, c.1 + j as f64 * step);
                    if let Some(v) = self.score(src, valid, to_src, q) {
                        if best.is_none_or(|b| v > b.0) {
                            best = Some((v, q));
                        }
                    }
                }
            }
        }
        best
    }
}

/// Soát lại phép căn: từ những ô đã khớp chắc, lan ra các ô kề bên. Mỗi ô chỉ được dò quanh độ lệch của ô bên cạnh,
/// ít hơn nửa khoảng cách dòng, nên theo được chỗ lệch xa dần mà không nhảy nhầm sang dòng khác.
#[allow(clippy::too_many_arguments)]
fn recheck(base: &Gray, cover: &[f32], src: &Gray, valid: &Gray, to_src: &Mat3, res: &Residual, zoom: f64, w: usize, h: usize) -> (Vec<(Pt, Pt)>, Wrong) {
    let step = (24.0 * zoom) as usize;
    let (nx, ny) = (w / step + 2, h / step + 2);
    let mid = |k: usize| ((k % nx * step) as f64, (k / nx * step) as f64);
    let probes: Vec<Option<Probe>> = (0..nx * ny).into_par_iter().map(|k| Probe::new(base, cover, mid(k), step as f64 * 2.0)).collect();
    let mut off: Vec<Option<Pt>> = probes
        .par_iter()
        .enumerate()
        .map(|(k, p)| {
            let from = res.at(mid(k));
            p.as_ref()?.search(src, valid, to_src, from, 3.0).filter(|b| b.0 > 0.72).map(|b| b.1)
        })
        .collect();
    let side = |k: usize| {
        let (x, y) = ((k % nx) as i32, (k / nx) as i32);
        (-1..=1).flat_map(move |j| (-1..=1).map(move |i| (x + i, y + j))).filter(move |&(i, j)| (i, j) != (x, y) && i >= 0 && j >= 0 && i < nx as i32 && j < ny as i32).map(move |(i, j)| j as usize * nx + i as usize)
    };
    // Mốc đứng một mình, không ô kề nào cùng độ lệch, là khớp tình cờ.
    let close = |a: Pt, b: Pt| crate::geom::dist(a, b) < 4.0 * zoom;
    let lonely: Vec<usize> = (0..off.len()).filter(|&k| off[k].is_some_and(|o| side(k).filter(|&n| off[n].is_some_and(|q| close(o, q))).count() < 2)).collect();
    lonely.into_iter().for_each(|k| off[k] = None);
    let seeds = off.iter().flatten().count();
    if seeds < 4 {
        // Không có mốc nào để soát (trang chính quá mờ): tin phép căn chung.
        return (Vec::new(), Wrong::default());
    }
    // Ô trắng không so được thì chỉ chuyển tiếp độ lệch của hàng xóm, tối đa vài ô.
    let mut idle: Vec<u8> = off.iter().map(|o| if o.is_some() { 0 } else { u8::MAX }).collect();
    loop {
        let grown: Vec<(usize, Pt, u8)> = (0..off.len())
            .into_par_iter()
            .filter(|&k| off[k].is_none())
            .filter_map(|k| {
                let near: Vec<usize> = side(k).filter(|&n| off[n].is_some()).collect();
                let from = near.iter().copied().min_by_key(|&n| idle[n])?;
                let n = near.len() as f64;
                let mean = near.iter().map(|&n| off[n].unwrap()).fold((0.0, 0.0), |a, b| (a.0 + b.0 / n, a.1 + b.1 / n));
                let guess = if near.iter().all(|&n| close(off[n].unwrap(), mean)) { mean } else { off[from].unwrap() };
                match probes[k].as_ref().and_then(|p| p.search(src, valid, to_src, guess, 6.0 * zoom)) {
                    Some((v, o)) if v > 0.55 => Some((k, o, 0)),
                    _ if idle[from] < 4 => Some((k, guess, idle[from] + 1)),
                    _ => None,
                }
            })
            .collect();
        if grown.is_empty() {
            break;
        }
        for (k, o, d) in grown {
            off[k] = Some(o);
            idle[k] = d;
        }
    }
    // Đặt lệch: chỗ khớp thật nằm cách chỗ đang đặt hơn một nét chữ.
    let matched: Vec<usize> = (0..off.len()).filter(|&k| off[k].is_some() && idle[k] == 0).collect();
    let shifted = |k: usize| off[k].is_some_and(|o| crate::geom::dist(o, res.at(mid(k))) > 2.5 * zoom);
    let bad: Vec<bool> = (0..off.len())
        .map(|k| {
            let around: Vec<usize> = side(k).chain([k]).filter(|&n| off[n].is_some() && idle[n] == 0).collect();
            // Một ô lẻ khớp nhầm thì các ô quanh nó sẽ cãi lại.
            if around.is_empty() { off[k].is_none() } else { around.iter().filter(|&&n| shifted(n)).count() * 2 > around.len() }
        })
        .collect();
    let far = matched.iter().filter(|&&k| shifted(k)).count() as f64 / matched.len().max(1) as f64;
    if std::env::var_os("QUETCHU_TIMING").is_some() {
        eprintln!("  soát: {seeds} mốc, khớp {} ô, đặt lệch {:.0}%, bỏ {} ô", matched.len(), far * 100.0, bad.iter().filter(|b| **b).count());
    }
    let pairs = matched.iter().map(|&k| { let (m, o) = (mid(k), off[k].unwrap()); (m, to_src.apply((m.0 + o.0, m.1 + o.1))) }).collect();
    (pairs, Wrong { nx, step, bad, far })
}

/// Phép phối cảnh khớp nhiều cặp điểm nhất, siết dần để loại các cặp sai.
fn refit(pairs: &[(Pt, Pt)], tight: f64) -> Option<Mat3> {
    let mut m = fit_homography(pairs)?;
    for t in [16.0, 8.0, 4.0, 2.0, 2.0] {
        let v: Vec<(Pt, Pt)> = pairs.iter().copied().filter(|p| crate::geom::dist(m.apply(p.0), p.1) < t * tight).collect();
        if v.len() < 12 {
            return None;
        }
        m = fit_homography(&v)?;
    }
    Some(m)
}

/// Làm mềm hình sup cho giống độ nét của trang chính khi so hai ảnh.
fn soft(g: &Gray, z: f64) -> Gray {
    if z > 1.2 { g.blur((0.45 * z) as f32) } else { g.clone() }
}

/// So từng ô chữ của ảnh mới với phần đã ghép để tìm độ lệch còn lại.
#[allow(clippy::too_many_arguments)]
fn align(
    base: &Gray,
    cover: &[f32],
    src: &Gray,
    valid: &Gray,
    to_src: &Mat3,
    prev: &Residual,
    reach: i32,
    tile: usize,
    w: usize,
    h: usize,
) -> Option<Residual> {
    let (t_, sub) = (tile, tile / 32);
    let tiles: Vec<(usize, usize)> =
        (0..(h.saturating_sub(t_)) / t_).flat_map(|j| (0..(w.saturating_sub(t_)) / t_).map(move |i| (i * t_, j * t_))).collect();
    let found: Vec<(Pt, Pt, f64)> = tiles
        .par_iter()
        .filter_map(|&(tx, ty)| {
            let mid = ((tx + t_ / 2) as f64, (ty + t_ / 2) as f64);
            let c = to_src.apply(mid);
            if c.0 < 0.0 || c.1 < 0.0 || c.0 >= src.w as f64 || c.1 >= src.h as f64 || cover[(ty + t_ / 2) * w + tx + t_ / 2] < 0.5 {
                return None;
            }
            let p0 = prev.at(mid);
            // Lấy mẫu thưa cho nhanh.
            let n = 32usize;
            let mut t = Vec::with_capacity(n * n);
            for j in 0..n {
                for i in 0..n {
                    let p = ((tx + i * sub) as f64, (ty + j * sub) as f64);
                    if cover[p.1 as usize * w + p.0 as usize] < 0.5 {
                        return None;
                    }
                    t.push(base.at(p.0 as usize, p.1 as usize));
                }
            }
            let m = t.iter().sum::<f32>() / t.len() as f32;
            let var = t.iter().map(|v| (v - m).powi(2)).sum::<f32>();
            if (var / t.len() as f32).sqrt() < 0.08 {
                return None;
            }
            let score = |dx: f64, dy: f64| -> f32 {
                let (mut s, mut ss, mut st) = (0.0f32, 0.0f32, 0.0f32);
                for j in 0..n {
                    for i in 0..n {
                        let u = to_src.apply(((tx + i * sub) as f64 + p0.0 + dx, (ty + j * sub) as f64 + p0.1 + dy));
                        if valid.sample(u.0 as f32, u.1 as f32) < 0.5 {
                            return -1.0;
                        }
                        let v = src.sample(u.0 as f32, u.1 as f32);
                        s += v;
                        ss += v * v;
                        st += v * (t[j * n + i] - m);
                    }
                }
                let vs = ss - s * s / (n * n) as f32;
                // Vùng gần như trắng tinh: chia cho số gần 0 sẽ ra điểm giả rất cao.
                if vs < 0.1 * var { -1.0 } else { st / (vs * var).sqrt() }
            };
            let (mut best, mut bd) = (score(0.0, 0.0), (0, 0));
            for step in [4, 2, 1] {
                let (c, r) = (bd, if step == 4 { reach } else { step });
                for dy in (-r..=r).step_by(step as usize) {
                    for dx in (-r..=r).step_by(step as usize) {
                        let q = (c.0 + dx, c.1 + dy);
                        // Dãy chấm và nét lặp lại khớp ở nhiều chỗ: ưu tiên chỗ gần nhất.
                        let far = (q.0 * q.0 + q.1 * q.1) as f32 / (reach * reach) as f32;
                        let v = score(q.0 as f64, q.1 as f64) - 0.12 * far;
                        if v > best {
                            best = v;
                            bd = q;
                        }
                    }
                }
            }
            (best > 0.7).then_some((mid, (p0.0 + bd.0 as f64, p0.1 + bd.1 as f64), best as f64))
        })
        .collect();
    if found.len() < 6 {
        return None;
    }
    // Chọn mô hình đơn giản nhất đủ khớp. Đa thức bậc cao mà ít điểm sẽ vọt ra ngoài vùng có điểm.
    let n = w as f64;
    let mut best: Option<(Residual, f64)> = None;
    for (terms, need) in [(1usize, 6usize), (3, 14), (6, 36), (10, 80)] {
        if found.len() < need {
            break;
        }
        let ridge: Vec<f64> = (0..terms).map(|i| if i < 3 { 1e-6 } else { 1e-3 }).collect();
        let fit = |f: &dyn Fn(&(Pt, Pt, f64)) -> f64| {
            let pts: Vec<_> = found.iter().map(|t| (basis(t.0.0 / n - 0.5, t.0.1 / n - 0.5, terms), f(t), t.2)).collect();
            robust_fit(&pts, &ridge, if reach > 8 { 3.0 } else { 1.5 })
        };
        let (Some(cx), Some(cy)) = (fit(&|t| t.1.0), fit(&|t| t.1.1)) else { break };
        let r = Residual { cx, cy, n, grids: Vec::new() };
        let mut e: Vec<f64> = found.iter().map(|t| { let q = r.at(t.0); (q.0 - t.1.0).hypot(q.1 - t.1.1) }).collect();
        e.sort_by(f64::total_cmp);
        let med = e[e.len() / 2];
        if best.as_ref().is_none_or(|b| med < 0.8 * b.1 && b.1 > 0.6) {
            best = Some((r, med));
        }
    }
    if std::env::var_os("QUETCHU_TIMING").is_some() {
        if let Some((r, med)) = &best {
            let c = [(0.0, 0.0), (w as f64, 0.0), (0.0, h as f64), (w as f64, h as f64)].map(|p| { let q = r.at(p); (q.0.round(), q.1.round()) });
            eprintln!("  căn tầm {reach}: {} ô, bậc {}, lệch dư {med:.2}, góc {c:?}", found.len(), r.cx.len());
        }
    }
    best.filter(|b| b.1 < 0.35 * reach as f64 + 1.0).map(|b| if b.1 > 0.35 { b.0.with_local(&found, w, h) } else { b.0 })
}
