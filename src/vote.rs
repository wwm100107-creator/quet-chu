//! Gộp nhiều lần đọc cùng một trang thành một kết quả bằng cách bỏ phiếu từng từ.
//!
//! App chỉ chọn trong những gì bộ đọc chữ đã thật sự đọc ra, không tự nghĩ thêm từ mới.
use crate::ocr::{Glyph, Word, mean_conf};
use crate::vn;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct Token {
    pub text: String,
    /// 0 = chắc, 1 = các lần đọc chưa thống nhất, 2 = nhiều khả năng sai.
    pub doubt: u8,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    /// Chỗ của từng chữ cái, theo đúng thứ tự trong `text`; rỗng nếu không biết.
    pub glyphs: Vec<Glyph>,
}

/// Lỗi thuần hình dạng mà bộ đọc hay mắc, sửa được chắc chắn nhờ ngữ cảnh trong chính từ đó.
pub fn fix_shapes(t: &str) -> String {
    let mut s = t.replace("°/o", "%").replace("°/0", "%").replace("0/o", "%").replace(['¡'], "i");
    let ch: Vec<char> = s.chars().collect();
    let letters = ch.iter().filter(|c| c.is_alphabetic()).count();
    if ch.contains(&'1') && letters >= 2 {
        // "g1iclazid", "methy1": số 1 kẹp giữa chữ thường là chữ l.
        s = ch
            .iter()
            .enumerate()
            .map(|(i, &c)| {
                let l = i > 0 && ch[i - 1].is_lowercase();
                let r = i + 1 < ch.len() && ch[i + 1].is_lowercase();
                let r_end = i + 1 >= ch.len() || !ch[i + 1].is_alphanumeric();
                if c == '1' && ((l && r) || (l && r_end) || (i == 0 && r)) { 'l' } else { c }
            })
            .collect();
    }
    s
}

fn key(s: &str) -> String {
    s.replace(['—', '–'], "-").replace(['’', '‘'], "'").replace(['“', '”'], "\"")
}

/// 0..1: chuỗi này trông giống chữ thật tới mức nào.
fn plausible(text: &str, lex: &HashMap<String, f32>) -> f32 {
    let (mut s, mut n) = (0.0, 0.0);
    for w in text.split(' ') {
        let c = vn::core(w);
        let len = c.chars().count().max(1) as f32;
        let junk = w.chars().filter(|c| !c.is_alphanumeric() && !".,;:()[]%/+-–—\"'“”?!&".contains(*c)).count() as f32;
        let base = if c.is_empty() {
            if ["-", "–", "—"].contains(&w) { 0.8 } else { 0.0 }
        } else if vn::is_number(c) {
            0.9
        } else if vn::is_syllable(c) {
            1.0
        } else {
            let mixed = c.chars().any(|c| c.is_ascii_digit()) && c.chars().any(|c| c.is_lowercase());
            let case_mix = c.chars().skip(1).any(char::is_uppercase) && c.chars().any(char::is_lowercase) && !c.contains('-');
            if mixed { 0.1 } else if case_mix { 0.4 } else { 0.55 }
        };
        let seen = lex.get(&c.to_lowercase()).copied().unwrap_or(0.0);
        let v = (f32::max(base, (0.55 + 0.15 * seen).min(1.0) * if base > 0.2 { 1.0 } else { 0.0 }) - 0.4 * junk).max(0.0);
        s += v * len;
        n += len;
    }
    if n == 0.0 { 0.0 } else { s / n }
}

/// Từ nào được đọc giống nhau ở nhiều lần, nhiều nơi trong tài liệu thì đáng tin.
pub fn lexicon<'a>(reads: impl Iterator<Item = &'a Vec<Word>>) -> HashMap<String, f32> {
    let mut m: HashMap<String, f32> = HashMap::new();
    for r in reads {
        for w in r {
            let t = fix_shapes(&w.text);
            let c = vn::core(&t);
            if c.chars().count() >= 3 && c.chars().all(char::is_alphabetic) && w.conf > 70.0 {
                *m.entry(c.to_lowercase()).or_default() += 0.5 * (w.conf - 60.0) / 40.0;
            }
        }
    }
    m
}

