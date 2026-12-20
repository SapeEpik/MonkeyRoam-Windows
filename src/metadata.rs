// SPDX-License-Identifier: MPL-2.0
//! Worker-side Properties operations. Traversal keeps a handle on each parent
//! while inspecting its children. No enumeration or writes through reparse points.
use std::{
    collections::BTreeMap,
    fs::{self, File, Metadata, OpenOptions},
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::SystemTime,
};
use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Identity(u32, u32, u32, u64);

#[derive(Default, Clone, Debug)]
pub(super) struct Stats {
    pub dir: bool,
    pub readonly: bool,
    pub hidden: bool,
    pub created: String,
    pub modified: String,
    pub accessed: String,
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    pub allocated: u64,
    pub allocated_exact: bool,
    pub categories: Vec<(String, u64)>,
    pub children: Vec<(String, u64)>,
    pub child_count: usize,
    pub largest_files: Vec<(String, u64)>,
    pub largest_folders: Vec<(String, u64)>,
    pub skipped: u64,
    pub errors: Vec<String>,
    pub identity: Option<Identity>,
}

#[derive(Default, Debug)]
pub(super) struct Applied {
    pub changed: u64,
    pub skipped: u64,
    pub errors: Vec<String>,
    pub cancelled: bool,
}

fn date(t: io::Result<SystemTime>) -> String {
    t.map(|time| {
        chrono::DateTime::<chrono::Local>::from(time)
            .format("%A, %B %-d, %Y\n%-I:%M %p")
            .to_string()
    })
    .unwrap_or_else(|_| "Unavailable".into())
}
pub(crate) fn category(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "heic" | "svg" | "ico" | "tiff"
        | "tif" | "avif" | "raw" => "Images",
        "mp4" | "mov" | "mkv" | "avi" | "webm" | "wmv" | "mpg" | "mpeg" | "m4v" => "Videos",
        "mp3" | "flac" | "aac" | "ogg" | "opus" | "wav" | "m4a" | "wma" => "Audio",
        "txt" | "md" | "pdf" | "docx" | "doc" | "odt" | "rtf" | "xlsx" | "xls" | "ods" | "csv"
        | "pptx" | "ppt" | "odp" => "Documents",
        "zip" | "7z" | "rar" | "tar" | "tgz" | "gz" | "xz" | "bz2" | "zst" | "iso" => "Archives",
        "rs" | "toml" | "html" | "xml" | "css" | "js" | "ts" | "tsx" | "jsx" | "py" | "java"
        | "json" | "cpp" | "h" | "c" | "cs" | "go" | "ps1" | "sql" | "rb" => "Code",
        _ => "Other",
    }
}

fn handle(file: &File) -> HANDLE {
    HANDLE(file.as_raw_handle())
}
fn info(file: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    // The borrowed file stays open and the API writes one fixed-size structure.
    unsafe { GetFileInformationByHandle(handle(file), &mut i) }?;
    Ok(i)
}
fn identify(file: &File, m: &Metadata) -> io::Result<Identity> {
    let i = info(file)?;
    if i.nFileIndexHigh == 0 && i.nFileIndexLow == 0 {
        return Err(io::Error::other("File identity unavailable"));
    }
    Ok(Identity(
        i.dwVolumeSerialNumber,
        i.nFileIndexHigh,
        i.nFileIndexLow,
        m.creation_time(),
    ))
}

// Compressed and sparse files require FileCompressionInfo, even when a
// provider returns an ordinary allocation in its directory records.
pub(crate) fn indexed_allocation(
    path: &Path,
    name: &str,
    attr: u32,
    cached: Option<u64>,
) -> Option<u64> {
    if attr & FILE_ATTRIBUTE_OFFLINE.0 != 0 {
        return None;
    }
    if attr & (FILE_ATTRIBUTE_COMPRESSED.0 | FILE_ATTRIBUTE_SPARSE_FILE.0) == 0 && cached.is_some()
    {
        return cached;
    }
    open(&path.join(name), false)
        .and_then(|(file, m)| allocation(&file, &m))
        .ok()
}
fn allocation(file: &File, m: &Metadata) -> io::Result<u64> {
    // NTFS compression and sparse holes can change physical usage.
    let size = if m.file_attributes() & (FILE_ATTRIBUTE_COMPRESSED.0 | FILE_ATTRIBUTE_SPARSE_FILE.0)
        != 0
    {
        let mut detail = FILE_COMPRESSION_INFO::default();
        unsafe {
            GetFileInformationByHandleEx(
                handle(file),
                FileCompressionInfo,
                std::ptr::from_mut(&mut detail).cast(),
                std::mem::size_of_val(&detail) as u32,
            )
        }?;
        detail.CompressedFileSize
    } else {
        let mut detail = FILE_STANDARD_INFO::default();
        unsafe {
            GetFileInformationByHandleEx(
                handle(file),
                FileStandardInfo,
                std::ptr::from_mut(&mut detail).cast(),
                std::mem::size_of_val(&detail) as u32,
            )
        }?;
        detail.AllocationSize
    };
    u64::try_from(size).map_err(io::Error::other)
}

