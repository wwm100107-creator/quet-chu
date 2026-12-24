//! Từ các dòng chữ đã đọc, dựng lại đoạn văn, tiêu đề giữa trang, thụt lề và mục lục có chấm dẫn.
use crate::clean::Leader;
use crate::img::Gray;
use crate::vote::Token;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
pub struct Para {
    /// `\t` là chỗ có dãy chấm dẫn tới số trang; `\n` là xuống dòng giữ nguyên.
    pub text: String,
    pub align: Align,
    pub bold: bool,
    /// Thụt lề trái, tính theo phần của bề rộng dòng chữ (0..1).
    pub indent: f32,
    /// Khoảng dọc của đoạn trên ảnh trang đã nắn (0..1), để tô sáng khi đối chiếu.
    pub span: (f32, f32),
    /// Từ nên xem lại, kèm mức: 2 = nhiều khả năng sai, 1 = các lần đọc chưa thống nhất.
    pub doubts: Vec<(String, u8)>,
}

struct Line<'a> {
    toks: &'a [Token],
    text: String,
    x0: f32,
    x1: f32,
    y: f32,
    leader: bool,
    bold: bool,
}

/// Mép trái hoặc phải của khối chữ, cho phép hơi nghiêng: x = a + b * y.
pub fn margin(pts: &[(f32, f32)], letter: f32, left: bool) -> (f32, f32) {
    let sign = if left { 1.0 } else { -1.0 };
    let ext = |b: f32| pts.iter().map(|p| sign * (p.0 - b * p.1)).fold(f32::MAX, f32::min) * sign;
    if pts.len() < 5 {
        return (ext(0.0), 0.0);
    }
    let mut best = (f32::MIN, 0.0, 0.0);
    for k in -40..=40 {
        let b = k as f32 * 0.004;
        let mut v: Vec<f32> = pts.iter().map(|p| sign * (p.0 - b * p.1)).collect();
        v.sort_by(f32::total_cmp);
        let (mut i, mut top) = (0, (0usize, 0.0f32));
        for j in 0..v.len() {
            while v[j] - v[i] > 0.7 * letter {
                i += 1;
            }
            if j - i + 1 > top.0 {
                top = (j - i + 1, (v[i] + v[j]) * 0.5);
            }
        }
        // Nhiều dòng thẳng mép là chính; hoà thì chọn mép ngoài hơn và ít nghiêng hơn.
        let out = v.iter().filter(|x| **x < top.1 - letter).count() as f32;
        let s = top.0 as f32 - 0.7 * out - b.abs() * 6.0;
        if s > best.0 {
            best = (s, top.1 * sign, b);
        }
    }
    (best.1, best.2)
}

/// Độ dày nét: diện tích mực chia cho chu vi.
fn stroke(img: &Gray, toks: &[Token]) -> f32 {
    let (mut area, mut edge) = (0usize, 0usize);
    for t in toks {
        let (x0, x1) = ((t.x0.max(1.0)) as usize, (t.x1 as usize).min(img.w - 1));
        let (y0, y1) = ((t.y0.max(1.0)) as usize, (t.y1 as usize).min(img.h - 1));
        for y in y0..y1 {
            for x in x0..x1 {
                let d = img.at(x, y) < 0.5;
                area += d as usize;
                edge += (d != (img.at(x - 1, y) < 0.5)) as usize;
            }
        }
    }
    if edge < 20 { 0.0 } else { 2.0 * area as f32 / edge as f32 }
}

fn join(toks: &[Token], leaders: &[Leader], letter: f32) -> (String, bool) {
    let y1 = toks.iter().map(|t| t.y1).sum::<f32>() / toks.len() as f32;
    let mine: Vec<&Leader> = leaders.iter().filter(|l| (l.y - y1).abs() < 0.7 * letter).collect();
    let mut s = String::new();
    let mut used = false;
    for (i, t) in toks.iter().enumerate() {
        if i > 0 {
            let p = &toks[i - 1];
            let mid = |l: &&&Leader| {
                let c = (l.x0 + l.x1) * 0.5;
                c > p.x1 && c < t.x0
            };
            if mine.iter().any(|l| mid(&l)) {
                s.push('\t');
                used = true;
            } else {
                s.push(' ');
            }
        }
        s.push_str(&t.text);
    }
    let end = toks[toks.len() - 1].x1;
    if !used && mine.iter().any(|l| (l.x0 + l.x1) * 0.5 > end) {
        s.push('\t');
        used = true;
    }
    (s.replace(" \t", "\t").replace(". \t", "\t"), used)
}

