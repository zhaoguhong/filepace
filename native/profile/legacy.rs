//! One-time, read-only import from the released Tauri app. The exporter remains optional.
use super::{ColorTheme, Favorite, Layout, Profile, Window, migrate, sidebar};
use serde_json::Value;
use std::{collections::BTreeSet, fs, io::Read, path::Path};

#[cfg(target_os = "macos")]
#[path = "legacy/mac.rs"]
mod web;
#[cfg(windows)]
#[path = "legacy/windows.rs"]
mod web;

const OLD: &str = "app.filepace.desktop";
const KEYS: &[&str] = &[
    "filepace-preferences",
    "filepace-theme",
    "filepace-favorites",
    "filepace-location-groups-v1",
    "filepace-work-layouts",
    "filepace-saved-searches",
    "filepace-pinned-tags-v1",
    "filepace-recent-directories",
    "filepace-drives-collapsed",
];

fn read(path: &Path) -> Option<Vec<u8>> {
    const LIMIT: u64 = 32 << 20;
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut bytes = vec![];
    fs::File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= LIMIT).then_some(bytes)
}

fn json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&read(path)?).ok()
}

fn decode(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| text.into())
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn window(data: &Value) -> Option<Window> {
    data.get("tabs")?.as_array()?;
    let mut window = migrate::decode_window::<serde_json::Error>(data.clone()).ok()?;
    window.normalize();
    Some(window)
}

impl Profile {
    pub(crate) fn import_previous_installation(&mut self, dir: &Path) {
        if self.legacy_checked
            || cfg!(any(test, feature = "ui-smoke"))
            || !env!("CARGO_PKG_VERSION_PRE").is_empty()
            || std::env::var_os("FILEPACE_DATA_DIR").is_some()
        {
            return;
        }
        let old = dir.with_file_name(OLD);
        let export = json(&dir.join("webview-export-v1.json"));
        let settings = export
            .as_ref()
            .filter(|v| v["version"] == 1 && v["settings"].is_object())
            .map(|v| v["settings"].clone())
            .or_else(web::settings)
            .unwrap_or_default();
        self.merge_legacy(
            dir.join(super::PROFILE).exists(),
            json(&old.join("sessions.json")).unwrap_or_default(),
            &settings,
        );
        crate::tags::import_legacy(&old, dir);
    }

    fn merge_legacy(&mut self, existing: bool, sessions: Value, settings: &Value) {
        if self.legacy_checked {
            return;
        }
        self.legacy_checked = true;
        let mut windows = vec![];
        if let Some(map) = sessions.as_object() {
            windows.extend(map.get("main").and_then(window));
            windows.extend(
                map.iter()
                    .filter(|(id, _)| *id != "main")
                    .filter_map(|(_, v)| window(v)),
            );
        }
        if windows.is_empty() {
            windows.extend(window(&sessions));
        }
        if self.windows.is_empty() {
            self.windows = windows;
        } else {
            for (i, saved) in windows.into_iter().enumerate() {
                if !self.windows.contains(&saved) {
                    self.add_old_layout(format!("旧版窗口 {}", i + 1), saved);
                }
            }
        }
        for layout in array(&settings["filepace-work-layouts"]) {
            if let (Some(name), Some(w)) = (layout["name"].as_str(), window(&layout["session"])) {
                self.add_old_layout(name.into(), w);
            }
        }
        let prefs = &settings["filepace-preferences"];
        if !existing {
            let p = &mut self.preferences;
            if let Some(mode @ ("dark" | "light" | "system")) = prefs["mode"]
                .as_str()
                .or_else(|| settings["filepace-theme"].as_str())
            {
                p.mode = mode.into();
            }
            p.theme = match prefs["theme"].as_str() {
                Some("sage" | "teal") => ColorTheme::Pine,
                Some("rose" | "sand") => ColorTheme::Clay,
                Some("lilac") => ColorTheme::Wisteria,
                Some("slate") => ColorTheme::Graphite,
                _ => ColorTheme::Classic,
            };
            if let Some(view @ ("grid" | "list" | "columns")) = prefs["defaultView"].as_str() {
                p.default_view = view.into();
            }
            if prefs["density"] == "compact" {
                p.density = "compact".into();
            }
            p.auto_update = prefs["autoUpdate"].as_bool().unwrap_or(p.auto_update);
            if settings["filepace-drives-collapsed"] == true {
                self.sidebar.toggle_collapsed("drives");
            }
            self.pinned_tags = settings["filepace-pinned-tags-v1"].clone();
        }
        let mut seen: BTreeSet<_> = self
            .favorites
            .iter()
            .map(|f| sidebar::key(&f.path).into_owned())
            .collect();
        let mut add = |item: &Value, group: &str, profile: &mut Profile| {
            let Some(path) = migrate::path(&item["path"]).or_else(|| migrate::path(item)) else {
                return;
            };
            if !seen.insert(sidebar::key(&path).into_owned()) {
                return;
            }
            let name = item["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    path.file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned()
                });
            profile.sidebar.set_group(&path, group);
            profile.favorites.push(Favorite { name, path });
        };
        if let Some(groups) = settings["filepace-location-groups-v1"].as_array() {
            for group in groups {
                let (Some(id), Some(name)) = (group["id"].as_str(), group["name"].as_str()) else {
                    continue;
                };
                let id = self
                    .sidebar
                    .load_group(id, name, !existing && group["collapsed"] == true);
                for item in array(&group["places"]) {
                    add(item, &id, self);
                }
            }
        } else {
            for item in array(&prefs["commonPlaces"])
                .iter()
                .chain(array(&settings["filepace-favorites"]))
            {
                add(item, "common", self);
            }
        }
        for item in array(&settings["filepace-recent-directories"])
            .iter()
            .filter_map(migrate::path)
        {
            if !self.recent.contains(&item) {
                self.recent.push(item);
            }
        }
        for item in array(&settings["filepace-saved-searches"]) {
            if item.is_object() && !self.saved_searches.contains(item) {
                self.saved_searches.push(item.clone());
            }
        }
    }

    fn add_old_layout(&mut self, mut name: String, window: Window) {
        if self
            .layouts
            .iter()
            .any(|l| l.window == window && l.name == name)
        {
            return;
        }
        while self.layouts.iter().any(|l| l.name == name) {
            name.push_str(" (旧版)");
        }
        self.layouts.push(Layout { name, window });
    }
}

