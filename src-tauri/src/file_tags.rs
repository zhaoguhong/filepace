use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use tauri::{Emitter, Manager};

pub(crate) type Tags = BTreeMap<String, u8>;
type Result<T> = std::result::Result<T, String>;

#[derive(Default, Deserialize, Serialize)]
struct Catalog {
    names: Tags,
    items: BTreeMap<String, Record>,
}
#[derive(Deserialize, Serialize)]
struct Record {
    path: PathBuf,
    tags: Tags,
    local: bool,
}
#[derive(Serialize)]
pub struct Item {
    pub(crate) tags: Tags,
    pub(crate) local: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) identity: Option<String>,
}

fn database(app: &tauri::AppHandle) -> Result<PathBuf> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("file-tags.json"))
}
fn load(db: &Path) -> Result<Catalog> {
    match fs::read(db) {
        Ok(data) => serde_json::from_slice(&data).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Catalog::default()),
        Err(e) => Err(e.to_string()),
    }
}
fn identity(path: &Path) -> Result<String> {
    if !path.is_absolute() {
        return Err("请选择实际文件或文件夹".into());
    }
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(format!("{}:{}", meta.dev(), meta.ino()))
    }
    #[cfg(windows)]
    {
        super::windows_locations::identity(path, &meta)
    }
}
#[cfg(target_os = "macos")]
mod native {
    use super::*;
    const KEY: &str = "com.apple.metadata:_kMDItemUserTags";
    pub fn read(path: &Path, _: bool) -> Result<Item> {
        let mut tags = Tags::new();
        if let Some(data) = xattr::get(path, KEY).map_err(|e| e.to_string())? {
            let raw: Vec<String> = plist::from_bytes(&data).map_err(|e| e.to_string())?;
            for value in raw {
                let (name, color) = value
                    .rsplit_once('\n')
                    .and_then(|(name, c)| Some((name, c.parse::<u8>().ok()?)))
                    .unwrap_or((&value, 0));
                tags.insert(name.to_string(), color.min(7));
            }
        }
        Ok(Item {
            tags,
            local: false,
            identity: None,
        })
    }
    pub fn write(path: &Path, tags: &Tags) -> Result<()> {
        let values: Vec<String> = tags
            .iter()
            .map(|(name, color)| {
                if *color == 0 {
                    name.clone()
                } else {
                    format!("{name}\n{color}")
                }
            })
            .collect();
        let mut bytes = Vec::new();
        plist::to_writer_binary(&mut bytes, &values).map_err(|e| e.to_string())?;
        xattr::set(path, KEY, &bytes).map_err(|e| e.to_string())
    }
    pub fn names() -> Tags {
        crate::platform_locations::mac::catalog()
    }
    pub fn find(name: &str) -> Result<Vec<PathBuf>> {
        use std::os::unix::ffi::OsStrExt;
        let name = name
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('*', "\\*")
            .replace('?', "\\?");
        let output = std::process::Command::new("/usr/bin/mdfind")
            .args(["-0", &format!("kMDItemUserTags == \"{name}\"")])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into());
        }
        Ok(output
            .stdout
            .split(|b| *b == 0)
            .filter(|v| !v.is_empty())
            .map(|v| PathBuf::from(std::ffi::OsStr::from_bytes(v)))
            .collect())
    }
}
#[cfg(windows)]
use super::windows_locations as native;
#[cfg(not(any(windows, target_os = "macos")))]
mod native {
    use super::*;
    pub fn read(_: &Path, _: bool) -> Result<Item> {
        Ok(Item {
            tags: Tags::new(),
            local: true,
            identity: None,
        })
    }
    pub fn write(_: &Path, _: &Tags) -> Result<()> {
        Err("系统不支持标签".into())
    }
    pub fn names() -> Tags {
        Tags::new()
    }
    pub fn find(_: &str) -> Result<Vec<PathBuf>> {
        Ok(vec![])
    }
}
fn read_item(path: &Path, id: &str, db: &Catalog, editing: bool) -> Result<Item> {
    let mut item = native::read(path, editing)?;
    if let Some(record) = db.items.get(id).filter(|record| record.local) {
        item.tags.extend(record.tags.clone());
        item.local = true;
    }
    #[cfg(windows)]
    for (name, color) in &mut item.tags {
        *color = db.names.get(name).copied().unwrap_or(*color);
    }
    if editing {
        item.identity = Some(id.to_owned());
    }
    Ok(item)
}

