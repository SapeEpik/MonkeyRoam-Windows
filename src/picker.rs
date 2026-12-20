// SPDX-License-Identifier: MPL-2.0
//! Shared local file and folder selection. The parent form owns all side effects.
mod search;
const PICTURES: &[&str] = &["jpg", "jpeg", "jfif", "png", "bmp", "gif", "ico", "webp"];
use super::{disks::image_type, drive_menu, favorites, shell, view, Context, Path, PathBuf};
use crate::egui::{self, Color32, RichText};
use std::{
    fs, io,
    sync::mpsc::{self, Receiver},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Archive,
    Application,
    Compare,
    Disk,
    Wallpaper,
    Upload,
    Folder,
}
impl Mode {
    fn accepts(self, path: &Path) -> bool {
        match self {
            Self::Application => path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
            Self::Folder => false,
            Self::Disk => image_type(path).is_some(),
            Self::Compare | Self::Upload | Self::Archive => true,
            Self::Wallpaper => path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| PICTURES.iter().any(|e| ext.eq_ignore_ascii_case(e))),
        }
    }
}

enum Action {
    Cancel,
    Choose(PathBuf),
}
struct Entry {
    name: String,
    folder: bool,
}
fn list(folder: &Path, mode: Mode) -> io::Result<Vec<Entry>> {
    if !drive_menu::folder_location(folder) {
        return Err(io::Error::other("Enter an absolute folder path."));
    }
    let mut rows = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if (kind.is_dir() || mode.accepts(&path)) && drive_menu::folder_location(&path) {
            rows.push(Entry {
                name: entry.file_name().to_string_lossy().into_owned(),
                folder: kind.is_dir(),
            });
        }
    }
    rows.sort_by_cached_key(|e| (!e.folder, e.name.to_lowercase()));
    Ok(rows)
}

