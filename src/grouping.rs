//! Tự nhận ra ảnh nào là trang chính, ảnh nào là hình sup của trang nào.
//!
//! Ý tưởng: tìm điểm đặc trưng trên từng ảnh, so từng cặp ảnh, rồi chỉ chấp nhận khi các điểm khớp
//! cùng tuân theo MỘT phép biến đổi hình học. Chữ giống nhau ở hai trang khác nhau không qua được
//! bước này, vì chúng không nằm đúng vị trí tương đối với nhau.
use crate::features::{self, Feature};
use crate::geom::{Mat3, Pt, dist, fit_homography, fit_similarity};
use crate::img::{Gray, paper_mask};
use crate::photo::Photo;
use rayon::prelude::*;

#[derive(Clone, Debug)]
pub struct Link {
    pub a: usize,
    pub b: usize,
    /// Biến toạ độ ảnh `a` thành toạ độ ảnh `b`.
    pub h: Mat3,
    pub inliers: usize,
    /// Tỉ lệ mảng chữ trùng nhau thật khi chồng hai ảnh (0..1).
    pub agree: f64,
    /// Độ phóng của `b` so với `a` ở vùng chung.
    pub zoom: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// Khớp hình học, kèm số điểm khớp.
    Matched(usize),
    /// Mảnh phóng to của chính ảnh toàn cảnh (ảnh chụp màn hình), đặt được chính xác tới từng điểm ảnh.
    Zoomed(usize),
    /// Không khớp được, đoán theo thứ tự chụp. Cần người dùng xem lại.
    Guessed,
    /// Người dùng tự gán.
    Manual,
}

#[derive(Clone, Debug)]
pub struct Sup {
    pub photo: usize,
    /// Toạ độ hình sup -> toạ độ trang chính. `None` khi chưa căn được.
    pub to_main: Option<Mat3>,
    pub why: Why,
}

#[derive(Clone, Debug)]
pub struct Page {
    pub main: usize,
    pub sups: Vec<Sup>,
}

pub struct Analysis {
    pub pages: Vec<Page>,
    pub links: Vec<Link>,
    /// Vùng nút bấm, thanh trạng thái... dính cố định trên ảnh chụp màn hình (1 = che).
    pub overlays: Vec<Option<std::sync::Arc<Gray>>>,
}

const MIN_INLIERS: usize = 14;
const MIN_AGREE: f64 = 0.5;

/// Chi tiết đứng yên một chỗ trên nhiều ảnh cùng cỡ (nút cắt ảnh, thanh vuốt...).
pub struct Fixed {
    pub mask: std::sync::Arc<Gray>,
    /// Điểm nằm trên cạnh của chi tiết đó, kèm hướng cạnh.
    pts: Vec<(usize, f32, f32)>,
}

impl Fixed {
    /// Ảnh này có thật sự hiện chi tiết đó không.
    pub fn shown(&self, g: &Gray) -> bool {
        let ok = self
            .pts
            .iter()
            .filter(|&&(i, ux, uy)| {
                let (dx, dy) = (g.d[i + 1] - g.d[i - 1], g.d[i + g.w] - g.d[i - g.w]);
                let m = dx.hypot(dy);
                m > 0.04 && (dx * ux + dy * uy) / m > 0.7
            })
            .count();
        ok * 2 > self.pts.len()
    }
}

pub fn static_overlay(imgs: &[Gray]) -> Option<Fixed> {
    let n = imgs.len();
    if n < 6 {
        return None;
    }
    let (w, h) = (imgs[0].w, imgs[0].h);
    let mut hit = Gray::new(w, h, 0.0);
    hit.d.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        if y == 0 || y >= h - 1 {
            return;
        }
        for x in 1..w - 1 {
            let i = y * w + x;
            let (mut sx, mut sy, mut c) = (0.0f32, 0.0f32, 0usize);
            for g in imgs {
                let (dx, dy) = (g.d[i + 1] - g.d[i - 1], g.d[i + w] - g.d[i - w]);
                let m = dx.hypot(dy);
                if m > 0.06 {
                    sx += dx / m;
                    sy += dy / m;
                    c += 1;
                }
            }
            // Cạnh cùng hướng, cùng chỗ, ở quá nửa số ảnh.
            if c * 2 > n && sx.hypot(sy) > 0.85 * c as f32 {
                row[x] = 1.0;
            }
        }
    });
    let near = hit.box_mean(6);
    let core = Gray { w, h, d: hit.d.iter().zip(&near.d).map(|(a, b)| if *a > 0.5 && *b > 0.10 { 1.0 } else { 0.0 }).collect() };
    if core.d.iter().sum::<f32>() < 40.0 {
        return None;
    }
    // Hướng cạnh trung bình tại các điểm lõi, để hỏi từng ảnh: "có nút này không?"
    let pts: Vec<(usize, f32, f32)> = (0..w * h)
        .filter(|&i| core.d[i] > 0.5)
        .map(|i| {
            let (mut sx, mut sy) = (0.0f32, 0.0f32);
            for g in imgs {
                let (dx, dy) = (g.d[i + 1] - g.d[i - 1], g.d[i + w] - g.d[i - w]);
                let m = dx.hypot(dy);
                if m > 0.06 {
                    sx += dx / m;
                    sy += dy / m;
                }
            }
            let m = sx.hypot(sy).max(1e-6);
            (i, sx / m, sy / m)
        })
        .collect();
    let grown = core.box_mean((w.min(h) / 13).max(8));
    let mask = Gray { w, h, d: grown.d.iter().map(|v| if *v > 0.0004 { 1.0 } else { 0.0 }).collect() };
    Some(Fixed { mask: std::sync::Arc::new(mask), pts })
}

