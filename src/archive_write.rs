// SPDX-License-Identifier: MPL-2.0
use super::*;
use sevenz_rust2 as seven;
use zeroize::Zeroizing;
#[derive(Clone)]
pub(super) struct Options {
    pub format: Format,
    pub level: u32,
    pub split: Option<u64>,
    pub password: Zeroizing<String>,
}
impl Options {
    pub fn destination(&self, dest: &Path) -> PathBuf {
        let mut path = dest.as_os_str().to_owned();
        if self.split.is_some() {
            path.push(".parts")
        }
        path.into()
    }
}
impl Default for Options {
    fn default() -> Self {
        Self {
            format: Format::Zip,
            level: 6,
            split: None,
            password: Default::default(),
        }
    }
}
#[derive(Clone)]
enum Origin {
    Original(String),
    Disk(PathBuf),
    Empty,
}
#[derive(Clone, Default)]
pub(super) struct Draft(Vec<(Item, Origin)>);
impl Draft {
    pub fn scan(paths: &[PathBuf], prefix: &str, p: &Progress) -> Result<Self> {
        let mut todo = Vec::new();
        for path in paths {
            transfer::checked(path)?;
            todo.push((path.clone(), prefix.to_owned()));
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
                return Err(bad("Duplicate archive name"));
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
                return Err(bad("Archive limit exceeded"));
            }
            plan.push((
                Item {
                    name,
                    dir: m.is_dir(),
                    size: if m.is_dir() { 0 } else { m.len() },
                    packed: 0,
                    crc: 0,
                },
                Origin::Disk(path),
            ));
        }
        Ok(Self(plan))
    }

    pub fn original(rows: &[Item]) -> Self {
        Self(
            rows.iter()
                .map(|r| (r.clone(), Origin::Original(r.name.clone())))
                .collect(),
        )
    }
    pub fn rows(&self) -> Vec<Item> {
        self.0.iter().map(|(r, _)| r.clone()).collect()
    }
    pub fn append(&mut self, other: Self) -> Result<()> {
        let n = self.0.len();
        self.0.extend(other.0);
        if let Err(e) = formats::check_rows(&self.rows()) {
            self.0.truncate(n);
            return Err(e);
        }
        Ok(())
    }
    pub fn folder(&mut self, name: String) -> Result<()> {
        if self
            .0
            .iter()
            .any(|(r, _)| r.name.starts_with(&format!("{name}/")))
        {
            return Err(bad("Folder already exists"));
        }
        self.append(Self(vec![(
            Item {
                name,
                dir: true,
                size: 0,
                packed: 0,
                crc: 0,
            },
            Origin::Empty,
        )]))
    }
    pub fn relocate(&mut self, from: &str, to: &str) -> Result<()> {
        validate(to)?;
        let key = to.to_uppercase();
        let prefix = format!("{key}/");
        if key.starts_with(&format!("{}/", from.to_uppercase())) {
            return Err(bad("Choose a destination outside the selected folder."));
        }
        let mut next = self.clone();
        let mut found = false;
        for (r, _) in &mut next.0 {
            if r.name == from
                || r.name
                    .strip_prefix(from)
                    .is_some_and(|s| s.starts_with('/'))
            {
                r.name = format!("{to}{}", &r.name[from.len()..]);
                found = true;
            } else if r.name.to_uppercase() == key || r.name.to_uppercase().starts_with(&prefix) {
                return Err(bad("That name is already in use."));
            }
        }
        if !found {
            return Err(bad("Select an archive entry."));
        }
        formats::check_rows(&next.rows())?;
        *self = next;
        Ok(())
    }
    pub fn remove(&mut self, selected: &HashSet<String>) {
        self.0.retain(|(r, _)| {
            !selected.contains(&r.name)
                && !r
                    .name
                    .match_indices('/')
                    .any(|(i, _)| selected.contains(&r.name[..i]))
        });
    }
    pub fn save(
        &self,
        source: Option<(&Path, &[Item], &str)>,
        dest: &Path,
        opts: &Options,
        p: &Progress,
    ) -> Result<()> {
        if self.0.is_empty() {
            return Err(bad("Add at least one entry."));
        }
        if volumes::base(dest) != dest || Format::from_path(dest) != Some(opts.format) {
            return Err(bad(&format!(
                "Choose a filename ending in {}",
                opts.format.ext()
            )));
        }
        if !opts.password.is_empty() && opts.format != Format::Zip {
            return Err(bad("Choose ZIP to encrypt this archive."));
        }
        if let Some(size) = opts.split {
            if size == 0 {
                return Err(bad("Invalid part size"));
            }
            let folder = opts.destination(dest);
            return stage(&folder, true, p, |tmp, _| {
                let _root = transfer::pin_dir(tmp)?;
                let leaf = dest
                    .file_name()
                    .and_then(|v| v.to_str())
                    .ok_or_else(|| bad("Invalid archive name"))?;
                let full = tmp.join(leaf);
                let single = Options {
                    split: None,
                    ..opts.clone()
                };
                // Reserve the split and final verification passes in the progress bar.
                self.save_single(source, &full, &single, p, true)?;
                let mut file = input(&full)?;
                let mark = zone(&full)?;
                let len = file.metadata()?.len();
                let count = len.div_ceil(size);
                if count > volumes::PARTS as u64 {
                    return Err(bad("Choose a larger part size (maximum 1024 parts)"));
                }
                transfer::require_space(tmp, len, transfer::available(tmp))?;
                let total = self.0.iter().map(|(r, _)| r.size).sum::<u64>();
                p.total.store(total * 3 + len, Relaxed);
                for i in 0..count {
                    p.check()?;
                    let part = tmp.join(format!("{leaf}.{:03}", i + 1));
                    let mut out = File::create_new(&part)?;
                    let n = size.min(len - i * size);
                    stream((&mut file).take(n), &mut out, n, p)?;
                    out.sync_all()?;
                    drop(out);
                    if let Some(mark) = &mark {
                        fs::write(zone_path(&part), mark)?;
                    }
                }
                drop(file);
                fs::remove_file(full)?;
                let first = tmp.join(format!("{leaf}.001"));
                let rows = formats::load(&first, opts.format, &opts.password, p)?;
                formats::verify(&first, opts.format, &opts.password, &rows, p)
            });
        }
        self.save_single(source, dest, opts, p, false)
    }
    fn save_single(
        &self,
        source: Option<(&Path, &[Item], &str)>,
        dest: &Path,
        opts: &Options,
        p: &Progress,
        splitting: bool,
    ) -> Result<()> {
        let rows = self.rows();
        formats::check_rows(&rows)?;
        let total = rows.iter().map(|r| r.size).sum::<u64>();
        p.total
            .store(total * if splitting { 4 } else { 2 }, Relaxed);
        let mut mark = source.map(|(path, _, _)| zone(path)).transpose()?.flatten();
        stage(dest, false, p, |tmp, file| {
            let mut writer = Writer::open(file.unwrap(), opts)?;
            if let Some((path, base, key)) = source {
                let original: HashMap<_, _> = self
                    .0
                    .iter()
                    .filter_map(|(r, o)| match o {
                        Origin::Original(name) => Some((name.as_str(), r)),
                        _ => None,
                    })
                    .collect();
                let fmt = Format::from_path(path).ok_or_else(|| bad("Unknown archive format"))?;
                formats::visit(path, fmt, key, base, p, |entry, data| {
                    if let Some(row) = original.get(entry.name.as_str()) {
                        let formats::Data::Reader(reader) = data else {
                            return Err(bad("RAR is read-only"));
                        };
                        writer.add(row, reader, opts, p)?;
                    }
                    Ok(())
                })?;
            }
            for (r, o) in &self.0 {
                p.check()?;
                match o {
                    Origin::Original(_) => continue,
                    Origin::Empty => writer.add(r, &mut io::empty(), opts, p)?,
                    Origin::Disk(path) => {
                        if r.dir {
                            writer.add(r, &mut io::empty(), opts, p)?;
                        } else {
                            let mut file = input(path)?;
                            if file.metadata()?.len() != r.size {
                                return Err(bad("Source size changed. Add it again."));
                            }
                            if mark.is_none() {
                                mark = zone(path)?;
                            }
                            writer.add(r, &mut file, opts, p)?;
                        }
                    }
                }
            }
            writer.finish()?.sync_all()?;
            if let Some(zone) = mark.as_ref().or(p.marker.get()) {
                fs::write(zone_path(tmp), zone)?;
            }
            let actual = formats::load(tmp, opts.format, &opts.password, p)?;
            let summary = |v: &[Item]| {
                v.iter()
                    .map(|r| (r.name.clone(), r.dir, r.size))
                    .collect::<HashSet<_>>()
            };
            if summary(&actual) != summary(&rows) {
                return Err(bad("Written archive does not match the plan"));
            }
            formats::verify(tmp, opts.format, &opts.password, &actual, p)
        })
    }
}

