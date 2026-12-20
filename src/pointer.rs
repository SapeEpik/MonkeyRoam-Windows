// SPDX-License-Identifier: MPL-2.0
//! Pointer gestures shared by Details and the four virtualized layouts.
use super::*;

fn target_key() -> egui::Id {
    egui::Id::new("orbit-drop-target")
}
pub(super) fn take(ctx: &Context) -> Option<PathBuf> {
    ctx.data_mut(|d| d.remove_temp::<PathBuf>(target_key()))
}
// A row remains clickable throughout. Only its icon and name initiate a file drag.
// The unused width and tile margins belong to the marquee underneath.
pub(super) fn item(ui: &Ui, r: Rect, key: egui::Id, t: &Tab, idx: usize) -> (Response, bool) {
    let grab = if matches!(t.layout, 2 | 4) {
        r.shrink2(vec2(8., 6.))
    } else {
        let mut zone = r;
        let name = &t.rows[idx].name;
        let width = ui.fonts(|f| {
            f.layout_no_wrap(name.clone(), FontId::proportional(14.), ink())
                .size()
                .x
        });
        zone.max.x = zone.max.x.min(r.left() + width + 48.);
        zone
    };
    let click = ui.interact(
        r,
        key.with("row"),
        Sense::click() - Sense::focusable_noninteractive(),
    );
    let file = ui.interact(grab, key, Sense::click_and_drag());
    let row = &t.rows[idx];
    let selected = t.selected.contains(&idx);
    file.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            true,
            selected,
            format!(
                "{}, {}",
                row.name,
                if row.dir {
                    "Folder".into()
                } else {
                    format!("{} {}", row.kind, details::size(row.len))
                }
            ),
        )
    });
    ui.ctx().accesskit_node_builder(file.id, |node| {
        node.set_role(egui::accesskit::Role::ListItem);
        node.set_selected(selected);
    });
    ui.ctx()
        .accesskit_node_builder(click.id, |node| node.set_hidden());
    if file.has_focus() || click.has_focus() {
        ui.painter().rect_stroke(
            r,
            5.,
            Stroke::new(1.5_f32, accent()),
            egui::StrokeKind::Inside,
        );
    }
    let response = file.union(click);
    // Remember the press even if a tooltip or the last marquee was still fading.
    let press = key.with(("pressed", t.revision));
    let (down, origin, dragging) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.press_origin(),
            i.pointer.primary_down() && i.pointer.is_decidedly_dragging(),
        )
    });
    if down {
        let hit = origin.is_some_and(|p| {
            grab.intersect(ui.clip_rect()).contains(p)
                && ui.ctx().layer_id_at(p).is_some_and(|layer| {
                    layer == ui.layer_id() || layer.order == egui::Order::Tooltip
                })
        });
        ui.data_mut(|d| d.insert_temp(press, hit));
    }
    let started = response.drag_started_by(egui::PointerButton::Primary);
    let candidate = dragging && origin.is_some_and(|p| grab.contains(p));
    let raw =
        (started || candidate) && ui.data_mut(|d| d.remove_temp::<bool>(press).unwrap_or_default());
    (response, started || raw)
}
pub(super) fn target(b: &Response, path: &Path) {
    if crate::devices::virtual_path(path) {
        return;
    }
    if !b.contains_pointer() {
        return;
    }
    mark_target(b, path)
}
// A nested horizontal strip can claim hover while its child scroll area
// owns an active drag. Hit-test the clipped cell, including the release frame.
pub(super) fn column_target(b: &Response, path: &Path) {
    if b.contains_pointer()
        || b.ctx.pointer_hover_pos().is_some_and(|p| {
            b.interact_rect.contains(p)
                && b.ctx
                    .layer_id_at(p)
                    .is_some_and(|l| l == b.layer_id || l.order == egui::Order::Tooltip)
        })
    {
        mark_target(b, path);
    }
}
fn mark_target(b: &Response, path: &Path) {
    b.ctx
        .data_mut(|d| d.insert_temp(target_key(), path.to_owned()));
    if b.ctx
        .input(|i| i.pointer.is_decidedly_dragging() || !i.raw.hovered_files.is_empty())
    {
        b.ctx
            .layer_painter(b.layer_id)
            .with_clip_rect(b.interact_rect)
            .rect_stroke(
                b.rect,
                5.,
                Stroke::new(1.7_f32, accent()),
                egui::StrokeKind::Inside,
            );
    }
}

