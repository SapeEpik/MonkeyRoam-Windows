// SPDX-License-Identifier: MPL-2.0
//! Directory queries return lengths, allocation and attributes in one call per batch.
//! Attribute writes deliberately keep the separate per-item verified handle traversal.
use super::*;
use std::ffi::OsString;
use std::mem::offset_of;
use std::os::windows::ffi::OsStringExt;
use std::time::{Duration, Instant};

struct Record {
    name: OsString,
    attributes: u32,
    len: u64,
    allocated: u64,
}
fn invalid() -> io::Error {
    io::Error::other("Invalid Windows directory record")
}

// Read fields by offset to avoid unaligned references to variable-length records.
fn parse(data: &[u8]) -> io::Result<(Record, usize)> {
    type Info = FILE_FULL_DIR_INFO;
    const NAME: usize = offset_of!(Info, FileName);
    let u32_at = |pos: usize| -> io::Result<u32> {
        Ok(u32::from_le_bytes(
            data.get(pos..pos + 4)
                .ok_or_else(invalid)?
                .try_into()
                .unwrap(),
        ))
    };
    let length = |pos: usize| -> io::Result<u64> {
        let n = i64::from_le_bytes(
            data.get(pos..pos + 8)
                .ok_or_else(invalid)?
                .try_into()
                .unwrap(),
        );
        n.try_into().map_err(|_| invalid())
    };
    let next = u32_at(offset_of!(Info, NextEntryOffset))? as usize;
    let bytes = u32_at(offset_of!(Info, FileNameLength))? as usize;
    if bytes == 0
        || bytes > 65534
        || !bytes.is_multiple_of(2)
        || next > data.len()
        || (next != 0 && next < NAME + bytes)
    {
        return Err(invalid());
    }
    let mut chars = [0u16; 256];
    let mut long;
    let units = if bytes / 2 <= chars.len() {
        &mut chars[..bytes / 2]
    } else {
        long = vec![0; bytes / 2];
        &mut long[..]
    };
    for (unit, pair) in units.iter_mut().zip(
        data.get(NAME..NAME + bytes)
            .ok_or_else(invalid)?
            .as_chunks::<2>()
            .0,
    ) {
        *unit = u16::from_le_bytes([pair[0], pair[1]]);
        if matches!(*unit, 0 | 47 | 58 | 92) {
            return Err(invalid());
        }
    }
    Ok((
        Record {
            name: OsString::from_wide(units),
            attributes: u32_at(offset_of!(Info, FileAttributes))?,
            len: length(offset_of!(Info, EndOfFile))?,
            allocated: length(offset_of!(Info, AllocationSize))?,
        },
        next,
    ))
}
// False means the provider does not implement FileFullDirectoryInfo and no entries were emitted.
fn enumerate_records(
    file: &File,
    buf: &mut [u64],
    stop: &AtomicBool,
    mut visit: impl FnMut(Record),
) -> io::Result<bool> {
    let mut first = true;
    while !stop.load(Relaxed) {
        let class = if first {
            FileFullDirectoryRestartInfo
        } else {
            FileFullDirectoryInfo
        };
        let size = std::mem::size_of_val(buf);
        // The buffer is initialized, aligned to 8 bytes and exclusively borrowed.
        if let Err(e) = unsafe {
            GetFileInformationByHandleEx(handle(file), class, buf.as_mut_ptr().cast(), size as u32)
        } {
            if e.code() == windows::Win32::Foundation::ERROR_NO_MORE_FILES.to_hresult() {
                break;
            }
            if first {
                return Ok(false);
            }
            return Err(io::Error::other(e));
        }
        first = false;
        // All u64 bit patterns are valid, and the slice never outlives this call.
        let mut data = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), size) };
        while !stop.load(Relaxed) {
            let (r, next) = parse(data)?;
            visit(r);
            if next == 0 {
                break;
            }
            data = &data[next..];
        }
    }
    Ok(true)
}

pub(crate) fn index_entries(
    path: &Path,
    stop: &AtomicBool,
    mut visit: impl FnMut(OsString, u32, u64, Option<u64>),
) -> io::Result<usize> {
    let file = OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY.0 | FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path);
    if let Ok(file) = file {
        if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(io::Error::other("Skipped reparse point"));
        }
        thread_local! {static BUF:std::cell::RefCell<Vec<u64>>=std::cell::RefCell::new(vec![0;8192]);}
        if BUF.with_borrow_mut(|buf| {
            enumerate_records(&file, buf, stop, |r| {
                if r.name != "." && r.name != ".." {
                    visit(r.name, r.attributes, r.len, Some(r.allocated));
                }
            })
        })? {
            return Ok(0);
        }
    }
    let mut skipped = 0;
    for entry in fs::read_dir(path)? {
        if stop.load(Relaxed) {
            break;
        }
        if let Ok((name, meta)) = entry.and_then(|e| Ok((e.file_name(), e.metadata()?))) {
            visit(name, meta.file_attributes(), meta.len(), None);
        } else {
            skipped += 1;
        }
    }
    Ok(skipped)
}

