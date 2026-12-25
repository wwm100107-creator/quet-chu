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
use crate::{contents, fuse, marks, rectify, store, vote};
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

#[derive(Clone)]
pub struct PageOut {
    pub title: String,
    /// Trang đã ghép và nắn phẳng, để người dùng đối chiếu.
    pub preview: Arc<image::GrayImage>,
    pub paras: Vec<Para>,
    pub warnings: Vec<String>,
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

fn sheet(sources: &[Source], page: usize, title: String, extra: bool) -> Sheet {
    let m = mosaic::build(sources, 3.2);
    let r = rectify::rectify(&m.ink);
    drop(m);
    let c = clean::clean(&r.img);
    // Trả chữ về tỉ lệ tự nhiên (trang chụp nghiêng bị bóp ngang).
    let natural = c.img.w as f32 * (0.9 / c.aspect).clamp(0.8, 2.2);
    let f = (1500.0 / natural).min(1.0);
    let small = c.img.resize((natural * f) as usize, (c.img.h as f32 * f) as usize);
    Sheet { title, preview: Arc::new(small.to_image()), img: Arc::new(c.img), leaders: c.leaders, letter: c.letter as f32, aspect: c.aspect, page, extra, warnings: Vec::new() }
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
    let model: Mutex<HashMap<usize, Result<Vec<Letter>>>> = Mutex::new(HashMap::new());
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
            let src = |i: usize, h: Mat3| Source { rgb: photos[i].rgb.clone(), overlay: analysis.overlays[i].clone(), to_main: h };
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
    let advice = if set.cpu || !store::missing(engine).is_empty() { "" } else { ". Bật chế độ đọc bằng CPU rồi đọc lại thì đúng hơn nhiều, nhưng mỗi trang mất vài phút" };
    let mut strong: Vec<Option<Fused>> = Vec::new();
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
            Some(Ok(l)) => {
                let mut blocks = markup::parse(&l);
                // Lời mô hình tả hình ảnh không phải chữ trên giấy.
                blocks.retain(|b| !b.is_picture());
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
    for ((s, lines), fused) in sheets.into_iter().zip(lines).zip(strong) {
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
                fuse::paras(&f.blocks, &f.cells, &lines, size, s.letter, set.keep_lines)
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
        out.push(PageOut { title: s.title, preview: s.preview, paras, warnings, mended: std::mem::take(&mut mended[s.page]), renumbered: std::mem::take(&mut renumbered[s.page]) });
    }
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
    fn letter_positions_are_only_needed_for_vietnamese() {
        let s = |lang| Settings { lang, keep_lines: false, cpu: false };
        assert_eq!(plan(&s(Lang::VieEng)).last().unwrap().0, Mode::Classic);
        assert!(plan(&s(Lang::Eng)).iter().all(|p| p.0 == Mode::Neural));
    }
}
