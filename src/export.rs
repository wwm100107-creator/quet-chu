//! Xuất kết quả ra DOCX, PDF, TXT.
use crate::layout::{Align, Body, Doubts, Para, Spot, Table};
use crate::pipeline::PageOut;
use anyhow::{Context, Result};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Docx,
    Pdf,
    Txt,
}

impl Format {
    pub fn ext(self) -> &'static str {
        match self {
            Format::Docx => "docx",
            Format::Pdf => "pdf",
            Format::Txt => "txt",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Tô vàng từ nên xem lại (chỉ DOCX và PDF).
    pub mark: bool,
    /// Mỗi trang giấy sang một trang mới.
    pub page_breaks: bool,
}

pub fn save(path: &Path, fmt: Format, pages: &[PageOut], opt: Options) -> Result<()> {
    let bytes = match fmt {
        Format::Docx => docx(pages, opt)?,
        Format::Pdf => pdf::render(pages, opt)?,
        Format::Txt => txt(pages, opt).into_bytes(),
    };
    std::fs::write(path, bytes).with_context(|| format!("Không ghi được {} (file có đang mở trong Word không?)", path.display()))
}

pub fn txt(pages: &[PageOut], opt: Options) -> String {
    let mut s = String::from("\u{feff}");
    for (i, p) in pages.iter().enumerate() {
        if i > 0 {
            s.push_str(if opt.page_breaks { "\r\n\u{c}" } else { "\r\n" });
        }
        for q in &p.paras {
            match &q.body {
                Body::Text => s.push_str(&q.text.replace('\t', " .......... ").replace('\n', "\r\n")),
                Body::Table(t) => s.push_str(&t.lines().join("\r\n")),
                Body::Picture(_) => s.push_str("[Hình]"),
            }
            s.push_str("\r\n");
        }
    }
    s
}

/// Cắt đoạn văn thành từng mẩu: (chữ, có tô vàng không).
fn pieces(text: &str, doubts: &Doubts, mark: bool) -> Vec<(String, bool)> {
    let bad = |w: &str| mark && doubts.iter().any(|d| d.1 >= 2 && d.0 == w);
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut push = |s: &str, m: bool| match out.last_mut() {
        Some(l) if l.1 == m => l.0.push_str(s),
        _ => out.push((s.to_string(), m)),
    };
    let mut word = String::new();
    for c in text.chars() {
        if c.is_whitespace() {
            if !word.is_empty() {
                push(&word, bad(&word));
                word.clear();
            }
            push(&c.to_string(), false);
        } else {
            word.push(c);
        }
    }
    if !word.is_empty() {
        push(&word, bad(&word));
    }
    out
}

/// Bề rộng từng cột, phần của bề rộng bảng: theo cột nào chữ dài hơn, nhưng không cột nào quá hẹp hay quá rộng.
fn columns(t: &Table) -> Vec<f32> {
    let g = t.grid();
    let n = g.first().map_or(0, Vec::len);
    let mut need = vec![4.0f32; n];
    for (r, row) in g.iter().enumerate() {
        for (c, s) in row.iter().enumerate() {
            if let Spot::Start(_, k) = s {
                let cell = &t.rows[r][*k];
                let span = cell.cols.clamp(1, n - c);
                let long = cell.text.chars().count() as f32;
                let word = cell.text.split_whitespace().map(|w| w.chars().count()).max().unwrap_or(0) as f32;
                // Ô dài được xuống dòng, nên chỉ cần rộng hơn từ dài nhất.
                let want = (long.sqrt() * 3.2).min(long).max(word + 1.0) / span as f32;
                need[c..c + span].iter_mut().for_each(|v| *v = v.max(want));
            }
        }
    }
    let sum: f32 = need.iter().sum();
    need.iter().map(|v| v / sum.max(1.0)).collect()
}

/// Bề rộng vùng chữ trên giấy A4 (lề 3 cm trái, 2 cm phải), đơn vị twip.
const TEXT_W: f32 = 9070.0;
/// Một điểm ảnh của Word tính theo EMU, ở 96 điểm mỗi inch.
const EMU: f32 = 9525.0;

fn docx(pages: &[PageOut], opt: Options) -> Result<Vec<u8>> {
    use docx_rs::*;
    let font = RunFonts::new().ascii("Times New Roman").hi_ansi("Times New Roman").cs("Times New Roman").east_asia("Times New Roman");
    let mut d = Docx::new()
        .default_fonts(font.clone())
        .default_size(26)
        .page_size(11906, 16838)
        .page_margin(PageMargin::new().top(1134).bottom(1134).left(1701).right(1134));
    for l in 1..=4usize {
        let s = Style::new(format!("Heading{l}"), StyleType::Paragraph).name(format!("heading {l}")).based_on("Normal").next("Normal").q_format(true);
        d = d.add_style(s.fonts(font.clone()).size([28, 26, 26, 26][l - 1]).bold().color("000000").outline_lvl(l - 1).line_spacing(LineSpacing::new().line(312).before(if l < 3 { 160 } else { 80 }).after(60)));
    }
    let side = |a: Align| match a {
        Align::Center => AlignmentType::Center,
        Align::Right => AlignmentType::Right,
        Align::Left => AlignmentType::Left,
    };
    // Công thức thật chèn vào sau khi dựng xong, vì thư viện chưa biết tới chúng.
    let mut formulas: Vec<String> = Vec::new();
    let write = |mut p: Paragraph, text: &str, doubts: &Doubts, bold: bool, size: Option<usize>, math: &[(String, String)], formulas: &mut Vec<String>| -> Paragraph {
        let mut rest = text;
        loop {
            let next = math.iter().filter_map(|m| rest.find(&m.0).map(|i| (i, m))).min_by_key(|t| t.0);
            let (plain, after) = next.map_or((rest, None), |(i, m)| (&rest[..i], Some((m, &rest[i + m.0.len()..]))));
            for (text, hl) in pieces(plain, doubts, opt.mark) {
                let mut r = Run::new();
                let mut buf = String::new();
                for c in text.chars() {
                    if c == '\t' || c == '\n' {
                        if !buf.is_empty() {
                            r = r.add_text(std::mem::take(&mut buf));
                        }
                        r = if c == '\t' { r.add_tab() } else { r.add_break(BreakType::TextWrapping) };
                    } else {
                        buf.push(c);
                    }
                }
                if !buf.is_empty() {
                    r = r.add_text(buf);
                }
                if bold {
                    r = r.bold();
                }
                if let Some(s) = size {
                    r = r.size(s);
                }
                if hl {
                    r = r.highlight("yellow");
                }
                p = p.add_run(r);
            }
            let Some((m, tail)) = after else { return p };
            p = p.add_run(Run::new().add_text(format!("@CT{}@", formulas.len())));
            formulas.push(crate::formula::word(&m.1));
            rest = tail;
        }
    };
    for (i, pg) in pages.iter().enumerate() {
        let mut fresh = i > 0 && opt.page_breaks;
        if fresh && matches!(pg.paras.first(), Some(Para { body: Body::Table(_), .. })) {
            // Bảng không tự sang trang được, nên nhờ một dòng trống rất thấp.
            d = d.add_paragraph(Paragraph::new().page_break_before(true).line_spacing(LineSpacing::new().line(20).line_rule(LineSpacingType::Exact)));
            fresh = false;
        }
        for (k, q) in pg.paras.iter().enumerate() {
            let mut p = Paragraph::new().align(side(q.align));
            if std::mem::take(&mut fresh) {
                p = p.page_break_before(true);
            }
            match &q.body {
                Body::Picture(im) => {
                    // Hình rộng bao nhiêu phần trang giấy thì trong Word cũng rộng chừng ấy.
                    let w = share(pg, im) * TEXT_W / 1440.0 * 96.0;
                    let h = w * im.height() as f32 / im.width() as f32;
                    let k = (880.0 / h).min(1.0);
                    let png = png(im)?;
                    let pic = Pic::new_with_dimensions(png, im.width(), im.height()).size((w * k * EMU) as u32, (h * k * EMU) as u32);
                    d = d.add_paragraph(p.keep_next(true).add_run(Run::new().add_image(pic)));
                }
                Body::Table(t) => {
                    let wide: Vec<usize> = columns(t).iter().map(|c| (c * TEXT_W) as usize).collect();
                    let grid = t.grid();
                    let size = Some(if wide.len() > 7 { 20 } else { 24 });
                    let mut rows = Vec::new();
                    for spots in &grid {
                        let mut cells = Vec::new();
                        let mut c = 0;
                        while c < spots.len() {
                            let (cell, down) = match spots[c] {
                                Spot::Start(r, k) => (Some(&t.rows[r][k]), false),
                                Spot::Covered(r, k, true) => (Some(&t.rows[r][k]), true),
                                _ => (None, false),
                            };
                            let span = cell.map_or(1, |x| x.cols.clamp(1, spots.len() - c));
                            let mut out = TableCell::new().width(wide[c..c + span].iter().sum(), WidthType::Dxa).vertical_align(VAlignType::Center);
                            if span > 1 {
                                out = out.grid_span(span);
                            }
                            if let Some(x) = cell.filter(|x| x.rows > 1) {
                                let _ = x;
                                out = out.vertical_merge(if down { VMergeType::Continue } else { VMergeType::Restart });
                            }
                            let mut p = Paragraph::new().line_spacing(LineSpacing::new().line(264).before(20).after(20));
                            if let Some(x) = cell.filter(|_| !down) {
                                p = write(p.align(side(x.align)), &x.text, &x.doubts, x.bold, size, &q.math, &mut formulas);
                            }
                            cells.push(out.add_paragraph(p));
                            c += span;
                        }
                        rows.push(TableRow::new(cells).cant_split());
                    }
                    let margin = TableCellMargins::new().margin(20, 70, 20, 70);
                    d = d.add_table(Table::new(rows).set_grid(wide).layout(TableLayoutType::Fixed).width(TEXT_W as usize, WidthType::Dxa).align(TableAlignmentType::Center).margins(margin));
                    // Hai bảng liền nhau mà không có gì ở giữa thì Word nhập làm một.
                    if !matches!(pg.paras.get(k + 1), Some(Para { body: Body::Text, .. })) {
                        d = d.add_paragraph(Paragraph::new().line_spacing(LineSpacing::new().line(120).line_rule(LineSpacingType::Exact)));
                    }
                }
                Body::Text => {
                    // Chữ ngay sau bảng thì cách ra một chút cho thoáng.
                    let after_table = k > 0 && matches!(pg.paras[k - 1].body, Body::Table(_));
                    if q.level == 0 {
                        p = p.line_spacing(LineSpacing::new().line(312).before(if after_table { 140 } else { 0 }).after(60));
                    }
                    if q.level > 0 {
                        p = p.style(&format!("Heading{}", q.level.min(4))).keep_next(true);
                    }
                    if q.indent > 0.0 {
                        p = p.indent(Some((q.indent * TEXT_W) as i32), None, None, None);
                    }
                    if q.text.contains('\t') {
                        p = p.add_tab(Tab::new().val(TabValueType::Right).leader(TabLeaderType::Dot).pos(TEXT_W as usize));
                    }
                    // Tên bảng đứng trên bảng thì phải đi cùng bảng.
                    if matches!(pg.paras.get(k + 1), Some(Para { body: Body::Table(_), .. })) {
                        p = p.keep_next(true);
                    }
                    d = d.add_paragraph(write(p, &q.text, &q.doubts, q.bold, None, &q.math, &mut formulas));
                }
            }
        }
    }
    let mut x = d.build();
    if !formulas.is_empty() {
        x.document = with_formulas(&String::from_utf8(x.document)?, &formulas).into_bytes();
    }
    let mut out = std::io::Cursor::new(Vec::new());
    x.pack(&mut out)?;
    Ok(out.into_inner())
}

/// Hình chiếm bao nhiêu phần bề ngang vùng chữ.
fn share(pg: &PageOut, im: &image::RgbImage) -> f32 {
    (im.width() as f32 / pg.preview.width().max(1) as f32 / crate::pipeline::DETAIL).clamp(0.2, 1.0)
}

/// Hình gần như không màu thì lưu thành ảnh xám cho nhẹ file.
fn png(im: &image::RgbImage) -> Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    let tint = im.pixels().step_by(7).filter(|p| p.0.iter().max().unwrap() - p.0.iter().min().unwrap() > 40).count();
    if tint * 7 * 200 < im.width() as usize * im.height() as usize {
        image::imageops::grayscale(im).write_to(&mut out, image::ImageFormat::Png)?;
    } else {
        im.write_to(&mut out, image::ImageFormat::Png)?;
    }
    Ok(out.into_inner())
}

