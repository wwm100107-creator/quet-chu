//! Dọn ảnh đã nắn trước khi đọc chữ: tăng tương phản, bỏ vệt mép giấy, đường kẻ và hạt bụi.
use crate::img::Gray;
use rayon::prelude::*;

pub struct Component {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
    pub px: Vec<u32>,
}

impl Component {
    pub fn w(&self) -> usize { self.x1 - self.x0 + 1 }
    pub fn h(&self) -> usize { self.y1 - self.y0 + 1 }
}

/// Các mảng mực liền nhau (8 hướng), tối hơn `thr`.
pub fn components(g: &Gray, thr: f32) -> Vec<Component> {
    let (w, h) = (g.w, g.h);
    let mut seen: Vec<bool> = g.d.iter().map(|v| *v >= thr).collect();
    let mut out = Vec::new();
    let mut st = Vec::new();
    for s in 0..w * h {
        if seen[s] {
            continue;
        }
        seen[s] = true;
        st.push(s);
        let mut c = Component { x0: w, y0: h, x1: 0, y1: 0, px: Vec::new() };
        while let Some(i) = st.pop() {
            let (x, y) = (i % w, i / w);
            c.x0 = c.x0.min(x);
            c.x1 = c.x1.max(x);
            c.y0 = c.y0.min(y);
            c.y1 = c.y1.max(y);
            c.px.push(i as u32);
            for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = yy * w + xx;
                    if !seen[j] {
                        seen[j] = true;
                        st.push(j);
                    }
                }
            }
        }
        out.push(c);
    }
    out
}

/// Chiều cao chữ điển hình (chữ thường). Trung vị theo lượng mực, để hàng nghìn dấu chấm
/// dẫn trang trong mục lục không kéo kết quả xuống.
pub fn letter_height(cs: &[Component]) -> usize {
    let mut hs: Vec<(usize, usize)> = cs
        .iter()
        .filter(|c| c.h() >= 7 && c.w() >= 4 && c.w() < c.h() * 4 && c.h() < c.w() * 5 && c.px.len() > 25)
        .map(|c| (c.h(), c.px.len().min(c.h() * c.h())))
        .collect();
    let total: usize = hs.iter().map(|h| h.1).sum();
    hs.sort_unstable();
    let mut acc = 0;
    for (h, n) in hs {
        acc += n;
        if acc * 5 >= total * 2 {
            return h;
        }
    }
    20
}

/// Dãy chấm dẫn tới số trang trong mục lục.
#[derive(Clone, Copy, Debug)]
pub struct Leader {
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
}

pub struct Cleaned {
    pub img: Gray,
    pub leaders: Vec<Leader>,
    /// Bề ngang chia bề cao điển hình của chữ. Chữ in bình thường khoảng 0,9; chụp nghiêng thì nhỏ hơn.
    pub aspect: f32,
    pub letter: usize,
}

/// Bỏ các mảng không phải chữ (bóng gáy sách, mép giấy) khỏi bản đồ mực dùng để đo độ nghiêng.
pub fn strip_big(ink: &mut Gray) {
    let inv = Gray { w: ink.w, h: ink.h, d: ink.d.iter().map(|v| 1.0 - v).collect() };
    let cs = components(&inv, 0.75);
    let l = letter_height(&cs);
    for c in cs.iter().filter(|c| c.h() > l * 5 || c.w() > l * 14) {
        // Xoá mảng cùng viền mờ quanh nó.
        for &i in &c.px {
            let (x, y) = (i as usize % ink.w, i as usize / ink.w);
            for yy in y.saturating_sub(2)..=(y + 2).min(ink.h - 1) {
                ink.d[yy * ink.w + x.saturating_sub(3)..=yy * ink.w + (x + 3).min(ink.w - 1)].fill(0.0);
            }
        }
    }
}

