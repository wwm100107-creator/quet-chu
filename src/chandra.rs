//! Hai mô hình đọc chữ, chạy lần lượt bằng llama.cpp trên card đồ họa của máy (hoặc CPU, rất chậm): Chandra OCR 2 đọc cả trang, và
//! PaddleOCR-VL bản dạy riêng tiếng Việt soi lại từng dòng.
//!
//! `llama-server` là một tiến trình riêng, chỉ mở trong máy (127.0.0.1), sống đúng trong lúc đọc rồi tắt để trả
//! lại bộ nhớ card đồ họa. App bị tắt ngang thì nó cũng tắt theo.
use crate::ocr::Engine;
use anyhow::{Context, Result, anyhow, bail};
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

/// Chọn card trong danh sách của llama.cpp: "Vulkan1: NVIDIA RTX ... (7956 MiB, 7188 MiB free)".
/// Trả về tên thiết bị, hoặc lời giải thích vì sao không có cái nào dùng được.
pub fn pick_device(list: &str, need: u64) -> Result<String> {
    let mut all: Vec<(String, String, u64)> = Vec::new();
    for l in list.lines() {
        let Some((id, rest)) = l.trim().split_once(": ") else { continue };
        let Some((name, mem)) = rest.rsplit_once(" (") else { continue };
        let free = mem.split(',').nth(1).and_then(|m| m.trim().split(' ').next()?.parse().ok());
        if let Some(free) = free {
            all.push((id.to_string(), name.to_string(), free));
        }
    }
    // Card liền trong chip Intel báo nhiều bộ nhớ (mượn của RAM) nhưng chạy mô hình này thì sập. "llvmpipe" là
    // card giả lập bằng CPU của Linux.
    let real: Vec<_> = all.iter().filter(|d| !(d.1.contains("Intel") && !d.1.contains("Arc") || d.1.contains("llvmpipe"))).collect();
    let Some(best) = real.iter().max_by_key(|d| d.2) else {
        bail!("máy không có card đồ họa nào chạy được mô hình");
    };
    if best.2 < need {
        bail!("card {} chỉ còn trống {:.1} GB bộ nhớ, cần {:.1} GB. Hãy đóng game hoặc phần mềm đồ họa đang mở rồi đọc lại", best.1, best.2 as f32 / 1024.0, need as f32 / 1024.0);
    }
    Ok(best.0.clone())
}

/// Tên thiết bị khi không dùng card nào.
const CPU: &str = "none";

