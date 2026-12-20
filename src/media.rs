// SPDX-License-Identifier: MPL-2.0
//! Bounded, read-only media inspector. No codec loading, playback or file I/O.
//! All offsets refer to the supplied prefix. Never allocate from file lengths.
use eframe::egui;
const LIMIT: usize = 4 * 1024 * 1024;
const BARS: usize = 96;

#[derive(Default, Debug)]
pub(crate) struct Media {
    title: String,
    facts: Vec<(&'static str, String)>,
    peaks: Vec<f32>,
    note: String,
}
impl Media {
    fn fact(&mut self, label: &'static str, value: impl ToString) {
        self.facts.push((label, value.to_string()));
    }
    fn duration(&mut self, seconds: f64) {
        if seconds.is_finite() && seconds >= 0.0 {
            let whole = seconds as u64;
            self.fact(
                "Duration",
                if seconds < 60. {
                    format!("{seconds:.2} s")
                } else {
                    format!("{}:{:02}:{:02}", whole / 3600, whole / 60 % 60, whole % 60)
                },
            );
        }
    }
}
pub(crate) fn video(ext: &str) -> bool {
    [
        "mp4", "m4v", "mov", "webm", "mkv", "avi", "wmv", "mpg", "mpeg", "mts", "m2ts", "3gp",
    ]
    .iter()
    .any(|e| ext.eq_ignore_ascii_case(e))
}
pub(crate) fn supports(ext: &str) -> bool {
    ["wav", "wave", "mp3", "mp4", "m4v", "mov", "m4a"]
        .iter()
        .any(|e| ext.eq_ignore_ascii_case(e))
}
pub(crate) fn parse(ext: &str, data: &[u8], file_len: u64) -> Result<Media, String> {
    if !supports(ext) {
        return Err("Unsupported media format.".into());
    }
    let data = &data[..data
        .len()
        .min(LIMIT)
        .min(file_len.min(LIMIT as u64) as usize)];
    let ext = ext.to_ascii_lowercase();
    let result = match ext.as_str() {
        "wav" | "wave" => wave(data, file_len),
        "mp3" => mp3(data, file_len),
        _ => movie(data, file_len, &ext),
    };
    result.ok_or_else(|| "Media header invalid, unsupported or outside the 4 MiB preview.".into())
}
fn le16(s: &[u8]) -> u16 {
    u16::from_le_bytes([s[0], s[1]])
}
fn le32(s: &[u8]) -> u32 {
    u32::from_le_bytes(s[..4].try_into().unwrap())
}
fn be32(s: &[u8]) -> u32 {
    u32::from_be_bytes(s[..4].try_into().unwrap())
}
fn be64(s: &[u8]) -> u64 {
    u64::from_be_bytes(s[..8].try_into().unwrap())
}

fn wave(data: &[u8], file_len: u64) -> Option<Media> {
    if data.get(..4)? != b"RIFF" || data.get(8..12)? != b"WAVE" {
        return None;
    }
    let end = le32(&data[4..]) as u64 + 8;
    if end > file_len {
        return None;
    }
    let mut pos = 12usize;
    let mut fmt = None;
    for _ in 0..1024 {
        let head = data.get(pos..pos + 8)?;
        let len = le32(&head[4..]) as usize;
        pos += 8;
        if pos as u64 + len as u64 > end {
            return None;
        }
        match &head[..4] {
            b"fmt " if len >= 16 => fmt = Some(data.get(pos..pos + 16)?),
            b"data" => {
                let fmt = fmt?;
                let kind = le16(fmt);
                let channels = le16(&fmt[2..]) as usize;
                let rate = le32(&fmt[4..]);
                let stride = le16(&fmt[12..]) as usize;
                let bits = le16(&fmt[14..]) as usize;
                if !(1..=64).contains(&channels) || rate == 0 || stride == 0 {
                    return None;
                }
                let mut m = Media {
                    title: "WAVE audio".into(),
                    ..Default::default()
                };
                m.fact("Sample rate", format!("{rate} Hz"));
                m.fact("Channels", channels);
                if !matches!((kind, bits), (1, 8 | 16 | 24 | 32) | (3, 32)) {
                    m.note = "Waveform requires PCM or 32-bit floating-point audio.".into();
                    return Some(m);
                }
                if stride != channels * (bits / 8) || !len.is_multiple_of(stride) {
                    return None;
                }
                let frames = len / stride;
                m.fact(
                    "Format",
                    format!("{bits}-bit {}", if kind == 1 { "PCM" } else { "float" }),
                );
                m.duration(frames as f64 / rate as f64);
                let block = &data[pos..data.len().min(pos + len)];
                let count = block.len() / stride;
                if count == 0 {
                    return Some(m);
                }
                let bars = BARS.min(count);
                m.peaks = vec![0.; bars];
                for (n, frame) in block.chunks_exact(stride).enumerate() {
                    let bin = n * bars / count;
                    for sample in frame.chunks_exact(bits / 8) {
                        let level = match (kind, bits) {
                            (1, 8) => (sample[0] as f32 - 128.) / 128.,
                            (1, 16) => le16(sample) as i16 as f32 / 32768.,
                            (1, 24) => {
                                i32::from_le_bytes([0, sample[0], sample[1], sample[2]]) as f32
                                    / 2147483648.
                            }
                            (1, 32) => le32(sample) as i32 as f32 / 2147483648.,
                            _ => f32::from_bits(le32(sample)),
                        };
                        if level.is_finite() {
                            m.peaks[bin] = m.peaks[bin].max(level.abs().min(1.));
                        }
                    }
                }
                m.note = if count < frames {
                    format!("Peak levels · first {:.2} s", count as f64 / rate as f64)
                } else {
                    "Peak levels · full track".into()
                };
                return Some(m);
            }
            _ => (),
        }
        pos = pos.checked_add(len + (len & 1))?;
    }
    None
}

fn syncsafe(p: &[u8]) -> Option<usize> {
    p.get(..4)?.iter().try_fold(0usize, |acc, &v| {
        (v < 128).then_some((acc << 7) | v as usize)
    })
}
fn tag_text(frame: &[u8]) -> Option<String> {
    let (&how, body) = frame.split_first()?;
    let body = &body[..body.len().min(512)];
    let decoded: String = match how {
        0 => body.iter().map(|&x| char::from(x)).collect(),
        3 => String::from_utf8_lossy(body).into_owned(),
        1 | 2 => {
            let little = how == 1 && body.starts_with(&[255, 254]);
            let words: Vec<u16> = body
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| {
                    if little {
                        le16(p)
                    } else {
                        u16::from_be_bytes([p[0], p[1]])
                    }
                })
                .collect();
            String::from_utf16_lossy(&words)
        }
        _ => return None,
    };
    let clean: String = decoded
        .chars()
        .take_while(|&c| c != '\0')
        .filter(|&c| {
            !c.is_control()
                && !matches!(c,'\u{feff}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(120)
        .collect();
    (!clean.trim().is_empty()).then_some(clean)
}
fn tags(m: &mut Media, body: &[u8], version: u8) {
    let mut rest = body;
    for _ in 0..128 {
        if rest.len() < 10 || rest[0] == 0 {
            return;
        }
        let size = if version == 4 {
            let Some(v) = syncsafe(&rest[4..]) else {
                return;
            };
            v
        } else {
            be32(&rest[4..]) as usize
        };
        let Some(frame) = rest[10..].get(..size) else {
            return;
        };
        let key = match &rest[..4] {
            b"TIT2" => "Title",
            b"TPE1" => "Artist",
            b"TALB" => "Album",
            _ => "",
        };
        if !key.is_empty() && rest[9] == 0 && !m.facts.iter().any(|(k, _)| *k == key) {
            if let Some(value) = tag_text(frame) {
                m.fact(key, value)
            }
        }
        rest = &rest[10 + size..];
    }
}
fn mp3(data: &[u8], file_len: u64) -> Option<Media> {
    let mut m = Media {
        title: "MP3 audio".into(),
        ..Default::default()
    };
    let mut offset = 0;
    if data.starts_with(b"ID3") {
        let header = data.get(..10)?;
        let version = header[3];
        if !(2..=4).contains(&version) {
            return None;
        }
        let end = 10 + syncsafe(&header[6..])?;
        offset = end
            + if version == 4 && header[5] & 16 != 0 {
                10
            } else {
                0
            };
        if offset as u64 >= file_len {
            return None;
        }
        if version >= 3 && header[5] & 0xc0 == 0 {
            tags(&mut m, data.get(10..end.min(data.len()))?, version);
        }
        if offset >= data.len() && !m.facts.is_empty() {
            m.note = "Audio frames are beyond the preview limit.".into();
            return Some(m);
        }
    }
    for (i, p) in data.get(offset..)?.windows(4).take(8192).enumerate() {
        let version = (p[1] >> 3) & 3;
        let rate_id = ((p[2] >> 2) & 3) as usize;
        let bitrate_id = (p[2] >> 4) as usize;
        if p[0] != 255
            || p[1] & 0xe6 != 0xe2
            || version == 1
            || rate_id == 3
            || !(1..15).contains(&bitrate_id)
        {
            continue;
        }
        let rate = [44100, 48000, 32000][rate_id]
            / match version {
                3 => 1,
                2 => 2,
                _ => 4,
            };
        let kbps = if version == 3 {
            [
                0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ][bitrate_id]
        } else {
            [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160][bitrate_id]
        };
        let length =
            if version == 3 { 144000 } else { 72000 } * kbps / rate + ((p[2] >> 1) & 1) as i32;
        if (offset + i) as u64 + length as u64 > file_len {
            continue;
        }
        m.fact("Sample rate", format!("{rate} Hz"));
        m.fact("Channels", if p[3] >> 6 == 3 { "Mono" } else { "Stereo" });
        m.fact("First frame", format!("{kbps} kb/s"));
        return Some(m);
    }
    None
}

// Parse only known container levels. Unknown and oversized atoms never
// trigger reads beyond the prefix, allocations, recursion or extra seeks.
fn movie(data: &[u8], file_len: u64, ext: &str) -> Option<Media> {
    let mut m = Media {
        title: format!("{} container", ext.to_ascii_uppercase()),
        ..Default::default()
    };
    let mut stack = vec![(data, 0u8, file_len)];
    let mut valid = false;
    let mut dimensions = None;
    let mut duration = None;
    for _ in 0..4096 {
        let Some((buf, level, remaining)) = stack.pop() else {
            break;
        };
        if buf.len() < 8 {
            continue;
        }
        let (header, size) = match be32(buf) {
            0 => (8usize, remaining),
            1 => (16, be64(buf.get(8..16)?)),
            v => (8, v as u64),
        };
        if size < header as u64 || size > remaining {
            return None;
        }
        let n = size.min(buf.len() as u64) as usize;
        let payload = &buf[header..n];
        if n < buf.len() {
            stack.push((&buf[n..], level, remaining - size));
        }
        match (level, &buf[4..8]) {
            (0, b"ftyp") if payload.len() >= 8 && !valid => {
                valid = true;
                if payload[..4]
                    .iter()
                    .all(|v| v.is_ascii_graphic() || *v == 32)
                {
                    m.fact("Brand", String::from_utf8_lossy(&payload[..4]));
                }
            }
            (0, b"moov") | (1, b"trak") => stack.push((payload, level + 1, size - header as u64)),
            (1, b"mvhd") if !payload.is_empty() => {
                let (scale, ticks) = match payload[0] {
                    0 if payload.len() >= 20 => (be32(&payload[12..]), be32(&payload[16..]) as u64),
                    1 if payload.len() >= 32 => (be32(&payload[20..]), be64(&payload[24..])),
                    _ => continue,
                };
                if scale > 0 && ticks != u64::MAX && !(payload[0] == 0 && ticks == u32::MAX as u64)
                {
                    valid = true;
                    duration = Some(ticks as f64 / scale as f64);
                }
            }
            (2, b"tkhd") if !payload.is_empty() && dimensions.is_none() => {
                let start = match payload[0] {
                    0 => 76,
                    1 => 88,
                    _ => continue,
                };
                if let Some(size) = payload.get(start..start + 8) {
                    let w = be32(size) >> 16;
                    let h = be32(&size[4..]) >> 16;
                    if w > 0 && h > 0 {
                        dimensions = Some((w, h));
                    }
                }
            }
            _ => (),
        }
    }
    if !valid {
        return None;
    }
    if let Some(seconds) = duration {
        m.duration(seconds);
    }
    if let Some((w, h)) = dimensions {
        m.fact("Track size", format!("{w} × {h}"));
    }
    if duration.is_none() && dimensions.is_none() {
        m.note =
            "Track details unavailable in this preview. The index may be at the end of the file."
                .into();
    }
    Some(m)
}

pub(crate) fn show(ui: &mut egui::Ui, m: &Media) {
    ui.label(egui::RichText::new(&m.title).strong().size(17.));
    ui.add_space(8.);
    if !m.peaks.is_empty() {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().max(1.), 100.),
            egui::Sense::hover(),
        );
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 9., egui::Color32::from_black_alpha(46));
        let dx = rect.width() / m.peaks.len() as f32;
        for (i, &height) in m.peaks.iter().enumerate() {
            let mid = egui::pos2(rect.left() + (i as f32 + 0.5) * dx, rect.center().y);
            p.rect_filled(
                egui::Rect::from_center_size(
                    mid,
                    egui::vec2((dx * 0.68).max(0.7), 2. + height * 88.),
                ),
                1.,
                crate::view::accent(),
            );
        }
    }
    if !m.note.is_empty() {
        ui.small(&m.note);
    }
    for (key, value) in &m.facts {
        ui.separator();
        ui.weak(*key);
        ui.add(egui::Label::new(value.as_str()).wrap().selectable(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wav(kind: u16, bits: u16, body: &[u8]) -> Vec<u8> {
        let mut bytes = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
        bytes.extend(kind.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(8000u32.to_le_bytes());
        bytes.extend((8000u32 * bits as u32 / 8).to_le_bytes());
        bytes.extend((bits / 8).to_le_bytes());
        bytes.extend(bits.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((body.len() as u32).to_le_bytes());
        bytes.extend(body);
        let len = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&len.to_le_bytes());
        bytes
    }
    fn atom(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend(tag);
        out.extend(body);
        out
    }
    #[test]
    fn wav_signed_peak_and_prefix() {
        let data = wav(1, 16, &[0, 128, 0, 0, 0, 64]);
        let m = parse("WAV", &data, data.len() as u64).unwrap();
        assert_eq!(m.peaks, [1., 0., 0.5]);
        let partial = parse("wav", &data[..46], data.len() as u64).unwrap();
        assert_eq!(partial.peaks, [1.]);
        assert!(partial.note.contains("first"));
        assert!(parse("wav", &data[..46], 46).is_err());
    }
    #[test]
    fn nan_and_infinite_float_samples_do_not_escape() {
        let data = wav(
            3,
            32,
            &[
                f32::NAN.to_le_bytes(),
                f32::INFINITY.to_le_bytes(),
                (-3f32).to_le_bytes(),
            ]
            .concat(),
        );
        assert_eq!(
            parse("wave", &data, data.len() as u64).unwrap().peaks,
            [0., 0., 1.]
        );
    }
    #[test]
    fn id3_utf8_and_first_mpeg_frame() {
        let mut data = b"ID3\x04\0\0\0\0\0\x10TIT2\0\0\0\x06\0\0\x03Orbit".to_vec();
        data.extend([255, 251, 144, 0]);
        data.extend([0; 413]);
        let m = parse("mp3", &data, data.len() as u64).unwrap();
        assert!(m.facts.contains(&("Title", "Orbit".into())));
        assert!(m.facts.contains(&("First frame", "128 kb/s".into())));
        assert!(m.facts.contains(&("Sample rate", "44100 Hz".into())));
    }
    #[test]
    fn reads_movie_timing_and_dimensions() {
        let mut timing = [0; 20];
        timing[12..16].copy_from_slice(&1000u32.to_be_bytes());
        timing[16..].copy_from_slice(&65000u32.to_be_bytes());
        let mut track = [0; 84];
        track[76..80].copy_from_slice(&(1920u32 << 16).to_be_bytes());
        track[80..84].copy_from_slice(&(1080u32 << 16).to_be_bytes());
        let movie = atom(
            b"moov",
            &[
                atom(b"mvhd", &timing),
                atom(b"trak", &atom(b"tkhd", &track)),
            ]
            .concat(),
        );
        let m = parse("mov", &movie, movie.len() as u64).unwrap();
        assert!(m.facts.contains(&("Duration", "0:01:05".into())));
        assert!(m.facts.contains(&("Track size", "1920 × 1080".into())));
    }
    #[test]
    fn missing_tail_index_and_malformed_lengths() {
        let ftyp = atom(b"ftyp", b"isom\0\0\0\0");
        assert!(parse("mp4", &ftyp, 99999999)
            .unwrap()
            .note
            .contains("index"));
        assert!(parse("mp4", b"\0\0\0\x01moov\xff\xff\xff\xff\xff\xff\xff\xff", 20).is_err());
        assert!(parse("mp3", b"ID3\x04\0\0\xff\xff\xff\xff", 10).is_err());
        assert!(parse("wav", b"RIFF\xff\xff\xff\xffWAVEfmt \xff\xff\xff\xff", 20).is_err());
        for len in 0..ftyp.len() {
            let _ = parse("mp4", &ftyp[..len], len as u64);
        }
    }
}
