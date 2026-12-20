// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{
    search::Kind,
    view::{accent, explorer, ink, muted, symbol},
    App,
};
use egui::{vec2, Context, Key, RichText, Ui};
type Reply = (u64, Vec<Hit>, Duration);
#[derive(Default)]
pub(crate) struct Finder {
    pub open: bool,
    demo: bool,
    settings: worker::Settings,
    draft: worker::Settings,
    available: Vec<crate::shell::Drive>,
    managing: bool,
    startup: bool,
    initial_startup: bool,
    input: String,
    picker: Option<crate::picker::Picker>,
    error: String,
    remote: Option<mpsc::Receiver<io::Result<worker::Answer>>>,
    unavailable: Vec<PathBuf>,
    known: Option<u64>,
    started: Option<Instant>,
    focus: bool,
    roots: Vec<PathBuf>,
    service: Option<Arc<Shared>>,
    filter: Filter,
    previous: Option<Filter>,
    pending: Option<mpsc::Receiver<Reply>>,
    hits: Vec<Hit>,
    revision: u64,
    elapsed: Duration,
    selected: usize,
    submitted: Option<Instant>,
    scroll: bool,
    syntax: bool,
    count: usize,
}
impl Drop for Finder {
    fn drop(&mut self) {
        if let Some(s) = &self.service {
            s.stop.store(true, Relaxed);
            s.generation.fetch_add(1, Relaxed);
        }
    }
}
impl Finder {
    #[cfg(any(test, feature = "capture"))]
    pub fn sample(&mut self) {
        let s = Arc::new(Shared::default());
        self.roots = vec![r"C:\".into(), r"D:\".into()];
        self.filter.text = "studio".into();
        {
            let mut db = s.data.write().unwrap();
            for (p, names) in [
                (
                    r"C:\Projects",
                    "dStudio recordings\nfStudio floor plan.pdf\nfStudio notes.docx\n",
                ),
                (
                    r"D:\Music\Sessions",
                    "fLive in Studio B.flac\nfStudio mix.wav\n",
                ),
                (r"D:\Pictures", "fStudio lighting.jpg\n"),
            ] {
                db.put(p.into(), Directory::new(Path::new(p), names.into(), 0));
            }
            self.hits = query::find(&db, &self.filter, || false);
            self.previous = Some(self.filter.clone());
        }
        self.service = Some(s);
        self.show(true);
    }
    pub fn resume(&mut self) {
        match worker::Settings::read(&worker::base()) {
            Ok(cfg) => self.install(cfg),
            Err(e) if e.kind() != io::ErrorKind::NotFound => self.error = e.to_string(),
            _ => (),
        }
    }
    pub fn drives(&mut self, drives: &[crate::shell::Drive]) {
        self.available = drives.to_owned();
    }
    fn install(&mut self, cfg: worker::Settings) {
        self.settings = cfg;
        self.roots = self.settings.roots.clone();
        self.filter.scope = None;
        self.previous = None;
        self.remote = None;
        self.hits.clear();
        self.unavailable.clear();
        self.count = 0;
        self.error.clear();
        let s = Arc::new(Shared::default());
        s.pause.store(self.settings.paused, Relaxed);
        s.status.lock().unwrap().scanning = true;
        self.service = Some(s);
        if self.settings.enabled && !self.demo {
            self.started = Some(Instant::now());
            if let Err(e) = worker::launch(&worker::base()) {
                self.error = e.to_string();
            }
        }
    }
    fn apply(&mut self, cfg: worker::Settings) {
        if self.demo {
            return;
        }
        if let Err(e) = cfg.validate() {
            self.error = e.to_string();
            return;
        }
        let change = self.managing && (!cfg.enabled || self.startup != self.initial_startup);
        if change {
            if let Err(e) = startup::set(cfg.enabled && self.startup) {
                self.error = e.to_string();
                return;
            }
        }
        if let Err(e) = cfg.save(&worker::base()) {
            if change {
                let _ = startup::set(self.initial_startup);
            }
            self.error = e.to_string();
            return;
        }
        self.install(cfg);
        self.managing = false;
        self.focus = true;
        if !self.settings.enabled {
            self.open = false;
        }
    }
    pub(crate) fn launch_query(&mut self, demo: bool, text: String) {
        self.filter = Filter {
            text,
            ..Default::default()
        };
        self.previous = None;
        self.selected = 0;
        self.hits.clear();
        self.pending = None;
        self.show(demo);
    }
    pub fn show(&mut self, demo: bool) {
        self.open = true;
        self.focus = true;
        self.demo = demo;
        self.managing = false;
        if !demo {
            self.resume();
            if !self.settings.enabled {
                self.manage();
            }
        }
    }
    pub(crate) fn manage(&mut self) {
        self.startup = self.demo || startup::enabled();
        self.initial_startup = self.startup;
        self.draft = self.settings.clone();
        if !self.demo && self.draft.roots.is_empty() {
            self.draft.roots = self
                .available
                .iter()
                .filter(|d| !d.1 && d.2.is_some())
                .map(|d| d.0.clone())
                .collect();
        }
        self.managing = true;
        self.input.clear();
    }
    fn poll(&mut self, ctx: &Context, s: &Arc<Shared>) {
        let changed = self.previous.as_ref() != Some(&self.filter);
        if changed {
            self.previous = Some(self.filter.clone());
            self.hits.clear();
            self.selected = 0;
            self.scroll = true;
            self.remote = None;
            self.submitted = None;
            self.known = None;
        }
        if let Some(rx) = self.remote.take() {
            match rx.try_recv() {
                Ok(Ok(reply)) => {
                    if reply.settings == self.settings {
                        self.error.clear();
                        self.unavailable = reply.unavailable;
                        self.count = reply.count;
                        self.known = Some(reply.revision);
                        *s.status.lock().unwrap() = reply.status;
                        if let Some(hits) = reply.hits {
                            self.elapsed = reply.elapsed;
                            self.hits = hits;
                            self.selected = self.selected.min(self.hits.len().saturating_sub(1));
                        }
                    } else {
                        self.resume();
                        if !self.settings.enabled {
                            self.manage()
                        }
                        return;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.remote = Some(rx);
                    return;
                }
                _ => {
                    self.hits.clear();
                    self.known = None;
                    self.error = "Connecting to the background index…".into();
                    if self
                        .started
                        .is_none_or(|t| t.elapsed() > Duration::from_secs(4))
                    {
                        self.resume();
                        if !self.settings.enabled {
                            self.manage()
                        } else if self.error.is_empty() {
                            self.error = "Indexer unavailable. Retrying…".into()
                        }
                        return;
                    }
                }
            }
        }
        if self
            .submitted
            .is_some_and(|t| t.elapsed() < Duration::from_millis(750))
        {
            return;
        }
        self.submitted = Some(Instant::now());
        let (tx, rx) = mpsc::channel();
        self.remote = Some(rx);
        let filter = self.filter.clone();
        let known = self.known;
        let ctx = ctx.clone();
        let shared = s.clone();
        let id = s.generation.fetch_add(1, Relaxed) + 1;
        thread::spawn(move || {
            if changed {
                thread::sleep(Duration::from_millis(18));
            }
            if shared.generation.load(Relaxed) == id
                && tx
                    .send(worker::request(&worker::base(), filter, known))
                    .is_ok()
            {
                ctx.request_repaint()
            }
        });
    }
    fn add(&mut self) {
        match worker::normalize(&self.input) {
            Ok(root) => {
                self.draft.roots.push(root);
                if let Err(e) = self.draft.validate() {
                    self.draft.roots.pop();
                    self.error = e.to_string();
                } else {
                    self.error.clear();
                    self.input.clear();
                }
            }
            Err(e) => self.error = e.to_string(),
        }
    }
    #[cfg(any(test, feature = "capture"))]
    pub fn sample_locations(&mut self) {
        self.sample();
        self.available = vec![
            (r"C:\".into(), false, Some((1, 2)), "Local Disk".into()),
            (r"D:\".into(), false, Some((1, 2)), "Media".into()),
            (r"Z:\".into(), true, None, "Team".into()),
        ];
        self.settings.roots = vec![
            r"C:\".into(),
            r"D:\Music".into(),
            r"\\studio\projects".into(),
        ];
        self.settings.enabled = true;
        self.manage();
    }
    fn locations(&mut self, ui: &mut Ui, here: Option<&Path>) -> bool {
        ui.heading("Index locations");
        ui.add_space(5.);
        if !crate::STORE_BUILD {
            ui.checkbox(&mut self.startup, "Start the indexer with Windows");
        }
        ui.weak(
            "Indexing continues after the window closes. Right-click the tray icon for controls.",
        );
        ui.weak("Select a whole drive or add specific folders. Network locations use your Windows account.");
        ui.add_space(8.);
        let height = (ui.ctx().screen_rect().height() - 330.).clamp(110., 390.);
        egui::ScrollArea::vertical()
            .max_height(height)
            .show(ui, |ui| {
                ui.label(RichText::new("Drives").strong().color(accent()));
                for (path, network, _, name) in &self.available {
                    let mut checked = self.draft.roots.contains(path);
                    let label = format!(
                        "{}    {}{}",
                        path.display(),
                        name,
                        if *network { "   ·   Network" } else { "" }
                    );
                    if ui.checkbox(&mut checked, label).changed() {
                        if checked {
                            self.draft.roots.push(path.clone())
                        } else {
                            self.draft.roots.retain(|p| p != path)
                        }
                        self.error.clear();
                    }
                }
                ui.separator();
                ui.label(RichText::new("Folders and shares").strong().color(accent()));
                let mut remove = None;
                for (i, p) in self.draft.roots.iter().enumerate() {
                    if self.available.iter().any(|d| d.0 == *p) {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        if ui.small_button("Remove").clicked() {
                            remove = Some(i)
                        }
                        ui.add(egui::Label::new(p.display().to_string()).truncate())
                            .on_hover_text(p.display().to_string());
                    });
                }
                if let Some(i) = remove {
                    self.draft.roots.remove(i);
                    self.error.clear();
                }
            });
        ui.horizontal_wrapped(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.input)
                    .desired_width((ui.available_width() - 275.).max(200.))
                    .hint_text(r"C:\Projects  or  \\server\share"),
            );
            if ui.button("Add").clicked()
                || field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
            {
                self.add()
            }
            if ui
                .add_enabled(
                    !self.demo && self.picker.is_none(),
                    egui::Button::new("Browse…"),
                )
                .clicked()
            {
                self.picker = Some(crate::picker::Picker::folder(&self.input));
            }
            if let Some(p) = here {
                if ui.button("This folder").clicked() {
                    self.input = p.display().to_string();
                    self.add();
                }
            }
        });
        ui.add_space(6.);
        ui.weak("Names, paths and folder size totals are cached locally. Offline locations retry automatically.");
        if !self.error.is_empty() {
            ui.colored_label(accent(), &self.error);
        }
        ui.separator();
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            if self.settings.enabled
                && ui
                    .button("Stop indexer")
                    .on_hover_text("Disable startup and keep saved locations")
                    .clicked()
            {
                let mut cfg = self.settings.clone();
                cfg.enabled = false;
                cfg.paused = false;
                self.apply(cfg);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if self.draft.roots.is_empty() {
                    "Clear and stop"
                } else if self.settings.enabled {
                    "Apply"
                } else {
                    "Save and start"
                };
                if ui.button(RichText::new(label).color(accent())).clicked() {
                    if !self.input.trim().is_empty() {
                        self.add();
                        if !self.input.is_empty() {
                            return;
                        }
                    }
                    let mut cfg = self.draft.clone();
                    cfg.policy.locations.retain(|p, _| cfg.roots.contains(p));
                    cfg.enabled = !cfg.roots.is_empty();
                    cfg.paused = false;
                    self.apply(cfg);
                }
                if ui.button("Cancel").clicked() {
                    self.managing = false;
                    self.error.clear();
                    close = !self.settings.enabled;
                }
            });
        });
        close
    }
    pub fn bar(ui: &mut Ui, width: f32) -> bool {
        let (r, b) = ui.allocate_exact_size(vec2(width, 34.), egui::Sense::click());
        if explorer::glass_enabled() {
            ui.painter().add(explorer::bar_surface(
                ui,
                r,
                9.,
                Some(if b.hovered() {
                    accent()
                } else {
                    explorer::BAR_EDGE
                }),
            ));
        } else {
            ui.painter().rect_filled(
                r,
                9.,
                crate::view::horizon::chrome(if b.hovered() { 240 } else { 184 }),
            );
            ui.painter().rect_stroke(
                r,
                9.,
                egui::Stroke::new(
                    1_f32,
                    if b.hovered() {
                        accent()
                    } else {
                        egui::Color32::from_white_alpha(6)
                    },
                ),
                egui::StrokeKind::Inside,
            );
        }
        if crate::view::monkey_home() {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(r.left_top() + vec2(1., 4.), vec2(3., r.height() - 8.)),
                2.,
                egui::Color32::from_rgb(148, 215, 255),
            );
        }
        symbol(
            ui,
            r.left_center() + vec2(18., 0.),
            "\u{e721}",
            15.,
            muted(),
        );
        ui.painter().text(
            r.left_center() + vec2(35., 0.),
            egui::Align2::LEFT_CENTER,
            if width > 295. {
                "Search files and folders"
            } else {
                "Search files"
            },
            egui::FontId::proportional(14.),
            muted(),
        );
        if width > 204. {
            ui.painter().text(
                r.right_center() - vec2(12., 0.),
                egui::Align2::RIGHT_CENTER,
                "Ctrl+P",
                egui::FontId::proportional(12.),
                muted(),
            );
        }
        crate::view::explorer::ring_with_radius(
            ui,
            b.id,
            r,
            b.has_focus() || b.is_pointer_button_down_on() || b.clicked(),
            9.,
        );
        b.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Search files"));
        b.on_hover_cursor(egui::CursorIcon::Text)
            .on_hover_text("Search indexed files and folders · Ctrl+P")
            .clicked()
    }
    fn update(&mut self, ctx: &Context, s: &Arc<Shared>) {
        if !self.demo {
            self.poll(ctx, s);
            return;
        }
        let changed = self.previous.as_ref() != Some(&self.filter);
        let revision = s.revision.load(Relaxed);
        if changed {
            self.previous = Some(self.filter.clone());
            self.hits.clear();
            self.selected = 0;
            self.pending = None;
            self.scroll = true;
            self.submitted = None;
            s.generation.fetch_add(1, Relaxed);
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((r, hits, t)) => {
                    self.hits = hits;
                    self.revision = r;
                    self.elapsed = t;
                    self.pending = None;
                    self.selected = self.selected.min(self.hits.len().saturating_sub(1));
                }
                Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
                _ => {}
            }
        }
        if self.filter == Filter::default() {
            return;
        }
        if self.pending.is_some()
            || (!changed
                && (self.revision == revision
                    || self
                        .submitted
                        .is_some_and(|t| t.elapsed() < Duration::from_millis(650))))
        {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.submitted = Some(Instant::now());
        let shared = s.clone();
        let filter = self.filter.clone();
        let ctx = ctx.clone();
        let id = s.generation.fetch_add(1, Relaxed) + 1;
        thread::spawn(move || {
            let cancelled = || shared.generation.load(Relaxed) != id;
            thread::sleep(Duration::from_millis(18));
            if cancelled() {
                return;
            }
            let start = Instant::now();
            let hits = query::find(&shared.data.read().unwrap(), &filter, cancelled);
            if tx.send((revision, hits, start.elapsed())).is_ok() {
                ctx.request_repaint()
            }
        });
    }
    fn draw(&mut self, ctx: &Context, here: Option<&Path>, graphite: bool) -> Option<(Hit, bool)> {
        let mut open = None;
        let mut close = false;
        let width = (ctx.screen_rect().width() - 72.).clamp(420., 810.);
        let frame = egui::Frame::popup(&ctx.style())
            .fill(if graphite {
                egui::Color32::from_rgb(28, 29, 32)
            } else {
                egui::Color32::from_rgb(18, 37, 62)
            })
            .corner_radius(if self.managing { 15 } else { 18 })
            .inner_margin(16);
        let id = egui::Id::new("orbit-index");
        let area = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                (ctx.screen_rect().width() - width - 34.) / 2.,
                8.,
            ))
            .sense(egui::Sense::hover());
        let modal = egui::Modal::new(id).area(area).frame(frame);
        let response=modal.show(ctx,|ui|{
            ui.set_width(width);if self.managing{close=self.locations(ui,here);return}
            // Frost the expanded search once, beneath the input and results.
            crate::view::floating::mark(ui);
            ui.horizontal(|ui|{
                let (r,_)=ui.allocate_exact_size(vec2(24.,36.),egui::Sense::hover());
                symbol(ui,r.center(),"\u{e721}",20.,accent());
                let mut editor=egui::TextEdit::singleline(&mut self.filter.text);
                if explorer::glass_enabled(){editor=editor.background_color(egui::Color32::from_rgba_unmultiplied(10,20,40,130));}
                let field=ui.add_sized([width-140.,38.],editor.font(egui::FontId::proportional(17.)).hint_text("Search names, drives and folders").margin(vec2(10.,7.)));
                if self.focus{field.request_focus();self.focus=false;}
                crate::view::explorer::edit_ring(ui,&field,vec2(10.,7.));
                if ui.button("Clear").clicked(){self.filter=Filter::default();self.focus=true;}
                if ui.button("×").on_hover_text("Close · Esc").clicked(){close=true;}
            });
            ui.add_space(5.);
            ui.horizontal_wrapped(|ui|{
                egui::ComboBox::from_id_salt("scope").width(151.).selected_text(self.filter.scope.as_deref().map_or_else(||"All locations".to_string(),model::label)).show_ui(ui,|ui|{
                    ui.selectable_value(&mut self.filter.scope,None,"All locations");
                    if let Some(p)=here.filter(|p|self.roots.iter().any(|r|p.starts_with(r))){
                        ui.selectable_value(&mut self.filter.scope,Some(p.to_owned()),"Current folder").on_hover_text(p.display().to_string());
                    }
                    for root in &self.roots{ui.selectable_value(&mut self.filter.scope,Some(root.clone()),root.display().to_string());}
                });
                egui::ComboBox::from_id_salt("kind").width(120.).selected_text(self.filter.kind.label()).show_ui(ui,|ui|{
                    for kind in [Kind::All,Kind::Files,Kind::Folders,Kind::Images,Kind::Documents,Kind::Audio,Kind::Video,Kind::Archives]{ui.selectable_value(&mut self.filter.kind,kind,kind.label());}
                });
                ui.add(egui::TextEdit::singleline(&mut self.filter.folder).desired_width(155.).hint_text("Folder or path")).on_hover_text("Include subfolders of a path or match part of a folder name");
                ui.add(egui::TextEdit::singleline(&mut self.filter.extension).desired_width(110.).hint_text("Ext.  pdf, docx"));
                if ui.button("Locations").clicked(){self.manage();}
                if ui.selectable_label(self.syntax,"Examples").clicked(){self.syntax = !self.syntax;}
            });
            if self.syntax||self.filter==Filter::default(){
                ui.add_space(6.);
                ui.horizontal_wrapped(|ui|{
                    for sample in ["folder: downloads","ext:pdf;docx","file: !tmp",r#"path:"C:\Users" ext:jpg"#,"drive:c,d"]{
                        if ui.small_button(sample).clicked(){self.filter=Filter{text:sample.into(),..Default::default()};self.focus=true;self.syntax=false;}
                    }
                });
            }
            ui.separator();
            let Some(s)=self.service.clone() else{ui.weak("Waiting for fixed local drives…");return};
            self.update(ctx,&s);
            ctx.request_repaint_after(Duration::from_millis(250));
            let status=s.status.lock().unwrap().clone();
            let paused=s.pause.load(Relaxed);
            if self.demo{self.count=s.data.read().unwrap().count;}
            let count=self.count;
            ui.horizontal(|ui|{
                let label=if paused{"Paused"}else if status.scanning{"Indexing"}else{"Indexed"};
                ui.label(RichText::new(format!("{label}  {count} items")).color(accent()).strong());
                if status.skipped>0{ui.weak(format!("{} skipped",status.skipped));}
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if ui.small_button("Rebuild").clicked(){let mut cfg=self.settings.clone();cfg.paused=false;cfg.rebuild=cfg.rebuild.wrapping_add(1);self.apply(cfg);}
                    if ui.small_button(if paused{"Resume"}else{"Pause"}).clicked(){let mut cfg=self.settings.clone();cfg.paused = !paused;self.apply(cfg);}
                });
            });
            if !self.error.is_empty(){ui.colored_label(accent(),&self.error);}
