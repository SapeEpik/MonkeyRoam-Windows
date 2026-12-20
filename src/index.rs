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
#[path = "index_cache.rs"]
mod cache;
#[path = "performance.rs"]
pub(crate) mod performance;
#[path = "index_usage.rs"]
mod usage;
pub(crate) use usage::Usage;
#[path = "index_picker.rs"]
mod picker;
#[path = "index_query.rs"]
mod query;
pub(crate) use picker::PickerResults;
pub(crate) use query::highlight_terms;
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
    capitals: Box<[u8]>,
    ascii: bool,
    count: usize,
    epoch: u64,
    sizes: usage::Sizes,
}
impl Directory {
    fn new(path: &Path, mut names: String, epoch: u64) -> Self {
        names.shrink_to_fit();
        // A searchable ASCII buffer plus one case bit per byte avoids retaining
        // a second string. Unicode case folding can change length, so keep both.
        let ascii = names.is_ascii();
        let mut capitals = Vec::new();
        let folded = if ascii {
            if names.bytes().any(|b| b.is_ascii_uppercase()) {
                capitals.reserve_exact(names.len().div_ceil(8));
                for chunk in names.as_bytes().chunks(8) {
                    let mut bits = 0u8;
                    for (i, b) in chunk.iter().enumerate() {
                        bits |= u8::from(b.is_ascii_uppercase()) << i;
                    }
                    capitals.push(bits);
                }
                names.make_ascii_lowercase();
            }
            String::new()
        } else {
            names.to_lowercase()
        };
        let count = memchr::memchr_iter(b'\n', names.as_bytes()).count()
            + usize::from(!names.is_empty() && !names.ends_with('\n'));
        Self {
            path: path.to_string_lossy().to_lowercase().into(),
            ascii,
            capitals: capitals.into_boxed_slice(),
            names,
            folded,
            count,
            epoch,
            sizes: Default::default(),
        }
    }
    fn original(&self, start: usize, end: usize) -> std::borrow::Cow<'_, str> {
        let slice = &self.names[start..end];
        if self.capitals.is_empty() {
            return slice.into();
        }
        let mut out = slice.as_bytes().to_vec();
        for (i, b) in out.iter_mut().enumerate() {
            let pos = start + i;
            if self.capitals[pos / 8] & (1 << (pos % 8)) != 0 {
                b.make_ascii_uppercase();
            }
        }
        String::from_utf8(out).expect("ASCII case map").into()
    }
    fn raw(&self) -> std::borrow::Cow<'_, str> {
        self.original(0, self.names.len())
    }
}
#[derive(Default)]
struct Db {
    usage: usage::Totals,
    folders: usage::Folders,
    largest: std::sync::OnceLock<Vec<(String, u64)>>,
    dirs: BTreeMap<PathBuf, Directory>,
    count: usize,
    compact: bool,
    base_bytes: u64,
}
impl Db {
    fn put(&mut self, path: PathBuf, mut dir: Directory) {
        dir.sizes.pack();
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

    fn remove(&mut self, p: &Path) {
        if let Some(d) = self.dirs.remove(p) {
            self.count -= d.count;
            self.folders.remove(&d);
            self.usage.change(p, &d.sizes, false);
            let _ = self.largest.take();
        }
    }
    // Path ordering compares components, so descendants form a contiguous range.
    fn remove_tree(&mut self, root: PathBuf, changes: &mut HashSet<PathBuf>) {
        let keys: Vec<_> = self
            .dirs
            .range(root.clone()..)
            .take_while(|(p, _)| p.starts_with(&root))
            .map(|(p, _)| p.clone())
            .collect();
        for path in keys {
            self.remove(&path);
            changes.insert(path);
        }
    }
    fn retain(&mut self, keep: impl Fn(&Path, &Directory) -> bool, changes: &mut HashSet<PathBuf>) {
        self.dirs.retain(|p, d| {
            if keep(p, d) {
                true
            } else {
                let _ = self.largest.take();
                changes.insert(p.clone());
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
    optimize: AtomicBool,
    control: RwLock<Arc<performance::Control>>,
    activity: Mutex<performance::Activity>,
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
#[cfg(test)]
fn read(
    path: &Path,
    epoch: u64,
    stop: &AtomicBool,
) -> io::Result<(Directory, Vec<PathBuf>, usize)> {
    read_scoped(&performance::Control::default(), path, epoch, stop)
}
fn read_scoped(
    control: &performance::Control,
    path: &Path,
    epoch: u64,
    stop: &AtomicBool,
) -> io::Result<(Directory, Vec<PathBuf>, usize)> {
    let mut names = String::new();
    let mut children = Vec::new();
    let mut skipped = 0;
    let mut sizes = usage::Sizes::default();
    let mut allocated = Some(0u64);
    let unreadable = crate::metadata::index_entries(path, stop, |raw, attrs, len, allocation| {
        if attrs & EXCLUDED != 0 {
            return;
        }
        let Ok(name) = raw.into_string() else {
            skipped += 1;
            return;
        };
        if name.contains(['\n', '\r']) {
            skipped += 1;
            return;
        }
        let is_dir = attrs & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY.0 != 0;
        if is_dir {
            let child = path.join(&name);
            if control.skip(&child) {
                return;
            }
            children.push(child);
        } else {
            sizes.add(&name, len);
            sizes.record(names.len(), len);
            allocated = allocated.and_then(|n| {
                n.checked_add(crate::metadata::indexed_allocation(
                    path, &name, attrs, allocation,
                )?)
            });
        }
        names.push(if is_dir { 'd' } else { 'f' });
        names.push_str(&name);
        names.push('\n');
    })?;
    if stop.load(Relaxed) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    skipped += unreadable;
    sizes.allocated = allocated;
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
            serde_json::to_writer(&mut out, &(path, d.raw(), &d.sizes))?;
            writeln!(out)?;
        }
    }
    writeln!(out, "end")?;
    out.flush()?;
    drop(out);
    fs::rename(temp, file)
}
use cache::load;
// Coalesce repeated writes before they can exhaust the notification queue.
#[derive(Default)]
struct Pending(Mutex<HashSet<PathBuf>>);
impl Pending {
    fn mark(&self, parent: &Path, tx: &mpsc::SyncSender<()>) -> bool {
        let mut paths = self.0.lock().unwrap();
        if paths.contains(parent) {
            return true;
        }
        if paths.len() >= 8192 {
            return false;
        }
        let wake = paths.is_empty();
        paths.insert(parent.to_owned());
        if wake {
            let _ = tx.try_send(());
        }
        true
    }
}
fn watch(
    pending: Arc<Pending>,
    roots: &[PathBuf],
    shared: &Arc<Shared>,
    tx: mpsc::SyncSender<()>,
) -> Option<notify::RecommendedWatcher> {
    let signal = shared.clone();
    let watched = roots.to_vec();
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
                let control = signal.control.read().unwrap();
                if (control.policy.skip_build || !control.policy.exclude.is_empty())
                    && parent
                        .ancestors()
                        .take_while(|p| !watched.iter().any(|r| r == *p))
                        .any(|p| control.skip(p))
                {
                    continue;
                }
                drop(control);
                signal.activity.lock().unwrap().mark(parent);
                if !pending.mark(parent, &tx) {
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
    let (tx, rx) = mpsc::sync_channel(1);
    let pending = Arc::new(Pending::default());
    // Keep the channel open even if the native watcher cannot be created.
    let _watch = watch(pending.clone(), &roots, &s, tx.clone());
    let mut health = Instant::now();
    if let Ok(db) = load(&file, &roots, &s.stop) {
        *s.data.write().unwrap() = db;
        s.revision.fetch_add(1, Relaxed);
    }
    let mut epoch = 0;
    let mut queue = VecDeque::new();
    let mut dirty = HashSet::new();
    let mut full = false;
    let mut changes = HashSet::new();
    let mut pace = performance::Pace::default();
    let mut force = {
        let db = s.data.read().unwrap();
        db.compact || db.base_bytes == 0
    };
    let mut retry = false;
    let mut saved = Instant::now();
    let mut checked = Instant::now();
    s.rebuild.store(true, Relaxed);
    while !s.stop.load(Relaxed) {
        if s.pause.load(Relaxed) {
            thread::sleep(Duration::from_millis(400));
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
            let started = Instant::now();
            let control = s.control.read().unwrap().clone();
            let result = if ok && (path == *root || !control.skip(&path)) {
                read_scoped(&control, &path, epoch, &s.stop)
            } else {
                Err(io::ErrorKind::NotFound.into())
            };
            let elapsed = started.elapsed();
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
                                .raw()
                                .lines()
                                .filter_map(|l| l.strip_prefix('d'))
                                .map(|n| path.join(n))
                                .filter(|p| !next.contains(p))
                                .collect();
                            for root in removed {
                                db.remove_tree(root, &mut changes);
                            }
                        }
                        queue.extend(children.into_iter().filter(|p| !db.dirs.contains_key(p)));
                    }
                    if let Some(old) = db.dirs.get_mut(&path).filter(|old| {
                        old.names == dir.names
                            && old.capitals == dir.capitals
                            && old.sizes == dir.sizes
                    }) {
                        old.epoch = epoch;
                    } else {
                        if !force && lock.is_some() {
                            changes.insert(path.clone());
                        }
                        db.put(path, dir);
                        s.revision.fetch_add(1, Relaxed);
                    }
                }
                Err(_) => {
                    s.status.lock().unwrap().skipped += 1;
                    if !full {
                        s.data.write().unwrap().remove_tree(path, &mut changes);
                        s.revision.fetch_add(1, Relaxed);
                    }
                }
            }
            pace.step(&control.policy, elapsed, &s);
            continue;
        }
        if full {
            s.data
                .write()
                .unwrap()
                .retain(|_, d| d.epoch == epoch, &mut changes);
            s.revision.fetch_add(1, Relaxed);
            full = false;
            checked = Instant::now();
            s.status.lock().unwrap().scanning = false;
        }
        if lock.is_none() {
            changes.clear();
        }
        let optimize = s.optimize.swap(false, Relaxed);
        force |= optimize;
        if lock.is_some()
            && (optimize
                || (!retry && (force || saved < checked))
                || saved.elapsed() >= Duration::from_secs(8))
            && (force || !changes.is_empty())
        {
            match cache::persist(&file, &s, &changes, force) {
                Ok(()) => {
                    s.activity.lock().unwrap().saved += 1;
                    s.status.lock().unwrap().warning.clear();
                    changes.clear();
                    changes.shrink_to(128);
                    force = false;
                    retry = false;
                }
                Err(e) => {
                    s.status.lock().unwrap().warning = format!("Cache write failed · {e}");
                    force = true;
                    retry = true;
                }
            }
            saved = Instant::now();
        }
        if rx.recv_timeout(Duration::from_millis(900)).is_ok() {
            // Fixed window, never extend the wait under continuous writes.
            thread::sleep(Duration::from_millis(45));
            std::mem::swap(&mut dirty, &mut *pending.0.lock().unwrap());
            let db = s.data.read().unwrap();
            dirty.retain(|p| p != parent && db.dirs.contains_key(p));
        }
        queue.extend(dirty.drain());
    }
}
