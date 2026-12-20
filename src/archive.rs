// SPDX-License-Identifier: MPL-2.0
//! Staged output never overwrites a file. Confirmed direct ZIP edits use ReplaceFile with backup.
use crate::{model, transfer};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        Arc,
    },
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};
#[path = "archive_formats.rs"]
mod formats;
#[path = "archive_write.rs"]
mod write;
use formats::Format;
const MAX: u64 = 1 << 40;
const COUNT: usize = 250_000;
type Result<T> = io::Result<T>;
fn bad(msg: &str) -> io::Error {
    io::Error::other(msg)
}
#[derive(Default)]
pub(crate) struct Progress {
    volumes: std::sync::Mutex<Vec<(PathBuf, ui::Stamp)>>,
    marker: std::sync::OnceLock<Vec<u8>>,
    pub(crate) cancel: Arc<AtomicBool>,
    #[cfg(test)]
    cancel_after: AtomicU64,
    locked: AtomicBool,
    total: AtomicU64,
    bytes: Arc<AtomicU64>,
    items: AtomicU64,
}
impl Progress {
    fn volume(&self, path: &Path) -> Result<File> {
        self.check()?;
        let f = input(path)?;
        self.volumes
            .lock()
            .unwrap()
            .push((path.to_owned(), ui::Stamp::read(&f)?));
        if self.marker.get().is_none() {
            if let Some(mark) = zone(path)? {
                let _ = self.marker.set(mark);
            }
        }
        Ok(f)
    }
    fn check(&self) -> Result<()> {
        if self.cancel.load(Relaxed) {
            Err(bad("Cancelled"))
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Item {
    name: String,
    dir: bool,
    size: u64,
    packed: u64,
    crc: u32,
}
fn validate(name: &str) -> Result<()> {
    if name.len() > 2048
        || name.split('/').count() > 64
        || name
            .split('/')
            .any(|p| model::validate_leaf(p).is_err() || p.encode_utf16().count() > 255)
    {
        return Err(bad("Unsafe or unsupported archive path"));
    }
    Ok(())
}
pub(crate) fn input(path: &Path) -> Result<File> {
    transfer::checked(path)?;
    let f = File::options()
        .read(true)
        .share_mode(1)
        .custom_flags(0x00200000)
        .open(path)?;
    use std::os::windows::fs::MetadataExt;
    let m = f.metadata()?;
    if !m.is_file() || m.file_attributes() & 0x400 != 0 {
        return Err(bad("Expected a regular file"));
    }
    Ok(f)
}
#[path = "archive_volumes.rs"]
mod volumes;
use volumes::Volumes;
fn catalog(path: &Path, p: &Progress) -> Result<(ZipArchive<Volumes>, Vec<Item>)> {
    let mut f = Volumes::open(path, p)?;
    let (count, offset) = volumes::directory(&mut f, path, p)?;
    let mut zip = ZipArchive::new(f)?;
    if zip.len() != count || zip.central_directory_start() != offset {
        return Err(bad("Duplicate or inconsistent entries"));
    }
    let mut total = 0u64;
    let mut rows = Vec::new();
    let mut seen = HashMap::new();
    let mut spans = Vec::new();
    for i in 0..zip.len() {
        p.check()?;
        let e = zip.by_index_raw(i)?;
        if e.encrypted() {
            p.locked.store(true, Relaxed);
        }
        if e.is_symlink()
            || !matches!(
                e.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
        {
            return Err(bad("Linked or unsupported ZIP entry"));
        }
        let dir = e.is_dir();
        let name = e.name().strip_suffix('/').unwrap_or(e.name());
        validate(name)?;
        let mode = e.unix_mode().unwrap_or(0) & 0o170000;
        if mode != 0 && mode != if dir { 0o040000 } else { 0o100000 } {
            return Err(bad("Unsupported special entry"));
        }
        let size = e.size();
        let packed = e.compressed_size();
        total = total.saturating_add(size);
        if total > MAX
            || dir && size != 0
            || size > packed.saturating_mul(1000).saturating_add(1024 * 1024)
        {
            return Err(bad("ZIP expansion limit exceeded"));
        }
        let stop = e
            .data_start()
            .checked_add(packed)
            .filter(|v| *v <= offset)
            .ok_or_else(|| bad("Invalid entry range"))?;
        spans.push((e.header_start(), stop));
        if seen.insert(name.to_uppercase(), dir).is_some() {
            return Err(bad("Duplicate Windows path"));
        }
        rows.push(Item {
            name: name.into(),
            dir,
            size,
            packed,
            crc: e.crc32(),
        });
    }
    spans.sort_unstable();
    if spans.windows(2).any(|w| w[0].1 > w[1].0) {
        return Err(bad("Overlapping ZIP entries"));
    }
    for r in &rows {
        for (i, _) in r.name.match_indices('/') {
            if seen.get(&r.name[..i].to_uppercase()) == Some(&false) {
                return Err(bad("File shadows a directory"));
            }
        }
    }
    Ok((zip, rows))
}

fn stream(mut src: impl Read, mut dst: impl Write, mut remaining: u64, p: &Progress) -> Result<()> {
    let mut b = [0; 65536];
    loop {
        p.check()?;
        let n = src.read(&mut b)?;
        if n == 0 {
            break;
        }
        remaining = remaining
            .checked_sub(n as u64)
            .ok_or_else(|| bad("Entry exceeds declared size"))?;
        dst.write_all(&b[..n])?;
        p.bytes.fetch_add(n as u64, Relaxed);
        #[cfg(test)]
        if p.cancel_after.load(Relaxed) > 0 && p.bytes.load(Relaxed) >= p.cancel_after.load(Relaxed)
        {
            p.cancel.store(true, Relaxed);
        }
    }
    if remaining != 0 {
        return Err(bad("Unexpected end of entry"));
    }
    Ok(())
}
pub(crate) fn stage(
    dest: &Path,
    folder: bool,
    p: &Progress,
    work: impl FnOnce(&Path, Option<File>) -> Result<()>,
) -> Result<()> {
    p.check()?;
    let parent = dest.parent().ok_or_else(|| bad("Choose an output name"))?;
    let parent = transfer::checked(parent)?;
    let _lock = transfer::pin_dir(&parent)?;
    let name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| bad("Invalid output name"))?;
    let target = model::target(&parent, name).map_err(io::Error::other)?;
    let id = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
    let tmp = parent.join(format!(".orbit-{:032x}.partial", id.to_u128()));
    let file = if folder {
        fs::create_dir(&tmp)?;
        None
    } else {
        Some(File::create_new(&tmp)?)
    };
    let result = work(&tmp, file)
        .and_then(|_| p.check())
        .and_then(|_| transfer::guarded_rename(&tmp, &target));
    if let Err(e) = result {
        let cleanup = if folder {
            fs::remove_dir_all(&tmp)
        } else {
            fs::remove_file(&tmp)
        };
        if cleanup.is_err() {
            return Err(io::Error::other(format!("{e} · Inspect {}", tmp.display())));
        }
        return Err(e);
    }
    Ok(())
}
fn zone_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(":Zone.Identifier");
    name.into()
}
fn zone(path: &Path) -> Result<Option<Vec<u8>>> {
    let mut data = Vec::new();
    match File::open(zone_path(path)) {
        Ok(file) => {
            file.take(65537).read_to_end(&mut data)?;
            if data.len() > 65536 {
                return Err(bad("Unexpected download zone length"));
            }
            Ok(Some(data))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(123) => Ok(None),
        Err(e) => Err(e),
    }
}
#[cfg(test)]
fn extract(
    path: &Path,
    dest: &Path,
    expected: &[Item],
    selected: &HashSet<String>,
    p: &Progress,
) -> Result<()> {
    unpack(path, dest, expected, selected, "", p)
}
fn unpack(
    path: &Path,
    dest: &Path,
    rows: &[Item],
    selected: &HashSet<String>,
    key: &str,
    p: &Progress,
) -> Result<()> {
    let fmt = Format::from_path(path).ok_or_else(|| bad("Unknown archive format"))?;

    if selected.is_empty() {
        return Err(bad("Select an item first"));
    }
    let include = |r: &Item| {
        selected.contains(&r.name)
            || r.name
                .match_indices('/')
                .any(|(j, _)| selected.contains(&r.name[..j]))
    };
    let parent = dest.parent().ok_or_else(|| bad("Missing output folder"))?;
    let needed =
        transfer::checked_bytes(rows.iter().filter(|r| !r.dir && include(r)).map(|r| r.size))?;
    p.total.store(needed, Relaxed);
    transfer::require_space(parent, needed, transfer::available(parent))?;
    stage(dest, true, p, |tmp, _| {
        let _root = transfer::pin_dir(tmp)?;
        let mut dirs = HashSet::new();
        formats::visit(path, fmt, key, rows, p, |r, data| {
            p.check()?;
            if !include(r) {
                return Ok(());
            }
            let out = tmp.join(r.name.replace('/', "\\"));
            let parent = if r.dir {
                out.as_path()
            } else {
                out.parent().unwrap()
            };
            let mut at = tmp.to_owned();
            let mut locks = Vec::new();
            for part in parent.strip_prefix(tmp).unwrap().components() {
                at.push(part);
                if dirs.insert(at.clone()) {
                    fs::create_dir(&at)?
                }
                locks.push(transfer::pin_dir(&at)?);
            }
            if !r.dir {
                let output = File::options()
                    .create_new(true)
                    .write(true)
                    .share_mode(3)
                    .open(&out)?;
                if let Some(mark) = p.marker.get() {
                    fs::write(zone_path(&out), mark)?;
                }
                match data {
                    formats::Data::Reader(src) => stream(src, output, r.size, p)?,
                    formats::Data::Rar(slot) => *slot = Some(output),
                }
            }
            p.items.fetch_add(1, Relaxed);
            Ok(())
        })
    })
}

#[cfg(test)]
fn create(paths: &[PathBuf], dest: &Path, p: &Progress) -> Result<()> {
    write::Draft::scan(paths, "", p)?.save(None, dest, &write::Options::default(), p)
}
pub(super) fn supported(path: &Path) -> bool {
    Format::from_path(path).is_some()
}
#[path = "archive_ui.rs"]
mod ui;
pub(super) use ui::Panel;
#[cfg(test)]
#[path = "archive_tests.rs"]
mod tests;
