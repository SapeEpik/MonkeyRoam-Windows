// SPDX-License-Identifier: MPL-2.0
//! Single-item inspector. Each opening owns a fresh scan channel.
use super::*;
use crate::metadata::{self, Stats};
use egui::{Frame, RichText};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[path = "sharing.rs"]
mod sharing;
#[path = "volume.rs"]
mod volume;
enum Reply {
    Scanned(Result<Box<Stats>, String>),
    Changed(Result<metadata::Applied, String>),
}
#[derive(Default)]
pub(super) struct Inspector {
    location: bool,
    volume: Option<volume::Volume>,
    sharing: sharing::Sharing,
    stats: Option<Stats>,
    latest: Arc<std::sync::Mutex<Option<Stats>>>,
    started: Option<Instant>,
    stopped: bool,
    stop: Arc<AtomicBool>,
    rx: Option<Receiver<Reply>>,
    name: String,
    readonly: bool,
    hidden: bool,
    inside: bool,
    confirm: bool,
    applying: bool,
    message: String,
    refresh: bool,
}
impl Drop for Inspector {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
impl Inspector {
    pub(crate) fn publishing(&self) -> bool {
        self.sharing.applying()
    }
    pub(super) fn location(path: &Path, demo: bool) -> Self {
        let mut s = Self::start(path, demo);
        s.location = true;
        s
    }
    pub(super) fn start(path: &Path, demo: bool) -> Self {
        let mut s = Self::default();
        s.name.push_str(&label(path));
        if demo {
            #[cfg(feature = "capture")]
            if std::env::args().any(|a| a == "--sharing") {
                s.sharing.page = sharing::Page::Sharing;
                if std::env::args().any(|a| a == "--advanced") {
                    s.sharing.sample(path);
                }
            }
            #[cfg(feature = "capture")]
            if std::env::args().any(|a| a == "--security") {
                s.sharing.page = sharing::Page::Security;
            }
            #[cfg(feature = "capture")]
            s.stats.replace(Stats {
                dir: true,
                files: 38,
                folders: 3,
                bytes: 108_808_256,
                allocated: 108_904_448,
                allocated_exact: true,
                created: "Saturday, September 26, 2020\n5:01 PM".into(),
                modified: "Friday, December 18, 2026\n7:45 PM".into(),
                accessed: "Friday, December 18, 2026\n9:32 PM".into(),
                categories: vec![
                    ("Audio".into(), 88_000_000),
                    ("Images".into(), 20_000_000),
                    ("Other".into(), 808_256),
                ],
                children: vec![
                    ("Studio sessions".into(), 82_000_000),
                    ("Live recordings".into(), 26_000_000),
                    ("Artwork".into(), 808_256),
                ],
                ..Default::default()
            });
            #[cfg(feature = "capture")]
            if std::env::args().any(|a| a == "--scanning") {
                s.started = Some(Instant::now());
            }
        } else {
            s.scan(path);
        }
        s
    }
    fn scan(&mut self, path: &Path) {
        let path = path.to_owned();
        self.stats = None;
        self.inside = false;
        self.stopped = false;
        self.started = Some(Instant::now());
        self.latest = Arc::default();
        let latest = self.latest.clone();
        let volume = self.volume.is_some();
        self.spawn(move |flag| {
            static SCANS: std::sync::LazyLock<crate::browse::Listings> =
                std::sync::LazyLock::new(Default::default);
            let _slot = if volume {
                let Some(slot) = SCANS.reserve() else {
                    return Reply::Scanned(Err("Drive scans are busy. Try again shortly.".into()));
                };
                Some(slot)
            } else {
                None
            };
            Reply::Scanned(
                metadata::scan_live(&path, flag, |s| {
                    if let Ok(mut slot) = latest.lock() {
                        *slot = Some(s);
                    }
                })
                .map(Box::new),
            )
        });
    }
    fn spawn(&mut self, f: impl FnOnce(&AtomicBool) -> Reply + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.stop = Arc::default();
        let stop = self.stop.clone();
        self.rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(f(&stop));
        });
    }
    fn take_progress(&mut self) {
        if let Some(stats) = self.latest.lock().ok().and_then(|mut slot| slot.take()) {
            self.readonly = stats.readonly;
            self.hidden = stats.hidden;
            self.stats = Some(stats);
        }
    }
    fn stop_scan(&mut self) {
        if self.started.take().is_none() {
            return;
        }
        self.stop.store(true, Ordering::Relaxed);
        self.rx = None;
        self.take_progress();
        self.stopped = true;
    }
    fn poll(&mut self, path: &Path, ctx: &Context) {
        if self.started.is_some() {
            self.take_progress();
        }
        let Some(rx) = &self.rx else { return };
        let reply = match rx.try_recv() {
            Ok(reply) => reply,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(45));
                return;
            }
            Err(_) => {
                self.rx = None;
                self.started = None;
                self.stopped = true;
                self.message = "Worker stopped. Refresh to check the item.".into();
                self.applying = false;
                return;
            }
        };
        self.rx = None;
        self.started = None;
        match reply {
            Reply::Scanned(Ok(stats)) => {
                self.readonly = stats.readonly;
                self.hidden = stats.hidden;
                self.stats = Some(*stats);
            }
            Reply::Scanned(Err(e)) => {
                self.message = e;
                self.stopped = true;
            }
            Reply::Changed(result) => {
                self.applying = false;
                self.refresh = true;
                self.inside = false;
                self.message = match result {
                    Ok(r) => format!(
                        "{}{} changed · {} skipped  {}",
                        if r.cancelled { "Stopped. " } else { "" },
                        r.changed,
                        r.skipped,
                        r.errors.first().cloned().unwrap_or_default()
                    ),
                    Err(e) => e,
                };
                self.scan(path);
                ctx.request_repaint();
            }
        }
    }
}
fn number(n: u64) -> String {
    let s = n.to_string();
    let mut result = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            result.push(',');
        }
        result.push(c);
    }
    result
}
fn size(n: u64) -> String {
    if n < 1024 {
        format!("{} bytes", number(n))
    } else {
        format!("{}  ({} bytes)", bytes(n), number(n))
    }
}
fn counts(s: &Stats) -> String {
    format!(
        "{} file{}, {} folder{}",
        number(s.files),
        if s.files == 1 { "" } else { "s" },
        number(s.folders),
        if s.folders == 1 { "" } else { "s" }
    )
}
fn card(graphite: bool) -> Frame {
    Frame::new()
        .fill(if graphite {
            Color32::from_rgb(34, 35, 37)
        } else {
            Color32::from_rgb(26, 51, 82)
        })
        .inner_margin(10)
        .corner_radius(10)
        .stroke(Stroke::new(1_f32, Color32::from_white_alpha(21)))
}
fn quick(ui: &mut Ui, g: &str, name: &str, w: f32) -> bool {
    let (r, response) = ui.allocate_exact_size(vec2(w, 28.), Sense::click());
    let hover = response.hovered() && ui.is_enabled();
    if hover {
        ui.painter()
            .rect_filled(r, 7., Color32::from_white_alpha(12));
    }
    ui.painter().rect_stroke(
        r,
        7.,
        Stroke::new(1_f32, Color32::from_white_alpha(35)),
        egui::StrokeKind::Inside,
    );
    symbol(
        ui,
        r.left_center() + vec2(15., 0.),
        g,
        13.,
        if hover { accent() } else { muted() },
    );
    ui.painter().text(
        r.left_center() + vec2(29., 0.),
        Align2::LEFT_CENTER,
        name,
        FontId::proportional(13.),
        ink(),
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}
fn heading(ui: &mut Ui, g: &str, name: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(19., 22.), Sense::hover());
        symbol(ui, r.center(), g, 14., muted());
        ui.label(RichText::new(name).color(muted()).size(14.5));
    });
}
fn line(ui: &mut Ui, k: &str, v: &str) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [100., 24.],
            egui::Label::new(RichText::new(k).color(muted()).size(13.5)).halign(egui::Align::LEFT),
        );
        ui.add(
            egui::Label::new(RichText::new(v).size(13.5).color(if k == "Location" {
                accent()
            } else {
                ink()
            }))
            .selectable(true)
            .wrap(),
        );
    });
}
fn categories(ui: &mut Ui, s: &Stats) {
    let colors = [
        Color32::from_rgb(124, 118, 218),
        Color32::from_rgb(64, 194, 183),
        Color32::from_rgb(244, 161, 82),
        Color32::from_rgb(106, 167, 240),
        Color32::from_rgb(223, 118, 171),
        Color32::from_rgb(159, 198, 98),
        Color32::from_gray(153),
    ];
    ui.spacing_mut().item_spacing.y = 3.;
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 11.), Sense::hover());
    ui.painter()
        .rect_filled(bar, 3., Color32::from_white_alpha(14));
    let mut x = bar.left();
    let ratio = |n: u64| (n as f64 / s.bytes.max(1) as f64).min(1.) as f32;
    let tint = |k: &str| {
        colors[match k {
            "Audio" => 0,
            "Images" => 1,
            "Video" | "Videos" => 2,
            "Documents" => 3,
            "Code" => 4,
            "Archives" => 5,
            _ => 6,
        }]
    };
    for (k, n) in &s.categories {
        let end = (x + bar.width() * ratio(*n)).min(bar.right());
        ui.painter().rect_filled(
            egui::Rect::from_min_max(egui::pos2(x, bar.top()), egui::pos2(end, bar.bottom())),
            0.,
            tint(k),
        );
        x = end;
    }
    ui.horizontal_wrapped(|ui| {
        for (k, n) in &s.categories {
            ui.label(RichText::new("●").color(tint(k)));
            ui.label(RichText::new(format!("{k}  {}", bytes(*n))).size(12.5));
        }
    });
    if s.bytes == 0 {
        ui.weak("No file data counted");
    }
}

