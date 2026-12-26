#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Giao diện cửa sổ.
use eframe::egui::{self, Align as UiAlign, Color32, FontId, RichText, Sense, TextureHandle, Vec2};
use quetchu::export::{self, Format, Options};
use quetchu::grouping::{self, Analysis, Page, Sup, Why};
use quetchu::layout::{Align, Body, Doubts, Para, Spot, Table};
use quetchu::ocr::Engine;
use quetchu::photo::{self, Photo};
use quetchu::pipeline::{self, Lang, PageOut, Settings};
use quetchu::{chandra, fonts, store};
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, mpsc};

const ACCENT: Color32 = Color32::from_rgb(15, 118, 110);
const SURE_BAD: Color32 = Color32::from_rgb(255, 224, 102);

fn main() -> eframe::Result {
    let opt = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Quét Chữ")
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([980.0, 600.0])
            .with_app_id("quetchu")
            .with_icon(icon())
            .with_drag_and_drop(true),
        ..Default::default()
    };
    // Đường dẫn kéo thả lên biểu tượng app, hoặc gõ sau tên lệnh.
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    eframe::run_native("quetchu", opt, Box::new(|cc| Ok(Box::new(App::new(cc, args)))))
}

const LOGO: &[u8] = include_bytes!("../assets/logo.png");

fn icon() -> egui::IconData {
    // macOS lấy biểu tượng từ gói .app, bản đó có viền trống đúng kiểu của Mac.
    if cfg!(target_os = "macos") {
        return egui::IconData::default();
    }
    eframe::icon_data::from_png_bytes(LOGO).unwrap_or_default()
}

/// Mở thư mục chứa file và chọn sẵn file đó.
fn reveal(path: &Path) {
    let mut c = if cfg!(windows) {
        let mut c = Command::new("explorer");
        c.arg("/select,").arg(path);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg("-R").arg(path);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(path.parent().unwrap_or(path));
        c
    };
    let _ = c.spawn();
}

enum Msg {
    Loaded(Vec<Photo>, Analysis, Vec<String>),
    Read(anyhow::Result<Vec<PageOut>>, Vec<Page>),
    Fetched(anyhow::Result<()>),
}

/// Mô hình còn thiếu và những gì cần nói với người dùng trước khi tải.
struct Need {
    size: u64,
    place: String,
    /// Máy này có chạy được mô hình không; `None` là đang kiểm tra.
    fit: Arc<Mutex<Option<Result<(), String>>>>,
    open: bool,
}

struct Job {
    rx: mpsc::Receiver<Msg>,
    status: Arc<Mutex<(String, f32)>>,
    cancel: Arc<AtomicBool>,
    can_cancel: bool,
}

enum Act {
    Promote(usize, usize),
    Move { photo: usize, to: usize },
    NewPage(usize),
    Remove(usize),
    Shift(usize, i32),
}

