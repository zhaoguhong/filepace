//! Only a mounted, ejectable volume can produce a target. A display name or
//! mount path alone cannot distinguish duplicate images or a replacement disk.
use objc2::rc::{Retained, autoreleasepool};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{
    NSArray, NSData, NSNumber, NSString, NSURL, NSURLIsVolumeKey, NSURLVolumeIdentifierKey,
    NSURLVolumeIsEjectableKey, NSURLVolumeIsInternalKey, NSURLVolumeIsRootFileSystemKey,
    NSURLVolumeUUIDStringKey,
};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    path: PathBuf,
    device: u64,
    volume_id: Option<Vec<u8>>,
    uuid: Option<String>,
}

impl Target {
    #[cfg(feature = "ui-smoke")]
    pub(crate) fn fixture(path: PathBuf) -> Self {
        Self {
            path,
            device: 0,
            volume_id: None,
            uuid: None,
        }
    }

    pub(crate) fn probe(path: &Path) -> Option<Self> {
        autoreleasepool(|_| Self::mounted(path).map(|(target, _)| target))
    }

    fn mounted(path: &Path) -> Option<(Self, Retained<NSURL>)> {
        if !path.is_absolute() || path.file_name().is_none() {
            return None;
        }
        let meta = fs::symlink_metadata(path).ok()?;
        if !meta.is_dir() || meta.dev() == fs::metadata("/").ok()?.dev() {
            return None;
        }
        // Use a fresh URL on each probe. NSURL caches resource values.
        let url = NSURL::from_directory_path(path)?;
        // SAFETY: Foundation exports these immutable resource keys on all
        // supported macOS versions. The dictionary owns its returned values.
        let (mount, root, internal, ejectable, identifier, persistent) = unsafe {
            (
                NSURLIsVolumeKey,
                NSURLVolumeIsRootFileSystemKey,
                NSURLVolumeIsInternalKey,
                NSURLVolumeIsEjectableKey,
                NSURLVolumeIdentifierKey,
                NSURLVolumeUUIDStringKey,
            )
        };
        let keys = NSArray::from_slice(&[mount, root, internal, ejectable, identifier, persistent]);
        let properties = url.resourceValuesForKeys_error(&keys).ok()?;
        let flag = |key: &NSString| {
            Some(
                properties
                    .objectForKey(key)?
                    .downcast_ref::<NSNumber>()?
                    .boolValue(),
            )
        };
        if !flag(mount)? || flag(root)? || flag(internal) == Some(true) || !flag(ejectable)? {
            return None;
        }
        // On macOS the per-mount identifier is typically NSData. The UUID
        // may be identical for multiple mounted copies of one disk image.
        let volume_id = properties
            .objectForKey(identifier)
            .and_then(|v| v.downcast_ref::<NSData>().map(NSData::to_vec));
        let uuid = properties
            .objectForKey(persistent)
            .and_then(|v| v.downcast_ref::<NSString>().map(ToString::to_string));
        if volume_id.is_none() && uuid.is_none() {
            return None;
        }
        Some((
            Self {
                path: path.to_owned(),
                device: meta.dev(),
                volume_id,
                uuid,
            },
            url,
        ))
    }

    pub(crate) fn eject(&self) -> Result<(), String> {
        autoreleasepool(|_| {
            let workspace = NSWorkspace::sharedWorkspace();
            let (_, url) = Self::mounted(&self.path)
                .filter(|(current, _)| current == self)
                .ok_or("磁盘已断开或发生变化，请刷新后重试")?;
            // A busy disk remains mounted. Never retry with a forced unmount.
            workspace
                .unmountAndEjectDeviceAtURL_error(&url)
                .map_err(|e| format!("无法推出磁盘。{}", e.localizedDescription()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_paths_and_links_are_never_ejectable() {
        let folder = tempfile::tempdir().unwrap();
        let alias = folder.path().join("alias");
        std::os::unix::fs::symlink("/", &alias).unwrap();
        for path in [Path::new("/"), Path::new("relative"), folder.path(), &alias] {
            assert!(Target::probe(path).is_none());
        }
    }
}
