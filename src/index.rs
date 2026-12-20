// SPDX-License-Identifier: MPL-2.0
//! Per-user name and usage index. The UI never enumerates directories or searches the disk.
use crate::{egui, model};
use notify::{event::ModifyKind, EventKind, RecursiveMode, Watcher};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    fs,
    io::{self, BufRead, BufReader, BufWriter, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc, Arc, Mutex, RwLock,
    },
    thread,
    time::{Duration, Instant},
};
#[path = "index_usage.rs"]
mod usage;
pub(crate) use usage::Usage;
#[path = "index_picker.rs"]
mod picker;
#[path = "index_query.rs"]
mod query;
pub(crate) use picker::PickerResults;
#[path = "index_startup.rs"]
pub(crate) mod startup;
#[path = "index_tray.rs"]
mod tray;
#[path = "index_worker.rs"]
pub(crate) mod worker;
pub(crate) use query::{Filter, Hit};
#[path = "index_ui.rs"]
mod ui;
pub(crate) use ui::Finder;
#[cfg(test)]
#[path = "index_tests.rs"]
mod tests;

// Each directory owns a packed sequence of tagged names. No path duplication per file.
struct Directory {
    path: Arc<str>,
    names: String,
    folded: String,
    ascii: bool,
    count: usize,
    epoch: u64,
    sizes: usage::Sizes,
}
impl Directory {
    fn new(path: &Path, mut names: String, epoch: u64) -> Self {
        names.shrink_to_fit();
        let folded = if names
            .bytes()
            .any(|b| b.is_ascii_uppercase() || !b.is_ascii())
        {
            names.to_lowercase()
        } else {
            String::new()
        };
        let count = names.lines().count();
        Self {
            path: path.to_string_lossy().to_lowercase().into(),
            ascii: names.is_ascii(),
            names,
            folded,
            count,
            epoch,
            sizes: Default::default(),
        }
    }
}
#[derive(Default)]
struct Db {
    usage: usage::Totals,
    folders: usage::Folders,
    largest: std::sync::OnceLock<Vec<(String, u64)>>,
    dirs: BTreeMap<PathBuf, Directory>,
    count: usize,
}
impl Db {
    fn put(&mut self, path: PathBuf, dir: Directory) {
        let _ = self.largest.take();
        self.count += dir.count;
        let entry = self.dirs.entry(path);
        self.folders.replace(
            &dir,
            match &entry {
                std::collections::btree_map::Entry::Occupied(old) => Some(old.get()),
                _ => None,
            },
        );
        if let std::collections::btree_map::Entry::Occupied(old) = &entry {
            self.usage.change(old.key(), &old.get().sizes, false);
            self.count -= old.get().count;
        }
        self.usage.change(entry.key(), &dir.sizes, true);
        match entry {
            std::collections::btree_map::Entry::Occupied(mut old) => {
                old.insert(dir);
            }
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(dir);
            }
        }
    }
    fn retain(&mut self, keep: impl Fn(&Path, &Directory) -> bool) {
        self.dirs.retain(|p, d| {
            if keep(p, d) {
                true
            } else {
                let _ = self.largest.take();
                self.count -= d.count;
                self.usage.change(p, &d.sizes, false);
                self.folders.remove(d);
                false
            }
        })
    }
}
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Status {
    offline: bool,
    scanning: bool,
    skipped: usize,
    unwatched: usize,
    warning: String,
}
#[derive(Default)]
struct Shared {
    data: RwLock<Db>,
    status: Mutex<Status>,
    revision: AtomicU64,
    generation: AtomicU64,
    pause: AtomicBool,
    stop: AtomicBool,
    rebuild: AtomicBool,
}
const EXCLUDED: u32 = 0x400 | 0x2 | 0x4;
fn eligible(root: &Path, path: &Path) -> bool {
    path.starts_with(root)
        && path
            .ancestors()
            .take_while(|p| p.starts_with(root))
            .all(|p| {
                fs::symlink_metadata(p).is_ok_and(|m| {
                    m.is_dir()
                        && m.file_attributes() & 0x400 == 0
                        && (p == root || m.file_attributes() & EXCLUDED == 0)
                })
            })
}
fn read(
    path: &Path,
    epoch: u64,
    stop: &AtomicBool,
) -> io::Result<(Directory, Vec<PathBuf>, usize)> {
    let mut names = String::new();
    let mut children = Vec::new();
    let mut skipped = 0;
    let mut sizes = usage::Sizes::default();
    for entry in fs::read_dir(path)? {
        if stop.load(Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let Ok(entry) = entry else {
            skipped += 1;
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            skipped += 1;
            continue;
        };
        if meta.file_attributes() & EXCLUDED != 0 {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            skipped += 1;
            continue;
        };
        if name.contains(['\n', '\r']) {
            skipped += 1;
            continue;
        }
        if meta.is_dir() {
            children.push(entry.path());
        } else {
            sizes.add(&name, meta.len());
            sizes.record(names.len(), meta.len());
        }
        names.push(if meta.is_dir() { 'd' } else { 'f' });
        names.push_str(&name);
        names.push('\n');
    }
    let mut directory = Directory::new(path, names, epoch);
    directory.sizes = sizes;
    Ok((directory, children, skipped))
}
#[cfg(test)]
pub(crate) fn check_list(path: &Path) -> io::Result<()> {
    read(path, 0, &AtomicBool::new(false)).map(|_| ())
}
// One JSON record per folder. A truncated snapshot is never treated as complete.
fn save(file: &Path, shared: &Shared) -> io::Result<()> {
    let temp = file.with_extension("pending");
    let mut out = BufWriter::new(fs::File::create(&temp)?);
    writeln!(out, "Orbit names 2")?;
    {
        let db = shared.data.read().unwrap();
        for (path, d) in &db.dirs {
            if shared.stop.load(Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            serde_json::to_writer(&mut out, &(path, &d.names, &d.sizes))?;
            writeln!(out)?;
        }
    }
    writeln!(out, "end")?;
    out.flush()?;
    drop(out);
    fs::rename(temp, file)
}
fn load(file: &Path, roots: &[PathBuf], stop: &AtomicBool) -> io::Result<Db> {
    let mut lines = BufReader::new(fs::File::open(file)?).lines();
    if lines.next().transpose()?.as_deref() != Some("Orbit names 2") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut db = Db::default();
    for line in lines {
        if stop.load(Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let line = line?;
        if line == "end" {
            return Ok(db);
        }
        let (p, names, sizes): (PathBuf, String, usage::Sizes) = serde_json::from_str(&line)?;
        if !roots.iter().any(|r| p.starts_with(r))
            || p.components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            continue;
        }
        if !names.lines().all(|l| {
            (l.starts_with('d') || l.starts_with('f'))
                && l.len() > 1
                && !l[1..].contains(['\\', '/', ':', '\0'])
                && !matches!(&l[1..], "." | "..")
        }) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut directory = Directory::new(&p, names, 0);
        directory.sizes = sizes;
        db.put(p, directory);
    }
    Err(io::ErrorKind::UnexpectedEof.into())
}
fn watch(
    roots: &[PathBuf],
    shared: &Arc<Shared>,
    tx: mpsc::SyncSender<PathBuf>,
) -> Option<notify::RecommendedWatcher> {
    let signal = shared.clone();
    let watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        let Ok(event) = result else {
            signal.status.lock().unwrap().unwatched = 1;
            signal.rebuild.store(true, Relaxed);
            return;
        };
        if event.need_rescan() {
            signal.rebuild.store(true, Relaxed);
            return;
        }
        if !matches!(
            event.kind,
            EventKind::Create(_)
                | EventKind::Remove(_)
                | EventKind::Modify(
                    ModifyKind::Name(_)
                        | ModifyKind::Data(_)
                        | ModifyKind::Any
                        | ModifyKind::Metadata(_)
                )
        ) {
            return;
        }
        for path in event.paths {
            if let Some(parent) = path.parent() {
                if tx.try_send(parent.to_owned()).is_err() {
                    signal.rebuild.store(true, Relaxed)
                }
            }
        }
    });
    let Ok(mut watcher) = watcher else {
        shared.status.lock().unwrap().unwatched = roots.len();
        return None;
    };
    for root in roots {
        if watcher.watch(root, RecursiveMode::Recursive).is_err() {
            shared.status.lock().unwrap().unwatched += 1
        }
    }
    Some(watcher)
}
fn run(roots: Vec<PathBuf>, file: PathBuf, s: Arc<Shared>) {
    let parent = file.parent().unwrap();
    let _ = fs::create_dir_all(parent);
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(file.with_extension("lock"))
        .ok()
        .filter(|f| f.try_lock().is_ok());
    if lock.is_none() {
        s.status.lock().unwrap().warning = "Cache busy or unavailable · memory only".into()
    }
    let (tx, rx) = mpsc::sync_channel(8192);
    let _watch = watch(&roots, &s, tx);
    let mut health = Instant::now();
    if let Ok(db) = load(&file, &roots, &s.stop) {
        *s.data.write().unwrap() = db;
        s.revision.fetch_add(1, Relaxed);
    }
    let mut epoch = 0;
    let mut queue = VecDeque::new();
    let mut dirty = HashSet::new();
    let mut full = false;
    let mut changed = false;
    let mut saved = Instant::now();
    let mut checked = Instant::now();
    s.rebuild.store(true, Relaxed);
    while !s.stop.load(Relaxed) {
        if s.pause.load(Relaxed) {
            thread::sleep(Duration::from_millis(100));
            continue;
        }
        if health.elapsed() > Duration::from_secs(30) {
            health = Instant::now();
            let missing = roots.iter().any(|r| !worker::accessible(r));
            let mut st = s.status.lock().unwrap();
            if missing != st.offline {
                st.offline = missing;
                st.unwatched = 1;
                s.rebuild.store(true, Relaxed);
            }
        }
        let (offline, unwatched) = {
            let st = s.status.lock().unwrap();
            (st.offline, st.unwatched > 0)
        };
        if !full
            && (s.rebuild.swap(false, Relaxed)
                || checked.elapsed()
                    > Duration::from_secs(if offline {
                        60
                    } else if unwatched {
                        300
                    } else {
                        43200
                    }))
        {
            epoch += 1;
            queue.clear();
            dirty.clear();
            queue.extend(roots.iter().cloned());
            full = true;
            let mut st = s.status.lock().unwrap();
            st.scanning = true;
            st.skipped = 0;
        }
        if let Some(path) = queue.pop_front() {
            let Some(root) = roots.iter().find(|r| path.starts_with(r)) else {
                continue;
            };
            // Full scans descend only through directory entries checked by the parent.
            let ok = if path == *root {
                worker::accessible(root)
            } else if full {
                fs::symlink_metadata(&path)
                    .is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
            } else {
                eligible(root, &path)
            };
            let result = if ok {
                read(&path, epoch, &s.stop)
            } else {
                Err(io::ErrorKind::NotFound.into())
            };
            if path == *root {
                s.status.lock().unwrap().offline = result.is_err();
            }
            match result {
                Ok((dir, children, skipped)) => {
                    s.status.lock().unwrap().skipped += skipped;
                    let mut db = s.data.write().unwrap();
                    if full {
                        queue.extend(children)
                    } else {
                        if let Some(prev) = db.dirs.get(&path) {
                            let next: HashSet<_> = children.iter().collect();
                            let removed: HashSet<_> = prev
                                .names
                                .lines()
                                .filter_map(|l| l.strip_prefix('d'))
                                .map(|n| path.join(n))
                                .filter(|p| !next.contains(p))
                                .collect();
                            if !removed.is_empty() {
                                db.retain(|p, _| !p.ancestors().any(|r| removed.contains(r)))
                            }
                        }
                        queue.extend(children.into_iter().filter(|p| !db.dirs.contains_key(p)));
                    }
                    db.put(path, dir);
                }
                Err(_) => {
                    s.status.lock().unwrap().skipped += 1;
                    if !full {
                        s.data.write().unwrap().retain(|p, _| !p.starts_with(&path));
                    }
                }
            }
            s.revision.fetch_add(1, Relaxed);
            changed = true;
            continue;
        }
        if full {
            s.data.write().unwrap().retain(|_, d| d.epoch == epoch);
            s.revision.fetch_add(1, Relaxed);
            full = false;
            checked = Instant::now();
            s.status.lock().unwrap().scanning = false;
        }
        for path in rx.try_iter().take(8192) {
            if path != parent && s.data.read().unwrap().dirs.contains_key(&path) {
                dirty.insert(path);
            }
        }
        if !dirty.is_empty() {
            queue.extend(dirty.drain());
            continue;
        }
        if changed
            && lock.is_some()
            && (saved.elapsed() > Duration::from_secs(900) || !file.exists() || saved < checked)
        {
            if let Err(e) = save(&file, &s) {
                s.status.lock().unwrap().warning = format!("Cache write failed · {e}")
            }
            changed = false;
            saved = Instant::now();
        }
        thread::sleep(Duration::from_millis(140));
    }
}
