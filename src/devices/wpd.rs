// SPDX-License-Identifier: MPL-2.0
//! WPD objects and streams never leave the worker's COM apartment.
use super::*;
use windows::{
    core::{w, HSTRING, PWSTR},
    Win32::{Devices::PortableDevices::*, System::Com::*},
};
pub(super) struct Apartment;
impl Apartment {
    pub fn new() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
// WPD allocates each string separately, including partial enumeration results.
struct Strings(Vec<PWSTR>);
impl Drop for Strings {
    fn drop(&mut self) {
        for s in &self.0 {
            unsafe { CoTaskMemFree(Some(s.0.cast())) }
        }
    }
}
fn text(s: PWSTR) -> Result<String> {
    if s.is_null() {
        return Err(error("Missing device identifier"));
    }
    unsafe { s.to_string() }.map_err(|_| error("Invalid Unicode from device"))
}
fn owned(s: PWSTR) -> Result<String> {
    let _free = Strings(vec![s]);
    text(s)
}
pub(super) fn devices() -> Result<Vec<Item>> {
    unsafe {
        let manager: IPortableDeviceManager =
            CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER)?;
        let mut n = 0;
        manager.GetDevices(std::ptr::null_mut(), &mut n)?;
        if n == 0 {
            return Ok(vec![]);
        }
        if n > 1024 {
            return Err(error("Too many connected devices"));
        }
        let mut ids = Strings(vec![PWSTR::null(); n as usize]);
        manager.GetDevices(ids.0.as_mut_ptr(), &mut n)?;
        let mut items = vec![];
        for &s in ids.0.iter().take(n as usize) {
            let id = text(s)?;
            let mut buf = vec![0u16; 1024];
            let mut len = buf.len() as u32;
            let name = manager
                .GetDeviceFriendlyName(s, PWSTR(buf.as_mut_ptr()), &mut len)
                .ok()
                .map(|_| {
                    String::from_utf16_lossy(
                        &buf[..buf.iter().position(|v| *v == 0).unwrap_or(buf.len())],
                    )
                })
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("Portable device {}", items.len() + 1));
            items.push(Item::folder(id, name))
        }
        Ok(items)
    }
}
pub(super) struct Device {
    pub id: String,
    device: IPortableDevice,
    content: IPortableDeviceContent,
    writable: bool,
}
impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.Close();
        }
    }
}
impl Device {
    pub fn open(id: &str) -> Result<Self> {
        Self::connect(id, true)
    }
    pub fn inspect(id: &str) -> Result<Self> {
        Self::connect(id, false)
    }
    fn connect(id: &str, write: bool) -> Result<Self> {
        unsafe {
            let device: IPortableDevice =
                CoCreateInstance(&PortableDeviceFTM, None, CLSCTX_INPROC_SERVER)?;
            let client: IPortableDeviceValues =
                CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER)?;
            client.SetStringValue(&WPD_CLIENT_NAME, w!("MonkeyRoam"))?;
            client.SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 0)?;
            client.SetUnsignedIntegerValue(&WPD_CLIENT_MINOR_VERSION, 15)?;
            client.SetUnsignedIntegerValue(&WPD_CLIENT_REVISION, 0)?;
            let key = HSTRING::from(id);
            let writable = write && device.Open(&key, &client).is_ok();
            if !writable {
                client.SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, 0x80000000)?;
                device.Open(&key, &client)?;
            }
            let content = device.Content()?;
            Ok(Self {
                id: id.into(),
                device,
                content,
                writable,
            })
        }
    }
    pub fn send(&self, parent: &str, path: &Path, job: &Job) -> Result<()> {
        let name = path
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or_else(|| error("Choose a file"))?;
        model::validate_leaf(name).map_err(error)?;
        let file = archive::input(path)?;
        let size = file.metadata()?.len();
        self.write_object(parent, name, Some(file), size, job)
    }
    pub fn create(&self, parent: &str, name: &str, folder: bool, job: &Job) -> Result<()> {
        self.write_object(parent, name, (!folder).then(io::empty), 0, job)
    }
    fn write_object(
        &self,
        parent: &str,
        name: &str,
        file: Option<impl Read>,
        size: u64,
        job: &Job,
    ) -> Result<()> {
        if !self.writable {
            return Err(error("Windows opened this device read-only"));
        }
        check_name(name, &self.list(parent, job)?)?;
        job.total.store(size, Relaxed);
        job.check()?;
        unsafe {
            let props: IPortableDeviceValues =
                CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER)?;
            props.SetStringValue(&WPD_OBJECT_PARENT_ID, &HSTRING::from(parent))?;
            props.SetStringValue(&WPD_OBJECT_NAME, &HSTRING::from(name))?;
            props.SetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME, &HSTRING::from(name))?;
            let Some(file) = file else {
                props.SetGuidValue(&WPD_OBJECT_CONTENT_TYPE, &WPD_CONTENT_TYPE_FOLDER)?;
                props.SetGuidValue(&WPD_OBJECT_FORMAT, &WPD_OBJECT_FORMAT_PROPERTIES_ONLY)?;
                let mut id = PWSTR::null();
                self.content
                    .CreateObjectWithPropertiesOnly(&props, &mut id)?;
                drop(Strings(vec![id]));
                return Ok(());
            };
            props.SetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE, size)?;
            props.SetGuidValue(&WPD_OBJECT_CONTENT_TYPE, &WPD_CONTENT_TYPE_GENERIC_FILE)?;
            props.SetGuidValue(&WPD_OBJECT_FORMAT, &WPD_OBJECT_FORMAT_UNSPECIFIED)?;
            let mut stream = None;
            let mut chunk = 0;
            self.content.CreateObjectWithPropertiesAndData(
                &props,
                &mut stream,
                &mut chunk,
                std::ptr::null_mut(),
            )?;
            let mut stream = Stream(
                stream.ok_or_else(|| error("Device refused the upload"))?,
                chunk,
            );
            let result = copy_stream(file, &mut stream, size, job)
                .and_then(|_| stream.0.Commit(STGC_DEFAULT).map_err(Into::into));
            if result.is_err() {
                let _ = stream.0.Revert();
            }
            result
        }
    }
}
impl Source for Device {
    fn list(&self, parent: &str, job: &Job) -> Result<Vec<Item>> {
        unsafe {
            let iter = self.content.EnumObjects(0, &HSTRING::from(parent), None)?;
            let props = self.content.Properties()?;
            let keys: IPortableDeviceKeyCollection =
                CoCreateInstance(&PortableDeviceKeyCollection, None, CLSCTX_INPROC_SERVER)?;
            for key in [
                WPD_OBJECT_NAME,
                WPD_OBJECT_ORIGINAL_FILE_NAME,
                WPD_OBJECT_CONTENT_TYPE,
                WPD_OBJECT_SIZE,
                WPD_OBJECT_DATE_MODIFIED,
                WPD_FUNCTIONAL_OBJECT_CATEGORY,
                WPD_STORAGE_CAPACITY,
                WPD_STORAGE_FREE_SPACE_IN_BYTES,
            ] {
                keys.Add(&key)?
            }
            let mut rows = vec![];
            loop {
                job.check()?;
                let mut ids = Strings(vec![PWSTR::null(); 32]);
                let mut n = 0;
                let hr = iter.Next(&mut ids.0, &mut n);
                hr.ok()?;
                if n == 0 {
                    break;
                }
                for &s in ids.0.iter().take(n as usize) {
                    job.check()?;
                    let id = text(s)?;
                    let values = props.GetValues(s, &keys)?;
                    let kind = values.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE)?;
                    let storage = kind == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT;
                    if storage
                        && values.GetGuidValue(&WPD_FUNCTIONAL_OBJECT_CATEGORY).ok()
                            != Some(WPD_FUNCTIONAL_CATEGORY_STORAGE)
                    {
                        continue;
                    }
                    let folder = storage || kind == WPD_CONTENT_TYPE_FOLDER;
                    let name = values
                        .GetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME)
                        .ok()
                        .and_then(|v| owned(v).ok())
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            values
                                .GetStringValue(&WPD_OBJECT_NAME)
                                .ok()
                                .and_then(|v| owned(v).ok())
                        })
                        .ok_or_else(|| error("Unnamed device object"))?;
                    let size = if storage {
                        values
                            .GetUnsignedLargeIntegerValue(&WPD_STORAGE_CAPACITY)
                            .ok()
                    } else {
                        values.GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE).ok()
                    };
                    let free = values
                        .GetUnsignedLargeIntegerValue(&WPD_STORAGE_FREE_SPACE_IN_BYTES)
                        .ok();
                    let media = kind == WPD_CONTENT_TYPE_IMAGE
                        || kind == WPD_CONTENT_TYPE_VIDEO
                        || is_media(&name);
                    let modified = values
                        .GetValue(&WPD_OBJECT_DATE_MODIFIED)
                        .ok()
                        .and_then(|v| {
                            StructuredStorage::PropVariantToFileTime(
                                &v,
                                windows::Win32::System::Variant::PSTF_LOCAL,
                            )
                            .ok()
                        })
                        .map_or(0, |t| {
                            ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
                        });
                    rows.push(Item {
                        modified,
                        id,
                        name,
                        folder,
                        media,
                        size,
                        free,
                    });
                    if rows.len() > LIMIT {
                        return Err(error("Too many device items"));
                    }
                }
                if hr.0 == 1 {
                    break;
                }
            }
            rows.sort_by_cached_key(|r| (!r.folder, r.name.to_lowercase()));
            Ok(rows)
        }
    }
    fn reader(&self, id: &str) -> Result<Box<dyn Read>> {
        self.stream(id, false)
    }
}
impl Device {
    pub(super) fn stream(&self, id: &str, thumb: bool) -> Result<Box<dyn Read>> {
        let mut stream = None;
        let mut chunk = 0;
        unsafe {
            self.content.Transfer()?.GetStream(
                &HSTRING::from(id),
                if thumb {
                    &WPD_RESOURCE_THUMBNAIL
                } else {
                    &WPD_RESOURCE_DEFAULT
                },
                0,
                &mut chunk,
                &mut stream,
            )?
        };
        Ok(Box::new(Stream(
            stream.ok_or_else(|| error("Cannot read device file"))?,
            chunk,
        )))
    }
}
fn is_media(name: &str) -> bool {
    matches!(
        name.rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .as_deref(),
        Some(
            "jpg"
                | "jpeg"
                | "heic"
                | "heif"
                | "png"
                | "gif"
                | "webp"
                | "tiff"
                | "dng"
                | "cr2"
                | "cr3"
                | "nef"
                | "arw"
                | "raf"
                | "avif"
                | "mov"
                | "mp4"
                | "m4v"
                | "avi"
                | "mts"
                | "mkv"
                | "3gp"
                | "webm"
        )
    )
}
struct Stream(IStream, u32);
impl Stream {
    fn limit(&self, len: usize) -> u32 {
        len.min(if self.1 == 0 { 65536 } else { self.1 as usize }) as u32
    }
}
impl Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> Result<usize> {
        let mut n = 0;
        unsafe {
            self.0
                .Read(b.as_mut_ptr().cast(), self.limit(b.len()), Some(&mut n))
                .ok()?
        };
        Ok(n as usize)
    }
}
impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> Result<usize> {
        let mut n = 0;
        unsafe {
            self.0
                .Write(b.as_ptr().cast(), self.limit(b.len()), Some(&mut n))
                .ok()?
        };
        Ok(n as usize)
    }
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[test]
#[ignore = "Creates and removes a unique test folder and empty text file on the explicitly selected device"]
fn live_creation() -> Result<()> {
    let target =
        std::env::var("MR_WRITE_TEST_DEVICE").map_err(|_| error("Choose a device explicitly"))?;
    let _com = Apartment::new()?;
    let items = devices()?;
    let mut matches = items.iter().filter(|d| d.name == target && !d.disk());
    let phone = matches.next().ok_or_else(|| error("Phone unavailable"))?;
    if matches.next().is_some() {
        return Err(error("Ambiguous device"));
    }
    let device = Device::open(&phone.id)?;
    let job = Job::default();
    let list = |id: &str| device.list(id, &job);
    let root = list("DEVICE")?
        .into_iter()
        .find(|r| r.folder)
        .ok_or_else(|| error("Unlock phone"))?;
    let dir = list(&root.id)?
        .into_iter()
        .find(|d| d.folder && d.name == "Download")
        .ok_or_else(|| error("No Download directory"))?;
    let guid = unsafe { CoCreateGuid()? }.to_u128();
    let folder = format!("MonkeyRoam-test-{guid:032x}");
    let file = format!("empty-{guid:032x}.txt");
    let find = |id: &str, name: &str| -> Result<Option<Item>> {
        Ok(list(id)?.into_iter().find(|r| r.name == name))
    };
    if find(&dir.id, &folder)?.is_some() {
        return Err(error("Test name exists"));
    }
    println!("Test folder {folder}");
    device.create(&dir.id, &folder, true, &job)?;
    let created = find(&dir.id, &folder)?
        .filter(|r| r.folder)
        .ok_or_else(|| error("Folder not visible"))?;
    let result = device.create(&created.id, &file, false, &job);
    let entries = list(&created.id)?;
    let remove = |id: &str| -> Result<()> {
        unsafe {
            let ids: IPortableDevicePropVariantCollection = CoCreateInstance(
                &PortableDevicePropVariantCollection,
                None,
                CLSCTX_INPROC_SERVER,
            )?;
            ids.Add(&windows::core::PROPVARIANT::from(id))?;
            let mut results = None;
            device.content.Delete(
                PORTABLE_DEVICE_DELETE_NO_RECURSION.0 as u32,
                &ids,
                &mut results,
            )?;
        }
        Ok(())
    };
    let mut verified = false;
    for child in entries {
        if child.name == file && !child.folder && child.size == Some(0) {
            remove(&child.id)?;
            verified = true;
        }
    }
    if !list(&created.id)?.is_empty() {
        return Err(error("Unexpected contents. Kept folder intact."));
    }
    if find(&dir.id, &folder)?.is_some_and(|r| r.id == created.id && r.folder) {
        remove(&created.id)?
    }
    if find(&dir.id, &folder)?.is_some() {
        return Err(error("Folder still present"));
    }
    println!("Verified cleanup of test objects");
    result?;
    if !verified {
        return Err(error("No zero-byte file found"));
    }
    Ok(())
}
