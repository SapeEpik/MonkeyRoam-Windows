// SPDX-License-Identifier: MPL-2.0
//! Window-local references. Only a separate, confirmed copy writes to disk.
use super::*;

pub(super) struct Entry {
    path: PathBuf,
    selected: bool,
    state: Availability,
}
#[derive(Clone, Copy, PartialEq)]
enum Availability {
    Unchecked,
    Ready,
    Missing,
    Unavailable,
    Moved,
}
struct Check {
    rx: Receiver<Vec<(usize, PathBuf, Availability)>>,
}
#[derive(Default)]
pub(super) struct Shelf {
    pub(super) tab: TabState,
    pub(super) items: Vec<Entry>,
    checking: Option<Check>,
    cursor: usize,
    last: Option<Instant>,
}
impl Shelf {
    pub fn active(&self) -> bool {
        self.tab == TabState::Active
    }
    pub fn park(&mut self) {
        if self.active() {
            self.tab = TabState::Background;
        }
    }
    #[cfg(feature = "capture")]
    pub fn sample(&mut self) {
        self.tab = TabState::Active;
        self.add(vec![
            r"C:\Studio\Documents\Launch notes.txt".into(),
            r"C:\Studio\Pictures\Sunset study.png".into(),
            r"C:\Studio\Downloads\Website backup.zip".into(),
        ]);
        self.items[1].selected = false;
    }

