// SPDX-License-Identifier: MPL-2.0
//! Native transfer integration tests. Every path, including junction targets,
//! lives inside a fresh, exclusively-created fixture.
use crate::transfer::*;
use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::thread;
use std::time::{Duration, Instant};

static SERIAL: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "OrbitTransfer-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SERIAL.fetch_add(1, SeqCst)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn dir(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(&path).unwrap();
        path
    }
    fn file(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, data).unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.0) {
            eprintln!("Transfer fixture cleanup failed: {e}");
        }
    }
}
fn empty(dir: &Path) {
    assert!(
        fs::read_dir(dir).unwrap().next().is_none(),
        "unexpected partial output"
    );
}
fn success(report: &Report, n: usize) {
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(!report.cancelled);
    assert_eq!(report.completed, n);
    assert!(report.retry.is_empty());
}
fn failed(report: &Report) {
    assert!(!report.errors.is_empty(), "expected transfer rejection");
    assert_eq!(report.completed, 0);
}

#[test]
fn tree_copy_preserves_empty_folders_unicode_and_exact_bytes() {
    let f = Fixture::new();
    let dest = f.dir("out");
    let src = f.dir("東京 🌒");
    f.dir("東京 🌒/nested/empty");
    let data: Vec<u8> = (0..1_048_581).map(|i| (i % 251) as u8).collect();
    let source = f.file("東京 🌒/nested/mañana.bin", &data);
    f.file("東京 🌒/zero", &[]);
    let ctrl = Control::default();
    let report = run(&[src], &dest, Policy::Fail, Mode::Copy, &ctrl);
    success(&report, 1);
    assert_eq!(fs::read(source).unwrap(), data);
    assert_eq!(
        fs::read(dest.join("東京 🌒/nested/mañana.bin")).unwrap(),
        data
    );
    assert!(dest.join("東京 🌒/nested/empty").is_dir());
    assert_eq!(fs::metadata(dest.join("東京 🌒/zero")).unwrap().len(), 0);
    assert_eq!(ctrl.bytes.load(SeqCst), data.len() as u64);
    assert_eq!(ctrl.total_bytes.load(SeqCst), data.len() as u64);
    assert_eq!(ctrl.done.load(SeqCst), ctrl.total.load(SeqCst));
}

#[test]
fn move_tree_removes_only_the_selected_root() {
    let f = Fixture::new();
    let dest = f.dir("out");
    let src = f.dir("move-me");
    f.file("move-me/a/b.txt", b"moved");
    let keep = f.file("sibling.txt", b"retained");
    success(
        &run(
            std::slice::from_ref(&src),
            &dest,
            Policy::Fail,
            Mode::Move,
            &Control::default(),
        ),
        1,
    );
    assert!(!src.exists());
    assert_eq!(fs::read(dest.join("move-me/a/b.txt")).unwrap(), b"moved");
    assert_eq!(fs::read(keep).unwrap(), b"retained");
}

#[test]
fn collision_in_second_root_prevents_earlier_move() {
    let f = Fixture::new();
    let a = f.file("input/ok", b"a");
    let b = f.file("input/conflict", b"b");
    let dest = f.dir("dest");
    let old = f.file("dest/CONFLICT", b"old");
    let sources = [a, b];
    failed(&run(
        &sources,
        &dest,
        Policy::Fail,
        Mode::Move,
        &Control::default(),
    ));
    assert!(sources.iter().all(|p| p.exists()));
    assert!(!dest.join("ok").exists());
    assert_eq!(fs::read(old).unwrap(), b"old");
}

#[test]
fn case_insensitive_duplicates_do_not_partially_copy() {
    let f = Fixture::new();
    let sources = [f.file("a/Test.txt", b"a"), f.file("b/TEST.TXT", b"b")];
    let dest = f.dir("out");
    failed(&run(
        &sources,
        &dest,
        Policy::Fail,
        Mode::Copy,
        &Control::default(),
    ));
    empty(&dest);
}

#[test]
fn keep_both_reserves_existing_and_planned_names() {
    let f = Fixture::new();
    let dest = f.dir("dest");
    f.file("dest/log.tar.gz", b"original");
    f.file("dest/log.tar (2).gz", b"existing");
    let sources = [
        f.file("A/log.tar.gz", b"one"),
        f.file("B/log.tar.gz", b"two"),
    ];
    success(
        &run(
            &sources,
            &dest,
            Policy::KeepBoth,
            Mode::Copy,
            &Control::default(),
        ),
        2,
    );
    for (name, data) in [
        ("log.tar.gz", "original"),
        ("log.tar (2).gz", "existing"),
        ("log.tar (3).gz", "one"),
        ("log.tar (4).gz", "two"),
    ] {
        assert_eq!(fs::read_to_string(dest.join(name)).unwrap(), data);
    }
}

