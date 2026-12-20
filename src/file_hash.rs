// SPDX-License-Identifier: MPL-2.0
//! Stream hashes off the UI thread, with no external utility or shell commands.
use super::*;
use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};

fn digest(path: &Path, cancel: &AtomicBool) -> io::Result<String> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new().read(true).share_mode(1).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Select a regular file."));
    }
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
struct Task {
    path: PathBuf,
    cancelled: Arc<AtomicBool>,
    rx: Receiver<io::Result<String>>,
    result: Option<io::Result<String>>,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}
impl Task {
    fn new(path: PathBuf, ctx: &Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let task = Self {
            path: path.clone(),
            cancelled: cancelled.clone(),
            rx,
            result: None,
        };
        let wake = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(digest(&path, &cancelled));
            wake.request_repaint();
        });
        task
    }
    fn show(&mut self, ui: &mut egui::Ui) -> Option<&str> {
        ui.strong(label(&self.path))
            .on_hover_text(self.path.display().to_string());
        if self.result.is_none() {
            match self.rx.try_recv() {
                Ok(result) => self.result = Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.result = Some(Err(io::Error::other("Hash calculation stopped.")))
                }
                Err(_) => {
                    crate::progress::busy(ui);
                    return None;
                }
            }
        }
        match self.result.as_ref()? {
            Ok(value) => {
                ui.add(
                    egui::Label::new(egui::RichText::new(value).monospace())
                        .wrap()
                        .selectable(true),
                );
                if ui.button("Copy SHA-256").clicked() {
                    ui.ctx().copy_text(value.clone());
                }
                Some(value)
            }
            Err(e) => {
                ui.colored_label(egui::Color32::LIGHT_RED, e.to_string());
                None
            }
        }
    }
}

pub(crate) struct Panel {
    first: Task,
    other: Option<Task>,
    compare: bool,
    expected: String,
    picker: Option<picker::Picker>,
}
impl Panel {
    pub(crate) fn new(file: PathBuf, compare: bool, ctx: &Context) -> Self {
        Self {
            first: Task::new(file, ctx),
            other: None,
            compare,
            expected: String::new(),
            picker: None,
        }
    }
}
impl App {
    pub(crate) fn hash_ui(&mut self, ctx: &Context) {
        let Some(mut panel) = self.hash_panel.take() else {
            return;
        };
        if panel.picker.is_some() {
            if let Some(path) = picker::Picker::show(
                &mut panel.picker,
                ctx,
                &self.tabs[self.panes[self.active]].at,
                &self.favorites.pins,
                &self.drives,
            ) {
                panel.other = Some(Task::new(path, ctx));
            }
            self.hash_panel = Some(panel);
            return;
        }
        let mut close = false;
        let modal = egui::Modal::new("file-hash".into())
            .frame(
                egui::Frame::popup(&ctx.style())
                    .fill(view::horizon::chrome(252))
                    .corner_radius(14)
                    .inner_margin(18),
            )
            .show(ctx, |ui| {
                ui.set_width(520.);
                ui.spacing_mut().item_spacing.y = 8.;
                ui.heading(if panel.compare {
                    "Compare file hash"
                } else {
                    "File hash"
                });
                ui.weak("SHA-256");
                let path = panel.first.path.clone();
                let first = panel.first.show(ui);
                ui.separator();
                if panel.compare {
                    ui.horizontal(|ui| {
                        if ui.button("Choose another file…").clicked() {
                            panel.picker =
                                Some(picker::Picker::new(picker::Mode::Compare, path.parent()));
                        }
                        if panel.other.is_some() && ui.button("Use pasted hash").clicked() {
                            panel.other = None;
                        }
                    });
                    let expected = if let Some(other) = panel.other.as_mut() {
                        other.show(ui)
                    } else {
                        ui.add(
                            egui::TextEdit::singleline(&mut panel.expected)
                                .desired_width(f32::INFINITY)
                                .hint_text("Paste a SHA-256 hash"),
                        );
                        let text = panel.expected.trim();
                        if text.is_empty() {
                            None
                        } else if text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
                            Some(text)
                        } else {
                            ui.weak("Enter 64 hexadecimal characters.");
                            None
                        }
                    };
                    if let (Some(a), Some(b)) = (first, expected) {
                        if a.eq_ignore_ascii_case(b) {
                            ui.colored_label(view::accent(), "Hashes match");
                        } else {
                            ui.colored_label(egui::Color32::LIGHT_RED, "Hashes differ");
                        }
                    }
                } else if ui.button("Compare…").clicked() {
                    panel.compare = true;
                }
                ui.separator();
                close = ui.button("Close").clicked();
            });
        if !close && !modal.should_close() {
            self.hash_panel = Some(panel);
        }
    }
}
#[test]
fn sha256_known_answer_and_cancel() {
    let path = std::env::temp_dir().join(format!("roam-hash-{}.txt", std::process::id()));
    use std::io::Write;
    fs::File::create_new(&path)
        .unwrap()
        .write_all(b"abc")
        .unwrap();
    let value = digest(&path, &AtomicBool::new(false)).unwrap();
    let cancelled = digest(&path, &AtomicBool::new(true));
    fs::remove_file(path).unwrap();
    assert_eq!(
        value,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(cancelled.unwrap_err().kind(), io::ErrorKind::Interrupted);
}
