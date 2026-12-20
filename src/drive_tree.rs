// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::{
    collections::HashMap,
    os::windows::fs::MetadataExt,
    sync::atomic::{AtomicUsize, Ordering},
};

type Children = Result<Vec<PathBuf>, String>;
pub(crate) fn children(path: &Path) -> Children {
    let mut dirs = Vec::new();
    for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let Ok(meta) = entry.metadata() else { continue };
        // Cloud placeholders are ordinary browsable entries. Skip junctions and links.
        let attrs = meta.file_attributes();
        if meta.is_dir()
            && attrs & 6 == 0
            && (attrs & 0x400 == 0 || crate::cloud::placeholder(&entry.path()))
        {
            dirs.push(entry.path());
        }
    }
    dirs.sort_by_cached_key(|p| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase()
    });
    Ok(dirs)
}
enum State {
    Loading(Receiver<Children>, Instant),
    Ready(Children, usize),
}
#[derive(Default)]
pub(crate) struct Tree {
    nodes: HashMap<PathBuf, State>,
    workers: Arc<AtomicUsize>,
}
impl Tree {
    pub(crate) fn toggle(&mut self, path: &Path, ctx: &Context, demo: bool) {
        if self.nodes.contains_key(path) {
            self.nodes.retain(|p, _| !p.starts_with(path));
            return;
        }
        let state = if demo {
            let names = if path.parent().is_none() {
                vec!["Books", "Documents", "Games", "Music", "Studio"]
            } else {
                vec![]
            };
            State::Ready(Ok(names.into_iter().map(|n| path.join(n)).collect()), 50)
        } else if self.workers.load(Ordering::Relaxed) >= 4 {
            State::Ready(Err("Busy. Collapse and retry.".into()), 0)
        } else {
            let (tx, rx) = mpsc::channel();
            let root = path.to_owned();
            let ctx = ctx.clone();
            let active = self.workers.clone();
            active.fetch_add(1, Ordering::Relaxed);
            thread::spawn(move || {
                let _ = tx.send(children(&root));
                active.fetch_sub(1, Ordering::Relaxed);
                ctx.request_repaint();
            });
            State::Loading(rx, Instant::now())
        };
        self.nodes.insert(path.to_owned(), state);
    }
    pub fn arrow(&mut self, ui: &mut Ui, r: Rect, path: &Path, demo: bool) {
        let open = self.nodes.contains_key(path);
        let hint = if open { "Collapse" } else { "Expand" };
        let b = ui
            .interact(r, ui.id().with(("tree", path)), Sense::click())
            .on_hover_text(hint)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        b.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                format!("{hint} {}", path.display()),
            )
        });
        symbol(
            ui,
            r.center(),
            if open { "\u{e70d}" } else { "\u{e76c}" },
            12.,
            if b.hovered() {
                accent()
            } else {
                horizon::navigation_icon(muted())
            },
        );
        if b.clicked() {
            self.toggle(path, ui.ctx(), demo)
        }
    }
    pub fn rows(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        selected: &Path,
        demo: bool,
        level: usize,
    ) -> Option<Action> {
        let state = self.nodes.get_mut(root)?;
        if let State::Loading(rx, start) = state {
            let result = match rx.try_recv() {
                Ok(v) => v,
                Err(mpsc::TryRecvError::Empty) if start.elapsed().as_secs() < 10 => {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(100));
                    ui.weak("    Loading…");
                    return None;
                }
                _ => Err("Unavailable. Collapse and retry.".into()),
            };
            *state = State::Ready(result, 50);
        }
        let State::Ready(items, limit) = state else {
            return None;
        };
        let dirs = match items {
            Err(e) => {
                ui.weak("    Unavailable").on_hover_text(e.as_str());
                return None;
            }
            Ok(d) if d.is_empty() => {
                ui.weak("    No subfolders");
                return None;
            }
            Ok(d) => d,
        };
        let more = dirs.len() > *limit;
        let visible = dirs[..dirs.len().min(*limit)].to_vec();
        let mut action = None;
        for path in visible {
            let (_, r) = ui.allocate_space(vec2(ui.available_width() - 5., 29.));
            let x = r.left() + 16. * level.min(5) as f32;
            let arrow = Rect::from_center_size(pos2(x + 10., r.center().y), vec2(20., r.height()));
            let name = Rect::from_min_max(pos2(arrow.right(), r.top()), r.max);
            let b = ui
                .interact(name, ui.id().with(("open", &path)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(path.display().to_string());
            if b.hovered() || selected == path {
                glass(ui, r, selected == path)
            }
            if level < 48 {
                self.arrow(ui, arrow, &path, demo)
            }
            symbol(
                ui,
                name.left_center() + vec2(11., 0.),
                "\u{e8b7}",
                16.,
                C::GOLD,
            );
            ui.painter()
                .with_clip_rect(ui.clip_rect().intersect(name))
                .text(
                    name.left_center() + vec2(27., 0.),
                    Align2::LEFT_CENTER,
                    path.file_name().unwrap_or_default().to_string_lossy(),
                    FontId::proportional(14.),
                    ink(),
                );
            if b.clicked() {
                action = Some(if ui.input(|i| i.modifiers.ctrl) {
                    Action::DriveTab(path.clone())
                } else {
                    Action::Open(path.clone())
                })
            }
            if let Some(a) = self.rows(ui, &path, selected, demo, level + 1) {
                action = Some(a)
            }
        }
        if more && ui.small_button("Show more folders").clicked() {
            if let Some(State::Ready(_, n)) = self.nodes.get_mut(root) {
                *n += 50
            }
        }
        action
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_expansion_and_open_are_independent() {
        let ctx = Context::default();
        theme(&ctx);
        let root = Path::new(r"D:\");
        let mut tree = Tree::default();
        tree.toggle(root, &ctx, true);
        let frame = |tree: &mut Tree, events| {
            let mut action = None;
            let out = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.set_width(215.);
                        action = tree.rows(ui, root, root, true, 1);
                    });
                },
            );
            (out, action)
        };
        let (out, _) = frame(&mut tree, vec![]);
        let name = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Books" => {
                    Some(t.pos + vec2(0., t.galley.size().y / 2.))
                }
                _ => None,
            })
            .unwrap();
        let click = |tree: &mut Tree, pos| {
            let mut act = None;
            for pressed in [true, false] {
                act = frame(
                    tree,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                )
                .1;
            }
            act
        };
        assert!(click(&mut tree, name - vec2(37., 0.)).is_none());
        assert!(tree.nodes.contains_key(&root.join("Books")));
        assert!(
            matches!(click(&mut tree,name+vec2(12.,0.)),Some(Action::Open(p)) if p==root.join("Books"))
        );
        tree.toggle(root, &ctx, true);
        assert!(tree.nodes.is_empty());
    }
    #[test]
    fn real_directory_lists_only_subfolders() {
        let path = std::env::temp_dir().join(format!("orbit-tree-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        for folder in ["z", "Alpha"] {
            fs::create_dir(path.join(folder)).unwrap();
        }
        fs::write(path.join("note.txt"), b"test").unwrap();
        let names = children(&path).unwrap();
        fs::remove_file(path.join("note.txt")).unwrap();
        for folder in ["Alpha", "z"] {
            fs::remove_dir(path.join(folder)).unwrap();
        }
        fs::remove_dir(&path).unwrap();
        assert_eq!(names, [path.join("Alpha"), path.join("z")]);
        assert!(children(&path).is_err());
    }
}
