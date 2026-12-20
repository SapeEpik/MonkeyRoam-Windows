// SPDX-License-Identifier: MPL-2.0
//! Live preview is isolated from persisted preferences until Apply.
use super::*;
use egui::{vec2, Color32 as C, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub sidebar_hidden: bool,
    pub sidebar_width: f32,
    pub preview_width: f32,
    pub split: f32,
    pub contrast: bool,
    pub frosted: bool,
    pub glass: u8,
    pub opacity: u8,
    pub accent: Option<[u8; 3]>,
    pub dark: u8,
    pub tint: u8,
    pub scene: u8,
    pub font: u8,
    pub scale: u8,
    pub density: u8,
    pub folder_layout: Option<(usize, f32)>,
    pub remember: bool,
    pub restore_tabs: bool,
    pub new_here: bool,
    pub show_cloud: bool,
    pub folder_sizes: bool,
    pub zip_menu: bool,
    pub whats_new: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            sidebar_hidden: false,
            sidebar_width: 0.,
            preview_width: 0.,
            split: 0.5,
            contrast: false,
            frosted: true,
            glass: 100,
            opacity: 85,
            accent: None,
            dark: 0,
            tint: 0,
            scene: 0,
            font: 0,
            scale: 100,
            density: 1,
            folder_layout: None,
            remember: true,
            restore_tabs: true,
            new_here: false,
            show_cloud: true,
            folder_sizes: true,
            zip_menu: true,
            whats_new: true,
        }
    }
}
impl Settings {
    pub fn normalized(mut self) -> Self {
        let bound = |n: f32, min: f32, max: f32| {
            if n > 0. && n.is_finite() {
                n.clamp(min, max)
            } else {
                0.
            }
        };
        self.sidebar_width = bound(self.sidebar_width, 197., 420.);
        self.preview_width = bound(self.preview_width, 190., 520.);
        self.split = if self.split.is_finite() {
            self.split.clamp(0.15, 0.85)
        } else {
            0.5
        };
        self.folder_layout = self
            .folder_layout
            .filter(|(mode, size)| *mode < 5 && (80.0..=180.0).contains(size));
        self.glass = self.glass.min(100);
        self.dark = self.dark.min(2);
        self.tint = self.tint.min(3);
        self.scene = self.scene.min(3);
        self.font = self.font.min(3);
        self.density = self.density.min(2);
        if ![85, 90, 100, 110, 125, 150].contains(&self.scale) {
            self.scale = 100;
        }
        self.opacity = self.opacity.clamp(40, 100);
        self
    }
}
pub(crate) struct Editor {
    original: Settings,
    graphite: bool,
    clear: bool,
    page: usize,
    workers: u64,
    query: String,
    hex: String,
    layout: bool,
    original_image: Option<PathBuf>,
    picker: Option<crate::picker::Picker>,
    route: String,
    welcome: bool,
    updates: bool,
    updater: crate::updater::Updates,
    feedback: bool,
    removal: bool,
    error: String,
}
fn system_contrast() -> bool {
    use windows::Win32::UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::*,
    };
    let mut hc = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(std::ptr::addr_of_mut!(hc).cast()),
            Default::default(),
        )
        .is_ok()
            && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
}
fn dimension(ui: &mut Ui, name: &str, value: &mut f32, default: f32, min: f32, max: f32) {
    let mut current = if *value == 0. { default } else { *value };
    ui.horizontal(|ui| {
        if ui
            .add(
                egui::Slider::new(&mut current, min..=max)
                    .integer()
                    .text(name),
            )
            .changed()
        {
            *value = current;
        }
        if ui
            .selectable_label(*value == 0., "Auto")
            .on_hover_text("Use automatic width")
            .clicked()
        {
            *value = 0.;
        }
    });
}
fn theme_card(ui: &mut Ui, label: &str, selected: bool, tint: C, base: C) -> bool {
    let (r, b) = ui.allocate_exact_size(
        vec2(((ui.max_rect().width() - 24.) / 3.).clamp(146., 240.), 71.),
        egui::Sense::click(),
    );
    let border = if selected {
        view::accent()
    } else if b.hovered() || b.has_focus() {
        view::ink()
    } else {
        C::from_gray(98)
    };
    let p = ui.painter();
    p.rect_filled(r, 9., base);
    p.rect_stroke(
        r,
        9.,
        egui::Stroke::new(if selected { 2_f32 } else { 1. }, border),
        egui::StrokeKind::Inside,
    );
    let pos = r.min + vec2(12., 12.);
    p.rect_filled(egui::Rect::from_min_size(pos, vec2(42., 7.)), 3., tint);
    for (i, width) in [93., 77., 102.].into_iter().enumerate() {
        p.rect_filled(
            egui::Rect::from_min_size(pos + vec2(54., i as f32 * 9.), vec2(width, 4.)),
            2.,
            C::from_white_alpha(110),
        );
    }
    p.text(
        r.left_bottom() + vec2(12., -10.),
        egui::Align2::LEFT_BOTTOM,
        label,
        egui::FontId::proportional(14.),
        C::WHITE,
    );
    if selected {
        view::symbol(ui, r.right_bottom() - vec2(20., 18.), "\u{e73e}", 15., tint);
    }
    b.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, selected, label));
    b.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}
