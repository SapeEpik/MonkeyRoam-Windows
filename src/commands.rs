// SPDX-License-Identifier: MPL-2.0
//! Keyboard command palette. Every command uses the same actions as the main UI.
use super::*;

#[derive(Default)]
pub(super) struct Palette {
    pub open: bool,
    query: String,
    selected: usize,
    first: bool,
}
impl Palette {
    pub fn show_query(&mut self, query: String) {
        self.show();
        self.query = query;
    }
    pub fn show(&mut self) {
        *self = Self {
            open: true,
            first: true,
            ..Default::default()
        };
    }
}

fn choices(query: &str) -> Vec<(&'static str, &'static str, Action)> {
    use Action::*;
    let q = query.to_lowercase();
    [
        ("Search subfolders", "Ctrl+Shift+F", Search),
        ("Saved workspaces", "Ctrl+Shift+W", Workspaces),
        ("Manage favorites", "Ctrl+Shift+B", Favorites),
        ("Network locations", "Ctrl+Shift+M", Network),
        ("Temporary shelf", "Ctrl+Shift+S", Shelf),
        ("Add to shelf", "Ctrl+Shift+A", Stage),
        ("Compare folders", "Ctrl+Shift+D", Compare),
        ("Link or unlink panes", "Ctrl+Shift+L", LinkPanes),
        ("Batch rename", "Ctrl+Shift+R", Batch),
        ("Properties", "Alt+Enter", Properties),
        ("Transfer operations", "", Operations),
        ("Toggle split view", "Ctrl+D", Split),
        ("Toggle preview", "Space", Preview),
        ("Quick Look", "F3", QuickLook),
        ("Phones, cameras and portable devices", "", Devices),
        ("Mount disk or ISO image", "", Mount(None)),
        ("New tab", "Ctrl+T", New),
        ("Go to Home", "", Open(HOME.into())),
        ("Open Recycle Bin", "", OpenBin),
        ("Parent folder", "Alt+Up", Up),
        ("Back", "Alt+Left", Back),
        ("Forward", "Alt+Right", Forward),
        ("Refresh folder", "F5", Refresh),
        ("New folder", "Ctrl+Shift+N", Folder),
        ("Rename selection", "F2", Rename),
        ("Copy selection", "Ctrl+C", Copy),
        ("Cut selection", "Ctrl+X", Cut),
        ("Paste files", "Ctrl+V", Paste),
        ("Keyboard shortcuts", "", Help),
        ("Search indexed files and folders", "Ctrl+P", Indexed),
        ("Settings and personalization", "Ctrl+,", Personalize),
        ("Customize Home and sidebar", "", CustomizeHome),
        ("Customize context menus", "", CustomizeMenus),
        ("Toggle sidebar", "Ctrl+B", ToggleSidebar),
        ("Toggle focus mode", "F11", FocusMode),
    ]
    .into_iter()
    .filter(|(name, shortcut, _)| {
        let haystack = format!("{name} {shortcut}").to_lowercase();
        q.split_whitespace().all(|word| haystack.contains(word))
    })
    .collect()
}
impl App {
    pub(super) fn commands_ui(&mut self, ctx: &Context) {
        let p = &mut self.commands;
        let mut chosen = None;
        let mut dismiss = false;
        let modal = egui::Modal::new(egui::Id::new("orbit-commands")).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 110.).min(580.));
            ui.spacing_mut().item_spacing.y = 6.;
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Commands").size(23.).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Close   Esc").clicked() {
                        dismiss = true
                    }
                });
            });
            ui.add_space(6.);
            let input = ui.add(
                egui::TextEdit::singleline(&mut p.query)
                    .desired_width(f32::INFINITY)
                    .hint_text("Search commands, tabs and favorites…")
                    .margin(egui::vec2(10., 7.)),
            );
            if p.first {
                input.request_focus();
                p.first = false;
            }
            if input.changed() {
                p.selected = 0;
            }
            let q = p.query.trim().to_lowercase();
            let mut entries: Vec<_> = choices(&p.query)
                .into_iter()
                .map(|(name, key, a)| (name.to_owned(), key, a))
                .collect();
            if !q.is_empty() {
                for (idx, t) in self.tabs.iter().enumerate() {
                    let name = format!("Switch to tab  ·  {}", address(&t.at));
                    if q.split_whitespace()
                        .all(|word| name.to_lowercase().contains(word))
                    {
                        entries.push((name, "Tab", Action::Tab(idx)));
                    }
                }
                for pin in &self.favorites.pins {
                    let name = format!("Open favorite  ·  {}", pin.title);
                    if q.split_whitespace()
                        .all(|word| name.to_lowercase().contains(word))
                    {
                        entries.push((name, "Favorite", Action::Open(pin.path.clone())));
                    }
                }
            }
            p.selected = p.selected.min(entries.len().saturating_sub(1));
            let count = entries.len();
            let (up, down, enter) = ctx.input(|i| {
                (
                    i.key_pressed(Key::ArrowUp),
                    i.key_pressed(Key::ArrowDown),
                    i.key_pressed(Key::Enter),
                )
            });
            if count != 0 {
                if up {
                    p.selected = (p.selected + count - 1) % count;
                }
                if down {
                    p.selected = (p.selected + 1) % count;
                }
                if enter {
                    chosen = Some(entries[p.selected].2.clone());
                }
            } else {
                ui.label("No matching commands");
            }
            ui.add_space(4.);
            egui::ScrollArea::vertical()
                .id_salt("commands-list")
                .max_height(280.)
                .show(ui, |ui| {
                    for (idx, (name, key, action)) in entries.into_iter().enumerate() {
                        let selected = p.selected == idx;
                        let (rect, response) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 34.),
                            egui::Sense::click(),
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name)
                        });
                        if selected || response.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                8.,
                                if selected {
                                    ui.visuals().selection.bg_fill
                                } else {
                                    ui.visuals().widgets.hovered.weak_bg_fill
                                },
                            );
                        }
                        let glyph = match action {
                            Action::Tab(_) => "\u{e8a7}",
                            Action::Open(_) => "\u{e8b7}",
                            Action::Personalize => "\u{e713}",
                            Action::Network => "\u{e774}",
                            Action::Search | Action::Indexed => "\u{e721}",
                            _ => "\u{e974}",
                        };
                        view::symbol(
                            ui,
                            rect.left_center() + egui::vec2(18., 0.),
                            glyph,
                            15.,
                            if selected {
                                view::accent()
                            } else {
                                view::muted()
                            },
                        );
                        let response = response.on_hover_text(&name);
                        ui.painter()
                            .with_clip_rect(
                                rect.intersect(ui.clip_rect())
                                    .shrink2(egui::vec2(0., 1.))
                                    .intersect(egui::Rect::from_min_max(
                                        rect.min,
                                        rect.max - egui::vec2(128., 0.),
                                    )),
                            )
                            .text(
                                rect.left_center() + egui::vec2(38., 0.),
                                egui::Align2::LEFT_CENTER,
                                name,
                                egui::FontId::proportional(15.),
                                view::ink(),
                            );
                        if !key.is_empty() {
                            ui.painter().text(
                                response.rect.right_center() - egui::vec2(12., 0.),
                                egui::Align2::RIGHT_CENTER,
                                key,
                                egui::FontId::proportional(12.),
                                ui.visuals().weak_text_color(),
                            );
                        }
                        if selected && (up || down || input.changed() || input.gained_focus()) {
                            response.scroll_to_me(None);
                        }
                        if response.clicked() {
                            chosen = Some(action);
                        }
                    }
                });
            ui.separator();
            ui.weak("↑ ↓   Select      Enter   Run      Esc   Dismiss");
        });
        if dismiss || modal.should_close() || ctx.input(|i| i.key_pressed(Key::Escape)) {
            p.open = false;
        } else if let Some(action) = chosen {
            p.open = false;
            self.act(action, ctx);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_matching_is_case_insensitive_and_order_independent() {
        assert!(matches!(choices("FOLD search")[0].2, Action::Search));
        assert!(matches!(choices("Ctrl+Shift+W")[0].2, Action::Workspaces));
        assert!(choices("not a real command").is_empty());
    }
    #[test]
    fn palette_routes_keyboard_without_triggering_file_shortcuts() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut app = App::start(&ctx, vec![HOME.into()], true);
        let frame = |app: &mut App, key: Option<Key>, ctrl: bool, shift: bool| {
            let modifiers = egui::Modifiers {
                ctrl,
                shift,
                ..Default::default()
            };
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(850., 530.),
                )),
                modifiers,
                ..Default::default()
            };
            if let Some(key) = key {
                for pressed in [true, false] {
                    input.events.push(Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    });
                }
            }
            let _ = ctx.run(input, |ctx| app.draw(ctx));
        };
        frame(&mut app, Some(Key::K), true, false);
        assert!(app.commands.open);
        frame(&mut app, Some(Key::Delete), false, false);
        assert!(app.dialog.is_none());
        frame(&mut app, Some(Key::ArrowDown), false, false);
        frame(&mut app, Some(Key::Enter), false, false);
        assert!(!app.commands.open && app.workspaces.open);
        app.workspaces.open = false;
        frame(&mut app, Some(Key::P), true, true);
        frame(&mut app, Some(Key::Escape), false, false);
        assert!(!app.commands.open);
        frame(&mut app, Some(Key::F), true, true);
        assert!(app.search.open && app.focus.is_none());
        app.search.open = false;
        frame(&mut app, Some(Key::B), true, true);
        assert!(app.favorites.visible);
        app.favorites.visible = false;
        frame(&mut app, Some(Key::W), true, true);
        assert!(app.workspaces.open && app.tabs.len() == 1);
    }
}