/// Ảnh xám đầy đủ; file vừa biến mất thì coi như trang trắng, lúc đọc chữ app sẽ báo rõ.
pub(crate) fn pixels(p: &Photo) -> std::sync::Arc<image::RgbImage> {
    p.rgb().unwrap_or_else(|_| std::sync::Arc::new(image::RgbImage::from_pixel(p.size.0, p.size.1, image::Rgb([255; 3]))))
}

/// Chi tiết dính cố định của từng cỡ ảnh. Vài chục ảnh rải đều là đủ để nhận ra, không cần nạp hết cả loạt.
fn fixed(photos: &[Photo]) -> std::collections::HashMap<(u32, u32), Fixed> {
    let mut sizes: Vec<(u32, u32)> = photos.iter().map(|p| p.size).collect();
    sizes.sort_unstable();
    sizes.dedup();
    let one = |s: (u32, u32)| {
        let same: Vec<&Photo> = photos.iter().filter(|p| p.size == s).collect();
        let n = same.len().min(40);
        if n < 6 {
            return None;
        }
        let some: Vec<Gray> = (0..n).into_par_iter().map(|k| Gray::from_rgb(&pixels(same[k * same.len() / n]))).collect();
        Some((s, static_overlay(&some)?))
    };
    sizes.into_iter().filter_map(one).collect()
}

/// Kiểm tra hình học cho một cặp ảnh. Trả về phép biến `a -> b`.
pub fn verify(fa: &[Feature], fb: &[Feature], m: &[(usize, usize)], bdim: f64) -> Option<(Mat3, usize)> {
    if m.len() < 8 {
        return None;
    }
    let pairs: Vec<(Pt, Pt, f64, f64)> = m
        .iter()
        .map(|&(i, j)| {
            let (p, q) = (&fa[i], &fb[j]);
            ((p.x as f64, p.y as f64), (q.x as f64, q.y as f64), (q.size / p.size) as f64, (q.angle - p.angle) as f64)
        })
        .collect();
    let pick = |h: &Mat3, tol: f64| -> Vec<(Pt, Pt)> {
        pairs.iter().filter(|p| dist(h.apply(p.0), p.1) < tol).map(|p| (p.0, p.1)).collect()
    };
    // Mỗi cặp điểm tự nó đã cho một phép đồng dạng, nên thử hết thay vì bốc ngẫu nhiên.
    let loose = 0.025 * bdim;
    let mut best: (usize, Mat3) = (0, Mat3::IDENTITY);
    for p in &pairs {
        let (sn, cs) = p.3.sin_cos();
        let (a, b) = (p.2 * cs, p.2 * sn);
        let h = Mat3::similarity(a, b, p.1.0 - a * p.0.0 + b * p.0.1, p.1.1 - b * p.0.0 - a * p.0.1);
        let c = pairs
            .iter()
            .filter(|q| (q.2 / p.2).ln().abs() < 0.45 && dist(h.apply(q.0), q.1) < loose)
            .count();
        if c > best.0 {
            best = (c, h);
        }
    }
    if best.0 < 6 {
        return None;
    }
    let mut sim = best.1;
    for t in [0.025, 0.015, 0.008, 0.005] {
        if let Some(h) = fit_similarity(&pick(&sim, t * bdim)) {
            sim = h;
        }
    }
    let tight = (0.0032 * bdim).max(2.5);
    let sim_in = pick(&sim, tight);
    // Ảnh chụp lại từ góc khác cần phép chiếu phối cảnh: nới dần từ vùng đã khớp.
    let mut hom = sim;
    for t in [0.025, 0.02, 0.012, 0.008, 0.005, 0.0032, 0.0032] {
        let s = pick(&hom, (t * bdim).max(2.5));
        if s.len() < 10 {
            break;
        }
        if let Some(h) = fit_homography(&s) {
            hom = h;
        }
    }
    let hom_in = pick(&hom, tight);
    let (h, inl) = if uniq(&hom_in) as f64 > 1.25 * uniq(&sim_in) as f64 + 5.0 { (hom, hom_in) } else { (sim, sim_in) };
    let n = uniq(&inl);
    // Các điểm khớp phải trải trên một mảng giấy, không dồn vào một góc.
    let ext = |f: &dyn Fn(&(Pt, Pt)) -> f64| {
        let mut v: Vec<f64> = inl.iter().map(f).collect();
        v.sort_by(f64::total_cmp);
        if v.is_empty() { 0.0 } else { v[v.len() * 95 / 100] - v[v.len() * 5 / 100] }
    };
    let (ex, ey) = (ext(&|p| p.1.0), ext(&|p| p.1.1));
    (n >= 8 && ex > 0.05 * bdim && ey > 0.05 * bdim).then_some((h, n))
}

