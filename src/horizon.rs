// SPDX-License-Identifier: MPL-2.0
//! Home workspace, shared scenic background and location shortcuts.
use super::*;
#[path = "favorite_glass.rs"]
pub(super) mod favorite_glass;
use crate::personalization::{HORIZON_SCENE, MONKEY_SCENE};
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

// Use physical pixels and discrete sizes so resizing does not rasterize every frame.
// Only one full-size texture is retained, independently of the blurred folder texture.
fn scene_width(points: f32, scale: f32, limit: usize) -> usize {
    let desired = (points * scale).ceil() as usize;
    [1536, 1942, 2560, 3072, 3840, 4096, 5120]
        .into_iter()
        .find(|&n| n >= desired)
        .unwrap_or(5120)
        .min(limit)
}

const NATIVE_WIDTH: usize = 1942;

pub(crate) fn scene_image(width: usize, soft: bool, monkey: bool) -> egui::ColorImage {
    use image::imageops::{self, FilterType};
    if soft {
        return egui::ColorImage::from_rgba_unmultiplied(
            [160, 68],
            if monkey {
                include_bytes!(concat!(env!("OUT_DIR"), "/MonkeyHome-soft.rgba"))
            } else {
                include_bytes!(concat!(env!("OUT_DIR"), "/Horizon-soft.rgba"))
            },
        );
    }
    let source = image::load_from_memory(if monkey {
        include_bytes!("../assets/MonkeyHome.png")
    } else {
        include_bytes!("../assets/Horizon.png")
    })
    .expect("bundled painting")
    .into_rgba8();
    let height = (width * source.height() as usize + NATIVE_WIDTH / 2) / NATIVE_WIDTH;
    let pixels = if width == NATIVE_WIDTH {
        source
    } else {
        // Limit local contrast boosts to avoid ringing around the stars and crescent.
        // Apply at source resolution to keep the radius consistent between monitors.
        let mut pixels = source;
        if width > NATIVE_WIDTH {
            let blurred = imageops::blur(&pixels, 0.9);
            for (pixel, low) in pixels.pixels_mut().zip(blurred.pixels()) {
                for c in 0..3 {
                    let value = i16::from(pixel[c]);
                    let detail = value - i16::from(low[c]);
                    pixel[c] = (value + (detail / 2).clamp(-10, 10)).clamp(0, 255) as u8;
                }
            }
        }
        imageops::resize(&pixels, width as u32, height as u32, FilterType::Lanczos3)
    };
    egui::ColorImage::from_rgba_unmultiplied([width, height], &pixels)
}

pub(crate) fn card_texture(ctx: &Context, monkey: bool) -> egui::TextureHandle {
    let id = egui::Id::new(("scene-card", monkey));
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return t;
    }
    let bytes = if monkey {
        include_bytes!(concat!(env!("OUT_DIR"), "/MonkeyHome-card.rgba"))
    } else {
        include_bytes!(concat!(env!("OUT_DIR"), "/Horizon-card.rgba"))
    };
    let tex = ctx.load_texture(
        "Style preview",
        egui::ColorImage::from_rgba_unmultiplied([384, 160], bytes),
        Default::default(),
    );
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}

