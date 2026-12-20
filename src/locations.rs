// SPDX-License-Identifier: MPL-2.0
//! Session-only navigation history. Never probe a drive or share while drawing.
use super::*;

#[derive(Default)]
pub(crate) struct Locations(Vec<PathBuf>);

impl Locations {
    pub fn visit(&mut self, path: &Path) {
        if !drive_menu::folder_location(path) {
            return;
        }
        self.0.retain(|p| !same(p, path));
        self.0.insert(0, path.to_owned());
        self.0.truncate(50);
    }

    fn entries<'a>(&'a self, drives: &'a [shell::Drive], current: &Path) -> Vec<&'a Path> {
        let mut items: Vec<&Path> = self
            .0
            .iter()
            .map(PathBuf::as_path)
            .filter(|p| !same(p, current))
            .collect();
        for (root, ..) in drives {
            if !same(root, current) && !items.iter().any(|p| same(p, root)) {
                items.push(root);
            }
        }
        items
    }
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

fn caption(path: &Path, fits: impl Fn(&str) -> bool) -> String {
    let full = address(path);
    if fits(&full) {
        return full;
    }
    let Some(root) = path.ancestors().last() else {
        return full;
    };
    let mut tail = PathBuf::new();
    let mut best = full;
    for part in path.components().rev() {
        if !matches!(part, std::path::Component::Normal(_)) {
            break;
        }
        tail = if tail.as_os_str().is_empty() {
            PathBuf::from(part.as_os_str())
        } else {
            Path::new(part.as_os_str()).join(tail)
        };
        let short = address(&root.join("…").join(&tail));
        if !fits(&short) {
            break;
        }
        best = short;
    }
    best
}

pub(super) fn dropdown(
    ui: &mut Ui,
    rect: Rect,
    current: &Path,
    recent: &Locations,
    drives: &[shell::Drive],
) -> Option<Action> {
    let id = ui.make_persistent_id("recent-locations");
    let mut arrow = ui
        .interact(rect, id.with("arrow"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Recent folders and drives");
    arrow.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Recent folders and drives")
    });
    if arrow.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    let open = ui.memory(|m| m.is_popup_open(id));
    if open || arrow.hovered() || arrow.has_focus() {
        ui.painter().rect_filled(rect.shrink(3.), 5., frost(32));
    }
    symbol(
        ui,
        rect.center(),
        "\u{e70d}",
        11.,
        if open { ink() } else { muted() },
    );
    if !open {
        return None;
    }
    // Align the menu's right edge to the chevron without expanding its hit area.
    arrow.rect.min.x = (rect.right() - 322.).max(ui.ctx().screen_rect().left() + 4.);
    let height = (ui.ctx().screen_rect().bottom() - rect.bottom() - 28.).clamp(35., 360.);
    let mut action = None;
    egui::popup::popup_below_widget(
        ui,
        id,
        &arrow,
        egui::popup::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            let paths = recent.entries(drives, current);
            if paths.is_empty() {
                ui.weak("No other locations yet");
                return;
            }
            ui.spacing_mut().item_spacing.y = 2.;
            egui::ScrollArea::vertical()
                .id_salt(current)
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let font = FontId::proportional(14.);
                    for path in paths {
                        let (r, b) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 29.), Sense::click());
                        if !ui.is_rect_visible(r) {
                            continue;
                        }
                        let b = b
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(address(path));
                        if b.hovered() || b.has_focus() {
                            ui.painter().rect_filled(r, 6., frost(32));
                        }
                        let drive = path.parent().is_none();
                        if drive
                            || !crate::thumbs::folders::paint(
                                ui,
                                path,
                                r.left_center() + vec2(13., 0.),
                                17.,
                            )
                        {
                            symbol(
                                ui,
                                r.left_center() + vec2(13., 0.),
                                if drive { "\u{eda2}" } else { "\u{e8b7}" },
                                16.,
                                if drive { muted() } else { ink() },
                            );
                        }
                        let width = (r.width() - 40.).max(1.);
                        let text = caption(path, |s| {
                            ui.painter()
                                .layout_no_wrap(s.to_owned(), font.clone(), ink())
                                .size()
                                .x
                                <= width
                        });
                        let name =
                            Rect::from_min_size(r.min + vec2(29., 0.), vec2(width, r.height()));
                        ui.painter()
                            .with_clip_rect(ui.clip_rect().intersect(name))
                            .text(
                                name.left_center(),
                                Align2::LEFT_CENTER,
                                text,
                                font.clone(),
                                ink(),
                            );
                        if b.clicked() {
                            action = Some(Action::Open(path.to_owned()));
                            ui.memory_mut(|m| m.close_popup());
                        }
                    }
                });
        },
    );
    action
}

