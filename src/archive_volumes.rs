// SPDX-License-Identifier: MPL-2.0
use super::*;
pub(super) const PARTS: usize = 1024;
pub(super) fn base(path: &Path) -> &Path {
    if path.extension().is_some_and(|s| s == "001") {
        Path::new(path.file_stem().unwrap())
    } else {
        path
    }
}
pub(super) fn paths(path: &Path) -> Result<Vec<PathBuf>> {
    let mut files = vec![path.to_owned()];
    if base(path) == path {
        return Ok(files);
    }
    let stem = base(path)
        .to_str()
        .ok_or_else(|| bad("Invalid volume name"))?;
    let prefix = format!("{stem}.");
    let mut last = 1;
    for e in fs::read_dir(path.parent().unwrap())? {
        let name = e?.file_name();
        let Some(n) = name.to_str().and_then(|s| s.strip_prefix(&prefix)) else {
            continue;
        };
        if let Ok(i) = n.parse::<usize>() {
            if n == format!("{i:03}") {
                last = last.max(i)
            }
        }
    }
    if last > PARTS {
        return Err(bad("Too many volumes (maximum 1024)"));
    }
    for i in 2..=last {
        files.push(path.with_file_name(format!("{stem}.{i:03}")))
    }
    Ok(files)
}
pub(super) struct Volumes {
    files: Vec<(u64, File)>,
    pos: u64,
    pub len: u64,
    directory_overlay: Vec<u8>,
}
impl Volumes {
    pub fn open(path: &Path, p: &Progress) -> Result<Self> {
        let mut files = vec![];
        let mut len = 0u64;
        for part in paths(path)? {
            let f = p
                .volume(&part)
                .map_err(|e| bad(&format!("Cannot open {} ({e})", model::label(&part))))?;
            let size = f.metadata()?.len();
            if size == 0 {
                return Err(bad("Empty archive volume"));
            }
            files.push((len, f));
            len = len
                .checked_add(size)
                .filter(|v| *v <= i64::MAX as u64)
                .ok_or_else(|| bad("Volume set too large"))?;
        }
        Ok(Self {
            files,
            pos: 0,
            len,
            directory_overlay: vec![],
        })
    }
}
impl Seek for Volumes {
    fn seek(&mut self, from: SeekFrom) -> Result<u64> {
        self.pos = match from {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
        }
        .ok_or_else(|| bad("Invalid archive offset"))?;
        Ok(self.pos)
    }
}
impl Read for Volumes {
    fn read(&mut self, b: &mut [u8]) -> Result<usize> {
        if self.pos >= self.len {
            return Ok(0);
        }
        let start = self.len - self.directory_overlay.len() as u64;
        if self.pos >= start {
            let mut tail = &self.directory_overlay[(self.pos - start) as usize..];
            let n = tail.read(b)?;
            self.pos += n as u64;
            return Ok(n);
        }
        let limit = (start - self.pos).min(b.len() as u64) as usize;
        let b = &mut b[..limit];
        let i = self.files.partition_point(|(start, _)| *start <= self.pos) - 1;
        let (start, f) = &self.files[i];
        use std::os::windows::fs::FileExt;
        let n = f.seek_read(b, self.pos - *start)?;
        self.pos += n as u64;
        Ok(n)
    }
}
fn word(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes(b[i..i + 2].try_into().unwrap())
}
fn dword(b: &[u8], i: usize) -> u64 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap()).into()
}
fn wide(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap())
}
pub(super) fn directory(f: &mut Volumes, path: &Path, p: &Progress) -> Result<(usize, u64)> {
    let len = f.len;
    let n = len.min(65557);
    f.seek(SeekFrom::End(-(n as i64)))?;
    let mut tail = vec![0; n as usize];
    f.read_exact(&mut tail)?;
    let invalid = || bad("Invalid or incomplete ZIP directory");
    let i = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| {
            tail[i..].starts_with(b"PK\x05\x06")
                && i + 22 + word(&tail, i + 20) as usize == tail.len()
        })
        .ok_or_else(invalid)?;
    let end = &tail[i..];
    if word(end, 4) != 0 {
        return spanned(f, path, p, end);
    }
    if word(end, 6) != 0 || word(end, 8) != word(end, 10) {
        return Err(invalid());
    }
    let mut footer = len - end.len() as u64;
    let mut count = word(end, 10) as u64;
    let mut size = dword(end, 12);
    let mut offset = dword(end, 16);
    if footer >= 20 {
        f.seek(SeekFrom::Start(footer - 20))?;
        let mut loc = [0; 20];
        f.read_exact(&mut loc)?;
        if loc.starts_with(b"PK\x06\x07") {
            let at = wide(&loc, 8);
            if dword(&loc, 4) != 0
                || dword(&loc, 16) != 1
                || at.checked_add(56).is_none_or(|v| v > footer - 20)
            {
                return Err(invalid());
            }
            f.seek(SeekFrom::Start(at))?;
            let mut z = [0; 56];
            f.read_exact(&mut z)?;
            if !z.starts_with(b"PK\x06\x06")
                || wide(&z, 4) != footer - 20 - at - 12
                || wide(&z, 16) != 0
                || wide(&z, 24) != wide(&z, 32)
            {
                return Err(invalid());
            }
            for (value, field, marker) in [
                (&mut count, 32, u16::MAX as u64),
                (&mut size, 40, u32::MAX as u64),
                (&mut offset, 48, u32::MAX as u64),
            ] {
                let v = wide(&z, field);
                if *value != marker && *value != v {
                    return Err(invalid());
                }
                *value = v;
            }
            footer = at;
        }
    }
    if count > COUNT as u64
        || size > 128 << 20
        || size < count * 46
        || offset.checked_add(size) != Some(footer)
    {
        return Err(bad("Inconsistent ZIP directory or archive limit exceeded"));
    }
    f.rewind()?;
    Ok((count as usize, offset))
}

