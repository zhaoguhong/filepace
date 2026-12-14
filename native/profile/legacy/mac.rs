use super::{KEYS, OLD, decode, read, utf16};
use rusqlite::{Connection, OpenFlags, types::ValueRef};
use serde_json::Value;
use std::{fs, path::Path};

pub(super) fn settings() -> Option<Value> {
    let root = dirs::home_dir()?
        .join("Library/WebKit")
        .join(OLD)
        .join("WebsiteData/Default");
    for entry in fs::read_dir(root).ok()?.flatten() {
        let dir = entry.path().join(entry.file_name());
        // WebKit records both the top origin and the document origin.
        let origin = b"\x05\0\0\0\x01tauri\x09\0\0\0\x01localhost\0";
        if read(&dir.join("origin")).as_deref() == Some(origin.repeat(2).as_slice())
            && let Some(settings) = snapshot(&dir.join("LocalStorage"))
        {
            return Some(settings);
        }
    }
    None
}

fn snapshot(dir: &Path) -> Option<Value> {
    // SQLite may create sidecars, so access only a private snapshot, including the WAL.
    let temp = tempfile::tempdir().ok()?;
    let name = "localstorage.sqlite3";
    fs::write(temp.path().join(name), read(&dir.join(name))?).ok()?;
    let wal = "localstorage.sqlite3-wal";
    if dir.join(wal).exists() {
        fs::write(temp.path().join(wal), read(&dir.join(wal))?).ok()?;
    }
    let db = Connection::open_with_flags(temp.path().join(name), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .ok()?;
    let mut query = db
        .prepare("SELECT value FROM ItemTable WHERE key=?1")
        .ok()?;
    let mut settings = Value::Object(Default::default());
    for key in KEYS {
        if let Ok(Some(value)) = query.query_row([*key], |row| {
            Ok(match row.get_ref(0)? {
                ValueRef::Text(bytes) => std::str::from_utf8(bytes).ok().map(str::to_owned),
                ValueRef::Blob(bytes) => utf16(bytes),
                _ => None,
            })
        }) {
            settings[*key] = decode(&value);
        }
    }
    Some(settings)
}

#[test]
fn reads_wal_and_utf16_without_touching_webkit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("localstorage.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "PRAGMA journal_mode=WAL; CREATE TABLE ItemTable(key TEXT UNIQUE, value BLOB);",
    )
    .unwrap();
    let bytes: Vec<u8> = r#"["文件夹"]"#.encode_utf16().flat_map(u16::to_le_bytes).collect();
    db.execute(
        "INSERT INTO ItemTable VALUES('filepace-favorites', ?1)",
        [bytes],
    )
    .unwrap();
    db.execute("INSERT INTO ItemTable VALUES('other', 'secret')", [])
        .unwrap();
    let before = fs::read(&path).unwrap();
    let wal = dir.path().join("localstorage.sqlite3-wal");
    let log = fs::read(&wal).unwrap();
    assert_eq!(
        snapshot(dir.path()).unwrap(),
        serde_json::json!({"filepace-favorites":["文件夹"]})
    );
    assert_eq!(fs::read(path).unwrap(), before);
    assert_eq!(fs::read(wal).unwrap(), log);
}
