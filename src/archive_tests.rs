// SPDX-License-Identifier: MPL-2.0
use super::*;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "Orbit-ZIP-{:032x}",
            unsafe { windows::Win32::System::Com::CoCreateGuid() }
                .unwrap()
                .to_u128()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn file(&self) -> PathBuf {
        self.0.join("example.zip")
    }
    fn zip(&self, files: &[(&str, &[u8])]) {
        let mut z = ZipWriter::new(File::create(self.file()).unwrap());
        for (name, data) in files {
            z.start_file(
                *name,
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )
            .unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
    }
    fn clean(&self) {
        assert!(!fs::read_dir(&self.0).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".partial")))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn nested_unicode_and_empty_directories() {
    let t = Temp::new();
    let dir = t.0.join("東京 café");
    fs::create_dir_all(dir.join("empty")).unwrap();
    let bytes = "Hallo 🌍".repeat(400);
    fs::write(dir.join("søndag.txt"), &bytes).unwrap();
    let other = t.0.join("outside.txt");
    fs::write(&other, "outside").unwrap();
    let p = Progress::default();
    create(&[dir, other], &t.file(), &p).unwrap();
    let rows = catalog(&t.file(), &p).unwrap().1;
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().any(|r| r.packed < r.size));
    let dest = t.0.join("result");
    extract(
        &t.file(),
        &dest,
        &rows,
        &HashSet::from(["東京 café".into()]),
        &p,
    )
    .unwrap();
    assert!(dest.join("東京 café/empty").is_dir());
    assert_eq!(
        fs::read_to_string(dest.join("東京 café/søndag.txt")).unwrap(),
        bytes
    );
    assert!(!dest.join("outside.txt").exists());
    t.clean();
}
#[test]
fn reject_paths_and_duplicates() {
    let t = Temp::new();
    for name in [
        "../escape",
        "a/../b",
        "/abs",
        "C:/abs",
        r"\\server\share",
        r"a\..\b",
        "f:stream",
        "aux.txt",
        "Lpt¹",
        "x./f",
        "bad /name",
        "a//b",
        "./f",
    ] {
        assert!(validate(name).is_err(), "{name}");
    }
    for names in [
        ["../escape", "ok"],
        ["A", "a"],
        ["a", "a/b"],
        ["C:/abs", "f"],
        ["/evil", "f"],
        ["aux.txt", "f"],
    ] {
        t.zip(&[(names[0], b"x"), (names[1], b"y")]);
        assert!(
            catalog(&t.file(), &Progress::default()).is_err(),
            "{names:?}"
        );
    }
}
#[test]
fn crc_corruption_never_publishes() {
    let t = Temp::new();
    t.zip(&[("a", b"abcdef")]);
    let mut b = fs::read(t.file()).unwrap();
    b[31] ^= 1;
    fs::write(t.file(), b).unwrap();
    let p = Progress::default();
    let rows = catalog(&t.file(), &p).unwrap().1;
    let dest = t.0.join("out");
    assert!(extract(&t.file(), &dest, &rows, &HashSet::from(["a".into()]), &p).is_err());
    assert!(!dest.exists());
    t.clean();
}
#[test]
fn excessive_size_invalid_directory_and_links() {
    let t = Temp::new();
    let p = Progress::default();
    for size in [2_000_000u32, u32::MAX - 1] {
        t.zip(&[("x", b"x")]);
        let mut b = fs::read(t.file()).unwrap();
        let i = b.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        b[i + 24..i + 28].copy_from_slice(&size.to_le_bytes());
        fs::write(t.file(), b).unwrap();
        assert!(catalog(&t.file(), &p).is_err());
    }
    fs::write(t.file(), b"invalid").unwrap();
    assert!(catalog(&t.file(), &p).is_err());
    let mut z = ZipWriter::new(File::create(t.file()).unwrap());
    z.add_symlink("link", "../outside", SimpleFileOptions::default())
        .unwrap();
    z.finish().unwrap();
    assert!(catalog(&t.file(), &p).is_err());
}
#[test]
fn cancellation_after_first_write() {
    let t = Temp::new();
    let data = vec![42; 65536];
    t.zip(&[("folder/a", &data), ("folder/b", &data)]);
    let before = fs::read(t.file()).unwrap();
    let p = Progress::default();
    let rows = catalog(&t.file(), &p).unwrap().1;
    let out = t.0.join("cancelled");
    p.cancel_after.store(1, Relaxed);
    assert!(extract(
        &t.file(),
        &out,
        &rows,
        &HashSet::from(["folder".into()]),
        &p
    )
    .is_err());
    assert!(p.bytes.load(Relaxed) > 0);
    assert!(!out.exists());
    assert_eq!(before, fs::read(t.file()).unwrap());
    t.clean();
}
#[test]
fn changed_archive_and_collisions() {
    let t = Temp::new();
    t.zip(&[("x", b"123")]);
    let p = Progress::default();
    let rows = catalog(&t.file(), &p).unwrap().1;
    let out = t.0.join("out");
    let selected = HashSet::from(["x".into()]);
    fs::create_dir(&out).unwrap();
    assert!(extract(&t.file(), &out, &rows, &selected, &p).is_err());
    fs::remove_dir(&out).unwrap();
    t.zip(&[("x", b"456")]);
    assert!(extract(&t.file(), &out, &rows, &selected, &p).is_err());
    assert!(!out.exists());
    let before = fs::read(t.file()).unwrap();
    assert!(create(&[t.file()], &t.file(), &p).is_err());
    assert_eq!(before, fs::read(t.file()).unwrap());
    t.clean();
}

