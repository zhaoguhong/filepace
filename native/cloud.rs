//! Metadata only. Both sidebar discovery and per-item checks run on workers.
//! Never create a cloud directory, request a download or open a document here.
#[cfg(windows)]
mod windows;
use crate::profile::Favorite;
use std::{
    fs,
    path::{Path, PathBuf},
};
#[cfg(windows)]
pub(crate) use windows::local_drive;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    OnlineOnly,
    Downloading,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::OnlineOnly => "仅在线",
            Self::Downloading => "下载中",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::OnlineOnly => "cloud",
            Self::Downloading => "cloud-download",
        }
    }
}

fn status(online: bool, downloading: bool) -> Option<State> {
    match (online, downloading) {
        (_, true) => Some(State::Downloading),
        (true, false) => Some(State::OnlineOnly),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
pub(crate) const ICLOUD: &str = "Library/Mobile Documents/com~apple~CloudDocs";

#[cfg(target_os = "macos")]
fn apple_status(path: &Path, directory: bool) -> Option<State> {
    use objc2_foundation::{
        NSArray, NSNumber, NSString, NSURL, NSURLUbiquitousItemDownloadingStatusKey,
        NSURLUbiquitousItemDownloadingStatusNotDownloaded, NSURLUbiquitousItemIsDownloadingKey,
    };
    objc2::rc::autoreleasepool(|_| {
        let url = if directory {
            NSURL::from_directory_path(path)?
        } else {
            NSURL::from_file_path(path)?
        };
        // SAFETY: these immutable Foundation keys and values predate the oldest
        // supported macOS. Ignore properties absent from a non-iCloud provider.
        let (state, active, offline) = unsafe {
            (
                NSURLUbiquitousItemDownloadingStatusKey,
                NSURLUbiquitousItemIsDownloadingKey,
                NSURLUbiquitousItemDownloadingStatusNotDownloaded,
            )
        };
        let values = url
            .resourceValuesForKeys_error(&NSArray::from_slice(&[state, active]))
            .ok()?;
        let downloading = values.objectForKey(active).is_some_and(|v| {
            v.downcast_ref::<NSNumber>()
                .is_some_and(NSNumber::boolValue)
        });
        let missing = values
            .objectForKey(state)
            .is_some_and(|v| v.downcast_ref::<NSString>() == Some(offline));
        status(missing, downloading)
    })
}

pub fn state(path: &Path, meta: &fs::Metadata) -> Option<State> {
    if meta.is_symlink() {
        return None;
    }
    let placeholder = filepace_engine::is_placeholder(meta);
    #[cfg(target_os = "macos")]
    {
        static ROOT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
        let in_drive = ROOT
            .get_or_init(|| dirs::home_dir().map(|home| home.join(ICLOUD)))
            .as_ref()
            .is_some_and(|root| path.starts_with(root));
        if placeholder || in_drive {
            let legacy = in_drive
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| name.starts_with('.') && name.ends_with(".icloud"));
            return apple_status(path, meta.is_dir())
                .or_else(|| status(placeholder || legacy, false));
        }
        None
    }
    #[cfg(windows)]
    {
        let _ = path;
        // Windows offline/recall attributes do not imply an active download.
        status(placeholder, false)
    }
}

fn available(candidates: impl IntoIterator<Item = Favorite>) -> Vec<Favorite> {
    let mut seen = std::collections::HashSet::new();
    candidates
        .into_iter()
        .filter(|f| {
            if !f.path.is_absolute() || f.name.trim().is_empty() {
                return false;
            }
            #[cfg(windows)]
            if !local_drive(&f.path) {
                return false; // never wake a mapped UNC share from an environment variable
            }
            seen.insert(crate::profile::bookmark_key(&f.path).into_owned()) && f.path.is_dir()
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn apple_locations(home: &Path) -> Vec<Favorite> {
    let icloud = Favorite {
        name: "iCloud 云盘".into(),
        path: home.join(ICLOUD),
    };
    let mut providers: Vec<_> = home
        .join("Library/CloudStorage")
        .read_dir()
        .into_iter()
        .flatten()
        .take(128)
        .flatten()
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_dir() {
                return None;
            }
            let name = entry.file_name().into_string().ok()?;
            if name.starts_with('.') {
                return None;
            }
            Some(Favorite {
                name,
                path: entry.path(),
            })
        })
        .collect();
    providers.sort_by(|a, b| a.name.cmp(&b.name));
    available(std::iter::once(icloud).chain(providers))
}

#[cfg(windows)]
fn onedrive() -> Option<PathBuf> {
    use ::windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_OneDrive, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath},
    };
    use std::os::windows::ffi::OsStringExt;
    // SAFETY: a successful Shell call returns a terminated, task-allocated
    // string. Copy it and release it exactly once. Never request KF_FLAG_CREATE.
    unsafe {
        let value = SHGetKnownFolderPath(&FOLDERID_OneDrive, KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = std::ffi::OsString::from_wide(value.as_wide());
        CoTaskMemFree(Some(value.0.cast()));
        Some(path.into())
    }
}

pub fn locations() -> Vec<Favorite> {
    #[cfg(target_os = "macos")]
    {
        dirs::home_dir()
            .as_deref()
            .map(apple_locations)
            .unwrap_or_default()
    }
    #[cfg(windows)]
    {
        windows::discover()
    }
}

#[cfg(any(windows, test))]
pub(crate) fn provider(id: &str) -> Option<&'static str> {
    let normalized = id
        .split('|')
        .next()?
        .to_lowercase()
        .replace([' ', '-', '_'], "");
    [
        ("onedrive", "OneDrive"),
        ("icloud", "iCloud 云盘"),
        ("googledrive", "Google Drive"),
        ("drivefs", "Google Drive"),
        ("dropbox", "Dropbox"),
        ("baidunetdisk", "百度网盘"),
        ("baidusyncdisk", "百度网盘"),
        ("baiduyun", "百度网盘"),
        ("百度网盘", "百度网盘"),
        ("aliyundrive", "阿里云盘"),
        ("alidrive", "阿里云盘"),
        ("alipan", "阿里云盘"),
        ("阿里云盘", "阿里云盘"),
    ]
    .into_iter()
    .find_map(|(key, label)| normalized.starts_with(key).then_some(label))
}

