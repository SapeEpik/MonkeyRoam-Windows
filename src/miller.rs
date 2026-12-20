// SPDX-License-Identifier: MPL-2.0
//! The current folder retains the normal file interactions. Each visible ancestor
//! shows its immediate subfolders, read asynchronously with bounded concurrency.
use super::*;
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, Instant};
type Children = Arc<OnceLock<Result<Vec<PathBuf>, String>>>;
#[derive(Clone)]
struct Branch {
    at: PathBuf,
    listed: Instant,
    paths: Children,
}
fn menu(b: &Response, path: &Path, op: &mut Option<Action>) {
    b.context_menu(|ui| {
        ui.set_width(228.);
        floating::header(ui, "folder", &label(path), "Folder");
        if ui.button("Open").clicked() {
            *op = Some(Action::Open(path.into()));
            ui.close_menu();
        }
        if ui.button("Open in new tab").clicked() {
            *op = Some(Action::DriveTab(path.into()));
            ui.close_menu();
        }
        if ui.button("Copy path").clicked() {
            ui.ctx().copy_text(address(path));
            ui.close_menu();
        }
    });
}
fn branch(ui: &mut Ui, folder: &Path, next: &Path, revision: u64) -> Option<Action> {
    static POOL: LazyLock<browse::Listings> = LazyLock::new(Default::default);
    let id = ui.id().with("siblings");
    let known = ui.data(|d| d.get_temp::<Branch>(id));
    let entry = if let Some(entry) = known.filter(|b| {
        b.at == folder && (b.paths.get().is_none() || b.listed.elapsed() < Duration::from_secs(12))
    }) {
        entry
    } else {
        let Some(slot) = POOL.reserve() else {
            ui.weak("Waiting…");
            ui.ctx().request_repaint_after(Duration::from_millis(250));
            return None;
        };
        let paths: Children = Default::default();
        let entry = Branch {
            at: folder.into(),
            listed: Instant::now(),
            paths: paths.clone(),
        };
        ui.data_mut(|d| d.insert_temp(id, entry.clone()));
        let folder = folder.to_owned();
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let _slot = slot;
            let _ = paths.set(locations::children(&folder));
            ctx.request_repaint();
        });
        entry
    };
    let paths = match entry.paths.get() {
        None => {
            ui.weak("Loading folders…");
            return None;
        }
        Some(Err(e)) => {
            ui.add(egui::Label::new("Folder unavailable").truncate())
                .on_hover_text(e);
            if ui.small_button("Retry").clicked() {
                ui.data_mut(|d| d.remove::<Branch>(id));
                ui.ctx().request_repaint()
            }
            return None;
        }
        Some(Ok(paths)) => paths,
    };
    let focus = id.with(("path", folder));
    let mut list = egui::ScrollArea::vertical()
        .id_salt(("siblings", folder))
        .auto_shrink([false, false])
        .drag_to_scroll(false);
    if ui.data_mut(|d| {
        let changed = d.get_temp::<u64>(focus) != Some(revision);
        d.insert_temp(focus, revision);
        changed
    }) {
        if let Some(pos) = paths.iter().position(|p| same(p, next)) {
            let y = pos as f32 * (28. + ui.spacing().item_spacing.y);
            list = list.vertical_scroll_offset((y - ui.available_height() / 2.).max(0.));
        }
    }
    let mut action = None;
    list.show_rows(ui, 28., paths.len(), |ui, range| {
        for path in &paths[range] {
            let selected = same(path, next);
            let name = label(path);
            let (r, b) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::click());
            b.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Button,
                    ui.is_enabled(),
                    selected,
                    &name,
                )
            });
            menu(&b, path, &mut action);
            pointer::column_target(&b, path);
            if selected || b.hovered() || b.has_focus() {
                ui.painter().rect_filled(
                    r,
                    6.,
                    if selected {
                        ui.visuals().selection.bg_fill
                    } else {
                        frost(24)
                    },
                );
            }
            let center = r.left_center() + vec2(15., 0.);
            if !crate::thumbs::folders::paint(ui, path, center, 18.) {
                symbol(ui, center, "\u{e8b7}", 17., C::GOLD);
            }
            caption(
                ui,
                Rect::from_min_max(r.min + vec2(31., 0.), r.max - vec2(18., 0.)),
                &name,
                false,
                14.,
                if selected { ink() } else { muted() },
            );
            if selected {
                symbol(
                    ui,
                    r.right_center() - vec2(10., 0.),
                    "\u{e76c}",
                    11.,
                    accent(),
                );
            }
            if b.middle_clicked() || (b.clicked() && ui.input(|i| i.modifiers.ctrl)) {
                action = Some(Action::DriveTab(path.clone()));
            } else if b.clicked() {
                action = Some(Action::Open(path.clone()));
            }
            b.on_hover_text(address(path));
        }
    });
    action
}
fn same(a: &Path, b: &Path) -> bool {
    a == b || a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}
