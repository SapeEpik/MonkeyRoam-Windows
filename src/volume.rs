// SPDX-License-Identifier: MPL-2.0
//! Drive capacity and indexing are independent. Full scans remain available on demand.
use super::*;
use std::os::windows::ffi::OsStrExt;
use windows::{
    core::PCWSTR,
    Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeInformationW},
};

#[derive(Default)]
struct Info {
    name: String,
    fs: String,
    kind: &'static str,
    capacity: Option<(u64, u64)>,
}
fn read(path: &Path) -> Info {
    let mut root: Vec<_> = path.as_os_str().encode_wide().collect();
    if root.last() != Some(&92) {
        root.push(92)
    }
    root.push(0);
    let mut info = Info::default();
    let (mut free, mut total) = (0, 0);
    // Keep the requested folder for quota queries. Use the share root for its label.
    unsafe {
        if GetDiskFreeSpaceExW(
            PCWSTR(root.as_ptr()),
            Some(&mut free),
            Some(&mut total),
            None,
        )
        .is_ok()
            && total > 0
            && free <= total
        {
            info.capacity = Some((free, total));
        }
    }
    let base = path.ancestors().last().unwrap_or(path);
    let mut volume: Vec<_> = base.as_os_str().encode_wide().collect();
    if volume.last() != Some(&92) {
        volume.push(92)
    }
    volume.push(0);
    let (mut label, mut fs) = ([0u16; 261], [0u16; 261]);
    let decode =
        |s: &[u16]| String::from_utf16_lossy(s.split(|n| *n == 0).next().unwrap_or_default());
    // NUL terminated root and writable buffers live through both calls.
    unsafe {
        let ptr = PCWSTR(volume.as_ptr());
        info.kind = match GetDriveTypeW(ptr) {
            2 => "Removable drive",
            3 => "Local disk",
            4 => "Network drive",
            5 => "Optical drive",
            6 => "RAM disk",
            _ => "Drive",
        };
        if GetVolumeInformationW(ptr, Some(&mut label), None, None, None, Some(&mut fs)).is_ok() {
            info.name = decode(&label);
            info.fs = decode(&fs);
        }
    }
    info
}

