// SPDX-License-Identifier: MPL-2.0
//! Shared selection, keyboard focus and layout for Appearance previews.
use super::*;

const CONTRAST: u8 = 4;
const NAMES: [&str; 5] = [
    "Classic",
    "Midnight",
    "Soft dark",
    "Deep navy",
    "High contrast",
];

pub(super) fn cards(ui: &mut Ui, settings: &mut Settings, graphite: bool) -> bool {
    let current = if settings.contrast {
        CONTRAST
    } else {
        settings.dark
    };
    let Some(mode) = choices(ui, &NAMES, current, 108., 62., |ui, r, mode| {
        preview(ui, r, mode, settings, graphite)
    }) else {
        return false;
    };
    settings.contrast = mode == CONTRAST;
    if !settings.contrast {
        settings.dark = mode;
    }
    true
}

pub(super) fn tints(ui: &mut Ui, s: &mut Settings, graphite: &mut bool) -> bool {
    let current = if s.tint == 0 {
        u8::from(*graphite)
    } else {
        s.tint + 1
    };
    let names = ["Blue glass", "Graphite", "Lagoon", "Plum", "Accent"];
    let Some(mode) = choices(ui, &names, current, 78., 49., |ui, r, i| {
        let p = ui.painter();
        let [red, green, blue] = s.effective_accent().unwrap_or(view::default_accent(i != 0));
        let custom = C::from_rgb(red, green, blue);
        let (base, light) = match i {
            0 => (C::from_rgb(10, 21, 42), C::from_rgb(78, 159, 235)),
            1 => (C::from_rgb(19, 19, 29), C::from_rgb(151, 157, 176)),
            2 => (
                view::horizon::tint_color(1, 0., custom),
                C::from_rgb(50, 203, 186),
            ),
            3 => (
                view::horizon::tint_color(2, 0., custom),
                C::from_rgb(192, 111, 232),
            ),
            _ => (view::horizon::tint_color(3, 0.18, custom), custom),
        };
        p.rect_filled(r, 6., base);
        let top = r.height() * 0.30;
        let rail = r.width() * 0.23;
        p.rect_filled(
            Rect::from_min_max(r.min + vec2(rail, top), r.max),
            3.,
            base.lerp_to_gamma(light, 0.38),
        );
        p.rect_filled(
            Rect::from_center_size(
                r.center_top() + vec2(0., top * 0.5),
                vec2(r.width() * 0.38, top * 0.42),
            ),
            3.,
            C::from_white_alpha(48),
        );
        for n in 0..3 {
            let x = r.left() + rail * 0.5;
            let y = r.top() + top + (n as f32 + 0.5) * (r.height() - top) / 3.;
            p.rect_filled(
                Rect::from_center_size(egui::pos2(x, y), vec2(rail * 0.55, top * 0.26)),
                2.,
                if n == 0 {
                    light
                } else {
                    C::from_white_alpha(76)
                },
            );
        }
    }) else {
        return false;
    };
    *graphite = mode != 0;
    s.tint = mode.saturating_sub(1);
    true
}

pub(super) fn scenes(ui: &mut Ui, s: &mut Settings, graphite: bool) -> &'static str {
    let names = ["Horizon", "MonkeyHome", "Ember", "Aurora", "Plain"];
    let ids = [HORIZON_SCENE, MONKEY_SCENE, 1, 2, 3];
    let current = ids.iter().position(|&id| id == s.scene).unwrap_or(0) as u8;
    if let Some(index) = choices(ui, &names, current, 104., 54., |ui, r, i| {
        scene_art(ui, r, ids[i as usize], s.tint, s.dark, graphite);
    }) {
        s.scene = ids[index as usize];
        return names[index as usize];
    }
    names[current as usize]
}

fn scene_art(ui: &Ui, r: Rect, scene: u8, tint: u8, dark: u8, graphite: bool) {
    match scene {
        HORIZON_SCENE | MONKEY_SCENE => {
            let monkey = scene == MONKEY_SCENE;
            let tex = view::horizon::card_texture(ui.ctx(), monkey);
            egui::Image::new(&tex).corner_radius(6).paint_at(ui, r);
        }
        1 | 2 => view::horizon::paint_gradient(ui.painter(), r, scene, 1.),
        _ => {
            let color = match tint {
                0 if dark == MONKEY_HOME => C::from_rgb(8, 15, 29),
                0 if graphite => C::from_rgb(14, 14, 24),
                0 => C::from_rgb(13, 27, 51),
                tint => view::horizon::tint_color(tint, 0.19, view::accent()),
            };
            ui.painter().rect_filled(r, 6., color);
        }
    }
}

