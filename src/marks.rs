//! Soi lại dấu: bộ đọc chữ hay nhận đúng chữ cái nhưng nhầm dấu (đề/để, diện/điện, bằng/bảng).
//!
//! Mẫu so sánh lấy từ chính những chữ khác trong lô ảnh đang đọc: cắt phần dấu của mọi chữ cái,
//! chồng các dấu cùng loại lên nhau thành một hình trung bình, rồi xem dấu đang xét giống hình nào nhất.
//! Chỉ là đo và so hình, không có từ điển và không có mô hình học máy.
use crate::img::Gray;
use crate::{fonts, glyphs, vn};
use crate::vote::Token;
use rayon::prelude::*;
use std::collections::HashMap;

/// Ô chuẩn: chữ hoa cao `CAP` điểm, chân chữ nằm ở hàng `BASE`.
const CAP: f32 = 30.0;
const BASE: i32 = 52;
/// Đầu chữ hoa cao hơn đầu chữ thường chừng này hàng.
const LIFT: i32 = 9;
const W: usize = 41;
const H: usize = 66;

/// Mẫu vẽ từ phông của máy được tính như chừng này chữ gặp trong sách. Thử với ảnh thật: mẫu lấy từ
/// chính cuốn sách tốt hơn hẳn mẫu phông, nên phông chỉ để đỡ những dấu hiếm.
const LEND: f32 = 5.0;
/// Ảnh phải nghiêng về cách đặt dấu mới ít nhất chừng này (0 lưng chừng, 1 khớp hẳn) thì mới sửa.
const SURE: f32 = 0.4;
/// Đòi thêm tới chừng này khi trong sách gần như không có mẫu thật để so (lô chỉ một, hai trang).
const FEW: f32 = 0.3;
/// Nghiêng ít hơn mức trên nhưng quá mức này thì giữ nguyên và báo người dùng xem lại.
const DOUBT: f32 = 0.1;
/// Lệch khỏi mẫu quá chừng này là chữ nhoè hoặc dính nét, không đủ tin để sửa.
const UNLIKE: f32 = 14.0;

/// Một chữ cái tách thành phần gốc và các dấu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Shape {
    upper: bool,
    base: char,
    /// 0 không, 1 mũ (â ê ô), 2 trăng (ă), 3 móc (ơ ư), 4 gạch (đ).
    hat: u8,
    /// 0 ngang, 1 huyền, 2 sắc, 3 hỏi, 4 ngã, 5 nặng.
    tone: u8,
}

const HATS: [(char, char, u8); 7] = [('â', 'a', 1), ('ê', 'e', 1), ('ô', 'o', 1), ('ă', 'a', 2), ('ơ', 'o', 3), ('ư', 'u', 3), ('đ', 'd', 4)];

impl Shape {
    fn of(c: char) -> Option<Shape> {
        let low = c.to_lowercase().next()?;
        let (v, tone) = vn::split_tone(low);
        let (base, hat) = HATS.iter().find(|h| h.0 == v).map_or((v, 0), |h| (h.1, h.2));
        "aeiouyd".contains(base).then_some(Shape { upper: c != low, base, hat, tone: tone as u8 })
    }

    fn letter(&self) -> char {
        let v = HATS.iter().find(|h| h.1 == self.base && h.2 == self.hat).map_or(self.base, |h| h.0);
        let c = vn::with_tone(v, self.tone as usize);
        if self.upper { c.to_uppercase().next().unwrap() } else { c }
    }

    /// Mọi cách đặt dấu khác nhau lên cùng chữ cái gốc.
    fn options(&self) -> Vec<Shape> {
        let hats: &[u8] = match self.base {
            'a' => &[0, 1, 2],
            'e' => &[0, 1],
            'o' => &[0, 1, 3],
            'u' => &[0, 3],
            'd' => return [0, 4].map(|hat| Shape { hat, tone: 0, ..*self }).to_vec(),
            _ => &[0],
        };
        hats.iter().flat_map(|&hat| (0..6).map(move |tone| Shape { hat, tone, ..*self })).collect()
    }

    fn top(&self) -> u8 {
        if self.tone == 5 { 0 } else { self.tone }
    }
}

/// Các vùng được so riêng. Dấu cùng loại trên các chữ khác nhau dùng chung mẫu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    /// Dấu mũ và thanh ở trên: (hoa, mũ, thanh, có phải chữ i không dấu).
    Top(bool, u8, u8, bool),
    /// Có dấu nặng hay không: (hoa, chữ y có đuôi).
    Dot(bool, bool, bool),
    /// Móc của ơ, ư: (hoa, chữ gốc, có móc).
    Horn(bool, char, bool),
    /// Gạch ngang của đ: (hoa, có gạch).
    Bar(bool, bool),
}

