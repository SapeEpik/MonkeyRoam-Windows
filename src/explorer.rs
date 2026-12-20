// SPDX-License-Identifier: MPL-2.0
//! Native Explorer glass surfaces and the transparent outline assets.
use super::*;
use horizon::favorite_glass::motion;
use std::f32::consts::FRAC_PI_2;

macro_rules! icons {
    ($($id:ident=$name:literal),*)=>{
        #[derive(Clone, Copy, Debug)]
        pub(super) enum Icon {$($id),*}
        impl Icon {
            fn name(self)->&'static str{match self {$(Icon::$id=>$name),*}}
            fn bytes(self)-> &'static [u8]{
                match self {$(Icon::$id=>include_bytes!(concat!("../assets/explorer/",$name,".png"))),*}
            }
        }
    }
}
icons!(
    Back = "Back",
    Forward = "Forward",
    Refresh = "Refresh",
    Edit = "Edit",
    Menu = "Menu",
    Panel = "Panel",
    Layout = "Layout",
    Tasks = "Tasks",
    Settings = "Settings",
    Help = "Help",
    Home = "Tab-Home",
    Downloads = "Tab-Downloads",
    Documents = "Tab-Documents",
    Pictures = "Tab-Pictures",
    Music = "Tab-Music",
    Videos = "Tab-Videos",
    Folder = "Tab-folder",
    Close = "Close",
    New = "New-tab",
    Go = "Go",
    One = "OneDrive",
    Proton = "Proton-Drive",
    Drive = "Drive",
    Pin = "Pin",
    Plus = "Plus"
);

impl Icon {
    pub(super) fn paint(self, ui: &Ui, center: egui::Pos2, size: f32, alpha: f32) {
        let rect = Rect::from_center_size(center, vec2(size, size));
        if !ui.is_rect_visible(rect) {
            return;
        }
        let id = egui::Id::new(("explorer-glyph", self.name()));
        let cached = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id));
        let tex = cached.unwrap_or_else(|| {
            let rgba = image::load_from_memory(self.bytes())
                .expect("Explorer icon")
                .into_rgba8();
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            );
            let tex = ui
                .ctx()
                .load_texture(format!("{self:?}"), image, Default::default());
            ui.ctx().data_mut(|d| d.insert_temp(id, tex.clone()));
            tex
        });
        ui.painter().image(
            tex.id(),
            rect,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            C::from_white_alpha((255. * alpha) as u8),
        );
    }
}
pub(super) fn fade(ui: &Ui, b: &Response, hot: bool) -> f32 {
    if motion(ui.ctx(), ui.input(|i| i.time)) {
        ui.ctx()
            .animate_bool_with_time(b.id.with("explorer-hover"), hot, 0.2)
    } else {
        f32::from(hot)
    }
}
pub(super) fn tool(ui: &mut Ui, g: &str, title: &str, width: f32, on: bool) -> Response {
    let icon = match g {
        "\u{e72b}" => Icon::Back,
        "\u{e72a}" if title == "Go" => Icon::Go,
        "\u{e72a}" => Icon::Forward,
        "\u{e72c}" => Icon::Refresh,
        "\u{e70f}" => Icon::Edit,
        "\u{e700}" => Icon::Menu,
        "\u{e89f}" => Icon::Panel,
        "\u{e8a1}" => Icon::Layout,
        "\u{e9d5}" => Icon::Tasks,
        "\u{e713}" => Icon::Settings,
        "\u{e897}" => Icon::Help,
        "\u{e711}" => Icon::Close,
        "+" => Icon::New,
        _ => return cmd(ui, g, title, width, on),
    };
    if palette::current().contrast || width >= 55. {
        return cmd(ui, g, title, width, on);
    }
    let (r, b) = ui.allocate_exact_size(vec2(width, 34.), Sense::click());
    b.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), title));
    let t = fade(ui, &b, b.hovered() || b.has_focus() || on);
    let r = r.shrink(1.);
    let fill = C::from_rgba_unmultiplied(25, 34, 65, 123)
        .lerp_to_gamma(C::from_rgba_unmultiplied(79, 142, 163, 116), t);
    ui.painter().rect_filled(r, 8., fill);
    ui.painter().rect_stroke(
        r,
        8.,
        (
            1.,
            if b.has_focus() || on {
                accent()
            } else {
                frost((10. + 80. * t) as u8)
            },
        ),
        egui::StrokeKind::Inside,
    );
    icon.paint(
        ui,
        r.center(),
        if b.is_pointer_button_down_on() {
            17.
        } else {
            19.
        },
        if ui.is_enabled() { 1. } else { 0.4 },
    );
    b.on_hover_text(title)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn tab_icon(tab: TabChip<'_>, title: &str) -> Option<Icon> {
    Some(match tab {
        TabChip::Folder(_, path, _) if path == Path::new(HOME) => Icon::Home,
        TabChip::Folder(_, path, _) if path.parent().is_none() => Icon::Drive,
        TabChip::Folder(..) => match title.to_lowercase().as_str() {
            "downloads" => Icon::Downloads,
            "documents" | "documenten" => Icon::Documents,
            "pictures" | "afbeeldingen" => Icon::Pictures,
            "music" | "muziek" => Icon::Music,
            "videos" | "video's" => Icon::Videos,
            _ => Icon::Folder,
        },
        TabChip::Settings => Icon::Settings,
        _ => return None,
    })
}

