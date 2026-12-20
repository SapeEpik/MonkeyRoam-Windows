// SPDX-License-Identifier: MPL-2.0
//! Windows projects the user's redirected Desktop and Public Desktop together.
//! Keep physical paths for opening, copying and inspecting shared entries.
use super::*;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use windows::{
    core::PCWSTR,
    Win32::{Foundation::SIZE, Graphics::Gdi::*, System::Com::*, UI::Shell::*},
};
fn known(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = std::ffi::OsString::from_wide(p.as_wide());
        CoTaskMemFree(Some(p.0.cast()));
        Some(path.into())
    }
}
fn roots() -> Option<&'static (PathBuf, PathBuf)> {
    static PAIR: std::sync::OnceLock<Option<(PathBuf, PathBuf)>> = std::sync::OnceLock::new();
    PAIR.get_or_init(|| Some((known(&FOLDERID_Desktop)?, known(&FOLDERID_PublicDesktop)?)))
        .as_ref()
}
fn same(a: &Path, b: &Path) -> bool {
    a == b || a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}
pub fn public_for(path: &Path) -> Option<&'static Path> {
    let (own, shared) = roots()?;
    (same(own, path) && !same(own, shared)).then_some(shared.as_path())
}
pub fn shared_selected(tab: &Tab) -> bool {
    public_for(&tab.at).is_some_and(|shared| {
        tab.selected
            .iter()
            .filter_map(|i| tab.rows.get(*i))
            .any(|r| r.path.parent() == Some(shared))
    })
}
pub fn listing(path: &Path, hidden: bool) -> io::Result<Vec<FileRow>> {
    if let Some(shared) = public_for(path) {
        combine(path, shared, hidden)
    } else {
        list(path)
    }
}
fn combine(path: &Path, shared: &Path, hidden: bool) -> io::Result<Vec<FileRow>> {
    let mut rows = model::list_filtered(path, hidden)?;
    if !same(path, shared) {
        if let Ok(public) = model::list_filtered(shared, hidden) {
            rows.extend(public.into_iter().map(|mut row| {
                row.name.push_str("  ·  Shared");
                row.lower = row.name.to_lowercase();
                row
            }));
        }
    }
    Ok(rows)
}