#[test]
fn selective_extraction_keeps_download_mark() {
    let t = Temp::new();
    let p = Progress::default();
    t.zip(&[("a/hello.txt", b"hi"), ("a/other.txt", b"skip")]);
    let mark = b"[ZoneTransfer]\r\nZoneId=3\r\n";
    fs::write(zone_path(&t.file()), mark).unwrap();
    let rows = catalog(&t.file(), &p).unwrap().1;
    let dest = t.0.join("saved");
    extract(
        &t.file(),
        &dest,
        &rows,
        &HashSet::from(["a/hello.txt".into()]),
        &p,
    )
    .unwrap();
    assert_eq!(
        fs::read(zone_path(&dest.join("a/hello.txt"))).unwrap(),
        mark
    );
    assert!(!dest.join("a/other.txt").exists());
}
#[test]
fn creation_cancellation_and_junction() {
    let t = Temp::new();
    let src = t.0.join("src");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("item"), vec![1; 90000]).unwrap();
    let p = Progress::default();
    p.cancel_after.store(1, Relaxed);
    assert!(create(std::slice::from_ref(&src), &t.file(), &p).is_err());
    assert!(p.bytes.load(Relaxed) > 0);
    crate::transfer_tests::create_junction(&src.join("loop"), &t.0);
    assert!(create(&[src], &t.file(), &Progress::default()).is_err());
    assert!(!t.file().exists());
    t.clean();
}
#[test]
fn archive_modal_and_search() {
    use crate::egui;
    let ctx = egui::Context::default();
    crate::view::theme(&ctx);
    let mut app = crate::App::start(&ctx, vec![model::HOME.into()], true);
    app.archive.sample();
    for _ in 0..3 {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(850., 530.),
                )),
                ..Default::default()
            },
            |ctx| app.draw(ctx),
        );
    }
    let out = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(850., 530.),
            )),
            ..Default::default()
        },
        |ctx| app.draw(ctx),
    );
    for title in [
        "Browse ZIP",
        "Extract selected",
        "Itinerary.pdf",
        "Photos",
        "Packed",
        "Select visible",
    ] {
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==title&&t.pos.y<510.&&t.pos.x+t.galley.size().x<851.)),"{title}");
    }
}
