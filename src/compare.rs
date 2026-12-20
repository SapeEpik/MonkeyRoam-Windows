// SPDX-License-Identifier: MPL-2.0
//! Read-only recursive comparison. Linked navigation maps paths relative to
//! two fixed roots, independently of comparison results or file transfers.
use super::{bytes, model, send, App, Msg, Nav};
use eframe::egui::{self, Context, RichText};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    mpsc, Arc,
};
use std::time::Duration;

const LIMIT: usize = 50_000;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Left,
    Right,
    Type,
    Size,
    Date,
    Content,
    Same,
    Folder,
    Problem,
}
impl State {
    fn caption(self, hash: bool) -> &'static str {
        match self {
            State::Left => "Left only",
            State::Right => "Right only",
            State::Type => "Type differs",
            State::Size => "Size differs",
            State::Date => "Time differs",
            State::Content => "Content differs",
            State::Same if hash => "SHA-256 match",
            State::Same => "Metadata match",
            State::Folder => "Both folders",
            State::Problem => "Cannot compare",
        }
    }
    fn different(self) -> bool {
        !matches!(self, Self::Same | Self::Folder)
    }
}
struct Row {
    path: PathBuf,
    state: State,
    detail: String,
}
#[derive(Default)]
struct Results {
    rows: Vec<Row>,
    diff: Vec<usize>,
    issues: usize,
    ignored: usize,
}
impl Results {
    fn push(&mut self, path: PathBuf, state: State, detail: String) {
        if state.different() {
            self.diff.push(self.rows.len());
        }
        if state == State::Problem {
            self.issues += 1;
        }
        self.rows.push(Row {
            path,
            state,
            detail,
        });
    }
}

#[derive(Default)]
struct Signals {
    stop: AtomicBool,
    seen: AtomicUsize,
}
impl Signals {
    fn check(&self) -> io::Result<()> {
        if self.stop.load(Relaxed) {
            Err(io::ErrorKind::Interrupted.into())
        } else {
            Ok(())
        }
    }
    fn step(&self) -> io::Result<()> {
        self.check()?;
        if self.seen.fetch_add(1, Relaxed) >= LIMIT {
            return Err(io::Error::other(
                "Comparison limited to 50,000 entries across both sides. Choose smaller folders.",
            ));
        }
        Ok(())
    }
}
fn ordinary_folder(path: &Path) -> io::Result<()> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(io::Error::other(
            "Choose an absolute folder without .. segments.",
        ));
    }
    let mut current = PathBuf::new();
    for part in path.components() {
        current.push(part);
        if matches!(part, Component::Normal(_)) {
            let m = fs::symlink_metadata(&current)?;
            if !m.is_dir() || m.file_attributes() & 0x400 != 0 {
                return Err(io::Error::other(
                    "Link, junction or non-folder encountered.",
                ));
            }
        }
    }
    Ok(())
}

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    dir: bool,
    size: u64,
    time: u64,
}
impl Entry {
    fn summary(&self) -> String {
        if self.dir {
            return "Folder".into();
        }
        let seconds = (self.time / 10_000_000) as i64 - 11_644_473_600;
        let date = chrono::DateTime::from_timestamp(seconds, 0)
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_default();
        format!("{} · {date}", bytes(self.size))
    }
    fn digest(&self, signals: &Signals) -> io::Result<[u8; 32]> {
        signals.check()?;
        ordinary_folder(self.path.parent().unwrap())?;
        let mut f = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .custom_flags(0x00200000)
            .open(&self.path)?;
        let m = f.metadata()?;
        if m.file_attributes() & 0x400 != 0
            || !m.is_file()
            || m.len() != self.size
            || m.last_write_time() != self.time
        {
            return Err(io::Error::other("File changed during scan."));
        }
        let mut sha = Sha256::new();
        let mut buf = vec![0u8; 128 * 1024];
        loop {
            signals.check()?;
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            sha.update(&buf[..n]);
        }
        Ok(sha.finalize().into())
    }
}
fn classify(l: &Entry, r: &Entry, hash: bool, s: &Signals) -> io::Result<State> {
    if l.dir != r.dir {
        return Ok(State::Type);
    }
    if l.dir {
        return Ok(State::Folder);
    }
    if l.size != r.size {
        return Ok(State::Size);
    }
    if hash {
        if l.digest(s)? != r.digest(s)? {
            return Ok(State::Content);
        }
    } else if l.time != r.time {
        return Ok(State::Date);
    }
    Ok(State::Same)
}

