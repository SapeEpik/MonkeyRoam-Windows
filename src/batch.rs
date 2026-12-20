// SPDX-License-Identifier: MPL-2.0
//! Same-folder batch renames. Never rename through a stale file path.
//! Freeze proposals at review, then reopen and verify every checked source
//! before applying any change. Windows renames the exact verified handles.
use super::{
    egui,
    model::{label, target},
    send, App, Msg,
};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::windows::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        FileRenameInfo, GetFileInformationByHandle, SetFileInformationByHandle,
        BY_HANDLE_FILE_INFORMATION, FILE_RENAME_INFO,
    },
};

#[derive(Clone, Debug)]
struct Row {
    path: PathBuf,
    dir: bool,
    modified: u64,
    len: u64,
    original: Result<Identity, String>,
    name: String,
    checked: bool,
}

#[derive(Default)]
struct Rule {
    prefix: String,
    suffix: String,
    find: String,
    replace: String,
}
impl Rule {
    fn propose(&self, row: &Row) -> String {
        let original = label(&row.path);
        let extension = if row.dir {
            None
        } else {
            row.path.extension().and_then(|e| e.to_str())
        };
        let (stem, ext) = if let Some(ext) = extension {
            original.split_at(original.len() - ext.len() - 1)
        } else {
            (original.as_str(), "")
        };
        let body = if self.find.is_empty() {
            stem.to_owned()
        } else {
            stem.replace(&self.find, &self.replace)
        };
        format!("{}{body}{}{ext}", self.prefix, self.suffix)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    volume: u32,
    index: (u32, u32),
    created: u64,
    modified: u64,
    len: u64,
    directory: bool,
}

fn identity(handle: &File) -> Result<Identity, String> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the File holds this handle live and info is writable.
    unsafe { GetFileInformationByHandle(HANDLE(handle.as_raw_handle()), &mut info) }
        .map_err(|e| e.to_string())?;
    let m = handle.metadata().map_err(|e| e.to_string())?;
    if m.file_attributes() & 0x400 != 0 || (!m.is_dir() && !m.is_file()) {
        return Err("Links and special entries cannot be batch renamed.".into());
    }
    if info.nFileIndexHigh == 0 && info.nFileIndexLow == 0 {
        return Err("File identity unavailable.".into());
    }
    Ok(Identity {
        volume: info.dwVolumeSerialNumber,
        index: (info.nFileIndexHigh, info.nFileIndexLow),
        created: m.creation_time(),
        modified: m.last_write_time(),
        len: m.len(),
        directory: m.is_dir(),
    })
}
fn handle(path: &Path, apply: bool, folder_guard: bool) -> Result<File, String> {
    let access = 0x80 | if apply { 0x10000 } else { 0 }; // FILE_READ_ATTRIBUTES and optional DELETE
    OpenOptions::new()
        .access_mode(access)
        .share_mode(if folder_guard {
            3
        } else if apply {
            1
        } else {
            7
        })
        .custom_flags(0x02200000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
        .open(path)
        .map_err(|e| e.to_string())
}
fn guard_folder(folder: &Path) -> Result<Vec<File>, String> {
    if !folder.is_absolute()
        || folder
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err("Open a folder without parent traversal first.".into());
    }
    let mut pins = Vec::new();
    for dir in folder.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if dir.file_name().is_some() {
            check_leaf(dir)?;
        }
        let guard = handle(dir, false, true)?;
        if !identity(&guard)?.directory {
            return Err("Expected a folder.".into());
        }
        pins.push(guard);
    }
    Ok(pins)
}

fn check_leaf(path: &Path) -> Result<(), String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("Expected a valid Unicode file name.")?;
    if name.ends_with(['.', ' ']) || name.contains([':', '\0']) {
        return Err("Unsafe Windows file name.".into());
    }
    Ok(())
}

