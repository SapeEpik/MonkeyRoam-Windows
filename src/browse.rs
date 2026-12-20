// SPDX-License-Identifier: MPL-2.0
//! Network directory requests have their own budget, independent of local panes,
//! background capacity probes and file transfers.
use super::*;
use std::path::{Component, Prefix};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const LIMIT: usize = 4;
const TIMEOUT: Duration = Duration::from_secs(15);
pub(super) struct Request {
    pub id: u64,
    pub path: PathBuf,
    pub nav: Nav,
    start: Instant,
    pub automatic: bool,
}
impl Request {
    pub fn new(id: u64, path: PathBuf, nav: Nav, automatic: bool) -> Self {
        Self {
            id,
            path,
            nav,
            start: Instant::now(),
            automatic,
        }
    }
}
pub(super) struct Slot(Arc<AtomicUsize>);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
#[derive(Default)]
pub(super) struct Listings(Arc<AtomicUsize>);
impl Listings {
    pub(super) fn reserve(&self) -> Option<Slot> {
        self.0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < LIMIT).then_some(n + 1)
            })
            .ok()
            .map(|_| Slot(self.0.clone()))
    }
}
pub(super) fn remote(path: &Path, drives: &[shell::Drive]) -> bool {
    match path.components().next(){
        Some(Component::Prefix(p))=>match p.kind(){
            Prefix::UNC(..)|Prefix::VerbatimUNC(..)=>true,
            Prefix::Disk(letter)|Prefix::VerbatimDisk(letter)=>drives.iter().find(|(root,..)|matches!(root.components().next(),Some(Component::Prefix(q)) if q.kind()==Prefix::Disk(letter))).is_none_or(|(_,net,..)|*net),
            _=>false,
        },
        _=>false,
    }
}
impl App {
    pub(super) fn network_tick(&mut self, ctx: &Context) {
        let paths = self
            .network
            .locations()
            .map(|(_, p)| p.to_owned())
            .chain(
                self.drives
                    .iter()
                    .filter(|(_, net, ..)| *net)
                    .map(|(p, ..)| p.clone()),
            )
            .collect();
        self.probes.tick(ctx, paths);
        let mut expired = Vec::new();
        for (i, t) in self.tabs.iter().enumerate() {
            if let Some(req) = &t.request {
                if req.start.elapsed() >= TIMEOUT {
                    expired.push(i);
                } else {
                    ctx.request_repaint_after(Duration::from_millis(250));
                }
            }
        }
        for i in expired {
            self.cancel_listing(i, true);
        }
        if self.network_scan.elapsed() < Duration::from_secs(12)
            || self.busy
            || self.transferring()
            || self.drag.is_some()
            || self.dialog.is_some()
            || self.drive_menu.open
            || self.network.open
            || self.batch.open
            || self.details.is_some()
            || self.context.is_some()
            || self.shelf.active()
            || self.search.open
            || self.workspaces.open
            || self.favorites.visible
            || self.compare.open
            || self.commands.open
        {
            return;
        }
        self.network_scan = Instant::now();
        for i in self.panes.clone() {
            let t = &self.tabs[i];
            if t.request.is_none()
                && t.pending.is_none()
                && !t.unavailable
                && t.retry.is_none()
                && remote(&t.at, &self.drives)
            {
                let path = t.at.clone();
                self.serial += 1;
                self.start_remote(i, path, Nav::Refresh, true, ctx);
            }
        }
    }
    pub(super) fn start_remote(
        &mut self,
        i: usize,
        path: PathBuf,
        nav: Nav,
        automatic: bool,
        ctx: &Context,
    ) {
        let id = self.serial;
        let t = &mut self.tabs[i];
        let hidden = t.desktop_hidden;
        let sort = if nav != Nav::Refresh && self.personal.remember {
            self.folder_views.sorting(&path)
        } else {
            (t.sort, t.reverse)
        };
        let Some(slot) = self.listings.reserve() else {
            if !automatic {
                t.pending = None;
                t.address = address(&t.at);
                if matches!(nav, Nav::Initial | Nav::Refresh) {
                    t.mark_unavailable();
                }
                t.retry = Some((path, nav));
                self.sync_failed(id);
                self.notice =
                    "Network requests are busy. Retry when Windows releases a connection.".into();
            }
            return;
        };
        t.request = Some(Request::new(id, path.clone(), nav, automatic));
        send(self.tx.clone(), ctx.clone(), move || {
            let result = desktop::listing(&path, hidden)
                .map(|rows| crate::model::Listing::prepare(rows, sort))
                .map_err(|e| e.to_string());
            drop(slot);
            Msg::Listed(id, path, nav, result)
        });
        ctx.request_repaint_after(Duration::from_millis(250));
    }
    pub(super) fn cancel_listing(&mut self, i: usize, expired: bool) {
        let t = &mut self.tabs[i];
        let Some(req) = t.request.take() else { return };
        if t.pending == Some(req.id) {
            t.pending = None;
        }
        if expired || matches!(req.nav, Nav::Initial) {
            if matches!(req.nav, Nav::Initial | Nav::Refresh) {
                t.mark_unavailable();
            }
            t.retry = Some((req.path, req.nav));
        }
        t.address = address(&t.at);
        self.sync_failed(req.id);
        if expired && self.panes.contains(&i) {
            self.unlink_panes();
        }
        self.notice = if expired {
            "Network folder timed out. Check your connection and retry."
        } else {
            "Stopped waiting for the network folder."
        }
        .into();
    }
    pub(super) fn retry_listing(&mut self, i: usize, ctx: &Context) {
        let Some((path, nav)) = self.tabs[i].retry.take() else {
            return;
        };
        self.probes.retry(&path);
        self.go(i, path, nav, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_listing_timeout_and_rejected_credentials() {
        let ctx = Context::default();
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        a.drives.retain(|(_, net, ..)| !net);
        let slots: Vec<_> = (0..LIMIT).map(|_| a.listings.reserve().unwrap()).collect();
        let path = PathBuf::from(r"\\example.invalid\data");
        a.go(0, path.clone(), Nav::Open, &ctx);
        assert!(a.tabs[0].retry.is_some() && a.tabs[0].pending.is_none());
        assert!(a.listings.reserve().is_none());
        drop(slots);
        assert!(a.listings.reserve().is_some());
        a.tabs[0].retry = None;
        let mut request = Request::new(77, path.clone(), Nav::Open, false);
        request.start -= TIMEOUT;
        a.tabs[0].request = Some(request);
        a.tabs[0].pending = Some(77);
        a.network_tick(&ctx);
        assert!(a.tabs[0].pending.is_none() && a.tabs[0].request.is_none());
        assert_eq!(a.tabs[0].retry.as_ref().unwrap().0, path);
        a.go(0, r"\\user@server\data".into(), Nav::Open, &ctx);
        assert!(a.tabs[0].home() && a.tabs[0].request.is_none() && a.tabs[0].retry.is_none());
        assert!(a.notice.contains("credentials"));
    }
}