#[cfg(any(windows, test))]
fn dropbox(bytes: &[u8]) -> Vec<Favorite> {
    let Ok(data) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return Vec::new();
    };
    [("personal", "Dropbox 个人"), ("business", "Dropbox 工作")]
        .into_iter()
        .filter_map(|(account, name)| {
            let path = data.get(account)?.get("path")?.as_str()?;
            Some(Favorite {
                name: name.into(),
                path: path.into(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_names_do_not_expose_account_ids_and_paths_come_from_the_provider() {
        assert_eq!(provider("OneDrive|S-1|private-account"), Some("OneDrive"));
        assert_eq!(provider("BaiduSyncDisk|id"), Some("百度网盘"));
        assert_eq!(provider("AliyunDrive"), Some("阿里云盘"));
        assert_eq!(provider("Google Drive"), Some("Google Drive"));
        assert_eq!(provider("Archive|Dropbox"), None);
        let rows = dropbox(br#"{"business":{"path":"C:\\Work"},"personal":{"path":"D:\\Docs"}}"#);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].path, Path::new(r"C:\Work"));
        assert!(dropbox(b"{}").is_empty());
    }

    #[test]
    fn status_prioritizes_an_active_download_and_ignores_local_files() {
        assert_eq!(status(true, true), Some(State::Downloading));
        assert_eq!(status(false, true).unwrap().label(), "下载中");
        assert_eq!(status(true, false).unwrap().icon(), "cloud");
        assert_eq!(status(false, false), None);
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join(".local.icloud");
        fs::write(&file, b"x").unwrap();
        assert_eq!(state(&file, &file.symlink_metadata().unwrap()), None);
        #[cfg(target_os = "macos")]
        assert_eq!(apple_status(&file, false), None);
    }

    #[test]
    fn locations_include_only_unique_accessible_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().to_owned();
        let row = |path| Favorite {
            name: "OneDrive".into(),
            path,
        };
        let file = path.join("ordinary");
        fs::write(&file, b"sample").unwrap();
        let found = available([
            row(path.clone()),
            row(path.clone()),
            row("relative".into()),
            row(file),
            row(path.join("missing")),
        ]);
        assert_eq!(found, vec![row(path)]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn apple_roots_are_discovered_without_creating_or_traversing_them() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        assert!(apple_locations(home).is_empty());
        assert!(!home.join("Library").exists());
        let root = home.join(ICLOUD);
        fs::create_dir_all(&root).unwrap();
        for dir in ["Dropbox", ".hidden"] {
            fs::create_dir_all(home.join("Library/CloudStorage").join(dir)).unwrap();
        }
        let rows = apple_locations(home);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "iCloud 云盘");
        assert_eq!(rows[0].path, root);
        assert_eq!(rows[1].name, "Dropbox");
        assert_eq!(root.read_dir().unwrap().count(), 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "checks the local iCloud Drive root without enumerating files"]
    fn system_icloud_root() {
        let root = dirs::home_dir().unwrap().join(ICLOUD);
        let info = root.symlink_metadata().unwrap();
        assert!(info.is_dir());
        assert!(locations().iter().any(|f| f.path == root));
        let _ = state(&root, &info);
    }
}
