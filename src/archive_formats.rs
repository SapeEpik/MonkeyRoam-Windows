// SPDX-License-Identifier: MPL-2.0
//! Streaming readers. No codec is given a destination path.
use super::*;
use sevenz_rust2 as seven;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Format {
    #[default]
    Zip,
    Seven,
    Tar,
    Gzip,
    Rar,
}
impl Format {
    pub fn from_path(path: &Path) -> Option<Self> {
        let name = volumes::base(path)
            .file_name()?
            .to_str()?
            .to_ascii_lowercase();
        if name.ends_with(".rar") && volumes::base(path) != path {
            return None;
        }
        [Self::Gzip, Self::Tar, Self::Zip, Self::Seven, Self::Rar]
            .into_iter()
            .find(|f| name.ends_with(f.ext()) || (*f == Self::Gzip && name.ends_with(".tgz")))
    }
    pub fn ext(self) -> &'static str {
        match self {
            Self::Zip => ".zip",
            Self::Tar => ".tar",
            Self::Gzip => ".tar.gz",
            Self::Seven => ".7z",
            Self::Rar => ".rar",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Zip => "ZIP",
            Self::Tar => "TAR",
            Self::Gzip => "TAR.GZ",
            Self::Seven => "7z",
            Self::Rar => "RAR",
        }
    }
}
pub(super) fn check_rows(rows: &[Item]) -> Result<()> {
    if rows.len() > COUNT {
        return Err(bad("Too many archive entries"));
    }
    let mut names = HashMap::new();
    let mut total = 0u64;
    for row in rows {
        validate(&row.name)?;
        if names.insert(row.name.to_uppercase(), row.dir).is_some() {
            return Err(bad(
                "Duplicate archive name. Rename or remove the conflict.",
            ));
        }
        total = total.saturating_add(row.size);
        if total > MAX || row.dir && row.size != 0 {
            return Err(bad("Archive expansion limit exceeded"));
        }
    }
    for row in rows {
        for (i, _) in row.name.match_indices('/') {
            if names.get(&row.name[..i].to_uppercase()) == Some(&false) {
                return Err(bad("A file blocks an archive folder"));
            }
        }
    }
    Ok(())
}
pub(super) enum Data<'a> {
    Reader(&'a mut dyn Read),
    Rar(&'a mut Option<File>),
}
#[path = "archive_rar.rs"]
mod rar;
fn seven_reader(
    path: &Path,
    key: &str,
    p: &Progress,
) -> Result<(seven::ArchiveReader<Volumes>, Vec<Item>)> {
    let file = Volumes::open(path, p)?;
    let len = file.len;
    let reader = seven::ArchiveReader::new_with_memory_limit(file, key.into(), 128 * 1024)
        .map_err(io::Error::other)?;
    if reader.archive().files.len() > COUNT {
        return Err(bad("Too many entries"));
    }
    let mut rows = Vec::new();
    for (index, e) in reader.archive().files.iter().enumerate() {
        if reader.archive().is_file_encrypted(index) {
            p.locked.store(true, Relaxed);
        }
        p.check()?;
        let kind = (e.windows_attributes >> 16) & 0o170000;
        if e.is_anti_item
            || e.windows_attributes & 0x400 != 0
            || kind != 0 && kind != if e.is_directory { 0o040000 } else { 0o100000 }
        {
            return Err(bad("Unsupported 7z link or special entry"));
        }
        rows.push(Item {
            name: e.name.strip_suffix('/').unwrap_or(&e.name).into(),
            size: e.size,
            packed: e.compressed_size,
            crc: e.crc as u32,
            dir: e.is_directory,
        });
    }
    check_rows(&rows)?;
    if rows.iter().map(|r| r.size).sum::<u64>()
        > len.saturating_mul(1000).saturating_add(1024 * 1024)
    {
        return Err(bad("7z expansion limit exceeded"));
    }
    Ok((reader, rows))
}
struct Checked<'a> {
    src: Box<dyn Read>,
    p: &'a Progress,
}
impl Read for Checked<'_> {
    fn read(&mut self, b: &mut [u8]) -> Result<usize> {
        self.p.check()?;
        self.src.read(b)
    }
}
fn tar_walk(
    path: &Path,
    gzip: bool,
    p: &Progress,
    mut visit: impl FnMut(&Item, Data<'_>) -> Result<()>,
) -> Result<Vec<Item>> {
    let f = Volumes::open(path, p)?;
    let len = f.len;
    let max = if gzip {
        MAX.min(len.saturating_mul(1000).saturating_add(1024 * 1024))
    } else {
        MAX
    };
    let src: Box<dyn Read> = if gzip {
        Box::new(flate2::read::MultiGzDecoder::new(io::BufReader::new(f)))
    } else {
        Box::new(f)
    };
    let mut tar = tar::Archive::new(Checked { src, p }.take(max + 96 * 1024 * 1024));
    let mut rows = Vec::new();
    let mut total = 0u64;
    // Bound long-name and PAX records before allowing a decoder to buffer them.
    let mut extended: Option<Vec<u8>> = None;
    let mut extensions = 0;
    for entry in tar.entries()?.raw(true) {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if kind.is_gnu_longname()
            || kind.is_pax_local_extensions()
            || kind.is_pax_global_extensions()
        {
            extensions += 1;
            if entry.size() > 65536 || extensions > COUNT {
                return Err(bad("TAR extension limit exceeded"));
            }
            if kind.is_gnu_longname() {
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes)?;
                if bytes.last() == Some(&0) {
                    bytes.pop();
                }
                if extended.replace(bytes).is_some() {
                    return Err(bad("Duplicate TAR path"));
                }
            } else if let Some(fields) = entry.pax_extensions()? {
                for field in fields {
                    let field = field?;
                    match field.key_bytes() {
                        b"path" if kind.is_pax_local_extensions() => {
                            if extended.replace(field.value_bytes().to_vec()).is_some() {
                                return Err(bad("Duplicate TAR path"));
                            }
                        }
                        b"size" | b"linkpath" | b"path" => {
                            return Err(bad("Unsupported TAR extension"))
                        }
                        k if k.starts_with(b"GNU.sparse") => {
                            return Err(bad("Sparse TAR files are unsupported"))
                        }
                        _ => {}
                    }
                }
            }
            continue;
        }
        if !kind.is_dir() && !kind.is_file() {
            return Err(bad("TAR links and special files are unsupported"));
        }
        let path = extended
            .take()
            .map(std::borrow::Cow::Owned)
            .unwrap_or_else(|| entry.path_bytes());
        let name = std::str::from_utf8(&path).map_err(|_| bad("TAR names must use UTF-8"))?;
        let name = name.strip_prefix("./").unwrap_or(name);
        if kind.is_dir() && matches!(name, "" | ".") {
            continue;
        }
        let name = if kind.is_dir() {
            name.strip_suffix('/').unwrap_or(name)
        } else {
            name
        };
        validate(name)?;
        let size = entry.size();
        total = total.saturating_add(size);
        if rows.len() >= COUNT || total > max || kind.is_dir() && size != 0 {
            return Err(bad("TAR limits exceeded"));
        }
        let row = Item {
            name: name.into(),
            size,
            packed: if gzip { 0 } else { size },
            dir: kind.is_dir(),
            crc: entry.header().cksum()?,
        };
        visit(&row, Data::Reader(&mut entry))?;
        rows.push(row);
    }
    if extended.is_some() {
        return Err(bad("Missing TAR entry"));
    }
    let mut rest = tar.into_inner();
    let mut buf = [0; 8192];
    loop {
        let n = rest.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if buf[..n].iter().any(|b| *b != 0) {
            return Err(bad("Unexpected data after TAR"));
        }
    }
    if rest.limit() == 0 || len == 0 {
        return Err(bad("Invalid or oversized TAR"));
    }
    check_rows(&rows)?;
    Ok(rows)
}
pub(super) fn load(path: &Path, fmt: Format, key: &str, p: &Progress) -> Result<Vec<Item>> {
    match fmt {
        Format::Zip => catalog(path, p).map(|(_, r)| r),
        Format::Seven => seven_reader(path, key, p).map(|(_, r)| r),
        Format::Rar => rar::read(path, key, p).map(|(_, r)| r),
        _ => tar_walk(path, fmt == Format::Gzip, p, |_, _| Ok(())),
    }
}
pub(super) fn visit(
    path: &Path,
    fmt: Format,
    key: &str,
    expected: &[Item],
    p: &Progress,
    mut action: impl FnMut(&Item, Data<'_>) -> Result<()>,
) -> Result<()> {
    let changed = || bad("Archive changed. Open it again.");
    match fmt {
        Format::Zip => {
            let (mut zip, rows) = catalog(path, p)?;
            if rows != expected {
                return Err(changed());
            }
            for (i, row) in rows.iter().enumerate() {
                p.check()?;
                let mut f = if key.is_empty() {
                    zip.by_index(i)
                } else {
                    zip.by_index_decrypt(i, key.as_bytes())
                }?;
                action(row, Data::Reader(&mut f))?;
            }
        }
        Format::Seven => {
            let (mut arc, rows) = seven_reader(path, key, p)?;
            if rows != expected {
                return Err(changed());
            }
            let mut lookup: HashMap<_, _> = rows.iter().map(|r| (r.name.as_str(), r)).collect();
            arc.for_each_entries(|e, src| {
                p.check()?;
                let row = lookup
                    .remove(e.name.strip_suffix('/').unwrap_or(&e.name))
                    .ok_or_else(changed)?;
                action(row, Data::Reader(src))?;
                Ok(true)
            })
            .map_err(io::Error::other)?;
            if !lookup.is_empty() {
                return Err(changed());
            }
        }
        Format::Rar => rar::visit(path, key, expected, p, action)?,
        _ => {
            let mut n = 0;
            let rows = tar_walk(path, fmt == Format::Gzip, p, |row, data| {
                if expected.get(n) != Some(row) {
                    return Err(changed());
                }
                n += 1;
                action(row, data)
            })?;
            if rows.len() != expected.len() {
                return Err(changed());
            }
        }
    }
    Ok(())
}
pub(super) fn verify(
    path: &Path,
    fmt: Format,
    key: &str,
    rows: &[Item],
    p: &Progress,
) -> Result<()> {
    visit(path, fmt, key, rows, p, |r, data| {
        if !r.dir {
            if let Data::Reader(src) = data {
                stream(src, io::sink(), r.size, p)?;
            }
        }
        p.items.fetch_add(1, Relaxed);
        Ok(())
    })
}
