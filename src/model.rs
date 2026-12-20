// SPDX-License-Identifier: MPL-2.0
use std::{
    collections::BTreeSet,
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
pub const HOME: &str = "orbit:home";
pub fn address(p: &Path) -> String {
    if p == Path::new(HOME) {
        "Home".into()
    } else {
        p.display().to_string()
    }
}
pub fn label(p: &Path) -> String {
    if p == Path::new(HOME) {
        "Home".into()
    } else {
        p.file_name()
            .unwrap_or(p.as_os_str())
            .to_string_lossy()
            .into_owned()
    }
}
pub fn state() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("OrbitFiles/tabs.txt")
}
pub fn restore(s: &str) -> Vec<PathBuf> {
    let mut list: Vec<_> = s
        .trim_start_matches('\u{feff}')
        .lines()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() || p == Path::new(HOME))
        .take(256)
        .collect();
    if list.is_empty() {
        list.push(HOME.into())
    }
    list
}
pub fn bytes(n: u64) -> String {
    let mut value = n as f64;
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if value < 1024.0 || unit == "TB" {
            return if unit == "B" {
                format!("{n} B")
            } else {
                format!("{value:.1} {unit}")
            };
        }
        value /= 1024.0;
    }
    unreachable!()
}
#[derive(Clone, PartialEq)]
pub struct FileRow {
    pub availability: crate::cloud::State,
    pub path: PathBuf,
    pub name: String,
    pub lower: String,
    pub dir: bool,
    pub len: u64,
    pub date: String,
    pub modified: u64,
    pub kind: String,
}
pub fn list(path: &Path) -> io::Result<Vec<FileRow>> {
    list_filtered(path, false)
}
pub(super) fn list_filtered(path: &Path, hidden: bool) -> io::Result<Vec<FileRow>> {
    if path == Path::new(HOME) {
        return Ok(vec![]);
    }
    let mut rows = vec![];
    let mut last_date = None;
    for item in fs::read_dir(path)? {
        let item = item?;
        let Ok(m) = item.metadata() else { continue };
        if !hidden && m.file_attributes() & 2 != 0 {
            continue;
        }
        let path = item.path();
        let name = label(&path);
        let dir = m.is_dir();
        // Many neighboring entries share the same displayed local minute.
        let minute = m.last_write_time() / 600_000_000;
        let date = match &last_date {
            Some((key, value)) if *key == minute => String::clone(value),
            _ => {
                let value = m
                    .modified()
                    .map(|t| {
                        use chrono::{Datelike, Timelike};
                        let d = chrono::DateTime::<chrono::Local>::from(t);
                        format!(
                            "{:04}-{:02}-{:02}  {:02}:{:02}",
                            d.year(),
                            d.month(),
                            d.day(),
                            d.hour(),
                            d.minute()
                        )
                    })
                    .unwrap_or_default();
                last_date = Some((minute, value.clone()));
                value
            }
        };
        let kind = if dir {
            "Folder".into()
        } else {
            path.extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_uppercase()
        };
        rows.push(FileRow {
            availability: crate::cloud::state(m.file_attributes()),
            lower: name.to_lowercase(),
            name,
            path,
            dir,
            len: m.len(),
            modified: m.last_write_time(),
            date,
            kind,
        });
    }
    Ok(rows)
}
#[derive(Clone, Copy, PartialEq)]
pub enum Nav {
    Open,
    Back,
    Forward,
    Refresh,
    Initial,
}
pub struct Tab {
    pub locate: Option<PathBuf>,
    pub request: Option<crate::browse::Request>,
    pub retry: Option<(PathBuf, Nav)>,
    pub at: PathBuf,
    pub address: String,
    pub launcher: crate::view::horizon::Launcher,
    pub query: String,
    pub back: Vec<PathBuf>,
    pub forward: Vec<PathBuf>,
    pub rows: std::sync::Arc<Vec<FileRow>>,
    // Retain full sort order only while a filter is active.
    ordered: Option<Vec<usize>>,
    last_filter: String,
    pub visible: Vec<usize>,
    pub selected: BTreeSet<usize>,
    pub anchor: Option<usize>,
    pub desktop_hidden: bool,
    pub layout: usize,
    pub tile_size: f32,
    pub sort: usize,
    pub reverse: bool,
    pub unavailable: bool,
    pub scan: Option<u64>,
    pub pending: Option<u64>,
    pub revision: u64,
    pub sizes: crate::details::Sizes,
    pub jump: crate::typeahead::Jump,
}
impl Tab {
    pub fn new(at: PathBuf) -> Self {
        Self {
            locate: None,
            request: None,
            retry: None,
            address: address(&at),
            at,
            launcher: Default::default(),
            query: String::new(),
            back: vec![],
            forward: vec![],
            rows: Default::default(),
            ordered: None,
            last_filter: String::new(),
            visible: vec![],
            selected: BTreeSet::new(),
            anchor: None,
            desktop_hidden: false,
            layout: 0,
            tile_size: 120.,
            sort: 0,
            reverse: false,
            unavailable: false,
            scan: None,
            pending: None,
            revision: 0,
            sizes: Default::default(),
            jump: Default::default(),
        }
    }
    pub fn mark_unavailable(&mut self) {
        self.unavailable = true;
        self.scan = None;
        self.rows = Default::default();
        self.ordered = None;
        self.filter();
        self.sizes = Default::default();
        self.revision += 1;
    }
    pub fn home(&self) -> bool {
        self.at == Path::new(HOME)
    }
    pub fn arrive(&mut self, at: PathBuf, mode: Nav, rows: Vec<FileRow>) {
        self.unavailable = false;
        self.request = None;
        self.retry = None;
        self.scan = None;
        let preserve = mode == Nav::Refresh && self.at == at;
        let selected = if preserve {
            self.paths().into_iter().collect::<BTreeSet<_>>()
        } else {
            BTreeSet::new()
        };
        let anchor = if preserve {
            self.anchor
                .and_then(|i| self.visible.get(i))
                .map(|&i| self.rows[i].path.clone())
        } else {
            None
        };
        if self.at != at {
            match mode {
                Nav::Back => {
                    self.back.pop();
                    self.forward.push(self.at.clone())
                }
                Nav::Forward => {
                    self.forward.pop();
                    self.back.push(self.at.clone())
                }
                Nav::Open => {
                    self.back.push(self.at.clone());
                    self.forward.clear()
                }
                _ => {}
            }
            self.query.clear();
        }
        self.address = address(&at);
        self.at = at;
        self.rows = rows.into();
        self.ordered = None;
        self.visible.clear();
        self.pending = None;
        self.sizes = Default::default();
        self.revision += 1;
        self.filter();
        if preserve {
            for (pos, &i) in self.visible.iter().enumerate() {
                let path = &self.rows[i].path;
                if selected.contains(path) {
                    self.selected.insert(i);
                }
                if anchor.as_ref() == Some(path) {
                    self.anchor = Some(pos);
                }
            }
        }
    }
    pub fn filter(&mut self) {
        self.jump = Default::default();
        self.selected.clear();
        self.anchor = None;
        if self.ordered.is_none() || self.query.is_empty() {
            self.last_filter.clear()
        }
        let n = self.rows.len();
        if self.ordered.as_ref().is_some_and(|v| v.len() != n) {
            self.last_filter.clear();
            self.ordered = None;
        }
        if self.query.is_empty() {
            if let Some(all) = self.ordered.take() {
                self.visible = all;
            } else {
                self.visible.clear();
                self.visible.extend(0..n);
                self.order();
            }
            return;
        }
        if self.ordered.is_none() {
            if self.visible.len() != n {
                self.visible.clear();
                self.visible.extend(0..n);
                self.order();
            }
            self.ordered = Some(std::mem::take(&mut self.visible));
        }
        let q = self.query.to_lowercase();
        let needle = memchr::memmem::Finder::new(q.as_bytes());
        let rows = &self.rows;
        if !self.last_filter.is_empty()
            && q.starts_with(&self.last_filter)
            && self.visible.len() < n / 3
        {
            self.visible
                .retain(|&i| needle.find(rows[i].lower.as_bytes()).is_some());
        } else {
            self.visible.clear();
            let ordered = self.ordered.as_ref().unwrap();
            // Sequential reads avoid chasing shuffled pointers in a sorted view.
            if n >= 4096 {
                let mask: Vec<bool> = rows
                    .iter()
                    .map(|r| needle.find(r.lower.as_bytes()).is_some())
                    .collect();
                self.visible
                    .extend(ordered.iter().copied().filter(|&i| mask[i]));
            } else {
                self.visible.extend(
                    ordered
                        .iter()
                        .copied()
                        .filter(|&i| needle.find(rows[i].lower.as_bytes()).is_some()),
                );
            }
        }
        self.last_filter = q;
    }
    pub fn order(&mut self) {
        self.anchor = None;
        self.ordered = None;
        let rows = &self.rows;
        let sort = self.sort;
        let reverse = self.reverse;
        self.visible.sort_unstable_by(|&i, &j| {
            let (a, b) = (&rows[i], &rows[j]);
            b.dir.cmp(&a.dir).then_with(|| {
                let ord = match sort {
                    1 if a.dir => match (self.sizes.known(i), self.sizes.known(j)) {
                        (Some(x), Some(y)) => x.cmp(&y),
                        (Some(_), None) => return std::cmp::Ordering::Less,
                        (None, Some(_)) => return std::cmp::Ordering::Greater,
                        _ => std::cmp::Ordering::Equal,
                    },
                    1 => a.len.cmp(&b.len),
                    2 => a.date.cmp(&b.date),
                    3 => a.kind.cmp(&b.kind),
                    _ => std::cmp::Ordering::Equal,
                }
                .then_with(|| a.lower.cmp(&b.lower));
                if reverse {
                    ord.reverse()
                } else {
                    ord
                }
            })
        });
    }
    pub fn select(&mut self, pos: usize, ctrl: bool, shift: bool) {
        let i = self.visible[pos];
        if !ctrl {
            self.selected.clear()
        }
        if shift {
            let start = self.anchor.unwrap_or(pos);
            self.selected
                .extend(&self.visible[start.min(pos)..=start.max(pos)]);
        } else {
            self.anchor = Some(pos);
            if !self.selected.insert(i) {
                self.selected.remove(&i);
            }
        }
    }
    pub fn paths(&self) -> Vec<PathBuf> {
        self.selected
            .iter()
            .map(|&i| self.rows[i].path.clone())
            .collect()
    }
}
pub(crate) fn validate_leaf(name: &str) -> Result<(), String> {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_uppercase();
    if name.is_empty()
        || name.trim() != name
        || name.ends_with('.')
        || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(|c| c.is_control())
        || matches!(
            stem.as_str(),
            "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.chars().count() == 4
            && "123456789¹²³".contains(stem.chars().last().unwrap()))
    {
        return Err("Choose a valid Windows name.".into());
    }
    Ok(())
}
pub fn target(parent: &Path, name: &str) -> Result<PathBuf, String> {
    validate_leaf(name)?;
    let p = parent.join(name);
    if p.try_exists().map_err(|e| e.to_string())? {
        Err("That name is already in use.".into())
    } else {
        Ok(p)
    }
}
pub fn save_tabs(path: &Path, tabs: &[Tab]) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        core::PCWSTR,
        Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING},
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?
    }
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let data = tabs
        .iter()
        .map(|t| t.at.display().to_string())
        .collect::<Vec<_>>()
        .join("\r\n");
    fs::write(&temp, data)?;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (a, b) = (wide(&temp), wide(path));
    // Both strings are live and NUL terminated. Never truncate the active settings file.
    unsafe {
        MoveFileExW(
            PCWSTR(a.as_ptr()),
            PCWSTR(b.as_ptr()),
            MOVEFILE_REPLACE_EXISTING,
        )
    }
    .map_err(io::Error::other)
}
