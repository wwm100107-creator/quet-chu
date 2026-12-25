//! Ghép hai lần đọc: mô hình mạnh viết ra câu chữ, bộ đọc phụ cho biết từng từ nằm đâu trên giấy và soi chéo.
//!
//! Mô hình mạnh đôi khi viết một từ nghe hợp lý nhưng khác trên giấy ("điểm đục" thành "điểm đặc"). Bộ đọc phụ đọc
//! từng chữ nên không mắc kiểu lỗi này, vì vậy chỗ nào hai bên khác nhau thì phải xét lại.
use crate::layout::{self, Align, Body, Para, Table};
use crate::markup::{Block, Word, split_error};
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
    math: bool,
    /// Bộ đọc phụ thấy từ này in hoa toàn bộ, còn mô hình thì không.
    loud: bool,
    /// Bộ đọc phụ thấy kiểu đặt dấu khác ("hoá" với "hóa").
    style: Option<String>,
    /// Viết liền với từ đứng trước.
    tight: bool,
    /// Mở đầu một đoạn hoặc một ô bảng.
    head: bool,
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

/// Đối chiếu ngữ cảnh trong cả lô: "chất điện hoạt" đứng một mình giữa hai chục chỗ "chất diện hoạt" thì là đọc nhầm;
/// "THĂM ĐỊNH" còn nghi mà nơi khác có "Thẩm định" đọc chắc chắn thì theo nơi đó. Chỉ xét những từ khác nhau ở dấu, hoặc
/// giống chữ mà một bộ đọc khác thấy.
pub fn context(pages: &mut [&mut Vec<Cell>]) {
    type Pair = (String, String);
    let words = |p: &[Cell]| -> Vec<usize> { (0..p.len()).filter(|&i| !p[i].math && !plain(&p[i].text).is_empty()).collect() };
    // Hai từ đứng cạnh nhau nhưng thuộc hai câu, hai đoạn thì không phải một cụm.
    let apart = |a: &Cell, b: &Cell| b.head || a.text.ends_with(['.', ':', ';', '!', '?', ',', ')', '”']) || b.text.starts_with(['(', '“']);
    // Mỗi cụm hai từ được đọc chắc chắn mấy lần.
    let mut seen: HashMap<Pair, usize> = HashMap::new();
    let mut forms: HashMap<String, std::collections::BTreeSet<String>> = HashMap::new();
    for p in pages.iter() {
        let w = words(p);
        for (k, &i) in w.iter().enumerate() {
            if p[i].doubt > 0 {
                continue;
            }
            let a = plain(&p[i].text);
            if let Some(&j) = w.get(k + 1).filter(|&&j| p[j].doubt == 0 && !apart(&p[i], &p[j])) {
                *seen.entry((a.clone(), plain(&p[j].text))).or_default() += 1;
            }
            forms.entry(vn::bare(&a)).or_default().insert(a);
        }
    }
    // Hai mô hình cùng thiên về từ quen ("điện", "được", "cần"), nên chỗ cả ba giống nhau không phải mẫu công bằng: chữ
    // "diện" đúng gần như luôn có người cãi. Vì vậy đếm thêm mọi chỗ, theo đúng điều bộ đọc phụ nhìn thấy.
    let glimpse = |c: &Cell| c.at.map(|_| plain(c.other.as_ref().unwrap_or(&c.first)));
    let mut bars: HashMap<Pair, usize> = HashMap::new();
    for p in pages.iter() {
        let w = words(p);
        for (k, &i) in w.iter().enumerate() {
            let Some(own) = glimpse(&p[i]) else { continue };
            if let Some(&j) = k.checked_sub(1).map(|n| &w[n]).filter(|&&j| !apart(&p[j], &p[i])) {
                *bars.entry((plain(&p[j].text), format!("{own}<"))).or_default() += 1;
            }
            if let Some(&j) = w.get(k + 1).filter(|&&j| !apart(&p[i], &p[j])) {
                *bars.entry((format!(">{own}"), plain(&p[j].text))).or_default() += 1;
            }
        }
    }
    let barred = |before: Option<&String>, v: &str, after: Option<&String>| {
        let at = |k: Pair| bars.get(&k).copied().unwrap_or(0);
        (before.map_or(0, |b| at((b.clone(), format!("{v}<")))), after.map_or(0, |a| at((format!(">{v}"), a.clone()))))
    };
    // Từ nào được đọc chắc chắn mấy lần trong cả lô.
    let mut solid: HashMap<String, usize> = HashMap::new();
    pages.iter().flat_map(|p| p.iter()).filter(|c| c.doubt == 0).for_each(|c| *solid.entry(plain(&c.text)).or_default() += 1);
    // "kĩ thuật" với "kỹ thuật" là hai cách viết đều đúng: giữ cách của tác giả.
    let spelling = |s: &str| -> Vec<(char, usize)> { s.chars().map(vn::split_tone).map(|(c, t)| (if c == 'y' { 'i' } else { c }, t)).collect() };
    let count = |a: Option<&String>, b: Option<&String>| a.zip(b).and_then(|(a, b)| seen.get(&(a.clone(), b.clone()))).copied().unwrap_or(0);
    for p in pages.iter_mut() {
        let w = words(p);
        let text: Vec<String> = w.iter().map(|&i| plain(&p[i].text)).collect();
        for (k, &i) in w.iter().enumerate() {
            let c = &p[i];
            let before = k.checked_sub(1).filter(|&n| !apart(&p[w[n]], c)).map(|n| &text[n]);
            let after = text.get(k + 1).filter(|_| !apart(c, &p[w[k + 1]]));
            let own = &text[k];
            // Từ của các bộ đọc khác thấy ở đúng chỗ này.
            let heard: Vec<String> = [Some(c.first.clone()), c.other.clone(), c.eye.as_ref().map(|e| e.0.clone())].into_iter().flatten().map(|t| plain(&t)).collect();
            // Cả sách viết như vậy, còn thứ bộ đọc kia thấy thì không có ở đâu khác: nó đọc nhầm, chỉ cần gạch chân.
            let usual = solid.get(own).is_some_and(|n| *n >= 3) && c.sure >= GUESS && own.chars().any(char::is_alphabetic);
            if c.doubt == 2 && usual && plain(&c.first) == *own && heard.iter().all(|h| h == own || !solid.contains_key(h)) {
                p[i].doubt = 1;
            }
            let c = &p[i];
            // Mã như "DP-GLZ-Tab", số và chữ cái lẻ thì không phải chuyện của ngữ cảnh.
            if own.chars().count() < 2 || !vn::core(&c.text).chars().all(char::is_alphabetic) {
                continue;
            }
            // Còn nghi nhưng cả cụm trước lẫn cụm sau đều quen thuộc trong sách thì chỉ cần gạch chân.
            let support = |v: &String| (count(before, Some(v)), count(Some(v), after));
            let mine = support(own);
            let sure = c.doubt == 0;
            // Có một bộ đọc khác đồng ý với chữ đang có: hai trên ba, ngữ cảnh không đủ sức cãi lại.
            let backed = plain(&c.first) == *own && (c.eye.as_ref().is_some_and(|e| e.1 >= CLEAR && plain(&e.0) == *own) || c.at.is_some() && c.other.as_ref().is_none_or(|o| plain(o) == *own));
            let mut keys: Vec<String> = vec![vn::bare(own)];
            keys.extend(heard.iter().map(|t| vn::bare(t)));
            keys.dedup();
            let best = keys
                .iter()
                .filter_map(|b| forms.get(b))
                .flatten()
                .filter(|v| *v != own && vn::is_syllable(v) && spelling(v) != spelling(own))
                .map(|v| (if v.replace('đ', "d") == own.replace('đ', "d") { barred(before, v, after) } else { support(v) }, v))
                .filter(|((l, r), v)| {
                    if v.replace('đ', "d") == own.replace('đ', "d") {
                        let (total, mine) = (l + r, barred(before, own, after));
                        return match glimpse(c) {
                            // Bộ đọc phụ thấy khác chữ đang có, và ở những chỗ khác nó cũng thường thấy như vậy.
                            Some(t) if t == **v => total >= 2 && total >= mine.0 + mine.1,
                            // Nó thấy đúng chữ đang có, mô hình thấy khác: theo số đông của cụm này, trừ chính chỗ đang xét.
                            Some(_) if heard.contains(v) => total >= 2 && total >= 2 * (mine.0.saturating_sub(1) + mine.1.saturating_sub(1)),
                            // Cả ba cùng thấy như nhau: chỉ sửa khi cụm trước lẫn cụm sau đều hiếm khi như vậy. "Điện tích" nằm
                            // giữa nhiều "diện tích" thì từ đứng trước nó vẫn khác.
                            _ => total >= 6 && (before.is_none() || *l > 0 && *l >= 4 * mine.0.saturating_sub(1)) && (after.is_none() || *r > 0 && *r >= 4 * mine.1.saturating_sub(1)),
                        };
                    }
                    // "Cần chính xác 20 mg": hai mô hình thấy vậy, nhưng nơi khác bộ đọc phụ gần như luôn thấy "cân chính xác", và
                    // có vài nơi cả ba cùng thấy. Thiếu vế sau thì có thể chính nó nhìn nhầm mãi một kiểu ("vì tinh thể").
                    let saw = |w: &str| {
                        let (b, here) = (barred(before, w, after), (glimpse(c).as_deref() == Some(w)) as usize);
                        (b.0.saturating_sub(here), b.1.saturating_sub(here))
                    };
                    let (theirs, ours) = (saw(v), saw(own));
                    let most = |v: usize, own: usize, v2: usize, own2: usize, all: usize, all_own: usize| v >= 3 && v >= 4 * own && own2 <= v2 && all >= 2 && all >= 2 * all_own.saturating_sub(sure as usize);
                    if heard.contains(v) && vn::bare(v) == vn::bare(own) && !caps(&c.text) && (most(theirs.0, ours.0, theirs.1, ours.1, *l, mine.0) || most(theirs.1, ours.1, theirs.0, ours.0, *r, mine.1)) {
                        return true;
                    }
                    // Chính chỗ đang xét cũng đã được đếm vào, trừ ra.
                    let (total, now) = (l + r, if sure { mine.0.saturating_sub(1) + mine.1.saturating_sub(1) } else { mine.0 + mine.1 });
                    // Dấu thì phải có ít nhất một bộ đọc thấy khác, vì "dung dịch thử" với "dung dịch thu được" đều là chữ đúng.
                    if backed && !hook_missed(v, own) {
                        return false;
                    }
                    // Cái móc của dấu hỏi thì cả ba cùng có thể nhìn sót: "phân từ" lẻ loi giữa nhiều chỗ "phân tử".
                    let less = |n: usize| n.saturating_sub(sure as usize);
                    let one_side = |v: usize, own: usize, v2: usize, own2: usize| v >= 3 && less(own) * 3 <= v && less(own2) <= v2;
                    if hook_missed(v, own) && (one_side(*l, mine.0, *r, mine.1) || one_side(*r, mine.1, *l, mine.0)) {
                        return true;
                    }
                    let common = heard.contains(v) && total >= 6 && total >= 8 * now.max(1) && (*l > 0 || before.is_none()) && (*r > 0 || after.is_none());
                    common || !sure && now == 0 && total > 0
                })
                .max_by_key(|((l, r), _)| l + r);
            if let Some(((l, r), v)) = best {
                // Mới có một nơi làm chứng mà không bộ đọc nào thấy đúng như vậy thì sửa nhưng vẫn tô vàng.
                let firm = (l + r >= 2 || heard.contains(v)) && !(sure && hook_missed(v, own));
                let v = v.clone();
                p[i].take(&v);
                p[i].doubt = if firm { 1 } else { 2 };
            } else if !sure && (mine.0 > 0 || before.is_none()) && (mine.1 > 0 || after.is_none()) && mine.0 + mine.1 >= 4 {
                p[i].doubt = p[i].doubt.min(1);
            }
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
        let Some(j) = hit.filter(|_| !c.math) else { continue };
        let (l, t, w) = m.parts[j];
        let w = if glued(&c.first, w) { c.first.clone() } else { w.to_string() };
        let (p, w) = (sure[l][t], w.as_str());
        c.eye = Some((w.to_string(), p));
        let (mine, eye) = (plain(&c.first), plain(w));
        let other = c.other.as_ref().map(|o| plain(o));
        // Bộ đọc phụ đồng ý với mô hình, khác mô hình, hay không thấy từ này.
        let backed = c.at.is_some() && other.is_none();
        let clear = p >= CLEAR && (vn::is_syllable(vn::core(w)) || vn::is_number(vn::core(w)));
        if eye == mine {
            // "Natri HYDROXYD": mô hình viết thường một từ mà cả hai bên soi đều thấy in hoa.
            if c.loud && caps(w) && c.text == c.first {
                c.text = c.first.to_uppercase();
            }
            // Chép đúng kiểu đặt dấu trên giấy khi hai bên soi cùng thấy.
            if c.text == c.first && c.style.as_ref().is_some_and(|s| *s == vn::core(w).to_lowercase() && *s != vn::core(&c.first).to_lowercase()) {
                c.take(w);
            }
            c.caught = false;
            c.doubt = if backed || other.is_none() {
                (c.sure < 0.5) as u8
            } else if plain(&c.text) == mine {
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
            let weak = cut || caps(&c.first) && vn::bare(&eye) == vn::bare(&mine) ;
            let hook = hook_missed(&c.first, w);
            // Mô hình hay thêm gạch vào chữ d ("dập viên" thành "đập viên"): hai bên cùng thấy không có gạch là đủ.
            let bar = mine != eye && mine.replace('đ', "d") == eye && p >= 0.7;
            if !weak && if hook { clear } else { c.sure < GUESS || clear || bar } {
                c.take(w);
                c.doubt = if hook { 2 } else { 1 };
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

/// Mô hình thấy dấu hỏi, bên kia thấy dấu huyền hoặc không thấy dấu: "điện tử" với "điện từ". Cái móc nhỏ của dấu hỏi là
/// chỗ cả hai bộ đọc phụ cùng hay nhìn nhầm; nhưng cũng có khi chúng đúng ("bảo chế" thật ra là "bào chế"). Vì vậy chúng phải rất
/// chắc mới được sửa, và chỗ sửa vẫn phải tô vàng.
fn hook_missed(mine: &str, theirs: &str) -> bool {
    let (a, b): (Vec<_>, Vec<_>) = (plain(mine).chars().map(vn::split_tone).collect(), plain(theirs).chars().map(vn::split_tone).collect());
    a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| x.0 == y.0) && a.iter().zip(&b).any(|(x, y)| x.1 == 3 && y.1 < 2)
}

/// Chữ nằm trong công thức nhiều tầng thì không bộ đọc nào soi giúp được, nhưng cặp d với đ vẫn suy ra được từ cả sách:
/// "Nồng độ chất điện hoạt" dưới mẫu số cũng là "chất diện hoạt". Sửa cả chữ trên màn hình lẫn LaTeX dùng để xuất Word.
pub fn formulas(pages: &mut [(&mut Vec<Cell>, &mut Vec<Block>)]) {
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    for (cells, _) in pages.iter() {
        for w in cells.windows(2).filter(|w| w.iter().all(|c| !c.math && c.doubt < 2) && !w[1].head) {
            *seen.entry((plain(&w[0].text), plain(&w[1].text))).or_default() += 1;
        }
    }
    let known = |a: &str, b: &str| seen.get(&(plain(a), plain(b))).copied().unwrap_or(0);
    for (cells, blocks) in pages.iter_mut() {
        for (text, latex) in blocks.iter_mut().flat_map(|b| &mut b.tall) {
            let words: Vec<String> = text.split(' ').map(Into::into).collect();
            for w in words.windows(2) {
                for k in 0..2 {
                    let (a, b) = (vn::core(&w[0]), vn::core(&w[1]));
                    let other = w[k].replace('đ', "d");
                    let fixed = if k == 0 { known(&other, b) } else { known(a, &other) };
                    if other == w[k] || !vn::is_syllable(vn::core(&other)) || known(a, b) > 0 || fixed < 3 {
                        continue;
                    }
                    let to = if k == 0 { format!("{} {b}", vn::core(&other)) } else { format!("{a} {}", vn::core(&other)) };
                    let from = format!("{a} {b}");
                    (*text, *latex) = (text.replace(&from, &to), latex.replace(&from, &to));
                    for i in 0..cells.len().saturating_sub(1) {
                        if cells[i].math && cells[i + 1].math && cells[i].text == w[0] && cells[i + 1].text == w[1] {
                            cells[i + k].text = other.clone();
                        }
                    }
                }
            }
        }
    }
}

/// Bộ đọc kia thấy đúng từ này nhưng đọc dính với từ bên cạnh: "0,04x" với "y=0,04x", "10." với "10.J.". Đó là đồng ý, đem
/// thay vào thì thành "y = y=0,04x".
fn glued(mine: &str, theirs: &str) -> bool {
    let (a, b) = (vn::core(mine).to_lowercase(), vn::core(theirs).to_lowercase());
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    !a.is_empty() && b.len() > a.len() && b.match_indices(&a).any(|(i, _)| edge(b[..i].chars().next_back()) && edge(b[i + a.len()..].chars().next()))
}

/// Bỏ dấu câu hai đầu, viết thường, chỉ số nhỏ về chữ số thường. "hoà" với "hòa" là một; "60°C" với "60" (đơn vị in rời) cũng là
/// một.
fn plain(w: &str) -> String {
    const PLACES: [(&str, &str); 15] = [
        ("oà", "òa"), ("oá", "óa"), ("oả", "ỏa"), ("oã", "õa"), ("oạ", "ọa"), ("oè", "òe"), ("oé", "óe"), ("oẻ", "ỏe"), ("oẽ", "õe"), ("oẹ", "ọe"), ("uỳ", "ùy"), ("uý", "úy"), ("uỷ", "ủy"), ("uỹ", "ũy"), ("uỵ", "ụy"),
    ];
    let w = w.split('°').next().unwrap_or(w);
    let down = |c: char| "₀₁₂₃₄₅₆₇₈₉".chars().position(|x| x == c).or("⁰¹²³⁴⁵⁶⁷⁸⁹".chars().position(|x| x == c)).map_or(c, |i| (b'0' + i as u8) as char);
    let s: String = w.chars().map(down).flat_map(char::to_lowercase).collect();
    let s: String = s.chars().filter(|c| c.is_alphanumeric()).collect();
    match PLACES.iter().find(|p| s.ends_with(p.0)) {
        Some(p) if !s.starts_with('q') => format!("{}{}", &s[..s.len() - p.0.len()], p.1),
        _ => s,
    }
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
        lines.iter().enumerate().flat_map(|(l, ts)| ts.iter().enumerate().flat_map(move |(t, k)| k.text.split_whitespace().flat_map(split_error).map(move |w| (l, t, w)))).filter(|p| !plain(p.2).is_empty()).collect();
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
        let mut c = Cell { text: w.text.clone(), first: w.text.clone(), sure: w.sure, doubt: 0, at: None, other: None, firm: false, eye: None, caught: false, math: w.math, loud: false, style: None, tight: w.tight, head: false };
        if w.math {
            // Phân số, dấu tổng: hai bộ đọc kia đọc theo dòng nên không so được, chỉ còn cách tin mức chắc chắn của mô hình.
            c.doubt = if w.sure < 0.5 { 2 } else { 0 };
            cells.push(c);
            continue;
        }
        if plain(&w.text).is_empty() {
            cells.push(c);
            continue;
        }
        match hit[i] {
            None => c.doubt = if w.sure > 0.97 { 1 } else { 2 },
            Some(j) => {
                let (l, t, other) = parts[j];
                c.at = Some((l, t));
                c.loud = caps(other) && !caps(&w.text);
                if plain(other) == plain(&w.text) && !vn::core(other).eq_ignore_ascii_case(vn::core(&w.text)) && vn::is_syllable(vn::core(other)) {
                    c.style = Some(vn::core(other).to_lowercase());
                }
                if plain(other) != plain(&w.text) && !glued(&w.text, other) {
                    c.other = Some(other.to_string());
                    let (a, b) = (vn::core(&w.text), vn::core(other));
                    // Bộ đọc phụ mà phải nhờ soi dấu mới ra từ này thì ý kiến của nó về dấu không đủ nặng.
                    // Bước sửa số mục lục có thể đã tách hay gộp từ trong dòng, nên tìm theo chỗ đứng chứ không theo thứ tự.
                    let now = &lines[l][t];
                    let untouched = raw.get(l).is_some_and(|r| r.iter().any(|w| w.x0 == now.x0 && w.text == now.text));
                    let firm = untouched || vn::bare(a) != vn::bare(b);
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
    let mut at = 0;
    for l in blocks.iter().flat_map(|b| &b.lines) {
        let mut starts: Vec<usize> = if l.soft { Vec::new() } else { vec![0] };
        l.slots.iter().fold(0, |n, s| { starts.push(n); n + s.n });
        starts.push(l.words.len());
        starts.into_iter().filter_map(|n| cells.get(at + n).map(|_| at + n)).collect::<Vec<_>>().into_iter().for_each(|i| cells[i].head = true);
        at += l.words.len() + l.tail.len();
    }
    // "26,12 ± 3,33" trên giấy in liền hay rời thì theo bộ đọc phụ: nó đọc theo khoảng trống thật.
    for i in 1..cells.len().saturating_sub(1) {
        if let ("±", Some(a), Some(b)) = (cells[i].text.as_str(), cells[i - 1].at, cells[i + 1].at) {
            let joined = a == b && lines[a.0][a.1].text.contains('±') && !lines[a.0][a.1].text.contains(' ');
            (cells[i].tight, cells[i + 1].tight) = (joined, joined);
        }
    }
    // Vài từ liền nhau, đọc rõ, mà mô hình không có: có thể nó bỏ sót cả dòng. Chữ nằm trong hình thì đã có hình.
    let drawn = |j: usize| {
        let t = &lines[parts[j].0][parts[j].1];
        let (x, y) = ((t.x0 + t.x1) * 0.5 / size.0, (t.y0 + t.y1) * 0.5 / size.1);
        blocks.iter().filter(|b| b.is_picture()).any(|b| x > b.bbox[0] - 0.03 && x < b.bbox[2] + 0.03 && y > b.bbox[1] - 0.02 && y < b.bbox[3] + 0.02)
    };
    let mut lost = Vec::new();
    let mut run: Vec<&str> = Vec::new();
    for j in 0..=parts.len() {
        if j < parts.len() && free[j] && !drawn(j) && good(j) && lines[parts[j].0][parts[j].1].doubt < 2 && theirs[j].chars().count() > 1 {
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
    let mut c = w.chars();
    match c.next() {
        _ if caps(like) => w.to_uppercase(),
        Some(a) if like.starts_with(char::is_uppercase) && a.is_lowercase() => a.to_uppercase().chain(c).collect(),
        _ => w.to_string(),
    }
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

    /// Dòng đầu của đoạn cách lề trái bao nhiêu, tính theo phần của bề ngang khối chữ. Lề được đo theo từng độ cao nên
    /// trang chụp xéo không làm các đoạn bên dưới thụt dần vào trong.
    /// `x`, `y`: chỗ của chữ đầu tiên.
    fn indent(&self, x: f32, y: f32) -> f32 {
        let width = self.right.0 - self.left.0 + (self.right.1 - self.left.1) * y;
        let gap = x - self.left.0 - self.left.1 * y;
        if gap < 1.2 * self.letter { 0.0 } else { (gap / width.max(self.letter * 8.0)).clamp(0.0, 0.5) }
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

/// `cut` cắt một vùng của trang màu làm hình minh hoạ; không có gì đáng cắt thì trả về `None`.
#[allow(clippy::too_many_arguments)]
pub fn paras(blocks: &[Block], cells: &[Cell], lines: &[Vec<Token>], size: (f32, f32), letter: f32, keep_lines: bool, cut: &dyn Fn([f32; 4]) -> Option<image::RgbImage>) -> Vec<Para> {
    let edges = Edges::new(lines, letter);
    let body: Vec<&Block> = blocks.iter().filter(|b| b.bbox[2] - b.bbox[0] > 0.35).collect();
    let edge = |f: fn(&Block) -> f32, m: fn(f32, f32) -> f32, d: f32| body.iter().map(|b| f(b)).reduce(m).unwrap_or(d);
    let (left, right) = (edge(|b| b.bbox[0], f32::min, 0.1), edge(|b| b.bbox[2], f32::max, 0.9));
    let width = (right - left).max(0.2);
    let mut it = cells.iter();
    let mut out: Vec<Para> = Vec::new();
    for b in blocks {
        if b.is_picture() {
            if let Some(im) = cut(b.bbox) {
                out.push(Para { body: Body::Picture(im.into()), align: Align::Center, span: (b.bbox[1], b.bbox[3]), ..Default::default() });
            }
            continue;
        }
        let toc = b.lines.iter().any(|l| !l.tail.is_empty());
        let count = b.lines.len() as f32;
        // Bảng đang dựng dở là bảng thứ mấy.
        let mut table = None;
        for (n, l) in b.lines.iter().enumerate() {
            let words: Vec<&Cell> = it.by_ref().take(l.words.len()).collect();
            let tail: Vec<&Cell> = it.by_ref().take(l.tail.len()).collect();
            if !l.slots.is_empty() {
                let mut from = words.iter();
                let row: Vec<layout::Cell> = l.slots.iter().map(|s| cell(s, &from.by_ref().take(s.n).copied().collect::<Vec<_>>())).collect();
                let h = (b.bbox[3] - b.bbox[1]) / count;
                match out.last_mut() {
                    Some(Para { body: Body::Table(t), span, .. }) if table == Some(l.table) => {
                        t.rows.push(row);
                        span.1 = b.bbox[1] + h * (n + 1) as f32;
                    }
                    _ => out.push(Para { body: Body::Table(Table { rows: vec![row] }), align: Align::Center, span: (b.bbox[1] + h * n as f32, b.bbox[1] + h * (n + 1) as f32), ..Default::default() }),
                }
                table = Some(l.table);
                continue;
            }
            table = None;
            let mut text = String::new();
            let mut row = None;
            for c in &words {
                let here = c.at.map(|a| a.0);
                if !text.is_empty() && !c.tight {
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
            } else if let Some(e) = &edges {
                // Bộ đọc phụ có thể sót chữ đầu dòng, khung của mô hình thì hơi xê dịch: hai bên cùng thấy thụt mới là thụt.
                let first = words.first().and_then(|c| c.at).map(|(l, t)| (lines[l][t].x0, (lines[l][t].y0 + lines[l][t].y1) * 0.5));
                let frame = (b.bbox[0] * size.0, span.0 * size.1);
                match (first, n) {
                    (Some(p), 0) if !toc => e.indent(p.0.min(frame.0), p.1),
                    (Some(p), _) => e.indent(p.0, p.1),
                    (None, _) => e.indent(frame.0, frame.1),
                }
            } else if toc {
                spots.first().map_or(0.0, |t| ((t.x0 / size.0 - b.bbox[0]) / width).clamp(0.0, 0.3))
            } else {
                gl.clamp(0.0, 0.5)
            };
            // Trang chụp xéo làm lề trôi đi một chút, đó không phải thụt lề.
            let indent = if indent > if toc { 0.015 } else { 0.03 } { indent } else { 0.0 };
            let math = b.tall.iter().filter(|m| text.contains(&m.0)).cloned().collect();
            // "TÀI LIỆU THAM KHẢO" ở cuối mục lục, không có số trang, vẫn là một dòng của mục lục.
            let listed = out.last().is_some_and(|p| p.text.contains('\t'));
            let level = if toc || listed { 0 } else { layout::level(&text, l.bold || b.label == "Section-Header") };
            out.push(Para { body: Body::Text, level, math, text, align, bold: l.bold || level > 0 && b.label == "Section-Header", indent, span, doubts });
        }
    }
    // Trang toàn hình có quá ít dòng chữ để đo lề. Nhãn "(a)" đứng riêng ngay trên hình thì nằm giữa như chính hình đó.
    for i in 1..out.len() {
        let label = |t: &str| t.strip_prefix('(').and_then(|t| t.strip_suffix(')')).is_some_and(|t| t.chars().count() == 1 && t.chars().all(char::is_alphanumeric));
        if matches!(out[i].body, Body::Picture(_)) && label(out[i - 1].text.trim()) {
            (out[i - 1].align, out[i - 1].indent) = (Align::Center, 0.0);
        }
    }
    // Bảng một cột không phải là bảng, chỉ là chữ đóng khung.
    for p in &mut out {
        if let Body::Table(t) = &p.body {
            if t.rows.iter().all(|r| r.len() < 2) {
                p.text = t.rows.iter().flatten().map(|c| c.text.as_str()).collect::<Vec<_>>().join("\n");
                p.doubts = t.rows.iter().flatten().flat_map(|c| c.doubts.clone()).collect();
                p.align = Align::Left;
                p.body = Body::Text;
            }
        }
    }
    out
}

/// Một ô bảng. Không ghi rõ canh lề thì tiêu đề và số ở giữa, chữ ở bên trái, như sách vẫn trình bày.
fn cell(s: &crate::markup::Slot, words: &[&Cell]) -> layout::Cell {
    let text = words.iter().enumerate().map(|(i, c)| format!("{}{}", if i > 0 && !c.tight { " " } else { "" }, c.text)).collect::<String>();
    let number = !text.is_empty() && text.chars().filter(|c| c.is_alphabetic()).count() * 3 < text.chars().filter(|c| c.is_ascii_digit()).count();
    layout::Cell {
        cols: s.cols,
        rows: s.rows,
        bold: s.bold,
        align: s.align.unwrap_or(if s.bold || number { Align::Center } else { Align::Left }),
        doubts: words.iter().filter(|c| c.doubt > 0).map(|c| (c.text.clone(), c.doubt)).collect(),
        text,
    }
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
    fn the_rest_of_the_book_settles_a_doubtful_word() {
        let read = |mine: &[(&str, f32)], theirs: &str| {
            let b = page(mine);
            let l = [line(0.0, theirs)];
            let (mut c, _) = attach1(&b, &l);
            confer(&mut c, &b, &l, &[vec![0.97; l[0].len()]], (1000.0, 1000.0));
            c
        };
        let good = read(&[("Thẩm", 1.0), ("định", 1.0), ("kích", 1.0), ("thước", 1.0), ("hạt", 1.0)], "Thẩm định kích thước hạt");
        let caps = read(&[("THĂM", 0.8), ("ĐỊNH", 1.0), ("KÍCH", 1.0), ("THƯƠNG", 0.8), ("TIỂU", 1.0)], "THẢM ĐỊNH KÍCH THƯƠC TIỂU");
        assert!(caps[0].doubt == 2);
        let unsure = read(&[("chất", 1.0), ("điện", 1.0), ("hoạt", 1.0)], "chất diện hoạt");
        let many: Vec<Vec<Cell>> = (0..6).map(|_| read(&[("chất", 1.0), ("diện", 1.0), ("hoạt", 1.0)], "chất diện hoạt")).collect();
        let one = read(&[("Chất", 1.0), ("điện", 1.0), ("hoạt", 1.0), ("hoá", 1.0), ("học", 1.0)], "Chất điện hoạt hoá học");
        let mut all = many;
        all.extend([good, caps, one, unsure]);
        context(&mut all.iter_mut().collect::<Vec<_>>());
        let t = |c: &[Cell]| c.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join(" ");
        assert_eq!(t(&all[7]), "THẨM ĐỊNH KÍCH THƯỚC TIỂU");
        assert_eq!(t(&all[8]), "Chất diện hoạt hoá học");
        assert_eq!(all[8][1].doubt, 1);
        assert_eq!((t(&all[9]).as_str(), all[9][1].doubt), ("chất diện hoạt", 1));
        // Cả ba bộ đọc đều thấy "thử" thì cụm "thu được" có hay gặp tới đâu cũng không được đè lên.
        let mut book: Vec<Vec<Cell>> = (0..9).map(|_| read(&[("dịch", 1.0), ("thu", 1.0), ("được", 1.0)], "dịch thu được")).collect();
        book.push(read(&[("dịch", 1.0), ("thử", 1.0), ("được", 1.0), ("xác", 1.0)], "dịch thử được xác"));
        context(&mut book.iter_mut().collect::<Vec<_>>());
        assert_eq!(t(&book[9]), "dịch thử được xác");
        // Đầu câu thì chỉ dựa vào từ đứng sau.
        let mut book: Vec<Vec<Cell>> = (0..3).map(|_| read(&[("Cân", 1.0), ("chính", 1.0), ("xác", 1.0)], "Cân chính xác")).collect();
        book.push(read(&[("0,1N.", 1.0), ("Cần", 0.8), ("chính", 1.0), ("xác", 1.0)], "0,1N. Cân chính xác"));
        context(&mut book.iter_mut().collect::<Vec<_>>());
        assert_eq!(t(&book[3]), "0,1N. Cân chính xác");
        // Chỉ có một chỗ khác thì chưa đủ để sửa một từ cả ba bộ đọc đều thấy.
        let mut two = [read(&[("bằng", 1.0), ("cách", 1.0)], "bằng cách"), read(&[("bảng", 1.0), ("cách", 1.0)], "bảng cách")];
        context(&mut two.iter_mut().collect::<Vec<_>>());
        assert_eq!(t(&two[1]), "bảng cách");
    }

    #[test]
    fn a_word_both_models_prefer_yields_to_the_rest_of_the_book() {
        let read = |mine: &str, theirs: &str, eye: &str| {
            let b = page(&mine.split(' ').map(|w| (w, 1.0)).collect::<Vec<_>>());
            let (mut c, _) = attach1(&b, &[line(0.0, theirs)]);
            let e = [line(0.0, eye)];
            confer(&mut c, &b, &e, &[vec![0.95; e[0].len()]], (1000.0, 1000.0));
            c
        };
        let mut book: Vec<Vec<Cell>> = (0..3).map(|_| read("cân chính xác", "cân chính xác", "cân chính xác")).collect();
        book.extend((0..4).map(|_| read("Cần chính xác", "Cân chính xác", "Cần chính xác")));
        // "Cần" thật thì vẫn là "cần".
        book.push(read("không cần thiết", "không cần thiết", "không cần thiết"));
        // Bộ đọc phụ nhìn nhầm mãi một kiểu mà không mô hình nào từng đồng ý thì không nghe theo.
        book.extend((0..5).map(|_| read("các vi tinh thể", "các vì tinh thể", "các vi tinh thể")));
        context(&mut book.iter_mut().collect::<Vec<_>>());
        let got: Vec<String> = book.iter().map(|c| c.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join(" ")).collect();
        assert!(got[3..7].iter().all(|t| t == "Cân chính xác"), "{got:?}");
        assert_eq!(got[7], "không cần thiết");
        assert!(got[8..].iter().all(|t| t == "các vi tinh thể"), "{got:?}");
    }

    #[test]
    fn a_line_split_after_the_first_reading_is_still_compared() {
        // Bộ đọc phụ đọc dính "4.1.Độ"; bước sửa mục lục tách ra nên dòng dài hơn lúc đầu.
        let b = page(&[("4.1.", 1.0), ("Chất", 1.0), ("điện", 1.0)]);
        let now = vec![line(0.0, "4.1. Chất diện")];
        let mut before = now.clone();
        before[0].remove(0);
        before[0][0].text = "4.1.Chất".into();
        let (c, _) = attach(&b, &now, &before, (1000.0, 1000.0));
        assert_eq!(c[2].text, "diện");
    }

    #[test]
    fn barred_d_follows_the_reader_without_a_bias() {
        // Hai mô hình luôn viết "điện", bộ đọc phụ thấy `theirs`.
        let read = |mine: &str, theirs: &str, eye: &str| {
            let b = page(&mine.split(' ').map(|w| (w, 1.0)).collect::<Vec<_>>());
            let (mut c, _) = attach1(&b, &[line(0.0, theirs)]);
            let e = [line(0.0, eye)];
            confer(&mut c, &b, &e, &[vec![0.8; e[0].len()]], (1000.0, 1000.0));
            c
        };
        let t = |c: &[Cell]| c.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join(" ");
        let mut book: Vec<Vec<Cell>> = (0..9).map(|_| read("chất điện hoạt", "chất diện hoạt", "chất điện hoạt")).collect();
        // Vài chỗ cả ba cùng nhầm không được lôi chín chỗ đúng theo.
        book.extend((0..3).map(|_| read("chất điện hoạt", "chất điện hoạt", "chất điện hoạt")));
        // "Điện tử" thì mô hình đúng, bộ đọc phụ nhìn sót cái gạch một lần.
        book.extend((0..3).map(|_| read("hiển vi điện tử quét", "hiển vi điện tử quét", "hiển vi điện tử quét")));
        book.push(read("hiển vi điện tử quét", "hiển vi diện tử quét", "hiển vi điện tử quét"));
        // "Diện tích" có nhiều, "điện tích" có một, cả hai đều đúng.
        book.extend((0..8).map(|_| read("tăng diện tích bề", "tăng diện tích bề", "tăng diện tích bề")));
        book.push(read("mang điện tích âm", "mang điện tích âm", "mang điện tích âm"));
        context(&mut book.iter_mut().collect::<Vec<_>>());
        let got: Vec<String> = book.iter().map(|c| t(c)).collect();
        assert!(got[..12].iter().all(|t| t == "chất diện hoạt"), "{got:?}");
        assert!(got[12..16].iter().all(|t| t == "hiển vi điện tử quét"), "{got:?}");
        assert_eq!((got[16].as_str(), got[24].as_str()), ("tăng diện tích bề", "mang điện tích âm"));
    }

    #[test]
    fn words_run_together_by_another_reader_are_not_a_disagreement() {
        let v = vote3(&[("7,4:", 1.0), ("y", 1.0), ("=", 1.0), ("0,04x", 0.6), ("11.", 0.9), ("Jalay", 1.0)], "7,4: y=0,04x 11.Jalay", "7,4: y=0,04x 11.Jalay");
        assert_eq!(v.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["7,4:", "y", "=", "0,04x", "11.", "Jalay"]);
        assert!(glued("0,04x", "y=0,04x") && glued("10.", "10.J.") && !glued("an", "tan") && !glued("5", "15") && !glued("MC", "MC"));
    }

    #[test]
    fn words_inside_a_formula_follow_the_book() {
        let l = |s: &str| s.chars().map(|c| (c, 1.0)).collect::<Vec<_>>();
        let b = markup::parse(&l("<p>χ = <math>\\frac{X}{\\text{Nồng độ chất điện hoạt}}</math></p>"));
        let (c, _) = attach1(&b, &[line(0.0, "χ =")]);
        let mut all: Vec<(Vec<Cell>, Vec<Block>)> = (0..3).map(|_| { let b = page(&[("chất", 1.0), ("diện", 1.0), ("hoạt", 1.0)]); (attach1(&b, &[line(0.0, "chất diện hoạt")]).0, b) }).collect();
        all.push((c, b));
        formulas(&mut all.iter_mut().map(|(c, b)| (c, b)).collect::<Vec<_>>());
        let (c, b) = &all[3];
        let p = paras(b, c, &[line(0.0, "χ =")], (1000.0, 1000.0), 20.0, false, &|_| None);
        assert_eq!(p[0].text, "χ = X/(Nồng độ chất diện hoạt)");
        assert_eq!(p[0].math, [("X/(Nồng độ chất diện hoạt)".to_string(), "\\frac{X}{\\text{Nồng độ chất diện hoạt}}".to_string())]);
    }

    #[test]
    fn known_weak_spots_of_the_two_other_readers() {
        let t = |v: Vec<(String, u8)>| v.into_iter().map(|c| (c.0, c.1)).collect::<Vec<_>>();
        // Cả hai cùng nhìn sót cái móc của dấu hỏi: có sửa theo cũng phải tô vàng...
        let v = t(vote3(&[("điện", 1.0), ("tử", 0.51), ("quét", 1.0)], "điện từ quét", "điện từ quét"));
        assert_eq!(v[1], ("từ".to_string(), 2));
        // ...và nơi khác trong sách đọc chắc "điện tử quét" thì lấy lại chữ của mô hình.
        let read = |mine: &[(&str, f32)], theirs: &str| {
            let b = page(mine);
            let l = [line(0.0, theirs)];
            let (mut c, _) = attach1(&b, &l);
            confer(&mut c, &b, &l, &[vec![0.97; l[0].len()]], (1000.0, 1000.0));
            c
        };
        let mut all = [read(&[("điện", 1.0), ("tử", 1.0), ("quét", 1.0)], "điện tử quét"), read(&[("điện", 1.0), ("tử", 0.51), ("quét", 1.0)], "điện từ quét")];
        context(&mut all.iter_mut().collect::<Vec<_>>());
        assert_eq!(all[1][1].text, "tử");
        // Ngược lại, chúng thấy dấu hỏi mà mô hình không thấy thì tin được.
        assert_eq!(vote3(&[("tinh", 1.0), ("thùy", 0.6)], "tinh thủy", "tinh thủy")[1].0, "thủy");
        assert_eq!(vote3(&[("giả", 1.0), ("được", 1.0)], "giả dược", "giả dược")[1].0, "dược");
        // Kiểu đặt dấu và đơn vị in rời không phải là khác nhau.
        let v = vote3(&[("Hòa", 1.0), ("tan", 1.0), ("60°C.", 1.0)], "Hoà tan 60 °C.", "Hoà tan 60 °C.");
        assert!(v.iter().all(|c| c.1 == 0), "{v:?}");
        assert_eq!((v[0].0.as_str(), plain("quý"), plain("hoàn")), ("Hoà", "quý".to_string(), "hoàn".to_string()));
        // Cả ba cùng nhìn sót cái móc, nhưng trong sách toàn là "phân tử": sửa và tô vàng. "từ từ" thì không đụng tới.
        let mut book: Vec<Vec<Cell>> = (0..4).map(|_| read(&[("các", 1.0), ("phân", 1.0), ("tử", 1.0), ("thuốc", 1.0)], "các phân tử thuốc")).collect();
        book.push(read(&[("với", 1.0), ("phân", 1.0), ("từ", 1.0), ("chất", 1.0)], "với phân từ chất"));
        book.push(read(&[("thêm", 1.0), ("từ", 1.0), ("từ", 1.0), ("vào", 1.0)], "thêm từ từ vào"));
        context(&mut book.iter_mut().collect::<Vec<_>>());
        assert_eq!((book[4][2].text.as_str(), book[4][2].doubt), ("tử", 2));
        assert_eq!(book[5][1].text, "từ");
        // "Kĩ thuật" và "kỹ thuật" cùng đúng: tác giả viết sao giữ vậy.
        let mut book: Vec<Vec<Cell>> = (0..9).map(|_| read(&[("kỹ", 1.0), ("thuật", 1.0)], "kỹ thuật")).collect();
        book.push(attach1(&page(&[("Kĩ", 0.8), ("thuật", 1.0)]), &[line(0.0, "Ki thuật")]).0);
        context(&mut book.iter_mut().collect::<Vec<_>>());
        assert_eq!(book[9][0].text, "Kĩ");
    }

    #[test]
    fn errors_after_a_number_are_compared_piece_by_piece() {
        let l = |s: &str| s.chars().map(|c| (c, 1.0)).collect::<Vec<_>>();
        let b = markup::parse(&l("<p>hạt <math>26,12 \\pm 3,33</math> và 92,0±0,5 trong 100 ± 2%</p>"));
        let lines = [line(0.0, "hạt 26,12±3,33 và 92,0±0,5 trong 100 ± 2%")];
        let (c, _) = attach1(&b, &lines);
        assert!(c.iter().all(|c| c.doubt == 0), "{c:?}");
        let p = paras(&b, &c, &lines, (1000.0, 1000.0), 20.0, false, &|_| None);
        assert_eq!(p[0].text, "hạt 26,12±3,33 và 92,0±0,5 trong 100 ± 2%");
    }

    #[test]
    fn codes_are_left_alone_and_capitals_kept() {
        let read = |mine: &[(&str, f32)], theirs: &str| {
            let b = page(mine);
            let l = [line(0.0, theirs)];
            let (mut c, _) = attach1(&b, &l);
            confer(&mut c, &b, &l, &[vec![0.97; l[0].len()]], (1000.0, 1000.0));
            c
        };
        let mut all: Vec<Vec<Cell>> = (0..8).map(|_| read(&[("viên", 1.0), ("GLZ-Tab", 1.0), ("diện", 1.0), ("hoạt", 1.0)], "viên GLZ-Tab diện hoạt")).collect();
        all.push(read(&[("viên", 1.0), ("DP-GLZ-Tab", 0.6), ("diện", 1.0), ("Điện", 0.6), ("hoạt", 1.0)], "viên GLZ-Tab diện Diên hoạt"));
        context(&mut all.iter_mut().collect::<Vec<_>>());
        assert_eq!((all[8][1].text.as_str(), all[8][3].text.as_str()), ("DP-GLZ-Tab", "Diện"));
    }

    #[test]
    fn capitals_seen_by_both_other_readers_are_restored() {
        let v = vote3(&[("DỊCH", 1.0), ("Natri", 1.0), ("HYDROXYD", 1.0)], "DỊCH NATRI HYDROXYD", "DỊCH NATRI HYDROXYD");
        assert_eq!(v.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["DỊCH", "NATRI", "HYDROXYD"]);
        assert_eq!(v[1].1, 0);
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
        let p = paras(&b, &c, &lines, (1000.0, 1000.0), 20.0, false, &|_| None);
        assert_eq!(p.iter().map(|p| (p.text.as_str(), p.align)).collect::<Vec<_>>(), [("MỤC LỤC", Align::Center), ("Mở đầu\t5", Align::Left), ("Ký tên", Align::Right)]);
        assert_eq!(p[1].span, (0.06, 0.08));
        assert!(p[0].bold && p[0].level == 1 && p[2].level == 0);
    }

    #[test]
    fn a_slanted_margin_is_not_an_indent() {
        let l = |s: &str| s.chars().map(|c| (c, 1.0)).collect::<Vec<_>>();
        // Mười đoạn, lề trái trôi dần sang phải; đoạn thứ sáu thụt vào thật.
        let mut html = String::new();
        let mut lines = Vec::new();
        for i in 0..10 {
            let x = i as f32 * 9.0 + if i == 5 { 110.0 } else { 0.0 };
            html += &format!("<div data-bbox=\"{} {} 900 {}\" data-label=\"Text\"><p>đoạn thứ {i} dài kín cả dòng</p></div>", x as i32, i * 60, i * 60 + 20);
            let mut t = line(i as f32 * 60.0, &format!("đoạn thứ {i} dài kín cả dòng"));
            let n = t.len() as f32;
            let end = 880.0 + i as f32 * 9.0;
            t.iter_mut().enumerate().for_each(|(k, t)| (t.x0, t.x1) = (x + (end - x) * k as f32 / n, x + (end - x) * (k as f32 + 0.8) / n));
            t.last_mut().unwrap().x1 = end;
            lines.push(t);
        }
        let b = markup::parse(&l(&html));
        let (c, _) = attach1(&b, &lines);
        let p = paras(&b, &c, &lines, (1000.0, 1000.0), 20.0, false, &|_| None);
        let got: Vec<bool> = p.iter().map(|p| p.indent > 0.0).collect();
        assert_eq!(got, (0..10).map(|i| i == 5).collect::<Vec<_>>(), "{:?}", p.iter().map(|p| p.indent).collect::<Vec<_>>());
    }

    #[test]
    fn tables_and_pictures_keep_their_place() {
        let l = |s: &str| s.chars().map(|c| (c, 1.0)).collect::<Vec<_>>();
        let b = markup::parse(&l("<div data-bbox=\"100 0 900 40\" data-label=\"Text\"><p>Bảng 1.</p></div><div data-bbox=\"100 50 900 200\" data-label=\"Table\"><table><tr><th>Mẫu</th><th>Độ tan</th></tr><tr><td>Tween 80</td><td>9,04</td></tr></table></div><div data-bbox=\"100 300 900 500\" data-label=\"Figure\"><p>Đồ thị mô tả...</p></div><div data-bbox=\"100 510 900 530\" data-label=\"Caption\"><p>Hình 1.</p></div>"));
        let b: Vec<Block> = b.into_iter().map(|mut b| { if b.is_picture() { b.lines.clear(); } b }).collect();
        let lines = [line(10.0, "Bảng 1."), line(60.0, "Mẫu Độ tan"), line(150.0, "Tween 80 9,04"), line(515.0, "Hình 1.")];
        let (c, _) = attach1(&b, &lines);
        let p = paras(&b, &c, &lines, (1000.0, 1000.0), 20.0, false, &|_| Some(image::RgbImage::new(4, 3)));
        let Body::Table(t) = &p[1].body else { panic!("{:?}", p[1]) };
        assert_eq!(t.lines(), ["Mẫu | Độ tan", "Tween 80 | 9,04"]);
        assert_eq!((t.rows[0][1].align, t.rows[1][0].align, t.rows[1][1].align), (Align::Center, Align::Left, Align::Center));
        assert!(matches!(&p[2].body, Body::Picture(i) if i.width() == 4));
        assert_eq!((p.len(), p[3].text.as_str()), (4, "Hình 1."));
    }

    #[test]
    fn panel_letters_sit_above_the_middle_of_their_picture() {
        let l = |s: &str| s.chars().map(|c| (c, 1.0)).collect::<Vec<_>>();
        let page = |label: &str| {
            let b = markup::parse(&l(&format!("<div data-bbox=\"100 100 140 120\" data-label=\"Text\"><p>{label}</p></div><div data-bbox=\"100 130 900 500\" data-label=\"Figure\"><p>Phổ</p></div>")));
            let b: Vec<Block> = b.into_iter().map(|mut b| { if b.is_picture() { b.lines.clear(); } b }).collect();
            let lines = [line(110.0, label)];
            let (c, _) = attach1(&b, &lines);
            paras(&b, &c, &lines, (1000.0, 1000.0), 20.0, false, &|_| Some(image::RgbImage::new(4, 3)))[0].align
        };
        assert_eq!((page("(b)"), page("Phổ (b)")), (Align::Center, Align::Left));
    }
}
