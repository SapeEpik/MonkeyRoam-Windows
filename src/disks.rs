// SPDX-License-Identifier: MPL-2.0
//! Windows storage actions. Never initialize, format or force a dismount.
use super::*;
use std::os::windows::ffi::OsStrExt;
use windows::{
    core::{GUID, PCSTR, PCWSTR, PSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Storage::{FileSystem::*, Vhd::*},
        System::{Com::*, Ioctl::*, IO::DeviceIoControl},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};
fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
fn root(p: &Path) -> bool {
    matches!(
        p.to_str().map(str::as_bytes),
        Some([b'a'..=b'z' | b'A'..=b'Z', b':', b'\\'])
    )
}
struct Sta;
impl Drop for Sta {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}
fn identity(path: &Path) -> Option<Vec<u16>> {
    if !root(path) {
        return None;
    }
    let name = wide(path);
    let mut buf = vec![0; 64];
    unsafe {
        let p = PCWSTR(name.as_ptr());
        if !matches!(GetDriveTypeW(p), 2 | 3 | 5) {
            return None;
        }
        GetVolumeNameForVolumeMountPointW(p, &mut buf).ok()?;
    }
    Some(buf)
}
// Without an expected volume this only probes. Use the canonical command, never the translated display name.
fn eject(path: &Path, expected: Option<&[u16]>) -> windows::core::Result<Option<Vec<u16>>> {
    let Some(id) = identity(path) else {
        return Ok(None);
    };
    if expected.is_some_and(|v| v != id) {
        return Ok(None);
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _sta = Sta;
        let name = wide(path);
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None)?;
        let context: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject)?;
        let menu = Menu(CreatePopupMenu()?);
        context.QueryContextMenu(menu.0, 0, 1, 0x7fff, CMF_NORMAL)?;
        for i in 0..GetMenuItemCount(menu.0) {
            let cmd = GetMenuItemID(menu.0, i);
            if !(1..=0x7fff).contains(&cmd)
                || GetMenuState(menu.0, i as u32, MF_BYPOSITION) & (MF_DISABLED.0 | MF_GRAYED.0)
                    != 0
            {
                continue;
            }
            let mut verb = [0u8; 128];
            if context
                .GetCommandString(
                    (cmd - 1) as usize,
                    GCS_VERBA,
                    None,
                    PSTR(verb.as_mut_ptr()),
                    128,
                )
                .is_err()
            {
                continue;
            }
            if !verb
                .split(|c| *c == 0)
                .next()
                .unwrap_or_default()
                .eq_ignore_ascii_case(b"eject")
            {
                continue;
            }
            if expected.is_some() {
                if identity(path).as_ref() != Some(&id) {
                    return Ok(None);
                }
                context.InvokeCommand(&CMINVOKECOMMANDINFO {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                    fMask: 0x100,
                    lpVerb: PCSTR((cmd - 1) as usize as *const u8),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                })?;
            }
            return Ok(Some(id));
        }
        Ok(None)
    }
}
#[derive(Clone, Debug)]
pub(super) enum Target {
    Image(PathBuf),
    Letter,
}
#[derive(Clone, Debug)]
pub(super) struct Actions {
    pub id: Vec<u16>,
    pub eject: bool,
    pub unmount: Option<Target>,
}
fn record(root: &Path) -> Option<PathBuf> {
    if !self::root(root) {
        return None;
    }
    let letter = root.to_str()?.chars().next()?.to_ascii_uppercase();
    if !('D'..='Z').contains(&letter) {
        return None;
    }
    let file = crate::model::state().with_file_name(format!("assigned-{letter}.txt"));
    file.is_absolute().then_some(file)
}
fn volume_name(id: &[u16]) -> Option<String> {
    String::from_utf16(id.split(|x| *x == 0).next()?).ok()
}
fn assigned(root: &Path, id: &[u16]) -> bool {
    let Some(file) = record(root) else {
        return false;
    };
    let Some(volume) = volume_name(id) else {
        return false;
    };
    if volume.is_empty() || std::fs::read_to_string(file).as_deref().ok() != Some(&volume) {
        return false;
    }
    // Never remove a mount point containing MonkeyRoam, its state or Windows.
    for p in [
        std::env::current_exe().ok(),
        Some(crate::model::state()),
        std::env::var_os("SystemRoot").map(PathBuf::from),
    ] {
        if p.is_none_or(|p| p.starts_with(root)) {
            return false;
        }
    }
    true
}
pub(super) fn probe(p: &Path) -> Option<Actions> {
    let id = identity(p)?;
    let unmount = backing(p)
        .map(Target::Image)
        .or_else(|| assigned(p, &id).then_some(Target::Letter));
    let eject = !matches!(unmount, Some(Target::Image(_)))
        && eject(p, None).ok().flatten().as_ref() == Some(&id);
    Some(Actions { id, eject, unmount })
}
fn release(root: &Path, id: &[u16], target: &Target) -> Result<String, String> {
    if identity(root).as_deref() != Some(id) {
        return Err("Drive changed. Reopen its menu.".into());
    }
    match target {
        Target::Image(image) if backing(root).as_ref() == Some(image) => {
            detach(image)?;
            Ok("Disk image unmounted.".into())
        }
        Target::Letter if assigned(root, id) => {
            let path = wide(root);
            unsafe { DeleteVolumeMountPointW(PCWSTR(path.as_ptr())) }.map_err(|e| e.to_string())?;
            if let Some(file) = record(root) {
                let _ = std::fs::remove_file(file);
            }
            Ok("Drive letter removed. Use Eject before unplugging hardware.".into())
        }
        _ => Err("The mount changed. Reopen the drive menu.".into()),
    }
}

