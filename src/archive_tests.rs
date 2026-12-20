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

#[test]
fn round_trip_formats_and_edit_copy() {
    for fmt in [Format::Zip, Format::Tar, Format::Gzip, Format::Seven] {
        let t = Temp::new();
        let src = t.0.join("café");
        fs::create_dir_all(src.join("empty")).unwrap();
        fs::write(src.join("東京.txt"), b"hello").unwrap();
        fs::write(src.join("zero"), b"").unwrap();
        let dest = t.0.join(format!("test{}", fmt.ext()));
        let p = Progress::default();
        let opts = write::Options {
            format: fmt,
            ..Default::default()
        };
        write::Draft::scan(&[src], "", &p)
            .unwrap()
            .save(None, &dest, &opts, &p)
            .unwrap();
        let old = fs::read(&dest).unwrap();
        let base = formats::load(&dest, fmt, "", &p).unwrap();
        let mut draft = write::Draft::original(&base);
        draft.relocate("café", "notes").unwrap();
        assert!(draft.relocate("notes/zero", "notes/東京.txt").is_err());
        draft.remove(&HashSet::from(["notes/zero".into()]));
        draft.folder("new".into()).unwrap();
        let more = t.0.join("more.txt");
        fs::write(&more, b"more").unwrap();
        draft
            .append(write::Draft::scan(&[more], "new/", &p).unwrap())
            .unwrap();
        let next = t.0.join(format!("copy{}", fmt.ext()));
        draft
            .save(Some((&dest, &base, "")), &next, &opts, &p)
            .unwrap();
        let rows = formats::load(&next, fmt, "", &p).unwrap();
        let out = t.0.join("extracted");
        unpack(
            &next,
            &out,
            &rows,
            &HashSet::from(["notes".into(), "new".into()]),
            "",
            &p,
        )
        .unwrap();
        assert_eq!(fs::read(out.join("notes/東京.txt")).unwrap(), b"hello");
        assert!(out.join("notes/empty").is_dir());
        assert!(!out.join("notes/zero").exists());
        assert_eq!(fs::read(out.join("new/more.txt")).unwrap(), b"more");
        assert_eq!(fs::read(&dest).unwrap(), old);
        t.clean();
    }
}
#[test]
fn encrypted_zip_wrong_password_never_publishes() {
    let t = Temp::new();
    let f = t.0.join("data.txt");
    fs::write(&f, b"test contents").unwrap();
    let p = Progress::default();
    let opts = write::Options {
        password: zeroize::Zeroizing::new("example password".into()),
        ..Default::default()
    };
    write::Draft::scan(&[f], "", &p)
        .unwrap()
        .save(None, &t.file(), &opts, &p)
        .unwrap();
    let rows = formats::load(&t.file(), Format::Zip, "", &p).unwrap();
    let out = t.0.join("extract");
    let sel = HashSet::from(["data.txt".into()]);
    assert!(unpack(&t.file(), &out, &rows, &sel, "wrong", &p).is_err());
    assert!(!out.exists());
    unpack(&t.file(), &out, &rows, &sel, &opts.password, &p).unwrap();
    assert_eq!(fs::read(out.join("data.txt")).unwrap(), b"test contents");
    t.clean();
}
#[test]
fn reject_tar_link_and_duplicate_windows_names() {
    let t = Temp::new();
    for link in [true, false] {
        let path = t.0.join("bad.tar");
        let mut tar = tar::Builder::new(File::create(&path).unwrap());
        for name in ["file", "FILE"] {
            let mut h = tar::Header::new_gnu();
            h.set_size(0);
            if link {
                h.set_entry_type(tar::EntryType::Symlink);
                h.set_link_name("../escape").unwrap();
            }
            tar.append_data(&mut h, name, io::empty()).unwrap();
        }
        drop(tar.into_inner().unwrap());
        assert!(formats::load(&path, Format::Tar, "", &Progress::default()).is_err());
    }
}

