//! Giả lập tình huống khó: hình sup được CHỤP LẠI từ góc khác (méo phối cảnh, giấy cong, sáng lệch,
//! hơi nhoè) và tên file bị xáo trộn hoàn toàn. App vẫn phải gom đúng trang.
//!
//! Cần ảnh thật: `QUETCHU_TEST_IMAGES=<thư mục>`; ảnh giả lập lưu ở `QUETCHU_TEST_OUT` nếu có.
use image::RgbImage;
use quetchu::geom::{Mat3, fit_homography};
use quetchu::{grouping, photo};
use rayon::prelude::*;
use std::path::PathBuf;
use std::sync::Arc;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % 1_000_003) as f64 / 1_000_003.0
    }
    fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.next()
    }
}

fn retake(src: &RgbImage, seed: u64) -> RgbImage {
    let mut r = Rng(seed * 7919 + 12345);
    for _ in 0..10 {
        r.next();
    }
    let (w, h) = (src.width() as f64, src.height() as f64);
    let turn = r.range(-0.10, 0.10);
    let corner = |x: f64, y: f64, r: &mut Rng| {
        let (dx, dy) = ((x - 0.5) * w, (y - 0.5) * h);
        let (s, c) = turn.sin_cos();
        let q = (w * 0.5 + c * dx - s * dy, h * 0.5 + s * dx + c * dy);
        (q.0 + r.range(-0.07, 0.07) * w, q.1 + r.range(-0.05, 0.05) * h)
    };
    let pairs: Vec<_> = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].iter().map(|&(x, y)| ((x * w, y * h), corner(x, y, &mut r))).collect();
    let m: Mat3 = fit_homography(&pairs).unwrap();
    let bend = r.range(-7.0, 7.0);
    let (gx, gy, gain) = (r.range(-0.25, 0.25), r.range(-0.25, 0.25), r.range(0.75, 1.05));
    let mut out = RgbImage::new(src.width(), src.height());
    let row = src.width() as usize * 3;
    out.as_mut().par_chunks_mut(row).enumerate().for_each(|(y, line)| {
        for x in 0..src.width() as usize {
            let u = x as f64 / w;
            let p = m.apply((x as f64, y as f64 + bend * (u * std::f64::consts::PI).sin()));
            let lum = gain * (1.0 + gx * (u - 0.5) + gy * (y as f64 / h - 0.5));
            for c in 0..3 {
                // Trung bình 4 điểm lân cận: hơi nhoè như chụp tay.
                let mut s = 0.0;
                for (ox, oy) in [(-0.6, 0.0), (0.6, 0.0), (0.0, -0.6), (0.0, 0.6)] {
                    let (qx, qy) = (p.0 + ox, p.1 + oy);
                    if qx >= 0.0 && qy >= 0.0 && qx < w - 1.0 && qy < h - 1.0 {
                        let (a, b) = (qx.fract(), qy.fract());
                        let g = |i: u32, j: u32| src.get_pixel(qx as u32 + i, qy as u32 + j).0[c] as f64;
                        s += (g(0, 0) * (1.0 - a) + g(1, 0) * a) * (1.0 - b) + (g(0, 1) * (1.0 - a) + g(1, 1) * a) * b;
                    }
                }
                line[x * 3 + c] = (s * 0.25 * lum).clamp(0.0, 255.0) as u8;
            }
        }
    });
    out
}

#[test]
fn shuffled_and_rephotographed_sups_still_find_their_page() {
    let Some(dir) = std::env::var_os("QUETCHU_TEST_IMAGES").map(PathBuf::from) else {
        eprintln!("bỏ qua: chưa đặt QUETCHU_TEST_IMAGES");
        return;
    };
    let mut ph: Vec<_> = photo::expand(&[dir]).par_iter().map(|p| photo::load(p).unwrap()).collect();
    photo::sort_by_capture(&mut ph);
    let base = grouping::analyze(&ph, &|_, _| {});
    let mut truth = vec![0; ph.len()];
    let mut is_main = vec![false; ph.len()];
    for (k, p) in base.pages.iter().enumerate() {
        is_main[p.main] = true;
        truth[p.main] = k;
        p.sups.iter().for_each(|s| truth[s.photo] = k);
    }
    // Méo từng hình sup theo cách riêng, rồi xáo thứ tự.
    let mut set: Vec<(photo::Photo, usize, bool)> = ph
        .par_iter()
        .enumerate()
        .map(|(i, p)| {
            let rgb = p.rgb().unwrap();
            let rgb = if is_main[i] { rgb } else { Arc::new(retake(&rgb, i as u64 + 1)) };
            (photo::Photo::from_memory(&p.name, rgb), truth[i], is_main[i])
        })
        .collect();
    let mut r = Rng(20261224);
    for i in (1..set.len()).rev() {
        set.swap(i, (r.next() * (i + 1) as f64) as usize);
    }
    for (i, s) in set.iter_mut().enumerate() {
        s.0.name = format!("IMG_{i:04}.jpg");
        if let Some(d) = std::env::var_os("QUETCHU_TEST_OUT") {
            s.0.rgb().unwrap().save(PathBuf::from(d).join(&s.0.name)).unwrap();
        }
    }
    let photos: Vec<_> = set.iter().map(|s| s.0.clone()).collect();
    let a = grouping::analyze(&photos, &|_, _| {});
    let (mut right, mut guessed) = (0, 0);
    for p in &a.pages {
        assert!(set[p.main].2, "{} là hình sup mà bị coi là trang chính", set[p.main].0.name);
        for s in &p.sups {
            guessed += (s.to_main.is_none()) as usize;
            right += (set[s.photo].1 == set[p.main].1) as usize;
        }
    }
    let total = is_main.iter().filter(|m| !**m).count();
    println!("{} trang (đúng: {}), {right}/{total} hình sup đúng trang, {guessed} hình phải đoán", a.pages.len(), base.pages.len());
    assert_eq!(a.pages.len(), base.pages.len());
    assert!(right * 100 >= total * 95, "chỉ {right}/{total} đúng");
}