pub(super) fn image_type(path: &Path) -> Option<u32> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "iso" => Some(VIRTUAL_STORAGE_TYPE_DEVICE_ISO),
        "vhd" => Some(VIRTUAL_STORAGE_TYPE_DEVICE_VHD),
        "vhdx" => Some(VIRTUAL_STORAGE_TYPE_DEVICE_VHDX),
        _ => None,
    }
}
struct Disk(HANDLE);
impl Drop for Disk {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
// Read the backing file from the Windows virtual storage dependency chain.
// Only the direct, read-only child is eligible. Never detach a parent or system disk.
fn backing(root: &Path) -> Option<PathBuf> {
    if !self::root(root) {
        return None;
    }
    let mut name = wide(root);
    name.remove(2);
    let mut path = wide(Path::new(r"\\.\"));
    path.pop();
    path.extend(name);
    unsafe {
        let handle = Disk(
            CreateFileW(
                PCWSTR(path.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
            .ok()?,
        );
        // The variable-length table and its UTF-16 strings share one aligned allocation.
        let mut storage = vec![0u64; 16384];
        let ptr = storage.as_mut_ptr().cast::<STORAGE_DEPENDENCY_INFO>();
        (*ptr).Version = STORAGE_DEPENDENCY_INFO_VERSION_2;
        let size = (storage.len() * 8) as u32;
        GetStorageDependencyInformation(
            handle.0,
            GET_STORAGE_DEPENDENCY_FLAG_HOST_VOLUMES,
            size,
            ptr,
            None,
        )
        .ok()
        .ok()?;
        if (*ptr).NumberEntries == 0 {
            return None;
        }
        let e = (*ptr).Anonymous.Version2Entries[0];
        let flags = e.DependencyTypeFlags;
        if flags.0 & DEPENDENT_DISK_FLAG_READ_ONLY.0 == 0
            || flags.0
                & (DEPENDENT_DISK_FLAG_PARENT.0
                    | DEPENDENT_DISK_FLAG_SYSTEM_VOLUME.0
                    | DEPENDENT_DISK_FLAG_SYSTEM_VOLUME_PARENT.0)
                != 0
        {
            return None;
        }
        let read = |s: windows::core::PWSTR| -> Option<String> {
            let off = (s.0 as usize).checked_sub(ptr as usize)?;
            if off >= size as usize || off % 2 != 0 {
                return None;
            }
            let buf = std::slice::from_raw_parts(
                ptr.cast::<u16>().add(off / 2),
                (size as usize - off) / 2,
            );
            String::from_utf16(&buf[..buf.iter().position(|c| *c == 0)?]).ok()
        };
        let host = read(e.HostVolumeName)?;
        let relative = read(e.DependentVolumeRelativePath)?;
        let host = wide(Path::new(&format!("{}\\", host.trim_end_matches('\\'))));
        let mut names = [0; 4096];
        let mut len = 0;
        GetVolumePathNamesForVolumeNameW(PCWSTR(host.as_ptr()), Some(&mut names), &mut len).ok()?;
        let base = names
            .split(|n| *n == 0)
            .find(|s| s.len() == 3 && s[1] == 58)?;
        let p =
            PathBuf::from(String::from_utf16(base).ok()?).join(relative.trim_start_matches('\\'));
        (drive_menu::folder_location(&p) && image_type(&p) == Some(e.VirtualStorageType.DeviceId))
            .then_some(p)
    }
}
fn detach(path: &Path) -> Result<(), String> {
    let disk = open_disk(path, VIRTUAL_DISK_ACCESS_DETACH)?;
    unsafe {
        DetachVirtualDisk(disk.0,DETACH_VIRTUAL_DISK_FLAG_NONE,0).ok().map_err(|e|format!("Windows could not detach the image. Close open files and check that it is mounted. {e}"))
    }
}
fn open_disk(path: &Path, access: VIRTUAL_DISK_ACCESS_MASK) -> Result<Disk, String> {
    let kind = image_type(path).ok_or("Select an ISO, VHD or VHDX file.")?;
    if !drive_menu::folder_location(path)
        || !path.is_file()
        || path.as_os_str().encode_wide().any(|c| c == 0)
    {
        return Err("Choose an existing disk image.".into());
    }
    let disk_type = VIRTUAL_STORAGE_TYPE {
        DeviceId: kind,
        VendorId: VIRTUAL_STORAGE_TYPE_VENDOR_MICROSOFT,
    };
    let file = wide(path);
    let mut h = HANDLE::default();
    unsafe {
        OpenVirtualDisk(
            &disk_type,
            PCWSTR(file.as_ptr()),
            access,
            OPEN_VIRTUAL_DISK_FLAG_NONE,
            None,
            &mut h,
        )
        .ok()
        .map_err(|e| e.to_string())?;
        Ok(Disk(h))
    }
}
fn attach(path: &Path) -> Result<Disk, String> {
    let disk = open_disk(
        path,
        VIRTUAL_DISK_ACCESS_ATTACH_RO | VIRTUAL_DISK_ACCESS_DETACH,
    )?;
    unsafe {
        AttachVirtualDisk(
            disk.0,
            None,
            ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY | ATTACH_VIRTUAL_DISK_FLAG_PERMANENT_LIFETIME,
            0,
            None,
            None,
        )
        .ok()
        .map_err(|e| e.to_string())?;
        Ok(disk)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Volume {
    path: PathBuf,
    label: String,
    serial: u32,
    size: u64,
}
fn basic(info: &PARTITION_INFORMATION_EX) -> bool {
    if info.IsServicePartition.as_bool() || info.PartitionNumber == 0 {
        return false;
    }
    // Check the union discriminator before accessing the corresponding field.
    unsafe {
        match info.PartitionStyle {
            PARTITION_STYLE_GPT => {
                let g = info.Anonymous.Gpt;
                g.PartitionType == GUID::from_u128(0xebd0a0a2_b9e5_4433_87c0_68b6b72699c7)
                    && g.Attributes.0 == 0
            }
            PARTITION_STYLE_MBR => {
                let m = info.Anonymous.Mbr;
                m.RecognizedPartition.as_bool()
                    && !m.BootIndicator.as_bool()
                    && matches!(m.PartitionType, 1 | 4 | 6 | 7 | 11 | 12 | 14)
            }
            _ => false,
        }
    }
}
// Accept only mountless, recognized data partitions. Never offer EFI, recovery,
// reserved, hidden, bootable MBR or GPT no-default-letter partitions.
fn candidate(path: &Path) -> Option<Volume> {
    let name = wide(path);
    let p = PCWSTR(name.as_ptr());
    unsafe {
        let mut names = [0; 4];
        let mut len = 0;
        GetVolumePathNamesForVolumeNameW(p, Some(&mut names), &mut len).ok()?;
        if names[0] != 0 || !matches!(GetDriveTypeW(p), 2 | 3) {
            return None;
        }
        let mut device = name.clone();
        device.remove(device.len() - 2);
        let disk = Disk(
            CreateFileW(
                PCWSTR(device.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
            .ok()?,
        );
        let mut info = PARTITION_INFORMATION_EX::default();
        let mut returned = 0;
        DeviceIoControl(
            disk.0,
            IOCTL_DISK_GET_PARTITION_INFO_EX,
            None,
            0,
            Some((&mut info as *mut PARTITION_INFORMATION_EX).cast()),
            std::mem::size_of_val(&info) as u32,
            Some(&mut returned),
            None,
        )
        .ok()?;
        if returned as usize != std::mem::size_of_val(&info) || !basic(&info) {
            return None;
        }
        let mut serial = 0;
        let mut label = [0; 261];
        let mut kind = [0; 32];
        GetVolumeInformationW(
            p,
            Some(&mut label),
            Some(&mut serial),
            None,
            None,
            Some(&mut kind),
        )
        .ok()?;
        let text =
            |v: &[u16]| String::from_utf16_lossy(v.split(|n| *n == 0).next().unwrap_or_default());
        let fs = text(&kind);
        if !matches!(fs.as_str(), "NTFS" | "exFAT" | "FAT32" | "FAT" | "ReFS") {
            return None;
        }
        let mut size = 0;
        GetDiskFreeSpaceExW(p, None, Some(&mut size), None).ok()?;
        Some(Volume {
            path: path.into(),
            label: format!("{} · {} · {}", text(&label), fs, bytes(size)),
            serial,
            size,
        })
    }
}
fn volumes() -> Result<Vec<Volume>, String> {
    let mut out = Vec::new();
    let mut buf = [0; 128];
    unsafe {
        let search = FindFirstVolumeW(&mut buf).map_err(|e| e.to_string())?;
        loop {
            let path = PathBuf::from(String::from_utf16_lossy(
                buf.split(|c| *c == 0).next().unwrap_or_default(),
            ));
            if let Some(v) = candidate(&path) {
                out.push(v)
            }
            if let Err(e) = FindNextVolumeW(search, &mut buf) {
                let _ = FindVolumeClose(search);
                if e.code() != windows::Win32::Foundation::ERROR_NO_MORE_FILES.to_hresult() {
                    return Err(e.to_string());
                }
                break;
            }
        }
    }
    Ok(out)
}
fn available(mask: u32) -> impl Iterator<Item = char> {
    ('D'..='Z').filter(move |&ch| mask != 0 && mask & (1 << (ch as u8 - b'A')) == 0)
}
fn assign(v: &Volume, letter: char) -> Result<(), String> {
    if !available(unsafe { GetLogicalDrives() }).any(|ch| ch == letter)
        || candidate(&v.path).as_ref() != Some(v)
    {
        return Err("The volume or letter changed. Refresh and try again.".into());
    }
    let at = wide(Path::new(&format!("{letter}:\\")));
    let src = wide(&v.path);
    unsafe { SetVolumeMountPointW(PCWSTR(at.as_ptr()), PCWSTR(src.as_ptr())) }
        .map_err(|e| e.to_string())?;
    if let Some(file) = record(Path::new(&format!("{letter}:\\"))) {
        std::fs::write(file,v.path.to_string_lossy().as_bytes()).map_err(|_|format!("Mounted as {letter}: but MonkeyRoam could not save the assignment. Use Disk Management to remove the letter."))?;
    }
    Ok(())
}
type DriveTarget = (Vec<u16>, Target);
#[derive(Default)]
pub(super) struct Panel {
    pub open: bool,
    eject: Option<(PathBuf, Vec<u16>)>,
    unmount: Option<(PathBuf, Option<DriveTarget>)>,
    image: String,
    volumes: Option<Result<Vec<Volume>, String>>,
    scan: Option<Receiver<Result<Vec<Volume>, String>>>,
    selected: Option<usize>,
    letter: Option<char>,
    picker: Option<crate::picker::Picker>,
}
impl Panel {
    fn content(&mut self, ui: &mut egui::Ui, ctx: &Context, demo: bool) -> (&'static str, bool) {
        ui.set_width(430.);
        let (label, ready) = if let Some((path, drive)) = &self.unmount {
            ui.heading("Unmount disk");
            ui.strong(path.display().to_string());
            match drive {
                Some((_, Target::Letter)) => {
                    ui.label("Remove this drive letter from Windows? Files remain on the disk. This does not eject hardware.");
                }
                _ => {
                    if let Some((_, Target::Image(image))) = drive {
                        ui.weak(image.display().to_string());
                    }
                    ui.label("Close files first. Unmounting disconnects every volume on this disk image. The image file stays in place.");
                }
            }
            ("Unmount", true)
        } else if let Some((path, _)) = &self.eject {
            ui.heading(format!("Eject {}?", path.display()));
            ui.label("Windows may disconnect every volume on this device. Save your work and close files first.");
            ui.weak("Wait for Windows to confirm safe removal before unplugging.");
            ("Eject", true)
        } else {
            ui.heading("Mount disk");
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(self.volumes.is_none() && self.scan.is_none(), "Disk image")
                    .clicked()
                {
                    self.volumes = None;
                    self.scan = None;
                }
                if ui
                    .selectable_label(
                        self.volumes.is_some() || self.scan.is_some(),
                        "Volume without a letter",
                    )
                    .clicked()
                    && !demo
                {
                    self.selected = None;
                    self.letter = None;
                    self.volumes = None;
                    let (tx, rx) = mpsc::channel();
                    self.scan = Some(rx);
                    let wake = ctx.clone();
                    thread::spawn(move || {
                        let _ = tx.send(volumes());
                        wake.request_repaint();
                    });
                }
            });
            ui.separator();
            if self.scan.is_some() {
                crate::progress::busy(ui);
                ("Mount", false)
            } else if let Some(list) = &self.volumes {
                ui.label("Select a data volume and a free drive letter.");
                match list {
                    Err(e) => {
                        ui.label(e);
                    }
                    Ok(v) if v.is_empty() => {
                        ui.weak("No eligible unmounted data volumes found.");
                    }
                    Ok(v) => {
                        egui::ScrollArea::vertical()
                            .max_height(155.)
                            .show(ui, |ui| {
                                for (i, item) in v.iter().enumerate() {
                                    ui.selectable_value(&mut self.selected, Some(i), &item.label)
                                        .on_hover_text(item.path.display().to_string());
                                }
                            });
                        egui::ComboBox::from_id_salt("mount-letter")
                            .selected_text(
                                self.letter
                                    .map_or("Choose letter".into(), |c| format!("{c}:")),
                            )
                            .show_ui(ui, |ui| {
                                for c in available(letters()) {
                                    ui.selectable_value(&mut self.letter, Some(c), format!("{c}:"));
                                }
                            });
                    }
                }
                ui.weak("The assignment persists in Windows and may require administrator rights.");
                (
                    "Assign letter",
                    self.selected.is_some() && self.letter.is_some(),
                )
            } else {
                ui.label("ISO, VHD or VHDX · Read-only");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.image)
                            .desired_width(330.)
                            .hint_text("Disk image path"),
                    );
                    if ui
                        .add_enabled(!demo, egui::Button::new("Browse…"))
                        .clicked()
                    {
                        self.picker = Some(crate::picker::Picker::file(
                            crate::picker::Mode::Disk,
                            &self.image,
                        ));
                    }
                });
                ui.weak("Only mount trusted images. Windows keeps the disk attached after MonkeyRoam closes.");
                let path = Path::new(self.image.trim().trim_matches('"'));
                (
                    "Mount",
                    drive_menu::folder_location(path) && image_type(path).is_some(),
                )
            }
        };

        (label, ready)
    }
}
pub(super) fn letters() -> u32 {
    unsafe { GetLogicalDrives() }
}
impl App {
    pub(super) fn show_unmount(&mut self, path: PathBuf, drive: Option<DriveTarget>) {
        self.disks = Panel {
            open: true,
            unmount: Some((path, drive)),
            ..Default::default()
        };
    }
    pub(super) fn show_eject(&mut self, path: PathBuf, identity: Vec<u16>) {
        self.disks = Panel {
            open: true,
            eject: Some((path, identity)),
            ..Default::default()
        };
    }
    pub(super) fn show_mount(&mut self, path: Option<PathBuf>) {
        self.disks = Panel {
            open: true,
            image: path
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            ..Default::default()
        };
    }
    fn disk_job(
        &mut self,
        ctx: &Context,
        work: impl FnOnce() -> Result<String, String> + Send + 'static,
    ) {
        if self.demo || self.active_operations() {
            return;
        }
        self.busy = true;
        self.notice = "Waiting for Windows…".into();
        send(
            self.tx.clone(),
            ctx.clone(),
            move || Msg::DiskResult(work()),
        );
    }
    pub(super) fn disks_ui(&mut self, ctx: &Context) {
        let blocked = self.active_operations();
        let panel = &mut self.disks;
        let mut run = false;
        let mut cancel = false;
        if let Some(rx) = &panel.scan {
            if let Ok(result) = rx.try_recv() {
                panel.scan = None;
                panel.volumes = Some(result);
            }
        }
        if panel.picker.is_some() {
            if let Some(path) = crate::picker::Picker::show(
                &mut panel.picker,
                ctx,
                &self.tabs[self.panes[self.active]].at,
                &self.favorites.pins,
                &self.drives,
            ) {
                panel.image = path.display().to_string();
            }
            return;
        }
        let response = egui::Modal::new("disk-actions".into()).show(ctx, |ui| {
            let (label, ready) = panel.content(ui, ctx, self.demo);
            if blocked {
                ui.label("Wait for active operations to finish.");
            }
            ui.separator();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                run = ui
                    .add_enabled(ready && !blocked, egui::Button::new(label))
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if cancel || response.should_close() {
            panel.open = false;
            return;
        }
        if !run {
            return;
        }
        panel.open = false;
        if let Some((path, drive)) = panel.unmount.take() {
            self.disk_job(ctx, move || {
                if let Some((id, target)) = drive {
                    return release(&path, &id, &target);
                }
                detach(&path)?;
                Ok("Disk image unmounted.".into())
            });
        } else if let Some((path, id)) = panel.eject.take() {
            self.disk_job(ctx, move || {
                eject(&path, Some(&id))
                    .map_err(|e| format!("Windows could not eject the drive. {e}"))?
                    .ok_or("Drive changed or Eject unavailable.")?;
                Ok("Eject requested. Wait for Windows to confirm safe removal.".into())
            });
        } else if let Some(Ok(list)) = panel.volumes.take() {
            let (Some(i), Some(c)) = (panel.selected, panel.letter) else {
                return;
            };
            let Some(v) = list.get(i).cloned() else {
                return;
            };
            self.disk_job(ctx, move || {
                assign(&v, c)?;
                Ok(format!("Mounted as {c}:"))
            });
        } else {
            let path = PathBuf::from(panel.image.trim().trim_matches('"'));
            self.disk_job(ctx, move || {
                attach(&path)?;
                Ok("Image mounted read-only. Check Drives for new volumes.".into())
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn storage_guards() {
        assert!(root(Path::new(r"E:\")));
        assert!(record(Path::new(r"C:\")).is_none());
        assert!(record(Path::new(r"D:\folder")).is_none());
        assert!(release(Path::new("not a drive"), &[], &Target::Letter).is_err());
        for p in [r"C:\Windows", r"\\server\share", r"C:", r"\\.\E:\"] {
            assert!(!root(Path::new(p)));
        }
        for p in ["file.ISO", "x.VhD", "a.VHDX"] {
            assert!(image_type(Path::new(p)).is_some());
        }
        for p in ["a.zip", "file.iso.exe", "a.img"] {
            assert!(image_type(Path::new(p)).is_none());
        }
        assert!(attach(Path::new(r"\\.\a.iso")).is_err());
        assert_eq!(available(0).count(), 0);
        assert_eq!(available(15).next(), Some('E'));
        assert_eq!(available(u32::MAX).count(), 0);
        let mut info = PARTITION_INFORMATION_EX {
            PartitionNumber: 1,
            PartitionStyle: PARTITION_STYLE_GPT,
            ..Default::default()
        };
        info.Anonymous.Gpt = PARTITION_INFORMATION_GPT::default();
        assert!(!basic(&info));
        info.Anonymous.Gpt.PartitionType = GUID::from_u128(0xebd0a0a2_b9e5_4433_87c0_68b6b72699c7);
        assert!(basic(&info));
        info.Anonymous.Gpt.Attributes.0 = 1;
        assert!(!basic(&info));
        info.PartitionStyle = PARTITION_STYLE_MBR;
        info.Anonymous.Mbr = PARTITION_INFORMATION_MBR {
            PartitionType: 7,
            RecognizedPartition: true.into(),
            ..Default::default()
        };
        assert!(basic(&info));
        info.Anonymous.Mbr.BootIndicator = true.into();
        assert!(!basic(&info));
    }
    #[test]
    #[ignore = "temporary read-only ISO fixture"]
    fn temporary_iso() {
        let Some(p) = std::env::var_os("ORBIT_TEST_ISO") else {
            return;
        };
        let before = letters();
        let disk = attach(Path::new(&p)).unwrap();
        drop(disk);
        let mut found = None;
        for _ in 0..40 {
            for c in available(before) {
                if letters() & (1 << (c as u8 - b'A')) != 0 {
                    let root = PathBuf::from(format!("{c}:\\"));
                    if backing(&root).as_deref() == Some(Path::new(&p)) {
                        found = Some(root);
                        break;
                    }
                }
            }
            if found.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let result = found
            .as_deref()
            .and_then(|root| probe(root).map(|a| (root, a)));
        let Some((
            root,
            Actions {
                id,
                unmount: Some(target),
                ..
            },
        )) = result
        else {
            let _ = detach(Path::new(&p));
            panic!("image lookup failed")
        };
        assert!(release(root, &[], &target).is_err());
        let result = release(root, &id, &target);
        if result.is_err() {
            let _ = detach(Path::new(&p));
        }
        result.unwrap();
        assert!(backing(root).is_none());
        volumes().unwrap();
    }
    #[test]
    #[ignore = "read-only Windows eject verb check"]
    fn probe_removable() {
        let Some(root) = std::env::var_os("ORBIT_EJECT_PROBE") else {
            return;
        };
        let result = eject(Path::new(&root), None).unwrap();
        assert!(result.is_some(), "No enabled Windows Eject command");
    }
}
