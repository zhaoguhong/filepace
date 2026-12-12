#![cfg_attr(windows, windows_subsystem = "windows")]

use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, fs};
use tauri::Manager;

fn settings(entries: BTreeMap<String, String>) -> Result<Value, String> {
    let mut values = Map::new();
    for (key, raw) in entries {
        let value = match key.as_str() {
            "filepace-drives-collapsed" | "filepace-theme" => Ok(Value::String(raw)),
            "filepace-preferences"
            | "filepace-location-groups-v1"
            | "filepace-favorites"
            | "filepace-sidebar-layout-v1"
            | "filepace-work-layouts"
            | "filepace-saved-searches"
            | "filepace-pinned-tags-v1"
            | "filepace-storage-baselines-v1"
            | "filepace-diagnosis"
            | "filepace-recent-directories" => serde_json::from_str(&raw),
            _ if key.starts_with("filepace-searches:") => serde_json::from_str(&raw),
            _ => continue,
        }
        .map_err(|_| format!("旧版设置 {key} 格式错误，未写入任何数据。"))?;
        values.insert(key, value);
    }
    if values.is_empty() {
        return Err("没有找到旧版设置。请在使用过正式版 Filepace 的同一系统账户中运行。".into());
    }
    Ok(json!({"version": 1, "settings": values}))
}

#[tauri::command]
fn export_settings(
    app: tauri::AppHandle,
    entries: BTreeMap<String, String>,
) -> Result<String, String> {
    let values = settings(entries)?;
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| e.to_string())?
        .with_file_name("app.filepace.native");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join("webview-export-v1.json");
    let mut temp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut temp, &values).map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist_noclobber(&dest).map_err(|e| {
        format!(
            "无法写入 {}。如文件已存在，请先将它备份到别处。{}",
            dest.display(),
            e.error
        )
    })?;
    Ok(dest.display().to_string())
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![export_settings])
        .run(tauri::generate_context!())
        .expect("无法启动 Filepace 设置导出工具");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_is_allowlisted_and_keeps_legacy_values() {
        let saved = settings(BTreeMap::from([
            ("filepace-unknown".into(), "private".into()),
            ("filepace-theme".into(), "dark".into()),
            (
                "filepace-preferences".into(),
                r#"{"density":"compact"}"#.into(),
            ),
            (
                "filepace-searches:/work".into(),
                r#"[{"query":"notes"}]"#.into(),
            ),
        ]))
        .unwrap();
        assert_eq!(
            saved,
            json!({"version":1,"settings":{
                "filepace-theme":"dark",
                "filepace-preferences":{"density":"compact"},
                "filepace-searches:/work":[{"query":"notes"}]
            }})
        );
    }

    #[test]
    fn never_export_an_empty_or_broken_store_as_success() {
        assert!(settings(BTreeMap::new()).is_err());
        assert!(
            settings(BTreeMap::from([(
                "filepace-preferences".to_string(),
                "{".to_string()
            )]))
            .is_err()
        );
    }
}
