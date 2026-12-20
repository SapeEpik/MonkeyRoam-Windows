// SPDX-License-Identifier: MPL-2.0
//! Read local tags and bounded cover thumbnails on preview and thumbnail workers.
use eframe::egui;
use std::path::Path;
use windows::{
    core::HSTRING,
    Storage::{
        FileProperties::{ThumbnailMode, ThumbnailOptions, ThumbnailType},
        StorageFile,
        Streams::DataReader,
    },
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};
pub fn supports(ext: &str) -> bool {
    [
        "mp3", "wav", "wave", "flac", "m4a", "aac", "ogg", "opus", "wma", "aif", "aiff", "alac",
    ]
    .iter()
    .any(|e| ext.eq_ignore_ascii_case(e))
}
#[derive(Default)]
pub struct Song {
    pub title: String,
    artist: String,
    album: String,
    details: String,
    pub art: Option<egui::ColorImage>,
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}
pub fn thumbnail(path: &Path) -> Option<egui::ColorImage> {
    if !crate::desktop::local_file(path) {
        return None;
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED).ok()? };
    let _apt = Apartment;
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))
        .ok()?
        .get()
        .ok()?;
    cover(&file, 192)
}
fn cover(file: &StorageFile, edge: u32) -> Option<egui::ColorImage> {
    let thumb = file
        .GetThumbnailAsync(
            ThumbnailMode::MusicView,
            edge,
            ThumbnailOptions::ResizeThumbnail,
        )
        .ok()?
        .get()
        .ok()?;
    if thumb.Type().ok()? != ThumbnailType::Image {
        return None;
    }
    let n = thumb.Size().ok()?;
    if !(1..=4 * 1024 * 1024).contains(&n) {
        return None;
    }
    let reader = DataReader::CreateDataReader(&thumb.GetInputStreamAt(0).ok()?).ok()?;
    if reader.LoadAsync(n as u32).ok()?.get().ok()? != n as u32 {
        return None;
    }
    let mut data = vec![0; n as usize];
    reader.ReadBytes(&mut data).ok()?;
    let mut r = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(24 * 1024 * 1024);
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    r.limits(limits);
    let pic = r.decode().ok()?.thumbnail(edge, edge).into_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [pic.width() as usize, pic.height() as usize],
        pic.as_raw(),
    ))
}
fn clean(s: windows::core::Result<HSTRING>) -> String {
    s.unwrap_or_default()
        .to_string_lossy()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(256)
        .collect()
}
impl Song {
    pub fn read(path: &Path) -> Self {
        let mut song = Self {
            title: path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            ..Default::default()
        };
        if crate::desktop::local_file(path) {
            let _ = song.tags(path);
        }
        song
    }
    fn tags(&mut self, path: &Path) -> windows::core::Result<()> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        let _apt = Apartment;
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.get()?;
        self.art = cover(&file, 512);
        let m = file.Properties()?.GetMusicPropertiesAsync()?.get()?;
        let title = clean(m.Title());
        if !title.is_empty() {
            self.title = title;
        }
        self.artist = clean(m.Artist());
        if self.artist.is_empty() {
            self.artist = clean(m.AlbumArtist())
        }
        self.album = clean(m.Album());
        let mut info = vec![];
        if let Ok(n @ 1..) = m.TrackNumber() {
            info.push(format!("Track {n}"))
        }
        if let Ok(n @ 1..) = m.Year() {
            info.push(n.to_string())
        }
        if let Ok(n @ 1000..) = m.Bitrate() {
            info.push(format!("{} kbps", n / 1000))
        }
        self.details = info.join("  ·  ");
        Ok(())
    }
    pub fn caption(&self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            for (s, sz, c) in [
                (&self.title, 17., crate::view::ink()),
                (&self.artist, 14., crate::view::accent()),
                (&self.album, 13., crate::view::muted()),
                (&self.details, 12., crate::view::muted()),
            ] {
                if !s.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(s).size(sz).color(c)).truncate())
                        .on_hover_text(s);
                }
            }
        });
    }
}

#[cfg(test)]
pub fn verify(path: &Path) {
    let song = Song::read(path);
    assert_eq!(song.title, "Evening Light");
    assert_eq!(song.artist, "Orbit Studio");
    assert_eq!(song.album, "Horizon");
    assert!(song.details.contains("Track 3"));
    let img = song.art.expect("embedded artwork");
    assert!(img.width() <= 512 && img.pixels.iter().any(|c| c != &img.pixels[0]));
    let missing = Song::read(&path.with_file_name("Untitled.flac"));
    assert_eq!(missing.title, "Untitled");
    assert!(missing.art.is_none());
}
pub fn paint_cover(ui: &egui::Ui, t: &egui::TextureHandle, square: egui::Rect, radius: u8) {
    use egui::Rect;
    let sz = t.size_vec2();
    let aspect = sz.x / sz.y;
    let crop = egui::vec2((1. / aspect).min(1.), aspect.min(1.));
    egui::Image::new(t)
        .uv(Rect::from_center_size(egui::pos2(0.5, 0.5), crop))
        .corner_radius(radius)
        .paint_at(ui, square);
}
pub fn artwork(
    ui: &mut egui::Ui,
    song: &Song,
    cover: Option<&egui::TextureHandle>,
    width: f32,
) -> egui::Response {
    use egui::{Color32 as C, Rect, Vec2};
    let side = width.min(300.).min((ui.available_height() - 230.).max(88.));
    let (r, response) = ui.allocate_exact_size(egui::vec2(width, side + 10.), egui::Sense::click());
    let p = ui.painter();
    let square = Rect::from_center_size(r.center(), Vec2::splat(side));
    p.rect_filled(
        square.translate(egui::vec2(0., 3.)),
        12.,
        C::from_black_alpha(65),
    );
    if let Some(t) = cover {
        paint_cover(ui, t, square, 12);
    } else {
        let accent = crate::view::accent();
        p.rect_filled(
            square,
            12.,
            C::from_rgb(28, 32, 55).lerp_to_gamma(accent, 0.19),
        );
        p.circle_filled(r.center(), side * 0.42, C::from_rgb(19, 20, 32));
        for i in 0..10 {
            p.circle_stroke(
                r.center(),
                side * (0.21 + 0.021 * i as f32),
                (1., C::from_white_alpha(12)),
            );
        }
        p.circle_filled(r.center(), side * 0.17, accent);
        crate::view::symbol(
            ui,
            r.center(),
            "\u{e8d6}",
            side * 0.18,
            C::from_rgb(18, 21, 36),
        );
    }
    song.caption(ui);
    response
}
