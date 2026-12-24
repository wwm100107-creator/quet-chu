//! Vẽ chữ từ phông Times và Arial, làm mẫu dự phòng cho những dấu hiếm gặp trong sách.
use crate::img::Gray;
use ttf_parser::{Face, OutlineBuilder};

/// Các đường gấp khúc của một chữ, đơn vị của phông.
#[derive(Default)]
struct Path {
    segs: Vec<[(f32, f32); 2]>,
    at: (f32, f32),
    start: (f32, f32),
}

impl Path {
    fn to(&mut self, p: (f32, f32)) {
        self.segs.push([self.at, p]);
        self.at = p;
    }
}

impl OutlineBuilder for Path {
    fn move_to(&mut self, x: f32, y: f32) {
        self.at = (x, y);
        self.start = (x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.to((x, y));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let a = self.at;
        for i in 1..=6 {
            let t = i as f32 / 6.0;
            let f = |a: f32, b: f32, c: f32| a * (1.0 - t).powi(2) + 2.0 * b * t * (1.0 - t) + c * t * t;
            self.to((f(a.0, x1, x), f(a.1, y1, y)));
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let a = self.at;
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            let u = 1.0 - t;
            let f = |a: f32, b: f32, c: f32, d: f32| a * u * u * u + 3.0 * b * t * u * u + 3.0 * c * t * t * u + d * t * t * t;
            self.to((f(a.0, x1, x2, x), f(a.1, y1, y2, y)));
        }
    }
    fn close(&mut self) {
        self.to(self.start);
    }
}

/// Vẽ `c` vào ô `w`×`h`: chữ hoa cao `cap` điểm, chân chữ ở hàng `base`, canh giữa theo bề ngang. Mực = 1.
pub fn draw(face: &Face, c: char, w: usize, h: usize, cap: f32, base: f32) -> Option<Vec<f32>> {
    const N: usize = 3;
    let top = face.glyph_bounding_box(face.glyph_index('H')?)?.y_max as f32;
    let mut p = Path::default();
    let b = face.outline_glyph(face.glyph_index(c)?, &mut p)?;
    let k = cap / top;
    let mid = (b.x_min as f32 + b.x_max as f32) * 0.5;
    let segs: Vec<[(f32, f32); 2]> = p.segs.iter().map(|s| s.map(|(x, y)| ((x - mid) * k + w as f32 * 0.5, base - y * k))).collect();
    let mut g = Gray::new(w, h, 0.0);
    for yy in 0..h * N {
        let y = (yy as f32 + 0.5) / N as f32;
        let mut hits: Vec<(f32, i32)> = segs
            .iter()
            .filter(|s| (s[0].1 <= y) != (s[1].1 <= y))
            .map(|s| (s[0].0 + (y - s[0].1) / (s[1].1 - s[0].1) * (s[1].0 - s[0].0), if s[0].1 < s[1].1 { 1 } else { -1 }))
            .collect();
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut wind = 0;
        for i in 0..hits.len().saturating_sub(1) {
            wind += hits[i].1;
            if wind == 0 {
                continue;
            }
            let (a, b) = ((hits[i].0.max(0.0) * N as f32) as usize, (hits[i + 1].0.clamp(0.0, w as f32) * N as f32) as usize);
            for x in a..b.min(w * N) {
                g.d[yy / N * w + x / N] += 1.0 / (N * N) as f32;
            }
        }
    }
    // Ảnh chụp không bao giờ sắc như chữ vẽ.
    Some(g.blur(0.9).d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_marks_where_they_belong() {
        // Phông của máy đang chạy và phông mang theo app.
        let own: [&[u8]; 2] = [include_bytes!("../assets/fonts/LiberationSerif-Regular.ttf"), include_bytes!("../assets/fonts/LiberationSans-Regular.ttf")];
        for d in [&*crate::fonts::serif(false), &*crate::fonts::sans(false)].into_iter().chain(own) {
            let f = Face::parse(d, 0).unwrap();
            let ink = |c, y0: usize, y1: usize| draw(&f, c, 41, 66, 30.0, 52.0).unwrap()[y0 * 41..y1 * 41].iter().sum::<f32>();
            // Dấu nằm phần trên hoặc phần dưới ô, chữ trơn thì ở đó gần như không có mực.
            let (sac, tron) = (ink('á', 18, 28), ink('a', 18, 28));
            assert!(sac > 5.0 && tron < 1.0, "trên: {sac} {tron}");
            let (nang, tron) = (ink('ạ', 54, 62), ink('a', 54, 62));
            assert!(nang > 3.0 && tron < 1.5, "dưới: {nang} {tron}");
            assert!(ink('đ', 0, 66) - ink('d', 0, 66) > 5.0);
        }
    }
}
