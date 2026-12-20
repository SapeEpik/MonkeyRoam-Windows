// SPDX-License-Identifier: MPL-2.0
//! Application-rendered selection menu. Windows supplies the localized actions.
use super::*;
use shell::more::{Channel, Page, Pick};

pub(super) enum Outcome {
    Stay,
    Root,
    Close,
}
pub(super) struct More {
    channel: Channel,
    page: Option<Page>,
    textures: Vec<Option<egui::TextureHandle>>,
    cursor: Option<usize>,
    sheet: usize,
    failed: bool,
}

impl More {
    pub(super) fn new(channel: Channel) -> Self {
        Self {
            channel,
            page: None,
            textures: Vec::new(),
            cursor: None,
            sheet: 0,
            failed: false,
        }
    }

    pub(super) fn show(&mut self, ctx: &Context, area: egui::Area, frame: egui::Frame) -> Outcome {
        if self.page.is_none() && !self.failed {
            match self.channel.pages.try_recv() {
                Ok(mut page) => {
                    self.textures = page
                        .rows
                        .iter_mut()
                        .map(|r| {
                            r.icon
                                .take()
                                .map(|im| ctx.load_texture("Shell icon", im, Default::default()))
                        })
                        .collect();
                    self.page = Some(page);
                    self.sheet = 0;
                    self.cursor = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.failed = true,
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
        let mut pick = None;

        if let Some(page) = &self.page {
            let keys = ctx.input(|i| {
                (
                    i.key_pressed(Key::ArrowDown),
                    i.key_pressed(Key::ArrowUp),
                    i.key_pressed(Key::Enter),
                    i.key_pressed(Key::ArrowRight),
                )
            });
            if keys.0 || keys.1 {
                let len = page.rows.len();
                let start = self
                    .cursor
                    .unwrap_or(if keys.0 { len.saturating_sub(1) } else { 0 });
                self.cursor = (1..=len)
                    .map(|d| {
                        if keys.0 {
                            (start + d) % len
                        } else {
                            (start + len - d) % len
                        }
                    })
                    .find(|i| page.rows[*i].enabled);
            }
            if let Some(i) = self.cursor {
                if keys.2 || keys.3 && page.rows[i].child {
                    pick = Some(Pick::Item(i));
                }
            }
        }
        // Size against the whole viewport. Taking available_height here
        // would limit the menu to the space below the pointer.
        let screen = ctx.screen_rect();
        let count = self.page.as_ref().map_or(0, |p| p.rows.len());
        let available = (screen.height() - 88.).max(32.);
        let capacity = ((available / 26.).floor() as usize).max(1);
        let columns = count
            .div_ceil(capacity)
            .clamp(1, ((screen.width() - 42.) / 280.).floor().max(1.) as usize);
        let per_column = count.div_ceil(columns).clamp(1, capacity);
        let per_sheet = per_column * columns;
        let sheets = count.div_ceil(per_sheet).max(1);
        self.sheet = self
            .cursor
            .map_or(self.sheet, |n| n / per_sheet)
            .min(sheets - 1);
        let row_height = (available / per_column as f32).floor().min(32.);
        let width = ((screen.width() - 42.) / columns as f32).min(330.);
        let response = egui::Modal::new(egui::Id::new("orbit-item-menu"))
            .area(area)
            .frame(frame)
            .backdrop_color(Color32::TRANSPARENT)
            .show(ctx, |ui| {
                floating::mark(ui);
                ui.set_width(width * columns as f32);
                ui.spacing_mut().item_spacing = vec2(0., 0.);
                let (header, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::hover());
                let mut r = header;
                if sheets > 1 {
                    r.max.x -= 110.;
                    let center = header.right_center() - vec2(55., 0.);
                    ui.painter().text(
                        center,
                        Align2::CENTER_CENTER,
                        format!("{} / {}", self.sheet + 1, sheets),
                        FontId::proportional(13.),
                        ink(),
                    );
                    for (n, x, label) in [(0, -40., "←"), (1, 40., "→")] {
                        let rect =
                            egui::Rect::from_center_size(center + vec2(x, 0.), vec2(28., 28.));
                        let b = ui.interact(rect, ui.id().with(("page", n)), Sense::click());
                        highlight(ui, rect, b.hovered());
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            label,
                            FontId::proportional(16.),
                            accent(),
                        );
                        if b.clicked() {
                            self.cursor = None;
                            self.sheet =
                                (self.sheet + if n == 0 { sheets - 1 } else { 1 }) % sheets;
                        }
                    }
                }
                let back = ui.interact(r, ui.id().with("back"), Sense::click());
                highlight(ui, r, back.hovered());
                symbol(
                    ui,
                    r.left_center() + vec2(17., 0.),
                    "\u{e72b}",
                    15.,
                    accent(),
                );
                let title = self
                    .page
                    .as_ref()
                    .map_or("More options", |p| p.title.as_str());
                ui.painter()
                    .with_clip_rect(r.intersect(ui.clip_rect()))
                    .text(
                        r.left_center() + vec2(39., 0.),
                        Align2::LEFT_CENTER,
                        title,
                        FontId::proportional(15.),
                        accent(),
                    );
                if back.on_hover_text("Back").clicked() {
                    pick = Some(Pick::Back);
                }
                divider(ui);
                let Some(page) = &self.page else {
                    ui.horizontal(|ui| {
                        ui.add_space(12.);
                        if self.failed {
                            ui.weak("Windows commands unavailable.");
                        } else {
                            ui.spinner();
                            ui.add_space(8.);
                            ui.weak("Loading commands…");
                        }
                    });
                    return;
                };
                if page.rows.is_empty() {
                    ui.weak("No commands available.");
                }
                let start = self.sheet * per_sheet;
                let origin = ui.cursor().min;
                let mut bottom = origin.y;
                for column in 0..columns {
                    let x = origin.x + width * column as f32;
                    let first = start + column * per_column;
                    let mut y = origin.y;
                    for (i, row) in page.rows.iter().enumerate().skip(first).take(per_column) {
                        if row.label.is_empty() {
                            if y > origin.y && i + 1 < first + per_column {
                                ui.painter().hline(
                                    x + 8. ..=x + width - 8.,
                                    y + 4.,
                                    Stroke::new(1_f32, Color32::from_white_alpha(26)),
                                );
                                y += 9.;
                            }
                            continue;
                        }
                        let rect = egui::Rect::from_min_size(
                            egui::pos2(x + 2., y),
                            vec2(width - 4., row_height),
                        );
                        y += row_height;
                        let res = ui.interact(
                            rect,
                            ui.id().with(("action", page.depth, i)),
                            if row.enabled {
                                Sense::click()
                            } else {
                                Sense::hover()
                            },
                        );
                        res.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                row.enabled,
                                &row.label,
                            )
                        });
                        let active = self.cursor == Some(i);
                        let hover = row.enabled && (res.hovered() || active || res.has_focus());
                        highlight(ui, rect, hover);
                        let at = rect.left_center() + vec2(17., 0.);
                        let tint = if hover { accent() } else { muted() };
                        if row.checked {
                            symbol(ui, at, "\u{e73e}", 15., accent());
                        } else if let Some(tex) = &self.textures[i] {
                            ui.painter().image(
                                tex.id(),
                                egui::Rect::from_center_size(at, vec2(17., 17.)),
                                egui::Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
                                if row.enabled {
                                    Color32::WHITE
                                } else {
                                    Color32::from_white_alpha(100)
                                },
                            );
                        } else {
                            symbol(ui, at, row.glyph, 15., tint);
                        }
                        if row.child {
                            symbol(
                                ui,
                                rect.right_center() - vec2(14., 0.),
                                "\u{e76c}",
                                12.,
                                tint,
                            );
                        }
                        let mut job = egui::text::LayoutJob::simple_singleline(
                            row.label.clone(),
                            FontId::proportional(14.5),
                            if row.enabled { ink() } else { muted() },
                        );
                        job.wrap.max_width = rect.width() - 68.;
                        job.wrap.max_rows = 1;
                        let text = ui.painter().layout_job(job);
                        let clipped = text.elided;
                        ui.painter().galley(
                            rect.left_center() + vec2(39., -text.size().y * 0.5),
                            text,
                            ink(),
                        );
                        if row.enabled && res.clicked() {
                            pick = Some(Pick::Item(i));
                        }
                        if clipped {
                            res.on_hover_text(&row.label);
                        }
                    }
                    bottom = bottom.max(y);
                }
                for n in 1..columns {
                    ui.painter().vline(
                        origin.x + n as f32 * width,
                        origin.y..=bottom,
                        Stroke::new(1_f32, Color32::from_white_alpha(28)),
                    );
                }
                ui.allocate_space(vec2(width * columns as f32, bottom - origin.y));
            });
        if ctx.input(|i| i.key_pressed(Key::Tab)) {
            return Outcome::Close;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            pick = Some(Pick::Back)
        } else if response.should_close() {
            return Outcome::Close;
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::Backspace)) {
            pick = Some(Pick::Back);
        }
        if let Some(pick) = pick {
            let Some(page) = &self.page else {
                return Outcome::Root;
            };
            if matches!(pick, Pick::Back) && page.depth == 0 {
                return Outcome::Root;
            }
            let invoke = matches!(pick,Pick::Item(i) if !page.rows[i].child);
            if self.channel.pick.send(pick).is_err() || invoke {
                return Outcome::Close;
            }
            self.page = None;
            ctx.request_repaint();
        }
        Outcome::Stay
    }
}

