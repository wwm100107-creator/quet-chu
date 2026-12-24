//! Hai mô hình đọc chữ nặng 7,7 GB nên không nằm trong gói cài. App tải chúng một lần từ Hugging Face, chỉ khi
//! người dùng đồng ý. Tải theo từng khúc bằng nhiều luồng: đứt mạng hay tắt app giữa chừng thì lần sau tải tiếp.
use crate::ocr::Engine;
use anyhow::{Context, Result, anyhow, bail};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub struct Part {
    pub dir: &'static str,
    pub file: &'static str,
    /// Trỏ vào đúng một phiên bản, nên nội dung không bao giờ đổi.
    url: &'static str,
    pub size: u64,
    sha256: &'static str,
}

pub const PARTS: [Part; 4] = [
    Part {
        dir: "chandra",
        file: "chandra-ocr-2.mmproj-f16.gguf",
        url: "https://huggingface.co/prithivMLmods/chandra-ocr-2-GGUF/resolve/abbe13142e5af96a4ebb65b609c510557c38d52f/chandra-ocr-2.mmproj-f16.gguf",
        size: 675_568_928,
        sha256: "a270372d5d47a36be9fc8bd9b4ef1cd9333a4b2599b21ece9480934d055ae57f",
    },
    Part {
        dir: "chandra",
        file: "chandra-ocr-2.Q8_0.gguf",
        url: "https://huggingface.co/prithivMLmods/chandra-ocr-2-GGUF/resolve/abbe13142e5af96a4ebb65b609c510557c38d52f/chandra-ocr-2.Q8_0.gguf",
        size: 5_157_833_312,
        sha256: "6b9ae4e33d7272496267dc957158098b97988fe66198e762e0a60ed76eb4b281",
    },
    Part {
        dir: "soi-chu",
        file: "mmproj-paddleocr-vl-1.6-vi-v5.bf16.gguf",
        url: "https://huggingface.co/hataphu/PaddleOCR-VL-1.6-vi-gguf/resolve/769e7cbb400cb310dd63c337539e52cd0bf1e30e/mmproj-paddleocr-vl-1.6-vi-v5.bf16.gguf",
        size: 881_769_760,
        sha256: "5a27c2e0752c6fe79b47cbce9917c8e04bca039eac96e230fb6d6bec2647fa5e",
    },
    Part {
        dir: "soi-chu",
        file: "paddleocr-vl-1.6-vi-v5.bf16.gguf",
        url: "https://huggingface.co/hataphu/PaddleOCR-VL-1.6-vi-gguf/resolve/769e7cbb400cb310dd63c337539e52cd0bf1e30e/paddleocr-vl-1.6-vi-v5.bf16.gguf",
        size: 935_767_648,
        sha256: "7205d5758f6c5c010cd029bbec55c043a10f7636fa28cf881c9718018b8461dd",
    },
];

/// Thư mục dữ liệu riêng của app trên từng hệ điều hành.
pub fn data_dir() -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = var("QUETCHU_DATA") {
        return Some(d);
    }
    if cfg!(windows) {
        Some(var("LOCALAPPDATA")?.join("QuetChu"))
    } else if cfg!(target_os = "macos") {
        Some(var("HOME")?.join("Library/Application Support/QuetChu"))
    } else {
        Some(var("XDG_DATA_HOME").or_else(|| Some(var("HOME")?.join(".local/share")))?.join("quetchu"))
    }
}

/// Chỗ để mô hình mới tải. Trên Windows app nằm gọn một thư mục nên để luôn trong đó nếu ghi được.
pub fn home(e: &Engine) -> Result<PathBuf> {
    if cfg!(windows) && std::env::var_os("QUETCHU_DATA").is_none() {
        let probe = e.root.join(format!(".thu-ghi-{}", std::process::id()));
        if File::create(&probe).is_ok() {
            let _ = std::fs::remove_file(&probe);
            return Ok(e.root.clone());
        }
    }
    data_dir().context("Không tìm được thư mục dữ liệu của người dùng")
}

pub fn missing(e: &Engine) -> Vec<&'static Part> {
    PARTS.iter().filter(|p| e.model(p.dir, p.file).is_none()).collect()
}

/// "7,7 GB"
pub fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9).replace('.', ",")
}

const CHUNK: u64 = 16 << 20;
const WORKERS: usize = 6;
/// Số lần liên tiếp không nhận được byte nào thì bỏ cuộc.
const TRIES: u32 = 7;

