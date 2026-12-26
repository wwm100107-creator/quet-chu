//! Nối các bước: ghép ảnh, nắn trang, đọc chữ nhiều lần, bỏ phiếu, dựng đoạn văn.
use crate::clean::{self, Leader};
use crate::geom::Mat3;
use crate::grouping::{Analysis, Page};
use crate::img::Gray;
use crate::layout::{self, Para};
use crate::mosaic::{self, Source};
use crate::markup;
use crate::ocr::{Engine, Mode, Word};
use crate::photo::Photo;
use crate::chandra::{self, Letter};
use crate::series::{self, Pan, Shot};
use crate::{contents, fuse, marks, rectify, store, vote};
use rayon::prelude::*;
use anyhow::{Result, anyhow};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, mpsc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Vie,
    VieEng,
    Eng,
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub lang: Lang,
    /// Giữ nguyên chỗ xuống dòng như trên giấy thay vì nối thành đoạn.
    pub keep_lines: bool,
    /// Chạy mô hình bằng CPU: chậm hơn nhiều, dành cho máy không có card đồ họa phù hợp.
    pub cpu: bool,
}

/// Lời khuyên đi kèm cảnh báo khi có mô hình mà card không chạy nổi. App hiện ô đọc bằng CPU khi thấy câu này.
pub const TRY_CPU: &str = ". Bật chế độ đọc bằng CPU rồi đọc lại thì đúng hơn nhiều, nhưng mỗi trang mất vài phút";

#[derive(Clone)]
pub struct PageOut {
    pub title: String,
    /// Trang đã ghép và nắn phẳng, để người dùng đối chiếu.
    pub preview: Arc<image::GrayImage>,
    pub paras: Vec<Para>,
    pub warnings: Vec<String>,
    /// Số trang in trên giấy.
    pub number: Option<String>,
    /// Những từ app đã tự sửa dấu sau khi soi lại ảnh: (đọc ra, sửa thành).
    pub mended: Vec<(String, String)>,
    /// Những số mục, số trang trong mục lục app đã sửa theo thứ tự.
    pub renumbered: Vec<(String, String)>,
}

/// Bộ đọc phụ đọc mỗi trang vài lần ở cỡ và độ giãn khác nhau: (ngôn ngữ, cao chữ, tỉ lệ ngang/cao muốn có).
fn plan(s: &Settings) -> Vec<(Mode, &'static str, f32, f32)> {
    let (a, b) = match s.lang {
        Lang::Vie => ("vie", "vie"),
        Lang::VieEng => ("vie", "vie+eng"),
        Lang::Eng => ("eng", "eng"),
    };
    let mut v = vec![(Mode::Neural, a, 34.0, 0.92), (Mode::Neural, a, 26.0, 0.75), (Mode::Neural, b, 30.0, 0.82)];
    if guide(s) {
        v.push((Mode::Classic, "vie", 34.0, 0.92));
    }
    v
}

/// Bộ đọc phụ chỉ chỗ từng chữ cái không chính xác, nên cần thêm một lần đọc bằng cách so khớp hình dạng (luôn
/// đứng cuối kế hoạch, không tham gia bỏ phiếu) để biết phải soi dấu ở đâu.
fn guide(s: &Settings) -> bool {
    s.lang != Lang::Eng
}

struct Sheet {
    title: String,
    img: Arc<Gray>,
    /// Bản màu của trang, JPEG, cùng tỉ lệ với `preview`.
    photo: Vec<u8>,
    /// Trang ở tỉ lệ tự nhiên: để người dùng xem và để mô hình đọc.
    preview: Arc<image::GrayImage>,
    leaders: Vec<Leader>,
    letter: f32,
    aspect: f32,
    /// Thuộc trang nào trong kết quả; `extra` là hình sup chưa ghép được, đọc riêng.
    page: usize,
    extra: bool,
    warnings: Vec<String>,
}

/// Bản màu để cắt hình minh hoạ to gấp chừng này lần bản xem trước.
pub const DETAIL: f32 = 1.4;
/// Chữ cao hơn mức này thì thu trang lại: không đọc được thêm gì mà tốn RAM, khoá luận vài chục trang là cạn.
const TALL: f32 = 52.0;

