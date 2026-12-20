// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
pub(crate) struct World(PathBuf);
impl World {
    pub(crate) fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "Orbit-{}-{}-{}",
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    pub(crate) fn file(&self, name: &str) -> PathBuf {
        let p = self.0.join(name);
        fs::write(&p, b"orbit").unwrap();
        p
    }
    pub(crate) fn folder(&self, name: &str) -> PathBuf {
        let p = self.0.join(name);
        fs::create_dir(&p).unwrap();
        p
    }
    fn tab(&self) -> Tab {
        let mut t = Tab::new(self.0.clone());
        t.arrive(self.0.clone(), Nav::Initial, list(&self.0).unwrap());
        t
    }
}
impl Drop for World {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
fn keyboard_frame(a: &mut App, ctx: &Context, events: Vec<Event>) -> egui::FullOutput {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000., 650.),
        )),
        events,
        ..Default::default()
    };
    ctx.run(raw, |ctx| a.draw(ctx))
}
fn key_event(key: Key, shift: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers {
            shift,
            ..Default::default()
        },
    }
}
fn keyboard_setup(w: &World) -> (App, Context) {
    let ctx = Context::default();
    view::theme(&ctx);
    let mut a = App::start(&ctx, vec![HOME.into()], true);
    a.tabs[0] = w.tab();
    a.tabs[0].select(0, false, false);
    (a, ctx)
}
#[test]
fn mount_picker_browses_and_confirms_inside_orbit() {
    let w = World::new();
    w.folder("Images");
    w.file("Images\\Demo.VhDx");
    w.file("Images\\Old.iso.txt");
    w.file("First.ISO");
    w.file("Second.vhd");
    let (mut a, ctx) = keyboard_setup(&w);
    a.demo = false;
    a.show_mount(None);
    let frame = |a: &mut App, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(850., 560.),
                )),
                events,
                ..Default::default()
            },
            |ctx| a.disks_ui(ctx),
        )
    };
    let find = |a: &mut App, label: &str| {
        let until = Instant::now() + std::time::Duration::from_secs(3);
        for _ in 0..3 {
            frame(a, vec![]);
        }
        loop {
            let out = frame(a, vec![]);
            let mut labels = Vec::new();
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    let text = t.galley.text();
                    assert_ne!(text, "Old.iso.txt");
                    if text == label {
                        return t.pos + t.galley.size() * 0.5;
                    }
                    labels.push(text);
                }
            }
            assert!(Instant::now() < until, "missing {label} in {labels:?}");
            thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let click = |a: &mut App, label: &str| {
        let pos = find(a, label);
        for pressed in [true, false] {
            frame(
                a,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    };
    click(&mut a, "Browse…");
    find(&mut a, "First.ISO");
    find(&mut a, "Second.vhd");
    click(&mut a, "Images");
    find(&mut a, "Demo.VhDx");
    click(&mut a, "↑");
    click(&mut a, "Images");
    click(&mut a, "Demo.VhDx");
    find(&mut a, "Mount disk");
    click(&mut a, "Browse…");
    find(&mut a, "Demo.VhDx");
    click(&mut a, "Cancel");
    find(&mut a, "Mount disk");
    click(&mut a, "Browse…");
    find(&mut a, "Demo.VhDx");
    frame(&mut a, vec![key_event(Key::Escape, false)]);
    find(&mut a, "Mount disk");
    assert!(a.disks.open && !a.busy);
    click(&mut a, "Cancel");
    assert!(!a.disks.open && !a.busy);
}

#[test]
fn shift_escape_reviews_files_and_folders_without_deleting() {
    for directory in [false, true] {
        let w = World::new();
        let p = if directory {
            w.folder("keep")
        } else {
            w.file("keep.txt")
        };
        let (mut a, ctx) = keyboard_setup(&w);
        a.demo = false;
        keyboard_frame(&mut a, &ctx, vec![key_event(Key::Escape, true)]);
        let dialog = a.dialog.as_ref().unwrap();
        assert!(dialog.detail.contains("cannot be undone"));
        assert!(matches!(
            dialog.op,
            Some(Change::CheckingDelete(_) | Change::Permanent(_))
        ));
        let mut release = key_event(Key::Escape, true);
        if let Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        keyboard_frame(&mut a, &ctx, vec![release]);
        assert!(a.dialog.is_some() && p.exists());
        keyboard_frame(&mut a, &ctx, vec![key_event(Key::Escape, false)]);
        assert!(a.dialog.is_none() && p.exists());
    }
}
#[test]
fn windows_shift_delete_cut_event_requires_review() {
    for layout in [0, 2] {
        let w = World::new();
        let p = w.file("keep.txt");
        let (mut a, ctx) = keyboard_setup(&w);
        a.tabs[0].layout = layout;
        a.demo = false;
        keyboard_frame(&mut a, &ctx, vec![]);
        let _ = ctx.run(
            egui::RawInput {
                modifiers: egui::Modifiers::SHIFT,
                events: vec![Event::Cut],
                ..Default::default()
            },
            |ctx| a.draw(ctx),
        );
        assert!(matches!(
            a.dialog.as_ref().and_then(|d| d.op.as_ref()),
            Some(Change::CheckingDelete(_) | Change::Permanent(_))
        ));
        assert!(a.cut.is_none());
        keyboard_frame(&mut a, &ctx, vec![key_event(Key::Escape, false)]);
        assert!(p.exists() && a.dialog.is_none());
    }
}
#[test]
fn keyboard_permanent_requires_confirmation_and_preserves_recycle() {
    let w = World::new();
    let p = w.file("keep.txt");
    let (mut a, ctx) = keyboard_setup(&w);
    a.demo = false;
    keyboard_frame(&mut a, &ctx, vec![key_event(Key::Delete, true)]);
    assert!(matches!(
        a.dialog.as_ref().and_then(|d| d.op.as_ref()),
        Some(Change::CheckingDelete(_) | Change::Permanent(_))
    ));
    assert!(p.exists());
    keyboard_frame(&mut a, &ctx, vec![key_event(Key::Escape, false)]);
    assert!(a.dialog.is_none() && p.exists());
    let mut release = key_event(Key::Delete, true);
    if let Event::Key { pressed, .. } = &mut release {
        *pressed = false;
    }
    keyboard_frame(&mut a, &ctx, vec![release]);
    keyboard_frame(&mut a, &ctx, vec![key_event(Key::Delete, false)]);
    assert!(matches!(a.dialog.unwrap().op, Some(Change::Recycle(_))));
    assert!(p.exists());
}
fn reviewed(tab: &Tab) -> metadata::permanent::Plan {
    let dialog = metadata::permanent::review(tab, &Context::default());
    let Some(Change::CheckingDelete(rx)) = dialog.op else {
        panic!()
    };
    rx.recv_timeout(std::time::Duration::from_secs(8))
        .unwrap()
        .unwrap()
}
#[test]
fn permanent_removes_selected_tree_and_file_only() {
    let w = World::new();
    let folder = w.folder("資料");
    let sub = folder.join("sub");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("nested"), b"test").unwrap();
    let file = w.file("delete.txt");
    let keep = w.file("keep.txt");
    let mut tab = w.tab();
    tab.selected.extend(
        tab.rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.path != keep)
            .map(|(i, _)| i),
    );
    let plan = reviewed(&tab);
    assert!(file.exists() && folder.exists());
    let done = std::cell::Cell::new(0);
    assert_eq!(plan.len(), 2);
    plan.execute_progress(|| done.set(done.get() + 1)).unwrap();
    assert_eq!(done.get(), 2);
    assert!(!file.exists() && !folder.exists());
    assert_eq!(fs::read(keep).unwrap(), b"orbit");
}
#[test]
fn permanent_preflight_rejects_replaced_item_before_any_delete() {
    let w = World::new();
    let first = w.file("a");
    let last = w.file("b");
    let mut tab = w.tab();
    tab.selected.extend([0, 1]);
    let plan = reviewed(&tab);
    fs::rename(&last, w.0.join("original")).unwrap();
    w.file("b");
    assert!(plan.execute().is_err());
    assert!(first.exists() && last.exists());
}
#[test]
fn permanent_checks_live_directory_timestamp_at_confirmation() {
    let w = World::new();
    let dir = w.folder("folder");
    let mut tab = w.tab();
    Arc::make_mut(&mut tab.rows)[0].modified = 0;
    tab.select(0, false, false);
    let plan = reviewed(&tab);
    thread::sleep(std::time::Duration::from_millis(30));
    let late = dir.join("late.txt");
    fs::write(&late, b"new arrival").unwrap();
    assert!(plan.execute().is_err());
    assert!(late.exists());
}
#[test]
fn permanent_never_traverses_a_junction() {
    let w = World::new();
    let outside = World::new();
    let keep = outside.file("keep.txt");
    let dir = w.folder("inside");
    let link = dir.join("shortcut");
    crate::transfer_tests::create_junction(&link, &outside.0);
    let mut tab = w.tab();
    tab.select(0, false, false);
    assert!(reviewed(&tab).execute().is_err());
    assert_eq!(fs::read(keep).unwrap(), b"orbit");
    fs::remove_dir(link).unwrap();
}
#[test]
fn keyboard_unmatched_prefix_blocks_delete_and_backspace_recovers() {
    let w = World::new();
    w.file("Alpha");
    w.file("Blue sky");
    let (mut a, ctx) = keyboard_setup(&w);
    a.demo = false;
    keyboard_frame(&mut a, &ctx, vec![Event::Text("blue sx".into())]);
    assert!(a.tabs[0].jump.missing());
    keyboard_frame(&mut a, &ctx, vec![key_event(Key::Delete, true)]);
    assert!(a.dialog.is_none());
    keyboard_frame(&mut a, &ctx, vec![key_event(Key::Backspace, false)]);
    assert_eq!(label(&a.tabs[0].paths()[0]), "Blue sky");
    assert!(!a.tabs[0].jump.missing());
}
#[test]
fn keyboard_prefix_cycles_filters_and_times_out() {
    let w = World::new();
    for name in ["Alpha", "Album", "Berlin", "Beta", "Åland"] {
        w.file(name);
    }
    let (mut a, ctx) = keyboard_setup(&w);
    let mut press = |text: &str, time: f64| {
        let _ = ctx.run(
            egui::RawInput {
                time: Some(time),
                events: vec![Event::Text(text.into())],
                ..Default::default()
            },
            |ctx| {
                a.tabs[0].typeahead(ctx);
            },
        );
        label(&a.tabs[0].paths()[0])
    };
    assert_eq!(press("B", 0.), "Berlin");
    assert_eq!(press("b", 0.1), "Beta");
    assert_eq!(press("b", 0.2), "Berlin");
    assert_eq!(press("et", 0.3), "Beta");
    assert_eq!(press("ål", 1.5), "Åland");
    assert_eq!(press("z", 1.6), "Åland");
    let t = &mut a.tabs[0];
    t.query = "e".into();
    t.filter();
    t.select(0, false, false);
    let _ = ctx.run(
        egui::RawInput {
            time: Some(3.),
            events: vec![Event::Text("al".into())],
            ..Default::default()
        },
        |ctx| {
            a.tabs[0].typeahead(ctx);
        },
    );
    assert_eq!(a.tabs[0].query, "e");
    assert_eq!(a.tabs[0].visible.len(), 2);
    assert_eq!(label(&a.tabs[0].paths()[0]), "Berlin");
}
#[test]
fn keyboard_reveals_offscreen_matches_in_all_views() {
    let w = World::new();
    for i in 0..120 {
        w.file(&format!("entry-{i:03}.txt"));
    }
    let finish = w.file("Zoom.txt");
    for layout in 0..5 {
        let (mut a, ctx) = keyboard_setup(&w);
        a.tabs[0].layout = layout;
        for _ in 0..3 {
            keyboard_frame(&mut a, &ctx, vec![]);
        }
        keyboard_frame(&mut a, &ctx, vec![Event::Text("zo".into())]);
        assert_eq!(
            a.tabs[0].paths(),
            std::slice::from_ref(&finish),
            "layout {layout}"
        );
        let out = keyboard_frame(&mut a, &ctx, vec![]);
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().contains("Zoom.txt")&&s.clip_rect.contains(t.pos+t.galley.size()*0.5))),"not visible in layout {layout}");
    }
}
#[test]
fn incoming_windows_drop_targets_hovered_folder() {
    let world = World::new();
    let folder = world.folder("Destination");
    let outside = World::new();
    let paths = vec![outside.file("First.txt"), outside.file("Second.txt")];
    let (mut app, ctx) = keyboard_setup(&world);
    for _ in 0..3 {
        keyboard_frame(&mut app, &ctx, vec![]);
    }
    let out = keyboard_frame(&mut app, &ctx, vec![]);
    let pos = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "Destination" => {
                Some(t.pos + t.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap();
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000., 650.),
        )),
        events: vec![Event::PointerMoved(pos)],
        dropped_files: paths
            .iter()
            .map(|p| egui::DroppedFile {
                path: Some(p.clone()),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let _ = ctx.run(raw, |ctx| app.draw(ctx));
    assert!(
        matches!(app.dialog.as_ref().and_then(|d|d.op.as_ref()),Some(Change::Transfer(files,dest,Mode::Copy,Policy::Fail)) if files==&paths && dest==&folder)
    );
    assert!(paths.iter().all(|p| p.exists()));
}
#[test]
fn marquee_and_folder_drop() {
    let w = World::new();
    let folder = w.folder("Target");
    w.file("One.txt");
    w.file("Two.txt");
    for layout in 0..5 {
        let (mut a, ctx) = keyboard_setup(&w);
        a.tabs[0].layout = layout;
        a.tabs[0].tile_size = 80.;
        a.tabs[0].selected.clear();
        for _ in 0..3 {
            keyboard_frame(&mut a, &ctx, vec![]);
        }
        let out = keyboard_frame(&mut a, &ctx, vec![]);
        let locate = |label: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap()
        };
        let one = locate("One.txt");
        let two = locate("Two.txt");
        let target = locate("Target");
        let stroke = |a: &mut App, p, q| {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            keyboard_frame(a, &ctx, vec![Event::PointerMoved(p), button(p, true)]);
            keyboard_frame(a, &ctx, vec![Event::PointerMoved(q)]);
            let live = keyboard_frame(a, &ctx, vec![Event::PointerMoved(q)]);
            if q == one {
                assert_eq!(
                    a.tabs[0].selected.len(),
                    2,
                    "live selection in layout {layout}"
                );
                assert!(live.shapes.iter().any(
                    |s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="2 selected")
                ));
            } else {
                assert!(live.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Copy to Target")),"missing destination in {layout}");
            }
            keyboard_frame(a, &ctx, vec![Event::PointerMoved(q), button(q, false)]);
        };
        let start = if matches!(layout, 2 | 4) {
            two + egui::vec2(0., 32.)
        } else {
            two + egui::vec2(94., 0.)
        };
        stroke(&mut a, start, one);
        assert_eq!(
            a.tabs[0].selected.len(),
            2,
            "layout {layout} start {start:?}, end {one:?}"
        );
        stroke(&mut a, one, target);
        assert!(
            matches!(a.dialog.as_ref().and_then(|d|d.op.as_ref()),Some(Change::Transfer(paths,dest,Mode::Copy,Policy::Fail)) if paths.len()==2&&dest==&folder)
        );
        assert!(folder.read_dir().unwrap().next().is_none());
    }
}
#[test]
fn keyboard_click_type_and_confirm_only_matched_target() {
    let w = World::new();
    let keep = w.file("Alpha.txt");
    let gone = w.file("Beta.txt");
    let (mut a, ctx) = keyboard_setup(&w);
    a.demo = false;
    a.tabs[0].selected.clear();
    let click = |app: &mut App, text: &str| {
        let out = keyboard_frame(app, &ctx, vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {text}"));
        for pressed in [true, false] {
            keyboard_frame(
                app,
                &ctx,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    };
    for _ in 0..3 {
        keyboard_frame(&mut a, &ctx, vec![]);
    }
    click(&mut a, "Alpha.txt");
    assert!(a.tabs[0].selected.len() == 1);
    keyboard_frame(&mut a, &ctx, vec![Event::Text("b".into())]);
    assert_eq!(a.tabs[0].paths(), std::slice::from_ref(&gone));
    keyboard_frame(&mut a, &ctx, vec![key_event(Key::Delete, true)]);
    let start = Instant::now();
    while !matches!(
        a.dialog.as_ref().and_then(|d| d.op.as_ref()),
        Some(Change::Permanent(_))
    ) {
        assert!(start.elapsed().as_secs() < 5);
        thread::sleep(std::time::Duration::from_millis(5));
        keyboard_frame(&mut a, &ctx, vec![]);
    }
    assert!(gone.exists());
    click(&mut a, "Delete permanently");
    assert!(a.busy);
    while a.busy {
        assert!(start.elapsed().as_secs() < 10);
        thread::sleep(std::time::Duration::from_millis(5));
        a.process(&ctx);
    }
    assert!(!gone.exists() && keep.exists());
}
#[test]
fn keyboard_filter_and_split_focus_are_isolated() {
    let w = World::new();
    w.file("Alpha");
    let beta = w.file("Beta");
    let (mut a, ctx) = keyboard_setup(&w);
    a.tabs.push(w.tab());
    a.tabs[1].select(0, false, false);
    a.panes.push(1);
    a.active = 1;
    keyboard_frame(&mut a, &ctx, vec![Event::Text("b".into())]);
    assert_eq!(a.tabs[1].paths(), [beta]);
    assert_eq!(label(&a.tabs[0].paths()[0]), "Alpha");
    a.focus = Some(Key::F);
    keyboard_frame(&mut a, &ctx, vec![]);
    keyboard_frame(&mut a, &ctx, vec![Event::Text("Alpha".into())]);
    assert_eq!(a.tabs[1].query, "Alpha");
    assert!(a.tabs[1].jump.status(&ctx).is_none());
    assert!(a.tabs[0].query.is_empty());
}
#[test]
fn winforms_tabs() {
    assert_eq!(
        restore("\u{feff}orbit:home\r\nC:\\Docs\r\n\\\\nas\\share\r\n"),
        [
            PathBuf::from(HOME),
            PathBuf::from("C:\\Docs"),
            PathBuf::from("\\\\nas\\share")
        ]
    );
}
#[test]
fn fallback() {
    assert_eq!(restore("\nrelative\n"), [PathBuf::from(HOME)])
}
#[test]
fn windows_names() {
    let w = World::new();
    for name in [
        "",
        "..",
        "a.",
        "AUX",
        "nul.txt",
        "C:foo",
        r"..\escape",
        "bad*",
        "bad/",
        "COM1.log",
        "space ",
        "a\0b",
        "LPT²",
    ] {
        assert!(target(&w.0, name).is_err(), "{name}")
    }
}
#[test]
fn create_and_rename() {
    let w = World::new();
    Change::Create(w.0.clone()).execute("one").unwrap();
    let p = w.file("one/test");
    Change::Rename(p).execute("café.txt").unwrap();
    Change::Rename(w.0.join("one")).execute("two").unwrap();
    assert_eq!(fs::read(w.0.join("two/café.txt")).unwrap(), b"orbit");
}
#[test]
fn case_only_rename_keeps_contents() {
    let w = World::new();
    Change::Rename(w.file("lower.txt"))
        .execute("LOWER.txt")
        .unwrap();
    assert_eq!(
        fs::read_dir(&w.0)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .file_name(),
        "LOWER.txt"
    );
    assert_eq!(fs::read(w.0.join("LOWER.txt")).unwrap(), b"orbit");
}
#[test]
fn no_replace() {
    let w = World::new();
    let p = w.file("a");
    let q = w.file("b");
    fs::write(&q, b"keep").unwrap();
    assert!(Change::Rename(p.clone()).execute("B").is_err());
    assert!(p.exists());
    assert_eq!(fs::read(q).unwrap(), b"keep");
}
#[test]
fn copy_unicode() {
    let w = World::new();
    let d = w.folder("out");
    let p = w.file("東京 🪐.txt");
    copy_result(&d, &[p]).unwrap();
    assert_eq!(fs::read(d.join("東京 🪐.txt")).unwrap(), b"orbit")
}
#[test]
fn collision_batch() {
    let w = World::new();
    let d = w.folder("out");
    w.folder("nested");
    let files = [w.file("One"), w.file("nested/one")];
    assert!(copy_result(&d, &files).is_err());
    assert!(!d.join("One").exists())
}
#[test]
fn missing_source() {
    let w = World::new();
    let d = w.folder("out");
    assert!(copy_result(&d, &[w.file("first"), w.0.join("missing")]).is_err());
    assert!(!d.join("first").exists())
}
#[test]
fn empty_folder_copy() {
    let w = World::new();
    copy_result(&w.folder("out"), &[w.folder("a")]).unwrap();
    assert!(w.0.join("out/a").is_dir())
}
#[test]
fn locked_source() {
    use std::os::windows::fs::OpenOptionsExt;
    let w = World::new();
    let p = w.file("a");
    let _handle = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&p)
        .unwrap();
    assert!(copy_result(&w.folder("out"), &[p]).is_err())
}
#[test]
fn self_copy() {
    let w = World::new();
    assert!(copy_result(&w.0, &[w.file("a")]).is_err())
}
#[test]
fn existing_target() {
    let w = World::new();
    let d = w.folder("out");
    w.file("out/a");
    let p = w.file("a");
    fs::write(&p, b"changed").unwrap();
    assert!(copy_result(&d, &[p]).is_err());
    assert_eq!(fs::read(d.join("a")).unwrap(), b"orbit")
}
#[test]
fn bounded_text() {
    let w = World::new();
    let p = w.file("long.txt");
    fs::write(&p, "x".repeat(65000)).unwrap();
    let Preview::Text(s) = preview(&p).unwrap() else {
        panic!()
    };
    assert!(s.ends_with('…'));
    assert!(s.lines().all(|l| l.len() <= 160));
    assert!(s.len() < 33000)
}
#[test]
fn picture_and_unlock() {
    let w = World::new();
    let p = w.0.join("image.png");
    image::RgbaImage::new(120, 80).save(&p).unwrap();
    let Preview::Image(i) = preview(&p).unwrap() else {
        panic!()
    };
    assert!(i.width() > 0);
    fs::remove_file(p).unwrap();
}
#[test]
fn broken_image() {
    let w = World::new();
    assert!(preview(&w.file("invalid.png")).is_err());
    assert!(matches!(
        preview(&w.folder("folder.png")),
        Ok(Preview::Text(_))
    ))
}
#[test]
fn history() {
    let w = World::new();
    let mut t = w.tab();
    let p = w.folder("a");
    t.arrive(p.clone(), Nav::Open, vec![]);
    t.arrive(w.0.clone(), Nav::Back, vec![]);
    assert_eq!(t.forward.last(), Some(&p));
    t.arrive(p, Nav::Forward, vec![]);
    assert_eq!(t.back.last(), Some(&w.0));
}
#[test]
fn filter_and_range() {
    let w = World::new();
    for name in ["Zürich", "b", "a", "c"] {
        w.file(name);
    }
    let mut t = w.tab();
    t.select(0, false, false);
    t.select(2, false, true);
    assert_eq!(t.selected.len(), 3);
    t.select(1, true, false);
    assert_eq!(t.selected.len(), 2);
    t.query = "ZÜR".into();
    t.filter();
    assert_eq!(t.visible.len(), 1);
    assert!(t.selected.is_empty());
}
#[test]
fn large_folder() {
    let w = World::new();
    for n in 0..1203 {
        w.file(&format!("row-{n:04}"));
    }
    let mut t = w.tab();
    assert_eq!(t.visible.len(), 1203);
    t.query = "ROW-07".into();
    t.filter();
    assert_eq!(t.visible.len(), 100)
}
#[test]
fn folders_stay_first() {
    let w = World::new();
    w.file("a");
    w.folder("z");
    let mut t = w.tab();
    for sort in 0..4 {
        t.sort = sort;
        t.reverse = true;
        t.order();
        assert!(t.rows[t.visible[0]].dir)
    }
}
fn app(ctx: &Context) -> App {
    App::start(ctx, vec![HOME.into()], true)
}
#[test]
fn stale_messages() {
    let ctx = Context::default();
    let mut a = app(&ctx);
    a.tabs[0].pending = Some(99);
    a.tx.send(Msg::Listed(
        98,
        "wrong".into(),
        Nav::Open,
        Ok(vec![].into()),
    ))
    .unwrap();
    a.tx.send(Msg::Viewed(
        30,
        Ok(Preview::Text("old".into())),
        Default::default(),
    ))
    .unwrap();
    a.process(&ctx);
    assert!(a.tabs[0].home());
    assert!(a.text.is_empty());
}
#[test]
fn split_close() {
    let ctx = Context::default();
    let mut a = app(&ctx);
    a.act(Action::Split, &ctx);
    assert_eq!(a.panes.len(), 2);
    a.act(Action::Split, &ctx);
    assert_eq!(a.panes, [1]);
    a.act(Action::Close(1), &ctx);
    a.act(Action::Close(0), &ctx);
    assert_eq!(a.panes, [0]);
    assert_eq!(a.tabs.len(), 1)
}
#[test]
fn cancel_recycle() {
    let w = World::new();
    let p = w.file("demo");
    let ctx = Context::default();
    let mut a = app(&ctx);
    a.tabs[0] = w.tab();
    a.tabs[0].select(0, false, false);
    a.act(Action::Recycle, &ctx);
    assert!(a.dialog.take().is_some());
    assert!(p.exists());
}
#[test]
fn layouts() {
    let w = World::new();
    w.file("a");
    let ctx = Context::default();
    view::theme(&ctx);
    let mut a = app(&ctx);
    a.act(Action::Split, &ctx);
    a.tabs[1] = w.tab();
    a.preview = true;
    for width in [850., 1190., 1450., 2560.] {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 720.),
            )),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| a.draw(ctx));
        assert!(!output.shapes.is_empty());
    }
}
#[test]
#[ignore = "Requires an existing authorized loopback share"]
fn loopback_smb() {
    let w = World::new();
    let path = w.0.display().to_string();
    let share = PathBuf::from(format!(r"\\localhost\{}{}{}", &path[..1], '$', &path[2..]));
    let p = w.file("sample");
    assert_eq!(list(&share).unwrap().len(), 1);
    let dst = w.folder("out");
    copy_result(&dst, &[share.join("sample")]).unwrap();
    assert_eq!(fs::read(dst.join("sample")).unwrap(), fs::read(p).unwrap());
    copy_result(&share, &[w.file("out/return")]).unwrap();
    assert!(w.0.join("return").is_file());
    fs::write(w.0.join("remote.flac"), b"fLaC").unwrap();
    assert!(
        matches!(preview(&share.join("remote.flac")),Ok(Preview::Text(t)) if t.contains("local drive"))
    );
}
#[test]
fn settings_round_trip() {
    let w = World::new();
    let p = w.file("tabs.txt");
    let paths = vec![PathBuf::from(HOME), w.folder("東京")];
    let tabs = paths.iter().cloned().map(Tab::new).collect::<Vec<_>>();
    save_tabs(&p, &tabs, &[0], 0).unwrap();
    assert_eq!(restore(&fs::read_to_string(p).unwrap()), paths);
}
#[test]
fn missing_folder_preserves_view() {
    let w = World::new();
    let ctx = Context::default();
    let mut a = app(&ctx);
    a.tabs[0] = w.tab();
    a.go(0, w.0.join("missing"), Nav::Open, &ctx);
    for _ in 0..100 {
        a.process(&ctx);
        if a.tabs[0].pending.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(a.tabs[0].at, w.0);
    assert!(!a.notice.is_empty());
}
#[test]
fn drop_requires_confirmation() {
    let w = World::new();
    let ctx = Context::default();
    let mut a = app(&ctx);
    a.tabs[0] = w.tab();
    let file = w.file("a");
    a.act(Action::Drop(vec![file]), &ctx);
    assert!(matches!(
        a.dialog.unwrap().op,
        Some(Change::Transfer(_, _, Mode::Copy, Policy::Fail))
    ));
    assert!(!a.busy);
}
fn copy_result(dest: &Path, sources: &[PathBuf]) -> Result<(), Vec<String>> {
    let report = transfer::run(sources, dest, Policy::Fail, Mode::Copy, &Control::default());
    if report.errors.is_empty() && !report.cancelled {
        Ok(())
    } else {
        Err(report.errors)
    }
}

fn drain(a: &mut App, ctx: &Context) {
    let end = Instant::now() + std::time::Duration::from_secs(12);
    while a.transferring() && Instant::now() < end {
        a.process(ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!a.transferring(), "transfer worker timed out");
}
#[test]
fn queued_cancel_and_retry() {
    let w = World::new();
    let ctx = Context::default();
    let mut a = app(&ctx);
    let dest = w.folder("dest");
    let f = w.file("a");
    let g = w.file("b");
    a.busy = true;
    for source in [f, g.clone()] {
        a.enqueue(vec![source], dest.clone(), Mode::Copy, Policy::Fail, &ctx);
    }
    a.job_action(Action::Cancel(2));
    assert!(a.jobs[1].report.as_ref().unwrap().cancelled);
    a.busy = false;
    drain(&mut a, &ctx);
    assert!(dest.join("a").exists());
    assert!(!dest.join("b").exists());
    a.act(Action::Retry(2), &ctx);
    assert!(!a.transferring(), "retry needs confirmation");
    a.confirm(&ctx);
    drain(&mut a, &ctx);
    assert_eq!(fs::read(dest.join("b")).unwrap(), fs::read(g).unwrap());
    assert_eq!(a.jobs.len(), 3);
}
#[test]
fn fifo_conflict_can_retry_with_new_policy() {
    let w = World::new();
    let ctx = Context::default();
    let mut a = app(&ctx);
    let dest = w.folder("sink");
    w.folder("other");
    let f = w.file("a");
    let g = w.file("other/a");
    fs::write(&g, b"second").unwrap();
    for source in [f, g] {
        a.enqueue(vec![source], dest.clone(), Mode::Copy, Policy::Fail, &ctx);
    }
    assert!(a.jobs[1].started.is_none());
    drain(&mut a, &ctx);
    assert_eq!(a.jobs[0].report.as_ref().unwrap().completed, 1);
    assert_eq!(a.jobs[1].report.as_ref().unwrap().errors.len(), 1);
    assert_eq!(fs::read(dest.join("a")).unwrap(), b"orbit");
    a.job_action(Action::Retry(2));
    if let Some(Change::Transfer(_, _, _, policy)) = a.dialog.as_mut().unwrap().op.as_mut() {
        *policy = Policy::KeepBoth
    } else {
        panic!()
    }
    a.confirm(&ctx);
    drain(&mut a, &ctx);
    assert_eq!(fs::read(dest.join("a (2)")).unwrap(), b"second");
}
#[test]
fn paused_first_job_blocks_following_job() {
    let w = World::new();
    let ctx = Context::default();
    let mut a = app(&ctx);
    let dest = w.folder("sink");
    a.busy = true;
    for file in ["first", "second"] {
        a.enqueue(
            vec![w.file(file)],
            dest.clone(),
            Mode::Copy,
            Policy::Fail,
            &ctx,
        );
    }
    a.jobs[0]
        .control
        .paused
        .store(true, std::sync::atomic::Ordering::Release);
    a.busy = false;
    a.pump(&ctx);
    std::thread::sleep(std::time::Duration::from_millis(80));
    a.process(&ctx);
    assert!(a.jobs[1].started.is_none() && !dest.join("second").exists());
    a.job_action(Action::Cancel(1));
    drain(&mut a, &ctx);
    assert!(!dest.join("first").exists());
    assert!(dest.join("second").exists());
}
#[test]
fn retry_excludes_completed_roots() {
    let w = World::new();
    let ctx = Context::default();
    let mut a = app(&ctx);
    let dest = w.folder("dest");
    let first = w.file("first");
    let last = w.file("last");
    a.busy = true;
    a.enqueue(
        vec![first, last.clone()],
        dest,
        Mode::Copy,
        Policy::Fail,
        &ctx,
    );
    a.finish(
        1,
        Report {
            completed: 1,
            retry: vec![last.clone()],
            errors: vec!["fixture".into()],
            ..Report::default()
        },
        &ctx,
    );
    a.job_action(Action::Retry(1));
    if let Change::Transfer(files, _, _, _) = a.dialog.unwrap().op.unwrap() {
        assert_eq!(files, vec![last])
    } else {
        panic!()
    }
}
#[test]
fn move_confirmation_does_not_remove_before_accept() {
    let w = World::new();
    let ctx = Context::default();
    let mut a = app(&ctx);
    let dest = w.folder("dest");
    let src = w.file("item");
    a.offer(vec![src.clone()], dest.clone(), Mode::Move, Policy::Fail);
    assert!(src.is_file() && !a.transferring());
    a.confirm(&ctx);
    drain(&mut a, &ctx);
    assert!(!src.exists() && dest.join("item").exists());
}
#[test]
fn operations_layout_on_narrow_window() {
    let w = World::new();
    let ctx = Context::default();
    view::theme(&ctx);
    let mut a = app(&ctx);
    a.busy = true;
    let file = w.file("a");
    let dest = w.folder("out");
    a.enqueue(
        vec![file.clone()],
        dest.clone(),
        Mode::Copy,
        Policy::Skip,
        &ctx,
    );
    for width in [850., 1190., 1440., 2560.] {
        for confirm in [false, true] {
            if confirm {
                a.offer(
                    vec![file.clone()],
                    dest.clone(),
                    Mode::Move,
                    Policy::KeepBoth,
                )
            }
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 530.),
                )),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| a.draw(ctx));
            assert!(!output.shapes.is_empty());
            a.dialog = None;
        }
    }
    assert!(file.exists() && !dest.join("a").exists());
}
#[test]
fn overlapping_selection_must_not_move_skipped_child() {
    let w = World::new();
    let dest = w.folder("out");
    let tree = w.folder("tree");
    let child = w.file("tree/child");
    w.file("out/child");
    let r = transfer::run(
        &[tree, child.clone()],
        &dest,
        Policy::Skip,
        Mode::Move,
        &Control::default(),
    );
    assert!(!r.errors.is_empty() && child.exists() && !dest.join("tree").exists());
}

