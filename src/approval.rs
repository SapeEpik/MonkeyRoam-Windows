// SPDX-License-Identifier: MPL-2.0
//! Confirm a single protected destination before the Windows approval step.
use super::*;
use std::io;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Decision {
    Continue,
    Skip,
}
pub(crate) struct Request {
    target: PathBuf,
    transfer: bool,
    reply: Sender<Decision>,
}
pub(crate) fn ask(tx: Option<&Sender<Msg>>, target: &Path, transfer: bool) -> io::Result<Decision> {
    let cancelled = || {
        io::Error::new(
            io::ErrorKind::Interrupted,
            "Administrator request cancelled.",
        )
    };
    let (reply, rx) = mpsc::channel();
    tx.ok_or_else(cancelled)?
        .send(Msg::Approval(Request {
            target: target.to_owned(),
            transfer,
            reply,
        }))
        .map_err(|_| cancelled())?;
    rx.recv().map_err(|_| cancelled())
}

impl Request {
    #[cfg(feature = "capture")]
    pub(crate) fn sample() -> Self {
        Self {
            target: PathBuf::from(r"C:\Project notes.txt"),
            transfer: true,
            reply: mpsc::channel().0,
        }
    }
    pub(crate) fn show(&self, ctx: &Context, drives: &[shell::Drive]) -> bool {
        use egui::{vec2, RichText};
        let path = self.target.to_string_lossy();
        let display = path.strip_prefix(r"\\?\").unwrap_or(&path);
        let mut answer = None;
        let mut cancel = false;
        let accent = view::accent();
        let frame = egui::Frame::popup(&ctx.style())
            .fill(view::horizon::chrome(252))
            .stroke((1., accent.gamma_multiply(0.55)))
            .corner_radius(16)
            .inner_margin(20);
        let modal = egui::Modal::new(egui::Id::new("protected-destination"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(420.);
                ui.spacing_mut().item_spacing.y = 10.;
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(32., 32.), egui::Sense::hover());
                    ui.painter()
                        .circle_filled(r.center(), 16., accent.gamma_multiply(0.16));
                    view::symbol(ui, r.center(), "\u{ea18}", 19., accent);
                    ui.heading("Administrator permission needed");
                });
                ui.label("Windows requires permission to place this file here.");
                egui::Frame::new()
                    .fill(accent.gamma_multiply(0.09))
                    .corner_radius(10)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_min_width(396.);
                        ui.add(egui::Label::new(RichText::new(display).strong()).wrap());
                        if let Some((drive, _, Some((free, total)), name)) = drives
                            .iter()
                            .find(|(root, ..)| Path::new(display).parent() == Some(root.as_path()))
                        {
                            ui.weak(format!(
                                "{name} ({})  ·  {} free of {}",
                                drive.display(),
                                bytes(*free),
                                bytes(*total)
                            ));
                        }
                    });
                ui.weak("Continue to request approval from Windows for this file.");
                ui.horizontal(|ui| {
                    ui.spacing_mut().interact_size.y = 32.;
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button(RichText::new("Continue").color(accent).strong())
                            .clicked()
                        {
                            answer = Some(Decision::Continue);
                        }
                        if self.transfer && ui.button("Skip").clicked() {
                            answer = Some(Decision::Skip);
                        }
                    });
                });
            });
        if cancel || modal.should_close() {
            return true;
        }
        if let Some(answer) = answer {
            let _ = self.reply.send(answer);
            return true;
        }
        false
    }
}
#[test]
fn closing_request_denies_permission() {
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::spawn(move || ask(Some(&tx), Path::new(r"C:\review.txt"), true));
    let Msg::Approval(request) = rx.recv().unwrap() else {
        panic!()
    };
    assert_eq!(request.target, Path::new(r"C:\review.txt"));
    drop(request);
    assert_eq!(
        worker.join().unwrap().unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
}
