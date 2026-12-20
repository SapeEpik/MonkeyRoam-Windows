// SPDX-License-Identifier: MPL-2.0
use super::*;
const GAP: f32 = 10.;
const MIN_PANE: f32 = 212.;
const MIN_SIDE: f32 = 197.;
const MIN_PREVIEW: f32 = 190.;

// Keep preferences in logical points. A temporary window or DPI constraint must
// never overwrite the requested width on a larger monitor.
impl App {
    pub(crate) fn preview_visible(&self) -> bool {
        self.preview
            && (self.devices.active()
                || self.preview_home
                || self.panes.len() > 1
                || !self.tabs[self.panes[self.active]].home())
    }
}
pub(super) fn widths(width: f32, app: &App) -> (f32, f32) {
    let prefs = &app.personal;
    let center = 12.
        + if app.panes.len() > 1 {
            2. * MIN_PANE + GAP
        } else {
            320.
        };
    let side_limit = width
        - center
        - if app.preview_visible() {
            MIN_PREVIEW
        } else {
            0.
        };
    let side = if prefs.sidebar_hidden {
        0.
    } else {
        let default = if width > 1100. { 236. } else { MIN_SIDE };
        constrained(prefs.sidebar_width, default, MIN_SIDE, side_limit.min(420.))
    };
    let preview = if app.preview_visible() {
        constrained(
            prefs.preview_width,
            260.,
            MIN_PREVIEW,
            (width - side - center).min(520.),
        )
    } else {
        0.
    };
    (side, preview)
}

fn constrained(value: f32, default: f32, min: f32, max: f32) -> f32 {
    (if value > 0. { value } else { default }).clamp(min, max.max(min))
}

fn grip(ui: &Ui, id: &str, rect: Rect) -> Response {
    let response = ui
        .interact(rect, ui.id().with(id), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
        .on_hover_text("Drag to resize · Double-click to reset");
    let hot = response.hovered() || response.dragged();
    let mid = rect.center();
    ui.painter().vline(
        mid.x,
        mid.y - 22. ..=mid.y + 22.,
        Stroke::new(2_f32, if hot { accent() } else { frost(74) }),
    );
    response
}

pub(super) fn edge(ui: &Ui, side: bool, width: &mut f32, actual: f32) {
    let r = ui.clip_rect();
    let x = if side { r.right() - 3. } else { r.left() + 3. };
    let handle = Rect::from_center_size(pos2(x, r.center().y), vec2(6., r.height()));
    let response = grip(
        ui,
        if side {
            "side-resize"
        } else {
            "preview-resize"
        },
        handle,
    );
    if response.double_clicked() {
        *width = 0.;
    } else if response.dragged() {
        let dx = response.drag_delta().x;
        *width = if side {
            (actual + dx).clamp(MIN_SIDE, 420.)
        } else {
            (actual - dx).clamp(MIN_PREVIEW, 520.)
        };
    } else {
        return;
    }
    ui.ctx().request_repaint();
}

pub(super) fn columns(ui: &mut Ui, count: usize, ratio: &mut f32) -> Vec<Ui> {
    let area = ui.available_rect_before_wrap();
    let mut bounds = vec![area];
    if count == 2 {
        let space = (area.width() - GAP).max(1.);
        let min = (MIN_PANE / space).clamp(0.15, 0.5);
        let current = ratio.clamp(min, 1. - min);
        let x = area.left() + space * current;
        let handle = Rect::from_min_max(pos2(x, area.top()), pos2(x + GAP, area.bottom()));
        let response = grip(ui, "split-resize", handle);
        let next = if response.double_clicked() {
            Some(0.5)
        } else if response.dragged() {
            Some((current + response.drag_delta().x / space).clamp(min, 1. - min))
        } else {
            None
        };
        if let Some(value) = next {
            *ratio = value;
            ui.ctx().request_repaint();
        }
        bounds[0].max.x = x;
        bounds.push(Rect::from_min_max(pos2(x + GAP, area.top()), area.max));
    }
    bounds
        .into_iter()
        .map(|rect| {
            let mut pane = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::top_down_justified(egui::Align::LEFT)),
            );
            pane.set_width(rect.width());
            pane.set_clip_rect(rect.intersect(ui.clip_rect()));
            pane
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_three_grips_follow_the_pointer() {
        let ctx = Context::default();
        theme(&ctx);
        let mut app = App::start(&ctx, vec![HOME.into()], true);
        app.act(Action::Split, &ctx);
        app.preview = true;
        app.personal.split = 0.5;
        let draw = |app: &mut App, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1500., 900.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.draw(ctx),
            )
        };
        draw(&mut app, vec![]);
        for (index, dx) in [(0, 40.), (2, -40.), (1, 80.)] {
            let frame = draw(&mut app, vec![]);
            let mut grips = frame
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::LineSegment { points: [a, b], .. }
                        if a.x == b.x && ((b.y - a.y).abs() - 44.).abs() < 1. =>
                    {
                        Some(a.lerp(*b, 0.5))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            grips.sort_by(|a, b| a.x.total_cmp(&b.x));
            assert_eq!(grips.len(), 3, "{grips:?}");
            let from = grips[index];
            let to = from + vec2(dx, 0.);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            draw(
                &mut app,
                vec![egui::Event::PointerMoved(from), button(from, true)],
            );
            draw(&mut app, vec![egui::Event::PointerMoved(to)]);
            draw(&mut app, vec![button(to, false)]);
        }
        assert!(app.personal.sidebar_width > 236.);
        assert!(app.personal.preview_width > 260.);
        assert!(app.personal.split > 0.55);
    }
    #[test]
    fn narrow_split_protects_both_panes_and_keeps_saved_preferences() {
        let ctx = Context::default();
        let mut app = App::start(&ctx, vec![HOME.into()], true);
        app.act(Action::Split, &ctx);
        app.preview = true;
        app.personal.sidebar_width = 420.;
        app.personal.preview_width = 520.;
        for width in [850., 1100., 1440., 1700.] {
            let (s, p) = widths(width, &app);
            assert!(s >= MIN_SIDE && p >= MIN_PREVIEW);
            assert!(width - s - p - 12. - GAP >= MIN_PANE * 2.);
        }
        assert_eq!(widths(1700., &app), (420., 520.));
        app.personal.sidebar_hidden = true;
        assert_eq!(widths(1700., &app), (0., 520.));
    }
}