#[test]
fn same_folder_duplicate_requires_keep_both() {
    let w = World::new();
    let src = w.file("report.csv");
    let r = transfer::run(
        std::slice::from_ref(&src),
        &w.0,
        Policy::KeepBoth,
        Mode::Copy,
        &Control::default(),
    );
    assert_eq!(r.completed, 1);
    assert_eq!(
        fs::read(w.0.join("report (2).csv")).unwrap(),
        fs::read(src).unwrap()
    );
}
#[test]
fn cut_is_scoped_to_unchanged_orbit_clipboard() {
    let ctx = Context::default();
    let mut a = app(&ctx);
    let files = vec![PathBuf::from("C:/A")];
    a.cut = Some((21, files.clone()));
    assert_eq!(a.paste_mode(21, &files), Mode::Move);
    assert_eq!(a.paste_mode(22, &files), Mode::Copy);
    assert_eq!(a.paste_mode(21, &[PathBuf::from("C:/B")]), Mode::Copy);
    assert_eq!(a.paste_mode(0, &files), Mode::Copy);
}
#[test]
fn confirmed_move_consumes_cut_intent() {
    let ctx = Context::default();
    let mut a = app(&ctx);
    let w = World::new();
    let files = vec![w.file("example")];
    a.cut = Some((42, files.clone()));
    a.busy = true;
    a.enqueue(
        files.clone(),
        w.folder("dest"),
        Mode::Move,
        Policy::Fail,
        &ctx,
    );
    assert_eq!(a.paste_mode(42, &files), Mode::Copy);
}
#[test]
fn history_limit_protects_live_work() {
    let ctx = Context::default();
    let mut a = app(&ctx);
    a.busy = true;
    for i in 1..=58 {
        a.enqueue(
            vec!["example".into()],
            "dest".into(),
            Mode::Copy,
            Policy::Fail,
            &ctx,
        );
        if i != 1 {
            a.finish(i, Report::default(), &ctx)
        }
    }
    assert_eq!(a.jobs.len(), 51);
    assert_eq!(a.jobs[0].id, 1);
    assert!(a.jobs[0].report.is_none());
    assert_eq!(a.jobs[1].id, 9);
}

