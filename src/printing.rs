// SPDX-License-Identifier: MPL-2.0
//! Print preview and collated jobs. Only the worker touches PDF objects or drivers.
mod device;
mod document;
#[cfg(test)]
mod tests;
use crate::{
    egui::{self, vec2, ColorImage, Context},
    view,
};
use document::Documents;
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
};

fn extension(p: &Path) -> String {
    p.extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}
fn is_word(p: &Path) -> bool {
    extension(p) == "docx"
}
pub(crate) fn supported(paths: &[PathBuf]) -> bool {
    !paths.is_empty()
        && paths.iter().all(|p| {
            matches!(
                extension(p).as_str(),
                "pdf" | "docx" | "png" | "jpg" | "jpeg" | "bmp" | "webp"
            )
        })
}
mod layout;
use layout::Layout;
struct PreviewPage {
    mm: egui::Vec2,
    image: ColorImage,
}
fn range(text: &str, count: u32) -> Result<Vec<u32>, &'static str> {
    if count == 0 {
        return Err("Preparing pages…");
    }
    if text.trim().is_empty() {
        return Ok((1..=count).collect());
    }
    let mut pages = std::collections::BTreeSet::new();
    let number = |s: &str| {
        s.trim()
            .parse::<u32>()
            .ok()
            .filter(|v| *v > 0 && *v <= count)
            .ok_or("Enter valid page numbers within the document.")
    };
    let mut length = 0;
    for piece in text.split(',') {
        let (a, b) = piece.split_once('-').unwrap_or((piece, piece));
        let (a, b) = (number(a)?, number(b)?);
        if a > b {
            return Err("Start each range with the lower page number.");
        }
        length += b - a + 1;
        if length > 100_000 {
            return Err("Choose a shorter range.");
        }
        pages.extend(a..=b);
    }
    Ok(pages.into_iter().collect())
}
use device::{Options, Profile, Sides};
fn needs_blank(sides: Sides, n: usize) -> bool {
    sides.duplex() && n % 2 == 1
}
fn monochrome(page: &mut ColorImage) {
    for pixel in &mut page.pixels {
        let [r, g, b, a] = pixel.to_array();
        let gray = ((54 * r as u32 + 183 * g as u32 + 19 * b as u32 + 128) >> 8) as u8;
        *pixel = egui::Color32::from_rgba_premultiplied(gray, gray, gray, a);
    }
}
enum Request {
    Page(Vec<u32>),
    Printer(u64, String, Option<Options>),
    Print(Vec<u32>, u32, Layout),
}
enum Event {
    Ready(u32, Vec<String>, String),
    Page(Vec<u32>, Result<Vec<PreviewPage>, String>),
    Printer(u64, Result<Profile, String>),
    Progress(usize),
    Finished(Result<(), String>),
    Error(String),
}
fn worker(
    paths: Vec<PathBuf>,
    rx: mpsc::Receiver<Request>,
    emit: impl Fn(Event),
    cancel: Arc<AtomicBool>,
) -> Result<(), String> {
    let docs = Documents::load(&paths)?;
    let (names, default) = device::queues()?;
    emit(Event::Ready(docs.count, names, default));
    let mut printer = None;
    while let Ok(request) = rx.recv() {
        match request {
            Request::Printer(id, name, options) => {
                printer = None;
                let result = device::Device::new(&name, options).map(|p| {
                    let r = p.profile.clone();
                    printer = Some(p);
                    r
                });
                emit(Event::Printer(id, result));
            }
            Request::Page(nums) => {
                let edge = match nums.len() {
                    1 => 1200,
                    2..=4 => 800,
                    _ => 450,
                };
                let images = nums
                    .iter()
                    .map(|&n| {
                        Ok(PreviewPage {
                            mm: docs.size_mm(n)?,
                            image: docs.page(n, edge)?,
                        })
                    })
                    .collect();
                emit(Event::Page(nums, images));
            }
            Request::Print(pages, copies, layout) => {
                let device = printer.as_ref().ok_or("Select a printer.")?;
                let result = device.print(
                    &crate::label(&paths[0]),
                    device::Plan {
                        pages: &pages,
                        copies,
                        layout,
                    },
                    &docs,
                    None,
                    |i| {
                        emit(Event::Progress(i));
                        !cancel.load(Ordering::Relaxed)
                    },
                );
                emit(Event::Finished(result));
            }
        }
    }
    Ok(())
}

