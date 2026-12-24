//! Gọi Tlet exe = std::env::current_exe().and_then(|e| if cfg!(unix) { e.canonicalize() } else { Ok(e) }).contextsseract cục bộ. Mỗi lần đọc là một tiến trình riêng, nên ảnh lạ có làm nó sập thì app vẫn sống.
use crate::img::Gray;
use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::env::consts::EXE_SUFFIX;
use std::io::{Cursor, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// So khớp hình dạng chữ. Chỉ dùng để biết từng chữ cái nằm ở đâu.
    Classic,
    /// Mạng nơ-ron nhỏ của Tesseract, chạy bằng CPU, không cần mạng Internet.
    Neural,
}

/// Một chữ cái và chỗ của nó trên ảnh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub c: char,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

#[derive(Clone, Debug)]
pub struct Word {
    pub text: String,
    /// 0..100
    pub conf: f32,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    /// Khối, đoạn, dòng theo Tesseract.
    pub line: (u32, u32, u32),
    pub glyphs: Vec<Glyph>,
}

#[derive(Clone)]
pub struct Engine {
    pub root: PathBuf,
}

impl Engine {
    /// Tìm thư mục `engine` cạnh file chạy hoặc ở các thư mục cha; trong app macOS thì nó nằm ở `Resources`.
    /// `QUETCHU_ENGINE` chỉ thẳng một thư mục khác.
    pub fn locate() -> Result<Engine> {
        if let Some(d) = std::env::var_os("QUETCHU_ENGINE") {
            return Ok(Engine { root: std::path::absolute(d)? });
        }
        // Lần theo liên kết của Unix. Trên Windows việc đó trả về dạng `\\?\C:\...` mà Tesseract không đọc được.
        let exe = std::env::current_exe().and_then(|e| if cfg!(unix) { e.canonicalize() } else { Ok(e) }).context("Không biết app đang nằm ở đâu")?;
        exe.ancestors()
            .skip(1)
            .take(4)
            .flat_map(|d| [d.join("engine"), d.join("Resources").join("engine")])
            .map(|root| Engine { root })
            .find(|e| e.tesseract().is_file())
            .context("Không thấy thư mục \"engine\" (bộ đọc chữ). Hãy để nó cạnh file chạy của app, đúng như trong gói tải về.")
    }

    fn tesseract(&self) -> PathBuf {
        self.root.join("tesseract").join(format!("tesseract{EXE_SUFFIX}"))
    }

    /// File mô hình: nằm sẵn trong `engine`, hoặc trong thư mục dữ liệu mà app đã tải về.
    pub fn model(&self, dir: &str, file: &str) -> Option<PathBuf> {
        [Some(self.root.clone()), crate::store::data_dir()].into_iter().flatten().map(|d| d.join(dir).join(file)).find(|p| p.is_file())
    }

    /// Đọc một ảnh xám. `stretch` kéo giãn ngang trước khi đọc; toạ độ trả về theo ảnh gốc.
    pub fn read(&self, g: &Gray, mode: Mode, lang: &str, psm: u32, scale: (f32, f32), cancel: &AtomicBool) -> Result<Vec<Word>> {
        let (w, h) = (((g.w as f32 * scale.0) as usize).max(8), ((g.h as f32 * scale.1) as usize).max(8));
        let im = if w == g.w && h == g.h { g.clone() } else { g.resize(w, h) };
        let mut png = Vec::new();
        im.to_image().write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)?;
        let data = match mode {
            Mode::Classic => "co-dien",
            Mode::Neural => "no-ron",
        };
        let mut cmd = Command::new(self.tesseract());
        cmd.args(["stdin", "stdout", "--dpi", "300"])
            .args(["--oem", if mode == Mode::Classic { "0" } else { "1" }])
            .args(["--psm", &psm.to_string(), "-l", lang])
            // Tesseract trên Windows đọc sai đường dẫn có dấu tiếng Việt, nên đứng sẵn ở đó và chỉ đưa tên thư mục.
            .current_dir(&self.root)
            .args(["--tessdata-dir", data])
            .args(["-c", "tessedit_create_tsv=1", "-c", "tessedit_create_txt=0"])
            // Bảng TSV chỉ có hộp của từ; hOCR in kèm hộp của từng chữ cái.
            .args(["-c", "tessedit_create_hocr=1", "-c", "hocr_char_boxes=1"])
            .env("OMP_THREAD_LIMIT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // không bật cửa sổ đen
        }
        let mut ch = cmd.spawn().context("Không chạy được bộ đọc chữ Tesseract")?;
        let (mut si, mut so, mut se) = (ch.stdin.take().unwrap(), ch.stdout.take().unwrap(), ch.stderr.take().unwrap());
        let feed = std::thread::spawn(move || si.write_all(&png));
        let out = std::thread::spawn(move || {
            let mut v = Vec::new();
            so.read_to_end(&mut v).map(|_| v)
        });
        let err = std::thread::spawn(move || {
            let mut v = Vec::new();
            let _ = se.read_to_end(&mut v);
            v
        });
        let t = Instant::now();
        let status = loop {
            if let Some(s) = ch.try_wait()? {
                break s;
            }
            if cancel.load(Relaxed) {
                let _ = ch.kill();
                let _ = ch.wait();
                bail!("đã dừng theo yêu cầu");
            }
            if t.elapsed() > Duration::from_secs(150) {
                let _ = ch.kill();
                let _ = ch.wait();
                bail!("Bộ đọc chữ chạy quá 150 giây trên một trang nên đã bị dừng");
            }
            std::thread::sleep(Duration::from_millis(8));
        };
        let _ = feed.join();
        let tsv = out.join().map_err(|_| anyhow::anyhow!("Lỗi đọc kết quả"))??;
        let log = err.join().unwrap_or_default();
        if !status.success() {
            bail!("Bộ đọc chữ báo lỗi: {}", String::from_utf8_lossy(&log).lines().last().unwrap_or("không rõ"));
        }
        Ok(parse_tsv(&String::from_utf8_lossy(&tsv), (g.w as f32 / w as f32, g.h as f32 / h as f32)))
    }
}