pub(super) struct Volume {
    info: Option<Info>,
    indexed: Option<(String, Stats)>,
    usage_rx: Option<Receiver<Result<crate::index::Usage, &'static str>>>,
    problem: Option<&'static str>,
    next_usage: Option<Instant>,
    rx: Option<Receiver<Info>>,
    opened: Instant,
    animate: Option<Instant>,
}
impl Volume {
    fn new(path: PathBuf, demo: bool) -> Self {
        let mut v = Self {
            info: None,
            indexed: None,
            usage_rx: None,
            problem: None,
            next_usage: (!demo).then(Instant::now),
            rx: None,
            opened: Instant::now(),
            animate: None,
        };
        if demo {
            v.info = Some(Info {
                name: "System".into(),
                fs: "NTFS".into(),
                kind: "Local disk",
                capacity: Some((184 << 30, 512 << 30)),
            });
            return v;
        }
        static READS: std::sync::LazyLock<crate::browse::Listings> =
            std::sync::LazyLock::new(Default::default);
        if let Some(slot) = READS.reserve() {
            let (tx, rx) = std::sync::mpsc::channel();
            v.rx = Some(rx);
            thread::spawn(move || {
                let _slot = slot;
                let _ = tx.send(read(&path));
            });
        }
        v
    }
    fn poll_usage(&mut self, path: &Path, ctx: &Context) {
        if let Some(at) = self.next_usage {
            if at > Instant::now() {
                ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
                return;
            }
            self.next_usage = None;
            let (tx, rx) = std::sync::mpsc::channel();
            self.usage_rx = Some(rx);
            let root = path.to_owned();
            thread::spawn(move || {
                use crate::index::worker;
                let _ = tx.send(worker::drive_report(&worker::base(), &root));
            });
        }
        let Some(rx) = &self.usage_rx else { return };
        let result = match rx.try_recv() {
            Ok(data) => data,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(60));
                return;
            }
            Err(_) => Err("The index worker stopped. Refresh to try again."),
        };
        self.usage_rx = None;
        self.problem = result.as_ref().err().copied();
        self.indexed = result.ok().map(|u| {
            let mut scope = if u.partial {
                "Selected folders"
            } else {
                "Indexed drive"
            }
            .to_owned();
            if u.paused {
                scope.push_str(" · Paused");
            } else if u.scanning {
                scope.push_str(" · Updating");
                self.next_usage = Some(Instant::now() + Duration::from_secs(2));
                ctx.request_repaint_after(Duration::from_secs(2));
            }
            if u.offline {
                scope.push_str(" · Offline locations excluded");
            }
            if u.unwatched {
                scope.push_str(" · Periodic updates");
            }
            (
                scope,
                Stats {
                    dir: true,
                    bytes: u.bytes,
                    allocated: u.allocated.unwrap_or_default(),
                    allocated_exact: u.allocated.is_some(),
                    files: u.files,
                    folders: u.folders,
                    skipped: u.skipped,
                    categories: u.categories,
                    largest_folders: u.children,
                    largest_files: u.largest_files,
                    child_count: u.child_count,
                    ..Default::default()
                },
            )
        });
    }
    fn poll(&mut self, ctx: &Context) {
        let Some(rx) = &self.rx else { return };
        match rx.try_recv() {
            Ok(info) => {
                self.info = Some(info);
                self.animate = Some(Instant::now());
                self.rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty)
                if self.opened.elapsed() < Duration::from_secs(8) =>
            {
                ctx.request_repaint_after(Duration::from_millis(40));
            }
            _ => {
                self.rx = None;
            }
        }
    }
}
fn space_report(ui: &mut Ui, stats: &Stats, root: &Path) {
    ui.horizontal_wrapped(|ui|{
        ui.weak("Size on disk");
        if stats.allocated_exact {
            ui.colored_label(accent(),bytes(stats.allocated)).on_hover_text(size(stats.allocated));
        }else{
            ui.weak("Incomplete or unavailable");
        }
        ui.weak(format!("·  Logical size {}",bytes(stats.bytes)));
    }).response.on_hover_text("Allocation includes compression and sparse files. Hard links can count more than once. Bars rank logical sizes.");
    ui.weak("Bars show logical sizes for the files counted.");
    categories(ui, stats);
    for (heading, rows, files) in [
        ("Largest folders", &stats.largest_folders, false),
        ("Largest files", &stats.largest_files, true),
    ] {
        ui.add_space(10.);
        ui.label(RichText::new(heading).strong().color(accent()));
        if rows.is_empty() {
            ui.weak("No entries to show yet.");
            continue;
        }
        for (name, size) in rows.iter().take(5) {
            ui.add_space(4.);
            let path = root.join(name);
            let title = if files { label(&path) } else { name.clone() };
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(18., 21.), Sense::hover());
                crate::view::symbol(
                    ui,
                    r.center(),
                    if files { "\u{e8a5}" } else { "\u{e8b7}" },
                    15.,
                    muted(),
                );
                ui.allocate_ui_with_layout(
                    vec2((ui.available_width() - 100.).max(40.), 21.),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.add(egui::Label::new(title).truncate())
                            .on_hover_text(path.display().to_string());
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(bytes(*size));
                });
            });
            if files {
                if let Some(parent) = path.parent() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(parent.display().to_string())
                                .size(12.)
                                .color(muted()),
                        )
                        .truncate(),
                    )
                    .on_hover_text(path.display().to_string());
                }
            }
            crate::progress::comparison(ui, *size, stats.bytes);
        }
    }
}
fn ring(ui: &mut Ui, free: u64, total: u64, t: f32) {
    let ratio = 1. - free as f64 / total as f64;
    let (rect, _) = ui.allocate_exact_size(vec2(122., 122.), Sense::hover());
    let c = rect.center();
    ui.painter()
        .circle_stroke(c, 51., Stroke::new(11_f32, Color32::from_white_alpha(34)));
    let angle = std::f32::consts::TAU * ratio as f32 * (1. - (1. - t).powi(3));
    if angle > 0. {
        let points = (0..=120)
            .map(|i| {
                let a = angle * i as f32 / 120.;
                c + vec2(a.sin(), -a.cos()) * 51.
            })
            .collect();
        ui.painter()
            .add(egui::Shape::line(points, Stroke::new(11_f32, accent())));
    }
    ui.painter().text(
        c - vec2(0., 7.),
        Align2::CENTER_CENTER,
        format!("{:.0}%", ratio * 100.),
        FontId::proportional(24.),
        ink(),
    );
    ui.painter().text(
        c + vec2(0., 15.),
        Align2::CENTER_CENTER,
        "used",
        FontId::proportional(13.),
        muted(),
    );
}
impl App {
    pub(crate) fn drive_properties(&mut self, path: PathBuf) {
        let mut inspector = if self.demo {
            Inspector::start(&path, true)
        } else {
            Inspector::default()
        };
        if self.demo {
            inspector.stats = Some(Stats {
                dir: true,
                files: 824625,
                folders: 64102,
                bytes: 316 << 30,
                skipped: 6,
                categories: vec![
                    ("Other".into(), 142 << 30),
                    ("Video".into(), 85 << 30),
                    ("Images".into(), 51 << 30),
                    ("Audio".into(), 38 << 30),
                ],
                largest_files: vec![
                    (r"C:\Studio\Archive.iso".into(), 37 << 30),
                    (r"C:\Media\Concert.mp4".into(), 11 << 30),
                ],
                largest_folders: vec![
                    ("Users".into(), 196 << 30),
                    ("Program Files".into(), 79 << 30),
                    ("Windows".into(), 41 << 30),
                ],
                ..Default::default()
            });
        }
        inspector.volume = Some(Volume::new(path.clone(), self.demo));
        self.details = Some(Details {
            inspector,
            paths: vec![path],
            folders: 1,
            total: 0,
            kind: String::new(),
            modified: String::new(),
        });
    }
    pub(super) fn volume_ui(&mut self, ctx: &Context, mut d: Details) {
        let path = &d.paths[0];
        let s = &mut d.inspector;
        let volume = s.volume.as_mut().unwrap();
        volume.poll(ctx);
        if s.started.is_none() && s.stats.is_none() && !s.stopped {
            volume.poll_usage(path, ctx);
        }
        let mut manage = false;
        s.poll(path, ctx);
        let v = s.volume.as_ref().unwrap();
        let (mut close, mut native, mut refresh, mut stop, mut scan) =
            (false, false, false, false, false);
        let modal=egui::Modal::new(egui::Id::new("drive-properties"))
            .frame(Frame::popup(&ctx.style()).inner_margin(16).corner_radius(14)).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-70.).clamp(360.,594.));
            ui.spacing_mut().item_spacing.y=9.;
            ui.horizontal(|ui|{
                ui.heading("Drive Properties");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if s.sharing.page==sharing::Page::General{refresh=ui.add_enabled(v.rx.is_none() && s.started.is_none(),egui::Button::new("Refresh")).clicked();}
                    else if s.started.is_some(){stop=ui.button("Stop scan").clicked();}
                });
            });
            s.sharing.tabs(ui,false);
            egui::ScrollArea::vertical().id_salt(("volume",s.sharing.page as u8)).max_height((ctx.screen_rect().height()-188.).max(160.)).show(ui,|ui|{
                if s.sharing.page!=sharing::Page::General {
                    if s.sharing.body(ui,path,true,self.graphite,self.demo){self.cut=None;}
                    return;
                }
                ui.add(egui::Label::new(RichText::new(path.display().to_string()).color(accent()).size(16.)).wrap().selectable(true));
                if let Some(info)=&v.info {
                    card(self.graphite).show(ui,|ui|{
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui|{
                            if let Some((free,total))=info.capacity {
                                let t=v.animate.map_or(1.,|a|(a.elapsed().as_secs_f32()/0.55).min(1.));
                                ring(ui,free,total,t);
                                if t<1. {ctx.request_repaint()}
                            }
                            ui.vertical(|ui|{
                                ui.set_width(ui.available_width());
                                let title=if info.name.is_empty(){info.kind}else{&info.name};
                                ui.add(egui::Label::new(RichText::new(title).size(20.).strong()).truncate()).on_hover_text(title);
                                let fs=if info.fs.is_empty(){"Filesystem unavailable"}else{&info.fs};
                                ui.weak(format!("{}  ·  {}",info.kind,fs));
                                if let Some((free,total))=info.capacity{
                                    let (bar,_)=ui.allocate_exact_size(vec2(ui.available_width(),15.),Sense::hover());
                                    crate::progress::drive(ui,bar,free,total,accent());
                                    egui::Grid::new("volume-stats").spacing(vec2(14.,5.)).show(ui,|ui|{
                                        for (key,n) in [("Used",total-free),("Free",free),("Capacity",total)]{
                                            ui.colored_label(if key=="Used"{accent()}else{muted()},key);
                                            ui.label(if ui.clip_rect().width()<530.{bytes(n)}else{size(n)}).on_hover_text(size(n));
                                            ui.end_row();
                                        }
                                    });
                                }else{ui.weak("Capacity unavailable");}
                            });
                        });
                    });
                }else if v.rx.is_some(){ui.horizontal(|ui|{crate::progress::busy(ui);ui.label("Reading drive information…");});}
                else{ui.label("Drive unavailable or busy. Check the connection and refresh.");}
                ui.horizontal_wrapped(|ui|{
                    ui.strong("Where the space goes");
                    manage=ui.button("Index locations").clicked();
                    if let Some(start)=s.started{
                        crate::progress::busy(ui);
                        ui.weak(format!("Scanning · {}s",start.elapsed().as_secs()));
                        stop=ui.button("Stop").clicked();
                    }else if v.info.is_some(){
                        scan=ui.button(if s.stats.is_some(){"Scan again"}else{"Scan contents"}).clicked();
                    }
                });
                if !s.message.is_empty(){ui.label(&s.message);}
                if let Some(stats)=&s.stats{
                    let status=if s.stopped{"Stopped · partial"}else if s.started.is_some(){"Counting"}else{"Counted"};
                    ui.label(format!("{status}   {}  ·  {}  ·  {} skipped",bytes(stats.bytes),counts(stats),number(stats.skipped)));
                    card(self.graphite).show(ui,|ui|{ui.set_width(ui.available_width()); space_report(ui,stats,path);});
                    ui.weak("File sizes can differ from used space. Protected items and links may be skipped.");
                }else if s.stopped {ui.weak("Scan stopped before any totals were available.");}
                else if s.started.is_none(){
                    if let Some((scope,stats))=&v.indexed{
                        ui.colored_label(accent(),format!("{scope}   ·   {}",bytes(stats.bytes)));
                        ui.weak(format!("{}  ·  {} skipped",counts(stats),number(stats.skipped)));
                        card(self.graphite).show(ui,|ui|{ui.set_width(ui.available_width()); space_report(ui,stats,path);});
                        ui.weak("Logical file sizes exclude hidden items, system files and links. Refresh for the latest indexed totals.");
                    }else if v.usage_rx.is_some(){ui.weak("Reading the size index…");}
                    else if let Some(reason)=v.problem{ui.weak(reason);}
                }
            });
            ui.separator();
            ui.horizontal(|ui|{
                native=ui.button("Windows Properties…").clicked();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{close=ui.button("Close").clicked();});
            });
        });
        if s.sharing.applying() {
            self.details = Some(d);
            return;
        }
        if close || modal.should_close() {
            return;
        }
        if manage {
            self.finder.show(self.demo);
            self.finder.manage();
            return;
        }
        if native && !self.demo {
            self.shell_item(path.clone(), true, ctx);
        }
        if stop {
            s.stop_scan();
        }
        if refresh {
            self.drive_properties(path.clone());
            return;
        }
        if scan && !self.demo {
            s.message.clear();
            s.scan(path);
        }
        self.details = Some(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_volume_and_cancellable_root_scan() {
        let path = PathBuf::from(std::env::var("SystemDrive").unwrap() + r"\");
        let info = read(&path);
        let (free, total) = info.capacity.unwrap();
        assert!(total >= free && total > 0);
        assert!(!info.fs.is_empty());
        assert_eq!(info.kind, "Local disk");
        let cancelled = AtomicBool::new(false);
        let mut initial = false;
        let result = metadata::scan_live(&path, &cancelled, |s| {
            initial = s.dir;
            cancelled.store(true, Ordering::Relaxed);
        });
        assert!(initial && result.is_err(), "{:?}", result.err());
    }
    #[test]
    fn late_volume_reply_does_not_trigger_scan() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut v = Volume::new(r"Z:\".into(), true);
        v.info = None;
        v.rx = Some(rx);
        v.opened -= Duration::from_secs(9);
        let ctx = Context::default();
        v.poll(&ctx);
        assert!(tx.send(Info::default()).is_err());
        assert!(v.info.is_none() && v.rx.is_none());
    }
    #[test]
    fn drive_dialog_both_themes_at_minimum_size() {
        for graphite in [false, true] {
            let ctx = Context::default();
            view::theme(&ctx);
            view::apply_palette(&ctx, graphite);
            let mut a = App::start(&ctx, vec![HOME.into()], true);
            a.graphite = graphite;
            a.drive_properties(r"D:\".into());
            let mut draw = || {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(850., 530.))),
                        ..Default::default()
                    },
                    |ctx| a.draw(ctx),
                )
            };
            for _ in 0..3 {
                draw();
            }
            let out = draw();
            for label in [
                "Drive Properties",
                "Windows Properties…",
                "Close",
                "Refresh",
                "Capacity",
                r"D:\",
            ] {
                assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label && s.clip_rect.expand(1.).contains_rect(egui::Rect::from_min_size(t.pos,t.galley.size())))),"{label}");
            }
        }
    }
}