#[test]
#[ignore = "Requires disposable MR_ARCHIVE_FIXTURES with reference archives"]
fn reference_archives() {
    let root = PathBuf::from(std::env::var_os("MR_ARCHIVE_FIXTURES").unwrap());
    for name in [
        "stored.rar",
        "compressed.rar",
        "native.7z",
        "sealed.7z",
        "headers.7z",
        "native.zip",
        "sealed.zip",
        "native.tar",
        "native.tgz",
    ] {
        let src = root.join(name);
        let fmt = Format::from_path(&src).unwrap();
        let key = if name.starts_with("sealed") || name.starts_with("headers") {
            "fixture"
        } else {
            ""
        };
        let p = Progress::default();
        let rows = formats::load(&src, fmt, key, &p).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!rows.is_empty());
        formats::verify(&src, fmt, key, &rows, &p).unwrap_or_else(|e| panic!("{name}: {e}"));
        let t = Temp::new();
        let dest = t.0.join("out");
        unpack(
            &src,
            &dest,
            &rows,
            &rows.iter().map(|r| r.name.clone()).collect(),
            key,
            &p,
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        let data = fs::read(dest.join(&rows.iter().find(|r| !r.dir).unwrap().name)).unwrap();
        match name {
            "stored.rar" => assert_eq!(data, b"hello libarchive test suite!\n"),
            "compressed.rar" => assert_eq!(data.len(), 1200),
            _ => assert_eq!(data, b"MonkeyRoam fixture"),
        }
        println!("{name} verified");
    }
}
#[test]
fn truncated_gzip_and_oversized_tar_extension() {
    let t = Temp::new();
    let f = t.0.join("data");
    fs::write(&f, b"contents").unwrap();
    let p = Progress::default();
    let opts = write::Options {
        format: Format::Gzip,
        ..Default::default()
    };
    let path = t.0.join("a.tgz");
    write::Draft::scan(&[f], "", &p)
        .unwrap()
        .save(None, &path, &opts, &p)
        .unwrap();
    let mut bytes = fs::read(&path).unwrap();
    bytes.truncate(bytes.len() - 5);
    fs::write(&path, bytes).unwrap();
    assert!(formats::load(&path, Format::Gzip, "", &p).is_err());
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::GNULongName);
    header.set_size(1 << 30);
    header.set_cksum();
    fs::write(&path, header.as_bytes()).unwrap();
    assert!(formats::load(&path, Format::Tar, "", &p).is_err());
}

#[test]
#[ignore = "Requires installed 7-Zip and Windows tar"]
fn external_readers() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    let t = Temp::new();
    let dir = t.0.join("folder");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("hello.txt"), b"Hello from MonkeyRoam").unwrap();
    for (n, (format, encrypted)) in [
        (Format::Zip, false),
        (Format::Zip, true),
        (Format::Seven, false),
        (Format::Tar, false),
        (Format::Gzip, false),
    ]
    .into_iter()
    .enumerate()
    {
        let p = Progress::default();
        let dest = t.0.join(format!("copy{n}{}", format.ext()));
        let mut opts = write::Options {
            format,
            ..Default::default()
        };
        if encrypted {
            opts.password.push_str("fixture");
        }
        write::Draft::scan(std::slice::from_ref(&dir), "", &p)
            .unwrap()
            .save(None, &dest, &opts, &p)
            .unwrap();
        let mut cmd = if matches!(format, Format::Tar | Format::Gzip) {
            let mut cmd = Command::new(r"C:\Windows\System32\tar.exe");
            cmd.arg("-xOf").arg(&dest).arg("folder/hello.txt");
            cmd
        } else {
            let mut cmd = Command::new(r"C:\Program Files\7-Zip\7z.exe");
            cmd.args(["x", "-so", "-pfixture"])
                .arg(&dest)
                .arg(r"folder\hello.txt");
            cmd
        };
        let out = cmd.creation_flags(0x08000000).output().unwrap();
        assert!(
            out.status.success(),
            "{format:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.stdout, b"Hello from MonkeyRoam");
        println!("{format:?} encrypted={encrypted} passed");
    }
}
#[test]
fn edit_copy_ui_and_format_conversion() {
    let t = Temp::new();
    t.zip(&[("keep.txt", b"keep"), ("remove.txt", b"remove")]);
    let original = fs::read(t.file()).unwrap();
    let ctx = crate::Context::default();
    crate::view::theme(&ctx);
    let mut app = crate::App::start(&ctx, vec![model::HOME.into()], true);
    app.demo = false;
    app.archive.start(vec![t.file()], false, &ctx);
    for button in [
        "Edit copy…",
        "remove.txt",
        "Remove from copy",
        "Save as…",
        "TAR",
        "Save copy",
    ] {
        crate::picker::click(&ctx, |ctx| app.archive_ui(ctx), button);
    }
    let start = std::time::Instant::now();
    while app.archive.busy() {
        let _ = ctx.run(Default::default(), |ctx| app.archive_ui(ctx));
        assert!(start.elapsed().as_secs() < 8);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!app.archive.open);
    let rows = formats::load(
        &t.0.join("example - edited.tar"),
        Format::Tar,
        "",
        &Progress::default(),
    )
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "keep.txt");
    assert_eq!(fs::read(t.file()).unwrap(), original);
}

