//! Công thức: mô hình viết bằng LaTeX, app đổi thành chữ thường dễ đọc và thành công thức thật của Word.

#[derive(Clone, Debug, PartialEq)]
enum Node {
    /// Chữ; `true` là chữ đứng (nằm trong \text, tên hàm, số), `false` là biến.
    Text(String, bool),
    /// Phép toán hai ngôi hoặc quan hệ: có khoảng cách hai bên.
    Op(String),
    Row(Vec<Node>),
    Frac(Box<Node>, Box<Node>),
    Script(Box<Node>, Option<Box<Node>>, Option<Box<Node>>),
    Root(Box<Node>),
    /// Tổng, tích, tích phân với cận dưới và cận trên.
    Big(char, Option<Box<Node>>, Option<Box<Node>>),
    Fence(String, Box<Node>, String),
}

/// Ký hiệu đứng giữa hai vế.
const OPS: [(&str, &str); 24] = [
    ("times", "×"), ("cdot", "·"), ("div", "÷"), ("pm", "±"), ("mp", "∓"), ("leq", "≤"), ("le", "≤"), ("geq", "≥"), ("ge", "≥"), ("neq", "≠"), ("ne", "≠"),
    ("approx", "≈"), ("sim", "~"), ("simeq", "≃"), ("equiv", "≡"), ("propto", "∝"), ("to", "→"), ("rightarrow", "→"), ("longrightarrow", "→"), ("leftarrow", "←"),
    ("Rightarrow", "⇒"), ("lt", "<"), ("gt", ">"), ("ast", "*"),
];

const SIGNS: [(&str, &str); 44] = [
    ("alpha", "α"), ("beta", "β"), ("gamma", "γ"), ("delta", "δ"), ("epsilon", "ε"), ("varepsilon", "ε"), ("zeta", "ζ"), ("eta", "η"), ("theta", "θ"), ("lambda", "λ"),
    ("mu", "µ"), ("nu", "ν"), ("xi", "ξ"), ("pi", "π"), ("rho", "ρ"), ("sigma", "σ"), ("tau", "τ"), ("phi", "φ"), ("varphi", "φ"), ("chi", "χ"), ("psi", "ψ"), ("omega", "ω"),
    ("Gamma", "Γ"), ("Delta", "Δ"), ("Theta", "Θ"), ("Lambda", "Λ"), ("Pi", "Π"), ("Sigma", "Σ"), ("Phi", "Φ"), ("Psi", "Ψ"), ("Omega", "Ω"),
    ("infty", "∞"), ("partial", "∂"), ("nabla", "∇"), ("circ", "°"), ("degree", "°"), ("ldots", "..."), ("dots", "..."), ("cdots", "..."), ("prime", "′"), ("angstrom", "Å"), ("ell", "ℓ"), ("bullet", "•"),
    ("textmu", "µ"),
];

const NAMES: [&str; 12] = ["log", "ln", "lg", "exp", "sin", "cos", "tan", "max", "min", "lim", "det", "mod"];