fn open(path: &Path, write: bool) -> io::Result<(File, Metadata)> {
    open_access(path, if write { FILE_WRITE_ATTRIBUTES.0 } else { 0 })
}
fn open_access(path: &Path, extra: u32) -> io::Result<(File, Metadata)> {
    if path.file_name().is_some_and(|s| {
        let name = s.to_string_lossy();
        name.contains([':', '\0']) || name.ends_with(['.', ' '])
    }) {
        return Err(io::Error::other("Unsupported Windows path"));
    }
    let access = FILE_READ_ATTRIBUTES.0 | extra;
    let file = OpenOptions::new()
        .access_mode(access)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let m = file.metadata()?;
    if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::Error::other("Skipped a link or reparse point"));
    }
    Ok((file, m))
}
pub(crate) fn share_target(path: &Path) -> Result<(Vec<File>, Identity), String> {
    let mut pins = ancestors(path).map_err(|e| e.to_string())?;
    let (file, meta) = open(path, false).map_err(|e| e.to_string())?;
    if !meta.is_dir() {
        return Err("Only a directory can be shared.".into());
    }
    let id = identify(&file, &meta).map_err(|e| e.to_string())?;
    pins.push(file);
    Ok((pins, id))
}
fn ancestors(path: &Path) -> io::Result<Vec<File>> {
    if !path.is_absolute() || !path.components().all(|part| matches!(part,
        Component::Prefix(p) if matches!(p.kind(), Prefix::Disk(_)|Prefix::UNC(..)|Prefix::VerbatimDisk(_)|Prefix::VerbatimUNC(..))
    ) || matches!(part,Component::RootDir|Component::Normal(_))) {
        return Err(io::Error::other("Expected an absolute drive or network folder path"));
    }
    let mut parents = path.ancestors().skip(1).collect::<Vec<_>>();
    parents.reverse();
    parents
        .into_iter()
        .map(|p| open(p, false).map(|v| v.0))
        .collect()
}
#[path = "permanent.rs"]
pub(crate) mod permanent;

#[derive(Default)]
struct Issues {
    skipped: u64,
    errors: Vec<String>,
}
impl Issues {
    fn warn(&mut self, path: &Path, error: io::Error) {
        if self.errors.len() < 12 {
            self.errors.push(format!("{} · {error}", path.display()));
        }
    }
    fn skip(&mut self, path: &Path, error: io::Error) {
        self.skipped += 1;
        self.warn(path, error);
    }
}

// Keep only the current branch open. Deep trees don't use the call stack.
fn visit(
    root: &Path,
    cancel: &AtomicBool,
    issues: &mut Issues,
    mut each: impl FnMut(&Path, &File, &Metadata, &mut Issues),
) {
    let mut stack: Vec<(PathBuf, fs::ReadDir, Option<File>)> = vec![];
    match fs::read_dir(root) {
        Ok(rd) => stack.push((root.into(), rd, None)),
        Err(e) => issues.skip(root, e),
    }
    while let Some((parent, rd, _)) = stack.last_mut() {
        if cancel.load(Relaxed) {
            break;
        }
        let Some(entry) = rd.next() else {
            stack.pop();
            continue;
        };
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(e) => {
                issues.skip(parent, e);
                continue;
            }
        };
        let (file, m) = match open(&path, false) {
            Ok(pair) => pair,
            Err(e) => {
                issues.skip(&path, e);
                continue;
            }
        };
        each(&path, &file, &m, issues);
        if m.is_dir() {
            match fs::read_dir(&path) {
                Ok(rd) => stack.push((path, rd, Some(file))),
                Err(e) => issues.skip(&path, e),
            }
        }
    }
}