#[tauri::command]
pub async fn tag_catalog(app: tauri::AppHandle) -> Result<Tags> {
    let db = database(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut tags = load(&db)?.names;
        for (name, color) in native::names() {
            if color > 0 {
                tags.insert(name, color);
            } else {
                tags.entry(name).or_insert(color);
            }
        }
        Ok(tags)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn read_tags(
    app: tauri::AppHandle,
    paths: Vec<PathBuf>,
    editing: bool,
) -> Result<BTreeMap<PathBuf, Item>> {
    let db = database(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let db = load(&db)?;
        let mut out = BTreeMap::new();
        for path in paths {
            let result = identity(&path).and_then(|id| read_item(&path, &id, &db, editing));
            match result {
                Ok(item) => {
                    out.insert(path, item);
                }
                Err(e) if editing => return Err(format!("{}：{e}", path.display())),
                Err(_) => {}
            }
        }
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn edit(
    db_path: &Path,
    paths: Vec<PathBuf>,
    add: Tags,
    remove: Vec<String>,
) -> Result<Vec<String>> {
    if add.iter().any(|(name, color)| {
        name.trim().is_empty()
            || name.chars().count() > 255
            || name.chars().any(char::is_control)
            || *color > 7
    }) {
        return Err("标签名称或颜色无效".into());
    }
    let mut db = load(db_path)?;
    let mut errors = vec![];
    for path in paths {
        let mut change = || -> Result<()> {
            crate::fs_safety::ensure_mutation_path(&path)?;
            let id = identity(&path)?;
            let mut item = read_item(&path, &id, &db, true)?;
            for name in &remove {
                item.tags.remove(name);
            }
            item.tags.extend(add.clone());
            if !item.local {
                native::write(&path, &item.tags)?;
            }
            db.names.extend(item.tags.clone());
            if item.tags.is_empty() {
                db.items.remove(&id);
            } else {
                db.items.insert(
                    id,
                    Record {
                        path: path.clone(),
                        tags: item.tags,
                        local: item.local,
                    },
                );
            }
            Ok(())
        };
        if let Err(e) = change() {
            errors.push(format!("{}：{e}", path.display()));
        }
    }
    crate::persist_json(db_path, &db)?;
    Ok(errors)
}
#[tauri::command]
pub async fn edit_tags(
    app: tauri::AppHandle,
    paths: Vec<PathBuf>,
    add: Tags,
    remove: Vec<String>,
    expected: BTreeMap<PathBuf, String>,
) -> Result<Vec<String>> {
    let db = database(&app)?;
    if paths.is_empty() {
        return Err("请选择要设置标签的项目".into());
    }
    let sources = paths.iter().map(|p| crate::strpath(p)).collect();
    let (reply, done) = tokio::sync::oneshot::channel();
    crate::enqueue_task(
        app.clone(),
        crate::Task {
            kind: "tags".into(),
            sources,
            ..Default::default()
        },
        move |state, id, execution| {
            let mut errors = Vec::new();
            let result = (|| {
                for path in paths {
                    execution.checkpoint(id)?;
                    crate::update(state, id, |t| t.current = crate::strpath(&path));
                    let result = if expected
                        .get(&path)
                        .is_some_and(|id| identity(&path).as_ref() == Ok(id))
                    {
                        edit(&db, vec![path], add.clone(), remove.clone())?
                    } else {
                        vec![format!(
                            "{}：项目已变更，请重新打开标签面板",
                            path.display()
                        )]
                    };
                    crate::update(state, id, |t| {
                        if result.is_empty() {
                            t.completed += 1;
                        } else {
                            t.errors.extend(result.clone());
                        }
                    });
                    errors.extend(result);
                }
                Ok(())
            })();
            let _ = app.emit("filepace-tags-changed", ());
            let _ = reply.send(result.clone().map(|()| errors));
            result
        },
    )?;
    done.await.map_err(|_| "标签任务已取消".to_owned())?
}
#[derive(Serialize)]
pub struct TagResults {
    entries: Vec<crate::Entry>,
    warning: Option<String>,
}

#[tauri::command]
pub async fn tagged_files(app: tauri::AppHandle, name: String) -> Result<TagResults> {
    let db = database(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let db = load(&db)?;
        let indexed = native::find(&name);
        let warning = indexed
            .as_ref()
            .err()
            .map(|err| format!("系统索引暂不可用，显示 Filepace 已记录的项目。{err}"));
        let mut paths: BTreeSet<PathBuf> = indexed.unwrap_or_default().into_iter().collect();
        for (id, record) in &db.items {
            if !record.tags.contains_key(&name) {
                continue;
            }
            if identity(&record.path).as_ref() == Ok(id) {
                paths.insert(record.path.clone());
            } else {
                #[cfg(windows)]
                if let Some(path) = native::moved_path(&record.path, id) {
                    paths.insert(path);
                }
            }
        }
        let entries = paths
            .into_iter()
            .filter_map(|path| {
                let id = identity(&path).ok()?;
                let item = read_item(&path, &id, &db, false).ok()?;
                if !item.tags.contains_key(&name) {
                    return None;
                }
                Some(crate::entry_info(&path, &path.symlink_metadata().ok()?))
            })
            .collect();
        Ok(TagResults { entries, warning })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    #[test]
    fn finder_tags_round_trip_on_files_and_folders() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sample");
        fs::write(&file, b"contents").unwrap();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        let db = dir.path().join("catalog.json");
        for path in [&file, &folder] {
            let output = std::process::Command::new("/usr/bin/osascript")
                .args(["-l","JavaScript","-e",r#"ObjC.import('Foundation'); function run(a) { return $.NSURL.fileURLWithPath(a[0]).setResourceValueForKeyError($(['Existing']), $.NSURLTagNamesKey, null); }"#])
                .arg(path).output().unwrap();
            assert!(output.status.success());
            assert!(native::read(path, true)
                .unwrap()
                .tags
                .contains_key("Existing"));
        }
        let paths = vec![file.clone(), folder.clone()];
        assert!(edit(
            &db,
            paths.clone(),
            Tags::from([("Review".into(), 4)]),
            vec![]
        )
        .unwrap()
        .is_empty());
        for path in &paths {
            assert_eq!(native::read(path, true).unwrap().tags.len(), 2);
        }
        edit(&db, paths.clone(), Tags::new(), vec!["Existing".into()]).unwrap();
        for path in &paths {
            let out=std::process::Command::new("/usr/bin/osascript").args(["-l","JavaScript","-e",r#"ObjC.import('Foundation'); function run(a){let ref=Ref(); let ok=$.NSURL.fileURLWithPath(a[0]).getResourceValueForKeyError(ref,$.NSURLTagNamesKey,null);return ObjC.deepUnwrap(ref[0]).join(',');}"#]).arg(path).output().unwrap();
            assert!(out.status.success());
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "Review");
        }
        assert_eq!(fs::read(file).unwrap(), b"contents");
    }
}
