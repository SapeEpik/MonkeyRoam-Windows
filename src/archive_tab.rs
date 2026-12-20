// SPDX-License-Identifier: MPL-2.0
//! Virtual archive tabs share the file manager's preview and drag infrastructure.
use super::*;
use crate::Action;

pub(crate) struct Materialized {
    root: PathBuf,
    files: Vec<PathBuf>,
    preview: bool,
}
impl Drop for Materialized {
    fn drop(&mut self) {
        let dir = self.root.clone();
        let _ = thread::Builder::new()
            .name("archive-cleanup".into())
            .spawn(move || {
                for _ in 0..10 {
                    if fs::remove_dir_all(&dir).is_ok() {
                        return;
                    }
                    thread::sleep(Duration::from_millis(250));
                }
            });
    }
}
fn id() -> Result<u128> {
    Ok(unsafe { windows::Win32::System::Com::CoCreateGuid() }
        .map_err(io::Error::other)?
        .to_u128())
}

fn replace_zip(
    path: &Path,
    stamp: Option<Vec<(PathBuf, Stamp)>>,
    draft: &write::Draft,
    base: &[Item],
    p: &Progress,
) -> Result<PathBuf> {
    use windows::{
        core::PCWSTR,
        Win32::Storage::FileSystem::{ReplaceFileW, REPLACE_FILE_FLAGS},
    };
    if !stamp
        .as_ref()
        .is_some_and(|s| s.len() == 1 && s[0].0 == path)
        || volumes::base(path) != path
        || Format::from_path(path) != Some(Format::Zip)
    {
        return Err(bad("Use Save as for multipart archives."));
    }
    let guard = Stamp::guard(stamp)?;
    let parent = path.parent().ok_or_else(|| bad("Missing parent folder"))?;
    let _pin = transfer::pin_dir(parent)?;
    let n = id()?;
    let next = parent.join(format!(".monkeyroam-{n:032x}.zip"));
    let backup = parent.join(format!("MonkeyRoam-backup-{n:032x}.zip"));
    draft.save(Some((path, base, "")), &next, &write::Options::default(), p)?;
    if let Err(e) = p.check() {
        let _ = fs::remove_file(next);
        return Err(e);
    }
    // ReplaceFile preserves security metadata and retains the old file at a
    // unique backup path. Release the reader only when all paths are ready.
    let [a, b, c] = [path, next.as_path(), backup.as_path()].map(transfer::file_path);
    drop(guard);
    unsafe {
        ReplaceFileW(
            PCWSTR(a.as_ptr()),
            PCWSTR(b.as_ptr()),
            PCWSTR(c.as_ptr()),
            REPLACE_FILE_FLAGS(0),
            None,
            None,
        )
    }
    .map_err(|e| {
        bad(&format!(
            "ZIP replacement failed ({e}). Check {} and {} before retrying.",
            backup.display(),
            next.display()
        ))
    })?;
    Ok(backup)
}

