// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::io::Read;
use windows::Data::Pdf::PdfDocument;

enum Content {
    Pdf(PdfDocument),
    Picture(image::RgbaImage, egui::Vec2),
}
pub(super) struct Documents {
    files: Vec<(u32, Content)>,
    pub count: u32,
}
impl Documents {
    pub fn load(paths: &[PathBuf]) -> Result<Self, String> {
        let mut files = vec![];
        let mut count = 0u32;
        let mut budget = 256 * 1024 * 1024;
        for path in paths {
            let word = is_word(path);
            let temp = if word { Some(convert(path)?) } else { None };
            let source = temp.as_ref().map_or(path, |p| &p.0);
            let mut bytes = Vec::new();
            std::fs::File::open(source)
                .and_then(|f| f.take(budget + 1).read_to_end(&mut bytes))
                .map_err(|e| e.to_string())?;
            budget = budget
                .checked_sub(bytes.len() as u64)
                .ok_or("Print smaller selections (256 MiB maximum).")?;
            let (n, content) = if word || extension(path) == "pdf" {
                let doc = crate::pdf::load(&bytes).map_err(|e| {
                    format!("Cannot open PDF. Check if it is encrypted or damaged. {e}")
                })?;
                (
                    doc.PageCount().map_err(|e| e.to_string())?,
                    Content::Pdf(doc),
                )
            } else {
                let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                    .with_guessed_format()
                    .map_err(|e| e.to_string())?;
                let mut limits = image::Limits::default();
                limits.max_alloc = Some(256 * 1024 * 1024);
                reader.limits(limits);
                let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
                use image::ImageDecoder;
                let orientation = decoder.orientation().map_err(|e| e.to_string())?;
                let mut img =
                    image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
                img.apply_orientation(orientation);
                let original = vec2(img.width() as f32, img.height() as f32);
                if img.width().max(img.height()) > 2400 {
                    img = img.thumbnail(2400, 2400);
                }
                let data = img.into_rgba8();
                budget = budget
                    .checked_sub(data.len() as u64)
                    .ok_or("Print fewer images together.")?;
                (1, Content::Picture(data, original))
            };
            count = count
                .checked_add(n)
                .filter(|v| *v <= 100_000)
                .ok_or("Too many pages.")?;
            files.push((count, content));
        }
        if count == 0 {
            return Err("No pages to print.".into());
        }
        Ok(Self { files, count })
    }
    pub fn size_mm(&self, n: u32) -> Result<egui::Vec2, String> {
        let mut start = 1;
        for (end, doc) in &self.files {
            if n >= start && n <= *end {
                let size = match doc {
                    Content::Pdf(p) => {
                        let page = p.GetPage(n - start).map_err(|e| e.to_string())?;
                        let size = page.Size();
                        page.Close().map_err(|e| e.to_string())?;
                        let size = size.map_err(|e| e.to_string())?;
                        vec2(size.Width, size.Height)
                    }
                    Content::Picture(_, original) => *original,
                };
                if !size.is_finite() || size.min_elem() <= 0. {
                    return Err("Invalid page size.".into());
                }
                return Ok(size * (25.4 / 96.));
            }
            start = end + 1;
        }
        Err("Page outside selection.".into())
    }
    pub fn page(&self, n: u32, edge: u32) -> Result<ColorImage, String> {
        let mut start = 1;
        for (end, doc) in &self.files {
            if n >= start && n <= *end {
                return match doc {
                    Content::Pdf(p) => crate::pdf::raster(p, n - start, edge)
                        .map(|p| p.0)
                        .map_err(|e| e.to_string()),
                    Content::Picture(p, _) => {
                        let small;
                        let source = if p.width().max(p.height()) > edge {
                            let ratio = edge as f32 / p.width().max(p.height()) as f32;
                            small = image::imageops::thumbnail(
                                p,
                                ((p.width() as f32 * ratio).round() as u32).max(1),
                                ((p.height() as f32 * ratio).round() as u32).max(1),
                            );
                            &small
                        } else {
                            p
                        };
                        Ok(ColorImage::from_rgba_unmultiplied(
                            [source.width() as usize, source.height() as usize],
                            source.as_raw(),
                        ))
                    }
                };
            }
            start = end + 1;
        }
        Err("Page outside selection.".into())
    }
}
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        if let Some(dir) = self.0.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

// Ask desktop Word to paginate a trusted document without changing the source.
// Keep paths out of the script, disable macros and never dismiss Protected View.
fn convert(path: &Path) -> Result<Temp, String> {
    use std::{os::windows::process::CommandExt, process::Command};
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    const DRIVE_FIXED: u32 = 3;
    let checked = crate::transfer::checked(path).map_err(|e| e.to_string())?;
    let Some(std::path::Component::Prefix(prefix)) = path.components().next() else {
        return Err("Select a local document.".into());
    };
    let std::path::Prefix::Disk(letter) = prefix.kind() else {
        return Err("Select a local document.".into());
    };
    let drive = windows::core::HSTRING::from(format!("{}:\\", letter as char));
    let mut zone = checked.into_os_string();
    zone.push(":Zone.Identifier");
    if unsafe { GetDriveTypeW(&drive) } != DRIVE_FIXED
        || !matches!(std::fs::metadata(zone),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
    {
        return Err("For protected or remote files, export a PDF from Word first.".into());
    }
    let dir = std::env::temp_dir().join(format!(
        "roam-print-{:?}",
        windows::core::GUID::new().map_err(|e| e.to_string())?
    ));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let temp = Temp(dir.join("pages.pdf"));
    let script = r#"
$ErrorActionPreference='Stop'
$word=New-Object -ComObject Word.Application
try {
 $word.Visible=$false
 $word.DisplayAlerts=0
 $word.AutomationSecurity=3
 $source=$env:ROAM_SOURCE
 $no=$false
 $yes=$true
 $password=''
 $doc=$word.Documents.Open([ref]$source,[ref]$no,[ref]$yes,[ref]$no,[ref]$password)
 $doc.ExportAsFixedFormat($env:ROAM_OUTPUT,17)
} finally {
 $discard=0
 try {if($doc){$doc.Close([ref]$discard)}} finally {$word.Quit([ref]$discard)}
}"#;
    let status = Command::new(
        crate::properties::system_dir()?.join(r"WindowsPowerShell\v1.0\powershell.exe"),
    )
    .args(["-NoProfile", "-NonInteractive", "-Command", script])
    .env("ROAM_SOURCE", path)
    .env("ROAM_OUTPUT", &temp.0)
    .creation_flags(0x08000000)
    .status()
    .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("Desktop Word could not prepare this file. Export a PDF from Word and print that instead.".into());
    }
    Ok(temp)
}