struct Reader<'a> {
    s: &'a [char],
    i: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    /// Tên lệnh sau dấu `\`.
    fn command(&mut self) -> String {
        let from = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.i += 1;
        }
        if self.i == from && self.peek().is_some() {
            self.i += 1;
        }
        self.s[from..self.i].iter().collect()
    }

    /// Nội dung trong `{...}`, chưa dịch; không có ngoặc thì lấy một ký tự.
    fn raw(&mut self) -> String {
        while self.peek() == Some(' ') {
            self.i += 1;
        }
        if self.peek() != Some('{') {
            self.i += 1;
            return self.s.get(self.i - 1).map(|c| c.to_string()).unwrap_or_default();
        }
        let (from, mut deep) = (self.i + 1, 0);
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                '{' => deep += 1,
                '}' => {
                    deep -= 1;
                    if deep == 0 {
                        return self.s[from..self.i - 1].iter().collect();
                    }
                }
                _ => {}
            }
        }
        self.s[from.min(self.s.len())..].iter().collect()
    }

    /// Một nhóm: `{...}`, một lệnh, hoặc một ký tự.
    fn group(&mut self) -> Node {
        while self.peek() == Some(' ') {
            self.i += 1;
        }
        match self.peek() {
            Some('{') => parse(&self.raw()),
            Some(_) => self.atom().unwrap_or(Node::Row(Vec::new())),
            None => Node::Row(Vec::new()),
        }
    }

    /// Dấu ngoặc sau `\left`, `\right`.
    fn bracket(&mut self) -> String {
        match self.peek() {
            Some('\\') => {
                self.i += 1;
                match self.command().as_str() {
                    "{" | "lbrace" => "{",
                    "}" | "rbrace" => "}",
                    "|" => "‖",
                    "langle" => "⟨",
                    "rangle" => "⟩",
                    _ => "|",
                }
                .into()
            }
            Some('.') => {
                self.i += 1;
                String::new()
            }
            Some(c) => {
                self.i += 1;
                c.to_string()
            }
            None => String::new(),
        }
    }

    fn atom(&mut self) -> Option<Node> {
        let c = self.peek()?;
        if c == '{' {
            return Some(parse(&self.raw()));
        }
        self.i += 1;
        Some(match c {
            '\\' => {
                let name = self.command();
                let n = name.as_str();
                if let Some(o) = OPS.iter().find(|o| o.0 == n) {
                    return Some(Node::Op(o.1.into()));
                }
                if let Some(o) = SIGNS.iter().find(|o| o.0 == n) {
                    return Some(Node::Text(o.1.into(), false));
                }
                if NAMES.contains(&n) {
                    return Some(Node::Text(n.into(), true));
                }
                match n {
                    "frac" | "dfrac" | "tfrac" | "cfrac" => {
                        let a = self.group();
                        Node::Frac(a.into(), self.group().into())
                    }
                    "sqrt" => {
                        if self.peek() == Some('[') {
                            while self.peek().is_some_and(|c| c != ']') {
                                self.i += 1;
                            }
                            self.i += 1;
                        }
                        Node::Root(self.group().into())
                    }
                    "sum" => Node::Big('∑', None, None),
                    "prod" => Node::Big('∏', None, None),
                    "int" => Node::Big('∫', None, None),
                    "text" | "textrm" | "mathrm" | "textbf" | "mathbf" | "textit" | "mathit" | "operatorname" | "mbox" | "bf" | "rm" | "boldsymbol" => Node::Text(unescape(&self.raw()), true),
                    "left" => {
                        let l = self.bracket();
                        let mut inner = Vec::new();
                        let mut r = String::new();
                        while self.peek().is_some() {
                            let at = self.i;
                            if self.peek() == Some('\\') {
                                self.i += 1;
                                if self.command() == "right" {
                                    r = self.bracket();
                                    break;
                                }
                                self.i = at;
                            }
                            self.next_into(&mut inner);
                        }
                        Node::Fence(l, Node::Row(inner).into(), r)
                    }
                    "overline" | "bar" | "vec" | "hat" | "underline" | "tilde" | "displaystyle" | "textstyle" => return Some(if n.ends_with("style") { Node::Row(Vec::new()) } else { self.group() }),
                    "begin" | "end" => {
                        self.raw();
                        Node::Row(Vec::new())
                    }
                    "quad" | "qquad" | "," | ";" | ":" | " " | "\\" | "!" => Node::Text(if n == "!" { "" } else { " " }.into(), true),
                    "{" | "}" | "%" | "&" | "$" | "#" | "_" => Node::Text(name, true),
                    "lbrace" => Node::Text("{".into(), true),
                    "rbrace" => Node::Text("}".into(), true),
                    "bigl" | "bigr" | "Bigl" | "Bigr" | "big" | "Big" | "bigg" | "Bigg" | "biggl" | "biggr" | "limits" | "nolimits" | "right" | "middle" => Node::Row(Vec::new()),
                    "mid" | "vert" => Node::Text("|".into(), true),
                    // Lệnh lạ: giữ tên để người dùng còn thấy mà sửa.
                    _ => Node::Text(name, true),
                }
            }
            '=' | '<' | '>' | '≤' | '≥' | '≈' | '×' | '±' | '→' | '+' => Node::Op(c.into()),
            '-' | '−' => Node::Op("-".into()),
            // Trong LaTeX dấu cách không có nghĩa, chỉ `~` và lệnh riêng mới là khoảng trống thật.
            '~' => Node::Text(" ".into(), true),
            '}' | ' ' | '&' | '\n' => Node::Row(Vec::new()),
            c if c.is_ascii_digit() => {
                let from = self.i - 1;
                while self.peek().is_some_and(|c| c.is_ascii_digit() || matches!(c, '.' | ',') && self.s.get(self.i + 1).is_some_and(char::is_ascii_digit)) {
                    self.i += 1;
                }
                Node::Text(self.s[from..self.i].iter().collect(), true)
            }
            c => Node::Text(c.into(), !c.is_alphabetic()),
        })
    }

    fn next_into(&mut self, out: &mut Vec<Node>) {
        match self.peek() {
            Some(c @ ('_' | '^')) => {
                self.i += 1;
                let g = Box::new(self.group());
                // Khoảng trắng trước chỉ số không tính.
                while matches!(out.last(), Some(Node::Text(t, _)) if t == " ") {
                    out.pop();
                }
                match out.last_mut() {
                    Some(Node::Script(_, sub, sup)) | Some(Node::Big(_, sub, sup)) if (if c == '_' { &*sub } else { &*sup }).is_none() => *(if c == '_' { sub } else { sup }) = Some(g),
                    _ => {
                        let base = Box::new(out.pop().unwrap_or(Node::Row(Vec::new())));
                        out.push(if c == '_' { Node::Script(base, Some(g), None) } else { Node::Script(base, None, Some(g)) });
                    }
                }
            }
            Some(_) => out.extend(self.atom().filter(|n| !matches!(n, Node::Row(v) if v.is_empty()))),
            None => {}
        }
    }
}