/// Tải mọi file còn thiếu. `progress` nhận dòng trạng thái và tỉ lệ 0..1.
pub fn fetch(e: &Engine, cancel: &AtomicBool, progress: &(dyn Fn(&str, f32) + Sync)) -> Result<()> {
    let parts = missing(e);
    let home = home(e)?;
    let total: u64 = parts.iter().map(|p| p.size).sum();
    let mut before = 0;
    for p in &parts {
        std::fs::create_dir_all(home.join(p.dir)).with_context(|| format!("Không tạo được thư mục {}", home.join(p.dir).display()))?;
        before += Pull::new(&home.join(p.dir).join(p.file), p.size, CHUNK).kept();
    }
    let need = total - before + 300_000_000;
    if let Ok(free) = fs4::available_space(&home) {
        if free < need {
            bail!("Ổ đĩa chứa {} chỉ còn trống {}, cần {}", home.display(), gb(free), gb(need));
        }
    }
    let got = AtomicU64::new(before);
    let t = Instant::now();
    for p in &parts {
        let dest = home.join(p.dir).join(p.file);
        let show = || {
            let g = got.load(Relaxed);
            let speed = (g - before) as f64 / t.elapsed().as_secs_f64().max(0.1);
            let mut s = format!("Tải mô hình {} / {}", gb(g), gb(total));
            if t.elapsed().as_secs() >= 5 && speed > 1e4 {
                s += &format!(", {:.0} MB/giây, còn {}", (speed / 1e6).max(1.0), span((total - g) as f64 / speed));
            }
            progress(&s, g as f32 / total as f32);
        };
        Pull::new(&dest, p.size, CHUNK).run(p.url, p.sha256, &got, cancel, &show, &|f| progress("Kiểm tra file vừa tải", f))?;
    }
    Ok(())
}

fn span(secs: f64) -> String {
    match (secs / 60.0).ceil() as u64 {
        0 | 1 => "khoảng 1 phút".into(),
        m if m < 90 => format!("khoảng {m} phút"),
        m => format!("khoảng {} giờ", (m + 30) / 60),
    }
}

/// Một file đang tải: `x.part` đủ kích thước ngay từ đầu, `x.part.done` ghi khúc nào đã xong (mỗi khúc một byte).
struct Pull {
    dest: PathBuf,
    part: PathBuf,
    mark: PathBuf,
    size: u64,
    chunk: u64,
    done: Vec<u8>,
}

impl Pull {
    fn new(dest: &Path, size: u64, chunk: u64) -> Pull {
        let with = |ext: &str| {
            let mut n = dest.as_os_str().to_owned();
            n.push(ext);
            PathBuf::from(n)
        };
        let (part, mark) = (with(".part"), with(".part.done"));
        let n = size.div_ceil(chunk) as usize;
        let whole = std::fs::metadata(&part).is_ok_and(|m| m.len() == size);
        let done = std::fs::read(&mark).ok().filter(|d| whole && d.len() == n).unwrap_or_else(|| vec![0; n]);
        Pull { dest: dest.to_path_buf(), part, mark, size, chunk, done }
    }

    fn span(&self, i: usize) -> (u64, u64) {
        let a = i as u64 * self.chunk;
        (a, (a + self.chunk).min(self.size))
    }

    /// Số byte đã có từ lần tải trước.
    fn kept(&self) -> u64 {
        (0..self.done.len()).filter(|i| self.done[*i] == 1).map(|i| self.span(i).1 - self.span(i).0).sum()
    }

