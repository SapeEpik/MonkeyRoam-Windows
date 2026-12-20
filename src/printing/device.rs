// SPDX-License-Identifier: MPL-2.0
//! Windows queues and GDI jobs. All driver calls stay on the print worker.
use super::*;
mod settings;
pub(super) use settings::{Options, Profile, Sides};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Graphics::{Gdi::*, Printing::*},
    Storage::Xps::*,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn failure(action: &str) -> String {
    format!("{action}. {}", std::io::Error::last_os_error())
}

pub(super) fn queues() -> Result<(Vec<String>, String), String> {
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let (mut bytes, mut count) = (0, 0);
    unsafe {
        EnumPrintersW(flags, null(), 4, null_mut(), 0, &mut bytes, &mut count);
        if bytes == 0 {
            return Err("No printers found. Add a printer in Windows Settings.".into());
        }
        // Allocate aligned storage for the driver records and trailing UTF-16 names.
        let mut buf = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        let base = buf.as_mut_ptr().cast();
        if EnumPrintersW(flags, null(), 4, base, bytes, &mut bytes, &mut count) == 0 {
            return Err(failure("Cannot list printers"));
        }
        let mut names = Vec::new();
        for row in std::slice::from_raw_parts(base.cast::<PRINTER_INFO_4W>(), count as usize) {
            if !row.pPrinterName.is_null() {
                names.push(
                    windows::core::PCWSTR(row.pPrinterName)
                        .to_string()
                        .map_err(|e| e.to_string())?,
                );
            }
        }
        names.sort();
        names.dedup();
        let mut default = [0u16; 1024];
        let mut size = default.len() as u32;
        let name = if GetDefaultPrinterW(default.as_mut_ptr(), &mut size) != 0 {
            String::from_utf16_lossy(&default[..size.saturating_sub(1) as usize])
        } else {
            String::new()
        };
        Ok((names, name))
    }
}
pub(super) struct Plan<'a> {
    pub pages: &'a [u32],
    pub copies: u32,
    pub layout: Layout,
}
pub(super) struct Device {
    dc: HDC,
    w: i32,
    h: i32,

    pub profile: Profile,
}
impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.dc);
        }
    }
}
struct Job(HDC);
impl Drop for Job {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                AbortDoc(self.0);
            }
        }
    }
}
impl Device {
    pub fn new(name: &str, choice: Option<Options>) -> Result<Self, String> {
        let printer = wide(name);
        let (mode, mut profile) = settings::configure(&printer, choice)?;
        unsafe {
            let dc = CreateDCW(
                wide("WINSPOOL").as_ptr(),
                printer.as_ptr(),
                null(),
                mode.as_ptr().cast(),
            );
            if dc.is_null() {
                return Err(failure("Cannot connect to printer"));
            }
            let caps = |i: u32| GetDeviceCaps(dc, i as i32);
            let (w, h, x, y) = (
                caps(HORZRES),
                caps(VERTRES),
                caps(LOGPIXELSX),
                caps(LOGPIXELSY),
            );
            if w.min(h).min(x).min(y) <= 0 {
                DeleteDC(dc);
                return Err("Printer returned an invalid paper size.".into());
            }
            let pw = caps(PHYSICALWIDTH).max(w) as f32;
            let ph = caps(PHYSICALHEIGHT).max(h) as f32;
            profile.mm = [25.4 * pw / x as f32, 25.4 * ph / y as f32];
            profile.printable = [
                caps(PHYSICALOFFSETX) as f32 / pw,
                caps(PHYSICALOFFSETY) as f32 / ph,
                w as f32 / pw,
                h as f32 / ph,
            ];
            Ok(Self { profile, dc, w, h })
        }
    }
    pub fn print(
        &self,
        title: &str,
        plan: Plan<'_>,
        docs: &Documents,
        output: Option<&str>,
        mut progress: impl FnMut(usize) -> bool,
    ) -> Result<(), String> {
        let Plan {
            pages,
            copies,
            layout,
        } = plan;
        layout.cell(&self.profile, 0)?;
        let name = wide(title);
        let file = output.map(wide);
        let info = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: name.as_ptr(),
            lpszOutput: file.as_ref().map_or(null(), |p| p.as_ptr()),
            ..Default::default()
        };
        if unsafe { StartDocW(self.dc, &info) } <= 0 {
            return Err(failure("Print cancelled or printer unavailable"));
        }
        let mut job = Job(self.dc);
        let sides = layout.side_count(pages.len());
        let mut done = 0;
        for copy in 0..copies {
            if copy > 0
                && needs_blank(self.profile.options.sides, sides)
                && unsafe { StartPage(self.dc) <= 0 || EndPage(self.dc) <= 0 }
            {
                return Err(failure("Cannot separate copies"));
            }
            for group in pages.chunks(layout.per) {
                if unsafe { StartPage(self.dc) <= 0 } {
                    return Err(failure("Cannot start page"));
                }
                for (index, &n) in group.iter().enumerate() {
                    if !progress(done) {
                        return Err("Printing stopped. Pages already sent may still print.".into());
                    }
                    let placement = layout.place(&self.profile, index, docs.size_mm(n)?)?;
                    let mut page = docs.page(n, 2400)?;
                    if !self.profile.options.color {
                        monochrome(&mut page);
                    }
                    self.draw(&page, placement)?;
                    done += 1;
                }
                if unsafe { EndPage(self.dc) <= 0 } {
                    return Err(failure("Could not send page"));
                }
            }
        }
        if unsafe { EndDoc(self.dc) } <= 0 {
            return Err(failure("Could not finish print job"));
        }
        job.0 = null_mut();
        Ok(())
    }
    fn draw(&self, page: &ColorImage, placement: layout::Placement) -> Result<(), String> {
        let [w, h] = page.size.map(|n| n as i32);
        let pixels =
            egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(self.w as f32, self.h as f32));
        let target = egui::emath::RectTransform::from_to(self.profile.printable_mm(), pixels)
            .transform_rect(placement.target);
        let crop = placement.uv;
        let dx = target.left().round() as i32;
        let dy = target.top().round() as i32;
        let sx = (crop.left() * w as f32).round() as i32;
        let sy = (crop.top() * h as f32).round() as i32;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let pixels: Vec<[u8; 4]> = page
            .pixels
            .iter()
            .map(|p| {
                let white = 255 - p.a();
                [
                    p.b().saturating_add(white),
                    p.g().saturating_add(white),
                    p.r().saturating_add(white),
                    0,
                ]
            })
            .collect();
        unsafe {
            SetStretchBltMode(self.dc, HALFTONE);
            SetBrushOrgEx(self.dc, 0, 0, null_mut());
            if StretchDIBits(
                self.dc,
                dx,
                dy,
                (target.right().round() as i32 - dx).max(1),
                (target.bottom().round() as i32 - dy).max(1),
                sx,
                sy,
                ((crop.right() * w as f32).round() as i32 - sx).max(1),
                ((crop.bottom() * h as f32).round() as i32 - sy).max(1),
                pixels.as_ptr().cast(),
                &bmi,
                DIB_RGB_COLORS,
                SRCCOPY,
            ) <= 0
            {
                return Err(failure("Printer rejected page"));
            }
        }
        Ok(())
    }
}
