// SPDX-License-Identifier: MPL-2.0
//! Sidebar navigation between Favorites and Network. All targets use live data.
use super::*;
use horizon::favorite_glass::motion;

macro_rules! glyphs {
    ($($kind:ident=$name:literal,$color:expr);* $(;)?)=>{
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub(super) enum Glyph{$($kind),*}
        impl Glyph{
            fn png(self)->&'static [u8]{match self{$(Self::$kind=>include_bytes!(concat!("../assets/sidebar/",$name,".png"))),*}}
            pub(super) fn color(self)->C {
                if palette::current().contrast{return accent();}
                let [r,g,b]=match self{$(Self::$kind=>$color),*};
                C::from_rgb(r,g,b)
            }
        }
    }
}
glyphs! {
    Bin="Recycle-Bin",[166,226,252]; Shelf="Shelf",[118,240,196];
    Pc="This-PC",[126,203,255]; Phone="Portable-devices",[162,179,255];
    User="Profile",[198,171,255]; Cloud="OneDrive",[104,214,255]; Proton="Proton-Drive",[192,149,255];
    Disk="Drive",[126,227,255]; Warning="Drive-warning",[255,226,154]; Critical="Drive-critical",[255,152,150];
    Folder="Folder",[197,198,219]; Chevron="Chevron",[176,179,197];
}
impl Glyph {
    pub(super) fn paint(self, ui: &Ui, center: egui::Pos2, size: f32, tint: C, angle: f32) {
        let r = Rect::from_center_size(center, vec2(size, size));
        if !ui.is_rect_visible(r) {
            return;
        }
        let key = egui::Id::new(("sidebar-art", self as u8));
        let cached = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(key));
        let tex = cached.unwrap_or_else(|| {
            let rgba = image::load_from_memory(self.png())
                .expect("sidebar artwork")
                .into_rgba8();
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            );
            let tex = ui
                .ctx()
                .load_texture(format!("sidebar-{self:?}"), image, Default::default());
            ui.ctx().data_mut(|d| d.insert_temp(key, tex.clone()));
            tex
        });
        let mut mesh = egui::Mesh::with_texture(tex.id());
        mesh.add_rect_with_uv(r, Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), tint);
        if angle != 0. {
            mesh.rotate(egui::emath::Rot2::from_angle(angle), center);
        }
        ui.painter().add(mesh);
    }
}
pub(super) fn scroll_style(ui: &mut Ui) {
    let bar = &mut ui.spacing_mut().scroll;
    bar.floating = true;
    bar.bar_width = 7.;
    bar.floating_width = 2.2;
    bar.handle_min_length = 20.;
    bar.dormant_handle_opacity = 0.36;
    bar.active_handle_opacity = 0.56;
    bar.interact_handle_opacity = 0.95;
    bar.dormant_background_opacity = 0.;
    bar.active_background_opacity = 0.05;
    bar.interact_background_opacity = 0.12;
}
pub(super) fn heading(ui: &mut Ui, title: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 5., 21.), Sense::hover());
    let mut job = egui::text::LayoutJob::simple_singleline(
        title.to_owned(),
        FontId::proportional(10.5),
        ink(),
    );
    job.sections[0].format.extra_letter_spacing = 1.5;
    let galley = ui.fonts(|f| f.layout_job(job));
    let x = r.left() + 6.;
    let start = x + galley.size().x + 9.;
    let y = r.center().y;
    ui.painter()
        .galley(pos2(x, y - galley.size().y * 0.5), galley, ink());
    for i in 0..16 {
        let dx = (r.right() - start).max(0.) / 16.;
        ui.painter().hline(
            start + dx * i as f32..=start + dx * (i + 1) as f32,
            y,
            (1., frost(34 - i * 2)),
        );
    }
}
pub(super) fn plate(ui: &Ui, b: &Response, r: Rect, tint: C, on: bool) -> f32 {
    let hot = b.hovered() || b.has_focus();
    let t = explorer::fade(ui, b, hot);
    let press = if motion(ui.ctx(), ui.input(|i| i.time)) {
        ui.ctx()
            .animate_bool_with_time(b.id.with("press"), b.is_pointer_button_down_on(), 0.12)
    } else {
        0.
    };
    let r = r.shrink2(r.size() * (press * 0.009));
    if on || t > 0. {
        if palette::current().contrast {
            glass(ui, r, on);
        } else {
            ui.painter().rect_filled(
                r,
                9.,
                tint.gamma_multiply(if on { 0.13 + 0.07 * t } else { 0.10 * t }),
            );
            let at = b.hover_pos().unwrap_or(r.left_center() + vec2(32., 0.));
            let x = at.x.clamp(r.left() + 6., r.right() - 6.);
            let p = ui.painter().with_clip_rect(r.shrink(3.));
            for i in 1..=8 {
                p.circle_filled(pos2(x, at.y), i as f32 * 6., tint.gamma_multiply(0.012 * t));
            }
        }
    }
    if on {
        ui.painter().rect_filled(
            Rect::from_center_size(r.left_center() + vec2(2., 0.), vec2(2.5, 16.)),
            2.,
            tint,
        );
    }
    if b.has_focus() {
        ui.painter()
            .rect_stroke(r, 9., (1., accent()), egui::StrokeKind::Inside);
    }
    -0.8 * t
}
pub(super) fn chevron(ui: &Ui, b: &Response, open: bool) {
    let t = if motion(ui.ctx(), ui.input(|i| i.time)) {
        ui.ctx()
            .animate_bool_with_time(b.id.with("rotation"), open, 0.2)
    } else {
        f32::from(open)
    };
    let tint = if b.hovered() || b.has_focus() {
        accent()
    } else {
        Glyph::Chevron.color()
    };
    if b.has_focus() {
        ui.painter().rect_stroke(
            b.rect.shrink(1.),
            5.,
            (1., accent()),
            egui::StrokeKind::Inside,
        );
    }
    Glyph::Chevron.paint(
        ui,
        b.rect.center(),
        12.,
        tint,
        t * std::f32::consts::FRAC_PI_2,
    );
}
pub(super) fn row(ui: &mut Ui, icon: Glyph, title: &str, on: bool, detail: &str) -> Response {
    let (r, b) = ui.allocate_exact_size(vec2(ui.available_width() - 5., 31.), Sense::click());
    b.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, title));
    let tint = icon.color();
    let lift = plate(ui, &b, r, tint, on);
    icon.paint(ui, r.left_center() + vec2(29., lift), 18., tint, 0.);
    let end = if detail.is_empty() {
        r.right() - 5.
    } else {
        ui.painter()
            .text(
                r.right_center() - vec2(6., 0.),
                Align2::RIGHT_CENTER,
                detail,
                FontId::proportional(12.),
                muted(),
            )
            .left()
            - 5.
    };
    layouts::caption(
        ui,
        Rect::from_min_max(r.min + vec2(46., 0.), pos2(end, r.bottom())),
        title,
        false,
        14.,
        ink(),
    );
    b.on_hover_cursor(egui::CursorIcon::PointingHand)
}
pub(super) fn root(
    ui: &mut Ui,
    path: &Path,
    title: &str,
    icon: Glyph,
    on: bool,
) -> (Response, Rect) {
    let (_, r) = ui.allocate_space(vec2(ui.available_width() - 5., 31.));
    let arrow = Rect::from_min_size(r.min, vec2(20., r.height()));
    let b = ui.interact(
        Rect::from_min_max(arrow.right_top(), r.max),
        ui.id().with(("place", path)),
        Sense::click(),
    );
    b.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, title));
    let tint = icon.color();
    let lift = plate(ui, &b, r, tint, on);
    icon.paint(ui, r.left_center() + vec2(29., lift), 18., tint, 0.);
    layouts::caption(
        ui,
        Rect::from_min_max(r.min + vec2(46., 0.), r.max - vec2(4., 0.)),
        title,
        false,
        14.,
        ink(),
    );
    (
        b.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!("{title}\n{}", path.display())),
        arrow,
    )
}