    fn add(&mut self, paths: Vec<PathBuf>) -> usize {
        let key = |p: &Path| p.as_os_str().to_ascii_lowercase();
        let mut existing: std::collections::HashMap<_, usize> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, e)| (key(&e.path), i))
            .collect();
        let before = self.items.len();
        for path in paths {
            if let Some(&i) = existing.get(&key(&path)) {
                self.items[i].selected = true;
            } else {
                existing.insert(key(&path), self.items.len());
                self.items.push(Entry {
                    path,
                    selected: true,
                    state: Availability::Unchecked,
                });
            }
        }
        self.last = None;
        self.items.len() - before
    }
    pub(super) fn relocate(&mut self, paths: Vec<(PathBuf, PathBuf)>) {
        if self.items.is_empty() {
            return;
        }
        fn plain(p: PathBuf) -> PathBuf {
            if let Some(s) = p.to_str() {
                if let Some(s) = s.strip_prefix(r"\\?\UNC\") {
                    return format!(r"\\{s}").into();
                }
                if let Some(s) = s
                    .strip_prefix(r"\\?\")
                    .filter(|s| s.as_bytes().get(1) == Some(&b':'))
                {
                    return s.into();
                }
            }
            p
        }
        let paths: std::collections::HashMap<_, _> = paths
            .into_iter()
            .map(|(a, b)| (plain(a), plain(b)))
            .collect();
        for e in &mut self.items {
            let path = plain(e.path.clone());
            for part in path.ancestors() {
                if let Some(to) = paths.get(part) {
                    let suffix = path.strip_prefix(part).unwrap();
                    e.path = if suffix.as_os_str().is_empty() {
                        to.clone()
                    } else {
                        to.join(suffix)
                    };
                    e.state = Availability::Moved;
                    break;
                }
            }
        }
        self.last = None;
    }
    fn poll(&mut self, ctx: &Context) {
        use std::time::Duration;
        if let Some(check) = &self.checking {
            match check.rx.try_recv() {
                Ok(items) => {
                    for (index, path, state) in items {
                        if let Some(e) = self.items.get_mut(index).filter(|e| e.path == path) {
                            if state != Availability::Ready || e.state != Availability::Moved {
                                e.state = state;
                            }
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_secs(1));
                    return;
                }
                Err(_) => self.last = None,
            }
            self.checking = None;
        }
        if self.items.is_empty() {
            self.cursor = 0;
            return;
        }
        if let Some(wait) = self
            .last
            .and_then(|t| Duration::from_secs(4).checked_sub(t.elapsed()))
        {
            ctx.request_repaint_after(wait);
            return;
        }
        // One bounded batch in flight. No file contents or recursive scans.
        let start = self.cursor % self.items.len();
        let end = (start + 64).min(self.items.len());
        let paths: Vec<_> = (start..end)
            .map(|i| (i, self.items[i].path.clone()))
            .collect();
        self.cursor = end % self.items.len();
        if self.cursor == 0 {
            self.last = Some(Instant::now());
        }
        let (tx, rx) = mpsc::channel();
        self.checking = Some(Check { rx });
        let ctx = ctx.clone();
        thread::spawn(move || {
            let mut out = vec![];
            for (i, p) in paths {
                let state = match fs::symlink_metadata(&p) {
                    Ok(_) => Availability::Ready,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Availability::Missing,
                    Err(_) => Availability::Unavailable,
                };
                out.push((i, p, state));
            }
            let _ = tx.send(out);
            ctx.request_repaint();
        });
    }
    fn checked(&self) -> Vec<PathBuf> {
        self.items
            .iter()
            .filter(|e| e.selected)
            .map(|e| e.path.clone())
            .collect()
    }
}
impl App {
    pub(super) fn stage_selection(&mut self) {
        let t = &self.tabs[self.panes[self.active]];
        if t.pending.is_some() || t.unavailable || t.home() || t.selected.is_empty() {
            self.notice = "Select files or folders to add to the shelf.".into();
            return;
        }
        let count = self.shelf.add(t.paths());
        self.notice = format!("{count} added to the shelf. Open another folder to collect more.");
    }
    pub(super) fn shelf_ui(&mut self, ui: &mut egui::Ui) {
        use egui::{vec2, Button, Label, RichText};
        let t = &self.tabs[self.panes[self.active]];
        let can_copy = !t.home() && !t.unavailable && t.pending.is_none() && !self.busy;
        let shelf = &mut self.shelf;
        if !self.demo {
            shelf.poll(ui.ctx());
        }
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(34., 38.), egui::Sense::hover());
            view::symbol(ui, r.center(), "\u{e7b8}", 24., view::accent());
            ui.label(RichText::new("Shelf").size(23.).strong());
            ui.weak(format!("{} items", shelf.items.len()));
            if shelf.checking.is_some() {
                ui.spinner();
                ui.weak("Checking locations…");
            } else if ui.button("Refresh").clicked() {
                shelf.cursor = 0;
                shelf.last = None;
                ui.ctx().request_repaint();
            }
        });
        ui.weak("Items stay in this window until you remove them or exit. Removing a reference leaves the original in place.");
        let mut add = false;
        ui.horizontal_wrapped(|ui| {
            add = ui
                .add_enabled(
                    can_copy && !t.selected.is_empty(),
                    Button::new("Add selection"),
                )
                .clicked();
            if ui.button("Select all").clicked() {
                for e in &mut shelf.items {
                    e.selected = true;
                }
            }
            if ui.button("Select none").clicked() {
                for e in &mut shelf.items {
                    e.selected = false;
                }
            }
            if ui.button("Remove checked").clicked() {
                shelf.items.retain(|e| !e.selected);
            }
        });
        ui.separator();
        let height = (ui.available_height() - 56.).max(60.);
        egui::ScrollArea::vertical()
            .id_salt("shelf-entries")
            .max_height(height)
            .auto_shrink([false, false])
            .show_rows(ui, 46., shelf.items.len(), |ui, range| {
                if shelf.items.is_empty() {
                    ui.label("Select files or folders and press Ctrl+Shift+A to add them here.");
                }
                for i in range {
                    let e = &mut shelf.items[i];
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut e.selected, "");
                        let status = match e.state {
                            Availability::Missing => "Moved or missing",
                            Availability::Unavailable => "Unavailable",
                            Availability::Moved => "Moved",
                            _ => "",
                        };
                        if !status.is_empty() {
                            ui.label(RichText::new(status).small().color(
                                if e.state == Availability::Moved {
                                    view::accent()
                                } else {
                                    ui.visuals().warn_fg_color
                                },
                            ));
                        }
                        ui.vertical(|ui| {
                            ui.add(Label::new(RichText::new(label(&e.path)).strong()).truncate());
                            let full = e.path.display().to_string();
                            ui.add(Label::new(RichText::new(&full).small().weak()).truncate())
                                .on_hover_text(full);
                        });
                    });
                }
            });
        ui.separator();
        let count = shelf.items.iter().filter(|e| e.selected).count();
        let blocked = shelf.items.iter().any(|e| {
            e.selected && matches!(e.state, Availability::Missing | Availability::Unavailable)
        });
        let mut copy = false;
        ui.horizontal(|ui| {
            copy = ui
                .add_enabled(
                    can_copy && count > 0 && !blocked,
                    Button::new(format!("Copy {count} here\u{2026}")),
                )
                .clicked();
            if blocked {
                ui.weak("Uncheck missing items or refresh to retry.");
            } else if can_copy {
                let path = t.at.display().to_string();
                ui.add(Label::new(&path).truncate()).on_hover_text(path);
            } else {
                ui.weak("Open a destination folder first.");
            }
        });
        if copy {
            let paths = self.shelf.checked();
            self.shelf.park();
            self.offer(paths, t.at.clone(), Mode::Copy, Policy::Fail);
        } else if add {
            self.stage_selection();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switching_and_closing_shelf_keeps_checked_references() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        a.shelf.add(vec![r"C:\a".into(), r"C:\b".into()]);
        a.shelf.items[0].selected = false;
        a.act(Action::Shelf, &ctx);
        a.act(Action::Shelf, &ctx);
        a.act(Action::OpenBin, &ctx);
        assert!(a.bin.active() && !a.shelf.active());
        a.act(Action::Shelf, &ctx);
        assert!(a.bin.has_tab() && !a.bin.active() && a.shelf.active());
        a.open_personalization();
        assert!(!a.shelf.active());
        a.act(Action::Shelf, &ctx);
        assert!(a.parked_settings.is_some() && a.appearance.is_none());
        let mods = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let _ = ctx.run(
            egui::RawInput {
                modifiers: mods,
                events: vec![egui::Event::Key {
                    key: Key::W,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: mods,
                }],
                ..Default::default()
            },
            |ctx| a.draw(ctx),
        );
        assert!(a.shelf.tab == TabState::Closed);
        a.act(Action::Shelf, &ctx);
        assert_eq!(a.shelf.checked(), [PathBuf::from(r"C:\b")]);
        assert_eq!(a.shelf.items.len(), 2);
        assert_eq!(a.tabs.len(), 1);
    }
    #[test]
    fn copy_from_shelf_reviews_checked_files_in_the_active_folder() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        let dest = PathBuf::from(r"D:\Destination");
        a.tabs[0] = model::Tab::new(dest.clone());
        a.shelf.add(vec![r"C:\a".into(), r"C:\b".into()]);
        a.shelf.items[1].selected = false;
        a.act(Action::Shelf, &ctx);
        let frame = |a: &mut App, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(850., 530.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| a.draw(ctx),
            )
        };
        frame(&mut a, vec![]);
        let out = frame(&mut a, vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("Copy 1 here") => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("copy action visible");
        for pressed in [true, false] {
            frame(
                &mut a,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        assert!(a.shelf.tab == TabState::Background && a.jobs.is_empty());
        assert!(
            matches!(a.dialog.and_then(|d|d.op),Some(Change::Transfer(paths,to,Mode::Copy,Policy::Fail)) if paths==[PathBuf::from(r"C:\a")] && to==dest)
        );
    }
    #[test]
    fn readding_unchecked_reference_rechecks_without_duplicate() {
        let mut s = Shelf::default();
        s.add(vec![r"C:\Test\a".into(), r"C:\Test\b".into()]);
        s.items[0].selected = false;
        assert_eq!(s.checked(), [PathBuf::from(r"C:\Test\b")]);
        assert_eq!(s.add(vec![r"c:\test\A".into()]), 0);
        assert_eq!(s.checked().len(), 2);
    }
}

#[test]
fn shelf_updates_nested_paths_and_detects_disappearing_items() {
    let ctx = Context::default();
    let w = crate::tests::World::new();
    let folder = w.folder("first");
    let item = w.file("first/data");
    let next = folder.with_file_name("second");
    let mut s = Shelf::default();
    s.add(vec![item]);
    fs::rename(&folder, &next).unwrap();
    s.relocate(vec![(folder, next.clone())]);
    assert_eq!(s.checked(), [next.join("data")]);
    fs::remove_file(next.join("data")).unwrap();
    s.poll(&ctx);
    let start = Instant::now();
    while s.checking.is_some() {
        assert!(start.elapsed().as_secs() < 5);
        thread::sleep(std::time::Duration::from_millis(5));
        s.poll(&ctx);
    }
    assert!(s.items[0].state == Availability::Missing);
}