fn uniq(v: &[(Pt, Pt)]) -> usize {
    let mut k: Vec<(i64, i64)> = v.iter().map(|p| ((p.1.0 / 3.0) as i64, (p.1.1 / 3.0) as i64)).collect();
    k.sort_unstable();
    k.dedup();
    k.len()
}

/// Thử căn lại các hình sup chưa có vị trí (do người dùng tự gán hoặc đoán theo thứ tự).
/// Đã biết trước hai ảnh cùng trang nên chấp nhận ít điểm khớp hơn, nhưng vẫn phải trùng chữ thật.
pub fn settle(photos: &[Photo], pages: &mut [Page], overlays: &[Option<std::sync::Arc<Gray>>]) {
    let prep = |i: usize| {
        let im = pixels(&photos[i]);
        let (g, m) = (Gray::from_rgb(&im), paper_mask(&im));
        let f = features::detect(&g, &m, 2400, 5000);
        (g, m, f)
    };
    pages.par_iter_mut().filter(|p| p.sups.iter().any(|s| s.to_main.is_none())).for_each(|p| {
        let (gm, _, fm) = prep(p.main);
        for s in p.sups.iter_mut().filter(|s| s.to_main.is_none()) {
            let (gs, ms, fs) = prep(s.photo);
            let m = features::match_features(&fs, &fm, 0.92);
            let Some((h, n)) = verify(&fs, &fm, &m, gm.w.max(gm.h) as f64) else { continue };
            let h = refine(&same_scale(&gs, &ms, &h), &fm, h);
            let same = agreement(&gs, &gm, &overlays[s.photo], &overlays[p.main], &h).unwrap_or(0.0);
            if sane(&h, gs.w as f64, gs.h as f64) && same >= 0.4 {
                s.to_main = Some(h);
                if s.why == Why::Guessed {
                    s.why = Why::Matched(n);
                }
            }
        }
    });
}

/// Tìm lại điểm đặc trưng của hình sup sau khi thu về đúng cỡ chữ của trang chính.
/// Ở cỡ gốc, chi tiết nhỏ của hình phóng to lấn át, mà trang chính thì không có các chi tiết đó.
fn same_scale(g: &Gray, mask: &Gray, h: &Mat3) -> Vec<Feature> {
    let s = (h.local_scale((g.w as f64 / 2.0, g.h as f64 / 2.0)) * 1.25).clamp(0.12, 1.0);
    let (w, hh) = ((g.w as f64 * s) as usize, (g.h as f64 * s) as usize);
    let small = g.resize(w.max(40), hh.max(40));
    let m = mask.resize(small.w, small.h);
    let m = Gray { w: m.w, h: m.h, d: m.d.iter().map(|v| if *v > 0.5 { 1.0 } else { 0.0 }).collect() };
    let k = (g.w as f32 / small.w as f32, g.h as f32 / small.h as f32);
    let mut f = features::detect(&small, &m, 2400, 5000);
    for p in &mut f {
        p.x *= k.0;
        p.y *= k.1;
        p.size *= k.0;
    }
    f
}

