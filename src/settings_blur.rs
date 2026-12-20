// SPDX-License-Identifier: MPL-2.0
//! Frost the already painted Orbit surface. No desktop capture or CPU readback.
use eframe::{
    egui, egui_glow,
    glow::{self, HasContext},
};
pub(super) fn paint(ui: &egui::Ui) {
    let rect = ui.ctx().screen_rect();
    ui.painter().with_clip_rect(rect).add(egui::PaintCallback {
        rect,
        callback: std::sync::Arc::new(egui_glow::CallbackFn::new(|info, painter| {
            let [w, h] = info.screen_size_px;
            if w < 64 || h < 64 {
                return;
            }
            let gl = painter.gl();
            // The callback runs on eframe's current GL context. Preserve both framebuffer
            // bindings, the renderbuffer and the scissor state even on allocation failure.
            unsafe {
                let read = gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
                let draw = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
                let buffer = gl.get_parameter_renderbuffer(glow::RENDERBUFFER_BINDING);
                let scissor = gl.is_enabled(glow::SCISSOR_TEST);
                gl.disable(glow::SCISSOR_TEST);
                let mut levels = Vec::new();
                let mut src = draw;
                let (mut x, mut y) = (w as i32, h as i32);
                let passes = if info.pixels_per_point >= 1.35 { 6 } else { 5 };
                for _ in 0..passes {
                    let Ok(fb) = gl.create_framebuffer() else {
                        break;
                    };
                    let Ok(rb) = gl.create_renderbuffer() else {
                        gl.delete_framebuffer(fb);
                        break;
                    };
                    levels.push((fb, rb));
                    let (nx, ny) = ((x / 2).max(1), (y / 2).max(1));
                    gl.bind_renderbuffer(glow::RENDERBUFFER, Some(rb));
                    gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, nx, ny);
                    gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(fb));
                    gl.framebuffer_renderbuffer(
                        glow::DRAW_FRAMEBUFFER,
                        glow::COLOR_ATTACHMENT0,
                        glow::RENDERBUFFER,
                        Some(rb),
                    );
                    if gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER)
                        != glow::FRAMEBUFFER_COMPLETE
                    {
                        break;
                    }
                    gl.bind_framebuffer(glow::READ_FRAMEBUFFER, src);
                    gl.blit_framebuffer(
                        0,
                        0,
                        x,
                        y,
                        0,
                        0,
                        nx,
                        ny,
                        glow::COLOR_BUFFER_BIT,
                        glow::LINEAR,
                    );
                    src = Some(fb);
                    x = nx;
                    y = ny;
                }
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, draw);
                if src != draw {
                    gl.bind_framebuffer(glow::READ_FRAMEBUFFER, src);
                    gl.blit_framebuffer(
                        0,
                        0,
                        x,
                        y,
                        0,
                        0,
                        w as i32,
                        h as i32,
                        glow::COLOR_BUFFER_BIT,
                        glow::LINEAR,
                    );
                }
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, read);
                gl.bind_renderbuffer(glow::RENDERBUFFER, buffer);
                if scissor {
                    gl.enable(glow::SCISSOR_TEST)
                }
                for (fb, rb) in levels {
                    gl.delete_framebuffer(fb);
                    gl.delete_renderbuffer(rb);
                }
            }
        })),
    });
}
