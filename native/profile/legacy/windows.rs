use super::{KEYS, OLD, decode, read, utf16};
use rusty_leveldb::DB;
use serde_json::Value;
use std::{fs, path::Path};

pub(super) fn settings() -> Option<Value> {
    let base = dirs::data_local_dir()?.join(OLD);
    for root in [base.join("EBWebView"), base] {
        let dir = root.join("Default/Local Storage/leveldb");
        if let Ok(Some(settings)) = std::panic::catch_unwind(|| snapshot(&dir)) {
            return Some(settings);
        }
    }
    None
}

fn snapshot(dir: &Path) -> Option<Value> {
    // LevelDB replays logs and compacts on open. Never give it the original directory.
    let mut options = rusty_leveldb::in_memory();
    options.create_if_missing = false;
    let memory = Path::new("filepace-webview-snapshot");
    let mut budget = 64usize << 20;
    for file in fs::read_dir(dir).ok()?.take(1024) {
        let file = file.ok()?;
        let file_name = file.file_name();
        let name = file_name.to_str()?;
        if name != "CURRENT"
            && !name.starts_with("MANIFEST-")
            && !name.ends_with(".log")
            && !name.ends_with(".ldb")
            && !name.ends_with(".sst")
        {
            continue;
        }
        let bytes = read(&file.path())?;
        budget = budget.checked_sub(bytes.len())?;
        options
            .env
            .open_writable_file(&memory.join(name))
            .ok()?
            .write_all(&bytes)
            .ok()?;
    }
    let mut db = DB::open(memory, options).ok()?;
    let mut settings = Value::Object(Default::default());
    for key in KEYS {
        let id = format!("_http://tauri.localhost\0\x01{key}");
        if let Some(bytes) = db.get(id.as_bytes())
            && let Some(text) = match bytes.split_first() {
                Some((0, raw)) => utf16(raw),
                Some((1, raw)) => Some(raw.iter().map(|&b| char::from(b)).collect()),
                _ => None,
            }
        {
            settings[*key] = decode(&text);
        }
    }
    Some(settings)
}

#[test]
fn recovers_only_packaged_origin_from_a_copy() {
    let options = rusty_leveldb::in_memory();
    let root = Path::new("test-webview");
    let mut db = DB::open(root, options.clone()).unwrap();
    let mut data = vec![0];
    data.extend(r#"["文件夹"]"#.encode_utf16().flat_map(u16::to_le_bytes));
    db.put(b"_http://tauri.localhost\0\x01filepace-favorites", &data)
        .unwrap();
    db.put(b"_http://tauri.localhost\0\x01filepace-theme", b"\x01dark")
        .unwrap();
    db.put(b"_http://localhost:1420\0\x01filepace-theme", b"\x01light")
        .unwrap();
    db.flush().unwrap();
    drop(db);
    let temp = tempfile::tempdir().unwrap();
    for name in options.env.children(root).unwrap() {
        let mut input = options.env.open_sequential_file(&root.join(&name)).unwrap();
        let mut out = fs::File::create(temp.path().join(name)).unwrap();
        std::io::copy(&mut input, &mut out).unwrap();
    }
    assert_eq!(
        snapshot(temp.path()).unwrap(),
        serde_json::json!({"filepace-favorites":["文件夹"],"filepace-theme":"dark"})
    );
}