/// Tinh chỉnh phép biến hình sup -> trang chính bằng cách khớp lại trực tiếp hai ảnh.
fn refine(fs: &[Feature], fm: &[Feature], h0: Mat3) -> Mat3 {
    let pairs = |h: &Mat3, r: f32| -> Vec<(Pt, Pt)> {
        features::guided(fs, fm, h, r)
            .into_iter()
            .map(|(i, j)| ((fs[i].x as f64, fs[i].y as f64), (fm[j].x as f64, fm[j].y as f64)))
            .collect()
    };
    let near = |h: &Mat3, v: &[(Pt, Pt)], t: f64| -> Vec<(Pt, Pt)> { v.iter().copied().filter(|p| dist(h.apply(p.0), p.1) < t).collect() };
    // Tìm độ dịch được nhiều cặp ủng hộ nhất trước, rồi mới khớp chặt dần.
    let first = pairs(&h0, 18.0);
    if first.len() < 12 {
        return h0;
    }
    let off: Vec<Pt> = first.iter().map(|p| { let q = h0.apply(p.0); (p.1.0 - q.0, p.1.1 - q.1) }).collect();
    let votes = |o: &Pt| off.iter().filter(|p| dist(**p, *o) < 2.5).count();
    let Some(o) = off.iter().copied().max_by_key(votes) else { return h0 };
    let mut h = Mat3([1.0, 0.0, o.0, 0.0, 1.0, o.1, 0.0, 0.0, 1.0]).mul(&h0);
    for (r, t) in [(8.0, 6.0), (6.0, 4.0), (4.0, 2.5), (3.0, 1.6), (3.0, 1.2)] {
        let v = near(&h, &pairs(&h, r), t);
        if v.len() < 12 {
            return h;
        }
        if let Some(n) = fit_similarity(&v) {
            h = n;
        }
    }
    // Chỉ dùng phép phối cảnh khi nó giải thích thêm được nhiều điểm (ảnh chụp lại từ góc khác).
    // Giữ bán kính rộng vài vòng để vùng khớp lan dần ra cả ảnh, sau đó mới siết chặt.
    let grow = |start: Mat3, reach: f32| -> Option<Mat3> {
        let mut p = start;
        let wide = [(reach, reach as f64 * 0.62); 7];
        for (r, t) in wide.into_iter().chain([(10.0, 7.0), (7.0, 4.0), (5.0, 2.5), (4.0, 2.0), (3.0, 1.6)]) {
            let v = near(&p, &pairs(&p, r), t);
            if v.len() < 24 {
                return None;
            }
            p = fit_homography(&v)?;
        }
        Some(p)
    };
    let count = |h: &Mat3| uniq(&near(h, &pairs(h, 3.0), 1.6));
    let mut best = (h, count(&h) as f64 * 1.2 + 8.0);
    // Tầm hẹp trước; tầm rộng chỉ dùng khi vẫn còn nhiều điểm chưa khớp, vì dễ nhầm sang dòng bên.
    for reach in [16.0, 28.0, 44.0] {
        for p in [grow(h0, reach), grow(h, reach)].into_iter().flatten() {
            let c = count(&p) as f64;
            if c > best.1 {
                best = (p, c);
            }
        }
        if best.1 > 0.5 * first.len() as f64 {
            break;
        }
    }
    if std::env::var_os("QUETCHU_TIMING").is_some() {
        eprintln!("khớp lại: {} -> {} cặp gần đúng, đồng dạng {}, chọn {:.0} ({:.2})", fs.len(), first.len(), count(&h), best.1, best.1 / first.len() as f64);
    }
    best.0
}

/// Phép biến có hợp lý với ảnh chụp giấy không (không lật, không bóp méo quá mức).
fn sane(h: &Mat3, w: f64, hgt: f64) -> bool {
    let c = [(0.0, 0.0), (w, 0.0), (w, hgt), (0.0, hgt)];
    let s: Vec<f64> = c.iter().chain(&[(w / 2.0, hgt / 2.0)]).map(|&p| h.local_scale(p)).collect();
    let (mn, mx) = s.iter().fold((f64::MAX, 0.0f64), |a, &v| (a.0.min(v), a.1.max(v)));
    let m = &h.0;
    let q = h.apply((w / 2.0, hgt / 2.0));
    let det = (m[0] - m[6] * q.0) * (m[4] - m[7] * q.1) - (m[1] - m[7] * q.0) * (m[3] - m[6] * q.1);
    mn > 0.12 && mx < 9.0 && mx / mn < 4.0 && det > 0.0
}

/// Gom cả lô ảnh: ảnh chụp màn hình phóng to dần đi đường riêng (nhanh và chắc hơn hẳn), còn lại so từng cặp.
pub fn analyze(photos: &[Photo], progress: &(dyn Fn(&str, f32) + Sync)) -> Analysis {
    progress("Xem qua các ảnh", 0.0);
    let fixed = fixed(photos);
    let (mut pages, overlays, rest) = crate::series::arrange(photos, &fixed, &|s, f| progress(s, f));
    if rest.is_empty() {
        return Analysis { pages, links: Vec::new(), overlays };
    }
    // Ảnh còn lại (chụp gần bằng tay, chụp lại từ góc khác...) đem so với các ảnh toàn cảnh và so với nhau.
    let mut ids: Vec<usize> = rest.iter().copied().chain(pages.iter().map(|p| p.main)).collect();
    ids.sort_unstable();
    let some: Vec<Photo> = ids.iter().map(|&i| photos[i].clone()).collect();
    let over: Vec<_> = ids.iter().map(|&i| overlays[i].clone()).collect();
    let known: Vec<bool> = ids.iter().map(|i| !rest.contains(i)).collect();
    let (more, links) = compare(&some, &over, &known, progress);
    for mut p in more {
        p.main = ids[p.main];
        p.sups.iter_mut().for_each(|s| s.photo = ids[s.photo]);
        match pages.iter_mut().find(|q| q.main == p.main) {
            Some(q) => {
                q.sups.append(&mut p.sups);
                q.sups.sort_by_key(|s| s.photo);
            }
            None => pages.push(p),
        }
    }
    pages.sort_by_key(|p| p.main);
    let links = links.into_iter().map(|l| Link { a: ids[l.a], b: ids[l.b], ..l }).collect();
    Analysis { pages, links, overlays }
}