fn logged(ctx: &Context, w: &World) -> App {
    let mut a = app(ctx);
    a.open_history(w.0.join("state"));
    assert!(a.store.is_some(), "{}", a.notice);
    a
}
fn reverse(a: &mut App, ctx: &Context, id: u64) {
    a.act(Action::Undo(id), ctx);
    assert!(a.dialog.is_some(), "{}", a.notice);
    a.confirm(ctx);
    let end = Instant::now() + std::time::Duration::from_secs(10);
    while a.busy && Instant::now() < end {
        a.process(ctx);
        std::thread::sleep(std::time::Duration::from_millis(5))
    }
    assert!(!a.busy);
}
#[test]
fn graphite_and_worker_count_survive_restart() {
    let ctx = Context::default();
    view::theme(&ctx);
    let w = World::new();
    let mut a = logged(&ctx, &w);
    assert!(!a.graphite);
    a.workers = 4;
    a.set_graphite(&ctx, true);
    drop(a);
    let mut b = logged(&ctx, &w);
    assert!(b.graphite);
    assert_eq!(b.workers, 4);
    b.set_graphite(&ctx, false);
    drop(b);
    assert!(!logged(&ctx, &w).graphite);
}
#[test]
fn graphite_and_glass_narrow_and_wide() {
    let ctx = Context::default();
    view::theme(&ctx);
    let mut a = app(&ctx);
    for palette in [false, true, false] {
        a.set_graphite(&ctx, palette);
        for width in [850., 1190., 1920., 2560.] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 700.),
                )),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| a.draw(ctx));
            assert!(!output.shapes.is_empty());
            assert_eq!(a.graphite, palette);
        }
    }
}
#[test]
fn undo_move_after_restart() {
    let ctx = Context::default();
    let w = World::new();
    let mut a = logged(&ctx, &w);
    let dest = w.folder("out");
    let src = w.folder("folder");
    w.file("folder/東京.txt");
    a.enqueue(
        vec![src.clone()],
        dest.clone(),
        Mode::Move,
        Policy::Fail,
        &ctx,
    );
    drain(&mut a, &ctx);
    assert!(!src.exists());
    drop(a);
    let mut b = logged(&ctx, &w);
    assert!(!b.transferring());
    reverse(&mut b, &ctx, 1);
    assert!(b.jobs[0].undone, "{}", b.notice);
    assert_eq!(fs::read(src.join("東京.txt")).unwrap(), b"orbit");
    assert!(!dest.join("folder").exists());
    drop(b);
    assert!(logged(&ctx, &w).jobs[0].undone);
}
#[test]
fn undo_copy_parks_output_without_destroying_it() {
    let ctx = Context::default();
    let w = World::new();
    let mut a = logged(&ctx, &w);
    let dest = w.folder("out");
    let src = w.file("sample.txt");
    a.enqueue(
        vec![src.clone()],
        dest.clone(),
        Mode::Copy,
        Policy::Fail,
        &ctx,
    );
    drain(&mut a, &ctx);
    reverse(&mut a, &ctx, 1);
    assert!(a.jobs[0].undone, "{}", a.notice);
    assert!(src.exists() && !dest.join("sample.txt").exists());
    let parked = fs::read_dir(dest).unwrap().next().unwrap().unwrap().path();
    assert_eq!(fs::read(parked.join("sample.txt")).unwrap(), b"orbit");
}
#[test]
fn occupied_original_blocks_undo() {
    let ctx = Context::default();
    let w = World::new();
    let mut a = logged(&ctx, &w);
    let dest = w.folder("out");
    let src = w.file("original");
    a.enqueue(
        vec![src.clone()],
        dest.clone(),
        Mode::Move,
        Policy::Fail,
        &ctx,
    );
    drain(&mut a, &ctx);
    fs::write(&src, "new").unwrap();
    reverse(&mut a, &ctx, 1);
    assert!(!a.jobs[0].undone);
    assert_eq!(fs::read(src).unwrap(), b"new");
    assert_eq!(fs::read(dest.join("original")).unwrap(), b"orbit");
}
#[test]
fn changed_tree_blocks_entire_undo() {
    let ctx = Context::default();
    let w = World::new();
    let mut a = logged(&ctx, &w);
    let dest = w.folder("out");
    let src = w.folder("dir");
    a.enqueue(
        vec![src, w.file("two")],
        dest.clone(),
        Mode::Copy,
        Policy::Fail,
        &ctx,
    );
    drain(&mut a, &ctx);
    w.file("out/dir/new");
    reverse(&mut a, &ctx, 1);
    assert!(!a.jobs[0].undone);
    assert!(dest.join("dir/new").exists() && dest.join("two").exists());
}
#[test]
fn restart_never_auto_executes_unfinished_move() {
    let ctx = Context::default();
    let w = World::new();
    let mut a = logged(&ctx, &w);
    a.busy = true;
    let dest = w.folder("out");
    let src = w.file("one");
    a.enqueue(
        vec![src.clone()],
        dest.clone(),
        Mode::Move,
        Policy::KeepBoth,
        &ctx,
    );
    drop(a);
    let mut b = logged(&ctx, &w);
    b.process(&ctx);
    assert!(b.jobs[0].interrupted && !b.transferring());
    b.act(Action::Recover(1), &ctx);
    assert!(matches!(
        b.dialog.as_ref().unwrap().op,
        Some(Change::Transfer(_, _, Mode::Move, Policy::Fail))
    ));
    assert!(src.exists() && !dest.join("one").exists());
    b.confirm(&ctx);
    drain(&mut b, &ctx);
    assert!(!b.jobs[0].interrupted);
    assert!(!src.exists() && dest.join("one").exists());
}
#[test]
fn restart_after_first_checkpoint_excludes_committed_output() {
    let ctx = Context::default();
    let w = World::new();
    let mut a = logged(&ctx, &w);
    a.busy = true;
    let dest = w.folder("out");
    let first = w.file("one");
    let last = w.file("two");
    a.enqueue(
        vec![first.clone(), last.clone()],
        dest.clone(),
        Mode::Copy,
        Policy::KeepBoth,
        &ctx,
    );
    let r = transfer::run(
        &[first],
        &dest,
        Policy::KeepBoth,
        Mode::Copy,
        &a.jobs[0].control,
    );
    assert_eq!(r.completed, 1);
    drop(a);
    let mut b = logged(&ctx, &w);
    b.act(Action::Recover(1), &ctx);
    let Some(Change::Transfer(files, _, _, _)) = &b.dialog.as_ref().unwrap().op else {
        panic!()
    };
    assert_eq!(files, &[last]);
    b.confirm(&ctx);
    drain(&mut b, &ctx);
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 2);
}
#[test]
fn another_writer_cannot_reset_history() {
    let ctx = Context::default();
    let w = World::new();
    let first = logged(&ctx, &w);
    let mut second = app(&ctx);
    second.open_history(w.0.join("state"));
    assert!(second.store.is_none());
    drop(first);
}
#[test]
fn corrupt_record_is_not_overwritten() {
    let ctx = Context::default();
    let w = World::new();
    drop(logged(&ctx, &w));
    let p = w.file("state/transfers/1.json");
    let mut a = app(&ctx);
    a.open_history(w.0.join("state"));
    assert!(a.store.is_none());
    assert_eq!(fs::read(p).unwrap(), b"orbit");
}
#[test]
#[ignore = "Requires ORBIT_TEST_VOLUME on a different physical volume"]
fn cross_volume_restart_and_undo() {
    let ctx = Context::default();
    let w = World::new();
    let mut a = logged(&ctx, &w);
    let dest = PathBuf::from(std::env::var_os("ORBIT_TEST_VOLUME").unwrap())
        .join(format!("undo-{}", std::process::id()));
    fs::create_dir(&dest).unwrap();
    let guard = World(dest.clone());
    let src = w.folder("Project");
    w.file("Project/first");
    a.enqueue(
        vec![src.clone()],
        dest.clone(),
        Mode::Move,
        Policy::Fail,
        &ctx,
    );
    drain(&mut a, &ctx);
    let report = a.jobs[0].report.as_ref().unwrap();
    assert_eq!(report.completed, 1, "{report:?}");
    let backup = report.committed[0].2.clone().unwrap();
    assert!(backup.is_dir() && !src.exists());
    drop(a);
    let mut b = logged(&ctx, &w);
    reverse(&mut b, &ctx, 1);
    assert!(b.jobs[0].undone, "{}", b.notice);
    assert_eq!(fs::read(src.join("first")).unwrap(), b"orbit");
    assert!(!backup.exists());
    assert!(!dest.join("Project").exists());
    drop(guard);
}
#[test]
fn interrupted_move_exposes_recovery_path() {
    let ctx = Context::default();
    let w = World::new();
    let mut a = logged(&ctx, &w);
    a.busy = true;
    let src = w.file("data");
    let out = w.folder("out");
    a.enqueue(
        vec![src.clone()],
        out.clone(),
        Mode::Move,
        Policy::Fail,
        &ctx,
    );
    let intent = a.jobs[0].control.intent.as_ref().unwrap();
    journal::record_intent(
        intent,
        &src,
        &w.0.join(".orbit-recovery-test/data"),
        &out.join("data"),
    )
    .unwrap();
    drop(a);
    let mut b = logged(&ctx, &w);
    b.act(Action::Recover(1), &ctx);
    assert!(b.dialog.unwrap().detail.contains(".orbit-recovery-test"));
    assert!(src.exists() && !out.join("data").exists());
}
#[test]
fn abrupt_exit_restarts_at_last_committed_root() {
    const FLAG: &str = "ORBIT_TEST_CRASH_FIXTURE";
    if let Some(dir) = std::env::var_os(FLAG) {
        let dir = PathBuf::from(dir);
        assert!(
            dir.parent() == Some(std::env::temp_dir().as_path())
                && dir
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("Orbit-")
        );
        let ctx = Context::default();
        let mut a = app(&ctx);
        a.open_history(dir.join("state"));
        a.busy = true;
        let dest = dir.join("dest");
        let first = dir.join("one");
        a.enqueue(
            vec![first.clone(), dir.join("two")],
            dest.clone(),
            Mode::Copy,
            Policy::Fail,
            &ctx,
        );
        let result = transfer::run(
            &[first],
            &dest,
            Policy::Fail,
            Mode::Copy,
            &a.jobs[0].control,
        );
        assert_eq!(result.completed, 1);
        // No unwinding, Drop or normal job completion. The parent owns cleanup.
        std::process::exit(42);
    }
    let w = World::new();
    let dest = w.folder("dest");
    w.file("one");
    w.file("two");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::abrupt_exit_restarts_at_last_committed_root",
        ])
        .env(FLAG, &w.0)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(42));
    let ctx = Context::default();
    let mut a = logged(&ctx, &w);
    assert!(!a.transferring() && a.jobs[0].interrupted);
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 1);
    a.act(Action::Recover(1), &ctx);
    a.confirm(&ctx);
    drain(&mut a, &ctx);
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 2);
    assert_eq!(fs::read(dest.join("two")).unwrap(), b"orbit");
}