if !self.unavailable.is_empty(){ui.weak(format!("{} unavailable · retrying",self.unavailable.len())).on_hover_text(self.unavailable.iter().map(|p|p.display().to_string()).collect::<Vec<_>>().join("\n"));}
            if status.scanning {
                crate::progress::bar(ui, if paused {"Paused"} else {"Indexing"}, 0, 0, !paused);
            }
            if !status.warning.is_empty(){ui.weak(status.warning);}
            if status.unwatched>0{ui.weak(format!("{} drive(s) require periodic refresh",status.unwatched));}
            if self.filter==Filter::default(){
                ui.add_space(12.);
                ui.label("Search by name in selected locations. Hidden, system and linked entries are skipped.");
                ui.weak("Names and paths stay on this PC. Choose a drive or file type to narrow results.");
                return
            }
            let n=self.hits.len();
            if n==0{
                ui.weak(if self.pending.is_some()||self.remote.is_some()&&self.known.is_none(){"Searching…"}else if status.scanning{"No matches yet. Results update as indexing continues."}else{"No matches. Try fewer filters."});
                return
            }
            ui.weak(format!("{}{} results   ·   {:.1} ms   ·   Enter to locate   ·   Ctrl+Enter for parent",if n==query::LIMIT{"First "}else{""},n,self.elapsed.as_secs_f64()*1000.));
            let dy=ctx.input(|i|i.key_pressed(egui::Key::ArrowDown) as isize-i.key_pressed(egui::Key::ArrowUp) as isize);
            if dy!=0{self.selected=self.selected.saturating_add_signed(dy).min(n-1);self.scroll=true;self.focus=true;}
            if ctx.input(|i|i.key_pressed(Key::Enter)){open=Some((self.hits[self.selected].clone(),ctx.input(|i|i.modifiers.ctrl)));}
            let height=(ctx.screen_rect().height()-287.).clamp(115.,455.).min(n as f32*54.);
            let mut list=egui::ScrollArea::vertical().min_scrolled_height(height).max_height(height).auto_shrink([false,true]);
            ui.spacing_mut().item_spacing.y=2.;
            if std::mem::take(&mut self.scroll){list=list.vertical_scroll_offset((self.selected as f32*54.-height*0.45).max(0.));}
            let terms=query::highlight_terms(&self.filter);
            list.show_rows(ui,52.,n,|ui,range|for j in range{
                let h=&self.hits[j];
                let (r,b)=ui.allocate_exact_size(vec2(width-14.,52.),egui::Sense::click());
                if b.hovered()||j==self.selected{ui.painter().rect_filled(r,8.,if j==self.selected{accent().gamma_multiply(0.13)}else{egui::Color32::from_white_alpha(13)});}
                let ext=h.path.extension().and_then(|e|e.to_str()).unwrap_or_default().to_ascii_lowercase();
                let (glyph,tint)=if h.dir{("\u{e8b7}",egui::Color32::GOLD)}
                    else if Kind::Images.matches(false,&ext){("\u{eb9f}",egui::Color32::from_rgb(204,146,224))}
                    else if Kind::Audio.matches(false,&ext){("\u{e8d6}",egui::Color32::from_rgb(75,211,183))}
                    else if Kind::Video.matches(false,&ext){("\u{e714}",egui::Color32::LIGHT_RED)}
                    else{("\u{e8a5}",ink())};
                symbol(ui,r.left_center()+vec2(19.,0.),glyph,21.,tint);
                let painter=ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                let name=model::label(&h.path);
                b.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,true,j==self.selected,h.path.display().to_string()));
                let job=crate::matches::job(&name,&terms,egui::FontId::proportional(15.),ink());
                painter.galley(r.left_top()+vec2(40.,6.),ui.fonts(|f| f.layout_job(job)),ink());
                painter.text(r.left_top()+vec2(40.,28.),egui::Align2::LEFT_TOP,h.path.parent().unwrap_or(&h.path).display().to_string(),egui::FontId::proportional(13.),muted());
                let b=if h.path.as_os_str().len()>85{b.on_hover_text(h.path.display().to_string())}else{b};
                if b.clicked(){open=Some((h.clone(),ctx.input(|i|i.modifiers.ctrl)));}
            });
        });
        if response.should_close() || close || open.is_some() {
            self.open = false;
        }
        open
    }
}
impl App {
    pub(crate) fn indexed_ui(&mut self, ctx: &Context) {
        if self.finder.picker.is_some() {
            if let Some(dir) = crate::picker::Picker::show(
                &mut self.finder.picker,
                ctx,
                &self.tabs[self.panes[self.active]].at,
                &self.favorites.pins,
                &self.drives,
            ) {
                self.finder.input = dir.display().to_string();
                self.finder.add();
            }
            return;
        }
        let i = self.panes[self.active];
        let t = &self.tabs[i];
        if let Some((hit, parent)) =
            self.finder
                .draw(ctx, (!t.home()).then_some(t.at.as_path()), self.graphite)
        {
            let reveal = parent || !hit.dir;
            let dest = if reveal {
                hit.path.parent().unwrap_or(&hit.path).to_owned()
            } else {
                hit.path.clone()
            };
            self.tabs[i].query.clear();
            self.go(i, dest, model::Nav::Open, ctx);
            if reveal {
                self.tabs[i].locate = Some(hit.path);
            }
        }
    }
}

#[test]
fn picker_adds_only_to_index_draft() {
    let ctx = Context::default();
    crate::view::theme(&ctx);
    let mut a = App::start(&ctx, vec![crate::HOME.into()], true);
    let dir = std::env::current_dir().unwrap();
    a.finder.managing = true;
    a.finder.input = dir.display().to_string();
    a.finder.demo = false;
    a.finder.draft.roots.clear();
    let saved = a.finder.settings.roots.clone();
    for label in ["Browse…", "src", "Select folder"] {
        crate::picker::click(&ctx, |ctx| a.indexed_ui(ctx), label);
    }
    assert_eq!(a.finder.draft.roots, vec![dir.join("src")]);
    assert_eq!(a.finder.settings.roots, saved);
}
