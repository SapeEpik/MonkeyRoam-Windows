// SPDX-License-Identifier: MPL-2.0
#[path = "explorer.rs"]
pub(crate) mod explorer;
#[path = "floating.rs"]
pub(crate) mod floating;
#[path = "sidebar.rs"]
mod sidebar;
use super::*;
#[path = "drive_tree.rs"]
pub(crate) mod drive_tree;
#[path = "folder_bar.rs"]
mod folder_bar;
#[path = "horizon.rs"]
pub(crate) mod horizon;
#[path = "layouts.rs"]
mod layouts;
#[path = "locations.rs"]
pub(crate) mod locations;
#[path = "pane_sizes.rs"]
mod pane_sizes;
#[path = "pointer.rs"]
mod pointer;
#[path = "titlebar.rs"]
pub(super) mod titlebar;
use egui::{
    pos2, vec2, Align2, Color32 as C, FontId, Frame, Rect, Response, RichText, Sense, Stroke, Ui,
};
use std::sync::atomic::Ordering::Relaxed;
pub(crate) use titlebar::orbit_icon;
#[path = "palette.rs"]
mod palette;
pub(super) use palette::configure;
pub(crate) fn monkey_home() -> bool {
    palette::current().monkey_home()
}
fn charcoal() -> bool {
    palette::current().graphite
}
pub(super) fn color(glass: C, graphite: C) -> C {
    if charcoal() {
        graphite
    } else {
        glass
    }
}
pub(super) fn ink() -> C {
    if palette::current().contrast {
        return C::WHITE;
    }
    color(C::from_rgb(236, 245, 255), C::from_rgb(214, 217, 225))
}
pub(super) fn muted() -> C {
    if palette::current().contrast {
        return C::from_gray(230);
    }
    color(C::from_rgb(170, 196, 226), C::from_rgb(163, 166, 175))
}
pub(super) fn accent() -> C {
    if palette::current().contrast {
        return C::from_rgb(255, 235, 88);
    }
    if let Some([r, g, b]) = palette::current().accent {
        return C::from_rgb(r, g, b);
    }
    let [r, g, b] = default_accent(palette::current().graphite);
    C::from_rgb(r, g, b)
}
pub(super) fn default_accent(graphite: bool) -> [u8; 3] {
    if graphite {
        [255, 170, 121]
    } else {
        [137, 206, 255]
    }
}
const FIELD: C = C::from_rgb(33, 34, 36);
const SELECTED: C = C::from_rgb(38, 39, 41);
const FILE_AREA: C = C::from_rgb(24, 25, 27);
const MUSIC: C = C::from_rgb(79, 222, 204);
const VIDEO: C = C::from_rgb(249, 125, 179);
fn frost(a: u8) -> C {
    if palette::current().contrast {
        // Low-opacity tints also back white tab titles and close glyphs.
        return if a <= 40 {
            C::from_gray(46)
        } else {
            C::from_gray(180)
        };
    }
    let a = (a as f32 * (0.4 + 0.6 * palette::current().strength())) as u8;
    color(
        C::from_rgba_unmultiplied(182, 222, 255, a),
        C::from_rgba_unmultiplied(230, 225, 255, a),
    )
}
pub(super) fn match_caption(ui: &Ui, r: Rect, text: &str, terms: &[String]) {
    layouts::filtered_caption(ui, r, text, false, 15., ink(), terms);
}
pub(super) fn bin_caption(ui: &Ui, r: Rect, text: &str, name: bool) {
    layouts::caption(
        ui,
        r,
        text,
        false,
        if name { 15. } else { 14. },
        if name { ink() } else { muted() },
    );
}
pub(crate) fn panel() -> Frame {
    Frame::new()
        .fill(palette::current().surface(color(C::from_rgb(7, 18, 38), FILE_AREA)))
        .corner_radius(14)
        .inner_margin(16)
        .stroke(Stroke::new(
            1_f32,
            frost(if palette::current().contrast { 80 } else { 27 }),
        ))
}
pub fn theme(ctx: &Context) {
    install_fonts(ctx, 0);
    apply_palette(ctx, false);
}
fn install_fonts(ctx: &Context, font: u8) {
    let mut fonts = egui::FontDefinitions::default();
    let dir = shell::known(&windows::Win32::UI::Shell::FOLDERID_Fonts).or_else(|| {
        std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .map(|path| path.join("Fonts"))
    });
    for (name, file) in [
        (
            "ui",
            ["segoeui.ttf", "arial.ttf", "calibri.ttf", "consola.ttf"][font as usize],
        ),
        ("icons", "segmdl2.ttf"),
    ] {
        if let Some(bytes) = dir.as_ref().and_then(|d| fs::read(d.join(file)).ok()) {
            fonts
                .font_data
                .insert(name.into(), egui::FontData::from_owned(bytes).into());
            if name == "ui" {
                fonts
                    .families
                    .get_mut(&egui::FontFamily::Proportional)
                    .unwrap()
                    .insert(0, name.into());
            } else {
                fonts
                    .families
                    .insert(egui::FontFamily::Name("icons".into()), vec![name.into()]);
            }
        } else if name == "icons" {
            fonts.families.insert(
                egui::FontFamily::Name("icons".into()),
                fonts.families[&egui::FontFamily::Proportional].clone(),
            );
        }
    }
    ctx.set_fonts(fonts);
}
pub fn apply_palette(ctx: &Context, graphite: bool) {
    configure(ctx, graphite, false, 100, 85, None, 0);
}
fn install_style(ctx: &Context, graphite: bool) {
    let mut s = (*ctx.style()).clone();
    s.visuals = egui::Visuals::dark();
    s.visuals.override_text_color = Some(ink());
    s.visuals.panel_fill = C::TRANSPARENT;
    s.visuals.menu_corner_radius = 18.into();
    s.visuals.window_fill = C::from_rgb(17, 33, 54);
    s.visuals.window_stroke = Stroke::new(1_f32, frost(80));
    s.visuals.widgets.noninteractive.bg_fill = C::from_rgb(26, 51, 82);
    s.visuals.widgets.inactive.weak_bg_fill = C::from_rgb(37, 66, 103);
    s.visuals.widgets.hovered.weak_bg_fill = C::from_rgb(47, 93, 141);
    s.visuals.widgets.active.weak_bg_fill = C::from_rgb(36, 82, 133);
    s.visuals.extreme_bg_color = C::from_rgb(18, 34, 56);
    s.visuals.selection.bg_fill = C::from_rgb(36, 96, 145);
    if graphite {
        s.visuals.window_fill = FILE_AREA;
        s.visuals.widgets.noninteractive.bg_fill = FIELD;
        s.visuals.widgets.inactive.weak_bg_fill = SELECTED;
        s.visuals.widgets.hovered.weak_bg_fill = C::from_gray(57);
        s.visuals.widgets.active.weak_bg_fill = C::from_gray(68);
        s.visuals.extreme_bg_color = FIELD;
        s.visuals.selection.bg_fill = C::from_rgb(94, 59, 38);
        s.visuals.selection.stroke = Stroke::new(1_f32, accent());
        s.visuals.hyperlink_color = accent();
    }
    if palette::current().accent.is_some() {
        s.visuals.selection.bg_fill = FIELD.lerp_to_gamma(accent(), 0.45);
        s.visuals.selection.stroke = Stroke::new(1_f32, accent());
        s.visuals.widgets.active.bg_stroke = s.visuals.selection.stroke;
        s.visuals.widgets.active.weak_bg_fill = s.visuals.selection.bg_fill;
        s.visuals.widgets.hovered.bg_stroke = s.visuals.selection.stroke;
    }
    if palette::current().contrast {
        palette::high_contrast(&mut s.visuals);
    }
    if !palette::current().contrast {
        if palette::current().opacity < 100 {
            s.visuals.window_fill = horizon::chrome(248);
        }
        s.visuals.window_corner_radius = 16.into();
        s.visuals.menu_corner_radius = 12.into();
        s.visuals.window_stroke = (1., frost(44)).into();
        s.visuals.extreme_bg_color = horizon::chrome(218);
        s.visuals.widgets.inactive.weak_bg_fill = FIELD.lerp_to_gamma(accent(), 0.055);
        s.visuals.widgets.hovered.weak_bg_fill = FIELD.lerp_to_gamma(accent(), 0.17);
        s.visuals.widgets.active.weak_bg_fill = FIELD.lerp_to_gamma(accent(), 0.29);
        s.visuals.selection.bg_fill = FIELD.lerp_to_gamma(accent(), 0.30);
        for w in [
            &mut s.visuals.widgets.inactive,
            &mut s.visuals.widgets.hovered,
            &mut s.visuals.widgets.active,
            &mut s.visuals.widgets.open,
        ] {
            w.corner_radius = 8.into();
        }
    }
    if palette::current().monkey_home() {
        let navy = C::from_rgb(16, 26, 47);
        s.visuals.window_fill = horizon::chrome(249);
        s.visuals.extreme_bg_color = C::from_rgb(8, 17, 34);
        s.visuals.hyperlink_color = C::from_rgb(150, 212, 255);
        s.visuals.selection.bg_fill = navy.lerp_to_gamma(accent(), 0.24);
        for (widget, mix) in [
            (&mut s.visuals.widgets.inactive, 0.06),
            (&mut s.visuals.widgets.hovered, 0.17),
            (&mut s.visuals.widgets.active, 0.25),
            (&mut s.visuals.widgets.open, 0.20),
        ] {
            widget.bg_fill = navy.lerp_to_gamma(accent(), mix);
            widget.weak_bg_fill = widget.bg_fill;
            widget.bg_stroke = Stroke::new(1_f32, if mix > 0.1 { accent() } else { frost(36) });
        }
    }
    s.spacing.item_spacing = vec2(6., 6.);
    s.spacing.button_padding = vec2(10., 6.);
    s.spacing.interact_size.y = 28.;
    s.text_styles
        .insert(egui::TextStyle::Body, FontId::proportional(15.));
    s.text_styles
        .insert(egui::TextStyle::Button, FontId::proportional(15.));
    ctx.set_style(s);
}
fn document(ui: &Ui, p: egui::Pos2, n: f32, blue: C) {
    let a = |x: f32, y: f32| p + vec2(x * n, y * n);
    let page = [
        a(-0.34, -0.44),
        a(0.09, -0.44),
        a(0.34, -0.19),
        a(0.34, 0.44),
        a(-0.34, 0.44),
    ];
    let pen = Stroke::new((n * 0.069).max(1.2), blue);
    ui.painter().add(egui::Shape::convex_polygon(
        page.to_vec(),
        blue.gamma_multiply(0.18),
        pen,
    ));
    ui.painter().add(egui::Shape::convex_polygon(
        vec![page[1], page[2], a(0.09, -0.19)],
        blue,
        pen,
    ));
    for y in [0., 0.19] {
        ui.painter()
            .line_segment([a(-0.2, y), a(if y == 0. { 0.2 } else { 0.1 }, y)], pen);
    }
}
pub(super) fn symbol(ui: &Ui, p: egui::Pos2, g: &str, n: f32, c: C) {
    if g == "\u{e8a5}" {
        document(ui, p, n, C::from_rgb(125, 179, 255));
        return;
    }
    if g == "\u{e8b7}" && !palette::current().contrast {
        let painter = ui.painter();
        let at = |x: f32, y: f32| p + vec2((x - 0.5) * n, (y - 0.5) * n);
        let area = |x, y, w: f32, h: f32| Rect::from_min_size(at(x, y), vec2(w * n, h * n));
        let radius = (n * 0.075).max(1.);
        let amber = C::from_rgb(227, 139, 31);
        painter.rect_filled(area(0.055, 0.135, 0.365, 0.25), radius, amber);
        painter.add(egui::Shape::convex_polygon(
            vec![
                at(0.35, 0.135),
                at(0.39, 0.135),
                at(0.53, 0.26),
                at(0.35, 0.26),
            ],
            amber,
            Stroke::NONE,
        ));
        painter.rect_filled(area(0.055, 0.235, 0.89, 0.62), radius, amber);
        if n >= 25. {
            painter.rect_filled(
                area(0.13, 0.28, 0.74, 0.30),
                radius * 0.6,
                C::from_rgb(255, 215, 140),
            );
        }
        painter.rect_filled(
            area(0.105, 0.325, 0.79, 0.31),
            radius * 0.6,
            C::from_rgb(255, 246, 212),
        );
        let face = area(0.035, 0.398, 0.93, 0.48);
        painter.rect_filled(
            face.translate(vec2(0., 0.023 * n)),
            radius,
            C::from_black_alpha(70),
        );
        let mut mesh = egui::Mesh::default();
        let center = face.center();
        let top = C::from_rgb(255, 222, 115);
        let bottom = C::from_rgb(249, 171, 44);
        mesh.colored_vertex(center, top.lerp_to_gamma(bottom, 0.5));
        let steps = if n < 25. { 2 } else { 6 };
        for (i, corner) in [
            face.right_top(),
            face.right_bottom(),
            face.left_bottom(),
            face.left_top(),
        ]
        .into_iter()
        .enumerate()
        {
            let origin = corner
                + vec2(
                    (center.x - corner.x).signum(),
                    (center.y - corner.y).signum(),
                ) * radius;
            for j in 0..=steps {
                let angle = (i as f32 - 1. + j as f32 / steps as f32) * std::f32::consts::FRAC_PI_2;
                let v = origin + egui::Vec2::angled(angle) * radius;
                mesh.colored_vertex(
                    v,
                    top.lerp_to_gamma(bottom, ((v.y - face.top()) / face.height()).clamp(0., 1.)),
                );
            }
        }
        let count = mesh.vertices.len() as u32 - 1;
        for i in 1..=count {
            mesh.add_triangle(0, i, i % count + 1)
        }
        painter.add(mesh);
        return;
    }
    ui.painter().text(
        p,
        Align2::CENTER_CENTER,
        g,
        FontId::new(n, egui::FontFamily::Name("icons".into())),
        c,
    );
}
fn home_fill(hot: bool) -> C {
    let look = palette::current();
    if look.contrast {
        return if hot {
            C::from_rgb(12, 58, 98)
        } else {
            C::BLACK
        };
    }
    let mut base = color(C::from_rgb(10, 25, 48), C::from_rgb(23, 23, 37));
    if hot {
        base = base.lerp_to_gamma(accent(), 0.085)
    }
    let fill = look.surface(base);
    let [r, g, b, a] = fill.to_srgba_unmultiplied();
    if look.monkey_home() {
        return C::from_rgba_unmultiplied(r, g, b, a.max(if hot { 223 } else { 216 }));
    }
    C::from_rgba_unmultiplied(
        r.min(36),
        g.min(40),
        b.min(58),
        a.max(if hot { 235 } else { 224 }),
    )
}
fn home_accent() -> C {
    if palette::current().contrast {
        return accent();
    }
    let c = accent();
    if c.r().max(c.g()).max(c.b()) < 150 || c.g() < 160 {
        c.lerp_to_gamma(ink(), 0.78)
    } else {
        horizon::navigation_icon(c)
    }
}
fn home_card(ui: &Ui, r: Rect, hot: bool, stripe: C) {
    let edge = if hot {
        home_accent()
    } else if palette::current().contrast {
        ink()
    } else {
        frost(56)
    };
    ui.painter().rect(
        r,
        if monkey_home() {
            egui::CornerRadius {
                nw: 6,
                sw: 6,
                ne: 17,
                se: 17,
            }
        } else {
            11.into()
        },
        home_fill(hot),
        Stroke::new(if hot { 1.4_f32 } else { 1. }, edge),
        egui::StrokeKind::Inside,
    );
    if palette::current().monkey_home() {
        let p = ui.painter();
        let start = r.left_top() + vec2(2., 7.);
        let h = r.height() - 14.;
        for (y, len, c) in [
            (0., h * 0.58, stripe),
            (0.58 * h + 3., h * 0.42 - 3., home_accent()),
        ] {
            p.rect_filled(
                Rect::from_min_size(start + vec2(0., y), vec2(3., len)),
                1.,
                c,
            );
        }
    }
}
fn glass(ui: &Ui, r: Rect, lit: bool) {
    let painter = ui.painter();
    let look = palette::current();
    if look.contrast {
        painter.rect_filled(
            r,
            6.,
            if lit {
                C::from_rgb(12, 58, 98)
            } else {
                C::BLACK
            },
        );
        painter.rect_stroke(
            r,
            6.,
            Stroke::new(1.5_f32, if lit { accent() } else { C::from_gray(177) }),
            egui::StrokeKind::Inside,
        );
        return;
    }
    let base = if lit {
        FIELD.lerp_to_gamma(accent(), 0.20)
    } else {
        color(C::from_rgb(25, 41, 71), C::from_rgb(37, 36, 51))
    };
    painter.rect_filled(r, 11., look.surface(base));
    painter.rect_stroke(
        r,
        11.,
        (
            1.,
            if lit {
                accent().gamma_multiply(0.65)
            } else {
                frost(31)
            },
        ),
        egui::StrokeKind::Inside,
    );
}
#[test]
fn glass_tiles_have_one_continuous_outline() {
    let ctx = Context::default();
    let tile = Rect::from_min_size(pos2(20., 20.), vec2(64., 57.));
    for graphite in [false, true] {
        for contrast in [false, true] {
            configure(&ctx, graphite, contrast, 100, 85, None, 0);
            for lit in [false, true] {
                for scale in [1., 1.25, 1.5, 1.75, 2.] {
                    let mut input = egui::RawInput::default();
                    input
                        .viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .unwrap()
                        .native_pixels_per_point = Some(scale);
                    let frame = ctx.run(input, |ctx| {
                        egui::CentralPanel::default()
                            .frame(Frame::new())
                            .show(ctx, |ui| glass(ui, tile, lit));
                    });
                    assert!(!frame
                        .shapes
                        .iter()
                        .any(|s| matches!(s.shape, egui::Shape::LineSegment { .. })));
                    let borders=frame.shapes.iter().filter(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.rect==tile && r.stroke.width>0.)).count();
                    assert_eq!(borders, 1);
                }
            }
        }
    }
}
fn cmd(ui: &mut Ui, g: &str, title: &str, width: f32, on: bool) -> Response {
    let (r, response) = ui.allocate_exact_size(vec2(width, 34.), Sense::click());
    if response.hovered() || on {
        glass(ui, r, on)
    }
    let icon_only = title.is_empty() || width < 55.;
    symbol(
        ui,
        if icon_only {
            r.center()
        } else {
            pos2(r.left() + 18., r.center().y)
        },
        g,
        if icon_only { 16. } else { 18. },
        if on {
            if icon_only || palette::current().contrast {
                accent()
            } else {
                accent().lerp_to_gamma(ink(), 0.78)
            }
        } else if charcoal() {
            match g {
                "\u{e7f4}" => C::LIGHT_BLUE,
                "\u{e896}" => C::LIGHT_GREEN,
                "\u{e8a5}" | "\u{e8b7}" => C::GOLD,
                "\u{eb9f}" => C::from_rgb(203, 154, 255),
                "\u{e8d6}" => MUSIC,
                "\u{e714}" => VIDEO,
                "\u{e77b}" => C::from_rgb(145, 164, 255),
                _ => ink(),
            }
        } else {
            ink()
        },
    );
    if !icon_only {
        ui.painter()
            .with_clip_rect(r.intersect(ui.clip_rect()))
            .text(
                pos2(r.left() + 35., r.center().y),
                Align2::LEFT_CENTER,
                title,
                FontId::proportional(14.),
                ink(),
            );
    }
    response
        .on_hover_text(title)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}
