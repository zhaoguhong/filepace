//! Apple's legacy Shared File List API is still available through CoreServices.
//! Use individual list operations, never edit Finder's private database.
use super::{Location, VolumeSpace, eject};
use crate::profile::Favorite;
use objc2_core_foundation::{
    CFArray, CFBoolean, CFRetained, CFString, CFType, CFURL, kCFBooleanFalse, kCFBooleanTrue,
};
use objc2_foundation::{NSFileManager, NSString, NSVolumeEnumerationOptions};
use std::{
    ffi::c_void,
    path::Path,
    ptr::{NonNull, null, null_mut},
};

type Ptr = *const c_void;
#[link(name = "SystemConfiguration", kind = "framework")]
unsafe extern "C" {
    fn SCDynamicStoreCopyComputerName(store: Ptr, encoding: *mut u32) -> *mut CFString;
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    static kLSSharedFileListFavoriteItems: *const CFString;
    static kLSSharedFileListVolumesComputerVisible: *const CFString;
    static kLSSharedFileListVolumesNetworkVisible: *const CFString;
    fn LSSharedFileListCopyProperty(list: &CFType, key: *const CFString) -> *mut CFType;
    static kLSSharedFileListFavoriteVolumes: *const CFString;
    static kLSSharedFileListItemHidden: *const CFString;
    static kLSSharedFileListItemLast: *const CFType;
    fn LSSharedFileListCreate(allocator: Ptr, kind: *const CFString, options: Ptr) -> *mut CFType;
    fn LSSharedFileListCopySnapshot(list: &CFType, seed: *mut u32) -> *mut CFArray<CFType>;
    fn LSSharedFileListItemCopyResolvedURL(
        item: &CFType,
        flags: u32,
        error: *mut Ptr,
    ) -> *mut CFURL;
    fn LSSharedFileListItemCopyDisplayName(item: &CFType) -> *mut CFString;
    fn LSSharedFileListItemCopyProperty(item: &CFType, key: *const CFString) -> *mut CFType;
    fn LSSharedFileListItemSetProperty(
        item: &CFType,
        key: *const CFString,
        value: &CFBoolean,
    ) -> i32;
    fn LSSharedFileListItemRemove(list: &CFType, item: &CFType) -> i32;
    fn LSSharedFileListInsertItemURL(
        list: &CFType,
        after: *const CFType,
        name: Ptr,
        icon: Ptr,
        url: &CFURL,
        set: Ptr,
        clear: Ptr,
    ) -> *mut CFType;
}

struct Entry {
    item: CFRetained<CFType>,
    folder: Favorite,
    hidden: bool,
}

struct List {
    list: CFRetained<CFType>,
    entries: Vec<Entry>,
    incomplete: bool,
    computer: Option<bool>,
    network: Option<bool>,
}

impl List {
    fn open(volumes: bool) -> Result<Self, String> {
        // SAFETY: Create/Copy return owned CF references. The snapshot retains
        // its items, and CFArray::iter retains each item past the snapshot.
        unsafe {
            let list = NonNull::new(LSSharedFileListCreate(
                null(),
                if volumes {
                    kLSSharedFileListFavoriteVolumes
                } else {
                    kLSSharedFileListFavoriteItems
                },
                null(),
            ))
            .ok_or("无法打开访达个人收藏")?;
            let list = CFRetained::from_raw(list);
            let snapshot = NonNull::new(LSSharedFileListCopySnapshot(&list, null_mut()))
                .ok_or("无法读取访达个人收藏")?;
            let snapshot = CFRetained::from_raw(snapshot);
            let mut entries = Vec::new();
            let mut incomplete = false;
            let mut computer = None;
            let mut network = None;
            if volumes {
                let flag = |key| {
                    NonNull::new(LSSharedFileListCopyProperty(&list, key))
                        .map(|value| CFRetained::from_raw(value))
                        .and_then(|v| v.downcast_ref::<CFBoolean>().map(CFBoolean::value))
                };
                computer = flag(kLSSharedFileListVolumesComputerVisible);
                network = flag(kLSSharedFileListVolumesNetworkVisible);
            }
            for item in snapshot.iter() {
                let hidden = NonNull::new(LSSharedFileListItemCopyProperty(
                    &item,
                    kLSSharedFileListItemHidden,
                ))
                .map(|p| CFRetained::from_raw(p))
                .is_some_and(|v| v.downcast_ref::<CFBoolean>().is_some_and(CFBoolean::value));
                // Do not show dialogs or reconnect an offline share.
                let Some(raw) = NonNull::new(LSSharedFileListItemCopyResolvedURL(
                    &item,
                    1 | 2,
                    null_mut(),
                )) else {
                    incomplete |= !hidden;
                    continue;
                };
                let url = CFRetained::from_raw(raw);
                if volumes
                    && url
                        .scheme()
                        .is_some_and(|s| s.to_string() == "com-apple-sfl")
                {
                    match url
                        .string()
                        .to_string()
                        .to_ascii_lowercase()
                        .trim_end_matches('/')
                    {
                        "com-apple-sfl://com.apple.lssharedfilelist.iscomputer" => {
                            computer.get_or_insert(!hidden);
                        }
                        "com-apple-sfl://com.apple.lssharedfilelist.isnetwork" => {
                            network.get_or_insert(!hidden);
                        }
                        _ => {}
                    }
                    continue;
                }
                if !url.has_directory_path() || url.scheme().is_none_or(|s| s.to_string() != "file")
                {
                    continue;
                }
                let Some(path) = url
                    .to_file_path()
                    .filter(|p| p.is_absolute() && p.to_str().is_some())
                else {
                    incomplete |= !hidden;
                    continue;
                };
                let name = NonNull::new(LSSharedFileListItemCopyDisplayName(&item))
                    .map(|p| CFRetained::from_raw(p).to_string())
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| {
                        if volumes {
                            NSFileManager::defaultManager()
                                .displayNameAtPath(&NSString::from_str(&path.to_string_lossy()))
                                .to_string()
                        } else {
                            crate::tools::name(&path)
                        }
                    });
                entries.push(Entry {
                    item,
                    folder: Favorite { name, path },
                    hidden,
                });
            }
            Ok(Self {
                list,
                entries,
                incomplete,
                computer,
                network,
            })
        }
    }
}

