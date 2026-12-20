// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::fs;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "MonkeyRoam-{:032x}",
            unsafe { windows::Win32::System::Com::CoCreateGuid() }
                .unwrap()
                .to_u128()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn file(name: &str) -> Item {
    Item {
        id: name.into(),
        name: name.into(),
        folder: false,
        media: name.ends_with(".jpg"),
        size: Some(4),
        free: None,
        modified: 0,
    }
}
fn dcim() -> Item {
    Item::folder("camera".into(), "DCIM".into())
}
struct Camera;
impl Source for Camera {
    fn list(&self, id: &str, _: &Job) -> Result<Vec<Item>> {
        match id {
            "camera" => Ok(vec![file("sunset.jpg"), file("notes.txt")]),
            "cycle" => Ok(vec![Item::folder("cycle".into(), "loop".into())]),
            _ => Err(error("Lost connection")),
        }
    }
    fn reader(&self, id: &str) -> Result<Box<dyn Read>> {
        if id == "gone" {
            return Err(error("Disconnected"));
        }
        Ok(Box::new(io::Cursor::new(b"test")))
    }
}
#[test]
fn selective_media_and_new_folder_only() {
    let temp = Temp::new();
    let out = temp.0.join("Pictures");
    let job = Job::default();
    import(&Camera, vec![dcim()], &out, true, &job).unwrap();
    assert_eq!(fs::read(out.join("DCIM/sunset.jpg")).unwrap(), b"test");
    assert!(!out.join("DCIM/notes.txt").exists());
    assert_eq!(job.bytes.load(Relaxed), 4);
    assert!(import(&Camera, vec![dcim()], &out, false, &Job::default()).is_err());
    assert!(!out.join("DCIM/notes.txt").exists());
    let all = temp.0.join("all");
    import(&Camera, vec![dcim()], &all, false, &Job::default()).unwrap();
    assert!(all.join("DCIM/notes.txt").exists());
}
#[test]
fn interrupted_and_hostile_imports_leave_no_output() {
    let temp = Temp::new();
    let dest = temp.0.join("out");
    for rows in [
        vec![file("gone"), file("ok")],
        vec![file("../escape")],
        vec![file("CON")],
        vec![file("a"), file("A")],
        vec![Item::folder("cycle".into(), "loop".into())],
        vec![Item {
            size: Some(9),
            ..file("short")
        }],
        vec![Item {
            size: Some(1),
            ..file("long")
        }],
    ] {
        assert!(import(&Camera, rows, &dest, false, &Job::default()).is_err());
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 0);
    }
}
#[test]
fn transfer_cancellation_and_short_writes() {
    let job = Job::default();
    let mut out = vec![];
    copy_stream(io::repeat(7).take(300_000), &mut out, 300_000, &job).unwrap();
    assert_eq!(out.len(), 300_000);
    job.guard.cancel.store(true, Relaxed);
    assert!(copy_stream(io::empty(), io::sink(), 0, &job).is_err());
    assert!(copy_stream(
        io::repeat(1).take(10),
        &mut [0u8; 2][..],
        10,
        &Job::default()
    )
    .is_err());
}
#[test]
fn compact_and_wide_controls() {
    let ctx = Context::default();
    crate::view::theme(&ctx);
    let mut panel = Panel::default();
    panel
        .path
        .extend([Item::folder("phone".into(), "Phone".into()), dcim()]);
    panel.rows.extend([file("sunset.jpg"), file("notes.txt")]);
    panel.files.install(&panel.rows, false);
    panel.files.0.selected.insert(0);
    for size in [egui::vec2(850., 530.), egui::vec2(1600., 920.)] {
        let mut frame = || {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| panel.browser(ui));
                },
            )
        };
        for _ in 0..3 {
            let _ = frame();
        }
        let output = frame();
        for title in [
            "Devices",
            "Clear",
            "Copy to PC…",
            "Import photos and videos…",
            "Send file…",
            "sunset.jpg",
        ] {
            assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==title && t.pos.y>=0. && t.pos.y+t.galley.size().y<=size.y && t.pos.x+t.galley.size().x<=size.x)),"{title} {size:?}");
        }
    }
    assert_eq!(panel.chosen(), [file("sunset.jpg")]);
    panel.files.0.query = "NOTES".into();
    panel.files.0.filter();
    assert_eq!(panel.files.0.visible, [1]);
}
#[test]
#[ignore = "Read-only WPD enumeration on attached hardware"]
fn live_devices() {
    let _com = wpd::Apartment::new().unwrap();
    let mut directory = Directory::default();
    let ctx = Context::default();
    directory.refresh(&ctx);
    let start = std::time::Instant::now();
    while directory.pending.is_some() {
        std::thread::sleep(Duration::from_millis(20));
        directory.update(&ctx);
        assert!(start.elapsed() < Duration::from_secs(30));
    }
    assert!(directory.error.is_empty(), "{}", directory.error);
    println!("{} WPD cards", directory.items.len());
    for item in directory.items {
        println!(
            "drive-like={} capacity={}",
            item.disk(),
            item.free.zip(item.size).is_some()
        );
        let device = wpd::Device::open(&item.id).unwrap();
        let roots = device.list("DEVICE", &Job::default()).unwrap();
        println!("{} exposed root objects", roots.len());
        for root in roots.iter().filter(|r| r.folder).take(1) {
            let rows = device.list(&root.id, &Job::default()).unwrap();
            println!("{} top level items", rows.len());
        }
    }
}