/// Chữ sát gáy sách thường mờ và nhạt: kéo độ đậm ở từng vùng về ngang nhau.
fn even_ink(g: &Gray) -> Gray {
    const T: usize = 48;
    let (nx, ny) = (g.w / T + 1, g.h / T + 1);
    let mut dark = Gray::new(nx, ny, -1.0);
    dark.d.par_iter_mut().enumerate().for_each(|(k, o)| {
        let (tx, ty) = (k % nx * T, k / nx * T);
        let mut v = Vec::with_capacity(T * T / 2);
        for y in (ty..(ty + T).min(g.h)).step_by(2) {
            v.extend(g.d[y * g.w + tx.min(g.w - 1)..y * g.w + (tx + T).min(g.w)].iter().step_by(2));
        }
        if v.len() < 100 {
            return;
        }
        let n = v.len();
        let p = *v.select_nth_unstable_by(n * 4 / 100, f32::total_cmp).1;
        // Ô không có chữ thì không có ý kiến.
        if p < 0.72 {
            *o = p;
        }
    });
    // Lấy trung bình các ô có chữ xung quanh.
    let mut lvl = Gray::new(nx, ny, 0.22);
    for y in 0..ny {
        for x in 0..nx {
            let (mut s, mut n) = (0.0, 0.0);
            for j in y.saturating_sub(1)..=(y + 1).min(ny - 1) {
                for i in x.saturating_sub(1)..=(x + 1).min(nx - 1) {
                    if dark.at(i, j) >= 0.0 {
                        let w = if i == x && j == y { 2.0 } else { 1.0 };
                        s += w * dark.at(i, j);
                        n += w;
                    }
                }
            }
            if n > 0.0 {
                lvl.d[y * nx + x] = (s / n * 0.9_f32).clamp(0.15, 0.52);
            }
        }
    }
    let mut d = vec![0.0f32; g.w * g.h];
    d.par_chunks_mut(g.w).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            let b = lvl.sample(x as f32 / T as f32 - 0.5, y as f32 / T as f32 - 0.5);
            let top = 0.84 + 0.12 * ((b - 0.22) / 0.3).clamp(0.0, 1.0);
            *o = ((g.at(x, y) - b) / (top - b)).clamp(0.0, 1.0);
        }
    });
    Gray { w: g.w, h: g.h, d }
}

pub fn clean(g: &Gray) -> Cleaned {
    let mut img = even_ink(g);
    let cs = components(&img, 0.72);
    let letter = letter_height(&cs);
    for c in &cs {
        let (w, h) = (c.w(), c.h());
        let dark = c.px.iter().map(|&i| img.d[i as usize]).fold(1.0f32, f32::min);
        let fill = c.px.len() as f32 / (w * h) as f32;
        // Vệt mờ (bóng gáy sách, nút bấm trong suốt), mảng quá cao, nét chéo dài, hạt bụi.
        let smudge = dark > 0.5 && (c.px.len() < letter * letter / 6 || h > letter * 2);
        let huge = h > letter * 5 || (w > letter * 12 && fill < 0.12) || (w > letter * 6 && h * 5 < letter * 4 && h > letter / 6 && fill > 0.6);
        let speck = c.px.len() < 6;
        if smudge || huge || speck {
            for &i in &c.px {
                img.d[i as usize] = 1.0;
            }
        }
    }
    let (mut img, aspect) = even_width(img, letter);
    let leaders = take_leaders(&mut img, letter);
    Cleaned { img, leaders, letter, aspect }
}

/// Chiều cao phổ biến nhất của các mảng chữ: chữ thường không dấu (n, a, u, e...) ở trang văn bản,
/// chữ hoa ở trang toàn chữ hoa.
fn common_height(cs: &[Component], letter: usize) -> f32 {
    let mut hist = vec![0.0f32; letter * 3];
    for c in cs.iter().filter(|c| c.w() * 6 > letter && c.w() < letter * 2 && c.h() * 5 > letter * 2 && c.h() < letter * 5 / 2) {
        for (d, w) in [(0i32, 1.0), (1, 0.7), (-1, 0.7), (2, 0.3), (-2, 0.3)] {
            if let Some(b) = hist.get_mut((c.h() as i32 + d) as usize) {
                *b += w;
            }
        }
    }
    (0..hist.len()).max_by(|&a, &b| hist[a].total_cmp(&hist[b])).unwrap_or(letter) as f32
}

