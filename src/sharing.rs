// SPDX-License-Identifier: MPL-2.0
//! Orbit share management and read-only filesystem permissions.
#[path = "share_editor.rs"]
mod editor;
use super::*;
use crate::{access::Rule, share_actions};
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Page {
    #[default]
    General,
    Sharing,
    Security,
}
#[derive(Default)]
pub(super) struct Sharing {
    pub page: Page,
    editor: Option<editor::Editor>,
    paths: Option<Result<Vec<String>, String>>,
    rules: Option<Result<Vec<Rule>, String>>,
    selected: usize,
    loading: Option<(Instant, Receiver<Data>)>,
    native: Option<Receiver<Result<(), String>>>,
    message: String,
}
enum Data {
    Shares(Result<Vec<String>, String>),
    Access(Result<Vec<Rule>, String>),
}

fn permissions(mask: u32, folder: bool) -> Vec<(&'static str, bool)> {
    let mut m = mask;
    for (generic, rights) in [
        (0x10000000, 0x1f01ff),
        (0x80000000, 0x120089),
        (0x40000000, 0x120116),
        (0x20000000, 0x1200a0),
    ] {
        if m & generic != 0 {
            m |= rights;
        }
    }
    let mut rows = vec![
        ("Full control", 0x1f01ff),
        ("Modify", 0x301bf),
        ("Read & execute", 0x200a9),
        ("Read", 0x20089),
        ("Write", 0x116),
    ];
    if folder {
        rows.insert(3, ("List folder contents", 1));
    }
    rows.into_iter()
        .map(|(name, bits)| (name, m & bits == bits))
        .collect()
}