pub(crate) struct Panel {
    paths: Vec<PathBuf>,
    tx: mpsc::Sender<Request>,
    rx: mpsc::Receiver<Event>,
    cancel: Arc<AtomicBool>,
    wait_word: bool,
    count: u32,
    page: u32,
    textures: Vec<egui::TextureHandle>,
    group: Vec<u32>,
    layout: Layout,
    layout_tab: bool,
    printers: Vec<String>,
    printer: String,
    default: String,
    ratio: Option<f32>,
    profile: Option<Profile>,
    version: u64,
    images: Vec<PreviewPage>,
    current: bool,
    range: String,
    copies: u32,
    error: String,
    progress: Option<(usize, usize)>,
}
impl Panel {
    pub fn new(paths: Vec<PathBuf>, ctx: &Context) -> Self {
        let mut panel = Self {
            wait_word: paths.iter().any(|p| is_word(p)),
            paths,
            tx: mpsc::channel().0,
            rx: mpsc::channel().1,
            cancel: Arc::new(AtomicBool::new(false)),
            count: 0,
            page: 1,
            textures: vec![],
            group: vec![],
            layout: Layout::default(),
            layout_tab: false,
            printers: vec![],
            printer: String::new(),
            default: String::new(),
            ratio: None,
            profile: None,
            version: 0,
            images: vec![],
            current: false,
            range: String::new(),
            copies: 1,
            error: String::new(),
            progress: None,
        };
        if !panel.wait_word {
            panel.start(ctx);
        }
        panel
    }
    fn start(&mut self, ctx: &Context) {
        self.wait_word = false;
        let (tx, requests) = mpsc::channel();
        self.tx = tx;
        let (events, rx) = mpsc::channel();
        self.rx = rx;
        let paths = self.paths.clone();
        let ctx = ctx.clone();
        let cancel = self.cancel.clone();
        std::thread::spawn(move || {
            use windows::Win32::System::WinRT::*;
            let emit = |event| {
                let _ = events.send(event);
                ctx.request_repaint();
            };
            if let Err(e) = unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
                emit(Event::Error(e.to_string()));
                return;
            }
            if let Err(e) = worker(paths, requests, emit, cancel) {
                emit(Event::Error(e));
            }
            unsafe {
                RoUninitialize();
            }
        });
    }
    pub fn busy(&self) -> bool {
        self.progress.is_some()
    }
    fn request(&mut self, r: Request) {
        self.error.clear();
        if self.tx.send(r).is_err() {
            self.progress = None;
            self.error = "Print service stopped. Reopen Print to retry.".into();
        }
    }
    fn choose(&mut self) {
        self.profile = None;
        self.configure();
    }
    fn configure(&mut self) {
        self.ratio = None;
        self.version += 1;
        self.request(Request::Printer(
            self.version,
            self.printer.clone(),
            self.profile.as_ref().map(|p| p.options),
        ));
    }
    fn upload(&mut self, ctx: &Context) {
        self.textures = self
            .images
            .iter()
            .map(|p| {
                let mut page = p.image.clone();
                if self.profile.as_ref().is_some_and(|p| !p.options.color) {
                    monochrome(&mut page);
                }
                ctx.load_texture("Print page", page, Default::default())
            })
            .collect();
    }
    fn sync_group(&mut self, selected: &[u32]) {
        if selected.is_empty() || self.busy() {
            return;
        }
        let group = if self.layout.per == 1 {
            vec![self.page]
        } else {
            let i = selected.binary_search(&self.page).unwrap_or(0);
            let start = i / self.layout.per * self.layout.per;
            self.page = selected[start];
            selected[start..(start + self.layout.per).min(selected.len())].to_vec()
        };
        if self.group != group {
            self.group = group.clone();
            self.textures.clear();
            self.images.clear();
            self.request(Request::Page(group));
        }
    }
    pub fn show(&mut self, ctx: &Context, notice: &mut String) -> bool {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Ready(total, names, default) => {
                    self.count = total;
                    self.printers = names;
                    self.default = default;
                    if self.printers.contains(&self.default) {
                        self.printer = self.default.clone();
                    }

                    if !self.printer.is_empty() {
                        self.choose();
                    }
                }
                Event::Page(n, result) if n == self.group => match result {
                    Ok(image) => {
                        self.images = image;
                        self.upload(ctx);
                    }
                    Err(e) => self.error = e,
                },
                Event::Printer(id, result) if id == self.version => match result {
                    Ok(profile) => {
                        self.ratio = Some(profile.mm[0] / profile.mm[1]);
                        self.profile = Some(profile);
                        self.upload(ctx);
                    }
                    Err(e) => self.error = e,
                },
                Event::Progress(n) => {
                    if let Some(v) = &mut self.progress {
                        v.0 = n;
                    }
                }
                Event::Finished(result) => {
                    self.progress = None;
                    match result {
                        Ok(()) => {
                            *notice = format!("Sent to {}", self.printer);
                            return true;
                        }
                        Err(e) => self.error = e,
                    }
                }
                Event::Error(e) => {
                    self.progress = None;
                    self.error = e;
                }
                _ => {}
            }
        }
        let mut close = false;
        let modal = egui::Modal::new("print-preview".into())
            .frame(
                egui::Frame::popup(&ctx.style())
                    .fill(view::horizon::chrome(252))
                    .corner_radius(16)
                    .inner_margin(18),
            )
            .show(ctx, |ui| self.body(ui, ctx, &mut close));
        !self.busy() && (close || modal.should_close())
    }
    fn body(&mut self, ui: &mut egui::Ui, ctx: &Context, close: &mut bool) {
        let size = ctx.screen_rect().size();
        let width = (size.x - 76.).min(908.);
        let height = (size.y - 154.).min(590.);
        ui.set_width(width);
        ui.horizontal(|ui| {
            ui.heading("Print");
            ui.separator();
            ui.add(
                egui::Label::new(if self.paths.len() == 1 {
                    crate::label(&self.paths[0])
                } else {
                    format!("{} files", self.paths.len())
                })
                .truncate(),
            );
        });
        ui.add_space(10.);
        if self.wait_word {
            ui.label("Use desktop Word to prepare the preview? Only continue if you trust these local documents. Word opens them read-only with macros disabled.");
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    *close = true;
                }
                if ui.button("Prepare preview").clicked() {
                    self.start(ctx);
                }
            });
            return;
        }
        ui.horizontal_top(|ui| {
            let left = (width - 300.).max(width * 0.42);
            ui.allocate_ui_with_layout(
                vec2(left, height),
                egui::Layout::top_down(egui::Align::Center),
                |ui| {
                    let (r, _) = ui.allocate_exact_size(
                        vec2(left, (height - 48.).max(60.)),
                        egui::Sense::hover(),
                    );
                    ui.painter()
                        .rect_filled(r, 12., egui::Color32::from_black_alpha(85));
                    if !self.textures.is_empty() {
                        self.preview(ui, r);
                    } else {
                        ui.painter().text(
                            r.center(),
                            egui::Align2::CENTER_CENTER,
                            if self.error.is_empty() {
                                "Preparing preview…"
                            } else {
                                "Preview unavailable"
                            },
                            egui::FontId::proportional(14.),
                            view::ink(),
                        );
                    }
                    ui.add_space(6.);
                    if self.count > 0 && !self.busy() {
                        let selected =
                            range(&self.range.replace('–', "-"), self.count).unwrap_or_default();
                        let grouped = self.layout.per > 1 && !self.current && !selected.is_empty();
                        let mut n = if grouped {
                            (selected.binary_search(&self.page).unwrap_or(0) / self.layout.per + 1)
                                as u32
                        } else {
                            self.page
                        };
                        let max = if grouped {
                            self.layout.side_count(selected.len()) as u32
                        } else {
                            self.count
                        };
                        ui.horizontal(|ui| {
                            ui.add_space(((left - 220.) / 2.).max(0.));
                            if ui.add_enabled(n > 1, egui::Button::new("‹")).clicked() {
                                n -= 1;
                            }
                            if grouped {
                                ui.label("Side");
                            }
                            ui.add(egui::DragValue::new(&mut n).range(1..=max));
                            ui.label(format!("of {max}"));
                            if ui.add_enabled(n < max, egui::Button::new("›")).clicked() {
                                n += 1;
                            }
                        });
                        if grouped {
                            n = selected[(n as usize - 1) * self.layout.per];
                        }
                        if n != self.page {
                            if self.current {
                                self.range = n.to_string();
                            }
                            self.page = n;
                        }
                    }
                },
            );
            ui.vertical(|ui| {
                ui.set_width(width - left - ui.spacing().item_spacing.x - 1.);
                egui::ScrollArea::vertical()
                    .max_height((height - 92.).max(100.))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.;
                        ui.add_enabled_ui(!self.busy(), |ui| {
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut self.layout_tab, false, "Printer");
                                ui.selectable_value(&mut self.layout_tab, true, "Layout");
                                if self.layout_tab && ui.small_button("Reset layout").clicked() {
                                    self.layout = Layout::default();
                                }
                            });
                            if self.layout_tab {
                                self.layout_controls(ui);
                                return;
                            }
                            let old = self.printer.clone();
                            egui::ComboBox::from_id_salt("print-device")
                                .width(ui.available_width())
                                .truncate()
                                .selected_text(if old.is_empty() {
                                    "Select printer"
                                } else {
                                    &old
                                })
                                .show_ui(ui, |ui| {
                                    for name in &self.printers {
                                        ui.selectable_value(&mut self.printer, name.clone(), name);
                                    }
                                });
                            if old != self.printer {
                                self.choose();
                            }
                            self.output_options(ui);
                            ui.separator();
                            ui.strong("Pages");
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .selectable_label(self.range.is_empty(), "All pages")
                                    .clicked()
                                {
                                    self.current = false;
                                    self.range.clear();
                                }
                                if ui.selectable_label(self.current, "Current page").clicked() {
                                    self.current = true;
                                    self.range = self.page.to_string();
                                }
                            });
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.range)
                                        .hint_text("Custom range, e.g. 1–3, 5")
                                        .desired_width(f32::INFINITY)
                                        .char_limit(512),
                                )
                                .changed()
                            {
                                self.current = false;
                            }
                            ui.horizontal(|ui| {
                                ui.strong("Copies");
                                if ui
                                    .add_enabled(self.copies > 1, egui::Button::new("−"))
                                    .clicked()
                                {
                                    self.copies -= 1;
                                }
                                ui.add(egui::DragValue::new(&mut self.copies).range(1..=99));
                                if ui
                                    .add_enabled(self.copies < 99, egui::Button::new("+"))
                                    .clicked()
                                {
                                    self.copies += 1;
                                }
                            });
                            ui.separator();
                        });
                    });
                let pages = range(&self.range.replace('–', "-"), self.count);
                if let Ok(selection) = &pages {
                    self.sync_group(selection);
                }
                let layout_error = self
                    .profile
                    .as_ref()
                    .and_then(|p| self.layout.cell(p, 0).err());
                let total = pages.as_ref().map_or(0, |p| p.len() * self.copies as usize);
                if !self.error.is_empty() {
                    ui.colored_label(egui::Color32::LIGHT_RED, &self.error);
                } else if let Some(e) = layout_error {
                    ui.colored_label(egui::Color32::LIGHT_RED, e);
                } else if let Err(e) = &pages {
                    ui.weak(*e);
                } else {
                    let sheets = self
                        .layout
                        .sheets(pages.as_ref().unwrap().len(), self.sides())
                        * self.copies as usize;
                    ui.label(format!(
                        "{total} page{} · {sheets} sheet{}",
                        if total == 1 { "" } else { "s" },
                        if sheets == 1 { "" } else { "s" }
                    ));
                }
                if let Some((done, total)) = self.progress {
                    crate::progress::bar(ui, "Printing", done as u64, total as u64, true);
                    if ui.button("Stop printing").clicked() {
                        self.cancel.store(true, Ordering::Relaxed);
                    }
                } else {
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            *close = true;
                        }
                        let ready = pages.is_ok()
                            && self.ratio.is_some()
                            && !self.textures.is_empty()
                            && layout_error.is_none();
                        if ui
                            .add_enabled(
                                ready,
                                egui::Button::new(
                                    egui::RichText::new("Print")
                                        .strong()
                                        .color(egui::Color32::BLACK),
                                )
                                .fill(view::accent())
                                .min_size(vec2(92., 32.)),
                            )
                            .clicked()
                        {
                            self.cancel.store(false, Ordering::Relaxed);
                            self.progress = Some((0, total));
                            self.request(Request::Print(pages.unwrap(), self.copies, self.layout));
                        }
                    });
                }
            });
        });
    }
}