/// So từng cặp ảnh chụp bất kỳ. `known` là những ảnh đã biết chắc là trang chính: hai ảnh như vậy thì khỏi so với nhau.
fn compare(photos: &[Photo], overlays: &[Option<std::sync::Arc<Gray>>], known: &[bool], progress: &(dyn Fn(&str, f32) + Sync)) -> (Vec<Page>, Vec<Link>) {
    let n = photos.len();
    let t0 = std::time::Instant::now();
    progress("Tìm điểm đặc trưng", 0.0);
    let images: Vec<_> = photos.par_iter().map(pixels).collect();
    let gray: Vec<Gray> = images.par_iter().map(|p| Gray::from_rgb(p)).collect();
    let done = std::sync::atomic::AtomicUsize::new(0);
    let masks: Vec<Gray> = (0..n)
        .into_par_iter()
        .map(|i| {
            let mut mask = paper_mask(&images[i]);
            if let Some(o) = &overlays[i] {
                mask.d.iter_mut().zip(&o.d).for_each(|(m, o)| *m *= 1.0 - o);
            }
            mask
        })
        .collect();
    let feats: Vec<Vec<Feature>> = (0..n)
        .into_par_iter()
        .map(|i| {
            let f = features::detect(&gray[i], &masks[i], 1900, 2600);
            let k = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            progress("Tìm điểm đặc trưng", k as f32 / n as f32 * 0.5);
            f
        })
        .collect();
    if std::env::var_os("QUETCHU_TIMING").is_some() {
        eprintln!("điểm đặc trưng: {:?}, trung bình {}/ảnh", t0.elapsed(), feats.iter().map(Vec::len).sum::<usize>() / n.max(1));
    }
    let pairs: Vec<(usize, usize)> = (0..n).flat_map(|i| (i + 1..n).map(move |j| (i, j))).filter(|&(i, j)| !(known[i] && known[j])).collect();
    let done = std::sync::atomic::AtomicUsize::new(0);
    let links: Vec<Link> = pairs
        .par_iter()
        .filter_map(|&(a, b)| {
            let k = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            if k % 32 == 0 {
                progress("So từng cặp ảnh", 0.5 + k as f32 / pairs.len() as f32 * 0.5);
            }
            let m = features::match_features(&feats[a], &feats[b], 0.86);
            let (wa, ha) = (gray[a].w as f64, gray[a].h as f64);
            let (h, inliers) = verify(&feats[a], &feats[b], &m, gray[b].w.max(gray[b].h) as f64)?;
            if inliers < MIN_INLIERS || !sane(&h, wa, ha) {
                return None;
            }
            // So độ phóng tại tâm vùng chung.
            let inv = h.inverse()?;
            let agree = agreement(&gray[a], &gray[b], &overlays[a], &overlays[b], &h)?;
            if agree < MIN_AGREE {
                return None;
            }
            let c = inv.apply((gray[b].w as f64 / 2.0, gray[b].h as f64 / 2.0));
            let c = ((c.0.clamp(0.0, wa) + wa / 2.0) / 2.0, (c.1.clamp(0.0, ha) + ha / 2.0) / 2.0);
            Some(Link { a, b, h, inliers, agree, zoom: h.local_scale(c) })
        })
        .collect();
    let heights: Vec<f32> = gray.par_iter().map(text_scale).collect();
    let mut pages = cluster(n, &links, &heights, known);
    progress("Căn hình sup vào trang", 0.97);
    pages.par_iter_mut().filter(|p| !p.sups.is_empty()).for_each(|p| {
        let fm = features::detect(&gray[p.main], &masks[p.main], 2400, 9000);
        p.sups.par_iter_mut().for_each(|s| {
            if let Some(h) = s.to_main {
                s.to_main = Some(refine(&same_scale(&gray[s.photo], &masks[s.photo], &h), &fm, h));
            }
        });
    });
    settle(photos, &mut pages, overlays);
    (pages, links)
}

