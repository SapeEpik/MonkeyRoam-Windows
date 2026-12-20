// SPDX-License-Identifier: MPL-2.0
//! Floating Favorites. Only the backdrop changes size on hover.
use super::*;

const COLORS: [[u8; 3]; 9] = [
    [116, 214, 255],
    [101, 242, 202],
    [152, 166, 255],
    [212, 160, 250],
    [112, 239, 223],
    [255, 146, 201],
    [201, 173, 255],
    [255, 207, 112],
    [212, 217, 255],
];

pub(crate) fn motion(ctx: &Context, now: f64) -> bool {
    if ctx.style().animation_time <= 0. || palette::current().contrast {
        return false;
    }
    let id = egui::Id::new("favorites-system-motion");
    if let Some((at, value)) = ctx.data(|d| d.get_temp::<(f64, bool)>(id)) {
        if now - at < 2. {
            return value;
        }
    }
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut enabled = 1i32;
    // SPI_GETCLIENTAREAANIMATION writes a Win32 BOOL.
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(std::ptr::addr_of_mut!(enabled).cast()),
            Default::default(),
        );
    }
    ctx.data_mut(|d| d.insert_temp(id, (now, enabled != 0)));
    enabled != 0
}

// Invert x(t) for the handoff's cubic-bezier(.22,.72,.24,1).
fn ease(x: f32) -> f32 {
    if x <= 0. || x >= 1. {
        return x.clamp(0., 1.);
    }
    let cubic = |t: f32, a: f32, b: f32| 3. * (1. - t) * t * ((1. - t) * a + t * b) + t * t * t;
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..14 {
        let t = (lo + hi) * 0.5;
        if cubic(t, 0.22, 0.24) < x {
            lo = t;
        } else {
            hi = t;
        }
    }
    cubic((lo + hi) * 0.5, 0.72, 1.)
}
#[derive(Clone, Copy, Default)]
struct Transition {
    start: f64,
    from: f32,
    target: bool,
}
impl Transition {
    fn sample(&mut self, now: f64, on: bool, duration: f32) -> f32 {
        let target = f32::from(self.target);
        let value = self.from + (target - self.from) * ease((now - self.start) as f32 / duration);
        if self.target != on {
            *self = Self {
                start: now,
                from: value,
                target: on,
            };
        }
        value
    }
}
fn amount(ui: &Ui, b: &Response, hot: bool) -> (f32, f32) {
    let now = ui.input(|i| i.time);
    if !motion(ui.ctx(), now) {
        return (f32::from(hot), 1.);
    }
    let pressed = b.is_pointer_button_down_on() && !b.dragged();
    let (t, p) = ui.ctx().data_mut(|d| {
        let state = d.get_temp_mut_or_default::<[Transition; 2]>(b.id.with("glass"));
        (
            state[0].sample(now, hot, 0.20),
            state[1].sample(now, pressed, 0.09),
        )
    });
    if t != f32::from(hot) || p != f32::from(pressed) {
        ui.ctx().request_repaint();
    }
    (t, 1. - 0.045 * p)
}

// One cached translucent material per accent, clipped by the native rounded rectangle.
fn material(ui: &Ui, index: usize) -> egui::TextureHandle {
    let id = egui::Id::new(("favorite-reflection", index));
    if let Some(tex) = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return tex;
    }
    let mut pixels = Vec::with_capacity(64 * 64);
    for y in 0..64 {
        for x in 0..64 {
            let x = x as f32 / 63.;
            let y = y as f32 / 63.;
            let glow =
                (1. - (((x - 0.5) / 0.75).powi(2) + ((y - 1.08) / 0.40).powi(2)).sqrt()).max(0.);
            let light = (1. - x * 0.83 - y * 1.1).max(0.);
            let rgb = COLORS[index].map(|c| (28. + light * 78. + glow * c as f32 * 0.82) as u8);
            pixels.push(C::from_rgba_unmultiplied(
                rgb[0],
                rgb[1],
                rgb[2].saturating_add(29),
                (122. + light * 45. + glow * 65.) as u8,
            ));
        }
    }
    let tex = ui.ctx().load_texture(
        "Favorites glass",
        egui::ColorImage {
            size: [64, 64],
            pixels,
        },
        Default::default(),
    );
    ui.ctx().data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}
fn panel(ui: &Ui, r: Rect, radius: f32, index: usize, alpha: f32, focus: bool) {
    if alpha <= 0. {
        return;
    }
    let tex = material(ui, index);
    let shape =
        egui::epaint::RectShape::filled(r, radius, C::from_white_alpha((255. * alpha) as u8))
            .with_texture(tex.id(), Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)));
    let p = ui.painter();
    p.add(shape);
    p.rect_stroke(
        r,
        radius,
        (1., C::from_white_alpha((84. * alpha) as u8)),
        egui::StrokeKind::Inside,
    );
    let [red, green, blue] = COLORS[index];
    let lower = Rect::from_min_max(pos2(r.left(), r.bottom() - radius * 0.6), r.max);
    p.with_clip_rect(lower).rect_stroke(
        r,
        radius,
        (
            1.,
            C::from_rgba_unmultiplied(red, green, blue, (135. * alpha) as u8),
        ),
        egui::StrokeKind::Inside,
    );
    if focus {
        p.rect_stroke(
            r.expand(1.),
            radius,
            (1.5, C::WHITE),
            egui::StrokeKind::Outside,
        );
    }
}
pub(super) fn header(ui: &Ui, b: &Response, icon: usize) {
    let (t, scale) = amount(
        ui,
        b,
        b.hovered() || b.has_focus() || b.is_pointer_button_down_on(),
    );
    let size = b.rect.width();
    let center = b.rect.center();
    panel(
        ui,
        Rect::from_center_size(center, vec2(1., 1.) * size * (0.68 + 0.32 * t) * scale),
        size * 0.32,
        8,
        t,
        b.has_focus(),
    );
    let art = if icon == 8 {
        explorer::Icon::Pin
    } else {
        explorer::Icon::Plus
    };
    art.paint(ui, center, size * 32. / 44. * scale, 1.);
}