pub fn build(lines: &[Vec<Token>], leaders: &[Leader], img: &Gray, letter: f32, keep_lines: bool) -> Vec<Para> {
    let mut ls: Vec<Line> = lines
        .iter()
        .filter(|t| !t.is_empty())
        .map(|toks| {
            let (text, leader) = join(toks, leaders, letter);
            let y = toks.iter().map(|t| (t.y0 + t.y1) * 0.5).sum::<f32>() / toks.len() as f32;
            Line { toks, text, x0: toks[0].x0, x1: toks[toks.len() - 1].x1, y, leader, bold: false }
        })
        .collect();
    if ls.is_empty() {
        return Vec::new();
    }
    // Chữ đậm: nét dày hơn hẳn mức chung của trang.
    let st: Vec<f32> = ls.iter().map(|l| stroke(img, l.toks)).collect();
    let mut sorted: Vec<f32> = st.iter().copied().filter(|s| *s > 0.0).collect();
    sorted.sort_by(f32::total_cmp);
    if sorted.len() >= 6 {
        let base = sorted[sorted.len() * 2 / 5];
        ls.iter_mut().zip(&st).for_each(|(l, s)| l.bold = *s > 1.17 * base);
    }

    let (la, lb) = margin(&ls.iter().map(|l| (l.x0, l.y)).collect::<Vec<_>>(), letter, true);
    let (ra, rb) = margin(&ls.iter().map(|l| (l.x1, l.y)).collect::<Vec<_>>(), letter, false);
    let gaps = |l: &Line| (l.x0 - la - lb * l.y, ra + rb * l.y - l.x1);
    let width = (ra - la + (rb - lb) * ls[ls.len() / 2].y).max(letter * 8.0);
    let mut dy: Vec<f32> = ls.windows(2).map(|p| p[1].y - p[0].y).filter(|d| *d > letter * 0.8).collect();
    dy.sort_by(f32::total_cmp);
    let pitch = dy.get(dy.len() / 3).copied().unwrap_or(letter * 2.0);

    let mut aligns: Vec<Align> = ls.iter().map(|l| {
        let (gl, gr) = gaps(l);
        if l.leader {
            Align::Left
        } else if gl > 1.5 * letter && gr > 1.5 * letter && (gl - gr).abs() < 0.3 * (gl + gr) + letter * 0.5 {
            Align::Center
        } else if gl > 0.4 * width && gr < 0.35 * gl {
            Align::Right
        } else {
            Align::Left
        }
    }).collect();
    // Dòng tiêu đề dài gần kín trang vẫn là giữa trang nếu dòng kề bên ở giữa.
    for i in 0..ls.len() {
        let (gl, gr) = gaps(&ls[i]);
        let beside = (i > 0 && aligns[i - 1] == Align::Center) || aligns.get(i + 1) == Some(&Align::Center);
        if aligns[i] == Align::Left && beside && !ls[i].leader && gl > 0.4 * letter && gr > 0.4 * letter && (gl - gr).abs() < 2.0 * letter {
            aligns[i] = Align::Center;
        }
    }
    if std::env::var_os("QUETCHU_TIMING").is_some() {
        for (l, (s, a)) in ls.iter().zip(st.iter().zip(&aligns)) {
            let g = gaps(l);
            eprintln!("nét {s:.2} đậm {} {a:?} trái {:.1} phải {:.1} | {}", l.bold as u8, g.0 / letter, g.1 / letter, l.text.chars().take(50).collect::<String>());
        }
    }
    let mut out: Vec<Para> = Vec::new();
    let mut prev: Option<(usize, Align)> = None;
    for (i, l) in ls.iter().enumerate() {
        let (gl, _) = gaps(l);
        let align = aligns[i];
        let joined = prev.is_some_and(|(p, pa)| {
            let q = &ls[p];
            let (ql, qr) = gaps(q);
            let sent_end = q.text.ends_with(['.', ':', ';', '!', '?']);
            let upper = l.text.chars().find(|c| c.is_alphabetic()).is_some_and(char::is_uppercase);
            pa == Align::Left
                && align == Align::Left
                && !q.leader
                && q.bold == l.bold
                && l.y - q.y < 1.45 * pitch
                && qr < 0.12 * width
                && !(sent_end && upper && qr > 0.03 * width)
                && gl < ql + 0.8 * letter
                && !starts_item(&l.text)
        });
        let doubts = l.toks.iter().filter(|t| t.doubt > 0).flat_map(|t| t.text.split(' ').map(|w| (w.to_string(), t.doubt)));
        let top = l.toks.iter().map(|t| t.y0).fold(f32::MAX, f32::min) / img.h as f32;
        let bot = l.toks.iter().map(|t| t.y1).fold(0.0, f32::max) / img.h as f32;
        if joined {
            let p = out.last_mut().unwrap();
            p.span.1 = bot;
            let sep = if keep_lines { "\n" } else { " " };
            p.text.push_str(sep);
            p.text.push_str(&l.text);
            p.doubts.extend(doubts);
        } else {
            let indent = if align == Align::Left && gl > 0.65 * letter { (gl / width).min(0.5) } else { 0.0 };
            out.push(Para { text: l.text.clone(), align, bold: l.bold, indent, span: (top, bot), doubts: doubts.collect() });
        }
        prev = Some((i, align));
    }
    out
}