fn breakdown(ui: &mut Ui, s: &Stats) {
    categories(ui, s);
    let ratio = |n: u64| (n as f64 / s.bytes.max(1) as f64).min(1.) as f32;
    if s.child_count > 5 {
        ui.weak(format!("Largest 5 of {} entries", s.child_count));
    }
    for (name, n) in s.children.iter().take(5) {
        ui.separator();
        ui.horizontal(|ui| {
            ui.add_sized(
                [ui.available_width() - 90., 20.],
                egui::Label::new(name).truncate().halign(egui::Align::LEFT),
            )
            .on_hover_text(name);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(bytes(*n)).color(muted()));
            });
        });
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 3.), Sense::hover());
        ui.painter()
            .rect_filled(r, 2., Color32::from_white_alpha(12));
        ui.painter().rect_filled(
            egui::Rect::from_min_size(r.min, vec2(r.width() * ratio(*n), 3.)),
            2.,
            accent(),
        );
    }
}

impl App {
    pub(super) fn inspector_ui(&mut self, ctx: &Context, mut d: Details) {
        let path = d.paths[0].clone();
        if d.inspector.volume.is_some() {
            self.volume_ui(ctx, d);
            return;
        }
        let folder = d.folders == 1;
        let s = &mut d.inspector;
        let was = s.applying;
        s.poll(&path, ctx);
        if was && !s.applying {
            self.busy = false;
        }
        let mut action = None;
        let mut close = false;
        let mut native = false;
        let mut apply = false;
        let mut rename = false;
        let mut rescan = false;
        let scanning = s.started.is_some();
        let locked = self.busy || self.transferring() || s.applying;
        let mut stop_scan = false;
        let graphite = self.graphite;
        let frame = Frame::popup(&ctx.style())
            .corner_radius(12)
            .inner_margin(13);
        let modal=egui::Modal::new(egui::Id::new("item-properties")).frame(frame).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-60.).min(760.));
            ui.horizontal(|ui|{
                symbol(ui,ui.cursor().min+vec2(11.,13.),"\u{e946}",15.,muted());
                ui.add_space(28.);
                ui.add(egui::Label::new(RichText::new(format!("{}  ·  Properties",label(&path))).color(muted())).truncate());
            });
            ui.add_space(6.);
            s.sharing.tabs(ui,s.applying||s.confirm);
            egui::ScrollArea::vertical().id_salt(("inspection",s.sharing.page as u8)).max_height((ctx.screen_rect().height()-if s.confirm{266.}else{191.}).clamp(160.,590.)).auto_shrink([false,true]).show(ui,|ui|{
                if s.sharing.page!=sharing::Page::General{
                    if s.sharing.body(ui,&path,folder,graphite,self.demo){self.cut=None;}
                    return;
                }
                ui.horizontal(|ui|{
                    let (tile,_)=ui.allocate_exact_size(vec2(96.,96.),Sense::hover());
                    ui.painter().rect_filled(tile,12.,if graphite{Color32::from_rgb(34,35,37)}else{Color32::from_rgb(26,51,82)});
                    symbol(ui,tile.center(),if folder{"\u{e8b7}"}else{"\u{e8a5}"},54.,if folder{Color32::GOLD}else{accent()});
                    ui.add_space(6.);
                    ui.vertical(|ui|{
                        ui.horizontal(|ui|{
                            let width=(ui.available_width()-if s.name!=label(&path){105.}else{23.}).max(200.);
                            ui.add_enabled(!locked&&!s.confirm&&!s.location,egui::TextEdit::singleline(&mut s.name).font(egui::FontId::proportional(17.)).desired_width(width).margin(vec2(8.,6.)));
                            if s.name!=label(&path){rename=ui.add_enabled(!locked&&!s.confirm&&!s.name.is_empty(),egui::Button::new("Rename…")).clicked();}
                        });
                        let desc=if let Some(stats)=&s.stats{
                            if stats.dir{format!("Folder  ·  {}  ·  {}",bytes(stats.bytes),counts(stats))}
                            else{format!("{} file  ·  {}",d.kind,bytes(stats.bytes))}
                        }else if s.rx.is_some(){"Reading folder metadata…".into()}else{"Details unavailable".into()};
                        ui.horizontal(|ui|{
                            ui.label(RichText::new(desc).color(muted()));
                            if scanning&&ui.small_button(RichText::new("Stop").color(accent())).clicked(){stop_scan=true;}
                        });
                        ui.add_enabled_ui(!s.applying&&!s.confirm,|ui|ui.horizontal_wrapped(|ui|{
                            if quick(ui,"\u{e8e5}","Open",72.){action=Some(Action::Open(path.clone()));}
                            if folder&&quick(ui,"\u{e8a7}","Open in new tab",139.){action=Some(Action::OpenTab);}
                            if quick(ui,"\u{e8c8}","Copy path",101.){ctx.copy_text(path.display().to_string());self.cut=None;}
                            if folder&&quick(ui,"\u{e718}","Add to favorites",135.){action=Some(Action::PinFolder);}
                        }));
                    });
                });
                ui.add_space(8.);
                if !s.message.is_empty(){ui.label(RichText::new(&s.message).color(accent()));}
                if let Some(stats)=&s.stats{
                    if stats.skipped>0||!stats.errors.is_empty(){
                        ui.label(format!("Partial totals · {} skipped. {}",stats.skipped,stats.errors.first().cloned().unwrap_or_default()));
                    }
                    ui.columns(2,|cols|{
                        let left=&mut cols[0];left.spacing_mut().item_spacing.y=4.;
                        heading(left,"\u{e946}","General");
                        card(graphite).show(left,|ui|{
                            ui.set_min_width(ui.available_width());
                            line(ui,"Location",&path.parent().unwrap_or(Path::new("")).display().to_string());
                            ui.separator();line(ui,"Size",&size(stats.bytes));
                            ui.separator();ui.scope(|ui|{line(ui,"Size on disk",&if stats.allocated_exact{size(stats.allocated)}else{"Unavailable or incomplete".into()});}).response.on_hover_text("Allocation per file entry. Multiple hard links can count the same storage more than once.");
                            ui.separator();line(ui,if folder{"Contains"}else{"Type"},&if folder{counts(stats)}else{d.kind.clone()});
                        });
                        left.add_space(10.);
                        heading(left,"\u{e8cb}","Where the space goes");
                        card(graphite).show(left,|ui|{ui.set_min_width(ui.available_width());breakdown(ui,stats);});
                        let right=&mut cols[1];right.spacing_mut().item_spacing.y=4.;
                        heading(right,"\u{e823}","Time");
                        card(graphite).show(right,|ui|{
                            ui.set_min_width(ui.available_width());
                            line(ui,"Date created",&stats.created);ui.separator();
                            line(ui,"Date modified",&stats.modified);ui.separator();
                            line(ui,"Date accessed",&stats.accessed);
                        });
                        right.add_space(10.);
                        heading(right,"\u{e713}","Attributes");
                        card(graphite).show(right,|ui|{
                            ui.set_min_width(ui.available_width());
                            ui.add_enabled_ui(!locked&&!s.confirm&&!scanning&&!s.stopped&&stats.identity.is_some(),|ui|{
                                ui.checkbox(&mut s.readonly,"Read-only");
                                ui.separator();ui.checkbox(&mut s.hidden,"Hidden");
                                if folder{ui.separator();ui.checkbox(&mut s.inside,"Apply to items inside");}
                            });
                            if stats.identity.is_none()&&!self.demo{ui.weak("Cannot verify identity. Editing disabled.");}
                        });
                    });
                }
            });
            if s.confirm{
                if let Some(stats)=&s.stats{
                        let changes=[(s.readonly!=stats.readonly).then(||format!("Read-only {}",if s.readonly{"on"}else{"off"})),(s.hidden!=stats.hidden).then(||format!("Hidden {}",if s.hidden{"on"}else{"off"}))].into_iter().flatten().collect::<Vec<_>>().join(", ");
                        ui.add(egui::Label::new(RichText::new(path.display().to_string()).strong()).truncate()).on_hover_text(path.display().to_string());
                        ui.label(format!("Set {changes} for {}? Changes already applied will remain if stopped.",if s.inside{"this folder and its descendants"}else{"this item only"}));
                    }
                }
            ui.separator();
            ui.horizontal(|ui|{
                native=ui.add_enabled(!s.applying&&!s.confirm,egui::Button::new("Windows properties…")).clicked();
                if scanning{
                    ui.spinner();
                    let elapsed=s.started.unwrap().elapsed().as_secs();
                    ui.label(RichText::new(format!("Counting…  {}:{:02}  ·  Totals so far",elapsed/60,elapsed%60)).color(accent()));
                    ctx.request_repaint_after(Duration::from_millis(45));
                }else if s.stopped{ui.label(RichText::new("Stopped  ·  Partial totals").color(accent()));}
                else if s.rx.is_some(){ui.spinner();}
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if s.applying{if ui.button("Stop").clicked(){s.stop.store(true,Ordering::Relaxed);}}
                    else if s.confirm{
                        apply=ui.add_enabled(!locked,egui::Button::new("Confirm changes")).clicked();
                        if ui.button("Back").clicked(){s.confirm=false;}
                    }else{
                        close=ui.button("Close").clicked();
                        if s.sharing.page!=sharing::Page::General {if scanning&&ui.button("Stop").clicked(){stop_scan=true;}}else if s.stats.as_ref().is_some_and(|v|s.readonly!=v.readonly||s.hidden!=v.hidden){
                            if ui.add_enabled(!locked,egui::Button::new("Apply…")).clicked(){s.confirm=true;}
                        }else if !scanning&&s.rx.is_none(){rescan=ui.button("Refresh").clicked();}
                    }
                });
            });
        });
        if apply {
            if let Some(v) = &s.stats {
                let ro = (s.readonly != v.readonly).then_some(s.readonly);
                let hide = (s.hidden != v.hidden).then_some(s.hidden);
                let inside = s.inside;
                let id = v.identity;
                let target = path.clone();
                s.confirm = false;
                s.applying = true;
                self.busy = true;
                s.message = "Updating attributes…".into();
                s.spawn(move |flag| {
                    Reply::Changed(metadata::apply(&target, ro, hide, inside, flag, id))
                });
            }
        }
        if stop_scan {
            s.stop_scan();
            ctx.request_repaint();
        }
        if rescan {
            s.message.clear();
            s.scan(&path);
        }
        if s.applying || s.sharing.applying() {
            self.details = Some(d);
            return;
        }
        let dismissed = modal.should_close();
        if !dismissed && !close && !native && !rename && action.is_none() {
            self.details = Some(d);
            return;
        }
        if native {
            self.shell_item(path.clone(), true, ctx);
        }
        if s.location {
            match action.take() {
                Some(Action::OpenTab) => self.open_drive_tab(path.clone(), false, ctx),
                Some(Action::Open(_)) => {
                    self.go(self.panes[self.active], path.clone(), Nav::Open, ctx)
                }
                Some(Action::PinFolder) => self.pin_folder(&path),
                _ => (),
            }
        }
        if (rename || action.is_some()) && self.tabs[self.panes[self.active]].paths() != d.paths {
            self.notice = "Selection changed. Reopen Properties.".into();
            return;
        }
        if rename {
            self.act(Action::Rename, ctx);
            if let Some(Dialog {
                op: Some(Change::Rename(_)),
                edit,
                ..
            }) = &mut self.dialog
            {
                *edit = Some(s.name.clone());
            }
        }
        if let Some(act) = action {
            self.act(act, ctx);
        }
        if s.refresh {
            for i in 0..self.tabs.len() {
                let t = &self.tabs[i];
                if t.pending.is_none()
                    && !t.home()
                    && !t.unavailable
                    && (path.parent() == Some(&t.at) || t.at.starts_with(&path))
                {
                    self.go(i, t.at.clone(), Nav::Refresh, ctx);
                }
            }
        }
        ctx.request_repaint();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grouped_byte_counts_and_pluralization() {
        assert_eq!(number(108808256), "108,808,256");
        let s = Stats {
            files: 1,
            folders: 2,
            ..Default::default()
        };
        assert_eq!(counts(&s), "1 file, 2 folders");
    }
    #[test]
    fn properties_worker_refreshes_after_recursive_change() {
        let ctx = Context::default();
        let sandbox = std::env::temp_dir().join(format!(
            "Orbit-inspector-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&sandbox).unwrap();
        let item = sandbox.join("test");
        fs::create_dir(&item).unwrap();
        let file = item.join("audio.mp3");
        fs::write(&file, b"test").unwrap();
        let mut s = Inspector::start(&item, false);
        let wait = |s: &mut Inspector| {
            let start = Instant::now();
            while s.rx.is_some() {
                assert!(start.elapsed() < Duration::from_secs(8));
                s.poll(&item, &ctx);
                thread::sleep(Duration::from_millis(3));
            }
        };
        wait(&mut s);
        assert_eq!(s.stats.as_ref().unwrap().bytes, 4);
        for hide in [true, false] {
            let target = item.clone();
            let id = s.stats.as_ref().unwrap().identity;
            s.inside = true;
            s.applying = true;
            s.spawn(move |flag| {
                Reply::Changed(metadata::apply(&target, None, Some(hide), true, flag, id))
            });
            wait(&mut s);
            assert!(s.refresh && !s.applying && !s.inside);
            assert_eq!(s.stats.as_ref().unwrap().hidden, hide);
            assert_eq!(
                metadata::scan(&file, &AtomicBool::new(false))
                    .unwrap()
                    .hidden,
                hide
            );
        }
        fs::remove_file(file).unwrap();
        fs::remove_dir(item).unwrap();
        fs::remove_dir(sandbox).unwrap();
    }
}
#[cfg(test)]
mod confirmation {
    use super::*;
    #[test]
    fn recursive_scope_and_confirmation_stay_visible_at_minimum_size() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        let path = PathBuf::from(r"C:\Sandbox\Media");
        let s = Stats {
            dir: true,
            children: (1..=2000).map(|i| (i.to_string(), 1)).collect(),
            bytes: 2000,
            ..Default::default()
        };
        let mut details = Details {
            paths: vec![path],
            folders: 1,
            total: 0,
            kind: "Folder".into(),
            modified: String::new(),
            inspector: Default::default(),
        };
        let state = &mut details.inspector;
        state.name = "Media".into();
        state.hidden = true;
        state.inside = true;
        state.confirm = true;
        state.stats = Some(s);
        a.details = Some(details);
        let screen = egui::Rect::from_min_size(Pos2::ZERO, vec2(850., 530.));
        let draw = |a: &mut App| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| a.draw(ctx),
            )
        };
        for _ in 0..3 {
            draw(&mut a);
        }
        let out = draw(&mut a);
        for label in [
            "this folder and its descendants",
            "Confirm changes",
            r"C:\Sandbox\Media",
        ] {
            let (r, clip) = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().contains(label) => Some((
                        egui::Rect::from_min_size(t.pos, t.galley.size()),
                        s.clip_rect,
                    )),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"));
            assert!(
                screen.intersect(clip).expand(1.).contains_rect(r),
                "{label} at {r:?}"
            );
        }
        assert!(!a.busy);
    }
}

