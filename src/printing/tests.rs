// SPDX-License-Identifier: MPL-2.0
use super::layout::Scale;
use super::*;
use windows::Win32::System::WinRT::*;
#[test]
fn print_ranges() {
    assert_eq!(range("", 3), Ok(vec![1, 2, 3]));
    assert_eq!(range("1, 3-5,4", 6), Ok(vec![1, 3, 4, 5]));
    for bad in ["0", "-1", "1,", "3-2", "one", "7", "1-7", "1--3"] {
        assert!(range(bad, 6).is_err());
    }
    assert!(supported(&["example.PDF".into()]));
    assert!(!supported(&["example.exe".into()]));
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "roam-print-test-{:?}",
            windows::core::GUID::new().unwrap()
        ));
        std::fs::create_dir(&dir).unwrap();
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED).unwrap();
        }
        Self(dir)
    }
    fn pdf(&self) -> PathBuf {
        let p = self.0.join("Two pages.PDF");
        std::fs::write(&p, crate::pdf::tests::example()).unwrap();
        p
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
        for name in ["Two pages.PDF", "result.pdf", "blank.docx", "pixel.png"] {
            let _ = std::fs::remove_file(self.0.join(name));
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}
#[test]
fn pdf_in_more_options() {
    let f = Fixture::new();
    let path = f.pdf();
    let (tx, rx) = mpsc::channel();
    use crate::shell::more;
    let ch = more::start(vec![path.clone()], f.0.clone(), Context::default(), tx);
    let timeout = std::time::Duration::from_secs(12);
    let page = ch.pages.recv_timeout(timeout).unwrap();
    let i = page
        .rows
        .iter()
        .position(|r| r.enabled && r.glyph == "\u{e749}")
        .unwrap();
    ch.pick.send(more::Pick::Item(i)).unwrap();
    assert!(
        matches!(rx.recv_timeout(timeout), Ok(crate::Msg::ReviewPrint(paths,_)) if paths==[path])
    );
}
#[test]
fn mixed_pages() {
    let f = Fixture::new();
    let image = f.0.join("pixel.png");
    image::RgbImage::new(4, 6).save(&image).unwrap();
    let docs = Documents::load(&[f.pdf(), image]).unwrap();
    assert_eq!(docs.count, 3);
    assert_eq!(docs.page(3, 1200).unwrap().size, [4, 6]);
    assert!(docs.page(4, 1200).is_err());
}
#[test]
#[ignore = "Requires Microsoft Print to PDF. Writes only a temporary PDF."]
fn virtual_print() {
    let f = Fixture::new();
    let docs = Documents::load(&[f.pdf()]).unwrap();
    let printer = "Microsoft Print to PDF";
    assert!(device::queues().unwrap().0.iter().any(|p| p == printer));
    let dev = device::Device::new(printer, None).unwrap();
    let result = f.0.join("result.pdf");
    dev.print(
        "MonkeyRoam test",
        device::Plan {
            pages: &range("2", 2).unwrap(),
            copies: 2,
            layout: Layout::default(),
        },
        &docs,
        Some(result.to_str().unwrap()),
        |_| true,
    )
    .unwrap();
    for _ in 0..50 {
        if let Ok(p) = Documents::load(std::slice::from_ref(&result)) {
            assert_eq!(p.count, 2);
            for n in 1..=2 {
                let im = p.page(n, 500).unwrap();
                let c = im[(im.width() / 2, im.height() / 2)];
                assert!(c.b() > 180 && c.r() < 70, "{c:?}");
            }
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("No readable PDF output");
}
#[test]
#[ignore = "Requires desktop Word."]
fn word_print_preview() {
    let f = Fixture::new();
    crate::templates::TYPES
        .iter()
        .find(|t| t.1 == "docx")
        .unwrap()
        .create(&f.0, "blank", "", None)
        .unwrap();
    let docs = Documents::load(&[f.0.join("blank.docx")]).unwrap();
    assert_eq!(docs.count, 1);
    docs.page(1, 500).unwrap();
}

#[test]
fn minimum_size_print_panel() {
    let ctx = Context::default();
    view::theme(&ctx);
    let mut panel = Panel::new(vec!["Example.docx".into()], &ctx);
    panel.wait_word = false;
    panel.count = 3;
    panel.printer = "Microsoft Print to PDF".into();
    panel.ratio = Some(0.707);
    panel.group = vec![1];
    panel.textures.push(ctx.load_texture(
        "fixture",
        ColorImage::new([12, 18], egui::Color32::WHITE),
        Default::default(),
    ));
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(850., 530.));
    let frame = |p: &mut Panel| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                p.show(ctx, &mut String::new());
            },
        )
    };
    for _ in 0..4 {
        frame(&mut panel);
    }
    let out = frame(&mut panel);
    for title in [
        "Pages",
        "Copies",
        "Printer",
        "Cancel",
        "Print",
        "Current page",
    ] {
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==title && s.clip_rect.intersect(screen).contains_rect(egui::Rect::from_min_size(t.pos,t.galley.size())))),"Missing {title}");
    }
}