fn snapshot(folder: &Path, rows: &mut [Row]) -> Result<(), String> {
    let _guards = guard_folder(folder)?;
    for row in rows {
        fn capture(row: &Row, folder: &Path) -> Result<Identity, String> {
            if row.path.parent() != Some(folder) {
                return Err("Expected a direct child of the selected folder.".into());
            }
            check_leaf(&row.path)?;
            let id = identity(&handle(&row.path, false, false)?)?;
            if id.modified != row.modified
                || id.directory != row.dir
                || (!row.dir && id.len != row.len)
            {
                return Err("Source changed. Refresh and retry.".into());
            }
            Ok(id)
        }
        row.original = capture(row, folder);
        if row.original.is_err() {
            row.checked = false;
        }
    }
    Ok(())
}

#[derive(Debug)]
struct Rename {
    row: Row,
    id: Identity,
}
type Review = Result<Vec<Rename>, Vec<(usize, String)>>;
fn check_name(folder: &Path, row: &Row) -> Result<PathBuf, String> {
    check_leaf(&row.path)?;
    if row.path.parent() != Some(folder) || row.path.to_str().is_none() {
        return Err("Expected a valid Unicode name in this folder.".into());
    }
    if row.name.encode_utf16().count() > 255 {
        return Err("Name exceeds 255 UTF-16 units.".into());
    }
    if folder.join(&row.name).as_os_str().encode_wide().count() > 32766 {
        return Err("Target path is too long.".into());
    }
    let to = target(folder, &row.name)?;
    match std::fs::symlink_metadata(&to) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(to),
        Err(e) => Err(e.to_string()),
        Ok(_) => Err("Target exists.".into()),
    }
}
fn review(folder: &Path, rows: &[Row]) -> Review {
    let _guards = guard_folder(folder).map_err(|msg| vec![(usize::MAX, msg)])?;
    let mut names = HashMap::new();
    let mut plan = Vec::new();
    let mut errors = Vec::new();
    for (i, row) in rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.checked && r.name != label(&r.path))
    {
        if let Some(other) = names.insert(row.name.to_uppercase(), i) {
            errors.push((other, "Duplicate target.".into()));
            errors.push((i, "Duplicate target.".into()));
            continue;
        }
        let check = || -> Result<Identity, String> {
            check_name(folder, row)?;
            let id = identity(&handle(&row.path, false, false)?)?;
            if &id != row.original.as_ref().map_err(Clone::clone)? {
                return Err("Source changed. Refresh and retry.".into());
            }
            Ok(id)
        };
        match check() {
            Ok(id) => plan.push(Rename {
                row: row.clone(),
                id,
            }),
            Err(reason) => errors.push((i, reason)),
        }
    }
    if !errors.is_empty() {
        Err(errors)
    } else if plan.is_empty() {
        Err(vec![(
            usize::MAX,
            "Select at least one changed name.".into(),
        )])
    } else {
        Ok(plan)
    }
}

fn rename(handle: &File, to: &Path) -> Result<(), String> {
    let mut name = crate::transfer::file_path(to);
    name.pop();
    if name.len() > 32766 {
        return Err("Target path is too long.".into());
    }
    // An aligned, zeroed variable-sized FILE_RENAME_INFO. Both
    // ReplaceIfExists and RootDirectory stay zero. Never overwrite.
    let bytes = std::mem::size_of::<FILE_RENAME_INFO>() + 2 * name.len();
    let mut buffer = vec![0u64; bytes.div_ceil(8)];
    let raw = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: the buffer includes space for the complete UTF-16 tail,
    // remains live across this synchronous call, and holds no Rust references.
    unsafe {
        (*raw).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*raw).FileName).cast(),
            name.len(),
        );
        SetFileInformationByHandle(
            HANDLE(handle.as_raw_handle()),
            FileRenameInfo,
            raw.cast(),
            bytes as u32,
        )
    }
    .map_err(|e| e.to_string())
}

