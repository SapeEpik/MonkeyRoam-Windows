// SPDX-License-Identifier: MPL-2.0
//! A single row of folder controls. The view and sort menus stay available
//! even when the preview leaves very little room for a split pane.
use super::*;

const VIEWS: [&str; 5] = ["Details", "List", "Grid", "Columns", "Masonry"];
const SORT: [&str; 7] = [
    "Name",
    "Size",
    "Modified",
    "Type",
    "Duration",
    "Resolution (MP)",
    "Dimensions",
];

fn layout_icon(ui: &Ui, at: egui::Pos2, index: usize, tint: C) {
    let paint = ui.painter();
    let pen = Stroke::new(1.5_f32, tint);
    let line = |x: f32, y: f32, r: f32, b: f32| {
        paint.line_segment([at + vec2(x, y), at + vec2(r, b)], pen);
    };
    let block = |x: f32, y: f32, w: f32, h: f32| {
        paint.rect_stroke(
            Rect::from_min_size(at + vec2(x, y), vec2(w, h)),
            1.6,
            pen,
            egui::StrokeKind::Inside,
        );
    };
    match index {
        0 | 1 => {
            for y in [-5., 0., 5.] {
                line(-7., y, -6., y);
                if index == 0 {
                    line(-3., y, 7., y);
                } else {
                    line(-3., y, 1., y);
                    line(4., y, 7., y);
                }
            }
        }
        2 => {
            for x in [-8., 1.] {
                for y in [-8., 1.] {
                    block(x, y, 7., 7.);
                }
            }
        }
        3 => {
            block(-8., -7.5, 16., 15.);
            line(-2.5, -7., -2.5, 7.);
            line(2.5, -7., 2.5, 7.);
        }
        _ => {
            block(-8., -8., 7., 10.);
            block(1., -8., 7., 5.);
            block(-8., 4., 7., 4.);
            block(1., -1., 7., 9.);
        }
    }
}