impl Page {
    /// Đổi một hình sup thành ảnh trang chính; ảnh chính cũ thành hình sup.
    pub fn promote(&mut self, photo: usize) {
        let Some(k) = self.sups.iter().position(|s| s.photo == photo) else { return };
        let new = self.sups.remove(k);
        let back = new.to_main.and_then(|h| h.inverse());
        for s in &mut self.sups {
            s.to_main = s.to_main.zip(back).map(|(h, b)| b.mul(&h));
        }
        self.sups.push(Sup { photo: self.main, to_main: back, why: Why::Manual });
        self.sups.sort_by_key(|s| s.photo);
        self.main = photo;
    }
}

/// Chồng hai ảnh theo `h` (a -> b) rồi so từng ô có chữ bằng tương quan chuẩn hoá.
/// Trả về tỉ lệ ô trùng khớp; `None` nếu vùng chung quá ít chữ để kết luận.
pub fn agreement(
    a: &Gray,
    b: &Gray,
    oa: &Option<std::sync::Arc<Gray>>,
    ob: &Option<std::sync::Arc<Gray>>,
    h: &Mat3,
) -> Option<f64> {
    // Làm việc trên khung của ảnh ít phóng hơn: ảnh kia thu nhỏ xuống cho bằng nét.
    let c = h.local_scale((a.w as f64 / 2.0, a.h as f64 / 2.0));
    let inv = h.inverse()?;
    let (lo, hi, lo_hi, ol, oh) = if c >= 1.0 { (a, b, *h, oa, ob) } else { (b, a, inv, ob, oa) };
    let z = lo_hi.local_scale((lo.w as f64 / 2.0, lo.h as f64 / 2.0)).clamp(0.2, 12.0);
    // Ảnh lớn thì thu cả hai về khung làm việc nhỏ hơn cho nhanh.
    let f = (900.0 / lo.w.max(lo.h) as f64 * 1.6).min(1.0);
    let (w, hh) = ((lo.w as f64 * f) as usize, (lo.h as f64 * f) as usize);
    let l = if f < 0.99 { lo.resize(w, hh) } else { lo.clone() };
    let hs = hi.blur((0.45 * z / f) as f32);
    let to_lo = Mat3::scale(1.0 / f);
    let to_hi = lo_hi.mul(&to_lo);
    let masked = |o: &Option<std::sync::Arc<Gray>>, p: Pt| {
        o.as_ref().is_some_and(|m| m.at((p.0.max(0.0) as usize).min(m.w - 1), (p.1.max(0.0) as usize).min(m.h - 1)) > 0.5)
    };
    const T: usize = 36;
    const R: i32 = 3;
    let (mut n, mut good) = (0usize, 0usize);
    for ty in (R as usize..hh.saturating_sub(T + R as usize)).step_by(T) {
        for tx in (R as usize..w.saturating_sub(T + R as usize)).step_by(T) {
            let corners = [(0, 0), (T, 0), (0, T), (T, T), (T / 2, T / 2)];
            let ok = corners.iter().all(|&(i, j)| {
                let p = ((tx + i) as f64, (ty + j) as f64);
                let (q, u) = (to_hi.apply(p), to_lo.apply(p));
                q.0 > 2.0 && q.1 > 2.0 && q.0 < hi.w as f64 - 3.0 && q.1 < hi.h as f64 - 3.0 && !masked(oh, q) && !masked(ol, u)
            });
            if !ok {
                continue;
            }
            let t: Vec<f32> = (0..T * T)
                .map(|k| {
                    let q = to_hi.apply(((tx + k % T) as f64, (ty + k / T) as f64));
                    hs.sample(q.0 as f32, q.1 as f32)
                })
                .collect();
            let m = t.iter().sum::<f32>() / t.len() as f32;
            let var = t.iter().map(|v| (v - m).powi(2)).sum::<f32>();
            // Chỉ xét ô có chữ trên nền giấy sáng.
            if m < 0.45 || (var / t.len() as f32).sqrt() < 0.07 {
                continue;
            }
            n += 1;
            let mut best = 0.0f32;
            for dy in -R..=R {
                for dx in -R..=R {
                    let (mut sl, mut sll, mut slt) = (0.0f32, 0.0f32, 0.0f32);
                    for j in 0..T {
                        let o = (ty as i32 + dy) as usize + j;
                        let row = &l.d[o * w + (tx as i32 + dx) as usize..][..T];
                        for (v, tv) in row.iter().zip(&t[j * T..]) {
                            sl += v;
                            sll += v * v;
                            slt += v * (tv - m);
                        }
                    }
                    let vl = sll - sl * sl / (T * T) as f32;
                    if vl > 0.1 * var {
                        best = best.max(slt / (vl * var).sqrt());
                    }
                }
            }
            if best > 0.72 {
                good += 1;
            }
        }
    }
    (n >= 8).then(|| good as f64 / n as f64)
}