    fn run(self, url: &str, sha256: &str, got: &AtomicU64, cancel: &AtomicBool, show: &(dyn Fn() + Sync), check: &dyn Fn(f32)) -> Result<()> {
        let mut file = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&self.part).with_context(|| format!("Không ghi được {}", self.part.display()))?;
        file.set_len(self.size).context("Không đủ chỗ trống trên ổ đĩa")?;
        std::fs::write(&self.mark, &self.done)?;
        let left: Vec<usize> = (0..self.done.len()).filter(|i| self.done[*i] == 0).collect();
        {
            let out = Mutex::new((&mut file, self.done.clone()));
            let queue = Mutex::new(left.into_iter());
            let fail: Mutex<Option<anyhow::Error>> = Mutex::new(None);
            let stop = AtomicBool::new(false);
            // Chứng chỉ lấy theo hệ điều hành, để máy có phần mềm diệt virus soi mạng vẫn tải được.
            let tls = ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build();
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .tls_config(tls)
                .timeout_connect(Some(Duration::from_secs(15)))
                .timeout_recv_response(Some(Duration::from_secs(30)))
                // Hết giờ thì chỉ hỏi lại từ chỗ đang dở, nên mạng chậm vẫn tải được.
                .timeout_recv_body(Some(Duration::from_secs(60)))
                .build()
                .into();
            let halt = || cancel.load(Relaxed) || stop.load(Relaxed);
            std::thread::scope(|s| {
                let crew: Vec<_> = (0..WORKERS)
                    .map(|_| {
                        s.spawn(|| {
                            while !halt() {
                                let Some(i) = queue.lock().unwrap().next() else { return };
                                if let Err(e) = self.piece(i, url, &agent, &out, got, &halt) {
                                    fail.lock().unwrap().get_or_insert(e);
                                    stop.store(true, Relaxed);
                                }
                            }
                        })
                    })
                    .collect();
                while !crew.iter().all(|c| c.is_finished()) {
                    show();
                    std::thread::sleep(Duration::from_millis(250));
                }
                show();
            });
            if cancel.load(Relaxed) {
                bail!("Đã dừng tải. Lần sau sẽ tải tiếp từ chỗ này.");
            }
            if let Some(e) = fail.into_inner().unwrap() {
                return Err(e);
            }
        }
        file.sync_all()?;
        if hash(&mut file, self.size, cancel, check)? != sha256 {
            drop(file);
            let _ = std::fs::remove_file(&self.mark);
            let _ = std::fs::remove_file(&self.part);
            got.fetch_sub(self.size, Relaxed);
            bail!("File tải về bị hỏng nên đã bỏ. Hãy bấm tải lại.");
        }
        drop(file);
        std::fs::rename(&self.part, &self.dest).with_context(|| format!("Không đổi tên được thành {}", self.dest.display()))?;
        let _ = std::fs::remove_file(&self.mark);
        Ok(())
    }

    /// Tải một khúc, đứt giữa chừng thì hỏi tiếp từ byte đang dở.
    fn piece(&self, i: usize, url: &str, agent: &ureq::Agent, out: &Mutex<(&mut File, Vec<u8>)>, got: &AtomicU64, halt: &dyn Fn() -> bool) -> Result<()> {
        let (start, end) = self.span(i);
        let (mut at, mut empty) = (start, 0u32);
        let mut buf = vec![0u8; 1 << 17];
        while at < end {
            let from = at;
            let mut last = String::new();
            match agent.get(url).header("Range", format!("bytes={at}-{}", end - 1)).call() {
                Ok(r) if r.status() == 206 => {
                    let mut body = r.into_body().into_reader();
                    while at < end {
                        if halt() {
                            got.fetch_sub(at - start, Relaxed);
                            return Ok(());
                        }
                        let most = buf.len().min((end - at) as usize);
                        match body.read(&mut buf[..most]) {
                            Ok(0) => break,
                            Ok(n) => {
                                let mut o = out.lock().unwrap();
                                o.0.seek(SeekFrom::Start(at)).and_then(|_| o.0.write_all(&buf[..n])).context("Không ghi được vào ổ đĩa")?;
                                at += n as u64;
                                got.fetch_add(n as u64, Relaxed);
                            }
                            Err(e) => {
                                last = e.to_string();
                                break;
                            }
                        }
                    }
                }
                Ok(r) => last = format!("máy chủ trả lời {}", r.status()),
                Err(e) => last = e.to_string(),
            }
            if at > from {
                empty = 0;
            } else {
                empty += 1;
                if empty >= TRIES {
                    return Err(anyhow!("Không tải được ({last}). Kiểm tra mạng rồi bấm tải lại, phần đã tải vẫn còn."));
                }
                for _ in 0..empty * 10 {
                    if halt() {
                        got.fetch_sub(at - start, Relaxed);
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
        let mut o = out.lock().unwrap();
        o.1[i] = 1;
        std::fs::write(&self.mark, &o.1).context("Không ghi được vào ổ đĩa")
    }
}

fn hash(f: &mut File, size: u64, cancel: &AtomicBool, check: &dyn Fn(f32)) -> Result<String> {
    f.seek(SeekFrom::Start(0))?;
    let (mut h, mut buf, mut n) = (Sha256::new(), vec![0u8; 4 << 20], 0u64);
    loop {
        if cancel.load(Relaxed) {
            bail!("Đã dừng tải. Lần sau sẽ tải tiếp từ chỗ này.");
        }
        let k = f.read(&mut buf)?;
        if k == 0 {
            return Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect());
        }
        h.update(&buf[..k]);
        n += k as u64;
        check(n as f32 / size as f32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::Arc;

    /// Máy chủ giả: trả lời theo `Range`, cứ câu hỏi thứ ba thì đứt giữa chừng, thứ năm thì báo lỗi 503.
    fn server(data: Arc<Vec<u8>>, asked: Arc<AtomicU64>) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let (mut s, data, asked) = (s.unwrap(), data.clone(), asked.clone());
                std::thread::spawn(move || {
                    let mut range = (0, 0);
                    for line in BufReader::new(s.try_clone().unwrap()).lines() {
                        let line = line.unwrap().to_lowercase();
                        if let Some((a, b)) = line.strip_prefix("range: bytes=").and_then(|r| r.split_once('-')) {
                            range = (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap() + 1);
                        }
                        if line.is_empty() {
                            break;
                        }
                    }
                    let k = asked.fetch_add(1, Relaxed) + 1;
                    if k % 5 == 0 {
                        let _ = s.write_all(b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    let b = &data[range.0..range.1];
                    let _ = write!(s, "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len());
                    let _ = s.write_all(if k % 3 == 0 { &b[..b.len() / 2] } else { b });
                });
            }
        });
        url
    }

    fn setup(name: &str) -> (PathBuf, Arc<Vec<u8>>, String) {
        let d = std::env::temp_dir().join(format!("quetchu-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let data: Vec<u8> = (0..1_000_003u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let sum = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
        (d.join("x.gguf"), Arc::new(data), sum)
    }

    #[test]
    fn survives_drops_and_errors_and_resumes() {
        let (dest, data, sum) = setup("tai");
        let asked = Arc::new(AtomicU64::new(0));
        let url = server(data.clone(), asked.clone());
        let (n, got, go) = (data.len() as u64, AtomicU64::new(0), AtomicBool::new(false));
        // Dừng khi được khoảng nửa file: phải giữ lại các khúc đã xong.
        let halfway = || {
            if got.load(Relaxed) > n / 2 {
                go.store(true, Relaxed);
            }
        };
        let p = Pull::new(&dest, n, 50_000);
        assert_eq!(p.kept(), 0);
        let first = p.run(&url, &sum, &got, &go, &halfway, &|_| {});
        if first.is_err() {
            assert!(!dest.exists());
            let p = Pull::new(&dest, n, 50_000);
            let kept = p.kept();
            assert_eq!(got.load(Relaxed), kept, "số byte báo ra phải khớp phần giữ lại");
            asked.store(0, Relaxed);
            p.run(&url, &sum, &got, &AtomicBool::new(false), &|| {}, &|_| {}).unwrap();
        }
        assert_eq!(got.load(Relaxed), n);
        assert_eq!(std::fs::read(&dest).unwrap(), *data);
        assert_eq!(std::fs::read_dir(dest.parent().unwrap()).unwrap().count(), 1, "không để lại file tạm");
        std::fs::remove_dir_all(dest.parent().unwrap()).unwrap();
    }

    #[test]
    fn keeps_finished_pieces_and_asks_only_for_the_rest() {
        let (dest, data, sum) = setup("tiep");
        let n = data.len() as u64;
        let mut p = Pull::new(&dest, n, 100_000);
        // Giả như lần trước đã tải xong mọi khúc trừ khúc 3.
        std::fs::write(&p.part, data.iter().enumerate().map(|(i, b)| if i / 100_000 == 3 { 0 } else { *b }).collect::<Vec<_>>()).unwrap();
        p.done = (0..p.done.len()).map(|i| (i != 3) as u8).collect();
        std::fs::write(&p.mark, &p.done).unwrap();
        let asked = Arc::new(AtomicU64::new(0));
        let url = server(data.clone(), asked.clone());
        let p = Pull::new(&dest, n, 100_000);
        assert_eq!(p.kept(), n - 100_000);
        p.run(&url, &sum, &AtomicU64::new(0), &AtomicBool::new(false), &|| {}, &|_| {}).unwrap();
        assert_eq!(asked.load(Relaxed), 1);
        assert_eq!(std::fs::read(&dest).unwrap(), *data);
        std::fs::remove_dir_all(dest.parent().unwrap()).unwrap();
    }

    #[test]
    fn refuses_a_file_that_is_not_the_expected_one() {
        let (dest, data, _) = setup("hong");
        let url = server(data.clone(), Arc::new(AtomicU64::new(0)));
        let e = Pull::new(&dest, data.len() as u64, 200_000).run(&url, &"0".repeat(64), &AtomicU64::new(data.len() as u64), &AtomicBool::new(false), &|| {}, &|_| {}).unwrap_err();
        assert!(e.to_string().contains("hỏng"));
        assert_eq!(std::fs::read_dir(dest.parent().unwrap()).unwrap().count(), 0);
        std::fs::remove_dir_all(dest.parent().unwrap()).unwrap();
    }

    #[test]
    fn says_sizes_and_times_plainly() {
        assert_eq!(gb(PARTS.iter().map(|p| p.size).sum()), "7,7 GB");
        assert_eq!((span(20.0), span(600.0), span(7200.0)), ("khoảng 1 phút".into(), "khoảng 10 phút".into(), "khoảng 2 giờ".into()));
    }
}
