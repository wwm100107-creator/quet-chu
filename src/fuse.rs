//! Ghép hai lần đọc: mô hình mạnh viết ra câu chữ, bộ đọc phụ cho biết từng từ nằm đâu trên giấy và soi chéo.
//!
//! Mô hình mạnh đôi khi viết một từ nghe hợp lý nhưng khác trên giấy ("điểm đục" thành "điểm đặc"). Bộ đọc phụ đọc
//! từng chữ nên không mắc kiểu lỗi này, vì vậy chỗ nào hai bên khác nhau thì phải xét lại.
use crate::layout::{self, Align, Para};
use crate::markup::{Block, Word};
use crate::vn;
use crate::vote::Token;
use std::collections::HashMap;

/// Dưới mức này thì mô hình coi như đang đoán: nếu bộ đọc phụ đọc ra từ khác và từ đó đứng được thì tin bộ đọc phụ.
/// Đo trên ảnh thật: trong 14 chỗ như vậy, mô hình sai 12.
const GUESS: f32 = 0.7;

/// Một từ trong kết quả cuối.
#[derive(Clone, Debug)]
pub struct Cell {
    pub text: String,
    /// Mô hình viết gì lúc đầu.
    pub first: String,
    pub sure: f32,
    pub doubt: u8,
    /// Từ của bộ đọc phụ ở cùng chỗ: (dòng, từ).
    pub at: Option<(usize, usize)>,
    pub other: Option<String>,
    /// Bộ đọc phụ đọc chỗ này rõ ràng.
    firm: bool,
    /// Bộ soi từng dòng đọc ra gì, và chắc tới đâu.
    eye: Option<(String, f32)>,
    /// Bằng chứng đủ chắc để suy ra cho những chỗ khác nhầm y như vậy.
    caught: bool,
}

impl Cell {
    /// Theo bộ đọc phụ, nhưng giữ dấu câu và kiểu viết hoa của mô hình.
    fn take_other(&mut self) {
        if let Some(o) = self.other.clone() {
            self.take(&o);
        }
    }

    fn take(&mut self, w: &str) {
        let a = vn::core(&self.first);
        self.text = self.first.replacen(a, &same_case(vn::core(w), a), 1);
        self.doubt = 2;
    }

    /// Đã đổi "điện" thành "diện" theo bộ đọc phụ.
    fn is_plain_d(&self) -> bool {
        let (a, b) = (plain(&self.first), plain(&self.text));
        a != b && a.replace('đ', "d") == b
    }
}

/// Một cặp nhầm đã bắt được chắc chắn ("Bảo chế" thật ra là "Bào chế") thì chỗ khác trong cùng lô ảnh, có thêm một bộ
/// đọc nữa cũng thấy nhầm y như vậy, thì cũng sửa.
pub fn spread(pages: &mut [&mut Vec<Cell>]) {
    let caught: std::collections::HashSet<(String, String)> = pages.iter().flat_map(|p| p.iter()).filter(|c| c.caught).map(|c| (plain(&c.first), plain(&c.text))).collect();
    for c in pages.iter_mut().flat_map(|p| p.iter_mut()).filter(|c| c.text == c.first) {
        let seen = [c.other.clone().filter(|_| c.firm), c.eye.as_ref().filter(|e| e.1 >= CLEAR).map(|e| e.0.clone())];
        if let Some(w) = seen.into_iter().flatten().find(|w| caught.contains(&(plain(&c.first), plain(w)))) {
            c.take(&w);
            c.doubt = 1;
        }
    }
}

/// Vài từ liền nhau đều dưới mức này thì có thể cả cụm bị viết lại.
const SHAKY: f32 = 0.8;
/// Bộ soi từng dòng coi như đọc rõ từ mức này.
const CLEAR: f32 = 0.9;

