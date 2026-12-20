// SPDX-License-Identifier: MPL-2.0
//! Parallelize the regular files of a single staged root. Publication, rollback,
//! retry and undo remain per-root operations in the caller.
use super::{checked, invalid, native_copy, pin_dir, source_file, Control, Entry};
use std::fs;
use std::io;
use std::path::{Component, Path, Prefix};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::OnceLock;
use std::thread;

// Called only by transfer workers. Avoid probing UNC roots, including the
// extended UNC paths returned by canonicalize. A mapped drive may instead
// retain its drive letter, so ask Windows about the root of that drive.
fn remote_with(path: &Path, mapped: impl FnOnce(u8) -> bool) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    match prefix.kind() {
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => mapped(letter),
        _ => false,
    }
}

pub(super) fn remote(path: &Path) -> bool {
    remote_with(path, |letter| {
        use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDriveTypeW};
        let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
        // DRIVE_REMOTE = 4. root is a NUL-terminated drive root, not a file.
        unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == 4 }
    })
}

fn budget(requested: u64, network: bool) -> u64 {
    if network {
        requested.min(2)
    } else {
        requested
    }
}

fn width(requested: u64, files: usize) -> usize {
    let n = if requested == 0 {
        2
    } else {
        requested.min(4) as usize
    };
    n.min(files)
}