#[test]
fn keyboard_skips_disabled_rows_and_navigates_without_invoking() {
    use shell::more::Row;
    use std::sync::mpsc;
    let ctx = Context::default();
    view::theme(&ctx);
    let (pick, requests) = mpsc::channel();
    let (tx, pages) = mpsc::channel();
    let mut more = More::new(Channel { pick, pages });
    let row = |text: &str, enabled, child| Row {
        label: text.into(),
        enabled,
        child,
        checked: false,
        glyph: "",
        icon: None,
    };
    tx.send(Page {
        title: "More options".into(),
        depth: 0,
        rows: vec![
            row("Unavailable", false, false),
            row("", false, false),
            row("Send to", true, true),
        ],
    })
    .unwrap();
    let mut frame = |key: Option<Key>| {
        let mut result = Outcome::Stay;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(850., 530.))),
                events: key
                    .into_iter()
                    .map(|key| egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Default::default(),
                    })
                    .collect(),
                ..Default::default()
            },
            |ctx| {
                result = more.show(
                    ctx,
                    egui::Area::new(egui::Id::new("orbit-item-menu"))
                        .fixed_pos(egui::pos2(300., 200.)),
                    egui::Frame::NONE,
                );
            },
        );
        result
    };
    frame(None);
    frame(Some(Key::ArrowDown));
    frame(Some(Key::ArrowRight));
    assert!(matches!(requests.try_recv(), Ok(Pick::Item(2))));
    tx.send(Page {
        title: "Send to".into(),
        depth: 1,
        rows: vec![row("Destination", true, false)],
    })
    .unwrap();
    frame(None);
    frame(Some(Key::ArrowLeft));
    assert!(matches!(requests.try_recv(), Ok(Pick::Back)));
    assert!(requests.try_recv().is_err());
}