// Read link metadata without resolving or launching the target. Reject
// nonlocal sources before asking Windows to extract any artwork.
pub(crate) fn local_file(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    path.is_absolute()
        && crate::live::local(path).unwrap_or(false)
        && fs::symlink_metadata(path)
            .is_ok_and(|m| m.is_file() && m.file_attributes() & (0x1000 | 0x40000 | 0x400000) == 0)
}
fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}
fn resource(buf: &[u16], index: i32) -> Option<egui::ColorImage> {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let path = PathBuf::from(std::ffi::OsString::from_wide(
        &buf[..buf.iter().position(|v| *v == 0)?],
    ));
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(ext.as_str(), "exe" | "dll" | "ico" | "icl" | "cpl") || !local_file(&path) {
        return None;
    }
    unsafe {
        let mut icon = HICON::default();
        let hr = SHDefExtractIconW(PCWSTR(buf.as_ptr()), index, 0, Some(&mut icon), None, 128);
        if icon.is_invalid() {
            return None;
        }
        let mut info = ICONINFO::default();
        let ok = hr.is_ok() && GetIconInfo(icon, &mut info).is_ok();
        let _ = DestroyIcon(icon);
        if !ok {
            return None;
        }
        let result = pixels(info.hbmColor);
        let _ = DeleteObject(info.hbmColor);
        let _ = DeleteObject(info.hbmMask);
        result
    }
}
pub fn icon(path: &Path) -> Option<egui::ColorImage> {
    use windows::core::Interface;
    if !local_file(path) {
        return None;
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let result = (|| {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let file: IPersistFile = link.cast().ok()?;
            file.Load(PCWSTR(wide(path).as_ptr()), STGM_READ).ok()?;
            let mut buf = vec![0u16; 32768];
            let mut index = 0;
            if link.GetIconLocation(&mut buf, &mut index).is_ok() {
                if let Some(image) = resource(&buf, index) {
                    return Some(image);
                }
            }
            buf.fill(0);
            link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
                .ok()?;
            resource(&buf, 0)
        })();
        CoUninitialize();
        result
    }
}
pub fn video_frame(path: &Path, side: i32) -> Option<egui::ColorImage> {
    if !local_file(path) {
        return None;
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let result = (|| {
            let factory: IShellItemImageFactory =
                SHCreateItemFromParsingName(PCWSTR(wide(path).as_ptr()), None).ok()?;
            let bitmap = factory
                .GetImage(
                    SIZE { cx: side, cy: side },
                    SIIGBF_THUMBNAILONLY | SIIGBF_SCALEUP,
                )
                .ok()?;
            let result = pixels(bitmap);
            let _ = DeleteObject(bitmap);
            result
        })();
        CoUninitialize();
        result
    }
}
fn pixels(bitmap: HBITMAP) -> Option<egui::ColorImage> {
    unsafe {
        let mut info = BITMAP::default();
        if GetObjectW(
            bitmap,
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut info as *mut BITMAP).cast()),
        ) == 0
        {
            return None;
        }
        let (w, h) = (info.bmWidth, info.bmHeight);
        if !(1..=768).contains(&w) || !(1..=768).contains(&h) {
            return None;
        }
        let mut format = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            h as u32,
            Some(rgba.as_mut_ptr().cast()),
            &mut format,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        if lines != h {
            return None;
        }
        for p in rgba.as_chunks_mut::<4>().0 {
            p.swap(0, 2)
        }
        if rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
            return None;
        }
        Some(egui::ColorImage::from_rgba_premultiplied(
            [w as usize, h as usize],
            &rgba,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_artwork_is_skipped() {
        assert!(icon(Path::new(r"\\example.invalid\share\app.lnk")).is_none());
        assert!(video_frame(Path::new("relative.mp4"), 192).is_none());
    }
    #[test]
    #[ignore = "opt-in local sample video"]
    fn video_sample() {
        let Some(file) = std::env::var_os("ORBIT_VIDEO_CHECK") else {
            return;
        };
        assert!(matches!(
            crate::preview::preview(Path::new(&file)),
            Ok(crate::preview::Preview::Video(..))
        ));
        for side in [192, 640] {
            let img = video_frame(Path::new(&file), side).expect("video still");
            assert!(img.width() <= side as usize && img.height() <= side as usize);
            assert!(img.pixels.iter().any(|c| *c != img.pixels[0]));
            println!("video {:?}", img.size);
        }
    }
    #[test]
    fn duplicated_names_keep_real_paths() {
        let dir = std::env::temp_dir().join(format!("Orbit-desktop-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let own = dir.join("mine");
        let shared = dir.join("common");
        for folder in [&own, &shared] {
            fs::create_dir(folder).unwrap();
            fs::write(folder.join("same.txt"), b"test").unwrap();
        }
        let rows = combine(&own, &shared, false).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].path, own.join("same.txt"));
        assert_eq!(rows[1].path, shared.join("same.txt"));
        assert!(rows[1].name.ends_with("Shared"));
        assert_eq!(combine(&own, &own, false).unwrap().len(), 1);
        assert_eq!(combine(&own, &dir.join("absent"), false).unwrap().len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    #[ignore = "read-only check of the signed-in user's Desktop"]
    fn real_desktop() {
        if std::env::var("ORBIT_TEST_DESKTOP").as_deref() != Ok("1") {
            return;
        }
        let (own, shared) = roots().unwrap();
        let links = list(shared)
            .unwrap()
            .into_iter()
            .filter(|r| r.kind == "LNK")
            .collect::<Vec<_>>();
        let mut tab = Tab::new(own.clone());
        tab.arrive(own.clone(), Nav::Initial, listing(own, false).unwrap());
        for link in &links {
            let i = tab.rows.iter().position(|r| r.path == link.path).unwrap();
            tab.selected.insert(i);
            assert!(shared_selected(&tab));
        }
        let images: Vec<_> = links.iter().filter_map(|r| icon(&r.path)).collect();
        let count = images.len();
        if std::env::var_os("ORBIT_EXPECT_APP_ICONS").is_some() {
            assert!(!links.is_empty());
            assert_eq!(count, links.len());
            for (i, img) in images.iter().enumerate() {
                assert!(img.pixels.iter().any(|c| c.a() > 0));
                assert!(images[..i].iter().all(|other| other.pixels != img.pixels));
            }
        }
        let all = listing(own, true).unwrap();
        println!(
            "{} shared links, {} application icons, {} visible, {} including hidden",
            links.len(),
            count,
            tab.rows.len(),
            all.len()
        );
        assert!(all.len() >= tab.rows.len());
    }
}