#[test]
fn skipped_move_keeps_both_versions_and_moves_noncolliding_root() {
    let f = Fixture::new();
    let dest = f.dir("dest");
    let original = f.file("dest/folder/old", b"old");
    let skipped = f.file("src/folder/new", b"new");
    let moved = f.file("src/file", b"ok");
    let r = run(
        &[f.dir("src/folder"), moved.clone()],
        &dest,
        Policy::Skip,
        Mode::Move,
        &Control::default(),
    );
    assert_eq!(r.skipped, 1);
    assert_eq!(r.completed, 1);
    assert!(r.errors.is_empty());
    assert_eq!(fs::read(skipped).unwrap(), b"new");
    assert_eq!(fs::read(original).unwrap(), b"old");
    assert!(!dest.join("folder/new").exists());
    assert!(!moved.exists());
    assert_eq!(fs::read(dest.join("file")).unwrap(), b"ok");
}

#[test]
fn missing_source_does_not_start_batch() {
    let f = Fixture::new();
    let dest = f.dir("dest");
    let sources = [f.file("ok", b"first"), f.0.join("missing")];
    failed(&run(
        &sources,
        &dest,
        Policy::Fail,
        Mode::Move,
        &Control::default(),
    ));
    assert!(sources[0].is_file());
    empty(&dest);
}

#[test]
fn locked_descendant_preserves_move_source_and_allows_retry() {
    let f = Fixture::new();
    let dest = f.dir("dest");
    let src = f.dir("tree");
    let one = f.file("tree/first", b"one");
    let two = f.file("tree/sub/locked", b"two");
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&two)
        .unwrap();
    let r = run(
        std::slice::from_ref(&src),
        &dest,
        Policy::Fail,
        Mode::Move,
        &Control::default(),
    );
    failed(&r);
    drop(lock);
    assert_eq!(fs::read(one).unwrap(), b"one");
    assert_eq!(fs::read(two).unwrap(), b"two");
    empty(&dest);
    assert_eq!(r.retry, vec![src]);
    success(
        &run(
            &r.retry,
            &dest,
            Policy::Fail,
            Mode::Move,
            &Control::default(),
        ),
        1,
    );
    assert_eq!(fs::read(dest.join("tree/sub/locked")).unwrap(), b"two");
}

#[test]
fn nested_destination_rejected_even_through_parent_traversal() {
    let f = Fixture::new();
    let src = f.dir("tree");
    let sub = f.dir("tree/sub");
    let file = f.file("tree/original", b"safe");
    let alias = f.dir("sibling").join("../tree/sub");
    for dest in [&sub, &alias, &src] {
        failed(&run(
            std::slice::from_ref(&src),
            dest,
            Policy::KeepBoth,
            Mode::Move,
            &Control::default(),
        ));
        empty(&sub);
        assert_eq!(fs::read(&file).unwrap(), b"safe");
    }
}