fn scan(pair: &[PathBuf; 2], hash: bool, s: &Signals) -> io::Result<Results> {
    let mut results = Results::default();
    let mut todo = vec![(PathBuf::new(), Some(pair[0].clone()), Some(pair[1].clone()))];
    while let Some((relative, left, right)) = todo.pop() {
        s.check()?;
        let mut entries: BTreeMap<String, ([Option<Entry>; 2], bool)> = BTreeMap::new();
        let mut trouble = None;
        for (side, path) in [left, right].into_iter().enumerate() {
            let Some(dir) = path else { continue };
            let listing = match ordinary_folder(&dir).and_then(|_| fs::read_dir(&dir)) {
                Ok(rows) => rows,
                Err(e) => {
                    trouble = Some(format!("{} · {e}", dir.display()));
                    break;
                }
            };
            for file in listing {
                s.step()?;
                let (path, m) = match file.and_then(|f| Ok((f.path(), f.metadata()?))) {
                    Ok(v) => v,
                    Err(e) => {
                        trouble = Some(format!("{} · {e}", dir.display()));
                        break;
                    }
                };
                if m.file_attributes() & 0x402 != 0
                    || path
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(".orbit-")
                        && path.extension().is_some_and(|e| e == "partial")
                {
                    results.ignored += 1;
                    continue;
                }
                let key = path.file_name().unwrap().to_string_lossy().to_uppercase();
                let (sides, conflict) = entries.entry(key).or_default();
                if sides[side].is_some() {
                    *conflict = true;
                }
                sides[side] = Some(Entry {
                    path,
                    dir: m.is_dir(),
                    size: m.len(),
                    time: m.last_write_time(),
                });
            }
            if trouble.is_some() {
                break;
            }
        }
        if let Some(err) = trouble {
            // Never classify data under an unreadable folder as missing.
            if relative.as_os_str().is_empty() {
                return Err(io::Error::other(err));
            }
            results.push(relative, State::Problem, err);
            continue;
        }
        for (_, ([left, right], conflict)) in entries {
            s.check()?;
            let name = left
                .as_ref()
                .or(right.as_ref())
                .unwrap()
                .path
                .file_name()
                .unwrap();
            let path = relative.join(name);
            if conflict {
                results.push(path, State::Problem, "Ambiguous filename casing".into());
                continue;
            }
            let (state, detail) = match (&left, &right) {
                (Some(l), Some(r)) => match classify(l, r, hash, s) {
                    Ok(status) => (
                        status,
                        format!("Left: {}    Right: {}", l.summary(), r.summary()),
                    ),
                    Err(e) => {
                        s.check()?;
                        (State::Problem, e.to_string())
                    }
                },
                (Some(l), None) => (State::Left, l.summary()),
                (None, Some(r)) => (State::Right, r.summary()),
                _ => unreachable!(),
            };
            let ldir = left.filter(|x| x.dir).map(|x| x.path);
            let rdir = right.filter(|x| x.dir).map(|x| x.path);
            if ldir.is_some() || rdir.is_some() {
                todo.push((path.clone(), ldir, rdir));
            }
            results.push(path, state, detail);
        }
    }
    s.check()?;
    Ok(results)
}

