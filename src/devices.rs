// SPDX-License-Identifier: MPL-2.0
//! Device object IDs belong to one WPD session. Keep them out of filesystem paths.
use crate::{
    archive, egui, model,
    picker::{Mode, Picker},
    transfer, view, Action, App, Context, TabState,
};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read, Result, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc, Arc,
    },
    time::Duration,
};
mod assets;
mod wpd;
pub(crate) use assets::{thumbnail, Local};
fn error(s: impl Into<String>) -> io::Error {
    io::Error::other(s.into())
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Item {
    id: String,
    pub name: String,
    folder: bool,
    media: bool,
    pub size: Option<u64>,
    pub free: Option<u64>,
    modified: u64,
}
impl Item {
    pub fn disk(&self) -> bool {
        self.id.to_ascii_lowercase().contains("wpdbusenum")
    }
    fn folder(id: String, name: String) -> Self {
        Self {
            id,
            name,
            folder: true,
            media: false,
            size: None,
            free: None,
            modified: 0,
        }
    }
}
#[derive(Default)]
struct Job {
    guard: archive::Progress,
    bytes: AtomicU64,
    total: AtomicU64,
    processed: AtomicU64,
}
impl Job {
    fn check(&self) -> Result<()> {
        if self.guard.cancel.load(Relaxed) {
            Err(error("Cancelled"))
        } else {
            Ok(())
        }
    }
}
trait Source {
    fn list(&self, parent: &str, job: &Job) -> Result<Vec<Item>>;
    fn reader(&self, id: &str) -> Result<Box<dyn Read>>;
}
const LIMIT: usize = 100_000;
fn copy_stream(mut src: impl Read, mut out: impl Write, size: u64, job: &Job) -> Result<()> {
    let mut buf = vec![0; 128 * 1024];
    let mut left = size;
    loop {
        job.check()?;
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        left = left
            .checked_sub(n as u64)
            .ok_or_else(|| error("File grew during transfer"))?;
        out.write_all(&buf[..n])?;
        job.bytes.fetch_add(n as u64, Relaxed);
    }
    if left != 0 {
        return Err(error(
            "Incomplete file. Check the connection and try again.",
        ));
    }
    out.flush()?;
    job.check()
}
fn import(
    source: &impl Source,
    items: Vec<Item>,
    dest: &Path,
    media: bool,
    job: &Job,
) -> Result<()> {
    let mut stack: Vec<_> = items.into_iter().map(|r| (r, PathBuf::new(), 0)).collect();
    let mut seen = HashSet::new();
    let mut plan = Vec::new();
    let mut names = HashSet::new();
    while let Some((r, mut relative, depth)) = stack.pop() {
        job.check()?;
        if !seen.insert(r.id.clone()) || depth > 64 || seen.len() + stack.len() > LIMIT {
            return Err(error(
                "Repeated object or too many items. Choose a smaller folder.",
            ));
        }
        if media && !r.folder && !r.media {
            continue;
        }
        model::validate_leaf(&r.name).map_err(error)?;
        relative.push(&r.name);
        if !names.insert(relative.to_string_lossy().to_uppercase()) {
            return Err(error(
                "Duplicate Windows filenames. Import them separately.",
            ));
        }
        if r.folder {
            let children = source.list(&r.id, job)?;
            if children.len() + seen.len() + stack.len() > LIMIT {
                return Err(error("Choose a smaller folder"));
            }
            stack.extend(
                children
                    .into_iter()
                    .map(|child| (child, relative.clone(), depth + 1)),
            );
            if media {
                continue;
            }
        } else if r.size.is_none() {
            return Err(error(format!(
                "Device did not report the size of {}",
                r.name
            )));
        }
        plan.push((r, relative));
    }
    if plan.is_empty() {
        return Err(error(if media {
            "No photos or videos found here."
        } else {
            "Select items to copy."
        }));
    }
    let size = transfer::checked_bytes(
        plan.iter()
            .filter(|(r, _)| !r.folder)
            .filter_map(|(r, _)| r.size),
    )?;
    job.total.store(size, Relaxed);
    let parent = transfer::checked(
        dest.parent()
            .ok_or_else(|| error("Choose an import location"))?,
    )?;
    transfer::require_space(&parent, size, transfer::available(&parent))?;
    archive::stage(dest, true, &job.guard, |tmp, _| {
        let _root = transfer::pin_dir(tmp)?;
        let mut made = HashSet::new();
        for (r, relative) in plan {
            job.check()?;
            let mut path = tmp.to_owned();
            let mut locks = vec![];
            let folders = if r.folder {
                relative.as_path()
            } else {
                relative.parent().unwrap()
            };
            for part in folders.components() {
                path.push(part);
                if made.insert(path.clone()) {
                    std::fs::create_dir(&path)?
                }
                locks.push(transfer::pin_dir(&path)?);
            }
            if !r.folder {
                let stream = source.reader(&r.id)?;
                let mut file = File::create_new(tmp.join(relative))?;
                copy_stream(stream, &mut file, r.size.unwrap(), job)?;
                file.sync_all()?;
                job.processed.fetch_add(1, Relaxed);
            }
        }
        Ok(())
    })
}
enum Request {
    Read(assets::ReadTask),
    List(Vec<Item>),
    Import(Vec<Item>, PathBuf, bool),
    Create(Vec<Item>, String, bool),
    Send(Vec<Item>, PathBuf),
}
enum Response {
    Rows(Vec<Item>, Vec<Item>),
    Imported(PathBuf),
    Created(String),
    Sent,
}
struct Worker {
    tx: mpsc::Sender<(Request, Arc<Job>)>,
    rx: mpsc::Receiver<Result<Response>>,
}
impl Worker {
    fn new(ctx: Context) -> Self {
        let (tx, requests) = mpsc::channel::<(Request, Arc<Job>)>();
        let (reply, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _com = match wpd::Apartment::new() {
                Ok(c) => c,
                Err(e) => {
                    let _ = reply.send(Err(e));
                    ctx.request_repaint();
                    return;
                }
            };
            let mut session = None;
            while let Ok((req, job)) = requests.recv() {
                if let Request::Read(task) = req {
                    task.perform(session.as_ref(), &job);
                    ctx.request_repaint();
                    continue;
                }
                let result = (|| {
                    job.check()?;
                    match req {
                        Request::Read(_) => unreachable!(),
                        Request::List(path) => {
                            let device = &path[0].id;
                            if session
                                .as_ref()
                                .is_none_or(|s: &wpd::Device| s.id != *device)
                            {
                                session = Some(wpd::Device::open(device)?)
                            }
                            let rows = session.as_ref().unwrap().list(parent_id(&path), &job)?;
                            job.check()?;
                            Ok(Response::Rows(path, rows))
                        }
                        Request::Import(rows, dest, media) => {
                            import(
                                session
                                    .as_ref()
                                    .ok_or_else(|| error("Reconnect the device"))?,
                                rows,
                                &dest,
                                media,
                                &job,
                            )?;
                            Ok(Response::Imported(dest))
                        }
                        Request::Create(path, name, folder) => {
                            let d = session
                                .as_ref()
                                .filter(|s| path.len() > 1 && s.id == path[0].id)
                                .ok_or_else(|| error("Choose a device folder"))?;
                            d.create(parent_id(&path), &name, folder, &job)?;
                            Ok(Response::Created(name))
                        }
                        Request::Send(path, file) => {
                            session
                                .as_ref()
                                .filter(|s| s.id == path[0].id)
                                .ok_or_else(|| error("Reconnect the device"))?
                                .send(parent_id(&path), &file, &job)?;
                            Ok(Response::Sent)
                        }
                    }
                })();
                if reply.send(result).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self { tx, rx }
    }
}
fn parent_id(path: &[Item]) -> &str {
    if path.len() == 1 {
        "DEVICE"
    } else {
        &path.last().unwrap().id
    }
}

#[derive(Default)]
pub(crate) struct Panel {
    pub open: bool,
    assets: assets::Assets,
    menu: Option<egui::Pos2>,
    menu_fresh: bool,
    creating: Option<Creation>,
    worker: Option<Worker>,
    job: Option<Arc<Job>>,
    operation: &'static str,
    path: Vec<Item>,
    rows: Vec<Item>,
    files: Files,
    tab: TabState,
    forward: Vec<Vec<Item>>,
    picker: Option<Picker>,
    upload: bool,
    media: bool,
    review: Option<PathBuf>,
    name: String,
    status: String,
    problem: String,
    saved: Option<PathBuf>,
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.cancel()
    }
}
impl Panel {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    fn cancel(&self) {
        if let Some(job) = &self.job {
            job.guard.cancel.store(true, Relaxed)
        }
    }
    pub fn displaying(&self, item: &Item) -> bool {
        self.active() && self.path.first().is_some_and(|d| d.id == item.id)
    }
    pub fn title(&self) -> Option<&str> {
        self.path.first().map(|d| d.name.as_str())
    }
    pub fn active(&self) -> bool {
        self.tab == TabState::Active
    }
    pub fn park(&mut self) {
        self.menu = None;
        if self.active() {
            self.tab = TabState::Background
        }
    }
    pub fn activate(&mut self) {
        if self.title().is_some() {
            self.tab = TabState::Active
        }
    }
    pub fn close(&mut self) {
        if self.busy() {
            self.cancel()
        } else {
            *self = Self::default()
        }
    }
    pub fn start(&mut self, ctx: &Context, device: Item) {
        *self = Self::default();
        self.path.push(device);
        self.worker = Some(Worker::new(ctx.clone()));
        self.go(self.path.clone());
    }
    fn run(&mut self, request: Request) {
        if self.busy() {
            return;
        }
        self.assets.cancel();
        self.problem.clear();
        self.status.clear();
        self.saved = None;
        self.operation = match &request {
            Request::List(_) => "Reading folder",
            Request::Read(_) => unreachable!(),
            Request::Import(..) => "Importing",
            Request::Create(_, _, true) => "Creating folder",
            Request::Create(_, _, false) => "Creating file",
            Request::Send(..) => "Sending file",
        };
        let job = Arc::new(Job::default());
        if self
            .worker
            .as_ref()
            .is_some_and(|w| w.tx.send((request, job.clone())).is_ok())
        {
            self.job = Some(job)
        } else {
            self.problem = "Device service unavailable. Close and reopen Portable devices.".into()
        }
    }
    fn go(&mut self, path: Vec<Item>) {
        if !path.is_empty() {
            self.run(Request::List(path))
        }
    }
    fn up(&mut self) {
        if self.path.len() > 1 && !self.busy() {
            self.forward.push(self.path.clone());
            self.go(self.path[..self.path.len() - 1].to_vec())
        }
    }
    pub(crate) fn poll(&mut self, ctx: &Context) {
        if !self.busy() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        let result = match self.worker.as_ref().unwrap().rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(error("Device worker stopped. Reopen Portable devices.")),
            Ok(v) => v,
        };
        let job = self.job.take().unwrap();
        match result {
            Err(e) => {
                self.problem = if job.guard.cancel.load(Relaxed) {
                    "Cancelled".into()
                } else {
                    e.to_string()
                }
            }
            Ok(Response::Rows(path, rows)) => {
                let same = path == self.path;
                self.path = path;
                self.rows = rows;
                self.assets = Default::default();
                self.files.install(&self.rows, same);
            }
            Ok(Response::Imported(dest)) => {
                self.status = format!(
                    "Imported {} files into {}",
                    job.processed.load(Relaxed),
                    dest.display()
                );
                self.saved = Some(dest);
                self.files.0.selected.clear()
            }
            Ok(Response::Created(name)) => {
                self.go(self.path.clone());
                self.status = format!("Created {name}");
            }
            Ok(Response::Sent) => {
                self.go(self.path.clone());
                self.status = "File sent to device.".into()
            }
        }
    }
    fn choose(&mut self, upload: bool, media: bool) {
        self.upload = upload;
        self.media = media;
        self.picker = Some(if upload {
            Picker::file(Mode::Upload, "")
        } else {
            Picker::folder("")
        });
    }
    fn chosen(&self) -> Vec<Item> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                self.files.0.selected.contains(i)
                    || (self.media && self.files.0.selected.is_empty())
            })
            .map(|(_, r)| r.clone())
            .collect()
    }
    fn confirm(&mut self, ui: &mut egui::Ui, path: PathBuf) {
        ui.heading(if self.upload {
            "Send file"
        } else if self.media {
            "Import photos and videos"
        } else {
            "Copy to PC"
        });
        ui.add(egui::Label::new(path.display().to_string()).truncate())
            .on_hover_text(path.display().to_string());
        if self.upload {
            ui.label(format!(
                "To  ·  {}",
                self.path
                    .iter()
                    .map(|r| r.name.as_str())
                    .collect::<Vec<_>>()
                    .join("  /  ")
            ));
            ui.weak("Requires a writable device. Existing names are skipped. A disconnected device may retain an incomplete file.");
        } else {
            if self.files.0.selected.is_empty() {
                ui.label("All photos and videos in this folder and its subfolders");
            } else {
                ui.label(format!(
                    "{} selected items, including subfolders",
                    self.files.0.selected.len()
                ));
            }
            ui.horizontal(|ui| {
                ui.label("New folder");
                ui.text_edit_singleline(&mut self.name);
            });
            ui.weak("Originals stay on the device.");
        }
        ui.horizontal(|ui| {
            if ui.button("Back").clicked() {
                self.review = None
            }
            if ui
                .add_enabled(
                    self.upload || model::validate_leaf(&self.name).is_ok(),
                    egui::Button::new(if self.upload { "Send" } else { "Import" }),
                )
                .clicked()
            {
                self.review = None;
                if self.upload {
                    self.run(Request::Send(self.path.clone(), path))
                } else {
                    let items = self.chosen();
                    self.run(Request::Import(items, path.join(&self.name), self.media))
                }
            }
        });
    }

    fn browser(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let mut op = None;
        if let Some(job) = &self.job {
            ui.horizontal(|ui| {
                ui.strong(if job.guard.cancel.load(Relaxed) {
                    "Cancelling…"
                } else {
                    self.operation
                });
                if ui.button("Cancel").clicked() {
                    self.cancel()
                }
            });
            crate::progress::bar(
                ui,
                self.operation,
                job.bytes.load(Relaxed),
                job.total.load(Relaxed),
                true,
            );
            ui.weak(format!(
                "{} files  ·  {}",
                job.processed.load(Relaxed),
                model::bytes(job.bytes.load(Relaxed))
            ));
            return None;
        }
        if let Some(path) = self.review.clone() {
            self.confirm(ui, path);
            return None;
        }
        self.assets.opening(ui);
        let mut navigate = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button("Devices").clicked() {
                op = Some(Action::Devices)
            }
            if ui
                .add_enabled(self.path.len() > 1, egui::Button::new("↑  Up"))
                .clicked()
            {
                op = Some(Action::Back)
            }
            for (i, d) in self.path.iter().enumerate() {
                if i > 0 {
                    ui.weak("›");
                }
                if ui
                    .selectable_label(i + 1 == self.path.len(), &d.name)
                    .clicked()
                {
                    navigate = Some(self.path[..=i].to_vec())
                }
            }
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            view::device_controls(ui, &mut self.files.0);
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.files.0.query)
                        .hint_text("Filter files")
                        .desired_width(165.),
                )
                .changed()
            {
                self.files.0.filter()
            }
            if ui.button("Select visible").clicked() {
                self.files
                    .0
                    .selected
                    .extend(self.files.0.visible.iter().copied())
            }
            if ui
                .button("Preview")
                .on_hover_text("Toggle preview  ·  Space")
                .clicked()
            {
                op = Some(Action::Preview)
            }
            if ui.button("Clear").clicked() {
                self.files.0.selected.clear()
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!(
                "{} items  ·  {} selected",
                self.files.0.visible.len(),
                self.files.0.selected.len()
            ));
            if ui
                .add_enabled(
                    !self.files.0.selected.is_empty(),
                    egui::Button::new("Copy to PC…"),
                )
                .clicked()
            {
                self.choose(false, false)
            }
            if ui
                .add_enabled(
                    !self.rows.is_empty(),
                    egui::Button::new("Import photos and videos…"),
                )
                .clicked()
            {
                self.choose(false, true)
            }
            if self.path.len() > 1 {
                let new = ui.button("New  ▾");
                if new.clicked() {
                    self.menu_fresh = true;
                    self.menu = Some(new.rect.left_bottom())
                }
            }
            if self.path.len() > 1 && ui.button("Send file…").clicked() {
                self.choose(true, false)
            }
        });
        if !self.problem.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, &self.problem);
        }
        if self.rows.is_empty() && self.path.len() == 1 || !self.problem.is_empty() {
            ui.weak("Unlock the device and allow file or photo access. Refresh or reconnect from Devices.");
        }
        if !self.status.is_empty() {
            ui.horizontal_wrapped(|ui| {
                if let Some(p) = &self.saved {
                    if ui.button("Open import folder").clicked() {
                        op = Some(Action::Open(p.clone()))
                    }
                }
                ui.weak(&self.status);
            });
        }
        ui.separator();
        let focus = self.creating.is_some()
            || self.menu.is_some()
            || ui.ctx().wants_keyboard_input()
            || ui.ctx().memory(|m| m.any_popup_open());
        if !focus
            && !self.open
            && self.picker.is_none()
            && !view::move_cursor(&mut self.files.0, ui.ctx())
        {
            self.files.0.typeahead(ui.ctx());
        }
        let key = ui.input(|i| {
            if focus || self.open || self.picker.is_some() {
                None
            } else if i.key_pressed(egui::Key::Enter) {
                Some(0)
            } else if i.modifiers.ctrl && i.key_pressed(egui::Key::A) {
                Some(1)
            } else if i.key_pressed(egui::Key::Backspace) {
                Some(2)
            } else if i.key_pressed(egui::Key::F5) {
                Some(3)
            } else {
                None
            }
        });
        let bounds = ui.available_rect_before_wrap();
        self.assets.begin_frame(ui.ctx());
        let action = view::device_listing(ui, &mut self.files.0);
        self.request_thumbnail(ui.ctx());
        if self.path.len() > 1 && self.creating.is_none() && !self.open && self.picker.is_none() {
            if ui.rect_contains_pointer(bounds) && ui.input(|i| i.pointer.secondary_clicked()) {
                self.menu_fresh = true;
                self.menu = ui.input(|i| i.pointer.interact_pos());
            }
            if !focus
                && ui
                    .input(|i| i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(egui::Key::N))
            {
                self.begin_creation(true)
            }
        }
        if key == Some(1) {
            self.files
                .0
                .selected
                .extend(self.files.0.visible.iter().copied())
        }
        if key == Some(2) {
            op = Some(Action::Back)
        }
        if key == Some(3) {
            op = Some(Action::Refresh)
        }
        let opened = if let Some(Action::Open(p)) = action {
            self.files.0.rows.iter().position(|r| r.path == p)
        } else if key == Some(0) {
            self.files.0.selected.first().copied()
        } else {
            None
        };
        if let Some(i) = opened {
            if self.rows[i].folder {
                let mut path = self.path.clone();
                path.push(self.rows[i].clone());
                navigate = Some(path)
            } else {
                self.problem.clear();
                self.status.clear();
                self.assets.open = Some(i);
                ui.ctx().request_repaint();
            }
        }
        if let Some(path) = navigate {
            self.forward.clear();
            self.go(path)
        }
        op
    }
}
const VIRTUAL: &str = "orbit:wpd";
pub(crate) fn virtual_path(p: &Path) -> bool {
    p.starts_with(VIRTUAL)
}
struct Files(model::Tab);
impl Default for Files {
    fn default() -> Self {
        Self(model::Tab::new(VIRTUAL.into()))
    }
}
impl Files {
    fn install(&mut self, rows: &[Item], same: bool) {
        let data = rows
            .iter()
            .enumerate()
            .map(|(i, r)| model::FileRow {
                availability: crate::cloud::State::Local,
                path: Path::new(VIRTUAL).join(i.to_string()),
                name: r.name.clone(),
                lower: r.name.to_lowercase(),
                dir: r.folder,
                len: r.size.unwrap_or_default(),
                date: r
                    .modified
                    .checked_sub(116_444_736_000_000_000)
                    .and_then(|n| chrono::DateTime::from_timestamp((n / 10_000_000) as i64, 0))
                    .map_or_else(|| "—".into(), |d| d.format("%Y-%m-%d  %H:%M").to_string()),
                modified: r.modified,
                kind: if r.folder {
                    "Folder".into()
                } else {
                    Path::new(&r.name)
                        .extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_uppercase()
                },
            })
            .collect();
        self.0.selected.clear();
        if !same {
            self.0.query.clear();
            self.0.position.scroll = 0.;
        }
        self.0.arrive(VIRTUAL.into(), model::Nav::Initial, data)
    }
}
#[derive(Default)]
pub(crate) struct Directory {
    pub items: Vec<Item>,
    pending: Option<mpsc::Receiver<Result<Vec<Item>>>>,
    last: Option<std::time::Instant>,
    error: String,
    query: String,
}
impl Directory {
    pub fn refresh(&mut self, ctx: &Context) {
        self.query.clear();
        self.last = None;
        self.update(ctx)
    }
    pub fn update(&mut self, ctx: &Context) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok(Ok(items)) => {
                    self.items = items;
                    self.error.clear()
                }
                Ok(Err(e)) => self.error = e.to_string(),
                Err(_) => self.error = "Device discovery stopped".into(),
            }
            self.pending = None;
            self.last = Some(std::time::Instant::now())
        }
        let interval = Duration::from_secs(12);
        if let Some(left) = self.last.and_then(|t| interval.checked_sub(t.elapsed())) {
            ctx.request_repaint_after(left);
            return;
        }
        let force = self.last.is_none();
        let previous = self.items.clone();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let _com = wpd::Apartment::new()?;
                let mut devices = wpd::devices()?;
                for d in &mut devices {
                    if !force {
                        if let Some(old) =
                            previous.iter().find(|r| r.id == d.id && r.size.is_some())
                        {
                            d.size = old.size;
                            d.free = old.free;
                            continue;
                        }
                    }
                    if let Ok(roots) = wpd::Device::inspect(&d.id)
                        .and_then(|dev| dev.list("DEVICE", &Job::default()))
                    {
                        let caps: Vec<_> =
                            roots.iter().filter_map(|r| r.free.zip(r.size)).collect();
                        if !caps.is_empty() {
                            d.free = caps.iter().try_fold(0u64, |sum, r| sum.checked_add(r.0));
                            d.size = caps.iter().try_fold(0u64, |sum, r| sum.checked_add(r.1))
                        }
                    }
                }
                Ok(devices)
            })();
            let _ = tx.send(result);
            ctx.request_repaint()
        });
    }
}
impl App {
    pub(crate) fn device_chooser(&mut self, ctx: &Context) {
        let mut close = false;
        let mut picked = None;
        let modal = egui::Modal::new("portable-devices".into())
            .frame(
                egui::Frame::popup(&ctx.style())
                    .corner_radius(16)
                    .inner_margin(16),
            )
            .show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 86.).clamp(390., 820.));
                ui.horizontal(|ui| {
                    ui.heading("Phones and cameras");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = ui.button("Close").clicked()
                    });
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Refresh").clicked() {
                        self.directory.refresh(ctx)
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.directory.query)
                            .hint_text("Filter devices")
                            .desired_width(190.),
                    );
                    if self.directory.pending.is_some() {
                        crate::progress::busy(ui);
                    }
                });
                if !self.directory.error.is_empty() {
                    ui.colored_label(ui.visuals().warn_fg_color, &self.directory.error);
                }
                ui.add_space(10.);
                egui::ScrollArea::vertical()
                    .max_height(ctx.screen_rect().height() * 0.55)
                    .show(ui, |ui| {
                        picked =
                            view::device_cards(ui, &self.directory.items, &self.directory.query);
                    });
                if self.directory.items.is_empty() && self.directory.pending.is_none() {
                    ui.label("No portable devices found");
                }
                ui.weak("Unlock your device and allow USB file or photo transfer.");
            });
        if close || modal.should_close() {
            self.devices.open = false
        }
        if let Some(d) = picked {
            self.act(Action::Device(d), ctx)
        }
    }
    pub(crate) fn device_tab(&mut self, ctx: &Context, action: Option<Action>) {
        use Action::*;
        let tab = self.panes[self.active];
        self.drag = None;
        let layout = (self.tabs[tab].layout, self.tabs[tab].tile_size);
        (self.devices.files.0.layout, self.devices.files.0.tile_size) = layout;
        let intent = egui::CentralPanel::default()
            .frame(view::device_frame())
            .show(ctx, |ui| self.devices.browser(ui))
            .inner;
        let changed = (self.devices.files.0.layout, self.devices.files.0.tile_size);
        if changed != layout {
            self.select_layout(changed.0, changed.1)
        }
        if self.devices.creation_ui(ctx) {
            return;
        }
        if self.devices.open {
            self.device_chooser(ctx);
            return;
        }
        if self.devices.picker.is_some() {
            if let Some(path) = Picker::show(
                &mut self.devices.picker,
                ctx,
                &self.tabs[tab].at,
                &self.favorites.pins,
                &self.drives,
            ) {
                self.devices.name = if self.devices.media {
                    "Camera import"
                } else {
                    "Device import"
                }
                .into();
                self.devices.review = Some(path);
            }
            return;
        }
        let ctx_wants_text = ctx.wants_keyboard_input();
        let keys = ctx.input(|i| {
            if !ctx_wants_text && i.key_pressed(egui::Key::Space) {
                Some(Preview)
            } else if i.key_pressed(egui::Key::F3) {
                Some(QuickLook)
            } else if i.modifiers.ctrl && i.key_pressed(egui::Key::W) {
                Some(CloseDevice)
            } else if i.modifiers.ctrl && i.key_pressed(egui::Key::T) {
                Some(New)
            } else if i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft) {
                Some(Back)
            } else if i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight) {
                Some(Forward)
            } else {
                None
            }
        });
        if let Some(op) = intent.or(action).or(keys) {
            match op {
                Preview => self.preview = !self.preview,
                QuickLook => self.look.open = !self.look.open,
                Back if self.devices.review.is_some() => self.devices.review = None,
                Back if self.devices.path.len() > 1 => self.devices.up(),
                Back => self.act(Devices, ctx),
                Forward => {
                    if !self.devices.busy() {
                        if let Some(path) = self.devices.forward.pop() {
                            self.devices.go(path)
                        }
                    }
                }
                Refresh => self.devices.go(self.devices.path.clone()),
                ToggleSidebar | FocusMode | OpenBin | Shelf | Personalize | CloseDevice
                | CloseShelf | CloseSettings | CloseBin | Close(_) | MoveTab(..) | PinTab(_)
                | Devices | DeviceTab | ArchiveTab(_) | CloseArchive(_) => self.act(op, ctx),
                _ => {
                    self.devices.park();
                    self.act(op, ctx)
                }
            }
            ctx.request_repaint()
        }
    }
}
#[cfg(test)]
mod tests;