impl Key {
    fn of(s: &Shape) -> Vec<Key> {
        if s.base == 'd' {
            return vec![Key::Bar(s.upper, s.hat == 4)];
        }
        let mut v = vec![Key::Top(s.upper, s.hat, s.top(), s.base == 'i' && !s.upper && s.top() == 0), Key::Dot(s.upper, s.base == 'y' && !s.upper, s.tone == 5)];
        if matches!(s.base, 'o' | 'u') {
            v.push(Key::Horn(s.upper, s.base, s.hat == 3));
        }
        v
    }

    /// Cho phép xê ngang tới đâu khi so. Dấu nặng của ơ, ư nằm lệch khỏi giữa ô vì ô tính cả cái móc.
    fn reach(&self) -> i32 {
        if matches!(self, Key::Dot(..)) { 6 } else { 3 }
    }

    fn lift(&self, s: &Shape) -> i32 {
        if s.upper && matches!(self, Key::Top(..)) { LIFT } else { 0 }
    }

    /// Vùng trong ô chuẩn: (cột đầu, cột cuối, hàng đầu, hàng cuối).
    fn zone(&self) -> (usize, usize, usize, usize) {
        let row = |f: f32| (BASE - (f * CAP) as i32).clamp(0, H as i32) as usize;
        match *self {
            Key::Top(..) => (4, W - 4, row(1.42), row(0.71)),
            Key::Dot(..) => (10, W - 10, (BASE + 2) as usize, H),
            Key::Horn(up, ..) => (20, W, row(if up { 1.2 } else { 0.86 }), row(if up { 0.6 } else { 0.36 })),
            Key::Bar(up, _) => if up { (0, 24, row(0.75), row(0.3)) } else { (8, W, row(1.05), row(0.68)) },
        }
    }
}

struct Sample {
    /// Trang, dòng, từ, chữ cái.
    at: (usize, usize, usize, usize),
    /// Từ chứa nó khi bỏ hết dấu: một từ không được tự làm chứng cho mình.
    word: u32,
    shape: Shape,
    /// In bằng phông không chân.
    sans: bool,
    ink: Vec<f32>,
}

/// Một từ được sửa dấu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub sheet: usize,
    pub from: String,
    pub to: String,
}

pub struct View<'a> {
    pub img: &'a Gray,
    pub letter: f32,
    pub aspect: f32,
    pub lines: &'a mut Vec<Vec<Token>>,
}

fn median(v: &mut [f32]) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    Some(v[v.len() / 2])
}

/// Chân chữ và chiều cao chữ hoa quanh từng từ của một dòng.
fn metrics(line: &[Token], letter: f32) -> Vec<(f32, f32)> {
    // (x, chân) và (x, chiều cao chữ hoa ước lượng)
    let (mut feet, mut caps) = (Vec::new(), Vec::new());
    for g in line.iter().flat_map(|t| &t.glyphs) {
        let x = (g.x0 + g.x1) * 0.5;
        let plain = g.c.is_ascii_alphabetic() || g.c == 'đ' || g.c == 'Đ';
        if (plain && !"gjpqyQJ".contains(g.c)) || g.c.is_ascii_digit() {
            feet.push((x, g.y1));
            if "bdhklđ".contains(g.c) || g.c.is_uppercase() || g.c.is_ascii_digit() {
                caps.push((x, g.y1 - g.y0));
            } else if "acemnorsuvwxz".contains(g.c) {
                caps.push((x, (g.y1 - g.y0) / 0.685));
            }
        }
    }
    let near = |v: &[(f32, f32)], x: f32| {
        let mut o: Vec<(f32, f32)> = v.to_vec();
        o.sort_by(|a, b| (a.0 - x).abs().total_cmp(&(b.0 - x).abs()));
        median(&mut o.iter().take(9).map(|p| p.1).collect::<Vec<_>>())
    };
    let whole = median(&mut caps.iter().map(|c| c.1).collect::<Vec<_>>()).unwrap_or(letter);
    line.iter()
        .map(|t| {
            let x = (t.x0 + t.x1) * 0.5;
            let c = near(&caps, x).unwrap_or(whole).clamp(whole * 0.85, whole * 1.18);
            (near(&feet, x).unwrap_or(t.y1), c)
        })
        .collect()
}