fn gradient(ctx: &Context, tint: u8) {
    let r = ctx.screen_rect();
    let look = palette::current();
    let base = match tint {
        0 if look.monkey_home() => C::from_rgb(8, 15, 29),
        1 => C::from_rgb(15, 35, 38),
        2 => C::from_rgb(40, 23, 48),
        3 => FIELD.lerp_to_gamma(accent(), 0.19),
        _ => color(C::from_rgb(13, 27, 51), C::from_rgb(14, 14, 24)),
    };
    if look.contrast || look.glass == 0 {
        ctx.layer_painter(egui::LayerId::background()).rect_filled(
            r,
            0.,
            if look.contrast { C::BLACK } else { base },
        );
        return;
    }
    let mut mesh = egui::Mesh::default();
    for (p, c) in [
        (r.left_top(), [30, 81, 133]),
        (r.right_top(), [25, 46, 87]),
        (r.right_bottom(), [44, 34, 94]),
        (r.left_bottom(), [18, 38, 69]),
        (r.center(), [17, 59, 86]),
    ] {
        let gradient_color = C::from_rgb(c[0], c[1], c[2]);
        let intensity = if look.monkey_home() {
            0.40
        } else if charcoal() || tint != 0 {
            0.13
        } else {
            1.
        };
        mesh.colored_vertex(
            p,
            look.veil(base.lerp_to_gamma(gradient_color, look.strength() * intensity)),
        );
    }
    for i in 0..4 {
        mesh.add_triangle(i, (i + 1) % 4, 4);
    }
    ctx.layer_painter(egui::LayerId::background()).add(mesh);
}
fn fit_label(name: &str, suffix: &str, width: f32, measure: impl Fn(String) -> f32) -> String {
    let mut short = name;
    loop {
        let text = if short == name {
            format!("{name}{suffix}")
        } else {
            format!("{short}…{suffix}")
        };
        if measure(text.clone()) <= width {
            return text;
        }
        let Some((i, _)) = short.char_indices().next_back() else {
            return suffix.trim().into();
        };
        short = &short[..i];
    }
}
#[test]
fn drive_letter_survives_narrow_sidebars() {
    let width = |s: String| s.chars().count() as f32;
    assert_eq!(fit_label("Studio", " (D:)", 12., width), "Studio (D:)");
    assert_eq!(fit_label("Δ資料Studio", " (Z:)", 8., width), "Δ資… (Z:)");
}
fn sidebar_heading(ui: &mut Ui, icon: &str, title: &str, hint: &str) -> bool {
    ui.separator();
    let clicked = ui
        .horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(22., 30.), Sense::hover());
            let text = if monkey_home() { home_accent() } else { ink() };
            symbol(ui, r.center(), icon, 17., text);
            ui.label(RichText::new(title).size(15.).color(text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let b = ui
                    .add_sized([30., 30.], egui::Button::new("").frame(false))
                    .on_hover_text(hint);
                b.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, hint));
                let fg = if b.hovered() || b.has_focus() {
                    accent()
                } else {
                    ink()
                };
                let center = b.rect.center();
                for delta in [vec2(5., 0.), vec2(0., 5.)] {
                    ui.painter()
                        .line_segment([center - delta, center + delta], Stroke::new(1.35_f32, fg));
                }
                b.clicked()
            })
            .inner
        })
        .inner;
    ui.separator();
    clicked
}
fn small(ui: &mut Ui, text: &str) {
    ui.add_space(10.);
    ui.label(RichText::new(text).size(12.).color(muted()).strong());
    ui.add_space(2.);
}
const PIN_ICONS: [&str; 8] = [
    "\u{e7f4}", "\u{e896}", "\u{e8a5}", "\u{eb9f}", "\u{e8d6}", "\u{e714}", "\u{e77b}", "\u{e8b7}",
];
#[test]
fn tab_selection_and_close_have_separate_targets() {
    let ctx = Context::default();
    theme(&ctx);
    let frame = |events| {
        let mut action = None;
        let mut bounds = Rect::NOTHING;
        let _ = ctx.run(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    bounds = ui
                        .horizontal(|ui| {
                            action = tab_chip(ui, TabChip::Folder(3, Path::new(HOME), false), true);
                        })
                        .response
                        .rect;
                });
            },
        );
        (bounds, action)
    };
    let (r, _) = frame(vec![]);
    let click = |pos, button| {
        let mut result = None;
        for pressed in [true, false] {
            result = frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: Default::default(),
                },
            ])
            .1;
        }
        result
    };
    assert!(matches!(
        click(r.center(), egui::PointerButton::Primary),
        Some(Action::Tab(3))
    ));
    assert!(matches!(
        click(
            r.right_center() - vec2(16., 0.),
            egui::PointerButton::Primary
        ),
        Some(Action::Close(3))
    ));
    assert!(matches!(
        click(r.center(), egui::PointerButton::Middle),
        Some(Action::Close(3))
    ));
}
#[derive(Clone, Copy)]
enum TabChip<'a> {
    Archive(usize, &'a str),
    Device(&'a str),
    Folder(usize, &'a Path, bool),
    Settings,
    Bin,
    Shelf,
}
fn tab_chip(ui: &mut Ui, tab: TabChip<'_>, active: bool) -> Option<Action> {
    let (index, title, icon, tint) = match tab {
        TabChip::Archive(n, s) => (usize::MAX - 4 - n, s.to_owned(), "\u{e7b8}", accent()),
        TabChip::Device(s) => (usize::MAX - 3, s.to_owned(), "\u{e8ea}", accent()),
        TabChip::Settings => (usize::MAX, "Settings".to_owned(), "\u{e713}", accent()),
        TabChip::Shelf => (usize::MAX - 2, "Shelf".to_owned(), "\u{e7b8}", accent()),
        TabChip::Bin => (
            usize::MAX - 1,
            "Recycle Bin".to_owned(),
            "\u{e74d}",
            accent(),
        ),
        TabChip::Folder(index, path, _) => {
            let (icon, tint) = if path == Path::new(HOME) {
                ("\u{e80f}", accent())
            } else if path.parent().is_none() {
                ("\u{eda2}", C::LIGHT_BLUE)
            } else {
                ("\u{e8b7}", C::from_rgb(248, 203, 89))
            };
            (index, label(path), icon, tint)
        }
    };
    let font = FontId::proportional(14.);
    let measure = |s: String| ui.painter().layout_no_wrap(s, font.clone(), ink()).size().x;
    let width = (measure(title.clone()) + 78.).clamp(124., 208.);
    let text = fit_label(&title, "", width - 68., measure);
    let (_, r) = ui.allocate_space(vec2(width, 34.));
    if active
        && ui.data_mut(|d| {
            let id = egui::Id::new("active-tab-chip");
            let changed = d.get_temp::<usize>(id) != Some(index);
            d.insert_temp(id, index);
            changed
        })
    {
        ui.scroll_to_rect(r, Some(egui::Align::Center));
    }
    let close = Rect::from_center_size(r.right_center() - vec2(16., 0.), vec2(26., 26.));
    let body = Rect::from_min_max(r.min, pos2(close.left(), r.bottom()));
    let select = ui
        .interact(
            body,
            ui.id().with(("select-tab", index)),
            Sense::click_and_drag(),
        )
        .on_hover_text(match tab {
            TabChip::Folder(_, path, _) => address(path),
            _ => title.clone(),
        })
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if let TabChip::Archive(n, _) = tab {
        if ui.rect_contains_pointer(r) {
            ui.data_mut(|d| d.insert_temp(egui::Id::new("hover-archive"), n));
        }
    }
    let pinned = matches!(tab, TabChip::Folder(_, _, true));
    let mut op = None;
    if let TabChip::Folder(i, _, _) = tab {
        let drag_id = egui::Id::new("tab-reorder");
        if select.drag_started_by(egui::PointerButton::Primary) {
            ui.data_mut(|d| d.insert_temp(drag_id, i));
        }
        if select.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if ui.rect_contains_pointer(r) {
            ui.data_mut(|d| d.insert_temp(egui::Id::new("hover-tab"), i));
            if let Some(from) = ui
                .data(|d| d.get_temp::<usize>(drag_id))
                .filter(|&j| j != i)
            {
                let x = if from < i { r.right() } else { r.left() };
                ui.painter()
                    .vline(x, r.y_range(), Stroke::new(2_f32, accent()));
                if ui.input(|k| k.pointer.primary_released()) {
                    op = Some(Action::MoveTab(from, i));
                }
            }
        }
        select.context_menu(|ui| {
            ui.set_width(310.);
            floating::header(ui, "tab", &title, "Tab");
            ui.spacing_mut().item_spacing.y = 2.;
            for (icon, name, hint, cmd, enabled) in [
                (
                    if pinned { "\u{e77a}" } else { "\u{e718}" },
                    if pinned { "Unpin tab" } else { "Pin tab" },
                    "",
                    Action::PinTab(i),
                    true,
                ),
                (
                    "\u{e8c8}",
                    "Duplicate tab",
                    "Ctrl+Alt+T",
                    Action::Duplicate(i),
                    true,
                ),
                (
                    "\u{e7a7}",
                    "Reopen closed tab",
                    "Ctrl+Shift+T",
                    Action::Reopen,
                    true,
                ),
                ("\u{e711}", "Close tab", "Ctrl+W", Action::Close(i), !pinned),
            ] {
                if matches!(cmd, Action::Close(_)) {
                    ui.separator();
                }
                if floating::row(ui, icon, name, hint, enabled) {
                    op = Some(cmd);
                    ui.close_menu();
                }
            }
        });
    }
    let dismiss = ui
        .interact(close, ui.id().with(("close-tab", index)), Sense::click())
        .on_hover_text(if pinned {
            "Unpin tab".into()
        } else {
            format!("Close {title}")
        })
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    select.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &title));
    dismiss.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            true,
            if pinned {
                "Unpin tab".into()
            } else {
                format!("Close {title}")
            },
        )
    });
    let paint = ui.painter();
    let hot = select.hovered() || select.has_focus() || dismiss.hovered() || dismiss.has_focus();
    let fade = explorer::fade(ui, &select, hot);
    let contrast = palette::current().contrast;
    let glyph = explorer::tab_icon(tab, &title);
    let hue = if contrast {
        accent()
    } else {
        match glyph {
            Some(explorer::Icon::Home) => C::from_rgb(123, 243, 235),
            Some(explorer::Icon::Folder) => C::from_rgb(167, 214, 255),
            Some(explorer::Icon::Downloads) => C::from_rgb(115, 239, 195),
            Some(explorer::Icon::Documents) => C::from_rgb(167, 185, 255),
            Some(explorer::Icon::Pictures) => C::from_rgb(213, 165, 255),
            Some(explorer::Icon::Music) => C::from_rgb(104, 230, 217),
            Some(explorer::Icon::Videos) => C::from_rgb(255, 154, 203),
            _ => tint,
        }
    };
    if contrast {
        if active || hot {
            glass(ui, r, active);
        }
    } else {
        let base = C::from_rgba_unmultiplied(21, 29, 60, 106)
            .lerp_to_gamma(C::from_rgba_unmultiplied(69, 91, 130, 176), fade);
        paint.rect_filled(
            r,
            10.,
            if active {
                C::from_rgb(31, 43, 65).lerp_to_gamma(hue, 0.15)
            } else {
                base
            },
        );
        paint.rect_stroke(
            r,
            10.,
            (
                1.,
                if active {
                    hue.gamma_multiply(0.75)
                } else {
                    frost((40. + 75. * fade) as u8)
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
    if active {
        let line = Rect::from_center_size(
            r.center_bottom() - vec2(0., 1.5),
            vec2(r.width() * 0.46, 2.),
        );
        paint.rect_filled(line.expand(2.), 3., hue.gamma_multiply(0.12));
        paint.rect_filled(line, 1., hue);
    }
    let center = r.left_center() + vec2(18., 0.);
    let custom = matches!(tab,TabChip::Folder(_,path,_) if !contrast && crate::thumbs::folders::paint(ui,path,center,18.));
    if !custom {
        if let Some(art) = glyph.filter(|_| !contrast) {
            art.paint(ui, center, 17., 1.);
        } else {
            symbol(ui, center, icon, 17., hue);
        }
    }
    paint.text(
        r.left_center() + vec2(33., 0.),
        Align2::LEFT_CENTER,
        text,
        font,
        if hot || active {
            ink()
        } else {
            horizon::navigation_icon(muted())
        },
    );
    let hover = dismiss.hovered() || dismiss.has_focus();
    if hover {
        paint.rect_filled(close.shrink(2.), 6., frost(28));
    }
    if let Some(op) = op {
        return Some(op);
    }
    if pinned {
        symbol(ui, close.center(), "\u{e718}", 14., accent());
        return if dismiss.clicked() {
            Some(Action::PinTab(index))
        } else if select.clicked() {
            Some(Action::Tab(index))
        } else {
            None
        };
    }
    if contrast {
        symbol(ui, close.center(), "\u{e711}", 12., ink());
    } else {
        explorer::Icon::Close.paint(
            ui,
            close.center(),
            15.,
            if hover || active { 1. } else { 0.72 },
        );
    }
    if dismiss.clicked() || select.middle_clicked() {
        Some(match tab {
            TabChip::Folder(i, ..) => Action::Close(i),
            TabChip::Settings => Action::CloseSettings,
            TabChip::Bin => Action::CloseBin,
            TabChip::Shelf => Action::CloseShelf,
            TabChip::Archive(n, _) => Action::CloseArchive(n),
            TabChip::Device(_) => Action::CloseDevice,
        })
    } else if select.clicked() {
        Some(match tab {
            TabChip::Folder(i, ..) => Action::Tab(i),
            TabChip::Settings => Action::Personalize,
            TabChip::Bin => Action::OpenBin,
            TabChip::Shelf => Action::Shelf,
            TabChip::Archive(n, _) => Action::ArchiveTab(n),
            TabChip::Device(_) => Action::DeviceTab,
        })
    } else {
        None
    }
}
fn favorite_action(b: Response, path: &Path) -> Option<Action> {
    if b.secondary_clicked() {
        Some(Action::FavoriteMenu(
            path.into(),
            b.interact_pointer_pos().unwrap_or(b.rect.center()),
        ))
    } else {
        drive_action(b, path)
    }
}
fn drive_action(b: Response, path: &Path) -> Option<Action> {
    pointer::target(&b, path);
    if b.secondary_clicked() {
        Some(Action::DriveMenu(
            path.into(),
            b.interact_pointer_pos().unwrap_or(b.rect.center()),
        ))
    } else if b.clicked() {
        Some(if b.ctx.input(|i| i.modifiers.ctrl) {
            Action::DriveTab(path.into())
        } else {
            Action::Open(path.into())
        })
    } else {
        None
    }
}
fn home_favorites(ui: &mut Ui, favs: &favorites::Favorites, q: &str) -> Option<Action> {
    use favorites::DropItem;
    let query = q.to_lowercase();
    let matches = |title: &str| query.is_empty() || title.to_lowercase().contains(&query);
    let mut out = None;
    let available = ui.available_width();
    let groups: Vec<_> = favs
        .groups
        .iter()
        .filter_map(|group| {
            let show_all = matches(&group.title);
            let pins: Vec<_> = horizon::favorite_tiles(favs, group.id)
                .filter(|p| show_all || matches(&p.title))
                .collect();
            if pins.is_empty() && (!show_all || horizon::hide_empty_group(ui, favs, group)) {
                return None;
            }
            Some((group, pins))
        })
        .collect();
    if !groups.is_empty() {
        ui.label(RichText::new("Favorites").size(17.).strong());
    }
    // Pack whole groups before wrapping individual cards in oversized groups.
    let mut pending = groups.into_iter().peekable();
    while pending.peek().is_some() {
        let mut row = Vec::new();
        let mut columns = 0;
        let mut gaps = 0.;
        let lanes = (((available + 10.) / 112.).floor() as usize).max(1);
        while let Some((group, pins)) = pending.peek() {
            // The implicit Pinned drop zone appears only during a drag. Give
            // it its own row so existing targets stay under the pointer.
            if !row.is_empty()
                && pins.is_empty()
                && group.id == 2
                && group.title == "Pinned"
                && favs.groups.last() == Some(*group)
            {
                break;
            }
            let count = pins.len().clamp(1, lanes);
            let spacing = gaps + 10. * (count - 1) as f32 + if row.is_empty() { 0. } else { 24. };
            if !row.is_empty() && (columns + count) as f32 * 102. + spacing > available {
                break;
            }
            gaps = spacing;
            columns += count;
            row.push((pending.next().unwrap(), count));
        }
        let tile = ((available - gaps) / columns as f32)
            .floor()
            .clamp(1., 160.);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 24.;
            for ((group, pins), count) in row {
                let width = tile * count as f32 + 10. * (count - 1) as f32;
                let zone = ui
                    .vertical(|ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing = vec2(10., 5.);
                        horizon::group_heading(ui, group);
                        if pins.is_empty() {
                            ui.weak("Drop a favorite here");
                            return;
                        }
                        ui.horizontal_wrapped(|ui| {
                            for pin in pins {
                                let (_, b) = ui.allocate_exact_size(
                                    vec2(tile, (tile * 127. / 158.).clamp(78., 108.)),
                                    Sense::click_and_drag(),
                                );
                                if b.drag_started() {
                                    b.dnd_set_drag_payload(DropItem::Pin(pin.path.clone()));
                                }
                                b.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        true,
                                        &pin.title,
                                    )
                                });
                                horizon::favorite_glass::tile(ui, &b, pin, false);
                                if let Some(a) = favorite_action(
                                    b.on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(pin.path.display().to_string()),
                                    &pin.path,
                                ) {
                                    out = Some(a);
                                }
                            }
                        });
                    })
                    .response;
                if let Some(item) = horizon::drop_target(ui, &zone) {
                    out = Some(Action::Regroup(item, group.id));
                }
            }
        });
    }
    let mut lower = favs
        .pins
        .iter()
        .filter(|p| p.lower && matches(&p.title))
        .peekable();
    if lower.peek().is_some() {
        ui.separator();
        for pin in lower {
            let b = cmd(
                ui,
                PIN_ICONS[pin.icon],
                &pin.title,
                ui.available_width().min(320.),
                false,
            )
            .on_hover_text(pin.path.display().to_string());
            let handle = ui.interact(b.rect, b.id.with("drag-pin"), Sense::drag());
            if handle.drag_started() {
                handle.dnd_set_drag_payload(DropItem::Pin(pin.path.clone()));
            }
            if let Some(a) = favorite_action(b, &pin.path) {
                out = Some(a);
            }
        }
    }
    out
}
#[allow(clippy::too_many_arguments)]
fn dashboard(
    ui: &mut Ui,
    q: &str,
    favs: &favorites::Favorites,
    clouds: &[crate::cloud::Root],
    drives: &[shell::Drive],
    network: &network::Network,
    probes: &probes::Probes,
    devices: &[devices::Item],
    custom: &crate::personalization::customize::Custom,
) -> Option<Action> {
    let mut out = None;
    let matches = |s: &str| s.to_lowercase().contains(&q.to_lowercase());
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(10., 10.);
            if egui::DragAndDrop::has_payload_of_type::<favorites::DropItem>(ui.ctx()) {
                let clip = ui.clip_rect();
                if let Some(pos) = ui
                    .ctx()
                    .pointer_interact_pos()
                    .filter(|p| clip.contains(*p))
                {
                    let dy = (24. - (pos.y - clip.top())).max(0.)
                        - (24. - (clip.bottom() - pos.y)).max(0.);
                    if dy != 0. {
                        ui.scroll_with_delta(vec2(0., dy * 0.5));
                        ui.ctx().request_repaint();
                    }
                }
            }
            let mut cards: Vec<_> = drives
                .iter()
                .map(|(p, net, cap, name)| {
                    let title = format!(
                        "{}  ({})",
                        name,
                        p.display().to_string().trim_end_matches('\\')
                    );
                    (title, p.as_path(), *net, *cap)
                })
                .collect();
            cards.extend(
                network
                    .locations()
                    .map(|(title, p)| (title.to_owned(), p, true, None)),
            );
            // Windows can expose a mounted disk twice, as a drive and a WPD object.
            let devices: Vec<_> = devices
                .iter()
                .filter(|d| {
                    !d.disk()
                        || !drives
                            .iter()
                            .any(|(_, _, _, label)| label.eq_ignore_ascii_case(&d.name))
                })
                .cloned()
                .collect();
            for part in crate::personalization::customize::visible(&custom.home) {
                if part == 1 {
                    if let Some(op) = home_favorites(ui, favs, q) {
                        out = Some(op);
                    }
                    continue;
                }
                if part == 2 {
                    if clouds
                        .iter()
                        .any(|r| matches(&r.name) || matches(&r.path.display().to_string()))
                    {
                        ui.add_space(12.);
                        ui.label(RichText::new("Cloud").size(17.).strong());
                        ui.horizontal_wrapped(|ui| {
                            for root in clouds.iter().filter(|r| {
                                matches(&r.name) || matches(&r.path.display().to_string())
                            }) {
                                let (r, b) =
                                    ui.allocate_exact_size(vec2(202., 50.), Sense::click());
                                let proton = root.name.to_lowercase().contains("proton");
                                let lift = explorer::storage(ui, &b, Some(proton));
                                let center = r.left_center() + vec2(23., lift);
                                if palette::current().contrast {
                                    symbol(ui, center, "\u{e753}", 22., accent());
                                } else {
                                    let icon = if proton {
                                        explorer::Icon::Proton
                                    } else {
                                        explorer::Icon::One
                                    };
                                    icon.paint(ui, center, 22., 1.);
                                }
                                layouts::caption(
                                    ui,
                                    Rect::from_min_max(
                                        pos2(r.left() + 45., r.top()),
                                        r.max - vec2(5., 0.),
                                    ),
                                    &root.name,
                                    false,
                                    14.,
                                    ink(),
                                );
                                if let Some(op) = drive_action(
                                    b.on_hover_text(root.path.display().to_string())
                                        .on_hover_cursor(egui::CursorIcon::PointingHand),
                                    &root.path,
                                ) {
                                    out = Some(op)
                                }
                            }
                        });
                    }
                    continue;
                }
                let net = part == 4;

                let mut v = cards
                    .iter()
                    .filter(|(title, p, n, _)| {
                        *n == net && (matches(title) || matches(&p.display().to_string()))
                    })
                    .peekable();
                if !net && v.peek().is_none() && !devices.iter().any(|d| matches(&d.name)) {
                    continue;
                }
                ui.add_space(12.);
                if net {
                    if horizon::network_heading(ui) {
                        out = Some(Action::AddNetwork);
                    }
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Drives").size(17.).strong());
                        if ui.small_button("Mount disk…").clicked() {
                            out = Some(Action::Mount(None));
                        }
                        if ui.small_button("Phones and cameras…").clicked() {
                            out = Some(Action::Devices);
                        }
                    });
                }
                if net && v.peek().is_none() {
                    ui.weak("Save a trusted Windows share to see it here.");
                }
                let lanes = (((ui.available_width() + 10.) / 282.).floor() as usize)
                    .max(1)
                    .min(
                        (v.clone().count()
                            + if net {
                                0
                            } else {
                                devices.iter().filter(|d| matches(&d.name)).count()
                            })
                        .max(1),
                    );
                let w = ((ui.available_width() + 10.) / lanes as f32 - 10.)
                    .floor()
                    .min(415.);
                ui.horizontal_wrapped(|ui| {
                    for (title, path, _, cap) in v {
                        let state = probes.state(path);
                        let capacity = if net { state.capacity() } else { *cap };
                        let (r, b) = ui.allocate_exact_size(
                            vec2(w, if net { 106. } else { 86. }),
                            Sense::click(),
                        );
                        let lift = explorer::storage(ui, &b, None);
                        let center = pos2(r.left() + 27., r.center().y + lift);
                        if net || palette::current().contrast {
                            symbol(
                                ui,
                                center,
                                if net { "\u{e968}" } else { "\u{eda2}" },
                                25.,
                                home_accent(),
                            );
                        } else {
                            explorer::Icon::Drive.paint(ui, center, 25., 1.);
                        }
                        let x = r.left() + 51.;
                        let y = r.top();
                        let paint = ui
                            .painter()
                            .with_clip_rect(ui.clip_rect().intersect(r.shrink(5.)));
                        paint.text(
                            pos2(x, y + 20.),
                            Align2::LEFT_CENTER,
                            title,
                            FontId::proportional(15.),
                            ink(),
                        );
                        if net {
                            let tint = if state.online() {
                                C::from_rgb(99, 212, 159)
                            } else if state.retryable() {
                                C::from_rgb(244, 178, 101)
                            } else {
                                muted()
                            };
                            paint.circle_filled(pos2(x + 4., y + 43.), 3.5, tint);
                            paint.text(
                                pos2(x + 15., y + 43.),
                                Align2::LEFT_CENTER,
                                state.label(),
                                FontId::proportional(13.),
                                tint,
                            );
                        }
                        let line_y = y + if net { 63. } else { 41. };
                        let detail = if let Some((free, total)) = capacity {
                            let bar = Rect::from_min_size(
                                pos2(x, line_y - 5.),
                                vec2((w - 70.).max(1.), 15.),
                            );
                            explorer::capacity(ui, bar, free, total);
                            format!("{} free of {}", bytes(free), bytes(total))
                        } else if net {
                            path.display().to_string()
                        } else {
                            "Open location".into()
                        };
                        paint.text(
                            pos2(x, line_y + 21.),
                            Align2::LEFT_CENTER,
                            detail,
                            FontId::proportional(13.),
                            horizon::navigation_icon(muted()),
                        );
                        if let Some(action) = drive_action(
                            b.on_hover_text(path.display().to_string())
                                .on_hover_cursor(egui::CursorIcon::PointingHand),
                            path,
                        ) {
                            out = Some(action);
                        }
                    }
                    if !net {
                        for d in devices.iter().filter(|d| matches(&d.name)) {
                            if device_card(ui, d, w) {
                                out = Some(Action::Device(d.clone()))
                            }
                        }
                    }
                });
            }
        });
    out
}
fn path_bar(
    ui: &mut Ui,
    t: &mut Tab,
    width: f32,
    focus: bool,
    recent: &locations::Locations,
    drives: &[shell::Drive],
) -> Option<Action> {
    let id = ui.make_persistent_id("path-editor");
    let edit = ui.make_persistent_id("edit-address");
    let clicked = ui
        .data_mut(|d| d.remove_temp::<bool>(edit))
        .unwrap_or(false);
    if t.home() || focus || clicked || ui.memory(|m| m.has_focus(id)) {
        let glass = palette::current().backdrop;
        let background = glass.then(|| ui.painter().add(egui::Shape::Noop));
        let r = ui.add_sized(
            [width, 30.],
            egui::TextEdit::singleline(&mut t.address)
                .frame(!glass)
                .id(id)
                .margin(vec2(8., 6.)),
        );
        if focus || clicked || r.gained_focus() {
            r.request_focus();
            use egui::text::{CCursor, CCursorRange};
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(0),
                CCursor::new(t.address.chars().count()),
            )));
            egui::TextEdit::store_state(ui.ctx(), id, state);
            ui.ctx().request_repaint();
        }
        if let Some(slot) = background {
            ui.painter().set(
                slot,
                explorer::bar_surface(
                    ui,
                    r.rect.expand2(vec2(8., 6.)),
                    8.,
                    Some(explorer::BAR_EDGE),
                ),
            );
        }
        explorer::edit_ring(ui, &r, vec2(8., 6.));
        if r.lost_focus() {
            if ui.input(|i| i.key_pressed(Key::Enter)) {
                if let Some(kind) = crate::properties::TerminalKind::shortcut(&t.address) {
                    t.address = address(&t.at);
                    return Some(Action::LaunchTerminal(kind, t.at.clone()));
                }
                return Some(Action::Open(if t.address == "Home" {
                    HOME.into()
                } else {
                    t.address.trim().trim_matches('"').into()
                }));
            }
            t.address = address(&t.at);
        }
        return None;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(width, 32.), Sense::hover());
    if palette::current().backdrop {
        ui.painter().add(explorer::bar_surface(
            ui,
            rect,
            8.,
            Some(explorer::BAR_EDGE),
        ));
    } else {
        ui.painter()
            .rect_filled(rect, 7., color(C::from_rgb(25, 49, 80), FIELD));
    }
    let mut available = (width - 36.).max(0.);
    let mut pieces = Vec::new();
    let font = FontId::proportional(14.);
    for part in t.at.ancestors() {
        if available <= 0. {
            break;
        }
        let text = label(part);
        let full = ui
            .painter()
            .layout_no_wrap(text.clone(), font.clone(), ink())
            .size()
            .x
            + 17.;
        if !pieces.is_empty() && full + 15. > available {
            break;
        }
        let w = full.min(available);
        pieces.push((part, text, w));
        available -= w + 15.;
        if available < 15. {
            break;
        }
    }
    let mut x = rect.left() + 4.;
    for (part, text, w) in pieces.into_iter().rev() {
        let r = Rect::from_min_size(pos2(x, rect.top()), vec2(w, 32.));
        let b = ui
            .interact(r, id.with(part), Sense::click())
            .on_hover_text(part.display().to_string());
        if b.hovered() {
            ui.painter().rect_filled(r, 6., frost(24));
        }
        ui.painter()
            .with_clip_rect(r.intersect(ui.clip_rect()))
            .text(
                r.left_center() + vec2(6., 0.),
                Align2::LEFT_CENTER,
                text,
                font.clone(),
                if part == t.at { ink() } else { muted() },
            );
        if b.middle_clicked() || (b.clicked() && ui.input(|i| i.modifiers.ctrl)) {
            return Some(Action::DriveTab(part.to_owned()));
        }
        if b.clicked() {
            if part != t.at {
                return Some(Action::Open(part.into()));
            }
            ui.data_mut(|d| d.insert_temp(edit, true));
            ui.ctx().request_repaint();
        }
        x += w;
        if part != t.at {
            let arrow = Rect::from_min_size(pos2(x, rect.top()), vec2(15., 32.));
            if let Some(action) = locations::branches(ui, arrow, part, &t.at) {
                return Some(action);
            }
            x += 15.;
        }
    }
    let arrow = Rect::from_min_max(rect.right_top() - vec2(30., 0.), rect.max);
    let tail = Rect::from_min_max(pos2(x.min(arrow.left()), rect.top()), arrow.left_bottom());
    if ui
        .interact(tail, id.with("tail"), Sense::click())
        .on_hover_text("Edit address  Ctrl+L")
        .clicked()
    {
        ui.data_mut(|d| d.insert_temp(edit, true));
        ui.ctx().request_repaint();
    }
    locations::dropdown(ui, arrow, &t.at, recent, drives)
}

