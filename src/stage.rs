// SPDX-License-Identifier: MPL-2.0
//! Roll back only entries created by this staging transaction. Never trust a
//! name, extension, old journal, or directory scan as proof of ownership.
use super::{checked, invalid, pin_dir};
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicU64, Ordering::Relaxed},
    Mutex,
};
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Default)]
struct FileInfo {
    attributes: u32,
    created: [u32; 2],
    accessed: [u32; 2],
    written: [u32; 2],
    volume: u32,
    size: [u32; 2],
    links: u32,
    id: [u32; 2],
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandle(handle: *mut c_void, info: *mut FileInfo) -> i32;
    fn SetFileInformationByHandle(
        handle: *mut c_void,
        class: u32,
        data: *const c_void,
        size: u32,
    ) -> i32;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Identity(u32, [u32; 2]);
pub(super) fn identity(handle: *mut c_void) -> Option<Identity> {
    let mut info = FileInfo::default();
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 || info.id == [0; 2] {
        None
    } else {
        Some(Identity(info.volume, info.id))
    }
}

struct Owned {
    path: PathBuf,
    id: Identity,
    // A directory's timestamps change as children are created and removed.
    stamp: Option<([u32; 2], [u32; 2], [u32; 2])>,
}

impl Owned {
    fn observe(path: &Path, file: &File) -> io::Result<Self> {
        let mut info = FileInfo::default();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if info.attributes & 0x400 != 0 || info.id == [0; 2] {
            return Err(invalid("Cannot identify staging entry"));
        }
        Ok(Self {
            path: path.to_owned(),
            id: Identity(info.volume, info.id),
            stamp: (info.attributes & 0x10 == 0).then_some((info.created, info.written, info.size)),
        })
    }
    fn discard(&self) -> io::Result<()> {
        // Open the leaf without following reparse points. Deny writes and
        // renames while comparing identity and deleting through that same handle.
        checked(self.path.parent().unwrap())?;
        let handle = OpenOptions::new()
            .access_mode(0x10080)
            .share_mode(1)
            .custom_flags(0x02200000)
            .open(&self.path)?;
        let now = Self::observe(&self.path, &handle)?;
        if now.id != self.id || now.stamp != self.stamp {
            return Err(invalid("Staging entry changed; retained for inspection"));
        }
        let raw = handle.as_raw_handle();
        let flags = 0x11u32; // FileDispositionInfoEx: delete, ignore read-only on our copy
        let delete = 1u8;
        if unsafe { SetFileInformationByHandle(raw, 21, (&flags as *const u32).cast(), 4) } == 0
            && unsafe { SetFileInformationByHandle(raw, 4, (&delete as *const u8).cast(), 1) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

pub(super) struct Stage {
    pub path: PathBuf,
    pin: Option<File>,
    journal: Mutex<Vec<Owned>>,
}
impl Stage {
    pub fn new(dest: &Path) -> io::Result<Self> {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = dest.join(format!(
                ".orbit-{}-{}.partial",
                std::process::id(),
                SERIAL.fetch_add(1, Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => {
                    let pin = pin_dir(&path).map_err(|e| {
                        invalid(&format!("{e}. Inspect empty stage {}", path.display()))
                    })?;
                    return Ok(Self {
                        path,
                        pin: Some(pin),
                        journal: Mutex::new(Vec::new()),
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
    pub fn record(&self, path: &Path, expected: Option<Identity>) -> io::Result<()> {
        if !path.starts_with(&self.path)
            || path
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
        {
            return Err(invalid("Cannot record an entry outside the transaction"));
        }
        let handle = OpenOptions::new()
            .access_mode(0x80)
            .share_mode(1)
            .custom_flags(0x02200000)
            .open(path)?;
        let entry = Owned::observe(path, &handle)?;
        if expected.is_some_and(|id| id != entry.id) {
            return Err(invalid("Staging file replaced"));
        }
        self.journal
            .lock()
            .map_err(|_| invalid("Stage log unavailable"))?
            .push(entry);
        Ok(())
    }
    // SMB can reject a directory rename while a child handle is closing.
    // Retry only a known denial of this staged copy. Never replay a move,
    // a disconnect with unknown outcome, or a rename over a late arrival.
    pub(super) fn publish_copy(
        &self,
        payload: &Path,
        target: &Path,
        c: &super::Control,
        mut publish: impl FnMut() -> io::Result<()>,
    ) -> io::Result<()> {
        let mut delays = [25, 50, 100, 150].into_iter();
        loop {
            let error = match super::publication_result(publish(), target, c) {
                Ok(()) => return Ok(()),
                Err(e) => e,
            };
            if !matches!(error.raw_os_error(), Some(5 | 32 | 33))
                || !super::parallel::remote(target)
            {
                return Err(error);
            }
            let Some(delay) = delays.next() else {
                return Err(error);
            };
            c.check()?;
            std::thread::sleep(Duration::from_millis(delay));
            c.check()?;
            if !matches!(fs::symlink_metadata(target),Err(e) if e.kind()==io::ErrorKind::NotFound) {
                return Err(error);
            }
            // The skeleton is recorded before any child or file worker.
            let expected = self.journal.lock().ok().and_then(|entries| {
                entries
                    .first()
                    .filter(|e| e.path == payload && e.stamp.is_none())
                    .map(|e| e.id)
            });
            let Some(id) = expected else {
                return Err(error);
            };
            let Ok(handle) = pin_dir(payload) else {
                return Err(error);
            };
            if identity(handle.as_raw_handle()) != Some(id) {
                return Err(error);
            }
            drop(handle);
            c.check()?;
        }
    }
    pub fn finish(&mut self, committed: bool) -> io::Result<()> {
        let Some(pin) = self.pin.take() else {
            return Ok(());
        };
        let entries = self.journal.get_mut().unwrap_or_else(|p| p.into_inner());
        let deadline = Instant::now() + Duration::from_millis(300);
        if !committed {
            for entry in entries.iter().rev() {
                while let Err(e) = entry.discard() {
                    if !matches!(e.raw_os_error(), Some(32 | 33)) || Instant::now() >= deadline {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
        drop(pin);
        // remove_dir is non-recursive and refuses any foreign or locked entries.
        fs::remove_dir(&self.path)
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = self.finish(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stage() -> Stage {
        Stage::new(&std::env::temp_dir()).unwrap()
    }
    #[test]
    fn rollback_refuses_other_transaction_or_unrelated_paths() {
        let s = stage();
        let other = stage();
        let unrelated = other.path.join("payload");
        fs::write(&unrelated, b"unchanged").unwrap();
        assert!(s.record(&unrelated, None).is_err());
        drop(s);
        assert_eq!(fs::read(&unrelated).unwrap(), b"unchanged");
        fs::remove_file(unrelated).unwrap();
    }

    #[test]
    fn successful_publication_never_deletes_a_new_arrival() {
        let mut s = stage();
        let out = s.path.join("payload");
        fs::write(&out, b"old").unwrap();
        s.record(&out, None).unwrap();
        fs::rename(&out, s.path.join("published")).unwrap();
        fs::write(&out, b"new").unwrap();
        assert!(s.finish(true).is_err());
        assert_eq!(fs::read(&out).unwrap(), b"new");
        fs::remove_dir_all(&s.path).unwrap();
    }
    #[test]
    fn cleanup_preserves_unregistered_and_replaced_files() {
        let mut s = stage();
        let dir = s.path.join("payload");
        fs::create_dir(&dir).unwrap();
        s.record(&dir, None).unwrap();
        let ordinary = dir.join("ordinary");
        let swapped = dir.join("swapped");
        let late = dir.join("late");
        for p in [&ordinary, &swapped] {
            fs::write(p, "old").unwrap();
            s.record(p, None).unwrap();
        }
        fs::rename(&swapped, &late).unwrap();
        fs::write(&swapped, "new").unwrap();
        assert!(s.finish(false).is_err());
        assert!(!ordinary.exists());
        assert_eq!(fs::read(&late).unwrap(), b"old");
        assert_eq!(fs::read(&swapped).unwrap(), b"new");
        fs::remove_dir_all(&s.path).unwrap();
    }
    #[test]
    fn cleanup_does_not_remove_modified_contents() {
        let mut s = stage();
        let out = s.path.join("payload");
        fs::write(&out, "x").unwrap();
        s.record(&out, None).unwrap();
        fs::write(&out, "new bytes").unwrap();
        assert!(s.finish(false).is_err());
        assert_eq!(fs::read(&out).unwrap(), b"new bytes");
        fs::remove_dir_all(&s.path).unwrap();
    }
    #[test]
    fn cleanup_retries_temporary_lock() {
        let mut s = stage();
        let out = s.path.join("payload");
        fs::write(&out, "x").unwrap();
        s.record(&out, None).unwrap();
        let guard = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&out)
            .unwrap();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(70));
            drop(guard);
        });
        s.finish(false).unwrap();
        worker.join().unwrap();
        assert!(!s.path.exists());
    }
    #[test]
    fn cleanup_retains_persistent_lock() {
        let mut s = stage();
        let out = s.path.join("payload");
        fs::write(&out, "x").unwrap();
        s.record(&out, None).unwrap();
        let guard = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&out)
            .unwrap();
        assert!(s.finish(false).is_err());
        drop(guard);
        assert_eq!(fs::read(&out).unwrap(), b"x");
        fs::remove_dir_all(&s.path).unwrap();
    }
}
