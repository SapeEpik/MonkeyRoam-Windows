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
    closing: HashMap<PathBuf, Vec<PathBuf>>,
}
impl Tree {
    pub(crate) fn toggle(&mut self, path: &Path, ctx: &Context, demo: bool) {
        if self.nodes.contains_key(path) {
            self.closing.retain(|p, _| !p.starts_with(path));
            if let Some(State::Ready(Ok(items), limit)) = self.nodes.get(path) {
                self.closing
                    .insert(path.to_owned(), items[..items.len().min(*limit)].to_vec());
            }
            self.nodes.retain(|p, _| !p.starts_with(path));
            return;
        }
        self.closing.remove(path);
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
        sidebar::chevron(ui, &b, open);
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
        tint: C,
    ) -> Option<Action> {
        let open = self.nodes.contains_key(root);
        let id = ui.id().with(("subfolders", root));
        let progress = if horizon::favorite_glass::motion(ui.ctx(), ui.input(|i| i.time)) {
            ui.ctx().animate_bool_with_time(id, open, 0.24)
        } else {
            f32::from(open)
        };
        if !open && progress <= 0. {
            self.closing.remove(root);
            return None;
        }
        let visible = if open {
            self.visible(ui, root)?
        } else {
            (self.closing.get(root)?.clone(), false)
        };
        let (paths, more) = visible;
        let area = ui.available_rect_before_wrap();
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(area));
        if progress < 1. || !open {
            let height = ui
                .data(|d| d.get_temp::<f32>(id))
                .unwrap_or(paths.len() as f32 * 32.);
            let mut clip = child.clip_rect();
            clip.max.y = clip.bottom().min(area.top() + height * progress);
            child.set_clip_rect(clip);
            child.disable();
        }
        let mut action = None;
        let indent = 16. * level.min(5) as f32;
        for path in paths {
            let ui = &mut child;
            let (_, r) = ui.allocate_space(vec2(ui.available_width() - 5., 26.));
            let x = r.left() + indent;
            let arrow = Rect::from_center_size(pos2(x + 10., r.center().y), vec2(20., r.height()));
            let name = Rect::from_min_max(pos2(arrow.right(), r.top()), r.max);
            let b = ui
                .interact(name, ui.id().with(("open", &path)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(path.display().to_string());
            let title = path.file_name().unwrap_or_default().to_string_lossy();
            b.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Button,
                    ui.is_enabled(),
                    selected == path,
                    title.as_ref(),
                )
            });
            let lift = sidebar::plate(ui, &b, r, tint, selected == path);
            if level < 48 && open {
                self.arrow(ui, arrow, &path, demo);
            }
            let center = name.left_center() + vec2(11., lift);
            if demo || !crate::thumbs::folders::paint(ui, &path, center, 16.) {
                sidebar::Glyph::Folder.paint(ui, center, 15., tint, 0.);
            }
            layouts::caption(
                ui,
                Rect::from_min_max(name.min + vec2(27., 0.), name.max),
                &title,
                false,
                13.,
                ink(),
            );
            if ui.is_enabled() {
                pointer::target(&b, &path);
                if b.clicked() {
                    action = Some(if ui.input(|i| i.modifiers.ctrl) {
                        Action::DriveTab(path.clone())
                    } else {
                        Action::Open(path.clone())
                    });
                }
            }
            if open && level < 48 {
                if let Some(a) = self.rows(ui, &path, selected, demo, level + 1, tint) {
                    action = Some(a);
                }
            }
        }
        if more && child.small_button("Show more folders").clicked() {
            if let Some(State::Ready(_, n)) = self.nodes.get_mut(root) {
                *n += 50;
            }
        }
        let mut bounds = child.min_rect();
        if open {
            ui.data_mut(|d| d.insert_temp(id, bounds.height()));
        }
        bounds.set_height(bounds.height() * progress);
        child.painter().vline(
            bounds.left() + indent - 4.,
            bounds.y_range(),
            (1., tint.gamma_multiply(0.20)),
        );
        ui.advance_cursor_after_rect(bounds);
        action
    }
    fn visible(&mut self, ui: &mut Ui, root: &Path) -> Option<(Vec<PathBuf>, bool)> {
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
        Some((visible, more))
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
                        action = tree.rows(ui, root, root, true, 1, accent());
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