fn width(available: f32, n: usize) -> f32 {
    let columns = ((available / 220.).floor() as usize).clamp(1, n);
    (available / columns as f32).clamp(116., 380.)
}
pub(in crate::view) fn show(
    ui: &mut Ui,
    t: &mut Tab,
    drag: &mut Option<(usize, Vec<PathBuf>)>,
    id: usize,
) -> Option<Action> {
    let current = t.at.clone();
    let mut chain: Vec<_> = current.ancestors().collect();
    chain.reverse();
    let width = width(ui.available_width(), chain.len());
    let h = (ui.available_height() - 12.).max(50.);
    let key = ui.make_persistent_id(("columns", id));
    let mut strip = egui::ScrollArea::horizontal()
        .id_salt(key)
        .auto_shrink([false, false])
        .drag_to_scroll(false);
    let total = width * chain.len() as f32;
    if ui.data_mut(|d| {
        let previous = d.get_temp::<PathBuf>(key);
        d.insert_temp(key, current.clone());
        previous.as_deref() != Some(&current)
    }) {
        strip = strip.horizontal_scroll_offset((total - ui.available_width()).max(0.));
    }
    let mut op = None;
    let active_area = ui.make_persistent_id(("current-column-area", id));
    ui.data_mut(|d| d.remove::<Rect>(active_area));
    strip.show_viewport(ui, |ui, viewport| {
        let origin = ui.min_rect().min;
        ui.set_min_size(vec2(total, h));
        let first = (viewport.left() / width).floor().max(0.) as usize;
        let last = ((viewport.right() / width).ceil() as usize).min(chain.len());
        for i in first..last {
            let folder = chain[i];
            let rect = Rect::from_min_size(origin + vec2(i as f32 * width, 0.), vec2(width, h))
                .shrink2(vec2(4., 0.));
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("level", i))
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            child.set_clip_rect(rect.intersect(ui.clip_rect()));
            child.spacing_mut().item_spacing.y = 2.;
            let active = i + 1 == chain.len();
            let header = child
                .add_sized(
                    [rect.width(), 28.],
                    egui::Button::new(RichText::new(label(folder)).color(if active {
                        accent()
                    } else {
                        ink()
                    }))
                    .truncate()
                    .fill(frost(if active { 22 } else { 9 })),
                )
                .on_hover_text(address(folder));
            menu(&header, folder, &mut op);
            pointer::column_target(&header, folder);
            if header.clicked() && !active {
                op = Some(Action::Open(folder.into()))
            }
            if header.middle_clicked() {
                op = Some(Action::DriveTab(folder.into()))
            }
            child.separator();
            let action = if active {
                let body = child
                    .available_rect_before_wrap()
                    .intersect(child.clip_rect());
                child.data_mut(|d| d.insert_temp(active_area, body));
                listing(&mut child, t, drag, id)
            } else {
                ui.painter().vline(
                    rect.right() + 4.,
                    rect.y_range(),
                    Stroke::new(1_f32, frost(45)),
                );
                branch(&mut child, folder, chain[i + 1], t.revision)
            };
            if action.is_some() {
                op = action
            }
        }
    });
    op
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn miller_keeps_current_column_visible_in_split_view() {
        for available in [160., 240., 480., 680., 1400.] {
            for n in 1..=12 {
                let w = width(available, n);
                assert!(w <= available && w >= 116.);
                let end = (n as f32 * w - available).max(0.) + available;
                assert!(end + 0.01 >= n as f32 * w);
            }
        }
        assert!(same(Path::new(r"D:\Albums"), Path::new(r"d:\albums")));
    }
}
