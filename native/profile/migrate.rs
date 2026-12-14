//! Normalize saved sessions and groups from profile-v1.json in memory.
//! This module never reads another installation or writes files.
use super::{Pane, Profile, Window, sidebar};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub(super) fn read_windows<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Vec<Window>, D::Error> {
    Vec::<Value>::deserialize(input)?
        .into_iter()
        .map(decode_window)
        .collect()
}

// Layouts can contain the same old window format as the last open session.
pub(super) fn read_window<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Window, D::Error> {
    decode_window(Value::deserialize(input)?)
}

pub(super) fn decode_window<E: serde::de::Error>(data: Value) -> Result<Window, E> {
    if data.get("left").is_some() || data.get("tabs").is_none() {
        return serde_json::from_value(data).map_err(E::custom);
    }
    let left = pane(&data).ok_or_else(|| E::custom("无效的标签页"))?;
    let right = pane(&data["right"]);
    let focused_right = data["focused_right"]
        .as_bool()
        .unwrap_or(data["focused"] == "right");
    let split_ratio = data["split_ratio"]
        .as_f64()
        .or_else(|| data["splitRatio"].as_f64())
        .unwrap_or(0.5) as f32;
    let frame = serde_json::from_value(data["frame"].clone()).map_err(E::custom)?;
    Ok(Window {
        left,
        right,
        focused_right,
        split_ratio,
        frame,
    })
}

pub(super) fn path(value: &Value) -> Option<PathBuf> {
    let value = value.as_str()?;
    // An unmounted volume is still a valid bookmark. Do not stat user paths.
    (!value.contains('\0') && Path::new(value).is_absolute()).then(|| PathBuf::from(value))
}

fn pane(data: &Value) -> Option<Pane> {
    let mut pane = Pane::default();
    for (index, tab) in data["tabs"].as_array()?.iter().enumerate() {
        if let Some(path) = path(&tab["path"]).or_else(|| path(tab)) {
            if data["active"].as_u64() == Some(index as u64)
                || tab["id"].as_str().is_some_and(|id| data["active"] == id)
            {
                pane.active = pane.tabs.len();
            }
            let mut saved = super::SavedTab::new(path);
            saved.view = serde_json::from_value(tab["view"].clone()).ok();
            if let Some(grid) = tab.get("grid_size").or_else(|| tab.get("gridSize")) {
                saved.grid_size = serde_json::from_value(grid.clone()).unwrap_or_default();
            }
            saved.sort = serde_json::from_value(tab["sort"].clone()).unwrap_or_default();
            saved.descending = tab["descending"].as_bool().unwrap_or_default();
            if let Some(entries) = tab["history"].as_array()
                && let Some(history) = entries.iter().map(self::path).collect::<Option<Vec<_>>>()
                && let Some(index) = tab["index"].as_u64().and_then(|i| usize::try_from(i).ok())
                && history.get(index) == Some(&saved.path)
            {
                saved.history = history;
                saved.index = index;
            }
            pane.tabs.push(saved);
        }
    }
    (!pane.tabs.is_empty()).then_some(pane)
}

pub(super) fn restore_sidebar(profile: &mut Profile) {
    if !std::mem::take(&mut profile.sidebar.legacy_layout) {
        return;
    }
    if profile.drives_collapsed {
        profile.sidebar.toggle_collapsed("drives");
    }
    // Recover group membership only for favorites still in the native list.
    let groups = std::mem::take(&mut profile.sidebar_groups);
    let existing: BTreeSet<_> = profile
        .favorites
        .iter()
        .map(|f| sidebar::key(&f.path).into_owned())
        .collect();
    let mut seen = BTreeSet::new();
    for group in groups.iter().filter(|group| group.is_object()) {
        let id = group["id"].as_str().unwrap_or_default();
        let name = group["name"].as_str().unwrap_or_default();
        let collapsed = group["collapsed"].as_bool().unwrap_or_default();
        let group_id = profile.sidebar.load_group(id, name, collapsed);
        for item in group["places"].as_array().into_iter().flatten() {
            if let Some(path) = path(&item["path"]).or_else(|| path(item)) {
                let key = sidebar::key(&path);
                if existing.contains(key.as_ref()) && seen.insert(key.into_owned()) {
                    profile.sidebar.set_group(&path, &group_id);
                }
            }
        }
    }
}