/// Thêm ý kiến của bộ soi từng dòng rồi bỏ phiếu ba bên. Thử trên ảnh thật: trong 1.431 từ cả ba đọc giống nhau không
/// có từ nào sai, còn từ mô hình viết sai thì luôn có ít nhất một bên thấy khác.
pub fn confer(cells: &mut [Cell], blocks: &[Block], eyes: &[Vec<Token>], sure: &[Vec<f32>], size: (f32, f32)) {
    let m = locate(blocks, eyes, size);
    for (c, hit) in cells.iter_mut().zip(&m.hit) {
        let Some(j) = *hit else { continue };
        let (l, t, w) = m.parts[j];
        let p = sure[l][t];
        c.eye = Some((w.to_string(), p));
        let (mine, eye) = (plain(&c.first), plain(w));
        let other = c.other.as_ref().map(|o| plain(o));
        // Bộ đọc phụ đồng ý với mô hình, khác mô hình, hay không thấy từ này.
        let backed = c.at.is_some() && other.is_none();
        let clear = p >= CLEAR && (vn::is_syllable(vn::core(w)) || vn::is_number(vn::core(w)));
        if eye == mine {
            c.caught = false;
            c.doubt = if backed || other.is_none() {
                (c.sure < 0.5) as u8
            } else if c.text == c.first {
                1
            } else if c.is_plain_d() {
                // Bộ soi cũng hay nhầm d thành đ, nên ở đây nó không phải là bằng chứng.
                1
            } else if vn::bare(&plain(&c.text)) == vn::bare(&mine) {
                // Hai mô hình cùng thấy một dấu thì tin hơn bộ đọc phụ.
                c.text = c.first.clone();
                1
            } else {
                2
            };
        } else if other.as_ref() == Some(&eye) {
            // Hai bên soi độc lập cùng ra một từ khác. Riêng chữ in hoa thì cả hai hay cùng nhầm dấu.
            // Dấu trên chữ in hoa thì cả hai bên soi đều kém, nên chỉ báo chứ không sửa.
            // Còn khi hai bên chỉ thấy một khúc của từ ("MI" của "MINH") thì chữ bị che dở: giữ từ đầy đủ và báo.
            let cut = eye.chars().count() < mine.chars().count() && (mine.starts_with(&eye) || mine.ends_with(&eye));
            let weak = cut || caps(&c.first) && vn::bare(&eye) == vn::bare(&mine);
            if !weak && (c.sure < GUESS || clear) {
                c.take(w);
                c.doubt = 1;
                c.caught = true;
            } else {
                c.text = c.first.clone();
                c.doubt = 2;
                c.caught = false;
            }
        } else if backed {
            c.doubt = if c.sure < GUESS || (clear && !caps(&c.first)) { 2 } else { 1 };
        } else {
            c.doubt = 2;
            c.caught = false;
        }
    }
    // Cả cụm từ bị viết lại ("Điểm đục" thành "Đặc điểm"): vài từ liền nhau đều thiếu chắc chắn, hai đầu thì khớp.
    let solid: Vec<usize> = (0..cells.len()).filter(|&i| !plain(&cells[i].first).is_empty()).collect();
    let mut a = 0;
    while a < solid.len() {
        let n = solid[a..].iter().take_while(|&&i| cells[i].sure < SHAKY).count();
        if (2..=4).contains(&n) && a + n < solid.len() {
            let ends = (if a == 0 { None } else { m.hit[solid[a - 1]] }, m.hit[solid[a + n]]);
            let from = ends.0.map_or(0, |p| p + 1);
            if let (true, Some(to)) = (a == 0 || ends.0.is_some(), ends.1) {
                let theirs: Vec<usize> = (from..to).collect();
                let differs = theirs.len() == n && theirs.iter().zip(&solid[a..]).filter(|(j, i)| m.theirs[**j] != plain(&cells[**i].text)).count() > 1;
                if differs && theirs.iter().all(|&j| sure[m.parts[j].0][m.parts[j].1] >= CLEAR) {
                    for (&j, &i) in theirs.iter().zip(&solid[a..]) {
                        cells[i].eye = Some((m.parts[j].2.to_string(), 1.0));
                        cells[i].take(m.parts[j].2);
                    }
                }
            }
        }
        a += n.max(1);
    }
}

/// Bỏ dấu câu hai đầu, viết thường, chỉ số nhỏ về chữ số thường.
fn plain(w: &str) -> String {
    let down = |c: char| "₀₁₂₃₄₅₆₇₈₉".chars().position(|x| x == c).or("⁰¹²³⁴⁵⁶⁷⁸⁹".chars().position(|x| x == c)).map_or(c, |i| (b'0' + i as u8) as char);
    let s: String = w.chars().map(down).flat_map(char::to_lowercase).collect();
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn distance(a: &[char], b: &[char]) -> usize {
    let mut p: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut last = i;
        p[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let up = p[j + 1];
            p[j + 1] = (up + 1).min(p[j] + 1).min(last + (x != y) as usize);
            last = up;
        }
    }
    p[b.len()]
}

