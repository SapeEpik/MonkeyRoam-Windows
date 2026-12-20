// SPDX-License-Identifier: MPL-2.0
//! Selection-scoped playback. Native handles stay on an MTA worker.
#[path = "video_frames.rs"]
mod frames;
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::HSTRING,
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{Core::MediaSource, Playback::MediaPlayer},
    Storage::StorageFile,
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};
const SECOND: f64 = 10_000_000.;
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}
struct Native(MediaPlayer);
impl Drop for Native {
    fn drop(&mut self) {
        let _ = self.0.Pause();
        let _ = self.0.Close();
    }
}
#[derive(Default)]
struct State {
    play: bool,
    volume: f64,
    seek: Option<f64>,
    position: f64,
    duration: f64,
    can_seek: bool,
    frame: Option<egui::ColorImage>,
    failed: bool,
    ended: bool,
    #[cfg(test)]
    actual_volume: f64,
}
type Shared = Arc<Mutex<State>>;
pub(crate) struct Player {
    shared: Shared,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
    texture: Option<egui::TextureHandle>,
    drag: Option<f64>,
    unmute: f64,
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = &self.handle {
            h.thread().unpark()
        }
    }
}
impl Player {
    pub fn start(path: PathBuf, volume: f64) -> Self {
        let shared = Arc::new(Mutex::new(State {
            volume,
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (s, end) = (shared.clone(), stop.clone());
        let handle = thread::Builder::new()
            .name("Orbit playback".into())
            .spawn(move || {
                if let Err(e) = run(&path, &s, &end) {
                    #[cfg(test)]
                    eprintln!("player: {e}");
                    let _ = e;
                    s.lock().unwrap().failed = true;
                }
            })
            .ok();
        if handle.is_none() {
            shared.lock().unwrap().failed = true
        }
        Self {
            shared,
            stop,
            handle,
            texture: None,
            drag: None,
            unmute: 0.65,
        }
    }
}
fn run(path: &Path, shared: &Shared, stop: &AtomicBool) -> Result<(), Box<dyn std::error::Error>> {
    if !crate::desktop::local_file(path) {
        return Err("Only local files can play inline".into());
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apt = Apartment;
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.get()?;
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let source = MediaSource::CreateFromStorageFile(&file)?;
    let native = Native(MediaPlayer::new()?);
    let p = &native.0;
    p.SetAutoPlay(false)?;
    p.CommandManager()?.SetIsEnabled(false)?;
    let music = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(crate::music::supports);
    if !music {
        p.SetIsVideoFrameServerEnabled(true)?
    }
    let fresh = Arc::new(AtomicBool::new(false));
    let flag = fresh.clone();
    p.VideoFrameAvailable(&TypedEventHandler::new(move |_, _| {
        flag.store(true, Ordering::Release);
        Ok(())
    }))?;
    let fail = shared.clone();
    p.MediaFailed(&TypedEventHandler::new(move |_, _| {
        fail.lock().unwrap().failed = true;
        Ok(())
    }))?;
    let finished = Arc::new(AtomicBool::new(false));
    let end = finished.clone();
    p.MediaEnded(&TypedEventHandler::new(move |_, _| {
        end.store(true, Ordering::Release);
        Ok(())
    }))?;
    let session = p.PlaybackSession()?;
    let mut volume = shared.lock().unwrap().volume;
    p.SetVolume(volume)?;
    p.SetSource(&source)?;
    let mut frames = None;
    let mut playing = false;
    let mut last = Instant::now();
    let mut waiting = Instant::now();
    let mut received = false;
    while !stop.load(Ordering::Acquire) {
        let (play, seek, vol) = {
            let mut s = shared.lock().unwrap();
            if s.failed {
                break;
            }
            // Publish Replay only after the worker knows the native player stopped.
            if finished.swap(false, Ordering::AcqRel) {
                playing = false;
                s.play = false;
                s.ended = true;
            }
            (s.play, s.seek.take(), s.volume)
        };
        if volume != vol {
            p.SetVolume(vol)?;
            volume = vol;
        }
        if let Some(t) = seek {
            session.SetPosition(TimeSpan {
                Duration: (t * SECOND) as i64,
            })?;
        }
        if play != playing {
            if play {
                waiting = Instant::now();
                received = false;
                p.Play()?
            } else {
                p.Pause()?
            }
            playing = play;
        }
        let duration = session.NaturalDuration()?.Duration as f64 / SECOND;
        let position = session.Position()?.Duration as f64 / SECOND;
        let can_seek = session.CanSeek()?;
        let mut frame = None;
        if !music && fresh.load(Ordering::Acquire) && last.elapsed() >= Duration::from_millis(28) {
            let (w, h) = (session.NaturalVideoWidth()?, session.NaturalVideoHeight()?);
            if w > 0 && h > 0 {
                fresh.store(false, Ordering::Release);
                if frames.is_none() {
                    frames = Some(frames::Frames::new(w, h)?)
                }
                frame = Some(frames.as_ref().unwrap().read(p)?);
                received = true;
                last = Instant::now();
            }
        }
        if (!music && !received && playing || duration <= 0.)
            && waiting.elapsed() > Duration::from_secs(12)
        {
            return Err("Media timed out".into());
        }
        #[cfg(test)]
        let actual = p.Volume()?;
        {
            let mut s = shared.lock().unwrap();
            s.duration = duration.max(0.);
            s.can_seek = can_seek;
            s.position = if s.ended {
                s.duration
            } else {
                position.max(0.)
            };
            if frame.is_some() {
                s.frame = frame
            }
            #[cfg(test)]
            {
                s.actual_volume = actual;
            }
        }
        thread::park_timeout(Duration::from_millis(if playing && !music {
            6
        } else if duration > 0. && seek.is_none() {
            150
        } else {
            40
        }));
    }
    Ok(())
}

fn clock(t: f64) -> String {
    let n = t.max(0.) as u64;
    if n >= 3600 {
        format!("{}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60)
    } else {
        format!("{}:{:02}", n / 60, n % 60)
    }
}
fn button(ui: &mut egui::Ui, glyph: &str, label: &str, primary: bool) -> bool {
    let (r, response) = ui.allocate_exact_size(egui::vec2(30., 30.), egui::Sense::click());
    let hot = response.hovered() || response.has_focus();
    let accent = crate::view::accent();
    if primary || hot {
        ui.painter().circle_filled(
            r.center(),
            if hot { 15. } else { 14. },
            if primary {
                accent
            } else {
                egui::Color32::from_white_alpha(26)
            },
        );
    }
    crate::view::symbol(
        ui,
        r.center(),
        glyph,
        16.,
        if primary && accent.g() as u16 * 2 + accent.r() as u16 > 380 {
            egui::Color32::from_rgb(16, 19, 30)
        } else {
            crate::view::ink()
        },
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
        .clicked()
}
impl Player {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        poster: Option<&egui::TextureHandle>,
        saved: &mut Option<f64>,
        song: Option<&crate::music::Song>,
    ) {
        let (play, ended, failed, duration, position, can_seek, mut volume, img) = {
            let mut s = self.shared.lock().unwrap();
            (
                s.play,
                s.ended,
                s.failed,
                s.duration,
                s.position,
                s.can_seek,
                s.volume,
                s.frame.take(),
            )
        };
        if let Some(img) = img {
            if let Some(tex) = self.texture.as_mut() {
                tex.set(img, Default::default())
            } else {
                self.texture = Some(
                    ui.ctx()
                        .load_texture("Orbit video", img, Default::default()),
                )
            }
        }
        let ready = duration > 0. && !failed;
        let mut toggle = false;
        let width = ui.available_width().max(1.);
        let tex = self.texture.as_ref().or(poster);
        if let Some(song) = song {
            toggle |= crate::music::artwork(ui, song, poster, width)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(if play { "Pause" } else { "Play" })
                .clicked();
        }
        let size = tex.map(|t| t.size_vec2()).unwrap_or(egui::vec2(16., 9.));
        let scale = (width / size.x).min((ui.available_height() - 120.).max(80.) / size.y);
        if song.is_none() {
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(width, size.y * scale), egui::Sense::click());
            ui.painter().rect_filled(rect, 9., egui::Color32::BLACK);
            if let Some(t) = tex {
                egui::Image::new(t).corner_radius(9).paint_at(
                    ui,
                    egui::Rect::from_center_size(rect.center(), size * scale),
                );
            }
            toggle |= response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(if play { "Pause" } else { "Play" })
                .clicked();
        }
        if failed {
            ui.weak("Playback unavailable. Check the local file and installed Windows codecs.");
            return;
        }
        if !ready {
            ui.horizontal(|ui| {
                crate::progress::busy(ui);
                ui.weak("Opening media…");
            });
            ui.ctx().request_repaint_after(Duration::from_millis(55));
            return;
        }
        let title = if play {
            "Pause"
        } else if ended {
            "Replay"
        } else {
            "Play"
        };

        ui.add_space(3.);
        let mut seek = None;
        let original = volume;
        egui::Frame::new()
            .fill(egui::Color32::from_black_alpha(65))
            .corner_radius(10)
            .inner_margin(7)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(4., 3.);
                ui.spacing_mut().interact_size.y = 17.;
                ui.visuals_mut().selection.bg_fill = crate::view::accent();
                ui.style_mut().spacing.slider_width = ui.available_width();
                let mut time = self.drag.unwrap_or(position).clamp(0., duration);
                let bar = ui
                    .add_enabled(
                        can_seek,
                        egui::Slider::new(&mut time, 0.0..=duration)
                            .show_value(false)
                            .trailing_fill(true)
                            .smart_aim(false),
                    )
                    .on_hover_text("Seek");
                if bar.dragged() {
                    self.drag = Some(time)
                } else if bar.drag_stopped() || bar.changed() {
                    seek = Some(time);
                    self.drag = None
                }
                ui.horizontal(|ui| {
                    toggle |= button(
                        ui,
                        if play {
                            "\u{e769}"
                        } else if ended {
                            "\u{e72c}"
                        } else {
                            "\u{e768}"
                        },
                        title,
                        true,
                    );
                    ui.add_space(3.);
                    ui.label(egui::RichText::new(clock(time)).strong().size(13.));
                    ui.weak(format!("/ {}", clock(duration)));
                });
                ui.horizontal(|ui| {
                    if button(
                        ui,
                        if volume == 0. { "\u{e74f}" } else { "\u{e767}" },
                        if volume == 0. { "Unmute" } else { "Mute" },
                        false,
                    ) {
                        if volume > 0. {
                            self.unmute = volume;
                            volume = 0.
                        } else {
                            volume = self.unmute
                        }
                    }
                    ui.spacing_mut().slider_width = (ui.available_width() - 43.).max(24.);
                    ui.add(
                        egui::Slider::new(&mut volume, 0.0..=1.)
                            .show_value(false)
                            .trailing_fill(true),
                    )
                    .on_hover_text("Playback volume");
                    ui.small(format!("{:.0}%", volume * 100.));
                });
            });
        if toggle || seek.is_some() || volume != original {
            let mut s = self.shared.lock().unwrap();
            if toggle {
                s.play = !play;
                if ended {
                    seek = Some(0.)
                }
            }
            if let Some(t) = seek {
                s.seek = Some(t);
                s.ended = false;
                s.position = t;
            }
            s.volume = volume;
            *saved = Some(volume);
            if let Some(h) = &self.handle {
                h.thread().unpark()
            }
            ui.ctx().request_repaint();
        }
        ui.ctx()
            .request_repaint_after(Duration::from_millis(if play && song.is_none() {
                16
            } else {
                150
            }));
    }
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub(crate) fn verify_device_video(path: &Path) {
        let mut p = Player::start(path.to_owned(), 0.);
        let s = p.shared.clone();
        wait(&s, |d| {
            d.duration > 0.6 && d.can_seek && d.actual_volume == 0.
        });
        s.lock().unwrap().play = true;
        wait(&s, |d| d.position > 0.11 && d.frame.is_some());
        let first = s.lock().unwrap().frame.take().unwrap();
        wait(&s, |d| {
            d.position > 0.33 && d.frame.as_ref().is_some_and(|im| im.pixels != first.pixels)
        });
        s.lock().unwrap().play = false;
        thread::sleep(Duration::from_millis(150));
        let stopped = s.lock().unwrap().position;
        thread::sleep(Duration::from_millis(170));
        assert!((s.lock().unwrap().position - stopped).abs() < 0.08);
        let target = s.lock().unwrap().duration * 0.55;
        s.lock().unwrap().seek = Some(target);
        wait(&s, |d| (d.position - target).abs() < 0.25);
        let h = p.handle.take().unwrap();
        drop(p);
        h.join().unwrap();
        println!("Native player decoded moving frames, paused and sought with volume zero.");
    }
    #[test]
    fn controls_and_selection_cleanup() {
        use egui::{vec2, Event, PointerButton, Pos2, Rect, Shape};
        assert_eq!(clock(3661.), "1:01:01");
        for audio in [false, true] {
            let song = audio.then(crate::music::Song::default);
            for width in [164., 234., 480.] {
                let ctx = egui::Context::default();
                crate::view::theme(&ctx);
                let mut app = crate::App::start(&ctx, vec![crate::HOME.into()], true);
                let stop = Arc::new(AtomicBool::new(false));
                let shared = Arc::new(Mutex::new(State {
                    volume: 0.6,
                    duration: 90.,
                    can_seek: true,
                    ..Default::default()
                }));
                let mut player = Player {
                    shared: shared.clone(),
                    stop: stop.clone(),
                    handle: None,
                    texture: None,
                    drag: None,
                    unmute: 0.65,
                };
                let mut saved = None;
                let mut draw = |events| {
                    ctx.run(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 420.))),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default()
                                .show(ctx, |ui| player.show(ui, None, &mut saved, song.as_ref()));
                        },
                    )
                };
                draw(vec![]);
                let out = draw(vec![]);
                let at = |label: &str| {
                    out.shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            Shape::Text(t) if t.galley.text() == label => {
                                Some(t.pos + t.galley.size() * 0.5)
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("missing {label}"))
                };
                let play = at("\u{e768}");
                let sound = at("\u{e767}");
                assert!(at("60%").x < width);
                let mut click = |pos| {
                    for pressed in [true, false] {
                        draw(vec![
                            Event::PointerMoved(pos),
                            Event::PointerButton {
                                pos,
                                button: PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ]);
                    }
                };
                click(play);
                assert!(shared.lock().unwrap().play);
                click(play);
                assert!(!shared.lock().unwrap().play);
                click(sound);
                assert_eq!(shared.lock().unwrap().volume, 0.);
                click(sound);
                assert_eq!(shared.lock().unwrap().volume, 0.6);
                click(egui::pos2(width * 0.68, play.y - 27.));
                assert!(shared.lock().unwrap().seek.is_some_and(|s| s > 45.));
                click(egui::pos2(width * 0.4, sound.y));
                assert!(shared.lock().unwrap().volume < 0.6);
                app.look.player = Some(player);
                app.viewed = Some(("before.mp4".into(), 1));
                app.sync_preview(&ctx);
                assert!(stop.load(Ordering::Acquire));
            }
        }
    }
    #[track_caller]
    fn wait(s: &Shared, check: impl Fn(&mut State) -> bool) {
        let start = Instant::now();
        loop {
            {
                let mut data = s.lock().unwrap();
                assert!(!data.failed, "player failed");
                if check(&mut data) {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(8),
                    "timeout position {} duration {} seekable {} play {}",
                    data.position,
                    data.duration,
                    data.can_seek,
                    data.play
                );
            }
            thread::sleep(Duration::from_millis(12));
        }
    }
    #[test]
    #[ignore = "requires local tagged MP3 and untagged FLAC fixtures"]
    fn music_playback() {
        let Some(file) = std::env::var_os("ORBIT_MUSIC_TEST") else {
            return;
        };
        let file = PathBuf::from(file);
        crate::music::verify(&file);
        for path in [file.clone(), file.with_file_name("Untitled.flac")] {
            assert!(matches!(
                crate::preview::preview(&path),
                Ok(crate::preview::Preview::Music(..))
            ));
            let mut p = Player::start(path, 0.);
            let s = p.shared.clone();
            wait(&s, |d| d.duration > 6.9 && d.can_seek);
            {
                let mut d = s.lock().unwrap();
                assert!(!d.play);
                d.volume = 0.25;
            }
            wait(&s, |d| (d.actual_volume - 0.25).abs() < 0.001);
            {
                let mut d = s.lock().unwrap();
                d.volume = 0.;
                d.play = true;
            }
            wait(&s, |d| d.position > 0.3 && d.actual_volume == 0.);
            s.lock().unwrap().play = false;
            thread::sleep(Duration::from_millis(330));
            let pos = s.lock().unwrap().position;
            thread::sleep(Duration::from_millis(250));
            assert!((s.lock().unwrap().position - pos).abs() < 0.06);
            {
                let mut d = s.lock().unwrap();
                d.seek = Some(6.4);
                d.play = true;
            }
            wait(&s, |d| d.ended && !d.play);
            {
                let mut d = s.lock().unwrap();
                d.seek = Some(0.);
                d.ended = false;
                d.play = true;
            }
            wait(&s, |d| d.position > 0.1 && d.position < 1.);
            let h = p.handle.take().unwrap();
            drop(p);
            h.join().unwrap();
        }
    }
    #[test]
    #[ignore = "requires local six-second video fixture and Windows media stack"]
    fn native_playback() {
        let Some(path) = std::env::var_os("ORBIT_PLAYBACK_TEST") else {
            return;
        };
        let mut p = Player::start(path.into(), 0.);
        let s = p.shared.clone();
        wait(&s, |d| d.duration > 5.9 && d.can_seek);
        {
            let mut d = s.lock().unwrap();
            assert!(!d.play);
            d.volume = 0.36;
        }
        wait(&s, |d| (d.actual_volume - 0.36).abs() < 0.001);
        s.lock().unwrap().volume = 0.;
        wait(&s, |d| d.actual_volume == 0.);
        s.lock().unwrap().play = true;
        wait(&s, |d| d.position > 0.14 && d.frame.is_some());
        let first = s.lock().unwrap().frame.take().unwrap();
        assert!(first.pixels.iter().any(|c| c != &first.pixels[0]));
        wait(&s, |d| {
            d.position > 0.46 && d.frame.as_ref().is_some_and(|im| im.pixels != first.pixels)
        });
        s.lock().unwrap().play = false;
        thread::sleep(Duration::from_millis(160));
        let paused = s.lock().unwrap().position;
        thread::sleep(Duration::from_millis(210));
        assert!((s.lock().unwrap().position - paused).abs() < 0.06);
        s.lock().unwrap().seek = Some(4.);
        wait(&s, |d| (d.position - 4.).abs() < 0.2);
        {
            let mut d = s.lock().unwrap();
            d.seek = Some(5.5);
            d.play = true;
        }
        wait(&s, |d| d.ended && !d.play);
        {
            let mut d = s.lock().unwrap();
            d.seek = Some(0.);
            d.ended = false;
            d.play = true;
        }
        wait(&s, |d| d.position > 0.1 && d.position < 1.);
        let h = p.handle.take().unwrap();
        drop(p);
        h.join().unwrap();
    }
}