fn sky(ctx: &Context, soft: bool, monkey: bool) -> egui::TextureHandle {
    let id = egui::Id::new(("horizon-art", soft, monkey));
    let width = if soft {
        160
    } else {
        ctx.input(|i| {
            let tier = scene_width(
                i.screen_rect().width(),
                i.pixels_per_point,
                i.max_texture_side,
            );
            tier.max(NATIVE_WIDTH).min(i.max_texture_side)
        })
    };
    let cached = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id));
    if let Some(t) = &cached {
        if t.size()[0] == width {
            return t.clone();
        }
    }
    if width > NATIVE_WIDTH {
        // Keep one enlargement in flight and upload the result only on the UI
        // thread. Moving the window to another display can invalidate the size.
        let pending = id.with("resize");
        let done = id.with("ready");
        let ready = ctx.data_mut(|d| d.remove_temp::<std::sync::Arc<egui::ColorImage>>(done));
        if let Some(image) = ready.filter(|im| im.size[0] == width) {
            let t = ctx.load_texture("Enlarged workspace", image, Default::default());
            ctx.data_mut(|d| d.insert_temp(id, t.clone()));
            return t;
        }
        let start = ctx.data_mut(|d| {
            if d.get_temp::<bool>(pending).is_some() {
                false
            } else {
                d.insert_temp(pending, true);
                true
            }
        });
        if start {
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let image = std::sync::Arc::new(scene_image(width, false, monkey));
                ctx.data_mut(|d| {
                    d.insert_temp(done, image);
                    d.remove::<bool>(pending);
                });
                ctx.request_repaint();
            });
        }
        return cached.unwrap_or_else(|| {
            let t = ctx.load_texture(
                "Workspace",
                scene_image(NATIVE_WIDTH, false, monkey),
                Default::default(),
            );
            ctx.data_mut(|d| d.insert_temp(id, t.clone()));
            t
        });
    }
    let image = scene_image(width, soft, monkey);
    let tex = ctx.load_texture(
        if monkey { "MonkeyHome" } else { "Horizon" },
        image,
        Default::default(),
    );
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
    if matches!(scene, HORIZON_SCENE | MONKEY_SCENE) {
        let monkey = scene == MONKEY_SCENE;
        let tex = sky(ctx, !home, monkey);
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
        paint_gradient(&p, r, scene, opacity);
    }
}
pub(crate) fn paint_gradient(p: &egui::Painter, r: Rect, scene: u8, opacity: f32) {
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
    let c = tint_color(tint, accent_mix, accent());
    C::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}
pub(crate) fn tint_color(tint: u8, accent_mix: f32, accent: C) -> C {
    match tint {
        1 => C::from_rgb(12, 39, 42),
        2 => C::from_rgb(44, 23, 53),
        _ => FIELD.lerp_to_gamma(accent, accent_mix),
    }
}
pub(crate) fn chrome(alpha: u8) -> C {
    if palette::current().contrast {
        return C::BLACK;
    }
    let base = if palette::current().monkey_home() {
        C::from_rgb(11, 21, 39)
    } else {
        color(C::from_rgb(10, 21, 42), C::from_rgb(19, 19, 29))
    };
    C::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha)
}
fn greeting(ui: &Ui, r: Rect, title: &str, subtitle: &str) {
    let p = ui.painter();
    let h = r.height();
    let x = r.left() + 4.;
    let mint = C::from_rgb(106, 231, 205);
    for (a, b) in [(0.23, 0.44), (0.47, 0.60), (0.63, 0.77)] {
        p.rect_filled(
            Rect::from_min_max(pos2(x, r.top() + h * a), pos2(x + 4., r.top() + h * b)),
            2.,
            mint,
        );
    }
    p.text(
        pos2(x + 14., r.top() + h * 0.33),
        Align2::LEFT_CENTER,
        subtitle,
        FontId::proportional(12.),
        mint,
    );
    p.text(
        pos2(x + 14., r.top() + h * 0.60),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(
            (h * 0.24)
                .min(34.)
                .min((r.width() - 20.) / title.chars().count().max(1) as f32 * 1.25),
        ),
        C::WHITE,
    );
}

