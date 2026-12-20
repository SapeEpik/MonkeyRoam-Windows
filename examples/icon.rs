// SPDX-License-Identifier: MPL-2.0
//! Regenerate the Windows and in-app icon with cargo run --release --example icon.
use image::{
    codecs::ico::{IcoEncoder, IcoFrame},
    ExtendedColorType, Rgba, RgbaImage,
};
type Rgb = [f32; 3];
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0., 1.))
}
fn sample(x: f32, y: f32, small: bool) -> Option<Rgb> {
    // Tilt both the cloud belts and the orbit 31 degrees.
    let u = x * 0.857 - y * 0.515;
    let v = y * 0.857 + x * 0.515;
    let d = x.hypot(y) / 0.714;
    let mut pixel = None;
    if d <= 1. {
        let z = (1. - d * d).sqrt();
        let light = (-x * 0.40 - y * 0.89 + 0.29 * z + 0.5).clamp(0., 1.);
        let lat = v - 0.18 * z;
        let mut body = mix([70., 36., 175.], [61., 105., 252.], light);
        body = mix(body, [70., 226., 254.], (-lat - 0.12) * 1.76);
        if !small {
            let belt = lat + 0.42 + u * 0.08;
            if (-0.093..0.038).contains(&belt) {
                body = mix(body, [190., 251., 255.], (0.038 - belt) * 1.75);
            }
            if (-0.16..-0.134).contains(&belt) {
                body = mix(body, [208., 255., 255.], 0.16);
            }
            body = mix(
                body,
                [159., 107., 255.],
                (0.32 - lat).abs().min(0.34) * 1.6 * (1. - light),
            );
        }
        let rim = d.powi(10);
        body = mix(body, [32., 19., 113.], rim * 0.75);
        body = mix(body, [189., 254., 255.], rim * light);
        body = mix(
            body,
            [230., 255., 255.],
            (1. - (x + 0.36).hypot(y + 0.386) / 0.42).max(0.).powi(2) * 0.43,
        );
        body = mix(body, [183., 139., 255.], (lat * 2.).max(0.) * d.powi(5));
        pixel = Some(body);
    }
    let ring = |a: f32, b: f32| (u / a).hypot(v / b);
    let front = v >= 0.;
    let thickness = if small { 0.12 } else { 0.084 };
    if front && d < 1. && ring(1.09, 0.383) < 1. && ring(1.05 - thickness, 0.305 - thickness) > 1. {
        pixel = Some([41., 29., 125.]);
    }
    if (front || d > 1.)
        && ring(1.062, 0.337) <= 1.
        && ring(1.062 - thickness, 0.337 - thickness) > 1.
    {
        let shade = mix([141., 166., 255.], [242., 253., 255.], (u + 0.99) * 0.82);
        pixel = Some(mix(shade, [255.; 3], v * 2.));
    }
    // One four-point glint, simplified to a dot at the smallest sizes.
    let dx = (x - 0.73).abs();
    let dy = (y + 0.59).abs();
    if if small {
        dx.hypot(dy) < 0.108
    } else {
        (dx / 0.148).sqrt() + (dy / 0.182).sqrt() < 1.
    } {
        pixel = Some([239., 253., 255.]);
    }
    pixel
}
fn render(n: u32) -> RgbaImage {
    const AA: u32 = 8;
    RgbaImage::from_fn(n, n, |x, y| {
        let mut sum = [0.; 3];
        let mut count = 0;
        let coord = |p, i| (2. * ((p * AA + i) as f32 + 0.5) / (n * AA) as f32) - 1.;
        for j in 0..AA {
            for i in 0..AA {
                if let Some(rgb) = sample(coord(x, i), coord(y, j), n <= 24) {
                    count += 1;
                    for k in 0..3 {
                        sum[k] += rgb[k]
                    }
                }
            }
        }
        let [r, g, b] = sum.map(|c| (c / count.max(1) as f32).round() as u8);
        Rgba([r, g, b, ((count * 255 + 32) / 64) as u8])
    })
}
fn main() -> image::ImageResult<()> {
    let mut frames = Vec::new();
    for size in [16, 20, 24, 32, 40, 48, 64, 96, 128, 256] {
        let img = render(size);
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