#[path = "directory.rs"]
mod directory;
pub(crate) use directory::index_entries;
pub(super) fn scan_live(
    path: &Path,
    cancel: &AtomicBool,
    publish: impl FnMut(Stats),
) -> Result<Stats, String> {
    directory::run(path, cancel, publish)
}
#[cfg(test)]
pub(super) fn scan(path: &Path, cancel: &AtomicBool) -> Result<Stats, String> {
    scan_live(path, cancel, |_| {})
}
fn update(path: &Path, readonly: Option<bool>, hidden: Option<bool>) -> io::Result<bool> {
    let (file, m) = open(path, true)?;
    let old = m.file_attributes();
    let mut flags = old;
    for (bit, setting) in [
        (FILE_ATTRIBUTE_READONLY.0, readonly),
        (FILE_ATTRIBUTE_HIDDEN.0, hidden),
    ] {
        if let Some(value) = setting {
            if value {
                flags |= bit;
            } else {
                flags &= !bit;
            }
        }
    }
    if flags == old {
        return Ok(false);
    }
    if !m.is_dir() && info(&file)?.nNumberOfLinks > 1 {
        return Err(io::Error::other("Skipped multiply linked file"));
    }
    flags &= !FILE_ATTRIBUTE_NORMAL.0;
    if flags == 0 {
        flags = FILE_ATTRIBUTE_NORMAL.0;
    }
    let change = FILE_BASIC_INFO {
        FileAttributes: flags,
        ..Default::default()
    };
    // Zero timestamps preserve Windows' existing values. Set by handle so the
    // mutation cannot target a replacement path after verification.
    unsafe {
        SetFileInformationByHandle(
            handle(&file),
            FileBasicInfo,
            std::ptr::from_ref(&change).cast(),
            std::mem::size_of_val(&change) as u32,
        )
    }?;
    Ok(true)
}