#[derive(Clone, Default)]
struct Start {
    origin: egui::Pos2,
    base: std::collections::BTreeSet<usize>,
    toggle: bool,
}
pub(super) struct BoxSelect {
    bounds: Rect,
    toggle: bool,
}
impl BoxSelect {
    pub(super) fn begin(ui: &Ui, t: &mut Tab, id: usize, viewport: Rect) -> Option<Self> {
        let area = viewport.intersect(ui.clip_rect());
        let key = ui
            .id()
            .with(("select-box", id, t.revision, t.layout, &t.query));
        let b = ui.interact(area, key, Sense::click_and_drag());
        if b.clicked() && !ui.input(|i| i.modifiers.ctrl || i.modifiers.shift) {
            t.selected.clear();
            t.anchor = None;
        }
        if b.drag_started_by(egui::PointerButton::Primary) {
            let origin = ui.input(|i| i.pointer.press_origin())?;
            let mods = ui.input(|i| i.modifiers);
            let base = if mods.ctrl || mods.shift {
                t.selected.clone()
            } else {
                Default::default()
            };
            ui.data_mut(|d| {
                d.insert_temp(
                    key,
                    Start {
                        origin,
                        base,
                        toggle: mods.ctrl,
                    },
                )
            });
        }
        if !b.dragged_by(egui::PointerButton::Primary)
            && !b.drag_stopped_by(egui::PointerButton::Primary)
        {
            return None;
        }
        let end = b.interact_pointer_pos()?;
        let start = ui.data_mut(|d| {
            if b.drag_stopped() {
                d.remove_temp::<Start>(key)
            } else {
                d.get_temp::<Start>(key)
            }
        })?;
        t.selected = start.base;
        t.anchor = None;
        let bounds = Rect::from_two_pos(start.origin, end).intersect(area);
        Some(Self {
            bounds,
            toggle: start.toggle,
        })
    }
    pub(super) fn hit(&self, t: &mut Tab, r: Rect, pos: usize) {
        if self.bounds.intersects(r) {
            let i = t.visible[pos];
            if !t.selected.insert(i) && self.toggle {
                t.selected.remove(&i);
            }
            t.anchor = Some(pos);
        }
    }
    pub(super) fn paint(self, ui: &Ui, count: usize) {
        ui.painter()
            .rect_filled(self.bounds, 3., accent().gamma_multiply(0.27));
        ui.painter().rect_stroke(
            self.bounds,
            3.,
            Stroke::new(1.6_f32, accent()),
            egui::StrokeKind::Inside,
        );
        if !ui.input(|i| i.pointer.primary_down()) {
            return;
        }
        if let Some(mouse) = ui.ctx().pointer_hover_pos() {
            let rect = Rect::from_min_size(mouse + vec2(12., 14.), vec2(112., 27.));
            let rect = Rect::from_min_size(
                rect.min
                    .min(ui.ctx().screen_rect().max - rect.size() - vec2(4., 4.)),
                rect.size(),
            );
            let painter = ui.painter().with_clip_rect(ui.ctx().screen_rect());
            painter.rect_filled(rect, 7., horizon::chrome(248));
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                format!("{count} selected"),
                FontId::proportional(14.),
                ink(),
            );
        }
    }
}
pub(super) fn card(
    ctx: &Context,
    paths: &[PathBuf],
    dest: Option<&Path>,
    mode: Option<Mode>,
    can_move: bool,
) {
    let Some(pos) = ctx.pointer_hover_pos() else {
        return;
    };
    let Some(path) = paths.first() else { return };
    let title = if paths.len() == 1 {
        label(path)
    } else {
        format!("{} items", paths.len())
    };
    let verb = mode.map_or("Choose action", |m| transfer_name(&m));
    let line = dest.map_or_else(
        || "Drop onto a folder".to_string(),
        |d| format!("{verb} to {}", label(d)),
    );
    let width = ctx.screen_rect().width().min(300.);
    let mut at = pos + vec2(16., 20.);
    if at.x + width > ctx.screen_rect().right() {
        at.x = pos.x - width - 16.;
    }
    if at.y + 96. > ctx.screen_rect().bottom() {
        at.y = pos.y - 108.;
    }
    egui::Area::new("drag-count".into())
        .interactable(false)
        .order(egui::Order::Tooltip)
        .fixed_pos(at)
        .show(ctx, |ui| {
            Frame::popup(ui.style())
                .fill(horizon::chrome(248))
                .stroke(Stroke::new(1_f32, frost(46)))
                .corner_radius(10)
                .inner_margin(10)
                .show(ui, |ui| {
                    ui.set_width(width - 20.);
                    for (icon, text, size, tint) in [
                        ("\u{e8a5}", title, 15., ink()),
                        (
                            if mode == Some(Mode::Move) {
                                "\u{e8c6}"
                            } else {
                                "\u{e8c8}"
                            },
                            line,
                            14.,
                            accent(),
                        ),
                    ] {
                        let (r, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 21.), Sense::hover());
                        symbol(ui, r.left_center() + vec2(9., 0.), icon, 15., tint);
                        layouts::caption(
                            ui,
                            Rect::from_min_max(r.min + vec2(26., 0.), r.max),
                            &text,
                            false,
                            size,
                            tint,
                        );
                    }
                    ui.label(
                        RichText::new(if can_move {
                            "Ctrl copy  ·  Shift move  ·  Alt choose"
                        } else {
                            "Copy only"
                        })
                        .size(13.)
                        .color(muted()),
                    );
                });
        });
}

pub(super) fn offset(ui: &Ui, r: Rect, current: f32, horizontal: bool, internal: bool) -> f32 {
    if !internal && ui.input(|i| i.raw.hovered_files.is_empty()) {
        return current;
    }
    let Some(p) = ui.ctx().pointer_hover_pos().filter(|p| r.contains(*p)) else {
        return current;
    };
    let (a, b) = if horizontal {
        (p.x - r.left(), r.right() - p.x)
    } else {
        (p.y - r.top(), r.bottom() - p.y)
    };
    let speed = ((32. - b).max(0.) - (32. - a).max(0.)) * 24.;
    if speed == 0. {
        return current;
    }
    ui.ctx().request_repaint();
    (current + speed * ui.input(|i| i.stable_dt.min(0.05))).max(0.)
}
