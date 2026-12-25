//! Dịch HTML mà mô hình viết ra thành các khối chữ: đoạn văn, tiêu đề, mục lục, bảng.
use crate::chandra::Letter;
use crate::formula::{self, small};
use crate::layout::Align;

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    /// Mô hình tự tin tới đâu ở chữ kém chắc nhất của từ này.
    pub sure: f32,
    /// Nằm trong công thức nhiều tầng: bộ đọc phụ không đọc nổi loại này nên không đem ra so.
    pub math: bool,
    /// Viết liền với từ đứng trước, không có dấu cách.
    pub tight: bool,
}

impl Word {
    fn new(text: impl Into<String>, sure: f32) -> Word {
        Word { text: text.into(), sure, math: false, tight: false }
    }
}

/// "92,0±0,5" gồm ba mẩu. Mỗi bộ đọc tách dấu ± một kiểu, nên phải tách hết ra thì mới so được với nhau.
pub fn split_error(w: &str) -> Vec<&str> {
    match w.split_once('±') {
        Some((a, b)) if a.ends_with(|c: char| c.is_ascii_digit()) && b.starts_with(|c: char| c.is_ascii_digit()) => vec![a, "±", b],
        _ => vec![w],
    }
}

/// Một ô của bảng: gồm `n` từ kế tiếp của hàng.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub n: usize,
    pub cols: usize,
    pub rows: usize,
    pub align: Option<Align>,
    pub bold: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Line {
    pub words: Vec<Word>,
    /// Số trang ở cuối dòng mục lục.
    pub tail: Vec<Word>,
    pub bold: bool,
    pub align: Option<Align>,
    /// Xuống dòng bên trong cùng một đoạn.
    pub soft: bool,
    /// Hàng của một bảng thì có các ô; `table` cho biết là bảng thứ mấy của trang.
    pub slots: Vec<Slot>,
    pub table: usize,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub label: String,
    /// Trái, trên, phải, dưới; 0..1 theo bề rộng và bề cao trang.
    pub bbox: [f32; 4],
    pub lines: Vec<Line>,
    /// Công thức nhiều tầng có trong khối: (chữ một dòng, LaTeX).
    pub tall: Vec<(String, String)>,
}

impl Block {
    /// Hình minh hoạ. Chữ trong khối là lời mô hình tự tả, không phải chữ in trên giấy.
    pub fn is_picture(&self) -> bool {
        ["Image", "Figure", "Diagram", "Chemical-Block"].contains(&self.label.as_str())
    }

    pub fn is_running(&self) -> bool {
        ["Page-Header", "Page-Footer"].contains(&self.label.as_str())
    }
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let i = tag.find(&format!("{name}=\""))? + name.len() + 2;
    tag[i..].split('"').next()
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        n => {
            let n = n.strip_prefix('#')?;
            let code = n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?;
            char::from_u32(code)?
        }
    })
}

#[derive(Default)]
struct Writer {
    blocks: Vec<Block>,
    line: Line,
    word: String,
    sure: f32,
    /// Bao nhiêu từ của dòng nằm trong thẻ chữ đậm.
    strong: usize,
    bold: usize,
    align: Option<Align>,
    /// Ô thứ mấy của hàng, trong bảng.
    cell: usize,
    cells: Vec<(Vec<Word>, Slot)>,
    /// Ô đang viết dở.
    slot: Option<Slot>,
    /// Bao nhiêu từ in đậm trong ô đang viết.
    table: usize,
}

impl Writer {
    fn letter(&mut self, c: char, p: f32) {
        if c.is_whitespace() {
            return self.end_word();
        }
        if self.word.is_empty() {
            self.sure = 1.0;
        }
        self.word.push(c);
        self.sure = self.sure.min(p);
    }

    /// Khối đang viết; mô hình quên mở khối thì coi cả trang là một khối.
    fn block(&mut self) -> &mut Block {
        if self.blocks.is_empty() {
            self.blocks.push(Block { label: "Text".into(), bbox: [0.0, 0.0, 1.0, 1.0], lines: Vec::new(), tall: Vec::new() });
        }
        self.blocks.last_mut().unwrap()
    }

    fn end_word(&mut self) {
        if !self.word.is_empty() {
            self.strong += (self.bold > 0) as usize;
            let w = std::mem::take(&mut self.word);
            let parts = split_error(&w);
            self.strong += (self.bold > 0) as usize * (parts.len() - 1);
            self.line.words.extend(parts.iter().enumerate().map(|(i, p)| Word { tight: i > 0, ..Word::new(*p, self.sure) }));
        }
    }