struct App {
    photos: Vec<Photo>,
    analysis: Option<Analysis>,
    pages: Vec<Page>,
    results: Vec<PageOut>,
    /// Kết quả đọc không còn ứng với cách gom ảnh hiện tại.
    stale: bool,
    thumbs: HashMap<usize, TextureHandle>,
    preview: Option<((usize, bool, u64), TextureHandle)>,
    run_id: u64,
    sel: usize,
    show_original: bool,
    zoom: f32,
    para: Option<usize>,
    jump: bool,
    set: Settings,
    opt: Options,
    job: Option<Job>,
    note: Option<(String, bool)>,
    find: Option<(String, String)>,
    need: Option<Need>,
    /// Máy có card đồ họa đủ mạnh không; `None` là đang xem.
    card: Arc<Mutex<Option<bool>>>,
    /// Lần đọc vừa rồi card không chạy nổi mô hình.
    stuck: bool,
    logo: Option<TextureHandle>,
    /// Hình minh hoạ của trang đang sửa: (lần đọc, trang, đoạn).
    figures: HashMap<(u64, usize, usize), TextureHandle>,
    /// Đã xem cửa sổ có vừa màn hình chưa.
    fitted: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, args: Vec<PathBuf>) -> App {
        set_fonts(&cc.egui_ctx);
        cc.egui_ctx.all_styles_mut(|s| {
            s.spacing.item_spacing = egui::vec2(8.0, 6.0);
            s.spacing.button_padding = egui::vec2(10.0, 5.0);
            s.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.35);
            s.visuals.hyperlink_color = ACCENT;
        });
        let mut a = App {
            photos: Vec::new(),
            analysis: None,
            pages: Vec::new(),
            results: Vec::new(),
            stale: false,
            thumbs: HashMap::new(),
            preview: None,
            run_id: 0,
            sel: 0,
            show_original: false,
            zoom: 1.0,
            para: None,
            jump: false,
            set: Settings { lang: Lang::VieEng, keep_lines: false, cpu: false },
            opt: Options { mark: true, page_breaks: true },
            job: None,
            note: None,
            find: None,
            need: None,
            card: card(&cc.egui_ctx),
            stuck: false,
            logo: None,
            figures: HashMap::new(),
            fitted: false,
        };
        a.need = need(&cc.egui_ctx);
        if !args.is_empty() {
            a.add(args, &cc.egui_ctx);
        }
        a
    }

    fn start(&mut self, ctx: &egui::Context, first: &str, can_cancel: bool, work: impl FnOnce(&AtomicBool, &(dyn Fn(&str, f32) + Sync)) -> Msg + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new((first.to_string(), 0.0)));
        let cancel = Arc::new(AtomicBool::new(false));
        let (st, cn, cx) = (status.clone(), cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            let msg = work(&cn, &|s, f| {
                *st.lock().unwrap() = (s.to_string(), f);
                cx.request_repaint();
            });
            let _ = tx.send(msg);
            cx.request_repaint();
        });
        self.note = None;
        self.job = Some(Job { rx, status, cancel, can_cancel });
    }

    /// Nạp thêm ảnh rồi gom lại toàn bộ theo trang.
    fn add(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        if self.job.is_some() {
            self.note = Some(("Đang xử lý, hãy đợi xong rồi thêm ảnh".into(), true));
            return;
        }
        let new: Vec<PathBuf> = photo::expand(&paths).into_iter().filter(|p| !self.photos.iter().any(|q| q.path == *p)).collect();
        if new.is_empty() {
            self.note = Some(("Không có ảnh mới nào (nhận JPG, PNG, BMP, WEBP, TIFF)".into(), true));
            return;
        }
        self.regroup(new, ctx);
    }

    fn regroup(&mut self, new: Vec<PathBuf>, ctx: &egui::Context) {
        let mut photos = self.photos.clone();
        self.start(ctx, "Mở ảnh", false, move |_, progress| {
            let mut bad = Vec::new();
            for r in new.par_iter().map(|p| photo::load(p)).collect::<Vec<_>>() {
                match r {
                    Ok(p) => photos.push(p),
                    Err(e) => bad.push(format!("{e:#}")),
                }
            }
            photo::sort_by_capture(&mut photos);
            let a = grouping::analyze(&photos, progress);
            Msg::Loaded(photos, a, bad)
        });
    }

    fn read(&mut self, ctx: &egui::Context) {
        let Some(a) = &self.analysis else { return };
        let engine = match Engine::locate() {
            Ok(e) => e,
            Err(e) => {
                self.note = Some((format!("{e:#}"), true));
                return;
            }
        };
        let (photos, mut pages, set) = (self.photos.clone(), self.pages.clone(), self.set);
        let a = Analysis { pages: Vec::new(), links: Vec::new(), overlays: a.overlays.clone() };
        self.start(ctx, "Ghép và nắn trang", true, move |cancel, progress| {
            grouping::settle(&photos, &mut pages, &a.overlays);
            let r = pipeline::run(&photos, &a, &pages, &engine, set, cancel, progress);
            Msg::Read(r, pages)
        });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(j) = &self.job else { return };
        let msg = match j.rx.try_recv() {
            Ok(m) => m,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.job = None;
                self.note = Some(("Có lỗi bất ngờ khi xử lý. Hãy thử lại với ít ảnh hơn.".into(), true));
                return;
            }
        };
        self.job = None;
        match msg {
            Msg::Loaded(photos, a, bad) => {
                self.photos = photos;
                self.pages = a.pages.clone();
                self.analysis = Some(a);
                self.thumbs.clear();
                self.results.clear();
                self.stale = false;
                self.sel = 0;
                self.para = None;
                self.run_id += 1;
                let guess = self.pages.iter().flat_map(|p| &p.sups).filter(|s| s.why == Why::Guessed).count();
                let sups: usize = self.pages.iter().map(|p| p.sups.len()).sum();
                let mut t = format!("{} trang, {sups} hình sup.", self.pages.len());
                if guess > 0 {
                    t += &format!(" {guess} hình sup chỉ đoán theo thứ tự chụp, hãy xem lại (viền cam).");
                }
                if !bad.is_empty() {
                    t += &format!(" Bỏ qua {} ảnh lỗi: {}", bad.len(), bad.join("; "));
                }
                self.note = Some((t, guess > 0 || !bad.is_empty()));
            }
            Msg::Read(Ok(r), pages) => {
                self.stuck = r.iter().any(|p| p.warnings.iter().any(|w| w.contains(pipeline::TRY_CPU)));
                self.results = r;
                self.pages = pages;
                self.stale = false;
                self.para = None;
                self.run_id += 1;
                let n: usize = (0..self.results.len()).map(|i| self.doubts(i)).sum();
                let gaps = pipeline::gaps(&self.results);
                let mut t = format!("Đọc xong {} trang. {n} từ được tô vàng, nên xem lại trước khi xuất.", self.results.len());
                if !gaps.is_empty() {
                    t += &format!(" {}.", gaps.join(". "));
                }
                self.note = Some((t, !gaps.is_empty()));
            }
            Msg::Read(Err(e), _) => self.note = Some((format!("{e:#}"), true)),
            Msg::Fetched(r) => {
                self.need = need(ctx);
                self.note = Some(match r {
                    Ok(()) => ("Đã tải xong mô hình. Từ giờ app đọc được mà không cần mạng.".into(), false),
                    Err(e) => {
                        self.need.iter_mut().for_each(|n| n.open = false);
                        (format!("{e:#}"), true)
                    }
                });
            }
        }
    }

    /// Số từ nghi sai còn lại trong trang; sửa hoặc xoá từ đó thì số giảm.
    fn doubts(&self, page: usize) -> usize {
        self.results.get(page).map_or(0, |r| r.paras.iter().map(unsure).sum())
    }

    fn apply(&mut self, act: Act, ctx: &egui::Context) {
        self.stale = !self.results.is_empty();
        match act {
            Act::Promote(pg, ph) => self.pages[pg].promote(ph),
            Act::Move { photo, to } => {
                let target = self.pages[to].main;
                self.detach(photo);
                if let Some(p) = self.pages.iter_mut().find(|p| p.main == target) {
                    p.sups.push(Sup { photo, to_main: None, why: Why::Manual });
                    p.sups.sort_by_key(|s| s.photo);
                }
            }
            Act::NewPage(photo) => {
                self.detach(photo);
                let at = self.pages.iter().position(|p| p.main > photo).unwrap_or(self.pages.len());
                self.pages.insert(at, Page { main: photo, sups: Vec::new() });
            }
            Act::Shift(pg, d) => {
                let to = (pg as i32 + d).clamp(0, self.pages.len() as i32 - 1) as usize;
                self.pages.swap(pg, to);
                if self.results.len() == self.pages.len() {
                    self.results.swap(pg, to);
                    self.stale = false;
                }
                self.sel = to;
                self.run_id += 1;
            }
            Act::Remove(photo) => {
                self.photos.remove(photo);
                self.results.clear();
                self.stale = false;
                if self.photos.is_empty() {
                    self.pages.clear();
                    self.analysis = None;
                    self.thumbs.clear();
                    self.run_id += 1;
                } else {
                    self.regroup(Vec::new(), ctx);
                }
            }
        }
        self.sel = self.sel.min(self.pages.len().saturating_sub(1));
    }

    fn detach(&mut self, photo: usize) {
        for p in &mut self.pages {
            p.sups.retain(|s| s.photo != photo);
        }
        if let Some(k) = self.pages.iter().position(|p| p.main == photo) {
            match self.pages[k].sups.first().map(|s| s.photo) {
                Some(next) => {
                    self.pages[k].promote(next);
                    self.pages[k].sups.retain(|s| s.photo != photo);
                }
                None => {
                    self.pages.remove(k);
                }
            }
        }
    }

    fn thumb(&mut self, i: usize, ctx: &egui::Context) -> (egui::TextureId, Vec2) {
        let t = self.thumbs.entry(i).or_insert_with(|| {
            let im = &self.photos[i].thumb;
            let c = egui::ColorImage::from_rgb([im.width() as usize, im.height() as usize], im.as_raw());
            ctx.load_texture(format!("thumb{i}"), c, egui::TextureOptions::LINEAR)
        });
        (t.id(), t.resolution_vec2())
    }

    fn save(&mut self, fmt: Format, google: bool, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Lưu kết quả")
            .set_file_name(format!("ket-qua.{}", fmt.ext()))
            .add_filter(fmt.ext().to_uppercase(), &[fmt.ext()])
            .save_file()
        else {
            return;
        };
        match export::save(&path, fmt, &self.results, self.opt) {
            Ok(()) if google => {
                reveal(&path);
                ctx.open_url(egui::OpenUrl::new_tab("https://drive.google.com/drive/my-drive"));
                self.note = Some(("Kéo file vừa lưu vào Google Drive, rồi bấm đúp để mở bằng Google Tài liệu.".into(), false));
            }
            Ok(()) => self.note = Some((format!("Đã lưu {}", path.display()), false)),
            Err(e) => self.note = Some((format!("{e:#}"), true)),
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let busy = self.job.is_some();
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!busy, |ui| {
                if ui.button("Thêm ảnh").clicked() {
                    if let Some(f) = rfd::FileDialog::new().add_filter("Ảnh", &["jpg", "jpeg", "png", "bmp", "webp", "tif", "tiff"]).pick_files() {
                        self.add(f, &ctx);
                    }
                }
                if ui.button("Thêm thư mục").clicked() {
                    if let Some(f) = rfd::FileDialog::new().pick_folder() {
                        self.add(vec![f], &ctx);
                    }
                }
                ui.separator();
                let label = ui.label("Ngôn ngữ").id;
                egui::ComboBox::from_id_salt("lang")
                    .selected_text(match self.set.lang {
                        Lang::Vie => "Tiếng Việt",
                        Lang::VieEng => "Việt + Anh",
                        Lang::Eng => "Tiếng Anh",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.set.lang, Lang::VieEng, "Việt + Anh");
                        ui.selectable_value(&mut self.set.lang, Lang::Vie, "Tiếng Việt");
                        ui.selectable_value(&mut self.set.lang, Lang::Eng, "Tiếng Anh");
                    })
                    .response
                    .labelled_by(label);
                ui.checkbox(&mut self.set.keep_lines, "Giữ chỗ xuống dòng").on_hover_text("Tắt (nên dùng): nối các dòng thành đoạn văn liền mạch.\nBật: ngắt đúng từng dòng như trên giấy, nên câu trong Word sẽ bị gãy giữa chừng.");
                ui.separator();
                let go = egui::Button::new(RichText::new("Đọc chữ").color(Color32::WHITE).strong()).fill(ACCENT);
                if ui.add_enabled(!self.pages.is_empty(), go).clicked() {
                    self.read(&ctx);
                }
                if self.offers_cpu() {
                    ui.checkbox(&mut self.set.cpu, "Đọc bằng CPU (chậm)").on_hover_text("Bật khi máy không có card đồ họa đủ mạnh, hoặc card đang bận việc khác.\nKết quả tốt như dùng card, nhưng mỗi trang mất vài phút, máy yếu có khi hơn 10 phút.\nCần khoảng 8 GB RAM còn trống.");
                }
                if let Some(n) = &mut self.need {
                    if ui.button("Tải mô hình").on_hover_text("Chưa có mô hình đọc chữ nên app chỉ dùng bộ đọc phụ, sai nhiều hơn hẳn").clicked() {
                        n.open = true;
                    }
                }
                ui.add_enabled_ui(!self.results.is_empty(), |ui| {
                    ui.menu_button("Xuất file", |ui| {
                        for (name, f, g) in [("Word (.docx)", Format::Docx, false), ("PDF (.pdf)", Format::Pdf, false), ("Văn bản (.txt)", Format::Txt, false), ("Google Tài liệu...", Format::Docx, true)] {
                            if ui.button(name).clicked() {
                                ui.close();
                                self.save(f, g, &ctx);
                            }
                        }
                        ui.separator();
                        ui.checkbox(&mut self.opt.mark, "Tô vàng từ nên xem lại");
                        ui.checkbox(&mut self.opt.page_breaks, "Mỗi trang giấy sang trang mới");
                    });
                    if ui.button("Tìm và thay").clicked() {
                        self.find = if self.find.is_some() { None } else { Some(Default::default()) };
                    }
                });
            });
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(j) = &self.job {
                let (s, f) = j.status.lock().unwrap().clone();
                ui.add(egui::ProgressBar::new(f).desired_width(260.0).fill(ACCENT).show_percentage());
                ui.label(s);
                if j.can_cancel && ui.button("Dừng").clicked() {
                    j.cancel.store(true, Relaxed);
                }
            } else if let Some((t, warn)) = &self.note {
                let c = if *warn { ui.visuals().warn_fg_color } else { ui.visuals().text_color() };
                ui.colored_label(c, t);
            } else {
                ui.weak("Mọi việc chạy trên máy này. Ảnh và chữ không được gửi đi đâu.");
            }
            if self.stale && self.job.is_none() {
                ui.colored_label(ui.visuals().warn_fg_color, "Cách gom ảnh đã đổi, bấm Đọc chữ để cập nhật.");
            }
        });
    }

    fn page_list(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let busy = self.job.is_some();
        let mut act = None;
        let mut open = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for k in 0..self.pages.len() {
                let page = self.pages[k].clone();
                let chosen = k == self.sel;
                let frame = egui::Frame::new()
                    .inner_margin(8.0)
                    .corner_radius(6.0)
                    .fill(if chosen { ACCENT.gamma_multiply(0.14) } else { Color32::TRANSPARENT });
                frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if ui.add(egui::Label::new(RichText::new(format!("Trang {}", k + 1)).strong()).sense(Sense::click())).clicked() {
                            open = Some(k);
                        }
                        if let Some(n) = self.results.get(k).and_then(|r| r.number.as_ref()).filter(|_| !self.stale) {
                            ui.weak(format!("số in {n}"));
                        }
                        let n = self.doubts(k);
                        if n > 0 {
                            ui.weak(format!("{n} từ cần xem"));
                        }
                    });
                    ui.horizontal_top(|ui| {
                        let mut photo = |ui: &mut egui::Ui, i: usize, h: f32, sup: Option<&Sup>| {
                            let (id, sz) = self.thumb(i, &ctx);
                            let r = ui.add(egui::Image::new((id, sz * (h / sz.y))).alt_text(self.photos[i].name.clone()).corner_radius(3.0).sense(Sense::click()));
                            if sup.is_some_and(|s| s.why == Why::Guessed || (s.why == Why::Manual && s.to_main.is_none())) {
                                ui.painter().rect_stroke(r.rect, 3.0, egui::Stroke::new(2.0, Color32::from_rgb(230, 126, 34)), egui::StrokeKind::Inside);
                            }
                            let how = match sup.map(|s| s.why) {
                                None => "Ảnh trang chính".to_string(),
                                Some(Why::Matched(n)) => format!("Hình sup, khớp {n} điểm"),
                                Some(Why::Zoomed(n)) => format!("Mảnh phóng to của ảnh trang chính, khớp {n} điểm"),
                                Some(Why::Guessed) => "Hình sup, chỉ đoán theo thứ tự chụp".into(),
                                Some(Why::Manual) => "Hình sup, bạn tự gán".into(),
                            };
                            let r = r.on_hover_text(format!("{}\n{how}\nBấm chuột phải để sửa", self.photos[i].name));
                            if r.clicked() {
                                open = Some(k);
                            }
                            r.context_menu(|ui| {
                                if busy {
                                    ui.weak("Đang xử lý, hãy đợi xong");
                                    return;
                                }
                                if sup.is_some() && ui.button("Đặt làm ảnh chính của trang này").clicked() {
                                    act = Some(Act::Promote(k, i));
                                    ui.close();
                                }
                                if (sup.is_some() || !page.sups.is_empty()) && ui.button("Tách thành trang riêng").clicked() {
                                    act = Some(Act::NewPage(i));
                                    ui.close();
                                }
                                if self.pages.len() > 1 {
                                    ui.menu_button("Là hình sup của...", |ui| {
                                        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                            for to in (0..self.pages.len()).filter(|t| *t != k) {
                                                if ui.button(format!("Trang {}", to + 1)).clicked() {
                                                    act = Some(Act::Move { photo: i, to });
                                                    ui.close();
                                                }
                                            }
                                        });
                                    });
                                }
                                if sup.is_none() {
                                    if k > 0 && ui.button("Đưa trang lên trước").clicked() {
                                        act = Some(Act::Shift(k, -1));
                                        ui.close();
                                    }
                                    if k + 1 < self.pages.len() && ui.button("Đưa trang ra sau").clicked() {
                                        act = Some(Act::Shift(k, 1));
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                if ui.button("Bỏ ảnh này").clicked() {
                                    act = Some(Act::Remove(i));
                                    ui.close();
                                }
                            });
                        };
                        photo(ui, page.main, 130.0, None);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                            for s in &page.sups {
                                photo(ui, s.photo, 62.0, Some(s));
                            }
                            if page.sups.is_empty() {
                                ui.weak("Không có hình sup");
                            }
                        });
                    });
                });
            }
        });
        if let Some(k) = open {
            self.sel = k;
            self.para = None;
        }
        if let Some(a) = act {
            self.apply(a, &ctx);
        }
    }

    fn viewer(&mut self, ui: &mut egui::Ui) {
        let has = self.results.get(self.sel).is_some() && !self.stale;
        let original = self.show_original || !has;
        ui.horizontal(|ui| {
            ui.add_enabled_ui(has, |ui| {
                ui.selectable_value(&mut self.show_original, false, "Trang đã nắn phẳng");
                ui.selectable_value(&mut self.show_original, true, "Ảnh gốc");
            });
            ui.separator();
            let label = ui.label("Phóng to").id;
            ui.add(egui::Slider::new(&mut self.zoom, 0.4..=3.0).show_value(false)).labelled_by(label);
        });
        let Some(page) = self.pages.get(self.sel) else { return };
        let key = (if original { page.main } else { self.sel }, original, self.run_id);
        if self.preview.as_ref().is_none_or(|p| p.0 != key) {
            let img = if original {
                let r = &self.photos[page.main].rgb().unwrap_or_else(|_| self.photos[page.main].thumb.clone());
                let f = (2200.0 / r.width().max(r.height()) as f32).min(1.0);
                let im = if f < 1.0 { image::imageops::thumbnail(&**r, (r.width() as f32 * f) as u32, (r.height() as f32 * f) as u32) } else { (**r).clone() };
                egui::ColorImage::from_rgb([im.width() as usize, im.height() as usize], im.as_raw())
            } else {
                let r = &self.results[self.sel].preview;
                egui::ColorImage::from_gray([r.width() as usize, r.height() as usize], r.as_raw())
            };
            self.preview = Some((key, ui.ctx().load_texture("preview", img, egui::TextureOptions::LINEAR)));
        }
        let Some((_, tex)) = &self.preview else { return };
        let (id, sz) = (tex.id(), tex.resolution_vec2());
        egui::ScrollArea::both().id_salt(("view", self.sel, original)).auto_shrink([false, false]).show(ui, |ui| {
            let w = (ui.available_width() - 12.0) * self.zoom;
            let r = ui.add(egui::Image::new((id, sz * (w / sz.x))).alt_text("Ảnh trang đang xem"));
            if let (false, Some(p)) = (original, self.para.and_then(|i| self.results[self.sel].paras.get(i))) {
                // Tô sáng đúng đoạn đang sửa để đối chiếu.
                let y = |f: f32| r.rect.top() + f * r.rect.height();
                let rect = egui::Rect::from_min_max(egui::pos2(r.rect.left(), y(p.span.0) - 4.0), egui::pos2(r.rect.right(), y(p.span.1) + 4.0));
                ui.painter().rect_filled(rect, 3.0, ACCENT.gamma_multiply(0.16));
                if self.jump {
                    ui.scroll_to_rect(rect, Some(UiAlign::Center));
                    self.jump = false;
                }
            }
        });
    }

    fn editor(&mut self, ui: &mut egui::Ui) {
        let sel = self.sel;
        if self.results.get(sel).is_none() {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Chưa có chữ").strong());
                ui.weak("Xem lại cách gom ảnh ở cột trái, rồi bấm Đọc chữ.");
            });
            return;
        }
        let left = self.doubts(sel);
        let page = &mut self.results[sel];
        let n = page.paras.len();
        let mut focus_to = None;
        ui.horizontal_wrapped(|ui| {
            let cur = self.para.filter(|i| *i < n);
            ui.add_enabled_ui(cur.is_some(), |ui| {
                let i = cur.unwrap_or(0);
                let plain = |p: Option<&Para>| p.is_some_and(|p| matches!(p.body, Body::Text));
                if plain(page.paras.get(i)) {
                    let p = &mut page.paras[i];
                    ui.selectable_value(&mut p.align, Align::Left, "Trái");
                    ui.selectable_value(&mut p.align, Align::Center, "Giữa");
                    ui.selectable_value(&mut p.align, Align::Right, "Phải");
                    ui.toggle_value(&mut p.bold, "Đậm");
                    let names = ["Đoạn thường", "Tiêu đề chương", "Tiêu đề mục", "Tiêu đề mục nhỏ", "Tiêu đề mục con"];
                    egui::ComboBox::from_id_salt("level").selected_text(names[p.level.min(4) as usize]).show_ui(ui, |ui| {
                        for (k, n) in names.iter().enumerate() {
                            ui.selectable_value(&mut p.level, k as u8, *n);
                        }
                    });
                    ui.separator();
                }
                let joinable = i > 0 && plain(page.paras.get(i)) && plain(page.paras.get(i - 1));
                if ui.add_enabled(joinable, egui::Button::new("Nối lên trên")).clicked() {
                    let p = page.paras.remove(i);
                    let q = &mut page.paras[i - 1];
                    q.text = format!("{} {}", q.text.trim_end(), p.text.trim_start());
                    q.doubts.extend(p.doubts);
                    q.math.extend(p.math);
                    q.span.1 = q.span.1.max(p.span.1);
                    self.para = Some(i - 1);
                }
                if ui.button("Xoá đoạn").clicked() {
                    page.paras.remove(i);
                    self.para = None;
                }
                if ui.button("Đoạn này đúng rồi").on_hover_text("Bỏ hết đánh dấu nghi ngờ trong đoạn đang chọn").clicked() {
                    page.paras[i].texts_mut().into_iter().for_each(|t| t.1.clear());
                }
            });
            if left > 0 && ui.button(format!("Tới chỗ nghi ngờ tiếp ({left})")).clicked() {
                let from = self.para.map_or(0, |i| i + 1);
                let n = page.paras.len();
                focus_to = (0..n).map(|k| (from + k) % n).find(|&i| unsure(&page.paras[i]) > 0);
            }
        });
        for w in &page.warnings {
            ui.colored_label(ui.visuals().warn_fg_color, w);
        }
        let fixed = [
            (format!("Đã tự sửa {} từ", page.mended.len()), &page.mended),
            (format!("Đã sửa số mục lục {} chỗ", page.renumbered.len()), &page.renumbered),
        ];
        for (k, (title, list)) in fixed.iter().enumerate().filter(|f| !f.1.1.is_empty()) {
            egui::CollapsingHeader::new(title).id_salt(("fixed", k, sel, self.run_id)).show(ui, |ui| ui.weak(pipeline::mended_list(list)));
        }
        ui.separator();
        egui::ScrollArea::vertical().id_salt(("text", sel, self.run_id)).auto_shrink([false, false]).show(ui, |ui| {
            for (i, p) in page.paras.iter_mut().enumerate() {
                if !matches!(p.body, Body::Text) {
                    let mut frame = egui::Frame::new().inner_margin(6.0).corner_radius(4.0);
                    if self.para == Some(i) {
                        frame = frame.fill(ACCENT.gamma_multiply(0.10));
                    }
                    let picked = frame.show(ui, |ui| match &mut p.body {
                        Body::Table(t) => {
                            let r = table(ui, t, ("table", sel, self.run_id, i));
                            if focus_to == Some(i) {
                                ui.scroll_to_rect(ui.min_rect(), Some(UiAlign::Center));
                            }
                            r || focus_to == Some(i)
                        }
                        Body::Picture(im) => {
                            let tex = self.figures.entry((self.run_id, sel, i)).or_insert_with(|| {
                                let f = (1000.0 / im.width() as f32).min(1.0);
                                let s = image::imageops::thumbnail(&**im, ((im.width() as f32 * f) as u32).max(1), ((im.height() as f32 * f) as u32).max(1));
                                ui.ctx().load_texture("figure", egui::ColorImage::from_rgb([s.width() as usize, s.height() as usize], s.as_raw()), egui::TextureOptions::LINEAR)
                            });
                            let sz = tex.resolution_vec2();
                            let w = ui.available_width().min(sz.x).min(420.0 * sz.x / sz.y);
                            let r = ui.vertical_centered(|ui| ui.add(egui::Image::new((tex.id(), sz * (w / sz.x))).alt_text("Hình minh hoạ cắt từ trang").sense(Sense::click())));
                            r.inner.on_hover_text("Hình cắt từ ảnh, sẽ có trong file Word và PDF.\nKhông cần thì chọn rồi bấm Xoá đoạn.").clicked()
                        }
                        Body::Text => false,
                    }).inner;
                    if picked && self.para != Some(i) {
                        self.para = Some(i);
                        self.jump = true;
                    }
                    continue;
                }
                let doubts = &p.doubts;
                let bold = p.bold || p.level > 0;
                let halign = side(p.align);
                let mut lay = |ui: &egui::Ui, b: &dyn egui::TextBuffer, wrap: f32| {
                    let mut j = highlight(ui, b.as_str(), doubts, bold);
                    j.wrap.max_width = wrap;
                    j.halign = halign;
                    ui.fonts_mut(|f| f.layout_job(j))
                };
                let id = egui::Id::unique(("para", sel, self.run_id, i));
                let mut frame = egui::Frame::new().inner_margin(6.0).corner_radius(4.0);
                if self.para == Some(i) {
                    frame = frame.fill(ACCENT.gamma_multiply(0.10));
                }
                let r = frame
                    .show(ui, |ui| {
                        ui.add(egui::TextEdit::multiline(&mut p.text).id(id).desired_rows(1).desired_width(f32::INFINITY).align(egui::Align2([halign, UiAlign::TOP])).frame(egui::Frame::NONE).layouter(&mut lay))
                    })
                    .inner;
                if focus_to == Some(i) {
                    r.request_focus();
                    r.scroll_to_me(Some(UiAlign::Center));
                }
                if r.has_focus() && self.para != Some(i) {
                    self.para = Some(i);
                    self.jump = true;
                }
            }
            ui.add_space(40.0);
        });
    }

    fn find_window(&mut self, ctx: &egui::Context) {
        let Some((mut a, mut b)) = self.find.take() else { return };
        let mut open = true;
        egui::Window::new("Tìm và thay trong mọi trang").open(&mut open).collapsible(false).resizable(false).default_width(340.0).default_pos(ctx.content_rect().center() - egui::vec2(170.0, 160.0)).show(ctx, |ui| {
            ui.weak("Hợp với lỗi lặp lại, ví dụ \"điện hoạt\" thành \"diện hoạt\".");
            egui::Grid::new("fr").num_columns(2).show(ui, |ui| {
                let l = ui.label("Tìm").id;
                ui.text_edit_singleline(&mut a).labelled_by(l);
                ui.end_row();
                let l = ui.label("Thay bằng").id;
                ui.text_edit_singleline(&mut b).labelled_by(l);
                ui.end_row();
            });
            let n: usize = if a.is_empty() { 0 } else { self.results.iter().flat_map(|r| &r.paras).flat_map(Para::texts).map(|t| t.0.matches(a.as_str()).count()).sum() };
            if ui.add_enabled(n > 0, egui::Button::new(format!("Thay tất cả ({n} chỗ)"))).clicked() {
                self.results.iter_mut().flat_map(|r| &mut r.paras).flat_map(Para::texts_mut).for_each(|t| *t.0 = t.0.replace(a.as_str(), &b));
                self.note = Some((format!("Đã thay {n} chỗ"), false));
            }
        });
        if open {
            self.find = Some((a, b));
        }
    }

    /// Card đủ mạnh thì đọc bằng CPU chỉ chậm hơn chứ không đúng hơn, nên không bày ra; trừ khi card vừa không chạy nổi.
    fn offers_cpu(&self) -> bool {
        self.set.cpu || self.stuck || *self.card.lock().unwrap() == Some(false)
    }

    fn need_window(&mut self, ctx: &egui::Context) {
        let cpu = if self.offers_cpu() { " Tải về rồi vẫn đọc được: bật “Đọc bằng CPU (chậm)”, mỗi trang mất vài phút." } else { "" };
        let Some(n) = &mut self.need else { return };
        if !n.open || self.job.is_some() {
            return;
        }
        let mut go = false;
        egui::Window::new("Tải mô hình đọc chữ").collapsible(false).resizable(false).default_width(460.0).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 150.0)).show(ctx, |ui| {
            ui.label(format!("Lần đầu dùng, app cần tải hai mô hình đọc chữ, tổng cộng {}. Tải một lần rồi thôi, sau đó app chạy không cần mạng.", store::gb(n.size)));
            ui.add_space(4.0);
            match &*n.fit.lock().unwrap() {
                None => ui.weak("Đang xem card đồ họa của máy..."),
                Some(Ok(())) => ui.label("Card đồ họa của máy này chạy được."),
                Some(Err(e)) => ui.colored_label(ui.visuals().warn_fg_color, format!("Card đồ họa hiện chưa chạy được mô hình: {e}.{cpu}")),
            };
            ui.add_space(4.0);
            ui.weak(format!("Lưu ở: {}", n.place));
            ui.horizontal_wrapped(|ui| {
                ui.weak("Nguồn:");
                ui.hyperlink_to("Chandra OCR 2", "https://huggingface.co/datalab-to/chandra-ocr-2");
                ui.weak("và");
                ui.hyperlink_to("PaddleOCR-VL tiếng Việt", "https://huggingface.co/hataphu/PaddleOCR-VL-1.6-vi-gguf");
            });
            ui.weak("Chandra miễn phí cho cá nhân, nghiên cứu và công ty nhỏ. Công ty có doanh thu hoặc vốn gọi trên 2 triệu USD phải xin giấy phép của Datalab.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                go = ui.add(egui::Button::new(RichText::new(format!("Tải về ({})", store::gb(n.size))).color(Color32::WHITE).strong()).fill(ACCENT)).clicked();
                if ui.button("Để sau").clicked() {
                    n.open = false;
                }
            });
        });
        if go {
            self.start(ctx, "Tải mô hình", true, |cancel, progress| Msg::Fetched(Engine::locate().and_then(|e| store::fetch(&e, cancel, progress))));
        }
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.20);
            let logo = self.logo.get_or_insert_with(|| {
                let im = image::load_from_memory(LOGO).map(|i| i.to_rgba8()).unwrap_or_default();
                ui.ctx().load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([im.width() as usize, im.height() as usize], &im), egui::TextureOptions::LINEAR)
            });
            ui.add(egui::Image::new((logo.id(), Vec2::splat(88.0))).alt_text("Logo Quét Chữ"));
            ui.add_space(12.0);
            ui.label(RichText::new("Kéo ảnh hoặc cả thư mục vào đây").size(26.0).strong());
            ui.add_space(6.0);
            ui.label("Bỏ vào một lượt cả ảnh chụp trang lẫn hình sup chụp gần. App tự biết hình nào của trang nào.");
            ui.label("Không cần đặt tên hay sắp xếp trước.");
            ui.add_space(14.0);
            if self.job.is_some() {
                ui.spinner();
            }
        });
    }
}