impl App {
    pub(crate) fn open_personalization(&mut self) {
        self.appearance = Some(Editor {
            original: self.personal,
            graphite: self.graphite,
            clear: false,
            page: 1,
            workers: self.workers,
            query: String::new(),
            hex: pages::hex(self.personal.accent, self.graphite),
            layout: false,
            original_image: self.wallpaper.path.clone(),
            picker: None,
            route: self.release_route.clone(),
            welcome: false,
            updates: true,
            updater: Default::default(),
            feedback: false,
            removal: false,
            error: String::new(),
        });
    }
    pub(crate) fn select_layout(&mut self, mode: usize, size: f32) {
        self.personal.folder_layout = Some((mode, size));
        for tab in &mut self.tabs {
            (tab.layout, tab.tile_size) = (mode, size);
        }
        self.settings_dirty = true;
    }
    pub(crate) fn draw(&mut self, ctx: &Context) {
        if !self.demo
            && self
                .contrast_checked
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
        {
            self.system_contrast = system_contrast();
            self.contrast_checked = Some(Instant::now());
        }
        if !self.demo {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        let before = self.personal;
        let editing = self.appearance.is_some();
        let previous: Vec<_> = self
            .panes
            .iter()
            .filter_map(|&id| {
                let t = &self.tabs[id];
                (!editing && !t.home())
                    .then(|| (id, t.at.clone(), t.layout, t.tile_size, t.sort, t.reverse))
            })
            .collect();
        self.draw_inner(ctx);
        if editing || self.appearance.is_some() {
            return;
        }
        for (id, path, layout, size, sort, reverse) in previous {
            if let Some(t) = self.tabs.get(id) {
                if t.at != path {
                    continue;
                }
                if before.remember && (t.sort, t.reverse) != (sort, reverse) {
                    self.folder_views.remember(t);
                    self.settings_dirty = true;
                }
                if (t.layout, t.tile_size) != (layout, size)
                    && self.personal.folder_layout != Some((t.layout, t.tile_size))
                {
                    self.select_layout(t.layout, t.tile_size);
                    ctx.request_repaint();
                }
            }
        }
        self.settings_dirty |= before != self.personal;
        if self.settings_dirty && !ctx.input(|i| i.pointer.any_down()) {
            self.save_prefs();
            self.settings_dirty = false;
        }
    }
}
#[path = "settings_page.rs"]
mod pages;
#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Modifiers, Pos2, Rect, Shape};
    fn draw(
        a: &mut App,
        ctx: &Context,
        scale: f32,
        events: Vec<Event>,
        mods: Modifiers,
    ) -> egui::FullOutput {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1700., 1060.) / scale);
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            events,
            modifiers: mods,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(scale);
        ctx.run(input, |ctx| a.draw(ctx))
    }
    fn press(a: &mut App, ctx: &Context, key: Key, mods: Modifiers) {
        for pressed in [true, false] {
            draw(
                a,
                ctx,
                2.,
                vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: mods,
                }],
                mods,
            );
        }
    }
    fn find(frame: &egui::FullOutput, name: &str, scale: f32) -> Pos2 {
        frame
            .shapes
            .iter()
            .rev()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == name => {
                    let rect = Rect::from_min_size(t.pos, t.galley.size());
                    assert!(
                        s.clip_rect
                            .expand(1.)
                            .intersect(Rect::from_min_size(Pos2::ZERO, vec2(1700., 1060.) / scale))
                            .contains_rect(rect),
                        "{name}: {rect:?} {:?}",
                        s.clip_rect
                    );
                    Some(rect.center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {name}"))
    }
    #[test]
    fn shortcuts_preview_cancel_and_reset_across_scales() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        let plain = Modifiers::default();
        draw(&mut a, &ctx, 2., vec![], plain);
        press(&mut a, &ctx, Key::B, ctrl);
        assert!(a.personal.sidebar_hidden);
        press(&mut a, &ctx, Key::Comma, ctrl);
        assert!(a.appearance.is_some());
        press(&mut a, &ctx, Key::Num3, alt);
        assert!(a.personal.contrast);
        a.appearance.as_mut().unwrap().layout = true;
        for scale in [1., 1.5, 2., 1.25, 2.] {
            draw(&mut a, &ctx, scale, vec![], plain);
            let out = draw(&mut a, &ctx, scale, vec![], plain);
            for name in [
                "Appearance",
                "High contrast",
                "Reset defaults",
                "Apply",
                "Cancel",
                "Remember sorting per folder",
                "Left pane",
                "Glass strength",
            ] {
                find(&out, name, scale);
            }
        }
        press(&mut a, &ctx, Key::Escape, plain);
        assert!(!a.personal.contrast && a.personal.sidebar_hidden && a.appearance.is_none());
        press(&mut a, &ctx, Key::Comma, ctrl);
        press(&mut a, &ctx, Key::Num2, alt);
        assert!(a.graphite);
        let out = draw(&mut a, &ctx, 2., vec![], plain);
        let pos = find(&out, "Reset defaults", 2.);
        for pressed in [true, false] {
            draw(
                &mut a,
                &ctx,
                2.,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: plain,
                    },
                ],
                plain,
            );
        }
        assert!(a.appearance.as_ref().unwrap().clear);
        press(&mut a, &ctx, Key::Enter, ctrl);
        assert!(a.appearance.is_none() && !a.graphite);
        assert_eq!(a.personal, Settings::default());
    }
    #[test]
    fn frosted_settings_migrate_and_persist() {
        let mut prefs: Settings = serde_json::from_str(r#"{"glass":60,"opacity":96}"#).unwrap();
        assert!(prefs.frosted);
        assert_eq!((prefs.glass, prefs.opacity), (60, 96));
        prefs.frosted = false;
        let saved = serde_json::to_string(&prefs).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&saved).unwrap(), prefs);
    }
    #[test]
    fn appearance_preview_and_cancel() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        a.open_personalization();
        let plain = Modifiers::default();
        for scale in [1., 2.] {
            draw(&mut a, &ctx, scale, vec![], plain);
            let out = draw(&mut a, &ctx, scale, vec![], plain);
            for label in [
                "Dark style",
                "Frosted desktop glass",
                "Accent color",
                "Custom",
                "Background tint",
                "Background image",
                "Apply",
            ] {
                find(&out, label, scale);
            }
            if scale == 1. {
                for label in [
                    "Font",
                    "Interface scale",
                    "List density",
                    "Edit layout",
                    "Reset layout",
                ] {
                    find(&out, label, scale);
                }
            }
        }
        a.personal.frosted = false;
        a.personal.font = 2;
        a.personal.scale = 125;
        a.personal.accent = Some([97, 125, 230]);
        a.personal.density = 2;
        a.wallpaper.path = Some("Orbit.ico".into());
        for _ in 0..3 {
            draw(&mut a, &ctx, 1., vec![], plain);
        }
        assert_eq!(view::accent(), C::from_rgb(97, 125, 230));
        assert_eq!(ctx.zoom_factor(), 1.25);
        press(&mut a, &ctx, Key::Escape, plain);
        assert_eq!(a.personal, Settings::default());
        assert!(a.wallpaper.path.is_none());
    }
    #[test]
    fn settings_navigation_and_staged_changes() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let plain = Modifiers::default();
        a.open_personalization();
        for scale in [1., 2.] {
            for i in 1..=11 {
                draw(&mut a, &ctx, scale, vec![], plain);
                let out = draw(&mut a, &ctx, scale, vec![], plain);
                find(&out, "Apply", scale);
                find(&out, "About and updates", scale);
                assert_eq!(a.appearance.as_ref().unwrap().page, i % 11);
                if i == 10 {
                    find(&out, "Check for updates", scale);
                }
                press(&mut a, &ctx, Key::Tab, ctrl);
            }
        }
        let frame = draw(&mut a, &ctx, 2., vec![], plain);
        let pos = find(&frame, "About and updates", 2.);
        for pressed in [true, false] {
            draw(
                &mut a,
                &ctx,
                2.,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: plain,
                    },
                ],
                plain,
            );
        }
        assert_eq!(a.appearance.as_ref().unwrap().page, 10);
        a.appearance.as_mut().unwrap().workers = 4;
        a.appearance.as_mut().unwrap().route = "https://user:pass@example.org/".into();
        press(&mut a, &ctx, Key::Enter, ctrl);
        assert!(!a.appearance.as_ref().unwrap().error.is_empty());
        press(&mut a, &ctx, Key::Escape, plain);
        assert_eq!(a.workers, 2);
        assert!(a.release_route.is_empty());
        a.about_page();
        a.appearance.as_mut().unwrap().workers = 3;
        a.appearance.as_mut().unwrap().route = "https://example.org".into();
        press(&mut a, &ctx, Key::Enter, ctrl);
        assert_eq!(a.workers, 3);
        assert_eq!(a.release_route, "https://example.org");
    }
    #[test]
    fn toolbar_layout_follows_navigation_menu_and_restart() {
        let ctx = Context::default();
        view::theme(&ctx);
        let dir = std::env::temp_dir().join(format!("Orbit-layout-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = PathBuf::from(r"C:\Studio");
        let next = PathBuf::from(r"C:\Studio\Old");
        let mut a = App::start(&ctx, vec![path.clone(), next.clone()], true);
        a.open_history(dir.clone());
        let mut old = Tab::new(next.clone());
        old.sort = 2;
        old.reverse = true;
        old.layout = 1;
        a.folder_views.remember(&old);
        a.tabs[0].arrive(path.clone(), Nav::Initial, vec![]);
        let mods = Modifiers::default();
        for _ in 0..2 {
            draw(&mut a, &ctx, 1., vec![], mods);
        }
        let out = draw(&mut a, &ctx, 1., vec![], mods);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Rect(r)
                    if (r.rect.width() - 206.).abs() < 1. && (r.rect.height() - 34.).abs() < 1. =>
                {
                    Some(r.rect.left_center() + vec2(90., 0.))
                }
                _ => None,
            })
            .expect("layout strip");
        for pressed in [true, false] {
            draw(
                &mut a,
                &ctx,
                1.,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: mods,
                    },
                ],
                mods,
            );
        }
        assert_eq!(a.personal.folder_layout, Some((2, 120.)));
        assert!(a.tabs.iter().all(|t| t.layout == 2));
        for (nav, p) in [
            (Nav::Open, &next),
            (Nav::Back, &path),
            (Nav::Forward, &next),
            (Nav::Refresh, &next),
        ] {
            a.tabs[0].pending = Some(301);
            a.tx.send(Msg::Listed(301, p.clone(), nav, Ok(vec![])))
                .unwrap();
            a.process(&ctx);
            assert_eq!(a.tabs[0].layout, 2);
            if p == &next {
                assert_eq!((a.tabs[0].sort, a.tabs[0].reverse), (2, true));
            }
        }
        a.personal.remember = false;
        a.folder_action(properties::FolderOp::Layout(4), &ctx);
        a.save_prefs();
        drop(a);
        let mut reopened = App::start(&ctx, vec![path, next], true);
        reopened.open_history(dir.clone());
        assert!(!reopened.personal.remember);
        assert!(reopened.tabs.iter().all(|t| t.layout == 4));
        drop(reopened);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn old_preferences_and_folder_view_survive_restart() {
        let root =
            std::env::temp_dir().join(format!("Orbit-personalization-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("preferences.json"),
            br#"{"graphite":true,"workers":3}"#,
        )
        .unwrap();
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        a.open_history(root.clone());
        assert!(a.graphite && a.workers == 3);
        assert_eq!(a.personal, Settings::default());
        a.personal.sidebar_hidden = true;
        a.personal.split = 0.36;
        a.personal.opacity = 94;
        a.personal.frosted = false;
        a.personal.font = 2;
        a.personal.scale = 125;
        a.personal.dark = 1;
        a.personal.tint = 3;
        a.personal.density = 0;
        a.personal.accent = Some([97, 125, 230]);
        a.wallpaper.path = Some("Orbit.ico".into());
        a.personal.show_cloud = false;
        a.personal.folder_layout = Some((2, 169.));
        let expected = a.personal;
        a.release_route = "https://example.org/".into();
        let mut tab = Tab::new(root.clone());
        tab.layout = 2;
        tab.sort = 3;
        tab.reverse = true;
        tab.tile_size = 169.;
        a.folder_views.remember(&tab);
        a.save_prefs();
        drop(a);
        let mut next = App::start(&ctx, vec![HOME.into()], true);
        next.open_history(root.clone());
        assert!(
            next.personal.sidebar_hidden
                && next.personal.opacity == 94
                && next.personal.split == 0.36
        );
        assert_eq!(next.workers, 3);
        assert_eq!(next.personal, expected);
        assert_eq!(next.wallpaper.path.as_deref(), Some(Path::new("Orbit.ico")));
        assert!(!next.personal.show_cloud);
        assert_eq!(next.release_route, "https://example.org/");
        next.tabs[0].pending = Some(111);
        next.tx
            .send(Msg::Listed(111, root.clone(), Nav::Open, Ok(vec![])))
            .unwrap();
        next.process(&ctx);
        let t = &next.tabs[0];
        assert_eq!(
            (t.layout, t.sort, t.reverse, t.tile_size),
            (2, 3, true, 169.)
        );
        drop(next);
        fs::remove_dir_all(root).unwrap();
    }
}