fn unescape(s: &str) -> String {
    ["%", "&", "_", "#", "$", ","].iter().fold(s.replace("\\ ", " "), |t, c| t.replace(&format!("\\{c}"), if *c == "," { " " } else { c }))
}

fn parse(s: &str) -> Node {
    let ch: Vec<char> = s.chars().collect();
    let mut r = Reader { s: &ch, i: 0 };
    let mut out = Vec::new();
    while r.peek().is_some() {
        r.next_into(&mut out);
    }
    if out.len() == 1 { out.pop().unwrap() } else { Node::Row(out) }
}

const PLAIN: &str = "0123456789+-=()aehijklmnoprstuvx";
const DOWN: &str = "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₐₑₕᵢⱼₖₗₘₙₒₚᵣₛₜᵤᵥₓ";
const UP: &str = "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ᵃᵉʰⁱʲᵏˡᵐⁿᵒᵖʳˢᵗᵘᵛˣ";

/// Chữ số trên hoặc dưới dòng; chữ cái nào không có dạng nhỏ thì giữ nguyên.
pub fn small(c: char, up: bool) -> char {
    PLAIN.chars().take(12).position(|f| f == c).and_then(|i| (if up { UP } else { DOWN }).chars().nth(i)).unwrap_or(c)
}

/// Cả cụm về chỉ số nhỏ, hoặc `None` nếu có chữ không có dạng nhỏ.
fn script(s: &str, up: bool) -> Option<String> {
    let t: String = s.chars().filter(|c| *c != ' ').collect();
    let marks = if up { UP } else { DOWN };
    // Số thập phân kiểu Việt: "F₀,₀₅".
    t.chars().map(|c| if matches!(c, ',' | '.') && !up { Some(c) } else { PLAIN.chars().position(|f| f == c).and_then(|i| marks.chars().nth(i)) }).collect()
}

/// Có phép toán ở ngoài cùng, nên khi đứng trong phân số thì cần ngoặc.
fn loose(n: &Node) -> bool {
    match n {
        Node::Row(v) => v.iter().any(|n| matches!(n, Node::Op(_) | Node::Frac(..)) || matches!(n, Node::Text(t, _) if t.contains(' '))),
        Node::Text(t, _) => t.trim().contains(' '),
        Node::Frac(..) => true,
        _ => false,
    }
}

fn plain(n: &Node, out: &mut String) {
    match n {
        Node::Text(t, _) => {
            // "10 µg/ml": số rồi tới đơn vị.
            if t == "µ" && out.ends_with(|c: char| c.is_ascii_digit()) {
                out.push(' ');
            }
            out.push_str(t);
        }
        Node::Op(o) => {
            // Dấu trừ, dấu cộng đứng đầu hoặc sau một dấu khác là dấu của số.
            let sign = matches!(o.as_str(), "-" | "+" | "±") && out.trim_end().chars().last().is_none_or(|c| "(=<>≤≥≈×·+-±/[{|".contains(c));
            if sign {
                out.push_str(o);
            } else {
                if !out.ends_with(' ') && !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(o);
                out.push(' ');
            }
        }
        Node::Row(v) => v.iter().for_each(|n| plain(n, out)),
        Node::Frac(a, b) => {
            for (k, part) in [a, b].into_iter().enumerate() {
                if k == 1 {
                    out.push('/');
                }
                let t = line(part);
                if loose(part) || k == 1 && t.chars().count() > 1 && t.contains(['×', '·', '/']) {
                    out.push_str(&format!("({t})"));
                } else {
                    out.push_str(&t);
                }
            }
        }
        Node::Script(b, sub, sup) => {
            plain(b, out);
            for (s, up) in [(sub, false), (sup, true)] {
                let Some(s) = s else { continue };
                let t = line(s);
                match script(&t, up) {
                    Some(s) => out.push_str(&s),
                    // "20°C" viết bằng LaTeX là 20^{\circ}C.
                    None if t == "°" || t == "′" || t == "*" => out.push_str(&t),
                    None if t.chars().count() == 1 => out.push_str(&format!("{}{t}", if up { '^' } else { '_' })),
                    None => out.push_str(&format!("{}({t})", if up { '^' } else { '_' })),
                }
            }
        }
        Node::Root(b) => {
            let t = line(b);
            out.push_str(&if t.chars().count() > 1 { format!("√({t})") } else { format!("√{t}") });
        }
        Node::Big(c, sub, sup) => {
            out.push(*c);
            let (a, b) = (sub.as_ref().map(|n| line(n)), sup.as_ref().map(|n| line(n)));
            match (a, b) {
                (Some(a), Some(b)) => out.push_str(&format!("({a} → {b}) ")),
                (Some(a), None) | (None, Some(a)) => out.push_str(&format!("({a}) ")),
                _ => {}
            }
        }
        Node::Fence(l, b, r) => {
            out.push_str(l);
            out.push_str(&line(b));
            out.push_str(r);
        }
    }
}

