// SPDX-License-Identifier: MPL-2.0
//! Selection-scoped previews. Worker replies contain owned data, never source handles.
use super::*;
use egui::{RichText, Ui};
use std::io::{Cursor, Read};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::time::Duration;

#[derive(Default)]
pub(super) struct Info {
    created: Option<String>,
    modified: Option<String>,
    encoding: Option<&'static str>,
}
fn date(value: std::io::Result<std::time::SystemTime>) -> Option<String> {
    let local: chrono::DateTime<chrono::Local> = value.ok()?.into();
    Some(local.format("%-m/%-d/%Y").to_string())
}
fn encoding(data: &[u8], partial: bool) -> &'static str {
    if data.starts_with(&[255, 254, 0, 0]) {
        return "UTF-32 LE";
    }
    if data.starts_with(&[0, 0, 254, 255]) {
        return "UTF-32 BE";
    }
    if data.starts_with(&[255, 254]) {
        return "UTF-16 LE";
    }
    if data.starts_with(&[254, 255]) {
        return "UTF-16 BE";
    }
    if data.starts_with(&[239, 187, 191]) {
        return "UTF-8 BOM";
    }
    if data.contains(&0) {
        return "Unknown";
    }
    match std::str::from_utf8(data) {
        Ok(_) if !partial => "UTF-8",
        Ok(_) => "UTF-8 (sample)",
        Err(e) if partial && e.error_len().is_none() => "UTF-8 (sample)",
        _ => "Unknown",
    }
}
fn info_row(ui: &mut Ui, icon: &str, name: &str, value: &str) {
    let (r, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.), egui::Sense::hover());
    let x = r.left() + (r.width() * 0.43).clamp(112., 145.);
    let paint = ui.painter();
    if icon == "Aa" {
        paint.text(
            r.left_center() + egui::vec2(8., 0.),
            egui::Align2::CENTER_CENTER,
            icon,
            egui::FontId::proportional(13.),
            view::muted(),
        );
    } else {
        view::symbol(
            ui,
            r.left_center() + egui::vec2(8., 0.),
            icon,
            14.,
            view::muted(),
        );
    }
    paint.text(
        r.left_center() + egui::vec2(23., 0.),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(13.),
        view::muted(),
    );
    let area = egui::Rect::from_min_max(egui::pos2(x, r.top()), r.max);
    if area.width() > 8. {
        let mut cell = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        cell.add(egui::Label::new(RichText::new(value).size(13.5)).truncate())
            .on_hover_text(value);
    }
}

pub(crate) enum Preview {
    Text(String),
    Image(egui::ColorImage),
    Page(egui::ColorImage, u32),
    Document(document::Document),
    Media(media::Media),
    Music(Box<music::Song>, Option<media::Media>),
    Video(egui::ColorImage, Option<media::Media>),
    Cloud,
}
const MIB: u64 = 1024 * 1024;
const OFFLINE: u32 = 0x1000 | 0x40000 | 0x400000;
fn needs_consent(attrs: u32, allow: bool) -> bool {
    !allow && attrs & OFFLINE != 0
}

