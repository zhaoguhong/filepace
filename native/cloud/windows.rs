//! Read registered sync roots and local account paths. No recursive probing,
//! enumeration of a provider's files or launch of its client is needed.
use super::*;
use ::windows::{
    Storage::Provider::StorageProviderSyncRootManager,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

pub(crate) fn local_drive(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    use windows_sys::Win32::{
        Storage::FileSystem::GetDriveTypeW,
        System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK},
    };
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is a terminated drive path. Avoid probing mapped or
    // removable drives while enumerating background account information.
    matches!(
        unsafe { GetDriveTypeW(root.as_ptr()) },
        DRIVE_FIXED | DRIVE_RAMDISK
    )
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances the successful initialization on this worker.
        unsafe { RoUninitialize() };
    }
}

fn registered(entries: &mut Vec<Favorite>) {
    // SAFETY: no futures or thread changes before Apartment::drop.
    if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
        return;
    }
    let _apartment = Apartment;
    let Ok(roots) = StorageProviderSyncRootManager::GetCurrentSyncRoots() else {
        return;
    };
    for i in 0..roots.Size().unwrap_or_default().min(128) {
        let Ok(info) = roots.GetAt(i) else { continue };
        let Ok(folder) = info.Path().and_then(|folder| folder.Path()) else {
            continue;
        };
        let path = PathBuf::from(folder.to_os_string());
        // Provider IDs often include account identifiers and SIDs. Show
        // only the provider name or the actual folder's display name.
        let id = info.Id().unwrap_or_default().to_string_lossy();
        let name = provider(&id)
            .map(str::to_string)
            .unwrap_or_else(|| crate::tools::name(&path));
        entries.push(Favorite { name, path });
    }
}

fn accounts(entries: &mut Vec<Favorite>) {
    if let Ok(accounts) =
        windows_registry::CURRENT_USER.open(r"Software\Microsoft\OneDrive\Accounts")
        && let Ok(keys) = accounts.keys()
    {
        for account in keys.take(64) {
            let Ok(key) = accounts.open(&account) else {
                continue;
            };
            let Ok(path) = key.get_string("UserFolder") else {
                continue;
            };
            let name = if account.eq_ignore_ascii_case("Personal") {
                "OneDrive 个人".into()
            } else if let Ok(org) = key.get_string("DisplayName")
                && !org.trim().is_empty()
            {
                format!("OneDrive · {org}")
            } else {
                "OneDrive 工作".into()
            };
            entries.push(Favorite {
                name,
                path: path.into(),
            });
        }
    }
    for base in [dirs::data_local_dir(), dirs::config_dir()]
        .into_iter()
        .flatten()
    {
        let file = base.join("Dropbox").join("info.json");
        if !local_drive(&file)
            || !file.symlink_metadata().is_ok_and(|meta| {
                meta.is_file()
                    && meta.len() <= 128 * 1024
                    && !filepace_engine::is_placeholder(&meta)
            })
        {
            continue;
        }
        if let Ok(data) = fs::read(file) {
            entries.extend(dropbox(&data));
        }
    }
}

pub(super) fn discover() -> Vec<Favorite> {
    let mut entries = Vec::new();
    accounts(&mut entries);
    for (name, path) in [
        (
            "OneDrive 个人",
            std::env::var_os("OneDriveConsumer").map(PathBuf::from),
        ),
        (
            "OneDrive 工作",
            std::env::var_os("OneDriveCommercial").map(PathBuf::from),
        ),
        ("OneDrive", std::env::var_os("OneDrive").map(PathBuf::from)),
        ("OneDrive", super::onedrive()),
        (
            "iCloud 云盘",
            dirs::home_dir().map(|home| home.join("iCloudDrive")),
        ),
    ] {
        if let Some(path) = path {
            entries.push(Favorite {
                name: name.into(),
                path,
            });
        }
    }
    registered(&mut entries);
    available(entries)
}