    fn end_line(&mut self, soft_next: bool) {
        self.end_word();
        let n = self.line.words.len() + self.line.tail.len();
        if n > 0 || !self.line.slots.is_empty() {
            self.line.bold = n > 0 && self.strong * 10 >= n * 9;
            self.line.align = self.align;
            let l = std::mem::take(&mut self.line);
            self.block().lines.push(l);
        }
        self.line = Line { soft: soft_next && (n > 0 || self.line.soft), ..Default::default() };
        self.strong = 0;
    }

    fn end_cell(&mut self) {
        self.end_word();
        let words = std::mem::take(&mut self.line.words);
        let strong = std::mem::take(&mut self.strong);
        let mut slot = self.slot.take().unwrap_or(Slot { n: 0, cols: 1, rows: 1, align: None, bold: false });
        slot.n = words.len();
        slot.bold |= !words.is_empty() && strong * 10 >= words.len() * 9;
        self.cells.push((words, slot));
    }

    fn end_row(&mut self) {
        if !self.line.words.is_empty() || !self.word.is_empty() {
            self.end_cell();
        }
        let toc = self.blocks.last().is_some_and(|b| b.label == "Table-Of-Contents");
        let mut cells = std::mem::take(&mut self.cells);
        self.strong = cells.iter().filter(|c| c.1.bold).map(|c| c.1.n).sum();
        if toc && cells.len() > 1 {
            // Ô cuối của mục lục là số trang.
            self.line.tail = cells.pop().unwrap().0;
            self.line.words = cells.into_iter().flat_map(|c| c.0).collect();
        } else {
            for (words, slot) in cells {
                self.line.words.extend(words);
                if !toc {
                    self.line.slots.push(slot);
                }
            }
            self.line.table = self.table;
        }
        self.end_line(false);
    }
}

