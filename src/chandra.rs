//! Hai mô hình đọc chữ, chạy lần lượt bằng llama.cpp trên card đồ họa của máy (hoặc CPU, rất chậm): Chandra OCR 2 đọc cả trang, và
//! PaddleOCR-VL bản dạy riêng tiếng Việt soi lại từng dòng.
//!
//! `llama-server` là một tiến trình riêng, chỉ mở trong máy (127.0.0.1), sống đúng trong lúc đọc rồi tắt để trả
//! lại bộ nhớ card đồ họa. App bị tắt ngang thì nó cũng tắt theo.
use crate::ocr::Engine;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::env::consts::EXE_SUFFIX;
use std::io::{Cursor, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

const PROMPT: &str = include_str!("prompt.txt");

/// Một mô hình và những gì nó cần.
pub struct Spec {
    dir: &'static str,
    model: &'static str,
    eyes: &'static str,
    /// Mô hình, phần nhìn ảnh và bộ nhớ làm việc cần chừng này MiB trên card.
    need: u64,
    context: u32,
    /// Đọc cùng lúc mấy ảnh.
    pub slots: usize,
}

/// Đọc cả trang: câu chữ và bố cục.
pub const PAGE: Spec = Spec { dir: "chandra", model: "chandra-ocr-2.Q8_0.gguf", eyes: "chandra-ocr-2.mmproj-f16.gguf", need: 6300, context: 12288, slots: 1 };
/// Soi từng dòng: nhìn dấu tiếng Việt kỹ hơn và ít đoán theo câu hơn.
pub const LINE: Spec = Spec { dir: "soi-chu", model: "paddleocr-vl-1.6-vi-v5.bf16.gguf", eyes: "mmproj-paddleocr-vl-1.6-vi-v5.bf16.gguf", need: 2400, context: 8192, slots: 4 };

/// Một ký tự mô hình viết ra, kèm mức tự tin 0..1.
pub type Letter = (char, f32);

/// Tiến trình mô hình tự tắt khi đang mở.
#[derive(Debug)]
struct Died(std::process::ExitStatus);

impl std::fmt::Display for Died {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "mô hình không khởi động được ({})", self.0)
    }
}

impl std::error::Error for Died {}

pub struct Reader {
    child: Child,
    port: u16,
    key: String,
    /// Chạy bằng CPU thì chậm gấp nhiều lần, phải đợi lâu hơn.
    slow: bool,
    _leash: Option<leash::Leash>,
}

