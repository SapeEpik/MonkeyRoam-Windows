// SPDX-License-Identifier: MPL-2.0
//! Windows transfers: preflight the full selection, then commit one root at a time.
//! A conflicting directory is one item, never a request to merge its contents.
#[path = "parallel.rs"]
mod parallel;
#[cfg(test)]
#[path = "smb_tests.rs"]
mod smb_tests;
use std::collections::HashSet;
use std::ffi::{c_void, OsString};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::windows::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt},
};
use std::path::{Component, Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    Mutex,
};
use std::{thread, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Policy {
    Fail,
    Skip,
    KeepBoth,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    Copy,
    Move,
}

pub type Checkpoint =
    Box<dyn Fn(&Report) -> io::Result<()> + Send + Sync + std::panic::RefUnwindSafe>;
#[derive(Default)]
pub struct Control {
    pub(crate) approval: Option<std::sync::mpsc::Sender<crate::Msg>>,
    pub(crate) skip_approval: AtomicBool,
    // Internal state of the current serialized root; shared with its file pool.
    pub(crate) network: AtomicBool,
    pub(crate) uncertain: AtomicBool,
    pub intent: Option<PathBuf>,
    pub warnings: Mutex<Vec<String>>,
    pub checkpoint: Option<Checkpoint>,
    pub workers: AtomicU64,
    pub paused: AtomicBool,
    pub cancelled: AtomicBool,
    pub scanned: AtomicU64,
    pub verifying: AtomicBool,
    #[cfg(test)]
    pub(crate) available_override: Option<u64>,
    pub bytes: AtomicU64,
    pub total_bytes: AtomicU64,
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub current: Mutex<String>,
}
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Report {
    pub committed: Vec<(PathBuf, PathBuf, Option<PathBuf>)>,
    pub completed: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
    pub cancelled: bool,
    pub retry: Vec<PathBuf>,
}

type Callback = unsafe extern "system" fn(
    i64,
    i64,
    i64,
    i64,
    u32,
    u32,
    *mut c_void,
    *mut c_void,
    *mut c_void,
) -> u32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CopyFileExW(
        from: *const u16,
        to: *const u16,
        callback: Callback,
        ctx: *mut c_void,
        cancel: *mut i32,
        flags: u32,
    ) -> i32;
    fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
}

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
// Raw Win32 file APIs do not get std::fs's automatic long-path handling.
// Keep Shell namespace strings unchanged. Only expand normalized filesystem paths.
pub(crate) fn file_path(p: &Path) -> Vec<u16> {
    let mut units = wide(p);
    if units.len() <= 260
        || !p.is_absolute()
        || p.components().any(|c| matches!(c, Component::ParentDir))
    {
        return units;
    }
    let prefix = match p.components().next() {
        Some(Component::Prefix(v)) => v.kind(),
        _ => return units,
    };
    let (head, skip) = match prefix {
        std::path::Prefix::Disk(_) => (r"\\?\", 0),
        std::path::Prefix::UNC(..) => (r"\\?\UNC\", 2),
        _ => return units,
    };
    // Rebuild normal components so verbatim paths have no "." or mixed separators.
    let normalized: PathBuf = p.components().collect();
    units = wide(&normalized);
    for unit in &mut units {
        if *unit == 47 {
            *unit = 92;
        }
    }
    head.encode_utf16()
        .chain(units.into_iter().skip(skip))
        .collect()
}

pub(crate) fn rename_file(from: &Path, to: &Path) -> io::Result<()> {
    let (a, b) = (file_path(from), file_path(to));
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
fn invalid(msg: &str) -> io::Error {
    io::Error::other(msg)
}

impl Control {
    fn ready(&self) -> bool {
        while self.paused.load(Relaxed) && !self.cancelled.load(Relaxed) {
            thread::sleep(Duration::from_millis(25));
        }
        !self.cancelled.load(Relaxed)
    }
    fn check(&self) -> io::Result<()> {
        if self.ready() {
            Ok(())
        } else {
            Err(io::ErrorKind::Interrupted.into())
        }
    }
    fn show(&self, p: &Path) {
        if let Ok(mut label) = self.current.lock() {
            *label = p.to_string_lossy().into_owned();
        }
    }
}

struct Progress<'a> {
    copied: Option<stage::Identity>,
    control: &'a Control,
    credited: u64,
    len: u64,
}

unsafe extern "system" fn progress(
    _: i64,
    transferred: i64,
    _: i64,
    _: i64,
    _: u32,
    _: u32,
    _: *mut c_void,
    destination: *mut c_void,
    ctx: *mut c_void,
) -> u32 {
    // CopyFileExW calls this synchronously while the stack context is alive.
    let p = unsafe { &mut *(ctx as *mut Progress<'_>) };
    if p.copied.is_none() {
        p.copied = stage::identity(destination);
    }
    let now = (transferred.max(0) as u64).min(p.len);
    p.control
        .bytes
        .fetch_add(now.saturating_sub(p.credited), Relaxed);
    p.credited = p.credited.max(now);
    u32::from(!p.control.ready()) // PROGRESS_CANCEL = 1
}

fn native_copy(src: &Path, to: &Path, len: u64, c: &Control, stage: &Stage) -> io::Result<()> {
    let mut state = Progress {
        copied: None,
        control: c,
        credited: 0,
        len,
    };
    let (a, b) = (file_path(src), file_path(to));
    // COPY_FILE_FAIL_IF_EXISTS. Native copy also handles NTFS alternate streams.
    if unsafe {
        CopyFileExW(
            a.as_ptr(),
            b.as_ptr(),
            progress,
            (&mut state as *mut Progress<'_>).cast(),
            std::ptr::null_mut(),
            1,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    stage.record(to, state.copied)?;
    c.bytes.fetch_add(len - state.credited, Relaxed);
    Ok(())
}

fn publish(src: &Path, to: &Path) -> io::Result<()> {
    // No replacement and no cross-volume copy/delete fallback.
    rename_file(src, to)
}

// A connection can drop after the server committed a rename but before the
// client received its acknowledgement. Never turn that into a Keep Both replay.
fn publication_result(outcome: io::Result<()>, target: &Path, c: &Control) -> io::Result<()> {
    if let Err(e) = &outcome {
        if c.network.load(Relaxed) && !matches!(e.raw_os_error(), Some(5 | 17 | 32 | 33 | 80 | 183))
        {
            c.uncertain.store(true, Relaxed);
            return Err(invalid(&format!(
                "Network rename outcome unknown. Check {} and the source before copying again. {e}",
                target.display()
            )));
        }
    }
    outcome
}

pub(crate) fn plain(path: &Path) -> io::Result<Metadata> {
    let m = fs::symlink_metadata(path)?;
    if m.file_attributes() & 0x400 != 0 || !(m.is_dir() || m.is_file()) {
        return Err(invalid(&format!(
            "Unsupported link or reparse point: {}",
            path.display()
        )));
    }
    Ok(m)
}

pub(crate) fn checked(path: &Path) -> io::Result<PathBuf> {
    if !path.is_absolute() {
        return Err(invalid("Expected an absolute path"));
    }
    let mut full = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => {
                let n = name.to_string_lossy();
                if n.contains([':', '\0']) || n.ends_with(['.', ' ']) {
                    return Err(invalid("Unsafe Windows filename"));
                }
                full.push(name);
                plain(&full)?;
            }
            Component::ParentDir => return Err(invalid("Parent traversal is unsupported")),
            _ => full.push(part),
        }
    }
    fs::canonicalize(full)
}

fn key(p: &Path) -> String {
    p.to_string_lossy().to_uppercase()
}
fn under(item: &Path, root: &Path) -> bool {
    let k = key(root);
    item.ancestors().any(|a| key(a) == k)
}

fn exists(p: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(p) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn choose(
    src: &Path,
    dest: &Path,
    policy: Policy,
    mode: Mode,
    taken: &mut HashSet<String>,
    control: &Control,
) -> io::Result<Option<PathBuf>> {
    let name = src
        .file_name()
        .ok_or_else(|| invalid("Cannot transfer a volume root"))?;
    let mut target = dest.join(name);
    if key(&target) == key(src) && !(mode == Mode::Copy && policy == Policy::KeepBoth) {
        return Err(invalid("Source and destination are identical"));
    }
    let directory = plain(src)?.is_dir();
    for next in 2u64.. {
        control.check()?;
        if !taken.contains(&key(&target)) && !exists(&target)? {
            taken.insert(key(&target));
            return Ok(Some(target));
        }
        match policy {
            Policy::Fail => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("Already exists: {}", target.display()),
                ))
            }
            Policy::Skip => return Ok(None),
            Policy::KeepBoth => {
                let mut renamed = OsString::from(if directory {
                    name
                } else {
                    src.file_stem().unwrap_or(name)
                });
                renamed.push(format!(" ({next})"));
                if !directory {
                    if let Some(extension) = src.extension() {
                        renamed.push(".");
                        renamed.push(extension);
                    }
                }
                target = dest.join(renamed);
            }
        }
    }
    Err(invalid("No free filename"))
}

#[derive(PartialEq, Eq)]
struct Entry {
    src: PathBuf,
    directory: bool,
    size: u64,
    modified: u64,
    created: u64,
}
impl Entry {
    fn read(src: PathBuf) -> io::Result<Self> {
        let m = plain(&src)?;
        Ok(Self {
            src,
            directory: m.is_dir(),
            size: if m.is_dir() { 0 } else { m.len() },
            modified: m.last_write_time(),
            created: m.creation_time(),
        })
    }
    fn verify(&self) -> io::Result<()> {
        if *self != Self::read(self.src.clone())? {
            return Err(invalid("Source changed during transfer"));
        }
        Ok(())
    }
}
fn source_file(p: &Path) -> io::Result<File> {
    // File share read only. Prevent writes or renames during CopyFileExW.
    OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x00200000)
        .open(p)
}
fn scan(root: &Path, c: &Control) -> io::Result<Vec<Entry>> {
    let mut todo = vec![root.to_owned()];
    let mut entries = Vec::new();
    while let Some(path) = todo.pop() {
        c.check()?;
        let item = Entry::read(path)?;
        if item.directory {
            for next in fs::read_dir(&item.src)? {
                c.check()?;
                todo.push(next?.path());
            }
        } else {
            source_file(&item.src)?;
        }
        entries.push(item);
        c.scanned.fetch_add(1, Relaxed);
    }
    Ok(entries)
}
struct Job {
    original: PathBuf,
    target: PathBuf,
    entries: Vec<Entry>,
}

// Keep the destination and our private staging directory from being renamed
// underneath an active copy. Never follow a substituted junction.
pub(crate) fn pin_dir(path: &Path) -> io::Result<File> {
    let guard = OpenOptions::new()
        .access_mode(0x80) // FILE_READ_ATTRIBUTES
        .share_mode(3) // allow readers and writers, deny delete/rename
        .custom_flags(0x02200000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
        .open(path)?;
    let m = guard.metadata()?;
    if !m.is_dir() || m.file_attributes() & 0x400 != 0 {
        return Err(invalid("Expected an ordinary directory"));
    }
    Ok(guard)
}

#[path = "stage.rs"]
mod stage;
use stage::Stage;
#[path = "root_files.rs"]
pub(crate) mod root_files;

pub fn guarded_rename(src: &Path, to: &Path) -> io::Result<()> {
    let source = checked(src)?;
    let parent = checked(
        to.parent()
            .ok_or_else(|| invalid("Missing destination parent"))?,
    )?;
    let name = to
        .file_name()
        .ok_or_else(|| invalid("Missing destination name"))?;
    let label = name.to_string_lossy();
    if label.contains([':', '\0'])
        || label.ends_with(['.', ' '])
        || to
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(invalid("Unsafe destination name"));
    }
    let _parent = pin_dir(&parent)?;
    if under(&parent, &source) {
        return Err(invalid("Nested destination"));
    }
    publish(&source, &parent.join(name))
}

pub fn restore_backup(backup: &Path, original: &Path) -> io::Result<()> {
    let container = backup
        .parent()
        .ok_or_else(|| invalid("Missing backup container"))?;
    if !container
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with(".orbit-recovery-"))
        || backup.file_name() != original.file_name()
        || checked(
            container
                .parent()
                .ok_or_else(|| invalid("Missing container parent"))?,
        )? != checked(
            original
                .parent()
                .ok_or_else(|| invalid("Missing original parent"))?,
        )?
    {
        return Err(invalid("Backup does not match the original location"));
    }
    guarded_rename(backup, original)?;
    let _ = fs::remove_dir(container); // Empty only. Never remove unrelated additions.
    Ok(())
}

#[repr(C)]
struct StreamData {
    size: i64,
    name: [u16; 296],
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn FindFirstStreamW(path: *const u16, level: u32, data: *mut StreamData, flags: u32) -> isize;
    fn FindNextStreamW(handle: isize, data: *mut StreamData) -> i32;
    fn FindClose(handle: isize) -> i32;
    fn SetFileAttributesW(path: *const u16, attributes: u32) -> i32;
}

// CopyFileExW can silently lose named streams on a less capable destination.
// Enumerate both sides. Unsupported enumeration fails closed on move.
fn streams(path: &Path) -> io::Result<Vec<OsString>> {
    use std::os::windows::ffi::OsStringExt;
    let mut data = StreamData {
        size: 0,
        name: [0; 296],
    };
    let mut list = Vec::new();
    let handle = unsafe { FindFirstStreamW(file_path(path).as_ptr(), 0, &mut data, 0) };
    if handle == -1 {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(38) {
            Ok(list)
        } else {
            Err(error)
        };
    }
    loop {
        let end = data
            .name
            .iter()
            .position(|u| *u == 0)
            .unwrap_or(data.name.len());
        let name = OsString::from_wide(&data.name[..end]);
        if name != "::$DATA" {
            list.push(name);
        }
        if unsafe { FindNextStreamW(handle, &mut data) } == 0 {
            let error = io::Error::last_os_error();
            unsafe { FindClose(handle) };
            if error.raw_os_error() != Some(38) {
                return Err(error);
            }
            break;
        }
    }
    list.sort();
    Ok(list)
}

fn equal_bytes(from: &Path, to: &Path, c: &Control, buf: &mut [u8]) -> io::Result<()> {
    use std::io::Read;
    let mut source = source_file(from)?;
    let mut copy = source_file(to)?;
    let (a, b) = buf.split_at_mut(buf.len() / 2);
    loop {
        c.check()?;
        let n = source.read(a)?;
        if n == 0 {
            if copy.read(&mut b[..1])? != 0 {
                return Err(invalid("Longer destination stream"));
            }
            return Ok(());
        }
        copy.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            return Err(invalid("Verification found different bytes"));
        }
    }
}

