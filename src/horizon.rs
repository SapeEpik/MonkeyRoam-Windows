// SPDX-License-Identifier: MPL-2.0
//! Home workspace, shared scenic background and location shortcuts.
use super::*;
use chrono::Timelike;

#[derive(Default)]
pub(crate) struct Launcher {
    pub mode: Mode,
    pub text: String,
    pub filter: String,
    pub path: String,
    pub commands: String,
}
#[derive(Default, PartialEq, Clone, Copy)]
pub(crate) enum Mode {
    #[default]
    Files,
    Commands,
    Path,
    Locations,
}
impl Launcher {
    fn submit(&self) -> Option<Action> {
        match self.mode {
            Mode::Path => {
                let path = self.path.trim().trim_matches('"');
                (!path.is_empty()).then(|| Action::Open(path.into()))
            }
            Mode::Files => Some(Action::FindFromHome(self.text.trim().to_owned())),
            Mode::Commands => Some(Action::CommandsFromHome(self.commands.trim().to_owned())),
            Mode::Locations => None,
        }
    }
}

fn sky(ctx: &Context, soft: bool) -> egui::TextureHandle {
    let id = egui::Id::new(("horizon-art", soft));
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return t;
    }
    let image = if soft {
        egui::ColorImage::from_rgba_unmultiplied(
            [160, 68],
            include_bytes!(concat!(env!("OUT_DIR"), "/soft.rgba")),
        )
    } else {
        let pixels = image::load_from_memory(include_bytes!("../assets/Horizon.png"))
            .expect("embedded Horizon artwork")
            .into_rgba8();
        egui::ColorImage::from_rgba_unmultiplied(
            [pixels.width() as usize, pixels.height() as usize],
            &pixels,
        )
    };
    let tex = ctx.load_texture("Horizon", image, Default::default());
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}
pub(super) fn backdrop(ctx: &Context, tint: u8, scene: u8, home: bool) {
    gradient(ctx, tint);
    let look = palette::current();
    if look.contrast || scene == 3 || look.glass == 0 {
        return;
    }
    let r = ctx.screen_rect();
    let p = ctx.layer_painter(egui::LayerId::background());
    let strength = look.strength();
    let opacity = match (look.frosted, home) {
        (true, true) => 0.58,
        (true, false) => 0.10,
        (false, true) => 0.91,
        (false, false) => 0.18,
    } * strength;
    if scene == 0 {
        let tex = sky(ctx, !home);
        let height = (r.height() * 0.72).max(r.width() / 2.65);
        let bounds = Rect::from_min_size(r.min, vec2(r.width(), height));
        let mut mesh = egui::Mesh::with_texture(tex.id());
        for (i, (y, alpha)) in [(0., 1.), (0.35, 1.), (0.63, 0.66), (0.85, 0.15), (1., 0.)]
            .into_iter()
            .enumerate()
        {
            for x in [0., 1.] {
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: bounds.lerp_inside(vec2(x, y)),
                    uv: pos2(x, y),
                    color: C::from_white_alpha((opacity * alpha * 255.) as u8),
                });
            }
            if i > 0 {
                let k = (i * 2) as u32;
                mesh.add_triangle(k - 2, k - 1, k);
                mesh.add_triangle(k - 1, k + 1, k);
            }
        }
        p.add(mesh);
    } else {
        let mut mesh = egui::Mesh::default();
        let colors = if scene == 1 {
            [
                [13, 58, 66],
                [118, 45, 38],
                [32, 19, 37],
                [11, 25, 36],
                [138, 76, 45],
            ]
        } else {
            [
                [28, 32, 89],
                [41, 127, 150],
                [32, 20, 68],
                [10, 36, 55],
                [117, 57, 139],
            ]
        };
        for (point, [r, g, b]) in [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
            r.center(),
        ]
        .into_iter()
        .zip(colors)
        {
            mesh.colored_vertex(
                point,
                C::from_rgba_unmultiplied(r, g, b, (opacity * 255.) as u8),
            );
        }
        for i in 0..4 {
            mesh.add_triangle(i, (i + 1) % 4, 4);
        }
        p.add(mesh);
    }
}
pub(super) fn tinted(alpha: u8, tint: u8) -> C {
    tint_fill(palette::current().layer(alpha), tint, 0.18)
}