fn apply(folder: &Path, plan: &[Rename]) -> Result<(), String> {
    let _guards = guard_folder(folder)?;
    let mut locked = Vec::new();
    for op in plan {
        let path = &op.row.path;
        let to = check_name(folder, &op.row).map_err(|e| format!("{}: {e}", op.row.name))?;
        let file = handle(path, true, false).map_err(|e| format!("{}: {e}", label(path)))?;
        if identity(&file)? != op.id {
            return Err(format!(
                "{} changed after review. No names changed.",
                label(path)
            ));
        }
        locked.push((file, to));
    }
    for (i, (file, to)) in locked.iter().enumerate() {
        if let Err(e) = rename(file, to) {
            return Err(format!(
                "{i} of {} renamed. Stopped at {}: {e}",
                plan.len(),
                label(to)
            ));
        }
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Batch {
    pub(super) open: bool,
    folder: PathBuf,
    selection: Option<Vec<Row>>,
    rows: Vec<Row>,
    rule: Rule,
    loading: Option<Receiver<Result<Vec<Row>, String>>>,
    checking: Option<Receiver<Review>>,
    ready: Option<Vec<Rename>>,
    errors: HashMap<usize, String>,
    message: String,
}
impl Batch {
    fn begin(&mut self, ctx: &egui::Context, mut rows: Vec<Row>) {
        let folder = self.folder.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        match std::thread::Builder::new()
            .name("orbit-rename-selection".into())
            .spawn(move || {
                let result = snapshot(&folder, &mut rows).map(|_| rows);
                let _ = tx.send(result);
                ctx.request_repaint();
            }) {
            Ok(_) => self.loading = Some(rx),
            Err(e) => self.message = e.to_string(),
        }
    }
    fn verify(&mut self, ctx: &egui::Context) {
        let rows = self.rows.clone();
        let folder = self.folder.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.errors.clear();
        self.message.clear();
        match std::thread::Builder::new()
            .name("orbit-rename-review".into())
            .spawn(move || {
                let _ = tx.send(review(&folder, &rows));
                ctx.request_repaint();
            }) {
            Ok(_) => self.checking = Some(rx),
            Err(e) => self.message = e.to_string(),
        }
    }
    fn poll(&mut self) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(Ok(rows)) => self.rows = rows,
                Ok(Err(reason)) => self.message = reason,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.message = "Selection check interrupted.".into()
                }
                Err(mpsc::TryRecvError::Empty) => return,
            }
            self.loading = None;
        }
        if let Some(rx) = &self.checking {
            match rx.try_recv() {
                Ok(Ok(plan)) => self.ready = Some(plan),
                Ok(Err(errors)) => {
                    self.errors = errors.into_iter().collect();
                    self.message = self.errors.remove(&usize::MAX).unwrap_or_else(|| {
                        format!(
                            "{} conflicting or invalid rows. Correct or uncheck them.",
                            self.errors.len()
                        )
                    });
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.message = "Review interrupted. Try again.".into()
                }
                Err(mpsc::TryRecvError::Empty) => return,
            }
            self.checking = None;
        }
    }
}

impl App {
    pub(super) fn open_batch(&mut self) {
        let t = &self.tabs[self.panes[self.active]];
        if self.busy
            || self.transferring()
            || self.dialog.is_some()
            || t.pending.is_some()
            || t.unavailable
            || t.home()
        {
            self.notice = "Open an available folder and wait for file operations to finish.".into();
            return;
        }
        let rows: Vec<_> = t
            .visible
            .iter()
            .filter(|i| t.selected.contains(i))
            .map(|&i| {
                let r = &t.rows[i];
                Row {
                    path: r.path.clone(),
                    dir: r.dir,
                    modified: r.modified,
                    len: r.len,
                    original: Err("Selection has not been verified.".into()),
                    name: r.name.clone(),
                    checked: true,
                }
            })
            .collect();
        if rows.is_empty() {
            self.notice = "Select files or folders to batch rename.".into();
            return;
        }
        self.batch = Batch {
            open: true,
            folder: t.at.clone(),
            selection: Some(rows),
            ..Default::default()
        };
    }