fn choices(
    ui: &mut Ui,
    names: &[&str],
    current: u8,
    max_height: f32,
    small_height: f32,
    paint: impl Fn(&Ui, Rect, u8),
) -> Option<u8> {
    let compact = ui.ctx().screen_rect().height() < 700.;
    let gap = if compact { 6. } else { 10. };
    let width =
        ((ui.available_width() - gap * (names.len() - 1) as f32) / names.len() as f32).floor();
    let height = if compact {
        small_height
    } else {
        (width * 0.42 + 30.).clamp(72., max_height)
    };
    let mut changed = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (index, title) in names.iter().copied().enumerate() {
            let mode = index as u8;
            let selected = current == mode;
            let (r, response) = ui.allocate_exact_size(vec2(width, height), egui::Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, title)
            });
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() && !selected {
                changed = Some(mode);
            }
            let p = ui.painter();
            let focus = response.has_focus() || response.hovered();
            let accent = view::accent();
            let edge = if focus {
                view::ink()
            } else if selected {
                accent
            } else {
                ui.visuals().widgets.noninteractive.bg_stroke.color
            };
            let caption = if compact { 22. } else { 28. };
            p.rect_filled(r, 10., view::horizon::chrome(205));
            let art = Rect::from_min_max(r.min + vec2(3., 3.), r.max - vec2(3., caption));
            paint(ui, art, mode);
            p.rect_stroke(
                r,
                10.,
                egui::Stroke::new(if selected { 2_f32 } else { 1. }, edge),
                egui::StrokeKind::Inside,
            );
            let font = egui::FontId::proportional(if width < 130. { 12. } else { 14. });
            p.text(
                r.center_bottom() - vec2(0., caption * 0.5),
                egui::Align2::CENTER_CENTER,
                title,
                font,
                view::ink(),
            );
            if selected {
                let center = art.left_top() + vec2(11., 11.);
                p.circle_filled(center, 8., C::from_rgb(10, 21, 38));
                p.circle_stroke(center, 8., (1., view::ink()));
                p.add(egui::Shape::line(
                    vec![
                        center + vec2(-4., 0.),
                        center + vec2(-1., 3.),
                        center + vec2(4., -3.),
                    ],
                    (1.7, C::WHITE),
                ));
            }
        }
    });
    changed
}

fn preview(ui: &Ui, r: Rect, mode: u8, s: &Settings, graphite: bool) {
    let p = ui.painter();
    let (pane, accent, shade) = match mode {
        1 => (C::from_rgb(4, 7, 16), C::from_rgb(154, 205, 255), 134),
        2 => (C::from_rgb(61, 64, 78), C::from_rgb(199, 216, 239), 35),
        MONKEY_HOME => (C::from_rgb(13, 25, 48), C::from_rgb(106, 231, 205), 0),
        CONTRAST => (C::BLACK, C::YELLOW, 255),
        _ => (C::from_rgb(22, 33, 54), C::from_rgb(129, 209, 245), 10),
    };
    let corners = egui::CornerRadius {
        nw: 7,
        ne: 7,
        sw: 2,
        se: 2,
    };
    if mode != CONTRAST {
        scene_art(ui, r, s.scene, s.tint, mode, graphite);
    }
    p.rect_filled(r, corners, C::from_black_alpha(shade));
    let at = |x, y| r.min + vec2(r.width() * x, r.height() * y);
    let block = |x, y, w, h| Rect::from_min_max(at(x, y), at(x + w, y + h));
    let window = block(0.055, 0.14, 0.55, 0.76);
    p.rect_filled(
        window,
        4.,
        pane.gamma_multiply(if mode == CONTRAST { 1. } else { 0.91 }),
    );
    p.rect_stroke(
        window,
        4.,
        (
            1.,
            if mode == CONTRAST {
                C::WHITE
            } else {
                C::from_white_alpha(60)
            },
        ),
        egui::StrokeKind::Inside,
    );
    p.rect_filled(block(0.09, 0.22, 0.14, 0.065), 2., accent);
    p.hline(
        window.x_range(),
        at(0., 0.35).y,
        (1., C::from_white_alpha(56)),
    );
    for (i, len) in [0.23, 0.30, 0.17].into_iter().enumerate() {
        let y = 0.43 + i as f32 * 0.17;
        if i == 1 {
            p.rect_filled(
                block(0.075, y - 0.035, 0.51, 0.15),
                2.,
                accent.gamma_multiply(0.32),
            );
        }
        p.rect_filled(
            block(0.10, y, 0.045, 0.08),
            1.,
            if i == 1 {
                accent
            } else {
                C::from_rgb(255, 209, 107)
            },
        );
        p.rect_filled(
            block(0.175, y + 0.02, len, 0.04),
            1.,
            C::from_white_alpha(205),
        );
    }
}