#[test]
fn refresh_preserves_visible_selection_and_anchor_by_path() {
    let w = World::new();
    let selected = w.file("b.txt");
    w.file("d.txt");
    let mut t = w.tab();
    t.select(0, false, false);
    w.file("a.txt");
    t.arrive(w.0.clone(), Nav::Refresh, list(&w.0).unwrap());
    assert_eq!(t.paths(), std::slice::from_ref(&selected));
    assert_eq!(t.anchor, Some(1));
    t.select(2, false, true);
    assert_eq!(t.paths().len(), 2);
    fs::remove_file(selected).unwrap();
    t.arrive(w.0.clone(), Nav::Refresh, list(&w.0).unwrap());
    assert_eq!(t.paths(), [w.0.join("d.txt")]);
    assert_eq!(t.anchor, None);
}
#[test]
fn external_changes_refresh_without_stealing_edits() {
    let w = World::new();
    let file = w.file("b.txt");
    let ctx = Context::default();
    let mut a = app(&ctx);
    a.tabs[0] = w.tab();
    a.tabs[0].select(0, false, false);
    a.tabs[0].address = "unfinished edit".into();
    w.file("a.txt");
    a.scanned = Instant::now() - std::time::Duration::from_secs(5);
    a.poll_folders(&ctx);
    let start = Instant::now();
    while a.tabs[0].scan.is_some() {
        assert!(start.elapsed().as_secs() < 5);
        a.process(&ctx);
        thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(a.tabs[0].rows.len(), 2);
    assert_eq!(a.tabs[0].paths(), [file]);
    assert_eq!(a.tabs[0].address, "unfinished edit");
    let revision = a.tabs[0].revision;
    a.tabs[0].scan = Some(321);
    a.snapshot(321, list(&w.0).map(|r| Some(r.into())));
    assert_eq!(a.tabs[0].revision, revision);
    a.tabs[0].scan = Some(322);
    a.go(0, HOME.into(), Nav::Open, &ctx);
    a.snapshot(322, list(&w.0).map(|r| Some(r.into())));
    assert!(a.tabs[0].home() && a.tabs[0].rows.is_empty());
}
#[test]
fn same_minute_same_size_update_invalidates_preview() {
    let w = World::new();
    let file = w.file("sample.txt");
    let changed = |second: u64| {
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1700000040 + second))
            .unwrap()
    };
    changed(1);
    let ctx = Context::default();
    let mut a = app(&ctx);
    a.tabs[0] = w.tab();
    a.tabs[0].select(0, false, false);
    let before = a.tabs[0].revision;
    fs::write(&file, b"fresh").unwrap();
    changed(2);
    let next = list(&w.0).unwrap();
    assert_eq!(a.tabs[0].rows[0].date, next[0].date);
    a.tabs[0].scan = Some(321);
    a.snapshot(321, Ok(Some(next.into())));
    assert!(a.tabs[0].revision > before);
    assert_eq!(a.tabs[0].paths(), [file]);
}
#[test]
fn failed_refresh_clears_stale_rows_and_disables_writes() {
    let w = World::new();
    w.file("example");
    let ctx = Context::default();
    for passive in [false, true] {
        let mut a = app(&ctx);
        a.tabs[0] = w.tab();
        a.tabs[0].select(0, false, false);
        if passive {
            a.tabs[0].scan = Some(901);
            a.snapshot(901, Err(std::io::ErrorKind::NotFound.into()));
        } else {
            a.tabs[0].pending = Some(901);
            a.tx.send(Msg::Listed(
                901,
                w.0.clone(),
                Nav::Refresh,
                Err("offline".into()),
            ))
            .unwrap();
            a.process(&ctx);
        }
        let t = &a.tabs[0];
        assert!(t.unavailable && t.rows.is_empty() && t.selected.is_empty() && t.at == w.0);
        a.act(Action::Folder, &ctx);
        assert!(a.dialog.is_none());
    }
}
#[test]
fn shelf_collects_three_locations_without_moving_originals() {
    let w = World::new();
    let ctx = Context::default();
    let mut a = app(&ctx);
    let mut paths = Vec::new();
    for name in ["one", "two", "three"] {
        let dir = w.folder(name);
        let file = dir.join("item.txt");
        fs::write(&file, name).unwrap();
        a.tabs[0].arrive(dir.clone(), Nav::Open, list(&dir).unwrap());
        a.tabs[0].select(0, false, false);
        a.act(Action::Stage, &ctx);
        a.act(Action::Stage, &ctx);
        paths.push(file);
    }
    assert_eq!(a.shelf.items.len(), 3);
    for file in &paths {
        assert_eq!(
            fs::read_to_string(file).unwrap(),
            label(file.parent().unwrap())
        );
    }
    assert!(a.jobs.is_empty() && a.dialog.is_none());
    assert!(app(&ctx).shelf.items.is_empty());
}