/// Cắt một chữ cái vào ô chuẩn; mực = 1, giấy = 0.
fn patch(img: &Gray, g: &crate::ocr::Glyph, foot: f32, cap: f32, aspect: f32) -> Vec<f32> {
    let sy = cap / CAP;
    let sx = sy * (aspect / 0.9).clamp(0.45, 1.3);
    let cx = (g.x0 + g.x1) * 0.5;
    let half = (g.x1 - g.x0) * 0.5 + 0.05 * cap;
    let mut p = vec![0.0f32; W * H];
    for (j, row) in p.chunks_mut(W).enumerate() {
        let y = foot + (j as f32 - BASE as f32) * sy;
        for (i, o) in row.iter_mut().enumerate() {
            let dx = (i as f32 - (W / 2) as f32) * sx;
            if dx.abs() <= half && y > 0.0 && y < (img.h - 1) as f32 {
                *o = 1.0 - img.sample(cx + dx, y);
            }
        }
    }
    let mut v: Vec<f32> = p.iter().copied().filter(|v| *v > 0.25).collect();
    if v.len() > 20 {
        v.sort_by(f32::total_cmp);
        let top = v[v.len() * 9 / 10].max(0.3);
        p.iter_mut().for_each(|v| *v = (*v / top).min(1.0));
    }
    p
}

/// Sai khác giữa mẫu và chữ trong một vùng, sau khi xê dịch vài điểm cho khớp nhất.
fn differ(x: &[f32], t: &[f32], z: (usize, usize, usize, usize), lift: i32, far: i32) -> (f32, (i32, i32)) {
    let mut best = (f32::MAX, (0, 0));
    for dy in -3i32..=3 {
        for dx in -far..=far {
            let (mut xx, mut xt, mut tt) = (0.0, 0.0, 0.0);
            for y in z.2..z.3 {
                let yy = y as i32 + dy - lift;
                for i in z.0..z.1 {
                    let c = i as i32 + dx;
                    let v = if yy < 0 || yy >= H as i32 || c < 0 || c >= W as i32 { 0.0 } else { x[yy as usize * W + c as usize] };
                    let u = t[y * W + i];
                    xx += v * v;
                    xt += v * u;
                    tt += u * u;
                }
            }
            // Chữ đậm hay nhạt hơn mẫu một chút không tính là khác.
            let a = if tt > 0.0 { (xt / tt).clamp(0.75, 1.3) } else { 1.0 };
            let s = xx - 2.0 * a * xt + a * a * tt;
            // Xê dịch xa thì phải trả giá, để vị trí của dấu vẫn có tiếng nói.
            let s = s * (1.0 + 0.02 * (dx * dx * 9 / (far * far) + dy * dy) as f32);
            if s < best.0 {
                best = (s, (dx, dy));
            }
        }
    }
    best
}

#[derive(Default, Clone)]
struct Mean {
    sum: Vec<f32>,
    n: f32,
}

impl Mean {
    /// Cộng thêm một chữ, đã xê cho khớp với mẫu và hạ chữ hoa xuống ngang chữ thường.
    fn add(&mut self, x: &[f32], lift: i32, by: (i32, i32)) {
        if self.sum.is_empty() {
            self.sum = vec![0.0; W * H];
        }
        for y in 0..H {
            let from = y as i32 + by.1 - lift;
            if !(0..H as i32).contains(&from) {
                continue;
            }
            for i in 0..W {
                let c = i as i32 + by.0;
                if (0..W as i32).contains(&c) {
                    self.sum[y * W + i] += x[from as usize * W + c as usize];
                }
            }
        }
        self.n += 1.0;
    }
}

struct Models {
    /// Mẫu vẽ từ phông chữ của máy, dùng khi trong sách ít gặp.
    font: HashMap<Key, Vec<f32>>,
    all: HashMap<Key, Mean>,
    own: HashMap<(Key, u32), Mean>,
}

