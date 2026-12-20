// SPDX-License-Identifier: MPL-2.0
//! Recursive filename search. Each run owns a bounded channel; replacing the
//! receiver invalidates every pending response from the previous worker.
use super::{bytes, App, Nav};
use chrono::{DateTime, Local, NaiveDate};
use eframe::egui::{self, Context, RichText};
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering::Relaxed},
    mpsc, Arc,
};
use std::time::{Duration, Instant};

const LIMIT: usize = 10_000;
const EXCLUDED: u32 = 0x400 | 0x2; // Reparse points and hidden entries.
#[derive(Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum Kind {
    #[default]
    All,
    Files,
    Folders,
    Images,
    Documents,
    Audio,
    Video,
    Archives,
}
impl Kind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::All => "All items",
            Self::Files => "Files",
            Self::Folders => "Folders",
            Self::Images => "Images",
            Self::Documents => "Documents",
            Self::Audio => "Audio",
            Self::Video => "Video",
            Self::Archives => "Archives",
        }
    }
    pub(crate) fn matches(self, dir: bool, ext: &str) -> bool {
        if dir {
            return matches!(self, Self::All | Self::Folders);
        }
        match self {
            Self::All | Self::Files => true,
            Self::Folders => false,
            Self::Images => matches!(
                ext,
                "png"
                    | "jpg"
                    | "jpeg"
                    | "bmp"
                    | "gif"
                    | "ico"
                    | "webp"
                    | "svg"
                    | "heic"
                    | "tiff"
                    | "avif"
            ),
            Self::Documents => matches!(
                ext,
                "pdf"
                    | "doc"
                    | "docx"
                    | "odt"
                    | "txt"
                    | "rtf"
                    | "md"
                    | "xls"
                    | "xlsx"
                    | "csv"
                    | "ppt"
                    | "pptx"
            ),
            Self::Audio => matches!(ext, "mp3" | "aac" | "m4a" | "wav" | "flac" | "opus" | "ogg"),
            Self::Video => matches!(ext, "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv"),
            Self::Archives => matches!(
                ext,
                "zip" | "7z" | "rar" | "tar" | "tgz" | "gz" | "bz2" | "xz"
            ),
        }
    }
}
#[derive(Default, Clone, PartialEq, Eq)]
struct Fields {
    root: String,
    name: String,
    kind: Kind,
    ext: String,
    after: String,
    before: String,
    min: String,
    max: String,
}
struct Query {
    root: PathBuf,
    name: String,
    kind: Kind,
    extensions: Vec<String>,
    after: Option<NaiveDate>,
    before: Option<NaiveDate>,
    min: Option<u64>,
    max: Option<u64>,
}
impl Fields {
    fn parse(&self) -> Result<Query, String> {
        let root = PathBuf::from(self.root.trim().trim_matches('"'));
        if !root.is_absolute() || root.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err("Enter an absolute folder path without .. components.".into());
        }
        let date = |s: &str| {
            if s.trim().is_empty() {
                Ok(None)
            } else {
                NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
                    .map(Some)
                    .map_err(|_| "Use a valid date in YYYY-MM-DD format.")
            }
        };
        let size = |s: &str| {
            if s.trim().is_empty() {
                Ok(None)
            } else {
                s.trim()
                    .parse::<u64>()
                    .ok()
                    .and_then(|n| n.checked_mul(1024))
                    .map(Some)
                    .ok_or("Enter a nonnegative whole number of KiB.")
            }
        };
        let (after, before) = (date(&self.after)?, date(&self.before)?);
        let (min, max) = (size(&self.min)?, size(&self.max)?);
        if after.zip(before).is_some_and(|(a, b)| a > b) || min.zip(max).is_some_and(|(a, b)| a > b)
        {
            return Err("The minimum must not exceed the maximum.".into());
        }
        let extensions: Vec<_> = self
            .ext
            .split(',')
            .map(|s| s.trim().trim_start_matches('.').to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        if self.kind == Kind::Folders && (!extensions.is_empty() || min.is_some() || max.is_some())
        {
            return Err("Clear the extension and size fields to find folders.".into());
        }
        Ok(Query {
            root,
            name: self.name.trim().to_lowercase(),
            kind: self.kind,
            extensions,
            after,
            before,
            min,
            max,
        })
    }
}
struct Hit {
    path: PathBuf,
    dir: bool,
    size: u64,
    date: Option<NaiveDate>,
}
impl Query {
    fn matches(&self, h: &Hit) -> bool {
        if h.dir && (!self.extensions.is_empty() || self.min.is_some() || self.max.is_some()) {
            return false;
        }
        if self.min.is_some_and(|n| h.size < n)
            || self.max.is_some_and(|n| h.size > n)
            || self.after.is_some_and(|a| h.date.is_none_or(|d| d < a))
            || self.before.is_some_and(|b| h.date.is_none_or(|d| d > b))
        {
            return false;
        }
        if !self.name.is_empty()
            && !h
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase()
                .contains(&self.name)
        {
            return false;
        }
        if self.extensions.is_empty()
            && matches!(self.kind, Kind::All | Kind::Folders | Kind::Files)
        {
            return self.kind.matches(h.dir, "");
        }
        let ext = h
            .path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        self.kind.matches(h.dir, &ext)
            && (self.extensions.is_empty() || self.extensions.contains(&ext))
    }
}
#[derive(Default)]
struct Batch {
    hits: Vec<Hit>,
    seen: usize,
    skipped: usize,
    finished: Option<String>,
}
fn walk(q: &Query, stop: &AtomicBool, mut emit: impl FnMut(Batch) -> bool) -> Result<(), String> {
    for path in q.root.ancestors() {
        if stop.load(Relaxed) {
            return Ok(());
        }
        let m = fs::symlink_metadata(path).map_err(|e| format!("{} · {e}", path.display()))?;
        if !m.is_dir() || m.file_attributes() & 0x400 != 0 {
            return Err("Choose a folder without links or junctions.".into());
        }
    }
    let mut pending = vec![q.root.clone()];
    let mut report = Batch::default();
    let mut found = 0;
    let mut last = Instant::now();
    while let Some(dir) = pending.pop() {
        if stop.load(Relaxed) {
            return Ok(());
        }
        let entries = match fs::symlink_metadata(&dir).and_then(|m| {
            if m.file_attributes() & 0x400 != 0 {
                return Err(std::io::Error::other("Junction skipped"));
            }
            fs::read_dir(&dir)
        }) {
            Ok(rows) => rows,
            Err(e) if dir == q.root => return Err(format!("{} · {e}", dir.display())),
            Err(_) => {
                report.skipped += 1;
                continue;
            }
        };
        for entry in entries {
            if stop.load(Relaxed) {
                return Ok(());
            }
            report.seen += 1;
            let Ok((path, m)) = entry.and_then(|e| Ok((e.path(), e.metadata()?))) else {
                report.skipped += 1;
                continue;
            };
            if m.file_attributes() & EXCLUDED != 0 {
                report.skipped += 1;
                continue;
            }
            if m.is_dir() {
                pending.push(path.clone());
            }
            let mut hit = Hit {
                path,
                dir: m.is_dir(),
                size: m.len(),
                date: None,
            };
            let need_date = q.before.is_some() || q.after.is_some();
            let date = || {
                m.modified()
                    .ok()
                    .map(|t| DateTime::<Local>::from(t).date_naive())
            };
            if need_date {
                hit.date = date();
            }
            if q.matches(&hit) {
                if !need_date {
                    hit.date = date();
                }
                found += 1;
                report.hits.push(hit);
                if found >= LIMIT {
                    report.finished = Some("Result limit reached. Narrow your filters.".into());
                    emit(report);
                    return Ok(());
                }
            }
            if report.hits.len() >= 128 || last.elapsed() >= Duration::from_millis(120) {
                if !emit(std::mem::take(&mut report)) {
                    return Ok(());
                }
                last = Instant::now();
            }
        }
    }
    report.finished = Some("Complete".into());
    emit(report);
    Ok(())
}

