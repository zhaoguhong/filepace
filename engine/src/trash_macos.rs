use super::*;
use std::{
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn seconds(time: Option<SystemTime>) -> i64 {
    time.and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|time| time.as_secs() as i64)
        .unwrap_or(0)
}
fn fingerprint(size: Option<u64>, created: i64, modified: i64) -> String {
    format!("{size:?}:{created}:{modified}")
}
fn roots() -> Vec<PathBuf> {
    let mut roots = dirs::home_dir()
        .map(|home| vec![home.join(".Trash")])
        .unwrap_or_default();
    let uid = unsafe { libc::geteuid() }.to_string();
    if let Ok(volumes) = fs::read_dir("/Volumes") {
        for volume in volumes.flatten() {
            roots.push(volume.path().join(".Trashes").join(&uid));
        }
    }
    roots
}
pub(super) fn inside_trash(path: &Path) -> bool {
    roots().iter().any(|root| path.starts_with(root))
}
fn from_url(url: &str) -> Result<PathBuf, String> {
    let url = url::Url::parse(url).map_err(|error| error.to_string())?;
    let path = url.to_file_path().map_err(|_| "回收站文件位置无效")?;
    Ok(path
        .strip_prefix("/.nofollow")
        .map(|path| Path::new("/").join(path))
        .unwrap_or(path))
}
#[derive(Serialize, Deserialize, Clone)]
struct Ledger {
    original: String,
    deleted: i64,
    fingerprint: String,
    #[serde(default)]
    identity: Option<String>,
}

fn ledger(state: &TrashState) -> Result<HashMap<String, Ledger>, String> {
    match state.ledger.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(e) => Err(e.to_string()),
        Ok(metadata) if !metadata.is_file() || metadata.len() > 32 * 1024 * 1024 => {
            Err("回收站索引无法读取".into())
        }
        Ok(_) => serde_json::from_reader(crate::open_regular_file(&state.ledger, false)?)
            .map_err(|e| e.to_string()),
    }
}

fn update_ledger(
    state: &TrashState,
    change: impl FnOnce(&mut HashMap<String, Ledger>),
) -> Result<(), String> {
    // The shared mutation guard serializes all ledger writes. Avoid
    // overwriting a corrupt or unsupported index with an empty one.
    let mut records = ledger(state)?;
    change(&mut records);
    let parent = state.ledger.parent().ok_or("回收站索引目录无效")?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut file, &records).map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    file.persist(&state.ledger).map_err(|e| e.to_string())?;
    crate::recovery::sync_directory(parent)
}

pub(super) fn trash_item(state: &TrashState, path: &Path, original: &Path) -> Result<(), String> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let metadata = path.symlink_metadata().map_err(|e| e.to_string())?;
    let print = fingerprint(
        (!metadata.is_dir()).then_some(metadata.len()),
        seconds(metadata.created().ok()),
        seconds(metadata.modified().ok()),
    );
    let url = NSURL::fileURLWithPath(&NSString::from_str(
        path.to_str().ok_or("废纸篓不支持此文件名编码")?,
    ));
    let mut resulting = None;
    // Trash the URL itself, including a symlink. Resolving a Finder alias
    // first could move the symlink target instead.
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut resulting))
        .map_err(|error| error.to_string())?;
    let trashed = resulting
        .and_then(|url| url.path())
        .map(|path| PathBuf::from(path.to_string()));
    // Metadata is supplementary: a write error cannot undo a completed
    // system operation and must not suggest the source is still present.
    if let Some(trashed) = trashed.filter(|path| inside_trash(path)) {
        let record = Ledger {
            original: strpath(original),
            deleted: seconds(Some(SystemTime::now())),
            fingerprint: print,
            identity: Identity::at(&trashed)
                .ok()
                .map(|identity| format!("{identity:?}")),
        };
        let _ = update_ledger(state, |records| {
            records.insert(strpath(&trashed), record);
        });
    }
    Ok(())
}

