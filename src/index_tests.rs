// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
#[ignore = "opt-in optimized timing fixture"]
fn orbit_timings() {
    use std::{fmt::Write as _, hint::black_box};
    fn measure(label: &str, mut work: impl FnMut()) {
        work();
        let mut samples = Vec::new();
        for _ in 0..11 {
            let t = Instant::now();
            work();
            samples.push(t.elapsed().as_micros())
        }
        samples.sort_unstable();
        println!(
            "PERF {label}: {} us median, {} us p90",
            samples[5], samples[9]
        );
    }
    let path = PathBuf::from(r"C:\OrbitTiming");
    let mut db = Db::default();
    let mut names = String::new();
    for i in 0..100_000 {
        writeln!(names, "fTrack-{:05}.mp3", i * 7919 % 100000).unwrap();
    }
    put(&mut db, path.to_str().unwrap(), &names);
    let ctx = Context::default();
    crate::view::theme(&ctx);
    let mut app = crate::App::start(&ctx, vec![model::HOME.into()], true);
    let t = &mut app.tabs[0];
    let rows = names
        .lines()
        .map(|line| {
            let name = &line[1..];
            model::FileRow {
                availability: crate::cloud::State::Local,
                path: path.join(name),
                name: name.into(),
                lower: name.to_lowercase(),
                dir: false,
                len: 12345,
                modified: 0,
                date: "2026-01-01  10:00".into(),
                kind: "MP3".into(),
            }
        })
        .collect();
    t.arrive(path, model::Nav::Initial, rows);
    measure("filter-100k", || {
        for q in ["tr", "track-", "track-9", "track-99", "track-9", ""] {
            t.query = q.into();
            t.filter();
            black_box(&t.visible);
        }
    });
    measure("search-100k", || {
        assert_eq!(results(&db, "track-99999").len(), 1)
    });
    measure("ext-100k", || assert!(results(&db, "ext:pdf").is_empty()));
    measure("frames-10", || {
        for _ in 0..10 {
            black_box(frame(&mut app, &ctx, vec![], false));
        }
    });
    if let Some(dir) = std::env::var_os("ORBIT_TIMING_DIR") {
        let p = Path::new(&dir);
        let original = model::list(p).unwrap();
        assert_eq!(original.len(), 10000);
        measure("list-10k", || {
            black_box(model::list(p).unwrap());
        });
        measure("unchanged-10k", || {
            assert!(crate::live::unchanged(p, &original).unwrap())
        });
        let copy = model::list(p).unwrap();
        measure("compare-10k", || {
            assert!(black_box(&original) == black_box(&copy))
        });
    }
}

