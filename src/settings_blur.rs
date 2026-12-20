// SPDX-License-Identifier: MPL-2.0
//! Frost the already painted MonkeyRoam surface. No desktop capture or CPU readback.
use eframe::{
    egui, egui_glow,
    glow::{self, HasContext},
};

// Only storage is reused. Every pass overwrites the entire target before sampling it.
// eframe paints on the GL thread. Framebuffer names belong to the current context.
struct Level {
    size: (i32, i32),
    fb: glow::Framebuffer,
    rb: glow::Renderbuffer,
}
impl Level {
    fn bytes(&self) -> u64 {
        self.size.0 as u64 * self.size.1 as u64 * 4
    }
    unsafe fn release(self, gl: &glow::Context) {
        gl.delete_framebuffer(self.fb);
        gl.delete_renderbuffer(self.rb);
    }
}
#[derive(Default)]
struct Pool {
    owner: std::sync::Weak<glow::Context>,
    idle: Vec<Level>,
    bytes: u64,
}
thread_local! { static POOL: std::cell::RefCell<Pool> = Default::default(); }
const LIMIT: u64 = 24 * 1024 * 1024;
impl Pool {
    fn take(&mut self, gl: &std::sync::Arc<glow::Context>, size: (i32, i32)) -> Option<Level> {
        if self.owner.as_ptr() != std::sync::Arc::as_ptr(gl) {
            // The previous context owns its objects until it is destroyed.
            *self = Self {
                owner: std::sync::Arc::downgrade(gl),
                ..Default::default()
            };
        }
        let i = self.idle.iter().rposition(|v| v.size == size)?;
        let level = self.idle.remove(i);
        self.bytes -= level.bytes();
        Some(level)
    }
    unsafe fn recycle(&mut self, gl: &glow::Context, level: Level) {
        if level.bytes() > LIMIT {
            level.release(gl);
            return;
        }
        while self.idle.len() >= 40 || self.bytes + level.bytes() > LIMIT {
            let old = self.idle.remove(0);
            self.bytes -= old.bytes();
            old.release(gl);
        }
        self.bytes += level.bytes();
        self.idle.push(level);
    }
}
pub(super) fn shutdown(gl: &glow::Context) {
    POOL.with_borrow_mut(|pool| {
        if std::ptr::eq(pool.owner.as_ptr(), gl) {
            for level in pool.idle.drain(..) {
                unsafe { level.release(gl) }
            }
            pool.bytes = 0;
        }
    })
}

pub(super) fn paint(ui: &egui::Ui, rect: egui::Rect) {
    ui.painter().with_clip_rect(rect).add(callback(rect, 0.));
}

