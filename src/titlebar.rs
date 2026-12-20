// SPDX-License-Identifier: MPL-2.0
//! Window management lives in the same row as Orbit navigation.
use super::*;
use egui::{viewport::ResizeDirection as Direction, ViewportCommand as V};

fn maximized(ctx: &Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}
fn drag(ui: &mut Ui, width: f32) -> Response {
    let (_, response) = ui.allocate_exact_size(vec2(width.max(0.), 34.), Sense::click_and_drag());
    if response.double_clicked() {
        ui.ctx()
            .send_viewport_cmd(V::Maximized(!maximized(ui.ctx())));
    } else if response.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(V::StartDrag);
    }
    response
}

pub(crate) fn quick_title(
    ui: &mut Ui,
    name: &str,
    path: &str,
    info: &mut bool,
    embedded: bool,
) -> bool {
    icon(ui);
    let reserved = if embedded { 112. } else { 205. };
    let width = (ui.available_width() - reserved).max(10.);
    let r = drag(ui, width);
    let mut job =
        egui::text::LayoutJob::simple_singleline(name.into(), FontId::proportional(15.), ink());
    job.wrap.max_width = width;
    job.wrap.max_rows = 1;
    let title = ui.painter().layout_job(job);
    ui.painter().galley(
        r.rect.left_center() - vec2(0., title.size().y / 2.),
        title,
        ink(),
    );
    r.on_hover_text(path);
    ui.toggle_value(info, "Info")
        .on_hover_text("Show or hide file details");
    embedded && ui.button("Close").clicked()
}
// The generated ICO stores PNG frames in ascending size. Use the closest
// larger frame so the small-size artwork survives high-DPI scaling.
fn icon_frame(pixels: u32) -> &'static [u8] {
    let ico = include_bytes!("../Orbit.ico");
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    for entry in ico[6..6 + count * 16].as_chunks::<16>().0 {
        if entry[0] == 0 || u32::from(entry[0]) >= pixels {
            let field =
                |offset| u32::from_le_bytes(entry[offset..offset + 4].try_into().unwrap()) as usize;
            let start = field(12);
            return &ico[start..start + field(8)];
        }
    }
    ico
}
#[test]
fn icon_frames_cover_windows_and_ui_scales() {
    let data = eframe::icon_data::from_png_bytes(include_bytes!("../Orbit.ico")).unwrap();
    assert_eq!(data.width, 256);
    for (px, expected) in [
        (16, 16),
        (20, 20),
        (23, 24),
        (32, 32),
        (35, 40),
        (46, 48),
        (64, 64),
        (96, 96),
        (128, 128),
        (192, 256),
        (300, 256),
    ] {
        let img = image::load_from_memory(icon_frame(px))
            .unwrap()
            .into_rgba8();
        assert_eq!(img.dimensions(), (expected, expected));
        assert_eq!(img.get_pixel(0, 0)[3], 0);
        assert_eq!(img.get_pixel(expected / 2, expected / 2)[3], 255);
    }
}
pub(crate) fn orbit_icon(ui: &Ui, points: f32) -> egui::TextureHandle {
    let frame = icon_frame((ui.ctx().pixels_per_point() * points).ceil() as u32);
    let id = egui::Id::new(("orbit-icon", frame.len()));
    let cached = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id));
    let tex = cached.unwrap_or_else(|| {
        let data = eframe::icon_data::from_png_bytes(frame).unwrap();
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [data.width as usize, data.height as usize],
            &data.rgba,
        );
        let texture = ui.ctx().load_texture("Orbit", image, Default::default());
        ui.ctx().data_mut(|d| d.insert_temp(id, texture.clone()));
        texture
    });
    tex
}
fn icon(ui: &mut Ui) {
    let tex = orbit_icon(ui, 23.);
    let pos = ui.cursor().min;
    drag(ui, 32.);
    ui.painter().image(
        tex.id(),
        Rect::from_center_size(pos + vec2(16., 17.), vec2(23., 23.)),
        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
        C::WHITE,
    );
}