fn usage(cap: Option<(u64, u64)>) -> Option<(f32, Glyph)> {
    let (free, total) = cap?;
    if total == 0 || free > total {
        return None;
    }
    let used = u128::from(total - free) * 100;
    let icon = if used >= u128::from(total) * 95 {
        Glyph::Critical
    } else if used > u128::from(total) * 90 {
        Glyph::Warning
    } else {
        Glyph::Disk
    };
    Some(((total - free) as f32 / total as f32, icon))
}
fn meter(ui: &Ui, id: egui::Id, r: Rect, used: f32, icon: Glyph) {
    let p = ui.painter();
    let t = if motion(ui.ctx(), ui.input(|i| i.time)) {
        ui.ctx()
            .animate_value_with_time(id.with("usage"), used, 0.45)
    } else {
        used
    };
    p.rect_filled(r, 2., frost(52));
    if t <= 0. {
        return;
    }
    let fill = Rect::from_min_size(r.min, vec2((r.width() * t).max(1.), r.height()));
    let start = icon.color();
    if palette::current().contrast {
        p.rect_filled(fill, 2., start);
        return;
    }
    let end = match icon {
        Glyph::Critical => C::from_rgb(255, 99, 125),
        Glyph::Warning => C::from_rgb(255, 173, 84),
        _ => C::from_rgb(129, 249, 214),
    };
    let key = egui::Id::new(("sidebar-meter", icon as u8));
    let cached = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(key));
    let tex = cached.unwrap_or_else(|| {
        let image = egui::ColorImage {
            size: [2, 1],
            pixels: vec![start, end],
        };
        let tex = ui
            .ctx()
            .load_texture("sidebar storage", image, Default::default());
        ui.ctx().data_mut(|d| d.insert_temp(key, tex.clone()));
        tex
    });
    for i in 1..=3 {
        p.rect_filled(fill.expand(i as f32), 4., start.gamma_multiply(0.04));
    }
    p.add(
        egui::epaint::RectShape::filled(fill, 2., C::WHITE)
            .with_texture(tex.id(), Rect::from_min_max(pos2(0.25, 0.), pos2(0.75, 1.))),
    );
}
pub(super) struct Storage<'a> {
    pub name: &'a str,
    pub path: Option<&'a Path>,
    pub cap: Option<(u64, u64)>,
    pub current: bool,
    pub status: &'a str,
    pub disk: bool,
}
impl Storage<'_> {
    pub fn draw(self, ui: &mut Ui) -> (Response, Rect) {
        let usage = usage(self.cap);
        let (row_id, r) = ui.allocate_space(vec2(
            ui.available_width() - 5.,
            if usage.is_some() { 39. } else { 31. },
        ));
        let arrow = Rect::from_min_size(r.min, vec2(20., r.height()));
        let target = if self.path.is_some() {
            Rect::from_min_max(arrow.right_top(), r.max)
        } else {
            r
        };
        let b = ui.interact(
            target,
            row_id.with(("storage", self.path, self.name)),
            Sense::click(),
        );
        let kind = usage.map_or(Glyph::Disk, |(_, k)| k);
        let icon = if self.disk { kind } else { Glyph::Phone };
        let tint = icon.color();
        let lift = plate(ui, &b, r, tint, self.current);
        let x = r.left() + 46.;
        let y = r.center().y - if usage.is_some() { 5. } else { 0. };
        icon.paint(ui, pos2(r.left() + 29., y + lift), 18., tint, 0.);
        let end = r.right() - 5.;
        let suffix = self
            .path
            .map(|p| format!(" ({})", p.display().to_string().trim_end_matches('\\')))
            .unwrap_or_default();
        let title = format!("{}{suffix}", self.name);
        let mut stop = end;
        let mut detail = self.status.to_owned();
        if let (Some((free, total)), Some((used, k))) = (self.cap, usage) {
            let (prefix, warning) = match k {
                Glyph::Critical => ("!! ", "Critical space · "),
                Glyph::Warning => ("! ", "Low space · "),
                _ => ("", ""),
            };
            let text = if (1 << 30..1 << 40).contains(&free) {
                format!("{} GB", free >> 30)
            } else {
                bytes(free)
            };
            detail = format!(
                "{warning}{} free of {} · {:.1}% used",
                bytes(free),
                bytes(total),
                f64::from(used) * 100.
            );
            stop = ui
                .painter()
                .text(
                    pos2(end, y),
                    Align2::RIGHT_CENTER,
                    format!("{prefix}{text}"),
                    FontId::proportional(11.),
                    if prefix.is_empty() {
                        horizon::navigation_icon(muted())
                    } else {
                        k.color()
                    },
                )
                .left()
                - 5.;
            let track = Rect::from_min_size(pos2(x, r.bottom() - 10.), vec2((end - x).max(1.), 3.));
            if ui.ctx().data(|d| {
                d.get_temp::<bool>(egui::Id::new("ascii-bars"))
                    .unwrap_or(true)
            }) {
                crate::progress::drive(
                    ui,
                    Rect::from_center_size(track.center(), vec2(track.width(), 12.)),
                    free,
                    total,
                    k.color(),
                );
            } else {
                meter(ui, b.id, track, used, k);
            }
        }
        let font = FontId::proportional(13.);
        let display = fit_label(self.name, &suffix, stop - x, |s| {
            ui.painter().layout_no_wrap(s, font.clone(), ink()).size().x
        });
        ui.painter()
            .with_clip_rect(
                Rect::from_min_max(pos2(x, r.top()), pos2(stop.max(x + 1.), r.bottom()))
                    .intersect(ui.clip_rect()),
            )
            .text(pos2(x, y), Align2::LEFT_CENTER, display, font, ink());
        let hint = format!("{title}\n{detail}");
        b.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Button, true, self.current, &hint)
        });
        (
            b.on_hover_text(hint)
                .on_hover_cursor(egui::CursorIcon::PointingHand),
            arrow,
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thresholds_and_missing_capacity() {
        for cap in [None, Some((0, 0)), Some((2, 1))] {
            assert_eq!(usage(cap), None);
        }
        for (free, k) in [
            (100, Glyph::Disk),
            (10, Glyph::Disk),
            (9, Glyph::Warning),
            (5, Glyph::Critical),
            (0, Glyph::Critical),
        ] {
            assert_eq!(
                usage(Some((free, 100))),
                Some(((100 - free) as f32 / 100., k))
            );
        }
        assert_eq!(usage(Some((0, u64::MAX))), Some((1., Glyph::Critical)));
    }
}