pub(super) fn storage(ui: &Ui, b: &Response, cloud: Option<bool>) -> f32 {
    let r = b.rect;
    let hot = b.hovered() || b.has_focus();
    if palette::current().contrast {
        home_card(ui, r, hot, accent());
        return 0.;
    }
    let t = fade(ui, b, hot);
    let (base, tint) = match cloud {
        Some(true) => (
            C::from_rgba_unmultiplied(65, 46, 99, 212),
            C::from_rgb(221, 172, 255),
        ),
        Some(false) => (
            C::from_rgba_unmultiplied(27, 59, 86, 212),
            C::from_rgb(131, 236, 255),
        ),
        None => (
            C::from_rgba_unmultiplied(27, 28, 47, 218),
            C::from_rgb(139, 238, 245),
        ),
    };
    let p = ui.painter();
    p.rect_filled(r, 11., base.lerp_to_gamma(tint, 0.09 * t));
    if t > 0. {
        let at = b.hover_pos().unwrap_or(r.center());
        let inside = r.shrink(4.);
        let clipped = p.with_clip_rect(inside);
        for i in 1..=12 {
            clipped.circle_filled(at, i as f32 * 7., tint.gamma_multiply(0.012 * t));
        }
    }
    let rim = if cloud.is_some() {
        tint.gamma_multiply(0.75)
    } else {
        frost(51)
    };
    p.rect_stroke(
        r,
        11.,
        (
            1.2,
            if b.has_focus() {
                accent()
            } else {
                rim.lerp_to_gamma(tint, t * 0.65)
            },
        ),
        egui::StrokeKind::Inside,
    );
    -1.5 * t
}

// Arc-length coordinates start on the upper edge immediately after the top-left corner.
fn perimeter(r: Rect, radius: f32, phase: f32) -> egui::Pos2 {
    let w = r.width() - 2. * radius;
    let h = r.height() - 2. * radius;
    let arc = radius * FRAC_PI_2;
    let mut d = phase.rem_euclid(1.) * (2. * (w + h) + 4. * arc);
    for (i, (start, dir, length)) in [
        (r.left_top() + vec2(radius, 0.), vec2(1., 0.), w),
        (r.right_top() + vec2(0., radius), vec2(0., 1.), h),
        (r.right_bottom() - vec2(radius, 0.), vec2(-1., 0.), w),
        (r.left_bottom() - vec2(0., radius), vec2(0., -1.), h),
    ]
    .into_iter()
    .enumerate()
    {
        if d <= length {
            return start + dir * d;
        }
        d -= length;
        if d <= arc {
            let center = start + dir * length + vec2(-dir.y, dir.x) * radius;
            let angle = (i as f32 - 1.) * FRAC_PI_2 + d / radius;
            return center + vec2(angle.cos(), angle.sin()) * radius;
        }
        d -= arc;
    }
    r.left_top() + vec2(radius, 0.)
}
fn ring_color(x: f32) -> C {
    let stops = [
        (0., C::from_rgb(107, 250, 242)),
        (0.38, C::from_rgb(130, 186, 255)),
        (0.74, C::from_rgb(188, 187, 255)),
        (1., C::from_rgb(215, 155, 255)),
    ];
    for pair in stops.windows(2) {
        let [(a, l), (b, r)] = [pair[0], pair[1]];
        if x <= b {
            return l.lerp_to_gamma(r, ((x - a) / (b - a)).clamp(0., 1.));
        }
    }
    stops[3].1
}
pub(crate) const BAR_EDGE: C = C::from_rgba_premultiplied(62, 69, 76, 76);
pub(crate) fn glass_enabled() -> bool {
    palette::current().backdrop
}

