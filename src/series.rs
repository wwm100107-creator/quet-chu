//! Loạt ảnh chụp màn hình lúc phóng to dần MỘT tấm ảnh trên điện thoại.
//!
//! Tấm đầu thấy trọn ảnh, trên dưới là viền đen; các tấm sau là từng mảnh phóng to của chính tấm đó. Vì cùng một
//! ảnh gốc nên mảnh và toàn cảnh chỉ khác nhau độ phóng và chỗ đứng: không xoay, không méo. Ràng buộc này chặt hơn
//! hẳn phép so hai ảnh chụp bất kỳ, nên hai trang có bố cục giống nhau không thể bị nhận nhầm là một.
use crate::features::{self, Feature};
use crate::geom::{Mat3, Pt};
use crate::grouping::{Fixed, Page, Sup, Why, pixels};
use crate::img::{Gray, paper_mask};
use crate::photo::Photo;
use image::RgbImage;
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Đặt mảnh vào ảnh toàn cảnh: điểm `p` của mảnh nằm ở `s * p + (x, y)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pan {
    pub s: f64,
    pub x: f64,
    pub y: f64,
}

impl Pan {
    pub fn apply(&self, p: Pt) -> Pt {
        (self.s * p.0 + self.x, self.s * p.1 + self.y)
    }

    /// `m` có đúng là chỉ phóng và dời không.
    pub fn of(m: &Mat3) -> Option<Pan> {
        let m = &m.0;
        let flat = [m[1], m[3], m[6], m[7]].iter().all(|v| *v == 0.0) && m[0] == m[4] && m[8] == 1.0;
        flat.then_some(Pan { s: m[0], x: m[2], y: m[5] })
    }

    pub fn matrix(&self) -> Mat3 {
        Mat3::similarity(self.s, 0.0, self.x, self.y)
    }

    /// Khớp bình phương tối thiểu.
    fn fit(v: &[(Pt, Pt)]) -> Option<Pan> {
        let n = v.len() as f64;
        let mean = |f: &dyn Fn(&(Pt, Pt)) -> f64| v.iter().map(f).sum::<f64>() / n;
        let (px, py, qx, qy) = (mean(&|t| t.0.0), mean(&|t| t.0.1), mean(&|t| t.1.0), mean(&|t| t.1.1));
        let den: f64 = v.iter().map(|t| (t.0.0 - px).powi(2) + (t.0.1 - py).powi(2)).sum();
        if v.len() < 3 || den < 1.0 {
            return None;
        }
        let s = v.iter().map(|t| (t.0.0 - px) * (t.1.0 - qx) + (t.0.1 - py) * (t.1.1 - qy)).sum::<f64>() / den;
        (s > 0.0).then_some(Pan { s, x: qx - s * px, y: qy - s * py })
    }
}

/// Bề cao viền trên và dưới khi tấm ảnh nằm trọn trong màn hình; `None` nếu đang phóng to. Viền đen hoặc trắng trơn,
/// trên đó có thể có đồng hồ, nút bấm. Ảnh luôn nằm chính giữa nên hai viền phải cao bằng nhau.
pub fn letterbox(im: &RgbImage) -> Option<(usize, usize)> {
    let (w, h) = (im.width() as usize, im.height() as usize);
    let raw = im.as_raw();
    let row = |y: usize| raw[(y * w + w / 50) * 3..(y * w + w - w / 50) * 3].chunks_exact(3).step_by(3);
    let side = |rows: &mut dyn Iterator<Item = usize>, start: usize| -> usize {
        let mut first: Vec<[u8; 3]> = row(start).map(|p| [p[0], p[1], p[2]]).collect();
        let mid = first.len() / 2;
        let ink = *first.select_nth_unstable_by_key(mid, |p| p.iter().map(|v| *v as u32).sum::<u32>()).1;
        let (dark, white) = (ink.iter().all(|&v| v < 16), ink.iter().all(|&v| v > 238));
        if !dark && !white {
            return 0;
        }
        let near = if dark { 16 } else { 5 };
        let bar = |y: usize| {
            let (mut n, mut same) = (0usize, 0usize);
            for p in row(y) {
                n += 1;
                same += (0..3).all(|c| p[c].abs_diff(ink[c]) <= near) as usize;
            }
            // Thanh vuốt của iPhone chiếm hơn một phần ba bề ngang; hàng nào là ảnh thật thì gần như không giống viền chút nào.
            same * 100 >= n * 55
        };
        rows.take_while(|&y| bar(y)).count()
    };
    let (top, bottom) = (side(&mut (0..h), h / 200), side(&mut (0..h).rev(), h - 1 - h / 200));
    (top >= h / 50 && top.abs_diff(bottom) <= h / 150 + 1 && top + bottom < h * 4 / 5).then_some((top, bottom))
}

/// Tìm chỗ của mảnh `fs` trong ảnh toàn cảnh `ff`. Trả về kèm số điểm khớp.
pub fn place(fs: &[Feature], ff: &[Feature], ratio: f32, tight: f64) -> Option<(Pan, usize)> {
    let m = features::match_features(fs, ff, ratio);
    let pairs: Vec<(Pt, Pt, f64)> = m
        .iter()
        .filter_map(|&(i, j)| {
            let (p, q) = (&fs[i], &ff[j]);
            let turn = (q.angle - p.angle + 9.0 * std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
            (turn.abs() < 0.22).then_some(((p.x as f64, p.y as f64), (q.x as f64, q.y as f64), (q.size / p.size) as f64))
        })
        .collect();
    let near = |t: &Pan, tol: f64| -> Vec<(Pt, Pt)> { pairs.iter().filter(|p| crate::geom::dist(t.apply(p.0), p.1) < tol).map(|p| (p.0, p.1)).collect() };
    // Mỗi cặp điểm tự nó đã cho một cách đặt: thử hết, lấy cách được nhiều cặp khác ủng hộ nhất.
    let mut best: (usize, Pan) = (0, Pan { s: 1.0, x: 0.0, y: 0.0 });
    for p in &pairs {
        let t = Pan { s: p.2, x: p.1.0 - p.2 * p.0.0, y: p.1.1 - p.2 * p.0.1 };
        let c = pairs.iter().filter(|q| (q.2 / p.2).ln().abs() < 0.35 && crate::geom::dist(t.apply(q.0), q.1) < 12.0 * tight).count();
        if c > best.0 {
            best = (c, t);
        }
    }
    let mut t = best.1;
    for k in [12.0, 8.0, 5.0, 3.0, 2.0, 1.0, 1.0] {
        t = Pan::fit(&near(&t, k * tight))?;
    }
    let mut spots: Vec<(i64, i64)> = near(&t, tight).iter().map(|p| ((p.1.0 / 3.0) as i64, (p.1.1 / 3.0) as i64)).collect();
    spots.sort_unstable();
    spots.dedup();
    Some((t, spots.len()))
}

/// Điểm đặc trưng của ảnh toàn cảnh: chữ ở đây rất nhỏ nên phải phóng to trước khi tìm.
pub fn wide(g: &Gray, mask: &Gray) -> Vec<Feature> {
    features::detect(g, mask, g.w.max(g.h) * 2, 12000)
}

/// Điểm đặc trưng của mảnh phóng to: bỏ chi tiết nhỏ mà ảnh toàn cảnh không thể có.
pub fn piece(g: &Gray, mask: &Gray) -> Vec<Feature> {
    features::detect(g, mask, g.w.max(g.h) / 2, 4000)
}

/// Ít hơn chừng này điểm khớp thì chưa đủ tin. Đo trên 1.581 mảnh thật: đặt đúng trang được ít nhất 37 điểm.
const ENOUGH: usize = 20;
/// Trang đúng phải hơn hẳn trang đứng nhì.
const CLEAR: f64 = 1.5;

type Overlay = Option<Arc<Gray>>;

/// Xếp các loạt ảnh chụp màn hình: mỗi ảnh toàn cảnh là một trang, mảnh phóng to nào của ảnh nào thì về trang đó.
/// Trả về các trang, vùng nút bấm che trên từng ảnh, và những ảnh chưa xếp được (không phải mảnh của ảnh toàn cảnh nào).
pub fn arrange(photos: &[Photo], fixed: &HashMap<(u32, u32), Fixed>, progress: &(dyn Fn(&str, f32) + Sync)) -> (Vec<Page>, Vec<Overlay>, Vec<usize>) {
    let n = photos.len();
    let done = AtomicUsize::new(0);
    let tick = |s: &str, from: f32, part: f32, all: usize| progress(s, from + part * (done.fetch_add(1, Relaxed) + 1) as f32 / all.max(1) as f32);
    let prepare = |i: usize| {
        let im = pixels(&photos[i]);
        let g = Gray::from_rgb(&im);
        let over = fixed.get(&photos[i].size).filter(|f| f.shown(&g)).map(|f| f.mask.clone());
        let mut mask = paper_mask(&im);
        if let Some(o) = &over {
            mask.d.iter_mut().zip(&o.d).for_each(|(m, o)| *m *= 1.0 - o);
        }
        (im, g, mask, over)
    };
    let first: Vec<(Overlay, bool, Vec<Feature>)> = (0..n)
        .into_par_iter()
        .map(|i| {
            let (im, g, mask, over) = prepare(i);
            let whole = letterbox(&im).is_some();
            let f = if whole { Vec::new() } else { piece(&g, &mask) };
            tick("Tìm điểm đặc trưng", 0.02, 0.5, n);
            (over, whole, f)
        })
        .collect();
    let overlays: Vec<Overlay> = first.iter().map(|f| f.0.clone()).collect();
    // Chụp màn hình hai lần cùng một tấm toàn cảnh thì vẫn chỉ là một trang.
    let same = |a: usize, b: usize| photos[a].size == photos[b].size && twin(&photos[a].thumb, &photos[b].thumb);
    let mut wholes: Vec<usize> = Vec::new();
    let mut twins: Vec<(usize, usize)> = Vec::new();
    for i in (0..n).filter(|&i| first[i].1) {
        match wholes.last() {
            Some(&w) if same(w, i) => twins.push((i, w)),
            _ => wholes.push(i),
        }
    }
    if wholes.is_empty() {
        return (Vec::new(), overlays, (0..n).collect());
    }
    // Ảnh toàn cảnh phải phóng gấp đôi trước khi tìm điểm nên rất tốn RAM: làm từng nhóm nhỏ.
    done.store(0, Relaxed);
    let mut far: Vec<Vec<Feature>> = Vec::new();
    for part in wholes.chunks(4) {
        far.par_extend(part.par_iter().map(|&i| {
            let (_, g, mask, _) = prepare(i);
            tick("Xem ảnh toàn cảnh", 0.52, 0.3, wholes.len());
            wide(&g, &mask)
        }));
    }
    done.store(0, Relaxed);
    let pieces: Vec<usize> = (0..n).filter(|&i| !first[i].1 && wholes.iter().any(|&w| photos[w].size == photos[i].size)).collect();
    let try_on = |i: usize, k: usize| -> Option<(Pan, usize)> {
        let w = &photos[wholes[k]];
        (w.size == photos[i].size).then(|| place(&first[i].2, &far[k], 0.88, w.size.0.max(w.size.1) as f64 / 1266.0)).flatten()
    };
    let mut put: Vec<Option<(usize, Pan, usize)>> = pieces
        .par_iter()
        .map(|&i| {
            tick("Xếp mảnh vào trang", 0.82, 0.16, pieces.len());
            let k = wholes.partition_point(|&w| w < i).max(1) - 1;
            // Người dùng xem trọn trang rồi mới phóng to, nên thử trang ngay trước và ngay sau; không được mới thử hết.
            let near = [Some(k), (k + 1 < wholes.len()).then_some(k + 1)];
            let pick = |ks: &mut dyn Iterator<Item = usize>| {
                let mut v: Vec<(usize, Pan, usize)> = ks.filter_map(|k| try_on(i, k).map(|(p, c)| (k, p, c))).collect();
                v.sort_by_key(|t| std::cmp::Reverse(t.2));
                let second = v.get(1).map_or(0, |t| t.2);
                v.into_iter().next().filter(|t| t.2 >= ENOUGH && t.2 as f64 >= CLEAR * second as f64)
            };
            pick(&mut near.into_iter().flatten()).or_else(|| pick(&mut (0..wholes.len())))
        })
        .collect();
    // Mảnh gần như trắng trơn: nhờ mảnh bên cạnh đã biết chỗ (cũng là cùng một ảnh gốc).
    for _ in 0..3 {
        let more: Vec<(usize, (usize, Pan, usize))> = (0..pieces.len())
            .into_par_iter()
            .filter(|&a| put[a].is_none())
            .filter_map(|a| {
                let around = (a.saturating_sub(4)..(a + 5).min(pieces.len())).filter(|&b| b != a && put[b].is_some());
                let (k, p, c) = around.filter_map(|b| {
                    let (k, base, _) = put[b]?;
                    let (p, c) = place(&first[pieces[a]].2, &first[pieces[b]].2, 0.86, 2.5)?;
                    Some((k, Pan { s: base.s * p.s, x: base.s * p.x + base.x, y: base.s * p.y + base.y }, c))
                }).max_by_key(|t| t.2)?;
                (c >= ENOUGH).then_some((a, (k, p, c)))
            })
            .collect();
        if more.is_empty() {
            break;
        }
        more.into_iter().for_each(|(a, t)| put[a] = Some(t));
    }
    let mut pages: Vec<Page> = wholes.iter().map(|&w| Page { main: w, sups: Vec::new() }).collect();
    for (&i, p) in pieces.iter().zip(&put) {
        if let Some((k, p, c)) = p {
            pages[*k].sups.push(Sup { photo: i, to_main: Some(p.matrix()), why: Why::Zoomed(*c) });
        }
    }
    for (i, w) in twins {
        let k = wholes.partition_point(|&x| x < w);
        pages[k].sups.push(Sup { photo: i, to_main: Some(Mat3::IDENTITY), why: Why::Zoomed(first[i].2.len()) });
    }
    pages.iter_mut().for_each(|p| p.sups.sort_by_key(|s| s.photo));
    let used: std::collections::HashSet<usize> = pages.iter().flat_map(|p| p.sups.iter().map(|s| s.photo).chain([p.main])).collect();
    (pages, overlays, (0..n).filter(|i| !used.contains(i)).collect())
}

/// Hai ảnh thu nhỏ giống nhau tới mức chỉ có thể là một.
fn twin(a: &RgbImage, b: &RgbImage) -> bool {
    let d: u64 = a.as_raw().iter().zip(b.as_raw()).map(|(x, y)| x.abs_diff(*y) as u64).sum();
    a.dimensions() == b.dimensions() && d < a.as_raw().len() as u64
}

/// Một mảnh đã biết chỗ.
pub struct Shot {
    pub rgb: Arc<RgbImage>,
    pub overlay: Overlay,
    pub pan: Pan,
}

/// Tấm ảnh gốc dựng lại từ các mảnh.
pub struct Whole {
    /// Màu thật, để cắt hình minh hoạ.
    pub color: RgbImage,
    /// Đã san sáng, nền bàn và tay thành trắng: để đọc chữ.
    pub ink: Gray,
}

/// Cạnh một ô khi dò nút bấm, tính theo điểm của mảnh.
const TILE: usize = 12;

/// Nút bấm, thanh công cụ, thanh vuốt của điện thoại đè lên mảnh: mảnh và ảnh toàn cảnh vốn là một, nên chỗ nào sáng tối
/// khác hẳn nhau thì chỗ đó không phải giấy. Trả về lưới ô, `true` là bị che.
fn buttons(s: &Shot, base: &Gray, bars: (usize, usize)) -> (usize, Vec<bool>) {
    let g = Gray::from_rgb(&s.rgb);
    let (nx, ny) = (g.w.div_ceil(TILE), g.h.div_ceil(TILE));
    // Trung bình một vùng cỡ `r` quanh điểm, trên ảnh toàn cảnh đã làm mờ sẵn cho bằng ô của mảnh.
    let cell = TILE as f64 * s.pan.s;
    let soft = if cell > 1.5 { base.blur((cell * 0.4) as f32) } else { base.clone() };
    let mean = g.box_mean(TILE / 2);
    let (lo, hi) = (bars.0 as f64 + 3.0, (base.h - bars.1) as f64 - 4.0);
    let odd: Vec<bool> = (0..nx * ny)
        .into_par_iter()
        .map(|k| {
            let (x, y) = ((k % nx * TILE + TILE / 2).min(g.w - 1), (k / nx * TILE + TILE / 2).min(g.h - 1));
            let p = s.pan.apply((x as f64, y as f64));
            if p.1 < lo || p.1 > hi || p.0 < 3.0 || p.0 > base.w as f64 - 4.0 {
                return true;
            }
            // Căn lệch nửa điểm hay độ nét khác nhau thì giá trị vẫn nằm trong khoảng của vùng lân cận.
            let r = (cell * 1.1).max(1.3);
            let (mut a, mut b) = (f32::MAX, f32::MIN);
            for j in -2..=2 {
                for i in -2..=2 {
                    let v = soft.sample((p.0 + i as f64 * r * 0.5) as f32, (p.1 + j as f64 * r * 0.5) as f32);
                    (a, b) = (a.min(v), b.max(v));
                }
            }
            let v = mean.at(x, y);
            v < a - 0.07 || v > b + 0.07
        })
        .collect();
    let near = |k: usize, r: i32| {
        let (x, y) = ((k % nx) as i32, (k / nx) as i32);
        (y - r..=y + r).flat_map(move |j| (x - r..=x + r).map(move |i| (i, j))).filter(move |&(i, j)| i >= 0 && j >= 0 && i < nx as i32 && j < ny as i32).map(move |(i, j)| j as usize * nx + i as usize)
    };
    // Ô lẻ loi là nhiễu; cả cụm thì là nút, nới thêm cho hết bóng mờ quanh nó.
    let core: Vec<bool> = (0..nx * ny).map(|k| odd[k] && near(k, 1).filter(|&n| odd[n]).count() >= 3).collect();
    (nx, (0..nx * ny).map(|k| near(k, 3).any(|n| core[n])).collect())
}

/// Khoảng cách giữa hai mốc chọn ảnh, tính theo điểm của khung chung.
const NODE: usize = 48;

/// Dựng lại tấm ảnh gốc: ở mỗi chỗ lấy mảnh nét nhất. Các mảnh khớp nhau tuyệt đối nên chỉ cần chuyển êm từ mảnh này
/// sang mảnh kia. `shots[0]` là ảnh toàn cảnh.
pub fn compose(shots: &[Shot], max_zoom: f64) -> Whole {
    let base = &shots[0].rgb;
    let (top, bottom) = letterbox(base).unwrap_or((0, 0));
    let (bw, bh) = (base.width() as usize, base.height() as usize - top - bottom);
    let zoom = shots.iter().map(|s| 1.0 / s.pan.s).fold(1.0, f64::max).min(max_zoom).min((24.0e6 / (bw * bh) as f64).sqrt());
    let (w, h) = ((bw as f64 * zoom) as usize, (bh as f64 * zoom) as usize);
    let plain = Gray::from_rgb(base);
    let covered: Vec<(usize, Vec<bool>)> = shots.par_iter().enumerate().map(|(k, s)| if k == 0 { (0, Vec::new()) } else { buttons(s, &plain, (top, bottom)) }).collect();
    // Điểm (x, y) của khung nằm ở đâu trên mảnh; None nếu ra ngoài hoặc bị nút che.
    let spot = |k: usize, x: f64, y: f64| -> Option<(f64, f64)> {
        let s = &shots[k];
        let p = (((x + 0.5) / zoom - 0.5 - s.pan.x) / s.pan.s, ((y + 0.5) / zoom - 0.5 + top as f64 - s.pan.y) / s.pan.s);
        let (sw, sh) = (s.rgb.width() as f64, s.rgb.height() as f64);
        let out = p.0 < 3.0 || p.1 < 3.0 || p.0 > sw - 5.0 || p.1 > sh - 5.0;
        let (nx, hidden) = &covered[k];
        let under = |p: (f64, f64)| hidden.get(p.1 as usize / TILE * nx + p.0 as usize / TILE).copied().unwrap_or(false);
        (!out && !under(p) && !s.overlay.as_ref().is_some_and(|o| o.at(p.0 as usize, p.1 as usize) > 0.5)).then_some(p)
    };
    let luma = |s: &Shot, p: (f64, f64)| {
        let c = pick(&s.rgb, p);
        0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
    };
    // Mỗi mốc chọn mảnh có nét gắt nhất quanh nó.
    let (nx, ny) = (w / NODE + 2, h / NODE + 2);
    let best: Vec<usize> = (0..nx * ny)
        .into_par_iter()
        .map(|k| {
            let (cx, cy) = (((k % nx) * NODE) as f64, ((k / nx) * NODE) as f64);
            let r = NODE as f64;
            let score = |n: usize| -> Option<f32> {
                let s = &shots[n];
                // Mảnh phải phủ trọn vùng mà mốc này có ảnh hưởng.
                let clamp = |x: f64, y: f64| (x.clamp(4.0 * zoom, (w as f64 - 6.0 * zoom).max(4.0 * zoom)), y.clamp(4.0 * zoom, (h as f64 - 6.0 * zoom).max(4.0 * zoom)));
                for (dx, dy) in [(-r, -r), (r, -r), (-r, r), (r, r), (0.0, 0.0)] {
                    let q = clamp(cx + dx, cy + dy);
                    spot(n, q.0, q.1)?;
                }
                let mut e = 0.0f32;
                for j in (-(NODE as i32)..NODE as i32).step_by(4) {
                    for i in (-(NODE as i32)..NODE as i32).step_by(4) {
                        let at = |dx: f64, dy: f64| {
                            let q = clamp(cx + i as f64 + dx, cy + j as f64 + dy);
                            spot(n, q.0, q.1).map(|p| luma(s, p))
                        };
                        let c = at(0.0, 0.0)?;
                        let n = [at(1.6, 0.0)?, at(-1.6, 0.0)?, at(0.0, 1.6)?, at(0.0, -1.6)?];
                        e += (4.0 * c - n.iter().sum::<f32>()).abs();
                    }
                }
                Some(e)
            };
            (0..shots.len()).filter_map(|i| Some((i, score(i)?))).max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |b| b.0)
        })
        .collect();
    let mut color = RgbImage::new(w as u32, h as u32);
    color.as_mut().par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        let (j, b) = (y / NODE, (y % NODE) as f32 / NODE as f32);
        for (x, o) in row.chunks_exact_mut(3).enumerate() {
            let (i, a) = (x / NODE, (x % NODE) as f32 / NODE as f32);
            let mut sum = [0.0f32; 4];
            for (k, wt) in [(j * nx + i, (1.0 - a) * (1.0 - b)), (j * nx + i + 1, a * (1.0 - b)), ((j + 1) * nx + i, (1.0 - a) * b), ((j + 1) * nx + i + 1, a * b)] {
                if wt <= 0.0 {
                    continue;
                }
                if let Some(p) = spot(best[k], x as f64, y as f64) {
                    let c = pick(&shots[best[k]].rgb, p);
                    (0..3).for_each(|n| sum[n] += wt * c[n]);
                    sum[3] += wt;
                }
            }
            if sum[3] < 0.05 {
                // Sát mép, hoặc chỗ bị nút che ở mọi mảnh: lấy thẳng từ ảnh toàn cảnh.
                let p = ((x as f64 + 0.5) / zoom - 0.5, (y as f64 + 0.5) / zoom - 0.5 + top as f64);
                let c = pick(base, (p.0.max(0.0), p.1.max(0.0)));
                (0..3).for_each(|n| sum[n] = c[n]);
                sum[3] = 1.0;
            }
            (0..3).for_each(|n| o[n] = (sum[n] / sum[3] + 0.5) as u8);
        }
    });
    if std::env::var_os("QUETCHU_TIMING").is_some() {
        let mut n = vec![0; shots.len()];
        best.iter().for_each(|&b| n[b] += 1);
        eprintln!("dựng lại {w}x{h}, phóng {zoom:.2}, số mốc mỗi mảnh nhận: {n:?}");
    }
    let content = image::imageops::crop_imm(&**base, 0, top as u32, bw as u32, bh as u32).to_image();
    let paper = page(&content).resize(w, h);
    let mut ink = crate::mosaic::flatten(&Gray::from_rgb(&color));
    ink.d.par_iter_mut().zip(&paper.d).for_each(|(v, p)| if *p < 0.5 { *v = 1.0 });
    Whole { color, ink }
}

/// Phần giấy của tấm ảnh (1), còn lại là bàn, tay, bìa (0). Ảnh in kín mảng nằm sát mép tấm ảnh thì trông cũng tối như
/// nền bàn, nhưng nó không có màu và vuông vắn, nên được trả lại.
fn page(im: &RgbImage) -> Gray {
    let mut out = crate::mosaic::paper_from(crate::img::paper_near(im, 5));
    let tint = crate::img::tinted(im, 5);
    let lost = Gray { w: out.w, h: out.h, d: out.d.iter().zip(&tint).map(|(p, t)| if *p < 0.5 && !t { 0.0 } else { 1.0 }).collect() };
    for c in crate::clean::components(&lost, 0.5) {
        let big = c.w() * 10 > out.w && c.h() * 10 > out.w;
        if big && c.px.len() * 100 > c.w() * c.h() * 62 {
            c.px.iter().for_each(|&i| out.d[i as usize] = 1.0);
        }
    }
    out
}

/// Màu tại một điểm lẻ, nội suy hai chiều.
#[inline]
pub fn pick(im: &RgbImage, p: (f64, f64)) -> [f32; 3] {
    let (w, h) = (im.width() as usize, im.height() as usize);
    let (x, y) = (p.0.clamp(0.0, (w - 1) as f64), p.1.clamp(0.0, (h - 1) as f64));
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (a, b) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
    let raw = im.as_raw();
    let g = |x: usize, y: usize, c: usize| raw[(y * w + x) * 3 + c] as f32;
    std::array::from_fn(|c| (g(x0, y0, c) * (1.0 - a) + g(x1, y0, c) * a) * (1.0 - b) + (g(x0, y1, c) * (1.0 - a) + g(x1, y1, c) * a) * b)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tấm ảnh gốc giả: vài chục dòng "chữ" là các hình ngẫu nhiên, trên nền giấy hơi xám.
    fn original(seed: u64) -> Gray {
        let (w, h) = (1200usize, 1600usize);
        let mut r = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = move || {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            r
        };
        let mut g = Gray::new(w, h, 0.9);
        for row in 0..22 {
            for col in 0..34 {
                let bits = next();
                if bits % 7 == 0 {
                    continue;
                }
                for k in 0..35 {
                    if bits >> (k + 8) & 1 == 1 {
                        let (x, y) = (70 + col * 31 + k % 5 * 5, 60 + row * 68 + k / 5 * 5);
                        (y..y + 5).for_each(|y| g.d[y * w + x..y * w + x + 5].fill(0.12));
                    }
                }
            }
        }
        g.blur(0.8)
    }

    /// Màn hình 400x860 đang xem ảnh ở độ phóng `z`, góc trên trái là (x, y) của ảnh toàn cảnh.
    fn screen(o: &Gray, z: f64, x: f64, y: f64, bar: bool) -> RgbImage {
        let (w, h) = (400u32, 860u32);
        let k = o.w as f64 / w as f64;
        let src = if k / z > 1.2 { o.blur((0.45 * k / z) as f32) } else { o.clone() };
        let top = (h as f64 - o.h as f64 / k) / 2.0;
        RgbImage::from_fn(w, h, |i, j| {
            let p = (((i as f64) / z + x) * k, ((j as f64) / z + y - top) * k);
            let out = p.0 < 0.0 || p.1 < 0.0 || p.0 >= o.w as f64 || p.1 >= o.h as f64;
            let v = if out { 0.0 } else { src.sample(p.0 as f32, p.1 as f32) };
            // Thanh vuốt của điện thoại đè lên ảnh.
            let v = if bar && j > 838 && j < 846 && i > 130 && i < 270 { 0.05 } else { v };
            image::Rgb([(v * 255.0) as u8; 3])
        })
    }

    fn photos(list: Vec<RgbImage>) -> Vec<Photo> {
        list.into_iter().enumerate().map(|(i, im)| Photo::from_memory(&format!("IMG_{i:04}.PNG"), Arc::new(im))).collect()
    }

    #[test]
    fn letterbox_means_the_whole_photo_is_in_view() {
        let o = original(1);
        let (a, b) = letterbox(&screen(&o, 1.0, 0.0, 0.0, false)).unwrap();
        assert!((a as i32 - 163).abs() <= 2 && a.abs_diff(b) <= 1, "{a} {b}");
        assert!(letterbox(&screen(&o, 3.0, 100.0, 300.0, false)).is_none());
        // Phóng to rồi kéo lên mép trên: chỉ một bên có viền đen.
        assert!(letterbox(&screen(&o, 2.0, 50.0, 100.0, false)).is_none());
    }

    #[test]
    fn a_white_frame_with_a_clock_and_buttons_still_counts() {
        let mut im = screen(&original(1), 1.0, 0.0, 0.0, false);
        let (a, b) = letterbox(&im).unwrap();
        for (x, y, p) in im.enumerate_pixels_mut() {
            let bar = (y as usize) < a || y as usize >= 860 - b;
            // Đồng hồ ở trên, ba nút tròn ở dưới.
            let mark = (y > 20 && y < 40 && x > 30 && x < 90) || (y > 780 && y < 815 && x % 130 < 35);
            if bar {
                p.0 = if mark { [40, 90, 200] } else { [250; 3] };
            }
        }
        assert_eq!(letterbox(&im), Some((a, b)));
        // Đang phóng to mà hiện thanh công cụ: hai thanh cao thấp khác nhau.
        let mut im = screen(&original(1), 3.0, 100.0, 300.0, false);
        for (_, y, p) in im.enumerate_pixels_mut() {
            if !(60..760).contains(&y) {
                p.0 = [250; 3];
            }
        }
        assert_eq!(letterbox(&im), None);
    }

    #[test]
    fn pieces_go_back_to_the_photo_they_came_from() {
        let (a, b) = (original(1), original(2));
        let view = |o: &Gray, z, x, y| screen(o, z, x, y, true);
        let list = photos(vec![
            view(&a, 1.0, 0.0, 0.0),
            view(&a, 1.0, 0.0, 0.0),
            view(&a, 3.0, 40.0, 200.0),
            view(&a, 2.5, 200.0, 380.0),
            view(&b, 1.0, 0.0, 0.0),
            view(&b, 3.0, 40.0, 200.0),
            // Quay lại chụp thêm một mảnh của trang trước.
            view(&a, 2.2, 150.0, 180.0),
        ]);
        let (pages, _, rest) = arrange(&list, &HashMap::new(), &|_, _| {});
        let got: Vec<(usize, Vec<usize>)> = pages.iter().map(|p| (p.main, p.sups.iter().map(|s| s.photo).collect())).collect();
        assert_eq!(got, [(0, vec![1, 2, 3, 6]), (4, vec![5])]);
        assert!(rest.is_empty());
        let p = Pan::of(&pages[0].sups[1].to_main.unwrap()).unwrap();
        assert!((p.s - 1.0 / 3.0).abs() < 5e-4 && (p.x - 40.0).abs() < 0.4 && (p.y - 200.0).abs() < 0.4, "{p:?}");
    }

    #[test]
    fn the_rebuilt_photo_is_sharp_and_free_of_buttons() {
        let o = original(3);
        let views = [(1.0, 0.0, 0.0), (3.0, 0.0, 163.0), (3.0, 130.0, 163.0), (3.0, 266.0, 163.0), (3.0, 0.0, 400.0), (3.0, 130.0, 400.0), (3.0, 266.0, 400.0)];
        let shots: Vec<Shot> = views.iter().map(|&(z, x, y)| Shot { rgb: Arc::new(screen(&o, z, x, y, z > 1.0)), overlay: None, pan: Pan { s: 1.0 / z, x, y } }).collect();
        let w = compose(&shots, 3.0);
        let g = Gray::from_rgb(&w.color);
        assert!(g.w.abs_diff(1200) < 4 && g.h.abs_diff(1600) < 12, "{}x{}", g.w, g.h);
        // So với ảnh gốc: sai lệch trung bình nhỏ, và không còn vệt nào của thanh vuốt.
        let (mut sum, mut worst, mut n) = (0.0f32, 0.0f32, 0.0f32);
        let near = |x: usize, y: usize| {
            let around = |k: f32| o.sample(x as f32 * o.w as f32 / g.w as f32 + k, y as f32 * o.h as f32 / g.h as f32);
            let v = g.at(x, y);
            [-1.5, -0.75, 0.0, 0.75, 1.5].iter().map(|k| (around(*k) - v).abs()).fold(f32::MAX, f32::min)
        };
        for y in (30..1500).step_by(3) {
            for x in (30..1170).step_by(3) {
                let d = near(x, y);
                (sum, worst, n) = (sum + d, worst.max(d), n + 1.0);
            }
        }
        assert!(sum / n < 0.03, "lệch trung bình {}", sum / n);
        let dark = (30..1500).step_by(3).flat_map(|y| (30..1170).step_by(3).map(move |x| (x, y))).filter(|&(x, y)| near(x, y) > 0.45).count();
        assert!(dark < 60, "{dark} điểm khác hẳn ảnh gốc, tệ nhất {worst}");
    }
}