fn cloud_badge(ui: &Ui, center: egui::Pos2, state: crate::cloud::State) {
    use crate::cloud::State;
    let painter = ui.painter();
    let green = C::from_rgb(103, 206, 95);
    if state == State::Online {
        symbol(ui, center, "\u{e753}", 15., muted());
        return;
    }
    let pinned = state == State::Pinned;
    if pinned {
        painter.circle_filled(center, 6.6, green);
    } else {
        painter.circle_stroke(center, 6.2, Stroke::new(1.45_f32, green));
    }
    painter.add(egui::Shape::line(
        vec![
            center + vec2(-3.2, 0.),
            center + vec2(-0.9, 2.4),
            center + vec2(3.6, -2.5),
        ],
        Stroke::new(
            1.45_f32,
            if pinned {
                C::from_rgb(18, 42, 26)
            } else {
                green
            },
        ),
    ));
}
fn listing(
    ui: &mut Ui,
    t: &mut Tab,
    drag: &mut Option<(usize, Vec<PathBuf>)>,
    id: usize,
    cloud: bool,
    mode: details::Mode,
) -> Option<Action> {
    let enabled = mode != details::Mode::Off;
    let mut action = None;
    let w = details::row_width(ui.available_width() - 12.);
    let has_media = t.sizes.media.available(&t.rows);
    let columns = details::media::columns(w, has_media, t.sort);
    let media_visible = columns[4..].iter().any(|c| c.2 > 0.);
    let today = chrono::Local::now().date_naive();
    if t.sizes.poll() && t.sort == 1 {
        t.order()
    }
    ui.spacing_mut().item_spacing.y = 2.;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        for (col, title, width) in columns {
            if width == 0. {
                continue;
            }
            let (r, b) = ui.allocate_exact_size(vec2(width, 27.), Sense::click());
            b.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Button,
                    ui.is_enabled(),
                    t.sort == col,
                    format!("Sort by {title}"),
                )
            });
            if b.hovered() {
                ui.painter().rect_filled(r, 4., frost(16));
            }
            ui.painter().vline(
                r.right(),
                r.top() + 6. ..=r.bottom() - 6.,
                Stroke::new(1_f32, frost(26)),
            );
            let right = col == 1;
            let x = if right {
                r.right() - 7.
            } else if col == 0 {
                r.left() + 33.
            } else {
                r.left() + 7.
            };
            let caption = ui
                .painter()
                .with_clip_rect(r.intersect(ui.clip_rect()))
                .text(
                    pos2(x, r.center().y),
                    if right {
                        Align2::RIGHT_CENTER
                    } else {
                        Align2::LEFT_CENTER
                    },
                    title,
                    FontId::proportional(13.),
                    if t.sort == col || b.hovered() {
                        ink()
                    } else {
                        muted()
                    },
                );
            if t.sort == col && width > 85. {
                let center = pos2(
                    if right {
                        caption.left() - 10.
                    } else {
                        caption.right() + 10.
                    },
                    r.center().y,
                );
                let dy = if t.reverse { -1.6 } else { 1.6 };
                for dx in [-3.6, 3.6] {
                    ui.painter().line_segment(
                        [center + vec2(dx, dy), center - vec2(0., dy)],
                        Stroke::new(1.25_f32, muted()),
                    );
                }
            }
            if col >= 4 && t.sizes.media.pending() && col == t.sort {
                ui.painter()
                    .hline(r.x_range(), r.bottom() - 1., Stroke::new(1_f32, accent()));
                b.clone().on_hover_text("Reading local media properties…");
            }
            if b.clicked() {
                ui.ctx().request_repaint();
                t.reverse = t.sort == col && !t.reverse;
                t.sort = col;
                t.order()
            }
        }
    });
    ui.separator();
    if t.visible.is_empty() {
        ui.label(if t.pending.is_some() {
            "Opening folder…"
        } else if t.unavailable {
            "Folder unavailable. Press F5 to retry."
        } else if t.query.is_empty() {
            "This folder is empty."
        } else {
            "No matches."
        });
        // A zero-height scroll area clamps a restored offset to zero before
        // the first asynchronous listing arrives.
        return None;
    }
    let height = ui
        .ctx()
        .data(|d| d.get_temp::<f32>(egui::Id::new("orbit-height")))
        .unwrap_or(30.);
    let terms = [t.query.to_lowercase()];
    t.lanes = 1;
    let mut list = egui::ScrollArea::vertical().vertical_scroll_offset(t.position.scroll);
    if let Some(pos) = t.reveal_match() {
        let y = pos as f32 * (height + ui.spacing().item_spacing.y);
        list = list.vertical_scroll_offset((y + height / 2. - ui.available_height() / 2.).max(0.));
    }
    let viewport = ui.available_rect_before_wrap();
    let output = list
        .drag_to_scroll(false)
        .id_salt((id, &t.at, &t.query))
        .auto_shrink([false, false])
        .show_rows(ui, height, t.visible.len(), |ui, range| {
            let marquee = pointer::BoxSelect::begin(ui, t, id, viewport);
            if media_visible {
                t.sizes
                    .media
                    .visible(ui.ctx(), &t.rows, &t.visible[range.clone()]);
            }
            if enabled && columns[3].2 > 0. {
                t.sizes
                    .request(ui.ctx(), &t.rows, &t.visible[range.clone()], mode);
            }
            for pos in range {
                let idx = t.visible[pos];
                // A justified ScrollArea expands the default response beyond the painted row.
                let (row_id, slot) = ui.allocate_space(vec2(w, height));
                let r = Rect::from_min_size(slot.min, vec2(w, height));
                let (b, starting) = pointer::item(ui, r, row_id, t, idx);

                if let Some(m) = &marquee {
                    m.hit(t, r, pos);
                }
                if t.rows[idx].dir {
                    pointer::target(&b, &t.rows[idx].path);
                }
                if b.clicked()
                    || b.secondary_clicked() && !t.selected.contains(&idx)
                    || starting && !t.selected.contains(&idx)
                {
                    let m = ui.input(|i| i.modifiers);
                    t.select(pos, m.ctrl, m.shift)
                }
                if starting {
                    *drag = Some((id, t.paths()));
                }
                let row = &t.rows[idx];
                if b.double_clicked() {
                    action = Some(Action::Open(row.path.clone()))
                }
                if t.selected.contains(&idx) || b.hovered() {
                    ui.painter().rect_filled(
                        r,
                        6.,
                        if t.selected.contains(&idx) {
                            if !palette::current().contrast {
                                ui.visuals().selection.bg_fill
                            } else {
                                color(C::from_rgb(34, 83, 128), SELECTED)
                            }
                        } else {
                            frost(18)
                        },
                    );
                }
                let (g, c) = layouts::glyph(row);
                if t.selected.contains(&idx) {
                    ui.painter().rect_filled(
                        Rect::from_center_size(
                            r.left_center() + vec2(1.5, 0.),
                            vec2(3., r.height() * 0.55),
                        ),
                        2.,
                        accent(),
                    );
                }
                let center = r.left_center() + vec2(15., 0.);
                if let Some(texture) = crate::devices::virtual_path(&row.path)
                    .then(|| crate::devices::thumbnail(ui.ctx(), row))
                    .flatten()
                {
                    ui.painter().image(
                        texture.id(),
                        Rect::from_center_size(
                            center,
                            texture.size_vec2() * (19. / texture.size_vec2().max_elem()),
                        ),
                        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                        C::WHITE,
                    );
                } else if crate::devices::virtual_path(&row.path)
                    || (!row.dir && row.kind != "LNK")
                    || !layouts::shortcut_icon(ui, row, center, 19.)
                {
                    symbol(ui, center, g, 18., c);
                }
                let mut x = r.left();
                for (col, _, width) in columns {
                    if width == 0. {
                        continue;
                    }
                    let right = col == 1;
                    let value = match col {
                        0 => row.name.clone(),
                        1 if row.dir => {
                            if enabled
                                && b.hovered()
                                && ui.input(|i| {
                                    i.pointer
                                        .hover_pos()
                                        .is_some_and(|p| p.x >= x && p.x < x + width)
                                })
                            {
                                if let Some(hint) = t.sizes.hint(idx) {
                                    b.clone().on_hover_text(hint);
                                }
                            }
                            t.sizes.display(idx, enabled)
                        }
                        1 => details::size(row.len),
                        2 => details::date(&row.date, today),
                        4..=6 => t.sizes.media.display(idx, col, row),
                        _ => details::type_label(&row.kind, row.dir),
                    };
                    let start = x + if col == 0 { 33. } else { 7. };
                    let mut end = x + width - 7.;
                    if col == 0 && cloud && width > 80. && row.path.parent() == Some(t.at.as_path())
                    {
                        cloud_badge(ui, pos2(end - 9., r.center().y), row.availability);
                        end -= 25.;
                    }
                    if col == 0 || col == 3 {
                        layouts::filtered_caption(
                            ui,
                            Rect::from_min_max(pos2(start, r.top()), pos2(end, r.bottom())),
                            &value,
                            false,
                            if col == 0 { 14.5 } else { 13. },
                            if col == 0 { ink() } else { muted() },
                            if col == 0 { &terms } else { &[] },
                        );
                    } else if end > start {
                        ui.painter()
                            .with_clip_rect(
                                Rect::from_min_max(pos2(start, r.top()), pos2(end, r.bottom()))
                                    .intersect(ui.clip_rect()),
                            )
                            .text(
                                pos2(if right { end } else { start }, r.center().y),
                                if right {
                                    Align2::RIGHT_CENTER
                                } else {
                                    Align2::LEFT_CENTER
                                },
                                value,
                                FontId::proportional(if right { 14.5 } else { 13. }),
                                muted(),
                            );
                    }
                    x += width;
                }
                if b.hovered() && marquee.is_none() && drag.is_none() {
                    b.clone().on_hover_text(format!(
                        "{}\n{}  {}{}",
                        row.name,
                        row.kind,
                        row.date,
                        if cloud {
                            format!("\n{}", row.availability.hint())
                        } else {
                            String::new()
                        }
                    ));
                }
                if b.secondary_clicked() {
                    action = Some(Action::Context(
                        b.interact_pointer_pos().unwrap_or(r.center()),
                    ));
                }
            }
            if let Some(m) = marquee {
                m.paint(ui, t.selected.len());
            }
        });
    t.position.scroll = pointer::offset(
        ui,
        output.inner_rect,
        output.state.offset.y,
        false,
        drag.is_some(),
    );
    action
}
fn transfer_name(mode: &Mode) -> &'static str {
    match mode {
        Mode::Move => "Move",
        Mode::Copy => "Copy",
    }
}