#[cfg(test)]
mod progress_tests {
    use super::*;
    #[test]
    fn live_panel_renders_new_counts_and_stop_keeps_them_visible() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        let mut d = Details {
            paths: vec![PathBuf::from(r"D:\Example")],
            folders: 1,
            total: 0,
            kind: "Folder".into(),
            modified: String::new(),
            inspector: Default::default(),
        };
        let (_tx, rx) = std::sync::mpsc::channel();
        d.inspector.rx = Some(rx);
        d.inspector.name = "Example".into();
        d.inspector.started = Some(Instant::now());
        let slot = d.inspector.latest.clone();
        a.details = Some(d);
        let frame = |a: &mut App, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(850., 530.))),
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
                    egui::Shape::Text(t) if t.galley.text().contains(word) => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {word}"))
        };
        for n in [10, 62422] {
            *slot.lock().unwrap() = Some(Stats {
                dir: true,
                files: n,
                folders: 19865,
                bytes: 153048853333,
                allocated: 153236353024,
                allocated_exact: true,
                ..Default::default()
            });
            for _ in 0..3 {
                frame(&mut a, vec![]);
            }
            let out = frame(&mut a, vec![]);
            find(&out, &format!("{} files", number(n)));
            find(&out, "Size on disk");
        }
        let pos = find(&frame(&mut a, vec![]), "Stop");
        for pressed in [true, false] {
            frame(
                &mut a,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        let out = frame(&mut a, vec![]);
        find(&out, "Partial totals");
        find(&out, "62,422 files");
        find(&out, "Refresh");
        assert!(a.details.as_ref().unwrap().inspector.stopped);
    }
    #[test]
    fn stop_keeps_latest_partial_and_discards_late_results() {
        let mut s = Inspector::default();
        let (tx, rx) = std::sync::mpsc::channel();
        s.rx = Some(rx);
        s.started = Some(Instant::now());
        let slot = s.latest.clone();
        let flag = s.stop.clone();
        for n in 1..=5 {
            *slot.lock().unwrap() = Some(Stats {
                files: n,
                bytes: n * 100,
                ..Default::default()
            });
        }
        s.stop_scan();
        assert!(s.stopped && flag.load(Ordering::Relaxed) && s.rx.is_none());
        assert_eq!(s.stats.as_ref().unwrap().bytes, 500);
        assert!(tx.send(Reply::Scanned(Ok(Box::default()))).is_err());
        *slot.lock().unwrap() = Some(Stats::default());
        s.poll(Path::new("unused"), &Context::default());
        assert_eq!(s.stats.as_ref().unwrap().files, 5);
    }
    #[test]
    fn final_totals_win_over_partial_in_same_frame() {
        let mut s = Inspector::default();
        let (tx, rx) = std::sync::mpsc::channel();
        s.rx = Some(rx);
        s.started = Some(Instant::now());
        *s.latest.lock().unwrap() = Some(Stats {
            files: 3,
            ..Default::default()
        });
        tx.send(Reply::Scanned(Ok(Box::new(Stats {
            files: 12,
            ..Default::default()
        }))))
        .unwrap();
        s.poll(Path::new("unused"), &Context::default());
        assert_eq!(s.stats.as_ref().unwrap().files, 12);
        assert!(s.started.is_none() && !s.stopped);
    }
}