impl Models {
    fn build(samples: &[Sample], sans: bool, fonts: &[Font], last: Option<&Models>) -> Models {
        let samples: Vec<&Sample> = samples.iter().filter(|s| s.sans == sans).collect();
        let mut m = Models { font: HashMap::new(), all: HashMap::new(), own: HashMap::new() };
        // Xê từng chữ cho khớp với mẫu của lượt trước rồi mới chồng lên nhau, để mẫu không bị nhoè.
        let means: HashMap<Key, Vec<f32>> = last.map_or(HashMap::new(), |l| l.all.keys().filter_map(|k| Some((*k, l.mean(*k, u32::MAX)?))).collect());
        let moves: Vec<Vec<(Key, (i32, i32))>> = samples
            .par_iter()
            .map(|s| Key::of(&s.shape).into_iter().map(|k| (k, means.get(&k).map_or((0, 0), |t| differ(&s.ink, t, k.zone(), k.lift(&s.shape), k.reach()).1))).collect())
            .collect();
        for (s, mv) in samples.iter().zip(moves) {
            for (k, by) in mv {
                m.all.entry(k).or_default().add(&s.ink, k.lift(&s.shape), by);
                m.own.entry((k, s.word)).or_default().add(&s.ink, k.lift(&s.shape), by);
            }
        }
        // Chọn phông giống chữ trong sách nhất, xét trên những loại dấu có nhiều mẫu.
        let miss = |f: &HashMap<Key, Vec<f32>>| -> f32 {
            m.all.iter().filter(|a| a.1.n >= 12.0).filter_map(|(k, a)| Some(off(&a.sum.iter().map(|v| v / a.n).collect::<Vec<_>>(), f.get(k)?, k.zone()))).sum()
        };
        if let Some(f) = fonts.iter().filter(|f| f.sans == sans).min_by(|a, b| miss(&a.marks).total_cmp(&miss(&b.marks))) {
            m.font = f.marks.clone();
        }
        m
    }

    /// Hình trung bình của một loại dấu, không tính những lần xuất hiện trong chính từ đang xét.
    /// Có bao nhiêu mẫu thật trong sách, không tính chính từ đang xét.
    fn count(&self, k: Key, word: u32) -> f32 {
        self.all.get(&k).map_or(0.0, |a| a.n) - self.own.get(&(k, word)).map_or(0.0, |a| a.n)
    }

    fn mean(&self, k: Key, word: u32) -> Option<Vec<f32>> {
        let zero = Mean { sum: vec![0.0; W * H], n: 0.0 };
        let a = self.all.get(&k).unwrap_or(&zero);
        let own = self.own.get(&(k, word)).unwrap_or(&zero);
        let n = a.n - own.n;
        let real = a.sum.iter().zip(&own.sum).map(|(a, o)| a - o);
        match self.font.get(&k) {
            Some(f) => Some(real.zip(f).map(|(r, f)| (r + f * LEND) / (n + LEND)).collect()),
            None if n >= 3.0 => Some(real.map(|r| r / n).collect()),
            None => None,
        }
    }
}

fn off(a: &[f32], b: &[f32], z: (usize, usize, usize, usize)) -> f32 {
    (z.2..z.3).flat_map(|y| (z.0..z.1).map(move |x| y * W + x)).map(|i| (a[i] - b[i]).powi(2)).sum()
}

type Fit = Option<(f32, Vec<f32>, f32)>;

/// So một chữ cái với mọi mẫu có thể: với mỗi vùng là độ lệch, chính mẫu đó, và số mẫu thật trong sách.
fn fits(s: &Sample, m: &Models) -> HashMap<Key, Fit> {
    let mut f: HashMap<Key, Fit> = HashMap::new();
    for k in s.shape.options().iter().flat_map(Key::of) {
        f.entry(k).or_insert_with(|| m.mean(k, s.word).map(|t| (differ(&s.ink, &t, k.zone(), k.lift(&s.shape), k.reach()).0, t, m.count(k, s.word))));
    }
    f
}

fn cost(o: &Shape, f: &HashMap<Key, Fit>) -> Option<f32> {
    Key::of(o).iter().map(|k| f[k].as_ref().map(|f| f.0)).sum()
}

/// Hai cách đặt dấu khác nhau bao nhiêu trên giấy (theo mẫu).
fn apart(a: &Shape, b: &Shape, f: &HashMap<Key, Fit>) -> f32 {
    Key::of(a)
        .iter()
        .zip(Key::of(b))
        .filter(|(a, b)| **a != *b)
        .filter_map(|(a, b)| Some((a.zone(), &f[a].as_ref()?.1, &f[&b].as_ref()?.1)))
        .map(|(z, p, q)| off(p, q, z))
        .sum()
}

/// Mẫu vẽ từ một phông của máy.
struct Font {
    /// Phông không chân (kiểu Arial) hay có chân (kiểu Times).
    sans: bool,
    marks: HashMap<Key, Vec<f32>>,
    /// Thân chữ không dấu, để biết một trang in bằng kiểu phông nào.
    body: HashMap<(bool, char), Vec<f32>>,
}