impl Drop for Reader {
    fn drop(&mut self) {
        // Gỡ dây trước, để nó không tắt nhầm tiến trình khác vừa được cấp lại đúng số hiệu này.
        #[cfg(unix)]
        drop(self._leash.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn hidden(exe: &Path) -> Command {
    let mut c = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c.stdin(Stdio::null());
    c
}

/// Một card đồ họa; bộ nhớ tính bằng MiB.
struct Card {
    id: String,
    name: String,
    total: u64,
    free: u64,
}

/// Các card thật trong danh sách của llama.cpp: "Vulkan1: NVIDIA RTX ... (7956 MiB, 7188 MiB free)".
fn cards(list: &str) -> Vec<Card> {
    let line = |l: &str| {
        let (id, rest) = l.trim().split_once(": ")?;
        let (name, mem) = rest.rsplit_once(" (")?;
        let mut mem = mem.split(',').map(|m| m.trim().split(' ').next()?.parse().ok());
        Some(Card { id: id.into(), name: name.into(), total: mem.next()??, free: mem.next()?? })
    };
    // Card liền trong chip Intel báo nhiều bộ nhớ (mượn của RAM) nhưng chạy mô hình này thì sập. "llvmpipe" là
    // card giả lập bằng CPU của Linux.
    list.lines().filter_map(line).filter(|c| !(c.name.contains("Intel") && !c.name.contains("Arc") || c.name.contains("llvmpipe"))).collect()
}

/// Trả về tên thiết bị sẽ dùng, hoặc lời giải thích vì sao không có cái nào dùng được.
pub fn pick_device(list: &str, need: u64) -> Result<String> {
    let real = cards(list);
    let Some(best) = real.iter().max_by_key(|c| c.free) else {
        bail!("máy không có card đồ họa nào chạy được mô hình");
    };
    if best.free < need {
        bail!("card {} chỉ còn trống {:.1} GB bộ nhớ, cần {:.1} GB. Hãy đóng game hoặc phần mềm đồ họa đang mở rồi đọc lại", best.name, best.free as f32 / 1024.0, need as f32 / 1024.0);
    }
    Ok(best.id.clone())
}

/// Tên thiết bị khi không dùng card nào.
const CPU: &str = "none";

/// Card sẽ dùng để chạy `spec`. `QUETCHU_CARD` ép dùng một thiết bị (tên theo `llama-server --list-devices`,
/// hoặc `none` để chạy bằng CPU).
pub fn device(e: &Engine, spec: &Spec) -> Result<String> {
    if let Ok(d) = std::env::var("QUETCHU_CARD") {
        return Ok(d);
    }
    pick_device(&devices(e)?, spec.need)
}

fn devices(e: &Engine) -> Result<String> {
    let out = hidden(&server(e)).arg("--list-devices").output().context("không chạy được llama-server")?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr))
}

/// Máy có card đủ lớn để chạy mô hình đọc cả trang không, kể cả khi lúc này card đang bận việc khác.
pub fn strong_card(e: &Engine) -> bool {
    match std::env::var("QUETCHU_CARD") {
        Ok(d) => d != CPU,
        Err(_) => devices(e).is_ok_and(|l| cards(&l).iter().any(|c| c.total >= PAGE.need)),
    }
}

fn server(e: &Engine) -> PathBuf {
    e.root.join("llama").join(format!("llama-server{EXE_SUFFIX}"))
}

impl Reader {
    /// Mở mô hình và đợi tới khi nó sẵn sàng. `cpu`: không dùng card đồ họa.
    pub fn start(e: &Engine, spec: &Spec, cpu: bool, cancel: &AtomicBool) -> Result<Reader> {
        let device = if cpu { CPU.to_string() } else { device(e, spec)? };
        Reader::open(e, spec, &device, &[], cancel).or_else(|why| {
            // Có card không chạy nổi phần nhìn ảnh (thiếu kiểu số bf16) nên tiến trình tự tắt. Để CPU lo phần đó
            // thì chậm hơn nhưng vẫn đọc được.
            if device == CPU || !why.is::<Died>() || cancel.load(Relaxed) {
                return Err(why);
            }
            Reader::open(e, spec, &device, &["--no-mmproj-offload"], cancel).map_err(|_| why)
        })
    }

