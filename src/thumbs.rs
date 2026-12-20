// SPDX-License-Identifier: MPL-2.0
//! Small, per-context thumbnail cache. No disk cache or cloud requests.
use super::*;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
#[path = "folder_icons.rs"]
pub(crate) mod folders;
type Key = (PathBuf, u64, u64);
type Job = Box<dyn FnOnce() + Send>;
// At most two decodes are active per context, even during rapid scrolling.
fn workers() -> &'static mpsc::SyncSender<Job> {
    static POOL: std::sync::OnceLock<mpsc::SyncSender<Job>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Job>(2);
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..2 {
            let rx = rx.clone();
            thread::spawn(move || loop {
                let job = rx.lock().unwrap().recv();
                let Ok(job) = job else { break };
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            });
        }
        tx
    })
}
struct Entry {
    len: u64,
    modified: u64,
    used: u64,
    texture: Option<egui::TextureHandle>,
}
#[derive(Default)]
struct Cache {
    done: HashMap<PathBuf, Entry>,
    active: HashSet<Key>,
    frame: u64,
    visible: usize,
}
const MAX: usize = 128;
pub(super) fn get(ctx: &Context, row: &FileRow) -> Option<egui::TextureHandle> {
    if row.dir {
        return (row.availability != crate::cloud::State::Online)
            .then(|| folders::texture(ctx, &row.path))
            .flatten();
    }
    let video = crate::media::video(&row.kind);
    let audio = crate::music::supports(&row.kind);
    if (audio && row.availability == crate::cloud::State::Online)
        || (!video
            && !audio
            && (row.len > 4 * 1024 * 1024
                || !matches!(
                    row.kind.as_str(),
                    "PNG" | "JPG" | "JPEG" | "BMP" | "GIF" | "WEBP" | "ICO" | "LNK"
                )))
    {
        return None;
    }
    let key;
    let cache = ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Arc<Mutex<Cache>>>(egui::Id::new("orbit-thumbnails"))
            .clone()
    });
    let frame = ctx.cumulative_pass_nr();
    {
        let mut c = cache.lock().ok()?;
        if c.frame != frame {
            c.visible = 0;
            c.frame = frame;
        }
        c.visible += 1;
        if c.visible > MAX {
            return None;
        }
        if let Some(hit) = c.done.get_mut(&row.path) {
            if hit.len == row.len && hit.modified == row.modified {
                hit.used = frame;
                return hit.texture.clone();
            }
        }
        if c.active.len() >= 2 {
            return None;
        }
        key = (row.path.clone(), row.len, row.modified);
        if !c.active.insert(key.clone()) {
            return None;
        }
    }
    let ctx_for_retry = ctx;
    let ctx = ctx.clone();
    let shortcut = row.kind == "LNK";
    let pending = cache.clone();
    let ticket = key.clone();
    if workers()
        .try_send(Box::new(move || {
            let texture = std::panic::catch_unwind(|| {
                if audio {
                    crate::music::thumbnail(&key.0)
                } else if video {
                    crate::desktop::video_frame(&key.0, 192)
                } else if shortcut {
                    crate::desktop::icon(&key.0)
                } else {
                    preview::thumbnail(&key.0)
                }
            })
            .ok()
            .flatten()
            .map(|img| ctx.load_texture("thumbnail", img, Default::default()));
            if let Ok(mut c) = cache.lock() {
                c.active.remove(&key);
                if c.done.len() >= MAX {
                    if let Some(old) = c
                        .done
                        .iter()
                        .min_by_key(|(_, entry)| entry.used)
                        .map(|(p, _)| p.clone())
                    {
                        c.done.remove(&old);
                    }
                }
                c.done.insert(
                    key.0,
                    Entry {
                        len: key.1,
                        modified: key.2,
                        texture,
                        used: frame,
                    },
                );
            }
            ctx.request_repaint();
        }))
        .is_err()
    {
        pending.lock().ok()?.active.remove(&ticket);
        ctx_for_retry.request_repaint_after(std::time::Duration::from_millis(32));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_local_thumbnail_is_bounded_and_file_released() {
        use std::os::windows::fs::OpenOptionsExt;
        let p = std::env::temp_dir().join(format!(
            "Orbit-thumb-{}-{:?}.png",
            std::process::id(),
            std::thread::current().id()
        ));
        let mut file = fs::File::create_new(&p).unwrap();
        image::RgbaImage::new(768, 384)
            .write_to(&mut file, image::ImageFormat::Png)
            .unwrap();
        drop(file);
        let got = preview::thumbnail(&p);
        let exclusive = fs::File::options()
            .write(true)
            .share_mode(0)
            .open(&p)
            .unwrap();
        drop(exclusive);
        fs::remove_file(p).unwrap();
        assert_eq!(got.unwrap().size, [192, 96]);
        assert!(preview::thumbnail(Path::new(r"\\example.invalid\share\picture.jpg")).is_none());
    }
}
