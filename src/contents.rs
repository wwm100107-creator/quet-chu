//! Sửa số trong trang mục lục: "332." -> "3.3.2.", "31." -> "3.2.", "4 1" -> "41".
//!
//! Số mục luôn nối tiếp nhau, nên chọn cả dãy số sao cho vừa đúng thứ tự vừa giống nhất với những gì đã đọc.
//! Sách in nhảy số thật (4.4.4 rồi 4.4.6) mà đọc rõ thì giữ nguyên và báo xem lại, không tự ép cho liền.
use crate::clean::Leader;
use crate::marks::Change;
use crate::vn;
use crate::vote::Token;
use std::collections::HashMap;

pub struct View<'a> {
    pub lines: &'a mut Vec<Vec<Token>>,
    pub leaders: &'a [Leader],
    pub letter: f32,
}

type Path = Vec<u16>;

/// Đang ở đâu trong mục lục: chương mấy và mục nào.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct State {
    chap: u16,
    path: Path,
    /// Đang ở trong một danh sách nhỏ đánh lại từ 1 ("1.", "2." nằm dưới "1.2."): số của mục bên ngoài.
    outer: Path,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// "3.3.1. Thẩm định..." hoặc dòng không có số.
    Section,
    /// "CHƯƠNG 2. ..."
    Chapter,
    /// "Bảng 4.11. ..." trong danh mục bảng, danh mục hình.
    Item,
    /// Chương đánh số La Mã: chỉ để biết đã sang chương, không sửa.
    Roman,
    /// "Phần 2", "Bài 3", "II.", "B.": các mục bên dưới có thể đánh lại từ đầu.
    Break,
}

struct Row {
    sheet: usize,
    line: usize,
    kind: Kind,
    /// Phần sau nhãn, nơi số phải nằm: ký tự và (từ, vị trí trong từ).
    obs: Vec<(char, usize, usize)>,
    /// Để nguyên dòng này, coi như không có số, thì phải trả giá bao nhiêu.
    none: f32,
    /// Dòng đầu của một trang: được phép không nối tiếp dòng trước.
    top: bool,
    /// Ngay trước có một mục không đánh số, nên số có thể bắt đầu lại.
    gap: bool,
}

/// Số mục chọn cho một dòng.
#[derive(Clone, Debug)]
struct Pick {
    path: Path,
    /// Bỏ mấy ký tự rác ở đầu, và số kết thúc ở ký tự nào.
    from: usize,
    to: usize,
    /// Khác với chữ đã đọc bao nhiêu; trái thứ tự bao nhiêu.
    emit: f32,
    step: f32,
}

const NATURAL: f32 = 0.35;

/// Đọc `o` thay cho chữ số `d` thì lạ tới mức nào.
fn mixup(d: char, o: char) -> f32 {
    if d == o {
        return 0.0;
    }
    if o.is_ascii_digit() {
        // Chữ in hẹp làm 1, 2, 7 rất dễ lẫn nhau.
        return if "127".contains(d) && "127".contains(o) {
            0.6
        } else if ["56", "38", "08", "68", "69"].iter().any(|p| p.contains(d) && p.contains(o)) {
            1.3
        } else {
            1.6
        };
    }
    let like = match d {
        '0' => "oOQD",
        '1' => "lIiLtT|!ìíỉĩ",
        '2' => "zZ",
        '4' => "A",
        '5' => "sS",
        '6' => "bG",
        '8' => "B",
        '9' => "gq",
        _ => "",
    };
    if like.contains(o) { 0.3 } else { 1.3 }
}