fn sheet(sources: &[Source], page: usize, title: String, extra: bool) -> Sheet {
    let exact: Option<Vec<Shot>> = sources.iter().map(|s| Some(Shot { rgb: s.rgb.clone(), overlay: s.overlay.clone(), pan: Pan::of(&s.to_main)? })).collect();
    let (ink, color, zoom) = match exact.filter(|_| series::letterbox(&sources[0].rgb).is_some()) {
        Some(shots) => {
            let w = series::compose(&shots, 3.2);
            (w.ink, Arc::new(w.color), 1.0)
        }
        None => {
            let m = mosaic::build(sources, 3.2);
            (m.ink, sources[0].rgb.clone(), m.zoom)
        }
    };
    let r = rectify::rectify(&ink);
    drop(ink);
    let mut c = clean::clean(&r.img);
    let from = (c.img.w, c.img.h);
    let shrink = (TALL / c.letter as f32).min(1.0);
    if shrink < 0.95 {
        c.img = c.img.resize((c.img.w as f32 * shrink) as usize, (c.img.h as f32 * shrink) as usize);
        c.letter = (c.letter as f32 * shrink).round() as usize;
        c.leaders.iter_mut().for_each(|l| (l.x0, l.x1, l.y) = (l.x0 * shrink, l.x1 * shrink, l.y * shrink));
    }
    // Trả chữ về tỉ lệ tự nhiên (trang chụp nghiêng bị bóp ngang).
    let natural = c.img.w as f32 * (0.9 / c.aspect).clamp(0.8, 2.2);
    let f = (1500.0 / natural).min(1.0);
    let small = c.full.resize((natural * f) as usize, (from.1 as f32 * shrink * f) as usize);
    // Bản màu nắn y hệt bản để đọc, giữ dạng nén: chỉ dùng tới khi trang có hình minh hoạ.
    let (pw, ph) = ((small.w as f32 * DETAIL) as usize, (small.h as f32 * DETAIL) as usize);
    let (kx, ky) = (from.0 as f64 / pw as f64, from.1 as f64 / ph as f64);
    let mut flat = image::RgbImage::new(pw as u32, ph as u32);
    flat.as_mut().par_chunks_mut(pw * 3).enumerate().for_each(|(y, row)| {
        for (x, o) in row.chunks_exact_mut(3).enumerate() {
            let u = (x as f64 + 0.5) * kx - 0.5;
            let u = if c.columns.is_empty() { u } else { c.columns[(u.max(0.0) as usize).min(c.columns.len() - 1)] as f64 };
            let p = r.pose.at(u + c.off.0 as f64, (y as f64 + 0.5) * ky - 0.5 + c.off.1 as f64);
            let p = ((p.0 + 0.5) / zoom - 0.5, (p.1 + 0.5) / zoom - 0.5);
            let out = p.0 < 0.0 || p.1 < 0.0 || p.0 >= color.width() as f64 || p.1 >= color.height() as f64;
            let v = if out { [255.0; 3] } else { series::pick(&color, p) };
            (0..3).for_each(|n| o[n] = v[n] as u8);
        }
    });
    let mut photo = Vec::new();
    let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut photo, 92).encode_image(&flat);
    Sheet { photo, title, preview: Arc::new(small.to_image()), img: Arc::new(c.img), leaders: c.leaders, letter: c.letter as f32, aspect: c.aspect, page, extra, warnings: Vec::new() }
}

