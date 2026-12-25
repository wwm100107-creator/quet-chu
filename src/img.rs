//! Ảnh xám số thực và các phép lọc cơ bản.
use crate::geom::Mat3;
use image::RgbImage;
use rayon::prelude::*;

#[derive(Clone)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub d: Vec<f32>,
}

impl Gray {
    pub fn new(w: usize, h: usize, v: f32) -> Gray {
        Gray { w, h, d: vec![v; w * h] }
    }

    pub fn from_rgb(im: &RgbImage) -> Gray {
        let d = im
            .as_raw()
            .par_chunks_exact(3)
            .map(|p| (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0)
            .collect();
        Gray { w: im.width() as usize, h: im.height() as usize, d }
    }

    #[inline]
    pub fn at(&self, x: usize, y: usize) -> f32 {
        self.d[y * self.w + x]
    }

    /// Lấy mẫu song tuyến tính, kẹp ở mép.
    #[inline]
    pub fn sample(&self, x: f32, y: f32) -> f32 {
        let x = x.clamp(0.0, (self.w - 1) as f32);
        let y = y.clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let a = self.at(x0, y0) * (1.0 - fx) + self.at(x1, y0) * fx;
        let b = self.at(x0, y1) * (1.0 - fx) + self.at(x1, y1) * fx;
        a * (1.0 - fy) + b * fy
    }

    pub fn blur(&self, sigma: f32) -> Gray {
        let r = (sigma * 3.0).ceil() as usize;
        if r == 0 {
            return self.clone();
        }
        let mut k: Vec<f32> = (0..=2 * r)
            .map(|i| {
                let x = i as f32 - r as f32;
                (-x * x / (2.0 * sigma * sigma)).exp()
            })
            .collect();
        let s: f32 = k.iter().sum();
        k.iter_mut().for_each(|v| *v /= s);
        let (w, h) = (self.w, self.h);
        let mut tmp = vec![0.0f32; w * h];
        tmp.par_chunks_mut(w).enumerate().for_each(|(y, out)| {
            let row = &self.d[y * w..(y + 1) * w];
            let mut pad = vec![0.0f32; w + 2 * r];
            pad[r..r + w].copy_from_slice(row);
            pad[..r].fill(row[0]);
            pad[r + w..].fill(row[w - 1]);
            for (i, &kv) in k.iter().enumerate() {
                for (o, p) in out.iter_mut().zip(&pad[i..]) {
                    *o += kv * p;
                }
            }
        });
        let mut d = vec![0.0f32; w * h];
        d.par_chunks_mut(w).enumerate().for_each(|(y, out)| {
            for (i, &kv) in k.iter().enumerate() {
                let yy = (y + i).saturating_sub(r).min(h - 1);
                for (o, p) in out.iter_mut().zip(&tmp[yy * w..(yy + 1) * w]) {
                    *o += kv * p;
                }
            }
        });
        Gray { w, h, d }
    }

    /// Trung bình trong ô vuông bán kính `r` bằng ảnh tích phân.
    pub fn box_mean(&self, r: usize) -> Gray {
        let (w, h) = (self.w, self.h);
        let mut sat = vec![0.0f64; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0.0f64;
            for x in 0..w {
                row += self.d[y * w + x] as f64;
                sat[(y + 1) * (w + 1) + x + 1] = sat[y * (w + 1) + x + 1] + row;
            }
        }
        let mut d = vec![0.0f32; w * h];
        d.par_chunks_mut(w).enumerate().for_each(|(y, out)| {
            let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
            for (x, o) in out.iter_mut().enumerate() {
                let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
                let s = sat[y1 * (w + 1) + x1] - sat[y0 * (w + 1) + x1] - sat[y1 * (w + 1) + x0]
                    + sat[y0 * (w + 1) + x0];
                *o = (s / ((x1 - x0) * (y1 - y0)) as f64) as f32;
            }
        });
        Gray { w, h, d }
    }

    /// Đổi cỡ: làm mờ trước khi thu nhỏ để không bị răng cưa.
    pub fn resize(&self, w: usize, h: usize) -> Gray {
        let (sx, sy) = (self.w as f32 / w as f32, self.h as f32 / h as f32);
        let f = sx.max(sy);
        let src = if f > 1.2 { self.blur(0.45 * f) } else { self.clone() };
        let mut d = vec![0.0f32; w * h];
        d.par_chunks_mut(w).enumerate().for_each(|(y, out)| {
            for (x, o) in out.iter_mut().enumerate() {
                *o = src.sample((x as f32 + 0.5) * sx - 0.5, (y as f32 + 0.5) * sy - 0.5);
            }
        });
        Gray { w, h, d }
    }

    pub fn to_u8(&self) -> Vec<u8> {
        self.d.iter().map(|v| (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8).collect()
    }

    pub fn to_image(&self) -> image::GrayImage {
        image::GrayImage::from_raw(self.w as u32, self.h as u32, self.to_u8()).unwrap()
    }
}

/// Độ bão hoà màu (0 = xám, 1 = màu thuần).
pub fn saturation(im: &RgbImage) -> Gray {
    let d = im
        .as_raw()
        .par_chunks_exact(3)
        .map(|p| {
            let mx = p[0].max(p[1]).max(p[2]) as f32;
            let mn = p[0].min(p[1]).min(p[2]) as f32;
            if mx < 1.0 { 0.0 } else { (mx - mn) / mx }
        })
        .collect();
    Gray { w: im.width() as usize, h: im.height() as usize, d }
}

/// Vùng giống giấy: sáng và gần như không màu, tính theo trung bình lân cận.
pub fn paper_mask(im: &RgbImage) -> Gray {
    paper_near(im, (im.width().max(im.height()) as usize / 150).max(4))
}

/// Chỗ có màu rõ rệt (bàn gỗ, tay, bìa sách). Độ có màu tính so với độ sáng của giấy, vì chỗ tối thì vài đơn vị nhiễu
/// cũng ra "màu" rất đậm.
pub fn tinted(im: &RgbImage, r: usize) -> Vec<bool> {
    let g = Gray::from_rgb(im).box_mean(r);
    let mut v: Vec<f32> = g.d.iter().step_by(37).copied().collect();
    v.sort_by(f32::total_cmp);
    let bright = v[v.len() * 9 / 10].max(0.2);
    let tint = im.as_raw().par_chunks_exact(3).map(|p| (p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2])) as f32 / 255.0).collect();
    let tint = Gray { w: g.w, h: g.h, d: tint }.box_mean(r);
    g.d.iter().zip(&tint.d).map(|(&l, &t)| t > 0.21 * bright || (l < 0.42 * bright && t > 0.08 * bright)).collect()
}