#[test]
fn split_round_trip_gap_and_no_overwrite() {
    for format in [Format::Zip, Format::Seven, Format::Tar, Format::Gzip] {
        let t = Temp::new();
        let p = Progress::default();
        let src = t.0.join("data.txt");
        let bytes = (0..5000u32).flat_map(u32::to_le_bytes).collect::<Vec<_>>();
        fs::write(&src, &bytes).unwrap();
        let draft = write::Draft::scan(&[src], "", &p).unwrap();
        let opts = write::Options {
            format,
            split: Some(512),
            ..Default::default()
        };
        let name = format!("bundle{}", format.ext());
        let dest = t.0.join(&name);
        draft.save(None, &dest, &opts, &p).unwrap();
        let dir = opts.destination(&dest);
        let first = dir.join(format!("{name}.001"));
        assert!(supported(&first));
        assert!(!dest.exists());
        let rows = formats::load(&first, format, "", &p).unwrap();
        let out = t.0.join("out");
        unpack(
            &first,
            &out,
            &rows,
            &HashSet::from(["data.txt".into()]),
            "",
            &p,
        )
        .unwrap();
        assert_eq!(fs::read(out.join("data.txt")).unwrap(), bytes);
        assert!(draft.save(None, &dest, &opts, &p).is_err());
        fs::remove_file(dir.join(format!("{name}.002"))).unwrap();
        assert!(formats::load(&first, format, "", &p).is_err());
    }
}
#[test]
fn zip64_directory_and_invalid_locator() {
    let t = Temp::new();
    t.zip(&[("a", b"1234")]);
    let mut buf = fs::read(t.file()).unwrap();
    let mut end = buf.split_off(buf.len() - 22);
    let pos = buf.len() as u64;
    buf.extend_from_slice(b"PK\x06\x06");
    buf.extend(44u64.to_le_bytes());
    buf.extend([45, 0, 45, 0]);
    buf.extend([0; 8]);
    for n in [
        1,
        1,
        u32::from_le_bytes(end[12..16].try_into().unwrap()) as u64,
        u32::from_le_bytes(end[16..20].try_into().unwrap()) as u64,
    ] {
        buf.extend(n.to_le_bytes())
    }
    buf.extend_from_slice(b"PK\x06\x07");
    buf.extend([0; 4]);
    buf.extend(pos.to_le_bytes());
    buf.extend(1u32.to_le_bytes());
    end[8..20].fill(255);
    buf.extend(end);
    fs::write(t.file(), &buf).unwrap();
    let p = Progress::default();
    let rows = formats::load(&t.file(), Format::Zip, "", &p).unwrap();
    formats::verify(&t.file(), Format::Zip, "", &rows, &p).unwrap();
    let n = buf.len();
    buf[n - 34..n - 26].fill(255);
    fs::write(t.file(), buf).unwrap();
    assert!(catalog(&t.file(), &p).is_err());
}
#[test]
#[ignore = "Requires MR_RAR_FIXTURES pointing to rars tests/fixtures"]
fn rar_encrypted_sets() {
    let root = PathBuf::from(std::env::var_os("MR_RAR_FIXTURES").unwrap());
    for name in [
        "rar15_40/encrypted/rar4_password.rar",
        "rar15_40/encrypted/rar4_header_encrypted.rar",
        "rar50/password_aes.rar",
        "rar50/header_encrypted.rar",
        "rar15_40/rar300/header_encrypted_newnaming_rar300.part01.rar",
        "rar15_40/rar300/encrypted_multivol_rar300.rar",
        "rar50/encrypted_multivol.part1.rar",
    ] {
        let path = root.join(name);
        let p = Progress::default();
        let key = "password";
        let fmt = Format::Rar;
        let rows = formats::load(&path, fmt, key, &p).unwrap_or_else(|e| panic!("{name} {e}"));
        assert!(p.locked.load(Relaxed));
        assert!(!rows.is_empty());
        let t = Temp::new();
        let out = t.0.join("out");
        let all = rows.iter().map(|r| r.name.clone()).collect();
        assert!(unpack(&path, &out, &rows, &all, "wrong", &p).is_err());
        assert!(!out.exists());
        formats::verify(&path, fmt, key, &rows, &p).unwrap_or_else(|e| panic!("{name} {e}"));
        unpack(&path, &out, &rows, &all, key, &p).unwrap();
        for row in rows.iter().filter(|r| !r.dir) {
            assert_eq!(out.join(&row.name).metadata().unwrap().len(), row.size)
        }
        println!("verified {name}");
    }
}
#[test]
#[ignore = "Writes a temporary ZIP64 archive larger than 4 GiB and requires 7-Zip"]
fn large_zip64() {
    let t = Temp::new();
    let p = Progress::default();
    let path = t.0.join("big.bin");
    let size = (1u64 << 32) + 123;
    File::create_new(&path).unwrap().set_len(size).unwrap();
    let draft = write::Draft::scan(&[path], "", &p).unwrap();
    let opts = write::Options {
        level: 0,
        ..Default::default()
    };
    draft.save(None, &t.file(), &opts, &p).unwrap();
    assert_eq!(catalog(&t.file(), &p).unwrap().1[0].size, size);
    assert!(std::process::Command::new(r"C:\Program Files\7-Zip\7z.exe")
        .arg("t")
        .arg(t.file())
        .status()
        .unwrap()
        .success());
}