/// Cỡ chữ điển hình của ảnh, tính bằng chu kỳ trội của nét theo chiều dọc.
fn text_scale(g: &Gray) -> f32 {
    let bg = g.box_mean((g.w / 40).max(6));
    let dark = |i: usize| bg.d[i] > 0.35 && g.d[i] < bg.d[i] - 0.12;
    let mut runs: Vec<u32> = Vec::new();
    for x in (0..g.w).step_by(3) {
        let mut r = 0u32;
        for y in 0..g.h {
            if dark(y * g.w + x) {
                r += 1;
            } else {
                if r > 1 {
                    runs.push(r);
                }
                r = 0;
            }
        }
    }
    if runs.len() < 50 {
        return 0.0;
    }
    runs.sort_unstable();
    runs[runs.len() * 9 / 10] as f32
}

/// Từ các cặp khớp dựng thành trang và hình sup.
pub fn cluster(n: usize, links: &[Link], heights: &[f32], known: &[bool]) -> Vec<Page> {
    let mut adj: Vec<Vec<(usize, Mat3, usize, f64)>> = vec![Vec::new(); n];
    for l in links {
        if let Some(inv) = l.h.inverse() {
            adj[l.a].push((l.b, l.h, l.inliers, l.zoom.ln()));
            adj[l.b].push((l.a, inv, l.inliers, -l.zoom.ln()));
        }
    }
    let mut comp = vec![usize::MAX; n];
    let mut lz = vec![0.0f64; n];
    let mut comps: Vec<Vec<usize>> = Vec::new();
    for s in 0..n {
        if comp[s] != usize::MAX {
            continue;
        }
        let id = comps.len();
        comp[s] = id;
        let mut nodes = vec![s];
        // Lan theo cạnh mạnh nhất trước để độ phóng tương đối đáng tin nhất.
        let mut open: Vec<(usize, usize, usize, f64)> = adj[s].iter().map(|e| (e.2, s, e.0, e.3)).collect();
        while let Some(k) = (0..open.len()).max_by_key(|&k| open[k].0) {
            let (_, from, to, z) = open.swap_remove(k);
            if comp[to] != usize::MAX {
                continue;
            }
            comp[to] = id;
            lz[to] = lz[from] + z;
            nodes.push(to);
            open.extend(adj[to].iter().filter(|e| comp[e.0] == usize::MAX).map(|e| (e.2, to, e.0, e.3)));
        }
        comps.push(nodes);
    }

    let mut pages: Vec<Page> = Vec::new();
    let mut lonely = Vec::new();
    for nodes in &comps {
        let sure: Vec<usize> = nodes.iter().copied().filter(|&i| known[i]).collect();
        if nodes.len() == 1 && sure.is_empty() {
            lonely.push(nodes[0]);
            continue;
        }
        let min = nodes.iter().map(|&i| lz[i]).fold(f64::MAX, f64::min);
        // Ảnh ít phóng nhất là trang chính. Hai ảnh toàn cảnh không khớp nhau là hai trang khác nhau.
        let mut cand: Vec<usize> = if sure.is_empty() { nodes.iter().copied().filter(|&i| lz[i] < min + 0.22).collect() } else { sure };
        cand.sort_unstable();
        let mut mains: Vec<usize> = Vec::new();
        for c in cand {
            if known[c] || !mains.iter().any(|&m| adj[c].iter().any(|e| e.0 == m)) {
                mains.push(c);
            }
        }
        let mut local: Vec<Page> = mains.iter().map(|&m| Page { main: m, sups: Vec::new() }).collect();
        for &i in nodes.iter().filter(|i| !mains.contains(i)) {
            let best = (0..mains.len())
                .filter_map(|k| path_to(&adj, i, mains[k]).map(|(h, q)| (k, h, q)))
                .max_by_key(|t| t.2);
            if let Some((k, h, q)) = best {
                local[k].sups.push(Sup { photo: i, to_main: Some(h), why: Why::Matched(q) });
            }
        }
        pages.extend(local);
    }

    // Ảnh không khớp với ảnh nào: hoặc là trang không có hình sup, hoặc là hình sup quá mờ.
    let mut mh: Vec<f32> = pages.iter().map(|p| heights[p.main]).filter(|h| *h > 0.0).collect();
    mh.sort_by(f32::total_cmp);
    let typical = mh.get(mh.len() / 2).copied().unwrap_or(0.0);
    let mut orphans = Vec::new();
    for i in lonely {
        if typical > 0.0 && heights[i] > 1.7 * typical {
            orphans.push(i);
        } else {
            pages.push(Page { main: i, sups: Vec::new() });
        }
    }
    pages.sort_by_key(|p| p.main);
    for i in orphans {
        let k = pages.iter().rposition(|p| p.main < i).unwrap_or(0);
        pages[k].sups.push(Sup { photo: i, to_main: None, why: Why::Guessed });
    }
    pages.iter_mut().for_each(|p| p.sups.sort_by_key(|s| s.photo));
    pages
}