fn job_progress(ui: &mut Ui, job: &Job) {
    let c = &job.control;
    let done = c.done.load(Relaxed);
    let total = c.total.load(Relaxed);
    let amount = c.bytes.load(Relaxed);
    let size = c.total_bytes.load(Relaxed);
    let (current, goal) = if size > 0 {
        (amount, size)
    } else {
        (done, total)
    };
    let state = if c.cancelled.load(Relaxed) {
        "Cancelling"
    } else if c.paused.load(Relaxed) {
        "Paused"
    } else if job.started.is_none() {
        "Queued"
    } else if c.verifying.load(Relaxed) {
        "Verifying"
    } else if total == 0 {
        "Preparing"
    } else {
        "Running"
    };
    let mut caption = format!("{}  #{}   ·   {state}", transfer_name(&job.mode), job.id);
    let scanned = c.scanned.load(Relaxed);
    if total == 0 && scanned > 0 {
        caption.push_str(&format!("   ·   {scanned} checked"));
    }
    if total > 0 && ui.available_width() > 385. {
        caption.push_str(&format!("   ·   {done}/{total} items"));
    }
    if size > 0 {
        caption.push_str(&format!("   ·   {} / {}", bytes(amount), bytes(size)));
    }
    if let Some(p) = crate::progress::percent(current, goal) {
        caption.push_str(&format!("   ·   {p}%"));
    }
    ui.add(egui::Label::new(RichText::new(&caption).size(13.).color(ink())).truncate())
        .on_hover_text(&caption);
    crate::progress::bar(
        ui,
        &caption,
        current,
        goal,
        job.started.is_some() && !c.paused.load(Relaxed),
    );
}

