//! Bản dòng lệnh, tiện chạy hàng loạt hoặc đặt lịch.
use anyhow::{Result, bail};
use quetchu::export::{self, Format, Options};
use quetchu::ocr::Engine;
use quetchu::pipeline::{self, Lang, Settings};
use quetchu::{grouping, photo, store};
use rayon::prelude::*;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

const HELP: &str = "\
Cách dùng: quetchu-cli <ảnh hoặc thư mục>... --xuat <file.docx|.pdf|.txt> [tuỳ chọn]

  --xuat <file>         Có thể lặp lại để xuất nhiều định dạng một lượt
  --ngon-ngu <vie|vie+eng|eng>   Mặc định vie+eng
  --cpu                 Chạy mô hình bằng CPU, dành cho máy không có card đồ họa phù hợp; mỗi trang mất vài phút
  --giu-dong            Giữ nguyên chỗ xuống dòng như trên giấy
  --khong-danh-dau      Không tô vàng từ nên xem lại
  --chi-gom             Chỉ in kết quả gom ảnh theo trang, không đọc chữ
  --luu-trang <thư mục> Lưu ảnh từng trang đã ghép và nắn phẳng
  --tai-mo-hinh         Tải mô hình đọc chữ còn thiếu (7,7 GB) từ Hugging Face rồi thoát";

fn fetch() -> Result<()> {
    let e = Engine::locate()?;
    println!("Lưu vào {}", store::home(&e)?.display());
    let last = std::sync::Mutex::new((std::time::Instant::now(), String::new()));
    store::fetch(&e, &AtomicBool::new(false), &|s, f| {
        let mut l = last.lock().unwrap();
        if l.1.is_empty() || l.0.elapsed().as_secs() >= 5 {
            println!("{:3.0}%  {s}", f * 100.0);
            *l = (std::time::Instant::now(), s.to_string());
        }
    })?;
    println!("Đã có đủ mô hình");
    Ok(())
}

fn main() -> Result<()> {
    let mut inputs: Vec<PathBuf> = Vec::new();
    let mut outs: Vec<PathBuf> = Vec::new();
    let mut set = Settings { lang: Lang::VieEng, keep_lines: false, cpu: false };
    let mut opt = Options { mark: true, page_breaks: true };
    let (mut only_group, mut dump) = (false, None::<PathBuf>);
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        let mut val = || it.next().ok_or_else(|| anyhow::anyhow!("Thiếu giá trị sau {}", a.to_string_lossy()));
        match a.to_str() {
            Some("--xuat") => outs.push(val()?.into()),
            Some("--ngon-ngu") => {
                set.lang = match val()?.to_str() {
                    Some("vie") => Lang::Vie,
                    Some("vie+eng") => Lang::VieEng,
                    Some("eng") => Lang::Eng,
                    _ => bail!("Ngôn ngữ phải là vie, vie+eng hoặc eng"),
                }
            }
            Some("--cpu") => set.cpu = true,
            Some("--giu-dong") => set.keep_lines = true,
            Some("--khong-danh-dau") => opt.mark = false,
            Some("--chi-gom") => only_group = true,
            Some("--luu-trang") => dump = Some(val()?.into()),
            Some("--tai-mo-hinh") => return fetch(),
            Some("-h" | "--help") => {
                println!("{HELP}");
                return Ok(());
            }
            Some(s) if s.starts_with("--") => bail!("Không hiểu tuỳ chọn {s}\n\n{HELP}"),
            _ => inputs.push(a.into()),
        }
    }
    let fmts: Vec<(PathBuf, Format)> = outs
        .into_iter()
        .map(|p| {
            let f = match p.extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref() {
                Some("docx") => Format::Docx,
                Some("pdf") => Format::Pdf,
                Some("txt") => Format::Txt,
                _ => bail!("File xuất phải có đuôi .docx, .pdf hoặc .txt: {}", p.display()),
            };
            Ok((p, f))
        })
        .collect::<Result<_>>()?;
    if inputs.is_empty() || (fmts.is_empty() && !only_group) {
        bail!("{HELP}");
    }
    let t = std::time::Instant::now();
    let paths = photo::expand(&inputs);
    let (mut photos, mut bad) = (Vec::new(), 0);
    for r in paths.par_iter().map(|p| photo::load(p)).collect::<Vec<_>>() {
        match r {
            Ok(p) => photos.push(p),
            Err(e) => {
                bad += 1;
                eprintln!("Bỏ qua: {e:#}");
            }
        }
    }
    if photos.is_empty() {
        bail!("Không có ảnh nào đọc được");
    }
    photo::sort_by_capture(&mut photos);
    let a = grouping::analyze(&photos, &|_, _| {});
    println!("{} ảnh ({bad} bỏ qua) -> {} trang, {:.1} giây", photos.len(), a.pages.len(), t.elapsed().as_secs_f32());
    for (i, p) in a.pages.iter().enumerate() {
        println!("Trang {}: {}", i + 1, photos[p.main].name);
        for s in &p.sups {
            let how = match s.why {
                grouping::Why::Matched(n) => format!("khớp {n} điểm"),
                grouping::Why::Zoomed(n) => format!("mảnh phóng to, khớp {n} điểm"),
                grouping::Why::Guessed => "ĐOÁN theo thứ tự chụp, nên xem lại".into(),
                grouping::Why::Manual => "gán tay".into(),
            };
            println!("    sup {} ({how})", photos[s.photo].name);
        }
    }
    if only_group {
        return Ok(());
    }
    let engine = Engine::locate()?;
    if !store::missing(&engine).is_empty() {
        eprintln!("Chưa có mô hình đọc chữ nên chỉ dùng được bộ đọc phụ, sai nhiều hơn hẳn. Tải bằng: quetchu-cli --tai-mo-hinh");
    }
    let pages = pipeline::run(&photos, &a, &a.pages, &engine, set, &AtomicBool::new(false), &|_, _| {})?;
    for (i, p) in pages.iter().enumerate() {
        let n = p.paras.iter().flat_map(|q| &q.doubts).filter(|d| d.1 >= 2).count();
        println!("Trang {}: {} đoạn, {n} từ nên xem lại", i + 1, p.paras.len());
        p.warnings.iter().for_each(|w| println!("    Lưu ý: {w}"));
        if !p.mended.is_empty() {
            println!("    Đã tự sửa {} từ: {}", p.mended.len(), pipeline::mended_list(&p.mended));
        }
        if !p.renumbered.is_empty() {
            println!("    Đã sửa số mục lục {} chỗ: {}", p.renumbered.len(), pipeline::mended_list(&p.renumbered));
        }
        if let Some(d) = &dump {
            std::fs::create_dir_all(d)?;
            p.preview.save(d.join(format!("trang-{:03}.png", i + 1)))?;
        }
    }
    for (p, f) in &fmts {
        export::save(p, *f, &pages, opt)?;
        println!("Đã xuất {}", p.display());
    }
    println!("Tổng thời gian {:.1} giây", t.elapsed().as_secs_f32());
    Ok(())
}
