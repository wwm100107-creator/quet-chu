//! Xuất kết quả ra DOCX, PDF, TXT.
use crate::layout::{Align, Para};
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
            s.push_str(&q.text.replace('\t', " .......... ").replace('\n', "\r\n"));
            s.push_str("\r\n");
        }
    }
    s
}

/// Cắt đoạn văn thành từng mẩu: (chữ, có tô vàng không).
fn pieces(p: &Para, mark: bool) -> Vec<(String, bool)> {
    let bad = |w: &str| mark && p.doubts.iter().any(|d| d.1 >= 2 && d.0 == w);
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut push = |s: &str, m: bool| match out.last_mut() {
        Some(l) if l.1 == m => l.0.push_str(s),
        _ => out.push((s.to_string(), m)),
    };
    let mut word = String::new();
    for c in p.text.chars() {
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

/// Bề rộng vùng chữ trên giấy A4 (lề 3 cm trái, 2 cm phải), đơn vị twip.
const TEXT_W: f32 = 9070.0;

fn docx(pages: &[PageOut], opt: Options) -> Result<Vec<u8>> {
    use docx_rs::*;
    let font = RunFonts::new().ascii("Times New Roman").hi_ansi("Times New Roman").cs("Times New Roman").east_asia("Times New Roman");
    let mut d = Docx::new()
        .default_fonts(font)
        .default_size(26)
        .page_size(11906, 16838)
        .page_margin(PageMargin::new().top(1134).bottom(1134).left(1701).right(1134));
    for (i, pg) in pages.iter().enumerate() {
        for (k, q) in pg.paras.iter().enumerate() {
            let mut p = Paragraph::new()
                .align(match q.align {
                    Align::Center => AlignmentType::Center,
                    Align::Right => AlignmentType::Right,
                    Align::Left => AlignmentType::Left,
                })
                .line_spacing(LineSpacing::new().line(312).after(60));
            if q.indent > 0.0 {
                p = p.indent(Some((q.indent * TEXT_W) as i32), None, None, None);
            }
            if q.text.contains('\t') {
                p = p.add_tab(Tab::new().val(TabValueType::Right).leader(TabLeaderType::Dot).pos(TEXT_W as usize));
            }
            if k == 0 && i > 0 && opt.page_breaks {
                p = p.page_break_before(true);
            }
            for (text, hl) in pieces(q, opt.mark) {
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
                if q.bold {
                    r = r.bold();
                }
                if hl {
                    r = r.highlight("yellow");
                }
                p = p.add_run(r);
            }
            d = d.add_paragraph(p);
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    d.build().pack(&mut out)?;
    Ok(out.into_inner())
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

    fn width(face: &ttf_parser::Face, s: &str) -> f32 {
        let u = face.units_per_em() as f32;
        s.chars().map(|c| face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)).unwrap_or(0) as f32 / u * SIZE).sum()
    }

    pub fn render(pages: &[PageOut], opt: Options) -> Result<Vec<u8>> {
        let mut fonts = [Font::load(false), Font::load(true)];
        let data = [fonts[0].data.clone(), fonts[1].data.clone()];
        let faces = [ttf_parser::Face::parse(&data[0], 0)?, ttf_parser::Face::parse(&data[1], 0)?];
        let mut sheets: Vec<Content> = Vec::new();
        let mut y = 0.0f32;
        for (pi, pg) in pages.iter().enumerate() {
            if pi == 0 || opt.page_breaks {
                sheets.push(Content::new());
                y = H - TOP - SIZE;
            }
            for q in &pg.paras {
                let f = q.bold as usize;
                let x0 = LEFT + q.indent * (W - LEFT - RIGHT);
                let avail = W - RIGHT - x0;
                let bad = |w: &str| opt.mark && q.doubts.iter().any(|d| d.1 >= 2 && d.0 == w);
                for hard in q.text.split('\n') {
                    let (body, tail) = match hard.split_once('\t') {
                        Some((a, b)) => (a, Some(b.trim())),
                        None => (hard, None),
                    };
                    let sp = width(&faces[f], " ");
                    let tail_w = tail.map_or(0.0, |t| width(&faces[f], t) + 3.0 * sp);
                    // Xuống dòng theo bề rộng thật của chữ.
                    let mut rows: Vec<(Vec<&str>, f32)> = vec![(Vec::new(), 0.0)];
                    for w in body.split_whitespace() {
                        let ww = width(&faces[f], w);
                        let r = rows.last_mut().unwrap();
                        let add = if r.0.is_empty() { ww } else { ww + sp };
                        if r.1 + add > avail && !r.0.is_empty() {
                            rows.push((vec![w], ww));
                        } else {
                            r.0.push(w);
                            r.1 += add;
                        }
                    }
                    if tail.is_some() && rows.last().is_some_and(|r| r.1 + tail_w > avail) {
                        rows.push((Vec::new(), 0.0));
                    }
                    let n = rows.len();
                    for (ri, (words, rw)) in rows.iter().enumerate() {
                        if y < TOP {
                            sheets.push(Content::new());
                            y = H - TOP - SIZE;
                        }
                        let c = sheets.last_mut().unwrap();
                        let mut x = match q.align {
                            Align::Left => x0,
                            Align::Center => LEFT + (W - LEFT - RIGHT - rw) * 0.5,
                            Align::Right => W - RIGHT - rw,
                        };
                        let mut put = |c: &mut Content, x: f32, s: &str| {
                            let face = &faces[f];
                            let mut enc = Vec::new();
                            for ch in s.chars() {
                                let g = face.glyph_index(ch).map_or(0, |g| g.0);
                                let id = fonts[f].map.remap(g);
                                let adv = face.glyph_hor_advance(ttf_parser::GlyphId(g)).unwrap_or(0) as f32 * 1000.0 / face.units_per_em() as f32;
                                fonts[f].used.insert(id, (ch, adv));
                                enc.extend(id.to_be_bytes());
                            }
                            c.begin_text();
                            c.set_font(Name(if f == 1 { b"F1" } else { b"F0" }), SIZE);
                            c.next_line(x, y);
                            c.show(Str(&enc));
                            c.end_text();
                        };
                        for (wi, w) in words.iter().enumerate() {
                            let ww = width(&faces[f], w);
                            if bad(w) {
                                c.save_state();
                                c.set_fill_rgb(1.0, 0.93, 0.35);
                                c.rect(x - 1.0, y - 3.5, ww + 2.0, SIZE + 3.0);
                                c.fill_nonzero();
                                c.restore_state();
                            }
                            // Dấu cách nằm trong chuỗi để bôi đen và chép ra đúng chữ.
                            let s = if wi + 1 < words.len() { format!("{w} ") } else { w.to_string() };
                            put(c, x, &s);
                            x += ww + sp;
                        }
                        if let (Some(t), true) = (tail, ri + 1 == n) {
                            let dot = width(&faces[f], ".");
                            let tx = W - RIGHT - width(&faces[f], t);
                            let k = ((tx - sp - x) / dot).floor().max(0.0) as usize;
                            put(c, tx - sp - k as f32 * dot, &format!("{} ", ".".repeat(k)));
                            put(c, tx, t);
                        }
                        y -= LEAD;
                    }
                }
                y -= 3.0;
            }
        }

        let mut pdf = Pdf::new();
        let mut next = 1;
        let mut id = || {
            next += 1;
            Ref::new(next - 1)
        };
        let (cat, tree) = (id(), id());
        let font_ids = [id(), id()];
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
            res.finish();
            p.finish();
            pdf.stream(*cid, &c.finish());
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
        let p = |t: &str, a, b| Para { text: t.into(), align: a, bold: b, indent: 0.0, span: (0.0, 0.0), doubts: vec![("thuột".into(), 2)] };
        let long = "Kỹ thuột định vị hoạt chất trong thể micelle ".repeat(80);
        let paras = vec![p("MỤC LỤC", Align::Center, true), p("Bảng 2.1. Một số biệt dược\t4", Align::Left, false), p(&long, Align::Left, false)];
        vec![PageOut { title: "a.jpg".into(), preview: Arc::new(image::GrayImage::new(2, 2)), paras, warnings: vec![], mended: vec![], renumbered: vec![] }; 2]
    }

    #[test]
    fn writes_all_formats() {
        let o = Options { mark: true, page_breaks: true };
        let d = docx(&sample(), o).unwrap();
        assert_eq!(&d[..2], b"PK");
        let p = pdf::render(&sample(), o).unwrap();
        assert_eq!(&p[..5], b"%PDF-");
        assert!(txt(&sample(), o).contains("Một số biệt dược .......... 4"));
    }

    #[test]
    fn marks_only_doubtful_words() {
        let q = &sample()[0].paras[2];
        let v = pieces(q, true);
        assert!(v.iter().any(|x| x.0 == "thuột" && x.1));
        assert!(v.iter().filter(|x| x.1).all(|x| x.0 == "thuột"));
        assert_eq!(v.iter().map(|x| x.0.as_str()).collect::<String>(), q.text);
        assert_eq!(pieces(q, false).len(), 1);
    }
}