fn operations_window(
    ctx: &Context,
    jobs: &[Job],
    workers: &mut u64,
    can_undo: bool,
) -> Option<Action> {
    let mut action = None;
    let mut open = true;
    egui::Window::new("Operations")
        .open(&mut open)
        .default_size([516., 424.])
        .default_pos(egui::pos2(
            (ctx.screen_rect().width() - 565.).max(20.),
            128.,
        ))
        .min_width(380.)
        .collapsible(false)
        .vscroll(true)
        .show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Transfer workers").strong());
                for n in 1..=4 {
                    ui.selectable_value(workers, n, n.to_string());
                }
            });
            let hint = "History is saved locally. Review interrupted work before restarting it.";
            ui.label(RichText::new(hint).size(13.).color(muted()));
            if jobs.is_empty() {
                ui.label("Copies and moves will appear here.");
            }
            // Pending jobs, recovery reviews, then the remaining history newest first.
            for job in jobs
                .iter()
                .filter(|j| j.report.is_none())
                .chain(jobs.iter().rev().filter(|j| j.report.is_some() && j.interrupted))
                .chain(jobs.iter().rev().filter(|j| j.report.is_some() && !j.interrupted))
            {
                ui.push_id(job.id, |ui| {
                    Frame::new()
                        .fill(color(C::from_rgb(29, 51, 78),FIELD))
                        .corner_radius(10)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            let name = transfer_name(&job.mode);
                            let source = if job.sources.len() == 1 {
                                label(&job.sources[0])
                            } else {
                                format!("{} items", job.sources.len())
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("#{0}   {name}   {source}", job.id))
                                        .strong(),
                                )
                                .truncate(),
                            );
                            let policy = match &job.policy {
                                Policy::Fail => "Stop on conflict",
                                Policy::Skip => "Skip existing",
                                Policy::KeepBoth => "Keep both",
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "{policy}   ·   To {}",
                                        job.dest.display()
                                    ))
                                    .color(muted())
                                    .size(13.),
                                )
                                .truncate(),
                            )
                            .on_hover_text(job.dest.display().to_string());
                            if let Some(report) = &job.report {
                                let (state, color) = if job.undone {
                                    ("Undone", accent())
                                } else if job.interrupted {
                                    ("Interrupted", C::GOLD)
                                } else if report.cancelled {
                                    ("Cancelled", C::GOLD)
                                } else if !report.errors.is_empty() {
                                    ("Errors", C::LIGHT_RED)
                                } else if report.skipped > 0 {
                                    ("Finished with skips", C::GOLD)
                                } else {
                                    ("Completed", C::LIGHT_GREEN)
                                };
                                ui.horizontal_wrapped(|ui| {
                                    ui.colored_label(color, state);
                                    ui.label(format!(
                                        "{} completed   ·   {} skipped",
                                        report.completed, report.skipped
                                    ));
                                    if job.interrupted && !job.undone {
                                        if ui.button("Review recovery")
                                            .on_hover_text("Check unfinished items before starting another transfer.")
                                            .clicked()
                                        {
                                            action = Some(Action::Recover(job.id));
                                        }
                                    } else if !job.undone && !report.retry.is_empty()
                                        && ui
                                            .button(format!("Retry ({})", report.retry.len()))
                                            .clicked()
                                    {
                                        action = Some(Action::Retry(job.id));
                                    }
                                    if !job.undone && !job.interrupted && !report.committed.is_empty()
                                        && !report.cancelled && report.errors.is_empty()
                                        && ui.add_enabled(can_undo, egui::Button::new("Undo…"))
                                            .on_disabled_hover_text("Wait for active file operations to finish.")
                                            .clicked()
                                    {
                                        action = Some(Action::Undo(job.id));
                                    }
                                });
                                if !report.committed.is_empty() {
                                    ui.collapsing("Transfer details", |ui| {
                                        for (src, dest, backup) in &report.committed {
                                            ui.add(egui::Label::new(format!("{} → {}", src.display(), dest.display())).wrap());
                                            if let Some(path) = backup {
                                                ui.add(egui::Label::new(RichText::new(format!(
                                                    "Source backup at transfer time: {}",path.display()
                                                )).size(13.).color(accent())).wrap());
                                            }
                                        }
                                    });
                                }
                                if let [error]=report.errors.as_slice(){
                                    ui.add(egui::Label::new(error.as_str()).wrap());
                                }else if !report.errors.is_empty() {
                                    ui.collapsing(
                                        format!("Show {} errors", report.errors.len()),
                                        |ui| {
                                            for err in &report.errors {
                                                ui.add(egui::Label::new(err.as_str()).wrap());
                                            }
                                        },
                                    );
                                }
                            } else {
                                job_progress(ui, job);
                                let c = &job.control;
                                if let Some(start) = job.started {
                                    let elapsed = start.elapsed().as_secs_f64();
                                    let copied = c.bytes.load(Relaxed);
                                    let left = c.total_bytes.load(Relaxed).saturating_sub(copied);
                                    if job.mode == Mode::Copy
                                        && elapsed >= 1.
                                        && copied > 0
                                        && left > 0
                                        && !c.paused.load(Relaxed)
                                        && !c.cancelled.load(Relaxed)
                                    {
                                        let rate = copied as f64 / elapsed;
                                        ui.label(
                                            RichText::new(format!(
                                                "{} per second on average   ·   ~{} s left",
                                                bytes(rate as u64),
                                                (left as f64 / rate).ceil() as u64
                                            ))
                                            .color(accent())
                                            .size(13.),
                                        );
                                    }
                                }
                                if let Ok(current) = c.current.try_lock() {
                                    if !current.is_empty() {
                                        ui.add(egui::Label::new(current.as_str()).truncate())
                                            .on_hover_text(current.as_str());
                                    }
                                }
                                if !c.cancelled.load(Relaxed) {
                                    ui.horizontal(|ui| {
                                        if job.started.is_some()
                                            && ui
                                                .button(if c.paused.load(Relaxed) {
                                                    "Resume"
                                                } else {
                                                    "Pause"
                                                })
                                                .clicked()
                                        {
                                            action = Some(Action::Pause(job.id));
                                        }
                                        if ui.button("Cancel").clicked() {
                                            action = Some(Action::Cancel(job.id));
                                        }
                                    });
                                }
                            }
                        });
                });
            }
        });
    if open {
        action
    } else {
        Some(Action::Operations)
    }
}

