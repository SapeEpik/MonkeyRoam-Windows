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
    order: &[i8; 10],
) -> Option<Action> {
    use Action::Here;
    use FolderOp as F;
    ui.spacing_mut().item_spacing = vec2(0., 0.);
    ui.set_width(if page == Page::Root { 356. } else { 300. });
    let mut chosen = None;
    let check = |on| if on { "✓" } else { "" };
    match page {
        Page::Root => {
            let ids: Vec<_> = crate::personalization::customize::visible(order).collect();
            let tools: Vec<_> = ids
                .iter()
                .filter_map(|&id| match id {
                    2 => Some((
                        "paste",
                        "Paste",
                        "Paste · Ctrl+V",
                        !locked && shell::has_files(),
                        Action::Paste,
                    )),
                    6 => Some(("refresh", "Refresh", "Refresh · F5", true, Action::Refresh)),
                    7 => Some(("link", "Copy path", "Copy path", true, Here(F::CopyPath))),
                    _ => None,
                })
                .collect();
            let actions: Vec<_> = tools.iter().map(|&(g, n, f, e, _)| (g, n, f, e)).collect();
            if let Some(i) = floating::strip(ui, 356., &actions) {
                chosen = Some(tools[i].4.clone())
            }
            floating::frame(ui.ctx()).show(ui, |ui| {
                ui.set_width(338.);
                floating::header(
                    ui,
                    "folder",
                    &t.at.display().to_string(),
                    &format!("{} items", t.visible.len()),
                );
                for id in ids {
                    match id {
                        1 => {
                            command(
                                ui,
                                "\u{e710}",
                                "New",
                                "❯",
                                Here(F::Page(Page::New)),
                                &mut chosen,
                            );
                        }
                        3 => {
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
                        }
                        4 => {
                            command(ui, "", "View", "❯", Here(F::Page(Page::View)), &mut chosen);
                        }
                        5 => {
                            command(
                                ui,
                                "\u{e8cb}",
                                "Sort by",
                                "❯",
                                Here(F::Page(Page::Sort)),
                                &mut chosen,
                            );
                        }
                        8 => {
                            command(
                                ui,
                                "\u{e8da}",
                                "Open in Windows File Explorer",
                                "",
                                Here(F::Explorer),
                                &mut chosen,
                            );
                        }
                        9 => {
                            command(
                                ui,
                                "\u{e756}",
                                "Open in Terminal",
                                "",
                                Here(F::Terminal),
                                &mut chosen,
                            );
                        }
                        10 => {
                            command(
                                ui,
                                "\u{e718}",
                                "Add to favorites(Q)",
                                "",
                                Here(F::Pin),
                                &mut chosen,
                            );
                        }
                        _ => {}
                    }
                }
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
            });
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
            for (kind, title) in TerminalKind::CHOICES {
                command(
                    ui,
                    "\u{e756}",
                    title,
                    "",
                    Action::LaunchTerminal(kind, t.at.clone()),
                    &mut chosen,
                );
            }
            divider(ui);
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
            more: None,
            apps: None,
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
            Msg::Shell(TerminalKind::PowerShell.launch(&path))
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
pub(crate) fn system_dir() -> Result<PathBuf, String> {
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = [0u16; 512];
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() {
        return Err("Windows system directory unavailable.".into());
    }
    Ok(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

fn cmd_in(path: &Path) -> Result<std::process::Command, String> {
    use std::path::{Component, Prefix};
    let system = system_dir()?;
    let mut cmd = std::process::Command::new(system.join("cmd.exe"));
    cmd.args(["/d", "/v:off"]);
    match path.components().next() {
        Some(Component::Prefix(prefix)) if path.is_absolute() => match prefix.kind() {
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) => {
                cmd.current_dir(path);
            }
            Prefix::UNC(..) | Prefix::VerbatimUNC(..) => {
                // cmd cannot start in a UNC directory. pushd maps the share
                // for this session. Keep all path text out of the command.
                use std::os::windows::process::CommandExt;
                let path = path
                    .to_str()
                    .filter(|s| !s.contains(['"', '\r', '\n', '\0']))
                    .ok_or("Unsupported network path.")?;
                let share = path
                    .strip_prefix(r"\\?\UNC\")
                    .map(|s| format!(r"\\{s}"))
                    .unwrap_or_else(|| path.to_owned());
                cmd.current_dir(system)
                    .env("MONKEYROAM_SHARE", share)
                    .raw_arg(r#"/e:on /k pushd "%MONKEYROAM_SHARE%""#);
            }
            _ => return Err("Unsupported command prompt location.".into()),
        },
        _ => return Err("Open a folder first.".into()),
    }
    Ok(cmd)
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum TerminalKind {
    Cmd,
    PowerShell,
    WindowsTerminal,
}

impl TerminalKind {
    pub(crate) const CHOICES: [(Self, &'static str); 3] = [
        (Self::Cmd, "Command Prompt"),
        (Self::PowerShell, "PowerShell"),
        (Self::WindowsTerminal, "Windows Terminal"),
    ];
    pub(crate) fn shortcut(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "cmd" => Some(Self::Cmd),
            "powershell" => Some(Self::PowerShell),
            "wt" => Some(Self::WindowsTerminal),
            _ => None,
        }
    }
    fn prepare(self, path: &Path) -> Result<std::process::Command, String> {
        if !path.is_absolute() {
            return Err("Open a folder first.".into());
        }
        match self {
            Self::Cmd => cmd_in(path),
            Self::PowerShell => {
                let mut cmd = std::process::Command::new(
                    system_dir()?.join(r"WindowsPowerShell\v1.0\powershell.exe"),
                );
                cmd.arg("-NoProfile").current_dir(path);
                Ok(cmd)
            }
            Self::WindowsTerminal => {
                // Resolve the per-user app execution alias outside the browsed folder.
                let local = std::env::var_os("LOCALAPPDATA")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .ok_or("Windows app aliases unavailable.")?;
                let mut cmd =
                    std::process::Command::new(local.join(r"Microsoft\WindowsApps\wt.exe"));
                cmd.arg("-d").arg(path);
                Ok(cmd)
            }
        }
    }
    pub(crate) fn launch(self, path: &Path) -> Result<(), String> {
        use std::os::windows::process::CommandExt;
        if !path.is_dir() {
            return Err("This folder is unavailable.".into());
        }
        let mut cmd = self.prepare(path)?;
        if self != Self::WindowsTerminal {
            cmd.creation_flags(0x10);
        }
        cmd.spawn().map(|_| ()).map_err(|e| {
            if self == Self::WindowsTerminal {
                format!(
                    "Could not open Windows Terminal. Check the wt.exe app execution alias. {e}"
                )
            } else {
                e.to_string()
            }
        })
    }
}
#[test]
fn terminal_shortcuts_keep_paths_separate() {
    use TerminalKind::*;
    let path = Path::new(r"C:\test & music\日本語");
    assert_eq!(TerminalKind::shortcut(" PowerShell "), Some(PowerShell));
    assert_eq!(TerminalKind::shortcut("WT"), Some(WindowsTerminal));
    for text in [
        "cmd /c echo",
        "wt -d elsewhere",
        r"C:\powershell",
        "powershell -file",
    ] {
        assert_eq!(TerminalKind::shortcut(text), None);
    }
    assert_eq!(
        PowerShell.prepare(path).unwrap().get_current_dir(),
        Some(path)
    );
    let wt = WindowsTerminal.prepare(path).unwrap();
    assert!(wt
        .get_program()
        .to_string_lossy()
        .ends_with(r"WindowsApps\wt.exe"));
    assert_eq!(
        wt.get_args().collect::<Vec<_>>(),
        [std::ffi::OsStr::new("-d"), path.as_os_str()]
    );
}

#[test]
fn command_prompt_uses_literal_directory() {
    use std::os::windows::process::CommandExt;
    let dir = std::env::temp_dir().join(format!("MonkeyRoam & 100% ! {}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let output = cmd_in(&dir)
        .unwrap()
        .creation_flags(0x08000000)
        .args(["/u", "/c", "cd"])
        .output()
        .unwrap();
    std::fs::remove_dir(&dir).unwrap();
    let cwd = String::from_utf16_lossy(
        &output
            .stdout
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>(),
    );
    assert_eq!(Path::new(cwd.trim()), dir);
    assert!(cmd_in(Path::new("cmd")).is_err());
}
