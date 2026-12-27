//! Reuse completed packages only after checking them against a fresh signature.
//! An unwritable cache never prevents a private temporary download.
use super::{CURRENT, Installer, Release, decode_signature, io_error, mark_download, verify};
use semver::Version;
use std::{
    fs::{self, File},
    io::Seek,
    path::{Path, PathBuf},
};

const DIRECTORY: &str = "app.filepace.native-updates";

fn ordinary(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    !metadata.is_symlink()
}

fn private_directory(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no arguments or preconditions.
        if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
            return false;
        }
    }
    ordinary(&meta) && meta.is_dir()
}

fn location() -> Option<PathBuf> {
    let base = match std::env::var_os("FILEPACE_DATA_DIR") {
        Some(dir) => PathBuf::from(dir),
        None if cfg!(feature = "ui-smoke") => return None,
        None => dirs::cache_dir()?,
    };
    base.is_absolute().then(|| base.join(DIRECTORY))
}

pub(super) fn directory() -> Option<PathBuf> {
    let path = location()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let _ = fs::DirBuilder::new().mode(0o700).create(&path);
    }
    #[cfg(not(unix))]
    let _ = fs::create_dir(&path);
    private_directory(&path).then_some(path)
}

pub(crate) fn clean_installed() {
    if let Some(path) = location()
        && let Ok(current) = Version::parse(CURRENT)
    {
        prune(&path, &current);
    }
}

// The directory can contain other items. Never traverse subdirectories or
// remove unknown files, including when an update failed and rolled back.
pub(super) fn prune(root: &Path, current: &Version) {
    if !private_directory(root) {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some((version, suffix)) = name
            .to_str()
            .and_then(|s| s.strip_prefix("Filepace_"))
            .and_then(|s| s.split_once('_'))
        else {
            continue;
        };
        if matches!(
            suffix,
            "aarch64.dmg"
                | "x64.dmg"
                | "universal.dmg"
                | "x64-setup.exe"
                | "aarch64.app.zip"
                | "x64.app.zip"
                | "universal.app.zip"
        ) && let Ok(version) = Version::parse(version)
            && version.pre.is_empty()
            && version.build.is_empty()
            && &version <= current
            && let Ok(meta) = fs::symlink_metadata(entry.path())
            && ordinary(&meta)
            && meta.is_file()
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub(super) fn open(path: &Path, size: u64) -> Result<File, String> {
    let valid = |meta: &fs::Metadata| ordinary(meta) && meta.is_file() && meta.len() == size;
    let invalid = "安装包类型或大小不符";
    if !valid(&fs::symlink_metadata(path).map_err(io_error)?) {
        return Err(invalid.into());
    }
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        // Keep a handle denying writes and deletion through ShellExecuteEx.
        options
            .share_mode(1)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).map_err(io_error)?;
    if !valid(&file.metadata().map_err(io_error)?) {
        return Err(invalid.into());
    }
    Ok(file)
}

pub(super) fn get(
    release: &Release,
    bytes: &[u8],
    key: &str,
    cache: Option<PathBuf>,
    transfer: impl FnOnce(&mut File) -> Result<(), String>,
) -> Result<Installer, String> {
    let signature = decode_signature(bytes, &release.version, &release.name)?;
    let checked = |path: PathBuf, temporary| {
        let mut file = open(&path, release.size)?;
        #[cfg(target_os = "macos")]
        let stamp = super::file_stamp(file.metadata().map_err(io_error)?);
        verify(&mut file, &signature, key)?;
        Ok::<_, String>(Installer {
            #[cfg(target_os = "macos")]
            stamp,
            #[cfg(target_os = "macos")]
            signature: bytes.to_vec(),
            version: release.version.clone(),
            path,
            _verified: file,
            _temporary: temporary,
        })
    };
    let cache = cache.filter(|root| private_directory(root));
    if let Some(root) = &cache
        && let Ok(installer) = checked(root.join(&release.name), None)
    {
        return Ok(installer);
    }

    let mut builder = tempfile::Builder::new();
    builder.prefix("filepace-update-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let dir = cache
        .as_ref()
        .and_then(|root| builder.tempdir_in(root).ok())
        .map_or_else(|| builder.tempdir(), Ok)
        .map_err(io_error)?;
    // Interrupted transfers must never leave a runnable .exe or mountable
    // .dmg in the cache, even after an abrupt process exit.
    let path = dir.path().join("download.part");
    let mut file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(io_error)?;
    transfer(&mut file)?;
    // A cancelled, corrupted or unsigned package must never replace the cache.
    if file.metadata().map_err(io_error)?.len() != release.size {
        return Err("安装包大小与清单不符".into());
    }
    file.rewind().map_err(io_error)?;
    verify(&mut file, &signature, key)?;
    drop(file);
    mark_download(&path).map_err(io_error)?;
    if let Some(root) = cache
        && dir.path().parent() == Some(&root)
        && private_directory(&root)
    {
        let destination = root.join(&release.name);
        if fs::rename(&path, &destination).is_ok() {
            // Reopen and verify the exact handle we will pin during setup.
            return checked(destination, None);
        }
    }
    let temporary = dir.path().join(&release.name);
    fs::rename(path, &temporary).map_err(io_error)?;
    checked(temporary, Some(dir))
}
