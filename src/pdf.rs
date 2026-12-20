// SPDX-License-Identifier: MPL-2.0
//! Windows.Data.Pdf renders exactly one page per preview request. This runs on
//! the preview worker, never the UI thread, and never opens a file by name.
use eframe::egui::ColorImage;
use std::io::Cursor;
use windows::{
    Data::Pdf::{PdfDocument, PdfPageRenderOptions},
    Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream},
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

const MAX_INPUT: usize = 16 * 1024 * 1024;
const MAX_EDGE: u32 = 1536;
const MAX_OUTPUT: u64 = 16 * 1024 * 1024;

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // Created only after successful initialization, on this worker thread.
        unsafe { RoUninitialize() };
    }
}

pub(crate) fn render(data: &[u8], page: u32) -> Result<(ColorImage, u32), String> {
    if data.len() > MAX_INPUT {
        return Err("PDF preview is limited to 16 MiB.".into());
    }
    if !data[..data.len().min(1024)]
        .windows(5)
        .any(|w| w == b"%PDF-")
    {
        return Err("Invalid PDF header.".into());
    }
    render_page(data, page).map_err(|e| format!("Cannot preview PDF. {e}"))
}

fn render_page(data: &[u8], page: u32) -> Result<(ColorImage, u32), Box<dyn std::error::Error>> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = Apartment;
    let doc = load(data)?;
    raster(&doc, page, MAX_EDGE)
}

pub(crate) fn load(data: &[u8]) -> windows::core::Result<PdfDocument> {
    let input = InMemoryRandomAccessStream::new()?;
    {
        let writer = DataWriter::CreateDataWriter(&input.GetOutputStreamAt(0)?)?;
        writer.WriteBytes(data)?;
        if writer.StoreAsync()?.get()? as usize != data.len() || !writer.FlushAsync()?.get()? {
            return Err(windows::core::Error::from(
                windows::Win32::Foundation::E_FAIL,
            ));
        }
        writer.DetachStream()?;
    }
    input.Seek(0)?;
    PdfDocument::LoadFromStreamAsync(&input)?.get()
}
pub(crate) fn raster(
    document: &PdfDocument,
    page: u32,
    edge_limit: u32,
) -> Result<(ColorImage, u32), Box<dyn std::error::Error>> {
    let count = document.PageCount()?;
    if page >= count {
        return Err(format!("Page outside the document ({count} pages).").into());
    }
    let current = document.GetPage(page)?;
    let size = current.Size()?;
    if !size.Width.is_finite() || !size.Height.is_finite() || size.Width <= 0. || size.Height <= 0.
    {
        return Err("Invalid PDF page dimensions.".into());
    }
    let longest = size.Width.max(size.Height);
    let dimension =
        |edge: f32| ((edge / longest * edge_limit as f32).round() as u32).clamp(1, edge_limit);
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(dimension(size.Width))?;
    options.SetDestinationHeight(dimension(size.Height))?;
    let output = InMemoryRandomAccessStream::new()?;
    current
        .RenderWithOptionsToStreamAsync(&output, &options)?
        .get()?;
    current.Close()?;
    let n = output.Size()?;
    if n == 0 || n > MAX_OUTPUT {
        return Err("Invalid PDF preview image size.".into());
    }
    let reader = DataReader::CreateDataReader(&output.GetInputStreamAt(0)?)?;
    if reader.LoadAsync(n as u32)?.get()? != n as u32 {
        return Err("Incomplete PDF preview image.".into());
    }
    let mut buffer = vec![0u8; n as usize];
    reader.ReadBytes(&mut buffer)?;
    let mut image = image::ImageReader::new(Cursor::new(buffer)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    // WinRT applies the display scale to destination dimensions on some hosts.
    // Decode under a separate raster cap and fit the uploaded texture below.
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(48 * 1024 * 1024);
    image.limits(limits);
    let raster = image.decode()?;
    let pixels = if raster.width().max(raster.height()) > edge_limit {
        raster.thumbnail(edge_limit, edge_limit)
    } else {
        raster
    }
    .into_rgba8();
    let dimensions = [pixels.width() as usize, pixels.height() as usize];
    Ok((
        ColorImage::from_rgba_unmultiplied(dimensions, pixels.as_raw()),
        count,
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fmt::Write;

    // A font-independent two-page PDF with red and blue rectangles and
    // different page aspect ratios. Derive xref offsets from the actual bytes.
    pub(crate) fn example() -> Vec<u8> {
        let stream = |rgb: &str| {
            let data = format!("{rgb} rg 0 0 600 600 re f\n");
            format!("<< /Length {} >>\nstream\n{data}endstream", data.len())
        };
        let objects=[
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Count 2 /Kids [3 0 R 5 0 R] >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /Resources << >> /MediaBox [0 0 240 480] /Contents 4 0 R >>".to_owned(),
            stream("1 0 0"),
            "<< /Type /Page /Parent 2 0 R /Resources << >> /MediaBox [0 0 480 240] /Contents 6 0 R >>".to_owned(),
            stream("0 0 1"),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut xref = String::from("xref\n0 7\n0000000000 65535 f \n");
        for (i, object) in objects.iter().enumerate() {
            writeln!(xref, "{:010} 00000 n ", pdf.len()).unwrap();
            writeln!(pdf, "{} 0 obj\n{object}\nendobj", i + 1).unwrap();
        }
        let offset = pdf.len();
        writeln!(
            pdf,
            "{xref}trailer\n<< /Size 7 /Root 1 0 R >>\nstartxref\n{offset}\n%%EOF"
        )
        .unwrap();
        pdf.into_bytes()
    }

    #[test]
    fn page_selection_renders_actual_content_at_bounded_size() {
        let pdf = example();
        for index in 0..2 {
            let (image, total) = render(&pdf, index).unwrap();
            assert_eq!(total, 2);
            let [w, h] = image.size;
            assert_eq!(w.max(h), MAX_EDGE as usize);
            assert_eq!(w < h, index == 0);
            let pixel = image.pixels[(h / 2) * w + w / 2];
            if index == 0 {
                assert!(pixel.r() > 180 && pixel.b() < 70);
            } else {
                assert!(pixel.b() > 180 && pixel.r() < 70);
            }
        }
        assert!(render(&pdf, 2).is_err());
    }
    #[test]
    fn invalid_documents_and_oversized_input_are_rejected() {
        assert!(render(&[], 0).is_err());
        assert!(render(b"%PDF-1.7\nnot a document\n%%EOF", 0).is_err());
        assert!(render(&vec![0; MAX_INPUT + 1], 0).is_err_and(|e| e.contains("16 MiB")));
    }
}