impl Panel {
    pub(crate) fn active(&self) -> bool {
        self.open && !self.creating
    }
    pub(crate) fn modal(&self) -> bool {
        self.open && (self.creating || self.picker.is_some())
    }
    pub(crate) fn title(&self) -> String {
        model::label(&self.paths[0])
    }
    pub(crate) fn can_preview(&self) -> bool {
        self.ready && !self.editing
    }
    pub(crate) fn preview_path(&self) -> Option<&PathBuf> {
        self.material
            .as_ref()
            .filter(|m| m.preview && self.can_preview())?
            .files
            .first()
    }
    pub(crate) fn lease(&self) -> Option<Arc<Materialized>> {
        self.material.clone()
    }
    pub(crate) fn dragging(&self) -> bool {
        self.dragging
    }
    pub(crate) fn take_drag(&mut self) -> Option<Vec<PathBuf>> {
        if !self.dragging {
            return None;
        }
        let files = self.material.as_ref()?.files.clone();
        self.dragging = false;
        self.held = false;
        Some(files)
    }
    pub(crate) fn export_result(&mut self, result: std::result::Result<bool, String>) {
        match result {
            Ok(true) => self.status = "Copy handed to Windows.".into(),
            Ok(false) => self.status = "Drag cancelled.".into(),
            Err(e) => self.error = e,
        }
    }
    pub(super) fn crumbs(&mut self, ui: &mut Ui) {
        let mut next = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(self.folder.is_empty(), self.title())
                .on_hover_text(self.paths[0].display().to_string())
                .clicked()
            {
                next = Some(String::new())
            }
            let mut prefix = String::new();
            for name in self.folder.split('/').filter(|s| !s.is_empty()) {
                ui.weak("›");
                if !prefix.is_empty() {
                    prefix.push('/')
                }
                prefix.push_str(name);
                if ui.selectable_label(prefix == self.folder, name).clicked() {
                    next = Some(prefix.clone())
                }
            }
        });
        if let Some(folder) = next {
            self.folder = folder;
            self.query.clear();
            self.material = None;
            self.rebuild();
        }
    }
    pub(super) fn begin_edit(&mut self) {
        if self.editing {
            return;
        }
        self.material = None;
        self.editing = true;
        self.base = self.rows.clone();
        self.draft = write::Draft::original(&self.base);
        self.extract_dest = self.dest.clone();
        self.options.format = self.fmt;
        self.dest = format!("{} - edited{}", self.dest, self.fmt.ext());
        self.selected.clear();
        self.error.clear();
        self.status.clear();
    }
    pub(crate) fn add_paths(&mut self, paths: Vec<PathBuf>, ctx: &Context) {
        if self.fmt == Format::Rar
            || !self.ready
            || self.busy()
            || self.exporting
            || self.replacement
            || self.rename.is_some()
        {
            self.error = "Open a writable archive before adding files. RAR is read only.".into();
            return;
        }
        self.begin_edit();
        let prefix = self.prefix();
        self.launch(ctx, "Checking additions", move |p| {
            write::Draft::scan(&paths, &prefix, p).map(Output::Added)
        });
    }
    pub(super) fn direct(&self) -> bool {
        self.editing
            && !self.locked
            && self.key.is_empty()
            && self.fmt == Format::Zip
            && volumes::base(&self.paths[0]) == self.paths[0]
            && self.stamp.as_ref().is_some_and(|s| s.len() == 1)
    }
    pub(super) fn replace(&mut self, ctx: &Context) {
        self.replacement = false;
        if !self.direct() {
            return;
        }
        let path = self.paths[0].clone();
        let stamp = self.stamp.clone();
        let draft = self.draft.clone();
        let base = self.base.clone();
        self.launch(ctx, "Verifying ZIP before replacement", move |p| {
            replace_zip(&path, stamp, &draft, &base, p).map(Output::Replaced)
        });
    }
    pub(super) fn prepare(&mut self, row: Item, drag: bool, ctx: &Context) {
        self.error.clear();
        self.status.clear();
        let mut selected = if drag && self.selected.contains(&row.name) {
            self.selected.clone()
        } else {
            HashSet::from([row.name.clone()])
        };
        self.held = drag;
        self.drop_tab = None;
        if drag {
            self.selected = selected.clone();
        }
        let all = selected.clone();
        selected.retain(|n| !n.match_indices('/').any(|(i, _)| all.contains(&n[..i])));
        let ext = Path::new(&row.name)
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let preview = selected.len() == 1
            && !row.dir
            && row.size <= 128 * 1024 * 1024
            && (matches!(
                ext.as_str(),
                "png"
                    | "jpg"
                    | "jpeg"
                    | "bmp"
                    | "gif"
                    | "webp"
                    | "pdf"
                    | "txt"
                    | "log"
                    | "json"
                    | "csv"
                    | "md"
                    | "rs"
            ) || crate::document::supports(&ext)
                || crate::music::supports(&ext)
                || crate::media::video(&ext));
        if !drag && !preview {
            self.material = None;
            self.status = "Extract this type or files over 128 MiB to view them.".into();
            return;
        }
        if self.material.as_ref().is_some_and(|m| {
            selected.len() == 1
                && m.files.len() == 1
                && selected
                    .iter()
                    .all(|n| m.files.contains(&m.root.join(n.replace('/', "\\"))))
        }) {
            self.dragging = drag;
            return;
        }
        self.material = None;
        let path = self.paths[0].clone();
        let stamp = self.stamp.clone();
        let key = self.key.clone();
        let rows = self.rows.clone();
        self.launch(
            ctx,
            if drag {
                "Preparing copy · keep holding to drag"
            } else {
                "Reading preview"
            },
            move |p| {
                let _guard = Stamp::guard(stamp)?;
                let root = std::env::temp_dir().join(format!("MonkeyRoam-archive-{:032x}", id()?));
                unpack(&path, &root, &rows, &selected, &key, p)?;
                let files = selected
                    .iter()
                    .map(|n| root.join(n.replace('/', "\\")))
                    .collect();
                Ok(Output::Prepared(
                    Arc::new(Materialized {
                        root,
                        files,
                        preview,
                    }),
                    drag,
                ))
            },
        );
    }
}