    pub(super) fn batch_ui(&mut self, ctx: &egui::Context) {
        let blocked = self.busy || self.transferring() || self.demo;
        let batch = &mut self.batch;
        if !batch.open {
            return;
        }
        if let Some(rows) = batch.selection.take() {
            batch.begin(ctx, rows);
        }
        batch.poll();
        let mut accept = false;
        let mut dismiss = false;
        let modal = egui::Modal::new(egui::Id::new("batch-rename")).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 72.).clamp(390., 710.));
            ui.heading("Batch rename");
            ui.add(egui::Label::new(batch.folder.display().to_string()).truncate());
            let h = (ctx.screen_rect().height() - 360.).clamp(100., 390.);
            if let Some(ready) = &batch.ready {
                ui.label("Only these names will change. Existing targets are never overwritten.");
                egui::ScrollArea::vertical()
                    .id_salt("review")
                    .max_height(h)
                    .show_rows(ui, 24., ready.len(), |ui, range| {
                        for i in range {
                            let row = &ready[i].row;
                            ui.columns(2, |cols| {
                                let old = label(&row.path);
                                cols[0]
                                    .add(egui::Label::new(&old).truncate())
                                    .on_hover_text(old);
                                cols[1]
                                    .add(egui::Label::new(&row.name).truncate())
                                    .on_hover_text(&row.name);
                            });
                        }
                    });
                ui.separator();
                ui.label("If a later rename fails, earlier changes remain. No automatic undo.");
                let n = ready.len();
                ui.horizontal(|ui| {
                    if ui.button("Back to editing").clicked() {
                        batch.ready = None;
                    }
                    accept = ui
                        .add_enabled(!blocked, egui::Button::new(format!("Confirm {n} changes")))
                        .clicked();
                });
            } else if batch.loading.is_some() {
                ui.horizontal(|ui| {
                    crate::progress::busy(ui);
                    ui.label("Verifying the selected files…");
                });
            } else if batch.rows.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &batch.message);
            } else if batch.checking.is_some() {
                ui.horizontal(|ui| {
                    crate::progress::busy(ui);
                    ui.label("Checking names and source files…");
                });
            } else {
                let mut changed = false;
                let rule = &mut batch.rule;
                ui.label("Changing a rule resets manual edits. Rules preserve file extensions.");
                ui.columns(2, |cols| {
                    for (i, (field, hint)) in [
                        (&mut rule.find, "Find literal text"),
                        (&mut rule.replace, "Replace with"),
                        (&mut rule.prefix, "Prefix"),
                        (&mut rule.suffix, "Suffix"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        changed |= cols[i % 2]
                            .add(
                                egui::TextEdit::singleline(field)
                                    .hint_text(hint)
                                    .desired_width(f32::INFINITY)
                                    .char_limit(255),
                            )
                            .changed();
                    }
                });
                if changed {
                    for row in &mut batch.rows {
                        row.name = rule.propose(row);
                    }
                }
                ui.horizontal(|ui| {
                    for (title, state) in [("Select all", true), ("Select none", false)] {
                        if ui.small_button(title).clicked() {
                            changed = true;
                            for row in &mut batch.rows {
                                row.checked = state && row.original.is_ok();
                            }
                        }
                    }
                    ui.weak("Unchanged names are skipped.");
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("draft")
                    .max_height(h)
                    .show_rows(ui, 32., batch.rows.len(), |ui, range| {
                        for i in range {
                            let row = &mut batch.rows[i];
                            ui.horizontal(|ui| {
                                if row.original.is_err() {
                                    ui.disable();
                                }
                                changed |= ui.checkbox(&mut row.checked, "").changed();
                                let old = label(&row.path);
                                let w = ui.available_width() * 0.32;
                                ui.add_sized([w, 25.], egui::Label::new(&old).truncate())
                                    .on_hover_text(old);
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut row.name)
                                            .id_salt(("rename", i))
                                            .desired_width(w * 1.23)
                                            .char_limit(255),
                                    )
                                    .changed();
                                if let Some(error) =
                                    row.original.as_ref().err().or_else(|| batch.errors.get(&i))
                                {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(error)
                                                .color(ui.visuals().error_fg_color),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(error);
                                }
                            });
                        }
                    });
                if changed {
                    batch.errors.clear();
                    batch.message.clear();
                }
                if !batch.message.is_empty() {
                    ui.colored_label(ui.visuals().error_fg_color, &batch.message);
                }
                let n = batch
                    .rows
                    .iter()
                    .filter(|r| r.checked && r.name != label(&r.path))
                    .count();
                if ui
                    .add_enabled(n > 0, egui::Button::new(format!("Review {n} changes")))
                    .clicked()
                {
                    batch.verify(ctx);
                }
            }
            if blocked {
                ui.weak("Applying changes is unavailable in demos or during file operations.");
            }
            dismiss = ui.button("Cancel").clicked();
        });
        if dismiss || modal.should_close() {
            *batch = Batch::default();
            return;
        }
        if accept && !blocked {
            if let Some(plan) = batch.ready.take() {
                let folder = batch.folder.clone();
                *batch = Batch::default();
                self.busy = true;
                let tx = self.tx.clone();
                send(self.tx.clone(), ctx.clone(), move || {
                    let result = apply(&folder, &plan);
                    if result.is_ok() {
                        let _ = tx.send(Msg::Relocated(
                            plan.iter()
                                .map(|r| (r.row.path.clone(), folder.join(&r.row.name)))
                                .collect(),
                        ));
                    }
                    Msg::Done(result, vec![folder])
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "orbit-rename-{}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn item(&self, name: &str, next: &str) -> Row {
            let path = self.0.join(name);
            fs::write(&path, name).unwrap();
            Row {
                modified: fs::metadata(&path).unwrap().last_write_time(),
                len: fs::metadata(&path).unwrap().len(),
                original: identity(&handle(&path, false, false).unwrap()),
                path,
                dir: false,
                name: next.into(),
                checked: true,
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn rule_keeps_last_extension_and_dotted_directory() {
        let f = Fixture::new();
        let mut row = f.item("Draft.v2.txt", "");
        let rule = Rule {
            find: "Draft".into(),
            replace: "東京".into(),
            prefix: "A-".into(),
            suffix: "-01".into(),
        };
        assert_eq!(rule.propose(&row), "A-東京.v2-01.txt");
        row.dir = true;
        assert_eq!(rule.propose(&row), "A-東京.v2.txt-01");
    }
    #[test]
    fn preview_is_read_only_and_only_checked_changes_are_applied() {
        let f = Fixture::new();
        let a = f.item("one.txt", "first.txt");
        let mut b = f.item("two.txt", "first.txt");
        b.checked = false;
        let c = f.item("three", "three");
        let dir = f.0.join("folder");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("inside"), "data").unwrap();
        let d = Row {
            modified: fs::metadata(&dir).unwrap().last_write_time(),
            len: 0,
            original: identity(&handle(&dir, false, false).unwrap()),
            path: dir.clone(),
            dir: true,
            name: "東京 🚀".into(),
            checked: true,
        };
        let plan = review(&f.0, &[a, b, c, d]).unwrap();
        assert_eq!(plan.len(), 2);
        assert!(f.0.join("one.txt").exists() && dir.exists());
        apply(&f.0, &plan).unwrap();
        assert_eq!(
            fs::read_to_string(f.0.join("first.txt")).unwrap(),
            "one.txt"
        );
        assert_eq!(fs::read_to_string(f.0.join("two.txt")).unwrap(), "two.txt");
        assert_eq!(fs::read_to_string(f.0.join("three")).unwrap(), "three");
        assert_eq!(
            fs::read_to_string(f.0.join("東京 🚀/inside")).unwrap(),
            "data"
        );
        assert!(!f.0.join("one.txt").exists() && !dir.exists());
    }
    #[test]
    fn reports_both_duplicate_rows_and_invalid_windows_names() {
        let f = Fixture::new();
        let a = f.item("first", "Same");
        let mut b = f.item("second", "SAME");
        let errors = review(&f.0, &[a.clone(), b.clone()]).unwrap_err();
        assert_eq!(errors.len(), 2);
        for name in [
            "first",
            "../outside",
            "NUL.txt",
            "bad:name",
            "trailing.",
            "",
        ] {
            b.name = name.into();
            assert!(review(&f.0, std::slice::from_ref(&b)).is_err());
        }
        assert!(a.path.exists() && b.path.exists());
    }
    #[test]
    fn source_replaced_after_preview_stops_whole_plan() {
        let f = Fixture::new();
        let a = f.item("one", "first");
        let b = f.item("two", "second");
        let plan = review(&f.0, &[a, b]).unwrap();
        fs::rename(f.0.join("two"), f.0.join("retained")).unwrap();
        fs::write(f.0.join("two"), "new").unwrap();
        assert!(apply(&f.0, &plan).is_err());
        assert_eq!(fs::read_to_string(f.0.join("two")).unwrap(), "new");
        assert!(f.0.join("one").exists());
        assert!(!f.0.join("first").exists() && !f.0.join("second").exists());
    }
    #[test]
    fn replacement_before_review_with_matching_size_and_timestamp_is_rejected() {
        let f = Fixture::new();
        let mut row = f.item("one", "first");
        let modified = fs::metadata(&row.path).unwrap().modified().unwrap();
        row.original = Err("not yet verified".into());
        snapshot(&f.0, std::slice::from_mut(&mut row)).unwrap();
        assert!(row.original.is_ok());
        fs::rename(&row.path, f.0.join("original")).unwrap();
        let mut replacement = File::create(&row.path).unwrap();
        std::io::Write::write_all(&mut replacement, b"two").unwrap();
        replacement.set_modified(modified).unwrap();
        drop(replacement);
        assert_eq!(
            fs::metadata(&row.path).unwrap().last_write_time(),
            row.modified
        );
        assert!(review(&f.0, &[row]).is_err());
        assert_eq!(fs::read(f.0.join("one")).unwrap(), b"two");
        assert!(!f.0.join("first").exists());
    }
    #[test]
    fn rejects_alias_sources_and_oversize_targets_before_apply() {
        let f = Fixture::new();
        let row = f.item("one", "first");
        let mut rows = vec![row.clone(), row.clone(), row.clone()];
        rows[0].path = f.0.join("one.");
        rows[1].path = f.0.join("one ");
        rows[2].len += 1;
        snapshot(&f.0, &mut rows).unwrap();
        assert!(rows.iter().all(|r| !r.checked && r.original.is_err()));
        let dir = f.0.join("x".repeat(32760));
        let mut too_long = row;
        too_long.path = dir.join("item");
        assert_eq!(
            check_name(&dir, &too_long).unwrap_err(),
            "Target path is too long."
        );
    }
    #[test]
    fn target_created_after_review_stops_before_first_change() {
        let f = Fixture::new();
        let plan = review(&f.0, &[f.item("one", "first"), f.item("two", "second")]).unwrap();
        fs::write(f.0.join("second"), "late arrival").unwrap();
        assert!(apply(&f.0, &plan).is_err());
        assert!(f.0.join("one").exists() && f.0.join("two").exists());
        assert_eq!(
            fs::read_to_string(f.0.join("second")).unwrap(),
            "late arrival"
        );
    }
    #[test]
    fn native_handle_rename_cannot_replace_late_arrival() {
        let f = Fixture::new();
        let row = f.item("one", "target");
        let file = handle(&row.path, true, false).unwrap();
        let dest = f.0.join("target");
        fs::write(&dest, "late").unwrap();
        assert!(rename(&file, &dest).is_err());
        drop(file);
        assert_eq!(fs::read_to_string(&row.path).unwrap(), "one");
        assert_eq!(fs::read_to_string(&dest).unwrap(), "late");
    }
    #[test]
    fn locked_later_source_blocks_previous_rename() {
        let f = Fixture::new();
        let plan = review(&f.0, &[f.item("one", "first"), f.item("two", "second")]).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(f.0.join("two"))
            .unwrap();
        assert!(apply(&f.0, &plan).is_err());
        assert!(f.0.join("one").exists());
        drop(lock);
        apply(&f.0, &plan).unwrap();
        assert!(f.0.join("first").exists() && f.0.join("second").exists());
    }
}
