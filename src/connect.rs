// SPDX-License-Identifier: MPL-2.0
//! SMB credentials stay with Windows. Remote protocols use the session panel.
use super::valid_unc;
use eframe::egui::{self, Color32 as C, Context, RichText};
use std::path::Path;
use std::sync::mpsc;

use crate::remote::Protocol;
#[derive(Default)]
pub(super) struct Connect {
    pub(super) protocol: Protocol,
    pub(super) visible: bool,
    focus: bool,
    drive: Option<char>,
    prompt: bool,
    pub(super) native_dialog: bool,
    pending: Option<mpsc::Receiver<Result<(), String>>>,
}
pub(super) enum Next {
    Close,
    Manage,
    Connect(bool),
    Save,
}

fn primary(ui: &mut egui::Ui, text: &str, accent: C, width: f32, height: f32) -> bool {
    ui.add_sized(
        [width, height],
        egui::Button::new(RichText::new(text).size(15.).color(
            if (299 * u32::from(accent.r())
                + 587 * u32::from(accent.g())
                + 114 * u32::from(accent.b()))
                > 135000
            {
                C::BLACK
            } else {
                C::WHITE
            },
        ))
        .fill(accent)
        .corner_radius(8.),
    )
    .clicked()
}

impl Connect {
    pub(super) fn show_new(&mut self) {
        *self = Self {
            visible: true,
            focus: true,
            ..Default::default()
        };
    }
    pub(super) fn render(
        &mut self,
        ctx: &Context,
        network: &mut super::Network,
        drives: &[crate::shell::Drive],
        _graphite: bool,
    ) -> Option<Next> {
        use crate::view::{accent, horizon::chrome, ink, muted, symbol};
        let accent = accent();
        let dim = muted();
        let tight = ctx.screen_rect().height() < 700.;
        let spacing = if tight { 4. } else { 11. };
        let height = if tight { 30. } else { 40. };
        let mut next = None;
        let busy = self.pending.is_some();
        let frame = egui::Frame::popup(&ctx.style())
            .inner_margin(if tight { 14 } else { 24 })
            .corner_radius(22)
            .fill(chrome(241))
            .stroke((1., accent.gamma_multiply(0.36)));
        let modal=egui::Modal::new(egui::Id::new("network-locations")).frame(frame).show(ctx,|ui|{
        ui.set_width((ctx.screen_rect().width()-90.).clamp(390.,628.));
        ui.spacing_mut().item_spacing=egui::vec2(8.,spacing);
        ui.visuals_mut().selection.stroke.color=accent;
        ui.visuals_mut().widgets.active.bg_stroke.color=accent;
        ui.visuals_mut().extreme_bg_color=chrome(215);
        ui.visuals_mut().widgets.inactive.bg_stroke=egui::Stroke::new(1_f32,dim.gamma_multiply(0.35));
        ui.add_enabled_ui(!busy,|ui|{
            ui.horizontal(|ui|{
                let side=if tight{31.}else{42.};
                let (r,_)=ui.allocate_exact_size(egui::vec2(side,side),egui::Sense::hover());
                ui.painter().circle_filled(r.center(),side/2.,accent.gamma_multiply(0.16));
                symbol(ui,r.center(),"\u{e774}",side*0.52,accent);
                ui.label(RichText::new(if network.remote.connected(){"Remote files"}else{"Add network location"}).size(if tight{20.}else{23.}).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if !network.remote.busy() && !network.remote.connected() && ui.button(format!("SMB shortcuts  ({})",network.items.len())).clicked(){next=Some(Next::Manage);}
                });
            });
            egui::Frame::new().fill(chrome(227)).corner_radius(13).inner_margin(4).show(ui,|ui|{
            ui.horizontal(|ui|{
                ui.spacing_mut().item_spacing.x=4.;
                let width=((ui.available_width()-12.)/4.).floor();
                for (value,title) in [(Protocol::Shared,"Shared folder"),(Protocol::Sftp,"SFTP"),(Protocol::WebDav,"WebDAV"),(Protocol::Ftp,"FTP")]{
                    let active=value==self.protocol;
                    let text=RichText::new(title).size(15.).color(if active{ink()}else{dim});
                    let mut button=egui::Button::new(text).min_size(egui::vec2(width,height)).corner_radius(10.);
                    if active{button=button.fill(ui.visuals().selection.bg_fill).stroke((1.,accent.gamma_multiply(0.55)));}else{button=button.frame(false);}
                    if ui.add_enabled(!network.remote.busy() && !network.remote.connected(),button).clicked() && value!=self.protocol {self.protocol=value;network.remote.switch(value);network.error.clear();}
                }
            });});
            if self.protocol!=Protocol::Shared{
                if network.remote.render(ui,self.protocol){next=Some(Next::Close)}
                return;
            }
            ui.label(RichText::new("Connect a Windows share or save a shortcut for later.").size(16.).color(dim));
            ui.label("Folder");
            let path=ui.add_sized([ui.available_width(),height],egui::TextEdit::singleline(&mut network.path).hint_text(r"\\server\share").font(egui::FontId::proportional(16.)).margin(egui::Margin::symmetric(10,6)));
            if self.focus{path.request_focus();self.focus=false;}

            if path.changed(){network.error.clear();}
            ui.horizontal(|ui|{
                ui.vertical(|ui|{
                    ui.set_width(160.);
                    ui.label("Drive letter");
                    ui.spacing_mut().interact_size.y=height;
                    egui::ComboBox::from_id_salt("network-letter").width(151.).selected_text(self.drive.map_or_else(||"None".into(),|d|format!("{d}:"))).show_ui(ui,|ui|{
                        ui.selectable_value(&mut self.drive,None,"None");
                        for ch in ('A'..='Z').rev(){
                            if !drives.iter().any(|(path,..)|path.to_string_lossy().to_ascii_uppercase().starts_with(&format!("{ch}:"))){
                                ui.selectable_value(&mut self.drive,Some(ch),format!("{ch}:"));
                            }
                        }
                    });
                });
                ui.vertical(|ui|{
                    ui.label("Location name");
                    ui.add_sized([ui.available_width(),height],egui::TextEdit::singleline(&mut network.name).hint_text("Optional shortcut name").char_limit(64).margin(egui::Margin::symmetric(10,6)));
                });
            });
            ui.separator();
            ui.checkbox(&mut self.prompt,"Sign in with a different account");
            ui.label(RichText::new("Windows manages sign-in. The app saves only the shortcut name and folder.").color(dim));
            if !network.error.is_empty(){ui.add(egui::Label::new(RichText::new(&network.error).color(ui.visuals().error_fg_color)).truncate()).on_hover_text(&network.error);}
            ui.horizontal(|ui|{
                if ui.add(egui::Button::new(RichText::new("Use the Windows dialog…").color(accent)).frame(false)).clicked(){next=Some(Next::Connect(true));}
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if primary(ui,"Connect",accent,99.,height){next=Some(Next::Connect(false));}
                    if ui.add_sized([80.,height],egui::Button::new("Cancel")).clicked(){next=Some(Next::Close);}
                    if ui.add_enabled(!network.blocked,egui::Button::new("Save only").min_size(egui::vec2(82.,height))).on_hover_text("Save a shortcut without mapping a drive. The app checks saved locations in the background.").clicked(){next=Some(Next::Save);}
                });
            });
        });
        if busy{ui.horizontal(|ui|{crate::progress::busy(ui);ui.label("Waiting for Windows…");});}
    });
        if !busy && !network.remote.busy() && modal.should_close() {
            return Some(Next::Close);
        }
        next
    }
}