/// Bắt cặp từng từ của hai dãy theo thứ tự đọc.
fn pair(a: &[String], b: &[String]) -> Vec<Option<usize>> {
    let (n, m) = (a.len(), b.len());
    let ca: Vec<Vec<char>> = a.iter().map(|w| w.chars().collect()).collect();
    let cb: Vec<Vec<char>> = b.iter().map(|w| w.chars().collect()).collect();
    let mut memo: HashMap<(&str, &str), f32> = HashMap::new();
    let mut cost = |i: usize, j: usize| -> f32 {
        if a[i] == b[j] {
            return 0.0;
        }
        let (x, y) = (&ca[i], &cb[j]);
        let long = x.len().max(y.len()).max(1);
        // Dài ngắn quá khác nhau thì khỏi so.
        if x.len().abs_diff(y.len()) * 2 > long {
            return 1.9;
        }
        *memo.entry((&a[i], &b[j])).or_insert_with(|| 0.2 + 1.6 * distance(x, y) as f32 / long as f32)
    };
    let mut d = vec![0.0f32; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for j in 1..=m {
        d[at(0, j)] = j as f32 * 0.9;
    }
    for i in 1..=n {
        d[at(i, 0)] = i as f32 * 0.9;
        for j in 1..=m {
            d[at(i, j)] = (d[at(i - 1, j - 1)] + cost(i - 1, j - 1)).min(d[at(i - 1, j)] + 0.9).min(d[at(i, j - 1)] + 0.9);
        }
    }
    let mut out = vec![None; n];
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        let here = d[at(i, j)];
        if (here - d[at(i - 1, j - 1)] - cost(i - 1, j - 1)).abs() < 1e-3 {
            i -= 1;
            j -= 1;
            out[i] = Some(j);
        } else if (here - d[at(i - 1, j)] - 0.9).abs() < 1e-3 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    out
}

/// Từng từ của mô hình ứng với từ nào của một bộ đọc khác.
struct Match<'a> {
    /// (dòng, từ trong dòng, chữ)
    parts: Vec<(usize, usize, &'a str)>,
    hit: Vec<Option<usize>>,
    /// Từ nào của bộ đọc kia chưa có ai nhận.
    free: Vec<bool>,
    theirs: Vec<String>,
}

fn locate<'a>(blocks: &[Block], lines: &'a [Vec<Token>], size: (f32, f32)) -> Match<'a> {
    // Một từ của bộ đọc phụ có thể chứa dấu cách ("CHƯƠNG 2.").
    let parts: Vec<(usize, usize, &str)> =
        lines.iter().enumerate().flat_map(|(l, ts)| ts.iter().enumerate().flat_map(move |(t, k)| k.text.split_whitespace().map(move |w| (l, t, w)))).filter(|p| !plain(p.2).is_empty()).collect();
    let words: Vec<(&Word, &Block)> = blocks.iter().flat_map(|b| b.lines.iter().flat_map(move |l| l.words.iter().chain(&l.tail).map(move |w| (w, b)))).collect();
    let theirs: Vec<String> = parts.iter().map(|p| plain(p.2)).collect();
    let solid: Vec<usize> = (0..words.len()).filter(|&i| !plain(&words[i].0.text).is_empty()).collect();
    let mine: Vec<String> = solid.iter().map(|&i| plain(&words[i].0.text)).collect();
    let mut hit: Vec<Option<usize>> = vec![None; words.len()];
    for (k, p) in pair(&mine, &theirs).into_iter().enumerate() {
        // Hai từ chẳng giống nhau chút nào thì chỉ là đứng cạnh nhau tình cờ.
        hit[solid[k]] = p.filter(|&j| {
            let (a, b): (Vec<char>, Vec<char>) = (vn::bare(&mine[k]).chars().collect(), vn::bare(&theirs[j]).chars().collect());
            distance(&a, &b) * 5 <= a.len().max(b.len()) * 3
        });
    }
    // Trang nhiều cột: hai bên đọc theo thứ tự khác nhau, nên cặp nào nằm ngoài khối của mình thì bỏ rồi tìm lại
    // theo vị trí. Khối nào quá nửa số cặp nằm ngoài thì chính khung của khối mới sai.
    let inside = |i: usize, j: usize| {
        let (b, t) = (words[i].1.bbox, &lines[parts[j].0][parts[j].1]);
        let (x, y) = ((t.x0 + t.x1) * 0.5 / size.0, (t.y0 + t.y1) * 0.5 / size.1);
        x > b[0] - 0.03 && x < b[2] + 0.03 && y > b[1] - 0.03 && y < b[3] + 0.03
    };
    let mut from = 0;
    for b in blocks {
        let n: usize = b.lines.iter().map(|l| l.words.len() + l.tail.len()).sum();
        let all: Vec<usize> = (from..from + n).filter(|&i| hit[i].is_some()).collect();
        let out: Vec<usize> = all.iter().copied().filter(|&i| !inside(i, hit[i].unwrap())).collect();
        if out.len() * 2 < all.len() {
            out.iter().for_each(|&i| hit[i] = None);
        }
        from += n;
    }
    let mut free: Vec<bool> = vec![true; parts.len()];
    hit.iter().flatten().for_each(|&j| free[j] = false);
    for (n, &i) in solid.iter().enumerate() {
        if hit[i].is_some() {
            continue;
        }
        if let Some(j) = (0..parts.len()).find(|&j| free[j] && theirs[j] == mine[n] && inside(i, j)) {
            free[j] = false;
            hit[i] = Some(j);
        }
    }
    Match { parts, hit, free, theirs }
}

