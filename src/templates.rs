// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::{
    io::{Cursor, Write},
    os::windows::ffi::OsStrExt,
};
use windows::{
    core::{Interface, PCWSTR},
    Win32::{
        System::{Com::*, Registry::*},
        UI::Shell::{IShellLinkW, SHCreateMemStream, ShellLink},
    },
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Template(
    pub &'static str,
    pub &'static str,
    pub [u8; 3],
    pub &'static str,
);
pub(crate) const TYPES: &[Template] = &[
    Template("Shortcut", "lnk", [149, 181, 212], "↗"),
    Template("Microsoft Access Database", "accdb", [177, 50, 73], "A"),
    Template("AutoHotkey Script", "ahk", [55, 145, 100], "H"),
    Template("Bitmap image", "bmp", [57, 145, 191], "B"),
    Template("Microsoft Word Document", "docx", [46, 103, 198], "W"),
    Template(
        "Microsoft PowerPoint Presentation",
        "pptx",
        [204, 78, 49],
        "P",
    ),
    Template("Microsoft Publisher Document", "pub", [31, 135, 133], "P"),
    Template("Rich Text Format", "rtf", [58, 111, 178], "R"),
    Template("Text document", "txt", [97, 109, 125], "T"),
    Template("Microsoft Excel Worksheet", "xlsx", [29, 134, 85], "X"),
];
fn registry(key: &str, value: &str) -> Option<String> {
    let k: Vec<_> = key.encode_utf16().chain([0]).collect();
    let v: Vec<_> = value.encode_utf16().chain([0]).collect();
    let mut buffer = [0u16; 2048];
    let mut size = 4096;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(k.as_ptr()),
            PCWSTR(v.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    String::from_utf16(&buffer[..(size as usize / 2).checked_sub(1)?]).ok()
}
fn installed(ext: &str) -> Result<Vec<u8>, String> {
    let key = format!(r"SOFTWARE\Classes\.{ext}");
    let path = registry(&key, "")
        .and_then(|id| registry(&format!(r"{key}\{id}\ShellNew"), "FileName"))
        .or_else(|| registry(&format!(r"{key}\ShellNew"), "FileName"))
        .ok_or_else(|| {
            format!("Install the Office template for .{ext} to create this document.")
        })?;
    let path = PathBuf::from(path);
    if !path.is_absolute()
        || path.starts_with(r"\\")
        || !matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
    {
        return Err("Expected a local Office template.".into());
    }
    let data = fs::read(path).map_err(|e| e.to_string())?;
    let valid = match ext {
        "accdb" => data.get(4..19) == Some(b"Standard ACE DB"),
        "pub" => data.starts_with(&[208, 207, 17, 224, 161, 177, 26, 225]),
        "xlsx" => data.starts_with(b"PK\x03\x04"),
        _ => false,
    };
    if valid {
        Ok(data)
    } else {
        Err(format!("Invalid .{ext} template."))
    }
}
fn office(word: bool) -> std::io::Result<Vec<u8>> {
    let (main, kind, xml) = if word {
        (
            "word/document.xml",
            "wordprocessingml.document",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p/><w:sectPr/></w:body></w:document>"#,
        )
    } else {
        (
            "ppt/presentation.xml",
            "presentationml.presentation",
            r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#,
        )
    };
    let types = format!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/{main}" ContentType="application/vnd.openxmlformats-officedocument.{kind}.main+xml"/></Types>"#
    );
    let rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="{main}"/></Relationships>"#
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in [
        ("[Content_Types].xml", types.as_str()),
        ("_rels/.rels", &rels),
        (main, xml),
    ] {
        zip.start_file(
            name,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )?;
        zip.write_all(body.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}
fn link(path: &Path) -> Result<Vec<u8>, String> {
    if !path.is_absolute() || !path.exists() {
        return Err("Enter the full path of an existing file or folder.".into());
    }
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let result = (|| -> windows::core::Result<Vec<u8>> {
            let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shortcut.SetPath(PCWSTR(name.as_ptr()))?;
            let persisted: IPersistStream = shortcut.cast()?;
            let stm = SHCreateMemStream(None).ok_or_else(windows::core::Error::from_win32)?;
            persisted.Save(&stm, true)?;
            let mut size = 0;
            stm.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
            stm.Seek(0, STREAM_SEEK_SET, None)?;
            let mut bytes = vec![0; size as usize];
            let mut got = 0;
            stm.Read(bytes.as_mut_ptr().cast(), size as u32, Some(&mut got))
                .ok()?;
            bytes.truncate(got as usize);
            Ok(bytes)
        })();
        CoUninitialize();
        result.map_err(|e| e.to_string())
    }
}
impl Template {
    fn data(self, destination: &str) -> Result<Vec<u8>, String> {
        match self.1 {
            "lnk" => link(Path::new(destination.trim_matches('"'))),
            "txt" => Ok(vec![]),
            "ahk" => Ok(b"; AutoHotkey script\r\n".to_vec()),
            "rtf" => Ok(br"{\rtf1\ansi\deff0\pard\par}".to_vec()),
            "bmp" => {
                let mut out = Cursor::new(Vec::new());
                image::RgbImage::from_pixel(64, 64, image::Rgb([255; 3]))
                    .write_to(&mut out, image::ImageFormat::Bmp)
                    .map_err(|e| e.to_string())?;
                Ok(out.into_inner())
            }
            "docx" | "pptx" => office(self.1 == "docx").map_err(|e| e.to_string()),
            ext => installed(ext),
        }
    }
    pub fn create(
        self,
        parent: &Path,
        name: &str,
        destination: &str,
        tx: Option<&Sender<Msg>>,
    ) -> Result<(), String> {
        let stem = name.strip_suffix(&format!(".{}", self.1)).unwrap_or(name);
        if stem.trim().is_empty() {
            return Err("Choose a document name.".into());
        }
        let path = target(parent, &format!("{stem}.{}", self.1))?;
        let data = self.data(destination)?;
        let mut file = match fs::File::create_new(&path) {
            Ok(file) => file,
            Err(e) if transfer::root_files::needs_approval(&path, &e) => {
                approval::ask(tx, &path, false).map_err(|e| e.to_string())?;
                return transfer::root_files::create(&path, &data).map_err(|e| e.to_string());
            }
            Err(e) => return Err(e.to_string()),
        };
        file.write_all(&data)
            .map_err(|e| format!("Incomplete document. Inspect {}. {e}", path.display()))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn template_formats_and_collision_safety() {
        use std::io::Read;
        let base = std::env::temp_dir().join(format!("orbit-new-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        for &t in TYPES {
            if matches!(t.1, "accdb" | "pub" | "xlsx") && installed(t.1).is_err() {
                assert!(t.create(&base, "sample", "", None).is_err());
                continue;
            }
            let dest = base.to_str().unwrap();
            t.create(&base, "sample", dest, None).unwrap();
            let path = base.join(format!("sample.{}", t.1));
            let data = fs::read(&path).unwrap();
            assert!(t.create(&base, "sample", dest, None).is_err());
            assert_eq!(fs::read(&path).unwrap(), data);
            assert!(t.create(&base, r"..\bad", dest, None).is_err());
            match t.1 {
                "docx" | "pptx" => {
                    let mut zip = zip::ZipArchive::new(Cursor::new(&data)).unwrap();
                    for name in [
                        "[Content_Types].xml",
                        "_rels/.rels",
                        if t.1 == "docx" {
                            "word/document.xml"
                        } else {
                            "ppt/presentation.xml"
                        },
                    ] {
                        let mut xml = String::new();
                        zip.by_name(name).unwrap().read_to_string(&mut xml).unwrap();
                        roxmltree::Document::parse(&xml).unwrap();
                    }
                }
                "xlsx" => assert!(zip::ZipArchive::new(Cursor::new(&data))
                    .unwrap()
                    .file_names()
                    .any(|name| name == "xl/workbook.xml")),
                "bmp" => assert_eq!(image::load_from_memory(&data).unwrap().width(), 64),
                "lnk" => assert_eq!(&data[..4], &[76, 0, 0, 0]),
                "txt" => assert!(data.is_empty()),
                _ => assert!(!data.is_empty()),
            }
            println!("validated {}", t.1);
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(base).unwrap();
    }
}