/// Đường nối chắc nhất từ `s` tới `t`: tối đa hoá cặp khớp yếu nhất trên đường đi.
fn path_to(adj: &[Vec<(usize, Mat3, usize, f64)>], s: usize, t: usize) -> Option<(Mat3, usize)> {
    let mut best: Vec<Option<(usize, usize, Mat3)>> = vec![None; adj.len()];
    let mut closed = vec![false; adj.len()];
    best[s] = Some((usize::MAX, 0, Mat3::IDENTITY));
    loop {
        let u = (0..adj.len())
            .filter(|&i| !closed[i] && best[i].is_some())
            .max_by_key(|&i| best[i].map(|b| (b.0, usize::MAX - b.1)))?;
        let (q, hops, h) = best[u]?;
        if u == t {
            return Some((h, q));
        }
        closed[u] = true;
        for (v, hv, inl, _) in &adj[u] {
            // Mỗi lần đi vòng qua ảnh khác làm sai số cộng dồn, nên trừ điểm.
            let nq = q.min(if *v == t && u == s { inl * 3 } else { *inl });
            if !closed[*v] && best[*v].is_none_or(|b| nq > b.0) {
                best[*v] = Some((nq, hops + 1, hv.mul(&h)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(a: usize, b: usize, zoom: f64, inliers: usize) -> Link {
        Link { a, b, h: Mat3::scale(zoom), inliers, agree: 1.0, zoom }
    }

    #[test]
    fn widest_photo_becomes_the_page() {
        // 0 là toàn trang; 1, 2 phóng to; 3 là trang khác; 4 là sup của 3 gửi trước nó thì vẫn đúng.
        let links = [link(0, 1, 2.5, 90), link(1, 2, 1.0, 200), link(3, 4, 2.0, 60)];
        let p = cluster(5, &links, &[10.0, 25.0, 25.0, 10.0, 20.0], &[false; 5]);
        let got: Vec<_> = p.iter().map(|p| (p.main, p.sups.iter().map(|s| s.photo).collect::<Vec<_>>())).collect();
        assert_eq!(got, [(0, vec![1, 2]), (3, vec![4])]);
        // Ảnh 2 không nối thẳng với 0 nhưng vẫn suy được vị trí qua ảnh 1.
        let q = p[0].sups[1].to_main.unwrap().apply((250.0, 250.0));
        assert!((q.0 - 100.0).abs() < 1e-6);
    }

    #[test]
    fn unmatched_zoomed_photo_goes_to_previous_page_as_a_guess() {
        let links = [link(0, 1, 2.5, 90)];
        let p = cluster(4, &links, &[10.0, 25.0, 30.0, 10.0], &[false; 4]);
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].sups[1].photo, p[0].sups[1].why), (2, Why::Guessed));
        assert!(p[1].sups.is_empty());
    }

    #[test]
    fn known_pages_are_never_merged() {
        // 0 và 3 là hai trang đã biết chắc; hình 1 khớp cả hai (khớp nhầm với 3) thì về trang khớp mạnh hơn.
        let links = [link(0, 1, 2.5, 90), link(1, 3, 0.4, 20), link(3, 4, 2.0, 60)];
        let p = cluster(5, &links, &[10.0, 25.0, 25.0, 10.0, 20.0], &[true, false, false, true, false]);
        let got: Vec<_> = p.iter().map(|p| (p.main, p.sups.iter().map(|s| s.photo).collect::<Vec<_>>())).collect();
        assert_eq!(got, [(0, vec![1, 2]), (3, vec![4])]);
    }

    #[test]
    fn promote_keeps_positions_consistent() {
        let mut p = Page { main: 0, sups: vec![
            Sup { photo: 1, to_main: Some(Mat3::similarity(0.5, 0.0, 10.0, 20.0)), why: Why::Matched(9) },
            Sup { photo: 2, to_main: Some(Mat3::similarity(0.4, 0.0, 0.0, 5.0)), why: Why::Matched(9) },
        ] };
        let via_old = p.sups[1].to_main.unwrap().apply((100.0, 100.0));
        p.promote(1);
        assert_eq!(p.main, 1);
        let old = p.sups.iter().find(|s| s.photo == 0).unwrap().to_main.unwrap();
        let two = p.sups.iter().find(|s| s.photo == 2).unwrap().to_main.unwrap();
        assert!(dist(old.apply(via_old), two.apply((100.0, 100.0))) < 1e-6);
    }
}
