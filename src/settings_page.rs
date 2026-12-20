// SPDX-License-Identifier: MPL-2.0
#[path = "customize_page.rs"]
mod customize_page;
use super::*;
#[path = "shortcuts.rs"]
mod shortcuts;
#[path = "style_cards.rs"]
mod style_cards;
use egui::{Align, Layout, Rect, UiBuilder};
const STORE_URL: &str = "https://apps.microsoft.com/detail/9NTH6H3X3V4Z";
#[cfg(not(feature = "store"))]
const REPO: &str = "https://github.com/SapeEpik/MonkeyRoam-Windows";
#[cfg(feature = "store")]
const REPO: &str = STORE_URL;
const VERSION: &str = env!("CARGO_PKG_VERSION");
const PAGES: [(&str, &str); 12] = [
    ("\u{e713}", "General"),
    ("\u{e790}", "Appearance"),
    ("\u{e838}", "Browsing"),
    ("\u{e8a7}", "Tabs and windows"),
    ("\u{e700}", "Sidebar and Home"),
    ("\u{e8c8}", "File operations"),
    ("\u{e721}", "Search"),
    ("\u{e8fd}", "Context menu"),
    ("\u{e765}", "Keyboard shortcuts"),
    ("\u{e774}", "Integration"),
    ("\u{e9d9}", "Performance"),
    ("\u{e946}", "About and updates"),
];
fn release_url(route: &str) -> Option<String> {
    let route = route.trim();
    if route.is_empty() {
        if crate::STORE_BUILD {
            return Some(STORE_URL.to_owned());
        }
        return Some(format!("{REPO}/releases/latest"));
    }
    let u = reqwest::Url::parse(route).ok()?;
    (u.scheme() == "https"
        && u.host_str().is_some()
        && u.username().is_empty()
        && u.password().is_none()
        && u.query().is_none()
        && u.fragment().is_none())
    .then(|| u.into())
}
fn group(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    ui.add_space(6.);
    egui::Frame::new()
        .fill(if view::monkey_home() {
            view::horizon::chrome(99)
        } else {
            C::from_white_alpha(2)
        })
        .stroke((
            1.,
            C::from_white_alpha(if view::monkey_home() { 35 } else { 4 }),
        ))
        .corner_radius(10)
        .inner_margin(if ui.ctx().screen_rect().height() < 650. {
            8
        } else {
            14
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = if ui.ctx().screen_rect().height() < 650. {
                3.
            } else {
                6.
            };
            body(ui);
        });
    ui.add_space(10.);
}
fn row(
    ui: &mut Ui,
    glyph: &str,
    title: &str,
    hint: &str,
    width: f32,
    control: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(22., 30.), egui::Sense::hover());
        view::symbol(ui, r.center(), glyph, 16., C::from_rgb(164, 183, 195));
        let w = ui.available_width() - width - ui.spacing().item_spacing.x;
        if hint.is_empty() {
            ui.allocate_ui_with_layout(vec2(w, 30.), Layout::left_to_right(Align::Center), |ui| {
                ui.label(RichText::new(title).size(16.));
            });
        } else {
            ui.allocate_ui_with_layout(vec2(w, 34.), Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = if ui.ctx().screen_rect().height() < 650. {
                    0.
                } else {
                    3.
                };
                ui.label(RichText::new(title).size(16.));
                ui.label(RichText::new(hint).color(C::from_rgb(164, 183, 195)));
            });
        }
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}
fn switch(ui: &mut Ui, title: &str, hint: &str, on: &mut bool) {
    row(ui, "\u{e713}", title, hint, 48., |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(40., 21.), egui::Sense::click());
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, title)
        });
        if resp.clicked() {
            *on = !*on;
        }
        let track = if *on {
            view::accent()
        } else {
            C::from_gray(102)
        };
        ui.painter().rect_filled(r, 11., track);
        ui.painter().circle_filled(
            egui::pos2(
                if *on { r.right() - 11. } else { r.left() + 11. },
                r.center().y,
            ),
            7.5,
            if *on { C::BLACK } else { C::WHITE },
        );
        if resp.has_focus() || resp.hovered() {
            ui.painter().rect_stroke(
                r.expand(2.),
                13.,
                (1., ui.visuals().text_color()),
                egui::StrokeKind::Outside,
            );
        }
    });
}
fn licensing(ui: &mut Ui) {
    group(ui, |ui| {
        ui.collapsing("Mozilla Public License 2.0 (MPL-2.0)", |ui| {
            ui.label("Mozilla Public License 2.0 covers the application source.");

            egui::ScrollArea::vertical()
                .id_salt("mpl-text")
                .max_height(280.)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(include_str!("../notices/MPL-2.0.txt"))
                            .wrap()
                            .selectable(true),
                    );
                });
        });
        ui.separator();
        ui.collapsing("Branding policy", |ui| {
            for line in include_str!("../notices/branding.md").lines().skip(1) {
                if let Some(title) = line.strip_prefix("## ") {
                    ui.strong(title);
                } else if !line.is_empty() {
                    let mut text = line.to_owned();
                    // The policy has inline Markdown links. Show their labels in the offline copy.
                    while let Some(start) = text.find('[') {
                        let Some((label, link)) = text[start + 1..].split_once("](") else {
                            break;
                        };
                        let Some((_, rest)) = link.split_once(')') else {
                            break;
                        };
                        text = format!("{}{label}{rest}", &text[..start]);
                    }
                    ui.add(egui::Label::new(text).wrap().selectable(true));
                }
            }
        });
        if crate::STORE_BUILD {
            ui.separator();
            ui.collapsing("Privacy policy", |ui| {
                ui.add(
                    egui::Label::new(include_str!("../store/PRIVACY.txt"))
                        .wrap()
                        .selectable(true),
                );
            });
        }
    });
}

#[test]
fn offline_license_and_branding_fit_narrow_settings() {
    let ctx = egui::Context::default();
    ctx.memory_mut(|m| m.set_everything_is_visible(true));
    let frame = ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(360., 2200.))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let width = ui.available_width();
                licensing(ui);

                assert!(ui.min_rect().width() <= width + 1.);
            });
        },
    );
    let text: String = frame
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text()),
            _ => None,
        })
        .collect();
    assert!(text.contains("Mozilla Public License Version 2.0"));
    assert!(text.contains("Building and distributing a fork"));
    assert!(text.contains("MonkeyRoam"));
    assert!(text.contains("orbit@terminalmonkey.sh"));
    assert!(!text.contains("]("));
}