struct Directory {
    path: PathBuf,
    _pin: File,
    pending: Vec<OsString>,
}

struct Counter<'a, F> {
    root: &'a Path,
    flag: &'a AtomicBool,
    publish: F,
    tick: Instant,
    stats: Stats,
    issues: Issues,
    categories: BTreeMap<&'static str, u64>,
    children: BTreeMap<String, (u64, bool)>,
}
impl<F: FnMut(Stats)> Counter<'_, F> {
    fn snapshot(&self) -> Stats {
        let mut s = self.stats.clone();
        s.child_count = self.children.len();
        s.skipped = self.issues.skipped;
        s.errors.clone_from(&self.issues.errors);
        s.allocated_exact &= s.skipped == 0;
        s.categories = self
            .categories
            .iter()
            .map(|(k, n)| (k.to_string(), *n))
            .collect();
        s.categories.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        for (k, &(n, folder)) in &self.children {
            if folder && (s.largest_folders.len() < 5 || n > s.largest_folders[4].1) {
                let pos = s.largest_folders.partition_point(|(_, size)| *size >= n);
                s.largest_folders.insert(pos, (k.clone(), n));
                s.largest_folders.truncate(5);
            }
            if s.children.len() < 5 || n > s.children[4].1 {
                let pos = s.children.partition_point(|(_, size)| *size >= n);
                s.children.insert(pos, (k.clone(), n));
                s.children.truncate(5);
            }
        }
        s
    }
    fn progress(&mut self) {
        if self.tick.elapsed() >= Duration::from_millis(90) {
            let snapshot = self.snapshot();
            (self.publish)(snapshot);
            self.tick = Instant::now();
        }
    }
    fn account(&mut self, path: &Path, dir: bool, len: u64, allocated: io::Result<u64>) {
        if let Some(first) = path
            .strip_prefix(self.root)
            .ok()
            .and_then(|s| s.iter().next())
        {
            let key = first.to_string_lossy();
            let n = if let Some(v) = self.children.get_mut(key.as_ref()) {
                v
            } else {
                self.children.entry(key.into_owned()).or_default()
            };
            if !dir {
                n.0 = n.0.saturating_add(len);
            } else {
                n.1 = true;
            }
        }
        if dir {
            self.stats.folders += 1;
            return;
        }
        let files = &mut self.stats.largest_files;
        if len > 0 && (files.len() < 5 || len > files[4].1) {
            let pos = files.partition_point(|(_, n)| *n >= len);
            files.insert(pos, (path.display().to_string(), len));
            files.truncate(5);
        }
        self.stats.files += 1;
        self.stats.bytes = self.stats.bytes.saturating_add(len);
        let category = self.categories.entry(category(path)).or_default();
        *category = category.saturating_add(len);
        match allocated {
            Ok(size) => self.stats.allocated = self.stats.allocated.saturating_add(size),
            Err(e) => {
                self.stats.allocated_exact = false;
                self.issues.warn(path, e);
            }
        }
    }
    fn entry(&mut self, parent: &Path, pending: &mut Vec<OsString>, r: Record) {
        if r.name == "." || r.name == ".." {
            return;
        }
        let path = parent.join(&r.name);
        if r.attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            self.issues
                .skip(&path, io::Error::other("Skipped a link or reparse point"));
        } else if r.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
            pending.push(r.name);
        } else {
            let alloc =
                if r.attributes & (FILE_ATTRIBUTE_COMPRESSED.0 | FILE_ATTRIBUTE_SPARSE_FILE.0) != 0
                {
                    open(&path, false).and_then(|(file, m)| allocation(&file, &m))
                } else {
                    Ok(r.allocated)
                };
            self.account(&path, false, r.len, alloc);
        }
        self.progress();
    }
    fn fallback(&mut self, dir: &mut Directory) -> io::Result<()> {
        for entry in fs::read_dir(&dir.path)? {
            if self.flag.load(Relaxed) {
                break;
            }
            let path = entry?.path();
            match open(&path, false) {
                Ok((_, m)) if m.is_dir() => dir.pending.push(path.file_name().unwrap().to_owned()),
                Ok((f, m)) => self.account(&path, false, m.len(), allocation(&f, &m)),
                Err(e) => self.issues.skip(&path, e),
            }
            self.progress();
        }
        Ok(())
    }
    fn enumerate(&mut self, dir: &mut Directory, buf: &mut [u64]) -> io::Result<()> {
        let stop = self.flag;
        if !enumerate_records(&dir._pin, buf, stop, |r| {
            self.entry(&dir.path, &mut dir.pending, r)
        })? {
            self.fallback(dir)?;
        }
        Ok(())
    }
    fn walk(&mut self) {
        let mut stack: Vec<Directory> = vec![];
        let mut buf = vec![0u64; 8192];
        let mut next = Some(self.root.to_owned());
        while !self.flag.load(Relaxed) {
            if let Some(path) = next.take() {
                let file = match open_access(&path, FILE_LIST_DIRECTORY.0) {
                    Ok((f, m)) if m.is_dir() => f,
                    Ok(_) => {
                        self.issues
                            .skip(&path, io::Error::other("Directory changed"));
                        continue;
                    }
                    Err(e) => {
                        self.issues.skip(&path, e);
                        continue;
                    }
                };
                if path != self.root {
                    self.account(&path, true, 0, Ok(0));
                }
                self.progress();
                let mut dir = Directory {
                    path,
                    _pin: file,
                    pending: Vec::new(),
                };
                if let Err(e) = self.enumerate(&mut dir, &mut buf) {
                    self.issues.skip(&dir.path, e);
                }
                stack.push(dir);
            }
            let Some(top) = stack.last_mut() else {
                break;
            };
            if let Some(name) = top.pending.pop() {
                next = Some(top.path.join(name));
            } else {
                stack.pop();
            }
        }
    }
}