/// Xem còn thiếu mô hình nào không, và hỏi card đồ họa ở luồng khác vì việc đó mất vài giây.
fn need(ctx: &egui::Context) -> Option<Need> {
    let e = Engine::locate().ok()?;
    let size = store::missing(&e).iter().map(|p| p.size).sum();
    if size == 0 {
        return None;
    }
    let fit = Arc::new(Mutex::new(None));
    let place = store::home(&e).map_or_else(|e| format!("{e:#}"), |p| p.display().to_string());
    let (f, cx) = (fit.clone(), ctx.clone());
    std::thread::spawn(move || {
        let r = chandra::device(&e, &chandra::PAGE).map(|_| ()).map_err(|e| format!("{e:#}"));
        *f.lock().unwrap() = Some(r);
        cx.request_repaint();
    });
    Some(Need { size, place, fit, open: true })
}

/// Xem máy có card đủ mạnh không, ở luồng khác vì mất chừng một giây.
fn card(ctx: &egui::Context) -> Arc<Mutex<Option<bool>>> {
    let strong = Arc::new(Mutex::new(None));
    let (s, cx) = (strong.clone(), ctx.clone());
    std::thread::spawn(move || {
        let r = Engine::locate().is_ok_and(|e| chandra::strong_card(&e));
        *s.lock().unwrap() = Some(r);
        cx.request_repaint();
    });
    strong
}