fn median(v: &mut [f32]) -> f32 {
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

/// Gần gáy sách giấy cong đi nên chữ bị bóp hẹp. Bề ngang trung bình của chữ in vốn đều nhau
/// trên cả trang, nên đo theo từng cột rồi kéo giãn cho bằng nhau.
fn even_width(img: Gray, letter: usize) -> (Gray, f32) {
    const N: usize = 14;
    let cs = components(&img, 0.72);
    // Chỉ so các chữ cùng chiều cao: chữ hoa rộng hơn chữ thường nên trộn vào sẽ đo sai.
    let ch = common_height(&cs, letter);
    let good: Vec<(f32, f32)> = cs
        .iter()
        .filter(|c| (c.h() as f32 / ch - 1.0).abs() < 0.13 && c.w() as f32 > 0.18 * ch && (c.w() as f32) < 1.5 * ch)
        .map(|c| ((c.x0 + c.x1) as f32 * 0.5 / img.w as f32, c.w() as f32))
        .collect();
    if good.len() < 60 {
        let mut a: Vec<f32> = good.iter().map(|g| g.1 / ch).collect();
        let m = if a.is_empty() { 0.9 } else { median(&mut a) };
        return (img, m);
    }
    // Khớp log(bề ngang) bằng đường cong bậc 2 theo x, bền với chữ dính hoặc chữ hẹp như i, l.
    let pts: Vec<(Vec<f64>, f64, f64)> = (0..N)
        .filter_map(|k| {
            let (a, b) = (k as f32 / N as f32, (k + 1) as f32 / N as f32);
            let mut v: Vec<f32> = good.iter().filter(|g| g.0 >= a && g.0 < b).map(|g| g.1).collect();
            // Cột quá ít chữ (ví dụ chỉ có số trang) thì không đại diện cho cỡ chữ.
            if v.len() < 12.max(good.len() / 22) {
                return None;
            }
            let n = v.len() as f64;
            let x = ((a + b) - 1.0) as f64;
            Some((vec![1.0, x, x * x], (median(&mut v) as f64).ln(), n.sqrt()))
        })
        .collect();
    let mut all: Vec<f32> = good.iter().map(|g| g.1).collect();
    let mid = median(&mut all);
    let fit = if pts.len() >= 6 { crate::mosaic::robust_fit(&pts, &[0.0, 2e-3, 6e-3], 0.10) } else { None };
    let Some(f) = fit else { return (img, mid / ch) };
    let (lo, hi) = pts.iter().fold((1.0f64, -1.0f64), |a, p| (a.0.min(p.0[1]), a.1.max(p.0[1])));
    let gain = |u: f64| {
        let x = (u * 2.0 - 1.0).clamp(lo, hi);
        ((mid as f64).ln() - (f[0] + f[1] * x + f[2] * x * x)).exp().clamp(0.7, 1.7)
    };
    let mut cum = vec![0.0f64];
    for x in 0..img.w {
        cum.push(cum[x] + gain((x as f64 + 0.5) / img.w as f64));
    }
    let nw = cum[img.w] as usize;
    let mut xs = Vec::with_capacity(nw);
    let mut i = 0;
    for u in 0..nw {
        while cum[i + 1] < u as f64 {
            i += 1;
        }
        xs.push((i as f64 + (u as f64 - cum[i]) / (cum[i + 1] - cum[i])) as f32);
    }
    let mut d = vec![1.0f32; nw * img.h];
    d.par_chunks_mut(nw).enumerate().for_each(|(y, row)| {
        for (o, x) in row.iter_mut().zip(&xs) {
            *o = img.sample(*x, y as f32);
        }
    });
    (Gray { w: nw, h: img.h, d }, mid / ch)
}

/// Tìm rồi xoá các dãy chấm: bộ đọc chữ hay bị chúng làm rối, còn app thì cần biết chúng nằm đâu.
fn take_leaders(img: &mut Gray, letter: usize) -> Vec<Leader> {
    let l = letter as f32;
    let mut dots: Vec<Component> =
        components(img, 0.80).into_iter().filter(|c| (c.h() as f32) < 0.42 * l).collect();
    dots.sort_by_key(|c| c.x0);
    // Nối chấm kế tiếp nhau cùng độ cao, cách không quá ~0,9 chiều cao chữ.
    let mut chains: Vec<Vec<usize>> = Vec::new();
    for (i, d) in dots.iter().enumerate() {
        let cy = (d.y0 + d.y1) as f32 * 0.5;
        let hit = chains.iter().rposition(|c| {
            let p = &dots[c[c.len() - 1]];
            let gap = d.x0 as f32 - p.x1 as f32;
            gap > -2.0 && gap < 0.9 * l && (cy - (p.y0 + p.y1) as f32 * 0.5).abs() < 0.2 * l
        });
        match hit {
            Some(k) => chains[k].push(i),
            None => chains.push(vec![i]),
        }
    }
    let mut out: Vec<Leader> = Vec::new();
    // Dãy dài trước, để các mẩu 2-4 chấm rời ra được nhập vào dãy bên cạnh.
    chains.sort_by_key(|c| std::cmp::Reverse(c.len()));
    for c in chains {
        let (a, b) = (&dots[c[0]], &dots[c[c.len() - 1]]);
        let len = (b.x1 - a.x0) as f32;
        let wide = c.iter().any(|&i| dots[i].w() as f32 > 1.2 * l);
        let (x0, x1, y) = (a.x0 as f32, b.x1 as f32, (a.y0 + b.y1) as f32 * 0.5);
        let near = out.iter().position(|o| (o.y - y).abs() < 0.55 * l && x0 < o.x1 + 4.0 * l && x1 > o.x0 - 4.0 * l);
        // Mẩu 2-4 chấm chỉ là phần rời của dãy khi giữa chúng không có chữ: "4.4.1. Độ tan ......" thì các chấm
        // trong số mục phải giữ lại.
        let apart = near.is_some_and(|k| {
            let (l0, l1) = if x1 < out[k].x0 { (x1, out[k].x0) } else { (out[k].x1, x0) };
            let rows = (y - 0.9 * l).max(0.0) as usize..(y - 0.35 * l).max(0.0) as usize;
            rows.into_iter().any(|r| (l0 as usize + 2..(l1.max(0.0) as usize).saturating_sub(1).min(img.w)).any(|q| img.at(q, r) < 0.5))
        });
        match near {
            Some(_) if apart && c.len() < 5 => continue,
            Some(k) if c.len() >= 2 => {
                out[k].x0 = out[k].x0.min(x0);
                out[k].x1 = out[k].x1.max(x1);
            }
            _ if (c.len() < 5 && !(wide && len > 3.0 * l)) || len < 0.9 * l => continue,
            _ => out.push(Leader { x0, x1, y }),
        }
        for &i in &c {
            // Xoá cả viền mờ quanh chấm.
            let d = &dots[i];
            for y in d.y0.saturating_sub(3)..=(d.y1 + 3).min(img.h - 1) {
                for x in d.x0.saturating_sub(2)..=(d.x1 + 2).min(img.w - 1) {
                    img.d[y * img.w + x] = 1.0;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_inside_a_section_number_are_not_leaders() {
        // "4.4. Đ ........ ..": chữ cao 20 điểm, chấm 4 điểm trên chân dòng.
        let mut g = Gray::new(700, 60, 1.0);
        let mut ink = |x0: usize, y0: usize, w: usize, h: usize| {
            for y in y0..y0 + h {
                g.d[y * 700 + x0..y * 700 + x0 + w].fill(0.0);
            }
        };
        for x in [10, 36, 70] {
            ink(x, 20, 12, 20);
        }
        let mine = [26, 52];
        mine.iter().for_each(|&x| ink(x, 36, 4, 4));
        (0..30).for_each(|i| ink(100 + i * 12, 36, 4, 4));
        // Mẩu rời của chính dãy chấm thì vẫn phải gỡ.
        [490, 502].iter().for_each(|&x| ink(x, 36, 4, 4));
        let l = take_leaders(&mut g, 20);
        assert_eq!(l.len(), 1);
        assert!(l[0].x0 > 95.0 && l[0].x1 > 500.0);
        assert!(mine.iter().all(|&x| g.at(x + 1, 37) < 0.5), "chấm trong số mục phải còn");
        assert!(g.at(101, 37) > 0.5 && g.at(503, 37) > 0.5, "dãy chấm phải được gỡ");
    }
}