    fn open(e: &Engine, spec: &Spec, device: &str, more: &[&str], cancel: &AtomicBool) -> Result<Reader> {
        let find = |file| e.model(spec.dir, file).with_context(|| format!("chưa tải file {file}"));
        let (exe, model, eyes) = (server(e), find(spec.model)?, find(spec.eyes)?);
        // Xin hệ điều hành một cổng đang trống.
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?.port();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let key = format!("{:x}{:x}", now, std::process::id());
        let child = hidden(&exe)
            .arg("-m")
            .arg(&model)
            .arg("--mmproj")
            .arg(&eyes)
            .args(["--host", "127.0.0.1", "--port", &port.to_string(), "-dev", device, "-ngl", "99"])
            .args(["-c", &spec.context.to_string(), "-np", &spec.slots.to_string(), "-fa", "on", "--offline", "--no-webui"])
            // Chạy vài phút liền trên CPU thì nhường việc khác của máy, chỉ chậm thêm chút ít.
            .args(if device == CPU { &["--prio", "-1"][..] } else { &[] })
            .args(more)
            .env("LLAMA_API_KEY", &key)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("không chạy được llama-server")?;
        let leash = leash::Leash::hold(&child);
        let mut r = Reader { child, port, key, slow: device == CPU || !more.is_empty(), _leash: leash };
        let t = Instant::now();
        loop {
            if cancel.load(Relaxed) {
                bail!("đã dừng theo yêu cầu");
            }
            if let Some(s) = r.child.try_wait()? {
                return Err(Died(s).into());
            }
            if r.call("GET", "/health", "", cancel, Duration::from_secs(5)).is_ok_and(|b| b.contains("\"ok\"")) {
                return Ok(r);
            }
            // Tiến trình còn sống là còn đang nạp. Máy đang bận việc khác thì nạp lâu, mà bỏ cuộc thì cả cuốn đọc kém hẳn.
            if t.elapsed() > Duration::from_secs(600) {
                bail!("mô hình khởi động quá 10 phút");
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// Tiến trình còn sống không (card hết bộ nhớ giữa chừng thì nó tự tắt).
    pub fn alive(&mut self) -> bool {
        // Mất liên lạc rồi một lúc sau hệ điều hành mới báo tiến trình đã tắt.
        for _ in 0..15 {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    }

    /// Đọc một dòng chữ đã cắt sẵn.
    pub fn line(&self, img: &image::GrayImage, cancel: &AtomicBool) -> Result<Vec<Letter>> {
        self.ask(img, "OCR:", 200, 0.0, Duration::from_secs(60), cancel).map(|a| a.0)
    }

    /// Đọc một trang, trả về HTML theo từng ký tự, và liệu trang đã được đọc trọn chưa.
    pub fn read(&self, img: &image::GrayImage, cancel: &AtomicBool) -> Result<(Vec<Letter>, bool)> {
        // Mô hình đôi khi kẹt, viết lặp mãi một chỗ. Nhìn trang ở cỡ khác, hoặc thêm chút ngẫu nhiên, thường thoát được.
        let small = |k: f32| image::imageops::thumbnail(img, (img.width() as f32 * k) as u32, (img.height() as f32 * k) as u32);
        let mut best: Vec<Letter> = Vec::new();
        for (size, heat) in [(1.0, 0.0), (0.86, 0.0), (1.0, 0.4)] {
            let (l, whole) = match size {
                1.0 => self.ask(img, PROMPT, 7000, heat, Duration::from_secs(400), cancel)?,
                k => self.ask(&small(k), PROMPT, 7000, heat, Duration::from_secs(400), cancel)?,
            };
            if whole {
                return Ok((l, true));
            }
            if l.len() > best.len() {
                best = l;
            }
        }
        // Cả ba lần đều kẹt: phần đọc được trước chỗ kẹt vẫn tốt hơn hẳn bộ đọc phụ.
        anyhow::ensure!(best.len() > 200, "mô hình viết lặp một chỗ");
        Ok((best, false))
    }

    /// Đưa một ảnh kèm câu lệnh; trả về chữ và liệu mô hình đã viết xong hẳn chưa. Thấy nó bắt đầu viết lặp thì ngắt
    /// ngay và bỏ phần lặp.
    fn ask(&self, img: &image::GrayImage, prompt: &str, most: u32, heat: f32, limit: Duration, cancel: &AtomicBool) -> Result<(Vec<Letter>, bool)> {
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)?;
        let body = json!({
            "messages": [{"role": "user", "content": [
                {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{}", base64(&png))}},
                {"type": "text", "text": prompt},
            ]}],
            "max_tokens": most, "temperature": heat, "top_p": if heat > 0.0 { 0.9 } else { 0.1 }, "seed": 1, "stream": true,
            "logprobs": true, "top_logprobs": 1,
            "chat_template_kwargs": {"enable_thinking": false},
        });
        let mut out = Writing::default();
        let mut web = Chunks::default();
        let mut stop = false;
        self.send("POST", "/v1/chat/completions", &body.to_string(), cancel, limit, &mut |new| {
            web.feed(new);
            while let Some(line) = web.line() {
                stop |= out.event(&line)?;
            }
            Ok(stop)
        })?;
        anyhow::ensure!(!out.bytes.is_empty() || out.finish.is_some(), "mô hình không trả lời: {}", web.rest().chars().take(200).collect::<String>());
        let (mut l, looped) = (letters(&out.bytes), out.looped);
        if let Some(n) = looped {
            l.truncate(l.len().saturating_sub(n));
        }
        Ok((l, looped.is_none() && out.finish.as_deref() == Some("stop")))
    }

    /// Một lượt hỏi đáp HTTP với tiến trình của chính mình.
    fn call(&self, how: &str, path: &str, body: &str, cancel: &AtomicBool, limit: Duration) -> Result<String> {
        let mut raw = Vec::new();
        self.send(how, path, body, cancel, limit, &mut |new| {
            raw.extend_from_slice(new);
            Ok(false)
        })?;
        http_body(&raw)
    }

    /// Gửi câu hỏi rồi đưa từng khúc trả lời cho `each`; nó trả về `true` thì thôi không nghe nữa.
    fn send(&self, how: &str, path: &str, body: &str, cancel: &AtomicBool, limit: Duration, each: &mut dyn FnMut(&[u8]) -> Result<bool>) -> Result<()> {
        let mut s = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, self.port).into(), Duration::from_secs(2))?;
        write!(
            s,
            "{how} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.key,
            body.len()
        )?;
        s.write_all(body.as_bytes())?;
        s.set_read_timeout(Some(Duration::from_millis(300)))?;
        let limit = if self.slow { limit * 10 } else { limit };
        let (mut buf, t) = (vec![0u8; 1 << 16], Instant::now());
        loop {
            match s.read(&mut buf) {
                Ok(0) => return Ok(()),
                Ok(n) => {
                    if each(&buf[..n])? {
                        return Ok(());
                    }
                }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(e) => return Err(e).context("mất liên lạc với mô hình"),
            }
            if cancel.load(Relaxed) {
                bail!("đã dừng theo yêu cầu");
            }
            if t.elapsed() > limit {
                bail!("mô hình đọc quá lâu");
            }
        }
    }
}

/// Gỡ lớp vỏ HTTP của câu trả lời đang tới dần, thành từng dòng.
#[derive(Default)]
struct Chunks {
    raw: Vec<u8>,
    body: Vec<u8>,
    /// Đã qua phần đầu chưa, và thân có gửi thành khúc không.
    open: Option<bool>,
}

impl Chunks {
    fn feed(&mut self, new: &[u8]) {
        self.raw.extend_from_slice(new);
        if self.open.is_none() {
            let Some(cut) = self.raw.windows(4).position(|w| w == b"\r\n\r\n") else { return };
            self.open = Some(String::from_utf8_lossy(&self.raw[..cut]).to_lowercase().contains("transfer-encoding: chunked"));
            self.raw.drain(..cut + 4);
        }
        if self.open == Some(false) {
            self.body.append(&mut self.raw);
            return;
        }
        while let Some(i) = self.raw.windows(2).position(|w| w == b"\r\n") {
            let size = std::str::from_utf8(&self.raw[..i]).ok().and_then(|s| usize::from_str_radix(s.split(';').next()?.trim(), 16).ok()).unwrap_or(0);
            if size == 0 || self.raw.len() < i + 4 + size {
                break;
            }
            self.body.extend_from_slice(&self.raw[i + 2..i + 2 + size]);
            self.raw.drain(..i + 4 + size);
        }
    }

    fn line(&mut self) -> Option<String> {
        let i = self.body.iter().position(|b| *b == b'\n')?;
        let l: Vec<u8> = self.body.drain(..=i).collect();
        Some(String::from_utf8_lossy(&l).trim().to_string())
    }

    fn rest(&self) -> String {
        String::from_utf8_lossy(if self.body.is_empty() { &self.raw } else { &self.body }).into_owned()
    }
}

/// Phần mô hình đã viết tới lúc này.
#[derive(Default)]
struct Writing {
    /// Từng byte kèm mức tự tin của mảnh chữ chứa nó.
    bytes: Vec<(u8, f32)>,
    finish: Option<String>,
    since: usize,
    /// Số ký tự ở cuối chỉ là viết lặp.
    looped: Option<usize>,
}

impl Writing {
    /// Nhận một dòng của câu trả lời; `true` là không cần nghe tiếp.
    fn event(&mut self, line: &str) -> Result<bool> {
        let data = line.strip_prefix("data:").unwrap_or(line).trim();
        if !data.starts_with('{') {
            return Ok(false);
        }
        let v: Value = serde_json::from_str(data).context("mô hình trả lời sai định dạng")?;
        if let Some(e) = v["error"]["message"].as_str() {
            bail!("mô hình báo lỗi: {e}");
        }
        let c = &v["choices"][0];
        let before = self.bytes.len();
        for t in c["logprobs"]["content"].as_array().into_iter().flatten() {
            let p = t["logprob"].as_f64().unwrap_or(0.0).exp() as f32;
            self.bytes.extend(t["bytes"].as_array().into_iter().flatten().filter_map(|b| Some((b.as_u64()? as u8, p))));
        }
        if self.bytes.len() == before {
            self.bytes.extend(c["delta"]["content"].as_str().unwrap_or("").bytes().map(|b| (b, 1.0)));
        }
        if let Some(f) = c["finish_reason"].as_str() {
            self.finish = Some(f.into());
        }
        // Soi chỗ lặp sau mỗi vài trăm chữ, không đợi tới khi hết giấy.
        if self.bytes.len() > self.since + 240 || self.finish.is_some() {
            self.since = self.bytes.len();
            self.looped = looping(&letters(&self.bytes));
        }
        Ok(self.looped.is_some() || self.finish.is_some())
    }
}

/// Phần thân của một câu trả lời HTTP, kể cả khi được gửi thành từng khúc.
fn http_body(raw: &[u8]) -> Result<String> {
    let cut = raw.windows(4).position(|w| w == b"\r\n\r\n").context("mô hình không trả lời")?;
    let head = String::from_utf8_lossy(&raw[..cut]).to_lowercase();
    let mut rest = &raw[cut + 4..];
    if !head.contains("transfer-encoding: chunked") {
        return Ok(String::from_utf8_lossy(rest).into_owned());
    }
    let mut out = Vec::new();
    while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
        let size = std::str::from_utf8(&rest[..i]).ok().and_then(|s| usize::from_str_radix(s.split(';').next()?.trim(), 16).ok()).unwrap_or(0);
        if size == 0 || i + 2 + size > rest.len() {
            break;
        }
        out.extend_from_slice(&rest[i + 2..i + 2 + size]);
        rest = rest.get(i + 4 + size..).unwrap_or(&[]);
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Ghép các byte thành chữ; chữ có dấu bị cắt đôi ở cuối thì đợi khúc sau.
fn letters(bytes: &[(u8, f32)]) -> Vec<Letter> {
    let raw: Vec<u8> = bytes.iter().map(|b| b.0).collect();
    let (mut out, mut at) = (Vec::with_capacity(raw.len()), 0);
    for part in raw.utf8_chunks() {
        out.extend(part.valid().char_indices().map(|(i, c)| (c, bytes[at + i].1)));
        at += part.valid().len() + part.invalid().len();
    }
    out
}

/// Mô hình có đang viết lặp không; có thì trả về số ký tự thừa ở cuối.
fn looping(l: &[Letter]) -> Option<usize> {
    let s: Vec<char> = l.iter().map(|l| l.0).collect();
    // Bao nhiêu ký tự cuối lặp lại với chu kỳ `n`.
    let run = |s: &[char], n: usize| (0..s.len().saturating_sub(n)).take_while(|i| s[s.len() - 1 - i] == s[s.len() - 1 - i - n]).count();
    if let Some((n, r)) = (1..=200).map(|n| (n, run(&s, n))).find(|&(n, r)| r + n >= n * (600 / n).max(6)) {
        // Giữ lại lần viết đầu tiên.
        return Some(if s[s.len() - 1].is_whitespace() && n == 1 { r + n } else { r });
    }
    // Đếm mãi: "1, 2, 3, ... 1000". Mọi số coi như nhau; trong bảng thì các hàng giống khuôn nhau là chuyện thường.
    let from = s.len().saturating_sub(1200);
    let tail = &s[from..];
    if !tail.contains(&'<') && tail.len() > 200 {
        let mut same: Vec<char> = Vec::new();
        for c in tail {
            let c = if c.is_ascii_digit() { '0' } else { *c };
            if !(c == '0' && same.last() == Some(&'0')) {
                same.push(c);
            }
        }
        if same.contains(&'0') && (2..=24).any(|n| run(&same, n) >= n * 40) {
            let start = s.iter().rposition(|c| *c == '>').map_or(0, |i| i + 1);
            // Chừa vài số đầu để người đọc biết chỗ đó là một dãy.
            return Some(s.len() - (start + 60).min(s.len()));
        }
    }
    // Cùng một câu viết đi viết lại, chỉ khác chỗ đứng trên trang.
    let blocks: Vec<usize> = s.windows(6).enumerate().filter(|w| w.1 == ['<', '/', 'd', 'i', 'v', '>']).map(|w| w.0 + 6).collect();
    if blocks.len() > 4 && blocks[blocks.len() - 1] + 240 > s.len() {
        let text = |k: usize| {
            let (mut out, mut inside) = (String::new(), false);
            for c in &s[blocks[k - 1]..blocks[k]] {
                match c {
                    '<' => inside = true,
                    '>' => inside = false,
                    c if !inside && c.is_alphanumeric() => out.push(*c),
                    _ => {}
                }
            }
            out
        };
        let last = text(blocks.len() - 1);
        let n = (1..blocks.len()).rev().take_while(|&k| text(k) == last).count();
        if n >= 4 && last.chars().count() >= 15 {
            return Some(s.len() - blocks[blocks.len() - n]);
        }
    }
    None
}

fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len() / 3 * 4 + 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

#[cfg(windows)]
mod leash {
    //! Buộc tiến trình con vào app: app chết kiểu gì thì Windows cũng tắt nó.
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    #[derive(Default)]
    struct Limits {
        times: [i64; 2],
        flags: u32,
        sizes: [usize; 2],
        active: u32,
        affinity: usize,
        classes: [u32; 2],
        io: [u64; 6],
        memory: [usize; 4],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(a: *const c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(job: *mut c_void, class: i32, info: *const c_void, len: u32) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn CloseHandle(h: *mut c_void) -> i32;
    }

    pub struct Leash(*mut c_void);
    // Chỉ là một số hiệu của hệ điều hành, dùng ở luồng nào cũng được.
    unsafe impl Send for Leash {}
    unsafe impl Sync for Leash {}

    impl Leash {
        pub fn hold(child: &std::process::Child) -> Option<Leash> {
            const KILL_ON_CLOSE: u32 = 0x2000;
            const EXTENDED_LIMITS: i32 = 9;
            // SAFETY: `Limits` có đúng bố cục JOBOBJECT_EXTENDED_LIMIT_INFORMATION; các số hiệu đều còn sống.
            unsafe {
                let j = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if j.is_null() {
                    return None;
                }
                let job = Leash(j);
                let l = Limits { flags: KILL_ON_CLOSE, ..Default::default() };
                let ok = SetInformationJobObject(j, EXTENDED_LIMITS, (&raw const l).cast(), size_of::<Limits>() as u32) != 0
                    && AssignProcessToJobObject(j, child.as_raw_handle().cast()) != 0;
                ok.then_some(job)
            }
        }
    }

    impl Drop for Leash {
        fn drop(&mut self) {
            // SAFETY: số hiệu do CreateJobObjectW cấp và chỉ đóng một lần.
            unsafe { CloseHandle(self.0) };
        }
    }

    #[cfg(test)]
    #[test]
    fn limits_have_the_size_windows_expects() {
        assert_eq!(size_of::<Limits>(), 144);
    }
}

#[cfg(unix)]
mod leash {
    //! Một tiến trình canh nhỏ: nó ngồi đọc một đường ống mà app giữ đầu kia. App chết kiểu gì thì hệ điều hành
    //! cũng đóng đầu đó, tiến trình canh thôi đợi và tắt mô hình.
    use std::process::{Child, Command, Stdio};

    pub struct Leash(Child);

    impl Leash {
        pub fn hold(child: &Child) -> Option<Leash> {
            Command::new("/bin/sh")
                .args(["-c", "trap '' INT HUP TERM; read _; kill -9 \"$1\"", "sh", &child.id().to_string()])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()
                .map(Leash)
        }
    }

    impl Drop for Leash {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::time::{Duration, Instant};

        fn sleeper() -> Child {
            Command::new("sleep").arg("30").spawn().unwrap()
        }

        #[test]
        fn losing_the_app_ends_the_model() {
            let mut c = sleeper();
            let mut l = Leash::hold(&c).unwrap();
            // App chết thì đầu ống của nó đóng lại.
            drop(l.0.stdin.take());
            let t = Instant::now();
            while c.try_wait().unwrap().is_none() {
                assert!(t.elapsed() < Duration::from_secs(5), "mô hình vẫn còn chạy");
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        #[test]
        fn letting_go_leaves_the_process_alone() {
            let mut c = sleeper();
            drop(Leash::hold(&c).unwrap());
            std::thread::sleep(Duration::from_millis(300));
            assert!(c.try_wait().unwrap().is_none());
            c.kill().unwrap();
            c.wait().unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        for (a, b) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(a.as_bytes()), b);
        }
    }

    #[test]
    fn picks_the_real_card_and_explains_when_it_cannot() {
        let intel = "  Vulkan0: Intel(R) RaptorLake-S Mobile Graphics Controller (16226 MiB, 15458 MiB free)";
        let nv = |free: u32| format!("Available devices:\n{intel}\n  Vulkan1: NVIDIA RTX 2000 Ada Generation Laptop GPU (7956 MiB, {free} MiB free)\n");
        assert_eq!(pick_device(&nv(7188), 6300).unwrap(), "Vulkan1");
        assert!(pick_device(&nv(3000), 6300).unwrap_err().to_string().contains("đóng game"));
        assert!(pick_device(intel, 6300).unwrap_err().to_string().contains("không có card"));
        // Card đang bận vẫn là card đủ mạnh; card nhỏ hay card liền trong chip thì không.
        let strong = |l: &str| cards(l).iter().any(|c| c.total >= PAGE.need);
        assert!(strong(&nv(7188)) && strong(&nv(300)));
        assert!(!strong(intel) && !strong("") && !strong("  Vulkan0: NVIDIA GeForce GTX 1650 (4096 MiB, 3900 MiB free)"));
        // Mac báo tên khác; card giả lập của Linux thì không tính.
        assert_eq!(pick_device("Available devices:\n  MTL0: Apple M2 (10922 MiB, 10922 MiB free)\n  BLAS: Accelerate (0 MiB, 0 MiB free)", 6300).unwrap(), "MTL0");
        assert!(pick_device("  Vulkan0: llvmpipe (LLVM 20.1.2, 256 bits) (15990 MiB, 15990 MiB free)", 6300).is_err());
    }

    #[test]
    fn reads_plain_and_chunked_answers() {
        assert_eq!(http_body(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi").unwrap(), "hi");
        assert_eq!(http_body(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n").unwrap(), "abcde");
        assert!(http_body(b"").is_err());
    }

    #[test]
    fn confidence_follows_letters_split_across_pieces() {
        // Chữ "đ" (2 byte) bị cắt làm hai mảnh, tới trong hai lần khác nhau.
        let mut w = Writing::default();
        assert!(!w.event("data: {\"choices\":[{\"logprobs\":{\"content\":[{\"bytes\":[196],\"logprob\":0.0}]},\"finish_reason\":null}]}").unwrap());
        assert!(letters(&w.bytes).is_empty());
        w.event("data: {\"choices\":[{\"logprobs\":{\"content\":[{\"bytes\":[145,105],\"logprob\":-0.6931}]},\"finish_reason\":null}]}").unwrap();
        assert!(w.event("data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}").unwrap());
        assert!(!w.event("data: [DONE]").unwrap() && w.event("{\"error\":{\"message\":\"hết bộ nhớ\"}}").is_err());
        let l = letters(&w.bytes);
        assert_eq!(l.iter().map(|l| l.0).collect::<String>(), "đi");
        assert!((l[0].1 - 1.0).abs() < 1e-3 && (l[1].1 - 0.5).abs() < 1e-3);
    }

    #[test]
    fn an_answer_arriving_in_pieces_is_put_back_together() {
        let all = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n8\r\ndata: 1\n\r\nA\r\n\ndata: 23\n\r\n0\r\n\r\n";
        for step in [1, 3, 7, 100] {
            let (mut c, mut got) = (Chunks::default(), Vec::new());
            for part in all.chunks(step) {
                c.feed(part);
                while let Some(l) = c.line() {
                    got.push(l);
                }
            }
            assert_eq!(got, ["data: 1", "", "data: 23"]);
        }
    }

    #[test]
    fn notices_endless_repetition() {
        let l = |s: &str| s.chars().map(|c| (c, 1.0)).collect::<Vec<_>>();
        let keep = |s: &str| looping(&l(s)).map(|n| s.chars().take(s.chars().count() - n).collect::<String>());
        assert_eq!(keep(&("Mở đầu ".to_string() + &"của các ".repeat(200))).unwrap().trim_end(), "Mở đầu của các");
        assert_eq!(keep(&("Độ tan".to_string() + &" ".repeat(700))).unwrap(), "Độ tan");
        let count: String = (1..300).map(|i| format!("{i}, ")).collect();
        assert!(keep(&format!("<p>(n = {count}")).unwrap().starts_with("<p>(n = 1, 2, 3, "));
        let block = |i: usize| format!("<div data-bbox=\"{i} 2 3 4\" data-label=\"Text\"><p>Độ tan của gliclazid ở 25°C.</p></div>\n");
        assert_eq!(keep(&(block(1) + "<div><p>Khác</p></div>" + &(2..8).map(block).collect::<String>())).unwrap().matches("Độ tan").count(), 2);
        assert!(keep(&"Bảng 4.1. Kết quả khảo sát độ đúng. Bảng 4.2. Điểm đục của dung dịch. ".repeat(3)).is_none());
        // Bảng số liệu dài: các hàng cùng khuôn nhưng không phải viết lặp.
        let rows: String = (1..60).map(|i| format!("<tr><td>{i}</td><td>0,{}</td><td>{},5</td></tr>\n", i * 7, i * 3)).collect();
        assert!(keep(&rows).is_none());
        assert!(keep(&"<td>Trung Quốc</td>\n".repeat(5)).is_none());
    }
}
