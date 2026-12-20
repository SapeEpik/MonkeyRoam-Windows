// SPDX-License-Identifier: MPL-2.0
use super::{accent, egui, install_style, Context, Stroke, C};
use std::cell::Cell;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Palette {
    pub graphite: bool,
    pub contrast: bool,
    pub frosted: bool,
    // Blurring app content does not require the desktop compositor to be active.
    pub backdrop: bool,
    pub glass: u8,
    pub opacity: u8,
    pub accent: Option<[u8; 3]>,
    pub dark: u8,
}

// Drawing helpers run on the UI thread, which can paint multiple contexts.
thread_local! {
    static ACTIVE: Cell<Palette> = const { Cell::new(Palette {
        graphite: false,
        contrast: false,
        frosted:false, backdrop:false, glass: 100,
        opacity: 85,accent:None,dark:0,
    }) };
}
pub(super) fn current() -> Palette {
    ACTIVE.get()
}
impl Palette {
    pub fn monkey_home(self) -> bool {
        !self.contrast && self.dark == crate::personalization::MONKEY_HOME
    }
    pub fn strength(self) -> f32 {
        f32::from(self.glass) / 100.
    }
    pub fn veil(self, c: C) -> C {
        if !self.frosted {
            return c;
        }
        C::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (255. - self.strength() * 123.) as u8)
    }
    pub fn layer(self, alpha: u8) -> u8 {
        if self.frosted {
            (alpha as f32 * (1. - self.strength() * 0.59)) as u8
        } else {
            alpha
        }
    }
    pub fn surface(self, tint: C) -> C {
        if self.contrast {
            return C::BLACK;
        }
        let tint = match self.dark {
            1 => tint.lerp_to_gamma(C::BLACK, 0.8),
            2 => tint.lerp_to_gamma(C::from_rgb(58, 62, 69), 0.52),
            crate::personalization::MONKEY_HOME => {
                tint.lerp_to_gamma(C::from_rgb(16, 25, 48), 0.74)
            }
            _ => tint,
        };
        C::from_rgba_unmultiplied(
            tint.r(),
            tint.g(),
            tint.b(),
            if self.frosted {
                (255. - f32::from(100 - self.opacity) * 5.7 * self.strength()).max(85.) as u8
            } else {
                ((u16::from(self.opacity) * 255 + 50) / 100) as u8
            },
        )
    }
}

pub(crate) fn configure(
    ctx: &Context,
    graphite: bool,
    contrast: bool,
    glass: u8,
    opacity: u8,
    accent: Option<[u8; 3]>,
    dark: u8,
) {
    let look = Palette {
        graphite,
        contrast,
        backdrop: !contrast
            && glass > 0
            && ctx.data(|d| {
                d.get_temp::<bool>(egui::Id::new("app-blur"))
                    .unwrap_or_default()
            }),
        frosted: !contrast
            && glass > 0
            && ctx.data(|d| {
                d.get_temp::<bool>(egui::Id::new("desktop-blur"))
                    .unwrap_or_default()
            }),
        glass: glass.min(100),
        opacity: opacity.clamp(40, 100),
        accent,
        dark,
    };
    ACTIVE.set(look);
    // Keep the installed style per context. A steady frame only needs the
    // painter values above, without cloning and replacing the egui style.
    let changed = ctx.data_mut(|data| {
        let id = egui::Id::new("orbit-palette");
        if data.get_temp::<Palette>(id) == Some(look) {
            return false;
        }
        data.insert_temp(id, look);
        true
    });
    if changed {
        install_style(ctx, graphite);
        ctx.request_repaint();
    }
}

pub(super) fn high_contrast(v: &mut egui::Visuals) {
    let focus = Stroke::new(2_f32, accent());
    v.override_text_color = Some(C::WHITE);
    v.window_fill = C::BLACK;
    v.window_stroke = Stroke::new(1.5_f32, C::WHITE);
    v.extreme_bg_color = C::BLACK;
    v.faint_bg_color = C::from_gray(25);
    v.hyperlink_color = accent();
    v.selection.bg_fill = C::from_rgb(0, 62, 117);
    v.selection.stroke = focus;
    for (widget, fill, border) in [
        (
            &mut v.widgets.noninteractive,
            C::BLACK,
            Stroke::new(1_f32, C::from_gray(162)),
        ),
        (
            &mut v.widgets.inactive,
            C::from_gray(24),
            Stroke::new(1_f32, C::from_gray(190)),
        ),
        (&mut v.widgets.hovered, C::from_rgb(15, 52, 86), focus),
        (&mut v.widgets.active, v.selection.bg_fill, focus),
        (&mut v.widgets.open, C::from_gray(44), focus),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = border;
        widget.fg_stroke = Stroke::new(1.5_f32, C::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_material_respects_strength_contrast_and_context() {
        let ctx = Context::default();
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("desktop-blur"), true));
        for graphite in [true, false] {
            let mut last = 255;
            for glass in [0, 20, 50, 100] {
                configure(&ctx, graphite, false, glass, 85, None, 0);
                let look = current();
                let alpha = look.veil(C::BLACK).a();
                assert!(alpha <= last && alpha >= 130);
                assert_eq!(alpha == 255, glass == 0);
                last = alpha;
            }
            assert!(current().layer(212) < 100);
            assert!(current().surface(C::BLACK).a() < 200);
            configure(&ctx, graphite, false, 100, 100, None, 0);
            assert_eq!(current().surface(C::BLACK), C::BLACK);
            configure(&ctx, graphite, true, 100, 40, None, 0);
            assert_eq!(current().veil(C::BLACK), C::BLACK);
            assert_eq!(current().surface(C::WHITE), C::BLACK);
        }
        configure(&Context::default(), false, false, 100, 85, None, 0);
        assert_eq!(current().veil(C::BLACK), C::BLACK);
    }
    #[test]
    fn contrast_overrides_transparency_and_restores_theme() {
        let a = Context::default();
        let b = Context::default();
        configure(&a, true, true, 0, 40, None, 0);
        assert_eq!(super::super::panel().fill, C::BLACK);
        assert_eq!(a.style().visuals.window_fill, C::BLACK);
        assert_eq!(super::super::ink(), C::WHITE);
        configure(&b, false, false, 255, 0, None, 0);
        assert_eq!(current().strength(), 1.);
        assert_eq!(super::super::panel().fill.a(), 102);
        configure(&a, true, true, 0, 40, None, 0);
        assert_eq!(super::super::panel().fill, C::BLACK);
        configure(&a, true, false, 0, 255, None, 0);
        assert_eq!(super::super::panel().fill, super::super::FILE_AREA);
        assert_eq!(a.style().visuals.window_fill, super::super::FILE_AREA);
        configure(&a, false, false, 100, 85, None, 0);
    }
}
