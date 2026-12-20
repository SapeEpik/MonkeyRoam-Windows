// SPDX-License-Identifier: MPL-2.0
//! Device files are session objects, not local paths. Only explicit opens launch an app.
use super::*;
use crate::{desktop, document, media, music};
use std::{
    collections::HashMap,
    fs,
    sync::Mutex,
    time::{Instant, SystemTime},
};
const MIB: u64 = 1024 * 1024;
pub(crate) struct Local {
    pub(super) path: PathBuf,
    original: Option<(u64, SystemTime)>,
}
impl Drop for Local {
    fn drop(&mut self) {
        // Never remove a user's edits or recursively delete an application's side files.
        if let Some(stamp) = self.original {
            if fs::symlink_metadata(&self.path)
                .ok()
                .and_then(|m| Some((m.len(), m.modified().ok()?)))
                != Some(stamp)
            {
                return;
            }
        }
        let _ = fs::remove_file(&self.path);
        if let Some(dir) = self.path.parent() {
            let _ = fs::remove_dir(dir);
        }
    }
}
fn stage(source: &impl Source, item: &Item, job: &Job) -> Result<Arc<Local>> {
    job.check()?;
    model::validate_leaf(&item.name).map_err(error)?;
    let size = item
        .size
        .filter(|_| !item.folder)
        .ok_or_else(|| error("Missing file size"))?;
    let base = std::env::temp_dir();
    transfer::checked(&base)?;
    if !crate::live::local(&base)? {
        return Err(error(
            "A local temporary folder is required for device previews",
        ));
    }
    transfer::require_space(&base, size, transfer::available(&base))?;
    let dir = base.join(format!(
        "MonkeyRoam-{:032x}",
        unsafe { windows::Win32::System::Com::CoCreateGuid()? }.to_u128()
    ));
    fs::create_dir(&dir)?;
    let mut local = Local {
        path: dir.join(&item.name),
        original: None,
    };
    let _guard = transfer::pin_dir(&dir)?;
    let mut out = File::create_new(&local.path)?;
    job.total.store(size, Relaxed);
    copy_stream(source.reader(&item.id)?, &mut out, size, job)?;
    drop(out);
    let mut zone = local.path.as_os_str().to_owned();
    zone.push(":Zone.Identifier");
    fs::write(PathBuf::from(zone), b"[ZoneTransfer]\r\nZoneId=3\r\n")?;
    local.original = Some((size, local.path.metadata()?.modified()?));
    Ok(Arc::new(local))
}
fn picture(ext: &str) -> bool {
    matches!(
        ext,
        "jpg"
            | "jpeg"
            | "png"
            | "webp"
            | "gif"
            | "bmp"
            | "heic"
            | "heif"
            | "avif"
            | "ico"
            | "tif"
            | "tiff"
            | "dng"
    )
}
fn allowed(ext: &str) -> bool {
    picture(ext)
        || music::supports(ext)
        || media::video(ext)
        || matches!(
            ext,
            "txt"
                | "md"
                | "log"
                | "pdf"
                | "doc"
                | "docx"
                | "ppt"
                | "pptx"
                | "xls"
                | "xlsx"
                | "csv"
                | "tsv"
                | "rtf"
                | "odt"
                | "ods"
                | "odp"
                | "epub"
                | "json"
                | "zip"
                | "7z"
                | "rar"
                | "tar"
                | "gz"
                | "srt"
                | "m4b"
                | "webm"
                | "xml"
                | "yaml"
                | "yml"
        )
}
fn kind(item: &Item) -> String {
    Path::new(&item.name)
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
fn previewable(ext: &str) -> bool {
    picture(ext)
        || music::supports(ext)
        || media::video(ext)
        || document::supports(ext)
        || matches!(ext, "txt" | "log" | "pdf")
}
fn small_image(data: &[u8]) -> Option<egui::ColorImage> {
    let mut reader = image::ImageReader::new(io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(96 * MIB);
    limits.max_image_width = Some(12288);
    limits.max_image_height = Some(12288);
    reader.limits(limits);
    use image::ImageDecoder;
    let mut decoder = reader.into_decoder().ok()?;
    if decoder.total_bytes() > 80 * MIB {
        return None;
    }
    let orientation = decoder.orientation().ok();
    let mut image = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(o) = orientation {
        image.apply_orientation(o)
    }
    let img = image.thumbnail(192, 192).into_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    ))
}
fn thumb(device: &wpd::Device, item: &Item, job: &Job) -> Option<egui::ColorImage> {
    job.check().ok()?;
    if let Ok(stream) = device.stream(&item.id, true) {
        let mut data = vec![];
        if stream.take(2 * MIB + 1).read_to_end(&mut data).is_ok() && data.len() <= 2 * MIB as usize
        {
            if let Some(img) = small_image(&data) {
                return Some(img);
            }
        }
    }
    let ext = kind(item);
    if item.size? > 16 * MIB {
        return None;
    }
    if picture(&ext)
        && matches!(
            ext.as_str(),
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "ico"
        )
    {
        let mut bytes = Vec::new();
        copy_stream(device.reader(&item.id).ok()?, &mut bytes, item.size?, job).ok()?;
        return small_image(&bytes);
    }
    let local = stage(device, item, job).ok()?;
    // Shell thumbnail providers require a separate STA, the device owns an MTA.
    std::thread::spawn(move || {
        if music::supports(&ext) {
            music::thumbnail(&local.path)
        } else {
            desktop::video_frame(&local.path, 192)
        }
    })
    .join()
    .ok()?
}
pub(super) enum ReadTask {
    Thumbnail(Item, mpsc::Sender<Option<egui::ColorImage>>),
    Fetch(Item, mpsc::Sender<Result<Arc<Local>>>),
}
impl ReadTask {
    pub fn perform(self, device: Option<&wpd::Device>, job: &Job) {
        match self {
            Self::Thumbnail(item, tx) => {
                let _ = tx.send(device.and_then(|d| thumb(d, &item, job)));
            }
            Self::Fetch(item, tx) => {
                let _ = tx.send(
                    device
                        .ok_or_else(|| error("Reconnect the device"))
                        .and_then(|d| stage(d, &item, job)),
                );
            }
        }
    }
}
#[derive(Default)]
struct Tiles {
    entries: HashMap<usize, (u64, Option<egui::TextureHandle>)>,
    wanted: Option<usize>,
}
type Shared = Arc<Mutex<Tiles>>;
fn key() -> egui::Id {
    egui::Id::new("wpd-tiles")
}
pub(crate) fn thumbnail(ctx: &Context, row: &model::FileRow) -> Option<egui::TextureHandle> {
    if row.dir {
        return None;
    }
    let ext = row.kind.to_ascii_lowercase();
    if !picture(&ext) && !media::video(&ext) && !music::supports(&ext) {
        return None;
    }
    let idx = row.path.file_name()?.to_str()?.parse().ok()?;
    let cache = ctx.data(|d| d.get_temp::<Shared>(key()))?;
    let mut cache = cache.lock().ok()?;
    if let Some((frame, texture)) = cache.entries.get_mut(&idx) {
        *frame = ctx.cumulative_pass_nr();
        return texture.clone();
    }
    cache.wanted.get_or_insert(idx);
    None
}
struct Pending<T> {
    idx: usize,
    job: Arc<Job>,
    rx: mpsc::Receiver<T>,
}
impl<T> Drop for Pending<T> {
    fn drop(&mut self) {
        self.job.guard.cancel.store(true, Relaxed)
    }
}
#[derive(Default)]
pub(super) struct Assets {
    tiles: Shared,
    tile: Option<Pending<Option<egui::ColorImage>>>,
    fetch: Option<Pending<Result<Arc<Local>>>>,
    current: Option<usize>,
    ready: Option<Arc<Local>>,
    delay: Option<Instant>,
    pub open: Option<usize>,
    explicit: bool,
    message: String,
}
impl Assets {
    pub(super) fn opening(&mut self, ui: &mut egui::Ui) {
        if self.open.is_some() && self.fetch.is_some() {
            ui.horizontal(|ui| {
                ui.label("Opening from device…");
                if ui.button("Cancel").clicked() {
                    self.cancel()
                }
            });
            if let Some(p) = &self.fetch {
                crate::progress::bar(
                    ui,
                    "Opening",
                    p.job.bytes.load(Relaxed),
                    p.job.total.load(Relaxed),
                    true,
                )
            }
        }
    }
    pub fn begin_frame(&mut self, ctx: &Context) {
        ctx.data_mut(|d| d.insert_temp(key(), self.tiles.clone()));
        let mut tiles = self.tiles.lock().unwrap();
        tiles.wanted = None;
        if let Some(p) = &self.tile {
            let img = match p.rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok(v) => v,
                Err(_) => None,
            };
            if tiles.entries.len() >= 160 {
                if let Some(i) = tiles
                    .entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.0)
                    .map(|(i, _)| *i)
                {
                    tiles.entries.remove(&i);
                }
            }
            tiles.entries.insert(
                p.idx,
                (
                    ctx.cumulative_pass_nr(),
                    img.map(|v| ctx.load_texture("Device thumbnail", v, Default::default())),
                ),
            );
            self.tile = None;
        }
    }
    pub fn cancel(&mut self) {
        self.fetch = None;
        self.tile = None;
        self.open = None;
        self.current = None;
        self.ready = None;
        self.delay = None;
        self.explicit = false;
        self.message.clear()
    }
}
impl Panel {
    fn request<T>(
        &self,
        idx: usize,
        task: impl FnOnce(Item, mpsc::Sender<T>) -> ReadTask,
    ) -> Option<Pending<T>> {
        let job = Arc::new(Job::default());
        let (tx, rx) = mpsc::channel();
        self.worker
            .as_ref()?
            .tx
            .send((
                Request::Read(task(self.rows.get(idx)?.clone(), tx)),
                job.clone(),
            ))
            .ok()?;
        Some(Pending { idx, job, rx })
    }
    pub(super) fn request_thumbnail(&mut self, _ctx: &Context) {
        if self.assets.tile.is_some() || self.assets.fetch.is_some() {
            return;
        }
        let idx = self.assets.tiles.lock().unwrap().wanted.take();
        if let Some(i) = idx {
            self.assets.tile = self.request(i, ReadTask::Thumbnail)
        }
    }
    pub(crate) fn file_tab(&self) -> &model::Tab {
        &self.files.0
    }
    pub(crate) fn file_tab_mut(&mut self) -> &mut model::Tab {
        &mut self.files.0
    }
    pub(crate) fn location(&self) -> String {
        self.path
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>()
            .join(" / ")
    }
    pub(crate) fn preview_lease(&self) -> Option<Arc<Local>> {
        self.assets.ready.clone()
    }
    pub(crate) fn ready_path(&self) -> Option<&PathBuf> {
        self.assets.ready.as_ref().map(|r| &r.path)
    }
    pub(crate) fn device_preview_status(&mut self, ui: &mut egui::Ui) {
        if let Some(index) = self.assets.current {
            if let Some((_, Some(texture))) = self.assets.tiles.lock().unwrap().entries.get(&index)
            {
                ui.add(
                    egui::Image::new(texture)
                        .max_width(ui.available_width())
                        .max_height(155.)
                        .corner_radius(8.),
                );
            }
        }
        if let Some(p) = &self.assets.fetch {
            ui.label("Reading from device…");
            crate::progress::bar(
                ui,
                "Device",
                p.job.bytes.load(Relaxed),
                p.job.total.load(Relaxed),
                true,
            );
            if ui.button("Cancel").clicked() {
                self.assets.fetch = None;
                self.assets.open = None;
                self.assets.message = "Cancelled".into();
            }
        } else if !self.assets.message.is_empty() {
            ui.weak(&self.assets.message);
            if self
                .assets
                .current
                .is_some_and(|i| previewable(&kind(&self.rows[i])))
                && ui.button("Load preview").clicked()
            {
                self.assets.explicit = true;
                self.assets.delay = Some(Instant::now());
                ui.ctx().request_repaint();
            }
        } else {
            ui.weak("Preparing preview…");
        }
    }
    fn update_read(&mut self, ctx: &Context, enabled: bool) -> Option<Arc<Local>> {
        if !self.active() || self.busy() {
            self.assets.cancel();
            return None;
        }
        let idx = self
            .files
            .0
            .selected
            .first()
            .copied()
            .filter(|&i| self.files.0.selected.len() == 1 && !self.rows[i].folder);
        if self.assets.open.is_some() && self.assets.open != idx {
            self.assets.cancel()
        }
        let wanted = self.assets.open.or(idx.filter(|_| enabled));
        if wanted != self.assets.current {
            let open = self.assets.open;
            self.assets.cancel();
            self.assets.open = open;
            self.assets.current = wanted;
            self.assets.delay = Some(Instant::now() + Duration::from_millis(130));
        }
        let i = wanted?;
        let item = &self.rows[i];
        let ext = kind(item);
        if self.assets.open.is_some() && !allowed(&ext) {
            self.assets.open = None;
            self.problem = "Copy this file to your PC to open it.".into();
            ctx.request_repaint();
            return None;
        }
        if let Some(p) = &self.assets.fetch {
            match p.rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(80));
                    return None;
                }
                Ok(Ok(local)) => self.assets.ready = Some(local),
                other => {
                    self.assets.message = match other {
                        Ok(Err(e)) => e.to_string(),
                        _ => "Device disconnected".into(),
                    };
                    if self.assets.open.take().is_some() {
                        self.problem = self.assets.message.clone()
                    }
                }
            }
            self.assets.fetch = None;
            ctx.request_repaint();
        }
        if let Some(file) = &self.assets.ready {
            return self.assets.open.take().map(|_| file.clone());
        }
        if self.assets.open.is_none() {
            let delay = self.assets.delay?;
            if let Some(wait) = delay.checked_duration_since(Instant::now()) {
                ctx.request_repaint_after(wait);
                return None;
            }
            if !previewable(&ext) {
                self.assets.message = "No preview for this file type.".into();
                self.assets.delay = None;
                ctx.request_repaint();
                return None;
            }
            if !self.assets.explicit && item.size.unwrap_or_default() > 64 * MIB {
                self.assets.message = format!(
                    "{} · Load this file for preview?",
                    model::bytes(item.size.unwrap())
                );
                self.assets.delay = None;
                ctx.request_repaint();
                return None;
            }
        }
        self.assets.delay = None;
        self.assets.message.clear();
        self.assets.tile = None;
        self.assets.fetch = self.request(i, ReadTask::Fetch);
        if self.assets.fetch.is_none() {
            self.assets.open = None;
            self.assets.message = "Device unavailable".into()
        }
        ctx.request_repaint();
        None
    }
}
impl App {
    pub(crate) fn sync_device_read(&mut self, ctx: &Context) {
        if let Some(file) = self
            .devices
            .update_read(ctx, self.preview || self.look.open)
        {
            if self.demo {
                return;
            }
            let path = &file.path;
            let result = if let Some(app) = crate::open_with::default_for(&self.file_apps, path) {
                crate::open_with::launch(app, path)
            } else {
                crate::shell::open(path)
            };
            match result {
                Ok(()) => {
                    self.devices.status =
                        "Opened a temporary copy. Use Save As to keep edits on your PC.".into();
                    if !self.device_files.iter().any(|f| Arc::ptr_eq(f, &file)) {
                        self.device_files.push(file)
                    }
                }
                Err(e) => self.devices.problem = e,
            }
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Phone;
    impl Source for Phone {
        fn list(&self, _: &str, _: &Job) -> Result<Vec<Item>> {
            Ok(vec![])
        }
        fn reader(&self, _: &str) -> Result<Box<dyn Read>> {
            Ok(Box::new(io::Cursor::new(b"device test")))
        }
    }
    fn sample() -> Item {
        let mut item = Item::folder("01".into(), "check.txt".into());
        item.folder = false;
        item.size = Some(11);
        item
    }
    #[test]
    fn temporary_preview_open_reuse_and_cleanup() {
        let ctx = Context::default();
        let local = stage(&Phone, &sample(), &Job::default()).unwrap();
        let path = local.path.clone();
        assert!(desktop::local_file(&path));
        assert!(
            matches!(crate::preview::preview(&path),Ok(crate::preview::Preview::Text(t)) if t.trim_end()=="device test")
        );
        let mut panel = Panel::default();
        panel.path.push(Item::folder("p".into(), "Phone".into()));
        panel.activate();
        panel.rows.push(sample());
        panel.files.install(&panel.rows, false);
        panel.files.0.select(0, false, false);
        panel.assets.current = Some(0);
        panel.assets.ready = Some(local);
        assert!(panel.update_read(&ctx, true).is_none());
        panel.assets.open = Some(0);
        let opened = panel.update_read(&ctx, true).unwrap();
        assert_eq!(opened.path, path);
        panel.files.0.selected.clear();
        panel.update_read(&ctx, true);
        assert!(path.exists());
        drop(opened);
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());
    }
    #[test]
    fn preview_switch_rejects_late_download_and_large_file_waits() {
        let ctx = Context::default();
        let mut panel = Panel::default();
        panel.path.push(Item::folder("d".into(), "phone".into()));
        panel.activate();
        panel.rows.extend([
            sample(),
            Item {
                size: Some(90 * MIB),
                name: "big.mp4".into(),
                ..sample()
            },
        ]);
        panel.files.install(&panel.rows, false);
        panel.files.0.selected.insert(0);
        let (tx, rx) = mpsc::channel();
        let job = Arc::new(Job::default());
        panel.assets.current = Some(0);
        panel.assets.fetch = Some(Pending {
            idx: 0,
            job: job.clone(),
            rx,
        });
        panel.assets.open = Some(0);
        panel.files.0.selected.clear();
        panel.files.0.selected.insert(1);
        assert!(panel.update_read(&ctx, true).is_none());
        assert!(job.guard.cancel.load(Relaxed));
        assert!(tx.send(Err(error("late"))).is_err());
        panel.assets.delay = Some(Instant::now() - Duration::from_secs(1));
        assert!(panel.update_read(&ctx, true).is_none());
        assert!(panel.assets.message.contains("Load this file"));
        assert!(panel.assets.fetch.is_none() && panel.assets.open.is_none());
    }
    #[test]
    fn unsafe_names_truncation_and_cancel() {
        let mut item = sample();
        item.name = "../test.txt".into();
        assert!(stage(&Phone, &item, &Job::default()).is_err());
        item = sample();
        item.size = Some(44);
        assert!(stage(&Phone, &item, &Job::default()).is_err());
        let job = Job::default();
        job.guard.cancel.store(true, Relaxed);
        assert!(stage(&Phone, &sample(), &job).is_err());
        assert!(!allowed("lnk") && !allowed("exe") && !allowed("cmd") && allowed("pdf"));
    }
    #[test]
    fn only_visible_images_request_device_thumbnails() {
        let ctx = Context::default();
        let mut assets = Assets::default();
        let mut files = Files::default();
        files.install(
            &[
                sample(),
                Item {
                    name: "test.jpg".into(),
                    ..sample()
                },
            ],
            false,
        );
        assets.begin_frame(&ctx);
        thumbnail(&ctx, &files.0.rows[0]);
        assert!(assets.tiles.lock().unwrap().wanted.is_none());
        thumbnail(&ctx, &files.0.rows[1]);
        assert_eq!(assets.tiles.lock().unwrap().wanted, Some(1));
        let mut png = io::Cursor::new(vec![]);
        image::DynamicImage::new_rgb8(500, 400)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let img = small_image(png.get_ref()).unwrap();
        assert_eq!(img.size[0], 192);
        assert!(small_image(b"invalid").is_none());
    }
    #[test]
    #[ignore = "Read-only connected phone image test, no external launch"]
    fn phone_image() {
        let _com = wpd::Apartment::new().unwrap();
        let phone = wpd::devices()
            .unwrap()
            .into_iter()
            .find(|r| !r.disk())
            .expect("Connect a phone");
        let device = wpd::Device::inspect(&phone.id).unwrap();
        let job = Job::default();
        let list = |id: &str| device.list(id, &job).unwrap();
        let root = list("DEVICE")
            .into_iter()
            .find(|f| f.folder)
            .expect("Unlock storage");
        let folders = list(&root.id);
        for dir in ["Download", "Pictures", "DCIM"] {
            let Some(folder) = folders
                .iter()
                .find(|f| f.folder && f.name.eq_ignore_ascii_case(dir))
            else {
                continue;
            };
            let rows = list(&folder.id);
            let mut dirs = rows
                .iter()
                .filter(|r| r.folder && matches!(r.name.as_str(), "Camera" | "Screenshots"))
                .map(|r| r.id.clone());
            let mut images = rows.clone();
            loop {
                if let Some(item) = images
                    .iter()
                    .filter(|r| {
                        !r.folder
                            && matches!(kind(r).as_str(), "jpeg" | "jpg" | "png")
                            && matches!(r.size, Some(512..=4194304))
                    })
                    .min_by_key(|r| r.size)
                {
                    let tile = thumb(&device, item, &job).expect("thumbnail");
                    assert!(tile.size[0].max(tile.size[1]) <= 192);
                    let copy = stage(&device, item, &job).unwrap();
                    let path = copy.path.clone();
                    assert!(matches!(
                        crate::preview::preview(&path),
                        Ok(crate::preview::Preview::Image(_))
                    ));
                    assert!(desktop::local_file(&path));
                    drop(copy);
                    assert!(!path.exists());
                    println!("Device thumbnail, image preview, local handoff and cleanup passed");
                    return;
                }
                let Some(id) = dirs.next() else { break };
                images = list(&id);
            }
        }
        panic!("No suitable small photo")
    }

    #[test]
    #[ignore = "Read-only phone video test with local VLC, set MR_VIDEO_DEVICE and MR_VLC"]
    fn live_video() {
        let needle = std::env::var("MR_VIDEO_DEVICE").unwrap().to_lowercase();
        assert!(!needle.trim().is_empty());
        let vlc = PathBuf::from(std::env::var_os("MR_VLC").unwrap());
        let _com = wpd::Apartment::new().unwrap();
        let phone = wpd::devices()
            .unwrap()
            .into_iter()
            .find(|r| !r.disk() && r.name.to_lowercase().contains(&needle))
            .expect("Connect device");
        let device = wpd::Device::inspect(&phone.id).unwrap();
        let job = Job::default();
        let list = |id: &str| device.list(id, &job).unwrap();
        let root = list("DEVICE")
            .into_iter()
            .find(|f| f.folder)
            .expect("Unlock storage");
        let mut candidates = vec![];
        for dir in list(&root.id).into_iter().filter(|r| {
            r.folder && matches!(r.name.as_str(), "DCIM" | "Download" | "Movies" | "Pictures")
        }) {
            let mut rows = list(&dir.id);
            let sub: Vec<_> = rows
                .iter()
                .filter(|r| {
                    r.folder
                        && matches!(
                            r.name.as_str(),
                            "Camera" | "Screen recordings" | "Screenshots"
                        )
                })
                .map(|r| r.id.clone())
                .collect();
            for id in sub {
                rows.extend(list(&id))
            }
            candidates.extend(rows.into_iter().filter(|r| {
                !r.folder && kind(r) == "mp4" && matches!(r.size, Some(200000..=134217728))
            }));
        }
        candidates.sort_by_key(|r| r.size.unwrap().abs_diff(6 * MIB));
        let item = candidates.first().expect("No MP4 in range");
        let local = stage(&device, item, &job).unwrap();
        let path = local.path.clone();
        assert!(allowed(&kind(item)));
        println!("Read {} bytes over WPD", job.bytes.load(Relaxed));
        let log = path.parent().unwrap().join("vlc-test.log");
        let mut command = crate::open_with::command(&vlc, &path).unwrap();
        use std::os::windows::process::CommandExt;
        let mut child = command
            .args([
                ":stop-time=2",
                "--ignore-config",
                "--no-loop",
                "--no-repeat",
                "--avcodec-hw=none",
                "--no-one-instance",
                "--intf=dummy",
                "--no-audio",
                "--vout=dummy",
                "--no-video-title-show",
                "--no-media-library",
                "--no-sub-autodetect-file",
                "--play-and-exit",
                "--stop-time=2",
                "--file-logging",
                "--log-verbose=2",
            ])
            .arg(format!("--logfile={}", log.display()))
            .arg("vlc://quit")
            .creation_flags(0x08000000)
            .spawn()
            .unwrap();
        let start = Instant::now();
        let ok = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status.success();
            }
            if start.elapsed() > Duration::from_secs(22) {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            std::thread::sleep(Duration::from_millis(80))
        };
        let trace = fs::read(&log).unwrap_or_default();
        let _ = fs::remove_file(&log);
        let output = String::from_utf8_lossy(&trace);
        let decoded = output.contains("Received first picture")
            || output.contains("first picture received")
            || output.contains("first frame received")
            || output.contains("first picture is displayed");
        println!(
            "VLC first picture={decoded}, display={}, EOF={}",
            output.contains("using vout display module"),
            output.contains("EOF reached")
        );
        println!(
            "External player exited cleanly={ok}, decoded={decoded}, log size={}",
            trace.len()
        );
        crate::player::tests::verify_device_video(&path);
        drop(local);
        assert!(!path.exists());
        assert!(ok && decoded);
    }
}
