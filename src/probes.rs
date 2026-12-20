// SPDX-License-Identifier: MPL-2.0
//! A UI deadline does not guarantee that the Windows redirector has stopped.
//! Keep even expired workers charged against the global limit until they exit.
//! Never join, enumerate folders, resolve hosts or request credentials on the UI.
use eframe::egui::Context;
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    os::windows::{ffi::OsStrExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDiskFreeSpaceExW};

const LIMIT: usize = 4;
const DEADLINE: Duration = Duration::from_secs(6);
const INTERVAL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    Waiting,
    Checking,
    Connected(Option<(u64, u64)>),
    Offline,
    Denied,
    TimedOut,
}
impl State {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Waiting => "Waiting",
            Self::Checking => "Checking…",
            Self::Connected(_) => "Connected",
            Self::Offline => "Offline",
            Self::Denied => "Access denied",
            Self::TimedOut => "Timed out",
        }
    }
    pub(super) fn capacity(&self) -> Option<(u64, u64)> {
        if let Self::Connected(cap) = self {
            *cap
        } else {
            None
        }
    }
    pub(super) fn online(&self) -> bool {
        matches!(self, Self::Connected(_))
    }
    pub(super) fn retryable(&self) -> bool {
        !matches!(self, Self::Checking)
    }
}
fn key(path: &Path) -> String {
    path.as_os_str()
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_uppercase()
}
fn allowed(path: &Path) -> bool {
    let p = path.as_os_str().as_encoded_bytes();
    (p.len() == 3 && p[0].is_ascii_alphabetic() && p[1] == b':' && matches!(p[2], b'\\' | b'/'))
        || crate::network::valid_unc(path)
}
fn unavailable(e: io::Error) -> State {
    match e.raw_os_error() {
        Some(5 | 65 | 86 | 1219 | 1326 | 1330 | 1909) => State::Denied,
        Some(121 | 1460) => State::TimedOut,
        _ if e.kind() == io::ErrorKind::PermissionDenied => State::Denied,
        _ => State::Offline,
    }
}
pub(super) fn probe(path: &Path) -> State {
    // Test directory enumeration (including empty shares), not just an
    // attribute lookup on the UNC root, which Windows may satisfy from cache.
    if let Err(e) =
        fs::read_dir(path).and_then(|mut entries| entries.next().transpose().map(|_| ()))
    {
        return unavailable(e);
    }
    // A readable share may withhold quota information. Use available-to-user
    // and total-to-user from the same API call, not raw server disk free space.
    let mut name: Vec<u16> = path.as_os_str().encode_wide().collect();
    if name.last() != Some(&92) {
        name.push(92);
    }
    name.push(0);
    let (mut free, mut total) = (0, 0);
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(name.as_ptr()),
            Some(&mut free),
            Some(&mut total),
            None,
        )
    }
    .is_ok();
    State::Connected((ok && total != 0 && free <= total).then_some((free, total)))
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CancelSynchronousIo(thread: *mut std::ffi::c_void) -> i32;
}
struct Flight {
    start: Instant,
    worker: JoinHandle<()>,
    result: Receiver<(Instant, State)>,
    expired: bool,
    detached: bool,
}
impl Flight {
    fn cancel(&mut self) {
        if !self.expired {
            self.expired = true;
            // SAFETY: this live handle belongs to a dedicated single-probe
            // thread. Cancellation may fail or arrive between native calls.
            unsafe {
                CancelSynchronousIo(self.worker.as_raw_handle());
            }
        }
    }
}
impl Drop for Flight {
    fn drop(&mut self) {
        if !self.worker.is_finished() {
            self.cancel()
        }
    }
}
struct Record {
    state: State,
    next: Instant,
    requested: bool,
}
#[derive(Default)]
pub(super) struct Probes {
    records: HashMap<String, Record>,
    workers: HashMap<String, Flight>,
}
impl Probes {
    #[cfg(feature = "capture")]
    pub(super) fn sample(&mut self) {
        for (path, state) in [
            (
                r"\\atlas.invalid\Design",
                State::Connected(Some((420 << 30, 1024 << 30))),
            ),
            (r"\\vault.invalid\Projects", State::Offline),
            (r"\\atlas.invalid\Media\Photos", State::Checking),
            (r"Z:\", State::Connected(Some((97 << 30, 512 << 30)))),
        ] {
            self.records.insert(
                key(Path::new(path)),
                Record {
                    state,
                    next: Instant::now(),
                    requested: false,
                },
            );
        }
    }
    pub(super) fn state(&self, path: &Path) -> &State {
        self.records
            .get(&key(path))
            .map(|r| &r.state)
            .unwrap_or(&State::Waiting)
    }
    pub(super) fn retry(&mut self, path: &Path) {
        if let Some(record) = self.records.get_mut(&key(path)) {
            if record.state.retryable() {
                record.requested = true;
                record.state = State::Waiting;
            }
        }
    }
    pub(super) fn tick(&mut self, ctx: &Context, paths: Vec<PathBuf>) {
        self.schedule(ctx, paths, Instant::now(), probe);
    }
    fn schedule(
        &mut self,
        ctx: &Context,
        paths: Vec<PathBuf>,
        now: Instant,
        inspect: fn(&Path) -> State,
    ) {
        if paths.is_empty() && self.workers.is_empty() && self.records.is_empty() {
            return;
        }
        let mut keys = HashSet::new();
        let paths: Vec<_> = paths
            .into_iter()
            .filter(|p| allowed(p))
            .filter_map(|path| {
                let k = key(&path);
                if !keys.insert(k.clone()) {
                    return None;
                }
                self.records.entry(k.clone()).or_insert(Record {
                    state: State::Waiting,
                    next: now,
                    requested: false,
                });
                Some((k, path))
            })
            .collect();
        self.records.retain(|k, _| keys.contains(k));
        self.workers.retain(|k, w| {
            if !keys.contains(k) {
                w.detached = true;
                w.cancel();
            }
            if !w.worker.is_finished() {
                if !w.expired && now.duration_since(w.start) >= DEADLINE {
                    w.cancel();
                    if let Some(r) = self.records.get_mut(k) {
                        r.state = State::TimedOut;
                        r.next = now + INTERVAL;
                    }
                }
                return true;
            }
            if !w.detached && !w.expired {
                if let Some(r) = self.records.get_mut(k) {
                    r.state = match w.result.try_recv() {
                        Ok((end, status)) if end.saturating_duration_since(w.start) < DEADLINE => {
                            status
                        }
                        Ok(_) => State::TimedOut,
                        Err(TryRecvError::Disconnected | TryRecvError::Empty) => State::Offline,
                    };
                    r.next = now + INTERVAL;
                }
            }
            false
        });
        let mut due: Vec<_> = paths
            .into_iter()
            .filter(|(k, _)| {
                let r = &self.records[k];
                !self.workers.contains_key(k) && (r.requested || r.next <= now)
            })
            .collect();
        due.sort_by_key(|(k, _)| {
            let r = &self.records[k];
            (!r.requested, r.next)
        });
        for (k, path) in due
            .into_iter()
            .take(LIMIT.saturating_sub(self.workers.len()))
        {
            let r = self.records.get_mut(&k).unwrap();
            let (tx, result) = mpsc::sync_channel(1);
            let repaint = ctx.clone();
            r.requested = false;
            match thread::Builder::new()
                .name("orbit-smb-status".into())
                .spawn(move || {
                    let status = inspect(&path);
                    let _ = tx.send((Instant::now(), status));
                    repaint.request_repaint();
                }) {
                Ok(worker) => {
                    r.state = State::Checking;
                    self.workers.insert(
                        k,
                        Flight {
                            start: now,
                            worker,
                            result,
                            expired: false,
                            detached: false,
                        },
                    );
                }
                Err(_) => {
                    r.state = State::Offline;
                    r.next = now + INTERVAL;
                }
            }
        }
        // Dispatch at most four simultaneous calls even if users repeatedly
        // remove, re-add and retry a path while the original request is stuck.
        if !self.workers.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(250));
        } else if let Some(next) = self.records.values().map(|r| r.next).min() {
            ctx.request_repaint_after(next.saturating_duration_since(now));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    const SHARE: &str = r"\\offline.invalid\Music";
    fn settle(p: &mut Probes, ctx: &Context, now: Instant, inspect: fn(&Path) -> State) {
        let limit = Instant::now() + Duration::from_secs(5);
        loop {
            p.schedule(ctx, vec![SHARE.into()], now, inspect);
            if p.workers.is_empty() {
                return;
            }
            assert!(Instant::now() < limit, "mock probe did not finish");
            thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn offline_then_retry_recovers_and_disconnect_clears_capacity() {
        let ctx = Context::default();
        let mut p = Probes::default();
        let now = Instant::now();
        let path = Path::new(SHARE);
        settle(&mut p, &ctx, now, |_| State::Offline);
        assert_eq!(p.state(path), &State::Offline);
        p.retry(Path::new(r"\\OFFLINE.INVALID\music\"));
        settle(&mut p, &ctx, now, |_| State::Connected(Some((40, 90))));
        assert!(p.state(path).online());
        assert_eq!(p.state(path).capacity(), Some((40, 90)));
        settle(&mut p, &ctx, now + INTERVAL, |_| State::Denied);
        assert_eq!(p.state(path), &State::Denied);
        assert_eq!(p.state(path).capacity(), None);
        assert!(!p.state(path).online());
    }
    #[test]
    fn deadlines_keep_charged_slots_and_reject_late_results() {
        static RELEASE: AtomicBool = AtomicBool::new(false);
        static ENTERED: AtomicUsize = AtomicUsize::new(0);
        fn stalled(_: &Path) -> State {
            ENTERED.fetch_add(1, SeqCst);
            let deadline = Instant::now() + Duration::from_secs(5);
            while !RELEASE.load(SeqCst) && Instant::now() < deadline {
                thread::yield_now();
            }
            State::Connected(Some((1, 2)))
        }
        let ctx = Context::default();
        let mut p = Probes::default();
        let now = Instant::now();
        let names: Vec<PathBuf> = (0..12)
            .map(|i| PathBuf::from(format!(r"\\offline.invalid\share{i}")))
            .collect();
        p.schedule(&ctx, names.clone(), now, stalled);
        assert_eq!(p.workers.len(), LIMIT);
        let deadline = Instant::now() + Duration::from_secs(3);
        while ENTERED.load(SeqCst) < LIMIT && Instant::now() < deadline {
            thread::yield_now();
        }
        assert_eq!(ENTERED.load(SeqCst), LIMIT);
        let later = now + DEADLINE;
        p.schedule(&ctx, names.clone(), later, stalled);
        assert_eq!(p.state(&names[0]), &State::TimedOut);
        p.retry(&names[0]);
        for _ in 0..10 {
            p.schedule(&ctx, names.clone(), later, stalled);
        }
        assert_eq!(p.workers.len(), LIMIT);
        assert_eq!(ENTERED.load(SeqCst), LIMIT);
        RELEASE.store(true, SeqCst);
        let limit = Instant::now() + Duration::from_secs(5);
        loop {
            p.schedule(&ctx, names.clone(), later, |_| State::Connected(None));
            if p.workers.is_empty() {
                break;
            }
            assert!(Instant::now() < limit);
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(p.state(&names[0]), &State::Connected(None));
        assert_eq!(p.state(&names[1]), &State::TimedOut);
        assert_eq!(p.state(&names[11]), &State::Connected(None));
    }
    #[test]
    fn deduplicates_and_forgets_removed_paths() {
        let ctx = Context::default();
        let now = Instant::now();
        let mut p = Probes::default();
        p.schedule(
            &ctx,
            vec![
                SHARE.into(),
                SHARE.into(),
                "relative".into(),
                r"C:\local\directory".into(),
            ],
            now,
            |_| State::Connected(None),
        );
        assert_eq!(p.workers.len(), 1);
        p.schedule(&ctx, vec![], now, |_| unreachable!());
        assert!(p.records.is_empty());
        assert_eq!(p.state(Path::new(SHARE)), &State::Waiting);
        assert!(allowed(Path::new(r"Z:\")));
    }
    #[test]
    fn local_native_capacity_and_missing_directory() {
        let temp = std::env::temp_dir();
        let state = probe(&temp);
        assert!(state.online());
        let (free, total) = state.capacity().unwrap();
        assert!(total >= free && total > 0);
        let missing = temp.join(format!(
            "OrbitMissingProbe-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        assert_eq!(probe(&missing), State::Offline);
        assert_eq!(unavailable(io::Error::from_raw_os_error(5)), State::Denied);
        assert_eq!(
            unavailable(io::Error::from_raw_os_error(121)),
            State::TimedOut
        );
    }
}