/// "3.1.", "a)", "- ", "Bảng 2.1." mở đầu một mục mới.
fn starts_item(t: &str) -> bool {
    let mut w = t.split_whitespace();
    let (a, b) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
    let num = |s: &str| s.contains('.') && s.starts_with(|c: char| c.is_ascii_digit()) && s.trim_end_matches('.').split('.').all(|p| p.chars().all(|c| c.is_ascii_digit()));
    let label = ["bảng", "hình", "chương", "phụ", "biểu", "sơ"].contains(&a.to_lowercase().as_str()) && b.starts_with(|c: char| c.is_ascii_digit());
    (num(a) && a.contains('.') && a.len() >= 2) || ["-", "–", "•", "+"].contains(&a) || (a.len() == 2 && a.ends_with(')') && "abcdeđ123456789".contains(&a[..1])) || label
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(y: f32, words: &[(&str, f32, f32)]) -> Vec<Token> {
        words.iter().map(|w| Token { text: w.0.into(), doubt: 0, x0: w.1, x1: w.2, y0: y - 15.0, y1: y + 15.0, glyphs: Vec::new() }).collect()
    }

    #[test]
    fn joins_wrapped_lines_and_keeps_short_ones_apart() {
        let full = |y: f32, t: &'static str| line(y, &[(t, 0.0, 480.0), ("cuối", 500.0, 1000.0)]);
        let ls = vec![
            line(0.0, &[("TIÊU", 400.0, 490.0), ("ĐỀ", 510.0, 600.0)]),
            full(60.0, "Đoạn"),
            full(120.0, "tiếp"),
            line(180.0, &[("hết.", 0.0, 90.0)]),
            full(240.0, "Mới"),
            line(300.0, &[("xong.", 0.0, 90.0)]),
        ];
        let img = Gray::new(1010, 330, 1.0);
        let p = build(&ls, &[], &img, 30.0, false);
        let t: Vec<_> = p.iter().map(|p| (p.text.as_str(), p.align)).collect();
        assert_eq!(t, [("TIÊU ĐỀ", Align::Center), ("Đoạn cuối tiếp cuối hết.", Align::Left), ("Mới cuối xong.", Align::Left)]);
    }

    #[test]
    fn leader_becomes_tab() {
        let ls = vec![line(100.0, &[("Bảng", 0.0, 80.0), ("1.", 90.0, 110.0), ("12", 960.0, 1000.0)])];
        let p = build(&ls, &[Leader { x0: 130.0, x1: 940.0, y: 112.0 }], &Gray::new(1010, 200, 1.0), 30.0, false);
        assert_eq!(p[0].text, "Bảng 1.\t12");
    }
}
