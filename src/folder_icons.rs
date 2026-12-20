// SPDX-License-Identifier: MPL-2.0
//! Resolve local desktop.ini artwork away from the render thread. Never fetch icon
//! files from UNC paths or hydrate cloud placeholders while drawing a folder.
use super::*;
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::time::{Duration, Instant};

fn location(folder: &Path, ini: &str) -> Option<(PathBuf, i32)> {
    let (mut resource, mut file, mut index) = (None, None, 0);
    let mut shell = false;
    for line in ini.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.starts_with('[') {
            shell = line.eq_ignore_ascii_case("[.ShellClassInfo]");
            continue;
        }
        if !shell {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if key.eq_ignore_ascii_case("IconResource") {
            resource = Some(value)
        } else if key.eq_ignore_ascii_case("IconFile") {
            file = Some(value)
        } else if key.eq_ignore_ascii_case("IconIndex") {
            index = value.parse().unwrap_or(0)
        }
    }
    let (name, index) = if let Some(spec) = resource {
        spec.rsplit_once(',')
            .and_then(|(file, n)| Some((file, n.trim().parse::<i32>().ok()?)))
            .unwrap_or((spec, 0))
    } else {
        (file?, index)
    };
    let name = name.trim().trim_matches('"');
    if name.is_empty() || name.contains('\0') {
        return None;
    }
    let mut path = PathBuf::from(name);
    if let Some(after) = name.strip_prefix('%') {
        let (var, tail) = after.split_once('%')?;
        if ![
            "SystemRoot",
            "windir",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramData",
            "USERPROFILE",
            "LOCALAPPDATA",
            "APPDATA",
        ]
        .iter()
        .any(|key| key.eq_ignore_ascii_case(var))
        {
            return None;
        }
        path = PathBuf::from(std::env::var_os(var)?).join(tail.trim_start_matches(['\\', '/']));
    }
    let path = folder.join(path);
    matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_))).then_some((path,index))
}

fn read_icon(dir: &Path) -> Option<egui::ColorImage> {
    let ini = dir.join("desktop.ini");
    if !crate::desktop::local_file(&ini) {
        return None;
    }
    let mut data = vec![];
    fs::File::open(ini)
        .ok()?
        .take(65537)
        .read_to_end(&mut data)
        .ok()?;
    if data.len() > 65536 {
        return None;
    }
    let text = if data.starts_with(&[255, 254]) {
        String::from_utf16(
            &data[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect::<Vec<_>>(),
        )
        .ok()?
    } else {
        String::from_utf8_lossy(&data).into_owned()
    };
    let (path, index) = location(dir, &text)?;
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    crate::desktop::resource(&wide, index)
}

struct Icon {
    texture: Option<egui::TextureHandle>,
    checked: Instant,
    last_used: u64,
}
#[derive(Default)]
struct Icons {
    entries: HashMap<PathBuf, Icon>,
    queued: HashSet<PathBuf>,
    frame: u64,
    count: usize,
}
const MAX_ICONS: usize = 256;
fn queue() -> &'static mpsc::SyncSender<Job> {
    static POOL: std::sync::OnceLock<mpsc::SyncSender<Job>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Job>(MAX_ICONS);
        thread::spawn(move || {
            while let Ok(job) = rx.recv() {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            }
        });
        tx
    })
}
pub(crate) fn texture(ctx: &Context, path: &Path) -> Option<egui::TextureHandle> {
    if !path.is_absolute() || path.parent().is_none() || crate::devices::virtual_path(path) {
        return None;
    }
    let cache = ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Arc<Mutex<Icons>>>(egui::Id::new("folder-art"))
            .clone()
    });
    let frame = ctx.cumulative_pass_nr();
    let mut c = cache.lock().ok()?;
    if c.frame != frame {
        c.frame = frame;
        c.count = 0
    }
    c.count += 1;
    if c.count > MAX_ICONS {
        return None;
    }
    let current = if let Some(item) = c.entries.get_mut(path) {
        item.last_used = frame;
        if item.checked.elapsed() < Duration::from_secs(30) {
            return item.texture.clone();
        }
        item.texture.clone()
    } else {
        None
    };
    if c.queued.contains(path) {
        return current;
    }
    c.queued.insert(path.to_owned());
    let dir = path.to_owned();
    let pending = cache.clone();
    let repaint = ctx.clone();
    if queue()
        .try_send(Box::new(move || {
            let image = std::panic::catch_unwind(|| read_icon(&dir)).ok().flatten();
            let texture =
                image.map(|img| repaint.load_texture("folder artwork", img, Default::default()));
            let mut c = pending.lock().unwrap();
            c.queued.remove(&dir);
            if c.entries.len() >= MAX_ICONS && !c.entries.contains_key(&dir) {
                if let Some(old) = c
                    .entries
                    .iter()
                    .min_by_key(|(_, e)| e.last_used)
                    .map(|(p, _)| p.clone())
                {
                    c.entries.remove(&old);
                }
            }
            let visible = texture.is_some();
            let old = c.entries.insert(
                dir,
                Icon {
                    texture,
                    checked: Instant::now(),
                    last_used: frame,
                },
            );
            drop(c);
            if visible || old.is_some_and(|e| e.texture.is_some()) {
                repaint.request_repaint_after(Duration::from_millis(32));
            }
        }))
        .is_err()
    {
        c.queued.remove(path);
        drop(c);
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    current
}

pub(crate) fn paint(ui: &egui::Ui, path: &Path, center: egui::Pos2, side: f32) -> bool {
    let rect = egui::Rect::from_center_size(center, egui::Vec2::splat(side));
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let Some(t) = texture(ui.ctx(), path) else {
        return false;
    };
    ui.painter().image(
        t.id(),
        rect,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        egui::Color32::WHITE,
    );
    true
}

#[test]
fn desktop_ini_handles_relative_resources_and_rejects_remote_art() {
    let p = Path::new(r"D:\Files");
    assert_eq!(
        location(p, "[.ShellClassInfo]\nIconResource=\"My,icon.ico\",-21"),
        Some((p.join("My,icon.ico"), -21))
    );
    assert_eq!(
        location(
            p,
            "\u{feff}[.shellclassinfo]\nIconFile=first.ico\nIconIndex=3"
        ),
        Some((p.join("first.ico"), 3))
    );
    assert!(location(
        p,
        "[.ShellClassInfo]\nIconResource=\\\\example.invalid\\share\\icon.ico,0"
    )
    .is_none());
    assert!(location(p, "[Other]\nIconResource=x.ico,0").is_none());
}