pub fn parse(src: &[Letter]) -> Vec<Block> {
    let mut w = Writer::default();
    let mut lists: Vec<Option<usize>> = Vec::new();
    let mut script: Option<bool> = None;
    let mut math: Option<(String, f32)> = None;
    let mut i = 0;
    while i < src.len() {
        let (c, p) = src[i];
        let tag_end = (c == '<' && src.get(i + 1).is_some_and(|n| n.0 == '/' || n.0.is_ascii_alphabetic())).then(|| src[i..].iter().position(|l| l.0 == '>')).flatten();
        let Some(end) = tag_end else {
            i += 1;
            let mut c = c;
            if c == '&' {
                let name: String = src[i..].iter().map(|l| l.0).take(9).take_while(|c| *c != ';').collect();
                if let Some(e) = entity(&name).filter(|_| src.get(i + name.chars().count()).is_some_and(|l| l.0 == ';')) {
                    i += name.chars().count() + 1;
                    c = e;
                }
            }
            if let Some(m) = &mut math {
                m.0.push(c);
                m.1 = m.1.min(p);
                continue;
            }
            w.letter(script.map_or(c, |up| small(c, up)), p);
            continue;
        };
        let tag: String = src[i + 1..i + end].iter().map(|l| l.0).collect();
        i += end + 1;
        let close = tag.starts_with('/');
        let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
        let style = attr(&tag, "style").unwrap_or("").replace(' ', "");
        let side = match attr(&tag, "align").unwrap_or("") {
            "center" => Some(Align::Center),
            "right" => Some(Align::Right),
            _ if style.contains("text-align:center") => Some(Align::Center),
            _ if style.contains("text-align:right") => Some(Align::Right),
            _ => None,
        };
        match name.as_str() {
            "div" => {
                w.end_line(false);
                w.align = None;
                if let (false, Some(b)) = (close, attr(&tag, "data-bbox")) {
                    let v: Vec<f32> = b.split_whitespace().filter_map(|n| n.parse::<f32>().ok()).map(|n| (n / 1000.0).clamp(0.0, 1.0)).collect();
                    let bbox = if let [a, b, c, d] = v[..] { [a.min(c), b.min(d), a.max(c), b.max(d)] } else { [0.0, 0.0, 1.0, 1.0] };
                    w.blocks.push(Block { label: attr(&tag, "data-label").unwrap_or("Text").into(), bbox, lines: Vec::new(), tall: Vec::new() });
                }
                if !close {
                    w.align = side;
                }
            }
            "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "caption" | "pre" if w.cell == 0 => {
                w.end_line(false);
                w.align = if close { None } else { side };
                if name.starts_with('h') {
                    w.bold = if close { w.bold.saturating_sub(1) } else { w.bold + 1 };
                }
            }
            "p" => w.end_word(),
            "br" if w.cell > 0 => w.end_word(),
            "br" => w.end_line(true),
            "hr" => w.end_line(false),
            "b" | "strong" => {
                // "Bảng <b>1</b>." không phải là hai từ, nhưng từ đang viết dở phải tính theo thẻ lúc bắt đầu.
                if w.word.is_empty() || !close {
                    w.bold = if close { w.bold.saturating_sub(1) } else { w.bold + 1 };
                } else {
                    w.end_bold_word(src.get(i).map(|l| l.0));
                }
            }
            "ul" | "ol" => {
                w.end_line(false);
                if close {
                    lists.pop();
                } else {
                    lists.push((name == "ol").then_some(0));
                }
            }
            "li" => {
                w.end_line(false);
                if !close {
                    // Dấu đầu dòng thường đã được mô hình chép sẵn trong chữ.
                    let next: String = src[i..].iter().map(|l| l.0).skip_while(|c| c.is_whitespace()).take(4).collect();
                    let marked = next.starts_with(['-', '•', '+', '–', '*']) || next.chars().next().is_some_and(|c| c.is_ascii_digit()) && next.contains(['.', ')']) || next.chars().nth(1) == Some(')');
                    if let (Some(kind), false) = (lists.last_mut(), marked) {
                        let text = match kind {
                            Some(n) => {
                                *n += 1;
                                format!("{n}.")
                            }
                            None => "-".into(),
                        };
                        w.line.words.push(Word::new(text, 1.0));
                    }
                }
            }
            "table" => {
                w.end_line(false);
                w.table += !close as usize;
            }
            "tr" => {
                if close {
                    w.end_row();
                    w.cell = 0;
                } else {
                    w.end_line(false);
                }
            }
            "td" | "th" => {
                if close {
                    w.end_cell();
                } else {
                    w.cell += 1;
                    let span = |n: &str| attr(&tag, n).and_then(|v| v.trim().parse().ok()).unwrap_or(1usize).clamp(1, 60);
                    w.slot = Some(Slot { n: 0, cols: span("colspan"), rows: span("rowspan"), align: side, bold: name == "th" });
                }
            }
            "sup" => script = (!close).then_some(true),
            "sub" => script = (!close).then_some(false),
            "math" => {
                if !close {
                    // Hai công thức liền nhau, giữa không có chữ, là hai dòng riêng trên giấy.
                    if w.cell == 0 && w.word.is_empty() && w.line.words.last().is_some_and(|x| x.math) {
                        w.end_line(false);
                    }
                    math = Some((String::new(), 1.0));
                } else if let Some((m, p)) = math.take() {
                    let text = formula::text(&m);
                    if formula::is_tall(&m) {
                        w.end_word();
                        let bold = (w.bold > 0) as usize;
                        for t in text.split(' ').filter(|t| !t.is_empty()) {
                            w.line.words.push(Word { math: true, ..Word::new(t, p) });
                            w.strong += bold;
                        }
                        w.block().tall.push((text, m.trim().into()));
                    } else {
                        text.chars().for_each(|c| w.letter(c, p));
                    }
                }
            }
            _ => {}
        }
    }
    w.end_line(false);
    w.blocks.retain(|b| !b.lines.is_empty() || b.is_picture());
    w.blocks.into_iter().map(as_contents).map(split_dots).collect()
}

impl Writer {
    /// `</b>` ngay sau một từ: nếu từ còn viết tiếp thì đợi, không thì chốt nó là chữ đậm.
    fn end_bold_word(&mut self, next: Option<char>) {
        if next.is_none_or(|c| c.is_whitespace() || c == '<') {
            self.end_word();
        }
        self.bold = self.bold.saturating_sub(1);
    }
}