// Keep the scenery faint under navigation, independent of file pane opacity.
pub(super) fn sidebar_fill(tint: u8) -> C {
    let look = palette::current();
    let alpha = if look.frosted {
        230 - (look.glass as u16 * 16 / 100) as u8
    } else {
        230
    };
    tint_fill(alpha, tint, 0.09)
}
fn tint_fill(alpha: u8, tint: u8, accent_mix: f32) -> C {
    if palette::current().contrast || tint == 0 {
        return chrome(alpha);
    }
    let c = match tint {
        1 => C::from_rgb(12, 39, 42),
        2 => C::from_rgb(44, 23, 53),
        _ => FIELD.lerp_to_gamma(accent(), accent_mix),
    };
    C::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}
pub(crate) fn chrome(alpha: u8) -> C {
    if palette::current().contrast {
        return C::BLACK;
    }
    let base = color(C::from_rgb(10, 21, 42), C::from_rgb(19, 19, 29));
    C::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha)
}
pub(super) fn launcher(ui: &mut Ui, l: &mut Launcher, focus: Option<Key>) -> Option<Action> {
    use self::Mode::*;
    let w = ui.available_width();
    let compact = w < 440. || ui.available_height() < 405.;
    let mut action = None;
    if let Some(key) = focus {
        l.mode = if key == Key::L { Path } else { Locations };
    }
    let now = chrono::Local::now();
    if !compact {
        ui.add_space((ui.available_height() * 0.055).clamp(12., 60.));
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(now.format("%A   ·   %B %-d").to_string().to_uppercase())
                    .size(12.)
                    .color(C::from_rgb(224, 233, 255))
                    .strong(),
            );
            ui.label(
                RichText::new(match now.hour() {
                    5..=11 => "Good morning",
                    12..=17 => "Good afternoon",
                    _ => "Good evening",
                })
                .size(34.)
                .strong()
                .color(C::WHITE),
            );
        });
        ui.add_space(12.);
    }
    let width = w.min(650.);
    let pad = ((w - width) / 2.).max(0.);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        ui.add_space(pad);
        egui::Frame::new()
            .fill(chrome(223))
            .inner_margin(if compact { 7 } else { 12 })
            .corner_radius(18)
            .stroke((1., frost(74)))
            .show(ui, |ui| {
                let inner = (width - if compact { 16. } else { 26. }).max(60.);
                ui.allocate_ui_with_layout(
                    vec2(inner, 0.),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(inner);
                        ui.spacing_mut().item_spacing = vec2(4., 5.);
                        let mut changed = false;
                        ui.horizontal_wrapped(|ui| {
                            for (mode, icon, name, tip) in [
                                (Files, "\u{e721}", "Files", "Indexed search"),
                                (Commands, "\u{e756}", "Commands", "Find an action"),
                                (Path, "\u{e8b7}", "Path", "Open a folder · Ctrl+L"),
                                (
                                    Locations,
                                    "\u{e71c}",
                                    "Locations",
                                    "Filter shortcuts · Ctrl+F",
                                ),
                            ] {
                                let b = if inner < 370. {
                                    cmd(ui, icon, name, 29., l.mode == mode)
                                } else {
                                    ui.selectable_label(
                                        l.mode == mode,
                                        RichText::new(name).size(13.),
                                    )
                                };
                                if b.on_hover_text(tip).clicked() {
                                    l.mode = mode;
                                    changed = true;
                                }
                            }
                        });
                        let (query, hint) = match l.mode {
                            Files => (&mut l.text, "Search files and folders…"),
                            Commands => (&mut l.commands, "Find a command or shortcut…"),
                            Path => (&mut l.path, r"Enter a folder path…"),
                            Locations => (&mut l.filter, "Filter favorites, drives and cloud…"),
                        };
                        let send = ui
                            .horizontal(|ui| {
                                let edit = ui.add_sized(
                                    [(inner - 43.).max(28.), 36.],
                                    egui::TextEdit::singleline(query)
                                        .id_salt(("launch", l.mode as u8))
                                        .hint_text(hint)
                                        .font(FontId::proportional(if compact { 14. } else { 17. }))
                                        .frame(false)
                                        .margin(vec2(5., 7.)),
                                );
                                if focus.is_some() || changed {
                                    edit.request_focus();
                                }
                                if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                                    query.clear();
                                }
                                let clear = l.mode == Locations;
                                let b = cmd(
                                    ui,
                                    if clear { "\u{e711}" } else { "\u{e72a}" },
                                    if clear { "Clear filter" } else { "Go" },
                                    34.,
                                    true,
                                );
                                if b.clicked() && clear {
                                    query.clear();
                                }
                                b.clicked()
                                    || edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
                            })
                            .inner;
                        if send {
                            action = l.submit();
                        }
                    },
                );
            });
    });
    if !compact {
        ui.add_space(6.);
        ui.horizontal(|ui| {
            let buttons = [
                ("\u{e8a9}", "Workspaces", pin_color(6), Action::Workspaces),
                ("\u{e7b8}", "Shelf", pin_color(1), Action::Shelf),
                ("\u{e774}", "Add network", pin_color(0), Action::AddNetwork),
            ];
            let font = FontId::proportional(14.);
            let labels = buttons.map(|(icon, title, color, op)| {
                let label = ui
                    .painter()
                    .layout_no_wrap(title.into(), font.clone(), ink());
                (icon, title, color, op, label)
            });
            let gap = 8.;
            let total = labels
                .iter()
                .map(|(_, _, _, _, l)| l.size().x + 54.)
                .sum::<f32>()
                + gap * 2.;
            ui.spacing_mut().item_spacing.x = gap;
            ui.add_space(((w - total) / 2.).max(0.));
            for (g, title, color, op, label) in labels {
                let (r, b) =
                    ui.allocate_exact_size(vec2(label.size().x + 54., 38.), Sense::click());
                b.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
                let hot = b.hovered() || b.has_focus();
                home_card(ui, r, hot);
                symbol(
                    ui,
                    r.left_center() + vec2(23., 0.),
                    g,
                    17.,
                    navigation_icon(color),
                );
                ui.painter().galley(
                    pos2(r.left() + 40., r.center().y - label.size().y / 2.),
                    label,
                    ink(),
                );
                if b.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    action = Some(op)
                }
            }
        });
        ui.add_space(14.);
    }
    action
}
pub(super) fn pins(ui: &mut Ui, favs: &favorites::Favorites, at: &Path) -> Option<Action> {
    let mut action = None;
    let lanes = if ui.available_width() >= 205. { 3 } else { 2 };
    let width = ((ui.available_width() - 6. * lanes as f32) / lanes as f32).floor();
    egui::Grid::new("pin-grid")
        .num_columns(lanes)
        .spacing(vec2(5., 4.))
        .show(ui, |ui| {
            for (i, pin) in favs
                .pins
                .iter()
                .filter(|p| !p.lower && p.icon != 6)
                .enumerate()
            {
                let (r, b) = ui.allocate_exact_size(vec2(width, 57.), Sense::click());
                if b.hovered() || at == pin.path {
                    glass(ui, r, at == pin.path);
                }
                let center = pos2(r.center().x, r.top() + 16.);
                favorite_icon(ui, center, 21., pin.icon);
                layouts::caption(
                    ui,
                    Rect::from_min_max(pos2(r.left() + 1., r.top() + 30.), r.max - vec2(1., 2.)),
                    &pin.title,
                    true,
                    12.,
                    ink(),
                );
                if let Some(a) =
                    favorite_action(b.on_hover_text(pin.path.display().to_string()), &pin.path)
                {
                    action = Some(a);
                }
                if (i + 1) % lanes == 0 {
                    ui.end_row();
                }
            }
        });
    action
}
pub(super) fn favorite_icon(ui: &Ui, center: egui::Pos2, size: f32, index: usize) {
    let icon = PIN_ICONS[index];
    let color = navigation_icon(pin_color(index));
    if icon == "\u{e8a5}" {
        document(ui, center, size, color)
    } else {
        symbol(ui, center, icon, size, color)
    }
}
pub(super) fn navigation_icon(base: C) -> C {
    if palette::current().contrast {
        return base;
    }
    base.lerp_to_gamma(C::WHITE, 0.24)
}

