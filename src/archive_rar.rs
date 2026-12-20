// SPDX-License-Identifier: MPL-2.0
use super::*;
use rars::{Archive, ArchiveReadOptions, AttrSource};
fn options(key: &str) -> ArchiveReadOptions<'_> {
    ArchiveReadOptions::with_optional_password((!key.is_empty()).then_some(key.as_bytes()))
        .with_max_header_count(COUNT as u64 + 16)
        .with_max_header_bytes(128 << 20)
        .with_max_member_output_bytes(MAX)
        .with_max_total_output_bytes(MAX)
        .with_max_reader_workspace_bytes(256 << 20)
        .with_max_rar50_dictionary_bytes(128 << 20)
        .with_strict_member_sizes(true)
        .with_rar3_vm_programs(false)
}
fn next(path: &Path, index: usize) -> Result<PathBuf> {
    let stem = path
        .file_stem()
        .and_then(|v| v.to_str())
        .ok_or_else(|| bad("Invalid RAR name"))?;
    if let Some((base, part)) = stem.rsplit_once('.') {
        if part.to_ascii_lowercase().starts_with("part") && part[4..].parse::<usize>().is_ok() {
            let width = part.len() - 4;
            if width > 8 || part[4..].parse::<usize>() != Ok(1) {
                return Err(bad("Open the first RAR volume"));
            }
            return Ok(path.with_file_name(format!("{base}.part{:0width$}.rar", index + 1)));
        }
    }
    let letter = b'r' + ((index - 1) / 100) as u8;
    if letter > b'z' {
        return Err(bad("Too many legacy RAR volumes"));
    }
    Ok(path.with_extension(format!("{}{:02}", letter as char, (index - 1) % 100)))
}
fn name(raw: &[u8]) -> Result<String> {
    let text = std::str::from_utf8(raw)
        .map_err(|_| bad("Unsupported RAR filename encoding"))?
        .replace('\\', "/");
    Ok(text.strip_suffix('/').unwrap_or(&text).to_owned())
}
pub(super) fn read(path: &Path, key: &str, p: &Progress) -> Result<(Vec<Archive>, Vec<Item>)> {
    let mut files = Vec::new();
    let mut part = path.to_owned();
    let mut count = 0;
    loop {
        p.check()?;
        let file = p
            .volume(&part)
            .map_err(|e| bad(&format!("Cannot open {} ({e})", model::label(&part))))?;
        let arc = rars::ArchiveReader::read_reader_with_options(file, options(key))
            .map_err(io::Error::other)?;
        if files.is_empty() && arc.is_first_volume() == Some(false) && arc.is_volume() {
            return Err(bad("Open the first RAR volume"));
        }
        if arc.truncation().is_some() || !arc.header_damage().is_empty() {
            return Err(bad("Damaged RAR volume"));
        }
        if arc.has_encrypted_headers() {
            p.locked.store(true, Relaxed)
        }
        let more = arc.has_next_volume() == Some(true);
        count += arc.member_refs().count();
        if count > COUNT + volumes::PARTS {
            return Err(bad("Too many RAR entries"));
        }
        files.push(arc);
        if !more {
            break;
        }
        if files.len() >= volumes::PARTS {
            return Err(bad("Too many RAR volumes"));
        }
        part = next(path, files.len())?;
    }
    let mut rows = vec![];
    for member in rars::volume_members(&files).map_err(io::Error::other)? {
        p.check()?;
        let m = &member.meta;
        let special = match m.attr_source() {
            AttrSource::Unix => !matches!(m.file_attr & 0o170000, 0 | 0o040000 | 0o100000),
            AttrSource::Dos => m.file_attr & 0x400 != 0,
            _ => false,
        };
        if m.is_redirection || special {
            return Err(bad("RAR links and special files are unsupported"));
        }
        if m.is_encrypted {
            p.locked.store(true, Relaxed)
        }
        rows.push(Item {
            name: name(&m.name)?,
            dir: m.is_directory,
            size: m.unpacked_size,
            packed: m.packed_size,
            crc: member.crc32().unwrap_or_default(),
        });
    }
    check_rows(&rows)?;
    let packed = rows
        .iter()
        .fold(0u64, |sum, r| sum.saturating_add(r.packed));
    if rows.iter().map(|r| r.size).sum::<u64>()
        > packed.saturating_mul(1000).saturating_add(1 << 20)
    {
        return Err(bad("RAR expansion limit exceeded"));
    }
    Ok((files, rows))
}
// The decoder owns the writer. It never receives an output path.
struct Sink {
    output: Option<File>,
    left: u64,
    cancel: Arc<AtomicBool>,
    bytes: Arc<AtomicU64>,
    complete: Arc<AtomicBool>,
}
impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> Result<usize> {
        if self.cancel.load(Relaxed) {
            return Err(bad("Cancelled"));
        }
        self.left = self
            .left
            .checked_sub(buf.len() as u64)
            .ok_or_else(|| bad("Invalid RAR size"))?;
        if let Some(out) = &mut self.output {
            out.write_all(buf)?
        }
        self.bytes.fetch_add(buf.len() as u64, Relaxed);
        Ok(buf.len())
    }
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}
impl Drop for Sink {
    fn drop(&mut self) {
        if self.left != 0 {
            self.complete.store(false, Relaxed)
        }
    }
}
pub(super) fn visit(
    path: &Path,
    key: &str,
    expected: &[Item],
    p: &Progress,
    mut action: impl FnMut(&Item, Data<'_>) -> Result<()>,
) -> Result<()> {
    let (files, rows) = read(path, key, p)?;
    if rows != expected {
        return Err(bad("Archive changed. Open it again."));
    }
    // Solid archives also decode the members that the user skipped.
    p.total.store(rows.iter().map(|r| r.size).sum(), Relaxed);
    let mut lookup = HashMap::new();
    for r in &rows {
        if r.dir {
            action(r, Data::Reader(&mut io::empty()))?
        } else {
            lookup.insert(&r.name, r);
        }
    }
    let complete = Arc::new(AtomicBool::new(true));
    rars::extract_volumes_to_with_options(&files, options(key), |meta| {
        p.check()?;
        if meta.is_directory {
            return Ok(Box::new(io::sink()));
        }
        let row = lookup
            .remove(&name(&meta.name)?)
            .ok_or_else(|| bad("Unexpected RAR entry"))?;
        let mut output = None;
        action(row, Data::Rar(&mut output))?;
        Ok(Box::new(Sink {
            output,
            left: row.size,
            cancel: p.cancel.clone(),
            bytes: p.bytes.clone(),
            complete: complete.clone(),
        }))
    })
    .map_err(io::Error::other)?;
    if !lookup.is_empty() || !complete.load(Relaxed) {
        return Err(bad("Incomplete RAR data"));
    }
    Ok(())
}
