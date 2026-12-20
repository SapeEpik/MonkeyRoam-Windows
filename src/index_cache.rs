// SPDX-License-Identifier: MPL-2.0
//! A v2 snapshot followed by committed batches of directory replacements.
//! Only a complete batch is visible on restart. A torn tail forces compaction.
use super::*;
type Record = (PathBuf, Option<String>, Option<usage::Sizes>);

fn apply(db: &mut Db, roots: &[PathBuf], (path, names, sizes): Record) -> io::Result<()> {
    if !roots.iter().any(|r| path.starts_with(r))
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Ok(());
    }
    match (names, sizes) {
        (Some(names), Some(sizes)) => {
            if !names.lines().all(|l| {
                (l.starts_with('d') || l.starts_with('f'))
                    && l.len() > 1
                    && !l[1..].contains(['\\', '/', ':', '\0'])
                    && !matches!(&l[1..], "." | "..")
            }) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut d = Directory::new(&path, names, 0);
            d.sizes = sizes;
            db.put(path, d);
        }
        (None, None) => {
            db.remove(&path);
        }
        _ => return Err(io::ErrorKind::InvalidData.into()),
    }
    Ok(())
}
pub(super) fn load(file: &Path, roots: &[PathBuf], stop: &AtomicBool) -> io::Result<Db> {
    let mut input = BufReader::new(fs::File::open(file)?);
    let mut line = Vec::new();
    input.read_until(b'\n', &mut line)?;
    if line != b"Orbit names 2\n" {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut db = Db::default();
    let mut batch = Vec::new();
    let mut offset = line.len() as u64;
    loop {
        if stop.load(Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        line.clear();
        let n = input.read_until(b'\n', &mut line)?;
        offset += n as u64;
        if !line.ends_with(b"\n") {
            if db.base_bytes == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            db.compact = n != 0 || !batch.is_empty();
            return Ok(db);
        }
        if line == b"end\n" {
            if db.base_bytes == 0 {
                db.base_bytes = offset;
            }
            for record in batch.drain(..) {
                apply(&mut db, roots, record)?;
            }
        } else if db.base_bytes == 0 {
            apply(&mut db, roots, serde_json::from_slice(&line)?)?;
        } else {
            batch.push(serde_json::from_slice::<Record>(&line)?);
        }
    }
}

pub(super) fn persist(
    file: &Path,
    s: &Shared,
    changes: &HashSet<PathBuf>,
    force: bool,
) -> io::Result<()> {
    let size = fs::metadata(file).map_or(0, |m| m.len());
    let db = s.data.read().unwrap();
    if force
        || db.compact
        || db.base_bytes == 0
        || size < db.base_bytes
        || size - db.base_bytes > (db.base_bytes / 3).clamp(256 * 1024, 64 * 1024 * 1024)
        || changes.len() > db.dirs.len() / 2 + 64
    {
        drop(db);
        save(file, s)?;
        let mut db = s.data.write().unwrap();
        db.compact = false;
        db.base_bytes = fs::metadata(file)?.len();
        return Ok(());
    }
    if changes.is_empty() {
        return Ok(());
    }
    let mut out = BufWriter::new(fs::OpenOptions::new().append(true).open(file)?);
    for p in changes {
        if s.stop.load(Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let d = db.dirs.get(p);
        serde_json::to_writer(&mut out, &(p, d.map(Directory::raw), d.map(|d| &d.sizes)))?;
        writeln!(out)?;
    }
    writeln!(out, "end")?;
    out.flush()?;
    out.get_ref().sync_data()
}