pub(super) fn pin_color(i: usize) -> C {
    if palette::current().contrast {
        return accent();
    }
    [
        C::from_rgb(105, 208, 255),
        C::from_rgb(94, 224, 175),
        C::from_rgb(130, 170, 255),
        C::from_rgb(216, 157, 255),
        MUSIC,
        VIDEO,
        C::from_rgb(185, 166, 255),
        C::GOLD,
    ][i]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn luminance(c: C) -> f32 {
        let linear = |x: u8| {
            let v = f32::from(x) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
    }
    #[test]
    fn home_card_contrast_on_white() {
        let ctx = Context::default();
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("desktop-blur"), true));
        for graphite in [true, false] {
            for dark in 0..=2 {
                for accent in [[0; 3], [255; 3], [255, 0, 50], [0, 130, 0]] {
                    configure(&ctx, graphite, false, 100, 40, Some(accent), dark);
                    for hot in [false, true] {
                        let fill = home_fill(hot);
                        let add = |c: u8| c.saturating_add(255 - fill.a());
                        let bg = C::from_rgb(add(fill.r()), add(fill.g()), add(fill.b()));
                        let ratio = |fg| (luminance(fg) + 0.05) / (luminance(bg) + 0.05);
                        assert!(ratio(ink()) >= 4.5 && ratio(navigation_icon(muted())) >= 4.5);
                        assert!(ratio(home_accent()) >= 3.0, "{accent:?} {bg:?}");
                        for i in 0..8 {
                            assert!(ratio(navigation_icon(pin_color(i))) >= 3.0);
                        }
                    }
                }
            }
        }
        configure(&ctx, false, true, 100, 40, None, 0);
        assert_eq!(home_fill(false), C::BLACK);
    }
    #[test]
    fn sidebar_contrast_over_bright_artwork() {
        let ctx = Context::default();
        for frost in [false, true] {
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("desktop-blur"), frost));
            for graphite in [false, true] {
                for strength in [0, 50, 100] {
                    configure(&ctx, graphite, false, strength, 40, Some([255; 3]), 0);
                    for tint in 0..=3 {
                        let fill = sidebar_fill(tint);
                        assert!((214..=230).contains(&fill.a()));
                        let add = |c: u8| c.saturating_add(255 - fill.a());
                        let bg = C::from_rgb(add(fill.r()), add(fill.g()), add(fill.b()));
                        let ratio = |fg| (luminance(fg) + 0.05) / (luminance(bg) + 0.05);
                        assert!(ratio(ink()) >= 4.5);
                        for i in 0..PIN_ICONS.len() {
                            assert!(
                                ratio(navigation_icon(pin_color(i))) >= 3.0,
                                "pin {i} tint {tint}"
                            );
                        }
                    }
                }
            }
        }
        configure(&ctx, true, true, 100, 40, None, 0);
        assert_eq!(sidebar_fill(3), C::BLACK);
        assert_eq!(navigation_icon(pin_color(2)), accent());
    }
    #[test]
    fn launcher_routes_without_executing_a_command() {
        let mut l = Launcher {
            text: "  ext:png  ".into(),
            commands: "  rename ".into(),
            path: r#""C:\My Studio""#.into(),
            ..Default::default()
        };
        assert!(matches!(l.submit(),Some(Action::FindFromHome(q)) if q=="ext:png"));
        l.mode = Mode::Commands;
        assert!(matches!(l.submit(),Some(Action::CommandsFromHome(q)) if q=="rename"));
        l.mode = Mode::Path;
        assert!(matches!(l.submit(),Some(Action::Open(p)) if p==Path::new(r"C:\My Studio")));
        l.path.clear();
        assert!(l.submit().is_none());
        l.mode = Mode::Locations;
        assert!(l.submit().is_none());
    }
    #[test]
    fn workspace_input_and_focus_stay_local() {
        let ctx = Context::default();
        theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        a.tabs.push(Tab::new(HOME.into()));
        a.tabs[0].launcher.filter = "docs".into();
        a.act(Action::FocusMode, &ctx);
        assert!(a.focus_mode && !a.personal.sidebar_hidden);
        a.act(Action::Tab(1), &ctx);
        assert!(a.tabs[1].launcher.filter.is_empty());
        a.act(Action::FocusMode, &ctx);
        assert!(!a.focus_mode && !a.personal.sidebar_hidden);
        a.act(Action::CommandsFromHome("rename".into()), &ctx);
        assert!(a.commands.open && a.dialog.is_none());
    }
    #[test]
    fn home_scene_and_launcher_fit_at_multiple_sizes() {
        let ctx = Context::default();
        theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        for scene in 0..4 {
            a.personal.scene = scene;
            for size in [vec2(850., 530.), vec2(1220., 780.), vec2(1650., 960.)] {
                for _ in 0..2 {
                    let out = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                            ..Default::default()
                        },
                        |ctx| a.draw(ctx),
                    );
                    assert!(out.shapes.iter().any(|sh|matches!(&sh.shape,egui::Shape::Text(t) if t.galley.text()=="Files"&&sh.clip_rect.expand(1.).contains_rect(Rect::from_min_size(t.pos,t.galley.size())))));
                }
            }
        }
    }
}