/// Hộp chữ cái trong phần hOCR, xếp theo hộp của từ chứa nó.
fn letters(s: &str, k: (f32, f32)) -> HashMap<[i32; 4], Vec<Glyph>> {
    let nums = |l: &str, tag: &str| -> Option<[i32; 4]> {
        let mut it = l.split_once(tag)?.1.split([' ', ';', '\'', '"']).filter(|t| !t.is_empty()).map(|t| t.parse().ok());
        Some([it.next()??, it.next()??, it.next()??, it.next()??])
    };
    let mut m: HashMap<[i32; 4], Vec<Glyph>> = HashMap::new();
    let mut cur = None;
    for l in s.lines() {
        if l.contains("class='ocrx_word'") {
            cur = nums(l, "title='bbox ");
        } else if let (Some(w), true) = (cur, l.contains("class='ocrx_cinfo'")) {
            let Some(b) = nums(l, "x_bboxes ") else { continue };
            let t = l.split_once('>').and_then(|t| t.1.split_once("</span>")).map_or("", |t| t.0);
            let t = t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
            let (x0, y0, x1, y1) = (b[0] as f32 * k.0, b[1] as f32 * k.1, b[2] as f32 * k.0, b[3] as f32 * k.1);
            m.entry(w).or_default().extend(t.chars().map(|c| Glyph { c, x0, y0, x1, y1 }));
        }
    }
    m
}

pub fn parse_tsv(tsv: &str, k: (f32, f32)) -> Vec<Word> {
    let mut boxes = letters(tsv, k);
    tsv.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(12, '\t').collect();
            if f.len() < 12 || f[0] != "5" || f[11].trim().is_empty() {
                return None;
            }
            let n = |i: usize| f[i].parse::<f32>().ok();
            let (x, y, w, h) = (n(6)?, n(7)?, n(8)?, n(9)?);
            Some(Word {
                glyphs: boxes.remove(&[x as i32, y as i32, (x + w) as i32, (y + h) as i32]).unwrap_or_default(),
                text: f[11].trim().to_string(),
                conf: n(10)?,
                x0: x * k.0,
                y0: y * k.1,
                x1: (x + w) * k.0,
                y1: (y + h) * k.1,
                line: (n(2)? as u32, n(3)? as u32, n(4)? as u32),
            })
        })
        .collect()
}

/// Điểm trung bình theo độ dài từ, dùng để so các cách đọc với nhau.
pub fn mean_conf(ws: &[Word]) -> f32 {
    let (mut s, mut n) = (0.0, 0.0);
    for w in ws {
        let c = w.text.chars().filter(|c| c.is_alphanumeric()).count() as f32;
        s += w.conf * c;
        n += c;
    }
    if n < 1.0 { 0.0 } else { s / n }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsv_keeps_vietnamese_and_scales_boxes() {
        let t = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
                 4\t1\t1\t1\t1\t0\t0\t0\t9\t9\t-1\t\n5\t1\t1\t2\t3\t1\t100\t40\t60\t20\t91.5\tđộ\n";
        let w = parse_tsv(t, (0.5, 1.0));
        assert_eq!(w.len(), 1);
        assert!(w[0].glyphs.is_empty());
        assert_eq!((w[0].text.as_str(), w[0].x0, w[0].x1, w[0].line), ("độ", 50.0, 80.0, (1, 2, 3)));
    }

    #[test]
    fn letter_boxes_come_from_the_hocr_part() {
        let t = "      <span class='ocrx_word' id='word_1_1' title='bbox 100 40 160 60; x_wconf 91'><strong>\n       \
                 <span class='ocrx_cinfo' title='x_bboxes 100 40 128 60; x_conf 99.1'>đ</span>\n       \
                 <span class='ocrx_cinfo' title='x_bboxes 130 44 160 60; x_conf 88'>&amp;</span></strong>\n      </span>\n\
                 5\t1\t1\t2\t3\t1\t100\t40\t60\t20\t91.5\tđ&\n";
        // Dòng đầu luôn là tiêu đề nên bị bỏ qua khi đọc bảng.
        let w = parse_tsv(t, (0.5, 1.0));
        assert_eq!(w[0].glyphs, [Glyph { c: 'đ', x0: 50.0, y0: 40.0, x1: 64.0, y1: 60.0 }, Glyph { c: '&', x0: 65.0, y0: 44.0, x1: 80.0, y1: 60.0 }]);
    }
}