pub(super) fn after_transfer(state: &TrashState, item: &NativeItem) {
    // Replacing the original location may have just recycled a different
    // item under this same name. Preserve its newly written ledger entry.
    if !state.ledger.as_os_str().is_empty()
        && crate::fs_safety::missing(&item.path).unwrap_or(false)
    {
        let _ = update_ledger(state, |records| {
            records.remove(&strpath(&item.path));
        });
    }
}

fn added_date(path: &Path) -> Option<i64> {
    use objc2::{msg_send, runtime::AnyObject};
    use objc2_foundation::{NSString, NSURL};
    unsafe {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&strpath(path)));
        let mut value: *mut AnyObject = std::ptr::null_mut();
        let key = NSString::from_str("NSURLAddedToDirectoryDateKey");
        let success: bool = msg_send![&*url, getResourceValue: &mut value, forKey: &*key, error: std::ptr::null_mut::<*mut AnyObject>()];
        if !success || value.is_null() {
            return None;
        }
        let seconds: f64 = msg_send![value, timeIntervalSince1970];
        (seconds.is_finite() && seconds > 0.).then_some(seconds as i64)
    }
}
pub(super) fn list(state: &TrashState) -> Result<Listing, String> {
    Ok(scan(
        state,
        &roots(),
        |path| fs::read_dir(path),
        finder_trash,
    ))
}

// Missing or concurrently removed items are normal. Disk and encoding errors
// do not justify asking for additional system permissions.
fn check_read<T>(result: std::io::Result<T>, listing: &mut Listing) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            match error.kind() {
                std::io::ErrorKind::NotFound => {}
                std::io::ErrorKind::PermissionDenied => listing.access_denied = true,
                _ if listing.warnings.len() < 3 => listing
                    .warnings
                    .push(format!("部分回收站项目无法读取，{error}")),
                _ => {}
            }
            None
        }
    }
}

fn scan(
    state: &TrashState,
    roots: &[PathBuf],
    read_dir: impl Fn(&Path) -> std::io::Result<fs::ReadDir>,
    finder: impl FnOnce() -> Result<String, String>,
) -> Listing {
    let mut listing = Listing::default();
    let ledger = ledger(state).unwrap_or_else(|error| {
        listing
            .warnings
            .push(format!("无法读取 Filepace 回收站索引：{error}"));
        HashMap::new()
    });
    for root in roots {
        let Some(entries) = check_read(read_dir(root), &mut listing) else {
            continue;
        };
        let original =
            super::super::trash_metadata::read(&root.join(".DS_Store")).unwrap_or_default();
        for entry in entries {
            let Some(entry) = check_read(entry, &mut listing) else {
                continue;
            };
            if entry.file_name() == ".DS_Store" || entry.file_name() == ".localized" {
                continue;
            }
            let path = entry.path();
            let Some(metadata) = check_read(path.symlink_metadata(), &mut listing) else {
                continue;
            };
            let size = (!metadata.is_dir()).then_some(metadata.len());
            let print = fingerprint(
                size,
                seconds(metadata.created().ok()),
                seconds(metadata.modified().ok()),
            );
            let identity = check_read(Identity::at(&path), &mut listing);
            let current = identity.as_ref().map(|identity| format!("{identity:?}"));
            let record = ledger.get(&strpath(&path)).filter(|record| {
                record.fingerprint == print
                    && (record.identity.is_none() || record.identity == current)
            });
            let old = record.map(|record| record.original.clone()).or_else(|| {
                original
                    .get(&entry.file_name().to_string_lossy().into_owned())
                    .cloned()
            });
            let name = old
                .as_deref()
                .and_then(|path| Path::new(path).file_name())
                .unwrap_or(&entry.file_name())
                .to_string_lossy()
                .into_owned();
            listing.items.push(NativeItem {
                item: TrashItem {
                    id: token(&strpath(&path), &format!("{print}:{identity:?}")),
                    name,
                    original_path: old,
                    deleted_at: objc2::rc::autoreleasepool(|_| added_date(&path))
                        .or_else(|| record.map(|record| record.deleted)),
                    size,
                    is_dir: metadata.is_dir(),
                    can_restore: identity.is_some(),
                },
                path,
                identity,
            });
        }
    }
    if listing.access_denied {
        // Finder may still expose read-only rows, or itself be unavailable.
        // Keep the permission action and already verified rows in either case.
        let extra = finder()
            .and_then(|output| append_finder_items(&output, roots, &ledger, &mut listing.items));
        if extra.is_err() {
            listing.warnings.push("访达也未能列出受限项目。".into());
        }
    }
    listing
}

