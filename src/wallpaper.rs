// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::sync::mpsc::{self, Receiver};

#[derive(Default)]
pub(crate) struct Wallpaper {
    pub path: Option<PathBuf>,
    requested: Option<PathBuf>,
    texture: Option<egui::TextureHandle>,
    loading: Option<Receiver<Option<egui::ColorImage>>>,
    pub failed: bool,
}

fn decode(path: &Path) -> Option<egui::ColorImage> {
    let file = fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > 32 * 1024 * 1024 {
        return None;
    }
    let mut reader = image::ImageReader::new(std::io::BufReader::new(file))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let pixels = img.thumbnail(1920, 1200).to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [pixels.width() as usize, pixels.height() as usize],
        &pixels,
    ))
}
impl Wallpaper {
    pub fn update(&mut self, ctx: &Context) {
        if self.path != self.requested {
            self.requested = self.path.clone();
            self.failed = false;
            self.texture = None;
            self.loading = None;
            if let Some(path) = self.path.clone() {
                let (tx, rx) = mpsc::channel();
                self.loading = Some(rx);
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(decode(&path));
                    ctx.request_repaint();
                });
            }
        }
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(Some(img)) => {
                    self.texture =
                        Some(ctx.load_texture("folder-background", img, Default::default()))
                }
                Err(mpsc::TryRecvError::Empty) => return,
                _ => self.failed = true,
            }
            self.loading = None;
        }
    }
    pub fn paint(&self, ui: &egui::Ui, r: egui::Rect) {
        if let Some(tex) = &self.texture {
            if !r.is_positive() {
                return;
            }
            let dim = tex.size_vec2();
            let factor = (r.width() / dim.x).max(r.height() / dim.y);
            let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), r.size() / (dim * factor));
            ui.painter()
                .image(tex.id(), r, uv, egui::Color32::from_white_alpha(42));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decodes_and_rejects_bad_backgrounds() {
        assert!(decode(Path::new("Cargo.toml")).is_none());
        assert!(decode(Path::new("Orbit.ico")).is_some());
        assert!(decode(Path::new("missing-background.404")).is_none());
    }
}
