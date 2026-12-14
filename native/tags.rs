//! Finder tags and Shell keywords. Edits go through the same mutation queue as
//! transfers. Native property handlers own the file update and may commit
//! through a replacement file on Windows.
use filepace_engine::Engine;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

mod lookup;
pub(crate) use lookup::Filter;

#[cfg(target_os = "macos")]
#[path = "tags/macos.rs"]
mod native;
#[cfg(windows)]
#[path = "tags/windows.rs"]
mod native;

#[cfg(test)]
mod tests;

pub type Tags = BTreeMap<String, u8>;
type Result<T> = std::result::Result<T, String>;

pub struct Item {
    pub tags: Tags,
    /// Some or all of these changes are visible only in this Filepace profile.
    pub local: bool,
}

// Preserve the 0.14 file-tags.json schema and file identity keys. Local
// removals hide read-only native keywords without changing their file.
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
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    removed: BTreeSet<String>,
}

const DATABASE: &str = "file-tags.json";

impl Catalog {
    fn bytes(dir: &Path) -> Result<Option<Vec<u8>>> {
        let db = dir.join(DATABASE);
        match db.symlink_metadata() {
            Ok(meta) if !meta.is_file() || meta.is_symlink() => {
                return Err("标签数据库必须是普通文件".into());
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
            _ => {}
        }
        fs::read(db).map(Some).map_err(|e| e.to_string())
    }

    fn load(dir: &Path) -> Result<Self> {
        Self::decode(Self::bytes(dir)?.as_deref())
    }

    fn decode(bytes: Option<&[u8]>) -> Result<Self> {
        let Some(bytes) = bytes else {
            return Ok(Self::default());
        };
        serde_json::from_slice(bytes).map_err(|e| format!("标签数据库无法解析，已保留原文件。{e}"))
    }

    fn save(&self, dir: &Path, mut temp: NamedTempFile) -> Result<()> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        temp.write_all(&bytes)
            .and_then(|()| temp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        temp.persist(dir.join(DATABASE))
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn item(&self, file: &native::Source) -> Item {
        let mut tags = file.tags.clone();
        let record = self.items.get(&file.id).filter(|record| record.local);
        if let Some(record) = record {
            tags.retain(|name, _| !record.removed.contains(name));
            tags.extend(record.tags.clone());
        }
        #[cfg(windows)]
        for (name, color) in &mut tags {
            // System.Keywords has no color field.
            *color = self.names.get(name).copied().unwrap_or(*color);
        }
        Item {
            tags,
            local: record.is_some() || !file.writable(),
        }
    }
}

pub fn catalog(dir: &Path) -> Result<Tags> {
    let mut names = Catalog::load(dir)?.names;
    #[cfg(target_os = "macos")]
    if !cfg!(any(test, feature = "ui-smoke")) {
        native::add_favorites(&mut names);
    }
    names.retain(|name, color| valid(name) && *color <= 7);
    Ok(names)
}

// Finder's color code is independent of its localized default tag name.
const COLORS: [&[&str]; 7] = [
    &["灰色", "Gray", "Grey"],
    &["绿色", "Green", "綠色"],
    &["紫色", "Purple"],
    &["蓝色", "Blue", "藍色"],
    &["黄色", "Yellow", "黃色"],
    &["红色", "Red", "紅色"],
    &["橙色", "Orange", "橘色"],
];

pub(crate) fn default_color(name: &str) -> Option<u8> {
    COLORS
        .iter()
        .position(|aliases| aliases.iter().any(|alias| name.eq_ignore_ascii_case(alias)))
        .map(|index| index as u8 + 1)
}

pub fn sidebar(dir: &Path) -> Result<Tags> {
    let mut names = catalog(dir)?;
    names.retain(|name, color| {
        default_color(name).is_none_or(|standard| *color != 0 && *color != standard)
    });
    for (index, aliases) in COLORS.iter().enumerate() {
        // A recolored default name is a custom tag. Preserve its chosen color.
        if let Some(name) = aliases.iter().find(|name| !names.contains_key(**name)) {
            names.insert((*name).to_string(), index as u8 + 1);
        }
    }
    Ok(names)
}

pub fn read(dir: &Path, path: &Path) -> Result<Item> {
    let db = Catalog::load(dir)?;
    Ok(db.item(&open(path)?))
}

// Reuse the parsed profile during scrolling. Compare the complete input, so
// even a same-size replacement with an unchanged timestamp takes effect.
#[derive(Default)]
pub struct BatchReader {
    cached: Option<(Vec<u8>, Catalog)>,
}

impl BatchReader {
    pub fn read(&mut self, dir: &Path, paths: &[PathBuf]) -> Result<Vec<Tags>> {
        let bytes = Catalog::bytes(dir)?;
        if let Some((previous, db)) = &self.cached
            && Some(previous) == bytes.as_ref()
        {
            return Ok(batch_tags(db, paths));
        }
        self.cached = None;
        let mut db = Catalog::decode(bytes.as_deref())?;
        let result = batch_tags(&db, paths);
        if let Some(bytes) = bytes
            && bytes.len() <= 8 * 1024 * 1024
            && db.items.len() <= 50_000
        {
            db.items.retain(|_, record| record.local);
            self.cached = Some((bytes, db));
        }
        Ok(result)
    }
}

/// Preserve the row order, including duplicate paths and unreadable entries.
fn batch_tags(db: &Catalog, paths: &[PathBuf]) -> Vec<Tags> {
    paths
        .iter()
        .map(|path| {
            let Some((_, source)) = inspect(path) else {
                return Tags::new();
            };
            let mut tags = db.item(&source).tags;
            tags.retain(|name, color| valid(name) && *color <= 7);
            for (name, color) in &mut tags {
                if *color == 0 {
                    *color = default_color(name).unwrap_or(0);
                }
            }
            tags
        })
        .collect()
}

fn inspect(path: &Path) -> Option<(fs::Metadata, native::Source)> {
    if !path.is_absolute() {
        return None;
    }
    let meta = path.symlink_metadata().ok()?;
    if meta.is_symlink() || !(meta.is_file() || meta.is_dir()) {
        return None;
    }
    #[cfg(windows)]
    let source = native::Source::inspect(path, &meta).ok()?;
    #[cfg(target_os = "macos")]
    let source = native::Source::open(path, &meta).ok()?;
    Some((meta, source))
}

fn valid(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 255 && !name.chars().any(char::is_control)
}

fn open(path: &Path) -> Result<native::Source> {
    if !path.is_absolute() {
        return Err("标签需要文件或文件夹的绝对路径".into());
    }
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    if meta.is_symlink() || !(meta.is_file() || meta.is_dir()) {
        return Err("仅支持为普通文件和文件夹设置标签".into());
    }
    native::Source::open(path, &meta)
}

pub fn edit(
    engine: &Engine,
    dir: &Path,
    paths: Vec<PathBuf>,
    add: Tags,
    remove: Vec<String>,
) -> Result<String> {
    if add.is_empty() && remove.is_empty() {
        return Err("请选择要添加或移除的标签".into());
    }
    if add.iter().any(|(name, color)| !valid(name) || *color > 7)
        || remove
            .iter()
            .any(|name| !valid(name) || add.contains_key(name))
    {
        return Err("标签名称或颜色无效".into());
    }
    let dir = dir.to_owned();
    let target = dir.clone();
    engine.edit_metadata_batched(
        paths,
        64,
        move || {
            let db = Catalog::load(&dir)?;
            let temp = NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
            let database = dir.join(DATABASE).canonicalize().ok();
            Ok((db, temp, database))
        },
        move |(db, _, database), path| update(db, database.as_deref(), path, &add, &remove),
        move |(db, temp, _)| db.save(&target, temp),
    )
}

fn update(
    db: &mut Catalog,
    database: Option<&Path>,
    path: &Path,
    add: &Tags,
    remove: &[String],
) -> Result<()> {
    if let Some(database) = database
        && path.canonicalize().is_ok_and(|item| item == database)
    {
        return Err("不能修改 Filepace 标签数据库自身的标签".into());
    }
    // Check the path can be recorded and the catalog can be staged before
    // asking a system handler to commit a metadata change.
    if path.to_str().is_none() {
        return Err("文件路径无法保存到标签数据库".into());
    }
    let file = open(path)?;
    #[cfg(windows)]
    let mut file = file;
    let mut item = db.item(&file);
    for name in remove {
        item.tags.remove(name);
    }
    item.tags.extend(add.clone());

    // Keep existing local records local. A removable drive can become writable
    // later, but that must not silently publish earlier private labels.
    if !item.local && file.tags != item.tags {
        #[cfg(target_os = "macos")]
        {
            item.local = !file.write(&item.tags)?;
        }
        #[cfg(windows)]
        if !file.tags.keys().eq(item.tags.keys()) {
            // Colors only live in the catalog. Do not rewrite the file to
            // change a color. A Shell commit may change the file index.
            let before = file.id.clone();
            item.local = !file.write(path, &item.tags)?;
            if file.id != before {
                if db.items.contains_key(&file.id) {
                    return Err("写入后的文件标识与其他标签记录冲突，未覆盖原记录".into());
                }
                db.items.remove(&before);
            }
        }
    }
    db.names.extend(item.tags.clone());
    let mut removed = BTreeSet::new();
    if item.local {
        removed.extend(
            file.tags
                .keys()
                .filter(|name| !item.tags.contains_key(*name))
                .cloned(),
        );
        // Don't shadow subsequent external changes to unrelated native tags.
        item.tags
            .retain(|name, color| file.tags.get(name) != Some(color));
    }
    if item.tags.is_empty() && removed.is_empty() {
        db.items.remove(&file.id);
    } else {
        db.items.insert(
            file.id,
            Record {
                path: path.to_owned(),
                tags: item.tags,
                local: item.local,
                removed,
            },
        );
    }
    Ok(())
}

// Both generations use the same catalog. Never replace native edits or link the two files.
pub(crate) fn import_legacy(old: &Path, dir: &Path) {
    let dest = dir.join(DATABASE);
    if dest.symlink_metadata().is_ok() {
        return;
    }
    let Ok(Some(bytes)) = Catalog::bytes(old) else {
        return;
    };
    if Catalog::decode(Some(&bytes)).is_err() {
        return;
    }
    if let Ok(mut file) = NamedTempFile::new_in(dir)
        && file
            .write_all(&bytes)
            .and_then(|_| file.as_file().sync_all())
            .is_ok()
    {
        let _ = file.persist_noclobber(dest);
    }
}