struct Piece {
    read: usize,
    w: Word,
}

/// Trả về các dòng, mỗi dòng là các từ theo thứ tự trái sang phải.
pub fn merge(reads: &[Vec<Word>], letter: f32, lex: &HashMap<String, f32>) -> Vec<Vec<Token>> {
    let Some(base) = (0..reads.len()).max_by(|&a, &b| {
        let q = |i: usize| mean_conf(&reads[i]) * (reads[i].len() as f32).sqrt();
        q(a).total_cmp(&q(b))
    }) else {
        return Vec::new();
    };
    // Dòng dựng từ hộp chữ của mọi lần đọc, theo tung độ.
    let mut lines = rows(&reads[base], letter);
    let mut bins: Vec<Vec<Piece>> = lines.iter().map(|_| Vec::new()).collect();
    for (r, ws) in reads.iter().enumerate() {
        for w in ws {
            let c = (w.y0 + w.y1) * 0.5;
            let hit = (0..lines.len()).min_by(|&a, &b| (lines[a].at(w) - c).abs().total_cmp(&(lines[b].at(w) - c).abs()));
            match hit {
                Some(k) if (lines[k].at(w) - c).abs() < 0.85 * letter => bins[k].push(Piece { read: r, w: w.clone() }),
                _ if w.conf > 60.0 && w.text.chars().any(char::is_alphanumeric) => {
                    lines.push(Row { pts: vec![((w.x0 + w.x1) * 0.5, c)] });
                    bins.push(vec![Piece { read: r, w: w.clone() }]);
                }
                _ => {}
            }
        }
    }
    let mut out: Vec<(f32, Vec<Token>)> = Vec::new();
    for mut ps in bins {
        ps.sort_by(|a, b| a.w.x0.total_cmp(&b.w.x0));
        let mut toks = Vec::new();
        let mut i = 0;
        while i < ps.len() {
            // Gom các mảnh chồng lên nhau theo chiều ngang.
            let (mut j, mut end) = (i + 1, ps[i].w.x1);
            while j < ps.len() {
                let w = &ps[j].w;
                let ov = end.min(w.x1) - w.x0;
                if ov > 0.35 * (w.x1 - w.x0).min(letter * 1.5) {
                    end = end.max(w.x1);
                    j += 1;
                } else {
                    break;
                }
            }
            choose(&ps[i..j], reads.len(), lex, &mut toks);
            i = j;
        }
        context_fixes(&mut toks);
        if !toks.is_empty() {
            let y = toks.iter().map(|t: &Token| (t.y0 + t.y1) * 0.5).sum::<f32>() / toks.len() as f32;
            out.push((y, toks));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|l| l.1).collect()
}

/// Sửa các nhầm lẫn hình dạng mà phải nhìn từ bên cạnh mới biết: "30 mì" -> "30 ml", "l%" -> "1%".
fn context_fixes(t: &mut [Token]) {
    const UNITS: [&str; 9] = ["g", "mg", "kg", "ml", "l", "cm", "mm", "m", "%"];
    for i in 0..t.len() {
        let prev_num = i > 0 && vn::core(&t[i - 1].text).ends_with(|c: char| c.is_ascii_digit());
        let next_unit = t.get(i + 1).is_some_and(|n| UNITS.contains(&vn::core(&n.text)) && n.text != "l");
        let first = i == 0 || t[i - 1].text.ends_with(['.', '!', '?']);
        let c = vn::core(&t[i].text).to_string();
        let new = match c.as_str() {
            "mì" | "m1" | "mỉ" | "mí" | "mI" if prev_num => "ml",
            "l" | "I" if t[i].text.contains('%') || next_unit => "1",
            "ln" | "1n" | "ìn" if first => "In",
            _ => continue,
        };
        t[i].text = t[i].text.replacen(&c, new, 1);
        t[i].glyphs.clear();
        t[i].doubt = t[i].doubt.max(1);
    }
}

struct Row {
    /// Tâm các từ, để dòng hơi nghiêng vẫn theo được.
    pts: Vec<(f32, f32)>,
}

impl Row {
    fn at(&self, w: &Word) -> f32 {
        let x = (w.x0 + w.x1) * 0.5;
        let near = self.pts.iter().min_by(|a, b| (a.0 - x).abs().total_cmp(&(b.0 - x).abs()));
        near.map_or(f32::MAX / 4.0, |p| p.1)
    }
}

fn rows(ws: &[Word], letter: f32) -> Vec<Row> {
    let mut v: Vec<&Word> = ws.iter().filter(|w| w.text.chars().any(char::is_alphanumeric)).collect();
    v.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    let mut rows: Vec<Row> = Vec::new();
    for w in v {
        let c = (w.y0 + w.y1) * 0.5;
        let last = |r: &Row| r.pts[r.pts.len() - 1].1;
        let hit = (0..rows.len()).min_by(|&a, &b| (last(&rows[a]) - c).abs().total_cmp(&(last(&rows[b]) - c).abs()));
        match hit {
            Some(k) if (last(&rows[k]) - c).abs() < 0.8 * letter => rows[k].pts.push(((w.x0 + w.x1) * 0.5, c)),
            _ => rows.push(Row { pts: vec![((w.x0 + w.x1) * 0.5, c)] }),
        }
    }
    rows
}

fn choose(ps: &[Piece], n: usize, lex: &HashMap<String, f32>, out: &mut Vec<Token>) {
    let mut cands: Vec<(Vec<&Word>, String, f32)> = Vec::new();
    for r in 0..n {
        let ws: Vec<&Word> = ps.iter().filter(|p| p.read == r).map(|p| &p.w).collect();
        if ws.is_empty() {
            continue;
        }
        let text = ws.iter().map(|w| fix_shapes(&w.text)).collect::<Vec<_>>().join(" ");
        let (s, c) = ws.iter().fold((0.0, 0.0), |a, w| {
            let l = w.text.chars().count() as f32;
            (a.0 + w.conf * l, a.1 + l)
        });
        cands.push((ws, text, s / c / 100.0));
    }
    let present = cands.len();
    let score = |i: usize| -> (f32, usize) {
        let k = key(&cands[i].1);
        let same: Vec<f32> = cands.iter().filter(|c| key(&c.1) == k).map(|c| c.2).collect();
        (same.iter().sum::<f32>() / n as f32 + 0.9 * plausible(&cands[i].1, lex) + 0.25 * cands[i].2, same.len())
    };
    let Some((best, (_, agree))) = (0..present).map(|i| (i, score(i))).max_by(|a, b| a.1.0.total_cmp(&b.1.0)) else { return };
    let (ws, text, conf) = &cands[best];
    let p = plausible(text, lex);
    let alnum = text.chars().filter(|c| c.is_alphanumeric()).count();
    // Vệt bẩn: chỉ một phần nhỏ số lần đọc thấy gì đó, mà thứ thấy được không ra chữ.
    if (present * 2 <= n && (p < 0.6 || *conf < 0.55)) || (alnum == 0 && !["-", "–", "—"].contains(&text.as_str())) || (p < 0.15 && *conf < 0.75) {
        return;
    }
    let _ = agree;
    // Xét riêng từng từ: từ đứng cạnh chỗ sai không bị vạ lây.
    let words: Vec<Vec<String>> = cands.iter().map(|c| c.1.split(' ').map(key).collect()).collect();
    let doubt_of = |t: &str, conf: f32| -> u8 {
        let k = key(t);
        let same = words.iter().filter(|w| w.contains(&k)).count();
        let p = plausible(t, lex);
        if (same * 2 <= n && p < 0.97) || conf < 0.45 || p < 0.5 || (same == 1 && n > 2) {
            2
        } else if same < n {
            // Từ ngoài tiếng Việt (tên thuốc, tiếng Anh) không tra luật âm tiết được nên khắt khe hơn.
            if p < 0.75 { 2 } else { 1 }
        } else {
            0
        }
    };
    let parts: Vec<&str> = text.split(' ').collect();
    if parts.len() == ws.len() {
        for (w, t) in ws.iter().zip(parts) {
            let n = t.chars().count();
            let glyphs = if w.glyphs.len() == n { t.chars().zip(&w.glyphs).map(|(c, g)| Glyph { c, ..*g }).collect() } else { Vec::new() };
            out.push(Token { text: t.to_string(), doubt: doubt_of(t, w.conf / 100.0), x0: w.x0, y0: w.y0, x1: w.x1, y1: w.y1, glyphs });
        }
    } else {
        let f = |g: fn(&Word) -> f32, m: fn(f32, f32) -> f32| ws.iter().map(|w| g(w)).reduce(m).unwrap_or(0.0);
        out.push(Token { text: text.clone(), doubt: 2, x0: f(|w| w.x0, f32::min), y0: f(|w| w.y0, f32::min), x1: f(|w| w.x1, f32::max), y1: f(|w| w.y1, f32::max), glyphs: Vec::new() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(t: &str, conf: f32, x0: f32, x1: f32) -> Word {
        Word { text: t.into(), conf, x0, y0: 100.0, x1, y1: 130.0, line: (1, 1, 1), glyphs: Vec::new() }
    }

    #[test]
    fn shapes() {
        assert_eq!(fix_shapes("g1iclazid"), "gliclazid");
        assert_eq!(fix_shapes("0,5°/o"), "0,5%");
        assert_eq!(fix_shapes("0,1N"), "0,1N");
        assert_eq!(fix_shapes("m1"), "m1");
        assert_eq!(fix_shapes("2013"), "2013");
    }

    #[test]
    fn majority_beats_one_confident_mistake() {
        let reads = vec![
            vec![w("tueen", 92.0, 10.0, 90.0), w("80,", 90.0, 100.0, 140.0)],
            vec![w("tween", 80.0, 11.0, 90.0), w("80,", 90.0, 100.0, 140.0)],
            vec![w("tw", 60.0, 10.0, 40.0), w("een", 60.0, 45.0, 90.0), w("80,", 90.0, 100.0, 140.0)],
        ];
        let lex = lexicon([vec![w("tween", 90.0, 0.0, 1.0), w("tween", 90.0, 0.0, 1.0)]].iter());
        let l = merge(&reads, 30.0, &lex);
        let t: Vec<_> = l[0].iter().map(|t| t.text.as_str()).collect();
        assert_eq!(t, ["tween", "80,"]);
        assert_eq!((l[0][0].doubt > 0, l[0][1].doubt), (true, 0));
    }

    #[test]
    fn units_and_ones_from_context() {
        let r = vec![vec![w("30", 90.0, 0.0, 30.0), w("mì", 90.0, 40.0, 70.0), w("l%", 90.0, 80.0, 120.0)]];
        let t: Vec<_> = merge(&r, 30.0, &HashMap::new())[0].iter().map(|t| t.text.clone()).collect();
        assert_eq!(t, ["30", "ml", "1%"]);
    }

    #[test]
    fn valid_syllable_wins_a_tie() {
        let reads = vec![vec![w("chắt", 80.0, 0.0, 50.0)], vec![w("chat", 84.0, 0.0, 50.0)]];
        assert_eq!(merge(&reads, 30.0, &HashMap::new())[0][0].text, "chắt");
    }
}