fn verify_copy(entries: &[Entry], source: &Path, payload: &Path, c: &Control) -> io::Result<()> {
    let root = &entries[0].src;
    let mut buffer = vec![0u8; 256 * 1024];
    let mut expected = HashSet::new();
    for entry in entries {
        c.check()?;
        let tail = entry.src.strip_prefix(root).unwrap();
        expected.insert(tail.to_path_buf());
        let resolve = |p: &Path| {
            if tail.as_os_str().is_empty() {
                p.to_owned()
            } else {
                p.join(tail)
            }
        };
        let from = resolve(source);
        let to = resolve(payload);
        checked(&from)?;
        checked(&to)?;
        let mut actual = Entry::read(from.clone())?;
        actual.src = entry.src.clone();
        if actual != *entry || plain(&to)?.is_dir() != entry.directory {
            return Err(invalid("Source or destination changed during transfer"));
        }
        if !entry.directory {
            equal_bytes(&from, &to, c, &mut buffer)?;
        }
        let names = streams(&from)?;
        if names != streams(&to)? {
            return Err(invalid("Alternate stream mismatch; original retained"));
        }
        for stream in names {
            let mut a = from.as_os_str().to_owned();
            let mut b = to.as_os_str().to_owned();
            a.push(&stream);
            b.push(&stream);
            equal_bytes(Path::new(&a), Path::new(&b), c, &mut buffer)?;
        }
    }
    // Re-scan both trees, including empty directories and previously unseen names.
    for path in [source, payload] {
        let found = scan(path, c)?;
        if found.len() != entries.len()
            || found
                .iter()
                .any(|e| !expected.contains(e.src.strip_prefix(path).unwrap()))
        {
            return Err(invalid("Tree changed during transfer"));
        }
    }
    Ok(())
}

