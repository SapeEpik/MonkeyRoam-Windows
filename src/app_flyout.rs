// SPDX-License-Identifier: MPL-2.0
use super::*;
use shell::associations;

pub(super) fn width(ctx: &Context) -> f32 {
    (ctx.screen_rect().width() - 360.).clamp(200., 308.)
}

pub(super) struct Flyout {
    path: PathBuf,
    channel: associations::Channel,
    rows: Option<Vec<(String, Option<egui::TextureHandle>)>>,
    offset: f32,
    cursor: Option<usize>,
    sheet: usize,
}
impl Flyout {
    pub fn new(path: PathBuf, ctx: &Context, tx: Sender<Msg>, demo: bool, offset: f32) -> Self {
        Self {
            channel: associations::start(path.clone(), ctx.clone(), tx, demo),
            path,
            rows: None,
            offset,
            cursor: None,
            sheet: 0,
        }
    }
    pub fn choose(self, index: usize) {
        let _ = self.channel.choose.send(index);
    }
    pub fn draw(&mut self, ui: &mut Ui, frame: egui::Frame) -> Option<Action> {
        if self.rows.is_none() {
            match self.channel.suggestions.try_recv() {
                Ok(rows) => {
                    self.rows = Some(
                        rows.into_iter()
                            .map(|r| {
                                let icon = r.icon.map(|im| {
                                    ui.ctx().load_texture("Open with", im, Default::default())
                                });
                                (r.name, icon)
                            })
                            .collect(),
                    )
                }
                Err(mpsc::TryRecvError::Disconnected) => self.rows = Some(Vec::new()),
                Err(_) => ui
                    .ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
        let count = self.rows.as_ref().map_or(0, Vec::len);
        let size = width(ui.ctx()) - 22.;
        let mut chosen = None;
        let (down, up, enter) = ui.input(|i| {
            (
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::Enter),
            )
        });
        if down {
            self.cursor = Some(self.cursor.map_or(0, |n| (n + 1) % (count + 1)));
        }
        if up {
            self.cursor = Some(self.cursor.map_or(count, |n| (n + count) % (count + 1)));
        }
        ui.vertical(|ui| {
            ui.set_width(size + 18.);
            let height = ui.ctx().screen_rect().height();
            let limit = (height - 92.).max(96.);
            let paged = count as f32 * 36. > limit;
            let capacity = if paged {
                ((limit - 36.) / 36.).floor() as usize
            } else {
                count.max(1)
            };
            let sheets = count.div_ceil(capacity).max(1);
            self.sheet = self
                .cursor
                .filter(|&n| n < count)
                .map_or(self.sheet, |n| n / capacity)
                .min(sheets - 1);
            let needed = capacity as f32 * 36. + 62. + if paged { 36. } else { 0. };
            ui.add_space(
                (self.offset - 8.).clamp(0., (height - ui.cursor().top() - needed - 6.).max(0.)),
            );
            frame.show(ui, |ui| {
                ui.set_width(size);
                ui.spacing_mut().item_spacing = vec2(0., 0.);

                if let Some(rows) = &self.rows {
                    if rows.is_empty() {
                        ui.weak("No suggested apps");
                    } else {
                        if paged {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.;
                                if ui.button("←").clicked() {
                                    self.sheet = (self.sheet + sheets - 1) % sheets;
                                    self.cursor = None;
                                }
                                ui.label(format!("{} / {}", self.sheet + 1, sheets));
                                if ui.button("→").clicked() {
                                    self.sheet = (self.sheet + 1) % sheets;
                                    self.cursor = None;
                                }
                            });
                        }
                        for (i, (name, icon)) in rows
                            .iter()
                            .enumerate()
                            .skip(self.sheet * capacity)
                            .take(capacity)
                        {
                            let (r, response) = ui.allocate_exact_size(
                                vec2(ui.available_width() - 5., 36.),
                                Sense::click(),
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name)
                            });
                            let active = self.cursor == Some(i);
                            highlight(ui, r, response.hovered() || active);
                            let at = r.left_center() + vec2(17., 0.);
                            if let Some(icon) = icon {
                                ui.painter().image(
                                    icon.id(),
                                    egui::Rect::from_center_size(at, vec2(20., 20.)),
                                    egui::Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
                                    Color32::WHITE,
                                );
                            } else {
                                symbol(ui, at, "\u{e74c}", 16., accent());
                            }
                            let mut job = egui::text::LayoutJob::simple_singleline(
                                name.clone(),
                                FontId::proportional(14.5),
                                ink(),
                            );
                            job.wrap.max_width = r.width() - 45.;
                            job.wrap.max_rows = 1;
                            let text = ui.painter().layout_job(job);
                            let clipped = text.elided;
                            ui.painter().galley(
                                r.left_center() + vec2(39., -text.size().y * 0.5),
                                text,
                                ink(),
                            );
                            if response.clicked() || active && enter {
                                chosen = Some(Action::ChooseHandler(i));
                            }
                            if clipped {
                                response.on_hover_text(name);
                            }
                        }
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.add_space(8.);
                        ui.weak("Finding apps…");
                    });
                }
                divider(ui);
                if self.cursor == Some(count) {
                    highlight(
                        ui,
                        egui::Rect::from_min_size(ui.cursor().min, vec2(size, 32.)),
                        true,
                    );
                    if enter {
                        chosen = Some(Action::OpenWith(self.path.clone()));
                    }
                }
                command(
                    ui,
                    "\u{e74c}",
                    "Choose another app",
                    "",
                    Action::OpenWith(self.path.clone()),
                    &mut chosen,
                );
            });
        });
        chosen
    }
}