fn side(a: Align) -> UiAlign {
    match a {
        Align::Left => UiAlign::LEFT,
        Align::Center => UiAlign::Center,
        Align::Right => UiAlign::RIGHT,
    }
}

/// Bảng sửa được từng ô. Trả về `true` khi con trỏ đang ở trong bảng.
fn table(ui: &mut egui::Ui, t: &mut Table, id: (&str, usize, u64, usize)) -> bool {
    let grid = t.grid();
    let n = grid.first().map_or(1, Vec::len).max(1);
    let gap = 3.0;
    let w = ((ui.available_width() - gap * n as f32 - 6.0) / n as f32).max(52.0);
    let line = ui.visuals().widgets.noninteractive.bg_stroke;
    let mut inside = false;
    egui::ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(gap);
        for (y, row) in grid.iter().enumerate() {
            ui.horizontal_top(|ui| {
                let mut x = 0;
                while x < row.len() {
                    let span = |c: usize| c.clamp(1, row.len() - x);
                    let (cell, cols) = match row[x] {
                        Spot::Start(r, k) => (Some((r, k)), span(t.rows[r][k].cols)),
                        Spot::Covered(r, k, true) => (None, span(t.rows[r][k].cols)),
                        _ => (None, 1),
                    };
                    let wide = w * cols as f32 + gap * (cols - 1) as f32;
                    egui::Frame::new().stroke(if cell.is_some() { line } else { egui::Stroke::NONE }).inner_margin(3.0).show(ui, |ui| {
                        ui.set_width(wide - 6.0);
                        let Some((r, k)) = cell else { return };
                        let c = &mut t.rows[r][k];
                        let (doubts, bold, halign): (&Doubts, _, _) = (&c.doubts, c.bold, side(c.align));
                        let mut lay = |ui: &egui::Ui, b: &dyn egui::TextBuffer, wrap: f32| {
                            let mut j = highlight(ui, b.as_str(), doubts, bold);
                            j.sections.iter_mut().for_each(|s| (s.format.font_id.size, s.format.line_height) = (14.0, Some(19.0)));
                            j.wrap.max_width = wrap;
                            j.halign = halign;
                            ui.fonts_mut(|f| f.layout_job(j))
                        };
                        let edit = egui::TextEdit::multiline(&mut c.text).id(egui::Id::unique((id, y, k))).desired_rows(1).desired_width(wide - 6.0).align(egui::Align2([halign, UiAlign::TOP])).margin(egui::Margin::ZERO).frame(egui::Frame::NONE).layouter(&mut lay);
                        inside |= ui.add(edit).has_focus();
                    });
                    x += cols;
                }
            });
        }
    });
    inside
}

