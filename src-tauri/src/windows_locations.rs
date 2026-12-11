use crate::file_tags::{Item, Tags};
use std::{
    fs::{Metadata, OpenOptions},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows::{
    core::{Interface, HSTRING, PCSTR, PCWSTR, PSTR},
    Win32::{
        Foundation::S_OK,
        Storage::EnhancedStorage::PKEY_Keywords,
        System::Com::{
            CoInitializeEx, CoTaskMemFree, CoUninitialize,
            StructuredStorage::{
                InitPropVariantFromStringVector, PropVariantClear, PropVariantToStringVectorAlloc,
            },
            COINIT_APARTMENTTHREADED,
        },
        UI::{
            Shell::{
                BHID_SFUIObject, IContextMenu, IShellItem, PropertiesSystem::*,
                SHCreateItemFromParsingName, CMF_NORMAL, CMINVOKECOMMANDINFO, GCS_VERBA,
            },
            WindowsAndMessaging::{CreatePopupMenu, DestroyMenu},
        },
    },
};

struct Apartment;
impl Apartment {
    fn enter() -> Result<Self, String> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map(|_| Self)
            .map_err(|e| e.to_string())
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub fn identity(path: &Path, meta: &Metadata) -> Result<String, String> {
    use windows_sys::Win32::Storage::FileSystem::*;
    let f = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .map_err(|e| e.to_string())?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } != 0
        && (info.nFileIndexHigh != 0 || info.nFileIndexLow != 0)
    {
        Ok(format!(
            "{}:{}:{}:{}",
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
            meta.creation_time()
        ))
    } else {
        Ok(format!(
            "{}:{}",
            path.to_string_lossy().to_lowercase(),
            meta.creation_time()
        ))
    }
}

// Resolve a locally tagged item even when Explorer renamed it outside Filepace.
pub fn moved_path(old: &Path, id: &str) -> Option<PathBuf> {
    use std::os::windows::{ffi::OsStringExt, io::FromRawHandle};
    use windows_sys::Win32::{Foundation::INVALID_HANDLE_VALUE, Storage::FileSystem::*};
    let mut parts = id.split(':');
    let _serial = parts.next()?.parse::<u32>().ok()?;
    let hi = parts.next()?.parse::<u32>().ok()? as u64;
    let lo = parts.next()?.parse::<u32>().ok()? as u64;
    let root = old.ancestors().last()?;
    let volume = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(root)
        .ok()?;
    let descriptor = FILE_ID_DESCRIPTOR {
        dwSize: std::mem::size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: FileIdType,
        Anonymous: FILE_ID_DESCRIPTOR_0 {
            FileId: ((hi << 32) | lo) as i64,
        },
    };
    let handle = unsafe {
        OpenFileById(
            volume.as_raw_handle(),
            &descriptor,
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let file = unsafe { std::fs::File::from_raw_handle(handle) };
    let mut buf = vec![0u16; 32768];
    let n = unsafe {
        GetFinalPathNameByHandleW(file.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
    } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let path = PathBuf::from(std::ffi::OsString::from_wide(&buf[..n]));
    let normalized = dunce::simplified(&path).to_path_buf();
    (identity(&normalized, &normalized.symlink_metadata().ok()?)
        .ok()?
        .as_str()
        == id)
        .then_some(normalized)
}
fn store(path: &Path, flags: GETPROPERTYSTOREFLAGS) -> windows::core::Result<IPropertyStore> {
    unsafe { SHGetPropertyStoreFromParsingName(&HSTRING::from(path.as_os_str()), None, flags) }
}
pub fn read(path: &Path, editing: bool) -> Result<Item, String> {
    let mut item = Item {
        tags: Tags::new(),
        local: true,
        identity: None,
    };
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && !crate::is_link(&m))
    {
        return Ok(item);
    }
    let _com = Apartment::enter()?;
    let Ok(props) = store(path, GPS_DEFAULT) else {
        return Ok(item);
    };
    unsafe {
        let mut val = props.GetValue(&PKEY_Keywords).map_err(|e| e.to_string())?;
        let mut strings = std::ptr::null_mut();
        let mut count = 0;
        if PropVariantToStringVectorAlloc(&val, &mut strings, &mut count).is_ok()
            && !strings.is_null()
        {
            for ptr in std::slice::from_raw_parts(strings, count as usize) {
                if let Ok(name) = ptr.to_string() {
                    item.tags.insert(name, 0);
                }
                CoTaskMemFree(Some(ptr.0.cast()));
            }
            CoTaskMemFree(Some(strings.cast()));
        }
        let _ = PropVariantClear(&mut val);
        if editing {
            drop(props);
            if let Ok(writer) = store(path, GPS_READWRITE | GPS_HANDLERPROPERTIESONLY) {
                item.local = !writer
                    .cast::<IPropertyStoreCapabilities>()
                    .is_ok_and(|cap| cap.IsPropertyWritable(&PKEY_Keywords) == S_OK);
            }
        } else {
            item.local = false;
        }
    }
    Ok(item)
}
pub fn write(path: &Path, tags: &Tags) -> Result<(), String> {
    let _com = Apartment::enter()?;
    let writer =
        store(path, GPS_READWRITE | GPS_HANDLERPROPERTIESONLY).map_err(|e| e.to_string())?;
    let strings: Vec<_> = tags.keys().map(HSTRING::from).collect();
    let ptrs: Vec<_> = strings.iter().map(|s| PCWSTR(s.as_ptr())).collect();
    unsafe {
        let mut val = InitPropVariantFromStringVector(Some(&ptrs)).map_err(|e| e.to_string())?;
        let result = writer.SetValue(&PKEY_Keywords, &val);
        let _ = PropVariantClear(&mut val);
        result
            .and_then(|_| writer.Commit())
            .map_err(|e| e.to_string())
    }
}

// Query the system index with a constant script. The tag is a data value.
fn indexed(name: Option<&str>) -> Result<Vec<String>, String> {
    let exe = crate::system_process::system_directory()
        .ok_or("Windows 系统目录不可用")?
        .join("WindowsPowerShell/v1.0/powershell.exe");
    let mut cmd = std::process::Command::new(exe);
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        include_str!("windows_tag_index.ps1"),
    ])
    .env("FILEPACE_TAG_SEARCH", name.unwrap_or(""));
    let out = crate::system_process::run(cmd, || false, Some(std::time::Duration::from_secs(20)))
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
}
pub fn names() -> Tags {
    indexed(None)
        .unwrap_or_default()
        .into_iter()
        .map(|s| (s, 0))
        .collect()
}
pub fn find(name: &str) -> Result<Vec<PathBuf>, String> {
    Ok(indexed(Some(name))?
        .into_iter()
        .map(PathBuf::from)
        .collect())
}

fn eject(path: &str, invoke: bool) -> Result<bool, String> {
    let _com = Apartment::enter()?;
    unsafe {
        let drive: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(path), None).map_err(|e| e.to_string())?;
        let context: IContextMenu = drive
            .BindToHandler(None, &BHID_SFUIObject)
            .map_err(|e| e.to_string())?;
        let menu = CreatePopupMenu().map_err(|e| e.to_string())?;
        let result = context.QueryContextMenu(menu, 0, 1, 0x7fff, CMF_NORMAL);
        let mut found = None;
        if result.is_ok() {
            for offset in 0..(result.0 as usize & 0xffff) {
                let mut buf = [0u8; 128];
                if context
                    .GetCommandString(
                        offset,
                        GCS_VERBA,
                        None,
                        PSTR(buf.as_mut_ptr()),
                        buf.len() as u32,
                    )
                    .is_ok()
                    && buf
                        .split(|&v| v == 0)
                        .next()
                        .is_some_and(|s| s.eq_ignore_ascii_case(b"eject"))
                {
                    found = Some(offset);
                    break;
                }
            }
        }
        let operation = if let Some(id) = found.filter(|_| invoke) {
            context.InvokeCommand(&CMINVOKECOMMANDINFO {
                cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                lpVerb: PCSTR(id as *const u8),
                nShow: 1,
                ..Default::default()
            })
        } else {
            Ok(())
        };
        let _ = DestroyMenu(menu);
        operation.map_err(|e| e.to_string())?;
        Ok(found.is_some())
    }
}
pub fn can_eject(path: &str) -> bool {
    eject(path, false).unwrap_or(false)
}
pub fn act(path: &str, action: &str) -> Result<(), String> {
    if action == "disconnect" {
        let name: Vec<u16> = path
            .trim_end_matches('\\')
            .encode_utf16()
            .chain([0])
            .collect();
        let code = unsafe {
            windows_sys::Win32::NetworkManagement::WNet::WNetCancelConnection2W(name.as_ptr(), 0, 0)
        };
        if code != 0 {
            return Err(std::io::Error::from_raw_os_error(code as i32).to_string());
        }
    } else if !eject(path, true)? {
        return Err("当前驱动器不支持弹出".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folder_local_identity_follows_an_external_rename() {
        let root = tempfile::tempdir().unwrap();
        let before = root.path().join("first");
        let after = root.path().join("renamed");
        std::fs::create_dir(&before).unwrap();
        assert!(read(&before, true).unwrap().local);
        let id = identity(&before, &before.metadata().unwrap()).unwrap();
        std::fs::rename(&before, &after).unwrap();
        assert_eq!(identity(&after, &after.metadata().unwrap()).unwrap(), id);
        assert_eq!(
            dunce::canonicalize(moved_path(&before, &id).unwrap()).unwrap(),
            dunce::canonicalize(after).unwrap()
        );
    }
    #[test]
    fn jpeg_keywords_round_trip_through_the_shell_property_store() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("sample.jpg");
        let pixels = image::RgbImage::from_pixel(8, 8, image::Rgb([24, 100, 162]));
        pixels.save(&path).unwrap();
        let before = image::open(&path).unwrap().to_rgb8();
        assert!(!read(&path, true).unwrap().local);
        write(
            &path,
            &Tags::from([("Review".into(), 0), ("项目".into(), 0)]),
        )
        .unwrap();
        assert_eq!(read(&path, false).unwrap().tags.len(), 2);
        write(&path, &Tags::new()).unwrap();
        assert!(read(&path, false).unwrap().tags.is_empty());
        assert_eq!(image::open(path).unwrap().to_rgb8(), before);
    }
}
