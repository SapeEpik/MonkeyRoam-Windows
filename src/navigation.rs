// SPDX-License-Identifier: MPL-2.0
//! Folder tab state, independent of temporary panels and outstanding I/O.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};

#[derive(Default, Serialize, Deserialize, Clone)]
pub(crate) struct Position {
    #[serde(default)]
    back: Vec<PathBuf>,
    #[serde(default)]
    forward: Vec<PathBuf>,
    #[serde(default)]
    filter: String,
    pub pinned: bool,
    pub scroll: f32,
    pub selection: BTreeSet<PathBuf>,
}
fn history(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths[paths.len().saturating_sub(64)..]
        .iter()
        .filter(|p| p.is_absolute() || p.as_path() == Path::new(HOME))
        .cloned()
        .collect()
}
impl Position {
    fn apply(mut self, t: &mut Tab) {
        t.back = history(&self.back);
        t.forward = history(&self.forward);
        self.back = Vec::new();
        self.forward = Vec::new();
        if self.filter.len() <= 4096 {
            t.query = std::mem::take(&mut self.filter);
        }
        self.filter.clear();
        self.scroll = self.scroll.clamp(0., 1e10);
        t.position = self;
    }
    pub fn capture(t: &Tab) -> Self {
        let mut p = t.position.clone();
        p.back = history(&t.back);
        p.forward = history(&t.forward);
        p.filter = t.query.clone();
        if !t.unavailable && t.revision > 0 && !t.selected.is_empty() {
            p.selection = t
                .selected
                .iter()
                .take(4096)
                .map(|&i| t.rows[i].path.clone())
                .collect();
        }
        p
    }
}
#[derive(Serialize, Deserialize)]
struct Session {
    panes: Vec<usize>,
    active: usize,
    positions: Vec<Position>,
}
pub fn encode(tabs: &[Tab], panes: &[usize], active: usize) -> std::io::Result<String> {
    // Retain the line-based paths for older versions. The JSON line isn't a path.
    let mut data = tabs
        .iter()
        .take(256)
        .map(|t| t.at.display().to_string())
        .collect::<Vec<_>>()
        .join("\r\n");
    let session = Session {
        panes: panes.into(),
        active,
        positions: tabs.iter().take(256).map(Position::capture).collect(),
    };
    data.push_str("\r\n");
    data.push_str(&serde_json::to_string(&session)?);
    Ok(data)
}
pub(super) struct Closed(PathBuf, Position);
#[derive(Default)]
pub(super) struct Navigation {
    closed: VecDeque<Closed>,
    pub spring: Option<(Hover, Instant)>,
    pub clip_pending: bool,
}
#[derive(PartialEq, Clone)]
pub(super) enum Hover {
    Tab(usize),
    Folder(usize, PathBuf),
}
impl App {
    pub(super) fn restore_positions(&mut self, data: &str) {
        let Some(mut s) = data
            .lines()
            .last()
            .and_then(|line| serde_json::from_str::<Session>(line).ok())
        else {
            return;
        };
        if s.positions.len() != self.tabs.len()
            || !(1..=2).contains(&s.panes.len())
            || s.active >= s.panes.len()
            || s.panes.iter().any(|&i| i >= self.tabs.len())
            || s.panes.windows(2).any(|p| p[0] == p[1])
        {
            return;
        }
        for (t, p) in self.tabs.iter_mut().zip(s.positions.drain(..)) {
            p.apply(t);
        }
        self.active = s.active;
        self.panes = s.panes;
    }
    pub(super) fn remember_closed(&mut self, i: usize) {
        let t = &self.tabs[i];
        self.navigation
            .closed
            .push_front(Closed(t.at.clone(), Position::capture(t)));
        self.navigation.closed.truncate(20);
    }
    pub(super) fn reopen_tab(&mut self, ctx: &Context) {
        if let Some(Closed(path, pos)) = self.navigation.closed.pop_front() {
            self.add_copy(path, pos, ctx);
        } else {
            self.notice = "No recently closed folders.".into();
        }
    }
    pub(super) fn add_copy(&mut self, path: PathBuf, mut position: Position, ctx: &Context) {
        position.pinned = false;
        let mut t = Tab::new(path);
        position.apply(&mut t);
        self.tabs.push(t);
        self.show_tab(self.tabs.len() - 1, ctx);
    }
    pub(super) fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || self.drag.is_some() {
            return;
        }
        let pins = self.tabs.iter().filter(|t| t.position.pinned).count();
        let to = if self.tabs[from].position.pinned {
            to.min(pins - 1)
        } else {
            to.max(pins)
        };
        if from == to {
            return;
        }
        let t = self.tabs.remove(from);
        self.tabs.insert(to, t);
        for n in &mut self.panes {
            if *n == from {
                *n = to;
            } else if from < *n && *n <= to {
                *n -= 1;
            } else if to <= *n && *n < from {
                *n += 1;
            }
        }
        self.compare.remap_link(&self.panes);
    }
    pub(super) fn spring_open(&mut self, target: Option<Hover>, ctx: &Context) {
        let Some(hit) = target else {
            self.navigation.spring = None;
            return;
        };
        let now = Instant::now();
        match &self.navigation.spring {
            Some((h, since)) if h == &hit => {
                if since.elapsed() < std::time::Duration::from_millis(650) {
                    ctx.request_repaint_after(std::time::Duration::from_millis(30));
                    return;
                }
            }
            _ => {
                self.navigation.spring = Some((hit, now));
                ctx.request_repaint();
                return;
            }
        }
        self.navigation.spring = None;
        match hit {
            Hover::Tab(i) if i < self.tabs.len() => self.show_tab(i, ctx),
            Hover::Folder(i, p)
                if self.tabs.get(i).is_some_and(|t| {
                    t.pending.is_none()
                        && !t.unavailable
                        && t.rows.iter().any(|r| r.dir && r.path == p)
                }) =>
            {
                if self
                    .drag
                    .as_ref()
                    .is_some_and(|(_, v)| v.iter().any(|s| p.starts_with(s)))
                {
                    return;
                }
                self.show_tab(i, ctx);
                if self.drag.as_ref().is_some_and(|(src, _)| *src == i) {
                    self.add_copy(p, Position::default(), ctx);
                } else {
                    self.go(i, p, Nav::Open, ctx);
                }
            }
            _ => return,
        }
        ctx.request_repaint();
    }
}