fn words_of(blocks: &[Block]) -> impl Iterator<Item = &Word> {
    blocks.iter().flat_map(|b| b.lines.iter().flat_map(|l| l.words.iter().chain(&l.tail)))
}

/// Đặt từng từ của mô hình lên trang nhờ bộ đọc phụ, và quyết ngay những chỗ mô hình đang đoán.
/// Trả về các từ theo thứ tự đọc, kèm những đoạn bộ đọc phụ thấy mà mô hình bỏ qua.
/// `raw` là kết quả của bộ đọc phụ trước khi soi dấu.
pub fn attach(blocks: &[Block], lines: &[Vec<Token>], raw: &[Vec<Token>], size: (f32, f32)) -> (Vec<Cell>, Vec<String>) {
    let Match { parts, hit, free, theirs } = locate(blocks, lines, size);
    let good = |j: usize| {
        let (l, t, w) = parts[j];
        let c = vn::core(w);
        vn::is_syllable(c) || vn::is_number(c) || lines[l][t].doubt == 0
    };
    let mut cells: Vec<Cell> = Vec::new();
    for (i, w) in words_of(blocks).enumerate() {
        let mut c = Cell { text: w.text.clone(), first: w.text.clone(), sure: w.sure, doubt: 0, at: None, other: None, firm: false, eye: None, caught: false };
        if plain(&w.text).is_empty() {
            cells.push(c);
            continue;
        }
        match hit[i] {
            None => c.doubt = if w.sure > 0.97 { 1 } else { 2 },
            Some(j) => {
                let (l, t, other) = parts[j];
                c.at = Some((l, t));
                if plain(other) != plain(&w.text) {
                    c.other = Some(other.to_string());
                    let (a, b) = (vn::core(&w.text), vn::core(other));
                    // Bộ đọc phụ mà phải nhờ soi dấu mới ra từ này thì ý kiến của nó về dấu không đủ nặng.
                    let firm = raw[l][t].text == lines[l][t].text || vn::bare(a) != vn::bare(b);
                    // Mô hình hay đổi "diện", "dược" thành "điện", "được" vì hai từ này quen hơn. Bộ đọc phụ thấy chữ d
                    // không gạch thì đúng (thử trên ảnh thật: 26 trên 26 lần).
                    let plain_d = a.to_lowercase().replace('đ', "d") == b.to_lowercase() && b.to_lowercase().contains('d');
                    c.firm = firm && good(j) && lines[l][t].doubt < 2 && !a.is_empty() && !b.is_empty();
                    // Chỉ khác nhau ở dấu thì bộ đọc phụ phải thật chắc: dấu là chỗ nó yếu.
                    let marks_only = vn::bare(a) == vn::bare(b);
                    if c.firm && (plain_d || w.sure < GUESS && (!marks_only || lines[l][t].doubt == 0 || w.sure < 0.52)) {
                        c.take_other();
                        c.caught = w.sure < GUESS;
                    } else {
                        // Cả bộ đọc phụ cũng không chắc thì không đủ để nghi một từ mô hình rất chắc.
                        c.doubt = if (good(j) && lines[l][t].doubt < 2) || w.sure < 0.9 { 2 } else { 1 };
                    }
                }
            }
        }
        cells.push(c);
    }
    // Vài từ liền nhau, đọc rõ, mà mô hình không có: có thể nó bỏ sót cả dòng.
    let mut lost = Vec::new();
    let mut run: Vec<&str> = Vec::new();
    for j in 0..=parts.len() {
        if j < parts.len() && free[j] && good(j) && lines[parts[j].0][parts[j].1].doubt < 2 && theirs[j].chars().count() > 1 {
            run.push(parts[j].2);
            continue;
        }
        if run.len() >= 4 {
            lost.push(run.join(" "));
        }
        run.clear();
    }
    (cells, lost)
}

/// Chữ in hoa toàn bộ.
fn caps(w: &str) -> bool {
    let letters = || w.chars().filter(|c| c.is_alphabetic());
    letters().count() > 1 && letters().all(char::is_uppercase)
}

