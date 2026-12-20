// SPDX-License-Identifier: MPL-2.0
//! Simulate window moves without changing Windows display settings.
use super::*;
use egui::{pos2, vec2, FullOutput, PointerButton, RawInput, Rect, Shape};

fn bounds(frame: &FullOutput, text: &str, screen: Rect) -> Rect {
    let (rect, clip) = frame
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == text => {
                Some((Rect::from_min_size(t.pos, t.galley.size()), s.clip_rect))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {text:?} at {}x", frame.pixels_per_point));
    let visible = screen.intersect(clip).expand(1.);
    assert!(
        rect.is_positive() && visible.contains_rect(rect),
        "{text:?} clipped at {}x: {rect:?} inside {visible:?}",
        frame.pixels_per_point
    );
    rect
}

#[test]
fn mixed_monitor_scaling_preserves_layout_and_hit_targets() {
    let ctx = Context::default();
    view::theme(&ctx);
    let mut app = App::start(&ctx, vec![HOME.into()], true);
    app.act(Action::Split, &ctx);
    app.preview = true;
    // Keep the same physical client area and egui viewport while crossing displays.
    // At 200% this reaches the supported minimum of 850 by 530 logical points.
    let pixels = vec2(1700., 1060.);
    for graphite in [false, true] {
        app.set_graphite(&ctx, graphite);
        for scale in [1., 1.25, 1.5, 1.75, 2., 1.25, 1.] {
            let screen = Rect::from_min_size(pos2(0., 0.), pixels / scale);
            let draw = |app: &mut App, events| {
                let mut input = RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(scale);
                let frame = ctx.run(input, |ctx| app.draw(ctx));
                assert_eq!(frame.pixels_per_point, scale);
                frame
            };
            draw(&mut app, vec![]);
            let frame = draw(&mut app, vec![]);
            // The navigation toolbar uses the exported outline textures. Locate
            // their actual painted bounds to exercise the same physical hit targets.
            let glyph = |name: &str| {
                let key = egui::Id::new(("explorer-glyph", name));
                let texture = ctx
                    .data(|d| d.get_temp::<egui::TextureHandle>(key))
                    .unwrap_or_else(|| panic!("missing {name}"))
                    .id();
                let (r, clip) = frame
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        Shape::Mesh(m) if m.texture_id == texture => {
                            Some((m.calc_bounds(), s.clip_rect))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {name} mesh at {scale}x"));
                assert!(r.is_positive() && screen.intersect(clip).expand(1.).contains_rect(r));
                r
            };
            let first = glyph("Back");
            assert!(!frame
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()=="Orbit")));
            let split = glyph("Panel");
            let preview = glyph("Layout");
            let ops = glyph("Tasks");
            let help = glyph("Help");
            for pair in [first, split, preview, ops, help].windows(2) {
                assert!(pair[0].right() < pair[1].left());
            }
            let minimize = bounds(&frame, "\u{e921}", screen);
            let maximize = bounds(&frame, "\u{e922}", screen);
            let close = bounds(&frame, "\u{e8bb}", screen);
            assert!(
                help.right() < minimize.left()
                    && minimize.right() < maximize.left()
                    && maximize.right() < close.left()
                    && screen.right() - close.center().x < 40.
            );
            assert!(!frame.shapes.iter().any(|s|matches!(&s.shape,Shape::Text(t) if matches!(t.galley.text(),"Graphite"|"Blue glass"))));
            let selector = bounds(&frame, "Home", screen);
            let inspector = bounds(&frame, "PREVIEW", screen);
            assert!(selector.right() < inspector.left());
            assert!(inspector.left() > screen.right() - 365.);
            // Click the actual preview glyph in the newly scaled coordinate system.
            let pos = preview.center();
            for expected in [false, true] {
                for pressed in [true, false] {
                    draw(
                        &mut app,
                        vec![
                            Event::PointerMoved(pos),
                            Event::PointerButton {
                                pos,
                                button: PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ],
                    );
                }
                assert_eq!(app.preview, expected, "Preview hit target at {scale}x");
                assert_eq!(app.panes.len(), 2);
                assert!(!app.operations && app.dialog.is_none());
            }
        }
    }
}
