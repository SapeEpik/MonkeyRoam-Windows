// SPDX-License-Identifier: MPL-2.0
//! In-panel editor. No Windows dialog and no mutation until explicit review.
use super::*;
use crate::share_plan::{Draft, Plan, Rights};
enum Reply {
    Reviewed(Result<Plan, String>),
    Applied(Result<String, String>),
}
pub(super) struct Editor {
    draft: Draft,
    plan: Option<Plan>,
    result: Option<String>,
    rx: Option<Receiver<Reply>>,
    error: String,
    drive_ack: bool,
    applying: bool,
}
fn primary(ui: &mut Ui, name: &str, enabled: bool) -> bool {
    ui.add_enabled(
        enabled,
        egui::Button::new(
            RichText::new(name)
                .color(Color32::from_rgb(12, 20, 28))
                .strong(),
        )
        .fill(accent())
        .min_size(vec2(120., 32.))
        .corner_radius(8.),
    )
    .clicked()
}
fn row(ui: &mut Ui, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [110., 22.],
            egui::Label::new(RichText::new(key).color(muted())),
        );
        ui.add(egui::Label::new(value).wrap().selectable(true));
    });
}
impl Editor {
    pub fn new(path: &Path) -> Self {
        Self {
            draft: Draft {
                path: path.to_owned(),
                name: path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                account: String::new(),
                rights: Rights::Read,
            },
            plan: None,
            result: None,
            rx: None,
            error: String::new(),
            drive_ack: false,
            applying: false,
        }
    }
    #[cfg(feature = "capture")]
    pub fn sample(path: &Path, review: bool) -> Self {
        let mut editor = Self::new(path);
        editor.draft.account = r"STUDIO\Designers".into();
        editor.draft.name = "Studio archive".into();
        if review {
            editor.plan = editor.draft.clone().prepare(true).ok();
        }
        editor
    }
    fn dispatch(&mut self, ctx: &Context, job: impl FnOnce() -> Reply + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.error.clear();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
    }
    fn poll(&mut self, ctx: &Context) {
        let Some(rx) = &self.rx else { return };
        let answer = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Err(_) => {
                self.error = "Windows did not return a result. Refresh before retrying.".into();
                self.rx = None;
                self.applying = false;
                self.plan = None;
                return;
            }
        };
        self.rx = None;
        self.applying = false;
        self.drive_ack = false;
        match answer {
            Reply::Reviewed(Ok(plan)) => self.plan = Some(plan),
            Reply::Reviewed(Err(e)) => self.error = e,
            Reply::Applied(Ok(path)) => self.result = Some(path),
            Reply::Applied(Err(e)) => {
                self.error = e;
                self.plan = None;
            }
        }
    }
    pub fn applying(&self) -> bool {
        self.applying
    }
    fn reviewed(&self) -> bool {
        self.plan.is_some() && (self.draft.path.parent().is_some() || self.drive_ack)
    }
    pub fn show(&mut self, ui: &mut Ui, graphite: bool, demo: bool) -> bool {
        self.poll(ui.ctx());
        let mut leave = false;
        let drive = self.draft.path.parent().is_none();
        let tight = ui.ctx().screen_rect().height() < 630.;
        let small = if tight { 4. } else { 9. };
        ui.spacing_mut().item_spacing.y = small;
        let title = if self.result.is_some() {
            "Share created"
        } else if self.plan.is_some() {
            "Review sharing"
        } else {
            "Advanced sharing"
        };
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(31., 31.), Sense::hover());
            ui.painter()
                .rect_filled(r, 8., accent().gamma_multiply(0.13));
            symbol(ui, r.center(), "\u{e72d}", 17., accent());
            ui.label(RichText::new(title).size(18.).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak(if drive {
                    "Entire drive"
                } else {
                    "Folder and contents"
                });
            });
        });
        if let Some(path) = &self.result {
            card(graphite).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(path).color(accent()).size(17.));
                ui.weak("Access also depends on filesystem permissions.");
            });
            return primary(ui, "Done", true);
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        if let Some(plan) = &self.plan {
            card(graphite).show(ui, |ui| {
                ui.set_width(ui.available_width());
                row(ui, "Local path", &plan.draft.path.display().to_string());
                ui.separator();
                row(ui, "Network path", &plan.network);
                ui.separator();
                row(ui, "Account", &plan.draft.account);
                ui.separator();
                row(ui, "Share access", plan.draft.rights.label());
                ui.collapsing("Windows identifier", |ui| {
                    ui.monospace(&plan.sid);
                });
            });
            ui.weak("This creates a persistent SMB share. Existing filesystem permissions stay unchanged.");
            if drive {
                ui.checkbox(
                    &mut self.drive_ack,
                    "I want to share the entire drive, including its subfolders.",
                );
            }
        } else {
            card(graphite).show(ui, |ui| {
                ui.set_width(ui.available_width());
                row(ui, "Local path", &self.draft.path.display().to_string());
                ui.separator();
                ui.add_enabled_ui(self.rx.is_none(), |ui| {
                    for (label, value, hint) in [
                        ("Share name", &mut self.draft.name, "Name on the network"),
                        (
                            "User or group",
                            &mut self.draft.account,
                            r"COMPUTER\user or DOMAIN\group",
                        ),
                    ] {
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [110., 22.],
                                egui::Label::new(RichText::new(label).color(muted())),
                            );
                            let field = ui.add(
                                egui::TextEdit::singleline(value)
                                    .hint_text(hint)
                                    .margin(egui::Margin::symmetric(10, 6))
                                    .desired_width(f32::INFINITY)
                                    .char_limit(256),
                            );
                            #[cfg(test)]
                            assert!(
                                field.rect.width() > 240.,
                                "sharing input clipped: {:?}",
                                field.rect
                            );
                            let _ = field;
                        });
                    }
                });
            });
            card(graphite).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.strong("Share access");
                    ui.add_space(12.);
                    for right in [Rights::Read, Rights::Change] {
                        let selected = self.draft.rights == right;
                        let choice =
                            egui::Button::new(RichText::new(right.label()).color(if selected {
                                accent()
                            } else {
                                muted()
                            }))
                            .fill(if selected {
                                accent().gamma_multiply(0.14)
                            } else {
                                Color32::TRANSPARENT
                            })
                            .corner_radius(7.);
                        if ui.add_sized([130., 29.], choice).clicked() && self.rx.is_none() {
                            self.draft.rights = right;
                        }
                    }
                });
                ui.weak(match self.draft.rights {
                    Rights::Read => "View, open and copy files. No changes through this share.",
                    Rights::Change => {
                        "View, create, modify and delete files where the filesystem permits."
                    }
                });
            });
            if drive {
                ui.colored_label(Color32::from_rgb(246,185,104),"This includes every folder on the drive. Share a specific folder to limit access.");
            }
        }
        if self.rx.is_some() {
            ui.horizontal(|ui| {
                crate::progress::busy(ui);
                ui.weak(if self.applying {
                    "Creating share…"
                } else {
                    "Checking folder and account…"
                });
            });
        } else {
            ui.horizontal(|ui| {
                if ui.button("Back").clicked() {
                    if self.plan.take().is_none() {
                        leave = true;
                    }
                    self.error.clear();
                    self.drive_ack = false;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(plan) = self.plan.clone() {
                        if primary(ui, "Create share", self.reviewed() && !demo) {
                            self.applying = true;
                            self.dispatch(ui.ctx(), move || Reply::Applied(plan.publish()));
                        }
                    } else if primary(
                        ui,
                        "Review",
                        !self.draft.name.is_empty() && !self.draft.account.is_empty(),
                    ) {
                        let draft = self.draft.clone();
                        self.dispatch(ui.ctx(), move || Reply::Reviewed(draft.prepare(demo)));
                    }
                });
            });
        }
        leave
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drive_review_needs_explicit_confirmation_and_demo_cannot_publish() {
        for path in [r"D:\", r"D:\Reports"] {
            let mut s = Editor::new(Path::new(path));
            assert_eq!(s.draft.rights.label(), "Read only");
            assert!(!s.reviewed());
            s.draft.name = "Reports".into();
            s.draft.account = "Demo".into();
            s.plan = Some(s.draft.clone().prepare(true).unwrap());
            assert_eq!(s.reviewed(), path.len() > 3);
            s.drive_ack = true;
            assert!(s.reviewed());
            assert!(s.plan.unwrap().publish().is_err());
        }
    }
}