fn from_font(data: &[u8], sans: bool) -> Option<Font> {
    let face = ttf_parser::Face::parse(data, 0).ok()?;
    let mut m: HashMap<Key, Mean> = HashMap::new();
    let mut body = HashMap::new();
    for upper in [false, true] {
        for base in "aeiouyd".chars() {
            let plain = Shape { upper, base, hat: 0, tone: 0 };
            body.insert((upper, base), glyphs::draw(&face, plain.letter(), W, H, CAP, BASE as f32)?);
            for s in plain.options() {
                let ink = glyphs::draw(&face, s.letter(), W, H, CAP, BASE as f32)?;
                for k in Key::of(&s) {
                    m.entry(k).or_default().add(&ink, k.lift(&s), (0, 0));
                }
            }
        }
    }
    Some(Font { sans, body, marks: m.into_iter().map(|(k, a)| (k, a.sum.iter().map(|v| v / a.n).collect())).collect() })
}

/// Soi lại dấu của mọi từ tiếng Việt trong các trang và sửa thẳng vào `lines`.
pub fn recheck(views: &mut [View]) -> Vec<Change> {
    let fonts: Vec<Font> = [(fonts::serif(false), false), (fonts::serif(true), false), (fonts::sans(false), true), (fonts::sans(true), true)].iter().filter_map(|f| from_font(&f.0, f.1)).collect();
    recheck_with(views, &fonts)
}

/// Đoán kiểu phông của từng trang bằng cách so thân chữ với chữ vẽ từ phông của máy.
fn mark_fonts(samples: &mut [Sample], fonts: &[Font]) {
    if fonts.is_empty() {
        return;
    }
    let miss: Vec<[f32; 2]> = samples
        .par_iter()
        .map(|s| {
            [false, true].map(|sans| {
                let z = (4, W - 4, (BASE - if s.shape.upper { 30 } else { 20 }) as usize, BASE as usize + 2);
                fonts.iter().filter(|f| f.sans == sans).map(|f| differ(&s.ink, &f.body[&(s.shape.upper, s.shape.base)], z, 0, 3).0).fold(f32::MAX, f32::min)
            })
        })
        .collect();
    let mut i = 0;
    while i < samples.len() {
        let n = samples[i..].iter().take_while(|s| s.at.0 == samples[i].at.0).count();
        let sum = miss[i..i + n].iter().fold([0.0, 0.0], |a, b| [a[0] + b[0], a[1] + b[1]]);
        // Ảnh mờ làm mất chân chữ, nên phải giống phông không chân hơn hẳn mới tính. Đo trên ảnh thật:
        // bìa in Arial khoảng 0,5; trang in Times từ 0,85 trở lên.
        samples[i..i + n].iter_mut().for_each(|s| s.sans = sum[1] < 0.7 * sum[0]);
        i += n;
    }
}

/// Lấy chỗ của từng chữ cái từ một lần đọc khác: bộ đọc nơ-ron đọc đúng chữ nhưng chỉ chỗ không chính xác.
pub fn place_letters(lines: &mut [Vec<Token>], by: &[crate::ocr::Word]) {
    let bare = |c: char| Shape::of(c).map_or(c.to_lowercase().next().unwrap_or(c), |s| s.base);
    for t in lines.iter_mut().flatten() {
        let ch: Vec<char> = t.text.chars().collect();
        t.glyphs = by
            .iter()
            .filter(|w| w.glyphs.len() == ch.len() && (w.y0 + w.y1 - t.y0 - t.y1).abs() < t.y1 - t.y0)
            .find(|w| w.x1.min(t.x1) - w.x0.max(t.x0) > 0.75 * (w.x1.max(t.x1) - w.x0.min(t.x0)))
            .filter(|w| 4 * w.glyphs.iter().zip(&ch).filter(|(g, c)| bare(g.c) == bare(**c)).count() >= 3 * ch.len())
            .map_or(Vec::new(), |w| w.glyphs.iter().zip(&ch).map(|(g, c)| crate::ocr::Glyph { c: *c, ..*g }).collect());
    }
}