impl App {
    fn keys(&mut self, ctx: &Context) -> Option<Action> {
        use Action::*;
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F6)) {
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id)
                }
            });
            self.active = (self.active + 1) % self.panes.len();
            let t = &mut self.tabs[self.panes[self.active]];
            if t.home() {
                self.focus = Some(Key::F);
            } else if !t.visible.is_empty() {
                if t.selected.is_empty() {
                    t.select(0, false, false);
                }
                t.jump.reveal = true;
            }
            ctx.request_repaint();
            return None;
        }
        let idx = self.panes[self.active];
        let t = &mut self.tabs[idx];
        let m = ctx.input(|i| i.modifiers);
        if m.is_none() && ctx.input(|i| i.key_pressed(Key::F11)) {
            return Some(FocusMode);
        }
        if !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(Key::Enter)) {
            if m.alt {
                return Some(if t.selected.is_empty() && !t.home() {
                    Here(properties::FolderOp::Properties)
                } else {
                    Properties
                });
            }
            if m.ctrl {
                return Some(if m.shift { BackgroundTab } else { OpenTab });
            }
        }
        if m.ctrl {
            if ctx.input(|i| i.key_pressed(Key::Tab)) {
                let n = self.tabs.len();
                return Some(Tab((idx + if m.shift { n - 1 } else { 1 }) % n));
            }
            if m.alt && ctx.input(|i| i.key_pressed(Key::T)) {
                return Some(Duplicate(idx));
            }
            if !m.shift && !m.alt {
                if ctx.input(|i| i.key_pressed(Key::Comma)) {
                    return Some(Personalize);
                }
                if ctx.input(|i| i.key_pressed(Key::B)) {
                    return Some(ToggleSidebar);
                }
            }
            if !m.shift && ctx.input(|i| i.key_pressed(Key::P)) {
                return Some(Indexed);
            }
            if ctx.input(|i| i.key_pressed(Key::K) || m.shift && i.key_pressed(Key::P)) {
                return Some(Commands);
            }
            if m.shift {
                for (key, action) in [
                    (Key::T, Reopen),
                    (Key::F, Search),
                    (Key::B, Favorites),
                    (Key::W, Workspaces),
                    (Key::A, Stage),
                    (Key::S, Shelf),
                    (Key::R, Batch),
                    (Key::L, LinkPanes),
                    (Key::D, Compare),
                    (Key::M, Network),
                ] {
                    if ctx.input(|i| i.key_pressed(key)) {
                        return Some(action);
                    }
                }
            }
            for (k, op) in [(Key::T, New), (Key::W, Close(idx)), (Key::D, Split)] {
                if ctx.input(|i| i.key_pressed(k)) {
                    return Some(op);
                }
            }
            for key in [Key::L, Key::F] {
                if ctx.input(|i| i.key_pressed(key)) {
                    self.focus = Some(key);
                }
            }
            if m.shift && ctx.input(|i| i.key_pressed(Key::N)) {
                return Some(Folder);
            }
        }
        if ctx.wants_keyboard_input() {
            return None;
        }
        if m == egui::Modifiers::SHIFT
            && !t.home()
            && !t.unavailable
            && t.pending.is_none()
            && ctx.input(|i| i.key_pressed(Key::F10))
        {
            let pos = ctx.screen_rect().center();
            return Some(if t.selected.is_empty() {
                Background(pos)
            } else {
                Context(pos)
            });
        }
        // Consume only the triggering press so it cannot close the new
        // confirmation dialog in the same frame.
        if !t.selected.is_empty()
            && !t.jump.missing()
            && !t.home()
            && t.pending.is_none()
            && !t.unavailable
            && self.drag.is_none()
            && ctx.input_mut(|i| {
                if !i.focused || i.pointer.any_down() {
                    return false;
                }
                let Some(index) = i.events.iter().position(|event| {
                    matches!(event,
                    Event::Key{key:Key::Escape,pressed:true,repeat:false,modifiers,..}
                    if *modifiers==egui::Modifiers::SHIFT)
                }) else {
                    return false;
                };
                i.events.remove(index);
                true
            })
        {
            return Some(PermanentDelete);
        }
        if t.layout == 3 && self.drag.is_none() && t.pending.is_none() && !t.home() && m.is_none() {
            if ctx.input(|i| i.key_pressed(Key::ArrowLeft)) && t.at.parent().is_some() {
                return Some(Up);
            }
            if ctx.input(|i| i.key_pressed(Key::ArrowRight)) {
                return t
                    .cursor
                    .or(t.anchor)
                    .and_then(|pos| t.visible.get(pos))
                    .map(|&idx| &t.rows[idx])
                    .filter(|r| r.dir)
                    .map(|r| Open(r.path.clone()));
            }
        }
        if self.drag.is_none() && move_cursor(t, ctx) {
            return None;
        }
        if t.typeahead(ctx) {
            return None;
        }
        if m.ctrl && ctx.input(|i| i.key_pressed(Key::Z)) {
            return self.folder_undo().map(Undo);
        }
        ctx.input(|i| {
            if m.alt {
                if i.key_pressed(Key::ArrowLeft) {
                    return Some(Back);
                }
                if i.key_pressed(Key::ArrowRight) {
                    return Some(Forward);
                }
                if i.key_pressed(Key::ArrowUp) {
                    return Some(Up);
                }
            }
            if i.key_pressed(Key::F5) {
                return Some(Refresh);
            }
            if i.key_pressed(Key::F3) {
                return Some(QuickLook);
            }
            if i.key_pressed(Key::Space) {
                return Some(Preview);
            }
            if i.key_pressed(Key::F2) {
                return Some(Rename);
            }
            if let Some(mods) = i.events.iter().find_map(|event| match event {
                // egui-winit consumes Shift+Delete on Windows before emitting a Key.
                Event::Cut if m == egui::Modifiers::SHIFT => Some(m),
                Event::Key {
                    key: Key::Delete,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } => Some(*modifiers),
                _ => None,
            }) {
                if t.jump.missing() || mods.ctrl || mods.alt {
                    return None;
                }
                return Some(if mods.shift || m.shift {
                    PermanentDelete
                } else {
                    Recycle
                });
            }
            if i.key_pressed(Key::Enter) && t.selected.len() == 1 {
                return Some(Open(t.paths().remove(0)));
            }
            if m.ctrl && i.key_pressed(Key::A) {
                t.selected.extend(t.visible.iter().copied())
            }
            if i.events.iter().any(|e| matches!(e, Event::Cut)) || m.ctrl && i.key_pressed(Key::X) {
                return Some(Cut);
            }
            if i.events.iter().any(|e| matches!(e, Event::Copy)) {
                return Some(Copy);
            }
            if i.events.iter().any(
                |e| matches!(e,Event::Key{key:Key::V,pressed:false,modifiers,..} if modifiers.ctrl),
            ) {
                return Some(Paste);
            }
            None
        })
    }
    fn tab_strip(&self, ctx: &Context) -> Option<Action> {
        let mut action = None;
        let current = self.panes[self.active];
        let settings = self.appearance.is_some();
        ctx.data_mut(|d| d.remove::<usize>(egui::Id::new("hover-tab")));
        ctx.data_mut(|d| d.remove::<usize>(egui::Id::new("hover-archive")));
        egui::TopBottomPanel::top("tabs")
            .frame(
                Frame::new()
                    .inner_margin(6)
                    .fill(horizon::chrome(palette::current().layer(111))),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::horizontal()
                    .max_height(42.)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.;
                            for (j, t) in self.tabs.iter().enumerate() {
                                if let Some(op) = tab_chip(
                                    ui,
                                    TabChip::Folder(j, &t.at, t.position.pinned),
                                    !settings
                                        && !self.bin.active()
                                        && !self.shelf.active()
                                        && !self.devices.active()
                                        && !self.archive.active()
                                        && j == current,
                                ) {
                                    action = Some(op)
                                }
                            }
                            for (n, p) in self
                                .archive_tabs
                                .iter()
                                .chain(self.archive.active().then_some(&self.archive))
                                .enumerate()
                            {
                                if let Some(op) = tab_chip(
                                    ui,
                                    TabChip::Archive(n, &p.title()),
                                    n == self.archive_tabs.len(),
                                ) {
                                    action = Some(op);
                                }
                            }
                            if let Some(title) = self.devices.title() {
                                if let Some(op) =
                                    tab_chip(ui, TabChip::Device(title), self.devices.active())
                                {
                                    action = Some(op)
                                }
                            }
                            if self.bin.has_tab() {
                                if let Some(op) = tab_chip(ui, TabChip::Bin, self.bin.active()) {
                                    action = Some(op);
                                }
                            }
                            if self.shelf.tab != TabState::Closed {
                                if let Some(op) = tab_chip(ui, TabChip::Shelf, self.shelf.active())
                                {
                                    action = Some(op);
                                }
                            }
                            if settings || self.parked_settings.is_some() {
                                if let Some(op) = tab_chip(ui, TabChip::Settings, settings) {
                                    action = Some(op);
                                }
                            }
                            if explorer::tool(ui, "+", "New tab · Ctrl+T", 32., false).clicked() {
                                action = Some(Action::New)
                            }
                        })
                    });
            });
        if ctx.input(|i| !i.pointer.primary_down() || i.key_pressed(Key::Escape)) {
            ctx.data_mut(|d| d.remove::<usize>(egui::Id::new("tab-reorder")));
        }
        action
    }

    pub(crate) fn draw_inner(&mut self, ctx: &Context) {
        use Action::*;
        pointer::take(ctx);
        self.devices.poll(ctx);
        if !self.demo
            && (!self.pc_collapsed && !self.personal.sidebar_hidden
                || self.devices.open
                || self.panes.iter().any(|&i| self.tabs[i].home()) && !self.devices.active())
        {
            self.directory.update(ctx);
        }
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::new("desktop-blur"), self.frost.active);
            d.insert_temp(
                egui::Id::new("app-blur"),
                self.personal.frosted && (self.demo || self.frost.allowed),
            );
        });
        configure(
            ctx,
            self.graphite,
            self.personal.contrast || self.system_contrast,
            self.personal.glass,
            self.personal.opacity,
            self.personal.effective_accent(),
            self.personal.dark,
        );
        self.wallpaper.update(ctx);
        let prefs = self.personal;
        let desired = f32::from(prefs.scale) / 100.;
        let screen = ctx.screen_rect().size() * ctx.zoom_factor();
        let zoom = desired.min((screen.x / 850.).min(screen.y / 530.).max(1.));
        if (zoom - ctx.zoom_factor()).abs() > 0.005 {
            ctx.set_zoom_factor(zoom);
        }
        let font_changed = ctx.data_mut(|d| {
            let id = egui::Id::new("orbit-font");
            if d.get_temp::<u8>(id).unwrap_or_default() == prefs.font {
                false
            } else {
                d.insert_temp(id, prefs.font);
                true
            }
        });
        if font_changed {
            install_fonts(ctx, prefs.font);
        }
        ctx.data_mut(|d| {
            d.insert_temp(
                egui::Id::new("orbit-height"),
                [24_f32, 30., 39.][prefs.density as usize],
            )
        });
        horizon::backdrop(
            ctx,
            prefs.tint,
            prefs.scene,
            !self.devices.active()
                && !self.archive.active()
                && !self.shelf.active()
                && !self.bin.active()
                && self.panes.iter().any(|&i| self.tabs[i].home()),
        );
        let modal = self.print_panel.is_some()
            || self.hash_panel.is_some()
            || self.chooser.is_some()
            || self.approval.is_some()
            || self.disks.open
            || self.appearance.is_some()
            || self.devices.open
            || self.archive.modal()
            || self.finder.open
            || self.drive_menu.open
            || self.network.open
            || self.batch.open
            || self.compare.open
            || self.dialog.is_some()
            || self.context.is_some()
            || self.details.is_some()
            || self.commands.open
            || self.search.open
            || self.workspaces.open
            || self.favorites.visible;
        if modal
            || ctx.wants_keyboard_input()
            || ctx.input(|i| i.pointer.any_pressed() || !i.focused)
        {
            for &id in &self.panes {
                self.tabs[id].jump = Default::default();
            }
        }
        let special = self.archive.active()
            || self.devices.active()
            || self.bin.active()
            || self.shelf.active();
        let mut action = if !modal && !special && !ctx.memory(|m| m.any_popup_open()) {
            self.keys(ctx)
        } else {
            None
        };
        let current = self.panes[self.active];
        let active = &self.tabs[current];
        if let Some(op) = titlebar::header(self, ctx, active, modal && self.appearance.is_none()) {
            action = Some(op);
        }
        titlebar::controls(ctx);
        if self.appearance.is_some() {
            let op = self.tab_strip(ctx).or(action).or_else(|| {
                ctx.input(|i| {
                    if i.modifiers.ctrl && !i.modifiers.shift && i.key_pressed(Key::W) {
                        Some(CloseSettings)
                    } else if i.modifiers.ctrl && i.key_pressed(Key::T) {
                        Some(if i.modifiers.shift { Reopen } else { New })
                    } else {
                        None
                    }
                })
            });
            if !self.settings_picker_open() {
                if let Some(op) = op {
                    match op {
                        Tab(_) | New | Duplicate(_) | Reopen => {
                            self.park_settings();
                            self.act(op, ctx);
                        }
                        CloseSettings => self.close_settings(),
                        PinTab(_) | MoveTab(..) | Close(_) | OpenBin | CloseBin | Shelf
                        | ArchiveTab(_) | CloseArchive(_) | DeviceTab | CloseDevice
                        | CloseShelf => self.act(op, ctx),
                        _ => {}
                    }
                    ctx.request_repaint();
                }
            }
            if self.appearance.is_some() {
                self.appearance_ui(ctx);
            }
            self.quick_window(ctx);
            return;
        }
        if !special {
            egui::TopBottomPanel::bottom("status")
                .frame(
                    Frame::new()
                        .fill(horizon::chrome(palette::current().layer(214)))
                        .inner_margin(7),
                )
                .show(ctx, |ui| {
                    if let Some(job) = self.jobs.iter().find(|job| job.report.is_none()) {
                        ui.horizontal(|ui| {
                            let count = self.jobs.iter().filter(|j| j.report.is_none()).count();
                            if ui.button(format!("Operations ({count})")).clicked() {
                                action = Some(Operations);
                            }
                            ui.vertical(|ui| job_progress(ui, job));
                        });
                    }
                    if self.busy {
                        if let Some((counter, total)) = &self.delete_progress {
                            let done = counter.load(Relaxed);
                            let label =
                                format!("Deleting permanently… {done} of {total} selected items");
                            crate::progress::bar(
                                ui,
                                &label,
                                done,
                                if *total > 1 { *total } else { 0 },
                                true,
                            );
                        } else {
                            crate::progress::bar(ui, self.busy_label, 0, 0, true);
                        }
                    }
                    let status = if let Some(prefix) = active.jump.status(ctx) {
                        prefix
                    } else if self.busy {
                        self.busy_label.to_string()
                    } else if !self.notice.is_empty() {
                        self.notice.clone()
                    } else if active.home() {
                        "Home    /    Favorites and drives".into()
                    } else {
                        format!(
                            "{} items     •     {} selected        {}",
                            active.visible.len(),
                            active.selected.len(),
                            active.at.display()
                        )
                    };
                    ui.horizontal(|ui| {
                        if cmd(
                            ui,
                            "\u{e740}",
                            if self.focus_mode {
                                "Exit focus   F11"
                            } else {
                                "Focus   F11"
                            },
                            if self.focus_mode { 135. } else { 105. },
                            self.focus_mode,
                        )
                        .clicked()
                        {
                            action = Some(FocusMode);
                        }
                        if ui
                            .button(RichText::new("Commands   Ctrl+K").color(accent()))
                            .clicked()
                        {
                            action = Some(Commands);
                        }
                        if ui
                            .button(format!("Shelf  {}", self.shelf.items.len()))
                            .clicked()
                        {
                            action = Some(Shelf);
                        }
                        if self.panes.len() == 2 {
                            if ui.button("Compare").clicked() {
                                action = Some(Compare);
                            }
                            if ui
                                .selectable_label(
                                    self.compare.synced(),
                                    if self.compare.synced() {
                                        "Linked"
                                    } else {
                                        "Link panes"
                                    },
                                )
                                .clicked()
                            {
                                action = Some(LinkPanes);
                            }
                        }
                        let status_row = ui.add(
                            egui::Label::new(RichText::new(&status).size(13.).color(
                                if self.notice.is_empty() {
                                    muted()
                                } else {
                                    ink()
                                },
                            ))
                            .truncate(),
                        );
                        ctx.accesskit_node_builder(status_row.id, |node| {
                            node.set_live(egui::accesskit::Live::Polite);
                            if let Some((pos, row)) = active.cursor.and_then(|pos| {
                                Some((pos, active.rows.get(*active.visible.get(pos)?)?))
                            }) {
                                node.set_label(format!(
                                    "{}, {}. {} of {}. {}",
                                    row.name,
                                    if row.dir { "Folder" } else { &row.kind },
                                    pos + 1,
                                    active.visible.len(),
                                    status
                                ));
                            }
                        });
                    });
                });
        }
        let (sidebar_width, preview_width) = pane_sizes::widths(ctx.screen_rect().width(), self);
        if !self.personal.sidebar_hidden && !self.focus_mode {
            egui::SidePanel::left("sidebar")
                .exact_width(sidebar_width)
                .resizable(false)
                .frame(
                    Frame::new()
                        .fill(horizon::sidebar_fill(prefs.tint))
                        .inner_margin(11),
                )
                .show(ctx, |ui| {
                    sidebar::scroll_style(ui);
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        if cmd(
                            ui,
                            "\u{e80f}",
                            "Home",
                            ui.available_width(),
                            !special && active.home(),
                        )
                        .clicked()
                        {
                            action = Some(Open(HOME.into()))
                        }
                        use sidebar::Glyph;
                        let mut tools = false;
                        let selected = if special {
                            Path::new("")
                        } else {
                            active.at.as_path()
                        };
                        for section in
                            crate::personalization::customize::visible(&prefs.custom.sidebar)
                        {
                            if matches!(section, 2 | 3) && !tools {
                                sidebar::heading(ui, "TOOLS");
                            }
                            tools = matches!(section, 2 | 3);
                            match section {
                                1 => {
                                    if horizon::section_header(ui, "Favorites") {
                                        action = Some(Favorites);
                                    }
                                    if let Some(op) = horizon::pins(ui, &self.favorites, &active.at)
                                    {
                                        action = Some(op);
                                    }

                                    {
                                        if self
                                            .favorites
                                            .pins
                                            .iter()
                                            .any(|p| p.lower && p.icon != 6)
                                        {
                                            ui.separator();
                                        }
                                        for pin in self
                                            .favorites
                                            .pins
                                            .iter()
                                            .filter(|p| p.lower && p.icon != 6)
                                        {
                                            let b = cmd(
                                                ui,
                                                PIN_ICONS[pin.icon],
                                                &pin.title,
                                                168.,
                                                active.at == pin.path,
                                            )
                                            .on_hover_text(pin.path.display().to_string());
                                            if let Some(a) = favorite_action(b, &pin.path) {
                                                action = Some(a)
                                            }
                                        }
                                    }
                                }
                                2 => {
                                    if sidebar::row(
                                        ui,
                                        Glyph::Bin,
                                        "Recycle Bin",
                                        self.bin.active(),
                                        "",
                                    )
                                    .clicked()
                                    {
                                        action = Some(OpenBin);
                                    }
                                }
                                3 => {
                                    let count = if self.shelf.items.is_empty() {
                                        String::new()
                                    } else {
                                        self.shelf.items.len().to_string()
                                    };
                                    if sidebar::row(
                                        ui,
                                        Glyph::Shelf,
                                        "Shelf",
                                        self.shelf.active(),
                                        &count,
                                    )
                                    .clicked()
                                    {
                                        action = Some(Shelf);
                                    }
                                }
                                4 => {
                                    sidebar::heading(ui, "DEVICES");
                                    let pc = sidebar::row(ui, Glyph::Pc, "This PC", false, "");
                                    let mut arrow = pc.clone();
                                    arrow.rect.set_width(20.);
                                    sidebar::chevron(ui, &arrow, !self.pc_collapsed);
                                    if pc.clicked() {
                                        self.pc_collapsed = !self.pc_collapsed;
                                    }
                                    if !self.pc_collapsed {
                                        if sidebar::row(
                                            ui,
                                            Glyph::Phone,
                                            "Portable devices",
                                            self.devices.active() && self.devices.title().is_none(),
                                            "",
                                        )
                                        .clicked()
                                        {
                                            action = Some(Devices);
                                        }
                                        for d in self.directory.items.iter().filter(|d| !d.disk()) {
                                            let (b, _) = sidebar::Storage {
                                                name: &d.name,
                                                path: None,
                                                cap: d.free.zip(d.size),
                                                current: self.devices.displaying(d),
                                                status: "Portable device",
                                                disk: false,
                                            }
                                            .draw(ui);
                                            if b.clicked() {
                                                action = Some(Device(d.clone()));
                                            }
                                        }
                                        {
                                            ui.push_id("cloud-sidebar", |ui| {
                                                let profile = self
                                                    .favorites
                                                    .pins
                                                    .iter()
                                                    .filter(|pin| pin.icon == 6)
                                                    .map(|pin| {
                                                        let name = if pin.title == "Profile" {
                                                            pin.path
                                                                .file_name()
                                                                .and_then(|n| n.to_str())
                                                                .unwrap_or(&pin.title)
                                                        } else {
                                                            &pin.title
                                                        };
                                                        (&pin.path, name, true)
                                                    });
                                                let cloud = self
                                                    .clouds
                                                    .iter()
                                                    .filter(|_| self.personal.show_cloud)
                                                    .map(|root| {
                                                        (&root.path, root.name.as_str(), false)
                                                    });
                                                let mut personal = profile
                                                    .chain(cloud)
                                                    .filter(|(p, _, profile)| {
                                                        *profile
                                                            || !self.drive_menu.hidden.contains(*p)
                                                    })
                                                    .peekable();
                                                if personal.peek().is_some() {
                                                    sidebar::heading(ui, "PERSONAL");
                                                }
                                                for (p, name, is_profile) in personal {
                                                    let icon = if is_profile {
                                                        Glyph::User
                                                    } else if name.to_lowercase().contains("proton")
                                                    {
                                                        Glyph::Proton
                                                    } else {
                                                        Glyph::Cloud
                                                    };
                                                    let (b, arrow) = sidebar::root(
                                                        ui,
                                                        p,
                                                        name,
                                                        icon,
                                                        selected == p,
                                                    );
                                                    self.cloud_tree.arrow(ui, arrow, p, self.demo);
                                                    let click = if is_profile {
                                                        favorite_action
                                                    } else {
                                                        drive_action
                                                    };
                                                    if let Some(op) = click(b, p) {
                                                        action = Some(op);
                                                    }
                                                    if let Some(op) = self.cloud_tree.rows(
                                                        ui,
                                                        p,
                                                        selected,
                                                        self.demo,
                                                        1,
                                                        icon.color(),
                                                    ) {
                                                        action = Some(op);
                                                    }
                                                }
                                            });
                                        }
                                        let mut drives = self
                                            .drives
                                            .iter()
                                            .filter(|(p, _, _, _)| {
                                                !self.drive_menu.hidden.contains(p)
                                            })
                                            .peekable();
                                        let mut disks = self
                                            .directory
                                            .items
                                            .iter()
                                            .filter(|d| {
                                                d.disk()
                                                    && !self.drives.iter().any(
                                                        |(_, _, _, label)| {
                                                            label.eq_ignore_ascii_case(&d.name)
                                                        },
                                                    )
                                            })
                                            .peekable();
                                        if drives.peek().is_some()
                                            || disks.peek().is_some()
                                            || !self.drive_menu.hidden.is_empty()
                                        {
                                            sidebar::heading(ui, "DRIVES");
                                        }
                                        if !self.drive_menu.hidden.is_empty()
                                            && ui.small_button("Show hidden drives").clicked()
                                        {
                                            action = Some(ResetDrives);
                                        }
                                        for (p, net, local_capacity, name) in drives {
                                            let state = self.probes.state(p);
                                            let cap = if *net {
                                                state.capacity()
                                            } else {
                                                *local_capacity
                                            };
                                            let (b, arrow) = sidebar::Storage {
                                                name,
                                                path: Some(p),
                                                cap,
                                                current: selected == p,
                                                status: if *net {
                                                    state.label()
                                                } else {
                                                    "Capacity unavailable"
                                                },
                                                disk: true,
                                            }
                                            .draw(ui);
                                            self.drive_tree.arrow(ui, arrow, p, self.demo);
                                            if let Some(op) = drive_action(b, p) {
                                                action = Some(op);
                                            }
                                            if let Some(op) = self.drive_tree.rows(
                                                ui,
                                                p,
                                                selected,
                                                self.demo,
                                                1,
                                                Glyph::Disk.color(),
                                            ) {
                                                action = Some(op);
                                            }
                                        }
                                        for d in disks {
                                            let (b, _) = sidebar::Storage {
                                                name: &d.name,
                                                path: None,
                                                cap: d.free.zip(d.size),
                                                current: self.devices.displaying(d),
                                                status: "Portable storage",
                                                disk: true,
                                            }
                                            .draw(ui);
                                            if b.clicked() {
                                                action = Some(Device(d.clone()));
                                            }
                                        }
                                    }
                                }
                                _ => {
                                    if horizon::section_header(ui, "Network") {
                                        action = Some(AddNetwork);
                                    }
                                    for (name, p) in self.network.locations() {
                                        if self.drive_menu.hidden.contains(p) {
                                            continue;
                                        }
                                        let state = self.probes.state(p);
                                        let b = cmd(ui, "\u{e968}", name, 166., active.at == p)
                                            .on_hover_text(format!(
                                                "{} · {}",
                                                p.display(),
                                                state.label()
                                            ));
                                        ui.painter().circle_filled(
                                            b.rect.right_center() - vec2(4., 0.),
                                            3.5,
                                            if state.online() {
                                                C::from_rgb(99, 212, 159)
                                            } else if state.retryable() {
                                                C::GOLD
                                            } else {
                                                muted()
                                            },
                                        );
                                        if let Some(op) = drive_action(b, p) {
                                            action = Some(op);
                                        }
                                    }
                                }
                            }
                        }
                    });
                    if !modal {
                        pane_sizes::edge(ui, true, &mut self.personal.sidebar_width, sidebar_width);
                    }
                });
        }
        if !self.focus_mode || special {
            action = self.tab_strip(ctx).or(action);
        }
        if self.archive.active() {
            if self.preview && self.archive.can_preview() && ctx.available_rect().width() > 800. {
                egui::SidePanel::right("preview")
                    .exact_width(preview_width.min(ctx.available_rect().width() * 0.38))
                    .resizable(false)
                    .frame(panel())
                    .show(ctx, |ui| {
                        small(ui, "PREVIEW");
                        self.preview_body(ui);
                    });
            }
            self.archive_tab(ctx, action);
            return;
        }
        if self.devices.active() {
            if self.preview {
                egui::SidePanel::right("preview")
                    .exact_width(preview_width)
                    .resizable(false)
                    .frame(panel())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            small(ui, "PREVIEW");
                            if ui.small_button("Quick Look  F3").clicked() {
                                action = Some(QuickLook);
                            }
                        });
                        self.preview_body(ui);
                        if !modal {
                            pane_sizes::edge(
                                ui,
                                false,
                                &mut self.personal.preview_width,
                                preview_width,
                            );
                        }
                    });
            }
            self.device_tab(ctx, action);
            self.quick_window(ctx);
            return;
        }
        if special {
            self.drag = None;
            let shelf = self.shelf.active();
            action = action.or_else(|| {
                ctx.input(|i| {
                    if !i.modifiers.ctrl || i.modifiers.alt {
                        return None;
                    }
                    if i.modifiers.shift {
                        if i.key_pressed(Key::T) {
                            return Some(Reopen);
                        }
                        return i.key_pressed(Key::S).then_some(Shelf);
                    }
                    [
                        (Key::W, if shelf { CloseShelf } else { CloseBin }),
                        (Key::T, New),
                        (Key::Comma, Personalize),
                    ]
                    .into_iter()
                    .find_map(|(key, action)| i.key_pressed(key).then_some(action))
                })
            });
            let locked = self.busy || self.transferring();
            let reviewing = self.bin.reviewing();
            let intent = egui::CentralPanel::default()
                .frame(panel())
                .show(ctx, |ui| {
                    if shelf {
                        self.shelf_ui(ui);
                        ctx.input(|i| {
                            i.key_pressed(Key::Escape)
                                || i.modifiers.alt && i.key_pressed(Key::ArrowLeft)
                        })
                        .then_some(Back)
                    } else {
                        self.bin.draw(ui, self.demo, locked)
                    }
                })
                .inner;
            if !self.bin.writing && !reviewing && !self.bin.reviewing() && self.dialog.is_none() {
                if let Some(op) = intent.or(action) {
                    match op {
                        Refresh if !shelf => self.bin.refresh(ctx, self.demo),
                        ArchiveTab(_) | CloseArchive(_) | DeviceTab | CloseDevice
                        | ToggleSidebar | FocusMode | OpenBin | CloseBin | Close(_)
                        | CloseSettings | CloseShelf | Shelf | Personalize => self.act(op, ctx),
                        _ => {
                            self.shelf.park();
                            self.bin.park();
                            if !matches!(op, Back) {
                                self.act(op, ctx);
                            }
                        }
                    }
                    ctx.request_repaint();
                }
            }
            return;
        }
        if self.preview_visible() {
            egui::SidePanel::right("preview")
                .exact_width(preview_width)
                .resizable(false)
                .frame(panel())
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        small(ui, "PREVIEW");
                        if ui.small_button("Quick Look  F3").clicked() {
                            action = Some(QuickLook);
                        }
                    });
                    self.preview_body(ui);
                    if !modal {
                        pane_sizes::edge(
                            ui,
                            false,
                            &mut self.personal.preview_width,
                            preview_width,
                        );
                    }
                });
        }
        let released = ctx.input(|i| i.pointer.primary_released());
        let mut drop_at = None;
        egui::CentralPanel::default()
            .frame(Frame::new().inner_margin(6))
            .show(ctx, |ui| {
                let mut cols = pane_sizes::columns(ui, self.panes.len(), &mut self.personal.split);
                for (slot, ui) in cols.iter_mut().enumerate() {
                    let id = self.panes[slot];
                    let t = &mut self.tabs[id];
                    let bounds = ui.max_rect();
                    let over = ctx.pointer_hover_pos().is_some_and(|p| {
                        bounds.contains(p) && ctx.layer_id_at(p) == Some(ui.layer_id())
                    });
                    if !modal && over && ctx.input(|i| i.pointer.any_pressed()) {
                        self.active = slot;
                    }
                    if over {
                        drop_at = Some(slot);
                    }
                    let edge = if t.home() && self.panes.len() == 1 && !palette::current().contrast
                    {
                        C::TRANSPARENT
                    } else if self.panes.len() > 1 && slot == self.active {
                        accent()
                    } else {
                        frost(32)
                    };
                    let mut op = None;
                    ui.push_id(id, |ui| {
                        let surface = if t.home() {
                            Frame::new()
                                .inner_margin(if bounds.width() > 720. { 25 } else { 10 })
                                .corner_radius(16)
                                .fill(horizon::chrome(if self.panes.len() > 1 { 124 } else { 0 }))
                        } else {
                            panel()
                        };
                        surface.stroke(Stroke::new(1_f32, edge)).show(ui, |ui| {
                            ui.set_min_size(ui.available_size());
                            if t.home() {
                                let focus = if self.active == slot {
                                    self.focus.take()
                                } else {
                                    None
                                };
                                op = horizon::launcher(ui, &mut t.launcher, focus, &prefs.custom);
                            } else {
                                ui.horizontal(|ui| {
                                    let slim = ui.available_width() < 330.;
                                    let wide = ui.available_width() >= 925.;
                                    let tiny = ui.available_width() < 170.;
                                    for (icon, title, act) in [
                                        ("\u{e72b}", "Back", Back),
                                        ("\u{e72a}", "Forward", Forward),
                                        ("\u{e74a}", "Parent", Up),
                                        ("\u{e72c}", "Refresh", Refresh),
                                    ] {
                                        if tiny
                                            || (self.panes.len() == 1
                                                && !self.focus_mode
                                                && title != "Parent")
                                            || slim && (title == "Forward" || title == "Refresh")
                                        {
                                            continue;
                                        }
                                        if cmd(ui, icon, title, 31., false).clicked() {
                                            op = Some(act)
                                        }
                                    }

                                    let focus = self.active == slot && self.focus == Some(Key::L);
                                    if focus {
                                        self.focus = None;
                                    }
                                    let width = (ui.available_width()
                                        - if wide { 555. } else { 0. })
                                    .max(30.);
                                    if let Some(a) = path_bar(
                                        ui,
                                        t,
                                        width,
                                        focus,
                                        &self.recent_locations,
                                        &self.drives,
                                    ) {
                                        op = Some(a);
                                    }
                                    if wide {
                                        if let Some(a) = folder_bar::bar(
                                            ui,
                                            t,
                                            self.preview,
                                            self.panes.len() > 1,
                                        ) {
                                            op = Some(a);
                                        }
                                    }
                                });
                                ui.add_space(6.);
                                let folder_tools = !t.home() && ui.available_width() < 925.;
                                if folder_tools && ui.available_width() < 390. {
                                    if let Some(a) =
                                        folder_bar::bar(ui, t, self.preview, self.panes.len() > 1)
                                    {
                                        op = Some(a);
                                    }
                                }
                                ui.horizontal(|ui| {
                                    let w = ui.available_width();
                                    let filter = if folder_tools && w >= 390. {
                                        let f = (w - 560.).clamp(128., 250.);
                                        let tools = (w - f - 9.).max(120.);
                                        ui.allocate_ui_with_layout(
                                            vec2(tools, 34.),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                if let Some(a) = folder_bar::bar(
                                                    ui,
                                                    t,
                                                    self.preview,
                                                    self.panes.len() > 1,
                                                ) {
                                                    op = Some(a);
                                                }
                                            },
                                        );
                                        ui.available_width().min(f)
                                    } else if folder_tools {
                                        w
                                    } else {
                                        let f = (w * 0.49).min(250.);
                                        let (heading, _) = ui.allocate_exact_size(
                                            vec2((w - f - 9.).max(20.), 32.),
                                            Sense::hover(),
                                        );
                                        ui.painter()
                                            .with_clip_rect(heading.intersect(ui.clip_rect()))
                                            .text(
                                                heading.left_center(),
                                                Align2::LEFT_CENTER,
                                                label(&t.at),
                                                FontId::proportional(21.),
                                                ink(),
                                            );
                                        f
                                    };
                                    let hint = "Filter files";
                                    let r = ui.add_sized(
                                        [filter, 30.],
                                        egui::TextEdit::singleline(&mut t.query)
                                            .margin(vec2(8., 6.))
                                            .hint_text(hint),
                                    );
                                    if self.active == slot && self.focus == Some(Key::F) {
                                        r.request_focus();
                                        self.focus = None
                                    }
                                    if r.changed() {
                                        t.filter()
                                    }
                                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                                        t.query.clear();
                                        t.filter()
                                    }
                                    if r.lost_focus()
                                        && ui.input(|i| i.key_pressed(Key::Enter))
                                        && !t.visible.is_empty()
                                    {
                                        t.select(0, false, false)
                                    }
                                });
                            }
                            if let Some(shared) = crate::desktop::public_for(&t.at) {
                                ui.horizontal_wrapped(|ui| {
                                    if ui.small_button("Recycle Bin").clicked() {
                                        op = Some(OpenBin)
                                    }
                                    if ui
                                        .small_button("Public Desktop")
                                        .on_hover_text("Manage shared items for all users")
                                        .clicked()
                                    {
                                        op = Some(Open(shared.to_owned()))
                                    }
                                    if ui
                                        .add_enabled(
                                            t.pending.is_none(),
                                            egui::Checkbox::new(
                                                &mut t.desktop_hidden,
                                                "Show hidden",
                                            ),
                                        )
                                        .changed()
                                    {
                                        op = Some(Refresh)
                                    }
                                });
                            }
                            ui.add_space(9.);
                            if let Some(req) = &t.request {
                                if !req.automatic {
                                    ui.horizontal(|ui| {
                                        crate::progress::busy(ui);
                                        if ui.small_button("Cancel").clicked() {
                                            op = Some(StopListing);
                                        }
                                        ui.add(
                                            egui::Label::new(format!(
                                                "Opening {}",
                                                req.path.display()
                                            ))
                                            .truncate(),
                                        );
                                    });
                                }
                            } else if let Some((path, _)) = &t.retry {
                                ui.horizontal(|ui| {
                                    if ui.button("Retry").clicked() {
                                        op = Some(RetryListing);
                                    }
                                    if !t.unavailable && ui.small_button("Dismiss").clicked() {
                                        op = Some(DismissRetry);
                                    }
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "Unavailable · {}",
                                                path.display()
                                            ))
                                            .color(ui.visuals().warn_fg_color),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(path.display().to_string());
                                });
                            }
                            let content_rect = ui.available_rect_before_wrap();
                            let body = if t.home() {
                                dashboard(
                                    ui,
                                    if t.launcher.mode == horizon::Mode::Locations {
                                        &t.launcher.filter
                                    } else {
                                        ""
                                    },
                                    &self.favorites,
                                    if self.personal.show_cloud {
                                        &self.clouds
                                    } else {
                                        &[]
                                    },
                                    &self.drives,
                                    &self.network,
                                    &self.probes,
                                    &self.directory.items,
                                    &prefs.custom,
                                )
                            } else {
                                if !palette::current().contrast {
                                    self.wallpaper.paint(ui, content_rect);
                                }
                                details::media::update(ctx, t);
                                if t.layout == 0 {
                                    let cloud = crate::cloud::contains(&self.clouds, &t.at);
                                    listing(
                                        ui,
                                        t,
                                        &mut self.drag,
                                        id,
                                        cloud,
                                        if !self.personal.folder_sizes
                                            || self.busy
                                            || self.dialog.is_some()
                                            || cloud
                                        {
                                            details::Mode::Off
                                        } else if self.demo {
                                            details::Mode::Demo
                                        } else if browse::remote(&t.at, &self.drives) {
                                            details::Mode::IndexOnly
                                        } else {
                                            details::Mode::Local
                                        },
                                    )
                                } else if t.layout == 3 && t.at.is_absolute() {
                                    layouts::miller::show(ui, t, &mut self.drag, id)
                                } else {
                                    layouts::listing(ui, t, &mut self.drag, id)
                                }
                            };

                            if body.is_some() {
                                op = body
                            } else if !t.home()
                                && over
                                && ui.input(|i| i.pointer.secondary_clicked())
                            {
                                if let Some(pos) = ctx
                                    .pointer_interact_pos()
                                    .filter(|p| content_rect.contains(*p))
                                    .filter(|p| {
                                        t.layout != 3
                                            || ui
                                                .data(|d| {
                                                    d.get_temp::<Rect>(ui.make_persistent_id((
                                                        "current-column-area",
                                                        id,
                                                    )))
                                                })
                                                .is_some_and(|r| r.contains(*p))
                                    })
                                {
                                    op = Some(Background(pos))
                                }
                            }
                        })
                    });
                    if !modal && op.is_some() {
                        self.active = slot;
                        action = op
                    }
                }
            });
        if modal {
            self.drag = None;
        }
        let folder = pointer::take(ctx);
        let external: Vec<_> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if modal || ctx.input(|i| i.key_pressed(Key::Escape) || !i.focused) {
            self.drag = None;
        }
        let internal = if released {
            self.drag.take().filter(|(index, paths)| {
                self.tabs
                    .get(*index)
                    .is_some_and(|tab| tab.paths() == *paths)
            })
        } else {
            None
        };
        let can_move = |source: usize| {
            self.tabs
                .get(source)
                .is_some_and(|tab| !desktop::shared_selected(tab))
        };
        let mode = |source: usize| {
            ctx.input(|i| {
                if !can_move(source) || i.modifiers.ctrl {
                    Some(Mode::Copy)
                } else if i.modifiers.alt {
                    None
                } else if i.modifiers.shift {
                    Some(Mode::Move)
                } else {
                    Some(Mode::Copy)
                }
            })
        };
        let hovered_tab = ctx
            .data_mut(|d| d.remove_temp::<usize>(egui::Id::new("hover-tab")))
            .filter(|&i| i < self.tabs.len());
        let destination = |from: Option<usize>| {
            if let Some(j) = hovered_tab.or_else(|| drop_at.map(|slot| self.panes[slot])) {
                let t = &self.tabs[j];
                if t.pending.is_some() || t.unavailable {
                    return None;
                }
                if hovered_tab.is_some() {
                    return (!t.home() && Some(j) != from).then(|| t.at.clone());
                }
            }
            folder.clone().or_else(|| {
                let slot = drop_at?;
                let tab = self.panes[slot];
                (Some(tab) != from && !self.tabs[tab].home()).then(|| self.tabs[tab].at.clone())
            })
        };
        if !modal {
            if let Some((from, paths)) = internal {
                let archive = ctx.data(|d| d.get_temp::<usize>(egui::Id::new("hover-archive")));
                if let Some(n) = archive.filter(|&n| n < self.archive_tabs.len()) {
                    self.activate_archive(n);
                    self.archive.add_paths(paths, ctx);
                    ctx.request_repaint();
                } else if let Some(dest) = destination(Some(from)) {
                    if let Some(slot) = drop_at {
                        self.active = slot;
                    }
                    action = Some(IntoFolder(paths, dest, mode(from)));
                }
            } else if !external.is_empty() {
                if let Some(dest) = destination(None) {
                    if let Some(slot) = drop_at {
                        self.active = slot;
                    }
                    action = Some(IntoFolder(external, dest, Some(Mode::Copy)))
                } else if drop_at.is_none() && hovered_tab.is_none() && !self.tabs[current].home() {
                    action = Some(Drop(external))
                }
            } else if let Some((from, paths)) = &self.drag {
                pointer::card(
                    ctx,
                    paths,
                    destination(Some(*from)).as_deref(),
                    mode(*from),
                    can_move(*from),
                );
                if !ctx.input(|i| i.pointer.primary_down()) {
                    self.drag = None
                }
            } else if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
                let paths: Vec<_> = ctx.input(|i| {
                    i.raw
                        .hovered_files
                        .iter()
                        .filter_map(|f| f.path.clone())
                        .collect()
                });
                pointer::card(
                    ctx,
                    &paths,
                    destination(None).as_deref(),
                    Some(Mode::Copy),
                    false,
                );
            }
        }
        let spring = if !modal
            && action.is_none()
            && !released
            && (self.drag.is_some() || ctx.input(|i| !i.raw.hovered_files.is_empty()))
        {
            hovered_tab
                .filter(|&j| j != current)
                .map(navigation::Hover::Tab)
                .or_else(|| Some(navigation::Hover::Folder(self.panes[drop_at?], folder?)))
        } else {
            None
        };
        self.spring_open(spring, ctx);
        if self.operations {
            let can_undo = !self.busy && !self.transferring();
            if let Some(op) = operations_window(ctx, &self.jobs, &mut self.workers, can_undo) {
                action = Some(op);
            }
        }
        if !modal {
            if let Some(a) = action {
                self.act(a, ctx);
                ctx.request_repaint();
            }
        }
        self.quick_window(ctx);
        if self.dialog.is_none() {
            if let Some(panel) = self.print_panel.as_mut() {
                if panel.show(ctx, &mut self.notice) {
                    self.print_panel = None;
                }
            } else if self.hash_panel.is_some() {
                self.hash_ui(ctx);
            } else if self.chooser.is_some() {
                self.chooser_ui(ctx);
            } else if self.disks.open {
                self.disks_ui(ctx);
            } else if self.devices.open {
                self.device_chooser(ctx);
            } else if self.archive.open {
                self.archive_ui(ctx);
            } else if self.finder.open {
                self.indexed_ui(ctx);
            } else if self.drive_menu.open {
                self.drive_menu_ui(ctx);
            } else if self.network.open {
                self.network_ui(ctx);
            } else if self.compare.open {
                self.compare_ui(ctx);
            } else if self.batch.open {
                self.batch_ui(ctx);
            } else if self.context.is_some() {
                self.context_ui(ctx);
            } else if self.details.is_some() {
                self.details_ui(ctx);
            } else if self.commands.open {
                self.commands_ui(ctx);
            } else if self.search.open {
                self.search_ui(ctx);
            } else if self.workspaces.open {
                self.workspaces_ui(ctx);
            } else if self.favorites.visible {
                self.favorites_ui(ctx);
            }
        }
        if let Some(dialog) = self.dialog.as_mut() {
            if let Some(Change::CheckingDelete(rx)) = &dialog.op {
                match rx.try_recv() {
                    Ok(Ok(plan)) => dialog.op = Some(Change::Permanent(plan)),
                    Err(mpsc::TryRecvError::Empty) => {
                        ctx.request_repaint_after(std::time::Duration::from_millis(100))
                    }
                    other => {
                        dialog.title = "Cannot delete selection".into();
                        dialog.detail = match other {
                            Ok(Err(e)) => e,
                            _ => "Selection check stopped.".into(),
                        };
                        dialog.op = None;
                    }
                }
            }
            let mut cancel = false;
            let mut accept = false;
            egui::Modal::new(egui::Id::new("confirm")).show(ctx, |ui| {
                ui.set_width(385.);
                ui.heading(&dialog.title);
                let transfer = matches!(&dialog.op, Some(Change::Transfer(..)));
                egui::ScrollArea::vertical()
                    .max_height(if transfer { 84. } else { 235. })
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(dialog.detail.as_str()).wrap());
                    });
                let mut confirm = match &dialog.op {
                    Some(Change::Print(..))=>"Print",
                    Some(Change::Owner(_))=>"Take ownership",
                    Some(Change::Cloud(_, true)) => "Keep on device",
                    Some(Change::Cloud(_, false)) => "Free up space",
                    _ => "Confirm",
                };
                if let Some(Change::Transfer(_, _, mode, policy)) = &mut dialog.op {
                    if dialog.title == "Choose a transfer action" {
                        ui.horizontal(|ui| {
                            ui.selectable_value(mode, Mode::Copy, "Copy");
                            ui.selectable_value(mode, Mode::Move, "Move");
                        });
                    }
                    confirm = transfer_name(mode);
                    ui.label(
                        RichText::new("Name conflicts · folders are never merged")
                            .strong()
                            .color(accent()),
                    );
                    ui.radio_value(policy, Policy::Fail, "Stop on conflict");
                    ui.radio_value(
                        policy,
                        Policy::Skip,
                        "Skip the entire conflicting file or folder",
                    );
                    ui.radio_value(
                        policy,
                        Policy::KeepBoth,
                        "Keep both by adding a number, e.g. File (2).txt",
                    );
                    let note = match mode {
                        Mode::Move => concat!(
                            "Across drives, MonkeyRoam verifies the copy and keeps a backup on the ",
                            "source drive. This does not free space there. Cancelling leaves ",
                            "completed moves in their new location."
                        ),
                        Mode::Copy => concat!(
                            "Copying leaves the originals in place. ",
                            "Cancelling keeps completed copies."
                        ),
                    };
                    ui.label(RichText::new(note).size(14.).color(muted()));
                } else if matches!(&dialog.op, Some(Change::Undo(..))) {
                    confirm = "Undo";
                }
                ui.add_space(6.);
                if let Some(Change::Document(_, template, destination)) = &mut dialog.op {
                    if template.1 == "lnk" {
                        ui.label("Shortcut target");
                        ui.add_sized(
                            [374., 32.],
                            egui::TextEdit::singleline(destination)
                                .hint_text("Full file or folder path"),
                        );
                    }
                    ui.label(format!("Name (.{} added automatically)", template.1));
                    confirm = "Create";
                }
                if let Some(name) = &mut dialog.edit {
                    let r = ui.add_sized([374., 32.], egui::TextEdit::singleline(name));
                    if dialog.first {
                        r.request_focus()
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        accept = true
                    }
                }
                ui.horizontal(|ui| {
                    if ui
                        .button(if dialog.op.is_some() {
                            "Cancel"
                        } else {
                            "Close"
                        })
                        .clicked()
                    {
                        cancel = true
                    }
                    if matches!(dialog.op, Some(Change::CheckingDelete(_))) {
                        crate::progress::busy(ui);
                        ui.weak("Checking selection…");
                    } else if matches!(dialog.op, Some(Change::Permanent(_))) {
                        let button = egui::Button::new(
                            RichText::new("Delete permanently").color(C::WHITE).strong(),
                        )
                        .fill(C::from_rgb(174, 43, 57));
                        accept = ui.add(button).clicked();
                    } else if dialog.op.is_some() && ui.button(confirm).clicked() {
                        accept = true
                    }
                });
            });
            dialog.first = false;
            if cancel || ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.dialog = None
            } else if accept {
                self.confirm(ctx)
            }
        }
    }
}
#[cfg(test)]
mod breadcrumb_tests {
    use super::*;
    #[test]
    fn ancestor_click_and_ctrl_l_edit_address() {
        let ctx = Context::default();
        theme(&ctx);
        let mut tab = Tab::new(r"C:\Studio\Music".into());
        let mut frame = |focus, events| {
            let mut action = None;
            let out = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        action = path_bar(ui, &mut tab, 410., focus, &Default::default(), &[]);
                    });
                },
            );
            (out, action)
        };
        let (out, _) = frame(false, vec![]);
        let p = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Studio" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        for pressed in [true, false] {
            let (_, a) = frame(
                false,
                vec![
                    Event::PointerMoved(p),
                    Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
            if !pressed {
                assert!(matches!(a,Some(Action::Open(path)) if path==Path::new(r"C:\Studio")));
            }
        }
        let pos = pos2(330., 24.);
        frame(false, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                false,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        frame(false, vec![]);
        assert!(
            ctx.wants_keyboard_input(),
            "click should enter address editing"
        );
        frame(false, vec![Event::Text("CmD".into())]);
        let (typed, _) = frame(false, vec![]);
        assert!(explorer::has_focus_ring(&typed));
        assert!(
            typed
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="CmD")),
            "typing should replace entire path"
        );
        let (_, action) = frame(
            false,
            vec![Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert!(
            matches!(action,Some(Action::LaunchTerminal(crate::properties::TerminalKind::Cmd,path)) if path==Path::new(r"C:\Studio\Music"))
        );
        frame(true, vec![]);
        frame(false, vec![]);
        assert!(ctx.wants_keyboard_input());
    }
}

