// SPDX-License-Identifier: MPL-2.0
use super::*;
#[path = "media_columns.rs"]
pub(crate) mod media;
use chrono::{Datelike, NaiveDate, NaiveDateTime};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
};

pub fn date(raw: &str, today: NaiveDate) -> String {
    let Ok(stamp) = NaiveDateTime::parse_from_str(raw, "%Y-%m-%d  %H:%M") else {
        return raw.into();
    };
    if stamp.date() == today {
        return stamp.format("Today %-I:%M %p").to_string();
    }
    if Some(stamp.date()) == today.pred_opt() {
        return stamp.format("Yesterday %-I:%M %p").to_string();
    }
    stamp
        .format(if stamp.year() == today.year() {
            "%-m/%-d"
        } else {
            "%-m/%-d/%Y"
        })
        .to_string()
}
pub fn size(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    for unit in ["KB", "MB", "GB", "TB", "PB", "EB"] {
        v /= 1024.;
        if v < 1023.5 {
            return if v < 9.95 {
                format!("{v:.1} {unit}")
            } else {
                format!("{v:.0} {unit}")
            };
        }
    }
    unreachable!()
}
// Leave real folder background beside every row, even in a full list.
pub fn row_width(available: f32) -> f32 {
    (available * 0.70).max(540.).min((available - 32.).max(1.))
}
pub fn type_label(kind: &str, folder: bool) -> String {
    if folder {
        return "Folder".into();
    }
    match kind {
        "" => "File".into(),
        "TXT" => "Text Document".into(),
        "PDF" => "PDF Document".into(),
        "DOCX" => "Microsoft Word Document".into(),
        "XLSX" => "Microsoft Excel Worksheet".into(),
        "PPTX" => "Microsoft PowerPoint Presentation".into(),
        "LNK" => "Shortcut".into(),
        "EXE" => "Application".into(),
        ext => format!("{ext} File"),
    }
}
// Stable sort IDs are shared with the folder toolbar.
pub fn columns(w: f32) -> [(usize, &'static str, f32); 4] {
    let date = if w >= 450. {
        (w * 0.17).clamp(148., 180.)
    } else {
        0.
    };
    let kind = if w >= 540. {
        (w * 0.16).clamp(95., 175.)
    } else {
        0.
    };
    let size = if w >= 302. {
        (w * 0.108).clamp(88., 115.)
    } else {
        0.
    };
    [
        (0, "Name", (w - date - kind - size).max(0.)),
        (2, "Date modified", date),
        (3, "Type", kind),
        (1, "Size", size),
    ]
}
use crate::index::worker::{self, FolderSize};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Off,
    Local,
    IndexOnly,
    Demo,
}

