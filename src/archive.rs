// SPDX-License-Identifier: MPL-2.0
//! ZIP operations always write to a fresh sibling and publish without replacement.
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
const MAX: u64 = 3 * 1024 * 1024 * 1024;
const COUNT: usize = 50_000;
type Result<T> = io::Result<T>;
fn bad(msg: &str) -> io::Error {
    io::Error::other(msg)
}
#[derive(Default)]
struct Progress {
    cancel: AtomicBool,
    #[cfg(test)]
    cancel_after: AtomicU64,
    bytes: AtomicU64,
    items: AtomicU64,
}
impl Progress {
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
        return Err(bad("Unsafe or unsupported ZIP path"));
    }
    Ok(())
}
fn input(path: &Path) -> Result<File> {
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
fn catalog(path: &Path, p: &Progress) -> Result<(ZipArchive<File>, Vec<Item>)> {
    let mut f = input(path)?;
    let len = f.metadata()?.len();
    let n = len.min(65557);
    f.seek(SeekFrom::End(-(n as i64)))?;
    let mut tail = vec![0; n as usize];
    f.read_exact(&mut tail)?;
    let end = tail
        .windows(4)
        .rposition(|b| b == b"PK\x05\x06")
        .and_then(|i| tail.get(i..))
        .filter(|b| b.len() >= 22)
        .ok_or_else(|| bad("Missing ZIP directory"))?;
    let count = u16::from_le_bytes([end[10], end[11]]) as usize;
    let cd = u32::from_le_bytes(end[12..16].try_into().unwrap()) as u64;
    let offset = u32::from_le_bytes(end[16..20].try_into().unwrap()) as u64;
    if count > COUNT
        || cd > 32 * 1024 * 1024
        || offset + cd + end.len() as u64 != len
        || end[4..8] != [0; 4]
        || end[8..10] != end[10..12]
        || end.len() != 22 + u16::from_le_bytes([end[20], end[21]]) as usize
    {
        return Err(bad(
            "Unsupported ZIP directory, ZIP64 or archive limit exceeded",
        ));
    }
    f.rewind()?;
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
        if e.encrypted()
            || e.is_symlink()
            || !matches!(
                e.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
        {
            return Err(bad("Encrypted, linked or unsupported ZIP entry"));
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
fn stage(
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
fn extract(
    path: &Path,
    dest: &Path,
    expected: &[Item],
    selected: &HashSet<String>,
    p: &Progress,
) -> Result<()> {
    let (mut zip, rows) = catalog(path, p)?;
    let mark = zone(path)?;
    if rows != expected {
        return Err(bad("Archive changed. Open it again."));
    }
    if selected.is_empty() {
        return Err(bad("Select an item first"));
    }
    stage(dest, true, p, |tmp, _| {
        let _root = transfer::pin_dir(tmp)?;
        let mut dirs = HashSet::new();
        for (i, r) in rows.iter().enumerate() {
            p.check()?;
            if !selected.contains(&r.name)
                && !r
                    .name
                    .match_indices('/')
                    .any(|(j, _)| selected.contains(&r.name[..j]))
            {
                continue;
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
                let mut output = File::options()
                    .create_new(true)
                    .write(true)
                    .share_mode(3)
                    .open(&out)?;
                if let Some(mark) = &mark {
                    fs::write(zone_path(&out), mark)?;
                }
                stream(zip.by_index(i)?, &mut output, r.size, p)?;
            }
            p.items.fetch_add(1, Relaxed);
        }
        Ok(())
    })
}

fn create(paths: &[PathBuf], dest: &Path, p: &Progress) -> Result<()> {
    if paths.is_empty() || !is_zip(dest) {
        return Err(bad("Choose a .zip output file"));
    }
    let mut todo = Vec::new();
    for path in paths {
        transfer::checked(path)?;
        todo.push((path.clone(), String::new()));
    }
    let mut plan = Vec::new();
    let mut total = 0u64;
    let mut names = HashSet::new();
    while let Some((path, prefix)) = todo.pop() {
        p.check()?;
        let leaf = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| bad("Invalid Unicode name"))?;
        let name = format!("{prefix}{leaf}");
        validate(&name)?;
        if !names.insert(name.to_uppercase()) {
            return Err(bad("Duplicate ZIP name"));
        }
        transfer::checked(&path)?;
        let m = transfer::plain(&path)?;
        if m.is_dir() {
            for child in fs::read_dir(&path)? {
                p.check()?;
                if todo.len() + plan.len() + 1 >= COUNT {
                    return Err(bad("Too many entries"));
                }
                todo.push((child?.path(), format!("{name}/")));
            }
        } else {
            total = total.saturating_add(m.len());
        }
        if total > MAX || plan.len() >= COUNT {
            return Err(bad("ZIP limit exceeded"));
        }
        plan.push((path, name, m));
    }
    stage(dest, false, p, |tmp, file| {
        let mut zip = ZipWriter::new(file.unwrap());
        for (src, name, m) in plan {
            p.check()?;
            if m.is_dir() {
                zip.add_directory(name, SimpleFileOptions::default())?;
            } else {
                let file = input(&src)?;
                zip.start_file(
                    name,
                    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
                )?;
                stream(file, &mut zip, m.len(), p)?;
            }
            p.items.fetch_add(1, Relaxed);
        }
        zip.finish()?.sync_all()?;
        catalog(tmp, p)?;
        Ok(())
    })
}
pub(super) fn is_zip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}
#[path = "archive_ui.rs"]
mod ui;
pub(super) use ui::Panel;
#[cfg(test)]
#[path = "archive_tests.rs"]
mod tests;