#[test]
fn tab_strip_drag_and_context_menu() {
    let ctx = Context::default();
    theme(&ctx);
    let mut app = App::start(&ctx, vec![HOME.into()], true);
    app.tabs.push(model::Tab::new(r"C:\Second".into()));
    let frame = |events| {
        let mut op = None;
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(850., 530.))),
                events,
                ..Default::default()
            },
            |ctx| op = app.tab_strip(ctx),
        );
        (output, op)
    };
    frame(vec![]);
    let (out, _) = frame(vec![]);
    let point = |s: &str| {
        out.shapes
            .iter()
            .find_map(|x| match &x.shape {
                egui::Shape::Text(t) if t.galley.text() == s => Some(t.pos + t.galley.size() * 0.5),
                _ => None,
            })
            .unwrap()
    };
    let (a, b) = (point("Home"), point("Second"));
    let button = |pos, pressed, button| {
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                pressed,
                button,
                modifiers: Default::default(),
            },
        ]
    };
    frame(button(a, true, egui::PointerButton::Primary));
    frame(vec![Event::PointerMoved(b)]);
    assert!(matches!(
        frame(button(b, false, egui::PointerButton::Primary)).1,
        Some(Action::MoveTab(0, 1))
    ));
    frame(button(a, true, egui::PointerButton::Secondary));
    frame(button(a, false, egui::PointerButton::Secondary));
    frame(vec![]);
    let (out, _) = frame(vec![]);
    assert!(out
        .shapes
        .iter()
        .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Pin tab")));
}