use crate::search::Kind;
use egui::{Context, Event, Key};
fn frame(a: &mut crate::App, ctx: &Context, events: Vec<Event>, ctrl: bool) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(850., 530.),
            )),
            modifiers: egui::Modifiers {
                ctrl,
                ..Default::default()
            },
            events,
            ..Default::default()
        },
        |ctx| a.draw(ctx),
    )
}
fn key(key: Key, ctrl: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers {
            ctrl,
            ..Default::default()
        },
    }
}
fn locate(out: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
    out.shapes.iter().rev().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.text() == text => {
            let r = egui::Rect::from_min_size(t.pos, t.galley.size());
            assert!(
                s.clip_rect.expand(1.).contains_rect(r) && r.bottom() < 531. && r.right() < 851.,
                "clipped {text} {r:?}"
            );
            Some(r.center())
        }
        _ => None,
    })
}
#[test]
fn launcher_types_a_query_and_opens_live_results() {
    let ctx = Context::default();
    crate::view::theme(&ctx);
    let mut a = crate::App::start(&ctx, vec![model::HOME.into()], true);
    a.finder.sample();
    a.finder.open = false;
    frame(&mut a, &ctx, vec![], false);
    let out = frame(&mut a, &ctx, vec![], false);
    let pos = locate(&out, "Search files and folders…").unwrap();
    for pressed in [true, false] {
        frame(
            &mut a,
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
            false,
        );
    }
    frame(
        &mut a,
        &ctx,
        vec![Event::Text("studio ext:pdf".into())],
        false,
    );
    frame(&mut a, &ctx, vec![key(Key::Enter, false)], false);
    assert!(a.finder.open);
    wait("launcher results", || {
        let out = frame(&mut a, &ctx, vec![], false);
        locate(&out, "Studio floor plan.pdf").is_some()
            && locate(&out, "Studio recordings").is_none()
    });
}
#[test]
fn keyboard_overlay_and_live_query_in_both_themes() {
    for graphite in [true, false] {
        let ctx = Context::default();
        crate::view::theme(&ctx);
        let mut a = crate::App::start(&ctx, vec![model::HOME.into()], true);
        a.set_graphite(&ctx, graphite);
        a.tabs[0].arrive(r"C:\Projects".into(), crate::model::Nav::Initial, vec![]);
        a.finder.sample();
        a.finder.open = false;
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![], false);
        }
        let bar = frame(&mut a, &ctx, vec![], false);
        let pos = locate(&bar, "Search Orbit")
            .or_else(|| locate(&bar, "Search files and folders"))
            .unwrap();
        if graphite {
            frame(&mut a, &ctx, vec![key(Key::P, true)], true);
        } else {
            for pressed in [true, false] {
                frame(
                    &mut a,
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
                    false,
                );
            }
        }
        assert!(a.finder.open);
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![], false);
        }
        let out = frame(&mut a, &ctx, vec![], false);
        for label in [
            "All locations",
            "All items",
            "Rebuild",
            "Pause",
            "Studio recordings",
        ] {
            assert!(locate(&out, label).is_some(), "missing {label}")
        }
        frame(&mut a, &ctx, vec![Event::Text(" ext:pdf".into())], false);
        wait("search update", || {
            let out = frame(&mut a, &ctx, vec![], false);
            locate(&out, "Studio floor plan.pdf").is_some()
                && locate(&out, "Studio recordings").is_none()
        });
        frame(&mut a, &ctx, vec![key(Key::Enter, false)], false);
        assert!(!a.finder.open);
        assert_eq!(
            a.tabs[0].locate.as_deref(),
            Some(Path::new(r"C:\Projects\Studio floor plan.pdf"))
        );
    }
}
#[test]
fn picker_filters_before_capping_and_keeps_folders() {
    let mut db = Db::default();
    let mut names = "fexample.txt\n".repeat(query::LIMIT + 1);
    names.push_str("dExample folder\nfexample.ISO\n");
    put(&mut db, r"C:\Images", &names);
    let mut filter = Filter {
        text: "example".into(),
        allowed_extensions: vec!["iso".into()],
        ..Default::default()
    };
    assert_eq!(query::find(&db, &filter, || false).len(), 2);
    filter.text = "drive:c file:example ext:iso".into();
    assert_eq!(
        query::find(&db, &filter, || false)[0].path,
        Path::new(r"C:\Images\example.ISO")
    );
    filter.text = "example ext:txt".into();
    assert!(query::find(&db, &filter, || false).is_empty());
}
fn results(db: &Db, text: &str) -> Vec<Hit> {
    query::find(
        db,
        &Filter {
            text: text.into(),
            ..Default::default()
        },
        || false,
    )
}
fn put(db: &mut Db, path: &str, names: &str) {
    db.put(
        path.into(),
        Directory::new(Path::new(path), names.to_owned(), 1),
    );
}
#[test]
fn indexed_candidates_preserve_record_boundaries_and_original_case() {
    let mut db = Db::default();
    put(&mut db, r"C:\One", "fEchoEcho.MP3\nfEmpty.wav\ndEcho.mp3\n");
    put(&mut db, r"C:\Two", "fİstanbul.txt\nfEcho.mp3\n");
    assert_eq!(results(&db, "echo").len(), 3);
    assert_eq!(results(&db, "fecho").len(), 0);
    assert_eq!(results(&db, "ext:mp3").len(), 2);
    assert_eq!(results(&db, "istanbul").len(), 0);
    assert_eq!(
        results(&db, "İstanbul")[0].path,
        Path::new(r"C:\Two\İstanbul.txt")
    );
    assert!(query::find(
        &db,
        &Filter {
            text: "echo".into(),
            ..Default::default()
        },
        || true
    )
    .is_empty());
}
#[test]
fn refresh_and_incremental_sort() {
    let f = Fixture::new();
    for name in ["z", "a", "aa", "b", "c", "d", "e"] {
        fs::write(f.0.join(name), b"").unwrap();
    }
    let rows = model::list(&f.0).unwrap();
    assert!(crate::live::unchanged(&f.0, &rows).unwrap());
    let mut t = model::Tab::new(f.0.clone());
    t.arrive(f.0.clone(), model::Nav::Initial, rows);
    t.select(0, false, false);
    for (term, n) in [("a", 2), ("aa", 1), ("a", 2), ("", 7)] {
        t.query = term.into();
        t.filter();
        assert_eq!(t.visible.len(), n);
        assert!(t.selected.is_empty());
        if term == "aa" {
            t.reverse = true;
            t.order();
        }
    }
    assert_eq!(t.rows[t.visible[0]].name, "z");
    fs::rename(f.0.join("z"), f.0.join("y")).unwrap();
    assert!(!crate::live::unchanged(&f.0, &t.rows).unwrap());
    t.arrive(f.0.clone(), model::Nav::Refresh, model::list(&f.0).unwrap());
    assert_eq!(t.rows[t.visible[0]].name, "y");
    fs::write(f.0.join("y"), b"new").unwrap();
    assert!(!crate::live::unchanged(&f.0, &t.rows).unwrap());
}
#[test]
fn scopes_terms_and_extensions() {
    let mut db = Db::default();
    put(
        &mut db,
        r"C:\Music",
        "dAlbum\nfAlbum art.JPG\nfAlbum.flac\n",
    );
    put(&mut db, r"C:\Music mix", "fAlbum art.jpg\n");
    put(
        &mut db,
        r"D:\Notes and plans",
        "fRésumé.PDF\nfRésumé draft.docx\n",
    );
    assert_eq!(results(&db, "C: folder:alb").len(), 1);
    assert_eq!(results(&db, "*.JPG").len(), 2);
    let folder = Filter {
        folder: r"C:\Music".into(),
        ..Default::default()
    };
    assert_eq!(query::find(&db, &folder, || false).len(), 3);
    assert_eq!(results(&db, "drive:c,d file: !draft").len(), 4);
    assert_eq!(
        results(&db, r#"path:"D:\Notes and plans" résumé ext:docx;pdf"#).len(),
        2
    );
    assert_eq!(results(&db, r#"C:\Music "album art" ext:jpg"#).len(), 1);
    assert_eq!(results(&db, r"in:music !mix file:art").len(), 2);
    let mut f = Filter {
        scope: Some(r"C:\Music".into()),
        kind: Kind::Audio,
        ..Default::default()
    };
    assert_eq!(
        query::find(&db, &f, || false)[0].path,
        Path::new(r"C:\Music\Album.flac")
    );
    f.kind = Kind::Images;
    f.extension = ".PNG, jpg".into();
    assert_eq!(query::find(&db, &f, || false).len(), 1);
    assert!(query::find(&db, &f, || true).is_empty());
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "OrbitIndex-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn wait(label: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timeout: {label}"
        );
        thread::sleep(Duration::from_millis(25));
    }
}
#[test]
fn watch_real_changes_resume_and_rebuild() {
    let tmp = Fixture::new();
    let root = tmp.0.join("root");
    let cache = tmp.0.join("cache/names");
    fs::create_dir(&root).unwrap();
    fs::write(tmp.0.join("outside.txt"), "secret").unwrap();
    let link = root.join("junction");
    let outside = tmp.0.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("not-visible.txt"), "secret").unwrap();
    crate::transfer_tests::create_junction(&link, &outside);
    fs::write(root.join("note.txt"), "never-index-this-content").unwrap();
    let s = Arc::new(Shared::default());
    let worker = {
        let s = s.clone();
        let root = root.clone();
        let cache = cache.clone();
        thread::spawn(move || run(vec![root], cache, s))
    };
    struct Stop(Arc<Shared>);
    impl Drop for Stop {
        fn drop(&mut self) {
            self.0.stop.store(true, Relaxed)
        }
    }
    let guard = Stop(s.clone());
    wait("cache", || cache.is_file());
    assert_eq!(s.data.read().unwrap().count, 1);
    assert_eq!(s.status.lock().unwrap().unwatched, 0);
    assert!(!fs::read_to_string(&cache).unwrap().contains("never-index"));
    assert_eq!(
        load(&cache, std::slice::from_ref(&root), &s.stop)
            .unwrap()
            .count,
        1
    );
    s.pause.store(true, Relaxed);
    thread::sleep(Duration::from_millis(220));
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("file.pdf"), "sample").unwrap();
    thread::sleep(Duration::from_millis(225));
    assert_eq!(s.data.read().unwrap().count, 1);
    s.pause.store(false, Relaxed);
    wait("create", || {
        results(&s.data.read().unwrap(), "ext:pdf").len() == 1
    });
    fs::rename(&sub, root.join("renamed")).unwrap();
    wait("rename", || {
        results(&s.data.read().unwrap(), "file:pdf")
            .first()
            .is_some_and(|h| h.path.ends_with(r"renamed\file.pdf"))
    });
    fs::remove_dir_all(root.join("renamed")).unwrap();
    wait("remove", || s.data.read().unwrap().count == 1);
    let rev = s.revision.load(Relaxed);
    s.rebuild.store(true, Relaxed);
    wait("rebuild", || s.revision.load(Relaxed) > rev);
    drop(guard);
    worker.join().unwrap();
    fs::remove_dir(link).unwrap();
    fs::write(&cache, b"Orbit names 1\n").unwrap();
    assert!(load(&cache, &[root], &AtomicBool::new(false)).is_err());
}
#[test]
fn disk_scan_and_restore() {
    let tmp = Fixture::new();
    let count = if std::env::var_os("ORBIT_INDEX_BENCH").is_some() {
        10000
    } else {
        300
    };
    let root = tmp.0.join("root");
    fs::create_dir(&root).unwrap();
    for i in 0..count {
        fs::File::create_new(root.join(format!("Receipt-{i}.txt"))).unwrap();
    }
    let s = Shared::default();
    let start = Instant::now();
    let (dir, _, skipped) = read(&root, 1, &s.stop).unwrap();
    let scan = start.elapsed();
    assert_eq!(skipped, 0);
    assert_eq!(dir.count, count);
    s.data.write().unwrap().put(root.clone(), dir);
    let file = tmp.0.join("names");
    save(&file, &s).unwrap();
    let start = Instant::now();
    let restored = load(&file, &[root], &s.stop).unwrap();
    let warm = start.elapsed();
    assert_eq!(restored.count, count);
    let start = Instant::now();
    assert_eq!(results(&restored, "receipt-145.txt").len(), 1);
    eprintln!(
        "Disk fixture {count} files · scan {scan:?} · cache load {warm:?} · query {:?}",
        start.elapsed()
    );
}
#[test]
fn packed_million_names() {
    use std::fmt::Write as _;
    let mut db = Db::default();
    let start = Instant::now();
    for i in 0..1000 {
        let mut names = String::new();
        for j in 0..1000 {
            writeln!(names, "fInvoice-{i:04}-{j:04}.pdf").unwrap();
        }
        put(&mut db, &format!(r"D:\Ledger\{i:04}"), &names)
    }
    let packed = start.elapsed();
    assert_eq!(db.count, 1_000_000);
    let bytes: usize = db
        .dirs
        .values()
        .map(|d| d.names.capacity() + d.folded.capacity() + d.path.len())
        .sum();
    let start = Instant::now();
    let hits = results(&db, "D: invoice-0999-0999 ext:pdf");
    let elapsed = start.elapsed();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].path.ends_with("Invoice-0999-0999.pdf"));
    assert_eq!(results(&db, "invoice").len(), query::LIMIT);
    eprintln!("Synthetic 1M names · pack {packed:?} · unique query {elapsed:?} · string capacity {bytes} bytes");
}