#[derive(Clone, Copy, PartialEq)]
enum Total {
    Measured(u64, bool),
    Indexed(FolderSize),
    Unknown,
}
struct Batch {
    cancel: Arc<AtomicBool>,
    rx: Receiver<(usize, Total)>,
}
impl Drop for Batch {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed)
    }
}
#[derive(Default)]
pub struct Sizes {
    pub(crate) media: media::Media,
    totals: HashMap<usize, Total>,
    refresh: HashMap<usize, Instant>,
    batch: Option<Batch>,
}
impl Sizes {
    pub fn known(&self, index: usize) -> Option<u64> {
        match *self.totals.get(&index)? {
            Total::Measured(n, _)
            | Total::Indexed(FolderSize::Indexed(n) | FolderSize::Estimated(n)) => Some(n),
            _ => None,
        }
    }
    pub fn display(&self, index: usize, enabled: bool) -> String {
        if !enabled {
            return "—".into();
        }
        match self.totals.get(&index) {
            Some(Total::Measured(n, false) | Total::Indexed(FolderSize::Indexed(n))) => size(*n),
            Some(Total::Measured(n, true)) => format!("≥ {}", size(*n)),
            Some(Total::Indexed(FolderSize::Estimated(n))) => format!("≈ {}", size(*n)),
            None | Some(Total::Indexed(FolderSize::Pending)) => "…".into(),
            _ => "—".into(),
        }
    }
    pub fn hint(&self, index: usize) -> Option<&'static str> {
        match self.totals.get(&index)? {
            Total::Indexed(FolderSize::Estimated(_)) => {
                Some("Cached estimate · indexing is paused, updating or using periodic checks.")
            }
            Total::Indexed(FolderSize::Indexed(_)) => Some(
                "Indexed file sizes · excludes hidden, system, inaccessible and linked entries.",
            ),
            Total::Indexed(FolderSize::Pending) => {
                Some("Waiting for the index to reach this folder.")
            }
            Total::Indexed(FolderSize::Unavailable) => Some("Size unavailable in the index."),
            _ => None,
        }
    }
    pub fn poll(&mut self) -> bool {
        let Some(batch) = &self.batch else {
            return false;
        };
        let mut changed = false;
        loop {
            match batch.rx.try_recv() {
                Ok((id, v)) => {
                    if let Total::Indexed(state) = v {
                        let delay = if state == FolderSize::Pending { 1 } else { 5 };
                        self.refresh
                            .insert(id, Instant::now() + Duration::from_secs(delay));
                    } else {
                        self.refresh.remove(&id);
                    }
                    changed |= self.totals.insert(id, v) != Some(v);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.batch = None;
                    break;
                }
            }
        }
        changed
    }
    pub fn request(&mut self, ctx: &Context, rows: &[FileRow], visible: &[usize], mode: Mode) {
        if mode == Mode::Off {
            return;
        }
        if self.batch.is_some() {
            ctx.request_repaint_after(Duration::from_millis(150));
            return;
        }
        let now = Instant::now();
        let mut next = None;
        let mut budget = 100_000;
        let paths: Vec<_> = visible
            .iter()
            .copied()
            .filter(|i| {
                if !rows[*i].dir {
                    return false;
                }
                if let Some(&due) = self.refresh.get(i) {
                    if due <= now {
                        return true;
                    }
                    next = Some(due.min(next.unwrap_or(due)));
                }
                !self.totals.contains_key(i)
            })
            .take(128)
            .take_while(|i| {
                let cost = rows[*i].path.as_os_str().len() * 2 + 4;
                if cost > budget {
                    return false;
                }
                budget -= cost;
                true
            })
            .map(|i| (i, rows[i].path.clone()))
            .collect();
        if let Some(at) = next {
            ctx.request_repaint_after(at.saturating_duration_since(now));
        }
        if paths.is_empty() {
            return;
        }
        if mode == Mode::Demo {
            for (i, _) in paths {
                self.totals.insert(i, Total::Measured(rows[i].len, false));
            }
            return;
        }
        self.start(ctx, paths, mode, worker::base());
    }
    fn start(&mut self, ctx: &Context, paths: Vec<(usize, PathBuf)>, mode: Mode, base: PathBuf) {
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.batch = Some(Batch {
            cancel: cancel.clone(),
            rx,
        });
        thread::spawn(move || {
            let reply = worker::folder_sizes(&base, paths.iter().map(|(_, p)| p.clone()).collect());
            let mut scans = Vec::new();
            for ((id, path), value) in paths.into_iter().zip(reply) {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                if value == FolderSize::Outside && mode == Mode::Local {
                    scans.push((id, path));
                } else if tx.send((id, Total::Indexed(value))).is_err() {
                    return;
                }
            }
            ctx.request_repaint();
            for (i, path) in scans.into_iter().take(8) {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let value = metadata::scan_live(&path, &cancel, |_| {})
                    .ok()
                    .filter(|s| s.dir && (s.skipped == 0 || s.bytes > 0))
                    .map_or(Total::Unknown, |s| Total::Measured(s.bytes, s.skipped != 0));
                if tx.send((i, value)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
    }
}
#[cfg(test)]
pub(crate) fn check_worker_rows(base: &Path, root: &Path) {
    for _ in 0..2 {
        let mut sizes = Sizes::default();
        sizes.start(
            &Context::default(),
            vec![(0, root.to_owned()), (1, root.join("Nested"))],
            Mode::Local,
            base.to_owned(),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while sizes.batch.is_some() {
            sizes.poll();
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        assert!(matches!(
            sizes.totals.get(&0),
            Some(Total::Indexed(FolderSize::Indexed(111)))
        ));
        assert_eq!(sizes.display(1, true), "100 B");
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metadata_leaves_a_clickable_margin() {
        for width in [220., 450., 570., 800., 1280., 1920., 3440.] {
            let used = row_width(width);
            assert!(width - used >= 32.);
            if width >= 800. {
                assert!((used / width - 0.7).abs() < 0.001);
            }
            let cols = columns(used);
            assert!((cols.iter().map(|c| c.2).sum::<f32>() - used).abs() < 0.01);
        }
        assert_eq!(type_label("TXT", false), "Text Document");
        assert_eq!(type_label("PNG", false), "PNG File");
        assert_eq!(type_label("misc", true), "Folder");
    }
    #[test]
    fn compact_values_and_column_alignment() {
        let day = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        assert_eq!(date("2025-12-31  21:51", day), "Yesterday 9:51 PM");
        assert_eq!(date("2026-01-01  00:01", day), "Today 12:01 AM");
        assert_eq!(date("2022-11-21  09:14", day), "11/21/2022");
        assert_eq!(date("2026-01-01  00:01", day + chrono::Days::new(8)), "1/1");
        assert_eq!(size(0), "0 B");
        assert_eq!(size(8192), "8.0 KB");
        assert_eq!(size(21 << 30), "21 GB");
        for w in [240., 302., 450., 540., 970., 1750.] {
            let cols = columns(w);
            assert!((cols.iter().map(|c| c.2).sum::<f32>() - w).abs() < 0.01);
            assert_eq!(cols.map(|c| c.0), [0, 2, 3, 1]);
        }
    }
    #[test]
    fn index_only_never_walks_an_unindexed_folder() {
        let mut sizes = Sizes::default();
        sizes.start(
            &Context::default(),
            vec![(0, std::env::temp_dir())],
            Mode::IndexOnly,
            std::env::temp_dir().join("no-worker"),
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while sizes.batch.is_some() {
            sizes.poll();
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(matches!(
            sizes.totals.get(&0),
            Some(Total::Indexed(FolderSize::Outside))
        ));
        assert_eq!(sizes.display(0, true), "—");
        sizes
            .totals
            .insert(1, Total::Indexed(FolderSize::Estimated(8192)));
        assert_eq!(sizes.display(1, true), "≈ 8.0 KB");
        assert_eq!(sizes.known(1), Some(8192));
        assert_eq!(sizes.display(1, false), "—");
    }
    #[test]
    fn async_totals_and_refresh() {
        let root = std::env::temp_dir().join(format!("orbit-detail-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("a")).unwrap();
        fs::create_dir(root.join("z")).unwrap();
        fs::write(root.join("a/file"), [0; 8192]).unwrap();
        let mut tab = Tab::new(root.clone());
        tab.arrive(root.clone(), Nav::Initial, list(&root).unwrap());
        let paths = tab
            .visible
            .iter()
            .map(|&id| (id, tab.rows[id].path.clone()))
            .collect();
        tab.sizes.start(
            &Context::default(),
            paths,
            Mode::Local,
            root.join("no-worker"),
        );
        let start = Instant::now();
        while tab.sizes.batch.is_some() {
            tab.sizes.poll();
            assert!(start.elapsed().as_secs() < 10);
            thread::sleep(std::time::Duration::from_millis(5));
        }
        tab.sort = 1;
        tab.order();
        assert_eq!(tab.rows[tab.visible[0]].name, "z");
        assert_eq!(tab.sizes.display(tab.visible[1], true), "8.0 KB");
        tab.arrive(root.clone(), Nav::Refresh, list(&root).unwrap());
        assert!(tab.sizes.totals.is_empty());
        fs::remove_file(root.join("a/file")).unwrap();
        for d in ["a", "z"] {
            fs::remove_dir(root.join(d)).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }
}