/// Thay mỗi chỗ đánh dấu bằng công thức của Word. Công thức đứng ngang hàng với mẩu chữ, nên thay cả mẩu chứa dấu.
fn with_formulas(xml: &str, formulas: &[String]) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(i) = rest.find("@CT") {
        let (Some(open), Some(close)) = (rest[..i].rfind("<w:r>").or_else(|| rest[..i].rfind("<w:r ")), rest[i..].find("</w:r>")) else { break };
        let n = rest[i + 3..].split('@').next().and_then(|n| n.parse::<usize>().ok());
        out.push_str(&rest[..open]);
        if let Some(f) = n.and_then(|n| formulas.get(n)) {
            out.push_str(f);
        }
        rest = &rest[i + close + 6..];
    }
    out.push_str(rest);
    if out.contains("<m:oMath>") && !out.contains("xmlns:m=") {
        out = out.replacen("<w:document ", "<w:document xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\" ", 1);
    }
    out
}

mod pdf {
    use super::*;
    use pdf_writer::types::{CidFontType, FontFlags, SystemInfo, UnicodeCmap};
    use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str};
    use std::collections::BTreeMap;
    use subsetter::GlyphRemapper;

    const W: f32 = 595.3;
    const H: f32 = 841.9;
    const LEFT: f32 = 85.0;
    const RIGHT: f32 = 57.0;
    const TOP: f32 = 57.0;
    const SIZE: f32 = 13.0;
    const LEAD: f32 = 20.0;

    struct Font {
        data: std::borrow::Cow<'static, [u8]>,
        map: GlyphRemapper,
        /// Mã glyph mới -> (ký tự, bề rộng phần nghìn).
        used: BTreeMap<u16, (char, f32)>,
    }

    impl Font {
        fn load(bold: bool) -> Font {
            Font { data: crate::fonts::serif(bold), map: GlyphRemapper::new(), used: BTreeMap::new() }
        }
    }

    /// Tên PostScript của phông, thứ mà PDF dùng để gọi phông.
    fn own_name(face: &ttf_parser::Face) -> String {
        let id = ttf_parser::name_id::POST_SCRIPT_NAME;
        face.names().into_iter().filter(|n| n.name_id == id).find_map(|n| n.to_string()).unwrap_or_else(|| "Serif".into())
    }

    fn width(face: &ttf_parser::Face, s: &str, size: f32) -> f32 {
        let u = face.units_per_em() as f32;
        s.chars().map(|c| face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)).unwrap_or(0) as f32 / u * size).sum()
    }

    /// Ký hiệu mà phông không có thì viết bằng ký hiệu gần nhất, hơn là ra ô vuông trống.
    fn drawable(face: &ttf_parser::Face, c: char) -> char {
        const LIKE: [(&str, &str); 3] = [("₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₐₑₕᵢⱼₖₗₘₙₒₚᵣₛₜᵤᵥₓ", "0123456789+-=()aehijklmnoprstuvx"), ("⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾", "0123456789+-=()"), ("∑→←⇒≃∝∓⟨⟩‖µ·√", "Σ>< >~~±<>|u.V")];
        if c.is_whitespace() || face.glyph_index(c).is_some() {
            return c;
        }
        LIKE.iter().find_map(|(a, b)| b.chars().nth(a.chars().position(|x| x == c)?)).unwrap_or(c)
    }

    struct Sheet {
        c: Content,
        images: Vec<usize>,
    }

    struct Typist<'a> {
        faces: [ttf_parser::Face<'a>; 2],
        fonts: [Font; 2],
        sheets: Vec<Sheet>,
        y: f32,
        images: Vec<(u32, u32, Vec<u8>)>,
        mark: bool,
    }

    impl Typist<'_> {
        fn new_sheet(&mut self) {
            self.sheets.push(Sheet { c: Content::new(), images: Vec::new() });
            self.y = H - TOP - SIZE;
        }

        fn ink(&mut self) -> &mut Content {
            &mut self.sheets.last_mut().unwrap().c
        }

        /// Xuống dòng theo bề rộng thật của chữ.
        fn wrap(&self, text: &str, f: usize, size: f32, avail: f32) -> Vec<(Vec<String>, f32)> {
            let face = &self.faces[f];
            let sp = width(face, " ", size);
            let mut rows: Vec<(Vec<String>, f32)> = vec![(Vec::new(), 0.0)];
            for w in text.split_whitespace() {
                let ww = width(face, w, size);
                let r = rows.last_mut().unwrap();
                let add = if r.0.is_empty() { ww } else { ww + sp };
                if r.1 + add > avail && !r.0.is_empty() {
                    rows.push((vec![w.into()], ww));
                } else {
                    r.0.push(w.into());
                    r.1 += add;
                }
            }
            rows
        }

        fn put(&mut self, x: f32, y: f32, s: &str, f: usize, size: f32) {
            let mut enc = Vec::new();
            for ch in s.chars() {
                let g = self.faces[f].glyph_index(ch).map_or(0, |g| g.0);
                let id = self.fonts[f].map.remap(g);
                let adv = self.faces[f].glyph_hor_advance(ttf_parser::GlyphId(g)).unwrap_or(0) as f32 * 1000.0 / self.faces[f].units_per_em() as f32;
                self.fonts[f].used.insert(id, (ch, adv));
                enc.extend(id.to_be_bytes());
            }
            let c = self.ink();
            c.begin_text();
            c.set_font(Name(if f == 1 { b"F1" } else { b"F0" }), size);
            c.next_line(x, y);
            c.show(Str(&enc));
            c.end_text();
        }

        /// Một dòng chữ đã ngắt sẵn. Trả về hoành độ sau từ cuối.
        fn row(&mut self, words: &[String], mut x: f32, y: f32, f: usize, size: f32, doubts: &Doubts) -> f32 {
            let sp = width(&self.faces[f], " ", size);
            for (i, w) in words.iter().enumerate() {
                let ww = width(&self.faces[f], w, size);
                if self.mark && doubts.iter().any(|d| d.1 >= 2 && d.0 == *w) {
                    let c = self.ink();
                    c.save_state();
                    c.set_fill_rgb(1.0, 0.93, 0.35);
                    c.rect(x - 1.0, y - 0.27 * size, ww + 2.0, size + 3.0);
                    c.fill_nonzero();
                    c.restore_state();
                }
                // Dấu cách nằm trong chuỗi để bôi đen và chép ra đúng chữ.
                let s = if i + 1 < words.len() { format!("{w} ") } else { w.clone() };
                self.put(x, y, &s, f, size);
                x += ww + sp;
            }
            x
        }

        fn known(&self, s: &str) -> String {
            s.chars().map(|c| drawable(&self.faces[0], c)).collect()
        }

        fn text(&mut self, q: &Para) {
            let f = (q.bold || q.level > 0) as usize;
            let size = if q.level == 1 { SIZE + 1.0 } else { SIZE };
            let x0 = LEFT + q.indent * (W - LEFT - RIGHT);
            let avail = W - RIGHT - x0;
            for hard in self.known(&q.text).split('\n') {
                let (body, tail) = match hard.split_once('\t') {
                    Some((a, b)) => (a, Some(b.trim())),
                    None => (hard, None),
                };
                let sp = width(&self.faces[f], " ", size);
                let tail_w = tail.map_or(0.0, |t| width(&self.faces[f], t, size) + 3.0 * sp);
                let mut rows = self.wrap(body, f, size, avail);
                if tail.is_some() && rows.last().is_some_and(|r| r.1 + tail_w > avail) {
                    rows.push((Vec::new(), 0.0));
                }
                let n = rows.len();
                for (i, (words, rw)) in rows.iter().enumerate() {
                    if self.y < TOP {
                        self.new_sheet();
                    }
                    let x = match q.align {
                        Align::Left => x0,
                        Align::Center => LEFT + (W - LEFT - RIGHT - rw) * 0.5,
                        Align::Right => W - RIGHT - rw,
                    };
                    let y = self.y;
                    let x = self.row(words, x, y, f, size, &q.doubts);
                    if let (Some(t), true) = (tail, i + 1 == n) {
                        let dot = width(&self.faces[f], ".", size);
                        let tx = W - RIGHT - width(&self.faces[f], t, size);
                        let k = ((tx - sp - x) / dot).floor().max(0.0) as usize;
                        self.put(tx - sp - k as f32 * dot, y, &format!("{} ", ".".repeat(k)), f, size);
                        self.put(tx, y, t, f, size);
                    }
                    self.y -= LEAD;
                }
            }
            self.y -= 3.0;
        }

        fn picture(&mut self, im: &image::RgbImage, share: f32) {
            let full = W - LEFT - RIGHT;
            let mut w = share.clamp(0.2, 1.0) * full;
            let mut h = w * im.height() as f32 / im.width() as f32;
            let most = H - 2.0 * TOP - LEAD * 2.0;
            if h > most {
                (w, h) = (w * most / h, most);
            }
            if self.y + SIZE - h < TOP {
                self.new_sheet();
            }
            let mut jpg = Vec::new();
            if image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 88).encode_image(im).is_err() {
                return;
            }
            let k = self.images.len();
            self.images.push((im.width(), im.height(), jpg));
            let (x, y) = (LEFT + (full - w) * 0.5, self.y + SIZE - h);
            let s = self.sheets.last_mut().unwrap();
            s.images.push(k);
            s.c.save_state();
            s.c.transform([w, 0.0, 0.0, h, x, y]);
            s.c.x_object(Name(format!("I{k}").as_bytes()));
            s.c.restore_state();
            self.y = y - LEAD;
        }

        fn table(&mut self, t: &Table) {
            const PAD: f32 = 4.0;
            let grid = t.grid();
            let full = W - LEFT - RIGHT;
            let cols: Vec<f32> = columns(t).iter().map(|c| c * full).collect();
            let size = if cols.len() > 7 { 9.5 } else { 11.5 };
            let lead = size * 1.32;
            // Chữ của từng ô đã ngắt dòng, và bề cao tối thiểu của từng hàng.
            type Laid = (usize, usize, usize, usize, Vec<(Vec<String>, f32)>);
            let mut cells: Vec<Laid> = Vec::new();
            let mut tall = vec![lead + PAD; grid.len()];
            for (r, row) in grid.iter().enumerate() {
                for (c, s) in row.iter().enumerate() {
                    let Spot::Start(_, k) = *s else { continue };
                    let x = &t.rows[r][k];
                    let (nc, nr) = (x.cols.clamp(1, row.len() - c), x.rows.clamp(1, grid.len() - r));
                    let lines = self.wrap(&self.known(&x.text), x.bold as usize, size, cols[c..c + nc].iter().sum::<f32>() - 2.0 * PAD);
                    let need = lines.len() as f32 * lead + PAD;
                    if nr == 1 {
                        tall[r] = tall[r].max(need);
                    }
                    cells.push((r, c, k, nr, lines));
                }
            }
            for (r, _, _, nr, lines) in cells.iter().filter(|c| c.3 > 1) {
                let have: f32 = tall[*r..r + nr].iter().sum();
                tall[r + nr - 1] += (lines.len() as f32 * lead + PAD - have).max(0.0);
            }
            // Ngắt trang ở chỗ không có ô gộp nào vắt qua.
            let free = |r: usize| r >= grid.len() || !grid[r].iter().any(|s| matches!(s, Spot::Covered(_, _, true)));
            let mut from = 0;
            self.y += SIZE - 2.0;
            while from < grid.len() {
                let room = self.y - TOP;
                let mut to = from;
                let mut used = 0.0;
                for r in from..grid.len() {
                    used += tall[r];
                    if used > room {
                        break;
                    }
                    if free(r + 1) {
                        to = r + 1;
                    }
                }
                let whole = tall[from..].iter().sum::<f32>();
                if to == from || (from == 0 && to < grid.len() && whole < H - 2.0 * TOP) {
                    if self.y < H - TOP - 1.0 {
                        // Bảng vừa một trang thì đừng cắt đôi, sang trang mới.
                        self.new_sheet();
                        self.y = H - TOP;
                        continue;
                    }
                    to = (from + 1..=grid.len()).take_while(|&r| tall[from..r].iter().sum::<f32>() <= room).last().unwrap_or(from + 1);
                }
                let top = self.y;
                let y_of = |r: usize| top - tall[from..r].iter().sum::<f32>();
                for (r, c, k, nr, lines) in cells.iter().filter(|x| x.0 >= from && x.0 < to) {
                    let cell = &t.rows[*r][*k];
                    let nc = cell.cols.clamp(1, cols.len() - c);
                    let (x, w) = (LEFT + cols[..*c].iter().sum::<f32>(), cols[*c..c + nc].iter().sum::<f32>());
                    let (y0, y1) = (y_of(*r), y_of((r + nr).min(to)));
                    let g = self.ink();
                    g.set_line_width(0.5);
                    g.rect(x, y1, w, y0 - y1);
                    g.stroke();
                    let mut y = (y0 + y1) * 0.5 + lines.len() as f32 * lead * 0.5 - size * 0.95;
                    for (words, lw) in lines {
                        let tx = match cell.align {
                            Align::Left => x + PAD,
                            Align::Center => x + (w - lw) * 0.5,
                            Align::Right => x + w - PAD - lw,
                        };
                        self.row(words, tx, y, cell.bold as usize, size, &cell.doubts);
                        y -= lead;
                    }
                }
                self.y = y_of(to);
                from = to;
            }
            self.y -= LEAD;
        }
    }

    pub fn render(pages: &[PageOut], opt: Options) -> Result<Vec<u8>> {
        let fonts = [Font::load(false), Font::load(true)];
        let data = [fonts[0].data.clone(), fonts[1].data.clone()];
        let faces = [ttf_parser::Face::parse(&data[0], 0)?, ttf_parser::Face::parse(&data[1], 0)?];
        let mut t = Typist { faces, fonts, sheets: Vec::new(), y: 0.0, images: Vec::new(), mark: opt.mark };
        for (i, pg) in pages.iter().enumerate() {
            if i == 0 || opt.page_breaks {
                t.new_sheet();
            }
            for q in &pg.paras {
                match &q.body {
                    Body::Text => t.text(q),
                    Body::Table(b) => t.table(b),
                    Body::Picture(im) => t.picture(im, share(pg, im)),
                }
            }
        }
        let Typist { faces, fonts, sheets, images, .. } = t;

        let mut pdf = Pdf::new();
        let mut next = 1;
        let mut id = || {
            next += 1;
            Ref::new(next - 1)
        };
        let (cat, tree) = (id(), id());
        let font_ids = [id(), id()];
        let image_ids: Vec<Ref> = images.iter().map(|_| id()).collect();
        let page_ids: Vec<(Ref, Ref)> = sheets.iter().map(|_| (id(), id())).collect();
        pdf.catalog(cat).pages(tree);
        pdf.pages(tree).kids(page_ids.iter().map(|p| p.0)).count(page_ids.len() as i32);
        for ((pid, cid), c) in page_ids.iter().zip(sheets) {
            let mut p = pdf.page(*pid);
            p.media_box(Rect::new(0.0, 0.0, W, H)).parent(tree).contents(*cid);
            let mut res = p.resources();
            let mut fs = res.fonts();
            fs.pair(Name(b"F0"), font_ids[0]);
            fs.pair(Name(b"F1"), font_ids[1]);
            fs.finish();
            if !c.images.is_empty() {
                let mut xs = res.x_objects();
                for k in &c.images {
                    xs.pair(Name(format!("I{k}").as_bytes()), image_ids[*k]);
                }
                xs.finish();
            }
            res.finish();
            p.finish();
            pdf.stream(*cid, &c.c.finish());
        }
        for ((w, h, jpg), id) in images.iter().zip(&image_ids) {
            let mut im = pdf.image_xobject(*id, jpg);
            im.filter(pdf_writer::Filter::DctDecode);
            im.width(*w as i32).height(*h as i32).bits_per_component(8);
            im.color_space().device_rgb();
        }
        for (k, f) in fonts.iter().enumerate() {
            let (cid, desc, file, uni) = (id(), id(), id(), id());
            let base = format!("QTCHU{}+{}", ["A", "B"][k], own_name(&faces[k]));
            let base = base.as_bytes();
            let sys = SystemInfo { registry: Str(b"Adobe"), ordering: Str(b"Identity"), supplement: 0 };
            pdf.type0_font(font_ids[k]).base_font(Name(base)).encoding_predefined(Name(b"Identity-H")).descendant_font(cid).to_unicode(uni);
            let mut cf = pdf.cid_font(cid);
            cf.subtype(CidFontType::Type2).base_font(Name(base)).system_info(sys).font_descriptor(desc).default_width(0.0);
            cf.cid_to_gid_map_predefined(Name(b"Identity"));
            let mut ws = cf.widths();
            for (g, (_, w)) in &f.used {
                ws.consecutive(*g, [*w]);
            }
            ws.finish();
            cf.finish();
            let face = &faces[k];
            let s = 1000.0 / face.units_per_em() as f32;
            let b = face.global_bounding_box();
            pdf.font_descriptor(desc)
                .name(Name(base))
                .flags(FontFlags::SERIF | FontFlags::NON_SYMBOLIC)
                .bbox(Rect::new(b.x_min as f32 * s, b.y_min as f32 * s, b.x_max as f32 * s, b.y_max as f32 * s))
                .italic_angle(0.0)
                .ascent(face.ascender() as f32 * s)
                .descent(face.descender() as f32 * s)
                .cap_height(face.capital_height().unwrap_or(1300) as f32 * s)
                .stem_v(if k == 1 { 140.0 } else { 80.0 })
                .font_file2(file);
            let sub = subsetter::subset(&f.data, 0, &f.map).map_err(|e| anyhow::anyhow!("Không nhúng được font: {e:?}"))?;
            pdf.stream(file, &sub).pair(Name(b"Length1"), sub.len() as i32);
            let mut cm = UnicodeCmap::new(Name(b"QuetChu"), sys);
            for (g, (c, _)) in &f.used {
                cm.pair(*g, *c);
            }
            pdf.stream(uni, &cm.finish());
        }
        Ok(pdf.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn sample() -> Vec<PageOut> {
        let p = |t: &str, a, b| Para { text: t.into(), align: a, bold: b, indent: 0.0, span: (0.0, 0.0), doubts: vec![("thuột".into(), 2)], ..Default::default() };
        let long = "Kỹ thuột định vị hoạt chất trong thể micelle ".repeat(80);
        let cell = |t: &str, cols, rows| crate::layout::Cell { text: t.into(), cols, rows, bold: rows > 1, ..Default::default() };
        let mut rows = vec![vec![cell("Chất diện hoạt", 1, 2), cell("Độ tan < 5 (mg/ml)", 2, 1)], vec![cell("RT", 1, 1), cell("CPT", 1, 1)]];
        rows.extend((0..60).map(|i| vec![cell("Tween 80 thuột", 1, 1), cell(&format!("0,{i}"), 1, 1), cell("", 1, 1)]));
        let table = Para { body: Body::Table(Table { rows }), ..Default::default() };
        let picture = Para { body: Body::Picture(image::RgbImage::from_pixel(60, 40, image::Rgb([200, 20, 20])).into()), ..Default::default() };
        let mut math = p("Độ tan = a/b mg/ml", Align::Center, false);
        math.math = vec![("a/b".into(), "\\frac{a}{b}".into())];
        let mut head = p("2.1. Độ tan", Align::Left, true);
        head.level = 2;
        let paras = vec![p("MỤC LỤC", Align::Center, true), p("Bảng 2.1. Một số biệt dược\t4", Align::Left, false), p(&long, Align::Left, false), head, table, picture, math];
        vec![PageOut { number: None, title: "a.jpg".into(), preview: Arc::new(image::GrayImage::new(2, 2)), paras, warnings: vec![], mended: vec![], renumbered: vec![] }; 2]
    }

    #[test]
    fn writes_all_formats() {
        let o = Options { mark: true, page_breaks: true };
        let d = docx(&sample(), o).unwrap();
        assert_eq!(&d[..2], b"PK");
        assert!(d.windows(16).any(|w| w == b"word/media/image") || d.windows(10).any(|w| w == b"word/media"));
        let p = pdf::render(&sample(), o).unwrap();
        assert_eq!(&p[..5], b"%PDF-");
        let t = txt(&sample(), o);
        assert!(t.contains("Một số biệt dược .......... 4") && t.contains("Chất diện hoạt | Độ tan < 5 (mg/ml) | \r\n | RT | CPT\r\n") && t.contains("[Hình]"));
        if let Some(dir) = std::env::var_os("QUETCHU_TEST_OUT") {
            std::fs::write(Path::new(&dir).join("thu.docx"), d).unwrap();
            std::fs::write(Path::new(&dir).join("thu.pdf"), p).unwrap();
        }
    }

    #[test]
    fn formulas_replace_their_marks() {
        let x = with_formulas("<w:document xmlns:w=\"w\"><w:p><w:r><w:t>a </w:t></w:r><w:r><w:rPr /><w:t>@CT0@</w:t></w:r><w:r><w:t> b</w:t></w:r></w:p></w:document>", &["<m:oMath>X</m:oMath>".into()]);
        assert_eq!(x, "<w:document xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\" xmlns:w=\"w\"><w:p><w:r><w:t>a </w:t></w:r><m:oMath>X</m:oMath><w:r><w:t> b</w:t></w:r></w:p></w:document>");
    }

    #[test]
    fn long_words_and_long_cells_share_the_width() {
        let c = |t: &str| crate::layout::Cell { text: t.into(), cols: 1, rows: 1, ..Default::default() };
        let w = columns(&Table { rows: vec![vec![c("n"), c("Độ hòa tan của 2 viên không tương tự nhau"), c("35,95")]] });
        assert!(w[0] < w[2] && w[2] < w[1] && (w.iter().sum::<f32>() - 1.0).abs() < 1e-4, "{w:?}");
    }

    #[test]
    fn marks_only_doubtful_words() {
        let q = &sample()[0].paras[2];
        let v = pieces(&q.text, &q.doubts, true);
        assert!(v.iter().any(|x| x.0 == "thuột" && x.1));
        assert!(v.iter().filter(|x| x.1).all(|x| x.0 == "thuột"));
        assert_eq!(v.iter().map(|x| x.0.as_str()).collect::<String>(), q.text);
        assert_eq!(pieces(&q.text, &q.doubts, false).len(), 1);
    }
}