fn logo(ui: &mut Ui) {
    let icon = crate::view::orbit_icon(ui, 64.);
    ui.image((icon.id(), vec2(64., 64.)));
}
impl App {
    pub(crate) fn shortcuts_page(&mut self) {
        self.open_personalization();
        self.appearance.as_mut().unwrap().page = 8;
    }
    pub(crate) fn about_page(&mut self) {
        self.open_personalization();
        self.appearance.as_mut().unwrap().page = 11;
    }
    pub(crate) fn show_version_notes(&mut self) {
        if self.store.is_none() || self.demo {
            return;
        }
        let marker = state()
            .with_file_name("history-v3")
            .join("last-version.json");
        let previous = fs::read(&marker)
            .ok()
            .and_then(|b| serde_json::from_slice::<String>(&b).ok());
        if previous.as_deref() != Some(VERSION) {
            if previous.is_some()
                && self.personal.whats_new
                && !self.operations
                && self.dialog.is_none()
            {
                self.about_page();
            }
            let _ = journal::atomic(&marker, &VERSION);
        }
    }
    fn update_block(&self, e: &Editor) -> Option<&'static str> {
        if self.demo {
            return Some("Preview");
        }
        if self.active_operations() || e.picker.is_some() {
            Some("Wait for active operations to finish.")
        } else if self.extra_window {
            Some("Use the original MonkeyRoam window to install. If it’s closed, reopen MonkeyRoam from Start.")
        } else if self.store.is_none() {
            Some("MonkeyRoam couldn’t open transfer history. Finish transfers, close all MonkeyRoam windows and reopen MonkeyRoam to update.")
        } else if self.personal != e.original
            || self.graphite != e.graphite
            || self.wallpaper.path != e.original_image
            || self.workers != e.workers
            || e.clear
            || self.release_route != e.route
        {
            Some("Apply or cancel pending settings before installing.")
        } else {
            None
        }
    }
    fn about(&mut self, ui: &mut Ui, e: &mut Editor) {
        ui.spacing_mut().item_spacing.x = 14.;
        if !self.personal.contrast && !self.system_contrast {
            ui.visuals_mut().override_text_color = None;
            ui.visuals_mut().widgets.noninteractive.fg_stroke.color = C::from_rgb(212, 222, 230);
        }
        let prefs = state()
            .with_file_name("history-v3")
            .join("preferences.json");
        ui.horizontal(|ui| {
            logo(ui);
            ui.add_space(12.);
            ui.vertical(|ui| {
                ui.label(RichText::new("MonkeyRoam").size(21.));
                ui.label("A native Rust file explorer for Windows");
                if !crate::STORE_BUILD {
                    ui.weak("Update publisher  ·  Terminal Monkey  ·  Private signing")
                        .on_hover_text(format!(
                            "Pinned certificate SHA-256\n{}",
                            crate::signing::fingerprint()
                        ));
                } else {
                    ui.weak("Terminal Monkey  ·  Microsoft Store");
                }
                ui.weak(format!(
                    "Version {VERSION}  ·  {}  ·  {}",
                    if crate::STORE_BUILD {
                        "Microsoft Store"
                    } else if crate::installed() {
                        "Installed"
                    } else {
                        "Portable"
                    },
                    if cfg!(target_arch = "aarch64") {
                        "ARM64"
                    } else {
                        "x64"
                    }
                ));
                if !crate::STORE_BUILD {
                    ui.horizontal_wrapped(|ui| {
                        ui.hyperlink_to("Source code", format!("{REPO}/tree/v{VERSION}"));
                        ui.hyperlink_to(
                            "Dependencies",
                            format!("{REPO}/blob/v{VERSION}/Cargo.lock"),
                        );
                        ui.hyperlink_to("MonkeyRoam on GitHub", REPO);
                    });
                } else {
                    ui.hyperlink_to("View in Microsoft Store", STORE_URL);
                }
            });
        });
        ui.add_space(12.);
        group(ui, |ui| {
            if !crate::STORE_BUILD {
                row(
                    ui,
                    "\u{e896}",
                    "Updates",
                    "Check, download and restart from MonkeyRoam.",
                    110.,
                    |ui| {
                        if ui
                            .button(if e.updates {
                                "Collapse  −"
                            } else {
                                "Expand  +"
                            })
                            .clicked()
                        {
                            e.updates = !e.updates;
                        }
                    },
                );
                if e.updates {
                    ui.indent("notes", |ui| {
                        let blocked = self.update_block(e);
                        if cfg!(feature = "capture")
                            && self.demo
                            && std::env::args().any(|a| a == "--update-bar")
                        {
                            crate::updater::update_bar(ui, 16_750_000, 20_675_584);
                        } else {
                            ui.add_enabled_ui(!self.demo, |ui| e.updater.ui(ui, blocked));
                        }
                        ui.label("Read the license and branding policy below.");
                        ui.horizontal_wrapped(|ui| {
                            ui.hyperlink_to(
                                "What's new in this version",
                                format!("{REPO}/releases/tag/v{VERSION}"),
                            );
                            if let Some(link) = release_url(&e.route) {
                                ui.hyperlink_to("View latest release", link);
                            }
                        });
                    });
                    switch(
                        ui,
                        "Show what's new after updating",
                        "Open this page once when MonkeyRoam detects a version change.",
                        &mut self.personal.whats_new,
                    );
                }
            } else {
                ui.label("Updates are managed by Microsoft Store.");
                ui.hyperlink_to("Open Microsoft Store to check for updates", STORE_URL);
            }
            ui.separator();
            row(
                ui,
                "\u{e8b7}",
                "Welcome page",
                "Learn how to navigate MonkeyRoam and customize your workspace.",
                100.,
                |ui| {
                    if ui
                        .button(if e.welcome { "Hide" } else { "Reopen" })
                        .clicked()
                    {
                        e.welcome = !e.welcome;
                    }
                },
            );
            if e.welcome {
                ui.label("Start from Home or a favorite. Ctrl+T opens a tab. Ctrl+K finds commands. Choose Appearance for themes, layout and pane widths.");
            }
            ui.separator();
            row(
                ui,
                "\u{e8f2}",
                "Report a problem or suggest an idea",
                "Review your report before posting. MonkeyRoam attaches no files.",
                100.,
                |ui| {
                    if ui
                        .button(if e.feedback { "Hide" } else { "Details" })
                        .clicked()
                    {
                        e.feedback = !e.feedback;
                    }
                },
            );
            if e.feedback {
                ui.label(format!("Include MonkeyRoam {VERSION}, steps to reproduce and what you expected. Omit private paths and credentials."));
                if crate::STORE_BUILD {
                    ui.hyperlink_to("Microsoft Store listing", STORE_URL);
                } else {
                    ui.hyperlink_to("Create GitHub issue", format!("{REPO}/issues/new"));
                }
            }
        });
        if !crate::STORE_BUILD {
            ui.label("Publisher trust");
            group(ui, |ui| {
                row(
                    ui,
                    "\u{e72e}",
                    "Terminal Monkey certificate",
                    "Optional for all users on this PC. Signed updates work without it.",
                    154.,
                    |ui| {
                        if ui
                            .add_enabled(!self.demo, egui::Button::new("Manage trust…"))
                            .clicked()
                        {
                            crate::trust::manage(false);
                        }
                    },
                );
                ui.weak("Compare the SHA-256 fingerprint with a trusted copy before approving. You can remove trust added by MonkeyRoam here.");
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(crate::signing::fingerprint())
                            .monospace()
                            .small(),
                    )
                    .wrap()
                    .selectable(true),
                );
            });
        }
        licensing(ui);

        ui.label("Network and file locations");
        group(ui, |ui| {
            if !crate::STORE_BUILD {
                row(
                    ui,
                    "\u{e774}",
                    "Download route",
                    "Browser link only. In-app updates always use GitHub.",
                    ui.available_width().min(760.) * 0.42,
                    |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut e.route)
                                .hint_text("https://mirror/releases")
                                .desired_width(ui.available_width()),
                        );
                    },
                );
                ui.separator();
            }
            row(
                ui,
                "\u{e8a5}",
                "Settings file",
                &if self.demo {
                    r"%LOCALAPPDATA%\OrbitFiles\history-v3\preferences.json".to_string()
                } else {
                    prefs.display().to_string()
                },
                154.,
                |ui| {
                    if ui.button("Show settings file").clicked() {
                        self.shell_item(
                            if prefs.exists() {
                                prefs.clone()
                            } else {
                                prefs.parent().unwrap().to_owned()
                            },
                            false,
                            ui.ctx(),
                        );
                    }
                },
            );
            ui.separator();
            row(
                ui,
                "\u{e74d}",
                "Remove MonkeyRoam from this PC",
                "Review removal instructions and local data.",
                110.,
                |ui| {
                    if ui
                        .button(
                            RichText::new(if e.removal { "Hide" } else { "Remove…" })
                                .color(C::LIGHT_RED),
                        )
                        .clicked()
                    {
                        e.removal = !e.removal;
                    }
                },
            );
            if e.removal && crate::STORE_BUILD {
                ui.label("Back up your data, stop the tray indexer and close MonkeyRoam. Remove MonkeyRoam in Windows Settings → Apps → Installed apps.");
            } else if e.removal {
                ui.label("Finish transfers, disable indexer startup, quit the tray indexer and close MonkeyRoam. For an installed copy, use Windows Settings → Apps → Installed apps. For a portable copy, delete the executable in Explorer. Back up your settings and history before removing any local data.");
                if ui.button("Show executable").clicked() {
                    if let Ok(path) = std::env::current_exe() {
                        self.shell_item(path, false, ui.ctx());
                    }
                }
            }
        });
    }
}