pub(super) enum ClipResult {
    Written(u32, Vec<PathBuf>, bool),
    Read(u32, Vec<PathBuf>, PathBuf, usize, PathBuf),
}
impl App {
    pub(super) fn clip_write(&mut self, files: Vec<PathBuf>, cut: bool, ctx: &Context) {
        if self.navigation.clip_pending {
            self.notice = "Waiting for the clipboard…".into();
            return;
        }
        self.navigation.clip_pending = true;
        self.cut = None;
        self.notice = "Copying paths…".into();
        let owner = shell::clipboard_owner();
        let sequence = shell::clipboard_sequence();
        send(self.tx.clone(), ctx.clone(), move || {
            Msg::Clipboard(
                shell::write_paths(&files, owner, sequence)
                    .map(|seq| ClipResult::Written(seq, files, cut)),
            )
        });
    }
    pub(super) fn clip_read(&mut self, to: PathBuf, ctx: &Context) {
        if self.navigation.clip_pending {
            self.notice = "Waiting for the clipboard…".into();
            return;
        }
        self.navigation.clip_pending = true;
        self.notice = "Reading clipboard…".into();
        let seq = shell::clipboard_sequence();
        let i = self.panes[self.active];
        let at = self.tabs[i].at.clone();
        send(self.tx.clone(), ctx.clone(), move || {
            Msg::Clipboard(shell::paste_paths().map(|v| ClipResult::Read(seq, v, to, i, at)))
        });
    }
    pub(super) fn clip_finish(&mut self, result: Result<ClipResult, String>) {
        self.navigation.clip_pending = false;
        match result {
            Err(e) => self.notice = e,
            Ok(ClipResult::Written(seq, files, cut)) if seq == shell::clipboard_sequence() => {
                if cut {
                    self.notice = format!("{} cut · Paste to move", files.len());
                    self.cut = Some((seq, files));
                } else {
                    self.notice = format!("{} copied to clipboard", files.len());
                }
            }
            Ok(ClipResult::Read(seq, files, to, i, at))
                if seq == shell::clipboard_sequence()
                    && i == self.panes[self.active]
                    && self.tabs[i].at == at
                    && self.tabs[i].pending.is_none()
                    && self.dialog.is_none()
                    && !self.busy
                    && !self.bin.active()
                    && !self.devices.active()
                    && !self.shelf.active()
                    && self.appearance.is_none() =>
            {
                let mode = self.paste_mode(seq, &files);
                self.offer(files, to, mode, Policy::Fail);
            }
            _ => self.notice = "Folder or clipboard changed. Try again.".into(),
        }
    }
}