#[cfg(test)]
pub(crate) fn preview(path: &Path) -> Result<Preview, String> {
    load_bounded(path, 0, false, false, &mut Info::default())
}
pub(super) fn thumbnail(path: &Path) -> Option<egui::ColorImage> {
    let Some(std::path::Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    let std::path::Prefix::Disk(letter) = prefix.kind() else {
        return None;
    };
    let root = [letter as u16, 58, 92, 0];
    // Only fixed local disks receive speculative reads.
    if unsafe {
        windows::Win32::Storage::FileSystem::GetDriveTypeW(windows::core::PCWSTR(root.as_ptr()))
    } != 3
    {
        return None;
    }
    match load_bounded(path, 0, false, true, &mut Info::default()).ok()? {
        Preview::Image(i) => Some(i),
        _ => None,
    }
}
fn load_bounded(
    path: &Path,
    page: u32,
    allow: bool,
    thumb: bool,
    info: &mut Info,
) -> Result<Preview, String> {
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !thumb {
        info.created = date(metadata.created());
        info.modified = date(metadata.modified());
    }
    if thumb && metadata.file_attributes() & 0x400 != 0 {
        return Err("Reparse point".into());
    }
    if metadata.is_dir() {
        return Ok(Preview::Text(format!("Folder\n\n{}", path.display())));
    }
    if metadata.file_type().is_symlink() {
        return Err("Preview the original file instead of its link.".into());
    }
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let ext = ext.as_str();
    if !thumb && ext == "lnk" {
        if needs_consent(metadata.file_attributes(), allow) {
            return Ok(Preview::Cloud);
        }
        return Ok(desktop::icon(path)
            .map(Preview::Image)
            .unwrap_or_else(|| Preview::Text("No local application icon available.".into())));
    }
    let audio = music::supports(ext);
    if audio
        && !media::supports(ext)
        && !desktop::local_file(path)
        && !needs_consent(metadata.file_attributes(), false)
    {
        return Ok(Preview::Text(
            "Download or copy this song to a local drive to play it.".into(),
        ));
    }
    let video = media::video(ext);
    if !needs_consent(metadata.file_attributes(), allow)
        && matches!(ext, "heic" | "heif" | "avif" | "tif" | "tiff" | "dng")
    {
        return desktop::video_frame(path, if thumb { 192 } else { 1536 })
            .map(Preview::Image)
            .ok_or_else(|| "Windows could not decode this picture.".into());
    }
    let picture = matches!(ext, "png" | "jpeg" | "jpg" | "bmp" | "gif" | "ico" | "webp");
    let limit = if thumb {
        if !picture {
            return Err("Not an image".into());
        }
        4 * MIB
    } else if picture || ext == "pdf" {
        16 * MIB
    } else if document::supports(ext) {
        65536
    } else if media::supports(ext) || video || audio {
        4 * MIB
    } else if matches!(ext, "txt" | "log") {
        32000
    } else {
        return Ok(Preview::Text(
            "No preview available for this file type.".into(),
        ));
    };
    let whole = picture || ext == "pdf";
    if whole && metadata.len() > limit {
        return Err("Preview limit is 16 MiB for images and PDFs.".into());
    }
    if needs_consent(metadata.file_attributes(), allow) {
        return Ok(Preview::Cloud);
    }
    let mut options = fs::File::options();
    options.read(true);
    if !allow {
        options.custom_flags(windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_NO_RECALL.0);
    }
    let file = options.open(path).map_err(|e| e.to_string())?;
    let actual = file.metadata().map_err(|e| e.to_string())?;
    if needs_consent(actual.file_attributes(), allow) {
        return Ok(Preview::Cloud);
    }
    if audio && !media::supports(ext) && desktop::local_file(path) {
        return Ok(Preview::Music(Box::new(music::Song::read(path)), None));
    }
    let mut data = Vec::with_capacity(actual.len().min(limit + 1) as usize);
    file.take(limit + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if document::supports(ext) || matches!(ext, "txt" | "log") {
        let charset = encoding(&data, actual.len() > data.len() as u64);
        info.encoding = Some(charset);
        if matches!(charset, "UTF-16 LE" | "UTF-16 BE") {
            let words = data[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    if charset == "UTF-16 LE" {
                        u16::from_le_bytes(*pair)
                    } else {
                        u16::from_be_bytes(*pair)
                    }
                })
                .collect::<Vec<_>>();
            data = String::from_utf16_lossy(&words).into_bytes();
        } else if charset == "UTF-8 BOM" {
            data.drain(..3);
        }
    }
    if whole && data.len() as u64 > limit {
        return Err("File grew beyond the preview limit.".into());
    }
    if ext == "pdf" {
        return pdf::render(&data, page).map(|(img, n)| Preview::Page(img, n));
    }
    if picture {
        let mut reader = image::ImageReader::new(Cursor::new(&data))
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(if thumb { 40 * MIB } else { 96 * MIB });
        limits.max_image_width = Some(12288);
        limits.max_image_height = Some(12288);
        reader.limits(limits.clone());
        let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
        use image::ImageDecoder;
        let (w, h) = decoder.dimensions();
        if w == 0
            || h == 0
            || u64::from(w) * u64::from(h) > if thumb { 8_000_000 } else { 20_000_000 }
            || decoder.total_bytes() > 96 * MIB
        {
            return Err("Image exceeds the preview pixel budget.".into());
        }
        limits
            .reserve(decoder.total_bytes())
            .map_err(|e| e.to_string())?;
        decoder.set_limits(limits).map_err(|e| e.to_string())?;
        let orientation = decoder.orientation().ok();
        let mut img = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
        if let Some(o) = orientation {
            img.apply_orientation(o)
        }
        let edge = if thumb { 192 } else { 2048 };
        let pic = if w.max(h) > edge {
            img.thumbnail(edge, edge)
        } else {
            img
        }
        .into_rgba8();
        return Ok(Preview::Image(egui::ColorImage::from_rgba_unmultiplied(
            [pic.width() as usize, pic.height() as usize],
            pic.as_raw(),
        )));
    }
    if document::supports(ext) {
        return Ok(Preview::Document(document::parse(ext, &data)));
    }
    if audio && desktop::local_file(path) {
        return Ok(Preview::Music(
            Box::new(music::Song::read(path)),
            media::parse(ext, &data, actual.len()).ok(),
        ));
    }
    if video {
        if let Some(frame) = desktop::video_frame(path, 640) {
            return Ok(Preview::Video(
                frame,
                media::parse(ext, &data, actual.len()).ok(),
            ));
        }
        if !media::supports(ext) {
            return Err("Windows could not create a video thumbnail.".into());
        }
    }
    if media::supports(ext) {
        data.truncate(limit as usize);
        return media::parse(ext, &data, actual.len()).map(Preview::Media);
    }
    if audio {
        return Ok(Preview::Text(
            "Download or copy this song to a local drive to play it.".into(),
        ));
    }
    let more = data.len() > 32000;
    data.truncate(32000);
    let mut out = String::new();
    for line in String::from_utf8_lossy(&data).lines() {
        for (i, c) in line.chars().enumerate() {
            if i > 0 && i % 160 == 0 {
                out.push('\n')
            }
            out.push(c)
        }
        out.push('\n');
    }
    if more {
        out.push('…')
    }
    Ok(Preview::Text(out))
}

fn gesture_scale(current: f32, delta: f32) -> f32 {
    if !delta.is_finite() || delta <= 0. {
        return current;
    }
    (current * delta).clamp(0.001, 16.)
}

#[test]
fn pinch_is_continuous_bounded_and_reversible() {
    assert_eq!(gesture_scale(0.5, 1.25), 0.625);
    assert_eq!(gesture_scale(0.625, 0.8), 0.5);
    assert_eq!(gesture_scale(12., 2.), 16.);
    assert_eq!(gesture_scale(0.5, f32::NAN), 0.5);
}

fn image_layout(
    size: egui::Vec2,
    available: egui::Vec2,
    zoom: Option<f32>,
    quick: bool,
) -> (egui::Vec2, egui::Vec2) {
    let fit = (available.x / size.x)
        .min(available.y / size.y)
        .clamp(0.001, 1.);
    let desired = size * zoom.unwrap_or(fit);
    let offset = if quick {
        (available - desired).max(egui::Vec2::ZERO) * 0.5
    } else {
        egui::Vec2::ZERO
    };
    (desired, offset)
}

#[test]
fn quick_image_fit_and_zoom() {
    use egui::vec2;
    for area in [vec2(320., 106.), vec2(900., 550.), vec2(1800., 1200.)] {
        for size in [vec2(819., 460.), vec2(400., 1600.), vec2(16., 16.)] {
            let (draw, offset) = image_layout(size, area, None, true);
            assert!((draw + offset * 2. - area).length() < 0.01);
            assert!(draw.x <= size.x && draw.y <= size.y);
            assert_eq!(image_layout(size, area, Some(4.), true).0, size * 4.);
        }
    }
}
#[derive(Default)]
pub(super) struct Look {
    pub open: bool,
    pub(super) details: bool,
    pub(crate) player: Option<crate::player::Player>,
    volume: Option<f64>,

    pending: Option<Instant>,
    running: usize,
    content: Option<Preview>,
    info: Info,
    pub(super) texture: Option<egui::TextureHandle>,
    zoom: Option<f32>,
    page: u32,
    pages: u32,
    consent: bool,
    failed: bool,
}
#[cfg(feature = "capture")]
impl Look {
    pub(super) fn sample_info(&mut self) {
        self.pending = None;
        self.info = Info {
            created: Some("9/27/2019".into()),
            modified: Some("12/18/2026".into()),
            encoding: Some("UTF-8"),
        };
        self.content = Some(Preview::Text(
            "Session notes\n\n01  First light\n02  Signal\n03  Window seat".into(),
        ));
    }
    pub(super) fn sample(&mut self) {
        self.pending = None;
        self.content=Some(Preview::Document(document::parse("csv",b"Track,Title,Artist,Length,Format\n01,First light,June Vale,3:46,FLAC\n02,Signal,South Pier,4:32,WAV\n03,Window seat,Alta,2:57,FLAC\n04,Late arrivals,Maris,3:19,WAV\n05,After hours,River Lane,4:15,FLAC\n06,Half awake,June Vale,2:53,WAV\n07,Westbound,South Pier,3:24,FLAC\n08,Deep blue,Alta,5:09,WAV\n09,Amber sky,Maris,2:55,FLAC\n10,Home again,River Lane,4:08,WAV")));
    }
}
impl App {
    pub(super) fn schedule_preview(&mut self, delay: u64) {
        self.stamp += 1;
        self.look.player = None;
        self.look.content = None;
        self.look.info = Info::default();
        self.look.texture = None;
        self.look.failed = false;
        self.text.clear();
        self.look.pending = self
            .viewed
            .as_ref()
            .map(|_| Instant::now() + Duration::from_millis(delay));
    }
    pub(super) fn sync_preview(&mut self, ctx: &Context) {
        self.sync_device_read(ctx);
        let t = &self.tabs[self.panes[self.active]];
        let next = if self.archive.active() {
            self.archive
                .preview_path()
                .filter(|_| self.preview)
                .map(|p| (p, 0))
        } else if self.devices.active() {
            self.devices
                .ready_path()
                .filter(|_| self.preview || self.look.open)
                .map(|p| (p, self.devices.file_tab().revision))
        } else if (self.preview || self.look.open) && t.selected.len() == 1 && !t.unavailable {
            let path = &t.rows[*t.selected.first().unwrap()].path;
            Some((path, t.revision))
        } else {
            None
        };
        if self.viewed.as_ref().map(|(p, r)| (p, *r)) != next {
            self.viewed = next.map(|(p, r)| (p.clone(), r));
            self.look.consent = false;
            self.look.page = 0;
            self.look.pages = 0;
            self.look.zoom = None;
            self.schedule_preview(40);
        }
        let Some(deadline) = self.look.pending else {
            return;
        };
        if Instant::now() < deadline {
            ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
            return;
        }
        if self.look.running >= 2 {
            return;
        }
        let Some((path, _)) = self.viewed.clone() else {
            return;
        };
        self.look.pending = None;
        self.look.running += 1;
        let (id, page, allow) = (
            self.stamp,
            self.look.page,
            std::mem::take(&mut self.look.consent),
        );
        let lease = self.devices.preview_lease();
        let archive_lease = self.archive.lease();
        send(self.tx.clone(), ctx.clone(), move || {
            let _lease = (lease, archive_lease);
            let mut info = Info::default();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                load_bounded(&path, page, allow, false, &mut info)
            }))
            .unwrap_or_else(|_| Err("The preview decoder stopped.".into()));
            Msg::Viewed(id, result, info)
        });
    }
    pub(super) fn finish_preview(
        &mut self,
        ctx: &Context,
        id: u64,
        r: Result<Preview, String>,
        info: Info,
    ) {
        self.look.running = self.look.running.saturating_sub(1);
        if id != self.stamp || self.viewed.is_none() {
            return;
        }
        self.look.info = info;
        if let Some((path, _)) = &self.viewed {
            if matches!(r, Ok(Preview::Music(..)))
                || path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(media::video)
                    && !matches!(&r, Ok(Preview::Cloud | Preview::Text(_)))
            {
                self.look.player = Some(crate::player::Player::start(
                    path.clone(),
                    self.look.volume.unwrap_or(0.65),
                ));
            }
        }
        let image = match r {
            Ok(Preview::Music(mut song, facts)) => {
                self.look.texture = song
                    .art
                    .take()
                    .map(|img| ctx.load_texture("Album cover", img, Default::default()));
                self.look.content = Some(Preview::Music(song, facts));
                return;
            }
            Ok(Preview::Page(img, n)) => {
                self.look.pages = n;
                img
            }
            Ok(Preview::Video(img, facts)) => {
                self.look.content = facts.map(Preview::Media);
                img
            }
            Ok(Preview::Image(img)) => img,
            Ok(other) => {
                self.look.content = Some(other);
                return;
            }
            Err(err) => {
                self.look.failed = true;
                self.text = err;
                return;
            }
        };
        self.look.texture = Some(ctx.load_texture("Orbit preview", image, Default::default()));
    }
    pub(super) fn preview_body(&mut self, ui: &mut Ui) {
        if self.archive.active() {
            if let Some(path) = self.archive.preview_path() {
                ui.add(egui::Label::new(RichText::new(label(path)).strong().size(17.)).truncate());
                ui.separator();
                if self.viewed.as_ref().is_some_and(|(p, _)| p == path) {
                    self.preview_content(ui, false);
                }
            } else {
                ui.weak("Select an archive file to preview it.");
            }
            return;
        }
        if self.devices.active() && self.viewed.is_none() {
            let tab = self.devices.file_tab();
            if tab.selected.len() == 1 {
                let r = &tab.rows[*tab.selected.first().unwrap()];
                ui.add(egui::Label::new(RichText::new(&r.name).strong().size(17.)).truncate());
                if r.dir {
                    ui.weak("Folder");
                } else {
                    self.devices.device_preview_status(ui)
                }
                return;
            }
        }
        let Some((path, _)) = &self.viewed else {
            ui.add_space(28.);
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(58., 58.), egui::Sense::hover());
                ui.painter()
                    .circle_filled(r.center(), 28., egui::Color32::from_white_alpha(4));
                crate::view::symbol(ui, r.center(), "\u{e8a1}", 24., crate::view::accent());
                ui.strong("Select a file");
                ui.weak("Press F3 for Quick Look");
            });
            return;
        };
        ui.add(egui::Label::new(RichText::new(label(path)).strong().size(17.)).truncate())
            .on_hover_text(if self.devices.active() {
                self.devices.location()
            } else {
                path.display().to_string()
            });
        egui::CollapsingHeader::new("Info")
            .default_open(true)
            .show(ui, |ui| {
                let max = (ui.available_height() * 0.48).clamp(75., 215.);
                self.file_info(ui, max);
            });
        ui.separator();
        self.preview_content(ui, false);
    }
    fn file_info(&self, ui: &mut Ui, max: f32) {
        let Some((path, _)) = &self.viewed else {
            return;
        };
        let portable = self.devices.active();
        let tab = if portable {
            self.devices.file_tab()
        } else {
            &self.tabs[self.panes[self.active]]
        };
        if let Some(row) = tab
            .selected
            .first()
            .and_then(|i| tab.rows.get(*i))
            .filter(|r| portable || &r.path == path)
        {
            let info = &self.look.info;
            egui::ScrollArea::vertical()
                .id_salt("file-info")
                .max_height(max)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    info_row(
                        ui,
                        "\u{e8a5}",
                        "Type",
                        &details::type_label(&row.kind, row.dir),
                    );
                    if !row.dir {
                        info_row(ui, "\u{eda2}", "Size", &details::size(row.len));
                    }
                    if let Some(charset) = info.encoding {
                        info_row(ui, "Aa", "Encoding", charset);
                    }
                    if let Some(image) = &self.look.texture {
                        if self.look.pages == 0
                            && row.kind != "LNK"
                            && !music::supports(&row.kind)
                            && !media::video(&row.kind)
                            && image.size().iter().all(|n| *n < 2048)
                        {
                            info_row(
                                ui,
                                "\u{e91b}",
                                "Dimensions",
                                &format!("{} × {}", image.size()[0], image.size()[1]),
                            );
                        }
                    }
                    info_row(
                        ui,
                        "\u{e787}",
                        "Date created",
                        if portable {
                            "—"
                        } else {
                            info.created.as_deref().unwrap_or("—")
                        },
                    );
                    info_row(
                        ui,
                        "\u{e787}",
                        "Date modified",
                        if portable {
                            &row.date
                        } else {
                            info.modified.as_deref().unwrap_or(&row.date)
                        },
                    );
                    if let Some(p) = path.parent() {
                        info_row(
                            ui,
                            "\u{e8b7}",
                            "Location",
                            &if portable {
                                self.devices.location()
                            } else {
                                p.display().to_string()
                            },
                        );
                    }
                });
        }
    }
    fn preview_content(&mut self, ui: &mut Ui, quick: bool) {
        if self.viewed.is_none() {
            if self.devices.active() && self.devices.file_tab().selected.len() == 1 {
                self.devices.device_preview_status(ui);
                return;
            }
            ui.centered_and_justified(|ui| ui.weak("Select a file"));
            return;
        }
        if self.look.pages > 0 {
            let mut page = self.look.page;
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(page > 0, egui::Button::new("Previous"))
                    .clicked()
                {
                    page -= 1
                }
                ui.label(format!("{} / {}", page + 1, self.look.pages));
                if ui
                    .add_enabled(page + 1 < self.look.pages, egui::Button::new("Next"))
                    .clicked()
                {
                    page += 1
                }
            });
            if page != self.look.page {
                self.look.page = page;
                self.schedule_preview(0);
                ui.ctx().request_repaint();
            }
        }
        if let Some(player) = &mut self.look.player {
            let available = ui.available_size();
            egui::ScrollArea::vertical()
                .id_salt(("player", self.stamp))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.allocate_ui(
                        egui::vec2(ui.available_width(), (available.y - 8.).max(190.)),
                        |ui| {
                            let song = match &self.look.content {
                                Some(Preview::Music(song, _)) => Some(song.as_ref()),
                                _ => None,
                            };
                            player.show(
                                ui,
                                self.look.texture.as_ref(),
                                &mut self.look.volume,
                                song,
                            );
                        },
                    );
                    if let Some(Preview::Media(m) | Preview::Music(_, Some(m))) = &self.look.content
                    {
                        media::show(ui, m)
                    }
                });
        } else if let Some(texture) = &self.look.texture {
            let size = texture.size_vec2();
            let zoom = &mut self.look.zoom;
            let mut controls = |ui: &mut Ui| {
                ui.horizontal(|ui| {
                    for (value, label) in [
                        (None, "Fit"),
                        (Some(1.), "1×"),
                        (Some(2.), "2×"),
                        (Some(4.), "4×"),
                    ] {
                        if ui
                            .add_sized(
                                [44., 28.],
                                egui::Button::new(label)
                                    .selected(*zoom == value)
                                    .frame(*zoom == value)
                                    .corner_radius(8),
                            )
                            .clicked()
                        {
                            *zoom = value;
                        }
                    }
                });
            };
            if quick {
                let rect = ui.available_rect_before_wrap();
                let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(
                    egui::Rect::from_center_size(
                        egui::pos2(rect.center().x, rect.bottom() - 23.),
                        egui::vec2(198., 46.),
                    ),
                ));
                egui::Frame::new()
                    .inner_margin(5)
                    .corner_radius(12)
                    .fill(view::color(
                        egui::Color32::from_rgb(35, 47, 68),
                        egui::Color32::from_rgb(47, 48, 54),
                    ))
                    .show(&mut bar, |ui| {
                        ui.spacing_mut().item_spacing.x = 4.;
                        controls(ui);
                    });
                ui.set_max_height((rect.height() - 56.).max(40.));
            } else {
                controls(ui);
            }
            let available = ui.available_size();
            let area = ui.available_rect_before_wrap().intersect(ui.clip_rect());
            let mut scroll = egui::ScrollArea::both().id_salt((self.stamp, quick));
            let (delta, focus) = ui.input(|i| {
                (
                    i.zoom_delta(),
                    i.multi_touch()
                        .map(|m| m.center_pos)
                        .or_else(|| i.pointer.hover_pos()),
                )
            });
            if let Some(pos) = focus.filter(|p| {
                delta != 1. && area.contains(*p) && ui.ctx().layer_id_at(*p) == Some(ui.layer_id())
            }) {
                let (old, origin) = image_layout(size, available, self.look.zoom, quick);
                let current = old.x / size.x;
                let next = gesture_scale(current, delta);
                self.look.zoom = Some(next);
                let (_, new_origin) = image_layout(size, available, self.look.zoom, quick);
                let anchor = pos - area.min;
                let previous = egui::scroll_area::State::load(
                    ui.ctx(),
                    ui.make_persistent_id(egui::Id::new((self.stamp, quick))),
                )
                .unwrap_or_default()
                .offset;
                scroll = scroll.scroll_offset(
                    ((previous + anchor - origin) * (next / current) + new_origin - anchor)
                        .max(egui::Vec2::ZERO),
                );
                ui.ctx().request_repaint();
            }
            let (desired, offset) = image_layout(size, available, self.look.zoom, quick);
            scroll.auto_shrink([false, false]).show(ui, |ui| {
                let (_, rect) = ui.allocate_space(desired + offset);
                ui.put(
                    egui::Rect::from_min_size(rect.min + offset, desired),
                    egui::Image::new(texture)
                        .fit_to_exact_size(desired)
                        .corner_radius(10),
                );
                if let Some(Preview::Media(m) | Preview::Music(_, Some(m))) = &self.look.content {
                    media::show(ui, m)
                }
            });
        } else if self.look.failed {
            ui.label(&self.text);
            if ui.button("Retry").clicked() {
                self.schedule_preview(0);
                ui.ctx().request_repaint();
            }
        } else if matches!(self.look.content, Some(Preview::Cloud)) {
            ui.strong("Cloud-only file");
            ui.label("Previewing this file may download it to this device.");
            if ui.button("Download and preview").clicked() {
                self.look.consent = true;
                self.schedule_preview(0);
                ui.ctx().request_repaint();
            }
        } else if let Some(content) = &self.look.content {
            egui::ScrollArea::both()
                .id_salt(self.stamp)
                .show(ui, |ui| match content {
                    Preview::Document(doc) => document::show(ui, doc),
                    Preview::Media(m) => media::show(ui, m),
                    Preview::Text(t) => {
                        ui.monospace(t);
                    }
                    _ => {}
                });
        } else {
            ui.horizontal(|ui| {
                crate::progress::busy(ui);
                ui.weak(if self.look.running >= 2 && self.look.pending.is_some() {
                    "Waiting for previous reads to finish…"
                } else {
                    "Preparing preview…"
                });
            });
        }
    }
    pub(super) fn quick_surface(&mut self, ui: &mut Ui, embedded: bool) -> bool {
        use egui::{Color32 as C, Frame, Stroke};
        let (name, path) = self
            .viewed
            .as_ref()
            .map(|(p, _)| {
                (
                    label(p),
                    if self.devices.active() {
                        self.devices.location()
                    } else {
                        p.display().to_string()
                    },
                )
            })
            .unwrap_or_else(|| ("Quick Look".into(), String::new()));
        let bg = view::color(C::from_rgb(15, 23, 39), C::from_rgb(23, 24, 29));
        ui.painter().rect_filled(ui.max_rect(), 0., bg);
        let close = Frame::new()
            .fill(view::color(
                C::from_rgb(26, 36, 55),
                C::from_rgb(34, 35, 41),
            ))
            .inner_margin(7)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    view::titlebar::quick_title(ui, &name, &path, &mut self.look.details, embedded)
                })
                .inner
            })
            .inner;
        let mut stage = ui.available_rect_before_wrap().shrink(12.);
        if self.look.details && self.viewed.is_some() {
            let mut info = stage;
            if stage.width() >= 690. {
                info.min.x = info.max.x - 284.;
                stage.max.x = info.min.x - 12.;
            } else {
                info.min.y = info.max.y - (stage.height() * 0.40).min(225.);
                stage.max.y = info.min.y - 8.;
            }
            let mut side = ui.new_child(egui::UiBuilder::new().max_rect(info));
            side.set_clip_rect(info);
            Frame::new()
                .fill(view::color(
                    C::from_rgb(25, 35, 54),
                    C::from_rgb(33, 34, 40),
                ))
                .stroke(Stroke::new(1_f32, C::from_white_alpha(5)))
                .inner_margin(12)
                .corner_radius(14)
                .show(&mut side, |ui| {
                    ui.set_min_size(ui.available_size());
                    if info.height() > 125. {
                        ui.label(RichText::new("File details").strong().color(view::accent()));
                        ui.add_space(6.);
                    }
                    self.file_info(ui, ui.available_height());
                });
        }
        let mut content = ui.new_child(egui::UiBuilder::new().max_rect(stage));
        content.set_clip_rect(stage);
        self.preview_content(&mut content, true);
        close
    }
    fn quick_arrows(&mut self, ctx: &Context) {
        let t = if self.devices.active() {
            self.devices.file_tab_mut()
        } else {
            &mut self.tabs[self.panes[self.active]]
        };
        if !self.look.open
            || t.home()
            || t.pending.is_some()
            || t.unavailable
            || t.visible.is_empty()
            || t.selected.len() > 1
        {
            return;
        }
        let mut changed = false;
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let Event::Key {
                    key: key @ (Key::ArrowRight | Key::ArrowLeft),
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    return true;
                };
                if !modifiers.is_none() {
                    return true;
                }
                let forward = *key == Key::ArrowRight;
                let current = t.selected.first().and_then(|row| {
                    t.anchor
                        .filter(|&pos| t.visible.get(pos) == Some(row))
                        .or_else(|| t.visible.iter().position(|v| v == row))
                });
                let file = |pos: &usize| !t.rows[t.visible[*pos]].dir;
                let next = if forward {
                    (current.map_or(0, |p| p + 1)..t.visible.len()).find(file)
                } else {
                    (0..current.unwrap_or(t.visible.len())).rev().find(file)
                };
                if let Some(pos) = next {
                    t.select(pos, false, false);
                    t.jump = Default::default();
                    t.jump.reveal = true;
                    changed = true;
                }
                false
            });
        });
        if changed {
            self.sync_preview(ctx);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
            ctx.request_repaint();
        }
    }

    pub(super) fn quick_window(&mut self, ctx: &Context) {
        if !self.look.open {
            return;
        }
        let mut close = false;
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("orbit-quick-look"),
            egui::ViewportBuilder::default()
                .with_title("MonkeyRoam · Quick Look")
                .with_decorations(false)
                .with_inner_size([960., 680.])
                .with_min_inner_size([360., 270.]),
            |child, class| {
                self.quick_arrows(child);
                if class == egui::ViewportClass::Embedded {
                    egui::Window::new("Quick Look")
                        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                        .title_bar(false)
                        .default_size([540., 466.])
                        .show(child, |ui| {
                            close |= self.quick_surface(ui, true);
                        });
                } else {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(child, |ui| {
                            self.quick_surface(ui, false);
                        });
                    view::titlebar::window_controls(child, "quick-controls");
                }
                close |= child.input(|i| {
                    i.viewport().close_requested()
                        || i.key_pressed(Key::Escape)
                        || (class != egui::ViewportClass::Embedded && i.key_pressed(Key::F3))
                });
            },
        );
        if close {
            self.look.open = false;
            self.sync_preview(ctx);
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "Orbit-preview-{}-{:?}-{}",
                std::process::id(),
                std::thread::current().id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn exclusive(p: &Path) {
        drop(
            fs::File::options()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(p)
                .unwrap(),
        )
    }
    #[test]
    fn large_locked_malformed_and_released() {
        let dir = Temp::new();
        for name in ["huge.pdf", "huge.png", "huge.csv", "huge.txt"] {
            let path = dir.0.join(name);
            fs::File::create(&path).unwrap().set_len(17 * MIB).unwrap();
            match name {
                "huge.csv" => assert!(matches!(preview(&path), Ok(Preview::Document(_)))),
                "huge.txt" => assert!(matches!(preview(&path), Ok(Preview::Text(_)))),
                _ => assert!(preview(&path).is_err_and(|e| e.contains("16 MiB"))),
            }
            exclusive(&path);
        }
        for name in [
            "bad.md", "bad.pdf", "bad.wav", "bad.png", "bad.csv", "bad.rs",
        ] {
            let p = dir.0.join(name);
            fs::write(&p, [0xff; 64]).unwrap();
            let lock = fs::File::options()
                .write(true)
                .share_mode(0)
                .open(&p)
                .unwrap();
            assert!(preview(&p).is_err());
            drop(lock);
            let result = preview(&p);
            if name.ends_with("pdf") || name.ends_with("png") {
                assert!(result.is_err())
            }
            exclusive(&p);
        }
    }
    #[test]
    fn default_preview_shows_selected_metadata() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        let tmp = Temp::new();
        fs::write(tmp.0.join("notes.txt"), b"Orbit").unwrap();
        a.tabs[0].arrive(tmp.0.clone(), Nav::Open, list(&tmp.0).unwrap());
        a.tabs[0].select(0, false, false);
        assert!(a.preview_visible());
        a.sync_preview(&ctx);
        let frame = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(850., 530.),
                )),
                ..Default::default()
            },
            |ctx| a.draw(ctx),
        );
        for caption in [
            "Info",
            "Type",
            "Text Document",
            "Size",
            "5 B",
            "Date created",
            "Date modified",
            "Location",
            "PREVIEW",
        ] {
            assert!(frame.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().starts_with(caption))),"{caption}");
        }
        a.act(Action::Preview, &ctx);
        assert!(!a.preview_visible());
    }
    #[test]
    fn encoding_and_dates_use_bounded_preview() {
        assert_eq!(encoding(b"hello", false), "UTF-8");
        assert_eq!(encoding(&[0xff, 0x12], false), "Unknown");
        assert_eq!(encoding(&[0xe2, 0x82], true), "UTF-8 (sample)");
        let tmp = Temp::new();
        let path = tmp.0.join("notes.txt");
        let mut info = Info::default();
        fs::write(&path, [255, 254, 65, 0, 66, 0]).unwrap();
        let p = load_bounded(&path, 0, false, false, &mut info).unwrap();
        assert!(matches!(p,Preview::Text(text) if text.trim()=="AB"));
        assert_eq!(info.encoding, Some("UTF-16 LE"));
        assert!(info.created.is_some() && info.modified.is_some());
    }
    #[test]
    fn stale_work_and_one_shot_consent() {
        for flag in [0x1000, 0x40000, 0x400000] {
            assert!(needs_consent(flag | 0x400, false));
            assert!(!needs_consent(flag, true));
        }
        assert!(!needs_consent(0x20, false));
        let ctx = Context::default();
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        let temp = Temp::new();
        let p = temp.0.join("file.txt");
        fs::write(&p, "hello").unwrap();
        a.viewed = Some((p.clone(), 0));
        a.look.consent = true;
        a.schedule_preview(0);
        a.tabs[0].arrive(temp.0.clone(), Nav::Open, list(&temp.0).unwrap());
        a.tabs[0].select(0, false, false);
        a.preview = true;
        a.viewed = Some((p.clone(), a.tabs[0].revision));
        a.sync_preview(&ctx);
        assert!(!a.look.consent);
        a.preview = false;
        a.sync_preview(&ctx);
        let msg = a.rx.recv_timeout(Duration::from_secs(8)).unwrap();
        let Msg::Viewed(id, result, info) = msg else {
            panic!()
        };
        a.finish_preview(&ctx, id, result, info);
        assert!(a.look.content.is_none() && a.look.running == 0 && a.viewed.is_none());
        exclusive(&p);
    }
    #[test]
    fn quick_surface_resizes_and_toggles_details() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        a.viewed = Some((
            PathBuf::from(format!("C:/Studio/{}.png", "a".repeat(220))),
            0,
        ));
        a.look.texture = Some(ctx.load_texture(
            "fixture",
            egui::ColorImage::new([80, 40], egui::Color32::WHITE),
            Default::default(),
        ));
        for (w, h) in [(360., 270.), (540., 466.), (960., 680.)] {
            for info in [true, false] {
                a.look.details = info;
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(ctx, |ui| {
                                assert!(!a.quick_surface(ui, false));
                                assert!(ui.min_rect().width() <= w + 1.);
                            });
                    },
                );
                assert_eq!(a.look.details, info);
            }
        }
    }
    #[test]
    fn quick_arrows_follow_filtered_order_and_reset_preview() {
        let temp = Temp::new();
        for name in ["a.txt", "b.txt", "c.txt", "hidden.jpg"] {
            fs::write(temp.0.join(name), name).unwrap();
        }
        fs::create_dir(temp.0.join("folder.txt")).unwrap();
        let ctx = Context::default();
        let mut app = App::start(&ctx, vec![HOME.into()], true);
        let t = &mut app.tabs[0];
        t.arrive(temp.0.clone(), Nav::Open, list(&temp.0).unwrap());
        t.reverse = true;
        t.order();
        t.query = ".txt".into();
        t.filter();
        app.look.open = true;
        app.look.details = true;
        app.look.consent = true;
        app.look.zoom = Some(4.);
        app.look.page = 3;
        app.preview = false;
        let send_keys = |app: &mut App, keys: &[Key], modifiers: egui::Modifiers| {
            let mut input = egui::RawInput::default();
            for &key in keys {
                input.events.push(Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                });
            }
            let _ = ctx.run(input, |ctx| app.quick_arrows(ctx));
        };
        use Key::{ArrowLeft as L, ArrowRight as R};
        let check = |a: &App, name: &str| {
            assert_eq!(a.viewed.as_ref().unwrap().0, temp.0.join(name));
            assert_eq!(a.tabs[0].paths(), vec![temp.0.join(name)]);
            assert!(
                a.look.open
                    && a.look.details
                    && !a.look.consent
                    && a.look.zoom.is_none()
                    && a.look.page == 0
            );
        };
        send_keys(&mut app, &[R], Default::default());
        check(&app, "c.txt");
        send_keys(&mut app, &[L, R, R, R], Default::default());
        check(&app, "a.txt");
        send_keys(&mut app, &[L], egui::Modifiers::ALT);
        check(&app, "a.txt");
        send_keys(&mut app, &[L], Default::default());
        check(&app, "b.txt");
        assert!(app.tabs[0].reveal_match().is_some());
        app.tabs[0].pending = Some(5);
        send_keys(&mut app, &[L], Default::default());
        check(&app, "b.txt");
    }
    #[test]
    fn rapid_switch_latest_only_and_f3_close() {
        let temp = Temp::new();
        for n in 0..12 {
            fs::write(temp.0.join(format!("item{n:02}.txt")), format!("body {n}")).unwrap()
        }
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        a.tabs[0].arrive(temp.0.clone(), Nav::Open, list(&temp.0).unwrap());
        let key = |a: &mut App, key| {
            let mut input = egui::RawInput::default();
            for pressed in [true, false] {
                input.events.push(Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Default::default(),
                })
            }
            let _ = ctx.run(input, |ctx| a.draw(ctx));
        };
        assert!(a.preview);
        a.preview = false;
        key(&mut a, Key::F3);
        assert!(a.look.open && !a.preview);
        for i in 0..600 {
            a.tabs[0].select(i % 12, false, false);
            a.sync_preview(&ctx);
            a.look.pending = Some(Instant::now());
            a.sync_preview(&ctx);
            assert!(a.look.running <= 2 && a.look.content.is_none());
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        while a.look.running > 0 || a.look.pending.is_some() {
            a.process(&ctx);
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(matches!(a.look.content.as_ref(),Some(Preview::Text(t)) if t.trim()=="body 11"));
        key(&mut a, Key::Escape);
        assert!(!a.look.open && a.look.content.is_none());
        for entry in fs::read_dir(&temp.0).unwrap() {
            exclusive(&entry.unwrap().path());
        }
    }
}

#[test]
fn preview_zoom_event_stays_inside_preview() {
    for quick in [false, true] {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        a.viewed = Some(("sample.png".into(), 0));
        a.look.texture = Some(ctx.load_texture(
            "test image",
            egui::ColorImage::new([400, 200], egui::Color32::WHITE),
            Default::default(),
        ));
        let mut draw = |events: Vec<Event>| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800., 620.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| a.preview_content(ui, quick));
                },
            );
            a.look.zoom
        };
        draw(vec![]);
        assert_eq!(
            draw(vec![
                Event::PointerMoved(egui::pos2(150., 210.)),
                Event::Zoom(1.25)
            ]),
            Some(1.25)
        );
        assert_eq!(
            draw(vec![
                Event::PointerMoved(egui::pos2(990., 910.)),
                Event::Zoom(2.)
            ]),
            Some(1.25)
        );
    }
}