fn line(n: &Node) -> String {
    let mut s = String::new();
    plain(n, &mut s);
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Công thức viết trên một dòng: "f₂ = 50 × log{...}".
pub fn text(latex: &str) -> String {
    line(&parse(latex.trim()))
}

/// Có phân số, căn, tổng... nên viết trên một dòng thì khó đọc: xuất ra Word nên là công thức thật.
pub fn is_tall(latex: &str) -> bool {
    fn tall(n: &Node) -> bool {
        match n {
            Node::Frac(..) | Node::Root(_) | Node::Big(..) => true,
            Node::Row(v) => v.iter().any(tall),
            Node::Script(b, x, y) => tall(b) || [x, y].into_iter().flatten().any(|n| tall(n)),
            Node::Fence(_, b, _) => tall(b),
            _ => false,
        }
    }
    tall(&parse(latex))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn xml(n: &Node, out: &mut String) {
    let part = |tag: &str, n: &Node| {
        let mut s = String::new();
        xml(n, &mut s);
        format!("<m:{tag}>{s}</m:{tag}>")
    };
    match n {
        Node::Text(t, up) if !t.is_empty() => out.push_str(&format!(
            "<m:r>{}<w:rPr><w:rFonts w:ascii=\"Cambria Math\" w:hAnsi=\"Cambria Math\"/></w:rPr><m:t xml:space=\"preserve\">{}</m:t></m:r>",
            if *up { "<m:rPr><m:sty m:val=\"p\"/></m:rPr>" } else { "" },
            esc(t)
        )),
        Node::Text(..) => {}
        Node::Op(o) => xml(&Node::Text(o.clone(), true), out),
        Node::Row(v) => {
            let mut i = 0;
            while i < v.len() {
                // Biểu thức sau dấu tổng nằm trong phần thân của nó.
                if let Node::Big(c, sub, sup) = &v[i] {
                    let body: String = v[i + 1..].iter().take(1).map(|n| { let mut s = String::new(); xml(n, &mut s); s }).collect();
                    out.push_str(&big(*c, sub, sup, &body));
                    i += 2;
                } else {
                    xml(&v[i], out);
                    i += 1;
                }
            }
        }
        Node::Frac(a, b) => out.push_str(&format!("<m:f>{}{}</m:f>", part("num", a), part("den", b))),
        Node::Script(b, sub, sup) => out.push_str(&match (sub, sup) {
            (Some(x), Some(y)) => format!("<m:sSubSup>{}{}{}</m:sSubSup>", part("e", b), part("sub", x), part("sup", y)),
            (Some(x), None) => format!("<m:sSub>{}{}</m:sSub>", part("e", b), part("sub", x)),
            (None, Some(y)) => format!("<m:sSup>{}{}</m:sSup>", part("e", b), part("sup", y)),
            _ => part("e", b),
        }),
        Node::Root(b) => out.push_str(&format!("<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/>{}</m:rad>", part("e", b))),
        Node::Big(c, sub, sup) => out.push_str(&big(*c, sub, sup, "")),
        Node::Fence(l, b, r) => out.push_str(&format!("<m:d><m:dPr><m:begChr m:val=\"{}\"/><m:endChr m:val=\"{}\"/></m:dPr>{}</m:d>", esc(l), esc(r), part("e", b))),
    }
}

fn big(c: char, sub: &Option<Box<Node>>, sup: &Option<Box<Node>>, body: &str) -> String {
    let side = |tag: &str, n: &Option<Box<Node>>| {
        let mut s = String::new();
        if let Some(n) = n {
            xml(n, &mut s);
        }
        format!("<m:{tag}>{s}</m:{tag}>")
    };
    let hide = |tag: &str, n: &Option<Box<Node>>| if n.is_none() { format!("<m:{tag} m:val=\"1\"/>") } else { String::new() };
    format!(
        "<m:nary><m:naryPr><m:chr m:val=\"{c}\"/><m:limLoc m:val=\"undOvr\"/>{}{}</m:naryPr>{}{}<m:e>{body}</m:e></m:nary>",
        hide("subHide", sub),
        hide("supHide", sup),
        side("sub", sub),
        side("sup", sup)
    )
}

/// Công thức thật của Word.
pub fn word(latex: &str) -> String {
    let mut s = String::new();
    xml(&parse(latex.trim()), &mut s);
    format!("<m:oMath>{s}</m:oMath>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_formulas_read_like_text() {
        for (a, b) in [
            ("f_2", "f₂"),
            ("10^{-3}", "10⁻³"),
            ("F_{0,05}", "F₀,₀₅"),
            ("\\approx 0,002", "≈ 0,002"),
            ("t_0 = 3,6463 > t_{0,05}", "t₀ = 3,6463 > t₀,₀₅"),
            ("37 \\pm 0,5^\\circ C", "37 ± 0,5°C"),
            ("1708 \\pm 1 \\text{ cm}^{-1}", "1708 ± 1 cm⁻¹"),
            ("X_a\\%", "Xₐ%"),
            ("R^2 = 1", "R² = 1"),
            ("y=-0,0112+x", "y = -0,0112 + x"),
            ("C_T", "C_T"),
            ("5 - 10 \\mu g/ml", "5 - 10 µg/ml"),
        ] {
            assert_eq!(text(a), b, "{a}");
        }
    }

    #[test]
    fn tall_formulas_become_one_line() {
        assert_eq!(
            text("\\text{Độ tan} = \\frac{\\text{Nồng độ dung dịch đo} \\times \\text{Hệ số pha loãng}}{1000} = 0,030 \\text{ mg/ml}"),
            "Độ tan = (Nồng độ dung dịch đo × Hệ số pha loãng)/1000 = 0,030 mg/ml"
        );
        assert_eq!(text("\\frac{dC}{dt} = \\frac{DS}{h}(C_s - C_t)"), "dC/dt = DS/h(Cₛ - Cₜ)");
        assert_eq!(text("X_a\\% = \\frac{1}{M \\times 10} \\times (900 C_n + 2 \\sum_{1}^{n-1} C_i) \\times \\frac{a}{b}"), "Xₐ% = 1/(M × 10) × (900Cₙ + 2∑(1 → n - 1) Cᵢ) × a/b");
        assert_eq!(text("\\sqrt{x+1}"), "√(x + 1)");
        assert_eq!(text("50 \\times \\log\\left\\{ \\left[ 1 + \\frac{1}{n} \\right]^{-0,5} \\times 100 \\right\\}"), "50 × log{[1 + 1/n]^(-0,5) × 100}");
    }

    #[test]
    fn word_gets_a_real_equation() {
        let x = word("\\frac{a}{b_1} < \\sum_{i=1}^{n} x_i");
        assert!(x.starts_with("<m:oMath><m:f><m:num>") && x.contains("<m:nary>") && x.contains("&lt;"));
        // Mọi thẻ mở đều được đóng.
        let (mut open, mut rest) = (Vec::new(), x.as_str());
        while let Some(i) = rest.find('<') {
            let end = rest[i..].find('>').unwrap() + i;
            let tag = &rest[i + 1..end];
            if let Some(t) = tag.strip_prefix('/') {
                assert_eq!(open.pop(), Some(t));
            } else if !tag.ends_with('/') {
                open.push(tag.split(' ').next().unwrap());
            }
            rest = &rest[end + 1..];
        }
        assert!(open.is_empty());
        assert!(is_tall("\\frac{a}{b}") && !is_tall("R^2 = 1"));
    }

    #[test]
    fn broken_latex_never_panics() {
        for s in ["", "\\", "\\frac", "\\frac{a", "x_", "^", "\\left(", "\\left\\{ a", "}{", "\\sqrt[3]{x}", "\\foo{bar}", "a_b_c^d^e", "\\text{Độ"] {
            let _ = (text(s), word(s), is_tall(s));
        }
    }
}