pub(super) fn header(app: &App, ctx: &Context, active: &Tab, modal: bool) -> Option<Action> {
    use Action::*;
    let mut op = None;
    let focus = app.focus_mode;
    egui::TopBottomPanel::top("tools")
        .frame(
            Frame::new()
                .fill(horizon::tinted(212, app.personal.tint))
                .inner_margin(egui::Margin {
                    left: 10,
                    right: 126,
                    top: 7,
                    bottom: 7,
                }),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.;
                let w = ui.available_width();
                icon(ui);
                if app.appearance.is_some() {
                    if explorer::tool(ui, "\u{e72b}", "Return to files", 32., false).clicked() {
                        op = Some(Tab(app.panes[app.active]));
                    }
                    ui.weak("MonkeyRoam");
                    drag(ui, ui.available_width());
                    return;
                }
                if app.devices.active() || app.bin.active() || app.shelf.active() {
                    if explorer::tool(ui, "\u{e72b}", "Back", 32., false).clicked() {
                        op = Some(Back);
                    }
                    if app.devices.active()
                        && explorer::tool(ui, "\u{e72a}", "Forward", 32., false).clicked()
                    {
                        op = Some(Forward)
                    }
                    if (app.bin.active() || app.devices.active())
                        && explorer::tool(ui, "\u{e72c}", "Refresh", 32., false).clicked()
                    {
                        op = Some(Refresh);
                    }
                    if explorer::tool(
                        ui,
                        "\u{e700}",
                        "Toggle sidebar",
                        32.,
                        app.personal.sidebar_hidden,
                    )
                    .clicked()
                    {
                        op = Some(ToggleSidebar);
                    }
                    if explorer::tool(ui, "\u{e713}", "Settings   Ctrl+,", 32., false).clicked() {
                        op = Some(Personalize);
                    }
                    ui.label(if app.devices.active() {
                        "Portable devices"
                    } else if app.shelf.active() {
                        "Shelf"
                    } else {
                        "Recycle Bin"
                    });
                    drag(ui, ui.available_width());
                    return;
                }
                if focus {
                    if explorer::tool(ui, "\u{e73f}", "Exit focus   F11", 145., true).clicked() {
                        op = Some(FocusMode);
                    }
                    drag(ui, ui.available_width());
                    return;
                }
                for (g, t, a) in [
                    ("\u{e72b}", "Back", Back),
                    ("\u{e72a}", "Forward", Forward),
                    ("\u{e72c}", "Refresh", Refresh),
                    ("\u{e70f}", "Edit address   Ctrl+L", EditAddress),
                    ("\u{e700}", "Toggle sidebar   Ctrl+B", ToggleSidebar),
                ] {
                    if explorer::tool(
                        ui,
                        g,
                        t,
                        32.,
                        matches!(a, ToggleSidebar) && app.personal.sidebar_hidden,
                    )
                    .clicked()
                    {
                        op = Some(a);
                    }
                }
                let mut tools = vec![];
                if active.home() {
                    tools.push(("\u{e89f}", "Split view", Split, app.panes.len() > 1));
                    tools.push(("\u{e8a1}", "Preview", Preview, app.preview_visible()));
                } else {
                    for (g, t, a) in [
                        ("\u{e8c6}", "Cut", Cut),
                        ("\u{e8c8}", "Copy", Copy),
                        ("\u{e8ac}", "Rename", Rename),
                        ("\u{e74d}", "Recycle", Recycle),
                    ] {
                        tools.push((g, t, a, false));
                    }
                    tools.push(("\u{e8de}", "Quick Look", QuickLook, app.look.open));
                }
                tools.extend([
                    ("\u{e9d5}", "Operations", Operations, app.operations),
                    (
                        "\u{e713}",
                        "Settings   Ctrl+,",
                        Personalize,
                        app.appearance.is_some(),
                    ),
                    ("\u{e897}", "Shortcuts", Help, false),
                ]);
                let right = tools.len() as f32 * 34.;
                let left = w - ui.available_width();
                let space = (w - 2. * (right + 116.).max(left) - 48.)
                    .clamp(174., 550.)
                    .min((ui.available_width() - right - 53.).max(60.));
                let pad = ((w + 116. - space) / 2. - left)
                    .clamp(18., (ui.available_width() - right - space - 23.).max(18.));
                drag(ui, pad);
                if index::Finder::bar(ui, space) {
                    op = Some(Indexed);
                }
                drag(ui, ui.available_width() - right - 3.);
                for (g, t, a, on) in tools {
                    if explorer::tool(ui, g, t, 31., on).clicked() {
                        op = Some(a);
                    }
                }
            });
        });
    if modal {
        None
    } else {
        op
    }
}
fn edge(r: Rect, p: egui::Pos2) -> Option<(Direction, egui::CursorIcon)> {
    use egui::CursorIcon::{ResizeHorizontal, ResizeNeSw, ResizeNwSe, ResizeVertical};
    use Direction::*;
    if !r.contains(p) {
        return None;
    }
    let l = p.x < r.left() + 4.;
    let t = p.y < r.top() + 4.;
    let b = p.y > r.bottom() - 4.;
    let right = p.x > r.right() - 4.;
    Some(match (l, right, t, b) {
        (true, _, true, _) => (NorthWest, ResizeNwSe),
        (_, true, true, _) => (NorthEast, ResizeNeSw),
        (true, _, _, true) => (SouthWest, ResizeNeSw),
        (_, true, _, true) => (SouthEast, ResizeNwSe),
        (true, _, _, _) => (West, ResizeHorizontal),
        (_, true, _, _) => (East, ResizeHorizontal),
        (_, _, true, _) => (North, ResizeVertical),
        (_, _, _, true) => (South, ResizeVertical),
        _ => return None,
    })
}
pub(super) fn controls(ctx: &Context) {
    window_controls(ctx, "window-controls");
}
pub(crate) fn window_controls(ctx: &Context, id: &'static str) {
    let max = maximized(ctx);
    egui::Area::new(id.into())
        .order(egui::Order::Tooltip)
        .movable(false)
        .anchor(Align2::RIGHT_TOP, vec2(-5., 5.))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.;
                for (name, glyph, command) in [
                    ("Minimize", "\u{e921}", V::Minimized(true)),
                    (
                        if max { "Restore" } else { "Maximize" },
                        if max { "\u{e923}" } else { "\u{e922}" },
                        V::Maximized(!max),
                    ),
                    ("Close", "\u{e8bb}", V::Close),
                ] {
                    let (r, b) = ui.allocate_exact_size(vec2(38., 38.), Sense::click());
                    b.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name)
                    });
                    if b.hovered() || b.has_focus() {
                        ui.painter().rect_filled(
                            r,
                            7.,
                            if name == "Close" {
                                C::from_rgb(181, 42, 61)
                            } else {
                                frost(50)
                            },
                        );
                    }
                    symbol(ui, r.center(), glyph, 12., ink());
                    if b.on_hover_text(name).clicked() {
                        ctx.send_viewport_cmd(command);
                    }
                }
            });
        });
    if !max {
        if let Some((dir, cursor)) = ctx
            .pointer_hover_pos()
            .and_then(|p| edge(ctx.screen_rect(), p))
        {
            ctx.set_cursor_icon(cursor);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(V::BeginResize(dir));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, RawInput};
    fn frame(a: &mut App, ctx: &Context, events: Vec<Event>, maximized: bool) -> egui::FullOutput {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1220., 940.))),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .maximized = Some(maximized);
        ctx.run(input, |ctx| a.draw(ctx))
    }
    fn click(a: &mut App, ctx: &Context, pos: egui::Pos2, max: bool) -> Vec<V> {
        let mut commands = vec![];
        for pressed in [true, false] {
            let out = frame(
                a,
                ctx,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
                max,
            );
            commands.extend(
                out.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .clone(),
            );
        }
        commands
    }
    fn init() -> (App, Context) {
        let ctx = Context::default();
        theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        a.personal.scene = 3;
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![], false);
        }
        (a, ctx)
    }
    #[test]
    fn title_buttons_and_modal_controls() {
        for (idx, max, modal) in [
            (0, false, false),
            (1, false, false),
            (1, true, false),
            (2, false, false),
            (2, false, true),
        ] {
            let (mut a, ctx) = init();
            if modal {
                a.open_personalization();
            }
            for _ in 0..3 {
                frame(&mut a, &ctx, vec![], max);
            }
            let cmds = click(&mut a, &ctx, pos2(1120. + 38. * idx as f32, 24.), max);
            assert!(
                cmds.iter().any(|c| match (idx, c) {
                    (0, V::Minimized(true)) | (2, V::Close) => true,
                    (1, V::Maximized(v)) => *v != max,
                    _ => false,
                }),
                "button {idx} max={max} modal={modal} {cmds:?}"
            );
        }
    }
    #[test]
    fn drag_double_click_and_resize() {
        let (mut a, ctx) = init();
        let p = pos2(300., 23.);
        click(&mut a, &ctx, p, false);
        assert!(click(&mut a, &ctx, p, false)
            .iter()
            .any(|c| matches!(c, V::Maximized(true))));
        let (mut a, ctx) = init();
        frame(
            &mut a,
            &ctx,
            vec![
                Event::PointerMoved(p),
                Event::PointerButton {
                    pos: p,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
            false,
        );
        let out = frame(
            &mut a,
            &ctx,
            vec![Event::PointerMoved(p + vec2(21., 0.))],
            false,
        );
        assert!(out.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|c| matches!(c, V::StartDrag)));
        let (mut a, ctx) = init();
        for (x, y) in [
            (1., 1.),
            (1., 500.),
            (1., 939.),
            (600., 1.),
            (600., 939.),
            (1219., 1.),
            (1219., 500.),
            (1219., 939.),
        ] {
            assert!(click(&mut a, &ctx, pos2(x, y), false)
                .iter()
                .any(|c| matches!(c, V::BeginResize(_))));
        }
        assert!(!click(&mut a, &ctx, pos2(1., 500.), true)
            .iter()
            .any(|c| matches!(c, V::BeginResize(_))));
    }
    #[test]
    fn sidebar_location_order_and_actions() {
        let (mut a, ctx) = init();
        a.clouds = vec![
            crate::cloud::Root {
                name: "OneDrive".into(),
                path: r"C:\OneDrive".into(),
            },
            crate::cloud::Root {
                name: "Proton Drive".into(),
                path: r"C:\Proton".into(),
            },
        ];
        for _ in 0..2 {
            frame(&mut a, &ctx, vec![], false);
        }
        let out = frame(&mut a, &ctx, vec![], false);
        let locate = |label: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.pos.x < 235. && t.galley.text() == label => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"))
        };
        let profile = a
            .favorites
            .pins
            .iter()
            .find(|p| p.icon == 6)
            .unwrap()
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let points = [
            "Recycle Bin",
            "Shelf",
            "This PC",
            &profile,
            "OneDrive",
            "Proton Drive",
            "Local Disk (C:)",
            "Studio (D:)",
            "Network",
        ]
        .map(locate);
        assert!(points.windows(2).all(|p| p[0].y < p[1].y), "{points:?}");
        click(&mut a, &ctx, points[2], false);
        assert!(a.pc_collapsed);
        click(&mut a, &ctx, points[1], false);
        assert!(a.shelf.active());
    }
}