pub(super) fn read() -> Result<(Vec<Favorite>, bool), String> {
    let state = List::open(false)?;
    Ok((
        state
            .entries
            .into_iter()
            .filter(|e| !e.hidden)
            .map(|e| e.folder)
            .collect(),
        state.incomplete,
    ))
}

fn computer_name() -> String {
    // SAFETY: the default store and no encoding out-parameter are supported.
    // Copy returns an owned CFString. Hostname and display name can differ.
    unsafe {
        NonNull::new(SCDynamicStoreCopyComputerName(null(), null_mut()))
            .map(|p| CFRetained::from_raw(p).to_string())
    }
    .filter(|s| !s.trim().is_empty())
    .unwrap_or_else(|| "这台 Mac".to_owned())
}

// Only probe local volumes. A disconnected network share must not hold
// up the shared queue for bookmarks and eject requests.
fn volume_space(path: &Path) -> Option<VolumeSpace> {
    use objc2_foundation::{NSArray, NSNumber, NSURL, NSURLVolumeIsLocalKey};
    if path != Path::new("/") {
        let url = NSURL::from_directory_path(path)?;
        // SAFETY: Foundation exports this immutable key on supported macOS versions.
        let local = unsafe { NSURLVolumeIsLocalKey };
        let values = url
            .resourceValuesForKeys_error(&NSArray::from_slice(&[local]))
            .ok()?;
        if !values
            .objectForKey(local)?
            .downcast_ref::<NSNumber>()?
            .boolValue()
        {
            return None;
        }
    }
    let stats = fs2::statvfs(path).ok()?;
    VolumeSpace::new(stats.total_space(), stats.available_space())
}

// Probe only the known folder aliases, on the location worker. Finder can
// expose Documents and Desktop as symlinks back to the user's home folder.
fn cloud_location(folder: Favorite) -> Location {
    let root = folder.path.as_path();
    if !root.ends_with(crate::cloud::ICLOUD) {
        return Location::Cloud(folder);
    }
    let child = |name: &str| {
        let path = root.join(name);
        if !path.is_dir() {
            return None;
        }
        Some(
            path.read_link()
                .ok()
                .filter(|p| p.is_absolute())
                .unwrap_or(path),
        )
    };
    Location::ICloud {
        documents: child("Documents"),
        desktop: child("Desktop"),
        root: folder.path,
    }
}

#[cfg(test)]
#[test]
fn icloud_aliases_are_resolved_only_when_available() {
    use std::os::unix::fs::symlink;
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join(crate::cloud::ICLOUD);
    let docs = home.path().join("Documents");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir(&docs).unwrap();
    symlink(&docs, root.join("Documents")).unwrap();
    let folder = |path| Favorite {
        name: "iCloud 云盘".into(),
        path,
    };
    assert_eq!(
        cloud_location(folder(root.clone())),
        Location::ICloud {
            root,
            documents: Some(docs),
            desktop: None,
        }
    );
    assert!(matches!(
        cloud_location(folder(home.path().join("CloudStorage/Other"))),
        Location::Cloud(_)
    ));
}