// Paint the sampled backdrop before the tinted gradient. Text, caret, breadcrumbs
// and animated focus rings are drawn later and stay sharp at every scale.
pub(crate) fn bar_surface(ui: &Ui, r: Rect, radius: f32, edge: Option<C>) -> egui::Shape {
    let look = palette::current();
    if !ui.is_rect_visible(r) {
        return egui::Shape::Noop;
    }
    let alpha = if look.backdrop {
        (231. - 96. * look.strength()) as u8
    } else {
        231
    };
    let surface = search_fill(ui, r, radius, alpha);
    if !look.backdrop {
        return surface.into();
    }
    // Paint the edge separately so the gradient texture cannot tint the
    // white stroke or the hover accent. Home already has its own frame.
    let mut layers = vec![crate::backdrop::callback(r, radius), surface.into()];
    if let Some(edge) = edge {
        layers.push(egui::Shape::rect_stroke(
            r,
            radius,
            (1., edge),
            egui::StrokeKind::Inside,
        ));
    }
    egui::Shape::Vec(layers)
}
fn search_fill(ui: &Ui, r: Rect, radius: f32, alpha: u8) -> egui::epaint::RectShape {
    let id = egui::Id::new("launcher-glass");
    let cached = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id));
    let tex = cached.unwrap_or_else(|| {
        let mut pixels = Vec::with_capacity(64 * 16);
        for y in 0..16 {
            for x in 0..64 {
                let x = x as f32 / 63.;
                let y = y as f32 / 15.;
                let glow =
                    (1. - (((x - 0.60) * 1.8).powi(2) + ((y - 1.24) * 1.4).powi(2)).sqrt()).max(0.);
                let c = C::from_rgb(21, 41, 83)
                    .lerp_to_gamma(C::from_rgb(19, 30, 64), y)
                    .lerp_to_gamma(C::from_rgb(18, 50, 75), (1. - x * 2.6).max(0.) * 0.68)
                    .lerp_to_gamma(C::from_rgb(53, 36, 100), x * x * 0.67)
                    .lerp_to_gamma(C::from_rgb(85, 69, 105), glow * 0.76);
                pixels.push(c);
            }
        }
        let tex = ui.ctx().load_texture(
            "Home search",
            egui::ColorImage {
                size: [64, 16],
                pixels,
            },
            Default::default(),
        );
        ui.ctx().data_mut(|d| d.insert_temp(id, tex.clone()));
        tex
    });
    egui::epaint::RectShape::filled(r, radius, C::from_white_alpha(alpha))
        .with_texture(tex.id(), Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)))
}
// egui 0.31 reports the inner text rectangle, excluding the editor margins.
pub(crate) fn edit_ring(ui: &Ui, field: &Response, margin: egui::Vec2) {
    let frame = field.rect.expand2(margin);
    ring_with_radius(ui, field.id, frame, field.has_focus(), 8.);
}
pub(super) fn ring(ui: &Ui, id: egui::Id, r: Rect, focused: bool) {
    ring_with_radius(ui, id, r, focused, 21.);
}
pub(crate) fn ring_with_radius(ui: &Ui, id: egui::Id, r: Rect, focused: bool, corner: f32) {
    if !focused || !ui.is_rect_visible(r) {
        return;
    }
    let p = ui.painter();
    let radius = corner.min(r.width() * 0.5).min(r.height() * 0.5);
    let halo_scale = (radius / 16.).min(1.);
    if palette::current().contrast {
        p.rect_stroke(r, radius, (2., accent()), egui::StrokeKind::Inside);
        return;
    }
    let mut last = perimeter(r, radius, 0.);
    for i in 1..=320 {
        let next = perimeter(r, radius, i as f32 / 320.);
        let color = ring_color((next.x - r.left()) / r.width());
        p.line_segment([last, next], (1.5, color));
        last = next;
    }
    let (now, dt, active) = ui.input(|i| (i.time, i.stable_dt, i.focused));
    if !active || !motion(ui.ctx(), now) {
        return;
    }
    let phase = ui.ctx().data_mut(|d| {
        let phase = d.get_temp_mut_or_default::<f32>(id.with("lap"));
        *phase = (*phase + dt.min(0.1) / 18.).fract();
        *phase
    });
    // Taper the light along the path and across its normal. Hard-ended
    // translucent strokes form visible blocks at high display scales.
    let mut halo = egui::Mesh::default();
    let bands: [(f32, f32); 10] = [
        (-11., 0.),
        (-6., 0.055),
        (-3., 0.15),
        (-1.6, 0.34),
        (-0.7, 0.95),
        (0.7, 0.95),
        (1.6, 0.34),
        (3., 0.15),
        (6., 0.055),
        (11., 0.),
    ];
    for (center, intensity) in [(0.376, 1.), (0.596, 0.59)] {
        for i in -28..=28 {
            let u = i as f32 / 28.;
            let along = phase + center + u * 0.027;
            let at = perimeter(r, radius, along);
            let dir = (perimeter(r, radius, along + 0.0005) - perimeter(r, radius, along - 0.0005))
                .normalized();
            for (j, (width, strength)) in bands.iter().enumerate() {
                let falloff = if width.abs() < 1. { 4. } else { 9. };
                let alpha = 255. * intensity * strength * (-falloff * u * u).exp() * (1. - u * u);
                let idx = halo.vertices.len() as u32;
                halo.colored_vertex(
                    at + vec2(-dir.y, dir.x) * (*width * halo_scale),
                    C::from_white_alpha(alpha as u8),
                );
                if i > -28 && j > 0 {
                    let prev = idx - bands.len() as u32;
                    halo.add_triangle(prev - 1, prev, idx);
                    halo.add_triangle(prev - 1, idx, idx - 1);
                }
            }
        }
    }
    p.add(halo);
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(16));
}
pub(super) fn capacity(ui: &Ui, bar: Rect, free: u64, total: u64) {
    if total == 0
        || palette::current().contrast
        || ui.ctx().data(|d| {
            d.get_temp::<bool>(egui::Id::new("ascii-bars"))
                .unwrap_or(true)
        })
    {
        crate::progress::drive(ui, bar, free, total, home_accent());
        return;
    }
    let track = Rect::from_center_size(bar.center(), vec2(bar.width(), 5.5));
    let p = ui.painter();
    p.rect_filled(track, 3., frost(74));
    let used = total.saturating_sub(free) as f64 / total as f64;
    let width = track.width() * used as f32;
    if width <= 0. {
        return;
    }
    let fill = Rect::from_min_size(track.min, vec2(width, track.height()));
    if used > 0.9 {
        p.rect_filled(fill, 3., C::LIGHT_RED);
        return;
    }
    let id = egui::Id::new("home-drive-gradient");
    let cached = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id));
    let tex = cached.unwrap_or_else(|| {
        let image = egui::ColorImage {
            size: [2, 1],
            pixels: vec![C::from_rgb(130, 234, 255), C::from_rgb(135, 255, 220)],
        };
        let tex = ui
            .ctx()
            .load_texture("Drive usage", image, Default::default());
        ui.ctx().data_mut(|d| d.insert_temp(id, tex.clone()));
        tex
    });
    p.rect_filled(
        fill.expand(2.),
        5.,
        C::from_rgba_unmultiplied(121, 242, 230, 25),
    );
    p.add(
        egui::epaint::RectShape::filled(fill, 3., C::WHITE)
            .with_texture(tex.id(), Rect::from_min_max(pos2(0.25, 0.), pos2(0.75, 1.))),
    );
}
#[cfg(test)]
pub(crate) fn has_focus_ring(out: &egui::FullOutput) -> bool {
    // The modal fades in, so check the outline geometry independently of alpha.
    out.shapes
        .iter()
        .filter(|s| matches!(&s.shape,egui::Shape::LineSegment{stroke,..} if stroke.width==1.5))
        .count()
        >= 320
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_lap_follows_corners_and_wraps() {
        for (width, height, radius) in [
            (138., 96., 21.),
            (420., 96., 21.),
            (650., 96., 21.),
            (174., 34., 9.),
            (550., 34., 9.),
            (64., 30., 8.),
            (670., 38., 8.),
        ] {
            let r = Rect::from_min_size(pos2(10., 10.), vec2(width, height));
            let mut last = perimeter(r, radius, 0.);
            for n in 1..=1800 {
                let next = perimeter(r, radius, n as f32 / 1800.);
                assert!(r.expand(0.01).contains(next));
                assert!(next.distance(last) < 1.);
                let q = (next - r.center()).abs() - r.size() * 0.5 + vec2(radius, radius);
                assert!((q.max(egui::Vec2::ZERO).length() - radius).abs() < 0.01);
                last = next;
            }
            assert_eq!(last, perimeter(r, radius, 0.));
        }
    }
}