#[test]
fn long_menu_fits_bottom_corner_without_scrolling() {
    use std::sync::mpsc;
    let ctx = Context::default();
    view::theme(&ctx);
    let (pick, _) = mpsc::channel();
    let (tx, pages) = mpsc::channel();
    let mut more = More::new(Channel { pick, pages });
    tx.send(Page {
        title: "More options".into(),
        depth: 0,
        rows: (0..30)
            .map(|i| shell::more::Row {
                label: format!("Command {i}"),
                enabled: true,
                checked: false,
                child: false,
                glyph: "",
                icon: None,
            })
            .collect(),
    })
    .unwrap();
    let screen = egui::Rect::from_min_size(Pos2::ZERO, vec2(850., 530.));
    let frame = |more: &mut More| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let area = egui::Area::new(egui::Id::new("orbit-item-menu"))
                    .fixed_pos(egui::pos2(848., 528.))
                    .constrain(true);
                more.show(ctx, area, egui::Frame::popup(&ctx.style()).inner_margin(8));
            },
        )
    };
    for _ in 0..3 {
        frame(&mut more);
    }
    let out = frame(&mut more);
    for i in 0..30 {
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==format!("Command {i}")&&s.clip_rect.intersect(screen).contains_rect(egui::Rect::from_min_size(t.pos,t.galley.size())))),"Command {i} missing");
    }
}