#[test]
fn duplex_layout_and_gray() {
    assert!(binding_vertical(Sides::Long, false));
    assert!(!binding_vertical(Sides::Short, false));
    assert!(!binding_vertical(Sides::Long, true));
    assert!(binding_vertical(Sides::Short, true));
    assert!(needs_blank(Sides::Short, 3));
    assert!(!needs_blank(Sides::Single, 3));
    assert!(!needs_blank(Sides::Long, 4));
    let mut im = ColorImage::new([1, 1], egui::Color32::RED);
    monochrome(&mut im);
    assert_eq!(im.pixels[0], egui::Color32::from_gray(54));
}
#[test]
#[ignore = "Requires Microsoft Print to PDF. Writes only a temporary PDF."]
fn landscape_gray() {
    let f = Fixture::new();
    let printer = "Microsoft Print to PDF";
    let p = device::Device::new(printer, None).unwrap().profile.clone();
    eprintln!("{p:?}");
    assert!(p.rotate && p.color && !p.duplex);
    let mut options = p.options;
    options.sides = Sides::Long;
    assert!(device::Device::new(printer, Some(options)).is_err());
    options.sides = Sides::Single;
    options.landscape = true;
    options.color = false;
    options.paper = if p.options.paper == 1 { 9 } else { 1 };
    let d = device::Device::new(printer, Some(options)).unwrap();
    let docs = Documents::load(&[f.pdf()]).unwrap();
    let output = f.0.join("result.pdf");
    d.print(
        "MonkeyRoam landscape",
        device::Plan {
            pages: &[1],
            copies: 1,
            layout: Layout::default(),
        },
        &docs,
        Some(output.to_str().unwrap()),
        |_| true,
    )
    .unwrap();
    for _ in 0..50 {
        if let Ok(doc) = Documents::load(std::slice::from_ref(&output)) {
            let im = doc.page(1, 600).unwrap();
            let c = im[(im.width() / 2, im.height() / 2)];
            assert!(
                c.r().abs_diff(c.g()) < 4
                    && c.g().abs_diff(c.b()) < 4
                    && (30..100).contains(&c.r()),
                "{c:?}"
            );
            let ratio = im.width() as f32 / im.height() as f32;
            let expected = if options.paper == 1 {
                11. / 8.5
            } else {
                297. / 210.
            };
            assert!((ratio - expected).abs() < 0.01);
            assert!((ratio - d.profile.mm[0] / d.profile.mm[1]).abs() < 0.01);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("No readable PDF output");
}

#[test]
fn duplex_preview_uses_selected_page_order() {
    let ctx = Context::default();
    view::theme(&ctx);
    let mut panel = Panel::new(vec!["Example.docx".into()], &ctx);
    panel.wait_word = false;
    panel.count = 5;
    panel.range = "1,3,5".into();
    panel.copies = 2;
    panel.printer = "Fixture".into();
    panel.ratio = Some(297. / 210.);
    panel.profile = Some(Profile {
        options: Options {
            paper: 9,
            landscape: true,
            color: false,
            sides: Sides::Long,
        },
        papers: vec![(9, "A4".into())],
        rotate: true,
        color: true,
        duplex: true,
        mm: [297., 210.],
        printable: [0.02, 0.03, 0.96, 0.94],
    });
    panel.images = vec![PreviewPage {
        image: ColorImage::new([12, 18], egui::Color32::RED),
        mm: vec2(12., 18.),
    }];
    let frame = |p: &mut Panel| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(1250., 890.),
                )),
                ..Default::default()
            },
            |ctx| {
                p.show(ctx, &mut String::new());
            },
        )
    };
    for (n, status) in [
        (1, "Sheet 1 · Front · Long edge"),
        (2, "Outside selected pages"),
        (3, "Sheet 1 · Back · Long edge"),
        (5, "Sheet 2 · Front · Long edge"),
    ] {
        panel.page = n;
        panel.group = vec![n];
        panel.upload(&ctx);
        for _ in 0..3 {
            frame(&mut panel);
        }
        let out = frame(&mut panel);
        for title in [
            status,
            "6 pages · 4 sheets",
            "Paper size",
            "Landscape",
            "Black and white",
            "Two-sided · Long edge",
            "Print",
            "Cancel",
        ] {
            assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==title && s.clip_rect.contains_rect(egui::Rect::from_min_size(t.pos,t.galley.size())))),"Missing {title}");
        }
    }
}

