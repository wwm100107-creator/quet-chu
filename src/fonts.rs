//! Phông chữ. Ưu tiên phông của hệ điều hành; máy không có thì dùng phông miễn phí mang theo app.
use std::borrow::Cow;
use std::path::PathBuf;

type Data = Cow<'static, [u8]>;

fn system(names: &[&str]) -> Option<Data> {
    let dirs: Vec<PathBuf> = if cfg!(windows) {
        vec![std::env::var_os("WINDIR").map_or_else(|| "C:/Windows".into(), PathBuf::from).join("Fonts")]
    } else if cfg!(target_os = "macos") {
        vec!["/System/Library/Fonts/Supplemental".into(), "/Library/Fonts".into()]
    } else {
        Vec::new()
    };
    dirs.iter().flat_map(|d| names.iter().map(|n| d.join(n))).filter_map(|p| std::fs::read(p).ok()).find(|d| complete(d)).map(Cow::Owned)
}

/// Phông đọc được và có đủ các chữ khó nhất của tiếng Việt.
fn complete(d: &[u8]) -> bool {
    ttf_parser::Face::parse(d, 0).is_ok_and(|f| "ữẫặĐỆỘ".chars().all(|c| f.glyph_index(c).is_some()))
}

/// Times New Roman, hoặc Liberation Serif (cùng bề rộng từng chữ).
pub fn serif(bold: bool) -> Data {
    let (names, own): (&[&str], &'static [u8]) = if bold {
        (&["timesbd.ttf", "Times New Roman Bold.ttf"], include_bytes!("../assets/fonts/LiberationSerif-Bold.ttf"))
    } else {
        (&["times.ttf", "Times New Roman.ttf"], include_bytes!("../assets/fonts/LiberationSerif-Regular.ttf"))
    };
    system(names).unwrap_or(Cow::Borrowed(own))
}

/// Arial, hoặc Liberation Sans.
pub fn sans(bold: bool) -> Data {
    let (names, own): (&[&str], &'static [u8]) = if bold {
        (&["arialbd.ttf", "Arial Bold.ttf"], include_bytes!("../assets/fonts/LiberationSans-Bold.ttf"))
    } else {
        (&["arial.ttf", "Arial.ttf"], include_bytes!("../assets/fonts/LiberationSans-Regular.ttf"))
    };
    system(names).unwrap_or(Cow::Borrowed(own))
}

/// Phông cho giao diện: Segoe UI trên Windows, Be Vietnam Pro ở nơi khác.
pub fn screen(bold: bool) -> Data {
    let (names, own): (&[&str], &'static [u8]) = if bold {
        (&["segoeuib.ttf"], include_bytes!("../assets/fonts/BeVietnamPro-SemiBold.ttf"))
    } else {
        (&["segoeui.ttf"], include_bytes!("../assets/fonts/BeVietnamPro-Regular.ttf"))
    };
    system(names).unwrap_or(Cow::Borrowed(own))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_font_has_all_vietnamese_letters() {
        let all = "aàáảãạăằắẳẵặâầấẩẫậeèéẻẽẹêềếểễệiìíỉĩịoòóỏõọôồốổỗộơờớởỡợuùúủũụưừứửữựyỳýỷỹỵđ";
        let own: [&[u8]; 6] = [
            include_bytes!("../assets/fonts/LiberationSerif-Regular.ttf"),
            include_bytes!("../assets/fonts/LiberationSerif-Bold.ttf"),
            include_bytes!("../assets/fonts/LiberationSans-Regular.ttf"),
            include_bytes!("../assets/fonts/LiberationSans-Bold.ttf"),
            include_bytes!("../assets/fonts/BeVietnamPro-Regular.ttf"),
            include_bytes!("../assets/fonts/BeVietnamPro-SemiBold.ttf"),
        ];
        let used = [false, true].map(|b| [serif(b), sans(b), screen(b)]);
        for d in own.into_iter().chain(used.iter().flatten().map(|d| &d[..])) {
            let f = ttf_parser::Face::parse(d, 0).unwrap();
            for c in all.chars().chain(all.to_uppercase().chars()) {
                assert!(f.glyph_index(c).is_some(), "thiếu chữ {c}");
            }
        }
    }
}