pub(super) fn hex(value: Option<[u8; 3]>, graphite: bool) -> String {
    let [r, g, b] = value.unwrap_or(view::default_accent(graphite));
    format!("#{r:02X}{g:02X}{b:02X}")
}
fn parse_hex(value: &str) -> Option<[u8; 3]> {
    let s = value.trim().strip_prefix('#').unwrap_or(value.trim());
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(s, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}
fn choice(ui: &mut Ui, label: &str, value: &mut u8, names: &[&str]) {
    egui::ComboBox::from_id_salt(label)
        .width(158.)
        .selected_text(names[*value as usize])
        .show_ui(ui, |ui| {
            for (i, name) in names.iter().enumerate() {
                ui.selectable_value(value, i as u8, *name);
            }
        });
}
#[test]
fn accent_and_layout_reset() {
    assert_eq!(parse_hex("#617DE6"), Some([97, 125, 230]));
    for bad in ["", "#12", "00zz33", "ééé", "1234567"] {
        assert_eq!(parse_hex(bad), None);
    }
    let mut s = Settings {
        accent: parse_hex("617de6"),
        sidebar_width: 344.,
        preview_width: 430.,
        sidebar_hidden: true,
        split: 0.7,
        density: 2,
        ..Default::default()
    };
    reset_layout(&mut s);
    assert_eq!(
        s,
        Settings {
            accent: Some([97, 125, 230]),
            density: 2,
            ..Default::default()
        }
    );
}
fn reset_layout(s: &mut Settings) {
    s.sidebar_width = 0.;
    s.sidebar_hidden = false;
    s.preview_width = 0.;
    s.split = 0.5;
}
fn swatches(ui: &mut Ui, s: &mut Settings, e: &mut Editor, graphite: bool) {
    let size = ((ui.available_width() - 60.) / 11.).clamp(15., 30.);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        for (name, rgb) in [
            ("Red", [231, 75, 73]),
            ("Orange", [255, 144, 71]),
            ("Amber", [200, 129, 20]),
            ("Green", [55, 151, 69]),
            ("Teal", [30, 147, 149]),
            ("Blue", [30, 137, 224]),
            ("Indigo", [97, 125, 230]),
            ("Purple", [164, 100, 219]),
            ("Magenta", [228, 34, 132]),
            ("Pink", [224, 64, 146]),
            ("Slate", [118, 136, 140]),
        ] {
            let (rect, resp) = ui.allocate_exact_size(vec2(size, size), egui::Sense::click());
            let selected = s
                .effective_accent()
                .unwrap_or(view::default_accent(graphite))
                == rgb;
            resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, name)
            });
            let label = hex(Some(rgb), graphite);
            if resp.clicked() {
                s.accent = Some(rgb);
                e.hex = label.clone();
            }
            let p = ui.painter();
            let c = rect.center();
            let [r, g, b] = rgb;
            p.circle_filled(c, size * 0.39, C::from_rgb(r, g, b));
            if selected || resp.hovered() || resp.has_focus() {
                p.circle_stroke(c, size * 0.48, (if selected { 2. } else { 1. }, C::WHITE));
            }
            if selected {
                let ink = if r as u32 * 3 + g as u32 * 6 + b as u32 > 1350 {
                    C::BLACK
                } else {
                    C::WHITE
                };
                p.add(egui::Shape::line(
                    vec![
                        c + vec2(-0.19, 0.) * size,
                        c + vec2(-0.05, 0.14) * size,
                        c + vec2(0.20, -0.15) * size,
                    ],
                    (2., ink),
                ));
            }
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("{name}  {label}"));
        }
    });
}
fn accents(ui: &mut Ui, s: &mut Settings, e: &mut Editor, graphite: bool) {
    ui.scope(|ui| {
        let compact = ui.available_width() < 800.;
        ui.horizontal(|ui| {
            ui.strong("Accent color");
            if !compact {
                ui.weak("Selection, focus and buttons");
            }
            if compact {
                swatches(ui, s, e, graphite);
            }
        });
        ui.horizontal(|ui| {
            if !compact {
                swatches(ui, s, e, graphite);
                ui.separator();
            }
            ui.label("Custom");
            let (r, response) = ui.allocate_exact_size(
                vec2((ui.available_width() - 224.).max(40.), 14.),
                egui::Sense::click_and_drag(),
            );
            let hue = |h| C::from(egui::ecolor::Hsva::new(h, 0.74, 0.87, 1.));
            let mut mesh = egui::Mesh::default();
            for i in 0..=48 {
                let t = i as f32 / 48.;
                let x = r.left() + t * r.width();
                for y in [r.top(), r.bottom()] {
                    mesh.colored_vertex(egui::pos2(x, y), hue(t));
                }
                if i > 0 {
                    let j = 2 * i;
                    mesh.add_triangle(j - 2, j - 1, j);
                    mesh.add_triangle(j, j - 1, j + 1);
                }
            }
            ui.painter().add(mesh);
            if let Some(pos) = response.interact_pointer_pos() {
                let c = hue(((pos.x - r.left()) / r.width()).clamp(0., 1.));
                s.accent = Some([c.r(), c.g(), c.b()]);
                e.hex = hex(s.accent, graphite);
            }
            response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Drag to choose a hue");
            let mut rgb = s
                .effective_accent()
                .unwrap_or(view::default_accent(graphite));
            let h = egui::ecolor::Hsva::from(C::from_rgb(rgb[0], rgb[1], rgb[2])).h;
            let center = r.left_center() + vec2(h * r.width(), 0.);
            ui.painter()
                .circle_stroke(center, 8., (4., C::from_black_alpha(165)));
            ui.painter().circle_stroke(center, 8., (2., C::WHITE));
            if ui
                .color_edit_button_srgb(&mut rgb)
                .on_hover_text("Choose an exact color")
                .changed()
            {
                s.accent = Some(rgb);
                e.hex = hex(s.accent, graphite);
            }
            if ui
                .add(
                    egui::TextEdit::singleline(&mut e.hex)
                        .desired_width(80.)
                        .char_limit(7),
                )
                .changed()
            {
                if let Some(rgb) = parse_hex(&e.hex) {
                    s.accent = Some(rgb);
                }
            }
            if ui.button("Default").clicked() {
                s.accent = None;
                e.hex = hex(s.effective_accent(), graphite);
            }
        });
        if parse_hex(&e.hex).is_none() {
            ui.colored_label(
                C::LIGHT_RED,
                "Enter six hexadecimal digits, such as #617DE6.",
            );
        }
    });
}
impl App {
    fn appearance(&mut self, ui: &mut Ui, ctx: &Context, editor: &mut Editor) {
        let s = &mut self.personal;
        let high = self.system_contrast;
        if ctx.input(|i| i.modifiers.alt && (i.key_pressed(Key::Num1) || i.key_pressed(Key::Num2)))
        {
            self.graphite = ctx.input(|i| i.key_pressed(Key::Num2));
            s.contrast = false;
            s.tint = 0;
            editor.hex = hex(s.effective_accent(), self.graphite);
        }
        if ctx.input(|i| i.modifiers.alt && i.key_pressed(Key::Num3)) {
            s.contrast = true;
        }
        if editor.layout {
            if ui.button("‹  Back to appearance").clicked() {
                editor.layout = false;
            }
            ui.horizontal(|ui| {
                for (id, label, tint, base, key) in [
                    (
                        0,
                        "Blue glass",
                        C::from_rgb(115, 216, 255),
                        C::from_rgb(22, 57, 96),
                        Key::Num1,
                    ),
                    (
                        1,
                        "Graphite",
                        C::from_rgb(255, 144, 71),
                        C::from_rgb(31, 32, 35),
                        Key::Num2,
                    ),
                    (2, "High contrast", C::YELLOW, C::BLACK, Key::Num3),
                ] {
                    let active = if s.contrast || high {
                        2
                    } else {
                        usize::from(self.graphite)
                    };
                    if theme_card(ui, label, active == id, tint, base)
                        || ctx.input(|i| i.modifiers.alt && i.key_pressed(key))
                    {
                        s.contrast = id == 2;
                        if id != 2 {
                            self.graphite = id == 1;
                            s.tint = 0;
                            editor.hex = hex(s.effective_accent(), self.graphite);
                        }
                    }
                }
            });
            ui.add_space(6.);
            if high {
                ui.label("Windows high contrast is active.");
            }
            if !self.demo && self.store.is_none() {
                ui.label("Changes are temporary in this window.");
            }
            ui.separator();
            ui.columns(2, |cols| {
                let left = &mut cols[0];
                left.label(RichText::new("Appearance").strong().color(view::accent()));
                left.add_enabled_ui(!s.contrast && !high, |ui| {
                    ui.add(
                        egui::Slider::new(&mut s.glass, 0..=100)
                            .suffix("%")
                            .text("Glass strength"),
                    );
                    ui.add(
                        egui::Slider::new(&mut s.opacity, 40..=100)
                            .suffix("%")
                            .text("Pane opacity"),
                    );
                });
                left.weak(if high || s.contrast {
                    "High contrast uses solid surfaces."
                } else {
                    "Set glass to 0% for a solid background."
                });
                left.add_space(9.);
                left.label(RichText::new("Folder views").strong().color(view::accent()));
                left.checkbox(&mut s.remember, "Remember sorting per folder");
                left.checkbox(
                    &mut editor.clear,
                    format!("Clear saved views ({})", self.folder_views.len()),
                );
                let right = &mut cols[1];
                right.label(RichText::new("Layout").strong().color(view::accent()));
                let mut shown = !s.sidebar_hidden;
                if right
                    .checkbox(&mut shown, "Show sidebar   ·   Ctrl+B")
                    .changed()
                {
                    s.sidebar_hidden = !shown;
                }
                right.spacing_mut().slider_width = 94.;
                let default = if ctx.screen_rect().width() > 1100. {
                    236.
                } else {
                    197.
                };
                dimension(right, "Sidebar", &mut s.sidebar_width, default, 197., 420.);
                dimension(right, "Preview", &mut s.preview_width, 260., 190., 520.);
                let mut pct = (s.split * 100.).round();
                if right
                    .add(
                        egui::Slider::new(&mut pct, 15.0..=85.0)
                            .integer()
                            .suffix("%")
                            .text("Left pane"),
                    )
                    .changed()
                {
                    s.split = pct / 100.;
                }
                right.weak("Drag a divider to resize. Double-click to reset.");
            });
            return;
        }
        if high {
            ui.label("Windows high contrast overrides colors and backgrounds.");
        }
        group(ui, |ui| {
            let short = ctx.screen_rect().height() < 700.;
            ui.spacing_mut().item_spacing.y = if short { 1. } else { 4. };
            ui.strong("Workspace scene")
                .on_hover_text("Backdrop for Home and the explorer");
            let scene = style_cards::scenes(ui, s, self.graphite);
            ui.separator();
            ui.horizontal(|ui| {
                ui.strong(format!("{scene} styles"));
                if short {
                    ui.add_space(10.);
                    ui.add_enabled(
                        !high && !s.contrast,
                        egui::Checkbox::new(&mut s.frosted, "Frosted desktop glass"),
                    )
                    .on_hover_text(
                        "Adjust strength in Edit layout. Requires Windows transparency.",
                    );
                }
            });
            if style_cards::cards(ui, s, self.graphite) {
                editor.hex = hex(s.effective_accent(), self.graphite);
            }
            ui.separator();
            if ctx.screen_rect().height() >= 700. {
                let hint = if high || s.contrast {
                    "High contrast uses a solid background."
                } else if s.glass == 0 {
                    "Raise Glass strength in Edit layout to enable blur."
                } else if !self.demo && !self.frost.allowed {
                    "Enable Transparency effects in Windows settings to use blur."
                } else if !self.demo && s.frosted && !self.frost.active {
                    "Desktop blur is unavailable. MonkeyRoam is using the workspace scene."
                } else {
                    "Adjust glass strength in Edit layout."
                };
                ui.add_enabled_ui(!high && !s.contrast, |ui| {
                    switch(ui, "Frosted desktop glass", hint, &mut s.frosted);
                });
                ui.separator();
            }
            accents(ui, s, editor, self.graphite);
            ui.separator();
            ui.strong("Background tint")
                .on_hover_text("Color of the sidebar and top bar");
            if style_cards::tints(ui, s, &mut self.graphite) {
                editor.hex = hex(s.effective_accent(), self.graphite);
            }
            ui.separator();
            let hint = if self.wallpaper.failed {
                "Image unavailable. Choose a smaller PNG or JPEG."
            } else {
                self.wallpaper
                    .path
                    .as_deref()
                    .and_then(Path::file_name)
                    .and_then(|n| n.to_str())
                    .unwrap_or("Shown behind the file list")
            }
            .to_owned();
            row(ui, "\u{eb9f}", "Background image", &hint, 202., |ui| {
                if ui
                    .add_enabled(editor.picker.is_none(), egui::Button::new("Choose…"))
                    .clicked()
                {
                    editor.picker = Some(crate::picker::Picker::new(
                        crate::picker::Mode::Wallpaper,
                        self.wallpaper.path.as_deref().and_then(Path::parent),
                    ));
                }
                if ui
                    .selectable_label(self.wallpaper.path.is_none(), "None")
                    .clicked()
                {
                    self.wallpaper.path = None;
                }
            });
        });
        ui.label("Font and size");
        group(ui, |ui| {
            row(ui, "\u{e8d2}", "Font", "MonkeyRoam Aa 123", 170., |ui| {
                choice(
                    ui,
                    "font",
                    &mut s.font,
                    &["Default", "Arial", "Calibri", "Consolas"],
                )
            });
            ui.separator();
            row(
                ui,
                "\u{e9a6}",
                "Interface scale",
                "Fits the available window size",
                170.,
                |ui| {
                    let scales = [85, 90, 100, 110, 125, 150];
                    let mut i = scales.iter().position(|v| *v == s.scale).unwrap_or(2) as u8;
                    choice(
                        ui,
                        "scale",
                        &mut i,
                        &["85%", "90%", "100%", "110%", "125%", "150%"],
                    );
                    s.scale = scales[i as usize];
                },
            );
            ui.separator();
            row(
                ui,
                "\u{e8fd}",
                "List density",
                "Row height in Details view",
                170.,
                |ui| {
                    choice(
                        ui,
                        "density",
                        &mut s.density,
                        &["Compact", "Standard", "Comfortable"],
                    )
                },
            );
            ui.separator();
            row(
                ui,
                "\u{e700}",
                "Layout",
                "Panes, glass and folder views",
                244.,
                |ui| {
                    if ui.button("Reset layout").clicked() {
                        reset_layout(s);
                    }
                    if ui.button("Edit layout").clicked() {
                        editor.layout = true;
                    }
                },
            );
        });
        ui.label("Progress and storage");
        group(ui, |ui| {
            switch(
                ui,
                "ASCII bars",
                "Use animated characters instead of solid bars for progress and disk usage.",
                &mut s.ascii_bars,
            );
            crate::progress::bar(ui, "Progress preview", 65, 100, true);
        });
    }
    fn category(&mut self, ui: &mut Ui, e: &mut Editor) -> Option<Action> {
        let mut next = None;
        let mut open = |ui: &mut Ui, title: &str, hint: &str, action: Action| {
            row(ui, "\u{e8a7}", title, hint, 140., |ui| {
                if ui.button("Apply and open").clicked() {
                    next = Some(action);
                }
            });
        };
        let s = &mut self.personal;
        match e.page {
            0 => group(ui, |ui| {
                switch(
                    ui,
                    "Restore open tabs at startup",
                    "Return to your previous folders when you launch MonkeyRoam.",
                    &mut s.restore_tabs,
                );
                ui.separator();
                switch(
                    ui,
                    "Show what's new after updating",
                    "Open About and updates once per version change.",
                    &mut s.whats_new,
                );
            }),
            1 => self.appearance(ui, &ui.ctx().clone(), e),
            2 => group(ui, |ui| {
                switch(
                    ui,
                    "Remember sorting per folder",
                    "Layout and tile size apply everywhere. Save sorting separately for each folder.",
                    &mut s.remember,
                );
                ui.separator();
                switch(
                    ui,
                    "Calculate folder sizes",
                    "Use indexed sizes in Details. Scan unindexed local folders in the background.",
                    &mut s.folder_sizes,
                );
                ui.separator();
                ui.checkbox(
                    &mut e.clear,
                    format!(
                        "Clear {} saved folder views on Apply",
                        self.folder_views.len()
                    ),
                );
            }),
            3 => group(ui, |ui| {
                switch(
                    ui,
                    "Open new tabs here",
                    "Use the current folder for new tabs. Turn off to start at Home.",
                    &mut s.new_here,
                );
                ui.separator();
                switch(
                    ui,
                    "Restore open tabs at startup",
                    "Reopen your previous session.",
                    &mut s.restore_tabs,
                );
                ui.separator();
                open(
                    ui,
                    "Workspaces",
                    "Save a group of tabs or restore a workspace.",
                    Action::Workspaces,
                );
            }),
            4 => {
                group(ui, |ui| {
                    let mut shown = !s.sidebar_hidden;
                    switch(
                        ui,
                        "Show sidebar",
                        "Toggle the sidebar anytime with Ctrl+B.",
                        &mut shown,
                    );
                    s.sidebar_hidden = !shown;
                    ui.separator();
                    switch(
                        ui,
                        "Show cloud locations",
                        "Display detected providers on Home and in the sidebar.",
                        &mut s.show_cloud,
                    );
                    ui.separator();
                    open(
                        ui,
                        "Favorites",
                        "Manage pinned folders and labels.",
                        Action::Favorites,
                    );
                });
                customize_page::home(ui, &mut s.custom);
            }
            5 => group(ui, |ui| {
                ui.label("Transfer workers for new jobs");
                ui.add(egui::Slider::new(&mut e.workers, 1..=4).text("workers"));
                ui.separator();
                open(
                    ui,
                    "Operations",
                    "Review the queue, progress and transfer history.",
                    Action::Operations,
                );
            }),
            6 => group(ui, |ui| {
                open(
                    ui,
                    "Index locations",
                    "Choose drives and folders for indexed search.",
                    Action::Indexed,
                );
                ui.separator();
                open(
                    ui,
                    "Folder search",
                    "Search from the current location.",
                    Action::Search,
                );
            }),
            7 => customize_page::menus(ui, &mut s.custom),
            8 => {
                if shortcuts::show(ui, &mut e.query) {
                    next = Some(Action::Commands);
                }
            }
            9 => group(ui, |ui| {
                open(
                    ui,
                    "Network locations",
                    "Connect shared folders, SFTP, WebDAV and FTP.",
                    Action::Network,
                );
                ui.separator();
                open(
                    ui,
                    if crate::STORE_BUILD {
                        "Background indexer"
                    } else {
                        "Windows startup and tray"
                    },
                    "Manage MonkeyRoam’s background indexer.",
                    Action::Indexed,
                );
            }),
            10 => {
                let panel = e
                    .performance
                    .get_or_insert_with(|| crate::index::performance::Dashboard::new(self.demo));
                if !self.demo {
                    panel.poll(ui.ctx());
                }
                if performance_page(ui, panel, self.demo || self.store.is_some()) {
                    next = Some(Action::Indexed);
                }
            }
            _ => self.about(ui, e),
        }
        next
    }
    pub(crate) fn appearance_ui(&mut self, ctx: &Context) {
        let mut e = self.appearance.take().unwrap();
        if e.picker.is_some() {
            if let Some(path) = crate::picker::Picker::show(
                &mut e.picker,
                ctx,
                &self.tabs[self.panes[self.active]].at,
                &self.favorites.pins,
                &self.drives,
            ) {
                self.wallpaper.path = Some(path);
            }
            self.appearance = Some(e);
            return;
        }
        let mut apply = false;
        let mut cancel = false;
        let mut next = None;
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Tab)) {
            e.page = (e.page
                + if ctx.input(|i| i.modifiers.shift) {
                    PAGES.len() - 1
                } else {
                    1
                })
                % PAGES.len();
        }
        let contrast = self.personal.contrast || self.system_contrast;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.inner_margin(10))
            .show(ctx, |ui| {
                let r = ui.max_rect().expand(10.).intersect(ui.clip_rect());
                let fill = if contrast {
                    C::BLACK
                } else if self.personal.glass > 0 {
                    crate::backdrop::paint(ui, r);
                    view::horizon::chrome(205 - self.personal.glass / 2)
                } else if self.graphite {
                    C::from_rgb(20, 21, 34)
                } else {
                    C::from_rgb(13, 24, 46)
                };
                ui.painter().rect_filled(r, 0., fill);
                if !contrast {
                    ui.visuals_mut().hyperlink_color = C::from_rgb(120, 165, 255);
                }
                ui.spacing_mut().interact_size.y = 24.;
                let size = ui.available_size();
                ui.set_min_size(size);
                let origin = ui.cursor().min;
                let rail = (size.x * 0.19).clamp(174., 216.);
                let mut nav = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(origin, vec2(rail, size.y)))
                        .layout(Layout::top_down(Align::Min)),
                );
                nav.spacing_mut().item_spacing.y = 2.;
                for (idx, (glyph, name)) in PAGES.iter().enumerate() {
                    if idx == 11 {
                        nav.add_space(6.);
                        nav.separator();
                        nav.add_space(4.);
                    }
                    let (r, resp) = nav.allocate_exact_size(
                        vec2(
                            rail - 8.,
                            ((size.y - 56.) / PAGES.len() as f32).clamp(21., 40.),
                        ),
                        egui::Sense::click(),
                    );
                    if resp.clicked() {
                        e.page = idx;
                    }
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::SelectableLabel,
                            true,
                            e.page == idx,
                            *name,
                        )
                    });
                    if e.page == idx || resp.hovered() || resp.has_focus() {
                        nav.painter().rect_filled(
                            r,
                            8.,
                            C::from_white_alpha(if e.page == idx { 5 } else { 3 }),
                        );
                        if contrast || resp.has_focus() {
                            nav.painter().rect_stroke(
                                r,
                                8.,
                                (1., view::accent()),
                                egui::StrokeKind::Inside,
                            );
                        }
                    }
                    let at = r.left_center();
                    if idx == 2 {
                        let c = at + vec2(17., 0.);
                        nav.painter().add(egui::Shape::closed_line(
                            [
                                (-7., -5.),
                                (-2., -5.),
                                (0., -3.),
                                (7., -3.),
                                (7., 5.),
                                (-7., 5.),
                            ]
                            .map(|(x, y)| c + vec2(x, y))
                            .to_vec(),
                            (1.5, C::from_rgb(164, 183, 195)),
                        ));
                    } else {
                        view::symbol(
                            &nav,
                            at + vec2(17., 0.),
                            glyph,
                            15.,
                            if idx == e.page {
                                view::accent()
                            } else {
                                C::from_rgb(164, 183, 195)
                            },
                        );
                    }
                    nav.painter().text(
                        at + vec2(34., 0.),
                        egui::Align2::LEFT_CENTER,
                        *name,
                        egui::FontId::proportional(if rail < 182. { 13. } else { 14.5 }),
                        ui.visuals().text_color(),
                    );
                }
                ui.painter().vline(
                    origin.x + rail,
                    origin.y..=origin.y + size.y,
                    (1., C::from_white_alpha(4)),
                );
                let width = (size.x - rail - 34.).min(980.);
                let compact = size.y < 550.;
                let top = origin
                    + vec2(
                        rail + (size.x - rail - width) / 2.,
                        if compact { 0. } else { 6. },
                    );
                let mut body = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(
                            top,
                            vec2(width, size.y - if compact { 46. } else { 64. }),
                        ))
                        .layout(Layout::top_down(Align::Min)),
                );
                egui::ScrollArea::vertical()
                    .id_salt(e.page)
                    .auto_shrink([false, false])
                    .show(&mut body, |ui| {
                        if compact {
                            ui.spacing_mut().item_spacing.y = 2.;
                        }
                        ui.label(RichText::new(PAGES[e.page].1).size(if compact {
                            20.
                        } else {
                            25.
                        }));
                        ui.add_space(if compact { 2. } else { 14. });
                        next = self.category(ui, &mut e);
                    });
                let mut footer = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(
                            top + vec2(0., size.y - if compact { 42. } else { 51. }),
                            vec2(width, 42.),
                        ))
                        .layout(Layout::left_to_right(Align::Center)),
                );
                footer.spacing_mut().interact_size.y = 30.;
                if e.page == 1
                    && footer
                        .button("Reset defaults")
                        .on_hover_text(
                            "Restore display and layout defaults and clear folder views on Apply",
                        )
                        .clicked()
                {
                    let s = self.personal;
                    self.personal = Settings {
                        restore_tabs: s.restore_tabs,
                        new_here: s.new_here,
                        show_cloud: s.show_cloud,
                        folder_sizes: s.folder_sizes,
                        custom: s.custom,
                        whats_new: s.whats_new,
                        ..Default::default()
                    };
                    self.graphite = false;
                    e.clear = true;
                    e.hex = hex(None, false);
                    self.wallpaper.path = None;
                }
                if !e.error.is_empty() {
                    footer.colored_label(C::LIGHT_RED, &e.error);
                } else if !self.demo && self.store.is_none() {
                    footer.weak("Temporary changes only");
                } else if e.page == 1 {
                    footer.weak("Live preview   ·   Alt+1 / 2 / 3");
                } else {
                    footer.weak("Ctrl+Tab   ·   Next category");
                }
                footer.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    apply = ui
                        .button(RichText::new("Apply").strong().color(view::accent()))
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        if cancel || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.personal = e.original;
            self.graphite = e.graphite;
            self.wallpaper.path = e.original_image;
            return;
        }
        if apply || next.is_some() || ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Enter)) {
            if parse_hex(&e.hex).is_none() {
                e.page = 1;
                e.layout = false;
            } else if release_url(&e.route).is_none() {
                e.page = 11;
                e.error = "Use HTTPS without credentials, query or fragment.".into();
            } else {
                if let Some(panel) = &e.performance {
                    if !self.demo && self.store.is_some() {
                        if let Err(err) = panel.apply(&mut self.finder) {
                            e.error = err.to_string();
                            e.page = 10;
                            self.appearance = Some(e);
                            return;
                        }
                    }
                }
                if self.personal.folder_layout != e.original.folder_layout {
                    for tab in &mut self.tabs {
                        (tab.layout, tab.tile_size) =
                            self.personal.folder_layout.unwrap_or((0, 120.));
                    }
                }
                if e.clear {
                    self.folder_views = Default::default();
                    for t in &mut self.tabs {
                        self.folder_views.restore(t);
                    }
                }
                self.workers = e.workers;
                self.release_route = e.route.trim().to_owned();
                self.save_prefs();
                self.settings_dirty = false;
                match next {
                    Some(Action::Indexed) => {
                        self.finder.show(self.demo);
                        self.finder.manage();
                    }
                    Some(Action::Operations) => self.operations = true,
                    Some(action) => self.act(action, ctx),
                    None => {}
                }
                return;
            }
        }
        let blocked = self.update_block(&e);
        e.updater.poll(ctx, blocked.is_some());
        self.appearance = Some(e);
    }
}