pub(super) fn apply(
    path: &Path,
    readonly: Option<bool>,
    hidden: Option<bool>,
    recursive: bool,
    cancel: &AtomicBool,
    identity: Option<Identity>,
) -> Result<Applied, String> {
    if cancel.load(Relaxed) {
        return Ok(Applied {
            cancelled: true,
            ..Default::default()
        });
    }
    if readonly.is_none() && hidden.is_none() {
        return Ok(Applied::default());
    }
    if path.parent().is_none() {
        return Err("Cannot modify a drive or share root".into());
    }
    let _parents = ancestors(path).map_err(|e| e.to_string())?;
    let (root, m) = open(path, false).map_err(|e| e.to_string())?;
    if Some(identify(&root, &m).map_err(|e| e.to_string())?) != identity {
        return Err("Selection changed. Reopen Properties before applying.".into());
    }
    let mut issues = Issues::default();
    let mut changed = 0;
    let mut change = |p: &Path, _file: &File, meta: &Metadata, issues: &mut Issues| {
        if cancel.load(Relaxed) {
            return;
        }
        if readonly.is_none_or(|v| v == (meta.file_attributes() & FILE_ATTRIBUTE_READONLY.0 != 0))
            && hidden.is_none_or(|v| v == (meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN.0 != 0))
        {
            return;
        }
        match update(p, readonly, hidden) {
            Ok(true) => changed += 1,
            Ok(false) => (),
            Err(e) => issues.skip(p, e),
        }
    };
    change(path, &root, &m, &mut issues);
    if recursive && m.is_dir() {
        visit(path, cancel, &mut issues, change);
    }
    Ok(Applied {
        changed,
        skipped: issues.skipped,
        errors: issues.errors,
        cancelled: cancel.load(Relaxed),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;
    struct Sandbox(PathBuf);
    impl Sandbox {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let p = std::env::temp_dir().join(format!(
                "Orbit-details-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Relaxed)
            ));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn totals_and_allocated_bytes() {
        let s = Sandbox::new();
        let p = &s.0;
        fs::create_dir_all(p.join("音楽/Live")).unwrap();
        fs::write(p.join("音楽/Live/sample.FLAC"), vec![2; 10000]).unwrap();
        fs::write(p.join("notes.txt"), b"note").unwrap();
        fs::write(p.join("音楽/song.wav"), b"1234").unwrap();
        let stats = scan(p, &AtomicBool::new(false)).unwrap();
        assert_eq!((stats.files, stats.folders, stats.bytes), (3, 2, 10008));
        assert!(stats.allocated_exact && stats.allocated > 0, "{stats:?}");
        assert_eq!(stats.largest_folders, [("音楽".to_string(), 10004)]);
        assert_eq!(
            Path::new(&stats.largest_files[0].0),
            p.join("音楽/Live/sample.FLAC")
        );
        assert_eq!(stats.largest_files[0].1, 10000);
        assert_eq!(
            stats.categories,
            vec![("Audio".into(), 10004), ("Documents".into(), 4)]
        );
        assert_eq!(
            stats.children,
            vec![("音楽".into(), 10004), ("notes.txt".into(), 4)]
        );
        assert!(
            stats.created.contains('\n')
                && stats.modified.contains('\n')
                && stats.accessed.contains('\n')
        );
    }
    #[test]
    fn cancellation_and_replacement_are_safe() {
        let s = Sandbox::new();
        let p = s.0.join("file");
        fs::write(&p, b"x").unwrap();
        let cancel = AtomicBool::new(true);
        assert!(scan(&p, &cancel).is_err());
        let id = scan(&p, &AtomicBool::new(false)).unwrap().identity;
        assert!(
            apply(&p, None, Some(true), true, &cancel, id)
                .unwrap()
                .cancelled
        );
        cancel.store(false, Relaxed);
        fs::rename(&p, s.0.join("saved")).unwrap();
        fs::write(&p, b"new").unwrap();
        assert!(apply(&p, None, Some(true), true, &cancel, id).is_err());
        assert!(!scan(&p, &cancel).unwrap().hidden);
    }
    #[test]
    fn recursive_changes_preserve_unselected_bits() {
        let s = Sandbox::new();
        let c = AtomicBool::new(false);
        let p = &s.0;
        let f = p.join("nested/file");
        fs::create_dir(p.join("nested")).unwrap();
        fs::write(&f, b"original").unwrap();
        let id = scan(p, &c).unwrap().identity;
        let first = apply(p, None, Some(true), false, &c, id).unwrap();
        assert_eq!(first.changed, 1, "{first:?}");
        assert!(!scan(&f, &c).unwrap().hidden);
        let r = apply(p, Some(true), None, true, &c, id).unwrap();
        let file = scan(&f, &c).unwrap();
        let dir = scan(p, &c).unwrap();
        let repeat = apply(p, Some(true), None, true, &c, id).unwrap();
        let revert = apply(p, Some(false), Some(false), true, &c, id).unwrap();
        assert_eq!(r.changed, 3, "{r:?}");
        assert!(file.readonly && !file.hidden && dir.hidden && dir.readonly);
        assert_eq!(repeat.changed, 0);
        assert_eq!(revert.changed, 3, "{revert:?}");
        assert_eq!(fs::read(f).unwrap(), b"original");
    }
    #[test]
    fn hard_links_do_not_leak_attribute_writes() {
        let s = Sandbox::new();
        let c = AtomicBool::new(false);
        let p = s.0.join("selected");
        fs::create_dir(&p).unwrap();
        let f = s.0.join("outside");
        fs::write(&f, b"x").unwrap();
        fs::hard_link(&f, p.join("inside")).unwrap();
        let report = apply(
            &p,
            None,
            Some(true),
            true,
            &c,
            scan(&p, &c).unwrap().identity,
        )
        .unwrap();
        assert_eq!(report.skipped, 1);
        assert!(!scan(&f, &c).unwrap().hidden);
    }
    #[test]
    fn junction_subtrees_and_roots_are_not_followed() {
        let s = Sandbox::new();
        let c = AtomicBool::new(false);
        let p = s.0.join("selected");
        fs::create_dir(&p).unwrap();
        let outside = s.0.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("file"), b"x").unwrap();
        let link = p.join("junction");
        crate::transfer_tests::create_junction(&link, &outside);
        let stats = scan(&p, &c).unwrap();
        assert_eq!((stats.files, stats.skipped), (0, 1));
        assert!(scan(&link, &c).is_err());
        assert!(scan(&link.join("file"), &c).is_err());
        let r = apply(&p, None, Some(true), true, &c, stats.identity).unwrap();
        assert_eq!((r.changed, r.skipped), (1, 1));
        assert!(!scan(&outside, &c).unwrap().hidden);
        fs::remove_dir(link).unwrap();
    }
}