#[test]
fn choose_locations() {
    for p in [
        r"D:",
        r"C:\Music",
        r"\\server\share",
        r"\\server\share\Music",
    ] {
        assert!(worker::normalize(p).is_ok(), "{p}")
    }
    for p in [
        "",
        r"D:thing",
        r"C:\..\Music",
        r"\\server",
        r"\\.\C:",
        r"file.txt",
    ] {
        assert!(worker::normalize(p).is_err(), "{p}")
    }
    let mut cfg = worker::Settings {
        enabled: true,
        ..Default::default()
    };
    assert!(cfg.validate().is_err());
    cfg.roots = vec![r"C:\music".into(), r"c:\Music\albums".into()];
    assert!(cfg.validate().is_err());
    let ctx = Context::default();
    crate::view::theme(&ctx);
    let mut a = crate::App::start(&ctx, vec![model::HOME.into()], true);
    a.finder.sample_locations();
    for _ in 0..3 {
        frame(&mut a, &ctx, vec![], false);
    }
    let out = frame(&mut a, &ctx, vec![], false);
    for l in [
        "Index locations",
        "Start the indexer with Windows",
        "Browse…",
        "Apply",
        "Stop indexer",
        "Add",
    ] {
        assert!(locate(&out, l).is_some(), "{l}")
    }
}
#[test]
fn fixture_worker() {
    if std::env::var_os("ORBIT_FIXTURE_WORKER").is_some() {
        worker::main()
    }
}
#[test]
fn background_lifecycle() {
    exercise_worker(false)
}
#[test]
#[ignore = "uses an existing authorized localhost SMB drive share"]
fn background_smb() {
    exercise_worker(true)
}
fn exercise_worker(network: bool) {
    use std::os::windows::process::CommandExt;
    let tmp = Fixture::new();
    let dir = tmp.0.join("OrbitFiles/index-v2");
    let first = tmp.0.join("first");
    let second = tmp.0.join("second");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    let p = first.to_str().unwrap();
    let source = if network {
        PathBuf::from(format!(r"\\localhost\{}{}{}", &p[..1], '$', &p[2..]))
    } else {
        first.clone()
    };
    let mut cfg = worker::Settings {
        enabled: true,
        roots: vec![source.clone(), tmp.0.join("missing")],
        ..Default::default()
    };
    cfg.save(&dir).unwrap();
    assert_eq!(cfg, worker::Settings::read(&dir).unwrap());
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let spawn = || {
        let mut cmd = if let Some(exe) = std::env::var_os("ORBIT_FIXTURE_EXE") {
            let mut cmd = std::process::Command::new(exe);
            cmd.arg("--index-worker");
            cmd
        } else {
            let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
            cmd.args(["--exact", "index::tests::fixture_worker"])
                .env("ORBIT_FIXTURE_WORKER", "1");
            cmd
        };
        Child(
            cmd.env("LOCALAPPDATA", &tmp.0)
                .creation_flags(0x08000000)
                .spawn()
                .unwrap(),
        )
    };
    if !network {
        if let Some(exe) = std::env::var_os("ORBIT_OLD_WORKER") {
            let mut legacy = Child(
                std::process::Command::new(exe)
                    .arg("--index-worker")
                    .env("LOCALAPPDATA", &tmp.0)
                    .creation_flags(0x08000000)
                    .spawn()
                    .unwrap(),
            );
            wait("legacy running", || {
                worker::request(&dir, Filter::default(), None).is_ok()
            });
            let settings = fs::read(dir.join("settings.json")).unwrap();
            worker::request_restart(&dir);
            wait("legacy stopped", || {
                legacy.0.try_wait().unwrap().is_some_and(|s| s.success())
            });
            assert_eq!(settings, fs::read(dir.join("settings.json")).unwrap());
        }
    }
    let mut child = spawn();
    let request = || {
        worker::request(
            &dir,
            Filter {
                text: "sample".into(),
                ..Default::default()
            },
            None,
        )
    };
    wait("ready", || {
        request().is_ok_and(|r| !r.status.scanning && r.unavailable == [tmp.0.join("missing")])
    });
    if std::env::var_os("ORBIT_FIXTURE_EXE").is_some() {
        wait("notification icon", || tray::visible(child.0.id()));
    }
    if !network {
        worker::request_restart(&dir);
        wait("upgrade handoff", || {
            child.0.try_wait().unwrap().is_some_and(|s| s.success())
        });
        assert_eq!(cfg, worker::Settings::read(&dir).unwrap());
        child = spawn();
        wait("resumed after upgrade", || request().is_ok());
    }
    let mut other = spawn();
    wait("singleton", || {
        other.0.try_wait().unwrap().is_some_and(|s| s.success())
    });
    fs::write(first.join("sample.txt"), "test").unwrap();
    wait("new entry", || {
        request().is_ok_and(|r| {
            r.hits
                .unwrap()
                .iter()
                .any(|h| h.path == source.join("sample.txt"))
        })
    });
    let mut picker = PickerResults::default();
    let ctx = Context::default();
    let mut f = Filter {
        text: "sample".into(),
        scope: Some(source.clone()),
        ..Default::default()
    };
    wait("indexed file in picker", || {
        picker.poll(&ctx, &f, &dir);
        picker
            .hits
            .iter()
            .any(|h| h.path == source.join("sample.txt") && !h.dir)
    });
    f.text = "folder:nested".into();
    picker.poll(&ctx, &f, &dir);
    assert!(picker.hits.is_empty());
    let drive = source.ancestors().last().unwrap();
    let indexed = |n| {
        worker::drive_usage(&dir, drive).is_some_and(|u| {
            u.partial
                && u.bytes == n
                && u.files == 1
                && u.categories == [("Documents".to_owned(), n)]
        })
    };
    wait("indexed file size", || indexed(4));
    fs::write(first.join("sample.txt"), "replacement").unwrap();
    wait("updated file size", || indexed(11));
    use worker::FolderSize::*;
    let nested = first.join("Nested");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("movie.mp4"), [0; 100]).unwrap();
    let paths = vec![source.clone(), source.join("nested"), second.clone()];
    let sizes = || worker::folder_sizes(&dir, paths.clone());
    wait("nested size", || {
        sizes() == [Indexed(111), Indexed(100), Outside]
    });
    wait("indexed folder in picker", || {
        picker.poll(&ctx, &f, &dir);
        picker
            .hits
            .iter()
            .any(|h| h.path == source.join("Nested") && h.dir)
    });
    crate::details::check_worker_rows(&dir, &source);
    wait("largest file", || {
        worker::drive_report(&dir, drive)
            .is_ok_and(|s| s.largest_files.first().is_some_and(|v| v.1 == 100))
    });
    fs::remove_file(nested.join("movie.mp4")).unwrap();
    wait("empty folder", || {
        sizes() == [Indexed(11), Indexed(0), Outside]
    });
    cfg.paused = true;
    cfg.save(&dir).unwrap();
    wait("pause", || request().is_ok_and(|r| r.settings.paused));
    wait("cached while paused", || {
        sizes() == [Estimated(11), Estimated(0), Outside]
    });
    fs::write(second.join("sample2.txt"), "test").unwrap();
    cfg.paused = false;
    cfg.roots = vec![second.clone()];
    cfg.save(&dir).unwrap();
    wait("new scope", || {
        request().is_ok_and(|r| {
            let h = r.hits.unwrap();
            h.len() == 1 && h[0].path == second.join("sample2.txt")
        })
    });
    cfg.enabled = false;
    cfg.save(&dir).unwrap();
    wait("exit", || {
        child.0.try_wait().unwrap().is_some_and(|s| s.success())
    });
    assert!(!dir.join("worker.json").exists());
}