fn utf16(raw: &[u8]) -> Option<String> {
    if !raw.len().is_multiple_of(2) {
        return None;
    }
    String::from_utf16(
        &raw.as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect::<Vec<_>>(),
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    #[test]
    fn migration_keeps_split_tabs_settings_groups_and_original_data() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let a = root.join("A");
        let b = root.join("工作");
        let session = json!({"tabs":[{"id":"a","path":a},{"id":"b","path":b,"history":[a,b],"index":1}],"active":"b",
            "right":{"tabs":[a],"active":0},"focused":"right","splitRatio":0.6});
        let settings = json!({"filepace-preferences":{"mode":"dark","density":"compact","defaultView":"grid","autoUpdate":false,
            "terminal":{"custom":"untrusted"}}, "filepace-location-groups-v1":[{"id":"docs","name":"文档","places":[{"path":b,"name":"工作"}]}],
            "filepace-work-layouts":[{"name":"工作区","session":session}]});
        let mut p = Profile::default();
        p.merge_legacy(
            false,
            json!({"main":session,"bad":{"tabs":[]},"second":{"tabs":[a]}}),
            &settings,
        );
        p.save(root).unwrap();
        let mut p = Profile::load(root).unwrap();
        assert_eq!(p.windows.len(), 2);
        assert!(p.windows[0].focused_right);
        assert_eq!(p.windows[0].left.active, 1);
        assert_eq!(p.windows[0].left.tabs[1].history, [a, b.clone()]);
        assert_eq!(p.windows[0].split_ratio, 0.6);
        assert_eq!(p.layouts[0].window, p.windows[0]);
        assert_eq!(p.sidebar.group_of(&b), "docs");
        assert_eq!(p.preferences.mode, "dark");
        assert_eq!(p.preferences.default_view, "grid");
        assert!(!p.preferences.auto_update);
        assert_eq!(p.preferences.terminal, "auto");
        p.favorites.clear();
        p.merge_legacy(true, Value::Null, &settings);
        assert!(p.favorites.is_empty());
    }

    #[test]
    fn keeps_rc_workspace_and_imports_old_session_as_layout() {
        let root = tempdir().unwrap();
        let mut p = Profile::default();
        p.preferences.mode = "light".into();
        p.windows.push(crate::one_window(root.path().to_owned()));
        let old = root.path().join("old");
        p.merge_legacy(
            true,
            json!({"main":{"tabs":[old]}}),
            &json!({"filepace-theme":"dark","filepace-favorites":[old,old,"relative"]}),
        );
        assert_eq!(p.preferences.mode, "light");
        assert_eq!(p.windows[0].left.tabs[0].path, root.path());
        assert_eq!(p.layouts[0].window.left.tabs[0].path, old);
        assert_eq!(p.favorites.len(), 1);
    }

    #[test]
    fn tags_only_import_to_an_absent_catalog() {
        let old = tempdir().unwrap();
        let native = tempdir().unwrap();
        let path = old.path().join("file-tags.json");
        let dest = native.path().join("file-tags.json");
        let data = br#"{"names":{"sample":1},"items":{}}"#;
        fs::write(&path, data).unwrap();
        crate::tags::import_legacy(old.path(), native.path());
        assert_eq!(fs::read(&dest).unwrap(), data);
        fs::write(&dest, b"native").unwrap();
        crate::tags::import_legacy(old.path(), native.path());
        assert_eq!(fs::read(&dest).unwrap(), b"native");
        assert_eq!(fs::read(&path).unwrap(), data);
    }
}