fn binding_vertical(sides: Sides, landscape: bool) -> bool {
    (sides == Sides::Long) != landscape
}
impl Panel {
    fn sides(&self) -> Sides {
        self.profile
            .as_ref()
            .map_or(Sides::Single, |p| p.options.sides)
    }
    fn output_options(&mut self, ui: &mut egui::Ui) {
        let Some(profile) = self.profile.as_mut() else {
            return;
        };
        let old = profile.options;
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("Paper size");
            if self.ratio.is_some() {
                ui.weak(format!("{:.0} × {:.0} mm", profile.mm[0], profile.mm[1]));
            }
        });
        ui.add_enabled_ui(!profile.papers.is_empty(), |ui| {
            egui::ComboBox::from_id_salt("print-paper")
                .width(ui.available_width())
                .truncate()
                .selected_text(profile.paper_name())
                .show_ui(ui, |ui| {
                    for (id, name) in &profile.papers {
                        ui.selectable_value(&mut profile.options.paper, *id, name);
                    }
                });
        });
        let options = &mut profile.options;
        ui.add_enabled_ui(profile.rotate, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut options.landscape, false, "Portrait");
                ui.selectable_value(&mut options.landscape, true, "Landscape");
            });
        });
        ui.horizontal(|ui| {
            ui.add_enabled_ui(profile.color, |ui| {
                ui.selectable_value(&mut options.color, true, "Color");
            });
            ui.selectable_value(&mut options.color, false, "Black and white");
        });
        if profile.duplex {
            egui::ComboBox::from_id_salt("print-sides")
                .width(ui.available_width())
                .selected_text(options.sides.label())
                .show_ui(ui, |ui| {
                    for side in [Sides::Single, Sides::Long, Sides::Short] {
                        ui.selectable_value(&mut options.sides, side, side.label());
                    }
                });
        } else {
            ui.weak("One-sided only");
        }
        if *options != old {
            self.configure();
        }
    }
    fn preview(&self, ui: &egui::Ui, r: egui::Rect) {
        let Some(page) = self.ratio else {
            ui.painter().text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                if !self.error.is_empty() {
                    "Check printer settings"
                } else if self.printer.is_empty() {
                    "Select a printer"
                } else {
                    "Updating preview…"
                },
                egui::FontId::proportional(14.),
                view::ink(),
            );
            return;
        };
        let area = r.shrink(16.);
        let h = (area.height() - 26.).min(area.width() / page);
        let size = vec2(h * page, h);
        let paper = egui::Rect::from_center_size(area.center() - vec2(0., 13.), size);
        ui.painter().rect_filled(paper, 1., egui::Color32::WHITE);
        let mut cropped = false;
        if let Some(profile) = &self.profile {
            let to_screen = egui::emath::RectTransform::from_to(
                egui::Rect::from_min_size(egui::Pos2::ZERO, profile.mm.into()),
                paper,
            );
            for (i, (texture, source)) in self.textures.iter().zip(&self.images).enumerate() {
                if let Ok(place) = self.layout.place(profile, i, source.mm) {
                    cropped |= place.cropped;
                    if self.layout_tab || self.layout.per > 1 {
                        let outline = to_screen.transform_rect(place.target).expand(0.5);
                        ui.painter().rect_stroke(
                            outline,
                            0.,
                            egui::Stroke::new(1_f32, egui::Color32::from_black_alpha(50)),
                            egui::StrokeKind::Outside,
                        );
                    }
                    ui.painter().image(
                        texture.id(),
                        to_screen.transform_rect(place.target),
                        place.uv,
                        egui::Color32::WHITE,
                    );
                }
            }
        }
        let sides = self.sides();
        let selection = range(&self.range.replace('–', "-"), self.count);
        let mut status = match selection
            .as_ref()
            .ok()
            .and_then(|pages| pages.binary_search(&self.page).ok())
            .map(|i| i / self.layout.per)
        {
            None => "Outside selected pages".to_string(),
            Some(i) if sides.duplex() => {
                let back = i % 2 == 1;
                let vertical = binding_vertical(sides, page > 1.);
                let edge = paper.expand(4.);
                let points = match (vertical, back) {
                    (true, false) => [edge.left_top(), edge.left_bottom()],
                    (true, true) => [edge.right_top(), edge.right_bottom()],
                    (false, false) => [edge.left_top(), edge.right_top()],
                    (false, true) => [edge.left_bottom(), edge.right_bottom()],
                };
                ui.painter()
                    .line_segment(points, egui::Stroke::new(2_f32, view::accent()));
                format!(
                    "Sheet {} · {} · {}",
                    i / 2 + 1,
                    if back { "Back" } else { "Front" },
                    if sides == Sides::Long {
                        "Long edge"
                    } else {
                        "Short edge"
                    }
                )
            }
            Some(i) => format!("Sheet {} · One-sided", i + 1),
        };
        if cropped {
            status.push_str(" · Cropped");
        }
        ui.painter().text(
            area.center_bottom(),
            egui::Align2::CENTER_BOTTOM,
            status,
            egui::FontId::proportional(13.),
            view::ink(),
        );
    }
}