impl Sharing {
    #[cfg(feature = "capture")]
    pub fn sample(&mut self, path: &Path) {
        self.editor = Some(editor::Editor::sample(
            path,
            std::env::args().any(|a| a == "--review-share"),
        ));
    }
    pub fn applying(&self) -> bool {
        self.editor.as_ref().is_some_and(editor::Editor::applying)
    }
    pub fn tabs(&mut self, ui: &mut Ui, locked: bool) {
        let locked = locked || self.applying();
        let before = self.page;
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                for (page, name) in [
                    (Page::General, "General"),
                    (Page::Sharing, "Sharing"),
                    (Page::Security, "Security"),
                ] {
                    let active = page == self.page;
                    let button = egui::Button::new(
                        RichText::new(name)
                            .color(if active { accent() } else { muted() })
                            .size(15.),
                    )
                    .corner_radius(7.)
                    .fill(if active {
                        accent().gamma_multiply(0.13)
                    } else {
                        Color32::TRANSPARENT
                    });
                    if ui.add_sized([100., 30.], button).clicked() {
                        self.page = page;
                    }
                }
            });
        });
        if self.page != before {
            self.editor = None;
            self.paths = None;
            self.rules = None;
            self.loading = None;
            self.selected = 0;
            self.message.clear();
        }
    }
    fn populate(&mut self, path: &Path, demo: bool, ctx: &Context) {
        let security = self.page == Page::Security;
        if demo {
            self.paths = Some(Ok(vec![format!(
                r"\\STUDIO\Projects{}",
                if path.parent().is_some() {
                    format!(r"\{}", label(path))
                } else {
                    String::new()
                }
            )]));
            self.rules = Some(Ok([
                ("Studio editors", 0x1301bf, false),
                ("Studio viewers", 0x1200a9, true),
                ("SYSTEM", 0x1f01ff, true),
            ]
            .into_iter()
            .map(|(name, mask, inherited)| Rule {
                name: name.into(),
                allow: true,
                inherited,
                mask,
            })
            .collect()));
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.loading = Some((Instant::now(), rx));
        static POOL: std::sync::LazyLock<crate::browse::Listings> =
            std::sync::LazyLock::new(Default::default);
        let Some(slot) = POOL.reserve() else {
            self.failure("Previous requests are still finishing. Refresh shortly.");
            return;
        };
        let path = path.to_owned();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _slot = slot;
            let data = if security {
                Data::Access(crate::access::inspect(&path))
            } else {
                Data::Shares(crate::shares::paths(&path))
            };
            let _ = tx.send(data);
            ctx.request_repaint();
        });
    }
    fn failure(&mut self, reason: &str) {
        self.loading = None;
        if self.page == Page::Security {
            self.rules = Some(Err(reason.into()))
        } else {
            self.paths = Some(Err(reason.into()))
        }
    }
    fn update(&mut self, path: &Path, demo: bool, ctx: &Context) {
        if let Some(rx) = &self.native {
            match rx.try_recv() {
                Ok(result) => {
                    self.native = None;
                    self.message = result
                        .err()
                        .unwrap_or_else(|| "Refresh after finishing in Windows.".into());
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.native = None;
                    self.message = "Windows action stopped.".into();
                }
                Err(_) => ctx.request_repaint_after(Duration::from_millis(150)),
            }
        }
        if self.loading.is_none() && self.paths.is_none() && self.rules.is_none() {
            self.populate(path, demo, ctx);
        }
        if let Some((start, rx)) = &self.loading {
            match rx.try_recv() {
                Ok(data) => {
                    self.loading = None;
                    match data {
                        Data::Shares(v) => self.paths = Some(v),
                        Data::Access(v) => self.rules = Some(v),
                    }
                }
                Err(mpsc::TryRecvError::Empty) if start.elapsed() < Duration::from_secs(10) => {
                    ctx.request_repaint_after(Duration::from_millis(100))
                }
                _ => self.failure("Windows did not return this information. Try Refresh."),
            }
        }
    }
    fn launch(&mut self, ui: &Ui, path: &Path, action: share_actions::Action, demo: bool) {
        if demo || self.native.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.native = Some(rx);
        self.message.clear();
        let path = path.to_owned();
        let ctx = ui.ctx().clone();
        thread::spawn(move || {
            let _ = tx.send(share_actions::launch(&path, action));
            ctx.request_repaint();
        });
    }
    pub fn body(
        &mut self,
        ui: &mut Ui,
        path: &Path,
        folder: bool,
        graphite: bool,
        demo: bool,
    ) -> bool {
        if self.page == Page::General {
            return false;
        }
        if let Some(editor) = &mut self.editor {
            if editor.show(ui, graphite, demo) {
                self.editor = None;
                self.paths = None;
                self.rules = None;
                self.message.clear();
                ui.ctx().request_repaint();
            }
            return false;
        }
        self.update(path, demo, ui.ctx());
        let mut copied = false;
        ui.spacing_mut().item_spacing.y = if ui.ctx().screen_rect().height() < 650. {
            4.
        } else {
            9.
        };
        ui.horizontal(|ui| {
            ui.add_sized(
                [ui.available_width() - 100., 26.],
                egui::Label::new(RichText::new(path.display().to_string()).strong().size(16.))
                    .truncate()
                    .halign(egui::Align::LEFT),
            )
            .on_hover_text(path.display().to_string());
            if ui
                .add_enabled(self.loading.is_none(), egui::Button::new("Refresh"))
                .clicked()
            {
                self.paths = None;
                self.rules = None;
                self.message.clear();
                self.selected = 0;
                ui.ctx().request_repaint();
            }
        });
        if self.loading.is_some() {
            ui.horizontal(|ui| {
                crate::progress::busy(ui);
                ui.weak("Reading Windows settings…");
            });
        }
        if self.page == Page::Sharing {
            heading(ui, "\u{e72d}", "Network sharing");
            card(graphite).show(ui, |ui| {
                ui.set_width(ui.available_width());
                match &self.paths {
                    Some(Ok(paths)) if paths.is_empty() => {
                        ui.strong("No standard SMB share found");
                        ui.weak("Administrative drive shares are excluded.");
                    }
                    Some(Ok(paths)) => {
                        ui.weak("Network paths");
                        for p in paths {
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [ui.available_width() - 102., 26.],
                                    egui::Label::new(RichText::new(p).color(accent()))
                                        .truncate()
                                        .halign(egui::Align::LEFT),
                                )
                                .on_hover_text(p);
                                if ui.button("Copy path").clicked() && !demo {
                                    ui.ctx().copy_text(p.clone());
                                    copied = true;
                                }
                            });
                        }
                        ui.weak("Access depends on both share and filesystem permissions.");
                    }
                    Some(Err(e)) => {
                        ui.label(e);
                    }
                    None => {
                        ui.weak("Checking for shared folders…");
                    }
                }
            });
            heading(
                ui,
                "\u{e8a7}",
                if folder {
                    "Share on the network"
                } else {
                    "Share this file"
                },
            );
            card(graphite).show(ui,|ui|{
                ui.set_width(ui.available_width());
                if !folder{
                    ui.label("Use Windows to choose how to share this file.");
                    if ui.add_enabled(self.native.is_none(),egui::Button::new("Share file…")).clicked(){self.launch(ui,path,share_actions::Action::FileShare,demo);}
                    ui.separator();
                    ui.label("SMB shares a folder. Sharing its parent can also expose other files inside.");
                }else if path.parent().is_none(){
                    ui.label("Sharing a drive can expose every folder. Check permissions first.");
                }else{
                    ui.label("Manage the share name and who can connect. Review changes here before creating a share.");
                }
                if let Some(target)=if folder{Some(path)}else{path.parent()}{
                    if ui.add_enabled(self.native.is_none(),egui::Button::new(if folder{"Advanced sharing…"}else{"Parent folder sharing…"})).clicked(){
                        self.editor=Some(editor::Editor::new(target));ui.ctx().request_repaint();
                    }
                    if ui.add_enabled(self.native.is_none(),egui::Button::new(RichText::new("Manage in Windows…").color(muted())).frame(false)).clicked(){self.launch(ui,target,share_actions::Action::Sharing,demo);}
                }
            });
        } else {
            heading(ui, "\u{e77b}", "Filesystem permissions");
            card(graphite).show(ui,|ui|{
                ui.set_width(ui.available_width());
                match &self.rules{
                    Some(Ok(rules)) if !rules.is_empty()=>{
                        self.selected=self.selected.min(rules.len()-1);
                        let rule=&rules[self.selected];
                        let title=|r:&Rule|format!("{}  ·  {}  ·  {}",r.name,if r.allow{"Allow"}else{"Deny"},if r.inherited{"Inherited"}else{"Explicit"});
                        ui.weak("User or group entry");
                        egui::ComboBox::from_id_salt("access-entry").width(ui.available_width()).selected_text(title(rule)).truncate().show_ui(ui,|ui|{
                            for (i,r) in rules.iter().enumerate(){ui.selectable_value(&mut self.selected,i,title(r));}
                        });
                        let rule=&rules[self.selected];
                        ui.separator();
                        egui::Grid::new("permission-mask").num_columns(3).spacing([28.,6.]).show(ui,|ui|{
                            ui.strong("Permission");ui.strong("Allow");ui.strong("Deny");ui.end_row();
                            for (name,set) in permissions(rule.mask,folder){
                                ui.label(name);
                                for allow in [true,false]{
                                    if set && rule.allow==allow{ui.colored_label(if allow{accent()}else{Color32::LIGHT_RED},"Yes");}
                                    else{ui.weak("—");}
                                }
                                ui.end_row();
                            }
                        });
                        ui.weak(format!("Mask 0x{:08X}   ·   One entry shown. Group membership and other rules can change effective access.",rule.mask));
                    }
                    Some(Ok(_))=>{ui.label("No standard access entries to display.");}
                    Some(Err(e))=>{ui.label(e);}
                    None=>{ui.weak("Loading access entries…");}
                }
            });
            ui.weak("Use Windows for ownership, advanced rules and effective access.");
            if ui
                .add_enabled(
                    self.native.is_none(),
                    egui::Button::new("Edit permissions in Windows…"),
                )
                .clicked()
            {
                self.launch(ui, path, share_actions::Action::Security, demo);
            }
        }
        if self.native.is_some() {
            ui.weak("Waiting for Windows…");
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        copied
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permission_masks_keep_partial_read_separate_from_full_control() {
        let rights = permissions(0x80000000, false);
        assert!(rights.contains(&("Read", true)));
        assert!(rights.contains(&("Write", false)));
        assert!(!rights.iter().any(|(key, _)| *key == "List folder contents"));
        assert!(permissions(0x10000000, true).iter().all(|(_, v)| *v));
        assert!(permissions(1, true).contains(&("List folder contents", true)));
        assert!(permissions(1, true).contains(&("Read", false)));
    }
    #[test]
    fn file_folder_and_drive_tabs_work_in_both_palettes() {
        for graphite in [true, false] {
            for kind in 0..3 {
                let ctx = Context::default();
                view::theme(&ctx);
                view::apply_palette(&ctx, graphite);
                let mut a = App::start(&ctx, vec![HOME.into()], true);
                a.graphite = graphite;
                if kind == 2 {
                    a.drive_properties(r"D:\".into())
                } else {
                    let path = PathBuf::from(if kind == 0 {
                        r"C:\Studio\notes.txt"
                    } else {
                        r"C:\Studio"
                    });
                    a.details = Some(Details {
                        inspector: Inspector::start(&path, true),
                        paths: vec![path],
                        folders: kind,
                        total: 0,
                        kind: "Example".into(),
                        modified: String::new(),
                    });
                }
                let screen = egui::Rect::from_min_size(Pos2::ZERO, vec2(850., 530.));
                let mut frame = |events| {
                    ctx.run(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            events,
                            ..Default::default()
                        },
                        |ctx| a.draw(ctx),
                    )
                };
                let find = |out: &egui::FullOutput, word: &str| {
                    out.shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.text() == word => {
                                let rect = egui::Rect::from_min_size(t.pos, t.galley.size());
                                screen
                                    .intersect(s.clip_rect)
                                    .expand(1.)
                                    .contains_rect(rect)
                                    .then_some(rect.center())
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("missing or clipped {word} on kind {kind}"))
                };
                for (page, checks) in [
                    (
                        "Sharing",
                        vec![
                            "Network sharing",
                            "Copy path",
                            if kind == 0 {
                                "Share file…"
                            } else {
                                "Advanced sharing…"
                            },
                        ],
                    ),
                    (
                        "Security",
                        vec!["Filesystem permissions", "Allow", "Deny", "Full control"],
                    ),
                    ("General", vec![if kind == 2 { "Capacity" } else { "Open" }]),
                ] {
                    for _ in 0..3 {
                        frame(vec![]);
                    }
                    let pos = find(&frame(vec![]), page);
                    for pressed in [true, false] {
                        frame(vec![
                            Event::PointerMoved(pos),
                            Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ]);
                    }
                    for _ in 0..3 {
                        frame(vec![]);
                    }
                    let out = frame(vec![]);
                    for word in checks {
                        find(&out, word);
                    }
                    find(&out, "Close");
                    if page == "Sharing" {
                        let pos = find(
                            &out,
                            if kind == 0 {
                                "Parent folder sharing…"
                            } else {
                                "Advanced sharing…"
                            },
                        );
                        for pressed in [true, false] {
                            frame(vec![
                                Event::PointerMoved(pos),
                                Event::PointerButton {
                                    pos,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: Default::default(),
                                },
                            ]);
                        }
                        for _ in 0..3 {
                            frame(vec![]);
                        }
                        let editor = frame(vec![]);
                        for word in ["Share name", "User or group", "Read only", "Review"] {
                            find(&editor, word);
                        }
                    }
                }
                assert!(a.jobs.is_empty() && !a.busy && a.details.is_some());
            }
        }
    }
}
