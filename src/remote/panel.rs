// SPDX-License-Identifier: MPL-2.0
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edit {
    Upload,
    Download,
    Mkdir,
    Rename,
    Delete,
}
impl Edit {
    fn title(self) -> &'static str {
        match self {
            Self::Upload => "Upload",
            Self::Download => "Download",
            Self::Mkdir => "New folder",
            Self::Rename => "Rename",
            Self::Delete => "Delete",
        }
    }
}

fn field(ui: &mut Ui, title: &str, value: &mut String, hint: &str, secret: bool) -> bool {
    ui.label(title);
    let response = ui.add(
        egui::TextEdit::singleline(value)
            .password(secret)
            .hint_text(hint)
            .char_limit(4096)
            .desired_width(f32::INFINITY)
            .margin(egui::Margin::symmetric(8, 6)),
    );
    ui.end_row();
    response.changed()
}
fn primary(ui: &mut Ui, title: &str) -> bool {
    ui.add_sized(
        [108., 32.],
        egui::Button::new(RichText::new(title).color(egui::Color32::BLACK))
            .fill(accent())
            .corner_radius(7.),
    )
    .clicked()
}
impl Remote {
    pub(crate) fn busy(&self) -> bool {
        self.busy.is_some() || self.picker.is_some()
    }
    pub(crate) fn connected(&self) -> bool {
        !self.dir.is_empty()
    }
    pub(crate) fn render(&mut self, ui: &mut Ui, protocol: Protocol) -> bool {
        if self.config.protocol != protocol {
            self.switch(protocol)
        }
        self.poll(ui.ctx());
        let height = (ui.ctx().screen_rect().height() - 190.).max(230.);
        let max = height.min(if self.connected() {
            500.
        } else if protocol == Protocol::Sftp {
            if self.remember {
                470.
            } else {
                420.
            }
        } else {
            400.
        });
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), max),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("remote", protocol as u8, self.connected()))
                    .max_height(max)
                    .min_scrolled_height(max)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = if height < 410. { 4. } else { 7. };
                        if !self.error.is_empty() {
                            ui.colored_label(ui.visuals().error_fg_color, &self.error);
                        }
                        if self.connected() {
                            self.browser(ui)
                        } else {
                            self.form(ui)
                        }
                    })
                    .inner
            },
        )
        .inner
    }
    fn form(&mut self, ui: &mut Ui) -> bool {
        if self.busy() {
            ui.horizontal(|ui| {
                crate::progress::busy(ui);
                ui.label("Connecting…");
            });
            ui.weak("Waiting for the server to respond.");
            return ui.button("Stop waiting").clicked();
        }
        let mut load = None;
        let mut remove = false;
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("saved-remote")
                .width(260.)
                .selected_text(
                    self.editing
                        .map(|i| self.saved[i].title())
                        .unwrap_or_else(|| {
                            format!("New {} connection", self.config.protocol.title())
                        }),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.editing.is_none(), "New connection")
                        .clicked()
                    {
                        load = Some(None)
                    }
                    for (idx, profile) in self
                        .saved
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| p.protocol == self.config.protocol)
                    {
                        if ui
                            .selectable_label(self.editing == Some(idx), profile.title())
                            .clicked()
                        {
                            load = Some(Some(idx))
                        }
                    }
                });
            if self.editing.is_some() {
                remove = ui.button("Forget shortcut").clicked();
            }
        });
        if remove {
            let mut items = self.saved.clone();
            items.remove(self.editing.unwrap());
            match self.persist(items) {
                Ok(()) => load = Some(None),
                Err(e) => self.error = e,
            }
        }
        if let Some(idx) = load {
            self.editing = idx;
            self.remember = idx.is_some();
            self.cleartext = false;
            self.pin = None;
            self.secret = Zeroizing::default();
            self.error.clear();
            self.config = idx
                .map(|i| self.saved[i].clone())
                .unwrap_or_else(|| Config::new(self.config.protocol));
        }
        if let Some(pin) = self.pin.clone() {
            ui.strong("Verify the SSH host key");
            ui.label(format!(
                "{}  ·  port {}",
                self.config.host, self.config.port
            ));
            ui.monospace(&pin);
            ui.label("Compare this SHA256 fingerprint with the server administrator's record before trusting it. No login has been sent.");
            ui.horizontal(|ui| {
                if ui.button("Go back").clicked() {
                    self.pin = None;
                }
                if primary(ui, "Trust and connect") {
                    self.pin = None;
                    self.config.fingerprint = pin;
                    if let Err(e) = self.start(ui.ctx()) {
                        self.error = e;
                    }
                }
            });
            return false;
        }
        let c = &mut self.config;
        let ssh = c.protocol == Protocol::Sftp;
        egui::Grid::new(("remote-fields", c.protocol as u8))
            .num_columns(2)
            .spacing([
                14.,
                if ui.ctx().screen_rect().height() < 620. {
                    3.
                } else {
                    7.
                },
            ])
            .show(ui, |ui| {
                let host_changed =
                    field(ui, "Server", &mut c.host, "Host name or IP address", false);
                ui.label("Port");
                let mut port_changed = false;
                ui.horizontal(|ui| {
                    port_changed = ui
                        .add(egui::DragValue::new(&mut c.port).range(1..=65535))
                        .changed();
                    if !ssh {
                        let default = c.protocol.port(c.secure);
                        if ui
                            .checkbox(
                                &mut c.secure,
                                if c.protocol == Protocol::WebDav {
                                    "HTTPS"
                                } else {
                                    "Explicit TLS (FTPS)"
                                },
                            )
                            .changed()
                        {
                            self.cleartext = false;
                            if c.port == default {
                                c.port = c.protocol.port(c.secure);
                            }
                        }
                    }
                });
                ui.end_row();
                if host_changed || port_changed {
                    c.fingerprint.clear();
                    self.cleartext = false;
                    self.secret = Zeroizing::default();
                }
                field(ui, "Remote folder", &mut c.root, "/", false);
                field(
                    ui,
                    "Username",
                    &mut c.user,
                    if c.protocol == Protocol::WebDav {
                        "Optional for public folders"
                    } else {
                        "Account name"
                    },
                    false,
                );
                if ssh {
                    if field(
                        ui,
                        "Private key",
                        &mut c.key_file,
                        "Optional local OpenSSH key path",
                        false,
                    ) {
                        // A key passphrase must never be reused as a login password.
                        self.secret = Zeroizing::default();
                    }
                    field(
                        ui,
                        "Host key",
                        &mut c.fingerprint,
                        "SHA256 fingerprint or verify on first use",
                        false,
                    );
                }
                field(
                    ui,
                    if c.key_file.is_empty() {
                        "Password"
                    } else {
                        "Passphrase"
                    },
                    &mut self.secret,
                    "Never saved",
                    true,
                );
                if self.remember {
                    field(
                        ui,
                        "Shortcut name",
                        &mut c.name,
                        "Optional display name",
                        false,
                    );
                }
            });
        if !ssh && !c.secure {
            ui.colored_label(
                egui::Color32::GOLD,
                "Unencrypted connection. Passwords and file contents can be read in transit.",
            );
            ui.checkbox(&mut self.cleartext, "Allow cleartext for this connection");
        }
        ui.checkbox(
            &mut self.remember,
            "Save connection details after login (no password)",
        );
        let mut close = false;
        ui.horizontal(|ui| {
            if primary(
                ui,
                if self.editing.is_some() {
                    "Reconnect"
                } else {
                    "Connect"
                },
            ) {
                if let Err(e) = self.start(ui.ctx()) {
                    self.error = e;
                }
            }
            close = ui.button("Cancel").clicked();
        });
        close
    }
    fn browser(&mut self, ui: &mut Ui) -> bool {
        let mut op = None;
        let mut disconnect = false;
        ui.horizontal(|ui| {
            ui.add_sized(
                [ui.available_width() - 145., 25.],
                egui::Label::new(RichText::new(self.config.title()).strong())
                    .truncate()
                    .halign(egui::Align::LEFT),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                disconnect = ui
                    .add_enabled(!self.busy(), egui::Button::new("Disconnect"))
                    .clicked();
            });
        });
        if disconnect {
            self.session = None;
            self.dir.clear();
            self.entries.clear();
            self.selected = None;
            self.action = None;
            self.cleartext = false;
            self.error.clear();
            return false;
        }
        if let Some(p) = &self.busy {
            let total = p.total.load(Relaxed);
            let n = p.bytes.load(Relaxed);
            ui.horizontal(|ui| {
                ui.label(&self.message);
                if let Some(p) = crate::progress::percent(n, total) {
                    ui.label(format!("{p}%"));
                }
                if n > 0 || total > 0 {
                    ui.label(format!("{} transferred", bytes(n)));
                    if ui.button("Cancel").clicked() {
                        p.cancel.store(true, Relaxed);
                    }
                }
            });
            crate::progress::bar(ui, &self.message, n, total, true);
            return false;
        }
        if !self.message.is_empty() {
            ui.weak(&self.message);
        }
        if let Some(edit) = self.action {
            self.editor(ui, edit);
            return false;
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.dir != self.config.root, egui::Button::new("Up"))
                .clicked()
            {
                let parent = self.dir.rsplit_once('/').map_or("", |s| s.0);
                op = Some(Op::List(if parent.is_empty() {
                    "/".into()
                } else {
                    parent.into()
                }));
            }
            if ui.button("Refresh").clicked() {
                op = Some(Op::List(self.dir.clone()));
            }
            ui.add(egui::Label::new(RichText::new(&self.dir).color(accent())).truncate())
                .on_hover_text(&self.dir);
        });
        ui.horizontal_wrapped(|ui| {
            for edit in [
                Edit::Upload,
                Edit::Download,
                Edit::Mkdir,
                Edit::Rename,
                Edit::Delete,
            ] {
                let selected = self.selected.map(|i| &self.entries[i]);
                let enabled = match edit {
                    Edit::Upload | Edit::Mkdir => true,
                    Edit::Download => selected.is_some_and(|e| !e.dir),
                    _ => selected.is_some(),
                };
                if ui
                    .add_enabled(enabled, egui::Button::new(edit.title()))
                    .clicked()
                {
                    self.input = if edit == Edit::Rename {
                        selected.unwrap().name.clone()
                    } else {
                        String::new()
                    };
                    self.action = Some(edit);
                    self.error.clear();
                }
            }
        });
        ui.separator();
        if self.entries.is_empty() {
            ui.weak("Empty folder");
        }

        egui::ScrollArea::vertical()
            .id_salt(("entries", &self.dir))
            .max_height((ui.ctx().screen_rect().height() - 425.).clamp(110., 370.))
            .show_rows(ui, 30., self.entries.len(), |ui, range| {
                for idx in range {
                    let e = &self.entries[idx];
                    ui.horizontal(|ui| {
                        let width = (ui.available_width() - 114.).max(90.);
                        let b = ui
                            .add_sized(
                                [width, 28.],
                                egui::Button::new(RichText::new(&e.name).color(if e.dir {
                                    accent()
                                } else {
                                    crate::view::ink()
                                }))
                                .selected(self.selected == Some(idx))
                                .truncate()
                                .frame(self.selected == Some(idx)),
                            )
                            .on_hover_text(&e.name);
                        if b.clicked() {
                            self.selected = Some(idx)
                        }
                        if b.double_clicked() {
                            self.selected = Some(idx);
                            if e.dir {
                                if let Ok(path) = join(&self.dir, &e.name) {
                                    op = Some(Op::List(path))
                                }
                            } else {
                                self.action = Some(Edit::Download);
                                self.input.clear();
                            }
                        }
                        ui.weak(if e.dir {
                            "Folder".into()
                        } else {
                            e.size.map(bytes).unwrap_or_else(|| "File".into())
                        });
                    });
                }
            });
        ui.horizontal(|ui| {
            ui.weak(format!("{} items", self.entries.len()));
            if let Some(e) = self.selected.map(|i| &self.entries[i]).filter(|e| e.dir) {
                if ui.button("Open folder").clicked() {
                    if let Ok(path) = join(&self.dir, &e.name) {
                        op = Some(Op::List(path))
                    }
                }
            }
        });
        if let Some(op) = op {
            self.run(op)
        }
        false
    }
    fn editor(&mut self, ui: &mut Ui, edit: Edit) {
        let e = self.selected.map(|idx| self.entries[idx].clone());
        ui.strong(edit.title());
        ui.add(egui::Label::new(format!("Remote folder   {}", self.dir)).wrap());
        if matches!(edit, Edit::Delete | Edit::Download | Edit::Rename) {
            let Some(entry) = e.as_ref() else {
                self.action = None;
                return;
            };
            ui.label(&entry.name);
        }
        let pick = matches!(edit, Edit::Upload | Edit::Download);
        if edit == Edit::Delete {
            ui.colored_label(egui::Color32::LIGHT_RED,"Permanent server deletion. This cannot be undone. Only delete folders you know are empty.");
        } else {
            ui.label(match edit {
                Edit::Upload => "Local file to upload",
                Edit::Download => "Local destination folder",
                _ => "New name",
            });
            ui.horizontal(|ui| {
                let width = if pick {
                    ui.available_width() - 95.
                } else {
                    ui.available_width()
                };
                ui.add_sized([width, 30.], egui::TextEdit::singleline(&mut self.input));
                if pick
                    && ui
                        .add_enabled(!self.busy(), egui::Button::new("Browse…"))
                        .clicked()
                    && !self.demo
                {
                    self.picker = Some(if edit == Edit::Download {
                        crate::picker::Picker::folder(&self.input)
                    } else {
                        crate::picker::Picker::file(crate::picker::Mode::Upload, &self.input)
                    });
                }
            });
        }
        if self.picker.is_some() {
            crate::progress::busy(ui);
            return;
        }
        ui.horizontal(|ui| {
            if primary(
                ui,
                if edit == Edit::Delete {
                    "Delete permanently"
                } else {
                    "Confirm"
                },
            ) {
                let input = self.input.clone();
                let op = match edit {
                    Edit::Upload => Op::Upload(input.into()),
                    Edit::Download => Op::Download(e.unwrap(), input.into()),
                    Edit::Mkdir => Op::Mkdir(input),
                    Edit::Rename => Op::Rename(e.unwrap().name, input),
                    Edit::Delete => Op::Delete(e.unwrap()),
                };
                self.run(op);
            }
            if ui.button("Cancel").clicked() {
                self.input.clear();
                self.action = None;
            }
        });
    }
}

#[test]
fn remote_picker_fills_inputs_without_starting_transfers() {
    let ctx = Context::default();
    crate::view::theme(&ctx);
    let fixture = crate::tests::World::new();
    let file = fixture.file("Sample.txt");
    let dir = file.parent().unwrap().to_owned();
    fixture.folder("Destination");
    let mut remote = Remote::new(false);
    remote.entries.push(Entry {
        name: "remote.txt".into(),
        dir: false,
        size: Some(1),
    });
    remote.selected = Some(0);
    for (action, labels, expected) in [
        (Edit::Upload, vec!["Browse…", "Sample.txt"], file),
        (
            Edit::Download,
            vec!["Browse…", "Destination", "Select folder"],
            dir.join("Destination"),
        ),
    ] {
        remote.input.clear();
        for label in labels {
            crate::picker::click(
                &ctx,
                |ctx| {
                    if !remote.picking(ctx, &dir, &[], &[]) {
                        egui::CentralPanel::default().show(ctx, |ui| remote.editor(ui, action));
                    }
                },
                label,
            );
        }
        assert_eq!(Path::new(&remote.input), expected);
        assert!(!remote.busy());
    }
}