/// Danh mục bảng, danh mục hình hay được mô hình kẻ thành bảng hai cột: tên mục và số trang.
fn as_contents(mut b: Block) -> Block {
    let rows: Vec<&Line> = b.lines.iter().filter(|l| l.slots.len() == 2).collect();
    let page = |l: &Line| l.slots[1].n == 1 && l.words.last().is_some_and(|w| w.text.len() <= 4 && w.text.chars().all(|c| c.is_ascii_digit() || "ivxlc".contains(c)));
    let title = |l: &Line| {
        let s = l.words.iter().take(l.slots[0].n).map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        ["Bảng ", "Hình ", "CHƯƠNG ", "Chương ", "DANH ", "PHỤ "].iter().any(|k| s.starts_with(k)) || s.split('.').next().is_some_and(|n| !n.is_empty() && n.len() < 3 && n.chars().all(|c| c.is_ascii_digit()) && s.contains('.') && s.len() > 8)
    };
    let good = rows.iter().filter(|l| page(l) && title(l)).count();
    if rows.len() < 3 || rows.len() != b.lines.iter().filter(|l| !l.slots.is_empty()).count() || good * 10 < rows.len() * 7 {
        return b;
    }
    for l in b.lines.iter_mut().filter(|l| l.slots.len() == 2) {
        l.tail = l.words.split_off(l.slots[0].n);
        l.slots.clear();
    }
    b.label = "Table-Of-Contents".into();
    b
}

