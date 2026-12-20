// SPDX-License-Identifier: MPL-2.0
//! Regenerate the Windows icon from the approved transparent master.
use image::{
    codecs::ico::{IcoEncoder, IcoFrame},
    imageops::FilterType,
    ExtendedColorType,
};

fn main() -> image::ImageResult<()> {
    let source = image::open("assets/Monkey.png")?;
    let mut frames = Vec::new();
    for size in [16, 20, 24, 32, 40, 48, 64, 96, 128, 256] {
        let mut img = source
            .resize_exact(size, size, FilterType::Lanczos3)
            .to_rgba8();
        // Normalize nearly transparent and nearly opaque pixels, preserving soft edges.
        for pixel in img.pixels_mut() {
            if pixel[3] < 8 {
                pixel[3] = 0;
            } else if pixel[3] > 247 {
                pixel[3] = 255;
            }
        }
        frames.push(IcoFrame::as_png(
            &img,
            size,
            size,
            ExtendedColorType::Rgba8,
        )?);
    }
    IcoEncoder::new(std::fs::File::create("Orbit.ico")?).encode_images(&frames)?;
    Ok(())
}