struct Running {
    signals: Arc<Signals>,
    rx: mpsc::Receiver<io::Result<Results>>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.signals.stop.store(true, Relaxed);
    }
}
struct Link {
    tabs: [usize; 2],
    roots: [PathBuf; 2],
    mirror: Option<(usize, PathBuf, u64)>,
}
#[derive(Default)]
pub(super) struct Compare {
    pub(super) open: bool,
    link: Option<Link>,
    paths: [PathBuf; 2],
    hash: bool,
    show_all: bool,
    status: String,
    results: Results,
    running: Option<Running>,
}
impl Compare {
    pub(super) fn synced(&self) -> bool {
        self.link.is_some()
    }
    pub(super) fn remap_link(&mut self, panes: &[usize]) {
        if let (Some(link), [a, b]) = (&mut self.link, panes) {
            if let Some((i, _, _)) = &mut link.mirror {
                *i = if *i == link.tabs[0] { *a } else { *b };
            }
            link.tabs = [*a, *b];
        }
    }
    pub(super) fn unlink(&mut self) {
        self.link = None;
    }
    fn start(&mut self, ctx: &Context) {
        self.running = None;
        self.results = Results::default();
        let signals = Arc::new(Signals::default());
        let control = signals.clone();
        let hash = self.hash;
        let paths = self.paths.clone();
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        match std::thread::Builder::new()
            .name("orbit-compare".into())
            .spawn(move || {
                let result = scan(&paths, hash, &control);
                let _ = tx.send(result);
                wake.request_repaint();
            }) {
            Ok(_) => {
                self.running = Some(Running { signals, rx });
                self.status = "Comparing…".into();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    fn poll(&mut self, ctx: &Context) {
        let Some(run) = &self.running else { return };
        match run.rx.try_recv() {
            Ok(Ok(data)) => {
                self.running = None;
                self.status = format!(
                    "{} entries · {} differences · {} issues · {} excluded",
                    data.rows.len(),
                    data.diff.len() - data.issues,
                    data.issues,
                    data.ignored
                );
                self.results = data;
            }
            Ok(Err(e)) => {
                self.running = None;
                self.status = e.to_string();
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.running = None;
                self.status = "Comparison interrupted.".into();
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.status = format!(
                    "Comparing… {} entries scanned",
                    run.signals.seen.load(Relaxed)
                );
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }
}

impl App {
    fn comparison_pair(&self) -> Option<[PathBuf; 2]> {
        let [a, b] = self.panes.as_slice() else {
            return None;
        };
        if a == b {
            return None;
        }
        let paths = [self.tabs.get(*a)?, self.tabs.get(*b)?];
        if paths
            .iter()
            .any(|t| t.pending.is_some() || t.home() || t.unavailable)
        {
            return None;
        }
        Some(paths.map(|t| t.at.clone()))
    }
    pub(super) fn open_compare(&mut self, ctx: &Context) {
        let Some(paths) = self.comparison_pair() else {
            self.notice = "Open a folder in each split pane before comparing.".into();
            return;
        };
        self.compare.paths = paths;
        self.compare.open = true;
        self.compare.start(ctx);
    }
    pub(super) fn toggle_sync(&mut self) {
        if self.compare.synced() {
            self.unlink_panes();
            self.notice = "Panes unlinked.".into();
            return;
        }
        let Some(roots) = self.comparison_pair() else {
            self.notice = "Open a folder in each split pane before linking.".into();
            return;
        };
        self.compare.link = Some(Link {
            tabs: [self.panes[0], self.panes[1]],
            roots,
            mirror: None,
        });
        self.notice =
            "Linked navigation follows matching subfolders. Leaving either root unlinks the panes."
                .into();
    }
    pub(super) fn sync_failed(&mut self, id: u64) {
        if self
            .compare
            .link
            .as_ref()
            .and_then(|l| l.mirror.as_ref())
            .is_some_and(|(_, _, pending)| *pending == id)
        {
            self.unlink_panes();
        }
    }
    pub(super) fn sync_navigation(&mut self, i: usize, p: &Path, nav: Nav, ctx: &Context) {
        if matches!(nav, Nav::Initial | Nav::Refresh) {
            return;
        }
        let Some(link) = &mut self.compare.link else {
            return;
        };
        if self.panes.as_slice() != link.tabs {
            self.unlink_panes();
            return;
        }
        let Some(side) = link.tabs.iter().position(|&n| n == i) else {
            return;
        };
        if let Some((tab, target, _)) = link.mirror.clone() {
            // A successful mirrored arrival is terminal. Simultaneous manual
            // navigation takes priority over an outstanding mirror.
            if tab == i && target == p {
                link.mirror = None;
                return;
            }
            self.unlink_panes();
            self.notice = "Panes unlinked after concurrent navigation.".into();
            return;
        }
        let Ok(tail) = p.strip_prefix(&link.roots[side]) else {
            self.unlink_panes();
            self.notice = "Panes unlinked outside the paired folders.".into();
            return;
        };
        if tail
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        {
            self.unlink_panes();
            self.notice = "Panes unlinked for an indirect path.".into();
            return;
        }
        let j = link.tabs[1 - side];
        let peer = &mut self.tabs[j];
        if peer.pending.is_some() || peer.unavailable {
            self.unlink_panes();
            self.notice = "Panes unlinked while the other folder was busy.".into();
            return;
        }
        let mut target = link.roots[1 - side].clone();
        if !tail.as_os_str().is_empty() {
            target.push(tail);
        }
        if peer.at == target {
            return;
        }
        let peer_nav = match nav {
            Nav::Back if peer.back.last() == Some(&target) => Nav::Back,
            Nav::Forward if peer.forward.last() == Some(&target) => Nav::Forward,
            _ => Nav::Open,
        };
        self.serial += 1;
        let id = self.serial;
        let slot = if crate::browse::remote(&target, &self.drives)
            || crate::browse::remote(p, &self.drives)
        {
            let Some(slot) = self.listings.reserve() else {
                self.unlink_panes();
                self.notice = "Network busy. Panes unlinked.".into();
                return;
            };
            peer.request = Some(crate::browse::Request::new(
                id,
                target.clone(),
                peer_nav,
                false,
            ));
            ctx.request_repaint_after(Duration::from_millis(250));
            Some(slot)
        } else {
            peer.request = None;
            None
        };
        peer.retry = None;
        peer.pending = Some(id);
        peer.scan = None;
        link.mirror = Some((j, target.clone(), id));
        let source = p.to_owned();
        let sort = (peer.sort, peer.reverse);
        send(self.tx.clone(), ctx.clone(), move || {
            let rows = ordinary_folder(&source)
                .and_then(|_| ordinary_folder(&target))
                .and_then(|_| model::list(&target))
                .map_err(|e| format!("Panes unlinked. {e}"));
            drop(slot);
            Msg::Listed(
                id,
                target,
                peer_nav,
                rows.map(|r| crate::model::Listing::prepare(r, sort)),
            )
        });
    }
    pub(super) fn compare_ui(&mut self, ctx: &Context) {
        if !self.compare.open {
            return;
        }
        let mut close = false;
        let mut toggle = false;
        let cmp = &mut self.compare;
        cmp.poll(ctx);
        let modal=egui::Modal::new(egui::Id::new("orbit-compare")).show(ctx,|ui|{
        ui.set_width((ctx.screen_rect().width()-60.).clamp(380.,790.));
        ui.horizontal(|ui|{
            ui.heading("Compare folders");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                close=ui.button("Close").clicked();
                toggle=ui.selectable_label(cmp.synced(),if cmp.synced(){"Unlink panes"}else{"Link panes"}).on_hover_text("Follow matching subfolders without transferring files").clicked();
            });
        });
        for (title,p) in ["Left","Right"].into_iter().zip(&cmp.paths){
            let path=p.display().to_string();
            ui.add(egui::Label::new(format!("{title}   ·   {path}")).truncate()).on_hover_text(path);
        }
        ui.horizontal_wrapped(|ui|{
            let changed=ui.checkbox(&mut cmp.hash,"Verify with SHA-256").changed();
            ui.checkbox(&mut cmp.show_all,"Show matches");
            let mut refresh=false;
            if cmp.running.is_some(){
                crate::progress::busy(ui);
                if ui.button("Cancel").clicked(){cmp.running=None;cmp.status="Cancelled".into();}
            }else{refresh=ui.button("Compare again").clicked();}
            if changed||refresh{cmp.start(ctx);}
        });
        ui.weak(if cmp.hash{"Compares file contents, ignoring timestamps. Hidden items, links and alternate streams are excluded."}else{"Compares file size and modification time. Hidden items and links are excluded."});
        ui.add(egui::Label::new(RichText::new(&cmp.status).strong()).truncate()).on_hover_text(&cmp.status);
        ui.separator();
        let data=&cmp.results;
        let count=if cmp.show_all{data.rows.len()}else{data.diff.len()};
        egui::ScrollArea::vertical().max_height((ctx.screen_rect().height()-252.).clamp(100.,390.)).auto_shrink([false,false]).show_rows(ui,40.,count,|ui,range|{
           for ix in range{
              let row=&data.rows[if cmp.show_all{ix}else{data.diff[ix]}];
              ui.allocate_ui(egui::vec2(ui.available_width(),40.),|ui|{
                 ui.horizontal(|ui|{
                    let status=row.state.caption(cmp.hash);
                    let text=RichText::new(status);
                    let text=if row.state==State::Problem{text.color(ui.visuals().warn_fg_color)}else if row.state.different(){text.strong()}else{text.weak()};
                    ui.add_sized([144.,36.],egui::Label::new(text));
                    ui.vertical(|ui|{
                       let path=row.path.display().to_string();
                       ui.add(egui::Label::new(&path).truncate()).on_hover_text(path);
                       ui.add(egui::Label::new(RichText::new(&row.detail).small().weak()).truncate()).on_hover_text(&row.detail);
                    });
                 });
              });
           }
        });
    });
        if close || modal.should_close() {
            cmp.open = false;
            cmp.running = None;
            cmp.results = Results::default();
        }
        if toggle {
            self.toggle_sync();
        }
    }
}

impl App {
    pub(super) fn unlink_panes(&mut self) {
        if let Some((tab, _, pending)) = self.compare.link.as_ref().and_then(|l| l.mirror.as_ref())
        {
            if let Some(t) = self
                .tabs
                .get_mut(*tab)
                .filter(|t| t.pending == Some(*pending))
            {
                t.pending = None;
                t.request = None;
            }
        }
        self.compare.unlink();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    struct Pair([PathBuf; 2]);
    impl Pair {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let id = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let base = std::env::temp_dir().join(format!(
                "OrbitCompare-{}-{id}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Relaxed)
            ));
            fs::create_dir(&base).unwrap();
            let pair = [base.join("left"), base.join("right")];
            for p in &pair {
                fs::create_dir(p).unwrap();
                fs::create_dir(p.join("sub")).unwrap();
            }
            Self(pair)
        }
        fn app(&self, ctx: &Context) -> App {
            let mut app = App::start(ctx, vec![model::HOME.into()], true);
            app.tabs = self.0.iter().cloned().map(model::Tab::new).collect();
            app.panes = vec![0, 1];
            app.toggle_sync();
            app
        }
    }
    impl Drop for Pair {
        fn drop(&mut self) {
            fs::remove_dir_all(self.0[0].parent().unwrap()).unwrap();
        }
    }
    fn drain(app: &mut App, ctx: &Context) {
        let start = Instant::now();
        while app.tabs.iter().any(|t| t.pending.is_some()) {
            app.process(ctx);
            assert!(start.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn narrow_modal_shows_results_and_closes_with_escape() {
        let pair = Pair::new();
        let ctx = Context::default();
        let mut app = pair.app(&ctx);
        fs::write(pair.0[0].join("one side.txt"), "abc").unwrap();
        app.open_compare(&ctx);
        let until = Instant::now() + Duration::from_secs(8);
        while app.compare.running.is_some() {
            app.compare.poll(&ctx);
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(app.compare.results.diff.len(), 1);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 530.));
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        for _ in 0..3 {
            let _ = ctx.run(input.clone(), |ctx| app.compare_ui(ctx));
        }
        assert!(screen.contains_rect(
            ctx.memory(|m| m.area_rect(egui::Id::new("orbit-compare")))
                .unwrap()
        ));
        input.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        });
        let _ = ctx.run(input, |ctx| app.compare_ui(ctx));
        assert!(!app.compare.open && app.compare.results.rows.is_empty());
    }

    #[test]
    fn nested_comparison_and_ambiguous_metadata() {
        let pair = Pair::new();
        let [a, b] = &pair.0;
        let left = a.join("sub/same-size.txt");
        let right = b.join("sub/same-size.txt");
        fs::write(&left, b"abc").unwrap();
        fs::write(&right, b"xyz").unwrap();
        let stamp = fs::metadata(&left).unwrap().modified().unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&right)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        fs::write(a.join("unique-left"), b"1").unwrap();
        fs::write(b.join("unique-right"), b"2").unwrap();
        fs::create_dir(a.join("type")).unwrap();
        fs::write(b.join("type"), b"conflict").unwrap();
        fs::write(a.join("different"), b"1").unwrap();
        fs::write(b.join("different"), b"22").unwrap();
        for p in &pair.0 {
            fs::write(p.join("identical"), "matched").unwrap();
        }
        let fast = scan(&pair.0, false, &Signals::default()).unwrap();
        assert!(fast
            .rows
            .iter()
            .any(|r| r.path.ends_with("same-size.txt") && r.state == State::Same));
        let full = scan(&pair.0, true, &Signals::default()).unwrap();
        assert_eq!(full.diff.len(), 5);
        for expected in [
            State::Left,
            State::Right,
            State::Size,
            State::Content,
            State::Type,
            State::Folder,
            State::Same,
        ] {
            assert!(
                full.rows.iter().any(|r| r.state == expected),
                "{expected:?}"
            );
        }
    }
    #[test]
    fn unavailable_root_and_locked_file_are_never_matches() {
        let pair = Pair::new();
        for p in &pair.0 {
            fs::write(p.join("locked"), "data").unwrap();
        }
        let handle = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(pair.0[0].join("locked"))
            .unwrap();
        let full = scan(&pair.0, true, &Signals::default()).unwrap();
        assert_eq!(full.issues, 1);
        drop(handle);
        fs::remove_dir_all(&pair.0[1]).unwrap();
        assert!(scan(&pair.0, false, &Signals::default()).is_err());
    }
    #[test]
    fn cancelling_worker_disconnects_stale_results() {
        let pair = Pair::new();
        let ctx = Context::default();
        let mut cmp = Compare {
            paths: pair.0.clone(),
            ..Default::default()
        };
        cmp.start(&ctx);
        let flag = cmp.running.as_ref().unwrap().signals.clone();
        cmp.running = None;
        assert!(flag.stop.load(Relaxed));
        assert!(scan(&pair.0, true, &flag).is_err());
        cmp.poll(&ctx);
        assert!(cmp.results.rows.is_empty());
    }
    #[test]
    fn paired_navigation_mirrors_once_in_both_directions() {
        let pair = Pair::new();
        let ctx = Context::default();
        let mut app = pair.app(&ctx);
        let start = app.serial;
        app.go(0, pair.0[0].join("sub"), Nav::Open, &ctx);
        drain(&mut app, &ctx);
        assert_eq!(app.serial, start + 2);
        assert_eq!(app.tabs[1].at, pair.0[1].join("sub"));
        app.go(1, pair.0[1].clone(), Nav::Back, &ctx);
        drain(&mut app, &ctx);
        assert_eq!(app.serial, start + 4);
        assert_eq!(app.tabs[0].at, pair.0[0]);
        assert!(app.compare.synced());
        assert_eq!(app.tabs[0].forward, vec![pair.0[0].join("sub")]);
    }
    #[test]
    fn missing_counterpart_stops_link_without_changing_other_pane() {
        let pair = Pair::new();
        let ctx = Context::default();
        let mut app = pair.app(&ctx);
        let only = pair.0[0].join("unique");
        fs::create_dir(&only).unwrap();
        app.go(0, only.clone(), Nav::Open, &ctx);
        drain(&mut app, &ctx);
        assert!(!app.compare.synced());
        assert_eq!(app.tabs[0].at, only);
        assert_eq!(app.tabs[1].at, pair.0[1]);
        assert!(app.notice.contains("unlinked"));
    }
    #[test]
    fn linked_navigation_stays_below_roots_and_unlink_cancels_pending() {
        let pair = Pair::new();
        let ctx = Context::default();
        let mut app = pair.app(&ctx);
        app.sync_navigation(0, &pair.0[0].join("sub"), Nav::Open, &ctx);
        assert!(app.tabs[1].pending.is_some());
        app.unlink_panes();
        assert!(app.tabs[1].pending.is_none());
        app.toggle_sync();
        app.sync_navigation(0, &pair.0[0].join("../right"), Nav::Open, &ctx);
        assert!(!app.compare.synced());
        assert!(app.tabs[1].pending.is_none());
    }
}