/// Số từ còn bị nghi là sai trong một đoạn, một bảng.
fn unsure(p: &Para) -> usize {
    p.texts().into_iter().map(|(t, d)| suspicious(t, d)).sum()
}

/// Số từ trong đoạn còn bị nghi là sai.
fn suspicious(text: &str, doubts: &[(String, u8)]) -> usize {
    if doubts.iter().all(|d| d.1 < 2) {
        return 0;
    }
    text.split_whitespace().filter(|w| doubts.iter().any(|d| d.1 >= 2 && d.0 == *w)).count()
}

fn highlight(ui: &egui::Ui, text: &str, doubts: &[(String, u8)], bold: bool) -> egui::text::LayoutJob {
    let family = if bold { egui::FontFamily::Name("bold".into()) } else { egui::FontFamily::Proportional };
    let base = egui::TextFormat { font_id: FontId::new(16.0, family), color: ui.visuals().strong_text_color(), line_height: Some(25.0), ..Default::default() };
    let mut job = egui::text::LayoutJob::default();
    let mut add = |s: &str, lvl: u8| {
        let mut f = base.clone();
        if lvl >= 2 {
            f.background = SURE_BAD;
            f.color = Color32::from_rgb(40, 32, 0);
        } else if lvl == 1 {
            f.underline = egui::Stroke::new(1.0, Color32::from_rgb(200, 150, 40));
        }
        job.append(s, 0.0, f);
    };
    let mut start = 0;
    let mut in_word = false;
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        let sp = c.is_whitespace();
        if (sp && in_word) || (!sp && !in_word && i > start) || i == text.len() {
            let s = &text[start..i];
            let lvl = if in_word { doubts.iter().filter(|d| d.0 == s).map(|d| d.1).max().unwrap_or(0) } else { 0 };
            if !s.is_empty() {
                add(s, lvl);
            }
            start = i;
        }
        in_word = !sp;
    }
    job
}