#[test]
fn usage_rollups_replace_remove_and_roundtrip() {
    let tmp = Fixture::new();
    let root = PathBuf::from(r"D:\");
    let source = Arc::new(Shared::default());
    let sources = BTreeMap::from([(root.clone(), source.clone())]);
    let put = |path: &str, file: &str, n| {
        let p = PathBuf::from(path);
        let mut d = Directory::new(&p, format!("f{file}\n"), 1);
        d.sizes.add(file, n);
        d.sizes.record(0, n);
        source.data.write().unwrap().put(p, d);
    };
    put(r"D:\", "a.zip", 6);
    put(r"D:\Art", "a.png", 50);
    put(r"D:\Art\Album", "b.png", 100);
    put(r"D:\Art\Album", "b.png", 80);
    for n in 1..=8 {
        put(&format!(r"D:\Video{n}"), "clip.mp4", n);
    }
    let report = || usage::summary(&root, &sources, false).unwrap();
    let u = report();
    assert_eq!(
        (u.bytes, u.files, u.folders, u.child_count),
        (172, 11, 10, 9)
    );
    assert_eq!(u.children.len(), 5);
    assert_eq!(u.children[0], ("Art".to_string(), 130));
    assert_eq!(u.categories[0], ("Images".to_string(), 130));
    assert!(usage::summary(Path::new(r"E:\"), &sources, false).is_none());
    let cache = tmp.0.join("usage.names");
    save(&cache, &source).unwrap();
    let warm = load(&cache, std::slice::from_ref(&root), &source.stop).unwrap();
    *source.data.write().unwrap() = warm;
    assert_eq!(report().children, u.children);
    assert_eq!(
        report().largest_files[0],
        (r"D:\Art\Album\b.png".into(), 80)
    );
    assert_eq!(
        source.data.read().unwrap().folders.get(r"d:\art"),
        Some(130)
    );
    assert_eq!(source.data.read().unwrap().folders.get(r"d:\"), Some(172));
    source
        .data
        .write()
        .unwrap()
        .retain(|p, _| !p.starts_with(r"D:\Art"));
    assert_eq!(report().bytes, 42);
    assert_eq!(report().largest_files[0].1, 8);
    assert_eq!(source.data.read().unwrap().folders.get(r"d:\art"), None);
    assert_eq!(source.data.read().unwrap().folders.get(r"d:\"), Some(42));
    assert_eq!(report().files, 9);
    source.status.lock().unwrap().offline = true;
    assert!(report().offline && report().bytes == 0);
    fs::write(&cache, b"Orbit names 1\nend\n").unwrap();
    assert!(load(&cache, &[root], &source.stop).is_err());
}