fn finder_trash() -> Result<String, String> {
    const SOURCE: &str = r#"
        const trash = Application('Finder').trash;
        const items = trash.items;
        const urls = items.url(), names = items.name(), sizes = items.size();
        const created = items.creationDate(), modified = items.modificationDate();
        const folders = new Set(trash.folders.url());
        const seconds = value => Math.floor(new Date(value).getTime() / 1000) || 0;
        JSON.stringify(urls.map((url, i) => ({
            url,
            name: names[i],
            size: !folders.has(url) && typeof sizes[i] === 'number' ? sizes[i] : null,
            created: seconds(created[i]),
            modified: seconds(modified[i]),
            isDir: folders.has(url),
        })));
    "#;
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-l", "JavaScript", "-e", SOURCE]);
    // The optional read-only fallback must not block access to Settings
    // indefinitely when Finder or a remote volume is unresponsive.
    let result = crate::system_process::run(command, || false, Some(Duration::from_secs(10)))
        .map_err(|error| error.to_string())?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).into_owned());
    }
    String::from_utf8(result.stdout).map_err(|error| error.to_string())
}

fn append_finder_items(
    output: &str,
    roots: &[PathBuf],
    ledger: &HashMap<String, Ledger>,
    items: &mut Vec<NativeItem>,
) -> Result<(), String> {
    #[derive(Deserialize)]
    struct FinderItem {
        url: String,
        name: String,
        size: Option<u64>,
        created: i64,
        modified: i64,
        #[serde(rename = "isDir")]
        is_dir: bool,
    }
    let listed: Vec<FinderItem> =
        serde_json::from_str(output).map_err(|error| format!("无法读取系统回收站：{error}"))?;

    let mut known: HashSet<_> = items.iter().map(|item| item.path.clone()).collect();
    for raw in listed {
        let path = from_url(&raw.url)?;
        if !roots
            .iter()
            .any(|root| path.parent() == Some(root.as_path()))
            || !known.insert(path.clone())
        {
            continue;
        }
        let print = fingerprint(raw.size, raw.created, raw.modified);
        let record = ledger
            .get(&strpath(&path))
            .filter(|record| record.fingerprint == print);
        let old = record.map(|record| record.original.clone());
        let name = old
            .as_deref()
            .and_then(|path| Path::new(path).file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or(raw.name);
        items.push(NativeItem {
            item: TrashItem {
                id: token(&strpath(&path), &print),
                name,
                original_path: old,
                deleted_at: record.map(|record| record.deleted),
                size: raw.size,
                is_dir: raw.is_dir,
                can_restore: false,
            },
            path,
            identity: None,
        });
    }
    Ok(())
}

pub(super) fn check(item: &NativeItem) -> Result<(), String> {
    if !inside_trash(&item.path)
        || !roots()
            .iter()
            .any(|root| item.path.parent() == Some(root.as_path()))
    {
        return Err("只能操作系统回收站中的顶层项目".into());
    }
    crate::fs_safety::check_ancestors(&item.path).map_err(|e| e.to_string())?;
    let metadata = item
        .path
        .symlink_metadata()
        .map_err(|_| "回收站项目已变化，请刷新")?;
    let print = fingerprint(
        (!metadata.is_dir()).then_some(metadata.len()),
        seconds(metadata.created().ok()),
        seconds(metadata.modified().ok()),
    );
    let identity = Identity::at(&item.path).ok();
    if identity.is_some()
        && identity == item.identity
        && token(&strpath(&item.path), &format!("{print}:{identity:?}")) == item.item.id
    {
        return Ok(());
    }
    Err("回收站项目已变化，请刷新后重新选择".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn denied_read_preserves_other_rows_even_if_finder_is_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let state = TrashState::new(dir.path());
        let roots = [dir.path().join("readable"), dir.path().join("restricted")];
        for root in &roots {
            fs::create_dir(root).unwrap();
            fs::write(root.join("notes"), b"unmodified").unwrap();
        }
        let restricted = |path: &Path| {
            if path == roots[1] {
                Err(std::io::Error::from_raw_os_error(libc::EPERM))
            } else {
                fs::read_dir(path)
            }
        };
        let partial = scan(&state, &roots, restricted, || Err("unavailable".into()));
        assert!(partial.access_denied);
        assert!(!partial.warnings.is_empty());
        assert_eq!(partial.items.len(), 1);
        assert!(partial.items[0].item.can_restore);

        let url = url::Url::from_file_path(roots[1].join("notes")).unwrap();
        let rows = serde_json::json!([{
            "url":url.as_str(), "name":"notes", "created":0, "modified":0, "isDir":false
        }]);
        let fallback = scan(&state, &roots, restricted, || Ok(rows.to_string()));
        assert!(fallback.access_denied);
        assert_eq!(fallback.items.len(), 2);
        assert!(fallback.items[0].item.can_restore);
        assert!(!fallback.items[1].item.can_restore);
        assert!(fallback.items[1].identity.is_none());

        let retried = scan(&state, &roots, |path| fs::read_dir(path), || panic!());
        assert!(!retried.access_denied);
        assert!(retried.warnings.is_empty());
        assert_eq!(retried.items.len(), 2);
        assert!(retried.items.iter().all(|entry| entry.item.can_restore));
        for root in &roots {
            assert_eq!(fs::read(root.join("notes")).unwrap(), b"unmodified");
        }
    }

    #[test]
    fn only_permission_errors_offer_access_settings() {
        let mut listing = Listing::default();
        for code in [libc::ENOENT, libc::EIO] {
            check_read::<()>(Err(std::io::Error::from_raw_os_error(code)), &mut listing);
            assert!(!listing.access_denied);
        }
        assert_eq!(listing.warnings.len(), 1);
        check_read::<()>(
            Err(std::io::Error::from_raw_os_error(libc::EACCES)),
            &mut listing,
        );
        assert!(listing.access_denied);
    }

    #[test]
    fn rejects_other_users_trash_and_decodes_finder_urls() {
        assert!(!inside_trash(Path::new("/tmp/.Trash/user-file")));
        assert_eq!(
            from_url("file:///.nofollow/tmp/test%20file").unwrap(),
            PathBuf::from("/tmp/test file")
        );
    }

    #[test]
    fn native_ledger_preserves_legacy_rows_and_never_overwrites_corrupt_data() {
        let root = tempfile::tempdir().unwrap();
        let state = TrashState::new(root.path());
        let legacy = serde_json::json!({
            "/Trash/old":{"original":"/Documents/file","deleted":123,"fingerprint":"Some(2):1:2"}
        });
        fs::write(&state.ledger, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let old = ledger(&state).unwrap();
        assert_eq!(old["/Trash/old"].original, "/Documents/file");
        assert!(old["/Trash/old"].identity.is_none());
        update_ledger(&state, |records| {
            records.insert(
                "/Trash/new".into(),
                Ledger {
                    original: "/Documents/new".into(),
                    deleted: 456,
                    fingerprint: "Some(3):4:5".into(),
                    identity: Some("id".into()),
                },
            );
        })
        .unwrap();
        let updated = ledger(&state).unwrap();
        assert_eq!(updated["/Trash/old"].deleted, 123);
        assert_eq!(updated["/Trash/new"].identity.as_deref(), Some("id"));
        fs::write(&state.ledger, b"broken ledger").unwrap();
        assert!(update_ledger(&state, |records| records.clear()).is_err());
        assert_eq!(fs::read(&state.ledger).unwrap(), b"broken ledger");
    }
}