fn recovery_dir(parent: &Path) -> io::Result<PathBuf> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    loop {
        let dir = parent.join(format!(
            ".orbit-recovery-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Relaxed)
        ));
        match fs::create_dir(&dir) {
            Ok(()) => {
                if unsafe { SetFileAttributesW(file_path(&dir).as_ptr(), 2) } == 0 {
                    let error = io::Error::last_os_error();
                    let _ = fs::remove_dir(&dir);
                    return Err(error);
                }
                return Ok(dir);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

impl Job {
    fn execute(&self, mode: Mode, c: &Control) -> io::Result<Option<PathBuf>> {
        let root = &self.entries[0].src;
        let dest = self.target.parent().unwrap();
        c.show(root);
        c.check()?;
        checked(dest)?;
        let _dest_guard = pin_dir(dest)?;
        checked(root)?;
        if mode == Mode::Move {
            for item in &self.entries {
                c.check()?;
                item.verify()?;
            }
            c.check()?;
            if let Some(marker) = &c.intent {
                // No backup on a same-volume rename. Make a prior root's
                // staging intent unambiguous if interrupted before checkpoint.
                crate::journal::record_intent(marker, root, root, &self.target)?;
            }
            match publication_result(publish(root, &self.target), &self.target, c) {
                Ok(()) => {
                    c.done.fetch_add(self.entries.len() as u64, Relaxed);
                    c.bytes
                        .fetch_add(self.entries.iter().map(|x| x.size).sum(), Relaxed);
                    return Ok(None);
                }
                // Stage a copy before requesting approval. Never let the shell
                // move the original or bypass our verification and rollback.
                Err(e)
                    if !self.entries[0].directory
                        && root_files::needs_approval(&self.target, &e) => {}
                Err(e) if e.raw_os_error() == Some(17) => {} // ERROR_NOT_SAME_DEVICE
                Err(e) => return Err(e),
            }
        }
        // A rename can fall back to staging under Windows approval or a
        // redirected path. Recheck capacity if we budgeted for a rename.
        if mode == Mode::Move && same_root(root, dest) {
            check_capacity(dest, checked_bytes(self.entries.iter().map(|e| e.size))?, c)?;
        }
        self.staged(mode, c)
    }

    fn staged(&self, mode: Mode, c: &Control) -> io::Result<Option<PathBuf>> {
        let mut stage = Stage::new(self.target.parent().unwrap()).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "Creating staging folder in {}: {e}",
                    self.target.parent().unwrap().display()
                ),
            )
        })?;
        let payload = stage.path.join("payload");
        let outcome = (|| {
            if let Some(marker) = &c.intent {
                crate::journal::record_intent(
                    marker,
                    &self.entries[0].src,
                    &stage.path,
                    &self.target,
                )?;
            }
            parallel::copy_entries(&self.entries, &payload, c, &stage)?;
            c.check()?;
            if mode == Mode::Copy {
                stage
                    .publish_copy(&payload, &self.target, c, || {
                        root_files::publish_staged(&payload, &self.target, c)
                    })
                    .map_err(|e| {
                        io::Error::new(
                            e.kind(),
                            format!("Publishing staged copy to {}: {e}", self.target.display()),
                        )
                    })?;
                return Ok(None);
            }
            self.commit_move(&payload, c).map(Some)
        })();
        if let Err(cleanup) = stage.finish(outcome.is_ok()) {
            let warning = format!(
                "Inspect retained staging path {} ({cleanup})",
                stage.path.display()
            );
            return match outcome {
                Err(e) => Err(invalid(&format!("{e}. {warning}"))),
                Ok(backup) => {
                    if let Ok(mut warnings) = c.warnings.lock() {
                        warnings.push(warning);
                    }
                    Ok(backup)
                }
            };
        }
        outcome
    }

    fn commit_move(&self, payload: &Path, c: &Control) -> io::Result<PathBuf> {
        let root = &self.entries[0].src;
        c.show(root);
        c.verifying.store(true, Relaxed);
        let verified = verify_copy(&self.entries, root, payload, c);
        c.verifying.store(false, Relaxed);
        verified?;
        c.check()?;
        let dir = recovery_dir(root.parent().unwrap())?;
        let backup = dir.join(root.file_name().unwrap());
        if let Some(marker) = &c.intent {
            // The journal must be able to locate the source even if the process
            // dies between the local backup rename and the publication checkpoint.
            if let Err(e) = crate::journal::record_intent(marker, root, &backup, &self.target) {
                let _ = fs::remove_dir(&dir);
                return Err(e);
            }
        }
        if let Err(e) = publication_result(guarded_rename(root, &backup), &backup, c) {
            let _ = fs::remove_dir(&dir);
            return Err(e);
        }
        // Verify the exact retained tree once more after its local rename.
        // On any failure restore it without overwriting a late arrival.
        let result = verify_copy(&self.entries, &backup, payload, c)
            .and_then(|_| c.check())
            .and_then(|_| {
                publication_result(
                    root_files::publish_staged(payload, &self.target, c),
                    &self.target,
                    c,
                )
            });
        if let Err(error) = result {
            if let Err(restore) = restore_backup(&backup, root) {
                c.uncertain.store(true, Relaxed);
                return Err(invalid(&format!(
                    "{error}. Original retained at {}. Automatic restore failed: {restore}",
                    backup.display()
                )));
            }
            return Err(error);
        }
        Ok(backup)
    }
}