/// `r` là bán kính vùng lân cận: nhỏ thì thấy được dải giấy hẹp giữa hình và mép trang.
pub fn paper_near(im: &RgbImage, r: usize) -> Gray {
    let g = Gray::from_rgb(im).box_mean(r);
    let s = saturation(im).box_mean(r);
    let mut v: Vec<f32> = g.d.iter().step_by(37).copied().collect();
    v.sort_by(f32::total_cmp);
    let bright = v[v.len() * 9 / 10];
    let d = g.d.iter().zip(&s.d).map(|(&l, &s)| if l > bright * 0.42 && s < 0.21 { 1.0 } else { 0.0 }).collect();
    Gray { w: g.w, h: g.h, d }
}

/// Vẽ lại ảnh qua phép chiếu `dst -> src`.
pub fn warp(src: &Gray, dst_to_src: &Mat3, w: usize, h: usize, fill: f32) -> Gray {
    let mut d = vec![fill; w * h];
    d.par_chunks_mut(w).enumerate().for_each(|(y, out)| {
        for (x, o) in out.iter_mut().enumerate() {
            let p = dst_to_src.apply((x as f64, y as f64));
            if p.0 >= 0.0 && p.1 >= 0.0 && p.0 <= (src.w - 1) as f64 && p.1 <= (src.h - 1) as f64 {
                *o = src.sample(p.0 as f32, p.1 as f32);
            }
        }
    });
    Gray { w, h, d }
}