#[test]
fn spanned_zip_across_disks() {
    let t = Temp::new();
    t.zip(&[("a", b"data"), ("b", b"abcd")]);
    let mut buf = fs::read(t.file()).unwrap();
    let end = buf.len() - 22;
    let cd = u32::from_le_bytes(buf[end + 16..end + 20].try_into().unwrap()) as usize;
    let second = cd + 47;
    let cut = 33usize;
    buf[end + 4] = 1;
    buf[end + 6] = 1;
    buf[end + 16..end + 20].copy_from_slice(&((cd - cut) as u32).to_le_bytes());
    let header = u32::from_le_bytes(buf[second + 42..second + 46].try_into().unwrap());
    buf[second + 34] = 1;
    buf[second + 42..second + 46].copy_from_slice(&(header - cut as u32).to_le_bytes());
    fs::write(t.file(), &buf[cut..]).unwrap();
    let p = Progress::default();
    assert!(catalog(&t.file(), &p).is_err());
    fs::write(t.file().with_extension("z01"), &buf[..cut]).unwrap();
    let rows = catalog(&t.file(), &p).unwrap().1;
    formats::verify(&t.file(), Format::Zip, "", &rows, &p).unwrap();
}
#[test]
#[ignore = "Exercises 65536 ZIP records and an independent 7-Zip split writer"]
fn zip64_count_and_external_parts() {
    let t = Temp::new();
    let p = Progress::default();
    let mut zip = ZipWriter::new(File::create_new(t.file()).unwrap());
    for i in 0..65536 {
        zip.add_directory(format!("dir{i}"), SimpleFileOptions::default())
            .unwrap()
    }
    drop(zip.finish().unwrap());
    assert_eq!(catalog(&t.file(), &p).unwrap().1.len(), 65536);
    fs::write(t.0.join("file.bin"), vec![77; 20480]).unwrap();
    for name in ["ext.zip", "ext.7z"] {
        let out = std::process::Command::new(r"C:\Program Files\7-Zip\7z.exe")
            .current_dir(&t.0)
            .args(["a", "-mx=0", "-v2k", name, "file.bin"])
            .output()
            .unwrap();
        assert!(out.status.success());
        let path = t.0.join(format!("{name}.001"));
        let fmt = Format::from_path(&path).unwrap();
        let rows = formats::load(&path, fmt, "", &p).unwrap();
        assert_eq!(rows[0].size, 20480);
        formats::verify(&path, fmt, "", &rows, &p).unwrap();
    }
}

#[test]
fn archive_tabs_breadcrumb_preview_and_zip_backup() {
    let t = Temp::new();
    t.zip(&[("docs/hello.txt", b"hello"), ("remove.txt", b"bye")]);
    let original = fs::read(t.file()).unwrap();
    let ctx = crate::Context::default();
    crate::view::theme(&ctx);
    let mut app = crate::App::start(&ctx, vec![model::HOME.into()], true);
    app.demo = false;
    app.browse_archive(t.file(), &ctx);
    crate::picker::click(&ctx, |ctx| app.archive_ui(ctx), "docs");
    crate::picker::click(&ctx, |ctx| app.archive_ui(ctx), "hello.txt");
    let wait = |app: &mut crate::App| {
        let start = std::time::Instant::now();
        while app.archive.busy() {
            let _ = ctx.run(Default::default(), |ctx| app.archive_ui(ctx));
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    wait(&mut app);
    let path = app.archive.preview_path().unwrap().clone();
    assert_eq!(fs::read(&path).unwrap(), b"hello");
    assert!(matches!(
        crate::preview::preview(&path),
        Ok(crate::preview::Preview::Text(_))
    ));
    let _ = ctx.run(Default::default(), |ctx| {
        app.archive_tab(ctx, Some(crate::Action::Tab(0)))
    });
    assert_eq!(app.archive_tabs.len(), 1);
    app.activate_archive(0);
    assert_eq!(app.archive.preview_path(), Some(&path));
    for label in [
        "example.zip",
        "Edit copy…",
        "remove.txt",
        "Remove from copy",
        "Save ZIP…",
        "Replace ZIP",
    ] {
        crate::picker::click(&ctx, |ctx| app.archive_ui(ctx), label);
    }
    wait(&mut app);
    assert!(!app.archive.open);
    let rows = catalog(&t.file(), &Progress::default()).unwrap().1;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "docs/hello.txt");
    let backup = fs::read_dir(&t.0)
        .unwrap()
        .flatten()
        .find(|f| {
            f.file_name()
                .to_string_lossy()
                .starts_with("MonkeyRoam-backup-")
        })
        .unwrap();
    assert_eq!(fs::read(backup.path()).unwrap(), original);
}