// Workers draw indices from the existing scan. No unbounded channel, detached
// threads or per-file spawn. The calling transfer thread acts as one worker.
fn dispatch(
    count: usize,
    workers: u64,
    task: impl Fn(usize) -> io::Result<()> + Sync,
) -> io::Result<()> {
    let slots = width(workers, count);
    let next = AtomicUsize::new(0);
    let first = OnceLock::new();
    let worker = || {
        while first.get().is_none() {
            let index = next.fetch_add(1, Relaxed);
            if index >= count {
                break;
            }
            if let Err(e) = task(index) {
                let _ = first.set(e);
                break;
            }
        }
    };
    thread::scope(|scope| {
        for _ in 1..slots {
            if let Err(e) = thread::Builder::new()
                .name("orbit-file".into())
                .spawn_scoped(scope, worker)
            {
                let _ = first.set(e);
                break;
            }
        }
        worker();
    });
    // The scope joins every writer before the caller can remove staging files
    // or restore progress to the previous committed root.
    match first.into_inner() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

pub(super) fn copy_entries(
    entries: &[Entry],
    payload: &Path,
    c: &Control,
    stage: &super::Stage,
) -> io::Result<()> {
    let root = &entries
        .first()
        .ok_or_else(|| invalid("Empty transfer plan"))?
        .src;
    let copy_one = |item: &Entry| -> io::Result<()> {
        c.check()?;
        c.show(&item.src);
        let relative = item
            .src
            .strip_prefix(root)
            .map_err(|_| invalid("Entry outside transfer root"))?;
        let out = if relative.as_os_str().is_empty() {
            payload.to_owned()
        } else {
            payload.join(relative)
        };
        let parent = item
            .src
            .parent()
            .ok_or_else(|| invalid("Missing source parent"))?;
        let target = out
            .parent()
            .ok_or_else(|| invalid("Missing staging parent"))?;
        checked(parent)?;
        let _source_dir = pin_dir(parent)?;
        checked(target)?;
        let _target_dir = pin_dir(target)?;
        if item.directory {
            item.verify()?;
            fs::create_dir(&out)?;
            stage.record(&out, None)?;
        } else {
            let _guard = source_file(&item.src)?;
            item.verify()?;
            c.check()?;
            native_copy(&item.src, &out, item.size, c, stage)?;
            item.verify()?;
        }
        c.done.fetch_add(1, Relaxed);
        Ok(())
    };
    // scan() emits each directory before its descendants. Preserve that order
    // when building the skeleton and give each file exactly one worker.
    let mut files = Vec::new();
    for entry in entries {
        c.check()?;
        if entry.directory {
            copy_one(entry).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!("Preparing directory {}: {e}", entry.src.display()),
                )
            })?;
        } else {
            files.push(entry);
        }
    }
    let network = c.network.load(Relaxed);
    dispatch(
        files.len(),
        budget(c.workers.load(Relaxed), network),
        |index| {
            let entry = files[index];
            copy_one(entry)
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", entry.src.display())))
        },
    )?;
    c.check()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
    use std::time::{Duration, Instant};

    #[test]
    fn unc_and_mapped_drives_share_the_two_worker_cap() {
        for path in [
            r"\\server\share\dir",
            r"\\?\UNC\server\share\dir",
            r"Z:\out",
            r"\\?\Z:\out",
        ] {
            let network = remote_with(Path::new(path), |letter| letter == b'Z');
            assert!(network, "{path}");
            for requested in [0, 1, 2, 3, 4, u64::MAX] {
                let expected = if requested == 1 { 1 } else { 2 };
                assert_eq!(width(budget(requested, network), 32), expected);
            }
        }
        assert!(!remote_with(Path::new(r"C:\in"), |_| false));
        assert_eq!(width(budget(4, false), 32), 4);
    }

    #[test]
    fn worker_count_has_safe_defaults_and_caps() {
        for (requested, expected) in [
            (0, 2),
            (1, 1),
            (2, 2),
            (3, 3),
            (4, 4),
            (5, 4),
            (u64::MAX, 4),
        ] {
            assert_eq!(width(requested, 256), expected);
            assert_eq!(width(requested, 1), 1);
            assert_eq!(width(requested, 0), 0);
        }
    }
    #[test]
    fn workers_overlap_without_exceeding_limit_or_repeating_work() {
        for requested in [0, 1, 3, 4, 50] {
            let hits: Vec<_> = (0..128).map(|_| AtomicUsize::new(0)).collect();
            let cap = width(requested, hits.len());
            let active = AtomicUsize::new(0);
            let peak = AtomicUsize::new(0);
            let deadline = Instant::now() + Duration::from_secs(5);
            dispatch(hits.len(), requested, |i| {
                hits[i].fetch_add(1, SeqCst);
                let current = active.fetch_add(1, SeqCst) + 1;
                peak.fetch_max(current, SeqCst);
                while peak.load(SeqCst) < cap && Instant::now() < deadline {
                    thread::yield_now();
                }
                active.fetch_sub(1, SeqCst);
                Ok(())
            })
            .unwrap();
            assert_eq!(peak.load(SeqCst), cap);
            assert_eq!(active.load(SeqCst), 0);
            assert!(hits.iter().all(|n| n.load(SeqCst) == 1));
        }
    }
    #[test]
    fn first_worker_error_stops_queue_and_joins_writers() {
        let started = AtomicUsize::new(0);
        let finished = AtomicUsize::new(0);
        let result = dispatch(1000, 4, |i| {
            started.fetch_add(1, SeqCst);
            if i == 0 {
                return Err(invalid("test failure"));
            }
            thread::sleep(Duration::from_millis(10));
            finished.fetch_add(1, SeqCst);
            Ok(())
        });
        assert_eq!(result.unwrap_err().to_string(), "test failure");
        assert_eq!(started.load(SeqCst), finished.load(SeqCst) + 1);
        assert!(started.load(SeqCst) < 1000);
    }

    struct Root(std::path::PathBuf);
    impl Drop for Root {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn real_copies_preserve_content_and_aggregate_progress_at_all_limits() {
        use super::super::{run, Mode, Policy};
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "orbit-parallel-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SERIAL.fetch_add(1, Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let root = Root(path);
        let src = root.0.join("tree");
        fs::create_dir_all(src.join("inner")).unwrap();
        let mut total = 0;
        for i in 0..24 {
            let data = vec![i as u8; i * 8193];
            total += data.len() as u64;
            fs::write(src.join(format!("inner/{i}")), data).unwrap();
        }
        for workers in 0..=4 {
            let dest = root.0.join(format!("out-{workers}"));
            fs::create_dir(&dest).unwrap();
            let c = Control::default();
            c.workers.store(workers, Relaxed);
            let r = run(
                std::slice::from_ref(&src),
                &dest,
                Policy::Fail,
                Mode::Copy,
                &c,
            );
            assert!(r.errors.is_empty(), "{:?}", r.errors);
            assert_eq!(r.completed, 1);
            assert_eq!(c.bytes.load(Relaxed), total);
            assert_eq!(c.total_bytes.load(Relaxed), total);
            assert_eq!(c.done.load(Relaxed), 26);
            for i in 0..24 {
                assert_eq!(
                    fs::read(dest.join(format!("tree/inner/{i}"))).unwrap(),
                    vec![i as u8; i * 8193]
                );
            }
        }
    }
}
