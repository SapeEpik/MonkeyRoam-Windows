// SPDX-License-Identifier: MPL-2.0
//! Per-listing media properties. Details requests visible items only. Sorting opts
//! in to the rest of the folder and reorders once, after the last result arrives.
use super::*;
use windows::{
    core::HSTRING,
    Storage::StorageFile,
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

#[derive(Default, Copy, Clone, Debug)]
struct Facts {
    ticks: u64,
    width: u32,
    height: u32,
}
impl Facts {
    fn key(self, col: usize) -> Option<u64> {
        match col {
            4 if self.ticks > 0 => Some(self.ticks),
            5 if self.width != 0 && self.height != 0 => {
                Some(self.width as u64 * self.height as u64)
            }
            6 if self.width != 0 && self.height != 0 => {
                Some((self.width as u64) << 32 | self.height as u64)
            }
            _ => None,
        }
    }
    fn text(self, col: usize) -> String {
        let Some(n) = self.key(col) else {
            return "—".into();
        };
        match col {
            4 => {
                let s = n / 10_000_000;
                format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
            }
            5 => format!("{:.2} MP", n as f64 / 1e6),
            _ => format!("{} × {}", self.width, self.height),
        }
    }
}

fn supported(row: &FileRow) -> bool {
    !row.dir
        && row.availability != crate::cloud::State::Online
        && !crate::devices::virtual_path(&row.path)
        && (matches!(
            row.kind.as_str(),
            "PNG"
                | "JPG"
                | "JPEG"
                | "BMP"
                | "GIF"
                | "WEBP"
                | "ICO"
                | "TIF"
                | "TIFF"
                | "HEIC"
                | "AVIF"
        ) || crate::media::video(&row.kind)
            || crate::music::supports(&row.kind))
}
fn properties(row: &FileRow) -> Option<Facts> {
    if !crate::desktop::local_file(&row.path) {
        return None;
    }
    let mut facts = Facts::default();
    let video = crate::media::video(&row.kind);
    let music = crate::music::supports(&row.kind);
    if !video && !music {
        let dimensions = image::image_dimensions(&row.path).ok();
        if let Some((width, height)) = dimensions {
            return Some(Facts {
                width,
                height,
                ..Default::default()
            });
        }
    }
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(row.path.as_os_str()))
        .ok()?
        .get()
        .ok()?;
    let info = file.Properties().ok()?;
    if video {
        let v = info.GetVideoPropertiesAsync().ok()?.get().ok()?;
        facts.ticks = v.Duration().map_or(0, |t| t.Duration.max(0) as u64);
        facts.width = v.Width().unwrap_or_default();
        facts.height = v.Height().unwrap_or_default();
    } else if music {
        let song = info.GetMusicPropertiesAsync().ok()?.get().ok()?;
        facts.ticks = song.Duration().ok()?.Duration.max(0) as u64;
    } else {
        let image = info.GetImagePropertiesAsync().ok()?.get().ok()?;
        facts.width = image.Width().ok()?;
        facts.height = image.Height().ok()?;
    }
    Some(facts)
}

