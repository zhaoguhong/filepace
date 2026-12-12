use super::{Result, Tags};
use std::{
    fs::{File, Metadata, OpenOptions},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use xattr::FileExt;

const KEY: &str = "com.apple.metadata:_kMDItemUserTags";

pub(super) struct Source {
    pub id: String,
    pub tags: Tags,
    writer: Option<File>,
}

fn unavailable(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::Unsupported
            | io::ErrorKind::PermissionDenied
            | io::ErrorKind::ReadOnlyFilesystem
    ) || matches!(error.raw_os_error(), Some(libc::ENOTSUP | libc::EOPNOTSUPP))
}

impl Source {
    pub fn open(path: &Path, expected: &Metadata) -> Result<Self> {
        // Read and write through one descriptor. Never follow a newly inserted
        // symlink or reopen by path when committing the metadata.
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
        {
            Ok(file) => file,
            Err(error) if unavailable(&error) => {
                return Ok(Self {
                    id: format!("{}:{}", expected.dev(), expected.ino()),
                    tags: Tags::new(),
                    writer: None,
                });
            }
            Err(error) => return Err(error.to_string()),
        };
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if (expected.dev(), expected.ino()) != (meta.dev(), meta.ino()) {
            return Err("文件已变化，请重新打开标签面板".into());
        }
        let mut writable = !meta.permissions().readonly();
        let mut tags = Tags::new();
        match file.get_xattr(KEY) {
            Ok(Some(data)) => {
                let names: Vec<String> = plist::from_bytes(&data)
                    .map_err(|e| format!("无法解析 Finder 标签，原标签未修改。{e}"))?;
                for value in names {
                    let (name, color) = value
                        .rsplit_once('\n')
                        .and_then(|(name, c)| Some((name, c.parse::<u8>().ok()?)))
                        .unwrap_or((&value, 0));
                    tags.insert(name.to_owned(), color.min(7));
                }
            }
            Ok(None) => {}
            Err(error) if unavailable(&error) => writable = false,
            Err(error) => return Err(error.to_string()),
        }
        Ok(Self {
            id: format!("{}:{}", meta.dev(), meta.ino()),
            tags,
            writer: writable.then_some(file),
        })
    }

    pub fn writable(&self) -> bool {
        self.writer.is_some()
    }

    pub fn write(&self, tags: &Tags) -> Result<bool> {
        let Some(file) = &self.writer else {
            return Ok(false);
        };
        let values: Vec<_> = tags
            .iter()
            .map(|(name, color)| {
                if *color == 0 {
                    name.clone()
                } else {
                    format!("{name}\n{color}")
                }
            })
            .collect();
        let mut data = Vec::new();
        plist::to_writer_binary(&mut data, &values).map_err(|e| e.to_string())?;
        match file.set_xattr(KEY, &data) {
            Ok(()) => Ok(true),
            Err(error) if unavailable(&error) => Ok(false),
            Err(error) => Err(error.to_string()),
        }
    }
}

pub(super) fn add_favorites(names: &mut Tags) {
    let Some(home) = dirs::home_dir() else { return };
    if let Ok(prefs) =
        plist::Value::from_file(home.join("Library/Preferences/com.apple.finder.plist"))
    {
        merge_finder_tags(names, &prefs);
    }
    let synced = home.join("Library/SyncedPreferences");
    if let Some(tags) = synced_tags(&synced) {
        merge_finder_tags(names, &tags);
    } else if let Ok(prefs) = plist::Value::from_file(synced.join("com.apple.finder.plist")) {
        merge_finder_tags(names, &prefs);
    }
}

// Newer Finder versions store the registration list in the system's synced
// preferences. Only read the FinderTagDict record, on the background worker.
fn synced_tags(dir: &Path) -> Option<plist::Value> {
    let db = dir.join("com.apple.kvs/com.apple.KeyValueService-Production.sqlite");
    if !db.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut command = std::process::Command::new("/usr/bin/sqlite3");
    command.args(["-batch", "-readonly", "-init", "/dev/null", "-noheader"])
        .arg(db)
        .arg("SELECT hex(ZPLISTDATAVALUE) FROM ZSYDMANAGEDKEYVALUE WHERE ZKEY='FinderTagDict' LIMIT 1");
    let output = filepace_engine::system_process::run_with_stdout_limit(
        command,
        || false,
        Some(std::time::Duration::from_secs(1)),
        2 * 1024 * 1024,
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let hex = std::str::from_utf8(&output.stdout).ok()?.trim();
    if !hex.is_ascii() || !hex.len().is_multiple_of(2) {
        return None;
    }
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()?;
    plist::from_bytes(&bytes).ok()
}

pub(super) fn merge_finder_tags(names: &mut Tags, prefs: &plist::Value) {
    let Some(dict) = prefs.as_dictionary() else {
        return;
    };
    if let Some(favorites) = dict
        .get("FavoriteTagNames")
        .and_then(plist::Value::as_array)
    {
        for name in favorites.iter().filter_map(plist::Value::as_string) {
            names.entry(name.to_owned()).or_insert(0);
        }
    }
    let mut node = prefs;
    for key in ["values", "FinderTagDict", "value"] {
        if let Some(next) = node.as_dictionary().and_then(|d| d.get(key)) {
            node = next;
        }
    }
    let Some(registered) = node
        .as_dictionary()
        .and_then(|d| d.get("FinderTags"))
        .and_then(plist::Value::as_array)
    else {
        return;
    };
    for tag in registered.iter().filter_map(plist::Value::as_dictionary) {
        let Some(name) = tag.get("n").and_then(plist::Value::as_string) else {
            continue;
        };
        let color = tag
            .get("l")
            .and_then(plist::Value::as_unsigned_integer)
            .filter(|&v| v <= 7)
            .unwrap_or(0) as u8;
        let slot = names.entry(name.to_owned()).or_insert(0);
        if *slot == 0 {
            *slot = color;
        }
    }
}
