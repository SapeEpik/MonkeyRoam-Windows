// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{
    egui,
    view::{accent, muted, symbol},
    App,
};
use egui::{vec2, Context, RichText, Ui};
use std::{sync::mpsc, thread, time::Duration};
enum Output {
    Loaded(Vec<Item>),
    Saved(PathBuf),
}
#[derive(Default)]
pub(crate) struct Panel {
    pub open: bool,
    paths: Vec<PathBuf>,
    creating: bool,
    rows: Vec<Item>,
    visible: Vec<Item>,
    folder: String,
    query: String,
    selected: HashSet<String>,
    dest: String,
    error: String,
    progress: Arc<Progress>,
    job: Option<mpsc::Receiver<Result<Output>>>,
    picker: Option<crate::picker::Picker>,
    operation: &'static str,
    ready: bool,
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Relaxed)
    }
}
impl Panel {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    fn launch(
        &mut self,
        ctx: &Context,
        label: &'static str,
        work: impl FnOnce(&Progress) -> Result<Output> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        self.error.clear();
        self.job = Some(rx);
        self.operation = label;
        self.progress = Arc::default();
        let p = self.progress.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(work(&p));
            ctx.request_repaint();
        });
    }
    pub fn start(&mut self, paths: Vec<PathBuf>, creating: bool, ctx: &Context) {
        if paths.is_empty() {
            return;
        }
        *self = Self::default();
        self.paths = paths;
        self.open = true;
        self.creating = creating;
        let path = self.paths[0].clone();
        let stem = if self.paths.len() > 1 {
            "Archive"
        } else if creating {
            path.file_name()
                .unwrap_or_default()
                .to_str()
                .unwrap_or("Archive")
        } else {
            path.file_stem()
                .unwrap_or_default()
                .to_str()
                .unwrap_or("Archive")
        };
        self.dest = path
            .with_file_name(if creating {
                format!("{stem}.zip")
            } else {
                stem.to_string()
            })
            .display()
            .to_string();
        self.ready = creating;
        if !creating {
            self.launch(ctx, "Reading ZIP", move |p| {
                catalog(&path, p).map(|(_, r)| Output::Loaded(r))
            })
        }
    }
    #[cfg(any(feature = "capture", test))]
    pub fn sample(&mut self) {
        self.open = true;
        self.ready = true;
        self.paths = vec![r"D:\Studio\Field notes.zip".into()];
        self.dest = r"D:\Studio\Field notes".into();
        for (name, size, packed) in [
            ("Recordings/Evening.wav", 14500000, 10220000),
            ("Photos/Lake.jpg", 2300000, 2210000),
            ("Itinerary.pdf", 458930, 300740),
            ("Session notes.txt", 8600, 2010),
            ("Map.png", 3512093, 3140630),
        ] {
            self.rows.push(Item {
                name: name.into(),
                dir: false,
                size,
                packed,
                crc: 0,
            });
        }
        self.selected.insert("Itinerary.pdf".into());
        self.rebuild();
    }
    fn rebuild(&mut self) {
        let prefix = if self.folder.is_empty() {
            String::new()
        } else {
            format!("{}/", self.folder)
        };
        let key = self.query.to_lowercase();
        let mut map = HashMap::<String, Item>::new();
        for r in &self.rows {
            let Some(rest) = r.name.strip_prefix(&prefix) else {
                continue;
            };
            if key.is_empty() {
                if let Some((head, _)) = rest.split_once('/') {
                    let name = format!("{prefix}{head}");
                    let row = map.entry(name.clone()).or_insert(Item {
                        name,
                        dir: true,
                        size: 0,
                        packed: 0,
                        crc: 0,
                    });
                    row.size += r.size;
                    row.packed += r.packed;
                    continue;
                }
            } else if !rest.to_lowercase().contains(&key) {
                continue;
            }
            map.entry(r.name.clone()).or_insert_with(|| r.clone());
        }
        self.visible = map.into_values().collect();
        self.visible
            .sort_by_cached_key(|r| (!r.dir, r.name.to_lowercase()));
    }
    fn list(&mut self, ui: &mut Ui, height: f32) {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.folder.is_empty(), egui::Button::new("↑  Up"))
                .clicked()
            {
                self.folder = self
                    .folder
                    .rsplit_once('/')
                    .map_or(String::new(), |(p, _)| p.into());
                self.query.clear();
                self.rebuild();
            }
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.query)
                        .desired_width(220.)
                        .hint_text("Search this ZIP folder"),
                )
                .changed()
            {
                self.rebuild();
            }
            if ui.button("Select visible").clicked() {
                self.selected
                    .extend(self.visible.iter().map(|r| r.name.clone()));
            }
            if ui.button("Clear selection").clicked() {
                self.selected.clear();
            }
        });
        ui.add(
            egui::Label::new(RichText::new(format!("ZIP  /  {}", self.folder)).color(accent()))
                .truncate(),
        );
        let width = ui.available_width() - 18.;
        let name = (width - 304.).max(95.);
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                vec2(name + 28., 20.),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_width(name + 28.);
                    ui.add_space(46.);
                    ui.weak("Name");
                },
            );
            for label in ["Size", "Packed", "Saved"] {
                ui.add_sized([80., 20.], egui::Label::new(label));
            }
        });
        ui.separator();
        let mut next = None;
        if self.visible.is_empty() {
            ui.weak("No entries to display.");
        }
        egui::ScrollArea::vertical()
            .id_salt((&self.folder, &self.query))
            .max_height(height)
            .show_rows(ui, 30., self.visible.len(), |ui, range| {
                for i in range {
                    let row = &self.visible[i];
                    ui.horizontal(|ui| {
                        let inherited = row
                            .name
                            .match_indices('/')
                            .any(|(j, _)| self.selected.contains(&row.name[..j]));
                        let mut checked = inherited || self.selected.contains(&row.name);
                        if ui
                            .add_enabled(!inherited, egui::Checkbox::without_text(&mut checked))
                            .changed()
                        {
                            if checked {
                                self.selected.insert(row.name.clone());
                            } else {
                                self.selected.remove(&row.name);
                            }
                        }
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(16., 28.), egui::Sense::hover());
                        symbol(
                            ui,
                            rect.center(),
                            if row.dir { "\u{e8b7}" } else { "\u{e8a5}" },
                            16.,
                            if row.dir {
                                egui::Color32::GOLD
                            } else {
                                muted()
                            },
                        );
                        let label = if self.query.is_empty() {
                            row.name.rsplit('/').next().unwrap()
                        } else {
                            &row.name
                        };
                        let response = ui
                            .allocate_ui_with_layout(
                                vec2(name - 22., 28.),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.set_width(name - 22.);
                                    ui.add(
                                        egui::Label::new(RichText::new(label).color(if row.dir {
                                            accent()
                                        } else {
                                            crate::view::ink()
                                        }))
                                        .truncate()
                                        .sense(egui::Sense::click()),
                                    )
                                },
                            )
                            .inner;
                        if response
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(&row.name)
                            .clicked()
                        {
                            if row.dir {
                                next = Some(row.name.clone())
                            } else if !inherited && !self.selected.remove(&row.name) {
                                self.selected.insert(row.name.clone());
                            }
                        }
                        for s in [
                            model::bytes(row.size),
                            model::bytes(row.packed),
                            if row.size == 0 {
                                "—".into()
                            } else {
                                format!("{:.0}%", 100. - 100. * row.packed as f64 / row.size as f64)
                            },
                        ] {
                            ui.add_sized(
                                [80., 28.],
                                egui::Label::new(RichText::new(s).size(13.).color(muted()))
                                    .truncate(),
                            );
                        }
                    });
                }
            });
        if let Some(folder) = next {
            self.folder = folder;
            self.query.clear();
            self.rebuild();
        }
    }

    fn poll(&mut self, ctx: &Context) -> Option<PathBuf> {
        if self.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if let Some(rx) = self.job.take() {
            match rx.try_recv() {
                Ok(Ok(Output::Loaded(r))) => {
                    self.rows = r;
                    self.ready = true;
                    self.rebuild();
                }
                Ok(Ok(Output::Saved(p))) => {
                    self.open = false;
                    return Some(p);
                }
                Ok(Err(e)) => self.error = e.to_string(),
                Err(mpsc::TryRecvError::Empty) => self.job = Some(rx),
                Err(_) => self.error = "ZIP worker stopped".into(),
            }
        }
        None
    }
    fn save(&mut self, ctx: &Context) {
        let dest = PathBuf::from(&self.dest);
        let paths = self.paths.clone();
        let rows = self.rows.clone();
        let mut sel = self.selected.clone();
        let create = self.creating;
        self.launch(
            ctx,
            if create { "Creating ZIP" } else { "Extracting" },
            move |p| {
                if create {
                    super::create(&paths, &dest, p)?
                } else {
                    if sel.is_empty() {
                        sel.extend(rows.iter().map(|r| r.name.clone()));
                    }
                    extract(&paths[0], &dest, &rows, &sel, p)?;
                }
                Ok(Output::Saved(dest))
            },
        );
    }
    fn draw(&mut self, ctx: &Context, demo: bool) {
        let mut close = false;
        let response = egui::Modal::new("zip-panel".into())
            .frame(
                egui::Frame::popup(&ctx.style())
                    .corner_radius(14)
                    .inner_margin(16),
            )
            .show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 84.).clamp(410., 760.));
                let height = (ctx.screen_rect().height() - 330.).clamp(85., 420.);
                ui.heading(if self.creating {
                    "Create ZIP archive"
                } else {
                    "Browse ZIP"
                });
                ui.add(egui::Label::new(self.paths[0].display().to_string()).truncate());
                ui.separator();
                if self.job.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!(
                            "{}  ·  {} entries  ·  {}",
                            self.operation,
                            self.progress.items.load(Relaxed),
                            model::bytes(self.progress.bytes.load(Relaxed))
                        ));
                        if ui.button("Cancel").clicked() {
                            self.progress.cancel.store(true, Relaxed);
                        }
                    });
                    if self.progress.cancel.load(Relaxed) {
                        ui.weak("Cancelling and cleaning up…");
                    }
                    return;
                }
                if self.ready {
                    if self.creating {
                        ui.label(format!(
                            "{} selected · folders include all contents",
                            self.paths.len()
                        ));
                        egui::ScrollArea::vertical().max_height(height).show_rows(
                            ui,
                            20.,
                            self.paths.len(),
                            |ui, range| {
                                for i in range {
                                    ui.add(
                                        egui::Label::new(model::label(&self.paths[i])).truncate(),
                                    );
                                }
                            },
                        );
                    } else {
                        ui.horizontal(|ui| {
                            ui.weak(format!(
                                "{} entries  ·  {} unpacked  ·  {} selected",
                                self.rows.len(),
                                model::bytes(self.rows.iter().map(|r| r.size).sum()),
                                self.selected.len()
                            ));
                        });
                        self.list(ui, height);
                    }
                    ui.separator();
                    ui.label(if self.creating {
                        "New ZIP file"
                    } else {
                        "Extract into a new folder"
                    });
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.dest)
                                .desired_width(ui.available_width() - 100.),
                        );
                        if ui
                            .add_enabled(self.picker.is_none(), egui::Button::new("Browse…"))
                            .clicked()
                            && !demo
                        {
                            self.picker = Some(crate::picker::Picker::file(
                                crate::picker::Mode::Folder,
                                &self.dest,
                            ));
                        }
                    });
                }
                if !self.error.is_empty() {
                    ui.colored_label(accent(), &self.error);
                }
                ui.horizontal(|ui| {
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if self.creating {
                            "Create ZIP"
                        } else if self.selected.is_empty() {
                            "Extract all"
                        } else {
                            "Extract selected"
                        };
                        if self.ready
                            && ui
                                .add_enabled(
                                    self.picker.is_none()
                                        && (self.creating || !self.rows.is_empty()),
                                    egui::Button::new(
                                        RichText::new(label).color(accent()).strong(),
                                    ),
                                )
                                .clicked()
                            && !demo
                        {
                            self.save(ctx);
                        }
                    });
                });
            });
        if close || response.should_close() {
            if self.job.is_some() {
                self.progress.cancel.store(true, Relaxed)
            } else {
                *self = Self::default();
            }
        }
    }
}
impl App {
    pub(crate) fn archive_ui(&mut self, ctx: &Context) {
        if self.archive.picker.is_some() {
            if let Some(dir) = crate::picker::Picker::show(
                &mut self.archive.picker,
                ctx,
                &self.tabs[self.panes[self.active]].at,
                &self.favorites.pins,
                &self.drives,
            ) {
                let leaf = Path::new(&self.archive.dest)
                    .file_name()
                    .unwrap_or_default();
                self.archive.dest = dir.join(leaf).display().to_string();
            }
            return;
        }
        if let Some(path) = self.archive.poll(ctx) {
            for i in 0..self.tabs.len() {
                if Some(self.tabs[i].at.as_path()) == path.parent()
                    && self.tabs[i].pending.is_none()
                {
                    self.go(i, self.tabs[i].at.clone(), model::Nav::Refresh, ctx);
                    self.tabs[i].locate = Some(path.clone());
                }
            }
            self.notice = format!("Saved {}", path.display());
            self.archive = Panel::default();
        } else {
            self.archive.draw(ctx, self.demo)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_nested_and_wide() {
        let mut panel = Panel::default();
        panel.sample();
        for i in 0..10_000 {
            panel.rows.push(Item {
                name: format!("Sessions/{i}/Live.flac"),
                size: 100,
                packed: 90,
                crc: 0,
                dir: false,
            });
        }
        panel.rebuild();
        assert_eq!(
            panel
                .visible
                .iter()
                .find(|r| r.name == "Sessions")
                .unwrap()
                .size,
            1_000_000
        );
        panel.query = "LIVE.flac".into();
        panel.rebuild();
        assert_eq!(panel.visible.len(), 10_000);
        panel.folder = "Sessions/12".into();
        panel.rebuild();
        assert_eq!(panel.visible.len(), 1);
        assert_eq!(panel.visible[0].name, "Sessions/12/Live.flac");
        panel.query = "lake".into();
        panel.rebuild();
        assert!(panel.visible.is_empty());
    }
}

#[test]
fn archive_picker_preserves_destination_name() {
    let ctx = Context::default();
    crate::view::theme(&ctx);
    let mut a = App::start(&ctx, vec![crate::HOME.into()], true);
    a.demo = false;
    let dir = std::env::current_dir().unwrap();
    a.archive.start(vec![dir.join("Cargo.toml")], true, &ctx);
    for label in ["Browse…", "src", "Select folder"] {
        crate::picker::click(&ctx, |ctx| a.archive_ui(ctx), label);
    }
    assert_eq!(
        Path::new(&a.archive.dest),
        dir.join("src").join("Cargo.toml.zip")
    );
    assert!(!a.archive.busy());
}