pub(crate) struct Picker {
    mode: Mode,
    search: search::Search,
    at: PathBuf,
    address: String,
    started: bool,
    pending: Option<Receiver<io::Result<Vec<Entry>>>>,
    rows: io::Result<Vec<Entry>>,
}
impl Picker {
    pub(crate) fn new(mode: Mode, initial: Option<&Path>) -> Self {
        Self {
            mode,
            search: search::Search::new(mode),
            started: false,
            at: initial.map(Path::to_owned).unwrap_or_default(),
            address: String::new(),
            pending: None,
            rows: Ok(vec![]),
        }
    }
    pub(crate) fn file(mode: Mode, value: &str) -> Self {
        Self::new(mode, Path::new(value.trim().trim_matches('"')).parent())
    }
    pub(crate) fn folder(value: &str) -> Self {
        Self::new(
            Mode::Folder,
            Some(Path::new(value.trim().trim_matches('"'))),
        )
    }
    pub(crate) fn show(
        slot: &mut Option<Self>,
        ctx: &Context,
        active: &Path,
        pins: &[favorites::Pin],
        drives: &[shell::Drive],
    ) -> Option<PathBuf> {
        let picker = slot.as_mut()?;
        if !picker.started {
            picker.started = true;
            let start = [picker.at.as_path(), active]
                .into_iter()
                .find(|p| drive_menu::folder_location(p))
                .map(Path::to_owned)
                .or_else(|| shell::known(&windows::Win32::UI::Shell::FOLDERID_Profile))
                .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
                .filter(|p| p.is_absolute())
                .or_else(|| drives.first().map(|d| d.0.clone()))
                .unwrap_or_default();
            picker.go(ctx, start);
        }
        let modal =
            egui::Modal::new("orbit-picker".into()).show(ctx, |ui| picker.ui(ui, pins, drives));
        if modal.should_close() || modal.inner.is_some() {
            *slot = None;
            ctx.request_repaint();
        }
        match modal.inner {
            Some(Action::Choose(path)) => Some(path),
            _ => None,
        }
    }
    fn go(&mut self, ctx: &Context, path: PathBuf) {
        self.search = search::Search::new(self.mode);
        self.address = path.display().to_string();
        self.at = path.clone();
        let wake = ctx.clone();
        let mode = self.mode;
        let (tx, rx) = mpsc::channel();
        // Replacing the receiver discards late results from a previous location.
        self.pending = Some(rx);
        self.rows = Ok(vec![]);
        std::thread::spawn(move || {
            if tx.send(list(&path, mode)).is_ok() {
                wake.request_repaint();
            }
        });
    }
    fn ui(
        &mut self,
        ui: &mut egui::Ui,
        pins: &[favorites::Pin],
        drives: &[shell::Drive],
    ) -> Option<Action> {
        let screen = ui.ctx().screen_rect();
        ui.set_width((screen.width() - 48.).clamp(300., 620.));
        let (title, hint) = match self.mode {
            Mode::Compare => (
                "Compare file hash",
                "Choose a file to compare using SHA-256.",
            ),
            Mode::Application => (
                "Choose another app",
                "Browse or search for a trusted Windows application (.exe).",
            ),
            Mode::Disk => (
                "Choose disk image",
                "ISO, VHD or VHDX  ·  Review before mounting",
            ),
            Mode::Wallpaper => (
                "Choose background image",
                "PNG, JPEG, BMP, GIF, ICO or WebP",
            ),
            Mode::Archive => (
                "Add file to archive",
                "Choose a file to include in the new copy.",
            ),
            Mode::Upload => (
                "Choose file to upload",
                "Select a local file to review before uploading.",
            ),
            Mode::Folder => (
                "Choose folder",
                "Open a folder, then select it as your destination.",
            ),
        };
        ui.heading(title);
        ui.weak(hint);
        let mut next = None;
        let mut chosen = None;
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("image-places")
                .width(98.)
                .selected_text("Locations")
                .show_ui(ui, |ui| {
                    ui.weak("Drives");
                    for (path, _, _, name) in drives {
                        if ui
                            .selectable_label(
                                self.at == *path,
                                format!(
                                    "{name} ({})",
                                    path.display().to_string().trim_end_matches('\\')
                                ),
                            )
                            .clicked()
                        {
                            next = Some(path.clone());
                        }
                    }
                    ui.separator();
                    ui.weak("Favorites");
                    for pin in pins {
                        if ui
                            .selectable_label(self.at == pin.path, &pin.title)
                            .on_hover_text(pin.path.display().to_string())
                            .clicked()
                        {
                            next = Some(pin.path.clone());
                        }
                    }
                });
            if ui
                .add_enabled(self.at.parent().is_some(), egui::Button::new("↑"))
                .on_hover_text("Parent folder")
                .clicked()
            {
                next = self.at.parent().map(Path::to_owned);
            }
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.address)
                    .desired_width((ui.available_width() - 56.).max(60.))
                    .hint_text("Folder path"),
            );
            if ui.button("Go").clicked()
                || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            {
                next = Some(PathBuf::from(self.address.trim().trim_matches('"')));
            }
        });
        ui.separator();
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(result) => {
                    self.rows = result;
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.rows = Err(io::Error::other("Folder read interrupted."));
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        self.search.bar(ui, self.mode, &self.at);
        let height =
            (screen.height() - if self.search.active() { 310. } else { 270. }).clamp(82., 330.);
        ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
            ui.set_min_height(height);
            if self.search.active() {
                if let Some(hit) = self.search.list(ui) {
                    if hit.dir {
                        next = Some(hit.path)
                    } else if self.mode.accepts(&hit.path) {
                        chosen = Some(Action::Choose(hit.path))
                    }
                }
                return;
            }
            if self.pending.is_some() {
                crate::progress::busy(ui);
                return;
            }
            match &self.rows {
                Err(e) => {
                    ui.label(format!("Cannot open this folder. {e}"));
                }
                Ok(rows) if rows.is_empty() => {
                    ui.weak(match self.mode {
                        Mode::Folder => "No subfolders. You can select this folder.",
                        Mode::Application => "No folders or applications here.",
                        Mode::Disk => "No folders or disk images here.",
                        Mode::Wallpaper => "No folders or supported images here.",
                        Mode::Upload | Mode::Compare | Mode::Archive => "This folder is empty.",
                    });
                }
                Ok(rows) => {
                    egui::ScrollArea::vertical()
                        .id_salt(("disk-images", &self.at))
                        .max_height(height)
                        .show_rows(ui, 30., rows.len(), |ui, range| {
                            for row in &rows[range] {
                                ui.horizontal(|ui| {
                                    let (r, icon) = ui.allocate_exact_size(
                                        egui::vec2(20., 30.),
                                        egui::Sense::click(),
                                    );
                                    let (glyph, tint) = if row.folder {
                                        ("\u{e8b7}", Color32::GOLD)
                                    } else if self.mode == Mode::Application {
                                        ("\u{e74c}", Color32::LIGHT_BLUE)
                                    } else if self.mode == Mode::Wallpaper {
                                        ("\u{eb9f}", Color32::LIGHT_GREEN)
                                    } else if matches!(
                                        self.mode,
                                        Mode::Upload | Mode::Compare | Mode::Archive
                                    ) {
                                        ("\u{e8a5}", Color32::LIGHT_BLUE)
                                    } else {
                                        ("\u{eda2}", Color32::LIGHT_BLUE)
                                    };
                                    if !row.folder
                                        || !crate::thumbs::folders::paint(
                                            ui,
                                            &self.at.join(&row.name),
                                            r.center(),
                                            18.,
                                        )
                                    {
                                        view::symbol(ui, r.center(), glyph, 17., tint);
                                    }
                                    let button =
                                        egui::SelectableLabel::new(false, RichText::new(&row.name));
                                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                                    if ui
                                        .add_sized([ui.available_width(), 30.], button)
                                        .on_hover_text(&row.name)
                                        .clicked()
                                        || icon.clicked()
                                    {
                                        let path = self.at.join(&row.name);
                                        if row.folder {
                                            next = Some(path)
                                        } else {
                                            chosen = Some(Action::Choose(path));
                                        }
                                    }
                                });
                            }
                        });
                }
            }
        });
        ui.separator();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if self.mode == Mode::Folder && !self.search.active() {
                let ready = self.pending.is_none()
                    && self.rows.is_ok()
                    && Path::new(&self.address) == self.at
                    && next.is_none();
                if ui
                    .add_enabled(
                        ready,
                        egui::Button::new(if self.pending.is_some() || next.is_some() {
                            "Loading…"
                        } else {
                            "Select folder"
                        }),
                    )
                    .clicked()
                {
                    chosen = Some(Action::Choose(self.at.clone()));
                }
            }
            if ui.button("Cancel").clicked() {
                chosen = Some(Action::Cancel);
            }
        });
        if let Some(path) = next {
            self.go(ui.ctx(), path);
        }
        chosen
    }
}