pub(crate) fn tile(ui: &Ui, b: &Response, pin: &favorites::Pin, selected: bool) {
    if !ui.is_rect_visible(b.rect) {
        return;
    }
    let r = b.rect;
    let hot = b.hovered() || b.has_focus() || b.dragged() || b.is_pointer_button_down_on();
    let (t, scale) = amount(ui, b, hot);
    let unit = (r.height() / 127.).min(r.width() / 96.);
    let center = pos2(r.center().x, r.top() + 47. * unit);
    let side = 84. * unit;
    let square = Rect::from_center_size(center, vec2(side, side));
    let rect = Rect::from_min_max(square.min.lerp(r.min, t), square.max.lerp(r.max, t));
    let rect = Rect::from_center_size(rect.center(), rect.size() * scale);
    let contrast = palette::current().contrast;
    if contrast {
        if hot || selected {
            glass(ui, r, selected);
        }
    } else {
        panel(
            ui,
            rect,
            22. * unit,
            pin.icon,
            0.85 + 0.15 * t,
            b.has_focus(),
        );
        if selected {
            ui.painter()
                .rect_stroke(rect, 22. * unit, (1.5, accent()), egui::StrokeKind::Inside);
        }
    }
    if contrast
        || pin.icon < 7
        || !crate::thumbs::folders::paint(ui, &pin.path, center, 53. * unit * scale)
    {
        favorite_icon(ui, center, 70. * unit * scale, pin.icon);
    }
    let label = Rect::from_min_max(pos2(r.left(), r.top() + 89. * unit), r.max);
    let size = (20. * unit).clamp(11., 16.).min((r.width() / 6.).max(11.));
    if !contrast {
        layouts::caption(
            ui,
            label.translate(vec2(0., 1.)),
            &pin.title,
            true,
            size,
            C::from_black_alpha(195),
        );
    }
    layouts::caption(
        ui,
        label,
        &pin.title,
        true,
        size,
        if contrast { ink() } else { C::WHITE },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn glass_moves_without_moving_targets_and_keyboard_activates() {
        let ctx = Context::default();
        theme(&ctx);
        let favorites = favorites::Favorites::new(true);
        let pin = favorites.pins.iter().find(|p| p.icon == 1).unwrap();
        let frame = |time, events, focus| {
            let mut hit = Rect::NOTHING;
            let mut activated = false;
            let out = ctx.run(
                egui::RawInput {
                    time: Some(time),
                    events,
                    screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(520., 220.))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let (_, b) =
                            ui.allocate_exact_size(vec2(158., 127.), Sense::click_and_drag());
                        if focus {
                            b.request_focus();
                        }
                        hit = b.rect;
                        activated = b.clicked();
                        tile(ui, &b, pin, false);
                    });
                },
            );
            let glass = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.brush.is_some() => Some(r.rect),
                    _ => None,
                })
                .unwrap();
            let text = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == pin.title => Some(t.pos),
                    _ => None,
                })
                .unwrap();
            (hit, glass, text, activated)
        };
        ctx.style_mut(|s| s.animation_time = 0.);
        let (hit, rest, label, _) = frame(0., vec![], false);
        assert_eq!(rest.size(), vec2(84., 84.));
        let (next, expanded, caption, _) =
            frame(0.1, vec![Event::PointerMoved(hit.center())], false);
        assert_eq!(next, hit);
        assert_eq!(caption, label);
        assert_eq!(expanded, hit);
        assert_eq!(
            frame(0.2, vec![Event::PointerMoved(pos2(400., 160.))], false).1,
            rest
        );
        frame(0.3, vec![], true);
        let (_, focused, _, activated) = frame(
            0.4,
            vec![Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            false,
        );
        assert_eq!(focused, hit);
        assert!(activated);
    }
    #[test]
    fn reverse_from_current_bounds() {
        let mut a = Transition::default();
        assert_eq!(a.sample(0., true, 0.2), 0.);
        let mid = a.sample(0.06, true, 0.2);
        assert!(mid > 0.3 && mid < 1.);
        assert_eq!(a.sample(0.06, false, 0.2), mid);
        assert!(a.sample(0.08, false, 0.2) < mid);
        assert_eq!(a.sample(0.27, false, 0.2), 0.);
        assert_eq!(a.sample(0.28, true, 0.2), 0.);
        assert_eq!(a.sample(0.49, true, 0.2), 1.);
    }
}