struct Creation {
    folder: bool,
    name: String,
    focus: bool,
}
fn check_name(name: &str, rows: &[Item]) -> Result<()> {
    model::validate_leaf(name).map_err(error)?;
    if name.encode_utf16().count() > 255 {
        return Err(error("Choose a shorter name."));
    }
    let key = name.to_uppercase();
    if rows.iter().any(|r| r.name.to_uppercase() == key) {
        return Err(error("This name already exists. Choose another name."));
    }
    Ok(())
}
impl Panel {
    fn begin_creation(&mut self, folder: bool) {
        self.menu = None;
        self.creating = Some(Creation {
            folder,
            name: if folder { "New folder" } else { "New file.txt" }.into(),
            focus: true,
        });
    }
    fn creation_ui(&mut self, ctx: &Context) -> bool {
        if let Some(pos) = self.menu {
            let origin = pos.min(ctx.screen_rect().max - egui::vec2(310., 168.));
            let menu = egui::Area::new("device-new-menu".into())
                .order(egui::Order::Foreground)
                .fixed_pos(origin)
                .constrain(true)
                .sense(egui::Sense::hover())
                .show(ctx, |ui| {
                    view::floating::frame(ctx).show(ui, |ui| {
                        ui.set_width(290.);
                        ui.spacing_mut().item_spacing.y = 0.;
                        view::floating::header(ui, "folder", &self.location(), "Portable device");
                        for (folder, title, g) in
                            [(true, "New folder", "folder"), (false, "New file", "file")]
                        {
                            if view::floating::row(ui, g, title, "", true) {
                                self.begin_creation(folder)
                            }
                        }
                    });
                });
            if (!std::mem::take(&mut self.menu_fresh) && menu.response.clicked_elsewhere())
                || ctx.input(|i| i.key_pressed(egui::Key::Escape))
            {
                self.menu = None
            }
            return true;
        }
        if self.creating.is_none() {
            return false;
        }
        let location = self.location();
        let Some(form) = self.creating.as_mut() else {
            return false;
        };
        let mut submit = false;
        let mut cancel = false;
        let modal = egui::Modal::new("device-create".into())
            .frame(
                egui::Frame::popup(&ctx.style())
                    .inner_margin(18)
                    .corner_radius(14),
            )
            .show(ctx, |ui| {
                ui.set_width(390.);
                ui.heading(if form.folder {
                    "New folder"
                } else {
                    "New file"
                });
                ui.add(egui::Label::new(egui::RichText::new(location).weak()).truncate());
                ui.add_space(8.);
                let mut edit = egui::TextEdit::singleline(&mut form.name)
                    .desired_width(f32::INFINITY)
                    .show(ui);
                if form.focus {
                    edit.response.request_focus();
                    let end = if form.folder {
                        form.name.len()
                    } else {
                        form.name.find('.').unwrap_or(form.name.len())
                    };
                    edit.state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(end),
                        )));
                    edit.state.store(ctx, edit.response.id);
                    form.focus = false;
                }
                let result = check_name(&form.name, &self.rows);
                if let Err(e) = &result {
                    ui.colored_label(ui.visuals().warn_fg_color, e.to_string());
                } else if !form.folder {
                    ui.weak("Creates an empty file. Include its extension.");
                }
                ui.add_space(8.);
                ui.horizontal(|ui| {
                    cancel = ui.button("Cancel").clicked();
                    submit = result.is_ok()
                        && (ui
                            .add(egui::Button::new(
                                egui::RichText::new("Create").color(view::accent()),
                            ))
                            .clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    if result.is_err() {
                        ui.add_enabled(false, egui::Button::new("Create"));
                    }
                });
            });
        if cancel || modal.should_close() {
            self.creating = None
        } else if submit {
            let form = self.creating.take().unwrap();
            self.run(Request::Create(self.path.clone(), form.name, form.folder))
        }
        true
    }
}
