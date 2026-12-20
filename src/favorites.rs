// SPDX-License-Identifier: MPL-2.0
//! Home and sidebar share a committed list. Editing uses a draft so Cancel is lossless.
use super::*;
use std::io::{self, Write};

const LIMIT: usize = 128;
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pin {
    pub title: String,
    pub path: PathBuf,
    pub icon: usize,
    pub lower: bool,
    alias: Option<String>,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum Saved {
    Path(PathBuf),
    Custom {
        path: PathBuf,
        alias: Option<String>,
        lower: bool,
    },
}

pub(super) struct Favorites {
    pub visible: bool,
    pub pins: Vec<Pin>,
    defaults: Vec<Pin>,
    draft: Vec<Pin>,
    file: Option<PathBuf>,
    original: Option<Vec<u8>>,
    error: String,
}

fn same(a: &Path, b: &Path) -> bool {
    a == b
        || a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    if !path.is_absolute() {
        return Err(io::Error::other("LOCALAPPDATA is unavailable."));
    }
    match fs::File::open(path) {
        Ok(mut f) => {
            use std::io::Read;
            if f.metadata()?.len() > 8 * 1024 * 1024 {
                return Err(io::Error::other("Favorites file exceeds 8 MB"));
            }
            let mut data = Vec::new();
            f.read_to_end(&mut data)?;
            Ok(Some(data))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

impl Pin {
    fn rename(&mut self, title: &str) -> io::Result<()> {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 80 || title.chars().any(char::is_control) {
            return Err(io::Error::other("Use a label of 1 to 80 characters."));
        }
        self.alias = Some(title.into());
        self.title = title.into();
        Ok(())
    }
}
pub(super) enum Edit<'a> {
    Remove,
    Move,
    Rename(&'a str),
}
impl Favorites {
    pub(super) fn edit(&mut self, path: &Path, change: Edit<'_>) -> io::Result<()> {
        self.draft.clone_from(&self.pins);
        let i = self
            .draft
            .iter()
            .position(|p| same(&p.path, path))
            .ok_or_else(|| io::Error::other("Favorite no longer available."))?;
        match change {
            Edit::Remove => {
                self.draft.remove(i);
            }
            Edit::Move => {
                let mut p = self.draft.remove(i);
                p.lower = !p.lower;
                self.draft.push(p);
            }
            Edit::Rename(name) => self.draft[i].rename(name)?,
        }
        self.save()
    }
    pub fn new(demo: bool) -> Self {
        let defaults: Vec<_> = shell::favorites()
            .into_iter()
            .map(|(name, path)| Pin {
                title: name.into(),
                lower: false,
                alias: None,
                path: if demo
                    && cfg!(feature = "capture")
                    && std::env::args().any(|a| a == "--capture")
                {
                    PathBuf::from(r"C:\Studio").join(name)
                } else {
                    path
                },
                icon: match name {
                    "Desktop" => 0,
                    "Downloads" => 1,
                    "Documents" => 2,
                    "Pictures" => 3,
                    "Music" => 4,
                    "Videos" => 5,
                    "Profile" => 6,
                    _ => 7,
                },
            })
            .collect();
        let mut fav = Self {
            visible: false,
            pins: defaults.clone(),
            defaults,
            draft: Vec::new(),
            file: (!demo).then(|| state().with_file_name("favorites.json")),
            original: None,
            error: String::new(),
        };
        if let Err(e) = fav.load() {
            fav.error = format!("Could not load favorites. {e}");
        }
        fav
    }
    fn pin(&self, path: &Path) -> Pin {
        self.defaults
            .iter()
            .find(|p| same(&p.path, path))
            .cloned()
            .unwrap_or_else(|| Pin {
                title: label(path),
                lower: false,
                alias: None,
                path: path.into(),
                icon: 7,
            })
    }
    fn load(&mut self) -> io::Result<()> {
        if let Some(file) = &self.file {
            let raw = read(file)?;
            let pins = if let Some(data) = &raw {
                let paths: Vec<Saved> = serde_json::from_slice(data)?;
                if paths.len() > LIMIT {
                    return Err(io::Error::other("Invalid saved folder list"));
                }
                paths
                    .into_iter()
                    .map(|entry| {
                        let (path, alias, lower) = match entry {
                            Saved::Path(p) => (p, None, false),
                            Saved::Custom { path, alias, lower } => (path, alias, lower),
                        };
                        if !path.is_absolute() {
                            return Err(io::Error::other("Invalid saved folder"));
                        }
                        let mut pin = self.pin(&path);
                        pin.lower = lower;
                        if let Some(title) = alias {
                            pin.rename(&title)?;
                        }
                        Ok(pin)
                    })
                    .collect::<io::Result<Vec<_>>>()?
            } else {
                self.defaults.clone()
            };
            self.pins = pins;
            self.original = raw;
        }
        Ok(())
    }
    fn add(&mut self, path: &Path) {
        if path.is_absolute()
            && self.draft.len() < LIMIT
            && !self.draft.iter().any(|p| same(&p.path, path))
        {
            self.draft.push(self.pin(path));
        }
    }
    fn save(&mut self) -> io::Result<()> {
        if let Some(path) = &self.file {
            let data = serde_json::to_vec_pretty(
                &self
                    .draft
                    .iter()
                    .map(|p| {
                        if p.alias.is_some() || p.lower {
                            Saved::Custom {
                                path: p.path.clone(),
                                alias: p.alias.clone(),
                                lower: p.lower,
                            }
                        } else {
                            Saved::Path(p.path.clone())
                        }
                    })
                    .collect::<Vec<_>>(),
            )?;
            if data.len() > 8 * 1024 * 1024 {
                return Err(io::Error::other("Favorites file exceeds 8 MB"));
            }
            if !path.is_absolute() {
                return Err(io::Error::other("LOCALAPPDATA is unavailable."));
            }
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let lock = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(path.with_extension("lock"))?;
            lock.try_lock().map_err(|_| {
                io::Error::other("Favorites are being saved by another window. Try again.")
            })?;
            if read(path)? != self.original {
                return Err(io::Error::other(
                    "Favorites changed on disk. Cancel and reopen to reload.",
                ));
            }
            let temp = path.with_extension(format!("{}.tmp", std::process::id()));
            let mut file = fs::File::create_new(&temp)?;
            let result = file.write_all(&data).and_then(|_| file.sync_all());
            drop(file);
            if let Err(e) = result.and_then(|_| fs::rename(&temp, path)) {
                let _ = fs::remove_file(temp);
                return Err(e);
            }
            self.original = Some(data);
        }
        self.pins.clone_from(&self.draft);
        Ok(())
    }
}

impl App {
    pub(super) fn pin_folder(&mut self, path: &Path) {
        self.open_favorites();
        if self.favorites.error.is_empty() {
            if self.favorites.pins.iter().any(|pin| same(&pin.path, path)) {
                self.favorites.visible = false;
                self.notice = "This folder is already in Favorites.".into();
            } else if self.favorites.pins.len() >= LIMIT {
                self.favorites.error = "Unpin a folder and save before adding another.".into();
            } else {
                self.favorites.add(path);
            }
        }
    }
    pub(super) fn open_favorites(&mut self) {
        let favorites = &mut self.favorites;
        favorites.error = match favorites.load() {
            Ok(()) => String::new(),
            Err(e) => format!("Could not reload favorites. {e}"),
        };
        favorites.draft.clone_from(&favorites.pins);
        favorites.visible = true;
    }

    pub(super) fn favorites_ui(&mut self, ctx: &Context) {
        let f = &mut self.favorites;
        if !f.visible {
            return;
        }
        let current = &self.tabs[self.panes[self.active]];
        let mut cancel = false;
        let mut save = false;
        egui::Modal::new(egui::Id::new("favorites_editor")).show(ctx, |ui| {
            ui.set_width(460.);
            ui.heading("Manage favorites");
            ui.label("Changes apply to Home and the sidebar. Unpinning keeps the folder on disk.");
            let pinned = f.draft.iter().any(|p| same(&p.path, &current.at));
            let available =
                !current.home() && current.pending.is_none() && !pinned && f.draft.len() < LIMIT;
            ui.horizontal(|ui| {
                let title = if pinned {
                    "Already pinned"
                } else {
                    "Pin current folder"
                };
                if ui
                    .add_enabled(available, egui::Button::new(title))
                    .clicked()
                {
                    f.add(&current.at);
                }
                let text = if current.home() {
                    "Open a folder first".into()
                } else if f.draft.len() >= LIMIT {
                    "Limit reached".into()
                } else {
                    current.at.display().to_string()
                };
                ui.add(egui::Label::new(text).truncate())
                    .on_hover_text(current.at.display().to_string());
            });
            ui.separator();
            let mut edit = None;
            egui::ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() - 300.).clamp(110., 410.))
                .show(ui, |ui| {
                    for (idx, pin) in f.draft.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.set_width(272.);
                                ui.add(
                                    egui::Label::new(egui::RichText::new(&pin.title).strong())
                                        .truncate(),
                                );
                                let path = pin.path.display().to_string();
                                ui.add(
                                    egui::Label::new(egui::RichText::new(&path).small().weak())
                                        .truncate(),
                                )
                                .on_hover_text(path);
                            });
                            if ui
                                .add_enabled(idx > 0, egui::Button::new("↑"))
                                .on_hover_text("Move up")
                                .clicked()
                            {
                                edit = Some((idx, Some(idx - 1)));
                            }
                            if ui
                                .add_enabled(idx + 1 < f.draft.len(), egui::Button::new("↓"))
                                .on_hover_text("Move down")
                                .clicked()
                            {
                                edit = Some((idx, Some(idx + 1)));
                            }
                            if ui.button("Unpin").clicked() {
                                edit = Some((idx, None));
                            }
                        });
                    }
                    if f.draft.is_empty() {
                        ui.label("No favorites pinned.");
                    }
                });
            if let Some((from, to)) = edit {
                if let Some(to) = to {
                    f.draft.swap(from, to)
                } else {
                    f.draft.remove(from);
                }
            }
            if !f.error.is_empty() {
                ui.colored_label(egui::Color32::LIGHT_RED, &f.error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Reset to defaults").clicked() {
                    f.draft.clone_from(&f.defaults);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    save = ui
                        .add_enabled(f.draft != f.pins, egui::Button::new("Save"))
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        });
        if cancel || ctx.input(|i| i.key_pressed(Key::Escape)) {
            f.visible = false;
        } else if save {
            match f.save() {
                Ok(()) => {
                    self.notice = "Favorites saved".into();
                    f.visible = false;
                }
                Err(e) => f.error = format!("Could not save favorites. {e}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let id = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "Orbit-favorites-{}-{id}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn prefs(&self) -> Favorites {
            let mut favorites = Favorites::new(true);
            favorites.file = Some(self.0.join("favorites.json"));
            favorites
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn pin_reorder_and_unpin_survive_reload() {
        let world = Scratch::new();
        let mut f = world.prefs();
        let one = world.0.join("Project");
        let two = world.0.join("音楽");
        fs::create_dir(&one).unwrap();
        f.add(&one);
        f.add(&world.0.join("PROJECT"));
        f.add(Path::new(HOME));
        f.add(&two);
        assert_eq!(f.draft.len(), 2);
        f.draft.swap(0, 1);
        f.save().unwrap();
        let mut next = world.prefs();
        next.load().unwrap();
        assert_eq!(next.pins[0].title, "音楽");
        assert_eq!(next.pins[1].path, one);
        next.draft = vec![next.pins[0].clone()];
        next.save().unwrap();
        f.load().unwrap();
        assert_eq!(f.pins.len(), 1);
        assert_eq!(f.pins[0].path, two);
        assert!(one.is_dir());
    }

    #[test]
    fn favorite_menu_preserves_folder_and_upgrades_legacy_paths() {
        let world = Scratch::new();
        let path = world.0.join("Downloads");
        fs::create_dir(&path).unwrap();
        let mut f = world.prefs();
        fs::write(
            f.file.as_ref().unwrap(),
            serde_json::to_vec(&[&path]).unwrap(),
        )
        .unwrap();
        f.load().unwrap();
        assert!(f.edit(&path, Edit::Rename("   ")).is_err());
        f.edit(&path, Edit::Rename("音楽 Files")).unwrap();
        f.edit(&path, Edit::Move).unwrap();
        let mut other = world.prefs();
        other.load().unwrap();
        assert_eq!(other.pins, f.pins);
        assert!(other.pins[0].lower);
        assert_eq!(other.pins[0].title, "音楽 Files");
        other.edit(&path, Edit::Move).unwrap();
        assert!(!other.pins[0].lower);
        assert!(f.edit(&path, Edit::Remove).is_err());
        assert!(f.pins[0].lower);
        other.edit(&path, Edit::Remove).unwrap();
        f.load().unwrap();
        assert!(f.pins.is_empty());
        assert!(path.is_dir());
    }
    #[test]
    fn invalid_or_newer_preferences_are_preserved() {
        let world = Scratch::new();
        let mut f = world.prefs();
        let file = f.file.clone().unwrap();
        fs::write(&file, b"broken").unwrap();
        assert!(f.load().is_err());
        assert!(f.save().is_err());
        assert_eq!(fs::read(&file).unwrap(), b"broken");
        fs::write(&file, b"[]").unwrap();
        f.load().unwrap();
        let mut other = world.prefs();
        other.load().unwrap();
        f.add(&world.0);
        f.save().unwrap();
        assert!(other.save().is_err());
        other.load().unwrap();
        assert_eq!(f.pins, other.pins);
    }

    #[test]
    fn escape_discards_draft_in_narrow_layout() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        for i in 0..12 {
            a.favorites
                .add(&PathBuf::from(format!(r"C:\Long favorite label {i}")));
        }
        a.favorites.save().unwrap();
        let before = a.favorites.pins.clone();
        a.open_favorites();
        a.favorites.draft.clear();
        for pressed in [false, true] {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(850., 530.),
                )),
                ..Default::default()
            };
            if pressed {
                input.events.push(Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                });
            }
            let _ = ctx.run(input, |ctx| a.draw(ctx));
            assert_ne!(a.favorites.visible, pressed);
        }
        assert_eq!(a.favorites.pins, before);
    }
}