#[test]
fn cards_and_device_tab_keep_local_navigation_separate() {
    let ctx = Context::default();
    view::theme(&ctx);
    let mut app = App::start(&ctx, vec![model::HOME.into()], true);
    let mut device = Item::folder("test".into(), "Studio phone".into());
    device.size = Some(1024 * 1024 * 1024);
    device.free = Some(512 * 1024 * 1024);
    app.directory.items.push(device.clone());
    let frame = |app: &mut App| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1650., 1200.),
                )),
                ..Default::default()
            },
            |ctx| app.draw(ctx),
        )
    };
    let has = |out: &egui::FullOutput, label: &str| {
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label))
    };
    for _ in 0..3 {
        frame(&mut app);
    }
    assert!(has(&frame(&mut app), "Studio phone"));
    app.devices.open = true;
    for _ in 0..3 {
        frame(&mut app);
    }
    let out = frame(&mut app);
    assert!(has(&out, "Phones and cameras"));
    assert!(has(&out, "Studio phone"));
    app.devices.open = false;
    app.devices.path.extend([device, dcim()]);
    app.devices
        .rows
        .extend([file("photo.jpg"), file("notes.txt")]);
    app.devices.files.install(&app.devices.rows, false);
    app.devices.files.0.select(0, false, false);
    app.act(Action::DeviceTab, &ctx);
    for layout in 0..5 {
        app.tabs[0].layout = layout;
        let out = frame(&mut app);
        assert!(app.devices.active() && has(&out, "Copy to PC…"));
        assert_eq!(app.devices.files.0.layout, layout);
        assert!(app
            .devices
            .files
            .0
            .rows
            .iter()
            .all(|r| virtual_path(&r.path)));
    }
    app.open_personalization();
    assert!(!app.devices.active());
    app.act(Action::DeviceTab, &ctx);
    assert!(app.devices.active() && app.appearance.is_none());
    assert_eq!(app.devices.files.0.selected.len(), 1);
    app.act(Action::CloseDevice, &ctx);
    assert!(app.devices.title().is_none() && app.tabs.len() == 1 && app.tabs[0].home());
}

#[test]
fn right_click_creation_inside_device_folder() {
    let ctx = Context::default();
    view::theme(&ctx);
    let mut panel = Panel::default();
    panel
        .path
        .extend([Item::folder("phone".into(), "Studio phone".into()), dcim()]);
    panel.rows.push(file("sample.txt"));
    panel.files.install(&panel.rows, false);
    let frame = |p: &mut Panel, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(850., 530.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| p.browser(ui));
                p.creation_ui(ctx);
            },
        )
    };
    let pos = egui::pos2(824., 500.);
    for _ in 0..3 {
        frame(&mut panel, vec![]);
    }
    for pressed in [true, false] {
        frame(
            &mut panel,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: Default::default(),
                },
            ],
        );
    }
    assert!(panel.menu.is_some());
    frame(&mut panel, vec![]);
    let out = frame(&mut panel, vec![]);
    for title in ["New folder", "New file"] {
        let p = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == title => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("creation command");
        assert!(p.x < 850. && p.y < 530.);
        if title == "New file" {
            for pressed in [true, false] {
                frame(
                    &mut panel,
                    vec![
                        egui::Event::PointerMoved(p),
                        egui::Event::PointerButton {
                            pos: p,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                );
            }
        }
    }
    assert!(!panel.creating.as_ref().unwrap().folder);
    assert!(panel.job.is_none());
    assert!(check_name("not empty.txt", &panel.rows).is_ok());
    for invalid in ["", "..", "a/b", "CON", "SAMPLE.TXT", "x:stream"] {
        assert!(check_name(invalid, &panel.rows).is_err())
    }
    panel.begin_creation(true);
    assert!(panel.creating.as_ref().unwrap().folder);
}