pub(super) fn launcher(
    ui: &mut Ui,
    l: &mut Launcher,
    focus: Option<Key>,
    custom: &crate::personalization::customize::Custom,
) -> Option<Action> {
    use self::Mode::*;
    let w = ui.available_width();
    let compact = w < 440. || ui.available_height() < 405.;
    let mut action = None;
    if let Some(key) = focus {
        l.mode = if key == Key::L { Path } else { Locations };
    }
    let now = chrono::Local::now();
    let welcome = match now.hour() {
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    };
    let name = custom.display_name();
    let welcome = if name.trim().is_empty() {
        welcome.to_owned()
    } else {
        format!("{welcome}, {}", name.trim())
    };
    let date = now.format("%A   ·   %B %-d").to_string().to_uppercase();
    let look = palette::current();
    let monkey = look.monkey_home();
    if monkey && !compact && custom.greeting {
        let (r, _) = ui.allocate_exact_size(
            vec2(w, (ui.available_height() * 0.15).clamp(90., 128.)),
            Sense::hover(),
        );
        greeting(ui, r, &welcome, &date);
        ui.add_space(6.);
    } else if !compact && custom.greeting {
        ui.add_space((ui.available_height() * 0.055).clamp(12., 60.));
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(date)
                    .size(12.)
                    .color(C::from_rgb(224, 233, 255))
                    .strong(),
            );
            ui.label(RichText::new(welcome).size(34.).strong().color(C::WHITE));
        });
        ui.add_space(12.);
    }
    let width = if monkey {
        (w * 0.49).clamp(415., 620.).min(w)
    } else {
        w.min(650.)
    };
    let pad = if monkey {
        0.
    } else {
        ((w - width) / 2.).max(0.)
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        ui.add_space(pad);
        let mut focused = false;
        let ring_id = ui.id().with("launcher-ring");
        let background = ui.painter().add(egui::Shape::Noop);
        let panel = egui::Frame::new()
            .fill(if look.contrast {
                chrome(255)
            } else {
                C::TRANSPARENT
            })
            .inner_margin(if compact { 7 } else { 12 })
            .corner_radius(22)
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
                                    let mut button =
                                        egui::Button::new(RichText::new(name).size(13.))
                                            .corner_radius(9)
                                            .selected(l.mode == mode);
                                    if !look.contrast {
                                        button = button
                                            .fill(if l.mode == mode {
                                                C::from_rgb(50, 84, 98)
                                            } else {
                                                C::TRANSPARENT
                                            })
                                            .stroke(egui::Stroke::NONE);
                                    }
                                    let b = ui.add(button);
                                    if b.hovered() || b.has_focus() {
                                        ui.painter().rect_stroke(
                                            b.rect,
                                            9.,
                                            (1., accent()),
                                            egui::StrokeKind::Inside,
                                        );
                                    }
                                    b
                                };
                                focused |= b.has_focus();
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
                                focused |= edit.has_focus();
                                if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                                    query.clear();
                                }
                                let clear = l.mode == Locations;
                                let b = explorer::tool(
                                    ui,
                                    if clear { "\u{e711}" } else { "\u{e72a}" },
                                    if clear { "Clear filter" } else { "Go" },
                                    34.,
                                    true,
                                );
                                focused |= b.has_focus();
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
        if !look.contrast {
            ui.painter().set(
                background,
                explorer::bar_surface(ui, panel.response.rect, 22., None),
            );
        }
        explorer::ring(ui, ring_id, panel.response.rect, focused);
    });
    if !compact && custom.shortcuts.iter().any(|id| *id > 0) {
        ui.add_space(6.);
        let buttons = [
            ("grid", "Workspaces", pin_color(6), Action::Workspaces),
            ("shelf", "Shelf", pin_color(1), Action::Shelf),
            ("network", "Add network", pin_color(0), Action::AddNetwork),
            ("bin", "Recycle Bin", pin_color(4), Action::OpenBin),
            ("phone", "Devices", pin_color(0), Action::Devices),
            ("search", "Index search", pin_color(2), Action::Indexed),
            ("\u{e713}", "Settings", pin_color(6), Action::Personalize),
            ("\u{e896}", "Operations", pin_color(1), Action::Operations),
        ];
        let labels: Vec<_> = crate::personalization::customize::visible(&custom.shortcuts)
            .map(|id| {
                let (icon, title, color, op) = buttons[id - 1].clone();
                let text =
                    ui.painter()
                        .layout_no_wrap(title.into(), FontId::proportional(14.), ink());
                (icon, title, color, op, text)
            })
            .collect();
        let limit = if monkey { width } else { w };
        let mut rest = labels.as_slice();
        while !rest.is_empty() {
            // Measure the actual labels so each wrapped line is a centered glass strip.
            let mut used = 10.;
            let mut count = 0;
            for (_, _, _, _, text) in rest {
                let next = used + text.size().x + 56.;
                if count > 0 && next > limit {
                    break;
                }
                used = next;
                count += 1;
            }
            let (line, _) = ui.allocate_exact_size(vec2(w, 46.), Sense::hover());
            let panel =
                Rect::from_min_size(line.min + vec2((limit - used) * 0.5, 0.), vec2(used, 46.));
            floating::shortcut_surface(ui, panel);
            let mut left = panel.left() + 5.;
            for (i, (g, title, color, op, label)) in rest[..count].iter().enumerate() {
                let r = Rect::from_min_size(
                    pos2(left, panel.top() + 5.),
                    vec2(label.size().x + 56., 36.),
                );
                let b = ui.interact(r, ui.id().with(("launcher-action", title)), Sense::click());
                b.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, *title));
                if i > 0 {
                    ui.painter()
                        .vline(left, r.top() + 8. ..=r.bottom() - 8., (1., frost(50)));
                }
                let tint = if look.contrast {
                    accent()
                } else {
                    navigation_icon(*color)
                };
                let lift = sidebar::plate(ui, &b, r.shrink(1.), tint, false);
                let at = r.left_center() + vec2(24., lift);
                match *g {
                    "shelf" => sidebar::Glyph::Shelf.paint(ui, at, 21., tint, 0.),
                    "bin" => sidebar::Glyph::Bin.paint(ui, at, 21., tint, 0.),
                    "phone" => sidebar::Glyph::Phone.paint(ui, at, 21., tint, 0.),
                    _ => floating::icon(ui, at, g, 21., tint),
                }
                ui.painter().galley(
                    pos2(left + 41., r.center().y - label.size().y / 2.),
                    label.clone(),
                    ink(),
                );
                if b.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    action = Some(op.clone())
                }
                left = r.right();
            }
            rest = &rest[count..];
        }
        ui.add_space(14.);
    }
    action
}
pub(crate) fn drop_target(ui: &Ui, zone: &egui::Response) -> Option<favorites::DropItem> {
    if zone.dnd_hover_payload::<favorites::DropItem>().is_some() {
        ui.painter()
            .rect_filled(zone.rect, 7., accent().gamma_multiply(0.13));
        ui.painter()
            .rect_stroke(zone.rect, 7., (1.5, accent()), egui::StrokeKind::Inside);
    }
    zone.dnd_release_payload::<favorites::DropItem>()
        .map(|v| (*v).clone())
}
// Exported at 192px from the adjacent SVG sources using resvg. Keep one
// texture per icon and egui context across Home, split panes and sidebar.
const ART: [&[u8]; 10] = [
    include_bytes!("../assets/favorites/Desktop.png"),
    include_bytes!("../assets/favorites/Downloads.png"),
    include_bytes!("../assets/favorites/Documents.png"),
    include_bytes!("../assets/favorites/Pictures.png"),
    include_bytes!("../assets/favorites/Music.png"),
    include_bytes!("../assets/favorites/Videos.png"),
    include_bytes!("../assets/favorites/Profile.png"),
    include_bytes!("../assets/favorites/Folder.png"),
    include_bytes!("../assets/favorites/FavoritesPin.png"),
    include_bytes!("../assets/favorites/Plus.png"),
];
fn paint_art(ui: &Ui, center: egui::Pos2, size: f32, index: usize) {
    let rect = Rect::from_center_size(center, vec2(size, size));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let ctx = ui.ctx();
    let id = egui::Id::new(("favorite-art", index));
    let cached = ctx.data(|data| data.get_temp::<egui::TextureHandle>(id));
    let tex = cached.unwrap_or_else(|| {
        let rgba = image::load_from_memory(ART[index])
            .expect("embedded Favorites artwork")
            .into_rgba8();
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [rgba.width() as usize, rgba.height() as usize],
            rgba.as_raw(),
        );
        let tex = ctx.load_texture(format!("Favorite {index}"), image, Default::default());
        ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
        tex
    });
    ui.painter().image(
        tex.id(),
        rect,
        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
        C::WHITE,
    );
}
pub(super) fn network_heading(ui: &mut Ui) -> bool {
    let hint = "Add network location · Ctrl+Shift+M";
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        let contrast = palette::current().contrast;
        let (r, pin) = ui.allocate_exact_size(vec2(29., 30.), Sense::hover());
        if contrast {
            symbol(ui, r.center(), "\u{e718}", 17., ink());
        } else {
            favorite_glass::header(ui, &pin, 8);
        }
        let width = (ui.available_width() - 40.).max(1.);
        ui.add_sized(
            [
                width.min(
                    ui.painter()
                        .layout_no_wrap(
                            "Network locations".into(),
                            FontId::proportional(17.),
                            ink(),
                        )
                        .size()
                        .x
                        + 2.,
                ),
                30.,
            ],
            egui::Label::new(RichText::new("Network locations").size(17.).strong()).truncate(),
        );
        let (r, button) = ui.allocate_exact_size(vec2(32., 32.), Sense::click());
        button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, hint));
        if contrast {
            if button.hovered() || button.has_focus() {
                glass(ui, r, true);
            }
            symbol(ui, r.center(), "\u{e710}", 16., ink());
        } else {
            favorite_glass::header(ui, &button, 9);
        }
        button
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hint)
            .clicked()
    })
    .inner
}
pub(super) fn section_header(ui: &mut Ui, title: &str) -> bool {
    let hint = if title == "Favorites" {
        "Manage favorites and groups"
    } else {
        "Add network location · Ctrl+Shift+M"
    };
    if palette::current().contrast {
        return sidebar_heading(ui, "\u{e718}", title, hint);
    }
    let scale = (ui.available_width() / 352.).clamp(0.66, 0.79);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 68. * scale), Sense::hover());
    for y in [r.top(), r.bottom()] {
        ui.painter()
            .hline(r.x_range(), y, (1., C::from_white_alpha(70)));
    }
    let pin = ui.interact(
        Rect::from_center_size(
            r.left_center() + vec2(22. * scale, 0.),
            vec2(44. * scale, 44. * scale),
        ),
        ui.id().with((title, "pin-decoration")),
        Sense::hover(),
    );
    favorite_glass::header(ui, &pin, 8);
    ui.painter().text(
        r.left_center() + vec2(49. * scale, 0.),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(22. * scale),
        C::from_rgb(248, 248, 255),
    );
    let center = r.right_center() - vec2(22. * scale, 0.);
    let button = ui.interact(
        Rect::from_center_size(center, vec2(44. * scale, 44. * scale)),
        ui.id().with((title, "add")),
        Sense::click(),
    );
    button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, hint));
    favorite_glass::header(ui, &button, 9);
    button
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint)
        .clicked()
}
pub(super) fn group_heading(ui: &mut Ui, group: &favorites::Group) -> Rect {
    use favorites::DropItem;
    let available = ui.available_width();
    let scale = (available / 352.).clamp(0.76, 1.);
    let (header, handle) = ui.allocate_exact_size(vec2(available, 22. * scale), Sense::drag());
    handle.dnd_set_drag_payload(DropItem::Group(group.id));
    handle
        .on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text(format!("{} · Drag to reorder", group.title));
    let heading = group.title.to_uppercase();
    let mut job =
        egui::text::LayoutJob::simple_singleline(heading, FontId::proportional(14. * scale), ink());
    job.wrap.max_width = available - 18. * scale;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.sections[0].format.extra_letter_spacing = 2.5 * scale;
    let label = ui.fonts(|fonts| fonts.layout_job(job));
    ui.painter().galley(
        pos2(
            header.left() + 9. * scale,
            header.center().y - label.size().y * 0.5,
        ),
        label,
        ink(),
    );
    header
}
pub(super) fn favorite_tiles(
    favs: &favorites::Favorites,
    id: usize,
) -> impl Iterator<Item = &favorites::Pin> {
    favs.pins
        .iter()
        .filter(move |pin| !pin.lower && !profile_in_this_pc(pin) && pin.group == id)
}
// Only reveal an implicit drop target at the end. Inserting a row above a
// visible destination during a drag would move that destination out from under the pointer.
pub(super) fn hide_empty_group(
    ui: &Ui,
    favs: &favorites::Favorites,
    group: &favorites::Group,
) -> bool {
    group.id == 2
        && group.title == "Pinned"
        && favs.groups.last() == Some(group)
        && !egui::DragAndDrop::has_payload_of_type::<favorites::DropItem>(ui.ctx())
}
pub(super) fn profile_in_this_pc(pin: &favorites::Pin) -> bool {
    pin.icon == 6 && pin.group == 2
}
pub(super) fn pins(ui: &mut Ui, favs: &favorites::Favorites, at: &Path) -> Option<Action> {
    let mut action = None;
    let available = ui.available_width();
    let lanes = if available >= 203. { 3 } else { 2 };
    let width = available / lanes as f32;
    let scale = (width / 116.).clamp(0.62, 1.);
    let height = (width * 127. / 172.).clamp(64., 104.);
    use favorites::DropItem;
    for group in &favs.groups {
        let mut pins = favorite_tiles(favs, group.id).peekable();
        if pins.peek().is_none() && hide_empty_group(ui, favs, group) {
            continue;
        }
        ui.add_space(13. * scale);
        let header = group_heading(ui, group);
        ui.add_space(7. * scale);
        while pins.peek().is_some() {
            let (row, _) = ui.allocate_exact_size(vec2(available, height), Sense::hover());
            for (column, pin) in pins.by_ref().take(lanes).enumerate() {
                let r = Rect::from_min_size(
                    row.min + vec2(column as f32 * width, 0.),
                    vec2(width, row.height()),
                )
                .shrink2(vec2(width * 0.035, 0.));
                let b = ui.interact(
                    r,
                    ui.id().with(("favorite", &pin.path)),
                    Sense::click_and_drag(),
                );
                if b.drag_started() {
                    b.dnd_set_drag_payload(DropItem::Pin(pin.path.clone()));
                }
                b.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &pin.title)
                });
                favorite_glass::tile(ui, &b, pin, at == pin.path);
                if let Some(a) =
                    favorite_action(b.on_hover_text(pin.path.display().to_string()), &pin.path)
                {
                    action = Some(a);
                }
            }
        }
        let area = Rect::from_min_max(
            header.min,
            pos2(header.right(), ui.min_rect().bottom().max(header.bottom())),
        );
        let zone = ui.interact(area, ui.id().with(("pin-zone", group.id)), Sense::hover());
        if let Some(item) = drop_target(ui, &zone) {
            action = Some(Action::Regroup(item, group.id));
        }
    }
    action
}
pub(super) fn favorite_icon(ui: &Ui, center: egui::Pos2, size: f32, index: usize) {
    if !palette::current().contrast {
        paint_art(ui, center, size, index);
        return;
    }
    let size = size * 0.6;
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
    fn native_scenes_match_original_paintings() {
        for (monkey, bytes) in [
            (true, include_bytes!("../assets/MonkeyHome.png").as_slice()),
            (false, include_bytes!("../assets/Horizon.png").as_slice()),
        ] {
            let source = image::load_from_memory(bytes).unwrap().into_rgba8();
            let image = scene_image(NATIVE_WIDTH, false, monkey);
            assert_eq!(image.size, [1942, 809]);
            assert!(image
                .pixels
                .iter()
                .zip(source.pixels())
                .all(|(a, b)| a.to_array() == b.0));
        }
    }
    #[test]
    fn scenes_scale_to_physical_pixels_and_limits() {
        assert_eq!(scene_width(1920., 2., 8192), 3840);
        assert_eq!(scene_width(2560., 1.5, 8192), 3840);
        assert_eq!(scene_width(2560., 2., 8192), 5120);
        assert_eq!(scene_width(2560., 2., 2048), 2048);
        for monkey in [true, false] {
            let image = scene_image(3840, false, monkey);
            assert_eq!(image.size, [3840, 1600]);
            assert!(image.pixels.iter().all(|c| c.a() >= 254));
        }
    }
    #[test]
    fn horizon_cache_reuses_one_size_tier_and_separates_scenes() {
        let ctx = Context::default();
        let texture = |width, monkey| {
            let mut id = None;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 800.))),
                    max_texture_side: Some(8192),
                    ..Default::default()
                },
                |ctx| id = Some(sky(ctx, false, monkey).id()),
            );
            id.unwrap()
        };
        let first = texture(1570., false);
        assert_eq!(first, texture(1900., false));
        assert_ne!(first, texture(1900., true));
        for monkey in [false, true] {
            let first = texture(1900., monkey);
            let _ = texture(2000., monkey);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
            while texture(2000., monkey) == first {
                assert!(
                    std::time::Instant::now() < deadline,
                    "Scene resize timed out"
                );
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            assert_ne!(first, texture(1900., monkey));
        }
    }
    #[test]
    fn monkey_home_matches_horizon_geometry_and_frost() {
        let ctx = Context::default();
        for size in [vec2(850., 530.), vec2(1500., 1010.), vec2(2400., 850.)] {
            for home in [true, false] {
                for frosted in [true, false] {
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("desktop-blur"), frosted));
                    let render = |monkey: bool| {
                        configure(
                            &ctx,
                            false,
                            false,
                            100,
                            85,
                            None,
                            if !monkey {
                                crate::personalization::MONKEY_HOME
                            } else {
                                0
                            },
                        );
                        let output = ctx.run(
                            egui::RawInput {
                                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                                max_texture_side: Some(8192),
                                ..Default::default()
                            },
                            |ctx| {
                                backdrop(
                                    ctx,
                                    0,
                                    if monkey { MONKEY_SCENE } else { HORIZON_SCENE },
                                    home,
                                )
                            },
                        );
                        let tex = sky(&ctx, !home, monkey);
                        if home {
                            assert!(tex.size()[0] >= (size.x as usize).min(NATIVE_WIDTH));
                        } else {
                            assert_eq!(tex.size(), [160, 68]);
                        }
                        let id = tex.id();
                        let mesh = output
                            .shapes
                            .iter()
                            .find_map(|s| match &s.shape {
                                egui::Shape::Mesh(mesh) if mesh.texture_id == id => Some(mesh),
                                _ => None,
                            })
                            .expect("workspace texture");
                        let alpha = mesh.vertices.iter().map(|v| v.color.a()).max().unwrap();
                        assert!(alpha > 0 && alpha < 255);
                        assert_eq!(palette::current().frosted, frosted);
                        (mesh.calc_bounds(), alpha)
                    };
                    assert_eq!(render(false), render(true));
                }
            }
        }
    }
    #[test]
    fn home_card_contrast_on_white() {
        let ctx = Context::default();
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("desktop-blur"), true));
        for graphite in [true, false] {
            for dark in 0..=crate::personalization::MONKEY_HOME {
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
    fn drag_favorite_and_reorder_groups_in_sidebar_and_home() {
        for sidebar in [true, false] {
            let ctx = Context::default();
            theme(&ctx);
            let mut a = App::start(&ctx, vec![HOME.into()], true);
            let draw = |a: &mut App, events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1320., 910.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| a.draw(ctx),
                )
            };
            for _ in 0..3 {
                draw(&mut a, vec![]);
            }
            let drag = |a: &mut App, from: &str, to: &str| {
                let out = draw(a, vec![]);
                let locate = |label: &str| {
                    out.shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(t)
                                if t.galley.text() == label && (t.pos.x < 236.) == sidebar =>
                            {
                                Some(t.pos + t.galley.size() * 0.5)
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("missing {label}"))
                };
                let start = locate(from);
                let end = locate(to);
                let button = |pos, pressed| Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                draw(a, vec![Event::PointerMoved(start), button(start, true)]);
                draw(a, vec![Event::PointerMoved(start + vec2(11., 0.))]);
                draw(a, vec![Event::PointerMoved(end)]);
                draw(a, vec![button(end, false)]);
                draw(a, vec![]);
            };
            drag(&mut a, "Desktop", "MEDIA");
            assert_eq!(
                a.favorites.pins.iter().find(|p| p.icon == 0).unwrap().group,
                1
            );
            drag(&mut a, "MEDIA", "QUICK ACCESS");
            assert_eq!(a.favorites.groups[0].id, 1);
            let out = draw(&mut a, vec![]);
            for left in [true, false] {
                let position = |title: &str| {
                    out.shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(t)
                                if t.galley.text() == title && (t.pos.x < 236.) == left =>
                            {
                                Some(t.pos)
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("missing {title}"))
                };
                let media = position("MEDIA");
                let desktop = position("Desktop");
                let quick = position("QUICK ACCESS");
                assert!(media.y < desktop.y);
                if left {
                    assert!(desktop.y < quick.y);
                } else {
                    assert!((media.y - quick.y).abs() < 1. && desktop.x < quick.x);
                }
            }
            a.favorites.groups.push(favorites::Group {
                id: 3,
                title: "Projects".into(),
            });
            draw(&mut a, vec![]);
            drag(&mut a, "Desktop", "PROJECTS");
            assert_eq!(
                a.favorites.pins.iter().find(|p| p.icon == 0).unwrap().group,
                3
            );
        }
    }
    #[test]
    fn frosted_favorites_art_and_home_profile() {
        for data in ART {
            let rgba = image::load_from_memory(data).unwrap().into_rgba8();
            assert_eq!(rgba.dimensions(), (192, 192));
            assert_eq!(rgba.get_pixel(0, 0)[3], 0);
            assert!(rgba.pixels().any(|pixel| pixel[3] > 240));
        }
        let ctx = Context::default();
        theme(&ctx);
        let mut favs = favorites::Favorites::new(true);
        let render = |favs: &favorites::Favorites| {
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(920., 850.))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        home_favorites(ui, favs, "");
                    });
                },
            );
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Profile"))
        };
        assert!(!render(&favs));
        favs.pins.iter_mut().find(|p| p.icon == 6).unwrap().group = 0;
        assert!(render(&favs));
    }
    #[test]
    fn grouped_favorites_follow_sidebar_width_and_visibility() {
        let ctx = Context::default();
        theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        for width in [190., 240., 320., 390.] {
            a.personal.sidebar_width = width;
            let draw = |a: &mut App| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1320., 910.))),
                        ..Default::default()
                    },
                    |ctx| a.draw(ctx),
                )
            };
            draw(&mut a);
            let out = draw(&mut a);
            let locate = |label: &str| {
                out.shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == label && t.pos.x < width => {
                            assert!(s
                                .clip_rect
                                .expand(1.)
                                .contains_rect(Rect::from_min_size(t.pos, t.galley.size())));
                            Some(t.pos.y)
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {label}"))
            };
            assert!(locate("QUICK ACCESS") < locate("Desktop"));
            assert!(locate("Desktop") < locate("MEDIA"));
            assert!(locate("MEDIA") < locate("Music"));
            a.personal.custom.sidebar[0] = -1;
            let out = draw(&mut a);
            let headers: Vec<_> = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "QUICK ACCESS" => Some(t.pos.x),
                    _ => None,
                })
                .collect();
            assert_eq!(headers.len(), 1);
            assert!(headers[0] >= width);
            a.personal.custom.sidebar[0] = 1;
        }
    }
    #[test]
    fn search_bars_shortcuts_and_menu_respect_glass_preferences() {
        let ctx = Context::default();
        theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        a.show_drive_menu(PathBuf::from(r"C:\"), pos2(30., 150.));
        for (frosted, contrast, glass, expected) in [
            (true, false, 100, 5),
            (false, false, 100, 0),
            (true, true, 100, 0),
            (true, false, 0, 0),
        ] {
            a.personal.frosted = frosted;
            a.personal.contrast = contrast;
            a.personal.glass = glass;
            let draw = |a: &mut App| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1220., 780.))),
                        ..Default::default()
                    },
                    |ctx| a.draw(ctx),
                )
            };
            draw(&mut a);
            let out = draw(&mut a);
            let primitives = ctx.tessellate(out.shapes, out.pixels_per_point);
            let count = primitives
                .iter()
                .filter(|p| matches!(&p.primitive, egui::epaint::Primitive::Callback(_)))
                .count();
            assert_eq!(count, expected);
        }
    }

    #[test]
    fn wrapped_home_actions_keep_order_and_click_targets() {
        let ctx = Context::default();
        theme(&ctx);
        let custom = crate::personalization::customize::Custom {
            shortcuts: [3, 2, 1, 4, 5, 6, 7, 8],
            ..Default::default()
        };
        let mut state = Launcher::default();
        let mut draw = |events| {
            let mut action = None;
            let out = ctx.run(
                egui::RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(468., 700.))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        action = launcher(ui, &mut state, None, &custom);
                    });
                },
            );
            (out, action)
        };
        let (out, _) = draw(vec![]);
        let pos = |label: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap()
        };
        let p = pos("Add network");
        assert!(p.x < pos("Shelf").x && pos("Shelf").x < pos("Workspaces").x);
        assert!(pos("Operations").y > p.y);
        for pressed in [true, false] {
            let (_, op) = draw(vec![
                egui::Event::PointerMoved(p),
                egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]);
            if !pressed {
                assert!(matches!(op, Some(Action::AddNetwork)))
            }
        }
    }
    #[test]
    fn home_scene_and_launcher_fit_at_multiple_sizes() {
        let ctx = Context::default();
        theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        for (dark, scene) in (0..=crate::personalization::MONKEY_HOME)
            .flat_map(|dark| (1..=MONKEY_SCENE).map(move |scene| (dark, scene)))
        {
            a.personal.dark = dark;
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