#[test]
fn background_picker_previews_and_cancels() {
    let w = World::new();
    let path = w.file("sample.PNG");
    let (mut a, ctx) = keyboard_setup(&w);
    a.open_personalization();
    for label in ["Choose…", "sample.PNG"] {
        picker::click(&ctx, |ctx| a.appearance_ui(ctx), label);
    }
    assert_eq!(a.wallpaper.path, Some(path));
    picker::click(&ctx, |ctx| a.appearance_ui(ctx), "Cancel");
    assert!(a.wallpaper.path.is_none());
}

#[test]
#[ignore = "Creates and removes a disposable file under MR_TEST_ROOT in a live Windows sync provider"]
fn cloud_provider_round_trip() {
    use std::time::Duration;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::{CloudFilters::*, FileSystem::*};
    let root = PathBuf::from(std::env::var_os("MR_TEST_ROOT").unwrap());
    assert!(root.is_absolute() && root.is_dir());
    let roots = cloud::discover();
    assert!(cloud::contains(&roots, &root), "not discovered by app");
    let dir = root.join(format!(
        "MonkeyRoam-test-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("probe.txt");
    struct Cleanup(PathBuf);
    impl Cleanup {
        fn clean(&self) -> std::io::Result<()> {
            if self.0.try_exists()? {
                fs::remove_file(&self.0)?;
            }
            let dir = self.0.parent().unwrap();
            // OneDrive sets the read-only attribute on synced folders.
            if fs::read_dir(dir)?.next().is_none() {
                let mut perms = fs::metadata(dir)?.permissions();
                if perms.readonly() {
                    // Only the Windows read-only bit on our empty test directory changes.
                    #[cfg(windows)]
                    #[allow(clippy::permissions_set_readonly_false)]
                    perms.set_readonly(false);
                    fs::set_permissions(dir, perms)?;
                }
            }
            fs::remove_dir(dir)
        }
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if let Err(e) = self.clean() {
                eprintln!("Cloud fixture cleanup failed: {e}");
            }
        }
    }
    let guard = Cleanup(path.clone());
    let ctx = Context::default();
    let mut a = app(&ctx);
    let mut t = Tab::new(dir.clone());
    t.arrive(dir.clone(), Nav::Initial, list(&dir).unwrap());
    a.tabs[0] = t;
    let data = format!("MonkeyRoam live sync test {:?}", SystemTime::now());
    fs::write(&path, data.as_bytes()).unwrap();
    let paths = std::slice::from_ref(&path);
    assert!(cloud::eligible(&roots, paths));
    let probe = || unsafe {
        let _mode = crate::cloud::expose_placeholders();
        let mut f = WIN32_FIND_DATAW::default();
        let name = transfer::file_path(&path);
        let h = FindFirstFileW(PCWSTR(name.as_ptr()), &mut f).unwrap();
        let _ = FindClose(h);
        let s = CfGetPlaceholderStateFromAttributeTag(f.dwFileAttributes, f.dwReserved0).0;
        (f.dwFileAttributes, s)
    };
    for phase in 0..3 {
        if phase > 0 {
            cloud::set_availability(paths, phase == 1).unwrap();
            a.tx.send(Msg::CloudChanged(vec![dir.clone()])).unwrap();
        }
        let start = Instant::now();
        let mut last = None;
        loop {
            a.process(&ctx);
            a.poll_folders(&ctx);
            let (attrs, s) = probe();
            let state = cloud::state(attrs);
            let shown = a.tabs[0]
                .rows
                .iter()
                .find(|r| r.path == path)
                .map(|r| r.availability);
            if last != Some((attrs, s, shown)) {
                println!(
                    "phase {phase} {:?} attrs {attrs:x} flags {s:x} view {shown:?}",
                    start.elapsed()
                );
                last = Some((attrs, s, shown));
            }
            if cloud::placeholder(&path)
                && s != u32::MAX
                && s & CF_PLACEHOLDER_STATE_IN_SYNC.0 != 0
                && Some(state) == shown
                && match phase {
                    0 => true,
                    1 => state == cloud::State::Pinned,
                    _ => state == cloud::State::Online,
                }
            {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "phase {phase} timeout"
            );
            thread::sleep(Duration::from_millis(200));
        }
    }
    assert_eq!(fs::read(&path).unwrap(), data.as_bytes());
    println!("rehydrated bytes verified");
    fs::remove_file(&path).unwrap();
    let start = Instant::now();
    while a.tabs[0].rows.iter().any(|r| r.path == path) {
        a.poll_folders(&ctx);
        a.process(&ctx);
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(100));
    }
    drop(guard);
    assert!(!dir.try_exists().unwrap());
}