fn performance_page(
    ui: &mut Ui,
    d: &mut crate::index::performance::Dashboard,
    writable: bool,
) -> bool {
    let mut manage = false;
    group(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.strong("Search index");
            let size = d.stats.iter().map(|s| s.bytes).sum();
            if !d.stats.is_empty() {
                ui.colored_label(
                    view::accent(),
                    format!("{} on disk", crate::model::bytes(size)),
                );
            }
            if ui.button("Index locations…").clicked() {
                manage = true;
            }
        });
        if !d.enabled {
            ui.weak("Indexing is off. Choose locations to start.");
        } else if d.paused {
            ui.weak("All locations are paused. Resume indexing in Index locations.");
        } else if d.stats.is_empty() && d.error.is_empty() {
            crate::progress::busy(ui);
        }
        if !d.error.is_empty() {
            ui.colored_label(C::LIGHT_RED, &d.error);
        }
        for root in &d.roots {
            ui.separator();
            ui.push_id(root, |ui| {
                ui.add(
                    egui::Label::new(RichText::new(root.display().to_string()).strong()).truncate(),
                )
                .on_hover_text(root.display().to_string());
                if let Some(st) = d.stats.iter().find(|s| s.root == *root) {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(view::accent(), &st.state);
                        ui.label(format!(
                            "{} items  ·  {} folders  ·  {} cache  ·  {} saves",
                            st.count,
                            st.folders,
                            crate::model::bytes(st.bytes),
                            st.saved
                        ));
                    });
                    if !st.warning.is_empty() {
                        ui.colored_label(C::LIGHT_RED, &st.warning);
                    }
                    if !st.hot.is_empty() {
                        ui.collapsing("Most active folders · last hour", |ui| {
                            ui.weak("Based on the latest 4,096 file events.");
                            for (path, count) in &st.hot {
                                ui.add(
                                    egui::Label::new(format!("{count}  ·  {}", path.display()))
                                        .truncate(),
                                )
                                .on_hover_text(path.display().to_string());
                            }
                        });
                    }
                }
                let mut cmd = d.policy.locations.get(root).cloned().unwrap_or_default();
                let initial = d.original.locations.get(root).cloned().unwrap_or_default();
                ui.add_enabled_ui(writable && d.enabled, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .selectable_label(
                                cmd.paused,
                                if cmd.paused { "Resume" } else { "Pause" },
                            )
                            .clicked()
                        {
                            cmd.paused = !cmd.paused;
                        }
                        let rebuild = cmd.rebuild != initial.rebuild;
                        if ui
                            .selectable_label(rebuild, "Rebuild")
                            .on_hover_text("Rescan this location and rewrite its cache on Apply.")
                            .clicked()
                        {
                            cmd.rebuild = if rebuild {
                                initial.rebuild
                            } else {
                                initial.rebuild.wrapping_add(1)
                            };
                            if !rebuild {
                                cmd.paused = false;
                            }
                        }
                        let compact = cmd.compact != initial.compact;
                        if ui
                            .selectable_label(compact, "Compact")
                            .on_hover_text(
                                "Fold recent changes into a fresh cache without scanning.",
                            )
                            .clicked()
                        {
                            cmd.compact = if compact {
                                initial.compact
                            } else {
                                initial.compact.wrapping_add(1)
                            };
                            if !compact {
                                cmd.paused = false;
                            }
                        }
                    });
                });
                if cmd != initial || d.original.locations.contains_key(root) {
                    d.policy.locations.insert(root.clone(), cmd);
                } else {
                    d.policy.locations.remove(root);
                }
            });
        }
    });
    if !writable {
        ui.weak("Edit performance settings in the primary window.");
    }
    ui.add_enabled_ui(writable,|ui|{
        let p=&mut d.policy;
        group(ui,|ui|{
            ui.strong("Background scanning");
            ui.weak("Limits apply to each location. Search stays available while paused.");
            ui.horizontal_wrapped(|ui|{
                ui.label("Scan time budget");
                ui.add(egui::Slider::new(&mut p.cpu,10..=100).suffix("%")).on_hover_text("Target active time per scan thread, including disk reads.");
            });
            ui.horizontal_wrapped(|ui|{
                ui.label("Folder reads per second");
                ui.add(egui::DragValue::new(&mut p.rate).range(0..=100000).speed(5.));
                ui.weak("0 = unlimited");
            });
            ui.separator();
            switch(ui,"Adaptive indexing","Slow down when folder reads take longer.",&mut p.adaptive);
            switch(ui,"Battery saver","Reduce background scans on battery power.",&mut p.battery);
        });
        group(ui,|ui|{
            switch(ui,"Skip build folders","Skip target, node_modules, obj, .gradle, .next and __pycache__.",&mut p.skip_build);
            ui.strong("Excluded folders");
            ui.weak("One folder name or full path per line. Exclusions also affect indexed size estimates.");
            ui.add(egui::TextEdit::multiline(&mut p.exclude).desired_width(f32::INFINITY).desired_rows(3).hint_text("node_modules\nD:\\Builds\\Cache").char_limit(4096));
            if ui.button("Restore scan defaults").clicked(){
                *p=crate::index::performance::Policy{locations:std::mem::take(&mut p.locations),..Default::default()};
            }
        });
        if *p!=d.original{ui.colored_label(view::accent(),"Changes take effect on Apply.");}
    });
    manage
}