fn set_fonts(ctx: &egui::Context) {
    let mut f = egui::FontDefinitions::default();
    // Font mặc định của egui thiếu nhiều chữ có dấu tiếng Việt, chỉ dùng cho ký hiệu.
    let base = f.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    for (name, bold, family) in [("chu", false, egui::FontFamily::Proportional), ("chu-dam", true, egui::FontFamily::Name("bold".into()))] {
        f.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(fonts::screen(bold).into_owned())));
        f.families.insert(family, [vec![name.to_string()], base.clone()].concat());
    }
    ctx.set_fonts(f);
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        if let (false, Some(screen)) = (self.fitted, ctx.input(|i| i.viewport().monitor_size)) {
            self.fitted = true;
            // Laptop màn hình nhỏ: cửa sổ mặc định sẽ tràn ra ngoài, phủ kín màn hình thì vừa khít.
            let size = ctx.content_rect().size();
            if size.x + 40.0 > screen.x || size.y + 80.0 > screen.y {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            self.add(dropped, &ctx);
        }
        egui::Panel::top("top").frame(egui::Frame::side_top_panel(ui.style()).inner_margin(10.0)).show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("status").frame(egui::Frame::side_top_panel(ui.style()).inner_margin(8.0)).show(ui, |ui| self.status_bar(ui));
        if self.pages.is_empty() {
            egui::CentralPanel::default().show(ui, |ui| self.welcome(ui));
        } else {
            egui::Panel::left("pages").resizable(true).default_size(310.0).min_size(230.0).show(ui, |ui| self.page_list(ui));
            egui::Panel::right("text").resizable(true).default_size(560.0).min_size(360.0).show(ui, |ui| self.editor(ui));
            egui::CentralPanel::default().show(ui, |ui| self.viewer(ui));
        }
        self.find_window(&ctx);
        self.need_window(&ctx);
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let r = ctx.content_rect();
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop")));
            p.rect_filled(r, 0.0, ACCENT.gamma_multiply(0.75));
            p.text(r.center(), egui::Align2::CENTER_CENTER, "Thả để thêm ảnh", FontId::proportional(30.0), Color32::WHITE);
        }
    }
}