fn settle_tabs(app: &mut App, ctx: &Context) {
    let start = Instant::now();
    while app.tabs.iter().any(|t| t.pending.is_some()) {
        assert!(start.elapsed().as_secs() < 8);
        app.process(ctx);
        thread::sleep(std::time::Duration::from_millis(5));
    }
}
#[test]
fn pinned_order_split_and_reopen() {
    let ctx = Context::default();
    let w = World::new();
    let item = w.file("data");
    let mut a = app(&ctx);
    a.tabs.push(w.tab());
    a.panes = vec![0, 1];
    a.active = 1;
    a.tabs[1].select(0, false, false);
    a.tabs[1].position.scroll = 124.;
    a.act(Action::PinTab(1), &ctx);
    assert_eq!(a.panes, [1, 0]);
    a.act(Action::Close(0), &ctx);
    assert_eq!(a.tabs.len(), 2);
    a.act(Action::Duplicate(0), &ctx);
    settle_tabs(&mut a, &ctx);
    assert_eq!(a.tabs[2].paths(), std::slice::from_ref(&item));
    assert!(!a.tabs[2].position.pinned);
    a.act(Action::MoveTab(2, 0), &ctx);
    assert_eq!(a.panes, [2, 1]);
    a.act(Action::Close(1), &ctx);
    a.act(Action::Reopen, &ctx);
    settle_tabs(&mut a, &ctx);
    assert_eq!(a.tabs[2].paths(), [item]);
    assert_eq!(a.tabs[2].position.scroll, 124.);
}
#[test]
fn session_restores_split_and_surviving_selections_by_path() {
    let ctx = Context::default();
    let w = World::new();
    let item = w.file("selected");
    let removed = w.file("gone");
    let mut tabs = vec![w.tab(), Tab::new(HOME.into())];
    tabs[0].position.pinned = true;
    tabs[0].position.scroll = 422.;
    tabs[0].selected.extend([0, 1]);
    let data = navigation::encode(&tabs, &[1, 0], 1).unwrap();
    fs::remove_file(removed).unwrap();
    w.file("different");
    let mut a = App::start_session(&ctx, restore(&data), true, &data);
    settle_tabs(&mut a, &ctx);
    assert_eq!(a.panes, [1, 0]);
    assert_eq!(a.active, 1);
    assert!(a.tabs[0].position.pinned);
    assert_eq!(a.tabs[0].paths(), [item]);
    assert_eq!(a.tabs[0].position.scroll, 422.);
    a.restore_positions(r#"{"panes":[99],"active":0,"positions":[]}"#);
    assert_eq!(a.panes, [1, 0]);
}
#[test]
fn refresh_both_panes_and_reject_stale_clipboard_target() {
    let ctx = Context::default();
    let w = World::new();
    let mut a = app(&ctx);
    a.tabs = vec![w.tab(), w.tab()];
    a.panes = vec![0, 1];
    let file = w.file("item");
    a.act(Action::Refresh, &ctx);
    assert!(a.tabs.iter().all(|t| t.pending.is_some()));
    settle_tabs(&mut a, &ctx);
    assert!(a.tabs.iter().all(|t| t.rows[0].path == file));
    a.clip_finish(Ok(navigation::ClipResult::Read(
        shell::clipboard_sequence(),
        vec![file],
        w.0.clone(),
        1,
        w.0.clone(),
    )));
    assert!(a.dialog.is_none());
}
#[test]
fn drag_dwell_preserves_source_and_never_starts_transfer() {
    let ctx = Context::default();
    let w = World::new();
    let folder = w.folder("target");
    let item = w.file("data");
    let mut a = app(&ctx);
    a.tabs[0] = w.tab();
    let i = a.tabs[0].rows.iter().position(|r| r.path == item).unwrap();
    a.tabs[0].selected.insert(i);
    a.drag = Some((0, vec![item.clone()]));
    let hit = navigation::Hover::Folder(0, folder.clone());
    a.spring_open(Some(hit.clone()), &ctx);
    assert_eq!(a.tabs.len(), 1);
    a.navigation.spring.as_mut().unwrap().1 -= std::time::Duration::from_secs(1);
    a.spring_open(Some(hit), &ctx);
    settle_tabs(&mut a, &ctx);
    assert_eq!(a.panes, [1]);
    assert_eq!(a.tabs[1].at, folder);
    assert_eq!(a.tabs[0].paths(), [item]);
    assert!(a.jobs.is_empty() && a.dialog.is_none());
}

#[test]
fn keyboard_tabs_and_range() {
    let w = World::new();
    for file in ["a", "b", "c"] {
        w.file(file);
    }
    let (mut a, ctx) = keyboard_setup(&w);
    keyboard_frame(&mut a, &ctx, vec![]);
    keyboard_frame(&mut a, &ctx, vec![key_event(Key::ArrowDown, false)]);
    assert_eq!(a.tabs[0].paths(), [w.0.join("b")]);
    let ctrl = |key, shift| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers {
            ctrl: true,
            shift,
            ..Default::default()
        },
    };
    let mut key = |key, shift| {
        let _ = ctx.run(
            egui::RawInput {
                modifiers: egui::Modifiers {
                    ctrl: true,
                    shift,
                    ..Default::default()
                },
                events: vec![ctrl(key, shift)],
                ..Default::default()
            },
            |ctx| a.draw(ctx),
        );
    };
    key(Key::T, false);
    key(Key::Tab, false);
    assert_eq!(a.panes, [0]);
    assert_eq!(a.tabs.len(), 2);
}