// Inputs and destination have been canonicalized. This includes UNC share
// names and resolves drive aliases before deciding whether a move needs space.
fn same_root(a: &Path, b: &Path) -> bool {
    a.ancestors()
        .last()
        .zip(b.ancestors().last())
        .is_some_and(|(x, y)| key(x) == key(y))
}
pub(crate) fn checked_bytes(mut bytes: impl Iterator<Item = u64>) -> io::Result<u64> {
    bytes.try_fold(0u64, |sum, n| {
        sum.checked_add(n)
            .ok_or_else(|| invalid("Transfer size exceeds the supported range."))
    })
}
pub(crate) fn available(dest: &Path) -> Option<u64> {
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDiskFreeSpaceExW};
    let mut units = file_path(dest);
    if units.len() > 1 && units[units.len() - 2] != 92 {
        units.insert(units.len() - 1, 92);
    }
    let mut free = 0;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(units.as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}
pub(crate) fn require_space(dest: &Path, needed: u64, free: Option<u64>) -> io::Result<()> {
    // Servers may withhold quota information. Staging and rollback still apply.
    if let Some(free) = free.filter(|v| *v < needed) {
        let deficit = needed - free;
        return Err(io::Error::new(io::ErrorKind::StorageFull,format!(
            "Not enough space in {}. Need {} ({} bytes), {} available. Free at least {} and retry.",
            dest.display(),crate::model::bytes(needed),needed,crate::model::bytes(free),crate::model::bytes(deficit))));
    }
    Ok(())
}
fn check_capacity(dest: &Path, needed: u64, c: &Control) -> io::Result<()> {
    c.check()?;
    if needed == 0 {
        return Ok(());
    }
    #[cfg(test)]
    if let Some(free) = c.available_override {
        return require_space(dest, needed, Some(free));
    }
    let free = available(dest);
    c.check()?;
    require_space(dest, needed, free)
}
fn prepare(
    sources: &[PathBuf],
    dest: &Path,
    policy: Policy,
    mode: Mode,
    c: &Control,
) -> io::Result<Vec<Job>> {
    c.check()?;
    let dest = checked(dest)?;
    if !plain(&dest)?.is_dir() {
        return Err(invalid("Destination is not a folder"));
    }
    let mut jobs = Vec::new();
    let mut taken = HashSet::new();
    let mut roots = HashSet::new();
    let mut inputs = Vec::with_capacity(sources.len());
    for original in sources {
        c.show(original);
        c.check()?;
        let src =
            checked(original).map_err(|e| invalid(&format!("{}: {e}", original.display())))?;
        if under(&dest, &src) {
            return Err(invalid("Cannot transfer into the source or its subtree"));
        }
        if !roots.insert(key(&src)) {
            return Err(invalid("Duplicate input path"));
        }
        inputs.push(src.clone());
        if let Some(target) = choose(&src, &dest, policy, mode, &mut taken, c)? {
            let entries = scan(&src, c).map_err(|e| invalid(&format!("{}: {e}", src.display())))?;
            jobs.push(Job {
                original: original.clone(),
                target,
                entries,
            });
        }
    }
    // Validate even skipped selections. Moving a selected parent must never
    // silently move a child whose destination was marked Skip.
    for source in inputs {
        if source.ancestors().skip(1).any(|p| roots.contains(&key(p))) {
            return Err(invalid("Overlapping source paths"));
        }
    }
    let total = checked_bytes(
        jobs.iter()
            .flat_map(|j| j.entries.iter().map(|item| item.size)),
    )?;
    let needed = if mode == Mode::Copy {
        total
    } else {
        checked_bytes(
            jobs.iter()
                .filter(|j| !same_root(&j.entries[0].src, &dest))
                .flat_map(|j| j.entries.iter().map(|item| item.size)),
        )?
    };
    check_capacity(&dest, needed, c)?;
    c.total_bytes.store(total, Relaxed);
    Ok(jobs)
}