impl App {
    fn park_archive(&mut self) {
        if self.archive.active() {
            self.archive.dragging = false;
            self.archive_tabs.push(std::mem::take(&mut self.archive));
        }
    }
    pub(crate) fn browse_archive(&mut self, path: PathBuf, ctx: &Context) {
        if let Some(i) = self.archive_tabs.iter().position(|p| p.paths[0] == path) {
            self.activate_archive(i);
        } else {
            self.park_archive();
            self.archive.start(vec![path], false, ctx);
        }
    }
    pub(crate) fn activate_archive(&mut self, n: usize) {
        if n >= self.archive_tabs.len() || self.archive.busy() {
            return;
        }
        self.devices.park();
        self.shelf.park();
        self.bin.park();
        self.park_settings();
        self.drag = None;
        self.focus = None;
        self.park_archive();
        self.archive = self.archive_tabs.remove(n);
    }
    pub(crate) fn close_archive(&mut self, n: usize) {
        if n < self.archive_tabs.len() {
            if self.archive_tabs[n].editing {
                self.activate_archive(n);
                self.archive.error = "Save or discard your edits before closing.".into();
            } else {
                self.archive_tabs.remove(n);
            }
        } else if self.archive.active() {
            if self.archive.busy() {
                self.archive.progress.cancel.store(true, Relaxed);
            } else if self.archive.editing {
                self.archive.error = "Save or discard your edits before closing.".into();
            } else {
                self.archive = Panel::default();
            }
        }
    }
    pub(crate) fn archive_tab(&mut self, ctx: &Context, action: Option<Action>) {
        use Action::*;
        let modal = self.archive.modal();
        self.archive.preview_enabled =
            self.preview && ctx.available_rect().width() > 490. && !self.demo;
        if self.archive.held && ctx.input(|i| i.pointer.primary_released()) {
            self.archive.drop_tab = ctx
                .data(|d| d.get_temp::<usize>(egui::Id::new("hover-tab")))
                .and_then(|n| self.tabs.get(n))
                .filter(|t| !t.home() && !t.unavailable && t.pending.is_none())
                .map(|t| t.at.clone());
            self.archive.held = false;
            self.archive.dragging = false;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape) || !i.focused) {
            self.archive.held = false;
            self.archive.dragging = false;
            self.archive.drop_tab = None;
        }
        self.archive_ui(ctx);
        if modal || !self.archive.active() || self.archive.modal() {
            return;
        }
        if !self.archive.busy()
            && self.archive.material.is_some()
            && !ctx.input(|i| i.pointer.primary_down())
        {
            self.archive.dragging = false;
            if let Some(dir) = self.archive.drop_tab.take() {
                self.archive.dest = dir
                    .join(
                        Path::new(&self.archive.dest)
                            .file_name()
                            .unwrap_or_default(),
                    )
                    .display()
                    .to_string();
                self.archive.status =
                    "Review the destination below and choose Extract selected.".into();
            }
        }
        let action = action.or_else(|| {
            ctx.input(|i| {
                if i.modifiers.ctrl && i.key_pressed(egui::Key::W) {
                    Some(CloseArchive(self.archive_tabs.len()))
                } else if i.modifiers.ctrl && i.key_pressed(egui::Key::T) {
                    Some(New)
                } else if i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp) {
                    Some(Up)
                } else if i.key_pressed(egui::Key::Escape) {
                    Some(Back)
                } else {
                    None
                }
            })
        });
        if let Some(op) = action {
            if self.archive.busy() {
                if matches!(op, Back | CloseArchive(_)) {
                    self.archive.progress.cancel.store(true, Relaxed);
                }
                return;
            }
            match op {
                Back if self.archive.replacement => self.archive.replacement = false,
                Back if self.archive.rename.is_some() => self.archive.rename = None,
                Back if self.archive.exporting => self.archive.exporting = false,
                Up | Back if !self.archive.folder.is_empty() => {
                    self.archive.folder = self
                        .archive
                        .folder
                        .rsplit_once('/')
                        .map_or(String::new(), |(p, _)| p.into());
                    self.archive.material = None;
                    self.archive.query.clear();
                    self.archive.rebuild();
                }
                Back => self.park_archive(),
                Up | Forward => {}
                Refresh if !self.archive.editing => {
                    let p = self.archive.paths[0].clone();
                    self.archive.start(vec![p], false, ctx);
                }
                Refresh => {}
                Preview => self.preview = !self.preview,
                ArchiveTab(_) | CloseArchive(_) | ToggleSidebar | FocusMode | CloseDevice
                | CloseShelf | CloseSettings | CloseBin | Close(_) | MoveTab(..) | PinTab(_) => {
                    self.act(op, ctx)
                }
                _ => {
                    self.park_archive();
                    self.act(op, ctx)
                }
            }
            ctx.request_repaint()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_stages_only_selected_subtree_and_replacement_rejects_stale_input() {
        let dir = std::env::temp_dir().join(format!("MonkeyRoam-drag-{:032x}", id().unwrap()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("sample.zip");
        let mut zip = ZipWriter::new(File::create_new(&path).unwrap());
        for name in ["folder/a.txt", "other.txt"] {
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )
            .unwrap();
            zip.write_all(b"sample").unwrap();
        }
        drop(zip.finish().unwrap());
        let ctx = Context::default();
        let mut panel = Panel::default();
        panel.start(vec![path.clone()], false, &ctx);
        let poll = |p: &mut Panel| {
            let start = std::time::Instant::now();
            while p.busy() {
                p.poll(&ctx);
                assert!(start.elapsed().as_secs() < 8);
                thread::sleep(Duration::from_millis(5));
            }
            assert!(p.error.is_empty(), "{}", p.error);
        };
        poll(&mut panel);
        panel.prepare(panel.visible[0].clone(), true, &ctx);
        poll(&mut panel);
        let files = panel.take_drag().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(fs::read(files[0].join("a.txt")).unwrap(), b"sample");
        assert!(!files[0].parent().unwrap().join("other.txt").exists());
        assert!(panel.take_drag().is_none());
        panel.begin_edit();
        fs::write(&path, b"changed").unwrap();
        assert!(replace_zip(
            &path,
            panel.stamp.clone(),
            &panel.draft,
            &panel.base,
            &Progress::default()
        )
        .is_err());
        assert_eq!(fs::read(&path).unwrap(), b"changed");
        fs::remove_dir_all(dir).unwrap();
    }
}