/// Mục lục đôi khi được chép nguyên cả dãy chấm: "Mở đầu ........ 5".
fn split_dots(mut b: Block) -> Block {
    for l in &mut b.lines {
        if !l.tail.is_empty() || !l.slots.is_empty() {
            continue;
        }
        let dots = |t: &str| t.chars().count() >= 5 && t.chars().all(|c| matches!(c, '.' | '…' | '·'));
        if let Some(i) = l.words.iter().position(|w| dots(&w.text)) {
            if i > 0 && l.words.len() - i <= 3 {
                l.tail = l.words.split_off(i).into_iter().filter(|w| !dots(&w.text)).collect();
            }
        } else if let Some(last) = l.words.last_mut() {
            // "Mở đầu.........5" dính liền.
            let t: Vec<char> = last.text.chars().collect();
            let n = t.iter().rev().take_while(|c| c.is_alphanumeric()).count();
            let d = t[..t.len() - n].iter().rev().take_while(|c| matches!(c, '.' | '…' | '·')).count();
            if n > 0 && d >= 5 {
                l.tail = vec![Word::new(t[t.len() - n..].iter().collect::<String>(), last.sure)];
                last.text = t[..t.len() - n - d].iter().collect();
                if last.text.is_empty() {
                    l.words.pop();
                }
            }
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &str) -> Vec<Block> {
        parse(&s.chars().map(|c| (c, 1.0)).collect::<Vec<_>>())
    }

    fn text(l: &[Word]) -> String {
        l.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn paragraphs_headings_and_line_breaks() {
        let b = read(r#"<div data-bbox="100 50 900 120" data-label="Section-Header"><h2>MỞ ĐẦU<br/>và đặt vấn đề</h2></div><div data-bbox="100 130 900 300" data-label="Text"><p>Tan trong <i>in situ</i>, a &lt; b &amp; c.</p><p><b>Bảng 1.</b> Kết quả</p></div>"#);
        assert_eq!(b.len(), 2);
        assert_eq!((text(&b[0].lines[0].words), text(&b[0].lines[1].words)), ("MỞ ĐẦU".into(), "và đặt vấn đề".into()));
        assert!(b[0].lines[1].soft && b[0].lines[0].bold && b[0].lines[1].bold);
        assert_eq!(text(&b[1].lines[0].words), "Tan trong in situ, a < b & c.");
        assert_eq!(text(&b[1].lines[1].words), "Bảng 1. Kết quả");
        assert!(!b[1].lines[1].bold && !b[1].lines[1].soft);
        assert_eq!(b[0].bbox, [0.1, 0.05, 0.9, 0.12]);
    }

    #[test]
    fn contents_rows_keep_their_page_number_apart() {
        let b = read("<div data-bbox=\"1 2 3 4\" data-label=\"Table-Of-Contents\">\n<table>\n<tr>\n<td><b>CHƯƠNG 1. MỞ ĐẦU</b></td>\n<td style=\"text-align: right;\">1</td>\n</tr><tr><td>PHỤ LỤC</td></tr></table></div>");
        let l = &b[0].lines;
        assert_eq!((text(&l[0].words), text(&l[0].tail)), ("CHƯƠNG 1. MỞ ĐẦU".into(), "1".into()));
        assert_eq!((text(&l[1].words), l[1].tail.len()), ("PHỤ LỤC".into(), 0));
        let b = read("<div data-label=\"Table-Of-Contents\"><p>Mở đầu ............ 5</p><p>Kết luận.........12</p><p>Hết...</p></div>");
        let t: Vec<_> = b[0].lines.iter().map(|l| (text(&l.words), text(&l.tail))).collect();
        assert_eq!(t, [("Mở đầu".into(), "5".into()), ("Kết luận".into(), "12".into()), ("Hết...".into(), String::new())]);
    }

    #[test]
    fn tables_lists_and_formulas() {
        let b = read("<table><tr><th>Mẫu</th><th>Độ tan</th></tr><tr><td>GLZ</td><td><p>0,5</p></td></tr></table><ul><li>một</li><li>- hai</li></ul><ol><li>ba</li></ol><p>Giá trị <math>f_2</math>, H<sub>2</sub>O, 10<sup>-3</sup>, <math>\\frac{a}{b}</math></p>");
        let t: Vec<_> = b[0].lines.iter().map(|l| text(&l.words)).collect();
        assert_eq!(t, ["Mẫu Độ tan", "GLZ 0,5", "- một", "- hai", "1. ba", "Giá trị f₂, H₂O, 10⁻³, a/b"]);
        let slots = |i: usize| b[0].lines[i].slots.iter().map(|s| (s.n, s.bold)).collect::<Vec<_>>();
        assert_eq!((slots(0), slots(1), slots(2).len()), (vec![(1, true), (2, true)], vec![(1, false), (1, false)], 0));
        assert_eq!(b[0].tall, [("a/b".to_string(), "\\frac{a}{b}".to_string())]);
        assert!(b[0].lines[5].words.last().unwrap().math);
    }

    #[test]
    fn merged_cells_and_signs_inside_formulas() {
        let b = read("<table><tr><th rowspan=\"2\">Chất</th><th colspan=\"2\">Độ tan</th></tr><tr><th>RT</th><th>CPT</th></tr><tr><td></td><td>1</td><td>2</td></tr></table><p><math>F = 5 &gt; t &lt; 2</math> &amp; hết</p>");
        let s = &b[0].lines[0].slots;
        assert_eq!((s[0].rows, s[0].cols, s[1].rows, s[1].cols), (2, 1, 1, 2));
        // Ô trống vẫn phải giữ chỗ, nếu không số liệu lệch cột.
        assert_eq!(b[0].lines[2].slots.iter().map(|s| s.n).collect::<Vec<_>>(), [0, 1, 1]);
        assert_eq!(text(&b[0].lines[3].words), "F = 5 > t < 2 & hết");
    }

    #[test]
    fn formulas_one_after_another_get_their_own_lines() {
        let b = read(r"<div data-label='Equation-Block'><math display='block'>f_1 = \frac{a}{b}</math> <math display='block'>f_2 = \frac{c}{d}</math></div><p>X = <math>\frac{1}{2}</math> và <math>\frac{3}{4}</math></p>");
        let t: Vec<_> = b.iter().flat_map(|b| &b.lines).map(|l| text(&l.words)).collect();
        assert_eq!(t, ["f₁ = a/b", "f₂ = c/d", "X = 1/2 và 3/4"]);
    }

    #[test]
    fn a_list_of_tables_is_contents_but_data_is_not() {
        let b = read("<div data-label=\"Table\"><table><tr><td>Bảng 2.1. Biệt dược</td><td>4</td></tr><tr><td>Bảng 2.2. Chất diện hoạt</td><td>12</td></tr><tr><td>Bảng 3.1. Hoá chất</td><td>16</td></tr></table></div>");
        assert_eq!(b[0].lines.iter().map(|l| text(&l.tail)).collect::<Vec<_>>(), ["4", "12", "16"]);
        let b = read("<div data-label=\"Table\"><table><tr><td>2</td><td>4</td></tr><tr><td>5</td><td>12</td></tr><tr><td>8</td><td>16</td></tr></table></div>");
        assert!(b[0].lines.iter().all(|l| l.tail.is_empty() && l.slots.len() == 2));
    }

    #[test]
    fn broken_markup_still_gives_the_text() {
        let b = read("a < b <div data-bbox=\"x\"><p>dở dang <b>chữ");
        assert_eq!(b.iter().flat_map(|b| &b.lines).map(|l| text(&l.words)).collect::<Vec<_>>(), ["a < b", "dở dang chữ"]);
        assert!(read("").is_empty() && read("<div></div>").is_empty());
    }

    #[test]
    fn the_weakest_letter_sets_the_confidence() {
        let l: Vec<Letter> = [('đ', 0.9), ('ặ', 0.3), ('c', 1.0), (' ', 0.1), ('a', 0.8)].into();
        let b = parse(&l);
        assert_eq!(b[0].lines[0].words.iter().map(|w| w.sure).collect::<Vec<_>>(), [0.3, 0.8]);
    }
}
