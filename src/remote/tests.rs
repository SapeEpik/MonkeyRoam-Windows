// SPDX-License-Identifier: MPL-2.0
use super::*;
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "Orbit-remote-{}-{}-{}",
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
fn fixture(protocol: Protocol) -> Config {
    let mut c = Config::new(protocol);
    c.host = "files.example.invalid".into();
    c.user = "test-account".into();
    c
}
#[test]
fn profiles_roundtrip_reject_secret_fields_and_stale_edits() {
    let temp = Scratch::new();
    let path = temp.0.join("remote.json");
    let list = [
        fixture(Protocol::Sftp),
        fixture(Protocol::WebDav),
        fixture(Protocol::Ftp),
    ];
    save(&path, &[], &list).unwrap();
    assert_eq!(profiles(&path).unwrap(), list);
    assert!(save(&path, &[], &[]).is_err());
    let mut value = serde_json::to_value(&list).unwrap();
    value[0]["password"] = "sensitive".into();
    fs::write(&path, value.to_string()).unwrap();
    assert!(profiles(&path).is_err());
    assert!(save(&path, &list, &[]).is_err());
    let mut r = Remote::new(true);
    r.switch(Protocol::Sftp);
    r.secret.push_str("stays-in-memory");
    r.config = list[0].clone();
    r.store().unwrap();
    assert!(!serde_json::to_string(&r.saved)
        .unwrap()
        .contains("stays-in-memory"));
    r.switch(Protocol::WebDav);
    assert!(r.secret.is_empty() && !r.cleartext);
}
#[test]
fn protocol_defaults_and_cleartext_consent_before_any_io() {
    for (protocol, port) in [
        (Protocol::Sftp, 22),
        (Protocol::WebDav, 443),
        (Protocol::Ftp, 21),
    ] {
        let mut r = Remote {
            config: fixture(protocol),
            ..Remote::default()
        };
        assert!(r.config.secure);
        assert_eq!(r.config.port, port);
        for bad in [
            "bad:21",
            "user@host",
            "https://host",
            "bad\nname",
            "host/path",
            "",
        ] {
            let mut cfg = r.config.clone();
            cfg.host = bad.into();
            assert!(cfg.validate().is_err());
        }
        for bad in ["../dir", "/dir//name", "/dir/..", "/a\\b", "/x\rMKD x"] {
            let mut cfg = r.config.clone();
            cfg.root = bad.into();
            assert!(cfg.validate().is_err());
        }
        if protocol != Protocol::Sftp {
            r.config.secure = false;
            assert!(r
                .start(&Context::default())
                .unwrap_err()
                .contains("unencrypted"));
            assert!(r.session.is_none());
        }
    }
}
struct Fake {
    late: Option<PathBuf>,
}
impl Client for Fake {
    fn list(&mut self, _: &str) -> Result<Vec<Entry>, String> {
        Ok(vec![])
    }
    fn download(&mut self, _: &str, out: &mut dyn Write) -> Result<(), String> {
        out.write_all(b"hello").map_err(io)?;
        if let Some(path) = &self.late {
            fs::write(path, b"keep").unwrap();
        }
        Ok(())
    }
    fn upload(&mut self, _: &str, _: &mut dyn Read, _: u64) -> Result<(), String> {
        unreachable!()
    }
    fn mkdir(&mut self, _: &str) -> Result<(), String> {
        unreachable!()
    }
    fn rename(&mut self, _: &str, _: &str) -> Result<(), String> {
        unreachable!()
    }
    fn delete(&mut self, _: &str, _: bool) -> Result<(), String> {
        unreachable!()
    }
}
#[test]
fn downloaded_files_never_replace_local_data_or_escape_destination() {
    let temp = Scratch::new();
    let mut client = Fake { late: None };
    let p = Progress::default();
    let mut e = Entry {
        name: String::new(),
        dir: false,
        size: Some(5),
    };
    for name in [
        "..",
        "../escape",
        r"..\escape",
        "a:b",
        "CON",
        "trailing.",
        "bad\nx",
    ] {
        e.name = name.into();
        assert!(download(&mut client, "/", &e, &temp.0, &p).is_err());
    }
    e.name = "report.txt".into();
    p.cancel.store(true, Relaxed);
    assert!(download(&mut client, "/", &e, &temp.0, &p).is_err());
    p.cancel.store(false, Relaxed);
    e.size = Some(16);
    assert!(download(&mut client, "/", &e, &temp.0, &p).is_err());
    assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 0);
    e.size = Some(5);
    let path = temp.0.join(&e.name);
    client.late = Some(path.clone());
    assert!(download(&mut client, "/", &e, &temp.0, &p).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"keep");
    assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 1);
    fs::remove_file(&path).unwrap();
    client.late = None;
    download(&mut client, "/", &e, &temp.0, &p).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"hello");
}
#[test]
fn plus_hit_targets_and_remote_forms() {
    use crate::{App, HOME};
    let ctx = Context::default();
    crate::view::theme(&ctx);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1220., 780.));
    let frame = |a: &mut App, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| a.draw(ctx),
        )
    };
    let locate = |out: &egui::FullOutput, label: &str| {
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let click = |a: &mut App, pos| {
        for pressed in [true, false] {
            frame(
                a,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    };
    for index in 0..3 {
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        if index == 2 {
            a.personal.custom.home = [4, 1, 2, 3];
        }
        // Keep Network visible regardless of how many drives the host reports.
        a.pc_collapsed = true;
        frame(&mut a, vec![]);
        let out = frame(&mut a, vec![]);
        // Click the right-hand control at each heading regardless of its artwork.
        let plus = ["Favorites", "Network"].map(|title| {
            let heading = locate(&out, title)
                .into_iter()
                .find(|pos| pos.x < 200.)
                .unwrap_or_else(|| panic!("missing sidebar heading {title}"));
            egui::pos2(210., heading.y)
        });
        assert!(locate(&out, "Manage").is_empty() && locate(&out, "Orbit").is_empty());
        let target = if index == 2 {
            let title = locate(&out, "Network locations")[0];
            let add = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Mesh(mesh)
                        if mesh.calc_bounds().center().x > title.x
                            && (mesh.calc_bounds().center().y - title.y).abs() < 3. =>
                    {
                        Some(mesh.calc_bounds().center())
                    }
                    _ => None,
                })
                .expect("inline network plus");
            assert!(add.x - title.x < 130.);
            add
        } else {
            plus[index]
        };
        click(&mut a, target);
        if index == 0 {
            assert!(a.favorites.visible);
            continue;
        }
        assert!(a.network.open);
        for name in ["SFTP", "WebDAV", "FTP"] {
            for _ in 0..3 {
                frame(&mut a, vec![]);
            }
            let out = frame(&mut a, vec![]);
            click(&mut a, locate(&out, name)[0]);
            for _ in 0..3 {
                frame(&mut a, vec![]);
            }
            let out = frame(&mut a, vec![]);
            assert!(
                locate(&out, "Server")[0].y > locate(&out, name)[0].y + 22.,
                "{name} overlaps tabs"
            );
            for field in ["Server", "Username", "Password", "Connect"] {
                assert!(!locate(&out, field).is_empty(), "{name} missing {field}");
            }
        }
    }
}