struct Meter<'a> {
    src: &'a mut dyn Read,
    left: u64,
    p: &'a Progress,
}
impl Read for Meter<'_> {
    fn read(&mut self, b: &mut [u8]) -> Result<usize> {
        self.p.check()?;
        let n = self.src.read(b)?;
        self.left = self
            .left
            .checked_sub(n as u64)
            .ok_or_else(|| bad("Entry grew during compression"))?;
        self.p.bytes.fetch_add(n as u64, Relaxed);
        if n == 0 && self.left != 0 {
            return Err(bad("Truncated input"));
        }
        Ok(n)
    }
}
enum Writer {
    Zip(Box<ZipWriter<File>>),
    Seven(Box<seven::ArchiveWriter<File>>),
    Tar(tar::Builder<File>),
    Gzip(Box<tar::Builder<flate2::write::GzEncoder<File>>>),
}
impl Writer {
    fn open(file: File, o: &Options) -> Result<Self> {
        Ok(match o.format {
            Format::Zip => Self::Zip(Box::new(ZipWriter::new(file))),
            Format::Seven => {
                let mut z = seven::ArchiveWriter::new(file).map_err(io::Error::other)?;
                z.set_content_methods(vec![seven::encoder_options::Lzma2Options::from_level(
                    o.level.min(7),
                )
                .into()]);
                Self::Seven(Box::new(z))
            }
            Format::Tar => Self::Tar(tar::Builder::new(file)),
            Format::Gzip => Self::Gzip(Box::new(tar::Builder::new(flate2::write::GzEncoder::new(
                file,
                flate2::Compression::new(o.level),
            )))),
            Format::Rar => return Err(bad("RAR is read-only")),
        })
    }
    fn add(&mut self, r: &Item, src: &mut dyn Read, o: &Options, p: &Progress) -> Result<()> {
        p.check()?;
        match self {
            Self::Zip(z) => {
                if r.dir {
                    z.add_directory(&r.name, SimpleFileOptions::default())?;
                } else {
                    let options = if o.level == 0 {
                        SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
                    } else {
                        SimpleFileOptions::default()
                            .compression_method(CompressionMethod::Deflated)
                            .compression_level(Some(o.level.into()))
                    };
                    let options = options.large_file(r.size >= (1u64 << 32) - (16 << 20));
                    let options = if o.password.is_empty() {
                        options
                    } else {
                        options.with_aes_encryption(zip::AesMode::Aes256, &o.password)
                    };
                    z.start_file(&r.name, options)?;
                    stream(src, z, r.size, p)?;
                }
            }
            Self::Seven(z) => {
                let entry = if r.dir {
                    seven::ArchiveEntry::new_directory(&r.name)
                } else {
                    seven::ArchiveEntry::new_file(&r.name)
                };
                let mut reader = Meter {
                    src,
                    left: r.size,
                    p,
                };
                z.push_archive_entry(entry, (!r.dir).then_some(&mut reader))
                    .map_err(io::Error::other)?;
                if reader.left != 0 {
                    return Err(bad("Incomplete 7z entry"));
                }
            }
            _ => {
                let mut header = tar::Header::new_gnu();
                header.set_entry_type(if r.dir {
                    tar::EntryType::Directory
                } else {
                    tar::EntryType::Regular
                });
                header.set_size(r.size);
                header.set_mode(if r.dir { 0o755 } else { 0o644 });
                header.set_cksum();
                let mut reader = Meter {
                    src,
                    left: r.size,
                    p,
                };
                match self {
                    Self::Tar(z) => z.append_data(&mut header, &r.name, &mut reader)?,
                    Self::Gzip(z) => z.append_data(&mut header, &r.name, &mut reader)?,
                    _ => unreachable!(),
                }
                if reader.left != 0 {
                    return Err(bad("Incomplete TAR entry"));
                }
            }
        }
        p.items.fetch_add(1, Relaxed);
        Ok(())
    }
    fn finish(self) -> Result<File> {
        match self {
            Self::Zip(z) => Ok(z.finish()?),
            Self::Seven(z) => z.finish(),
            Self::Tar(z) => z.into_inner(),
            Self::Gzip(z) => z.into_inner()?.finish(),
        }
    }
}
