// SPDX-License-Identifier: MPL-2.0
//! Network tests only touch the disposable fixture. Never change host shares,
//! drive mappings or networking. The optional case needs existing SMB access.
use super::*;
use crate::{Action, App, HOME};

struct Scratch(PathBuf);
impl Scratch {
    fn unc(&self) -> PathBuf {
        let p = self.0.to_str().unwrap();
        assert_eq!(&p[1..3], r":\");
        PathBuf::from(format!(r"\\localhost\{}{}{}", &p[..1], '$', &p[2..]))
    }

    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "Orbit-SMB-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn ambiguous_network_rename_is_not_replayed() {
    let c = Control::default();
    c.network.store(true, Relaxed);
    let target = Path::new(r"\\example\fixture\file");
    // ERROR_NOT_SAME_DEVICE must still reach the verified cross-drive fallback.
    let e = publication_result(Err(io::Error::from_raw_os_error(17)), target, &c).unwrap_err();
    assert_eq!(e.raw_os_error(), Some(17));
    assert!(!c.uncertain.load(Relaxed));
    // ERROR_NETNAME_DELETED means we cannot assume the rename was not applied.
    let e = publication_result(Err(io::Error::from_raw_os_error(64)), target, &c).unwrap_err();
    assert!(e.to_string().contains("unknown"));
    assert!(c.uncertain.load(Relaxed));
}

#[test]
fn confirmed_retry_is_consumed_even_after_restart() {
    let fixture = Scratch::new();
    let src = fixture.0.join("file");
    fs::write(&src, b"once").unwrap();
    let dest = fixture.0.join("out");
    fs::create_dir(&dest).unwrap();
    let ctx = eframe::egui::Context::default();
    let mut app = App::start(&ctx, vec![HOME.into()], true);
    app.open_history(fixture.0.join("history"));
    app.busy = true;
    app.enqueue(vec![src], dest.clone(), Mode::Copy, Policy::KeepBoth, &ctx);
    app.job_action(Action::Cancel(1));
    app.job_action(Action::Retry(1));
    assert_eq!(app.jobs[0].report.as_ref().unwrap().retry.len(), 1);
    app.confirm(&ctx);
    assert_eq!(app.jobs.len(), 2);
    assert!(app.jobs[0].report.as_ref().unwrap().retry.is_empty());
    app.job_action(Action::Retry(1));
    assert!(app.dialog.is_none());
    drop(app);
    let mut next = App::start(&ctx, vec![HOME.into()], true);
    next.open_history(fixture.0.join("history"));
    assert!(next.store.is_some());
    next.job_action(Action::Retry(1));
    assert!(next.dialog.is_none());
    assert!(next.jobs.iter().any(|j| j.id == 2 && j.interrupted));
    assert_eq!(fs::read_dir(dest).unwrap().count(), 0);
}

#[test]
#[ignore = "requires an existing authorized localhost SMB drive share"]
fn localhost_smb_folder_interruption_and_retry() {
    let tmp = Scratch::new();
    let local = &tmp.0;
    let source = local.join("source");
    let middle = source.join("tree");
    let park = local.join("unavailable");
    let dest = local.join("out");
    fs::create_dir_all(&middle).unwrap();
    fs::create_dir(&dest).unwrap();
    fs::write(source.join("first"), b"already committed").unwrap();
    fs::write(source.join("last"), b"still queued").unwrap();
    for i in 0..8 {
        fs::write(middle.join(format!("data{i}")), vec![i; 32768]).unwrap();
    }
    let share = tmp.unc();
    let unc = share.join("source");
    assert!(parallel::remote(&unc));
    assert_eq!(fs::read(unc.join("first")).unwrap(), b"already committed");
    let inputs = [unc.join("first"), unc.join("tree"), unc.join("last")];
    let remove = middle.clone();
    let parked = park.clone();
    let c = Control {
        checkpoint: Some(Box::new(move |result| {
            assert_eq!(result.completed, 1);
            fs::rename(&remove, &parked)
        })),
        ..Control::default()
    };
    c.workers.store(4, Relaxed);
    let r = run(&inputs, &dest, Policy::KeepBoth, Mode::Copy, &c);
    assert_eq!(r.completed, 1, "{r:?}");
    assert_eq!(r.errors.len(), 1);
    assert_eq!(r.retry, inputs[1..]);
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 1);
    fs::rename(park, middle).unwrap();
    let retry = run(
        &r.retry,
        &dest,
        Policy::KeepBoth,
        Mode::Copy,
        &Control::default(),
    );
    assert_eq!(retry.completed, 2, "{retry:?}");
    assert!(retry.retry.is_empty() && retry.errors.is_empty());
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 3);
    assert_eq!(fs::read(dest.join("first")).unwrap(), b"already committed");
    assert_eq!(fs::read(dest.join("last")).unwrap(), b"still queued");
    // Now exercise the reverse path over SMB with the maximum requested pool.
    let reverse = local.join("return");
    fs::create_dir(&reverse).unwrap();
    let c = Control::default();
    c.workers.store(4, Relaxed);
    let r = run(
        &[dest.join("tree")],
        &share.join("return"),
        Policy::Fail,
        Mode::Copy,
        &c,
    );
    assert_eq!(r.completed, 1, "{r:?}");
    assert!(c.network.load(Relaxed));
    for i in 0..8 {
        assert_eq!(
            fs::read(reverse.join(format!("tree/data{i}"))).unwrap(),
            vec![i; 32768]
        );
    }
}