#[test]
fn layout_slots_margins_and_copies() {
    let mut profile = Profile {
        options: Options {
            paper: 9,
            landscape: false,
            color: true,
            sides: Sides::Long,
        },
        papers: vec![],
        rotate: true,
        color: true,
        duplex: true,
        mm: [210., 297.],
        printable: [0.05, 0.05, 0.90, 0.90],
    };
    let mut l = Layout::default();
    assert_eq!(l.cell(&profile, 0).unwrap().min, profile.printable_mm().min);
    l.margins = [20., 25., 30., 35.];
    l.per = 4;
    assert_eq!(l.cell(&profile, 0).unwrap().min, egui::pos2(20., 25.));
    assert_eq!(l.cell(&profile, 3).unwrap().max, egui::pos2(180., 262.));
    assert_eq!(l.sheets(9, Sides::Long), 2);
    assert_eq!(l.sheets(9, Sides::Single), 3);
    assert!(needs_blank(Sides::Long, l.side_count(9)));
    for per in [1, 2, 4, 6, 9, 16] {
        l.per = per;
        for i in 0..per {
            let place = l.place(&profile, i, vec2(210., 297.)).unwrap();
            assert!(!place.cropped && profile.printable_mm().contains_rect(place.target));
            for j in 0..i {
                assert!(!l.cell(&profile, j).unwrap().intersects(place.target));
            }
        }
        profile.mm.swap(0, 1);
    }
    l.scale = Scale::Actual;
    assert!(l.place(&profile, 0, vec2(210., 297.)).unwrap().cropped);
    l.margins = [150.; 4];
    assert!(l.cell(&profile, 0).is_err());
}
#[test]
#[ignore = "Requires Microsoft Print to PDF. Writes only a temporary PDF."]
fn n_up_pdf_matches_preview() {
    let f = Fixture::new();
    let docs = Documents::load(&[f.pdf()]).unwrap();
    let printer = "Microsoft Print to PDF";
    let dev = device::Device::new(printer, None).unwrap();
    let output = f.0.join("result.pdf");
    let l = Layout {
        per: 2,
        margins: [26., 16., 12., 32.],
        scale: Scale::Percent(50),
    };
    dev.print(
        "MonkeyRoam layout",
        device::Plan {
            pages: &[1, 2],
            copies: 1,
            layout: l,
        },
        &docs,
        Some(output.to_str().unwrap()),
        |_| true,
    )
    .unwrap();
    for _ in 0..50 {
        if let Ok(doc) = Documents::load(std::slice::from_ref(&output)) {
            assert_eq!(doc.count, 1);
            let im = doc.page(1, 1000).unwrap();
            let mm = egui::Vec2::from(dev.profile.mm);
            let screen = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(im.width() as f32, im.height() as f32),
            );
            let transform = egui::emath::RectTransform::from_to(
                egui::Rect::from_min_size(egui::Pos2::ZERO, mm),
                screen,
            );
            for i in 0..2 {
                let size = docs.size_mm(i as u32 + 1).unwrap();
                let target =
                    transform.transform_rect(l.place(&dev.profile, i, size).unwrap().target);
                let mut bounds = egui::Rect::NOTHING;
                for (j, p) in im.pixels.iter().enumerate() {
                    if (i == 0 && p.r() > 170 && p.b() < 80)
                        || (i == 1 && p.b() > 170 && p.r() < 80)
                    {
                        bounds.extend_with(egui::pos2(
                            (j % im.width()) as f32,
                            (j / im.width()) as f32,
                        ));
                    }
                }
                assert!(
                    bounds.min.distance(target.min) < 4. && bounds.max.distance(target.max) < 4.,
                    "{bounds:?} vs {target:?}"
                );
            }
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("No readable PDF output");
}

#[test]
fn preview_two_up_layout_controls() {
    let ctx = Context::default();
    view::theme(&ctx);
    let mut panel = Panel::new(vec!["Example.docx".into()], &ctx);
    panel.wait_word = false;
    panel.count = 5;
    panel.range = "1,3,5".into();
    panel.layout_tab = true;
    panel.layout = Layout {
        per: 2,
        scale: Scale::Percent(150),
        margins: [10.; 4],
    };
    panel.group = vec![1, 3];
    panel.ratio = Some(210. / 297.);
    panel.profile = Some(Profile {
        options: Options {
            paper: 9,
            landscape: false,
            color: true,
            sides: Sides::Long,
        },
        papers: vec![],
        rotate: true,
        color: true,
        duplex: true,
        mm: [210., 297.],
        printable: [0., 0., 1., 1.],
    });
    panel.images = [egui::Color32::RED, egui::Color32::BLUE]
        .into_iter()
        .map(|color| PreviewPage {
            image: ColorImage::new([12, 18], color),
            mm: vec2(210., 297.),
        })
        .collect();
    panel.upload(&ctx);
    let frame = |p: &mut Panel| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(1250., 890.),
                )),
                ..Default::default()
            },
            |ctx| {
                p.show(ctx, &mut String::new());
            },
        )
    };
    for _ in 0..4 {
        frame(&mut panel);
    }
    let out = frame(&mut panel);
    for title in [
        "Pages per sheet",
        "Margins",
        "Scaling",
        "Actual size",
        "Custom",
        "3 pages · 1 sheet",
        "Sheet 1 · Front · Long edge · Cropped",
        "Reset layout",
        "Cancel",
    ] {
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==title && s.clip_rect.contains_rect(egui::Rect::from_min_size(t.pos,t.galley.size())))),"Missing {title}");
    }
    for tex in &panel.textures {
        assert!(out
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Mesh(mesh) if mesh.texture_id==tex.id())));
    }
}
