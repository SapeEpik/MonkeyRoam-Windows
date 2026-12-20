// SPDX-License-Identifier: MPL-2.0
use super::*;
use customize::{visible, Custom};

fn order<const N: usize>(
    ui: &mut Ui,
    title: &str,
    entries: &mut [i8; N],
    defaults: [i8; N],
    labels: [&str; N],
) {
    ui.push_id(title, |ui| {
        group(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(title).size(17.).strong());
                ui.colored_label(
                    view::accent(),
                    format!("{} of {N} shown", visible(entries).count()),
                );
                if ui
                    .button("Reset")
                    .on_hover_text(format!("Restore {title}"))
                    .clicked()
                {
                    *entries = defaults;
                }
            });
            ui.separator();
            let mut movement = None;
            for (index, entry) in entries.iter_mut().enumerate() {
                let id = entry.abs();
                let title = labels[id as usize - 1];
                let mut shown = *entry > 0;
                ui.push_id(id, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_min_height(31.);
                        let label = if shown {
                            RichText::new(title)
                        } else {
                            RichText::new(title).weak()
                        };
                        ui.allocate_ui(vec2((ui.available_width() - 94.).max(60.), 30.), |ui| {
                            if ui.checkbox(&mut shown, label).changed() {
                                *entry = if shown { id } else { -id };
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            for (arrow, allowed, target, hint) in [
                                ("↓", index + 1 < N, index + 1, "down"),
                                ("↑", index > 0, index.saturating_sub(1), "up"),
                            ] {
                                if ui
                                    .add_enabled(
                                        allowed,
                                        egui::Button::new(arrow).min_size(vec2(32., 28.)),
                                    )
                                    .on_hover_text(format!("Move {title} {hint}"))
                                    .clicked()
                                {
                                    movement = Some((index, target));
                                }
                            }
                        });
                    })
                });
            }
            if let Some((from, to)) = movement {
                entries.swap(from, to);
            }
        })
    });
}

pub(super) fn home(ui: &mut Ui, c: &mut Custom) {
    let d = Custom::default();
    group(ui, |ui| {
        switch(
            ui,
            "Welcome on Home",
            "Show the date and time-of-day greeting when space allows.",
            &mut c.greeting,
        );
        ui.add_enabled_ui(c.greeting, |ui| {
            let mut name = c.display_name();
            ui.horizontal_wrapped(|ui| {
                ui.label("Display name");
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut name)
                            .desired_width(185.)
                            .hint_text("Optional")
                            .char_limit(24),
                    )
                    .changed()
                {
                    c.set_name(&name);
                }
                if ui.button("Clear").clicked() {
                    c.set_name("");
                }
            });
        });
    });
    ui.add_space(8.);
    ui.weak("Check what to show and use the arrows to change the order. Home and search stay available.");
    order(
        ui,
        "Home sections",
        &mut c.home,
        d.home,
        [
            "Favorites",
            "Cloud",
            "Drives and devices",
            "Network locations",
        ],
    );
    order(
        ui,
        "Home shortcuts",
        &mut c.shortcuts,
        d.shortcuts,
        [
            "Workspaces",
            "Shelf",
            "Add network",
            "Recycle Bin",
            "Devices",
            "Index search",
            "Settings",
            "Operations",
        ],
    );
    order(
        ui,
        "Sidebar sections",
        &mut c.sidebar,
        d.sidebar,
        [
            "Favorites",
            "Recycle Bin",
            "Shelf",
            "This PC and drives",
            "Network",
        ],
    );
}
pub(super) fn menus(ui: &mut Ui, c: &mut Custom) {
    let d = Custom::default();
    ui.label("Choose which actions appear on right-click and move them with the arrows. Keyboard shortcuts still work.");
    ui.weak("Commands appear when supported by the selection. Open, Properties and More options stay available where applicable.");
    order(
        ui,
        "Quick actions",
        &mut c.tools,
        d.tools,
        ["New folder", "Cut", "Copy", "Rename", "Recycle"],
    );
    order(
        ui,
        "Files and folders",
        &mut c.items,
        d.items,
        [
            "Open with",
            "Print",
            "Run as administrator",
            "Mount and unmount images",
            "Cloud availability",
            "Create archive",
            "Open in new tab",
            "Open in split pane",
            "Search in this folder",
            "Add to favorites",
            "Paste into current folder",
            "Copy path",
            "Add to shelf",
            "Batch rename",
            "Show in File Explorer",
        ],
    );
    order(
        ui,
        "Folder background",
        &mut c.background,
        d.background,
        [
            "New",
            "Paste",
            "Undo",
            "View",
            "Sort by",
            "Refresh",
            "Copy path",
            "Open in Windows File Explorer",
            "Open in Terminal",
            "Add to favorites",
        ],
    );
}