struct Request {
    path: String,
    drive: Option<char>,
    prompt: bool,
    dialog: bool,
}
impl Request {
    fn prepare(
        path: &str,
        drive: Option<char>,
        prompt: bool,
        dialog: bool,
    ) -> Result<Self, String> {
        if !(valid_unc(Path::new(path)) || dialog && path.is_empty()) {
            return Err(r"Use a trusted \\server\share path without credentials.".into());
        }
        if drive.is_some_and(|d| !d.is_ascii_uppercase()) {
            return Err("Choose a valid drive letter.".into());
        }
        Ok(Self {
            path: path.trim_end_matches('\\').into(),
            drive,
            prompt,
            dialog,
        })
    }
    fn run(self) -> Result<(), String> {
        use windows::core::{PCWSTR, PWSTR};
        use windows::Win32::{Foundation::HWND, NetworkManagement::WNet::*};
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
        let mut remote = wide(&self.path);
        let mut local = self.drive.map(|d| wide(&format!("{d}:")));
        let mut resource = NETRESOURCEW {
            dwType: RESOURCETYPE_DISK,
            ..Default::default()
        };
        if !self.path.is_empty() {
            resource.lpRemoteName = PWSTR(remote.as_mut_ptr());
        }
        let code = if self.dialog {
            let mut dlg = CONNECTDLGSTRUCTW {
                cbStructure: std::mem::size_of::<CONNECTDLGSTRUCTW>() as u32,
                lpConnRes: &mut resource,
                dwFlags: CONNDLG_NOT_PERSIST,
                ..Default::default()
            };
            // The native dialog owns drive selection and user credentials.
            unsafe { WNetConnectionDialog1W(&mut dlg) }
        } else {
            if let Some(ref mut name) = local {
                resource.lpLocalName = PWSTR(name.as_mut_ptr());
            }
            let mut flags = CONNECT_INTERACTIVE | CONNECT_TEMPORARY;
            if self.prompt {
                flags |= CONNECT_PROMPT;
            }
            // UTF-16 buffers stay alive through the synchronous native call.
            unsafe {
                WNetAddConnection3W(
                    HWND::default(),
                    &resource,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    flags,
                )
            }
        };
        match code.0 {
            0 => Ok(()),
            1223 | u32::MAX => Err("Connection cancelled.".into()),
            1219 => {
                Err("Windows already has a session to this server with another account.".into())
            }
            85 => Err("That drive letter is already in use.".into()),
            n => Err(format!(
                "Windows connection failed. {}",
                std::io::Error::from_raw_os_error(n as i32)
            )),
        }
    }
}

