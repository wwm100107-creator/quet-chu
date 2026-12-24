//! Dịch HTML mà mô hình viết ra thành các khối chữ: đoạn văn, tiêu đề, mục lục, bảng.
use crate::chandra::Letter;
use crate::layout::Align;

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    /// Mô hình tự tin tới đâu ở chữ kém chắc nhất của từ này.
    pub sure: f32,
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
}

#[derive(Clone, Debug)]
pub struct Block {
    pub label: String,
    /// Trái, trên, phải, dưới; 0..1 theo bề rộng và bề cao trang.
    pub bbox: [f32; 4],
    pub lines: Vec<Line>,
}

impl Block {
    /// Mô tả hình ảnh do mô hình tự viết, không phải chữ in trên giấy.
    pub fn is_picture(&self) -> bool {
        ["Image", "Figure", "Diagram", "Chemical-Block"].contains(&self.label.as_str())
    }
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let i = tag.find(&format!("{name}=\""))? + name.len() + 2;
    tag[i..].split('"').next()
}

/// Công thức ngắn về chữ thường: "f_2" -> "f₂", "10^{-3}" -> "10⁻³". Công thức dài giữ nguyên dạng LaTeX.
fn formula(s: &str) -> String {
    const NAMES: [(&str, &str); 14] = [
        ("\\times", "×"), ("\\pm", "±"), ("\\leq", "≤"), ("\\geq", "≥"), ("\\le", "≤"), ("\\ge", "≥"), ("\\mu", "µ"), ("\\alpha", "α"),
        ("\\beta", "β"), ("\\lambda", "λ"), ("\\cdot", "·"), ("\\circ", "°"), ("\\%", "%"), ("\\,", " "),
    ];
    let mut t = s.trim().to_string();
    NAMES.iter().for_each(|(a, b)| t = t.replace(a, b));
    for cmd in ["\\text", "\\mathrm", "\\mathbf"] {
        t = t.replace(cmd, "");
    }
    if t.contains('\\') {
        return s.trim().to_string();
    }
    let ch: Vec<char> = t.chars().collect();
    let (mut out, mut i) = (String::new(), 0);
    while i < ch.len() {
        if matches!(ch[i], '_' | '^') && i + 1 < ch.len() {
            let up = ch[i] == '^';
            let (from, to) = if ch[i + 1] == '{' { (i + 2, ch[i + 2..].iter().position(|c| *c == '}').map_or(ch.len(), |p| i + 2 + p)) } else { (i + 1, i + 2) };
            out.extend(ch[from..to].iter().map(|c| small(*c, up)));
            i = if ch[i + 1] == '{' { to + 1 } else { to };
        } else {
            if !matches!(ch[i], '{' | '}') {
                out.push(ch[i]);
            }
            i += 1;
        }
    }
    out
}

/// Chữ số trên hoặc dưới dòng.
fn small(c: char, up: bool) -> char {
    const FROM: &str = "0123456789+-";
    let to = if up { "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻" } else { "₀₁₂₃₄₅₆₇₈₉₊₋" };
    FROM.chars().position(|f| f == c).and_then(|i| to.chars().nth(i)).unwrap_or(c)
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
    cells: Vec<Vec<Word>>,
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

    fn end_word(&mut self) {
        if !self.word.is_empty() {
            self.strong += (self.bold > 0) as usize;
            self.line.words.push(Word { text: std::mem::take(&mut self.word), sure: self.sure });
        }
    }

    fn end_line(&mut self, soft_next: bool) {
        self.end_word();
        let n = self.line.words.len() + self.line.tail.len();
        if n > 0 {
            self.line.bold = self.strong * 10 >= n * 9;
            self.line.align = self.align;
            let l = std::mem::take(&mut self.line);
            if self.blocks.is_empty() {
                self.blocks.push(Block { label: "Text".into(), bbox: [0.0, 0.0, 1.0, 1.0], lines: Vec::new() });
            }
            self.blocks.last_mut().unwrap().lines.push(l);
        }
        self.line = Line { soft: soft_next && (n > 0 || self.line.soft), ..Default::default() };
        self.strong = 0;
    }

    fn end_cell(&mut self) {
        self.end_word();
        self.cells.push(std::mem::take(&mut self.line.words));
    }

    fn end_row(&mut self) {
        if !self.line.words.is_empty() || !self.word.is_empty() {
            self.end_cell();
        }
        let toc = self.blocks.last().is_some_and(|b| b.label == "Table-Of-Contents");
        let mut cells = std::mem::take(&mut self.cells);
        if toc && cells.len() > 1 {
            // Ô cuối của mục lục là số trang.
            self.line.tail = cells.pop().unwrap();
            self.line.words = cells.concat();
        } else {
            for (i, c) in cells.into_iter().enumerate() {
                if i > 0 {
                    self.line.words.push(Word { text: "|".into(), sure: 1.0 });
                    self.strong += 1;
                }
                self.line.words.extend(c);
            }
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
            if let Some(m) = &mut math {
                m.0.push(c);
                m.1 = m.1.min(p);
                continue;
            }
            if c == '&' {
                let name: String = src[i..].iter().map(|l| l.0).take(9).take_while(|c| *c != ';').collect();
                if let Some(e) = entity(&name).filter(|_| src.get(i + name.chars().count()).is_some_and(|l| l.0 == ';')) {
                    i += name.chars().count() + 1;
                    w.letter(e, p);
                    continue;
                }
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
                    w.blocks.push(Block { label: attr(&tag, "data-label").unwrap_or("Text").into(), bbox, lines: Vec::new() });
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
                        w.line.words.push(Word { text, sure: 1.0 });
                    }
                }
            }
            "table" => w.end_line(false),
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
                }
            }
            "sup" => script = (!close).then_some(true),
            "sub" => script = (!close).then_some(false),
            "math" => {
                if !close {
                    math = Some((String::new(), 1.0));
                } else if let Some((m, p)) = math.take() {
                    formula(&m).chars().for_each(|c| w.letter(c, p));
                }
            }
            _ => {}
        }
    }
    w.end_line(false);
    w.blocks.retain(|b| !b.lines.is_empty());
    w.blocks.into_iter().map(split_dots).collect()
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

/// Mục lục đôi khi được chép nguyên cả dãy chấm: "Mở đầu ........ 5".
fn split_dots(mut b: Block) -> Block {
    for l in &mut b.lines {
        if !l.tail.is_empty() {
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
                l.tail = vec![Word { text: t[t.len() - n..].iter().collect(), sure: last.sure }];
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
        assert_eq!(t, ["Mẫu | Độ tan", "GLZ | 0,5", "- một", "- hai", "1. ba", "Giá trị f₂, H₂O, 10⁻³, \\frac{a}{b}"]);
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