#[test]
#[ignore = "requires an existing authorized localhost SMB drive share"]
fn localhost_smb_browse_disappearance_local_navigation_and_retry() {
    use crate::{
        model::{list, Nav},
        Msg,
    };
    use std::time::Instant;
    let tmp = Scratch::new();
    let folder = tmp.0.join("online");
    let parked = tmp.0.join("parked");
    let other = tmp.0.join("local");
    fs::create_dir(&folder).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(folder.join("before.txt"), b"original").unwrap();
    fs::write(other.join("local.txt"), b"independent").unwrap();
    let unc = tmp.unc().join("online");
    let ctx = eframe::egui::Context::default();
    let mut app = App::start(&ctx, vec![HOME.into()], true);
    app.act(Action::Split, &ctx);
    assert_eq!(app.panes, [0, 1]);
    let settle = |app: &mut App, tab: usize| {
        let deadline = Instant::now() + Duration::from_secs(15);
        while app.tabs[tab].pending.is_some() || app.tabs[tab].request.is_some() {
            assert!(Instant::now() < deadline, "listing timed out for tab {tab}");
            app.process(&ctx);
            thread::sleep(Duration::from_millis(5));
        }
    };
    app.active = 0;
    app.go(0, unc.clone(), Nav::Open, &ctx);
    assert!(
        app.tabs[0].request.is_some(),
        "UNC did not use the remote queue: {}",
        app.notice
    );
    settle(&mut app, 0);
    assert_eq!(app.tabs[0].at, unc, "{}", app.notice);
    assert_eq!(app.tabs[0].rows.len(), 1);
    assert_eq!(app.tabs[0].rows[0].name, "before.txt");
    app.tabs[0].select(0, false, false);
    let stale = list(&unc).unwrap();
    // The local rename removes only our isolated UNC subtree. Leave the SMB
    // service, connections, drive mappings and all other directories alone.
    assert!(crate::probes::probe(&unc).capacity().is_some());
    fs::rename(&folder, &parked).unwrap();
    assert!(!crate::probes::probe(&unc).online());
    app.go(0, unc.clone(), Nav::Refresh, &ctx);
    let failed_id = app.tabs[0].pending.unwrap();
    app.active = 1;
    app.go(1, other.clone(), Nav::Open, &ctx);
    settle(&mut app, 1);
    settle(&mut app, 0);
    let lost = &app.tabs[0];
    assert!(lost.unavailable && lost.retry.is_some(), "{}", app.notice);
    assert!(lost.rows.is_empty() && lost.visible.is_empty() && lost.selected.is_empty());
    assert_eq!(lost.at, unc);
    assert_eq!(app.tabs[1].at, other);
    assert_eq!(app.tabs[1].rows[0].name, "local.txt");
    assert_eq!(app.active, 1);
    app.tabs[1].select(0, false, false);
    fs::rename(parked.join("before.txt"), parked.join("after.txt")).unwrap();
    fs::rename(&parked, &folder).unwrap();
    assert!(crate::probes::probe(&unc).online());
    app.active = 0;
    app.act(Action::RetryListing, &ctx);
    let retry_id = app.tabs[0].pending.unwrap();
    assert_ne!(retry_id, failed_id);
    settle(&mut app, 0);
    // A delayed completion from an earlier generation must not resurrect stale rows.
    app.tx
        .send(Msg::Listed(
            failed_id,
            unc.clone(),
            Nav::Refresh,
            Ok(stale.into()),
        ))
        .unwrap();
    app.process(&ctx);
    let restored = &app.tabs[0];
    assert!(
        !restored.unavailable && restored.retry.is_none(),
        "{}",
        app.notice
    );
    assert_eq!(restored.at, unc);
    assert_eq!(restored.rows.len(), 1);
    assert_eq!(restored.rows[0].name, "after.txt");
    assert!(restored.selected.is_empty());
    assert_eq!(app.tabs[1].paths(), [other.join("local.txt")]);
}

