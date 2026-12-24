//! Hình học phẳng: ma trận 3x3, phép đồng dạng, phép chiếu phối cảnh.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat3(pub [f64; 9]);

pub type Pt = (f64, f64);

impl Mat3 {
    pub const IDENTITY: Mat3 = Mat3([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);

    pub fn scale(s: f64) -> Mat3 {
        Mat3([s, 0.0, 0.0, 0.0, s, 0.0, 0.0, 0.0, 1.0])
    }

    pub fn similarity(a: f64, b: f64, tx: f64, ty: f64) -> Mat3 {
        Mat3([a, -b, tx, b, a, ty, 0.0, 0.0, 1.0])
    }

    pub fn mul(&self, o: &Mat3) -> Mat3 {
        let (a, b) = (&self.0, &o.0);
        let mut r = [0.0; 9];
        for i in 0..3 {
            for j in 0..3 {
                r[i * 3 + j] = (0..3).map(|k| a[i * 3 + k] * b[k * 3 + j]).sum();
            }
        }
        Mat3(r)
    }

    pub fn apply(&self, p: Pt) -> Pt {
        let m = &self.0;
        let w = m[6] * p.0 + m[7] * p.1 + m[8];
        let w = if w.abs() < 1e-12 { 1e-12 } else { w };
        (
            (m[0] * p.0 + m[1] * p.1 + m[2]) / w,
            (m[3] * p.0 + m[4] * p.1 + m[5]) / w,
        )
    }

    pub fn inverse(&self) -> Option<Mat3> {
        let m = &self.0;
        let c = [
            m[4] * m[8] - m[5] * m[7],
            m[2] * m[7] - m[1] * m[8],
            m[1] * m[5] - m[2] * m[4],
            m[5] * m[6] - m[3] * m[8],
            m[0] * m[8] - m[2] * m[6],
            m[2] * m[3] - m[0] * m[5],
            m[3] * m[7] - m[4] * m[6],
            m[1] * m[6] - m[0] * m[7],
            m[0] * m[4] - m[1] * m[3],
        ];
        let det = m[0] * c[0] + m[1] * c[3] + m[2] * c[6];
        if det.abs() < 1e-14 {
            return None;
        }
        Some(Mat3(c.map(|v| v / det)))
    }

    /// Độ phóng (căn bậc hai của tỉ lệ diện tích) tại điểm `p`.
    pub fn local_scale(&self, p: Pt) -> f64 {
        let o = self.apply(p);
        let x = self.apply((p.0 + 1.0, p.1));
        let y = self.apply((p.0, p.1 + 1.0));
        let det = (x.0 - o.0) * (y.1 - o.1) - (x.1 - o.1) * (y.0 - o.0);
        det.abs().sqrt()
    }
}

/// Đồng dạng (phóng, xoay, dịch) khớp bình phương tối thiểu.
pub fn fit_similarity(pairs: &[(Pt, Pt)]) -> Option<Mat3> {
    if pairs.len() < 2 {
        return None;
    }
    let n = pairs.len() as f64;
    let (mut mx, mut my, mut nx, mut ny) = (0.0, 0.0, 0.0, 0.0);
    for (p, q) in pairs {
        mx += p.0;
        my += p.1;
        nx += q.0;
        ny += q.1;
    }
    let (mx, my, nx, ny) = (mx / n, my / n, nx / n, ny / n);
    let (mut sa, mut sb, mut d) = (0.0, 0.0, 0.0);
    for (p, q) in pairs {
        let (x, y, u, v) = (p.0 - mx, p.1 - my, q.0 - nx, q.1 - ny);
        sa += x * u + y * v;
        sb += x * v - y * u;
        d += x * x + y * y;
    }
    if d < 1e-9 {
        return None;
    }
    let (a, b) = (sa / d, sb / d);
    Some(Mat3::similarity(a, b, nx - a * mx + b * my, ny - b * mx - a * my))
}

/// Giải hệ tuyến tính n ẩn bằng khử Gauss có chọn trụ.
pub fn solve(a: &mut [Vec<f64>], b: &mut [f64]) -> Option<Vec<f64>> {
    let n = b.len();
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[p][c].abs() < 1e-12 {
            return None;
        }
        a.swap(c, p);
        b.swap(c, p);
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            if f != 0.0 {
                for k in c..n {
                    a[r][k] -= f * a[c][k];
                }
                b[r] -= f * b[c];
            }
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let s: f64 = (r + 1..n).map(|k| a[r][k] * x[k]).sum();
        x[r] = (b[r] - s) / a[r][r];
    }
    Some(x)
}