/// Viết hoa `w` giống kiểu của `like`.
fn same_case(w: &str, like: &str) -> String {
    if caps(like) { w.to_uppercase() } else { w.to_string() }
}

/// Bản sao các dòng của bộ đọc phụ nhưng mang chữ của kết quả ghép, để soi dấu trên ảnh.
pub fn mirror(cells: &[Cell], lines: &[Vec<Token>]) -> Vec<Vec<Token>> {
    let mut out = lines.to_vec();
    let mut used: HashMap<(usize, usize), usize> = HashMap::new();
    cells.iter().filter_map(|c| c.at).for_each(|a| *used.entry(a).or_default() += 1);
    out.iter_mut().flatten().for_each(|t| t.glyphs.clear());
    for c in cells {
        if let Some(a) = c.at.filter(|a| used[a] == 1) {
            let t = &mut out[a.0][a.1];
            t.text = c.text.clone();
            t.doubt = 0;
        }
    }
    out
}

/// Nhận kết quả soi dấu về. Chữ d hay đ thì ảnh phân xử được chắc chắn nên sửa luôn. Dấu mũ và dấu thanh thì mô hình
/// mạnh đọc đúng hơn phép đo (thử trên ảnh thật: đo khác mô hình 10 lần, sai cả 10), nên chỉ báo để xem lại.
pub fn settle(cells: &mut [Cell], checked: &[Vec<Token>], lines: &[Vec<Token>]) -> Vec<(String, String)> {
    let mut changed = Vec::new();
    for c in cells {
        let Some((l, t)) = c.at else { continue };
        let k = &checked[l][t];
        if lines[l][t].text.split_whitespace().count() > 1 {
            continue;
        }
        let seen = !k.glyphs.is_empty();
        // Hai bộ đọc độc lập cùng ra một từ thì phép đo dấu có thấy lạ cũng chỉ đáng gạch chân.
        let backed = c.other.is_none() || c.other.as_ref().is_some_and(|o| plain(o) == plain(&c.text));
        let eyed = c.eye.as_ref().map(|e| plain(&e.0) == plain(&c.text));
        let odd = match (backed, eyed) {
            // Cả ba cùng đọc ra một từ.
            (true, Some(true)) => 0,
            (true, None) if c.sure >= GUESS => 1,
            (true, Some(false)) | (false, Some(true)) => 1,
            _ => 2,
        };
        if seen && k.text != c.text {
            let same_d = |s: &str| s.to_lowercase().replace('đ', "d");
            if same_d(&k.text) == same_d(&c.text) {
                c.text = k.text.clone();
                c.doubt = c.doubt.max(1);
            } else {
                c.doubt = c.doubt.max(odd);
            }
        } else if seen {
            let marks_only = c.other.as_ref().is_none_or(|o| vn::bare(&plain(o)) == vn::bare(&plain(&c.text)));
            // Hai bộ đọc chỉ khác nhau ở dấu, mà ảnh đã phân xử rõ, thì hết nghi.
            c.doubt = if k.doubt == 2 { c.doubt.max(odd) } else if marks_only { c.doubt.min(1) } else { c.doubt };
        }
        if plain(&c.text) != plain(&c.first) {
            changed.push((vn::core(&c.first).to_string(), vn::core(&c.text).to_string()));
        }
    }
    changed
}

/// Dựng các đoạn văn từ khối chữ của mô hình.
/// Mép trái, mép phải của khối chữ, đo từ từng dòng bộ đọc phụ thấy; trang chụp xéo thì mép cũng xéo theo.
struct Edges {
    left: (f32, f32),
    right: (f32, f32),
    letter: f32,
    rows: Vec<Option<(f32, f32, f32)>>,
}

impl Edges {
    fn new(lines: &[Vec<Token>], letter: f32) -> Option<Edges> {
        // Bỏ những dòng chỉ có rác ở mép giấy.
        let real = |t: &&Token| t.doubt < 2 || vn::is_syllable(vn::core(&t.text));
        let rows: Vec<Option<(f32, f32, f32)>> = lines
            .iter()
            .map(|l| {
                let v: Vec<&Token> = l.iter().filter(real).collect();
                let (a, b) = (v.first()?, v.last()?);
                Some((a.x0, b.x1, v.iter().map(|t| (t.y0 + t.y1) * 0.5).sum::<f32>() / v.len() as f32))
            })
            .collect();
        let known: Vec<(f32, f32, f32)> = rows.iter().flatten().copied().collect();
        (known.len() >= 5).then(|| Edges {
            left: layout::margin(&known.iter().map(|r| (r.0, r.2)).collect::<Vec<_>>(), letter, true),
            right: layout::margin(&known.iter().map(|r| (r.1, r.2)).collect::<Vec<_>>(), letter, false),
            letter,
            rows,
        })
    }

