// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{
    egui,
    view::{accent, muted, symbol},
    App,
};
use egui::{vec2, Context, RichText, Ui};
use std::{sync::mpsc, thread, time::Duration};
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Stamp(u64, u64, u64);
impl Stamp {
    pub(super) fn read(file: &File) -> Result<Self> {
        use std::os::windows::fs::MetadataExt;
        let m = file.metadata()?;
        Ok(Self(m.len(), m.creation_time(), m.last_write_time()))
    }
    fn guard(expected: Option<Vec<(PathBuf, Stamp)>>) -> Result<Vec<File>> {
        expected
            .ok_or_else(|| bad("Open the archive again"))?
            .into_iter()
            .map(|(path, stamp)| {
                let file = input(&path)?;
                if Self::read(&file)? != stamp {
                    return Err(bad("Archive volume changed. Open it again."));
                }
                Ok(file)
            })
            .collect()
    }
}
#[path = "archive_tab.rs"]
mod tab;
enum Output {
    Prepared(Arc<tab::Materialized>, bool),
    Replaced(PathBuf),
    Tested,
    Added(write::Draft),
    Loaded(Vec<Item>, Vec<(PathBuf, Stamp)>),
    Saved(PathBuf),
}
#[derive(Default)]
pub(crate) struct Panel {
    pub open: bool,
    paths: Vec<PathBuf>,
    creating: bool,
    editing: bool,
    exporting: bool,
    options: write::Options,
    draft: write::Draft,
    base: Vec<Item>,
    fmt: Format,
    locked: bool,
    stamp: Option<Vec<(PathBuf, Stamp)>>,
    key: zeroize::Zeroizing<String>,
    encrypted: bool,
    confirmation: zeroize::Zeroizing<String>,
    adding: bool,
    entry_name: String,
    rename: Option<String>,
    status: String,
    extract_dest: String,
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
    replacement: bool,
    material: Option<Arc<tab::Materialized>>,
    dragging: bool,
    drop_tab: Option<PathBuf>,
    held: bool,
    preview_enabled: bool,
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
        self.status.clear();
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
            volumes::base(&path)
                .file_stem()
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
        self.preview_enabled = true;
        self.ready = creating;
        if !creating {
            self.fmt = Format::from_path(&path).unwrap_or_default();
            if self.fmt == Format::Gzip && self.dest.to_lowercase().ends_with(".tar") {
                self.dest.truncate(self.dest.len() - 4);
            }
            self.load(ctx);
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
        let search_width = (ui.available_width() - 350.).clamp(90., 220.);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!self.folder.is_empty(), egui::Button::new("↑  Up"))
                .clicked()
            {
                self.folder = self
                    .folder
                    .rsplit_once('/')
                    .map_or(String::new(), |(p, _)| p.into());
                self.query.clear();
                self.material = None;
                self.rebuild();
            }
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.query)
                        .desired_width(search_width)
                        .hint_text("Search this folder"),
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
                self.material = None;
                self.selected.clear();
            }
        });
        self.crumbs(ui);
        let mut prepare = None;
        let width = ui.available_width() - 18.;
        let column = ((width - 218.) / 3.).clamp(56., 80.);
        let name = (width - 64. - column * 3.).max(95.);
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
                ui.add_sized([column, 20.], egui::Label::new(label));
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
                                self.material = None;
                                self.selected.insert(row.name.clone());
                            } else {
                                self.material = None;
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
                                        .sense(egui::Sense::click_and_drag()),
                                    )
                                },
                            )
                            .inner;
                        if response.drag_started_by(egui::PointerButton::Primary) && !self.editing {
                            prepare = Some((row.clone(), true))
                        }
                        if response
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(&row.name)
                            .clicked()
                        {
                            if row.dir {
                                next = Some(row.name.clone())
                            } else if !self.editing
                                && self.preview_enabled
                                && !ui.input(|i| i.modifiers.ctrl || i.modifiers.shift)
                            {
                                self.selected.clear();
                                self.selected.insert(row.name.clone());
                                prepare = Some((row.clone(), false));
                            } else if !inherited && !self.selected.remove(&row.name) {
                                self.selected.insert(row.name.clone());
                            }
                        }
                        for s in [
                            model::bytes(row.size),
                            if row.packed == 0 && row.size > 0 {
                                "—".into()
                            } else {
                                model::bytes(row.packed)
                            },
                            if row.size == 0 || row.packed == 0 {
                                "—".into()
                            } else {
                                format!("{:.0}%", 100. - 100. * row.packed as f64 / row.size as f64)
                            },
                        ] {
                            ui.add_sized(
                                [column, 28.],
                                egui::Label::new(RichText::new(s).size(13.).color(muted()))
                                    .truncate(),
                            );
                        }
                    });
                }
            });
        if let Some((row, drag)) = prepare {
            self.prepare(row, drag, ui.ctx())
        }
        if let Some(folder) = next {
            self.material = None;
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
                Ok(Ok(Output::Prepared(data, drag))) => {
                    self.material = Some(data);
                    self.dragging = drag && self.held;
                    ctx.request_repaint();
                }
                Ok(Ok(Output::Replaced(backup))) => {
                    self.status = format!("Saved ZIP · Backup: {}", backup.display());
                    self.open = false;
                    return Some(self.paths[0].clone());
                }
                Ok(Ok(Output::Tested)) => {
                    self.status =
                        "All entries read successfully. Available checksums passed.".into()
                }
                Ok(Ok(Output::Added(more))) => match self.draft.append(more) {
                    Ok(()) => self.edited(),
                    Err(e) => self.error = e.to_string(),
                },
                Ok(Ok(Output::Loaded(r, stamp))) => {
                    self.stamp = Some(stamp);
                    self.locked = self.progress.locked.load(Relaxed) || !self.key.is_empty();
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
                Err(_) => self.error = "Archive worker stopped".into(),
            }
        }
        None
    }
    fn load(&mut self, ctx: &Context) {
        let path = self.paths[0].clone();
        let fmt = self.fmt;
        let key = self.key.clone();
        self.launch(ctx, "Reading archive", move |p| {
            formats::load(&path, fmt, &key, p)
                .map(|rows| Output::Loaded(rows, p.volumes.lock().unwrap().clone()))
        });
    }
    fn test(&mut self, ctx: &Context) {
        let (path, fmt, rows, key) = (
            self.paths[0].clone(),
            self.fmt,
            self.rows.clone(),
            self.key.clone(),
        );
        let stamp = self.stamp.clone();
        self.launch(ctx, "Testing archive", move |p| {
            let _guard = Stamp::guard(stamp)?;
            p.total.store(rows.iter().map(|r| r.size).sum(), Relaxed);
            formats::verify(&path, fmt, &key, &rows, p)?;
            Ok(Output::Tested)
        });
    }
    fn save(&mut self, ctx: &Context) {
        let stamp = self.stamp.clone();
        let dest = PathBuf::from(&self.dest);
        let paths = self.paths.clone();
        let key = self.key.clone();
        if self.creating || self.exporting {
            if self.encrypted
                && (self.options.password.is_empty() || self.options.password != self.confirmation)
            {
                self.error = "Enter the same nonempty password twice.".into();
                return;
            }
            let options = self.options.clone();
            let editing = self.editing;
            let draft = self.draft.clone();
            let base = self.base.clone();
            self.launch(ctx, "Writing and testing", move |p| {
                if editing {
                    let _guard = Stamp::guard(stamp)?;
                    draft.save(Some((&paths[0], &base, &key)), &dest, &options, p)?;
                } else {
                    write::Draft::scan(&paths, "", p)?.save(None, &dest, &options, p)?;
                }
                Ok(Output::Saved(options.destination(&dest)))
            });
        } else {
            let rows = self.rows.clone();
            let mut selected = self.selected.clone();
            self.launch(ctx, "Extracting", move |p| {
                if selected.is_empty() {
                    selected.extend(rows.iter().map(|r| r.name.clone()));
                }
                let _guard = Stamp::guard(stamp)?;
                unpack(&paths[0], &dest, &rows, &selected, &key, p)?;
                Ok(Output::Saved(dest))
            });
        }
    }
    fn prefix(&self) -> String {
        if self.folder.is_empty() {
            String::new()
        } else {
            format!("{}/", self.folder)
        }
    }
    fn edited(&mut self) {
        self.rows = self.draft.rows();
        self.selected.clear();
        self.entry_name.clear();
        self.rename = None;
        self.query.clear();
        self.error.clear();
        let prefix = self.prefix();
        if !self.rows.iter().any(|r| r.name.starts_with(&prefix)) {
            self.folder.clear();
        }
        self.rebuild();
    }
    fn edit_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for (name, mode) in [
                ("Add file…", crate::picker::Mode::Archive),
                ("Add folder…", crate::picker::Mode::Folder),
            ] {
                if ui.button(name).clicked() {
                    self.adding = true;
                    self.picker = Some(crate::picker::Picker::new(mode, self.paths[0].parent()));
                }
            }
            if ui.button("New folder").clicked() {
                self.rename = Some(String::new());
                self.entry_name.clear();
            }
            if ui
                .add_enabled(
                    self.selected.len() == 1,
                    egui::Button::new("Rename or move"),
                )
                .clicked()
            {
                self.rename = self.selected.iter().next().cloned();
                self.entry_name = self.rename.clone().unwrap();
            }
            if ui
                .add_enabled(
                    !self.selected.is_empty(),
                    egui::Button::new("Remove from copy"),
                )
                .clicked()
            {
                self.draft.remove(&self.selected);
                self.edited();
            }
        });
    }
    fn name_form(&mut self, ui: &mut Ui) {
        let from = self.rename.clone().unwrap();
        ui.label(if from.is_empty() {
            format!("New folder in /{}", self.folder)
        } else {
            format!("Rename /{from} · Enter a path from the archive root using /")
        });
        let response = ui.add(
            egui::TextEdit::singleline(&mut self.entry_name)
                .desired_width(f32::INFINITY)
                .hint_text("Name"),
        );
        ui.horizontal(|ui| {
            if ui.button("Cancel").clicked() {
                self.rename = None;
                self.error.clear();
            } else if ui.button("Apply").clicked()
                || response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
            {
                let result = if from.is_empty() {
                    model::validate_leaf(&self.entry_name)
                        .map_err(io::Error::other)
                        .and_then(|_| {
                            self.draft
                                .folder(format!("{}{}", self.prefix(), self.entry_name))
                        })
                } else {
                    self.draft.relocate(&from, &self.entry_name)
                };
                match result {
                    Ok(()) => self.edited(),
                    Err(e) => self.error = e.to_string(),
                }
            }
        });
    }
    fn options(&mut self, ui: &mut Ui) {
        use zeroize::Zeroize;
        ui.horizontal_wrapped(|ui| {
            ui.weak("Format");
            for fmt in [Format::Zip, Format::Seven, Format::Tar, Format::Gzip] {
                let old = self.options.format;
                if ui
                    .selectable_value(&mut self.options.format, fmt, fmt.label())
                    .changed()
                {
                    if self.dest.to_lowercase().ends_with(old.ext()) {
                        self.dest.truncate(self.dest.len() - old.ext().len());
                    }
                    self.dest.push_str(fmt.ext());
                    self.encrypted = false;
                    self.options.password.zeroize();
                    self.confirmation.zeroize();
                    if self.options.level == 0 {
                        self.options.level = 6;
                    }
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.weak("Parts");
            for (value, label) in [
                (None, "Single file"),
                (Some(10 << 20), "10 MiB"),
                (Some(100 << 20), "100 MiB"),
                (Some(700 << 20), "700 MiB"),
                (Some(2u64 << 30), "2 GiB"),
                (Some(4u64 << 30), "4 GiB"),
            ] {
                ui.selectable_value(&mut self.options.split, value, label);
            }
        });
        if self.options.format != Format::Tar {
            ui.horizontal_wrapped(|ui| {
                ui.weak("Compression");
                if self.options.format == Format::Zip {
                    ui.selectable_value(&mut self.options.level, 0, "Store");
                }
                for (n, title) in [(1, "Fast"), (6, "Balanced"), (9, "Smallest")] {
                    ui.selectable_value(&mut self.options.level, n, title);
                }
            });
        }
        if self.options.format == Format::Zip {
            if ui
                .checkbox(&mut self.encrypted, "Encrypt file contents with AES-256")
                .changed()
                && !self.encrypted
            {
                self.options.password.zeroize();
                self.confirmation.zeroize();
            }
            if self.encrypted {
                ui.horizontal(|ui| {
                    for (value, hint) in [
                        (&mut self.options.password, "Password"),
                        (&mut self.confirmation, "Confirm password"),
                    ] {
                        ui.add(
                            egui::TextEdit::singleline(&mut **value)
                                .password(true)
                                .hint_text(hint)
                                .desired_width(188.),
                        );
                    }
                });
                ui.weak("File names stay visible. Keep your password safe.");
            }
        }
        if self.editing && !self.encrypted && (self.locked || !self.key.is_empty()) {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "The new copy will be unencrypted.",
            );
        }
    }
    fn destination(&mut self, ui: &mut Ui, demo: bool) {
        let compact = ui.ctx().screen_rect().height() < 600. && !self.creating && !self.exporting;
        if !compact {
            ui.weak(if self.creating || self.exporting {
                if self.options.split.is_some() {
                    "Archive name · saved in a new .parts folder · open .001"
                } else {
                    "New archive file"
                }
            } else {
                "Extract into a new folder"
            });
        }
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.dest)
                    .desired_width(ui.available_width() - 108.),
            )
            .on_hover_text(if compact {
                "Extract into a new folder"
            } else {
                "Destination"
            });
            if ui.button("Browse…").clicked() && !demo {
                self.adding = false;
                self.picker = Some(crate::picker::Picker::file(
                    crate::picker::Mode::Folder,
                    &self.dest,
                ));
            }
        });
    }
    fn body(&mut self, ctx: &Context, ui: &mut Ui, demo: bool, height: f32, close: &mut bool) {
        let output = self.creating || self.exporting;
        let title = if self.creating {
            "Create archive".into()
        } else if self.exporting {
            "Save a copy".into()
        } else if self.editing {
            "Edit a copy".into()
        } else {
            format!("Browse {}", self.fmt.label())
        };
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(32., 34.), egui::Sense::hover());
            symbol(ui, r.center(), "\u{e7b8}", 23., accent());
            ui.heading(title);
            if self.ready && !output && !self.editing && !self.busy() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.fmt != Format::Rar && ui.button("Edit copy…").clicked() {
                        self.begin_edit();
                    }
                    if ui.button("Test archive").clicked() && !demo {
                        self.test(ctx);
                    }
                });
            }
        });
        if height >= 500. || output || !self.ready {
            ui.add(
                egui::Label::new(RichText::new(self.paths[0].display().to_string()).weak())
                    .truncate(),
            );
        }
        ui.separator();
        if !self.creating
            && self.ready
            && !self.exporting
            && !self.busy()
            && self.rename.is_none()
            && !demo
            && !self.replacement
        {
            let dropped = ctx.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .filter_map(|f| f.path.clone())
                    .collect::<Vec<_>>()
            });
            if !dropped.is_empty() {
                self.add_paths(dropped, ctx)
            }
        }
        if self.busy() {
            let bytes = self.progress.bytes.load(Relaxed);
            ui.horizontal(|ui| {
                ui.strong(self.operation);
                ui.weak(format!(
                    "{} entries processed  ·  {}",
                    self.progress.items.load(Relaxed),
                    model::bytes(bytes)
                ));
                if ui.button("Cancel").clicked() {
                    self.progress.cancel.store(true, Relaxed);
                }
            });
            crate::progress::bar(
                ui,
                self.operation,
                bytes,
                self.progress.total.load(Relaxed),
                true,
            );
            if self.progress.cancel.load(Relaxed) {
                ui.weak("Cancelling and cleaning up…");
            }
            return;
        }
        if self.replacement {
            ui.strong("Replace the original ZIP?");
            ui.label("The new archive will be tested first. A backup of the original will remain beside it. Compression settings, comments and other metadata may change.");
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    self.replacement = false;
                }
                if ui.button("Replace ZIP").clicked() && !demo {
                    self.replace(ctx);
                }
            });
            return;
        }
        if self.rename.is_some() {
            self.name_form(ui);
            if !self.error.is_empty() {
                ui.colored_label(ui.visuals().warn_fg_color, &self.error);
            }
            return;
        }
        if self.locked || matches!(self.fmt, Format::Rar | Format::Seven) && !self.ready {
            ui.horizontal(|ui| {
                ui.label("Source password");
                ui.add(
                    egui::TextEdit::singleline(&mut *self.key)
                        .password(true)
                        .desired_width(220.),
                );
                if !self.ready && ui.button("Open archive").clicked() && !demo {
                    self.load(ctx);
                }
            });
        }
        if self.ready {
            if output {
                if self.creating {
                    ui.weak(format!(
                        "{} selected · folders include all contents",
                        self.paths.len()
                    ));
                    egui::ScrollArea::vertical()
                        .max_height((height - 510.).clamp(32., 160.))
                        .show_rows(ui, 22., self.paths.len(), |ui, range| {
                            for i in range {
                                ui.add(egui::Label::new(model::label(&self.paths[i])).truncate());
                            }
                        });
                } else {
                    ui.weak(format!(
                        "{} entries · original archive stays unchanged",
                        self.rows.len()
                    ));
                }
                self.options(ui);
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.weak(format!(
                        "{} entries  ·  {} unpacked  ·  {} selected",
                        self.rows.len(),
                        model::bytes(self.rows.iter().map(|r| r.size).sum()),
                        self.selected.len()
                    ));
                    if self.editing {
                        ui.colored_label(accent(), "Drop files here to add to the copy");
                    }
                });
                if self.editing {
                    self.edit_bar(ui);
                }
                let extra = if self.locked { 42. } else { 0. }
                    + if self.error.is_empty() && self.status.is_empty() {
                        0.
                    } else {
                        38.
                    };
                // Keep at least three rows visible after tab chrome and panel margins.
                self.list(ui, (height - 360. - extra).max(108.));
            }
            ui.separator();
            if !self.editing || self.exporting {
                self.destination(ui, demo);
            }
        }
        if !self.error.is_empty() {
            ui.add(
                egui::Label::new(RichText::new(&self.error).color(ui.visuals().warn_fg_color))
                    .truncate(),
            )
            .on_hover_text(&self.error);
        } else if !self.status.is_empty() {
            ui.colored_label(accent(), &self.status);
        }
        ui.horizontal(|ui| {
            if self.exporting {
                if ui.button("Back").clicked() {
                    self.exporting = false;
                    self.error.clear();
                }
            } else if self.editing {
                if ui.button("Discard edits").clicked() {
                    self.editing = false;
                    self.draft = Default::default();
                    self.rows = std::mem::take(&mut self.base);
                    self.folder.clear();
                    self.query.clear();
                    self.selected.clear();
                    self.dest = self.extract_dest.clone();
                    self.options = Default::default();
                    self.encrypted = false;
                    self.confirmation = Default::default();
                    self.error.clear();
                    self.rebuild();
                }
                if self.direct() && !self.rows.is_empty() && ui.button("Save ZIP…").clicked() {
                    self.replacement = true;
                }
            } else if ui.button("Close").clicked() {
                *close = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if self.creating {
                    "Create archive"
                } else if self.exporting {
                    "Save copy"
                } else if self.editing {
                    "Save as…"
                } else if self.selected.is_empty() {
                    "Extract all"
                } else {
                    "Extract selected"
                };
                if self.ready
                    && ui
                        .add_enabled(
                            self.creating || !self.rows.is_empty(),
                            egui::Button::new(RichText::new(label).color(accent()).strong()),
                        )
                        .clicked()
                    && !demo
                {
                    if self.editing && !self.exporting {
                        self.exporting = true;
                    } else {
                        self.save(ctx);
                    }
                }
            });
        });
    }
    fn draw(&mut self, ctx: &Context, demo: bool) {
        let mut close = false;
        let modal = egui::Modal::new("zip-panel".into())
            .frame(
                egui::Frame::popup(&ctx.style())
                    .corner_radius(16)
                    .inner_margin(16),
            )
            .show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 84.).clamp(410., 800.));
                let height = ctx.screen_rect().height();
                self.body(ctx, ui, demo, height, &mut close);
            });
        if close || modal.should_close() {
            if self.busy() {
                self.progress.cancel.store(true, Relaxed);
            } else if self.rename.is_some() {
                self.rename = None;
            } else if self.exporting {
                self.exporting = false;
            } else if !self.editing {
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
                if self.archive.adding {
                    self.archive.adding = false;
                    let prefix = self.archive.prefix();
                    self.archive.launch(ctx, "Checking additions", move |p| {
                        write::Draft::scan(&[dir], &prefix, p).map(Output::Added)
                    });
                    return;
                }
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
            self.notice = if self.archive.status.is_empty() {
                format!("Saved {}", path.display())
            } else {
                self.archive.status.clone()
            };
            self.archive = Panel::default();
        } else {
            if self.archive.active() {
                let mut close = false;

                egui::CentralPanel::default()
                    .frame(crate::view::panel())
                    .show(ctx, |ui| {
                        let height = ui.available_height();
                        egui::ScrollArea::vertical()
                            .id_salt("archive-scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                self.archive.body(ctx, ui, self.demo, height, &mut close);
                            });
                    });
                if close {
                    self.archive = Panel::default();
                }
            } else {
                self.archive.draw(ctx, self.demo)
            }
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

#[test]
fn output_controls_fit_compact_and_large_windows() {
    let ctx = Context::default();
    crate::view::theme(&ctx);
    for (w, h) in [(850., 530.), (1650., 960.)] {
        let mut panel = Panel::default();
        panel.start(vec![r"C:\a.txt".into()], true, &ctx);
        panel.encrypted = true;
        let mut frame = || {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(w, h))),
                    ..Default::default()
                },
                |ctx| panel.draw(ctx, true),
            )
        };
        frame();
        frame();
        let out = frame();
        for title in ["ZIP", "7z", "TAR", "TAR.GZ", "Balanced", "Browse…", "Close"] {
            assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==title && t.pos.y>=0. && t.pos.y+t.galley.size().y<=h && t.pos.x+t.galley.size().x<=w)),"{title} {w}");
        }
    }
}

#[test]
fn split_controls_visible_in_compact_and_wide_windows() {
    let ctx = Context::default();
    crate::view::theme(&ctx);
    let mut panel = Panel::default();
    panel.start(vec![r"C:\Folder\item.txt".into()], true, &ctx);
    panel.options.split = Some(100 << 20);
    panel.encrypted = true;
    for size in [vec2(850., 530.), vec2(1500., 920.)] {
        let mut frame = || {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                },
                |ctx| panel.draw(ctx, true),
            )
        };
        for _ in 0..3 {
            let _ = frame();
        }
        let output = frame();
        for title in [
            "Parts",
            "Single file",
            "100 MiB",
            "4 GiB",
            "Close",
            "Browse…",
        ] {
            assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==title && t.pos.y>=0. && t.pos.y+t.galley.size().y<=size.y && t.pos.x+t.galley.size().x<=size.x)),"{title} {size:?}");
        }
    }
}