/// Phép chiếu phối cảnh khớp bình phương tối thiểu, có chuẩn hoá toạ độ.
pub fn fit_homography(pairs: &[(Pt, Pt)]) -> Option<Mat3> {
    if pairs.len() < 4 {
        return None;
    }
    let norm = |pts: &mut dyn Iterator<Item = Pt>| -> Mat3 {
        let v: Vec<Pt> = pts.collect();
        let n = v.len() as f64;
        let (cx, cy) = (
            v.iter().map(|p| p.0).sum::<f64>() / n,
            v.iter().map(|p| p.1).sum::<f64>() / n,
        );
        let d = v.iter().map(|p| (p.0 - cx).hypot(p.1 - cy)).sum::<f64>() / n;
        let s = std::f64::consts::SQRT_2 / d.max(1e-9);
        Mat3([s, 0.0, -s * cx, 0.0, s, -s * cy, 0.0, 0.0, 1.0])
    };
    let t1 = norm(&mut pairs.iter().map(|p| p.0));
    let t2 = norm(&mut pairs.iter().map(|p| p.1));
    let mut ata = vec![vec![0.0; 8]; 8];
    let mut atb = vec![0.0; 8];
    for (p, q) in pairs {
        let (x, y) = t1.apply(*p);
        let (u, v) = t2.apply(*q);
        let rows = [
            ([x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y], u),
            ([0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y], v),
        ];
        for (r, t) in rows {
            for i in 0..8 {
                for j in 0..8 {
                    ata[i][j] += r[i] * r[j];
                }
                atb[i] += r[i] * t;
            }
        }
    }
    let h = solve(&mut ata, &mut atb)?;
    let h = Mat3([h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], 1.0]);
    Some(t2.inverse()?.mul(&h).mul(&t1))
}

pub fn dist(a: Pt, b: Pt) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn homography_recovers_known_transform() {
        let h = Mat3([1.2, 0.1, 30.0, -0.05, 0.9, 12.0, 1e-4, -2e-4, 1.0]);
        let pts = [(0.0, 0.0), (800.0, 10.0), (790.0, 1500.0), (5.0, 1490.0), (400.0, 700.0), (120.0, 900.0)];
        let pairs: Vec<_> = pts.iter().map(|&p| (p, h.apply(p))).collect();
        let g = fit_homography(&pairs).unwrap();
        for &p in &pts {
            assert!(dist(g.apply(p), h.apply(p)) < 1e-6);
            assert!(dist(g.inverse().unwrap().apply(h.apply(p)), p) < 1e-6);
        }
    }

    #[test]
    fn similarity_recovers_scale_and_shift() {
        let s = Mat3::similarity(2.4, 0.1, -300.0, 55.0);
        let pairs: Vec<_> = [(0.0, 0.0), (10.0, 400.0), (300.0, 20.0)].iter().map(|&p| (p, s.apply(p))).collect();
        let g = fit_similarity(&pairs).unwrap();
        assert!(dist(g.apply((123.0, 45.0)), s.apply((123.0, 45.0))) < 1e-6);
        assert!((g.local_scale((5.0, 5.0)) - 2.4f64.hypot(0.1)).abs() < 1e-6);
    }
}