fn button(ui: &Ui, r: Rect, name: &str, on: bool) -> Response {
    let response = ui.interact(r, ui.id().with(("folder-bar", name)), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    if on || response.hovered() || response.has_focus() {
        let fill = if on {
            color(C::from_rgb(44, 81, 118), C::from_rgb(37, 39, 42))
        } else {
            frost(24)
        };
        ui.painter().rect_filled(r.shrink(1.), 6., fill);
        if on || response.has_focus() {
            ui.painter().rect_stroke(
                r.shrink(1.),
                6.,
                Stroke::new(
                    1_f32,
                    if response.has_focus() {
                        accent()
                    } else {
                        frost(45)
                    },
                ),
                egui::StrokeKind::Inside,
            );
        }
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(name)
}

fn menu(ui: &Ui, response: &Response, contents: impl FnOnce(&mut Ui)) {
    let id = response.id.with("menu");
    if response.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    egui::popup::popup_below_widget(
        ui,
        id,
        response,
        egui::popup::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(166.);
            contents(ui);
        },
    );
}

fn close(ui: &Ui) {
    ui.memory_mut(|m| m.close_popup());
}

pub(super) fn bar(ui: &mut Ui, t: &mut Tab, preview: bool, split: bool) -> Option<Action> {
    controls(ui, t, preview, split, false)
}
pub(super) fn controls(
    ui: &mut Ui,
    t: &mut Tab,
    preview: bool,
    split: bool,
    portable: bool,
) -> Option<Action> {
    let w = ui
        .available_width()
        .clamp(1., if portable { 252. } else { 534. });
    let (area, _) = ui.allocate_exact_size(vec2(w, 34.), Sense::hover());
    let labels = w >= 534.;
    let all_views = w >= if portable { 252. } else { 412. };
    let small = w < 220.;
    let mut action = None;
    let mut x = area.left();
    let mut take = |width: f32| {
        let r = Rect::from_min_size(pos2(x, area.top()), vec2(width, 34.));
        x += width;
        r
    };
    if !small && !portable {
        for (g, title, width, op) in [
            ("\u{e77f}", "Paste", 79., Action::Paste),
            ("\u{e8f4}", "New folder", 115., Action::Folder),
        ] {
            let r = take(if labels { width } else { 36. });
            let b = button(ui, r, title, false);
            let point = if labels {
                r.left_center() + vec2(16., 0.)
            } else {
                r.center()
            };
            symbol(ui, point, g, 16., if b.hovered() { ink() } else { muted() });
            if labels {
                ui.painter().text(
                    r.left_center() + vec2(32., 0.),
                    Align2::LEFT_CENTER,
                    title,
                    FontId::proportional(14.),
                    ink(),
                );
            }
            if b.clicked() {
                action = Some(op);
            }
        }
        if all_views {
            let gap = take(13.);
            ui.painter().vline(
                gap.center().x,
                gap.top() + 7. ..=gap.bottom() - 7.,
                Stroke::new(1_f32, frost(55)),
            );
        }
    }
    let sort = take(if small { w / 3. } else { 46. });
    let sort_menu = button(ui, sort, "Sort by", false);
    symbol(ui, sort.center() - vec2(6., 0.), "\u{e8cb}", 15., muted());
    symbol(
        ui,
        sort.center() + vec2(10., 0.),
        if t.reverse { "\u{e70d}" } else { "\u{e70e}" },
        9.,
        muted(),
    );
    menu(ui, &sort_menu, |ui| {
        let old = (t.sort, t.reverse);
        for (i, key) in SORT.iter().enumerate() {
            if ui.selectable_value(&mut t.sort, i, *key).clicked() {
                close(ui);
            }
        }
        ui.separator();
        for (reverse, name) in [(false, "Ascending"), (true, "Descending")] {
            if ui.selectable_value(&mut t.reverse, reverse, name).clicked() {
                close(ui);
            }
        }
        if old != (t.sort, t.reverse) {
            t.order();
        }
    });
    let view = if all_views {
        let strip = take(206.);
        ui.painter().rect_filled(
            strip,
            9.,
            color(C::from_black_alpha(48), C::from_rgb(17, 18, 20)),
        );
        for (i, title) in VIEWS.iter().enumerate() {
            let r = Rect::from_min_size(strip.min + vec2(36. * i as f32, 0.), vec2(36., 34.));
            let b = button(ui, r, title, i == t.layout);
            layout_icon(
                ui,
                r.center(),
                i,
                if i == t.layout || b.hovered() {
                    ink()
                } else {
                    muted()
                },
            );
            if b.clicked() {
                t.layout = i;
            }
        }
        Rect::from_min_size(strip.min + vec2(180., 0.), vec2(26., 34.))
    } else {
        take(if small { w / 3. } else { 30. })
    };
    let views = button(ui, view, "View options", false);
    if all_views {
        symbol(ui, view.center(), "\u{e70d}", 10., muted());
    } else {
        layout_icon(ui, view.center(), t.layout, ink());
    }
    menu(ui, &views, |ui| {
        for (i, title) in VIEWS.iter().enumerate() {
            if ui.selectable_value(&mut t.layout, i, *title).clicked() {
                close(ui);
            }
        }
        ui.separator();
        ui.label("Tile size");
        ui.add(
            egui::Slider::new(&mut t.tile_size, 80. ..=180.)
                .step_by(5.)
                .suffix(" px"),
        );
    });
    if portable {
        return None;
    }
    let toggles = [
        ("\u{e8a1}", "Preview", preview, Action::Preview),
        ("\u{e89f}", "Split view", split, Action::Split),
    ];
    if small {
        let r = take(w / 3.);
        let overflow = button(ui, r, "More folder actions", false);
        symbol(ui, r.center(), "\u{e712}", 16., muted());
        menu(ui, &overflow, |ui| {
            for (name, op) in [("Paste", Action::Paste), ("New folder", Action::Folder)] {
                if ui.button(name).clicked() {
                    action = Some(op);
                    close(ui);
                }
            }
            ui.separator();
            for (_, name, active, op) in toggles {
                if ui.selectable_label(active, name).clicked() {
                    action = Some(op);
                    close(ui);
                }
            }
        });
    } else {
        for (g, name, active, op) in toggles {
            let r = take(36.);
            let b = button(ui, r, name, active);
            symbol(
                ui,
                r.center(),
                g,
                16.,
                if active || b.hovered() {
                    ink()
                } else {
                    muted()
                },
            );
            if b.clicked() {
                action = Some(op);
            }
        }
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Bar {
        ctx: Context,
        tab: Tab,
        width: f32,
    }

    impl Bar {
        fn new(width: f32) -> Self {
            let ctx = Context::default();
            theme(&ctx);
            let mut b = Self {
                ctx,
                tab: Tab::new(r"C:\Studio".into()),
                width,
            };
            b.frame(vec![]);
            b
        }
        fn frame(&mut self, events: Vec<Event>) -> (Option<Action>, egui::FullOutput) {
            let mut action = None;
            let input = egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(850., 530.))),
                ..Default::default()
            };
            let output = self.ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| {
                        let row = ui.allocate_ui_with_layout(
                            vec2(self.width, 34.),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| bar(ui, &mut self.tab, false, false),
                        );
                        action = row.inner;
                        assert!(row.response.rect.width() <= self.width + 1.);
                    });
            });
            (action, output)
        }
        fn click(&mut self, p: egui::Pos2) -> Option<Action> {
            let press = |pressed| {
                vec![
                    Event::PointerMoved(p),
                    Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]
            };
            self.frame(press(true));
            self.frame(press(false)).0
        }
        fn choose(&mut self, name: &str) -> Option<Action> {
            self.frame(vec![]);
            let out = self.frame(vec![]).1;
            let pos = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == name => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing menu entry {name}"));
            self.click(pos)
        }
    }

    #[test]
    fn full_toolbar_routes_all_buttons() {
        let mut b = Bar::new(534.);
        assert!(matches!(b.click(pos2(35., 17.)), Some(Action::Paste)));
        assert!(matches!(b.click(pos2(122., 17.)), Some(Action::Folder)));
        for i in [1, 2, 3, 4, 0] {
            b.click(pos2(271. + 36. * i as f32, 17.));
            assert_eq!(b.tab.layout, i);
        }
        assert!(matches!(b.click(pos2(477., 17.)), Some(Action::Preview)));
        assert!(matches!(b.click(pos2(513., 17.)), Some(Action::Split)));
    }

    #[test]
    fn narrow_toolbar_preserves_actions_and_sort() {
        for w in [120., 219., 220., 411., 412., 533., 534., 750.] {
            Bar::new(w);
        }
        let mut b = Bar::new(120.);
        b.click(pos2(20., 17.));
        b.choose("Size");
        assert_eq!(b.tab.sort, 1);
        b.click(pos2(20., 17.));
        b.choose("Descending");
        assert!(b.tab.reverse);
        b.click(pos2(60., 17.));
        b.choose("Masonry");
        assert_eq!(b.tab.layout, 4);
        b.click(pos2(100., 17.));
        assert!(matches!(b.choose("New folder"), Some(Action::Folder)));
    }
}