pub fn run(
    sources: &[PathBuf],
    dest: &Path,
    policy: Policy,
    mode: Mode,
    control: &Control,
) -> Report {
    let mut result = Report::default();
    let c = control;
    for v in [&c.bytes, &c.total_bytes, &c.done, &c.total, &c.scanned] {
        v.store(0, Relaxed);
    }
    c.show(dest);
    let jobs = match prepare(sources, dest, policy, mode, c) {
        Ok(jobs) => jobs,
        Err(e) => {
            result.cancelled = c.cancelled.load(Relaxed);
            if !result.cancelled {
                result.errors.push(e.to_string());
            }
            result.retry = sources.to_vec();
            return result;
        }
    };
    result.skipped = sources.len() - jobs.len();
    c.total
        .store(jobs.iter().map(|j| j.entries.len() as u64).sum(), Relaxed);
    let mut halted = false;
    let remote_dest = parallel::remote(dest);
    for job in jobs {
        if halted || result.cancelled {
            result.retry.push(job.original);
            continue;
        }
        let network = remote_dest
            || parallel::remote(&job.original)
            || parallel::remote(&job.entries[0].src)
            || parallel::remote(&job.target);
        c.network.store(network, Relaxed);
        c.uncertain.store(false, Relaxed);
        let (bytes, done) = (c.bytes.load(Relaxed), c.done.load(Relaxed));
        match job.execute(mode, c) {
            Ok(backup) => {
                if let Ok(mut warnings) = c.warnings.lock() {
                    result.errors.append(&mut warnings);
                }
                result.completed += 1;
                result.committed.push((job.original, job.target, backup));
                if let Some(checkpoint) = &c.checkpoint {
                    if let Err(e) = checkpoint(&result) {
                        result
                            .errors
                            .push(format!("Could not save transfer checkpoint: {e}"));
                        halted = true;
                    }
                }
            }
            Err(e) => {
                c.bytes.store(bytes, Relaxed);
                c.done.store(done, Relaxed);
                if c.skip_approval.swap(false, Relaxed)
                    && !c.uncertain.load(Relaxed)
                    && e.kind() == io::ErrorKind::Interrupted
                {
                    result.skipped += 1;
                    continue;
                }
                result.cancelled = c.cancelled.load(Relaxed);
                if !result.cancelled || e.kind() != io::ErrorKind::Interrupted {
                    result
                        .errors
                        .push(format!("{}: {e}", job.original.display()));
                }
                // Do not hammer an unavailable endpoint. Later roots have not
                // started, and successful roots keep their journal checkpoints.
                halted =
                    network || c.uncertain.load(Relaxed) || e.kind() == io::ErrorKind::StorageFull;
                if !c.uncertain.load(Relaxed) {
                    result.retry.push(job.original);
                }
            }
        }
    }
    result
}
#[cfg(test)]
mod races {
    use super::*;
    #[test]
    fn late_collision_does_not_replace_data() {
        for mode in [Mode::Move, Mode::Copy] {
            let dir =
                std::env::temp_dir().join(format!("OrbitRace-{}-{mode:?}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            let src = dir.join("file");
            let out = dir.join("out");
            let target = out.join("file");
            fs::write(&src, b"original").unwrap();
            fs::create_dir(&out).unwrap();
            let c = Control::default();
            let jobs = prepare(std::slice::from_ref(&src), &out, Policy::Fail, mode, &c).unwrap();
            fs::write(&target, b"late arrival").unwrap();
            assert!(jobs[0].execute(mode, &c).is_err());
            assert_eq!(fs::read(&target).unwrap(), b"late arrival");
            assert_eq!(fs::read(&src).unwrap(), b"original");
            assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
            fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[cfg(test)]
mod verified_moves {
    use super::*;

    struct Sandbox(PathBuf);
    impl Sandbox {
        fn new(parent: &Path) -> Self {
            let id = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = parent.join(format!(
                "Orbit412-{:x}-{id:x}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn fixture(home: &Path) -> PathBuf {
        let root = home.join("Research");
        fs::create_dir_all(root.join(r"inner\empty")).unwrap();
        fs::write(root.join(r"inner\data.bin"), [1, 2, 3, 4]).unwrap();
        root
    }
    fn verify_tree(root: &Path) {
        assert!(root.join(r"inner\empty").is_dir());
        assert_eq!(
            fs::read(root.join(r"inner\data.bin")).unwrap(),
            [1, 2, 3, 4]
        );
    }
    #[test]
    #[ignore = "Set ORBIT_TEST_VOLUME to an existing disposable folder on a different drive"]
    fn real_cross_volume() {
        let parent = PathBuf::from(
            std::env::var_os("ORBIT_TEST_VOLUME").expect("ORBIT_TEST_VOLUME missing"),
        );
        let s = Sandbox::new(&std::env::temp_dir());
        let d = Sandbox::new(&checked(&parent).unwrap());
        let folder = fixture(&s.0);
        let loose = s.0.join("loose.txt");
        fs::write(&loose, "contents").unwrap();
        let c = Control::default();
        let result = run(
            &[folder.clone(), loose.clone()],
            &d.0,
            Policy::Fail,
            Mode::Move,
            &c,
        );
        assert_eq!(result.completed, 2, "{result:?}");
        assert!(result.retry.is_empty());
        verify_tree(&d.0.join("Research"));
        assert_eq!(fs::read(d.0.join("loose.txt")).unwrap(), b"contents");
        let retry = run(&result.retry, &d.0, Policy::KeepBoth, Mode::Move, &c);
        assert_eq!(retry.completed, 0);
        assert_eq!(fs::read_dir(&d.0).unwrap().count(), 2);
        for (original, target, backup) in result.committed {
            let saved = backup.expect("Expected different source and target volumes");
            assert!(!original.exists());
            assert!(target.exists());
            assert_ne!(
                plain(saved.parent().unwrap()).unwrap().file_attributes() & 2,
                0
            );
            restore_backup(&saved, &original).unwrap();
            assert!(!saved.exists());
        }
        verify_tree(&folder);
        assert_eq!(fs::read(&loose).unwrap(), b"contents");
    }

    #[test]
    fn staged_move_preserves_named_stream_and_undo_refuses_collision() {
        let s = Sandbox::new(&std::env::temp_dir());
        let d = Sandbox::new(&std::env::temp_dir());
        let folder = fixture(&s.0);
        fs::write(folder.join(r"inner\data.bin:notes"), "retained").unwrap();
        let c = Control::default();
        let job = prepare(
            std::slice::from_ref(&folder),
            &d.0,
            Policy::Fail,
            Mode::Move,
            &c,
        )
        .unwrap()
        .remove(0);
        let backup = job.staged(Mode::Move, &c).unwrap().unwrap();
        verify_tree(&job.target);
        assert_eq!(
            fs::read(job.target.join(r"inner\data.bin:notes")).unwrap(),
            b"retained"
        );
        fs::create_dir(&folder).unwrap();
        assert!(restore_backup(&backup, &folder).is_err());
        verify_tree(&backup);
        fs::remove_dir(&folder).unwrap();
        restore_backup(&backup, &folder).unwrap();
        verify_tree(&folder);
        assert_eq!(
            fs::read(folder.join(r"inner\data.bin:notes")).unwrap(),
            b"retained"
        );
    }
    #[test]
    fn verification_detects_changed_content_and_new_files_and_restores_on_conflict() {
        let s = Sandbox::new(&std::env::temp_dir());
        let d = Sandbox::new(&std::env::temp_dir());
        let folder = fixture(&s.0);
        let payload = fixture(&d.0);
        let c = Control::default();
        let entries = scan(&folder, &c).unwrap();
        let job = Job {
            entries,
            original: folder.clone(),
            target: d.0.join("occupied"),
        };
        fs::write(payload.join(r"inner\data.bin"), [9, 9, 9, 9]).unwrap();
        assert!(job.commit_move(&payload, &c).is_err());
        verify_tree(&folder);
        fs::write(payload.join(r"inner\data.bin"), [1, 2, 3, 4]).unwrap();
        fs::write(&job.target, "unrelated").unwrap();
        assert!(job.commit_move(&payload, &c).is_err());
        verify_tree(&folder);
        assert_eq!(fs::read(&job.target).unwrap(), b"unrelated");
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
        fs::write(folder.join("late"), b"new").unwrap();
        assert!(verify_copy(&job.entries, &folder, &payload, &c).is_err());
        assert_eq!(fs::read(folder.join("late")).unwrap(), b"new");
    }
    #[test]
    fn cancelled_staged_move_preserves_source_and_drops_partial() {
        let s = Sandbox::new(&std::env::temp_dir());
        let d = Sandbox::new(&std::env::temp_dir());
        let folder = fixture(&s.0);
        let c = Control::default();
        let job = prepare(
            std::slice::from_ref(&folder),
            &d.0,
            Policy::Fail,
            Mode::Move,
            &c,
        )
        .unwrap()
        .remove(0);
        c.cancelled.store(true, Relaxed);
        assert!(job.staged(Mode::Move, &c).is_err());
        verify_tree(&folder);
        assert_eq!(fs::read_dir(&d.0).unwrap().count(), 0);
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1);
    }

    #[test]
    fn skip_omits_untouched_roots_from_move_history() {
        let s = Sandbox::new(&std::env::temp_dir());
        let d = Sandbox::new(&std::env::temp_dir());
        let src = fixture(&s.0);
        fixture(&d.0);
        let single = s.0.join("file");
        fs::write(&single, "ok").unwrap();
        let result = run(
            &[src.clone(), single.clone()],
            &d.0,
            Policy::Skip,
            Mode::Move,
            &Control::default(),
        );
        assert_eq!(result.skipped, 1);
        verify_tree(&src);
        assert_eq!(
            result.committed,
            vec![(single, checked(&d.0).unwrap().join("file"), None)]
        );
    }

    #[test]
    fn checkpoint_failure_stops_next_root_and_reports_real_destination() {
        let s = Sandbox::new(&std::env::temp_dir());
        let d = Sandbox::new(&std::env::temp_dir());
        let first = s.0.join("first.txt");
        let next = s.0.join("second.txt");
        fs::write(&first, "one").unwrap();
        fs::write(&next, "two").unwrap();
        fs::write(d.0.join("first.txt"), "old").unwrap();
        let c = Control {
            checkpoint: Some(Box::new(|r| {
                assert_eq!(r.completed, 1);
                assert_eq!(r.committed.len(), 1);
                Err(invalid("checkpoint unavailable"))
            })),
            ..Control::default()
        };
        let result = run(
            &[first.clone(), next.clone()],
            &d.0,
            Policy::KeepBoth,
            Mode::Copy,
            &c,
        );
        assert_eq!(result.completed, 1);
        assert_eq!(result.retry, vec![next]);
        assert_eq!(result.errors.len(), 1);
        assert_eq!(
            result.committed,
            vec![(first, checked(&d.0).unwrap().join("first (2).txt"), None)]
        );
        assert!(!d.0.join("second.txt").exists());
    }
}