#[cfg(test)]
pub(crate) fn click(ctx: &Context, mut draw: impl FnMut(&Context), label: &str) {
    let mut frame = |events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1440., 1100.),
                )),
                events,
                ..Default::default()
            },
            &mut draw,
        )
    };
    for _ in 0..3 {
        frame(vec![]);
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut last = None;
    let pos = loop {
        let out = frame(vec![]);
        if let Some(pos) = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() * 0.5),
            _ => None,
        }) {
            if last == Some(pos) {
                break pos;
            }
            last = Some(pos);
        }
        assert!(std::time::Instant::now() < until, "missing {label}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    for pressed in [true, false] {
        frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ]);
    }
}

#[test]
fn filters_and_invalid_paths() {
    for file in [
        "file.jpg",
        "file.JPEG",
        "test.BmP",
        "logo.ico",
        "x.WEBP",
        "x.GIF",
        "x.png",
    ] {
        assert!(Mode::Wallpaper.accepts(Path::new(file)));
        assert!(!Mode::Disk.accepts(Path::new(file)));
    }
    for file in ["x.png.txt", "no-extension", "test.zip", "test.iso.exe"] {
        assert!(Mode::Upload.accepts(Path::new(file)));
        for mode in [Mode::Folder, Mode::Disk, Mode::Wallpaper] {
            assert!(!mode.accepts(Path::new(file)));
        }
    }
    for invalid in [r"..\folder", r"\\.\C:", r"C:relative"] {
        assert!(list(Path::new(invalid), Mode::Folder).is_err());
    }
}

#[test]
fn application_picker_only_offers_executables() {
    for name in ["Writer.exe", "My App.EXE"] {
        assert!(Mode::Application.accepts(Path::new(name)));
    }
    for name in ["Writer.exe.txt", "app.cmd", "app.lnk", "app.exe.bat"] {
        assert!(!Mode::Application.accepts(Path::new(name)));
    }
}
