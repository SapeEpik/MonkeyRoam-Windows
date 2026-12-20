// SPDX-License-Identifier: MPL-2.0
//! Merge job preferences with a driver-owned DEVMODE, including its private tail.
//! No changes are written to the system printer defaults.
use super::*;

struct Queue(PRINTER_HANDLE);
impl Drop for Queue {
    fn drop(&mut self) {
        unsafe {
            ClosePrinter(self.0);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub paper: i16,
    pub landscape: bool,
    pub color: bool,
    pub sides: Sides,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Sides {
    #[default]
    Single,
    Long,
    Short,
}
impl Sides {
    pub fn duplex(self) -> bool {
        self != Self::Single
    }
    fn code(self) -> i16 {
        match self {
            Self::Single => DMDUP_SIMPLEX,
            Self::Long => DMDUP_VERTICAL,
            Self::Short => DMDUP_HORIZONTAL,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Single => "One-sided",
            Self::Long => "Two-sided · Long edge",
            Self::Short => "Two-sided · Short edge",
        }
    }
}
#[derive(Clone, Debug)]
pub(crate) struct Profile {
    pub options: Options,
    pub papers: Vec<(i16, String)>,
    pub rotate: bool,
    pub color: bool,
    pub duplex: bool,
    pub mm: [f32; 2],
    pub printable: [f32; 4],
}
impl Profile {
    pub fn paper_name(&self) -> &str {
        self.papers
            .iter()
            .find(|v| v.0 == self.options.paper)
            .map_or("Printer default", |p| &p.1)
    }
}
pub(super) fn configure(
    name: &[u16],
    choice: Option<Options>,
) -> Result<(Vec<usize>, Profile), String> {
    unsafe {
        let mut handle = PRINTER_HANDLE::default();
        if OpenPrinterW(name.as_ptr(), &mut handle, null()) == 0 {
            return Err(failure("Cannot open printer"));
        }
        let queue = Queue(handle);
        let props = |out, input, flags| {
            DocumentPropertiesW(null_mut(), queue.0, name.as_ptr(), out, input, flags)
        };
        let bytes = props(null_mut(), null(), 0);
        if !(size_of::<DEVMODEW>() as i32..=16_777_216).contains(&bytes) {
            return Err("Printer settings unavailable.".into());
        }
        let mut buf = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        let raw = buf.as_mut_ptr().cast::<DEVMODEW>();
        if props(raw, null(), DM_OUT_BUFFER) != 1 {
            return Err(failure("Could not read printer settings"));
        }
        let caps = |key, ptr| DeviceCapabilitiesW(name.as_ptr(), null(), key, ptr, raw);
        let has = |field| (*raw).dmFields & field != 0;
        let rotate = has(DM_ORIENTATION) && caps(DC_ORIENTATION, null_mut()) > 0;
        let color = caps(DC_COLORDEVICE, null_mut()) == 1;
        let duplex = has(DM_DUPLEX) && caps(DC_DUPLEX, null_mut()) == 1;
        let mut papers = vec![];
        let n = caps(DC_PAPERS, null_mut());
        if has(DM_PAPERSIZE) && (1..=65535).contains(&n) && caps(DC_PAPERNAMES, null_mut()) == n {
            // DeviceCapabilities has no buffer-length argument. Reserve room for
            // every possible WORD paper identifier even if driver data changes.
            let mut ids = vec![0u16; 65536];
            let mut labels = vec![0u16; 64 * 65536];
            if caps(DC_PAPERS, ids.as_mut_ptr()) == n
                && caps(DC_PAPERNAMES, labels.as_mut_ptr()) == n
            {
                for (&id, label) in ids
                    .iter()
                    .zip(labels.as_chunks::<64>().0.iter())
                    .take(n as usize)
                {
                    let text = String::from_utf16_lossy(
                        label.split(|v| *v == 0).next().unwrap_or_default(),
                    );
                    if id != 0 && !text.trim().is_empty() {
                        papers.push((id as i16, text.trim().to_owned()));
                    }
                }
            }
        }
        let dm = &mut *raw;
        let fields = dm.dmFields;
        let data = &mut dm.Anonymous1.Anonymous1;
        let defaults = Options {
            paper: data.dmPaperSize,
            landscape: data.dmOrientation == DMORIENT_LANDSCAPE as i16,
            color: color && dm.dmColor != DMCOLOR_MONOCHROME,
            sides: match dm.dmDuplex {
                DMDUP_VERTICAL if duplex => Sides::Long,
                DMDUP_HORIZONTAL if duplex => Sides::Short,
                _ => Sides::Single,
            },
        };
        let options = choice.unwrap_or(defaults);
        if options.paper != defaults.paper {
            if !papers.iter().any(|v| v.0 == options.paper) {
                return Err("Paper size unavailable.".into());
            }
            dm.dmFields &= !(DM_FORMNAME | DM_PAPERLENGTH | DM_PAPERWIDTH);
            dm.dmFormName.fill(0);
            data.dmPaperLength = 0;
            data.dmPaperWidth = 0;
            data.dmPaperSize = options.paper;
        }
        if rotate {
            data.dmOrientation = if options.landscape {
                DMORIENT_LANDSCAPE
            } else {
                DMORIENT_PORTRAIT
            } as i16;
        }
        if fields & DM_COPIES != 0 {
            data.dmCopies = 1;
        }
        if fields & DM_COLOR != 0 && color {
            dm.dmColor = if options.color {
                DMCOLOR_COLOR
            } else {
                DMCOLOR_MONOCHROME
            };
        }
        if duplex {
            dm.dmDuplex = options.sides.code();
        }
        let mut merged = buf.clone();
        let valid = merged.as_mut_ptr().cast::<DEVMODEW>();
        if props(valid, raw, DM_IN_BUFFER | DM_OUT_BUFFER) != 1 {
            return Err("Printer rejected the selected options.".into());
        }
        let accepted = &*valid;
        let page = accepted.Anonymous1.Anonymous1;
        if (options.paper != defaults.paper && page.dmPaperSize != options.paper)
            || (page.dmOrientation == DMORIENT_LANDSCAPE as i16) != options.landscape
            || (options.sides.duplex() && !duplex)
            || (duplex && accepted.dmDuplex != options.sides.code())
            || (options.color && (!color || accepted.dmColor == DMCOLOR_MONOCHROME))
        {
            return Err(
                "This printer cannot combine those settings. Choose another option.".into(),
            );
        }
        Ok((
            merged,
            Profile {
                options,
                papers,
                rotate,
                color,
                duplex,
                mm: [0.; 2],
                printable: [0., 0., 1., 1.],
            },
        ))
    }
}