fn recheck_with(views: &mut [View], fonts: &[Font]) -> Vec<Change> {
    let mut words: HashMap<String, u32> = HashMap::new();
    let mut samples: Vec<Sample> = Vec::new();
    for (v, view) in views.iter().enumerate() {
        for (l, line) in view.lines.iter().enumerate() {
            let ms = metrics(line, view.letter);
            for (t, (tok, (foot, cap))) in line.iter().zip(ms).enumerate() {
                let core = vn::core(&tok.text);
                if tok.glyphs.is_empty() || !core.chars().all(char::is_alphabetic) || !vn::is_syllable(core) || foreign(line, t) {
                    continue;
                }
                let bare: String = core.chars().filter_map(|c| Some(Shape::of(c).map_or(c.to_lowercase().next()?, |s| s.base))).collect();
                let n = words.len() as u32;
                let word = *words.entry(bare).or_insert(n);
                for (i, g) in tok.glyphs.iter().enumerate() {
                    if let Some(shape) = Shape::of(g.c) {
                        samples.push(Sample { at: (v, l, t, i), word, shape, sans: false, ink: patch(view.img, g, foot, cap, view.aspect) });
                    }
                }
            }
        }
    }
    let mut starts: Vec<usize> = (0..samples.len()).filter(|&i| i == 0 || { let (a, b) = (samples[i].at, samples[i - 1].at); (a.0, a.1, a.2) != (b.0, b.1, b.2) }).collect();
    starts.push(samples.len());
    let first: Vec<Shape> = samples.iter().map(|s| s.shape).collect();
    let mut gains: Vec<f32> = Vec::new();
    mark_fonts(&mut samples, fonts);
    let mut last: Option<[Models; 2]> = None;
    // Ba lượt đầu chỉ để gỡ dần nhãn sai ra khỏi các mẫu; lượt cuối mới là kết quả nên đòi bằng chứng rõ hơn.
    for need in [0.3, 0.2, 0.2, SURE] {
        let m = [false, true].map(|sans| Models::build(&samples, sans, fonts, last.as_ref().map(|l| &l[sans as usize])));
        let views = &*views;
        let ranked: Vec<_> = starts
            .par_windows(2)
            .map(|w| {
                let ss = &samples[w[0]..w[1]];
                let tok = &views[ss[0].at.0].lines[ss[0].at.1][ss[0].at.2];
                rank(tok, ss, &first[w[0]..w[1]], &m[ss[0].sans as usize])
            })
            .collect();
        // Từ nào ở chỗ in rõ cho kết quả dứt khoát thì làm chứng được cho chỗ in mờ.
        let mut clear: HashMap<&str, u32> = HashMap::new();
        for (ways, fs) in ranked.iter().flatten() {
            if ways.get(1).is_none_or(|w| lean(&ways[0], w, fs) > 0.35) {
                *clear.entry(&ways[0].word).or_default() += 1;
            }
        }
        let seen = |w: &str| clear.get(w).is_some_and(|n| *n >= 2);
        let next: Vec<(Vec<Shape>, f32)> = starts
            .windows(2)
            .zip(&ranked)
            .map(|(w, r)| {
                let read = &first[w[0]..w[1]];
                let Some((ways, fs)) = r else { return (read.to_vec(), 0.0) };
                let (way, sure) = choose(ways, read, fs, &seen, need);
                (way.shapes.clone(), sure)
            })
            .collect();
        gains = next.iter().map(|n| n.1).collect();
        for (w, (sh, _)) in starts.windows(2).zip(next) {
            samples[w[0]..w[1]].iter_mut().zip(sh).for_each(|(s, n)| s.shape = n);
        }
        last = Some(m);
    }
    let mut out = Vec::new();
    for (w, gain) in starts.windows(2).zip(gains) {
        let (ss, old) = (&samples[w[0]..w[1]], &first[w[0]..w[1]]);
        let (v, l, t, _) = ss[0].at;
        let tok = &mut views[v].lines[l][t];
        if ss.iter().zip(old).all(|(s, o)| s.shape == *o) {
            if gain > DOUBT {
                tok.doubt = 2;
            }
            continue;
        }
        tok.doubt = tok.doubt.max(1);
        let from = tok.text.clone();
        let mut ch: Vec<char> = from.chars().collect();
        for s in ss {
            ch[s.at.3] = s.shape.letter();
            tok.glyphs[s.at.3].c = ch[s.at.3];
        }
        tok.text = ch.into_iter().collect();
        out.push(Change { sheet: v, from, to: tok.text.clone() });
    }
    out
}

/// Thanh phải nằm trên nguyên âm có mũ, trăng hoặc móc nếu từ có nguyên âm như vậy ("nghiến", không phải "nghíên").
fn placed(c: &[char]) -> bool {
    let v: Vec<Shape> = c.iter().filter_map(|c| Shape::of(*c)).filter(|s| s.base != 'd').collect();
    match v.iter().rposition(|s| s.hat > 0) {
        Some(k) => v.iter().enumerate().all(|(i, s)| i == k || s.tone == 0),
        None => true,
    }
}

