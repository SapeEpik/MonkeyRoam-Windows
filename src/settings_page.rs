// SPDX-License-Identifier: MPL-2.0
use super::*;
#[path = "settings_blur.rs"]
mod settings_blur;
#[path = "shortcuts.rs"]
mod shortcuts;
use egui::{Align, Layout, Rect, UiBuilder};
const REPO: &str = "https://github.com/SapeEpik/MonkeyRoam-Windows";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const PAGES: [(&str, &str); 11] = [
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
    ("\u{e946}", "About and updates"),
];
fn release_url(route: &str) -> Option<String> {
    let route = route.trim();
    if route.is_empty() {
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
        .fill(C::from_white_alpha(2))
        .stroke((1., C::from_white_alpha(4)))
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
        ui.allocate_ui_with_layout(vec2(w, 34.), Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = if ui.ctx().screen_rect().height() < 650. {
                0.
            } else {
                3.
            };
            ui.label(RichText::new(title).size(16.));
            ui.label(RichText::new(hint).color(C::from_rgb(164, 183, 195)));
        });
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
            ui.label("Orbit’s source code is available under the Mozilla Public License.");
            ui.hyperlink_to(
                "Read MPL-2.0 online",
                "https://github.com/SapeEpik/MonkeyRoam-Windows/blob/main/LICENSE",
            );
            egui::ScrollArea::vertical()
                .id_salt("mpl-text")
                .max_height(280.)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(include_str!("../LICENSE"))
                            .wrap()
                            .selectable(true),
                    );
                });
        });
        ui.separator();
        ui.collapsing("Orbit branding policy", |ui| {
            ui.hyperlink_to(
                "Read the branding policy online",
                "https://github.com/SapeEpik/MonkeyRoam-Windows/blob/main/TRADEMARK.md",
            );
            for line in include_str!("../TRADEMARK.md").lines().skip(1) {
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
        self.appearance.as_mut().unwrap().page = 10;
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
            Some("Use the original Orbit window to install. If it’s closed, reopen Orbit from Start.")
        } else if self.store.is_none() {
            Some("Orbit couldn’t open transfer history. Finish transfers, close all Orbit windows and reopen Orbit to update.")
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
                ui.label(RichText::new("Orbit").size(21.));
                ui.label("A native Rust file explorer for Windows");
                ui.weak("Update publisher  ·  Terminal Monkey  ·  Private signing")
                    .on_hover_text(format!(
                        "Pinned certificate SHA-256\n{}",
                        crate::signing::fingerprint()
                    ));
                ui.weak(format!(
                    "Version {VERSION}  ·  {}  ·  {}",
                    if crate::installed() {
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
                ui.horizontal_wrapped(|ui| {
                    ui.hyperlink_to("Source code", format!("{REPO}/tree/main"));
                    ui.hyperlink_to("Dependencies", format!("{REPO}/blob/main/Cargo.lock"));
                    ui.hyperlink_to("Orbit on GitHub", REPO);
                });
            });
        });
        ui.add_space(12.);
        group(ui, |ui| {
            row(
                ui,
                "\u{e896}",
                "Updates",
                "Check, download and restart from Orbit.",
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
                    ui.label(
                        "New in 0.12.6  ·  Read the license and branding policy here or online.",
                    );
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
                    "Open this page once when Orbit detects a version change.",
                    &mut self.personal.whats_new,
                );
            }
            ui.separator();
            row(
                ui,
                "\u{e8b7}",
                "Welcome page",
                "Learn how to navigate Orbit and customize your workspace.",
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
                "Review your report before posting. Orbit attaches no files.",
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
                ui.label(format!("Include Orbit {VERSION}, steps to reproduce and what you expected. Omit private paths and credentials."));
                ui.hyperlink_to("Create GitHub issue", format!("{REPO}/issues/new"));
            }
        });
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
            ui.weak("Compare the SHA-256 fingerprint with a trusted copy before approving. You can remove trust added by Orbit here.");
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
        licensing(ui);
        ui.label("Network and file locations");
        group(ui, |ui| {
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
                "Remove Orbit from this PC",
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
            if e.removal {
                ui.label("Finish transfers, disable indexer startup, quit the tray indexer and close Orbit. For an installed copy, use Windows Settings → Apps → Installed apps. For a portable copy, delete the executable in Explorer. Back up your settings and history before removing any local data.");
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
    let [r, g, b] = value.unwrap_or(if graphite {
        [255, 144, 71]
    } else {
        [115, 216, 255]
    });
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
fn accents(ui: &mut Ui, s: &mut Settings, e: &mut Editor, graphite: bool) {
    row(
        ui,
        "\u{e790}",
        "Accent color",
        "Selection, focus and buttons",
        110.,
        |ui| {
            ui.label(hex(s.accent, graphite));
        },
    );
    ui.indent("swatches", |ui| {
        let colors = [
            [255, 144, 71],
            [30, 137, 224],
            [97, 125, 230],
            [164, 100, 219],
            [224, 64, 146],
            [231, 75, 73],
            [200, 129, 20],
            [55, 151, 69],
            [30, 147, 149],
            [118, 136, 140],
            [228, 34, 132],
        ];
        let width = (ui.available_width() / 12. - ui.spacing().item_spacing.x).min(36.);
        ui.horizontal(|ui| {
            for (idx, rgb) in colors.iter().enumerate() {
                let [r, g, b] = *rgb;
                let (rect, resp) = ui.allocate_exact_size(vec2(width, width), egui::Sense::click());
                let label = hex(Some(*rgb), graphite);
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel,
                        true,
                        s.accent == Some(*rgb),
                        &label,
                    )
                });
                if resp.clicked() {
                    s.accent = Some(*rgb);
                    e.hex = label.clone();
                }
                ui.painter()
                    .circle_filled(rect.center(), width * 0.39, C::from_rgb(r, g, b));
                if label == hex(s.accent, graphite) || resp.hovered() || resp.has_focus() {
                    ui.painter()
                        .circle_stroke(rect.center(), width * 0.48, (2., C::WHITE));
                }
                resp.on_hover_text(format!(
                    "{}  {}",
                    [
                        "Orange", "Blue", "Indigo", "Purple", "Pink", "Red", "Amber", "Green",
                        "Teal", "Slate", "Magenta"
                    ][idx],
                    label
                ));
            }
            let mut rgb = parse_hex(&e.hex).unwrap_or_default();
            if ui.color_edit_button_srgb(&mut rgb).changed() {
                s.accent = Some(rgb);
                e.hex = hex(Some(rgb), graphite);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Custom");
            let (r, b) = ui.allocate_exact_size(
                vec2((ui.available_width() - 212.).clamp(110., 300.), 18.),
                egui::Sense::click_and_drag(),
            );
            for i in 0..48 {
                let x = r.width() / 48.;
                let h = egui::ecolor::Hsva::new(i as f32 / 48., 0.74, 0.87, 1.);
                ui.painter().rect_filled(
                    Rect::from_min_size(r.min + vec2(x * i as f32, 0.), vec2(x + 0.5, r.height())),
                    0.,
                    C::from(h),
                );
            }
            if let Some(p) = b.interact_pointer_pos() {
                let c = C::from(egui::ecolor::Hsva::new(
                    ((p.x - r.left()) / r.width()).clamp(0., 1.),
                    0.74,
                    0.87,
                    1.,
                ));
                s.accent = Some([c.r(), c.g(), c.b()]);
                e.hex = hex(s.accent, graphite);
            }
            if ui
                .add(
                    egui::TextEdit::singleline(&mut e.hex)
                        .desired_width(86.)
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
                e.hex = hex(None, graphite);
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
            editor.hex = hex(s.accent, self.graphite);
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
                            editor.hex = hex(s.accent, self.graphite);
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
            row(
                ui,
                "\u{e708}",
                "Dark style",
                if ctx.screen_rect().height() < 700. {
                    ""
                } else {
                    "Choose the look of file panes"
                },
                if ctx.screen_rect().height() < 700. {
                    365.
                } else {
                    170.
                },
                |ui| {
                    let mut mode = if s.contrast { 3 } else { s.dark };
                    choice(
                        ui,
                        "dark",
                        &mut mode,
                        &["Dark", "Midnight", "Soft dark", "High contrast"],
                    );
                    if ctx.screen_rect().height() < 700. {
                        ui.add_enabled(
                            !high && mode != 3,
                            egui::Checkbox::new(&mut s.frosted, "Frosted desktop glass"),
                        )
                        .on_hover_text(
                            "Adjust strength in Edit layout. Requires Windows transparency.",
                        );
                    }
                    s.contrast = mode == 3;
                    if !s.contrast {
                        s.dark = mode;
                    }
                },
            );
            ui.separator();
            if ctx.screen_rect().height() >= 700. {
                let hint = if high || s.contrast {
                    "High contrast uses a solid background."
                } else if s.glass == 0 {
                    "Raise Glass strength in Edit layout to enable blur."
                } else if !self.demo && !self.frost.allowed {
                    "Enable Transparency effects in Windows settings to use blur."
                } else if !self.demo && s.frosted && !self.frost.active {
                    "Desktop blur is unavailable. Orbit is using the workspace scene."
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
            row(
                ui,
                "\u{e8a7}",
                "Background tint",
                "Color of the sidebar and top bar",
                170.,
                |ui| {
                    let mut tint = if s.tint == 0 {
                        u8::from(self.graphite)
                    } else {
                        s.tint + 1
                    };
                    let before = tint;
                    choice(
                        ui,
                        "tint",
                        &mut tint,
                        &["Blue glass", "Graphite", "Lagoon", "Plum", "Accent"],
                    );
                    if tint != before {
                        self.graphite = tint != 0;
                        s.tint = tint.saturating_sub(1);
                        editor.hex = hex(s.accent, self.graphite);
                    }
                },
            );
            ui.separator();
            row(
                ui,
                "\u{eb9f}",
                "Workspace scene",
                "Backdrop for Home and the explorer",
                170.,
                |ui| {
                    choice(
                        ui,
                        "scene",
                        &mut s.scene,
                        &["Horizon", "Ember", "Aurora", "Plain"],
                    )
                },
            );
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
            row(
                ui,
                "\u{e8d2}",
                "Font",
                "Orbit File Explorer Aa 123",
                170.,
                |ui| {
                    choice(
                        ui,
                        "font",
                        &mut s.font,
                        &["Default", "Arial", "Calibri", "Consolas"],
                    )
                },
            );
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
                    "Return to your previous folders when you launch Orbit.",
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
            4 => group(ui, |ui| {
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
            }),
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
            7 => group(ui, |ui| {
                switch(
                    ui,
                    "Show Create ZIP",
                    "Include archive creation in the item context menu.",
                    &mut s.zip_menu,
                );
                ui.separator();
                ui.label("Right-click a file for item actions or empty space for folder actions. Alt+Enter opens Properties.");
            }),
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
                    "Windows startup and tray",
                    "Manage Orbit’s background indexer.",
                    Action::Indexed,
                );
            }),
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
                    10
                } else {
                    1
                })
                % PAGES.len();
        }
        let contrast = self.personal.contrast || self.system_contrast;
        let response =
            egui::Modal::new("personalization".into())
                .area(
                    egui::Modal::default_area("personalization".into())
                        .anchor(egui::Align2::CENTER_CENTER, vec2(0., 20.)),
                )
                .frame(
                    egui::Frame::popup(&ctx.style())
                        .fill(if contrast {
                            C::BLACK
                        } else if self.personal.glass > 0 {
                            view::horizon::chrome(190 - self.personal.glass * 2 / 3)
                        } else if self.graphite {
                            C::from_rgba_unmultiplied(20, 21, 34, 245)
                        } else {
                            C::from_rgba_unmultiplied(13, 24, 46, 245)
                        })
                        .inner_margin(12)
                        .corner_radius(12),
                )
                .show(ctx, |ui| {
                    if !contrast && self.personal.glass > 0 {
                        settings_blur::paint(ui);
                        let r = ui.ctx().screen_rect();
                        let painter = ui.painter().with_clip_rect(r);
                        painter.rect_filled(r, 0., view::horizon::chrome(74));
                    }
                    if !contrast {
                        ui.visuals_mut().hyperlink_color = C::from_rgb(120, 165, 255);
                    }
                    ui.spacing_mut().interact_size.y = 24.;
                    let size = ctx.screen_rect().size() - vec2(50., 90.);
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
                        if idx == 10 {
                            nav.add_space(6.);
                            nav.separator();
                            nav.add_space(4.);
                        }
                        let (r, resp) = nav.allocate_exact_size(
                            vec2(rail - 8., ((size.y - 56.) / 11.).clamp(26., 40.)),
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
                    let top = origin + vec2(rail + (size.x - rail - width) / 2., 6.);
                    let mut body = ui.new_child(
                        UiBuilder::new()
                            .max_rect(Rect::from_min_size(top, vec2(width, size.y - 64.)))
                            .layout(Layout::top_down(Align::Min)),
                    );
                    egui::ScrollArea::vertical()
                        .id_salt(e.page)
                        .auto_shrink([false, false])
                        .show(&mut body, |ui| {
                            ui.label(RichText::new(PAGES[e.page].1).size(25.));
                            ui.add_space(if ui.ctx().screen_rect().height() < 650. {
                                5.
                            } else {
                                14.
                            });
                            next = self.category(ui, &mut e);
                        });
                    let mut footer = ui.new_child(
                        UiBuilder::new()
                            .max_rect(Rect::from_min_size(
                                top + vec2(0., size.y - 51.),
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
                        zip_menu: s.zip_menu,
                        whats_new: s.whats_new,
                        ..Default::default()
                    };
                    self.graphite = false;
                    e.clear = true;e.hex=hex(None,false);self.wallpaper.path=None;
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
        if cancel || response.should_close() {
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
                e.page = 10;
                e.error = "Use HTTPS without credentials, query or fragment.".into();
            } else {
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