// NTFS mount points (directory junctions) require neither Developer Mode nor
// elevated symlink rights. Failure to create a real junction fails the test.
pub(crate) fn create_junction(link: &Path, target: &Path) {
    use std::ffi::c_void;
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeviceIoControl(
            handle: *mut c_void,
            code: u32,
            input: *const u8,
            size: u32,
            output: *mut u8,
            capacity: u32,
            returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
    }
    const FSCTL_SET_REPARSE_POINT: u32 = 0x900a4;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x02000000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x00200000;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xa0000003;

    let print: Vec<u16> = target.as_os_str().encode_wide().collect();
    let substitute: Vec<u16> = r"\??\"
        .encode_utf16()
        .chain(print.iter().copied())
        .collect();
    // REPARSE_DATA_BUFFER with two NUL-terminated UTF-16 paths. Lengths
    // and offsets are bytes, excluding each path's terminating NUL.
    let sub_len = u16::try_from(substitute.len() * 2).unwrap();
    let print_len = u16::try_from(print.len() * 2).unwrap();
    let mut buffer = IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes().to_vec();
    for word in [
        12 + sub_len + print_len,
        0,
        0,
        sub_len,
        sub_len + 2,
        print_len,
    ]
    .into_iter()
    .chain(substitute)
    .chain([0])
    .chain(print)
    .chain([0])
    {
        buffer.extend_from_slice(&word.to_le_bytes());
    }
    fs::create_dir(link).unwrap();
    let handle = OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(link)
        .unwrap();
    let mut returned = 0;
    // SAFETY: the live directory handle and input buffer outlast this
    // synchronous call. The control takes no output buffer.
    let ok = unsafe {
        DeviceIoControl(
            handle.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            buffer.as_ptr(),
            buffer.len() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
}

#[test]
fn junction_in_source_and_destination_is_rejected() {
    let f = Fixture::new();
    let src = f.dir("tree");
    let other = f.dir("private");
    let sentinel = f.file("private/original", b"stay");
    let link = src.join("junction");
    let dest = f.dir("dest");
    create_junction(&link, &other);
    assert_eq!(fs::read(link.join("original")).unwrap(), b"stay");
    failed(&run(
        &[src],
        &dest,
        Policy::Fail,
        Mode::Copy,
        &Control::default(),
    ));
    empty(&dest);
    let incoming = f.file("incoming", b"test");
    failed(&run(
        &[incoming],
        &link,
        Policy::Fail,
        Mode::Copy,
        &Control::default(),
    ));
    assert!(!other.join("incoming").exists());
    assert_eq!(fs::read(sentinel).unwrap(), b"stay");
}

#[test]
fn large_directory_has_exact_file_count_and_progress() {
    let f = Fixture::new();
    let src = f.dir("many");
    let dest = f.dir("dest");
    for n in 0..512u32 {
        fs::write(src.join(n.to_string()), n.to_le_bytes()).unwrap();
    }
    let ctrl = Control::default();
    success(&run(&[src], &dest, Policy::Fail, Mode::Copy, &ctrl), 1);
    let copied = dest.join("many");
    assert_eq!(fs::read_dir(&copied).unwrap().count(), 512);
    for n in 0..512u32 {
        assert_eq!(
            fs::read(copied.join(n.to_string())).unwrap(),
            n.to_le_bytes()
        );
    }
    assert_eq!(ctrl.bytes.load(SeqCst), 2048);
    assert_eq!(ctrl.done.load(SeqCst), ctrl.total.load(SeqCst));
}

#[test]
fn cancellation_during_copy_discards_stage_and_keeps_source() {
    let f = Fixture::new();
    let src = f.dir("album");
    let dest = f.dir("dest");
    let data = vec![0x42u8; 128 * 1024];
    // Multiple native file boundaries avoid relying on one CopyFileEx chunk size.
    for n in 0..128 {
        fs::write(src.join(n.to_string()), &data).unwrap();
    }
    let ctrl = Control::default();
    let (observed, r) = thread::scope(|s| {
        let worker = s.spawn(|| {
            run(
                std::slice::from_ref(&src),
                &dest,
                Policy::Fail,
                Mode::Copy,
                &ctrl,
            )
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        while ctrl.bytes.load(SeqCst) == 0 && !worker.is_finished() && Instant::now() < deadline {
            thread::yield_now();
        }
        let copied = ctrl.bytes.load(SeqCst);
        ctrl.cancelled.store(true, SeqCst);
        (copied, worker.join().unwrap())
    });
    assert!(
        observed > 0 && observed < ctrl.total_bytes.load(SeqCst),
        "cancel must occur after progress"
    );
    assert!(r.cancelled);
    assert_eq!(r.completed, 0);
    empty(&dest);
    for n in 0..128 {
        assert_eq!(fs::read(src.join(n.to_string())).unwrap(), data);
    }
}

#[test]
fn paused_job_resumes_and_preserves_bytes() {
    let f = Fixture::new();
    let src = f.file("a", b"resume");
    let dest = f.dir("dest");
    let ctrl = Control::default();
    ctrl.paused.store(true, SeqCst);
    let (held, r) = thread::scope(|s| {
        let worker = s.spawn(|| run(&[src], &dest, Policy::Fail, Mode::Copy, &ctrl));
        thread::sleep(Duration::from_millis(150));
        let paused =
            !worker.is_finished() && ctrl.bytes.load(SeqCst) == 0 && !dest.join("a").exists();
        ctrl.paused.store(false, SeqCst);
        (paused, worker.join().unwrap())
    });
    assert!(held);
    success(&r, 1);
    assert_eq!(fs::read(dest.join("a")).unwrap(), b"resume");
}

#[test]
fn cancel_while_paused_is_observed_before_resume() {
    let f = Fixture::new();
    let src = f.file("original", b"safe");
    let dest = f.dir("dest");
    let ctrl = Control::default();
    ctrl.paused.store(true, SeqCst);
    let (stopped, r) = thread::scope(|s| {
        let worker = s.spawn(|| {
            run(
                std::slice::from_ref(&src),
                &dest,
                Policy::Fail,
                Mode::Move,
                &ctrl,
            )
        });
        thread::sleep(Duration::from_millis(75));
        ctrl.cancelled.store(true, SeqCst);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !worker.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let stopped = worker.is_finished();
        ctrl.paused.store(false, SeqCst);
        (stopped, worker.join().unwrap())
    });
    assert!(stopped && r.cancelled);
    empty(&dest);
    assert_eq!(fs::read(src).unwrap(), b"safe");
}

#[test]
fn quota_checks_entire_batch_before_writing() {
    let f = Fixture::new();
    let dest = f.dir("out");
    let inputs = [f.file("a", b"123"), f.file("b", b"456")];
    let mut c = Control {
        available_override: Some(5),
        ..Default::default()
    };
    let r = run(&inputs, &dest, Policy::Fail, Mode::Copy, &c);
    failed(&r);
    assert!(r.errors[0].contains("Not enough space"));
    assert_eq!(r.retry, inputs);
    assert_eq!(c.scanned.load(SeqCst), 2);
    empty(&dest);
    c.available_override = Some(6);
    success(&run(&r.retry, &dest, Policy::Fail, Mode::Copy, &c), 2);
}
#[test]
fn skipped_roots_and_same_volume_renames_do_not_consume_quota() {
    let f = Fixture::new();
    let dest = f.dir("out");
    f.file("out/a", b"keep");
    let mut c = Control {
        available_override: Some(1),
        ..Default::default()
    };
    let inputs = [f.file("a", b"123"), f.file("b", b"4")];
    let r = run(&inputs, &dest, Policy::Skip, Mode::Copy, &c);
    success(&r, 1);
    assert_eq!(r.skipped, 1);
    c.available_override = Some(0);
    success(
        &run(
            &[f.file("move", b"abc")],
            &dest,
            Policy::Fail,
            Mode::Move,
            &c,
        ),
        1,
    );
    assert_eq!(fs::read(dest.join("a")).unwrap(), b"keep");
}
#[test]
fn capacity_handles_unknown_quota_and_overflow() {
    let f = Fixture::new();
    assert!(available(&f.0).is_some());
    require_space(&f.0, 12, None).unwrap();
    assert!(checked_bytes([u64::MAX, 1].into_iter()).is_err());
}
#[test]
fn deep_paths_copy_and_rename_without_replacement() {
    let f = Fixture::new();
    let dest = f.dir(&"deep-name/".repeat(32));
    let src = f.file("data", b"abc");
    success(
        &run(&[src], &dest, Policy::Fail, Mode::Copy, &Control::default()),
        1,
    );
    let path = dest.join("renamed");
    rename_file(&dest.join("data"), &path).unwrap();
    assert_eq!(fs::read(path).unwrap(), b"abc");
    let unc = format!(r"\\server\share\{}file", r"sub\".repeat(70));
    let units = file_path(Path::new(&unc));
    assert_eq!(
        String::from_utf16(&units[..units.len() - 1]).unwrap(),
        format!(r"\\?\UNC\{}", &unc[2..])
    );
}

#[test]
fn deep_source_and_destination_copy_tree_including_streams() {
    let f = Fixture::new();
    let src = f.dir(&format!("{}source", "deep-source/".repeat(26)));
    let dest = f.dir(&"deep-dest/".repeat(32));
    let file = src.join("unicode-Ø.txt");
    fs::write(&file, b"payload").unwrap();
    let ads = src.join("unicode-Ø.txt:extra");
    let streams = fs::write(&ads, b"stream").is_ok();
    success(
        &run(
            std::slice::from_ref(&src),
            &dest,
            Policy::Fail,
            Mode::Copy,
            &Control::default(),
        ),
        1,
    );
    assert_eq!(
        fs::read(dest.join("source/unicode-Ø.txt")).unwrap(),
        b"payload"
    );
    if streams {
        assert_eq!(
            fs::read(dest.join("source/unicode-Ø.txt:extra")).unwrap(),
            b"stream"
        );
    }
    assert_eq!(fs::read(file).unwrap(), b"payload");
}