/// Từ không dấu đứng cạnh một từ không thể là tiếng Việt ("in situ") thì coi là tiếng nước ngoài.
fn foreign(line: &[Token], t: usize) -> bool {
    let odd = |t: &Token| {
        let c = vn::core(&t.text);
        c.chars().count() > 1 && c.chars().all(|c| c.is_ascii_alphabetic()) && !vn::is_syllable(c) && !vn::is_number(c)
    };
    line[t].text.is_ascii() && (t > 0 && odd(&line[t - 1]) || line.get(t + 1).is_some_and(odd))
}

/// Một cách đặt dấu cho cả từ.
struct Way {
    shapes: Vec<Shape>,
    /// Viết thường, bỏ dấu câu.
    word: String,
    /// Lệch so với mẫu bao nhiêu, tính hơn kém với cách bộ đọc đưa ra.
    cost: f32,
}

/// Các cách đặt dấu thành một âm tiết tiếng Việt, khớp ảnh nhất đứng trước; luôn có cách của bộ đọc.
/// Kèm theo là các phép so của từng chữ cái.
fn rank(tok: &Token, ss: &[Sample], read: &[Shape], m: &Models) -> Option<(Vec<Way>, Vec<HashMap<Key, Fit>>)> {
    let fs: Vec<HashMap<Key, Fit>> = ss.iter().map(|s| fits(s, m)).collect();
    let mut opts: Vec<Vec<(Shape, f32)>> = Vec::new();
    for ((s, r), f) in ss.iter().zip(read).zip(&fs) {
        // Loại dấu đang có chưa đủ mẫu thì không có gì để so.
        let now = cost(r, f)?;
        let mut c: Vec<(Shape, f32)> = s.shape.options().into_iter().filter_map(|o| Some((o, cost(&o, f)? - now))).collect();
        c.sort_by(|a, b| a.1.total_cmp(&b.1));
        let here = c.iter().position(|c| c.0 == *r)?;
        let keep = c[here];
        c.truncate(6);
        if here >= 6 {
            c.push(keep);
        }
        opts.push(c);
    }
    let chars: Vec<char> = tok.text.chars().collect();
    let mut ways: Vec<Way> = Vec::new();
    let mut pick = vec![0usize; opts.len()];
    'all: loop {
        let shapes: Vec<Shape> = pick.iter().zip(&opts).map(|(&p, o)| o[p].0).collect();
        let mut c = chars.clone();
        ss.iter().zip(&shapes).for_each(|(s, o)| c[s.at.3] = o.letter());
        let text: String = c.iter().collect();
        if shapes == read || (placed(&c) && vn::is_syllable(vn::core(&text))) {
            ways.push(Way { cost: pick.iter().zip(&opts).map(|(&p, o)| o[p].1).sum(), word: vn::core(&text).to_lowercase(), shapes });
        }
        for k in 0..pick.len() {
            pick[k] += 1;
            if pick[k] < opts[k].len() {
                continue 'all;
            }
            pick[k] = 0;
        }
        break;
    }
    ways.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    Some((ways, fs))
}

/// Ảnh nghiêng về `a` thay vì `b` rõ tới đâu: 0 là lưng chừng, 1 là khớp hẳn mẫu của `a`.
fn lean(a: &Way, b: &Way, fs: &[HashMap<Key, Fit>]) -> f32 {
    let far: f32 = a.shapes.iter().zip(&b.shapes).zip(fs).map(|((a, b), f)| apart(a, b, f)).sum();
    if far > 0.0 { (b.cost - a.cost) / far } else { 0.0 }
}

