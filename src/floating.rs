// SPDX-License-Identifier: MPL-2.0
//! Shared presenter. The caller retains command ownership and target validation.
use super::*;
use horizon::favorite_glass::motion;

fn art(name: &str) -> Option<&'static [u8]> {
    macro_rules! images {($($n:literal),*)=>{match name {$($n=>Some(include_bytes!(concat!("../assets/menu/",$n,".png")).as_slice())),*,_=>None}}}
    images!(
        "close", "cloud", "copy", "cut", "delete", "download", "drive", "edit", "explorer", "file",
        "folder", "grid", "hide", "image", "info", "link", "multi", "network", "next", "open",
        "paste", "pin", "plus", "refresh", "rename", "restore", "search", "share", "sort", "split",
        "tab", "unpin", "window"
    )
}
fn color(name: &str) -> C {
    if palette::current().contrast {
        return accent();
    }
    let [r, g, b] = match name {
        "cut" | "copy" | "paste" | "link" | "file" | "refresh" | "restore" => [130, 239, 207],
        "pin" | "unpin" | "rename" | "edit" | "share" | "sort" | "multi" => [212, 171, 255],
        "delete" | "close" => [255, 136, 155],
        "hide" | "explorer" => [255, 202, 133],
        "info" | "grid" => [167, 191, 255],
        "drive" | "network" => [146, 250, 242],
        _ => [137, 223, 255],
    };
    C::from_rgb(r, g, b)
}
pub(super) fn icon(ui: &Ui, at: egui::Pos2, name: &str, size: f32, c: C) {
    if name == "template" {
        return;
    }
    let Some(bytes) = art(name) else {
        symbol(ui, at, name, size * 0.83, c);
        return;
    };
    let key = egui::Id::new(("menu-vector", name));
    let tex = ui
        .ctx()
        .data(|d| d.get_temp::<egui::TextureHandle>(key))
        .unwrap_or_else(|| {
            let im = image::load_from_memory(bytes)
                .expect("bundled menu icon")
                .into_rgba8();
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [im.width() as usize, im.height() as usize],
                im.as_raw(),
            );
            let tex = ui.ctx().load_texture(name, image, Default::default());
            ui.ctx().data_mut(|d| d.insert_temp(key, tex.clone()));
            tex
        });
    ui.painter().image(
        tex.id(),
        Rect::from_center_size(at, vec2(size, size)),
        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
        c,
    );
}
fn glyph(g: &str) -> &str {
    match g {
        "\u{e8e5}" => "open",
        "\u{e8a7}" => "tab",
        "\u{e89f}" => "split",
        "\u{e77f}" => "paste",
        "\u{e71b}" => "link",
        "\u{e718}" => "pin",
        "\u{e77a}" => "unpin",
        "\u{e946}" => "info",
        "\u{e8da}" | "\u{e838}" => "explorer",
        "\u{e8c8}" => "copy",
        "\u{e8ac}" => "rename",
        "\u{e721}" => "search",
        "\u{e72c}" => "refresh",
        "\u{e710}" => "plus",
        "\u{e7a7}" => "restore",
        "\u{e8cb}" => "sort",
        "\u{e8f4}" | "\u{e8b7}" => "folder",
        "\u{e711}" => "close",
        "\u{e890}" => "hide",
        "\u{e8a5}" => "file",
        "\u{e753}" => "cloud",
        "" => "grid",
        _ => g,
    }
}
pub(crate) fn frame(ctx: &Context) -> Frame {
    let mut f = Frame::popup(&ctx.style())
        .fill(if palette::current().contrast {
            C::BLACK
        } else {
            horizon::chrome(248)
        })
        .inner_margin(8)
        .corner_radius(18);
    f.stroke = Stroke::new(
        1_f32,
        if palette::current().contrast {
            ink()
        } else {
            C::from_rgb(74, 80, 103)
        },
    );
    f
}
// egui finalizes each frame background after laying out its contents.
// Mark only our menu layer, including the built-in Tab and Recycle Bin
// popups. Resolve the final rectangles after layout, before tessellation.
pub(crate) fn mark(ui: &Ui) {
    let layer = ui.layer_id();
    ui.data_mut(|d| d.insert_temp(egui::Id::new("menu-material"), layer));
}
pub(crate) fn finish(ctx: &Context) {
    let id = egui::Id::new("menu-material");
    let Some(layer) = ctx.data_mut(|d| {
        let layer = d.get_temp::<egui::LayerId>(id);
        if layer.is_some() {
            d.remove::<egui::LayerId>(id)
        }
        layer
    }) else {
        return;
    };
    let look = palette::current();
    if !look.backdrop {
        return;
    }
    let strength = look.strength();
    let base = horizon::chrome(255);
    ctx.graphics_mut(|graphics| {
        let Some(list) = graphics.get_mut(layer) else {
            return;
        };
        for i in 0..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(i), |item| {
                frost_frame(&mut item.shape, base, strength);
            });
        }
    })
}
fn frost_frame(shape: &mut egui::Shape, base: C, strength: f32) {
    use egui::Shape;
    // Frame::paint outputs either a rect or a shadow followed by a rect.
    let panel = match shape {
        Shape::Vec(parts) => match parts.last_mut() {
            Some(Shape::Rect(r)) => r,
            _ => return,
        },
        Shape::Rect(r) => r,
        _ => return,
    };
    if panel.corner_radius != egui::CornerRadius::same(18)
        || panel.stroke.width <= 0.
        || panel.blur_width != 0.
        || panel.fill.a() == 0
    {
        return;
    }
    let rect = panel.rect;
    let strip = rect.height() <= 68.;
    let tint = if strip {
        base.lerp_to_gamma(C::from_rgb(70, 80, 113), 0.50)
    } else {
        base
    };
    let opacity = if strip { 132. } else { 151. };
    let fade = panel.fill.a() as f32 / 248.;
    panel.fill = C::from_rgba_unmultiplied(
        tint.r(),
        tint.g(),
        tint.b(),
        ((248. - (248. - opacity) * strength) * fade) as u8,
    );
    panel.stroke.color = C::from_rgba_unmultiplied(209, 231, 255, (85. * fade) as u8);
    let blur = crate::backdrop::callback(rect, 18.);
    if let Shape::Vec(parts) = shape {
        if let Some(Shape::Rect(shadow)) = parts.first_mut() {
            shadow.fill = shadow.fill.gamma_multiply(0.52)
        }
        parts.insert(0, blur);
    } else {
        *shape = Shape::Vec(vec![blur, std::mem::replace(shape, Shape::Noop)]);
    }
}
pub(super) fn shortcut_surface(ui: &Ui, rect: Rect) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let look = palette::current();
    let mut shape = frame(ui.ctx()).inner_margin(0).paint(rect.shrink(1.));
    if look.backdrop {
        frost_frame(&mut shape, horizon::chrome(255), look.strength());
    }
    ui.painter().add(shape);
}
pub(crate) fn compact(ui: &Ui) -> bool {
    ui.ctx().screen_rect().height() < 630.
}
pub(crate) fn header(ui: &mut Ui, g: &str, title: &str, detail: &str) {
    mark(ui);
    let small = compact(ui);
    let (r, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), if small { 46. } else { 66. }),
        Sense::hover(),
    );
    let at = r.left_center() + vec2(if small { 24. } else { 34. }, 0.);
    let tint = color(g);
    let tile = Rect::from_center_size(at, egui::Vec2::splat(if small { 34. } else { 45. }));
    ui.painter()
        .rect_filled(tile, 12., tint.gamma_multiply(0.13));
    ui.painter().rect_stroke(
        tile,
        12.,
        (1., tint.gamma_multiply(0.38)),
        egui::StrokeKind::Inside,
    );
    icon(ui, at, g, if small { 21. } else { 26. }, tint);
    let x = tile.right() + 12.;
    let painter = ui.painter().with_clip_rect(
        Rect::from_min_max(pos2(x, r.top()), r.max - vec2(6., 0.)).intersect(ui.clip_rect()),
    );
    for (s, y, n, c) in [
        (title, if detail.is_empty() { 0. } else { -10. }, 15., ink()),
        (detail, 10., 12.5, muted()),
    ] {
        if !s.is_empty() {
            let mut job =
                egui::text::LayoutJob::simple_singleline(s.into(), FontId::proportional(n), c);
            job.wrap.max_width = (r.right() - x - 8.).max(1.);
            job.wrap.max_rows = 1;
            let galley = ui.fonts(|f| f.layout_job(job));
            painter.galley(pos2(x, r.center().y + y - galley.size().y * 0.5), galley, c);
        }
    }
    ui.painter()
        .hline(r.left() + 6. ..=r.right() - 6., r.bottom(), (1., frost(31)));
    ui.add_space(if small { 3. } else { 6. });
}
#[derive(Default, Clone)]
struct Keys {
    pass: u64,
    rows: Vec<(egui::Id, String)>,
    prefix: String,
    last: f64,
}
fn register(ui: &Ui, b: &Response, name: &str) {
    let ctx = ui.ctx();
    let id = ui.layer_id().id.with("menu-keys");
    let pass = ctx.cumulative_pass_nr();
    let first = ctx.data(|d| d.get_temp::<u64>(id.with("pass")) != Some(pass));
    if first {
        let mut keys = ctx
            .data_mut(|d| d.remove_temp::<Keys>(id))
            .unwrap_or_default();
        let rows = &keys.rows;
        if keys.pass + 1 == pass && !rows.is_empty() {
            let index = rows
                .iter()
                .position(|(id, _)| ctx.memory(|m| m.has_focus(*id)));
            let n = rows.len();
            let next = ctx.input(|i| {
                if i.key_pressed(Key::Home) {
                    return Some(0);
                }
                if i.key_pressed(Key::End) {
                    return Some(n - 1);
                }
                if i.key_pressed(Key::ArrowDown) {
                    return Some(index.map_or(0, |x| (x + 1) % n));
                }
                if i.key_pressed(Key::ArrowUp) {
                    return Some(index.map_or(n - 1, |x| (x + n - 1) % n));
                }
                if !i.modifiers.ctrl && !i.modifiers.alt {
                    for event in &i.events {
                        if let egui::Event::Text(s) = event {
                            if i.time - keys.last > 0.8 {
                                keys.prefix.clear()
                            }
                            keys.last = i.time;
                            keys.prefix.push_str(&s.to_lowercase());
                            return rows
                                .iter()
                                .position(|(_, label)| label.starts_with(&keys.prefix));
                        }
                    }
                }
                None
            });
            if let Some(i) = next {
                ctx.memory_mut(|m| m.request_focus(rows[i].0));
            }
        } else {
            keys.prefix.clear()
        }
        keys.rows.clear();
        keys.pass = pass;
        ctx.data_mut(|d| {
            d.insert_temp(id, keys);
            d.insert_temp(id.with("pass"), pass)
        });
    }
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Keys>(id)
            .rows
            .push((b.id, name.to_lowercase()))
    });
}
fn hit(ui: &mut Ui, size: egui::Vec2, name: &str, g: &str, enabled: bool) -> (Response, f32, C) {
    let enabled = enabled && ui.is_enabled();
    let (r, b) = ui.allocate_exact_size(
        size,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    b.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, name));
    let c = color(g);
    if !enabled {
        return (b, 0., muted().gamma_multiply(0.6));
    }
    register(ui, &b, name);
    if b.gained_focus() {
        b.scroll_to_me(None)
    }
    let hot = b.hovered() || b.has_focus();
    let animate = motion(ui.ctx(), ui.input(|i| i.time));
    let t = if animate {
        ui.ctx().animate_bool_with_time(b.id.with("hot"), hot, 0.12)
    } else {
        f32::from(hot)
    };
    let press = if animate {
        ui.ctx()
            .animate_bool_with_time(b.id.with("press"), b.is_pointer_button_down_on(), 0.08)
    } else {
        0.
    };
    let r = r.shrink2(r.size() * (press * 0.0115)).shrink(1.);
    if t > 0. {
        ui.painter().rect_filled(r, 11., c.gamma_multiply(0.14 * t));
        ui.painter().rect_stroke(
            r,
            11.,
            (
                1.,
                if b.has_focus() {
                    accent()
                } else {
                    c.gamma_multiply(0.33 * t)
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
    (b.on_hover_cursor(egui::CursorIcon::PointingHand), -t, c)
}
pub(crate) fn row_height(ui: &Ui) -> f32 {
    if compact(ui) {
        25.
    } else if ui.ctx().screen_rect().height() < 810. {
        32.
    } else {
        39.
    }
}
pub(crate) fn row(ui: &mut Ui, g: &str, title: &str, hint: &str, enabled: bool) -> bool {
    let g = glyph(g);
    let h = row_height(ui);
    let (b, lift, c) = hit(ui, vec2(ui.available_width(), h), title, g, enabled);
    let r = b.rect;
    icon(ui, r.left_center() + vec2(20., lift), g, 18., c);
    let color = if enabled && ui.is_enabled() {
        ink()
    } else {
        muted().gamma_multiply(0.6)
    };
    let end = if matches!(hint, "❯" | "›" | "✓") {
        icon(
            ui,
            r.right_center() - vec2(14., 0.),
            if hint == "✓" { "\u{e73e}" } else { "next" },
            15.,
            c,
        );
        r.right() - 26.
    } else {
        ui.painter()
            .text(
                r.right_center() - vec2(8., 0.),
                Align2::RIGHT_CENTER,
                hint,
                FontId::proportional(12.),
                muted(),
            )
            .left()
            - 4.
    };
    let mut job = egui::text::LayoutJob::simple_singleline(
        title.to_owned(),
        FontId::proportional(14.),
        color,
    );
    job.wrap.max_width = (end - r.left() - 41.).max(1.);
    job.wrap.max_rows = 1;
    let galley = ui.fonts(|f| f.layout_job(job));
    if galley.elided {
        b.clone().on_hover_text(title);
    }
    ui.painter().galley(
        r.left_center() + vec2(41., -galley.size().y * 0.5),
        galley,
        color,
    );
    let submenu = matches!(hint, "❯" | "›");
    let over = hint == "❯" && b.hovered() && !ui.input(|i| i.pointer.any_down());
    // Fire once per pointer entry. Escape must not reopen a submenu
    // while the pointer is still over its parent.
    let mut expand = false;
    if hint == "❯" {
        let id = b.id.with("disclosure");
        let pass = ui.ctx().cumulative_pass_nr();
        let now = ui.input(|i| i.time);
        if over {
            let (last, start, sent) = ui
                .data(|d| d.get_temp::<(u64, f64, bool)>(id))
                .unwrap_or((pass, now, false));
            let (start, sent) = if last + 1 == pass {
                (start, sent)
            } else {
                (now, false)
            };
            let delay = if motion(ui.ctx(), now) { 0.18 } else { 0. };
            if !sent {
                expand = now - start >= delay;
                if !expand {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_secs_f64(
                            delay - (now - start),
                        ))
                }
            }
            ui.data_mut(|d| d.insert_temp(id, (pass, start, sent || expand)));
        }
    }
    enabled
        && ui.is_enabled()
        && (b.clicked()
            || expand
            || (submenu && b.has_focus() && ui.input(|i| i.key_pressed(Key::ArrowRight))))
}
pub(crate) type Tool<'a> = (&'a str, &'a str, &'a str, bool);
pub(crate) fn strip(ui: &mut Ui, width: f32, tools: &[Tool<'_>]) -> Option<usize> {
    ui.spacing_mut().item_spacing = vec2(0., 0.);
    ui.set_width(width);
    if tools.is_empty() {
        return None;
    }
    let mut pick = None;
    let pass = ui.ctx().cumulative_pass_nr();
    let now = ui.input(|i| i.time);
    let id = ui.id().with("strip-entry");
    let start = ui
        .data(|d| d.get_temp::<(u64, f64)>(id))
        .filter(|(p, _)| *p + 1 == pass)
        .map_or(now, |(_, start)| start);
    ui.data_mut(|d| d.insert_temp(id, (pass, start)));
    let t = if motion(ui.ctx(), now) {
        ((now - start) / 0.185).clamp(0., 1.) as f32
    } else {
        1.
    };
    let travel = 7. * (1. - t).powi(2);
    if t < 1. {
        ui.ctx().request_repaint()
    }
    ui.add_space(travel);
    let mut f = frame(ui.ctx()).inner_margin(5);
    if !palette::current().contrast {
        f.fill = C::from_rgba_unmultiplied(44, 46, 71, 244)
    }
    f.show(ui, |ui| {
        ui.horizontal(|ui| {
            let w = (width - 12.) / tools.len() as f32;
            let h = if compact(ui) { 44. } else { 55. };
            for (i, &(g, short, full, enabled)) in tools.iter().enumerate() {
                let (b, lift, c) = hit(ui, vec2(w, h), full, g, enabled);
                icon(
                    ui,
                    b.rect.center_top() + vec2(0., h * 0.32 + lift),
                    g,
                    21.,
                    c,
                );
                ui.painter().text(
                    b.rect.center_bottom() - vec2(0., 4.),
                    Align2::CENTER_BOTTOM,
                    short,
                    FontId::proportional(12.),
                    if enabled { ink() } else { muted() },
                );
                if b.on_hover_text(full).clicked() && enabled {
                    pick = Some(i)
                }
            }
        });
    });
    ui.add_space(9. - travel);
    pick
}