#[derive(Default)]
pub(crate) struct Media {
    values: HashMap<usize, Facts>,
    batch: Option<Receiver<(usize, Facts)>>,
    next: usize,
    available: Option<bool>,
    sort_pending: bool,
}
impl Media {
    pub fn key(&self, idx: usize, col: usize) -> Option<u64> {
        self.values.get(&idx)?.key(col)
    }
    pub fn display(&self, idx: usize, col: usize, row: &FileRow) -> String {
        if let Some(value) = self.values.get(&idx) {
            value.text(col)
        } else if supported(row) {
            "…".into()
        } else {
            "—".into()
        }
    }
    pub fn available(&mut self, rows: &[FileRow]) -> bool {
        *self
            .available
            .get_or_insert_with(|| rows.iter().any(supported))
    }
    pub fn pending(&self) -> bool {
        self.sort_pending
    }
    fn start(&mut self, ctx: &Context, rows: &Arc<Vec<FileRow>>, ids: Vec<usize>) {
        if ids.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.batch = Some(rx);
        let rows = rows.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
            for id in ids {
                let facts = std::panic::catch_unwind(|| properties(&rows[id]))
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                if tx.send((id, facts)).is_err() {
                    break;
                }
            }
            if init {
                unsafe { RoUninitialize() }
            }
            drop(tx);
            ctx.request_repaint();
        });
    }
    pub fn visible(&mut self, ctx: &Context, rows: &Arc<Vec<FileRow>>, visible: &[usize]) {
        if self.batch.is_some() {
            return;
        }
        let ids = visible
            .iter()
            .copied()
            .filter(|i| !self.values.contains_key(i) && supported(&rows[*i]))
            .take(48)
            .collect();
        self.start(ctx, rows, ids)
    }
    fn update(&mut self, ctx: &Context, rows: &Arc<Vec<FileRow>>, sorted: bool) -> bool {
        if let Some(rx) = &self.batch {
            loop {
                match rx.try_recv() {
                    Ok((id, facts)) => {
                        self.sort_pending |= sorted;
                        self.values.insert(id, facts);
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.batch = None;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => return false,
                }
            }
        }
        if !sorted {
            self.sort_pending = false;
            return false;
        }
        if self.next < rows.len() {
            let mut ids = Vec::new();
            while self.next < rows.len() && ids.len() < 256 {
                let id = self.next;
                self.next += 1;
                if !self.values.contains_key(&id) && supported(&rows[id]) {
                    ids.push(id)
                }
            }
            if !ids.is_empty() {
                self.sort_pending = true;
                self.start(ctx, rows, ids);
                return false;
            }
        }
        std::mem::take(&mut self.sort_pending)
    }
}
pub(crate) fn update(ctx: &Context, t: &mut Tab) {
    if t.sizes.media.update(ctx, &t.rows, t.sort >= 4) {
        let current = t.cursor.and_then(|pos| t.visible.get(pos)).copied();
        t.order();
        t.cursor = current.and_then(|id| t.visible.iter().position(|&i| i == id));
    }
}

pub(crate) fn columns(w: f32, has_media: bool, sort: usize) -> [(usize, &'static str, f32); 7] {
    let mut result = [(0, "", 0.); 7];
    result[..4].copy_from_slice(&super::columns(w));
    if w < 265. || !has_media {
        return result;
    }
    let mut needed = 0.;
    let widths = if w >= 925. {
        [96., 110., 126.]
    } else if w >= 610. {
        [
            91.,
            if sort == 5 { 110. } else { 0. },
            if sort == 5 { 0. } else { 119. },
        ]
    } else {
        match sort {
            5 => [0., 102., 0.],
            6 => [0., 0., 116.],
            _ => [91., 0., 0.],
        }
    };
    for (i, key) in ["Duration", "Resolution", "Dimensions"]
        .into_iter()
        .enumerate()
    {
        result[4 + i] = (4 + i, key, widths[i]);
        needed += widths[i];
    }
    for j in [2, 1, 3] {
        if result[0].2 - needed < 168. {
            result[0].2 += result[j].2;
            result[j].2 = 0.
        }
    }
    result[0].2 -= needed;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn media_columns_fit_narrow_and_split_panes() {
        for w in [140., 265., 302., 450., 610., 800., 925., 1400.] {
            for sort in 0..7 {
                let c = columns(w, true, sort);
                assert!(c.iter().all(|x| x.2 >= 0.));
                assert!((c.iter().map(|x| x.2).sum::<f32>() - w).abs() < 0.01);
                if sort >= 4 && w >= 265. {
                    assert!(c[sort].2 > 0.)
                }
            }
        }
    }
    #[test]
    fn media_sort_by_time_area_or_width_and_height() {
        let a = Facts {
            ticks: 36_610_000_000,
            width: 1920,
            height: 1080,
        };
        let b = Facts {
            ticks: 5_000_000,
            width: 1800,
            height: 1800,
        };
        assert_eq!(a.text(4), "1:01:01");
        assert_eq!(a.text(5), "2.07 MP");
        assert_eq!(a.text(6), "1920 × 1080");
        assert!(a.key(4) > b.key(4) && a.key(5) < b.key(5) && a.key(6) > b.key(6));
        assert_eq!(Facts::default().key(5), None);
    }
}