    /// Canh lề của một đoạn gồm các dòng `on`.
    fn align(&self, on: &[usize]) -> Option<Align> {
        let gaps: Vec<(f32, f32)> = on.iter().filter_map(|&l| self.rows[l]).map(|r| (r.0 - self.left.0 - self.left.1 * r.2, self.right.0 + self.right.1 * r.2 - r.1)).collect();
        let (first, n) = (*gaps.first()?, gaps.len());
        let l = self.letter;
        let mid = gaps.iter().filter(|(a, b)| *a > 0.4 * l && *b > 0.4 * l && (a - b).abs() < 0.3 * (a + b) + 0.8 * l).count();
        let y = self.rows[on[0]].map_or(0.0, |r| r.2);
        let width = self.right.0 - self.left.0 + (self.right.1 - self.left.1) * y;
        Some(if mid * 2 > n && first.0 > 0.8 * l {
            Align::Center
        } else if first.0 > 0.4 * width && first.1 < 0.35 * first.0 {
            Align::Right
        } else {
            Align::Left
        })
    }
}

pub fn paras(blocks: &[Block], cells: &[Cell], lines: &[Vec<Token>], size: (f32, f32), letter: f32, keep_lines: bool) -> Vec<Para> {
    let edges = Edges::new(lines, letter);
    let body: Vec<&Block> = blocks.iter().filter(|b| b.bbox[2] - b.bbox[0] > 0.35).collect();
    let edge = |f: fn(&Block) -> f32, m: fn(f32, f32) -> f32, d: f32| body.iter().map(|b| f(b)).reduce(m).unwrap_or(d);
    let (left, right) = (edge(|b| b.bbox[0], f32::min, 0.1), edge(|b| b.bbox[2], f32::max, 0.9));
    let width = (right - left).max(0.2);
    let mut it = cells.iter();
    let mut out: Vec<Para> = Vec::new();
    for b in blocks {
        let toc = b.lines.iter().any(|l| !l.tail.is_empty());
        let count = b.lines.len() as f32;
        for (n, l) in b.lines.iter().enumerate() {
            let words: Vec<&Cell> = it.by_ref().take(l.words.len()).collect();
            let tail: Vec<&Cell> = it.by_ref().take(l.tail.len()).collect();
            let mut text = String::new();
            let mut row = None;
            for c in &words {
                let here = c.at.map(|a| a.0);
                if !text.is_empty() {
                    text.push(if keep_lines && !toc && here.is_some() && row.is_some() && here != row { '\n' } else { ' ' });
                }
                row = here.or(row);
                text.push_str(&c.text);
            }
            if !tail.is_empty() {
                text.push('\t');
                text.push_str(&tail.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join(" "));
            }
            let doubts: Vec<(String, u8)> = words.iter().chain(&tail).filter(|c| c.doubt > 0).map(|c| (c.text.clone(), c.doubt)).collect();
            let spots: Vec<&Token> = words.iter().chain(&tail).filter_map(|c| c.at).map(|(l, t)| &lines[l][t]).collect();
            // Chỗ của đoạn trên trang: theo từng từ nếu biết, không thì chia đều khối.
            let span = if spots.len() * 2 >= words.len().max(1) {
                (spots.iter().map(|t| t.y0).fold(f32::MAX, f32::min) / size.1, spots.iter().map(|t| t.y1).fold(0.0, f32::max) / size.1)
            } else {
                let h = (b.bbox[3] - b.bbox[1]) / count;
                (b.bbox[1] + h * n as f32, b.bbox[1] + h * (n + 1) as f32)
            };
            if let (true, Some(p)) = (l.soft, out.last_mut()) {
                p.text.push('\n');
                p.text.push_str(&text);
                p.doubts.extend(doubts);
                p.span.1 = p.span.1.max(span.1);
                continue;
            }
            let (gl, gr) = ((b.bbox[0] - left) / width, (right - b.bbox[2]) / width);
            let mut on: Vec<usize> = words.iter().filter_map(|c| c.at).map(|a| a.0).collect();
            on.dedup();
            let measured = edges.as_ref().and_then(|e| e.align(&on));
            let align = l.align.unwrap_or(if toc {
                Align::Left
            } else if let Some(a) = measured {
                a
            } else if gl > 0.06 && gr > 0.06 && (gl - gr).abs() < 0.35 * (gl + gr) + 0.03 {
                Align::Center
            } else if gl > 0.4 && gr < 0.35 * gl {
                Align::Right
            } else {
                Align::Left
            });
            let indent = if align != Align::Left {
                0.0
            } else if toc {
                spots.first().map_or(0.0, |t| ((t.x0 / size.0 - b.bbox[0]) / width).clamp(0.0, 0.3))
            } else {
                gl.clamp(0.0, 0.5)
            };
            // Trang chụp xéo làm lề trôi đi một chút, đó không phải thụt lề.
            let indent = if indent > 0.03 && !toc { indent } else if toc && indent > 0.015 { indent } else { 0.0 };
            out.push(Para { text, align, bold: l.bold, indent, span, doubts });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markup;

    fn attach1(b: &[Block], lines: &[Vec<Token>]) -> (Vec<Cell>, Vec<String>) {
        attach(b, lines, lines, (1000.0, 1000.0))
    }

    fn page(words: &[(&str, f32)]) -> Vec<Block> {
        let l: Vec<(char, f32)> = words.iter().flat_map(|(w, p)| w.chars().map(move |c| (c, *p)).chain([(' ', 1.0)])).collect();
        markup::parse(&l)
    }

    fn line(y: f32, t: &str) -> Vec<Token> {
        t.split(' ').enumerate().map(|(i, w)| Token { text: w.into(), doubt: 0, x0: i as f32 * 100.0, y0: y, x1: i as f32 * 100.0 + 80.0, y1: y + 20.0, glyphs: Vec::new() }).collect()
    }

    #[test]
    fn a_guess_loses_to_what_is_on_paper() {
        let b = page(&[("ở", 1.0), ("điểm", 1.0), ("đặc.", 0.4), ("Dung", 1.0), ("dịch", 1.0)]);
        let (c, _) = attach1(&b, &[line(0.0, "ở điểm đục Dung dịch")]);
        assert_eq!(c.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["ở", "điểm", "đục.", "Dung", "dịch"]);
        assert_eq!(c.iter().map(|c| c.doubt).collect::<Vec<_>>(), [0, 0, 2, 0, 0]);
    }

    #[test]
    fn a_sure_word_stays_but_is_reported_when_the_other_reader_disagrees() {
        let b = page(&[("tan", 1.0), ("trong", 1.0), ("nước", 0.99), ("cất", 1.0)]);
        let (c, _) = attach1(&b, &[line(0.0, "tan trong nưởc cất")]);
        assert_eq!((c[2].text.as_str(), c[2].doubt, c[2].other.as_deref()), ("nước", 2, Some("nưởc")));
        let (c, _) = attach1(&b, &[line(0.0, "tan trong nuo~e cất").into_iter().map(|t| Token { doubt: 2, ..t }).collect()]);
        assert_eq!((c[2].text.as_str(), c[2].doubt), ("nước", 1));
    }

    #[test]
    fn a_confusion_caught_once_is_fixed_everywhere() {
        let b = page(&[("Bảo", 0.4), ("chế", 1.0), ("viên", 1.0), ("bảo", 1.0), ("chế", 1.0), ("để", 1.0), ("tan", 1.0)]);
        let (mut c, _) = attach1(&b, &[line(0.0, "Bào chế viên bào chế đề tan")]);
        assert_eq!(c[3].text, "bảo");
        spread(&mut [&mut c]);
        assert_eq!(c.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["Bào", "chế", "viên", "bào", "chế", "để", "tan"]);
    }

    #[test]
    fn an_uncrossed_d_is_believed() {
        let b = page(&[("chất", 1.0), ("điện", 1.0), ("hoạt", 1.0), ("dịch", 1.0)]);
        let (c, _) = attach1(&b, &[line(0.0, "chất diện hoạt địch")]);
        assert_eq!(c.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["chất", "diện", "hoạt", "dịch"]);
    }

    /// Chandra đọc `mine`, bộ đọc phụ đọc `theirs`, bộ soi đọc `eyes`.
    fn vote3(mine: &[(&str, f32)], theirs: &str, eyes: &str) -> Vec<(String, u8)> {
        let b = page(mine);
        let l = [line(0.0, theirs)];
        let (mut c, _) = attach1(&b, &l);
        let e = [line(0.0, eyes)];
        confer(&mut c, &b, &e, &[vec![0.97; e[0].len()]], (1000.0, 1000.0));
        spread(&mut [&mut c]);
        c.into_iter().map(|c| (c.text, c.doubt)).collect()
    }

    #[test]
    fn two_independent_readers_outvote_the_model() {
        let t = |v: Vec<(String, u8)>| v.into_iter().map(|c| c.0).collect::<Vec<_>>().join(" ");
        // Mô hình rất tự tin nhưng hai bộ kia cùng thấy khác.
        assert_eq!(t(vote3(&[("tan", 1.0), ("bảo", 1.0), ("chế", 1.0)], "tan bào chế", "tan bào chế")), "tan bào chế");
        // Bắt được một lần thì chỗ chỉ có một bên thấy khác cũng được sửa.
        assert_eq!(t(vote3(&[("bảo", 1.0), ("chế", 1.0), ("viên", 1.0), ("bảo", 1.0), ("chế", 1.0)], "bào chế viên bảo chế", "bào chế viên bào chế")), "bào chế viên bào chế");
        // Chữ in hoa: hai bộ kia hay cùng nhầm dấu, nên giữ chữ của mô hình và báo.
        let v = vote3(&[("CHỮ", 1.0), ("VIẾT", 0.99), ("TẮT", 1.0)], "CHỮ VIỆT TẮT", "CHỮ VIỆT TẮT");
        assert_eq!(v[1], ("VIẾT".to_string(), 2));
        // Chữ bị che một nửa.
        let v = vote3(&[("HỒ", 1.0), ("CHÍ", 1.0), ("MINH", 0.9)], "HỒ CHÍ MI", "HỒ CHÍ MI");
        assert_eq!(v[2], ("MINH".to_string(), 2));
    }

    #[test]
    fn agreement_clears_doubt_and_a_lone_objection_only_underlines() {
        let v = vote3(&[("cải", 1.0), ("thiện", 1.0), ("độ", 1.0), ("tan", 1.0)], "cài thiện độ tan", "cải thiện độ tan");
        assert_eq!(v.iter().map(|c| c.1).collect::<Vec<_>>(), [1, 0, 0, 0]);
        assert_eq!(v[0].0, "cải");
    }

    #[test]
    fn a_rewritten_phrase_is_put_back() {
        let v = vote3(&[("4.4.", 1.0), ("Đặc", 0.47), ("điểm", 0.5), ("của", 1.0), ("các", 1.0)], "4.4. Điềm đục của các", "4.4. Điểm đục của các");
        assert_eq!(v.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["4.4.", "Điểm", "đục", "của", "các"]);
        assert_eq!((v[1].1, v[2].1), (2, 2));
    }

    #[test]
    fn a_skipped_line_is_noticed() {
        let b = page(&[("dòng", 1.0), ("một", 1.0), ("dòng", 1.0), ("ba", 1.0)]);
        let lines = [line(0.0, "dòng một"), line(30.0, "câu này mô hình bỏ sót"), line(60.0, "dòng ba")];
        let (c, lost) = attach1(&b, &lines);
        assert_eq!(lost, ["câu này mô hình bỏ sót"]);
        assert_eq!(c.iter().map(|c| c.at.unwrap().0).collect::<Vec<_>>(), [0, 0, 2, 2]);
    }

    #[test]
    fn columns_read_in_another_order_still_match() {
        let l = |s: &str| s.chars().map(|c| (c, 1.0)).collect::<Vec<_>>();
        let b = markup::parse(&l("<div data-bbox=\"0 0 180 100\" data-label=\"Text\"><p>trái trên trái dưới</p></div><div data-bbox=\"200 0 400 100\" data-label=\"Text\"><p>phải trên phải dưới</p></div>"));
        let lines = [line(0.0, "trái trên phải trên"), line(50.0, "trái dưới phải dưới")];
        let (c, _) = attach1(&b, &lines);
        assert!(c.iter().all(|c| c.at.is_some() && c.doubt == 0), "{c:?}");
    }

    #[test]
    fn paragraphs_carry_position_alignment_and_page_numbers() {
        let l = |s: &str| s.chars().map(|c| (c, 1.0)).collect::<Vec<_>>();
        let b = markup::parse(&l("<div data-bbox=\"400 10 600 40\" data-label=\"Section-Header\"><h2>MỤC LỤC</h2></div><div data-bbox=\"100 50 900 200\" data-label=\"Table-Of-Contents\"><table><tr><td>Mở đầu</td><td>5</td></tr></table></div><div data-bbox=\"600 300 900 330\" data-label=\"Text\"><p>Ký tên</p></div>"));
        let lines = [line(10.0, "MỤC LỤC"), line(60.0, "Mở đầu 5"), line(300.0, "Ký tên")];
        let (c, _) = attach1(&b, &lines);
        let p = paras(&b, &c, &lines, (1000.0, 1000.0), 20.0, false);
        assert_eq!(p.iter().map(|p| (p.text.as_str(), p.align)).collect::<Vec<_>>(), [("MỤC LỤC", Align::Center), ("Mở đầu\t5", Align::Left), ("Ký tên", Align::Right)]);
        assert_eq!(p[1].span, (0.06, 0.08));
        assert!(p[0].bold);
    }
}
