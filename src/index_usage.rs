// SPDX-License-Identifier: MPL-2.0
//! Direct file totals are stored once per directory. Maintain the drive rollup
//! when replacing a directory, so Properties never needs a recursive read.
use super::*;
use serde::{Deserialize, Serialize};
const KINDS: [&str; 7] = [
    "Images",
    "Videos",
    "Audio",
    "Documents",
    "Archives",
    "Code",
    "Other",
];

#[derive(Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Sizes {
    files: u64,
    #[serde(default)]
    pub(super) allocated: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    leaders: Vec<(u64, u32)>,
    bytes: [u64; 7],
}
impl Sizes {
    // At most five entries survive per folder. Drop spare capacity once, on insertion.
    pub(super) fn pack(&mut self) {
        self.leaders.shrink_to_fit();
    }

    // Byte offsets reference the existing packed names, not copies of full paths.
    pub fn record(&mut self, offset: usize, n: u64) {
        if n == 0 || self.leaders.get(4).is_some_and(|p| p.0 >= n) {
            return;
        }
        let Ok(start) = u32::try_from(offset) else {
            return;
        };
        if self.leaders.len() == 5 {
            self.leaders.pop();
        }
        let pos = self.leaders.partition_point(|p| p.0 >= n);
        self.leaders.insert(pos, (n, start));
    }
    pub fn add(&mut self, name: &str, size: u64) {
        let kind = crate::metadata::category(Path::new(name));
        let i = KINDS.iter().position(|k| *k == kind).unwrap_or(6);
        self.bytes[i] = self.bytes[i].saturating_add(size);
        self.files += 1;
    }
}
#[derive(Default)]
pub(super) struct Totals {
    sizes: Sizes,
    allocated: u64,
    missing: u64,
    groups: BTreeMap<std::ffi::OsString, u64>,
}
impl Totals {
    pub fn change(&mut self, path: &Path, sizes: &Sizes, add: bool) {
        let adjust = |a: u64, b| {
            if add {
                a.saturating_add(b)
            } else {
                a.saturating_sub(b)
            }
        };
        if let Some(n) = sizes.allocated {
            self.allocated = adjust(self.allocated, n);
        } else if sizes.files > 0 {
            self.missing = adjust(self.missing, 1);
        }
        self.sizes.files = adjust(self.sizes.files, sizes.files);
        let mut bytes = 0u64;
        for (sum, n) in self.sizes.bytes.iter_mut().zip(sizes.bytes) {
            *sum = adjust(*sum, n);
            bytes = bytes.saturating_add(n);
        }
        if bytes == 0 {
            return;
        }
        // Absolute Windows paths begin with a disk or UNC prefix and RootDir.
        let key = path
            .components()
            .nth(2)
            .map(|p| p.as_os_str())
            .unwrap_or_default();
        if let Some(sum) = self.groups.get_mut(key) {
            *sum = adjust(*sum, bytes);
            if *sum == 0 {
                self.groups.remove(key);
            }
        } else if add {
            self.groups.insert(key.to_owned(), bytes);
        }
    }
}
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Usage {
    pub files: u64,
    pub folders: u64,
    pub skipped: u64,
    pub bytes: u64,
    #[serde(default)]
    pub allocated: Option<u64>,
    pub categories: Vec<(String, u64)>,
    pub children: Vec<(String, u64)>,
    #[serde(default)]
    pub largest_files: Vec<(String, u64)>,
    pub child_count: usize,
    pub partial: bool,
    pub scanning: bool,
    pub paused: bool,
    pub offline: bool,
    pub unwatched: bool,
}
fn largest_files(db: &Db) -> Vec<(String, u64)> {
    let mut files: Vec<(String, u64)> = Vec::new();
    for (path, d) in &db.dirs {
        for &(size, offset) in d.sizes.leaders.iter().take(5) {
            if files.get(4).is_some_and(|p| p.1 >= size) {
                break;
            }
            let Some(name) = d
                .names
                .get(offset as usize..)
                .and_then(|s| s.strip_prefix('f'))
                .and_then(|s| s.lines().next())
            else {
                continue;
            };
            let pos = files.partition_point(|p| p.1 >= size);
            let start = offset as usize + 1;
            files.insert(
                pos,
                (
                    path.join(d.original(start, start + name.len()).as_ref())
                        .display()
                        .to_string(),
                    size,
                ),
            );
            files.truncate(5);
        }
    }
    files
}
pub(super) fn summary(
    path: &Path,
    sources: &BTreeMap<PathBuf, Arc<Shared>>,
    paused: bool,
) -> Option<Usage> {
    if path.parent().is_some() {
        return None;
    }
    let mut out = Usage {
        allocated: Some(0),
        paused,
        ..Default::default()
    };
    let mut groups = BTreeMap::<String, u64>::new();
    let mut categories = [0u64; 7];
    let mut matched = false;
    for (root, source) in sources {
        let Some(volume) = root.ancestors().last() else {
            continue;
        };
        if !volume.as_os_str().eq_ignore_ascii_case(path.as_os_str()) {
            continue;
        }
        matched = true;
        out.partial |= root != volume;
        let status = source.status.lock().unwrap().clone();
        out.paused |= source.pause.load(Relaxed);
        if status.offline {
            out.offline = true;
            continue;
        }
        out.skipped += status.skipped as u64;
        out.scanning |= status.scanning;
        out.unwatched |= status.unwatched != 0;
        let db = source.data.read().unwrap();
        out.largest_files.extend(
            db.largest
                .get_or_init(|| largest_files(&db))
                .iter()
                .cloned(),
        );
        out.allocated = out
            .allocated
            .filter(|_| db.usage.missing == 0)
            .and_then(|n| n.checked_add(db.usage.allocated));
        out.files = out.files.saturating_add(db.usage.sizes.files);
        out.folders += db.dirs.len().saturating_sub(usize::from(root == volume)) as u64;
        for (total, n) in categories.iter_mut().zip(db.usage.sizes.bytes) {
            *total = total.saturating_add(n);
        }
        if root != volume {
            let label = root
                .strip_prefix(volume)
                .unwrap_or(root)
                .to_string_lossy()
                .into_owned();
            let bytes = db
                .usage
                .sizes
                .bytes
                .iter()
                .copied()
                .fold(0u64, u64::saturating_add);
            groups.insert(label, bytes);
            continue;
        }
        for (folder, n) in &db.usage.groups {
            if folder.is_empty() {
                continue;
            }
            let label = folder.to_string_lossy().into_owned();
            let total = groups.entry(label).or_default();
            *total = total.saturating_add(*n);
        }
    }
    if !matched {
        return None;
    }
    out.bytes = categories.iter().copied().fold(0u64, u64::saturating_add);
    out.categories = KINDS
        .into_iter()
        .zip(categories)
        .filter(|(_, n)| *n > 0)
        .map(|(k, n)| (k.to_owned(), n))
        .collect();
    out.children = groups.into_iter().collect();
    out.child_count = out.children.len();
    for list in [&mut out.categories, &mut out.children] {
        list.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    }
    out.children.truncate(5);
    out.largest_files
        .sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    out.largest_files.truncate(5);
    Some(out)
}