/// Include the startup disk even when Finder omits it from the sidebar.
/// Keep the Finder order for other disks and ignore APFS helper volumes.
pub(super) fn locations() -> Result<Vec<Location>, String> {
    let state = List::open(true).map_err(|_| "暂时无法读取访达位置")?;
    let visible = NSFileManager::defaultManager()
        .mountedVolumeURLsIncludingResourceValuesForKeys_options(
            None,
            NSVolumeEnumerationOptions::SkipHiddenVolumes,
        )
        .ok_or("无法读取已挂载的磁盘")?;
    let mounted = visible
        .iter()
        .filter_map(|url| url.to_file_path())
        .collect::<std::collections::HashSet<_>>();
    let folders = state
        .entries
        .into_iter()
        .filter(|e| !e.hidden)
        .map(|e| e.folder);
    let mut locations = Vec::new();
    if state.computer.unwrap_or(true) {
        locations.push(Location::Computer(computer_name()))
    }
    locations.extend(crate::cloud::locations().into_iter().map(cloud_location));
    let mut disks = visible_volumes(folders, &mounted);
    if !disks.iter().any(|f| f.path == Path::new("/")) {
        let name = NSFileManager::defaultManager()
            .displayNameAtPath(&NSString::from_str("/"))
            .to_string();
        disks.insert(
            0,
            Favorite {
                name,
                path: "/".into(),
            },
        );
    }
    for folder in disks {
        let space = volume_space(&folder.path);
        let target = eject::Target::probe(&folder.path);
        locations.push(Location::Volume {
            folder,
            space,
            target,
        });
    }
    // Finder uses a separate network browser, not the remote-disc placeholder.
    if state.network.unwrap_or(true) {
        locations.push(Location::Network)
    }
    Ok(locations)
}

fn visible_volumes(
    folders: impl Iterator<Item = Favorite>,
    mounted: &std::collections::HashSet<std::path::PathBuf>,
) -> Vec<Favorite> {
    let mut seen = std::collections::HashSet::new();
    folders
        .filter(|f| mounted.contains(&f.path) && seen.insert(f.path.clone()))
        .collect()
}

#[cfg(test)]
#[test]
fn startup_disk_reports_a_bounded_capacity() {
    let space = volume_space(Path::new("/")).expect("startup disk");
    assert!((0.0..=1.0).contains(&space.used_fraction()));
}

#[cfg(test)]
#[test]
fn finder_order_and_labels_survive_duplicate_names_without_extra_mounts() {
    let folder = |path: &str| Favorite {
        path: path.into(),
        name: "工作盘".into(),
    };
    let a = folder("/Volumes/Work");
    let b = folder("/Volumes/Work 1");
    let mounted = [
        a.path.clone(),
        b.path.clone(),
        "/".into(),
        "/Volumes/Other".into(),
    ]
    .into();
    let items = [b.clone(), a.clone(), a.clone(), folder("/Volumes/gone")];
    assert_eq!(visible_volumes(items.into_iter(), &mounted), [b, a]);
}

fn builtin(path: &Path) -> bool {
    path == Path::new("/Applications")
        || [
            dirs::home_dir(),
            dirs::desktop_dir(),
            dirs::document_dir(),
            dirs::download_dir(),
            dirs::audio_dir(),
            dirs::picture_dir(),
            dirs::video_dir(),
        ]
        .into_iter()
        .flatten()
        .any(|p| p == path)
}

pub(super) fn set(path: &Path, pinned: bool) -> Result<(), String> {
    if !path.is_absolute() || path.to_str().is_none() {
        return Err("访达收藏需要有效的文件夹路径".into());
    }
    let state = List::open(false)?;
    let mut matches = state.entries.iter().filter(|e| e.folder.path == path);
    let entry = matches.next();
    if matches.next().is_some() {
        return Err("访达中存在重复收藏，请先在访达中整理".into());
    }
    if entry.is_some_and(|e| !e.hidden) == pinned {
        return Ok(());
    }
    if let Some(entry) = entry {
        // SAFETY: the list and item are live retained CF objects from the same
        // snapshot. Restore hidden entries in place to preserve Finder order.
        let status = unsafe {
            if pinned || builtin(path) {
                let flag = if pinned {
                    kCFBooleanFalse
                } else {
                    kCFBooleanTrue
                }
                .ok_or("无法更新访达的显示设置")?;
                LSSharedFileListItemSetProperty(&entry.item, kLSSharedFileListItemHidden, flag)
            } else {
                LSSharedFileListItemRemove(&state.list, &entry.item)
            }
        };
        if status != 0 {
            return Err(format!("访达未能更改收藏（{status}）"));
        }
    } else {
        if !path.is_dir() {
            return Err("文件夹暂时不可用，未加入访达收藏".into());
        }
        let url = CFURL::from_directory_path(path).ok_or("访达无法识别文件夹路径")?;
        // SAFETY: the URL and list outlive insertion. Optional arguments are
        // null so Finder supplies its own localized name and icon.
        unsafe {
            let raw = LSSharedFileListInsertItemURL(
                &state.list,
                kLSSharedFileListItemLast,
                null(),
                null(),
                &url,
                null(),
                null(),
            );
            let _item = CFRetained::from_raw(NonNull::new(raw).ok_or("无法添加到访达个人收藏")?);
        }
    }
    Ok(())
}
