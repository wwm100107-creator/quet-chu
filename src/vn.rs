//! Luật ghép âm tiết tiếng Việt: cho biết một chữ có thể là tiếng Việt hay không.
//! Đây là bảng luật viết tay, không phải mô hình học máy.

const TONED: [&str; 12] = [
    "aàáảãạ", "ăằắẳẵặ", "âầấẩẫậ", "eèéẻẽẹ", "êềếểễệ", "iìíỉĩị", "oòóỏõọ", "ôồốổỗộ", "ơờớởỡợ", "uùúủũụ", "ưừứửữự", "yỳýỷỹỵ",
];

/// Tách thanh điệu: trả về nguyên âm không thanh và số thanh (0 ngang, 1 huyền, 2 sắc, 3 hỏi, 4 ngã, 5 nặng).
pub fn split_tone(c: char) -> (char, usize) {
    for row in TONED {
        if let Some(i) = row.chars().position(|x| x == c) {
            return (row.chars().next().unwrap(), i);
        }
    }
    (c, 0)
}

/// Đặt thanh lên một nguyên âm chưa có thanh (ngược với `split_tone`).
pub fn with_tone(v: char, tone: usize) -> char {
    TONED.iter().find(|r| r.starts_with(v)).and_then(|r| r.chars().nth(tone)).unwrap_or(v)
}

/// Viết thường và bỏ hết dấu: "CHƯƠNG" -> "chuong".
pub fn bare(w: &str) -> String {
    w.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match split_tone(c).0 {
            'ă' | 'â' => 'a',
            'ê' => 'e',
            'ô' | 'ơ' => 'o',
            'ư' => 'u',
            'đ' => 'd',
            c => c,
        })
        .collect()
}

const INITIALS: &[&str] = &[
    "ngh", "ng", "nh", "ch", "gh", "gi", "kh", "ph", "qu", "th", "tr", "b", "c", "d", "đ", "g", "h", "k", "l", "m", "n", "p", "r", "s", "t",
    "v", "x", "",
];

const RHYMES: &str = " a ac ach ai am an ang anh ao ap at au ay ă ăc ăm ăn ăng ăp ăt âc âm ân âng âp ât âu ây e ec em en eng eo ep et ê êch êm ên ênh êp êt êu \
i ia ich iêc iêm iên iêng iêp iêt iêu im in inh ip it iu o oa oac oach oai oam oan oang oanh oao oap oat oay oăc oăm oăn oăng oăt oc oe oen oeo oet oi om on ong oong oc ooc op ot \
ô ôc ôi ôm ôn ông ôp ôt ơ ơi ơm ơn ơp ơt u ua uân uâng uât uây uc uê uêch uênh ui um un ung uô uôc uôi uôm uôn uông uôt up ut uy uya uych uyên uyêt uynh uyt uyu uơ \
ư ưa ưc ưi ưng ưt ươc ươi ươm ươn ương ươp ươt ươu ưu ưm ưn y yêm yên yêng yêt yêu ";

/// Từ (đã bỏ dấu câu) có đúng cấu trúc một âm tiết tiếng Việt không.
pub fn is_syllable(w: &str) -> bool {
    let low = w.to_lowercase();
    let (mut base, mut tone, mut tones) = (String::new(), 0, 0);
    for c in low.chars() {
        let (b, t) = split_tone(c);
        base.push(b);
        if t > 0 {
            tone = t;
            tones += 1;
        }
    }
    if tones > 1 || base.is_empty() {
        return false;
    }
    INITIALS.iter().any(|ini| {
        let Some(r) = base.strip_prefix(ini) else { return false };
        if r.is_empty() {
            return *ini == "gi" && tones > 0;
        }
        // "ngh", "gh", "k" chỉ đi với e, ê, i, y; "c", "g", "ng" thì ngược lại.
        let front = matches!(r.chars().next(), Some('e' | 'ê' | 'i' | 'y'));
        match *ini {
            "ngh" | "gh" | "k" if !front => return false,
            "c" | "ng" if front => return false,
            "g" if front && !r.starts_with('i') => return false,
            _ => {}
        }
        let stop = r.ends_with('c') || r.ends_with("ch") || r.ends_with('p') || r.ends_with('t');
        RHYMES.contains(&format!(" {r} ")) && (!stop || tone == 2 || tone == 5)
    })
}

/// Bỏ dấu câu ở hai đầu.
pub fn core(w: &str) -> &str {
    w.trim_matches(|c: char| !c.is_alphanumeric())
}

/// Số, phần trăm, mã như "4.10", "0,5%", "2012", "II", "vii".
pub fn is_number(w: &str) -> bool {
    let c = core(w);
    if c.is_empty() {
        return false;
    }
    let digits = c.chars().all(|c| c.is_ascii_digit() || ".,/%:-".contains(c)) && c.starts_with(|c: char| c.is_ascii_digit());
    let up = c.chars().all(|c| "IVXLC".contains(c));
    let lo = c.chars().all(|c| "ivxlc".contains(c));
    digits || up || lo
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_real_syllables() {
        for w in ["nghiên", "cứu", "Trường", "tiểu", "đường", "thuyết", "quy", "trình", "gì", "giữa", "kỹ", "hòa", "khuỷu", "Đề", "yếu", "oanh", "quốc", "nguyễn", "in", "mịn"] {
            assert!(is_syllable(w), "{w}");
        }
    }

    #[test]
    fn rejects_impossible_syllables() {
        for w in ["chat", "nghan", "kóa", "gliclazid", "tueen", "sulfoxit", "ngiên", "dịchh", "hỏà", "cê"] {
            assert!(!is_syllable(w), "{w}");
        }
    }

    #[test]
    fn numbers() {
        for w in ["4.10.", "0,5%", "(2013)", "vii", "II,"] {
            assert!(is_number(w), "{w}");
        }
        assert!(!is_number("m1"));
    }
}