/// So số `cand` với phần đầu của chữ đã đọc: (độ khác, số kết thúc ở đâu).
/// `real`: phải có gì đó trên giấy để đọc thành số, không được tự thêm số vào dòng không có.
fn emit(cand: &str, obs: &[(char, usize, usize)], real: bool) -> (f32, usize) {
    let n = obs.len().min(16);
    let c: Vec<char> = cand.chars().collect();
    let extra = |o: char| match o {
        ' ' => 0.05,
        '.' | '…' => 0.3,
        o if o.is_ascii_digit() => 1.2,
        o if o.is_alphabetic() => 1.5,
        _ => 0.3,
    };
    let mut row: Vec<f32> = vec![0.0; n + 1];
    for j in 0..n {
        row[j + 1] = row[j] + extra(obs[j].0);
    }
    for (i, &d) in c.iter().enumerate() {
        let miss = if d != '.' { 1.2 } else if i + 1 == c.len() { 0.02 } else { 0.15 };
        let mut next = vec![row[0] + miss; n + 1];
        for j in 0..n {
            let o = obs[j].0;
            let sub = if d == '.' {
                match o {
                    '.' | '…' => 0.0,
                    ',' | ':' | '-' | '·' | ';' => 0.1,
                    _ => 9.0,
                }
            } else if o.is_alphanumeric() || o == '|' || o == '!' {
                mixup(d, o)
            } else {
                9.0
            };
            next[j + 1] = (row[j] + sub).min(row[j + 1] + miss).min(next[j] + extra(o));
        }
        row = next;
    }
    (real as usize..=n)
        .map(|j| {
            // Chỗ cắt: không được bỏ lửng chữ số, và không nên cắt giữa một từ.
            let closed = j > 0 && obs[j - 1].0 == '.';
            let digits = obs[j..].iter().skip_while(|o| o.0 == ' ' && !closed).take_while(|o| o.0.is_ascii_digit()).count().min(2) as f32;
            let glued = if j == 0 || !obs.get(j).is_some_and(|o| o.0.is_alphabetic()) || !obs[j - 1].0.is_alphanumeric() {
                0.0
            } else {
                // "LĐẶT" là "1. ĐẶT", nhưng chữ T của "Tên" thì không phải số 1.
                let word: String = obs[j - 1..].iter().map(|o| o.0).take_while(|c| c.is_alphabetic()).collect();
                if vn::is_syllable(&word) || (word.len() >= 4 && word.is_ascii()) { 2.0 } else { 0.3 }
            };
            // Thêm số vào chỗ thiếu mà ngay sau đó còn một mẩu khó hiểu ("CHƯƠNG I. ...") thì mẩu đó mới là số.
            let first: String = obs.iter().map(|o| o.0).take_while(|c| *c != ' ').collect();
            let left = if j == 0 && first.chars().count() <= 3 && !is_word(&first) { 1.5 } else { 0.0 };
            (row[j] + digits + glued + left, j)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
        .unwrap()
}

fn show(p: &[u16]) -> String {
    p.iter().map(|n| format!("{n}.")).collect()
}

/// Mọi cách chấm cho dãy chữ số đọc được ở đầu dòng: "411" -> 411, 4.11, 41.1, 4.1.1...
fn parses(obs: &[(char, usize, usize)]) -> Vec<Path> {
    let mut digits = Vec::new();
    for o in obs.iter().take(12) {
        match o.0 {
            c if c.is_ascii_digit() => digits.push(c as u16 - '0' as u16),
            '.' | ',' | ' ' => {}
            _ => break,
        }
    }
    digits.truncate(6);
    if digits.is_empty() {
        return Vec::new();
    }
    // Chữ số đầu dòng đầu tiên cũng có thể bị đọc nhầm: thử cả cách coi một số 1 hoặc 7 là số 2.
    let swapped = (0..digits.len()).filter(|&i| matches!(digits[i], 1 | 7)).map(|i| {
        let mut d = digits.clone();
        d[i] = 2;
        d
    });
    let all: Vec<Vec<u16>> = std::iter::once(digits.clone()).chain(swapped).collect();
    all.iter()
        .flat_map(|digits| (0..1u32 << (digits.len() - 1)).map(move |m| (digits, m)))
        .filter_map(|(digits, m)| {
            let mut p: Path = vec![digits[0]];
            for (i, &d) in digits[1..].iter().enumerate() {
                if m >> i & 1 == 1 {
                    p.push(d);
                } else {
                    let l = p.last_mut().unwrap();
                    *l = *l * 10 + d;
                    if *l > 199 {
                        return None;
                    }
                }
            }
            (p.len() <= 5 && p.iter().all(|&n| n > 0)).then_some(p)
        })
        .collect()
}

/// Các bước nối tiếp từ mục `p`: mục kế, mục con, hoặc mục kế của các cấp trên.
fn onward(p: &[u16], own_chapter: bool) -> Vec<(Path, f32)> {
    let mut v = Vec::new();
    for k in 1..=p.len() {
        let up = |by: u16| [&p[..k - 1], &[p[k - 1] + by]].concat();
        // Sang số chương mới mà không thấy dòng "Chương" thì hơi lạ.
        let odd = if k == 1 && own_chapter { 1.5 } else { 0.0 };
        v.extend([(up(1), odd), (up(2), odd + 1.0), (up(3), odd + 1.5)]);
        if k < p.len() {
            v.push(([up(1), vec![1]].concat(), odd + 1.0));
        }
    }
    v.extend([([p, &[1]].concat(), 0.05), ([p, &[2]].concat(), 1.2)]);
    v
}

/// Các trạng thái có thể đứng sau `s`, kèm mức trái thứ tự.
fn follow(s: &State, r: &Row, restart: bool) -> Vec<(State, f32)> {
    let mut v: Vec<(State, f32)> = Vec::new();
    let at = |path: Path| State { chap: s.chap, path, outer: Vec::new() };
    let p = &s.path;
    let read = parses(&r.obs);
    match r.kind {
        Kind::Break | Kind::Roman => unreachable!(),
        Kind::Chapter => {
            let last = s.chap.max(if s.chap == 0 { p.first().copied().unwrap_or(0) } else { 0 });
            let to = |n: u16| State { chap: n, ..State::default() };
            v.extend([(to(last + 1), 0.0), (to(last + 2), 1.5)]);
        }
        Kind::Section => {
            if p.is_empty() && s.chap > 0 {
                let p = |n: u16| at(if restart { vec![n] } else { vec![s.chap, n] });
                v.extend([(p(1), 0.0), (p(2), 1.0)]);
            }
            if s.chap > 0 && !restart {
                // Dòng của chương sau bị đọc hỏng hẳn.
                v.push((State { chap: s.chap + 1, path: vec![s.chap + 1, 1], outer: Vec::new() }, 1.0));
            }
            if !p.is_empty() {
                v.extend(onward(p, s.chap > 0 && !restart && s.outer.is_empty()).into_iter().map(|(q, c)| (State { path: q, ..s.clone() }, c)));
            }
            if !s.outer.is_empty() {
                v.extend(onward(&s.outer, s.chap > 0 && !restart).into_iter().map(|(q, c)| (at(q), c)));
            }
            // Đánh lại từ 1 thì phải đọc rõ đúng số 1.
            let clear = |q: &str| r.obs.iter().map(|o| o.0).zip(q.chars()).all(|(a, b)| a == b) && !r.obs.get(q.len()).is_some_and(|o| o.0.is_ascii_digit());
            if clear("1.") {
                let outer = if s.outer.is_empty() && !r.gap { p.clone() } else { s.outer.clone() };
                v.push((State { chap: s.chap, path: vec![1], outer }, 0.5));
            }
        }
        Kind::Item if p.is_empty() => {}
        Kind::Item => {
            let k = p.len();
            let next = |by: u16| at([&p[..k - 1], &[p[k - 1] + by]].concat());
            v.extend([(next(1), 0.0), (next(2), 1.0), (next(3), 1.5)]);
            if k == 2 {
                v.extend([(at(vec![p[0] + 1, 1]), 0.1), (at(vec![p[0] + 2, 1]), 0.8), (at(vec![p[0] + 3, 1]), 1.2)]);
            }
        }
    }
    let jump = if p.is_empty() && s.chap == 0 { 0.2 } else if r.top { 1.5 } else { 4.0 };
    v.extend(read.into_iter().filter(|q| r.kind != Kind::Chapter || q.len() == 1).map(|q| {
        // "411" hiếm khi là mục thứ 411.
        let big = q.iter().filter(|n| **n > 30).count() as f32;
        let to = if r.kind == Kind::Chapter { State { chap: q[0], ..State::default() } } else { at(q) };
        (to, jump + big)
    }));
    v
}

/// Chọn số cho cả dãy dòng (tìm đường rẻ nhất, giữ các hướng tốt nhất ở mỗi bước), kèm tổng chi phí.
/// `restart`: mục trong chương đánh lại từ 1 ("1.", "2.") thay vì theo số chương ("2.1.", "2.2.").
fn solve(rows: &[&Row], restart: bool) -> (Vec<Option<Pick>>, f32) {
    struct Node {
        state: State,
        cost: f32,
        from: usize,
        pick: Option<Pick>,
    }
    let mut beams: Vec<Vec<Node>> = vec![vec![Node { state: State::default(), cost: 0.0, from: 0, pick: None }]];
    for r in rows {
        // Rác trước số (vệt bẩn ở mép giấy đọc thành "4"): thử bỏ từ đầu tiên.
        let second = r.obs.iter().position(|o| o.0 == ' ').map(|i| i + 1).filter(|&i| i <= 3 && r.obs.get(i).is_some_and(|o| o.0.is_ascii_digit()));
        let mut memo: HashMap<(Path, usize), (f32, usize)> = HashMap::new();
        let mut best: HashMap<State, Node> = HashMap::new();
        let mut put = |n: Node| match best.get(&n.state) {
            Some(o) if o.cost <= n.cost => {}
            _ => {
                best.insert(n.state.clone(), n);
            }
        };
        for (i, b) in beams.last().unwrap().iter().enumerate() {
            match r.kind {
                Kind::Break => {
                    put(Node { state: State::default(), cost: b.cost, from: i, pick: None });
                    continue;
                }
                Kind::Roman => {
                    let word: String = r.obs.iter().map(|o| o.0).take_while(|c| *c != ' ').collect();
                    let n = roman(vn::core(&word)).unwrap_or(b.state.chap + 1);
                    put(Node { state: State { chap: n, ..State::default() }, cost: b.cost, from: i, pick: None });
                    continue;
                }
                _ => {}
            }
            put(Node { state: b.state.clone(), cost: b.cost + r.none, from: i, pick: None });
            for start in [Some(0), second].into_iter().flatten() {
                for (state, step) in follow(&b.state, r, restart) {
                    let path = if r.kind == Kind::Chapter { vec![state.chap] } else { state.path.clone() };
                    let (e, to) = *memo.entry((path.clone(), start)).or_insert_with(|| emit(&show(&path), &r.obs[start..], r.kind == Kind::Section));
                    let e = e + if start > 0 { 0.8 } else { 0.0 };
                    put(Node { state, cost: b.cost + e + step, from: i, pick: Some(Pick { path, from: start, to: start + to, emit: e, step }) });
                }
            }
        }
        let mut v: Vec<Node> = best.into_values().collect();
        v.sort_by(|a, b| a.cost.total_cmp(&b.cost).then_with(|| a.state.path.cmp(&b.state.path)));
        v.truncate(40);
        beams.push(v);
    }
    let mut at = 0;
    let mut out = Vec::new();
    for b in beams.iter().skip(1).rev() {
        out.push(b[at].pick.clone());
        at = b[at].from;
    }
    out.reverse();
    (out, beams[rows.len()][0].cost)
}

fn text(toks: &[Token]) -> Vec<(char, usize, usize)> {
    let mut v = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if i > 0 {
            v.push((' ', i, 0));
        }
        v.extend(t.text.chars().enumerate().map(|(k, c)| (c, i, k)));
        if v.len() > 40 {
            break;
        }
    }
    v
}

fn is_word(w: &str) -> bool {
    let c = vn::core(w);
    c.chars().count() >= 2 && c.chars().all(char::is_alphabetic) && (vn::is_syllable(c) || c.chars().count() >= 4) && !roman(c).is_some_and(|n| n > 1)
}

/// Số La Mã viết đúng quy tắc.
fn roman(w: &str) -> Option<u16> {
    let val = |c: char| Some(match c.to_ascii_lowercase() { 'i' => 1, 'v' => 5, 'x' => 10, 'l' => 50, 'c' => 100, _ => return None });
    let v: Vec<u16> = w.chars().map(val).collect::<Option<_>>()?;
    let n = v.iter().enumerate().fold(0i32, |s, (i, &a)| s + if v.get(i + 1).is_some_and(|b| *b > a) { -(a as i32) } else { a as i32 });
    (n > 0 && to_roman(n as u16) == w.to_ascii_lowercase()).then_some(n as u16)
}

fn to_roman(mut n: u16) -> String {
    let mut s = String::new();
    for (v, r) in [(100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")] {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

/// Dòng có dãy chấm dẫn không, và số trang bắt đầu từ từ thứ mấy.
fn tail(line: &[Token], v: &[Leader], letter: f32) -> Option<usize> {
    let y = line.iter().map(|t| t.y1).sum::<f32>() / line.len().max(1) as f32;
    let l = v.iter().filter(|l| (l.y - y).abs() < 0.7 * letter).max_by(|a, b| a.x1.total_cmp(&b.x1))?;
    let mid = (l.x0 + l.x1) * 0.5;
    Some(line.iter().position(|t| t.x0 > mid).unwrap_or(line.len()))
}

const LISTS: [&str; 6] = ["bang", "hinh", "bieu", "table", "figure", "fig"];

/// Từ mở đầu bằng "Chương": trả về số ký tự của phần đó. "CHƯƠNGLTỔNG" và "CIIƯƠNG" (H đọc thành II) cũng tính.
fn is_chapter(w: &str) -> Option<usize> {
    let b = vn::bare(w);
    for name in ["chuong", "chapter"] {
        let head = |t: &str| t.get(..name.len()).is_some_and(|h| close(h, name));
        if head(&b) {
            return Some(name.len());
        }
        if b.starts_with("cii") && head(&b.replacen("ii", "h", 1)) {
            return Some(name.len() + 1);
        }
    }
    None
}

fn close(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    a.len() == b.len() && a.iter().zip(&b).filter(|(a, b)| a != b).count() <= 1 && a.first() == b.first()
}

/// Thay những từ `a..=b` của một dòng (từ cuối có thể chỉ lấy tới ký tự `cut`) bằng một từ mới.
fn replace(line: &mut Vec<Token>, a: usize, b: usize, cut: usize, new: &str, doubt: u8) {
    let last = line[b].clone();
    let n = last.text.chars().count();
    // "23.90" cắt sau "23" thì dấu chấm còn lại là của số mục.
    let rest: String = last.text.chars().skip(cut).skip_while(|c| cut > 0 && ".,".contains(*c)).collect();
    let split = last.x0 + (last.x1 - last.x0) * cut as f32 / n.max(1) as f32;
    let fold = |f: fn(&Token) -> f32, g: fn(f32, f32) -> f32| line[a..=b].iter().map(f).reduce(g).unwrap();
    let tok = Token {
        text: new.to_string(),
        doubt,
        x0: line[a].x0,
        x1: if rest.is_empty() { last.x1 } else { split },
        y0: fold(|t| t.y0, f32::min),
        y1: fold(|t| t.y1, f32::max),
        glyphs: Vec::new(),
    };
    let mut put = vec![tok];
    if !rest.is_empty() {
        put.push(Token { text: rest, x0: split, glyphs: Vec::new(), ..last });
    }
    line.splice(a..=b, put);
}

/// Sửa số mục, nhãn và số trang trong các trang mục lục. Trang thường không bị đụng tới.
pub fn fix(views: &mut [View]) -> Vec<Change> {
    let mut out = Vec::new();
    // Trang mục lục: nhiều dòng có dãy chấm dẫn tới một số trang. Trang nối tiếp chỉ còn vài dòng cũng tính.
    let paged = |v: &View| {
        let number = |l: &[Token]| l.iter().map(|t| vn::core(&t.text)).filter(|c| !c.is_empty()).all(|c| c.chars().count() <= 5 && (roman(&vn::bare(c)).is_some() || c.chars().all(|c| c.is_ascii_digit())));
        v.lines.iter().filter(|l| tail(l, v.leaders, v.letter).is_some_and(|f| f > 0 && f < l.len() && number(&l[f..]))).count()
    };
    let mut toc: Vec<usize> = Vec::new();
    for k in 0..views.len() {
        let n = paged(&views[k]);
        if n >= 4 || (n >= 2 && k > 0 && toc.last() == Some(&(k - 1))) {
            toc.push(k);
        }
    }
    if toc.is_empty() {
        return out;
    }
    // Chương đánh số La Mã thì để yên.
    // Một chữ "l" lẻ là số 1 đọc nhầm, không phải số La Mã 50.
    let latin = |w: &str| roman(vn::core(w)).is_some_and(|n| n > 1 && !matches!(n, 50 | 100));
    let lines = || toc.iter().flat_map(|&k| views[k].lines.iter());
    let latin_chapters = lines().any(|l| l.len() > 1 && is_chapter(&l[0].text).is_some() && latin(&l[1].text));
    let latin_sections = lines().any(|l| l.len() > 1 && latin(&l[0].text) && l[0].text.ends_with('.'));

    let mut sections: Vec<Row> = Vec::new();
    let mut lists: HashMap<&str, Vec<Row>> = HashMap::new();
    let mut labels: Vec<(usize, usize, String)> = Vec::new();
    for &k in &toc {
        let v = &views[k];
        let bare: Vec<String> = v.lines.iter().map(|l| vn::bare(vn::core(&l[0].text))).collect();
        let numbered = |i: usize| v.lines[i].get(1).is_some_and(|t| t.text.starts_with(|c: char| c.is_ascii_digit()));
        let listed: Vec<&str> = LISTS.into_iter().filter(|w| (0..bare.len()).filter(|&i| bare[i] == **w && numbered(i)).count() >= 3).collect();
        // Dòng trước đã có số trang chưa; chưa có thì dòng này có thể là phần nối của nó.
        let mut done = true;
        let mut started = false;
        let (mut top_s, mut top_l, mut gap) = (true, true, false);
        let edge = v.lines.iter().filter(|l| tail(l, v.leaders, v.letter).is_some()).map(|l| l[l.len() - 1].x1).fold(0.0, f32::max);
        for (i, l) in v.lines.iter().enumerate() {
            let whole = text(l);
            let after = |tok: usize, ch: usize| whole.iter().copied().skip_while(|o| (o.1, o.2) < (tok, ch) || o.0 == ' ' && o.1 == tok).collect::<Vec<_>>();
            // Vệt bẩn ở mép giấy trước chữ "CHƯƠNG".
            let lead = (l.len() > 2 && !is_word(&l[0].text) && l[0].text.chars().count() <= 3 && is_chapter(&l[1].text).is_some()) as usize;
            let first = &l[lead].text;
            let ends = tail(l, v.leaders, v.letter).is_some() || (l.len() > 1 && l[l.len() - 1].x1 > edge - 3.0 * v.letter && l[l.len() - 1].text.chars().all(|c| c.is_ascii_digit()));
            let word = |t: &str| listed.iter().copied().find(|w| close(&vn::bare(vn::core(t)), w));
            if let (Some(w), true) = (word(first), first.starts_with(char::is_uppercase) && l.len() > 1) {
                labels.push((k, i, w.to_string()));
                lists.entry(w).or_default().push(Row { sheet: k, line: i, kind: Kind::Item, obs: after(1, 0), none: if done { 5.0 } else { 1.0 }, top: top_l, gap: false });
                top_l = false;
            } else if let (Some(n), true) = (is_chapter(first), first.starts_with(char::is_uppercase)) {
                let obs = if first.chars().count() > n { after(lead, n) } else { after(lead + 1, 0) };
                let next: String = obs.iter().map(|o| o.0).take_while(|c| *c != ' ').collect();
                // "CHƯƠNG TRÌNH ĐÀO TẠO" không phải là một chương thiếu số.
                let none = if vn::bare(&next) == "trinh" { 0.0 } else if is_word(&next) { 1.6 } else { 4.0 };
                if !obs.is_empty() {
                    let kind = if none == 0.0 { None } else if latin_chapters { Some(Kind::Roman) } else { Some(Kind::Chapter) };
                    if let Some(kind) = kind {
                        sections.push(Row { sheet: k, line: i, kind, obs, none, top: top_s, gap: false });
                        top_s = false;
                    }
                    gap = none == 0.0;
                }
            } else {
                let lettered = first.chars().count() == 2 && first.ends_with([')', '.']) && first.starts_with(|c: char| "abcdeghABCDEGH".contains(c));
                let plain = first.chars().all(|c| c.is_ascii_digit());
                let none = if is_word(first) || lettered || (latin_sections && roman(vn::core(first)).is_some()) || l.len() < 2 {
                    0.0
                } else if plain {
                    1.5
                } else {
                    3.0
                };
                // "Phần 2.", "Bài 3:", "II. ", "B. "
                let count = |t: &Token| vn::core(&t.text).chars().all(|c| c.is_ascii_digit()) || roman(vn::core(&t.text)).is_some();
                let upper = first.starts_with(char::is_uppercase);
                let opens = l.len() > 1 && (is_word(first) && upper && !vn::core(&l[1].text).is_empty() && count(&l[1]) || upper && none == 0.0 && !is_word(first));
                if opens && done {
                    sections.push(Row { sheet: k, line: i, kind: Kind::Break, obs: Vec::new(), none, top: false, gap: false });
                } else if none > 0.0 {
                    sections.push(Row { sheet: k, line: i, kind: Kind::Section, obs: after(0, 0), none: if done { none } else { none * 0.3 }, top: top_s, gap });
                    top_s = false;
                    gap = false;
                } else if done {
                    gap = true;
                }
            }
            started |= ends;
            done = ends || !started;
        }
    }
    let mut jobs: Vec<Vec<Row>> = lists.into_values().collect();
    // Vài con số lẻ tẻ thì không đủ để biết thứ tự.
    if sections.iter().filter(|r| !parses(&r.obs).is_empty()).count() >= 3 {
        jobs.push(sections);
    }
    // (trang, dòng, từ đầu, từ cuối, vị trí cắt, đã đọc, số mới, mức nghi)
    let mut edits: Vec<(usize, usize, usize, usize, usize, String, String, u8)> = Vec::new();
    for rows in &jobs {
        let rs: Vec<&Row> = rows.iter().collect();
        let (a, b) = (solve(&rs, false), solve(&rs, true));
        let picks = if b.1 < a.1 { b.0 } else { a.0 };
        // Sách này có chấm sau số cuối không ("3.3.1." hay "3.3.1")?
        let dotted = |kind: Kind| {
            let (mut yes, mut all) = (0, 0);
            for (r, p) in rows.iter().zip(&picks).filter(|(r, _)| (r.kind == Kind::Chapter) == (kind == Kind::Chapter)) {
                // Chỉ hỏi những dòng đọc rõ số.
                if let Some(p) = p.as_ref().filter(|p| p.to > p.from && p.emit < 0.05) {
                    all += 1;
                    yes += (r.obs[p.to - 1].0 == '.') as i32;
                }
            }
            all == 0 || yes * 2 > all
        };
        // Trang chỉ có một dòng "Chương" thì theo kiểu của các mục.
        let few = rows.iter().filter(|r| r.kind == Kind::Chapter).count() < 2;
        let dots = [dotted(Kind::Section), dotted(if few { Kind::Section } else { Kind::Chapter })];
        for (i, (r, p)) in rows.iter().zip(&picks).enumerate() {
            let Some(p) = p else { continue };
            let seen: String = r.obs[p.from..p.to].iter().map(|o| o.0).collect();
            let mut want = show(&p.path);
            if !dots[(r.kind == Kind::Chapter) as usize] {
                want.pop();
            }
            let natural = |p: &Pick| p.step <= NATURAL;
            let same = seen.trim_end().trim_end_matches('.') == want.trim_end_matches('.') && p.from == 0;
            let first = r.obs.first().map_or((0, 0), |o| (o.1, o.2));
            if same && (seen.trim_end().ends_with('.') || !want.ends_with('.')) {
                // Đọc sao để vậy. Hợp thứ tự thì hết nghi, nhảy cóc thì nhờ người xem lại.
                let last = r.obs[p.to - 1].1;
                edits.push((r.sheet, r.line, first.0, last, 0, seen, String::new(), if natural(p) || r.top { 0 } else { 2 }));
                continue;
            }
            // Chỗ gần như không đọc được số thì chỉ điền khi số trước và số sau khít nhau.
            let next = picks[i + 1..].iter().flatten().next();
            let snug = p.step <= 0.1 && next.is_some_and(|n| n.step <= 0.1);
            if (!natural(p) && p.emit > 0.5 && !r.top) || (p.emit > 2.0 && !snug) {
                edits.push((r.sheet, r.line, first.0, first.0, 0, seen, String::new(), 2));
                continue;
            }
            let after = next.is_none_or(natural);
            let doubt = if p.emit > 2.0 || !natural(p) && !r.top { 2 } else if p.emit > 0.5 && !after { 2 } else { 1 };
            // Vị trí cắt: hết ký tự `to - 1`.
            let (tok, cut) = if p.to == 0 { first } else { (r.obs[p.to - 1].1, if r.obs[p.to - 1].0 == ' ' { 0 } else { r.obs[p.to - 1].2 + 1 }) };
            let read = r.obs[..p.to].iter().map(|o| o.0).collect();
            edits.push((r.sheet, r.line, first.0, tok, cut, read, want, doubt));
        }
    }
    for (k, i, a, b, cut, seen, new, doubt) in edits {
        let line = &mut views[k].lines[i];
        if new.is_empty() {
            line[a..=b].iter_mut().for_each(|t| t.doubt = doubt);
            continue;
        }
        let head = is_chapter(&line[a].text).map(|n| line[a].text.chars().take(n).collect::<String>());
        let new = match &head {
            Some(h) => format!("{h} {new}"),
            None => new,
        };
        let seen = [head.as_deref().unwrap_or(""), &seen].concat();
        let from = if seen.trim().is_empty() { "(thiếu số)".to_string() } else { seen.trim().to_string() };
        out.push(Change { sheet: k, from, to: new.clone() });
        replace(line, a, b, cut, &new, doubt);
    }
    fix_labels(views, &labels, &mut out);
    for &k in &toc {
        fix_pages(k, &mut views[k], &mut out);
    }
    out
}

/// Nhãn đầu dòng trong danh mục phải giống nhau: một chữ "Bing" giữa toàn "Bảng" là đọc sai.
fn fix_labels(views: &mut [View], labels: &[(usize, usize, String)], out: &mut Vec<Change>) {
    let mut n: HashMap<(&str, String), usize> = HashMap::new();
    for (k, i, w) in labels {
        *n.entry((w, views[*k].lines[*i][0].text.clone())).or_default() += 1;
    }
    for (k, i, w) in labels {
        let Some(((_, usual), c)) = n.iter().filter(|e| e.0.0 == w).max_by_key(|e| e.1) else { continue };
        let all: usize = n.iter().filter(|e| e.0.0 == w).map(|e| e.1).sum();
        let t = &mut views[*k].lines[*i][0];
        if c * 2 > all && t.text != *usual && t.text.chars().count() == usual.chars().count() {
            out.push(Change { sheet: *k, from: t.text.clone(), to: usual.clone() });
            t.text = usual.clone();
            t.glyphs.clear();
            t.doubt = 0;
        }
    }
}

/// Cột số trang: ghép số bị tách, và số trang thì không bao giờ giảm.
fn fix_pages(k: usize, v: &mut View, out: &mut Vec<Change>) {
    struct Cell {
        line: usize,
        from: usize,
        raw: String,
        /// Đọc ra đúng một số viết liền.
        exact: bool,
        num: Option<u16>,
        rom: Option<u16>,
    }
    let mut cells: Vec<Cell> = Vec::new();
    for (i, l) in v.lines.iter().enumerate() {
        let Some(from) = tail(l, v.leaders, v.letter).filter(|f| *f < l.len()) else { continue };
        let raw: Vec<&str> = l[from..].iter().map(|t| t.text.as_str()).filter(|t| t.chars().any(char::is_alphanumeric)).collect();
        let glued: String = raw.concat();
        let c = vn::core(&glued);
        if c.is_empty() || c.chars().count() > 5 {
            continue;
        }
        let some = c.chars().any(|c| c.is_ascii_digit());
        let digits: String = c.chars().map(|c| match c { 'l' | 'I' | '|' | 'ì' | 'i' => '1', 'O' | 'o' => '0', 's' | 'S' if some => '5', 'B' if some => '8', c => c }).collect();
        cells.push(Cell {
            line: i,
            from,
            exact: raw.len() == 1 && c.chars().all(|c| c.is_ascii_digit()),
            num: digits.parse().ok(),
            rom: roman(&vn::bare(c)),
            raw: glued.clone(),
        });
    }
    // Dãy không giảm dài nhất trong các số đọc rõ là chỗ dựa.
    let sure: Vec<(usize, u16)> = cells.iter().enumerate().filter(|c| c.1.exact).filter_map(|(i, c)| Some((i, c.num?))).collect();
    let n = sure.len();
    let (mut to, mut on) = (vec![1usize; n], vec![1usize; n]);
    for j in 0..n {
        to[j] += (0..j).filter(|&i| sure[i].1 <= sure[j].1).map(|i| to[i]).max().unwrap_or(0);
    }
    for j in (0..n).rev() {
        on[j] += (j + 1..n).filter(|&i| sure[i].1 >= sure[j].1).map(|i| on[i]).max().unwrap_or(0);
    }
    let most = to.iter().copied().max().unwrap_or(0);
    // Hai số chọi nhau mà không biết số nào sai thì không tin số nào.
    let in_best = |j: usize| to[j] + on[j] == most + 1;
    let keep: Vec<(usize, u16)> = (0..n).filter(|&j| in_best(j) && (0..n).all(|i| i == j || !in_best(i) || to[i] != to[j])).map(|j| sure[j]).collect();
    if keep.len() < 2 {
        return;
    }
    let first = keep.iter().map(|k| k.0).min().unwrap();
    let mut said = Vec::new();
    for (i, c) in cells.iter().enumerate() {
        if keep.iter().any(|k| k.0 == i) {
            continue;
        }
        let lo = keep.iter().filter(|k| k.0 < i).map(|k| k.1).max();
        let hi = keep.iter().filter(|k| k.0 > i).map(|k| k.1).min();
        let fits = |n: u16| n > 0 && lo.is_none_or(|l| n >= l) && hi.map_or(n < lo.unwrap_or(0) + 60, |h| n <= h);
        let more_roman = cells[i + 1..].iter().any(|c| c.num.is_none() && c.rom.is_some());
        let new = match (c.num, c.rom) {
            (Some(n), _) if fits(n) && !c.exact && !more_roman => Some(n.to_string()),
            (None, Some(r)) if i < first => Some(to_roman(r)),
            _ => None,
        };
        said.push((c.line, c.from, new.clone(), c.raw.clone()));
    }
    for (line, from, new, raw) in said {
        let l = &mut v.lines[line];
        let end = l.len() - 1;
        match new {
            Some(n) if n == raw && from == end => l[end].doubt = 0,
            Some(n) => {
                let cut = l[end].text.chars().count();
                out.push(Change { sheet: k, from: l[from..].iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" "), to: n.clone() });
                replace(l, from, end, cut, &n, 1);
            }
            None => l[from..].iter_mut().for_each(|t| t.doubt = 2),
        }
    }
    // Số của chính trang này, ví dụ "ìv" ở đầu trang.
    if let Some(l) = v.lines.first_mut().filter(|l| l.len() == 1) {
        let t = &mut l[0];
        let b = vn::bare(&t.text);
        if roman(&b).is_some() && b != t.text.to_lowercase() {
            out.push(Change { sheet: k, from: t.text.clone(), to: b.clone() });
            t.text = b;
            t.glyphs.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dựng một trang mục lục: mỗi dòng "chữ … số trang"; dòng không có "…" là dòng chưa hết mục.
    fn page(text: &[&str]) -> (Vec<Vec<Token>>, Vec<Leader>) {
        let (mut lines, mut leaders) = (Vec::new(), Vec::new());
        for (i, t) in text.iter().enumerate() {
            let y = 100.0 + 50.0 * i as f32;
            let (body, num) = t.split_once('…').map_or((*t, None), |p| (p.0, Some(p.1)));
            let mut x = 100.0;
            let mut l = Vec::new();
            let mut put = |w: &str, x: &mut f32| {
                let x1 = *x + 14.0 * w.chars().count() as f32;
                l.push(Token { text: w.into(), doubt: 0, x0: *x, y0: y - 20.0, x1, y1: y, glyphs: Vec::new() });
                *x = x1 + 10.0;
            };
            body.split_whitespace().for_each(|w| put(w, &mut x));
            if let Some(n) = num {
                leaders.push(Leader { x0: x, x1: 1900.0, y });
                x = 1920.0;
                n.split_whitespace().for_each(|w| put(w, &mut x));
            }
            lines.push(l);
        }
        (lines, leaders)
    }

    fn run(text: &[&str]) -> (Vec<String>, Vec<Vec<Token>>) {
        let (mut lines, leaders) = page(text);
        fix(&mut [View { lines: &mut lines, leaders: &leaders, letter: 20.0 }]);
        let t = lines.iter().map(|l| l.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" ")).collect();
        (t, lines)
    }

    fn plain(text: &[&str]) -> Vec<String> {
        text.iter().map(|t| t.replace('…', " ").split_whitespace().collect::<Vec<_>>().join(" ")).collect()
    }

    #[test]
    fn numbers_follow_the_order_of_sections() {
        let (t, _) = run(&[
            "CHƯƠNG I. ĐẶT VẤN ĐỀ … I",
            "CHƯƠNG 2. TỔNG QUAN … 3",
            "21 HOẠT CHẤT … 3",
            "n. ĐỘ TAN … 4",
            "23. SỰ HÒA TAN THEO",
            "PHƯƠNG PHÁP … 5",
            "CHƯƠNG 3. ĐỐI TƯỢNG … 16",
            "3.1. NGUYÊN LIỆU … 16",
            "31. XÂY DỰNG … 1 7",
            "321. Thẩm định … 18",
            "4 3.22. Cải thiện … 20",
            "3 2 3 Độ hòa tan … 25",
        ]);
        let want = [
            "CHƯƠNG 1. ĐẶT VẤN ĐỀ 1", "CHƯƠNG 2. TỔNG QUAN 3", "2.1. HOẠT CHẤT 3", "2.2. ĐỘ TAN 4", "2.3. SỰ HÒA TAN THEO", "PHƯƠNG PHÁP 5",
            "CHƯƠNG 3. ĐỐI TƯỢNG 16", "3.1. NGUYÊN LIỆU 16", "3.2. XÂY DỰNG 17", "3.2.1. Thẩm định 18", "3.2.2. Cải thiện 20", "3.2.3. Độ hòa tan 25",
        ];
        assert_eq!(t, want);
    }

    #[test]
    fn text_stuck_to_a_number_is_not_lost_or_repeated() {
        let (t, _) = run(&["CHƯƠNG LĐẶT VẤN ĐỀ … 1", "CHƯƠNGLTỔNG QUANVỀ … 3", "21HOẠT CHẤT … 3", "2.2.ĐỘ TAN … 4", "23.90 HÒA TAN … 5", "CHƯƠNG THỰC NGHIỆM … 16", "3.1. NGUYÊN LIỆU … 16"]);
        let want = ["CHƯƠNG 1. ĐẶT VẤN ĐỀ 1", "CHƯƠNG 2. LTỔNG QUANVỀ 3", "2.1. HOẠT CHẤT 3", "2.2.ĐỘ TAN 4", "2.3. 90 HÒA TAN 5", "CHƯƠNG 3. THỰC NGHIỆM 16", "3.1. NGUYÊN LIỆU 16"];
        assert_eq!(t, want);
    }

    #[test]
    fn a_damaged_chapter_line_does_not_shift_the_others() {
        for (second, fixed) in [("CIIƯỢNG LTÒNG QUAN … 3", "CIIƯỢNG 2. LTÒNG QUAN 3"), ("ợG Q&N … 3", "ợG Q&N 3"), ("CHUƠNC 2. TỔNG QUAN … 3", "CHUƠNC 2. TỔNG QUAN 3")] {
            let (t, _) = run(&["CHƯƠNG I. ĐẶT VẤN ĐỀ … 1", second, "2.1. HOẠT CHẤT … 3", "22. ĐỘ TAN … 4", "CHƯƠNG 3. ĐỐI TƯỢNG … 16", "3.1. NGUYÊN LIỆU … 16"]);
            assert_eq!(t, ["CHƯƠNG 1. ĐẶT VẤN ĐỀ 1", fixed, "2.1. HOẠT CHẤT 3", "2.2. ĐỘ TAN 4", "CHƯƠNG 3. ĐỐI TƯỢNG 16", "3.1. NGUYÊN LIỆU 16"]);
        }
    }

    #[test]
    fn a_misread_first_line_does_not_drag_the_next_one() {
        let (t, _) = run(&["Bảng 1.1. Một số biệt dược … 4", "Bảng 2.2. Các chất … 12", "Bảng 3.1. Danh sách … 16", "Bảng 3.2. Thiết bị … 17"]);
        assert_eq!(t, ["Bảng 2.1. Một số biệt dược 4", "Bảng 2.2. Các chất 12", "Bảng 3.1. Danh sách 16", "Bảng 3.2. Thiết bị 17"]);
    }

    #[test]
    fn a_real_gap_in_the_book_is_kept_and_reported() {
        let text = ["4.4. GIẢM KÍCH THƯỚC … 41", "4.4.1. Độ tan … 41", "4.4.2. Hình thái … 43", "4.4.3. Phổ hồng ngoại … 46", "4.4.4. Phân tích … 48", "4.4.6. Độ hòa tan … 49", "4.5. BÀO CHẾ … 51"];
        let (t, l) = run(&text);
        assert_eq!(t, plain(&text));
        assert_eq!(l.iter().map(|l| l[0].doubt).collect::<Vec<_>>(), [0, 0, 0, 0, 0, 2, 0]);
    }

    #[test]
    fn table_lists_keep_one_label_and_one_order() {
        let (t, _) = run(&["Bảng 2.1. Một số biệt dược … 4", "Bing 3.1. Danh sách … 16", "Bảng 4.8. Kết quả … 33", "Bảng 4.9. Điểm đục … 35", "Bảng 4.1 0. Cải thiện … 36", "Bảng 411. Giá trị … 40", "Bảng 4.12. Các công thức … 42"]);
        assert_eq!(t, ["Bảng 2.1. Một số biệt dược 4", "Bảng 3.1. Danh sách 16", "Bảng 4.8. Kết quả 33", "Bảng 4.9. Điểm đục 35", "Bảng 4.10. Cải thiện 36", "Bảng 4.11. Giá trị 40", "Bảng 4.12. Các công thức 42"]);
    }

    #[test]
    fn a_page_number_that_goes_backwards_is_only_reported() {
        let (t, l) = run(&["1. Mở đầu … 17", "2. Nội dung … 2", "3. Kết quả … 24", "4. Bàn luận … 3 0", "5. Kết luận … 32"]);
        assert_eq!(t, ["1. Mở đầu 17", "2. Nội dung 2", "3. Kết quả 24", "4. Bàn luận 30", "5. Kết luận 32"]);
        assert_eq!(l[1].last().unwrap().doubt, 2);
    }

    /// Các kiểu mục lục khác nhau, đọc đúng sẵn: không được đổi chữ nào.
    #[test]
    fn correct_contents_pages_are_left_alone() {
        let books: [&[&str]; 14] = [
            &["Lời nói đầu … 3", "CHƯƠNG I. ĐẠI CƯƠNG … 5", "1. Khái niệm … 5", "2. Phân loại … 9", "CHƯƠNG II. BỆNH HỌC … 15", "1. Nguyên nhân … 15", "2. Triệu chứng … 20", "CHƯƠNG III. ĐIỀU TRỊ … 31", "1. Thuốc … 31"],
            &["Chương 1. Mở đầu … 1", "1. Lý do chọn đề tài … 1", "2. Mục tiêu … 2", "2.1. Mục tiêu chung … 2", "2.2. Mục tiêu riêng … 3", "3. Phạm vi … 4", "Chương 2. Tổng quan … 5", "1. Khái niệm … 5", "2. Lịch sử … 8", "3. Phân loại … 11"],
            &["1 Giới thiệu … 1", "1.1 Bối cảnh … 2", "1.2 Mục đích … 4", "2 Phương pháp … 7", "2.1 Thiết bị … 7", "2.1.1 Máy đo … 8", "2.1.2 Máy cắt … 9", "3 Kết quả … 12"],
            &["I. Đặt vấn đề … 1", "II. Mục tiêu … 2", "III. Đối tượng … 4", "IV. Kết quả … 9", "V. Bàn luận … 15", "VI. Kết luận … 20"],
            &["A. Hành chính … 1", "B. Chuyên môn … 4", "a) Khám bệnh … 5", "b) Điều trị … 9", "C. Phụ lục … 15"],
            &["Bài 1. Đại cương … 5", "Bài 2. Tim mạch … 12", "Bài 3. Hô hấp … 25", "Bài 4. Tiêu hóa … 40"],
            &["CHƯƠNG 1. TỔNG QUAN … 1", "1.1. Khái niệm … 1", "CHƯƠNG TRÌNH ĐÀO TẠO … 4", "CHƯƠNG 2. NỘI DUNG … 6", "2.1. Dược lý … 6", "2.2. Hóa dược … 9", "10 câu hỏi thường gặp … 15", "2024 và những thay đổi … 20"],
            &["Hình 1. Sơ đồ … 3", "Hình 2. Cấu trúc … 5", "Hình 3. Phổ hồng ngoại … 9", "Hình 4. Độ hòa tan … 12", "Hình 6. Kích thước … 20"],
            &["Bài 1. Hệ tim mạch … 5", "1. Đại cương … 5", "2. Bệnh học … 8", "Bài 2. Hệ hô hấp … 12", "1. Đại cương … 12", "2. Bệnh học … 15", "3. Điều trị … 19"],
            &["I. TỔNG QUAN … 1", "1. Khái niệm … 1", "2. Phân loại … 3", "II. PHƯƠNG PHÁP … 7", "1. Đối tượng … 7", "2. Thiết bị … 9", "III. KẾT QUẢ … 15", "1. Độ tan … 15"],
            &["TỔNG QUAN … 1", "1. Khái niệm … 1", "2. Phân loại … 3", "PHƯƠNG PHÁP … 7", "1. Đối tượng … 7", "2. Thiết bị … 9", "KẾT QUẢ … 15", "1. Độ tan … 15"],
            &["1.1. Khái niệm … 1", "1. Nghĩa rộng … 1", "2. Nghĩa hẹp … 3", "1.2. Phân loại … 7", "1. Theo nguồn … 7", "2. Theo tác dụng … 9", "1.3. Vai trò … 15"],
            &["Phần I. CƠ SỞ … 1", "Chương 1. Mở đầu … 1", "1.1. Khái niệm … 2", "Chương 2. Lý thuyết … 5", "Phần II. ỨNG DỤNG … 9", "Chương 3. Thực hành … 9", "3.1. Thiết bị … 10", "3.2. Quy trình … 14"],
            &["Chapter 1. Introduction … 1", "1.1. Background … 2", "1.2. Aims … 4", "Chapter 2. Methods … 7", "2.1. Materials … 7", "2.2. Table of drugs … 9"],
        ];
        for b in books {
            assert_eq!(run(b).0, plain(b));
        }
    }

    /// Mục lục ngẫu nhiên, làm hỏng số giống cách bộ đọc hay hỏng, rồi xem sửa lại được bao nhiêu.
    #[test]
    fn noisy_numbers_are_recovered_and_clean_ones_survive() {
        let mut seed = 7u32;
        let mut roll = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % n
        };
        let (mut all, mut hurt, mut back, mut broken) = (0, 0, 0, 0);
        for _ in 0..25 {
            let (mut good, mut bad, mut page_no) = (Vec::new(), Vec::new(), 1);
            for c in 1..=3 + roll(3) {
                let mut put = |label: &str, num: String, roll: &mut dyn FnMut(u32) -> u32| {
                    page_no += roll(4);
                    let mut noisy = String::new();
                    for (i, ch) in num.chars().enumerate() {
                        match ch {
                            '.' if i + 1 < num.len() && roll(10) < 4 => {}
                            '2' if roll(10) < 2 => noisy.push('1'),
                            '1' if roll(20) < 1 => noisy.push('l'),
                            ch => noisy.push(ch),
                        }
                    }
                    good.push(format!("{label}{num} Tên mục … {page_no}"));
                    bad.push(format!("{label}{noisy} Tên mục … {page_no}"));
                };
                put("CHƯƠNG ", format!("{c}."), &mut roll);
                for a in 1..=2 + roll(4) {
                    put("", format!("{c}.{a}."), &mut roll);
                    let subs = if roll(2) == 0 { 0 } else { 2 + roll(3) };
                    for b in 1..=subs {
                        put("", format!("{c}.{a}.{b}."), &mut roll);
                    }
                }
            }
            let (g, b): (Vec<&str>, Vec<&str>) = (good.iter().map(String::as_str).collect(), bad.iter().map(String::as_str).collect());
            assert_eq!(run(&g).0, plain(&g));
            for ((want, read), got) in plain(&g).iter().zip(plain(&b)).zip(run(&b).0) {
                all += 1;
                hurt += (*want != read) as i32;
                back += (*want != read && *want == got) as i32;
                broken += (*want == read && *want != got) as i32;
            }
        }
        println!("{all} mục, hỏng {hurt}, sửa lại đúng {back}, làm hỏng thêm {broken}");
        assert!(back * 100 >= hurt * 97 && broken * 200 <= all, "{back}/{hurt}, hỏng thêm {broken}/{all}");
    }

    #[test]
    fn ordinary_pages_are_not_touched() {
        let text = ["31. Cân 5 g gliclazid", "332. Thêm 10 ml nước", "33. Khuấy đều 4 1 phút", "411. Lọc"];
        assert_eq!(run(&text).0, plain(&text));
    }

    #[test]
    fn roman_numerals() {
        assert_eq!((roman("viii"), roman("IX"), roman("iiv"), roman("vì")), (Some(8), Some(9), None, None));
        assert_eq!(to_roman(44), "xliv");
    }
}