impl Connect {
    pub(super) fn poll(&mut self) -> Option<Result<(), String>> {
        let rx = self.pending.as_ref()?;
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => Err("Windows connection worker stopped.".into()),
        };
        self.pending = None;
        Some(result)
    }
    pub(super) fn launch(
        &mut self,
        path: &str,
        dialog: bool,
        ctx: &Context,
        demo: bool,
    ) -> Result<(), String> {
        let request = Request::prepare(path, self.drive, self.prompt, dialog)?;
        if cfg!(test) || demo {
            return Err("Connections are disabled for this preview.".into());
        }
        if self.pending.is_some() {
            return Err("A Windows connection is already pending.".into());
        }
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("orbit-connect".into())
            .spawn(move || {
                let _ = tx.send(request.run());
                ctx.request_repaint();
            })
            .map_err(|e| e.to_string())?;
        self.pending = Some(rx);
        self.native_dialog = dialog;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_inputs_never_reach_windows() {
        assert!(Request::prepare("", None, false, false).is_err());
        assert!(Request::prepare("", None, false, true).is_ok());
        for name in [
            r"\\user@server\docs",
            r"\\user:pass@server\docs",
            r"sftp://example.invalid",
            r"\\server\docs\..\etc",
        ] {
            for native in [true, false] {
                assert!(Request::prepare(name, None, true, native).is_err());
            }
        }
        let path = r"\\atlas.invalid\Design";
        assert!(Request::prepare(path, Some('8'), false, false).is_err());
        let request = Request::prepare(path, Some('Z'), true, false).unwrap();
        assert_eq!(request.drive, Some('Z'));
        assert!(request.prompt && !request.dialog);
        let mut form = Connect::default();
        assert!(form
            .launch(path, false, &Context::default(), false)
            .is_err());
        assert!(form.pending.is_none());
    }
    #[test]
    fn connection_protocols_fit_short_graphite_window() {
        let ctx = Context::default();
        crate::view::theme(&ctx);
        crate::view::apply_palette(&ctx, true);
        let mut form = Connect::default();
        form.show_new();
        let mut net = super::super::Network::new(true);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 530.));
        for protocol in [
            Protocol::Shared,
            Protocol::Sftp,
            Protocol::WebDav,
            Protocol::Ftp,
        ] {
            form.protocol = protocol;
            for _ in 0..3 {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        assert!(form.render(ctx, &mut net, &[], true).is_none());
                    },
                );
            }
            let rect = ctx
                .memory(|m| m.area_rect(egui::Id::new("network-locations")))
                .unwrap();
            assert!(screen.contains_rect(rect), "{rect:?}");
        }
        assert!(form.pending.is_none());
    }
}
