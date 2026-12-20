// SPDX-License-Identifier: MPL-2.0
use super::*;
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Page {
    Root,
    New,
    View,
    Sort,
    More,
}
#[derive(Clone, Copy)]
pub(crate) enum FolderOp {
    Page(Page),
    Layout(usize),
    Sort(usize),
    Descending(bool),
    CopyPath,
    Explorer,
    Terminal,
    Pin,
    Properties,
    Windows,
    Tab,
    Split,
    Search,
}
pub(super) fn contents(
    ui: &mut Ui,
    page: Page,
    t: &Tab,
    undo: Option<u64>,
    locked: bool,
) -> Option<Action> {
    use Action::Here;
    use FolderOp as F;
    ui.spacing_mut().item_spacing = vec2(0., 0.);
    ui.set_width(if matches!(page, Page::Root) {
        238.
    } else {
        300.
    });
    let mut chosen = None;
    let check = |on| if on { "✓" } else { "" };
    match page {
        Page::Root => {
            command(
                ui,
                "\u{e710}",
                "New",
                "❯",
                Here(F::Page(Page::New)),
                &mut chosen,
            );
            command(
                ui,
                "\u{e77f}",
                "Paste",
                "Ctrl+V",
                Action::Paste,
                &mut chosen,
            );
            ui.add_enabled_ui(undo.is_some(), |ui| {
                command(
                    ui,
                    "\u{e7a7}",
                    "Undo",
                    "Ctrl+Z",
                    Action::Undo(undo.unwrap_or_default()),
                    &mut chosen,
                )
            });
            divider(ui);
            command(ui, "", "View", "❯", Here(F::Page(Page::View)), &mut chosen);
            command(
                ui,
                "\u{e8cb}",
                "Sort by",
                "❯",
                Here(F::Page(Page::Sort)),
                &mut chosen,
            );
            command(
                ui,
                "\u{e72c}",
                "Refresh",
                "F5",
                Action::Refresh,
                &mut chosen,
            );
            divider(ui);
            command(
                ui,
                "\u{e71b}",
                "Copy path",
                "",
                Here(F::CopyPath),
                &mut chosen,
            );
            command(
                ui,
                "\u{e8da}",
                "Open in Windows File Explorer",
                "",
                Here(F::Explorer),
                &mut chosen,
            );
            command(
                ui,
                "\u{e756}",
                "Open in Terminal",
                "",
                Here(F::Terminal),
                &mut chosen,
            );
            divider(ui);
            command(
                ui,
                "\u{e718}",
                "Add to favorites(Q)",
                "",
                Here(F::Pin),
                &mut chosen,
            );
            command(
                ui,
                "\u{e946}",
                "Properties",
                "Alt+Enter",
                Here(F::Properties),
                &mut chosen,
            );
            divider(ui);
            command(
                ui,
                "",
                "More options",
                "❯",
                Here(F::Page(Page::More)),
                &mut chosen,
            );
        }
        Page::New => {
            ui.add_enabled_ui(!locked, |ui| {
                command(
                    ui,
                    "\u{e8b7}",
                    "Folder",
                    "Ctrl+Shift+N",
                    Action::Folder,
                    &mut chosen,
                );
                for (i, &template) in templates::TYPES.iter().enumerate() {
                    if i == 1 {
                        divider(ui)
                    }
                    command(
                        ui,
                        "",
                        template.0,
                        "",
                        Action::Document(template),
                        &mut chosen,
                    );
                }
            });
        }
        Page::View => {
            for (i, title) in ["Details", "List", "Grid", "Columns", "Masonry"]
                .iter()
                .enumerate()
            {
                command(
                    ui,
                    "\u{e8a9}",
                    title,
                    check(i == t.layout),
                    Here(F::Layout(i)),
                    &mut chosen,
                )
            }
        }
        Page::Sort => {
            for (i, title, _) in details::columns(800.) {
                command(
                    ui,
                    "\u{e8cb}",
                    title,
                    check(i == t.sort),
                    Here(F::Sort(i)),
                    &mut chosen,
                );
            }
            divider(ui);
            for (rev, title) in [(false, "Ascending"), (true, "Descending")] {
                command(
                    ui,
                    "\u{e8cb}",
                    title,
                    check(rev == t.reverse),
                    Here(F::Descending(rev)),
                    &mut chosen,
                )
            }
        }
        Page::More => {
            command(
                ui,
                "\u{e8a7}",
                "Open in new tab",
                "",
                Here(F::Tab),
                &mut chosen,
            );
            command(
                ui,
                "\u{e89f}",
                "Open in split pane",
                "",
                Here(F::Split),
                &mut chosen,
            );
            command(
                ui,
                "\u{e721}",
                "Search in this folder",
                "",
                Here(F::Search),
                &mut chosen,
            );
            divider(ui);
            command(
                ui,
                "\u{e946}",
                "Windows Properties…",
                "",
                Here(F::Windows),
                &mut chosen,
            );
        }
    }
    chosen
}
impl App {
    pub(crate) fn background_menu(&mut self, pos: Pos2) {
        let tab = self.panes[self.active];
        let t = &mut self.tabs[tab];
        if t.home() || t.unavailable || t.pending.is_some() {
            return;
        }
        t.selected.clear();
        t.anchor = None;
        self.context = Some(Menu {
            pos,
            tab,
            revision: t.revision,
            paths: vec![],
            page: Some(Page::Root),
        });
    }
    pub(crate) fn folder_undo(&self) -> Option<u64> {
        if self.busy || self.transferring() {
            return None;
        }
        let at = &self.tabs[self.panes[self.active]].at;
        self.jobs
            .iter()
            .filter(|j| {
                !j.undone
                    && !j.interrupted
                    && j.dest == *at
                    && j.report.as_ref().is_some_and(|r| {
                        !r.committed.is_empty() && r.errors.is_empty() && !r.cancelled
                    })
            })
            .map(|j| j.id)
            .max()
    }
    pub(crate) fn folder_properties(&mut self, path: PathBuf) {
        if path.parent().is_none() {
            self.drive_properties(path);
            return;
        }
        self.details = Some(Details {
            inspector: inspector::Inspector::location(&path, self.demo),
            paths: vec![path],
            folders: 1,
            total: 0,
            kind: "Folder".into(),
            modified: String::new(),
        });
    }
    pub(crate) fn folder_terminal(&self, path: PathBuf, ctx: &Context) {
        send(self.tx.clone(), ctx.clone(), move || {
            Msg::Shell(terminal(&path))
        })
    }
    pub(crate) fn folder_action(&mut self, op: FolderOp, ctx: &Context) {
        use FolderOp as F;
        let t = &mut self.tabs[self.panes[self.active]];
        let path = t.at.clone();
        match op {
            F::Page(_) => {}
            F::Layout(i) => {
                let size = t.tile_size;
                self.select_layout(i, size)
            }
            F::Sort(i) => {
                t.sort = i;
                t.order()
            }
            F::Descending(rev) => {
                t.reverse = rev;
                t.order()
            }
            F::Properties => self.folder_properties(path),
            F::Tab | F::Split => {
                let i = self.tabs.len();
                self.tabs.push(Tab::new(path));
                if matches!(op, F::Split) {
                    if self.panes.len() == 1 {
                        self.panes.push(i)
                    }
                    self.active = 1 - self.active;
                }
                self.show_tab(i, ctx)
            }
            _ if self.demo => {}
            F::Search => self.search_folder(&path),
            F::CopyPath => {
                ctx.copy_text(path.display().to_string());
                self.cut = None;
                self.notice = "Folder path copied.".into()
            }
            F::Pin => self.pin_folder(&path),
            F::Windows => self.shell_item(path, true, ctx),
            F::Explorer => send(self.tx.clone(), ctx.clone(), move || {
                Msg::Shell(shell::open(&path))
            }),
            F::Terminal => self.folder_terminal(path, ctx),
        }
    }
}
fn terminal(path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = [0u16; 512];
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() {
        return Err("Windows system directory unavailable.".into());
    }
    let exe = PathBuf::from(String::from_utf16_lossy(&buf[..n]))
        .join(r"WindowsPowerShell\v1.0\powershell.exe");
    // The path is never interpreted as a shell command.
    std::process::Command::new(exe)
        .arg("-NoProfile")
        .current_dir(path)
        .creation_flags(0x10)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}