pub(crate) fn device_cards(
    ui: &mut Ui,
    devices: &[devices::Item],
    query: &str,
) -> Option<devices::Item> {
    let query = query.to_lowercase();
    let rows = devices
        .iter()
        .filter(|r| query.is_empty() || r.name.to_lowercase().contains(&query));
    let cols = (((ui.available_width() + 10.) / 282.).floor() as usize)
        .max(1)
        .min(rows.clone().count().max(1));
    let w = ((ui.available_width() + 10.) / cols as f32 - 10.)
        .floor()
        .min(415.);
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10., 10.);
        for item in rows {
            if device_card(ui, item, w) {
                picked = Some(item.clone())
            }
        }
    });
    picked
}
fn device_card(ui: &mut Ui, item: &devices::Item, w: f32) -> bool {
    let (r, b) = ui.allocate_exact_size(vec2(w, 86.), Sense::click());
    home_card(
        ui,
        r,
        b.hovered() || b.has_focus(),
        C::from_rgb(193, 162, 255),
    );
    let icon = if item.disk() {
        "\u{eda2}"
    } else if item.name.to_lowercase().contains("camera") {
        "\u{e722}"
    } else {
        "\u{e8ea}"
    };
    symbol(
        ui,
        pos2(r.left() + 27., r.center().y),
        icon,
        25.,
        home_accent(),
    );
    let x = r.left() + 51.;
    let y = r.top();
    let paint = ui
        .painter()
        .with_clip_rect(ui.clip_rect().intersect(r.shrink(6.)));
    paint.text(
        pos2(x, y + 20.),
        Align2::LEFT_CENTER,
        &item.name,
        FontId::proportional(15.),
        ink(),
    );
    let detail =
        if let Some((free, total)) = item.free.zip(item.size).filter(|(f, t)| *t > 0 && f <= t) {
            crate::progress::drive(
                ui,
                Rect::from_min_size(pos2(x, y + 36.), vec2((w - 70.).max(1.), 15.)),
                free,
                total,
                home_accent(),
            );
            format!("{} free of {}", bytes(free), bytes(total))
        } else {
            "Open device".into()
        };
    paint.text(
        pos2(x, y + 62.),
        Align2::LEFT_CENTER,
        detail,
        FontId::proportional(13.),
        horizon::navigation_icon(muted()),
    );
    b.on_hover_text(&item.name)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

pub(crate) fn device_controls(ui: &mut Ui, t: &mut Tab) {
    folder_bar::controls(ui, t, false, false, true);
}
pub(crate) fn device_listing(ui: &mut Ui, t: &mut Tab) -> Option<Action> {
    let mut drag = None;
    if t.layout == 0 {
        listing(ui, t, &mut drag, usize::MAX - 3, false, details::Mode::Off)
    } else {
        layouts::listing(ui, t, &mut drag, usize::MAX - 3)
    }
}

pub(crate) fn device_frame() -> egui::Frame {
    panel()
}

pub(crate) fn move_cursor(t: &mut Tab, ctx: &Context) -> bool {
    let m = ctx.input(|i| i.modifiers);
    if !m.ctrl && !m.alt && !t.visible.is_empty() && t.pending.is_none() {
        let lanes = t.lanes.max(1);
        let (horizontal, vertical) = if t.layout == 3 {
            (lanes, 1)
        } else {
            (1, lanes)
        };
        let end = t.visible.len() - 1;
        let at = t.cursor.or(t.anchor).filter(|&i| i <= end);
        let next = ctx.input(|i| {
            let page = (i.screen_rect().height() - 230.).max(100.);
            let step = match t.layout {
                2 | 4 => (page / (t.tile_size + 29.)).floor().max(1.) as usize * lanes,
                3 => lanes,
                _ => (page / 32.).floor().max(1.) as usize,
            };
            if i.key_pressed(Key::PageDown) {
                Some((at.unwrap_or(0) + step).min(end))
            } else if i.key_pressed(Key::PageUp) {
                Some(at.unwrap_or(end).saturating_sub(step))
            } else if i.key_pressed(Key::Home) {
                Some(0)
            } else if i.key_pressed(Key::End) {
                Some(end)
            } else if i.key_pressed(Key::ArrowUp) {
                Some(at.map_or(end, |x| x.saturating_sub(vertical)))
            } else if i.key_pressed(Key::ArrowDown) {
                Some(at.map_or(0, |x| (x + vertical).min(end)))
            } else if i.key_pressed(Key::ArrowLeft) {
                Some(at.map_or(end, |x| x.saturating_sub(horizontal)))
            } else if i.key_pressed(Key::ArrowRight) {
                Some(at.map_or(0, |x| (x + horizontal).min(end)))
            } else {
                None
            }
        });
        if let Some(pos) = next {
            t.select(pos, false, m.shift);
            t.jump.reveal = true;
            return true;
        }
    }
    false
}
