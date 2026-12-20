// SPDX-License-Identifier: MPL-2.0
//! Per-extension choices apply only to files opened in MonkeyRoam.
use super::*;
use egui::{Modal, RichText};

pub(crate) type Defaults = std::collections::BTreeMap<String, PathBuf>;
fn extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_lowercase()).filter(|s| !s.is_empty())
}
pub(crate) fn default_for<'a>(defaults: &'a Defaults, path: &Path) -> Option<&'a PathBuf> {
    defaults.get(&extension(path)?)
}
pub(crate) fn command(app: &Path, file: &Path) -> Result<std::process::Command, String> {
    if !file.is_absolute() || !app.is_absolute() || extension(app).as_deref() != Some("exe") {
        return Err("Choose a Windows application (.exe).".into());
    }
    let mut command = std::process::Command::new(app);
    command.arg(file);
    Ok(command)
}
pub(crate) fn launch(app: &Path, file: &Path) -> Result<(), String> {
    let mut cmd = command(app, file)?;
    if !app.is_file() {
        return Err("Application unavailable. Choose another app or reset the default.".into());
    }
    if !file.is_file() {
        return Err("The selected file is no longer available.".into());
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Unable to launch {}. {e}", label(app)))
}
pub(crate) struct Chooser {
    file: PathBuf,
    program: Option<PathBuf>,
    picker: Option<picker::Picker>,
    remember: bool,
    pub error: String,
}
impl Chooser {
    fn browse(&mut self) {
        let start = self
            .program
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_owned)
            .or_else(|| std::env::var_os("ProgramFiles").map(PathBuf::from));
        self.picker = Some(picker::Picker::new(
            picker::Mode::Application,
            start.as_deref(),
        ));
    }
}
impl App {
    pub(crate) fn choose_app(&mut self, file: PathBuf) {
        let program = default_for(&self.file_apps, &file).cloned();
        let mut chooser = Chooser {
            file,
            program,
            picker: None,
            remember: false,
            error: String::new(),
        };
        if chooser.program.is_none() {
            chooser.browse();
        }
        self.chooser = Some(chooser);
    }
    pub(crate) fn chooser_ui(&mut self, ctx: &Context) {
        let Some(mut c) = self.chooser.take() else {
            return;
        };
        if c.picker.is_some() {
            if let Some(path) = picker::Picker::show(
                &mut c.picker,
                ctx,
                &self.tabs[self.panes[self.active]].at,
                &self.favorites.pins,
                &self.drives,
            ) {
                c.program = Some(path);
                c.error.clear();
            }
            if c.program.is_some() || c.picker.is_some() {
                self.chooser = Some(c);
            }
            return;
        }
        let Some(program) = c.program.clone() else {
            return;
        };
        let ext = extension(&c.file);
        let mut close = false;
        let mut open = false;
        let mut reset = false;
        let modal = Modal::new("application-choice".into())
            .frame(
                egui::Frame::popup(&ctx.style())
                    .fill(view::horizon::chrome(252))
                    .corner_radius(14)
                    .inner_margin(18),
            )
            .show(ctx, |ui| {
                ui.set_width(440.);
                ui.spacing_mut().item_spacing.y = 9.;
                ui.heading("Open with");
                ui.label(RichText::new(label(&c.file)).strong())
                    .on_hover_text(c.file.display().to_string());
                ui.separator();
                ui.horizontal(|ui| {
                    ui.strong(label(&program));
                    if ui.button("Browse…").clicked() {
                        c.browse();
                    }
                });
                ui.weak(program.display().to_string());
                if let Some(ext) = &ext {
                    ui.add_enabled_ui(self.store.is_some(), |ui| {
                        ui.checkbox(
                            &mut c.remember,
                            format!("Always use this app for .{ext} files in MonkeyRoam"),
                        );
                        if self.file_apps.contains_key(ext)
                            && ui.button("Reset to Windows default").clicked()
                        {
                            reset = true;
                        }
                    });
                    if self.store.is_none() {
                        ui.weak("Open the primary window to save a default.");
                    }
                    if ui.link("Manage Windows defaults").clicked() && !self.demo {
                        if let Err(e) = shell::open(Path::new("ms-settings:defaultapps")) {
                            c.error = e;
                        }
                    }
                }
                if !c.error.is_empty() {
                    ui.colored_label(egui::Color32::LIGHT_RED, &c.error);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    close = ui.button("Cancel").clicked();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        open = ui
                            .button(
                                RichText::new(if c.remember { "Save and open" } else { "Open" })
                                    .color(view::accent())
                                    .strong(),
                            )
                            .clicked();
                    });
                });
            });
        if modal.should_close() || close {
            return;
        }
        if reset {
            if let Some(key) = ext {
                self.file_apps.remove(&key);
                self.save_prefs();
            }
            return;
        }
        if open && !self.demo {
            match launch(&program, &c.file) {
                Ok(()) => {
                    if let Some(key) = ext.filter(|_| c.remember) {
                        self.file_apps.insert(key, program);
                        self.save_prefs();
                    }
                    return;
                }
                Err(e) => c.error = e,
            }
        }
        self.chooser = Some(c);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chosen_app_receives_one_literal_file() {
        let path = Path::new(r"C:\My files\B & P (1).DOCX");
        let exe = Path::new(r"C:\Tools & Apps\Writer.EXE");
        let cmd = command(exe, path).unwrap();
        assert_eq!(cmd.get_program(), exe.as_os_str());
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), [path.as_os_str()]);
        assert!(command(Path::new("writer.exe"), path).is_err());
        assert!(command(Path::new(r"C:\Tools\test.cmd"), path).is_err());
        let mut defaults = Defaults::new();
        defaults.insert(extension(path).unwrap(), exe.into());
        let defaults: Defaults =
            serde_json::from_slice(&serde_json::to_vec(&defaults).unwrap()).unwrap();
        assert_eq!(
            default_for(&defaults, Path::new("other.docx")).unwrap(),
            exe
        );
        assert!(default_for(&defaults, Path::new("other.pdf")).is_none());
    }
}