/// Chọn cách đặt dấu. `seen` cho biết một từ đã gặp ở mấy chỗ in rõ khác trong cùng lô ảnh:
/// chỗ mờ thì theo chỗ rõ, và từ đang đúng như chỗ khác thì phải có bằng chứng mạnh hơn mới đổi.
fn choose<'a>(ways: &'a [Way], read: &[Shape], fs: &[HashMap<Key, Fit>], seen: &dyn Fn(&str) -> bool, need: f32) -> (&'a Way, f32) {
    let now = ways.iter().find(|w| w.shapes == read).unwrap();
    let close = |w: &&Way| w.cost <= ways[0].cost || lean(&ways[0], w, fs) < need;
    let best = ways.iter().filter(close).find(|w| seen(&w.word)).unwrap_or(&ways[0]);
    if best.shapes == read {
        return (now, 0.0);
    }
    let sure = lean(best, now, fs);
    let need = match (seen(&best.word), seen(&now.word)) {
        (true, false) => need * 0.3,
        (false, true) => need * 1.6,
        _ => need,
    };
    // Những vùng phải đổi mẫu: lệch nhiều nhất bao nhiêu, và loại ít mẫu nhất có mấy mẫu thật.
    let (mut miss, mut few) = (0.0f32, f32::MAX);
    for ((a, b), f) in best.shapes.iter().zip(read).zip(fs) {
        for (a, b) in Key::of(a).iter().zip(&Key::of(b)).filter(|(a, b)| a != b) {
            if let (Some(a), Some(b)) = (&f[a], &f[b]) {
                miss = miss.max(a.0);
                few = few.min(a.2).min(b.2);
            }
        }
    }
    // Càng ít mẫu thật thì càng phải rõ mới sửa. Ảnh chẳng giống mẫu nào (chữ nhoè, dính nét) thì đừng đoán.
    let need = need + FEW * LEND / (LEND + few);
    if sure < need || miss > UNLIKE { (now, sure) } else { (best, sure) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::Glyph;

    #[test]
    fn every_marked_letter_survives_a_round_trip() {
        for c in "aàáảãạăằắẳẵặâầấẩẫậeèéẻẽẹêềếểễệiìíỉĩịoòóỏõọôồốổỗộơờớởỡợuùúủũụưừứửữựyỳýỷỹỵdđAÁẰỘƯỢĐỴ".chars() {
            assert_eq!(Shape::of(c).unwrap().letter(), c);
        }
        assert!(Shape::of('n').is_none() && Shape::of('3').is_none());
    }

    /// Vẽ chữ giả: thân là ô vuông, trên đầu có vạch nghiêng trái (huyền) hoặc nghiêng phải (sắc).
    fn page(words: &[(&str, bool)]) -> (Gray, Vec<Vec<Token>>) {
        let mut g = Gray::new(60 + words.len() * 60, 120, 1.0);
        let mut line = Vec::new();
        for (k, (text, right)) in words.iter().enumerate() {
            let x = 30 + k * 60;
            for y in 60..80 {
                for i in 0..16 {
                    let edge = !(3..13).contains(&i) || !(63..77).contains(&y);
                    if edge {
                        g.d[y * g.w + x + i] = 0.0;
                    }
                }
            }
            for i in 0..8 {
                let up = if *right { i } else { 7 - i };
                for w in 0..3 {
                    let at = (55 - up) * g.w + x + 4 + i + w;
                    g.d[at] = 0.0;
                }
            }
            let c = text.chars().last().unwrap();
            let glyph = |c, x0: usize, y0, x1: usize| Glyph { c, x0: x0 as f32, y0, x1: x1 as f32, y1: 80.0 };
            let first = text.chars().next().unwrap();
            line.push(Token {
                text: text.to_string(),
                doubt: 0,
                x0: x as f32 - 18.0,
                y0: 48.0,
                x1: x as f32 + 16.0,
                y1: 80.0,
                glyphs: vec![glyph(first, x - 18, 60.0, x - 3), glyph(c, x, 48.0, x + 16)],
            });
        }
        (g, vec![line])
    }

    #[test]
    fn a_misread_tone_is_corrected_from_the_other_words() {
        // "cà" ở vị trí 6 thật ra có dấu sắc trên giấy.
        let words = [("mà", false), ("và", false), ("là", false), ("nà", false), ("má", true), ("vá", true), ("cà", true), ("lá", true), ("ná", true), ("xá", true), ("xà", false)];
        let (g, mut lines) = page(&words);
        let ch = recheck_with(&mut [View { img: &g, letter: 20.0, aspect: 0.9, lines: &mut lines }], &[]);
        let got: Vec<&str> = lines[0].iter().map(|t| t.text.as_str()).collect();
        assert_eq!(got, ["mà", "và", "là", "nà", "má", "vá", "cá", "lá", "ná", "xá", "xà"]);
        assert_eq!(ch.len(), 1);
    }

    #[test]
    fn nothing_changes_without_enough_samples() {
        let (g, mut lines) = page(&[("mà", false), ("cà", true)]);
        assert!(recheck_with(&mut [View { img: &g, letter: 20.0, aspect: 0.9, lines: &mut lines }], &[]).is_empty());
    }
}