// Classic split ZIP uses disk-relative offsets. Present a normalized directory
// to the ZIP decoder, keeping the original payloads and all files untouched.
fn spanned(f: &mut Volumes, path: &Path, p: &Progress, end: &[u8]) -> Result<(usize, u64)> {
    let invalid = || {
        bad("Incomplete or unsupported spanned ZIP. Open the final .zip with all .z01 parts alongside.")
    };
    let last = word(end, 4) as usize;
    let count = word(end, 10) as usize;
    let size = dword(end, 12);
    if last >= PARTS
        || word(end, 6) as usize > last
        || size > 128 << 20
        || size < 46 * count as u64
        || !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("zip"))
    {
        return Err(invalid());
    }
    let mut files = Vec::new();
    let mut prefix = 0u64;
    for i in 1..=last {
        let part = path.with_extension(format!("z{i:02}"));
        let file = p
            .volume(&part)
            .map_err(|e| bad(&format!("Cannot open {} ({e})", model::label(&part))))?;
        let len = file.metadata()?.len();
        if len == 0 {
            return Err(invalid());
        }
        files.push((prefix, file));
        prefix = prefix.checked_add(len).ok_or_else(invalid)?;
    }
    files.push((prefix, f.files.pop().ok_or_else(invalid)?.1));
    f.files = files;
    f.len = f.len.checked_add(prefix).ok_or_else(invalid)?;
    if f.len >= u32::MAX as u64 {
        return Err(bad("Use .zip.001 for split ZIP64 archives"));
    }
    let absolute = |disk: usize, relative: u64| -> Result<u64> {
        let pos = f.files.get(disk).ok_or_else(invalid)?.0 + relative;
        if pos >= f.files.get(disk + 1).map_or(f.len, |v| v.0) {
            return Err(invalid());
        }
        Ok(pos)
    };
    let offset = absolute(word(end, 6) as usize, dword(end, 16))?;
    if offset + size + end.len() as u64 != f.len {
        return Err(invalid());
    }
    let mut buf = vec![0; size as usize + end.len()];
    f.seek(SeekFrom::Start(offset))?;
    f.read_exact(&mut buf)?;
    let mut i = 0;
    let mut on_last = 0;
    for _ in 0..count {
        p.check()?;
        if i + 46 > size as usize || !buf[i..].starts_with(b"PK\x01\x02") {
            return Err(invalid());
        }
        if offset + i as u64 >= prefix {
            on_last += 1
        }
        let disk = word(&buf, i + 34) as usize;
        let start = f.files.get(disk).ok_or_else(invalid)?.0 + dword(&buf, i + 42);
        if start >= offset || start >= f.files.get(disk + 1).map_or(f.len, |v| v.0) {
            return Err(invalid());
        }
        buf[i + 34..i + 36].fill(0);
        buf[i + 42..i + 46].copy_from_slice(&(start as u32).to_le_bytes());
        i += 46
            + word(&buf, i + 28) as usize
            + word(&buf, i + 30) as usize
            + word(&buf, i + 32) as usize;
    }
    if i != size as usize || word(end, 8) as usize != on_last {
        return Err(invalid());
    }
    buf[i + 4..i + 8].fill(0);
    buf[i + 8..i + 10].copy_from_slice(&(count as u16).to_le_bytes());
    buf[i + 16..i + 20].copy_from_slice(&(offset as u32).to_le_bytes());
    f.directory_overlay = buf;
    f.rewind()?;
    Ok((count, offset))
}