#[test]
#[ignore = "Requires an existing authorized localhost SMB drive share"]
fn localhost_smb_staged_folder_handles_denial_safely() {
    for case in ["release", "late", "disconnect", "cancel", "persistent"] {
        let tmp = Scratch::new();
        let share = tmp.unc();
        let mut stage = Stage::new(&share).unwrap();
        let payload = stage.path.join("payload");
        fs::create_dir(&payload).unwrap();
        stage.record(&payload, None).unwrap();
        let file = payload.join("sample");
        fs::write(&file, b"original").unwrap();
        stage.record(&file, None).unwrap();
        let local = tmp.0.join(file.strip_prefix(&share).unwrap());
        let mut held = Some(
            OpenOptions::new()
                .read(true)
                .share_mode(3)
                .open(local)
                .unwrap(),
        );
        let target = share.join("out");
        let c = Control::default();
        c.network.store(true, Relaxed);
        let mut attempts = 0;
        let result = stage.publish_copy(&payload, &target, &c, || {
            attempts += 1;
            if case == "disconnect" {
                return Err(io::Error::from_raw_os_error(64));
            }
            let r = publish(&payload, &target);
            if attempts == 1 {
                assert!(matches!(
                    r.as_ref().unwrap_err().raw_os_error(),
                    Some(5 | 32 | 33)
                ));
                if case != "persistent" {
                    drop(held.take());
                }
                if case == "late" {
                    fs::write(&target, b"keep").unwrap();
                }
                if case == "cancel" {
                    c.cancelled.store(true, Relaxed);
                }
            }
            r
        });
        drop(held);
        assert_eq!(result.is_ok(), case == "release", "{case}: {result:?}");
        assert_eq!(c.uncertain.load(Relaxed), case == "disconnect");
        assert_eq!(
            attempts,
            match case {
                "release" => 2,
                "persistent" => 5,
                _ => 1,
            }
        );
        stage.finish(result.is_ok()).unwrap();
        match case {
            "release" => assert_eq!(fs::read(target.join("sample")).unwrap(), b"original"),
            "late" => assert_eq!(fs::read(target).unwrap(), b"keep"),
            _ => assert!(!target.exists()),
        }
    }
}