/// "điện → diện (3), đề → để": gom các từ sửa giống nhau.
pub fn mended_list(m: &[(String, String)]) -> String {
    let mut seen: Vec<(&(String, String), usize)> = Vec::new();
    for c in m {
        match seen.iter_mut().find(|s| s.0 == c) {
            Some(s) => s.1 += 1,
            None => seen.push((c, 1)),
        }
    }
    let one = |(c, n): &(&(String, String), usize)| format!("{} → {}{}", c.0, c.1, if *n > 1 { format!(" ({n})") } else { String::new() });
    seen.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// Chữ của từng dòng và mức chắc chắn của từng từ, theo mô hình soi chữ.
type Eyes = (Vec<Vec<vote::Token>>, Vec<Vec<f32>>);

/// Làm mọi việc trong `todo` bằng `slots` luồng, trả về những việc hỏng. Hỏng liên tục mà không việc nào xong thì
/// thôi luôn, phần chưa làm cũng tính là hỏng: lúc đó mô hình đã treo hoặc đã tắt.
fn round(todo: &[usize], slots: usize, cancel: &AtomicBool, one: &(dyn Fn(usize) -> bool + Sync)) -> Vec<usize> {
    let (next, streak) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let done: Mutex<HashSet<usize>> = Mutex::new(HashSet::new());
    std::thread::scope(|sc| {
        for _ in 0..slots {
            sc.spawn(|| {
                while !cancel.load(Relaxed) && streak.load(Relaxed) < 2 * slots {
                    let Some(&i) = todo.get(next.fetch_add(1, Relaxed)) else { break };
                    if one(i) {
                        streak.store(0, Relaxed);
                        done.lock().unwrap().insert(i);
                    } else {
                        streak.fetch_add(1, Relaxed);
                    }
                }
            });
        }
    });
    let done = done.into_inner().unwrap();
    todo.iter().copied().filter(|i| !done.contains(i)).collect()
}

/// Cắt từng dòng chữ của các trang cho mô hình soi chữ đọc. Nó không thấy câu trên câu dưới nên ít đoán hơn.
/// Kèm theo là số dòng của từng trang mà mô hình không trả lời dù đã hỏi lại.
fn inspect(sheets: &[Sheet], lines: &[Option<Vec<Vec<vote::Token>>>], wanted: &[bool], engine: &Engine, cpu: bool, cancel: &AtomicBool, step: &(dyn Fn(f32) + Sync)) -> Result<(Vec<Eyes>, Vec<usize>)> {
    let mut out: Vec<Eyes> = lines.iter().map(|l| { let n = l.as_ref().map_or(0, Vec::len); (vec![Vec::new(); n], vec![Vec::new(); n]) }).collect();
    let mut jobs: Vec<(usize, usize, [f32; 4])> = Vec::new();
    for (k, ls) in lines.iter().enumerate().filter(|(k, _)| wanted[*k]) {
        for (l, ts) in ls.iter().flatten().enumerate() {
            let real: Vec<&vote::Token> = ts.iter().filter(|t| t.text.chars().any(char::is_alphanumeric)).collect();
            if real.iter().map(|t| t.text.chars().filter(|c| c.is_alphanumeric()).count()).sum::<usize>() < 2 {
                continue;
            }
            let side = |f: fn(&vote::Token) -> f32, m: fn(f32, f32) -> f32| real.iter().map(|t| f(t)).reduce(m).unwrap();
            let b = [side(|t| t.x0, f32::min), side(|t| t.y0, f32::min), side(|t| t.x1, f32::max), side(|t| t.y1, f32::max)];
            // Khung quá cao là nhiều dòng hoặc vệt bẩn bị gộp vào.
            if b[3] - b[1] < 4.0 * sheets[k].letter {
                jobs.push((k, l, b));
            }
        }
    }
    let mut unread = vec![0; sheets.len()];
    if jobs.is_empty() {
        return Ok((out, unread));
    }
    let timing = std::env::var_os("QUETCHU_TIMING").is_some();
    let mut reader = chandra::Reader::start(engine, &chandra::LINE, cpu, cancel)?;
    let got: Mutex<Vec<(usize, Vec<Letter>)>> = Mutex::new(Vec::new());
    let mut left: Vec<usize> = (0..jobs.len()).collect();
    // Máy quá tải thì mô hình có lúc khựng cả phút, các dòng đang chờ bị quá giờ. Hỏi lại thì gần như luôn được.
    for time in 1..=3 {
        if timing {
            eprintln!("soi lần {time}: {} dòng", left.len());
        }
        let before = left.len();
        left = round(&left, chandra::LINE.slots, cancel, &|i| {
            let (k, _, b) = jobs[i];
            let r = reader.line(&strip(&sheets[k], b), cancel);
            if let (true, Err(e)) = (timing, &r) {
                eprintln!("soi dòng {i}: {e:#}");
            }
            let Ok(l) = r else { return false };
            let mut g = got.lock().unwrap();
            g.push((i, l));
            step(g.len() as f32 / jobs.len() as f32);
            true
        });
        if left.is_empty() || time == 3 || cancel.load(Relaxed) {
            break;
        }
        // Không đọc được dòng nào nữa: tiến trình đã treo hoặc đã tắt, mở lại từ đầu.
        if left.len() == before || !reader.alive() {
            drop(reader);
            match chandra::Reader::start(engine, &chandra::LINE, cpu, cancel) {
                Ok(r) => reader = r,
                Err(_) => break,
            }
        }
    }
    left.iter().for_each(|&i| unread[jobs[i].0] += 1);
    for (i, letters) in got.into_inner().unwrap() {
        let (k, l, b) = jobs[i];
        let (toks, sure) = split(&letters, b);
        // Đọc ra dài gấp mấy lần dòng thật là đang viết lặp.
        if toks.len() <= 2 * lines[k].as_ref().unwrap()[l].len() + 4 {
            (out[k].0[l], out[k].1[l]) = (toks, sure);
        }
    }
    Ok((out, unread))
}

/// Ảnh một dòng ở tỉ lệ tự nhiên, chữ cao cỡ mô hình quen nhìn.
fn strip(s: &Sheet, b: [f32; 4]) -> image::GrayImage {
    let l = s.letter;
    let (x0, y0) = ((b[0] - 0.4 * l).max(0.0) as usize, (b[1] - 0.3 * l).max(0.0) as usize);
    let (x1, y1) = (((b[2] + 0.4 * l) as usize).min(s.img.w), ((b[3] + 0.3 * l) as usize).min(s.img.h));
    let (w, h) = ((x1 - x0).max(1), (y1 - y0).max(1));
    let mut cut = Gray::new(w, h, 1.0);
    for y in 0..h.min(s.img.h - y0) {
        cut.d[y * w..(y + 1) * w].copy_from_slice(&s.img.d[(y0 + y) * s.img.w + x0..(y0 + y) * s.img.w + x0 + w]);
    }
    let k = (32.0 / l).clamp(0.3, 2.0);
    let wide = k * (0.9 / s.aspect).clamp(0.8, 2.2);
    cut.resize(((w as f32 * wide) as usize).max(28), ((h as f32 * k) as usize).max(28)).to_image()
}

/// Tách câu trả lời thành từng từ, chỗ của mỗi từ ước theo số chữ cái.
fn split(l: &[Letter], b: [f32; 4]) -> (Vec<vote::Token>, Vec<f32>) {
    let n = l.len().max(1) as f32;
    let at = |i: usize| b[0] + (b[2] - b[0]) * i as f32 / n;
    let (mut toks, mut sure) = (Vec::new(), Vec::new());
    let mut from = 0;
    for i in 0..=l.len() {
        if i < l.len() && !l[i].0.is_whitespace() {
            continue;
        }
        if i > from {
            toks.push(vote::Token { text: l[from..i].iter().map(|c| c.0).collect(), doubt: 0, x0: at(from), y0: b[1], x1: at(i), y1: b[3], glyphs: Vec::new() });
            sure.push(l[from..i].iter().map(|c| c.1).fold(1.0, f32::min));
        }
        from = i + 1;
    }
    (toks, sure)
}

/// Các hình đứng cạnh nhau trên một hàng thì cắt chung một tấm, để trong Word chúng vẫn cạnh nhau. Chỉ gộp trong một
/// dãy hình liền nhau, không có chữ xen giữa.
fn join_pictures(blocks: &mut Vec<markup::Block>) {
    let mut i = 0;
    while i < blocks.len() {
        let n = blocks[i..].iter().take_while(|b| b.is_picture()).count();
        if n < 2 {
            i += 1;
            continue;
        }
        let mut rows: Vec<markup::Block> = Vec::new();
        for b in blocks.drain(i..i + n) {
            let beside = |r: &markup::Block| {
                let shared = r.bbox[3].min(b.bbox[3]) - r.bbox[1].max(b.bbox[1]);
                shared > 0.5 * (r.bbox[3] - r.bbox[1]).min(b.bbox[3] - b.bbox[1])
            };
            match rows.iter_mut().find(|r| beside(r)) {
                Some(r) => r.bbox = [r.bbox[0].min(b.bbox[0]), r.bbox[1].min(b.bbox[1]), r.bbox[2].max(b.bbox[2]), r.bbox[3].max(b.bbox[3])],
                None => rows.push(b),
            }
        }
        rows.sort_by(|a, b| a.bbox[1].total_cmp(&b.bbox[1]));
        let k = rows.len();
        blocks.splice(i..i, rows);
        i += k;
    }
}

/// Số trang in ở đầu hoặc cuối trang: lấy ra khỏi phần chữ, để nó không chen vào giữa câu.
fn take_number(blocks: &mut Vec<markup::Block>) -> Option<String> {
    let of = |b: &markup::Block| -> Option<String> {
        let [l] = &b.lines[..] else { return None };
        let [w] = &l.words[..] else { return None };
        let t = w.text.trim_matches(['-', '–', '.', ' ']);
        let good = l.slots.is_empty() && l.tail.is_empty() && !t.is_empty() && t.len() <= 6 && (t.chars().all(|c| c.is_ascii_digit()) || roman(t).is_some());
        (good && (b.is_running() || b.bbox[3] < 0.08 || b.bbox[1] > 0.93)).then(|| t.to_string())
    };
    let i = (0..blocks.len()).find(|&i| of(&blocks[i]).is_some())?;
    of(&blocks.remove(i))
}

fn roman(s: &str) -> Option<usize> {
    let v: Vec<usize> = s.to_lowercase().chars().map(|c| Some(match c { 'i' => 1, 'v' => 5, 'x' => 10, 'l' => 50, 'c' => 100, _ => return None })).collect::<Option<_>>()?;
    let n = (0..v.len()).fold(0i64, |n, i| if v.get(i + 1).is_some_and(|x| *x > v[i]) { n - v[i] as i64 } else { n + v[i] as i64 });
    (n > 0).then_some(n as usize)
}

/// Các số trang đọc được: (trang thứ mấy, là số Ả Rập, giá trị).
fn numbered(pages: &[PageOut]) -> Vec<(usize, bool, usize)> {
    let one = |(i, p): (usize, &PageOut)| {
        let t = p.number.as_deref()?;
        Some((i, t.starts_with(|c: char| c.is_ascii_digit()), t.parse().ok().or_else(|| roman(t))?))
    };
    pages.iter().enumerate().filter_map(one).collect()
}

/// Số trang nằm sát mép ảnh hay bị cắt mất nửa nên đọc nhầm. Trang trước và trang sau đã khớp nhau thì suy ra được nó.
fn mend_numbers(pages: &mut [PageOut]) {
    let known = numbered(pages);
    for w in known.windows(3) {
        let ((i, a, m), (j, _, n), (k, b, o)) = (w[0], w[1], w[2]);
        if a && b && o == m + (k - i) && n != m + (j - i) {
            pages[j].number = Some((m + (j - i)).to_string());
        }
    }
}

/// Số in trên giấy của các trang liền nhau phải liền nhau. Chỗ nào không khớp thì có thể thiếu trang hoặc sai thứ tự.
pub fn gaps(pages: &[PageOut]) -> Vec<String> {
    let name = |i: usize| pages[i].number.clone().unwrap_or_default();
    let mut out = Vec::new();
    for w in numbered(pages).windows(2) {
        let ((i, a, m), (j, b, n)) = (w[0], w[1]);
        if a != b || n == m + (j - i) {
            continue;
        }
        out.push(if n > m + (j - i) {
            format!("Giữa trang in số {} và trang in số {} có thể thiếu {} trang", name(i), name(j), n - m - (j - i))
        } else {
            format!("Trang in số {} đứng sau trang in số {}: có thể sai thứ tự, trùng trang, hoặc đọc nhầm số trang", name(j), name(i))
        });
    }
    out
}

/// Kéo nền giấy về trắng mà không đụng tới tông của ảnh in kín mảng: độ sáng của giấy đo ở những ô có giấy, ô nào toàn
/// hình tối thì lấy theo các ô giấy xung quanh.
fn whiten(page: &mut image::RgbImage) {
    const N: usize = 24;
    let (w, h) = (page.width() as usize, page.height() as usize);
    let raw = page.as_raw();
    let cell = |k: usize| -> [f32; 3] {
        let (cx, cy) = (k % N, k / N);
        let mut v: Vec<[u8; 3]> = Vec::new();
        for y in (cy * h / N..(cy + 1) * h / N).step_by(5) {
            v.extend((cx * w / N..(cx + 1) * w / N).step_by(5).map(|x| std::array::from_fn(|c| raw[(y * w + x) * 3 + c])));
        }
        if v.is_empty() {
            return [0.0; 3];
        }
        let i = v.len() * 80 / 100;
        v.select_nth_unstable_by_key(i, |p| p.iter().map(|c| *c as u32).sum::<u32>()).1.map(|c| c as f32)
    };
    let lum = |c: &[f32; 3]| c.iter().sum::<f32>() / 3.0;
    let mut grid: Vec<[f32; 3]> = (0..N * N).into_par_iter().map(cell).collect();
    let mut all: Vec<f32> = grid.iter().map(lum).collect();
    all.sort_by(f32::total_cmp);
    let usual = all[all.len() * 3 / 4];
    let paper: Vec<bool> = grid.iter().map(|c| lum(c) > usual * 0.72).collect();
    if usual < 60.0 || !paper.iter().any(|p| *p) {
        return;
    }
    let known = grid.clone();
    for (k, c) in grid.iter_mut().enumerate() {
        // Trung bình các ô giấy quanh đó, càng gần càng nặng; ô giấy thì chủ yếu theo chính nó.
        let (mut sum, mut n) = ([0.0f32; 3], 0.0f32);
        for (j, p) in known.iter().enumerate().filter(|(j, _)| paper[*j]) {
            let d = (k % N).abs_diff(j % N).pow(2) + (k / N).abs_diff(j / N).pow(2);
            let wt = 1.0 / (0.3 + d as f32).powi(2);
            (0..3).for_each(|i| sum[i] += wt * p[i]);
            n += wt;
        }
        *c = sum.map(|s| (s / n).max(40.0));
    }
    page.as_mut().par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        let fy = ((y as f32 + 0.5) / h as f32 * N as f32 - 0.5).clamp(0.0, N as f32 - 1.001);
        let (j, b) = (fy as usize, fy.fract());
        for (x, p) in row.chunks_exact_mut(3).enumerate() {
            let fx = ((x as f32 + 0.5) / w as f32 * N as f32 - 0.5).clamp(0.0, N as f32 - 1.001);
            let (i, a) = (fx as usize, fx.fract());
            for c in 0..3 {
                let g = |i: usize, j: usize| grid[j * N + i][c];
                let light = (g(i, j) * (1.0 - a) + g(i + 1, j) * a) * (1.0 - b) + (g(i, j + 1) * (1.0 - a) + g(i + 1, j + 1) * a) * b;
                // Gần trắng thì cho trắng hẳn, để hình chìm vào nền trang Word.
                p[c] = (p[c] as f32 / light * 1.05 * 255.0).min(255.0) as u8;
            }
        }
    });
}