// A menu needs the pixels already painted underneath it, before its tint and text.
// Use a padded local pyramid so small popups do not process the whole window.
pub(crate) fn callback(rect: egui::Rect, radius: f32) -> egui::Shape {
    egui::Shape::Callback(egui::PaintCallback {
        rect,
        callback: std::sync::Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
            let [w, h] = info.screen_size_px;
            if w < 64 || h < 64 {
                return;
            }
            let menu = radius > 0.;
            let vp = info.viewport_in_pixels();
            let clip = info.clip_rect_in_pixels();
            if vp.width_px < 1 || vp.height_px < 1 || clip.width_px < 1 || clip.height_px < 1 {
                return;
            }
            let pad = (28. * info.pixels_per_point).ceil() as i32;
            let (left, bottom, right, top) = if menu {
                (
                    (vp.left_px - pad).max(0),
                    (vp.from_bottom_px - pad).max(0),
                    (vp.left_px + vp.width_px + pad).min(w as i32),
                    (vp.from_bottom_px + vp.height_px + pad).min(h as i32),
                )
            } else {
                (0, 0, w as i32, h as i32)
            };
            let gl = painter.gl();
            // The callback runs on eframe's current GL context. Preserve both framebuffer
            // bindings, the renderbuffer and the scissor state even on allocation failure.
            unsafe {
                let read = gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
                let draw = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
                let buffer = gl.get_parameter_renderbuffer(glow::RENDERBUFFER_BINDING);
                let scissor = gl.is_enabled(glow::SCISSOR_TEST);
                gl.disable(glow::SCISSOR_TEST);
                let mut levels = [const { None }; 6];
                let mut src = draw;
                let (mut x, mut y) = (right - left, top - bottom);
                let (mut ox, mut oy) = (left, bottom);
                let passes = if menu {
                    if info.pixels_per_point >= 1.35 {
                        5
                    } else {
                        4
                    }
                } else if info.pixels_per_point >= 1.35 {
                    6
                } else {
                    5
                };
                for slot in levels.iter_mut().take(passes) {
                    let (nx, ny) = ((x / 2).max(1), (y / 2).max(1));
                    let size = (nx, ny);
                    let level =
                        if let Some(level) = POOL.with_borrow_mut(|pool| pool.take(gl, size)) {
                            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(level.fb));
                            level
                        } else {
                            let Ok(fb) = gl.create_framebuffer() else {
                                break;
                            };
                            let Ok(rb) = gl.create_renderbuffer() else {
                                gl.delete_framebuffer(fb);
                                break;
                            };
                            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(rb));
                            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, nx, ny);
                            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(fb));
                            gl.framebuffer_renderbuffer(
                                glow::DRAW_FRAMEBUFFER,
                                glow::COLOR_ATTACHMENT0,
                                glow::RENDERBUFFER,
                                Some(rb),
                            );
                            let level = Level { fb, rb, size };
                            if gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER)
                                != glow::FRAMEBUFFER_COMPLETE
                            {
                                level.release(gl);
                                break;
                            }
                            level
                        };
                    let fb = level.fb;
                    *slot = Some(level);
                    gl.bind_framebuffer(glow::READ_FRAMEBUFFER, src);
                    gl.blit_framebuffer(
                        ox,
                        oy,
                        ox + x,
                        oy + y,
                        0,
                        0,
                        nx,
                        ny,
                        glow::COLOR_BUFFER_BIT,
                        glow::LINEAR,
                    );
                    src = Some(fb);
                    ox = 0;
                    oy = 0;
                    x = nx;
                    y = ny;
                }
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, draw);
                if src != draw {
                    gl.enable(glow::SCISSOR_TEST);
                    gl.bind_framebuffer(glow::READ_FRAMEBUFFER, src);
                    let blit = || {
                        gl.blit_framebuffer(
                            0,
                            0,
                            x,
                            y,
                            left,
                            bottom,
                            right,
                            top,
                            glow::COLOR_BUFFER_BIT,
                            glow::LINEAR,
                        )
                    };
                    if menu {
                        // All bands sample the same source mapping, avoiding seams.
                        let radius = (radius * info.pixels_per_point).round() as i32;
                        bands(vp.width_px, vp.height_px, radius, |inset, row, rows| {
                            let l = (vp.left_px + inset).max(clip.left_px);
                            let r = (vp.left_px + vp.width_px - inset)
                                .min(clip.left_px + clip.width_px);
                            let b = (vp.from_bottom_px + row).max(clip.from_bottom_px);
                            let t = (vp.from_bottom_px + row + rows)
                                .min(clip.from_bottom_px + clip.height_px);
                            if r > l && t > b {
                                gl.scissor(l, b, r - l, t - b);
                                blit()
                            }
                        });
                        gl.scissor(
                            clip.left_px,
                            clip.from_bottom_px,
                            clip.width_px,
                            clip.height_px,
                        );
                    } else {
                        blit()
                    }
                    if !scissor {
                        gl.disable(glow::SCISSOR_TEST)
                    }
                }
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, read);
                gl.bind_renderbuffer(glow::RENDERBUFFER, buffer);
                if scissor {
                    gl.enable(glow::SCISSOR_TEST)
                }
                POOL.with_borrow_mut(|pool| {
                    for level in levels.into_iter().flatten() {
                        pool.recycle(gl, level)
                    }
                });
            }
        })),
    })
}

// Merge adjacent scanlines with the same inset into one scissor operation.
fn bands(width: i32, height: i32, radius: i32, mut emit: impl FnMut(i32, i32, i32)) {
    let r = radius.min(width / 2).min(height / 2);
    let mut start = 0;
    let mut inset = r;
    for y in 0..=r {
        let dy = (r - y) as f32 - 0.5;
        let next = if y == r {
            0
        } else {
            (r as f32 - ((r * r) as f32 - dy * dy).sqrt()).round() as i32
        };
        if next != inset {
            if y > start {
                emit(inset, start, y - start);
                emit(inset, height - y, y - start)
            }
            start = y;
            inset = next;
        }
    }
    emit(0, start, height - 2 * start);
}

#[test]
fn rounded_blur_has_no_gaps_or_square_corners() {
    for (w, h, r) in [(356, 67, 18), (712, 900, 36), (5, 4, 18), (280, 380, 0)] {
        let mut rows = vec![None; h as usize];
        bands(w, h, r, |x, y, n| {
            assert!(x >= 0 && 2 * x < w);
            for row in &mut rows[y as usize..(y + n) as usize] {
                assert!(row.replace(x).is_none())
            }
        });
        assert!(rows.iter().all(Option::is_some));
        assert!(rows.iter().eq(rows.iter().rev()));
        assert_eq!(rows[h as usize / 2], Some(0));
        if r > 0 {
            assert!(rows[0].unwrap() > 0)
        }
    }
}