/// Card sẽ dùng để chạy `spec`. `QUETCHU_CARD` ép dùng một thiết bị (tên theo `llama-server --list-devices`,
/// hoặc `none` để chạy bằng CPU).
pub fn device(e: &Engine, spec: &Spec) -> Result<String> {
    if let Ok(d) = std::env::var("QUETCHU_CARD") {
        return Ok(d);
    }
    let out = hidden(&server(e)).arg("--list-devices").output().context("không chạy được llama-server")?;
    pick_device(&(String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)), spec.need)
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
            if t.elapsed() > Duration::from_secs(180) {
                bail!("mô hình khởi động quá 3 phút");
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

    /// Đọc một trang, trả về HTML theo từng ký tự.
    pub fn read(&self, img: &image::GrayImage, cancel: &AtomicBool) -> Result<Vec<Letter>> {
        let mut last = anyhow!("không rõ");
        // Mô hình đôi khi kẹt, viết lặp mãi một chỗ. Đọc lại với chút ngẫu nhiên thường thoát được.
        for heat in [0.0, 0.3] {
            let (l, whole) = self.ask(img, PROMPT, 7000, heat, Duration::from_secs(400), cancel)?;
            if !whole {
                last = anyhow!("trang quá dài hoặc mô hình viết lặp");
            } else if looping(&l) {
                last = anyhow!("mô hình viết lặp một chỗ");
            } else {
                return Ok(l);
            }
        }
        Err(last)
    }

    /// Đưa một ảnh kèm câu lệnh; trả về chữ và liệu mô hình đã viết xong hẳn chưa.
    fn ask(&self, img: &image::GrayImage, prompt: &str, most: u32, heat: f32, limit: Duration, cancel: &AtomicBool) -> Result<(Vec<Letter>, bool)> {
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)?;
        let body = json!({
            "messages": [{"role": "user", "content": [
                {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{}", base64(&png))}},
                {"type": "text", "text": prompt},
            ]}],
            "max_tokens": most, "temperature": heat, "top_p": 0.1, "seed": 1,
            "logprobs": true, "top_logprobs": 1,
            "chat_template_kwargs": {"enable_thinking": false},
        });
        let answer = self.call("POST", "/v1/chat/completions", &body.to_string(), cancel, limit)?;
        let v: Value = serde_json::from_str(&answer).context("mô hình trả lời sai định dạng")?;
        let c = &v["choices"][0];
        if c.is_null() {
            bail!("mô hình báo lỗi: {}", v["error"]["message"].as_str().unwrap_or("không rõ"));
        }
        Ok((letters(c), c["finish_reason"] == "stop"))
    }

    /// Một lượt hỏi đáp HTTP với tiến trình của chính mình.
    fn call(&self, how: &str, path: &str, body: &str, cancel: &AtomicBool, limit: Duration) -> Result<String> {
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
        let (mut raw, mut buf, t) = (Vec::new(), vec![0u8; 1 << 16], Instant::now());
        loop {
            match s.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => raw.extend_from_slice(&buf[..n]),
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
        http_body(&raw)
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

/// Ghép mức tự tin của từng mảnh chữ mô hình viết ra vào từng ký tự.
fn letters(choice: &Value) -> Vec<Letter> {
    let mut bytes: Vec<(u8, f32)> = Vec::new();
    for t in choice["logprobs"]["content"].as_array().into_iter().flatten() {
        let p = t["logprob"].as_f64().unwrap_or(0.0).exp() as f32;
        bytes.extend(t["bytes"].as_array().into_iter().flatten().filter_map(|b| Some((b.as_u64()? as u8, p))));
    }
    let raw: Vec<u8> = bytes.iter().map(|b| b.0).collect();
    match std::str::from_utf8(&raw) {
        Ok(s) if !s.is_empty() => s.char_indices().map(|(i, c)| (c, bytes[i].1)).collect(),
        _ => choice["message"]["content"].as_str().unwrap_or("").chars().map(|c| (c, 1.0)).collect(),
    }
}

/// Đoạn cuối lặp lại y hệt nhiều lần.
fn looping(l: &[Letter]) -> bool {
    let s: Vec<char> = l.iter().map(|l| l.0).collect();
    (1..=200).any(|n| {
        let times = (600 / n).max(6);
        s.len() > n * times && (0..n * (times - 1)).all(|i| s[s.len() - 1 - i] == s[s.len() - 1 - i - n])
    })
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
        // Chữ "đ" (2 byte) bị cắt làm hai mảnh.
        let v = json!({"logprobs": {"content": [
            {"bytes": [0xC4], "logprob": 0.0}, {"bytes": [0x91, 0x69], "logprob": -0.6931},
        ]}, "message": {"content": "đi"}});
        let l = letters(&v);
        assert_eq!(l.iter().map(|l| l.0).collect::<String>(), "đi");
        assert!((l[0].1 - 1.0).abs() < 1e-3 && (l[1].1 - 0.5).abs() < 1e-3);
    }

    #[test]
    fn notices_endless_repetition() {
        let l = |s: &str| s.chars().map(|c| (c, 1.0)).collect::<Vec<_>>();
        assert!(looping(&l(&("Mở đầu ".to_string() + &"của các ".repeat(200)))));
        assert!(!looping(&l(&"Bảng 4.1. Kết quả khảo sát độ đúng. Bảng 4.2. Điểm đục của dung dịch. ".repeat(3))));
        assert!(!looping(&l("<td>1</td><td>1</td><td>1</td><td>1</td>")));
    }
}