pub(super) fn children(parent: &Path) -> Result<Vec<PathBuf>, String> {
    use std::os::windows::fs::MetadataExt;
    let mut paths = Vec::new();
    for item in fs::read_dir(parent).map_err(|e| e.to_string())? {
        let item = item.map_err(|e| e.to_string())?;
        if item
            .metadata()
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & 2 == 0)
        {
            paths.push(item.path());
        }
    }
    paths.sort_by_cached_key(|p| label(p).to_lowercase());
    Ok(paths)
}
pub(super) fn branches(ui: &mut Ui, rect: Rect, parent: &Path, current: &Path) -> Option<Action> {
    use std::sync::{Arc, LazyLock, OnceLock};
    static SLOTS: LazyLock<browse::Listings> = LazyLock::new(Default::default);
    type ResultCell = Arc<OnceLock<Result<Vec<PathBuf>, String>>>;
    let id = ui.make_persistent_id(("branches", parent));
    let b = ui
        .interact(rect, id.with("arrow"), Sense::click())
        .on_hover_text("Browse subfolders")
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if b.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
        if ui.memory(|m| m.is_popup_open(id)) {
            let cell: ResultCell = Default::default();
            ui.data_mut(|d| {
                d.insert_temp(id, cell.clone());
                d.insert_temp(id.with("cursor"), 0usize);
            });
            if let Some(slot) = SLOTS.reserve() {
                let p = parent.to_owned();
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let _slot = slot;
                    let _ = cell.set(children(&p));
                    ctx.request_repaint();
                });
            } else {
                let _ = cell.set(Err("Waiting for other folders. Try again.".into()));
            }
        }
    }
    let open = ui.memory(|m| m.is_popup_open(id));
    if open || b.hovered() || b.has_focus() {
        ui.painter()
            .rect_filled(rect.shrink2(vec2(0., 4.)), 4., frost(32));
    }
    symbol(
        ui,
        rect.center(),
        if open { "\u{e70d}" } else { "\u{e76c}" },
        10.,
        if open { accent() } else { muted() },
    );
    if !open {
        ui.data_mut(|d| d.remove::<ResultCell>(id));
        return None;
    }
    let cell = ui.data(|d| d.get_temp::<ResultCell>(id))?;
    let mut op = None;
    let mut anchor = b;
    anchor.rect.min.x = rect
        .left()
        .min((ui.ctx().screen_rect().right() - 308.).max(0.));
    egui::popup::popup_below_widget(
        ui,
        id,
        &anchor,
        egui::popup::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_width(276.);
            ui.add(
                egui::Label::new(RichText::new(label(parent)).strong().color(accent())).truncate(),
            );
            ui.separator();
            let paths = match cell.get() {
                Some(Ok(v)) if !v.is_empty() => v,
                Some(Ok(_)) => {
                    ui.weak("No subfolders");
                    return;
                }
                Some(Err(e)) => {
                    ui.label(e);
                    return;
                }
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.weak("Loading folders…");
                    });
                    return;
                }
            };
            let key = id.with("cursor");
            let mut cursor = ui
                .data(|d| d.get_temp::<usize>(key))
                .unwrap_or(0)
                .min(paths.len() - 1);
            let (up, down, enter) = ui.input(|i| {
                (
                    i.key_pressed(Key::ArrowUp),
                    i.key_pressed(Key::ArrowDown),
                    i.key_pressed(Key::Enter),
                )
            });
            if down {
                cursor = (cursor + 1).min(paths.len() - 1);
            }
            if up {
                cursor = cursor.saturating_sub(1);
            }
            ui.data_mut(|d| d.insert_temp(key, cursor));
            let mut list = egui::ScrollArea::vertical().max_height(280.).id_salt(id);
            if up || down {
                list = list.vertical_scroll_offset(
                    (cursor as f32 * (28. + ui.spacing().item_spacing.y) - 110.).max(0.),
                );
            }
            list.show_rows(ui, 28., paths.len(), |ui, range| {
                for j in range {
                    let path = &paths[j];
                    let (r, item) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::click());
                    if item.hovered() || cursor == j {
                        ui.painter()
                            .rect_filled(r, 6., accent().gamma_multiply(0.19));
                    }
                    if !crate::thumbs::folders::paint(
                        ui,
                        path,
                        r.left_center() + vec2(14., 0.),
                        16.,
                    ) {
                        symbol(
                            ui,
                            r.left_center() + vec2(14., 0.),
                            "\u{e8b7}",
                            15.,
                            accent(),
                        );
                    }
                    ui.painter()
                        .with_clip_rect(r.intersect(ui.clip_rect()))
                        .text(
                            r.left_center() + vec2(30., 0.),
                            Align2::LEFT_CENTER,
                            label(path),
                            FontId::proportional(14.),
                            if current.starts_with(path) {
                                accent()
                            } else {
                                ink()
                            },
                        );
                    if item.clicked() || item.middle_clicked() {
                        ui.data_mut(|d| d.insert_temp(key, j));
                        op = Some(item.middle_clicked());
                    }
                    item.on_hover_text(address(path));
                }
            });
            if enter {
                op = Some(false);
            }
        },
    );
    let cursor = ui
        .data(|d| d.get_temp::<usize>(id.with("cursor")))
        .unwrap_or_default();
    op.map(|middle| {
        ui.memory_mut(|m| m.close_popup());
        let path = cell.get().unwrap().as_ref().unwrap()[cursor].clone();
        if middle || ui.input(|i| i.modifiers.ctrl) {
            Action::DriveTab(path)
        } else {
            Action::Open(path)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_history_and_unique_drives() {
        let mut items = Locations::default();
        for n in 0..55 {
            items.visit(Path::new(&format!(r"C:\Folder{n}")));
        }
        items.visit(Path::new(r"c:\folder51"));
        items.visit(Path::new(HOME));
        items.visit(Path::new(r"D:\"));
        assert_eq!(items.0.len(), 50);
        let drives = [
            (r"D:\".into(), false, None, String::new()),
            (r"E:\".into(), false, None, String::new()),
        ];
        let entries = items.entries(&drives, Path::new(r"C:\Folder54"));
        assert_eq!(entries.len(), 50);
        assert_eq!(entries[0], Path::new(r"D:\"));
        assert_eq!(entries[1], Path::new(r"c:\folder51"));
        assert_eq!(entries.last().unwrap(), &Path::new(r"E:\"));
        assert_eq!(
            caption(Path::new(r"C:\Users\Somebody\Pictures"), |s| s
                .chars()
                .count()
                < 16),
            r"C:\…\Pictures"
        );
    }
    #[test]
    fn chevron_navigates_without_editing() {
        let ctx = Context::default();
        theme(&ctx);
        let mut tab = Tab::new(r"C:\".into());
        let mut recent = Locations::default();
        recent.visit(Path::new(r"D:\Studio"));
        let mut frame = |events| {
            let mut action = None;
            let mut arrow = egui::Pos2::ZERO;
            let out = ctx.run(
                egui::RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(850., 530.))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        arrow = ui.cursor().min + vec2(395., 16.);
                        action = path_bar(ui, &mut tab, 410., false, &recent, &[]);
                    });
                },
            );
            (out, action, arrow)
        };
        let click = |pos, pressed| {
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]
        };
        let (_, _, p) = frame(vec![]);
        frame(click(p, true));
        frame(click(p, false));
        let (out, _, _) = frame(vec![]);
        let row = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == r"D:\Studio" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("recent folder visible");
        frame(click(row, true));
        let (_, action, _) = frame(click(row, false));
        assert!(matches!(action,Some(Action::Open(path)) if path==Path::new(r"D:\Studio")));
        assert!(!ctx.memory(|m| m.any_popup_open()));
    }
}

#[test]
fn breadcrumb_lists_only_subfolders_in_name_order() {
    let w = crate::tests::World::new();
    let z = w.folder("Zoo");
    let a = w.folder("alpha");
    w.file("text.txt");
    assert_eq!(children(a.parent().unwrap()).unwrap(), [a, z]);
}