#[test]
fn pending_details_does_not_consume_scroll_position() {
    let ctx = Context::default();
    view::theme(&ctx);
    let mut a = app(&ctx);
    a.tabs[0] = Tab::new(r"C:\Loading".into());
    a.tabs[0].pending = Some(42);
    a.tabs[0].position.scroll = 620.;
    keyboard_frame(&mut a, &ctx, vec![]);
    assert_eq!(a.tabs[0].position.scroll, 620.);
}

#[test]
fn restored_history_background_tabs_and_accessible_selection() {
    let ctx = Context::default();
    let w = World::new();
    view::theme(&ctx);
    let folder = w.folder("DisplayFolder");
    w.file("HiddenByFilter.txt");
    let mut tab = w.tab();
    tab.back.push(HOME.into());
    tab.forward.push(folder.clone());
    tab.query = "Display".into();
    let encoded = navigation::encode(&[tab], &[0], 0).unwrap();
    let mut a = App::start_session(&ctx, restore(&encoded), true, &encoded);
    settle_tabs(&mut a, &ctx);
    assert_eq!(a.tabs[0].visible.len(), 1);
    assert_eq!(a.tabs[0].back, [PathBuf::from(HOME)]);
    assert_eq!(a.tabs[0].forward.as_slice(), std::slice::from_ref(&folder));
    a.tabs[0].select(0, false, false);
    a.act(Action::BackgroundTab, &ctx);
    assert_eq!(a.panes, [0]);
    assert_eq!(a.tabs[1].at, folder);
    assert_eq!(a.tabs[1].revision, 0);
    ctx.enable_accesskit();
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1220., 780.),
            )),
            ..Default::default()
        },
        |ctx| a.draw(ctx),
    );
    let tree = output.platform_output.accesskit_update.unwrap();
    assert!(tree.nodes.iter().any(|(_, node)| node
        .label()
        .is_some_and(|s| s.contains("DisplayFolder"))
        && node.is_selected() == Some(true)));
    assert!(tree
        .nodes
        .iter()
        .any(|(_, node)| node.live() == Some(egui::accesskit::Live::Polite)));
}

#[test]
fn background_tab_shortcut_and_pane_focus() {
    let w = World::new();
    let folder = w.folder("Other");
    let (mut a, ctx) = keyboard_setup(&w);
    let modifiers = egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
    let _ = ctx.run(
        egui::RawInput {
            modifiers,
            events: vec![Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        },
        |ctx| a.draw(ctx),
    );
    assert_eq!(a.panes, [0]);
    assert_eq!(a.tabs[1].at, folder);
    a.panes.push(1);
    keyboard_frame(&mut a, &ctx, vec![key_event(Key::F6, false)]);
    assert_eq!(a.active, 1);
}
