//! The Shell property handler is the only writer of System.Keywords. Folders
//! and formats without a writable handler use Filepace's local catalog.
use super::{Result, Tags};
use std::{
    fs::{File, Metadata, OpenOptions},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
};
use windows::{
    Win32::{
        Foundation::{
            E_ACCESSDENIED, RPC_E_CHANGED_MODE, S_OK, STG_E_ACCESSDENIED, STG_E_INVALIDFUNCTION,
            STG_E_SHAREVIOLATION,
        },
        Storage::EnhancedStorage::PKEY_Keywords,
        System::{
            Com::{
                COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
                StructuredStorage::{
                    InitPropVariantFromStringVector, PropVariantClear,
                    PropVariantToStringVectorAlloc,
                },
            },
            Variant::VT_EMPTY,
        },
        UI::Shell::PropertiesSystem::{
            GPS_DEFAULT, GPS_HANDLERPROPERTIESONLY, GPS_READWRITE, IPropertyStore,
            IPropertyStoreCapabilities, SHGetPropertyStoreFromParsingName,
        },
    },
    core::{HSTRING, Interface, PCWSTR},
};
use windows_sys::Win32::Storage::FileSystem::*;

struct Apartment;
impl Apartment {
    fn enter() -> Result<Option<Self>> {
        let status = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if status == RPC_E_CHANGED_MODE {
            // The caller already owns a different COM apartment.
            return Ok(None);
        }
        status.ok().map_err(|e| e.to_string())?;
        Ok(Some(Self))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub(super) struct Source {
    pub id: String,
    pub tags: Tags,
    // Drop order matters. Release the handler before uninitializing COM.
    writer: Option<IPropertyStore>,
    _apartment: Option<Apartment>,
    file: File,
    volume: u32,
}

fn keywords(props: &IPropertyStore) -> Result<Tags> {
    unsafe {
        let mut value = props.GetValue(&PKEY_Keywords).map_err(|e| e.to_string())?;
        let mut strings = std::ptr::null_mut();
        let mut count = 0;
        if value.Anonymous.Anonymous.vt == VT_EMPTY {
            let _ = PropVariantClear(&mut value);
            return Ok(Tags::new());
        }
        let result = PropVariantToStringVectorAlloc(&value, &mut strings, &mut count);
        let _ = PropVariantClear(&mut value);
        result.map_err(|e| format!("无法读取 Windows 关键字。{e}"))?;
        if strings.is_null() {
            return Ok(Tags::new());
        }
        let mut tags = Tags::new();
        let mut invalid = false;
        for item in std::slice::from_raw_parts(strings, count as usize) {
            match item.to_string() {
                Ok(name) => {
                    tags.insert(name, 0);
                }
                Err(_) => invalid = true,
            }
            CoTaskMemFree(Some(item.0.cast()));
        }
        CoTaskMemFree(Some(strings.cast()));
        if invalid {
            return Err("Windows 关键字编码无效，已保留原数据".into());
        }
        Ok(tags)
    }
}

impl Source {
    pub fn open(path: &Path, expected: &Metadata) -> Result<Self> {
        Self::load(path, expected, true)
    }

    pub fn inspect(path: &Path, expected: &Metadata) -> Result<Self> {
        Self::load(path, expected, false)
    }

    fn load(path: &Path, expected: &Metadata, editing: bool) -> Result<Self> {
        // Attribute-only handles cannot guarantee that the Shell commits
        // in place. Reopen the path after a successful native edit.
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || expected.creation_time() != meta.creation_time()
        {
            return Err("不支持链接或已更换的文件".into());
        }
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        let identified = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) }
            != 0
            && (info.nFileIndexHigh != 0 || info.nFileIndexLow != 0);
        let id = if identified {
            format!(
                "{}:{}:{}:{}",
                info.dwVolumeSerialNumber,
                info.nFileIndexHigh,
                info.nFileIndexLow,
                meta.creation_time()
            )
        } else {
            format!(
                "{}:{}",
                path.to_string_lossy().to_lowercase(),
                meta.creation_time()
            )
        };
        let mut source = Self {
            id,
            tags: Tags::new(),
            writer: None,
            _apartment: None,
            file,
            volume: info.dwVolumeSerialNumber,
        };
        if !meta.is_file() {
            return Ok(source);
        }
        source._apartment = Apartment::enter()?;
        let name = HSTRING::from(path.as_os_str());
        unsafe {
            let reader: windows::core::Result<IPropertyStore> =
                SHGetPropertyStoreFromParsingName(&name, None, GPS_DEFAULT);
            let Ok(reader) = reader else {
                return Ok(source);
            };
            source.tags = keywords(&reader)?;
            drop(reader);
            // A replacement would split a hard link. Keep those edits local.
            if editing && identified && info.nNumberOfLinks == 1 && !meta.permissions().readonly() {
                let writer: windows::core::Result<IPropertyStore> =
                    SHGetPropertyStoreFromParsingName(
                        &name,
                        None,
                        GPS_READWRITE | GPS_HANDLERPROPERTIESONLY,
                    );
                source.writer = writer.ok().filter(|store| {
                    store
                        .cast::<IPropertyStoreCapabilities>()
                        .is_ok_and(|cap| cap.IsPropertyWritable(&PKEY_Keywords) == S_OK)
                });
            }
        }
        Ok(source)
    }

    pub fn writable(&self) -> bool {
        self.writer.is_some()
    }

    pub fn write(&mut self, path: &Path, tags: &Tags) -> Result<bool> {
        let Some(writer) = self.writer.take() else {
            return Ok(false);
        };
        let expected = self.file.metadata().map_err(|e| e.to_string())?;
        let names: Vec<_> = tags.keys().map(HSTRING::from).collect();
        let ptrs: Vec<_> = names.iter().map(|s| PCWSTR(s.as_ptr())).collect();
        unsafe {
            let mut value =
                InitPropVariantFromStringVector(Some(&ptrs)).map_err(|e| e.to_string())?;
            let result = writer.SetValue(&PKEY_Keywords, &value);
            let _ = PropVariantClear(&mut value);
            if result.is_err() {
                return Ok(false);
            }
            if let Err(error) = writer.Commit() {
                if matches!(
                    error.code(),
                    E_ACCESSDENIED
                        | STG_E_ACCESSDENIED
                        | STG_E_SHAREVIOLATION
                        | STG_E_INVALIDFUNCTION
                ) {
                    return Ok(false);
                }
                return Err(format!("无法提交 Windows 关键字。{error}"));
            }
        }
        drop(writer);
        // Validate against the original creation time and the actual Shell
        // keywords, never the pathname alone. A successful commit can retain
        // creation time while changing the NTFS file index.
        let saved = Self::inspect(path, &expected)?;
        if saved.volume != self.volume
            || !saved.file.metadata().map_err(|e| e.to_string())?.is_file()
            || !saved.tags.keys().eq(tags.keys())
        {
            return Err("Windows 关键字写入后校验失败，未更新标签记录".into());
        }
        self.id = saved.id;
        Ok(true)
    }
}