// Reuse the folded path already held by each directory. A missing parent
// during a rebuild is only a subtotal, never a confirmed empty folder.
#[derive(Default)]
pub(super) struct Folders(std::collections::HashMap<Arc<str>, Subtotal>);
#[derive(Default)]
struct Subtotal {
    bytes: u64,
    present: usize,
    contributors: usize,
}
impl Folders {
    pub fn replace(&mut self, new: &Directory, old: Option<&Directory>) {
        self.adjust(
            new,
            old.map_or(0, |d| d.sizes.total()),
            new.sizes.total(),
            if old.is_some() { 0 } else { 1 },
        );
    }
    pub fn remove(&mut self, d: &Directory) {
        self.adjust(d, d.sizes.total(), 0, -1);
    }
    fn adjust(&mut self, d: &Directory, before: u64, after: u64, delta: isize) {
        if delta == 0 && before == after {
            return;
        }
        for (i, p) in Path::new(&*d.path).ancestors().enumerate() {
            let Some(name) = p.to_str() else { break };
            let slot = if let Some(value) = self.0.get_mut(name) {
                value
            } else if delta > 0 {
                let key = if i == 0 {
                    d.path.clone()
                } else {
                    Arc::from(name)
                };
                self.0.entry(key).or_default()
            } else {
                continue;
            };
            slot.bytes = slot.bytes.saturating_sub(before).saturating_add(after);
            slot.contributors = slot.contributors.saturating_add_signed(delta);
            if i == 0 {
                slot.present = slot.present.saturating_add_signed(delta);
            }
            if slot.contributors == 0 {
                self.0.remove(name);
            }
        }
    }
    pub fn get(&self, folded: &str) -> Option<u64> {
        self.0
            .get(folded)
            .filter(|v| v.present == 1)
            .map(|v| v.bytes)
    }
}
impl Sizes {
    fn total(&self) -> u64 {
        self.bytes.iter().copied().fold(0, u64::saturating_add)
    }
}