/// Cắt hình minh hoạ, chừa một chút lề.
fn figure(page: &image::RgbImage, b: [f32; 4]) -> Option<image::RgbImage> {
    let (w, h) = (page.width() as f32, page.height() as f32);
    let (x0, y0) = (((b[0] - 0.008) * w).max(0.0) as u32, ((b[1] - 0.004) * h).max(0.0) as u32);
    let (x1, y1) = (((b[2] + 0.008) * w).min(w) as u32, ((b[3] + 0.004) * h).min(h) as u32);
    if x1 < x0 + 24 || y1 < y0 + 24 {
        return None;
    }
    let im = image::imageops::crop_imm(page, x0, y0, x1 - x0, y1 - y0).to_image();
    // Khung trống trơn thì không phải hình.
    let ink = im.pixels().step_by(3).filter(|p| p.0.iter().map(|v| *v as u32).sum::<u32>() < 450).count();
    (ink * 3 * 500 > (im.width() * im.height()) as usize).then_some(im)
}

struct Fused {
    blocks: Vec<markup::Block>,
    cells: Vec<fuse::Cell>,
    /// Các dòng của bộ đọc phụ mang chữ của kết quả ghép, để soi dấu.
    copy: Vec<Vec<vote::Token>>,
}

pub fn run(
    photos: &[Photo],
    analysis: &Analysis,
    pages: &[Page],
    engine: &Engine,
    set: Settings,
    cancel: &AtomicBool,
    progress: &(dyn Fn(&str, f32) + Sync),
) -> Result<Vec<PageOut>> {
    let plan = plan(&set);
    let singles: usize = pages.iter().map(|p| 1 + p.sups.iter().filter(|s| s.to_main.is_none()).count()).sum();
    // Mô hình mạnh chiếm phần lớn thời gian: một trang của nó tính bằng chừng này lượt của bộ đọc phụ.
    const HEAVY: usize = 12;
    // Soi từng dòng của một trang.
    const CLOSE: usize = 5;
    let total = singles * (plan.len() + HEAVY + CLOSE);
    let done = AtomicUsize::new(0);
    let model: Mutex<HashMap<usize, Result<(Vec<Letter>, bool)>>> = Mutex::new(HashMap::new());
    // Bằng CPU thì thanh tiến độ đứng yên vài phút mỗi trang, nên phải nói rõ đang tới đâu.
    let label = || if set.cpu { format!("Đọc bằng CPU, xong {}/{singles} trang", model.lock().unwrap().len()) } else { "Đọc chữ".into() };
    let absent: Mutex<Option<String>> = Mutex::new(None);
    let (tm, rm) = mpsc::channel::<(usize, Arc<image::GrayImage>)>();
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    // Chừa lại vài nhân để máy không bị đơ khi đang chạy.
    let workers = (cores * 2 / 3).clamp(1, 20);
    let reads: Mutex<HashMap<(usize, usize), Vec<Word>>> = Mutex::new(HashMap::new());
    let failed: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());
    let mut sheets: Vec<Sheet> = Vec::new();
    let (tx, rx) = mpsc::sync_channel::<(usize, usize, Arc<Gray>, (f32, f32))>(workers);
    let rx = Mutex::new(rx);
    progress("Ghép và nắn trang", 0.0);
    std::thread::scope(|sc| {
        for _ in 0..workers {
            sc.spawn(|| {
                loop {
                    let job = rx.lock().unwrap().recv();
                    let Ok((k, v, img, (letter, aspect))) = job else { break };
                    if !cancel.load(Relaxed) {
                        let (mode, lang, lh, want) = plan[v];
                        let sx = (want / aspect).clamp(0.8, 2.2);
                        let sy = (lh / letter).clamp(0.15, 3.0);
                        match engine.read(&img, mode, lang, 4, (sy * sx, sy), cancel) {
                            Ok(w) => {
                                reads.lock().unwrap().insert((k, v), w);
                            }
                            Err(e) => failed.lock().unwrap().push((k, format!("{e:#}"))),
                        }
                    }
                    let d = done.fetch_add(1, Relaxed) + 1;
                    progress(&label(), d as f32 / total as f32);
                }
            });
        }
        sc.spawn(|| {
            // Mở mô hình ngay từ đầu, trong lúc các trang còn đang được ghép.
            let mut reader = chandra::Reader::start(engine, &chandra::PAGE, set.cpu, cancel);
            for (k, img) in rm {
                let mut one = match &mut reader {
                    Ok(r) => r.read(&img, cancel),
                    Err(e) => Err(anyhow!("{e:#}")),
                };
                // Sập giữa chừng (thường do phần mềm khác giành bộ nhớ card): mở lại một lần.
                if one.is_err() && !cancel.load(Relaxed) && reader.as_mut().is_ok_and(|r| !r.alive()) {
                    drop(reader);
                    reader = chandra::Reader::start(engine, &chandra::PAGE, set.cpu, cancel);
                    if let Ok(r) = &reader {
                        one = r.read(&img, cancel);
                    }
                }
                model.lock().unwrap().insert(k, one);
                let d = done.fetch_add(HEAVY, Relaxed) + HEAVY;
                progress(&label(), d as f32 / total as f32);
            }
            if let Err(e) = reader {
                *absent.lock().unwrap() = Some(format!("{e:#}"));
            }
        });
        'p: for (pi, p) in pages.iter().enumerate() {
            let src = |i: usize, h: Mat3| Source { rgb: crate::grouping::pixels(&photos[i]), overlay: analysis.overlays[i].clone(), to_main: h };
            let mut group = vec![src(p.main, Mat3::IDENTITY)];
            group.extend(p.sups.iter().filter_map(|s| Some(src(s.photo, s.to_main?))));
            let mut todo = vec![(group, photos[p.main].name.clone(), false)];
            todo.extend(p.sups.iter().filter(|s| s.to_main.is_none()).map(|s| (vec![src(s.photo, Mat3::IDENTITY)], photos[s.photo].name.clone(), true)));
            for (group, title, extra) in todo {
                if cancel.load(Relaxed) {
                    break 'p;
                }
                let s = sheet(&group, pi, title, extra);
                for v in 0..plan.len() {
                    if tx.send((sheets.len(), v, s.img.clone(), (s.letter, s.aspect))).is_err() {
                        break 'p;
                    }
                }
                let _ = tm.send((sheets.len(), s.preview.clone()));
                sheets.push(s);
            }
        }
        drop(tx);
        drop(tm);
    });
    if cancel.load(Relaxed) {
        anyhow::bail!("Đã dừng theo yêu cầu");
    }
    for (k, e) in failed.into_inner().unwrap() {
        sheets[k].warnings.push(format!("Một lần đọc bị lỗi: {e}"));
    }
    if std::env::var_os("QUETCHU_TIMING").is_some() {
        sheets.iter().for_each(|s| eprintln!("{}: chữ {} px, ngang/cao {:.2}", s.title, s.letter, s.aspect));
    }
    let mut reads = reads.into_inner().unwrap();
    let voters = plan.len() - guide(&set) as usize;
    let guides: Vec<Option<Vec<Word>>> = (0..sheets.len()).map(|k| reads.remove(&(k, voters))).collect();
    let lex = vote::lexicon(reads.values());
    let mut lines: Vec<Option<Vec<Vec<vote::Token>>>> = (0..sheets.len())
        .map(|k| {
            let r: Vec<Vec<Word>> = (0..voters).filter_map(|v| reads.remove(&(k, v))).collect();
            (!r.is_empty()).then(|| vote::merge(&r, sheets[k].letter, &lex))
        })
        .collect();
    let raw = lines.clone();
    let owner: Vec<usize> = sheets.iter().zip(&lines).filter(|(_, l)| l.is_some()).map(|(s, _)| s.page).collect();
    let mut mended: Vec<Vec<(String, String)>> = vec![Vec::new(); pages.len()];
    let mut renumbered = mended.clone();
    if set.lang != Lang::Eng {
        progress("Soi lại dấu", 1.0);
        if guide(&set) {
            for (l, g) in lines.iter_mut().zip(&guides) {
                l.iter_mut().for_each(|l| marks::place_letters(l, g.as_deref().unwrap_or(&[])));
            }
        }
        let mut views: Vec<marks::View> = sheets
            .iter()
            .zip(&mut lines)
            .filter_map(|(s, l)| Some(marks::View { img: &s.img, letter: s.letter, aspect: s.aspect, lines: l.as_mut()? }))
            .collect();
        for c in marks::recheck(&mut views) {
            mended[owner[c.sheet]].push((c.from, c.to));
        }
    }
    let mut views: Vec<contents::View> = sheets
        .iter()
        .zip(&mut lines)
        .filter_map(|(s, l)| Some(contents::View { leaders: &s.leaders, letter: s.letter, lines: l.as_mut()? }))
        .collect();
    for c in contents::fix(&mut views) {
        renumbered[owner[c.sheet]].push((c.from, c.to));
    }
    // Ghép câu chữ của mô hình mạnh với vị trí và ý kiến của bộ đọc phụ.
    let mut model = model.into_inner().unwrap();
    let absent = absent.into_inner().unwrap();
    // Có mô hình mà card không chạy nổi thì vẫn còn đường CPU.
    let advice = if set.cpu || !store::missing(engine).is_empty() { "" } else { TRY_CPU };
    let mut strong: Vec<Option<Fused>> = Vec::new();
    let mut numbers: Vec<Option<String>> = vec![None; sheets.len()];
    let wanted: Vec<bool> = (0..sheets.len()).map(|k| matches!(model.get(&k), Some(Ok(_)))).collect();
    let base_done = done.load(Relaxed) as f32;
    let closer = inspect(&sheets, &raw, &wanted, engine, set.cpu, cancel, &|f| progress("Soi từng dòng", (base_done + f * (singles * CLOSE) as f32) / total as f32));
    if cancel.load(Relaxed) {
        anyhow::bail!("Đã dừng theo yêu cầu");
    }
    for (k, s) in sheets.iter_mut().enumerate() {
        let size = (s.img.w as f32, s.img.h as f32);
        let base = lines[k].clone().unwrap_or_default();
        let first = raw[k].as_deref().unwrap_or(&[]);
        strong.push(match model.remove(&k) {
            Some(Ok((l, whole))) => {
                if !whole {
                    s.warnings.push("Mô hình viết lặp ở cuối trang này nên phần cuối có thể thiếu, hãy so với ảnh".into());
                }
                let mut blocks = markup::parse(&l);
                // Lời mô hình tả hình ảnh không phải chữ trên giấy; hình thì cắt từ ảnh ra.
                blocks.iter_mut().filter(|b| b.is_picture()).for_each(|b| b.lines.clear());
                join_pictures(&mut blocks);
                numbers[k] = take_number(&mut blocks);
                let (mut cells, lost) = fuse::attach(&blocks, &base, first, size);
                match &closer {
                    Ok((c, unread)) => {
                        fuse::confer(&mut cells, &blocks, &c[k].0, &c[k].1, size);
                        if unread[k] > 0 {
                            s.warnings.push(format!("Còn {} dòng chưa được soi lại vì mô hình soi chữ không trả lời kịp, có thể do máy quá tải. Hãy dò kỹ trang này, hoặc đọc lại khi máy rảnh hơn", unread[k]));
                        }
                    }
                    Err(e) => s.warnings.push(format!("Không mở được mô hình soi chữ ({e:#}) nên các từ đoán nhầm khó phát hiện hơn")),
                }
                s.warnings.extend(lost.iter().take(3).map(|t| format!("Có thể thiếu một đoạn, xem lại chỗ: “{t}”")));
                Some(Fused { blocks, cells, copy: Vec::new() })
            }
            Some(Err(e)) if absent.is_none() => {
                s.warnings.push(format!("Mô hình mạnh không đọc được trang này ({e}), đây là kết quả của bộ đọc phụ nên sai nhiều hơn"));
                None
            }
            _ => None,
        });
        if let Some(e) = &absent {
            s.warnings.push(format!("Không dùng được mô hình mạnh: {e}. Đây là kết quả của bộ đọc phụ nên sai nhiều hơn{advice}"));
        }
    }
    fuse::spread(&mut strong.iter_mut().flatten().map(|f| &mut f.cells).collect::<Vec<_>>());
    if set.lang != Lang::Eng {
        fuse::context(&mut strong.iter_mut().flatten().map(|f| &mut f.cells).collect::<Vec<_>>());
        fuse::formulas(&mut strong.iter_mut().flatten().map(|f| (&mut f.cells, &mut f.blocks)).collect::<Vec<_>>());
    }
    for (f, l) in strong.iter_mut().zip(&lines) {
        if let Some(f) = f {
            f.copy = fuse::mirror(&f.cells, l.as_deref().unwrap_or(&[]));
        }
    }
    if guide(&set) {
        for (f, g) in strong.iter_mut().zip(&guides) {
            f.iter_mut().for_each(|f| marks::place_letters(&mut f.copy, g.as_deref().unwrap_or(&[])));
        }
        let mut views: Vec<marks::View> = sheets
            .iter()
            .zip(&mut strong)
            .filter_map(|(s, f)| Some(marks::View { img: &s.img, letter: s.letter, aspect: s.aspect, lines: &mut f.as_mut()?.copy }))
            .collect();
        marks::recheck(&mut views);
    }
    let mut out: Vec<PageOut> = Vec::new();
    let mut cleared = vec![false; pages.len()];
    for (((s, lines), fused), number) in sheets.into_iter().zip(lines).zip(strong).zip(numbers) {
        let read = lines.is_some();
        let lines = lines.unwrap_or_default();
        let mut paras = match fused {
            Some(mut f) => {
                // Danh sách sửa của bộ đọc phụ không còn ý nghĩa: chữ trên màn hình là của mô hình.
                if !std::mem::replace(&mut cleared[s.page], true) {
                    mended[s.page].clear();
                    renumbered[s.page].clear();
                }
                let size = (s.img.w as f32, s.img.h as f32);
                mended[s.page].extend(fuse::settle(&mut f.cells, &f.copy, &lines));
                let page = f.blocks.iter().any(markup::Block::is_picture).then(|| image::load_from_memory(&s.photo).ok()).flatten().map(|i| {
                    let mut i = i.to_rgb8();
                    whiten(&mut i);
                    i
                });
                let cut = |b: [f32; 4]| page.as_ref().and_then(|p| figure(p, b));
                fuse::paras(&f.blocks, &f.cells, &lines, size, s.letter, set.keep_lines, &cut)
            }
            None => layout::build(&lines, &s.leaders, &s.img, s.letter, set.keep_lines),
        };
        let mut warnings = s.warnings;
        if !read {
            warnings.push("Không đọc được trang này".into());
        } else if paras.is_empty() {
            warnings.push("Không thấy chữ trong ảnh".into());
        }
        if s.extra {
            // Không biết chỗ nào trong trang, nên để cuối trang cho người dùng tự chuyển.
            let p = &mut out[s.page];
            p.warnings.push(format!("Hình sup {} chưa khớp được với trang, chữ của nó nằm ở cuối trang", s.title));
            p.paras.append(&mut paras);
            continue;
        }
        out.push(PageOut { number, title: s.title, preview: s.preview, paras, warnings, mended: std::mem::take(&mut mended[s.page]), renumbered: std::mem::take(&mut renumbered[s.page]) });
    }
    mend_numbers(&mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_corrections_are_counted_once() {
        let w = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(mended_list(&[w("điện", "diện"), w("để", "đề"), w("điện", "diện")]), "điện → diện (2), để → đề");
    }

    #[test]
    fn lines_that_fail_are_handed_back() {
        let go = AtomicBool::new(false);
        let todo: Vec<usize> = (10..40).collect();
        // Nhóm đầu bị quá giờ, các dòng sau vẫn đọc bình thường: chỉ nhóm đầu phải hỏi lại.
        let asked = Mutex::new(Vec::new());
        let left = round(&todo, 4, &go, &|i| {
            asked.lock().unwrap().push(i);
            i >= 14
        });
        assert_eq!(left, [10, 11, 12, 13]);
        asked.lock().unwrap().sort();
        assert_eq!(*asked.lock().unwrap(), todo);
        assert!(round(&left, 4, &go, &|_| true).is_empty());
    }

    #[test]
    fn a_dead_model_is_not_asked_about_every_line() {
        let go = AtomicBool::new(false);
        let todo: Vec<usize> = (0..500).collect();
        let asked = AtomicUsize::new(0);
        let left = round(&todo, 4, &go, &|_| {
            asked.fetch_add(1, Relaxed);
            false
        });
        assert_eq!(left, todo);
        assert!(asked.load(Relaxed) < 12);
        // Người dùng bấm Dừng thì không hỏi thêm dòng nào.
        assert_eq!(round(&todo, 4, &AtomicBool::new(true), &|_| panic!("đã dừng rồi")), todo);
    }

    #[test]
    fn page_numbers_reveal_missing_pages() {
        let page = |n: Option<&str>| PageOut { title: String::new(), number: n.map(Into::into), preview: Arc::new(image::GrayImage::new(1, 1)), paras: vec![], warnings: vec![], mended: vec![], renumbered: vec![] };
        let check = |v: &[Option<&str>]| {
            let mut p: Vec<PageOut> = v.iter().map(|n| page(*n)).collect();
            mend_numbers(&mut p);
            (p.iter().map(|p| p.number.clone().unwrap_or_default()).collect::<Vec<_>>().join(" "), gaps(&p))
        };
        // Bìa không có số, phần đầu đánh số La Mã, rồi đếm lại từ 1.
        assert_eq!(check(&[None, Some("ii"), Some("iii"), Some("iv"), Some("1"), None, Some("3")]).1, Vec::<String>::new());
        assert_eq!(check(&[Some("13"), Some("15"), Some("16")]).1, ["Giữa trang in số 13 và trang in số 15 có thể thiếu 1 trang"]);
        // Số 35 bị cắt nửa nên đọc thành 50: hai trang bên cạnh cho biết số đúng.
        assert_eq!(check(&[Some("34"), Some("50"), Some("36")]), ("34 35 36".into(), vec![]));
        assert!(check(&[Some("7"), Some("6")]).1[0].contains("sai thứ tự"));
        assert_eq!((roman("ix"), roman("xiv"), roman("B")), (Some(9), Some(14), None));
    }

    #[test]
    fn pictures_side_by_side_stay_together() {
        let l = |s: &str| s.chars().map(|c| (c, 1.0)).collect::<Vec<_>>();
        // Mô hình liệt kê hết cột trái rồi mới tới cột phải.
        let pic = |b: &str| format!("<div data-bbox=\"{b}\" data-label=\"Figure\"><p>x</p></div>");
        let html = [pic("10 100 400 200"), pic("10 300 400 400"), pic("500 90 900 210"), pic("500 290 900 410"), "<div data-bbox=\"10 420 900 440\" data-label=\"Caption\"><p>Hình 1</p></div>".into(), pic("10 500 900 600")].concat();
        let mut b = markup::parse(&l(&html));
        join_pictures(&mut b);
        let got: Vec<[i32; 4]> = b.iter().map(|b| b.bbox.map(|v| (v * 1000.0).round() as i32)).collect();
        assert_eq!(got, [[10, 90, 900, 210], [10, 290, 900, 410], [10, 420, 900, 440], [10, 500, 900, 600]]);
    }

    #[test]
    fn paper_turns_white_but_a_dark_photo_stays_dark() {
        // Giấy sáng dần từ trái sang phải, giữa trang có một ảnh in tối.
        let mut im = image::RgbImage::from_fn(600, 600, |x, _| image::Rgb([(150 + x / 8) as u8; 3]));
        (200..420).for_each(|y| (220..460).for_each(|x| im.put_pixel(x, y, image::Rgb([if (x / 9 + y / 9) % 5 == 0 { 120 } else { 40 }; 3]))));
        whiten(&mut im);
        for (x, y) in [(20, 20), (300, 100), (580, 580), (190, 300)] {
            assert!(im.get_pixel(x, y).0[0] > 246, "{x},{y}: {:?}", im.get_pixel(x, y));
        }
        let mean = (220..400).flat_map(|y| (240..440).map(move |x| (x, y))).map(|(x, y)| im.get_pixel(x, y).0[0] as f32).sum::<f32>() / (180.0 * 200.0);
        assert!((50.0..100.0).contains(&mean), "{mean}");
        assert!(figure(&im, [0.02, 0.02, 0.2, 0.2]).is_none());
        assert_eq!(figure(&im, [0.35, 0.3, 0.8, 0.75]).unwrap().width(), 279);
    }

    #[test]
    fn the_page_number_is_not_part_of_the_text() {
        let l = |s: &str| s.chars().map(|c| (c, 1.0)).collect::<Vec<_>>();
        let mut b = markup::parse(&l("<div data-bbox=\"470 14 500 32\" data-label=\"Page-Header\">33</div><div data-bbox=\"100 90 600 110\" data-label=\"Text\"><p>42</p></div>"));
        assert_eq!((take_number(&mut b), b.len()), (Some("33".into()), 1));
        assert_eq!((take_number(&mut b), b.len()), (None, 1));
    }

    #[test]
    fn letter_positions_are_only_needed_for_vietnamese() {
        let s = |lang| Settings { lang, keep_lines: false, cpu: false };
        assert_eq!(plan(&s(Lang::VieEng)).last().unwrap().0, Mode::Classic);
        assert!(plan(&s(Lang::Eng)).iter().all(|p| p.0 == Mode::Neural));
    }
}