struct Worker {
    stop: Arc<AtomicBool>,
    rx: mpsc::Receiver<Batch>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}
#[derive(Default)]
pub(super) struct Search {
    pub(super) open: bool,
    focus: bool,
    fields: Fields,
    worker: Option<Worker>,
    hits: Vec<Hit>,
    seen: usize,
    skipped: usize,
    status: String,
}
impl Search {
    fn clear(&mut self) {
        self.reset();
        self.fields = Fields {
            root: std::mem::take(&mut self.fields.root),
            ..Fields::default()
        };
        self.focus = true;
    }
    fn reset(&mut self) {
        self.worker = None;
        self.hits.clear();
        self.seen = 0;
        self.skipped = 0;
        self.status.clear();
    }
    fn launch(&mut self, ctx: &Context) {
        self.reset();
        let q = match self.fields.parse() {
            Ok(q) => q,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        let (tx, rx) = mpsc::sync_channel(4);
        let flag = Arc::new(AtomicBool::new(false));
        let stop = flag.clone();
        let ui = ctx.clone();
        match std::thread::Builder::new()
            .name("orbit-search".into())
            .spawn(move || {
                let send = |batch| {
                    if tx.send(batch).is_err() {
                        return false;
                    }
                    ui.request_repaint();
                    true
                };
                if let Err(e) = walk(&q, &stop, &send) {
                    send(Batch {
                        finished: Some(e),
                        ..Batch::default()
                    });
                }
            }) {
            Ok(_) => {
                self.worker = Some(Worker { stop: flag, rx });
                self.status = "Searching…".into();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    fn poll(&mut self, ctx: &Context) {
        for _ in 0..4 {
            let Some(w) = &self.worker else {
                return;
            };
            match w.rx.try_recv() {
                Ok(b) => {
                    self.hits.extend(b.hits);
                    self.seen += b.seen;
                    self.skipped += b.skipped;
                    if let Some(message) = b.finished {
                        self.worker = None;
                        self.status = message;
                        return;
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.status = "Search stopped unexpectedly.".into();
                    return;
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    fn draw(&mut self, ctx: &Context) -> Option<PathBuf> {
        self.poll(ctx);
        let mut open = self.open;
        let mut navigate = None;
        let modal = egui::Modal::new(egui::Id::new("orbit-search")).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 60.).clamp(380., 690.));
            ui.horizontal(|ui| {
                ui.heading("Search subfolders");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        open = false;
                    }
                });
            });
            let mut clear = false;
            let old = self.fields.clone();
            let f = &mut self.fields;
            let mut run = false;
            ui.horizontal(|ui| {
                ui.label("Search in");
                ui.add(
                    egui::TextEdit::singleline(&mut f.root)
                        .hint_text(r"C:\Folder")
                        .desired_width(f32::INFINITY),
                );
            });
            ui.horizontal(|ui| {
                let input = ui.add(
                    egui::TextEdit::singleline(&mut f.name)
                        .hint_text("Name contains…")
                        .desired_width(ui.available_width() - 174.),
                );
                if self.focus {
                    input.request_focus();
                    self.focus = false;
                }
                run = ui.button("Search").clicked();
                if ui
                    .add_enabled(self.worker.is_some(), egui::Button::new("Cancel"))
                    .clicked()
                {
                    self.worker = None;
                    self.status = "Cancelled".into();
                }
                clear = ui.button("Clear").clicked();
            });
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("find-kind")
                    .selected_text(f.kind.label())
                    .show_ui(ui, |ui| {
                        for k in [
                            Kind::All,
                            Kind::Files,
                            Kind::Folders,
                            Kind::Images,
                            Kind::Documents,
                            Kind::Audio,
                            Kind::Video,
                            Kind::Archives,
                        ] {
                            ui.selectable_value(&mut f.kind, k, k.label());
                        }
                    });
                ui.label("Extensions");
                ui.add(
                    egui::TextEdit::singleline(&mut f.ext)
                        .hint_text("pdf, docx")
                        .desired_width(100.),
                );
                ui.label("Size (KiB)");
                for (s, h) in [(&mut f.min, "Min"), (&mut f.max, "Max")] {
                    ui.add(
                        egui::TextEdit::singleline(s)
                            .hint_text(h)
                            .desired_width(70.),
                    );
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Modified");
                for (s, h) in [(&mut f.after, "From"), (&mut f.before, "Through")] {
                    ui.label(h);
                    ui.add(
                        egui::TextEdit::singleline(s)
                            .hint_text("YYYY-MM-DD")
                            .desired_width(118.),
                    );
                }
            });
            if clear {
                self.clear();
            } else if old != *f {
                self.reset();
            }
            if !clear && open && (run || ctx.input(|i| i.key_pressed(egui::Key::Enter))) {
                self.launch(ctx);
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if self.worker.is_some() {
                    crate::progress::busy(ui);
                }
                ui.add(egui::Label::new(RichText::new(&self.status).strong()).truncate())
                    .on_hover_text(&self.status);
                ui.weak(format!(
                    "{} matches   ·   {} scanned   ·   {} skipped",
                    self.hits.len(),
                    self.seen,
                    self.skipped
                ))
                .on_hover_text("Hidden items, links and inaccessible paths are skipped.");
            });
            egui::ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() - 270.).clamp(110., 370.))
                .auto_shrink([false, false])
                .show_rows(ui, 46., self.hits.len(), |ui, range| {
                    let terms = [self.fields.name.trim().to_lowercase()];
                    for i in range {
                        let hit = &self.hits[i];
                        ui.allocate_ui(egui::vec2(ui.available_width(), 46.), |ui| {
                            ui.horizontal(|ui| {
                                let name =
                                    hit.path.file_name().unwrap_or_default().to_string_lossy();
                                if ui
                                    .button(if hit.dir {
                                        "Open folder"
                                    } else {
                                        "Show folder"
                                    })
                                    .clicked()
                                {
                                    navigate = if hit.dir {
                                        Some(hit.path.clone())
                                    } else {
                                        hit.path.parent().map(Path::to_owned)
                                    };
                                }
                                ui.vertical(|ui| {
                                    let info = if hit.dir {
                                        "Folder".into()
                                    } else {
                                        bytes(hit.size)
                                    };
                                    let date = hit.date.map(|d| d.to_string()).unwrap_or_default();
                                    ui.add(
                                        egui::Label::new({
                                            let font = egui::FontId::proportional(14.);
                                            let mut job = crate::matches::job(
                                                &name,
                                                &terms,
                                                font.clone(),
                                                ui.visuals().strong_text_color(),
                                            );
                                            job.append(
                                                &format!("    ·    {info}    {date}"),
                                                0.,
                                                egui::TextFormat::simple(
                                                    font,
                                                    ui.visuals().text_color(),
                                                ),
                                            );
                                            job
                                        })
                                        .truncate(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(hit.path.display().to_string())
                                                .small()
                                                .weak(),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(hit.path.display().to_string());
                                });
                            });
                        });
                    }
                });
        });
        if !open || navigate.is_some() || modal.should_close() {
            self.open = false;
            self.reset();
        }
        navigate
    }
}
impl App {
    pub(super) fn open_search(&mut self) {
        let tab = &self.tabs[self.panes[self.active]];
        let root = if tab.home() {
            std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_default()
        } else {
            tab.at.clone()
        };
        let s = &mut self.search;
        s.reset();
        s.fields.root = root.to_string_lossy().into_owned();
        s.open = true;
        s.focus = true;
    }
    pub(super) fn search_folder(&mut self, path: &Path) {
        self.open_search();
        self.search.fields.root = path.to_string_lossy().into_owned();
    }
    pub(super) fn search_ui(&mut self, ctx: &Context) {
        if self.search.open {
            if let Some(path) = self.search.draw(ctx) {
                self.go(self.panes[self.active], path, Nav::Open, ctx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "OrbitSearch-{}-{t}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            fs::create_dir(root.join("Nested")).unwrap();
            fs::write(root.join("Nested/Über.JPG"), [0; 2048]).unwrap();
            fs::write(root.join("notes.txt"), [1; 1024]).unwrap();
            Self(root)
        }
        fn fields(&self) -> Fields {
            Fields {
                root: self.0.to_string_lossy().into_owned(),
                ..Default::default()
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    #[test]
    fn clear_cancels_unfiltered_live_search_and_keeps_scope() {
        let root = Fixture::new();
        let ctx = Context::default();
        let mut s = Search {
            fields: root.fields(),
            ..Default::default()
        };
        s.launch(&ctx);
        let flag = s.worker.as_ref().unwrap().stop.clone();
        s.clear();
        assert!(flag.load(Relaxed));
        s.poll(&ctx);
        assert!(s.worker.is_none() && s.status.is_empty() && s.hits.is_empty());
        assert_eq!(s.fields.root, root.fields().root);
    }
    #[test]
    fn modal_fits_narrow_window_and_escape_dismisses() {
        let ctx = Context::default();
        let mut s = Search {
            open: true,
            ..Default::default()
        };
        s.hits = (0..60)
            .map(|i| Hit {
                path: PathBuf::from(format!("{}-{i}.txt", "Long name ".repeat(50))),
                dir: false,
                size: 1,
                date: None,
            })
            .collect();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 530.));
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        for _ in 0..3 {
            let _ = ctx.run(input.clone(), |ctx| {
                s.draw(ctx);
            });
        }
        let rect = ctx
            .memory(|m| m.area_rect(egui::Id::new("orbit-search")))
            .unwrap();
        assert!(screen.contains_rect(rect), "{rect:?}");
        assert!(s.open);
        input.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        });
        let _ = ctx.run(input, |ctx| {
            s.draw(ctx);
        });
        assert!(!s.open && s.hits.is_empty());
    }
    #[test]
    fn nested_unicode_match_and_inclusive_filters() {
        let root = Fixture::new();
        let day = DateTime::<Local>::from(
            fs::metadata(root.0.join("Nested/Über.JPG"))
                .unwrap()
                .modified()
                .unwrap(),
        )
        .date_naive()
        .to_string();
        let fields = Fields {
            name: "ÜBER".into(),
            kind: Kind::Images,
            ext: ".JPG, png".into(),
            min: "2".into(),
            max: "2".into(),
            before: day.clone(),
            after: day,
            ..root.fields()
        };
        let mut hits = vec![];
        walk(&fields.parse().unwrap(), &AtomicBool::new(false), |b| {
            hits.extend(b.hits);
            true
        })
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, root.0.join("Nested/Über.JPG"));
    }
    #[test]
    fn invalid_ranges_and_overflow_rejected() {
        let root = Fixture::new();
        for f in [
            Fields {
                min: "10".into(),
                max: "2".into(),
                ..root.fields()
            },
            Fields {
                min: u64::MAX.to_string(),
                ..root.fields()
            },
            Fields {
                before: "2025-02-29".into(),
                ..root.fields()
            },
            Fields {
                kind: Kind::Folders,
                ext: "txt".into(),
                ..root.fields()
            },
            Fields {
                after: "2025-04-04".into(),
                before: "2025-04-03".into(),
                ..root.fields()
            },
            Fields {
                root: "relative".into(),
                ..Default::default()
            },
        ] {
            assert!(f.parse().is_err());
        }
    }
    #[test]
    fn cancel_prevents_traversal_and_close_drops_queued_result() {
        let root = Fixture::new();
        let stop = Arc::new(AtomicBool::new(true));
        walk(&root.fields().parse().unwrap(), &stop, |_| {
            panic!("cancelled run emitted matches")
        })
        .unwrap();
        stop.store(false, Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        tx.send(Batch {
            seen: 999,
            ..Default::default()
        })
        .unwrap();
        let mut search = Search {
            worker: Some(Worker {
                stop: stop.clone(),
                rx,
            }),
            ..Default::default()
        };
        search.reset();
        assert!(stop.load(Relaxed));
        assert!(tx.send(Batch::default()).is_err());
        search.poll(&Context::default());
        assert_eq!(search.seen, 0);
    }
    #[test]
    fn real_worker_replacement_ignores_old_matches() {
        let root = Fixture::new();
        let ctx = Context::default();
        let mut search = Search {
            fields: root.fields(),
            ..Default::default()
        };
        search.launch(&ctx);
        search.fields.kind = Kind::Folders;
        search.launch(&ctx);
        let until = Instant::now() + Duration::from_secs(5);
        while search.worker.is_some() && Instant::now() < until {
            search.poll(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(search.status, "Complete");
        assert_eq!(search.seen, 3);
        assert_eq!(search.hits.len(), 1);
        assert_eq!(search.hits[0].path, root.0.join("Nested"));
    }
}