pub(super) fn run(
    path: &Path,
    cancel: &AtomicBool,
    publish: impl FnMut(Stats),
) -> Result<Stats, String> {
    if cancel.load(Relaxed) {
        return Err("Scan cancelled".into());
    }
    let _parents = ancestors(path).map_err(|e| e.to_string())?;
    let (root, m) = open(path, false).map_err(|e| e.to_string())?;
    let stats = Stats {
        dir: m.is_dir(),
        readonly: m.file_attributes() & FILE_ATTRIBUTE_READONLY.0 != 0,
        hidden: m.file_attributes() & FILE_ATTRIBUTE_HIDDEN.0 != 0,
        created: date(m.created()),
        modified: date(m.modified()),
        accessed: date(m.accessed()),
        identity: identify(&root, &m).ok(),
        allocated_exact: true,
        ..Stats::default()
    };
    let mut counter = Counter {
        root: path,
        flag: cancel,
        publish,
        tick: Instant::now(),
        stats,
        issues: Issues::default(),
        categories: BTreeMap::new(),
        children: BTreeMap::new(),
    };
    if m.is_dir() {
        let initial = counter.snapshot();
        (counter.publish)(initial);
        counter.walk();
    } else {
        counter.account(path, false, m.len(), allocation(&root, &m));
    }
    if cancel.load(Relaxed) {
        return Err("Scan cancelled".into());
    }
    Ok(counter.snapshot())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_truncated_and_invalid_directory_offsets() {
        let mut data = [0u8; 96];
        for n in 0..data.len() {
            assert!(parse(&data[..n]).is_err());
        }
        let at = offset_of!(FILE_FULL_DIR_INFO, FileNameLength);
        data[at..at + 4].copy_from_slice(&2u32.to_le_bytes());
        data[offset_of!(FILE_FULL_DIR_INFO, FileName)] = b'a';
        assert_eq!(parse(&data).unwrap().0.name, "a");
        for bad in [2u32, 99, u32::MAX] {
            data[..4].copy_from_slice(&bad.to_le_bytes());
            assert!(parse(&data).is_err());
        }
    }
    #[test]
    fn metadata_arrives_before_walk_and_cancel_is_observed() {
        let root = std::env::temp_dir();
        let stop = AtomicBool::new(false);
        let mut seen = false;
        let result = run(&root, &stop, |s| {
            assert!(s.dir && s.files == 0 && !s.modified.is_empty());
            seen = true;
            stop.store(true, Relaxed);
        });
        assert!(seen && result.is_err());
    }
    #[test]
    fn multiple_buffers_match_direct_allocation_and_limit_top_entries() {
        let folder = std::env::temp_dir().join(format!("Orbit-large-scan-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let mut expected = 0;
        let mut real = 0;
        for i in 0..600 {
            let path = folder.join(format!("{i}-music-東京-{}.wav", "x".repeat(54)));
            let n = if i < 590 { 1 } else { i * 10 };
            fs::write(&path, vec![42u8; n]).unwrap();
            let (f, m) = open(&path, false).unwrap();
            expected += n as u64;
            real += allocation(&f, &m).unwrap();
        }
        let s = run(&folder, &AtomicBool::new(false), |_| {}).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(
            (s.files, s.folders, s.skipped, s.bytes, s.allocated),
            (600, 0, 0, expected, real)
        );
        assert_eq!(s.categories, [("Audio".into(), expected)]);
        assert_eq!(s.child_count, 600);
        assert_eq!(s.children.len(), 5);
        assert_eq!(s.children[0].1, 5990);
        assert_eq!(s.children[4].1, 5950);
    }
}