/// Bấm thử giao diện như người dùng, chạy ẩn. Cần ảnh thật nên chỉ chạy khi có biến môi trường:
/// `QUETCHU_TEST_IMAGES=<thư mục ảnh>`; ảnh chụp màn hình lưu vào `QUETCHU_TEST_SHOTS` nếu có.
#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    fn wait(h: &mut Harness<'_, App>) {
        let t = std::time::Instant::now();
        let most = std::env::var("QUETCHU_TEST_WAIT").ok().and_then(|v| v.parse().ok()).unwrap_or(if h.state().set.cpu { 1500 } else { 170 });
        while h.state().job.is_some() {
            assert!(t.elapsed().as_secs() < most, "xử lý quá lâu");
            std::thread::sleep(std::time::Duration::from_millis(40));
            h.step();
        }
        h.run_steps(6);
    }

    fn shot(h: &mut Harness<'_, App>, name: &str) {
        if let Some(d) = std::env::var_os("QUETCHU_TEST_SHOTS") {
            h.render().unwrap().save(PathBuf::from(d).join(format!("{name}.png"))).unwrap();
        }
    }

    #[test]
    fn tables_and_pictures_can_be_edited() {
        let mut h = Harness::builder().with_size([1360.0, 860.0]).allow_missing_glyphs().build_eframe(|cc| App::new(cc, Vec::new()));
        let cell = |t: &str, cols, rows, d: Doubts| quetchu::layout::Cell { text: t.into(), cols, rows, doubts: d, ..Default::default() };
        let rows = vec![
            vec![cell("Chất diện hoạt", 1, 2, vec![]), cell("Độ tan", 2, 1, vec![])],
            vec![cell("RT", 1, 1, vec![]), cell("CPT", 1, 1, vec![])],
            vec![cell("Tween 8O", 1, 1, vec![("8O".into(), 2)]), cell("0,41", 1, 1, vec![]), cell("9,04", 1, 1, vec![])],
        ];
        let paras = vec![
            Para { text: "4.2.3. Độ tan của GLZ".into(), level: 3, ..Default::default() },
            Para { body: Body::Table(Table { rows }), ..Default::default() },
            Para { body: Body::Picture(image::RgbImage::from_pixel(300, 200, image::Rgb([90, 140, 200])).into()), ..Default::default() },
        ];
        let im = Arc::new(image::RgbImage::from_pixel(60, 90, image::Rgb([240; 3])));
        let st = h.state_mut();
        st.need = None;
        st.photos = vec![Photo::from_memory("a.png", im)];
        st.pages = vec![Page { main: 0, sups: Vec::new() }];
        let page = PageOut { title: "a.png".into(), number: Some("35".into()), preview: Arc::new(image::GrayImage::from_pixel(60, 90, image::Luma([255]))), paras, warnings: vec![], mended: vec![], renumbered: vec![] };
        st.results = vec![page];
        h.run_steps(6);
        assert_eq!(h.state().doubts(0), 1);
        assert!(h.query_by_label("số in 35").is_some() && h.query_by_label("Hình minh hoạ cắt từ trang").is_some());
        h.get_by_label_contains("Tới chỗ nghi ngờ tiếp").click();
        h.run_steps(4);
        assert_eq!(h.state().para, Some(1));
        shot(&mut h, "bang-va-hinh");
        h.state_mut().find = Some(("8O".into(), "80".into()));
        h.run_steps(3);
        h.get_by_label_contains("Thay tất cả (1 chỗ)").click();
        h.run_steps(3);
        let Body::Table(t) = &h.state().results[0].paras[1].body else { panic!() };
        assert_eq!(t.rows[2][0].text, "Tween 80");
        assert_eq!(h.state().doubts(0), 0);
        h.state_mut().find = None;
        h.get_by_label("Hình minh hoạ cắt từ trang").click();
        h.run_steps(3);
        h.get_by_label("Xoá đoạn").click();
        h.run_steps(3);
        assert_eq!(h.state().results[0].paras.len(), 2);
    }

    #[test]
    fn asks_before_downloading_and_can_be_put_off() {
        let mut h = Harness::builder().with_size([1360.0, 860.0]).build_eframe(|cc| App::new(cc, Vec::new()));
        let fit = Arc::new(Mutex::new(Some(Err("máy không có card".to_string()))));
        h.state_mut().card = Arc::new(Mutex::new(Some(false)));
        h.state_mut().need = Some(Need { size: 7_650_939_648, place: "/nha/du-lieu".into(), fit: fit.clone(), open: true });
        h.run_steps(4);
        assert!(h.query_by_label_contains("chưa chạy được mô hình: máy không có card").is_some());
        assert!(h.query_by_label_contains("bật “Đọc bằng CPU (chậm)”").is_some());
        assert!(h.query_by_label_contains("/nha/du-lieu").is_some());
        // Card đủ mạnh mà đang bận: không nhắc tới một ô không có trên màn hình.
        h.state_mut().card = Arc::new(Mutex::new(Some(true)));
        h.run_steps(4);
        assert!(h.query_by_label_contains("chưa chạy được mô hình").is_some() && h.query_by_label_contains("Đọc bằng CPU").is_none());
        *fit.lock().unwrap() = Some(Ok(()));
        h.run_steps(4);
        assert!(h.query_by_label("Card đồ họa của máy này chạy được.").is_some());
        assert!(h.query_by_label("Tải về (7,7 GB)").is_some() && h.state().job.is_none());
        h.get_by_label("Để sau").click();
        h.run_steps(4);
        assert!(h.query_by_label("Để sau").is_none());
        h.get_by_label("Tải mô hình").click();
        h.run_steps(4);
        assert!(h.query_by_label("Để sau").is_some());
    }

    #[test]
    fn cpu_reading_is_off_until_ticked() {
        let mut h = Harness::builder().with_size([980.0, 600.0]).build_eframe(|cc| App::new(cc, Vec::new()));
        h.state_mut().need = None;
        h.state_mut().card = Arc::new(Mutex::new(Some(false)));
        h.run_steps(4);
        assert!(!h.state().set.cpu);
        // Cửa sổ nhỏ nhất vẫn phải thấy trọn nút.
        let r = h.get_by_label("Đọc bằng CPU (chậm)").rect();
        assert!(r.left() >= 0.0 && r.right() <= 980.0 && r.bottom() <= 600.0);
        for on in [true, false] {
            h.get_by_label("Đọc bằng CPU (chậm)").click();
            h.run_steps(3);
            assert_eq!(h.state().set.cpu, on);
        }
    }

    #[test]
    fn cpu_box_is_hidden_when_the_card_is_strong() {
        let mut h = Harness::builder().with_size([980.0, 600.0]).build_eframe(|cc| App::new(cc, Vec::new()));
        h.state_mut().need = None;
        for known in [None, Some(true)] {
            h.state_mut().card = Arc::new(Mutex::new(known));
            h.run_steps(4);
            assert!(h.query_by_label("Đọc bằng CPU (chậm)").is_none());
        }
        // Card bận nên lần đọc vừa rồi phải dùng bộ đọc phụ: trang nhắc bật đọc bằng CPU thì ô đó phải có.
        let read = |h: &mut Harness<App>, warnings: Vec<String>| {
            let page = PageOut { title: "a.png".into(), number: None, preview: Arc::new(image::GrayImage::new(6, 9)), paras: vec![], warnings, mended: vec![], renumbered: vec![] };
            let (tx, rx) = mpsc::channel();
            tx.send(Msg::Read(Ok(vec![page]), vec![Page { main: 0, sups: Vec::new() }])).unwrap();
            let st = h.state_mut();
            st.photos = vec![Photo::from_memory("a.png", Arc::new(image::RgbImage::new(6, 9)))];
            st.job = Some(Job { rx, status: Default::default(), cancel: Default::default(), can_cancel: true });
            h.run_steps(4);
            h.query_by_label("Đọc bằng CPU (chậm)").is_some()
        };
        assert!(read(&mut h, vec![format!("Không dùng được mô hình mạnh: card đang bận{}", pipeline::TRY_CPU)]));
        assert!(!read(&mut h, vec![]));
    }

    /// Đọc trang mẫu đi kèm mã nguồn bằng mô hình thật: chỉ chạy khi đặt `QUETCHU_TEST_SAMPLE` (đặt là `cpu` thì bấm
    /// nút đọc bằng CPU trước).
    #[test]
    fn sample_photos_become_text() {
        if std::env::var_os("QUETCHU_TEST_SAMPLE").is_none() {
            eprintln!("bỏ qua: chưa đặt QUETCHU_TEST_SAMPLE");
            return;
        }
        let mut h = Harness::builder().with_size([1360.0, 860.0]).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc, Vec::new()));
        h.run_steps(3);
        assert!(h.state().need.is_none(), "chưa có mô hình");
        h.state_mut().need = Some(Need { size: 7_650_939_648, place: "C:/Quet Chu/engine".into(), fit: Arc::new(Mutex::new(Some(Ok(())))), open: true });
        h.run_steps(6);
        shot(&mut h, "tai-mo-hinh");
        h.state_mut().need = None;
        let ctx = h.ctx.clone();
        h.state_mut().add(vec!["tests/mau".into()], &ctx);
        h.step();
        wait(&mut h);
        assert_eq!((h.state().pages.len(), h.state().pages[0].sups.len()), (1, 1));
        let cpu = std::env::var("QUETCHU_TEST_SAMPLE").is_ok_and(|v| v == "cpu");
        if cpu {
            h.state_mut().card = Arc::new(Mutex::new(Some(false)));
            h.run_steps(2);
            h.get_by_label("Đọc bằng CPU (chậm)").click();
            h.run_steps(2);
        }
        h.get_by_label("Đọc chữ").click();
        h.run_steps(2);
        if cpu {
            // Đợi các lượt của bộ đọc phụ xong để thấy dòng trạng thái của riêng chế độ CPU.
            let t = std::time::Instant::now();
            while h.query_by_label("Đọc bằng CPU, xong 0/1 trang").is_none() {
                assert!(t.elapsed().as_secs() < 170 && h.state().job.is_some(), "không thấy trạng thái đọc bằng CPU");
                std::thread::sleep(std::time::Duration::from_millis(100));
                h.step();
            }
            shot(&mut h, "dang-doc-cpu");
        }
        wait(&mut h);
        let words = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        let got = words(&h.state().results[0].paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(" "));
        assert_eq!(got, words(include_str!("../tests/mau/dung.txt")));
        assert_eq!(h.state().results[0].number.as_deref(), Some("1"));
        assert!(h.state().results[0].warnings.is_empty());
        h.state_mut().para = Some(2);
        h.state_mut().jump = true;
        h.run_steps(8);
        shot(&mut h, if cpu { "trang-mau-cpu" } else { "trang-mau" });
    }

    /// Cả một thư mục ảnh chụp màn hình phóng to dần: `QUETCHU_TEST_SERIES=<thư mục>`.
    #[test]
    fn zoomed_screenshots_become_whole_pages() {
        let Some(dir) = std::env::var_os("QUETCHU_TEST_SERIES").map(PathBuf::from) else {
            eprintln!("bỏ qua: chưa đặt QUETCHU_TEST_SERIES");
            return;
        };
        let whole = photo::expand(&[dir.clone()]).iter().filter(|p| quetchu::series::letterbox(&photo::load(p).unwrap().rgb().unwrap()).is_some()).count();
        let mut h = Harness::builder().with_size([1360.0, 860.0]).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc, Vec::new()));
        h.run_steps(3);
        let ctx = h.ctx.clone();
        h.state_mut().add(vec![dir], &ctx);
        h.step();
        wait(&mut h);
        shot(&mut h, "loat-1-gom");
        assert_eq!(h.state().pages.len(), whole);
        assert!(h.state().pages.iter().all(|p| p.sups.iter().all(|s| matches!(s.why, Why::Zoomed(_)))));

        // Dừng giữa chừng rồi đọc lại từ đầu.
        h.get_by_label("Đọc chữ").click();
        h.run_steps(2);
        std::thread::sleep(std::time::Duration::from_secs(6));
        h.run_steps(2);
        h.get_by_label("Dừng").click();
        h.run_steps(2);
        let t = std::time::Instant::now();
        wait(&mut h);
        assert!(t.elapsed().as_secs() < 60 && h.state().results.is_empty(), "dừng mất {:?}", t.elapsed());
        h.get_by_label("Đọc chữ").click();
        h.run_steps(2);
        wait(&mut h);
        assert_eq!(h.state().results.len(), whole);
        for k in 0..whole {
            h.state_mut().sel = k;
            h.run_steps(4);
            shot(&mut h, &format!("loat-2-trang-{:02}", k + 1));
        }
        // Người dùng tự gán lại một mảnh thì app vẫn tìm được chỗ của nó.
        let s = h.state().pages[0].sups[0].photo;
        h.state_mut().apply(Act::Move { photo: s, to: 1 }, &ctx);
        h.state_mut().apply(Act::Move { photo: s, to: 0 }, &ctx);
        let st = h.state_mut();
        let (photos, mut pg) = (st.photos.clone(), st.pages.clone());
        grouping::settle(&photos, &mut pg, &st.analysis.as_ref().unwrap().overlays);
        assert!(pg[0].sups.iter().any(|x| x.photo == s && x.to_main.is_some()));
        if let Some(d) = std::env::var_os("QUETCHU_TEST_SHOTS") {
            let o = Options { mark: true, page_breaks: true };
            [Format::Docx, Format::Pdf, Format::Txt].iter().for_each(|f| export::save(&PathBuf::from(&d).join(format!("loat.{}", f.ext())), *f, &h.state().results, o).unwrap());
        }
    }

    #[test]
    fn full_session() {
        let Some(dir) = std::env::var_os("QUETCHU_TEST_IMAGES") else {
            eprintln!("bỏ qua: chưa đặt QUETCHU_TEST_IMAGES");
            return;
        };
        let mut h = Harness::builder().with_size([1360.0, 860.0]).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc, Vec::new()));
        h.run_steps(3);
        shot(&mut h, "1-moi-mo");
        assert!(h.query_by_label("Kéo ảnh hoặc cả thư mục vào đây").is_some());

        let ctx = h.ctx.clone();
        h.state_mut().add(vec![PathBuf::from(&dir)], &ctx);
        h.step();
        wait(&mut h);
        shot(&mut h, "2-gom-anh");
        let pages = h.state().pages.len();
        assert!(pages >= 2, "cần ảnh của ít nhất 2 trang");

        // Bấm Dừng lúc mô hình đang chạy: phải dừng ngay và không để lại kết quả dở dang.
        h.get_by_label("Đọc chữ").click();
        h.run_steps(2);
        std::thread::sleep(std::time::Duration::from_secs(9));
        h.run_steps(2);
        h.get_by_label("Dừng").click();
        h.run_steps(2);
        let t = std::time::Instant::now();
        wait(&mut h);
        println!("dừng sau {:.1} giây", t.elapsed().as_secs_f32());
        assert!(t.elapsed().as_secs() < 15 && h.state().results.is_empty());

        h.get_by_label("Đọc chữ").click();
        h.run_steps(2);
        assert!(h.state().job.is_some());
        shot(&mut h, "3-dang-doc");
        wait(&mut h);
        assert_eq!(h.state().results.len(), pages);
        shot(&mut h, "4-doc-xong");

        // Danh sách từ app tự sửa dấu mở ra xem được.
        assert!(!h.state().results[0].mended.is_empty());
        h.get_by_label_contains("Đã tự sửa").click();
        h.run_steps(12);
        assert!(h.query_by_label_contains(" → ").is_some());
        shot(&mut h, "4b-da-sua-dau");
        h.get_by_label_contains("Đã tự sửa").click();
        h.run_steps(12);

        // Nhảy tới chỗ nghi ngờ: phải chọn đúng một đoạn có từ nghi sai.
        let before = h.state().doubts(0);
        assert!(before > 0);
        h.get_by_label_contains("Tới chỗ nghi ngờ tiếp").click();
        h.run_steps(8);
        let i = h.state().para.expect("phải chọn được một đoạn");
        shot(&mut h, "5-cho-nghi-ngo");
        h.get_by_label("Đoạn này đúng rồi").click();
        h.run_steps(4);
        assert!(h.state().results[0].paras[i].doubts.is_empty());
        assert!(h.state().doubts(0) < before);

        // Tìm và thay.
        h.get_by_label("Tìm và thay").click();
        h.run_steps(3);
        h.state_mut().find = Some(("gliclazid".into(), "GLICLAZID".into()));
        h.run_steps(3);
        shot(&mut h, "6-tim-thay");
        h.get_by_label_contains("Thay tất cả").click();
        h.run_steps(3);
        assert!(h.state().results.iter().flat_map(|r| &r.paras).all(|p| !p.text.contains("gliclazid")));
        h.state_mut().find = None;

        // Gán nhầm một hình sup sang trang khác rồi gán lại: app phải tự căn lại được.
        let sup = h.state().pages[0].sups[0].photo;
        h.state_mut().apply(Act::Move { photo: sup, to: 1 }, &ctx);
        h.run_steps(2);
        assert!(h.state().stale);
        shot(&mut h, "7-gan-tay");
        h.state_mut().apply(Act::Move { photo: sup, to: 0 }, &ctx);
        let st = h.state_mut();
        let (photos, mut pg) = (st.photos.clone(), st.pages.clone());
        grouping::settle(&photos, &mut pg, &st.analysis.as_ref().unwrap().overlays);
        let s = pg[0].sups.iter().find(|s| s.photo == sup).unwrap();
        assert!(s.to_main.is_some() && s.why == Why::Manual);

        // Menu chuột phải trên ảnh.
        let img = h.get_all_by_role(egui::accesskit::Role::Image).next().unwrap().rect().center();
        h.hover_at(img);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: img, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() });
        }
        h.run_steps(4);
        shot(&mut h, "8-chuot-phai");
        assert!(h.query_by_label("Bỏ ảnh này").is_some());
        let _ = h.root().accesskit_node();
    }
}
