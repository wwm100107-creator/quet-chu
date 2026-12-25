//! Nạp ảnh, xoay theo EXIF, và sắp thứ tự chụp.
use anyhow::{Context, Result};
use image::RgbImage;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone)]
pub struct Photo {
    pub path: PathBuf,
    pub name: String,
    /// Rộng, cao sau khi đã xoay đúng chiều.
    pub size: (u32, u32),
    /// Bản nhỏ để hiện trong danh sách.
    pub thumb: Arc<RgbImage>,
    /// Chỉ giữ khi ảnh không nằm trên đĩa. Vài trăm ảnh mà giữ hết trong RAM thì máy nào cũng cạn.
    kept: Option<Arc<RgbImage>>,
    /// Giờ chụp trong EXIF, dạng "2026:12:24 17:44:30", nếu có.
    pub taken: Option<String>,
}

const EXTS: [&str; 7] = ["jpg", "jpeg", "png", "bmp", "webp", "tif", "tiff"];

pub fn is_image(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTS.contains(&e.to_lowercase().as_str()))
}

/// Mở rộng danh sách: thư mục thành các ảnh bên trong (không đệ quy).
pub fn expand(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            if let Ok(rd) = std::fs::read_dir(p) {
                out.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && is_image(p)));
            }
        } else if is_image(p) {
            out.push(p.clone());
        }
    }
    // Thả nhiều thư mục một lượt thì xong thư mục này mới tới thư mục kia.
    out.sort_by(|a, b| natural(&folder_of(a), &folder_of(b)).then_with(|| natural(&name_of(a), &name_of(b))));
    out.dedup();
    out
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn folder_of(p: &Path) -> String {
    p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default()
}

/// So tên có số theo giá trị số: "trang2" đứng trước "trang10".
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().filter(|c| c.is_ascii_digit()) {
                        s.push(*c);
                        it.next();
                    }
                    s.trim_start_matches('0').to_string()
                };
                let (m, n) = (take(&mut x), take(&mut y));
                let o = m.len().cmp(&n.len()).then(m.cmp(&n));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

impl Photo {
    /// Ảnh không có trên đĩa, giữ trong RAM.
    pub fn from_memory(name: &str, rgb: Arc<RgbImage>) -> Photo {
        Photo { path: name.into(), name: name.into(), size: rgb.dimensions(), thumb: thumb(&rgb), kept: Some(rgb), taken: None }
    }

    /// Đọc ảnh đầy đủ. File vừa bị xoá hay đổi thì báo lỗi, không lặng lẽ thay bằng ảnh khác.
    pub fn rgb(&self) -> Result<Arc<RgbImage>> {
        if let Some(k) = &self.kept {
            return Ok(k.clone());
        }
        let (im, _) = open(&self.path)?;
        anyhow::ensure!(im.dimensions() == self.size, "Ảnh {} đã bị thay đổi, hãy thêm lại", self.name);
        Ok(Arc::new(im))
    }
}

fn thumb(im: &RgbImage) -> Arc<RgbImage> {
    let (w, h) = im.dimensions();
    let f = (180.0 / w.max(1) as f32).min(1.0);
    Arc::new(image::imageops::thumbnail(im, ((w as f32 * f) as u32).max(1), ((h as f32 * f) as u32).max(1)))
}

pub fn load(path: &Path) -> Result<Photo> {
    let (im, taken) = open(path)?;
    Ok(Photo { path: path.to_path_buf(), name: name_of(path), size: im.dimensions(), thumb: thumb(&im), kept: None, taken })
}

fn open(path: &Path) -> Result<(RgbImage, Option<String>)> {
    let bytes = std::fs::read(path).with_context(|| format!("Không mở được {}", path.display()))?;
    let im = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()?
        .decode()
        .with_context(|| format!("Ảnh hỏng hoặc sai định dạng: {}", path.display()))?;
    let (mut orient, mut taken) = (1, None);
    if let Ok(ex) = exif::Reader::new().read_from_container(&mut std::io::Cursor::new(&bytes)) {
        if let Some(f) = ex.get_field(exif::Tag::Orientation, exif::In::PRIMARY) {
            orient = f.value.get_uint(0).unwrap_or(1);
        }
        if let Some(f) = ex.get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY) {
            taken = Some(f.display_value().to_string());
        }
    }
    let im = match orient {
        2 => im.fliph(),
        3 => im.rotate180(),
        4 => im.flipv(),
        5 => im.rotate90().fliph(),
        6 => im.rotate90(),
        7 => im.rotate270().fliph(),
        8 => im.rotate270(),
        _ => im,
    };
    Ok((im.to_rgb8(), taken))
}

/// Thứ tự chụp: giờ EXIF khi mọi ảnh đều có, nếu không thì theo tên file.
pub fn sort_by_capture(photos: &mut [Photo]) {
    let all = photos.iter().all(|p| p.taken.is_some());
    photos.sort_by(|a, b| {
        let t = if all { a.taken.cmp(&b.taken) } else { natural(&folder_of(&a.path), &folder_of(&b.path)) };
        t.then_with(|| natural(&a.name, &b.name))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order_uses_number_value() {
        let mut v = vec!["trang10.jpg", "trang2.jpg", "Trang1.jpg", "trang02b.jpg"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["Trang1.jpg", "trang2.jpg", "trang02b.jpg", "trang10.jpg"]);
    }
}
