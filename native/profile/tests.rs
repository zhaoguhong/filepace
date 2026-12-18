use super::*;
use serde_json::json;
use tempfile::tempdir;

fn write(path: &Path, value: Value) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
}

#[test]
fn ignores_external_sessions_records_and_settings_even_on_first_launch() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let samples = [
        ("import/sessions.json", json!({"tabs":[root],"active":0})),
        ("import/file-tags.json", json!({"private":true})),
        ("import/trash-index.json", json!({})),
        ("import/transfer-recovery/task.json", json!({"id":"old"})),
        (
            "webview-export-v1.json",
            json!({"version":1,"settings":{"filepace-theme":"dark","filepace-favorites":[root]}}),
        ),
    ];
    for (file, data) in &samples {
        write(&root.join(file), data.clone());
    }
    let mut profile = Profile::load(root).unwrap();
    assert!(profile.windows.is_empty() && profile.favorites.is_empty());
    assert_eq!(profile.preferences, Preferences::default());
    assert!(!root.join(PROFILE).exists());
    profile.preferences.mode = "light".into();
    profile.save(root).unwrap();
    let reopened = Profile::load(root).unwrap();
    assert_eq!(reopened.preferences, profile.preferences);
    assert!(reopened.windows.is_empty() && reopened.favorites.is_empty());
    for (file, data) in &samples {
        assert_eq!(
            fs::read(root.join(file)).unwrap(),
            serde_json::to_vec(data).unwrap()
        );
        if let Some(record) = file.strip_prefix("import/") {
            assert!(!root.join(record).exists());
        }
    }
}

#[test]
fn native_single_and_split_sessions_restore_independently() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let missing = root.join("offline");
    write(
        &root.join(PROFILE),
        json!({"windows":[
            {"tabs":[{"id":"a","path":root},{"id":"b","path":missing,"view":"grid","history":[root,missing],"index":1,"sort":"size","descending":true}],"active":"b"},
            {"tabs":[root],"active":0,"focused":"right","splitRatio":0.6,
             "right":{"tabs":[{"id":"x","path":root},{"id":"y","path":missing}],"active":"y"}}
        ]}),
    );
    let profile = Profile::load(root).unwrap();
    assert_eq!(profile.windows.len(), 2);
    let single = &profile.windows[0];
    assert!(single.right.is_none());
    assert_eq!(single.left.active, 1);
    let restored = single.left.tabs[1].restore();
    assert_eq!(restored.view, Some(crate::browser::View::Grid));
    assert_eq!(restored.sort, crate::browser::Sort::Size);
    assert!(restored.descending);
    assert_eq!(restored.history, [root.to_owned(), missing]);
    assert_eq!(restored.index, 1);
    let split = &profile.windows[1];
    assert!(split.focused_right);
    assert_eq!(split.split_ratio, 0.6);
    assert_eq!(split.left.active, 0);
    assert_eq!(split.right.as_ref().unwrap().active, 1);
    profile.save(root).unwrap();
    assert_eq!(Profile::load(root).unwrap().windows, profile.windows);
}

#[test]
fn damaged_native_profile_is_never_replaced() {
    let dir = tempdir().unwrap();
    let profile = dir.path().join(PROFILE);
    fs::write(&profile, b"{").unwrap();
    assert!(Profile::load(dir.path()).is_err());
    assert_eq!(fs::read(profile).unwrap(), b"{");
}

#[test]
fn upgrade_native_path_only_tabs_and_reopen() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    write(
        &root.join(PROFILE),
        json!({
            "windows":[{"left":{"tabs":[root],"active":0},"right":{"tabs":[root.join("right")],"active":0},"focused_right":true}],
            "favorites":[{"path":root,"name":"测试目录"}]
        }),
    );
    let loaded = Profile::load(root).unwrap();
    assert_eq!(loaded.windows[0].left.tabs[0].restore().history, [root]);
    assert!(loaded.windows[0].focused_right);
    loaded.save(root).unwrap();
    let next = Profile::load(root).unwrap();
    assert_eq!(next.windows, loaded.windows);
    assert_eq!(next.favorites, loaded.favorites);
}

#[test]
fn sidebar_display_and_order_survive_restart_without_changing_bookmarks() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("unmounted");
    let mut profile = Profile::default();
    profile.favorites.push(Favorite {
        name: "离线目录".into(),
        path: path.clone(),
    });
    let bar = &mut profile.sidebar;
    assert_eq!(bar.groups[0].id, "common");
    assert_eq!(
        bar.groups[0].name,
        if cfg!(windows) {
            "快速访问"
        } else {
            "个人收藏"
        }
    );
    assert_eq!(bar.group_of(&path), "common");
    assert!(bar.collapsed("tools"));
    assert!(bar.add_group(" ").is_err());
    let a = bar.add_group(" 工作 ").unwrap();
    let b = bar.add_group("图库").unwrap();
    assert!(bar.add_group("工作").is_err());
    assert!(bar.rename_group(&a, "图库").is_err());
    assert!(bar.remove_group("common").is_err());
    bar.rename_group(&a, "工程").unwrap();
    let order = vec![
        "common".to_owned(),
        a.clone(),
        b.clone(),
        "locations".to_owned(),
        "footer".to_owned(),
    ];
    bar.reorder_sections(order, &a, false);
    bar.reorder_sections(bar.section_order.clone(), "locations", true);
    assert_eq!(bar.section_order, ["common", &b, "locations", &a]);
    assert_eq!(bar.groups[0].id, "common");
    assert_eq!(bar.groups[1].id, b);
    bar.toggle_visible(&a);
    bar.toggle_collapsed(&a);
    bar.toggle_favorite(&path);
    bar.assign(&path, &a).unwrap();
    assert!(bar.visible(&a) && !bar.collapsed(&a) && bar.favorite_visible(&path));
    assert!(bar.assign(&path, "missing").is_err());
    assert_eq!(bar.group_of(&path), a);
    bar.toggle_collapsed("tools");
    bar.toggle_visible("tag:红色");
    bar.toggle_visible("locations");
    assert!(bar.tree_enabled && !bar.follow_folder && bar.expanded.is_empty());
    let branch = (
        bookmark_key(&path).into_owned(),
        bookmark_key(&path.join("nested")).into_owned(),
    );
    bar.expanded.insert(branch.clone());
    bar.expanded.insert((path.clone(), path.join("../outside")));
    bar.expanded
        .insert((path.clone(), dir.path().join("sibling")));
    bar.follow_folder = true;
    bar.tree_enabled = false;
    bar.toggle_favorite(&path);
    profile.save(dir.path()).unwrap();
    let mut next = Profile::load(dir.path()).unwrap();
    assert_eq!(next.favorites, profile.favorites);
    assert_eq!(next.sidebar.groups, profile.sidebar.groups);
    let bar = &mut next.sidebar;
    assert_eq!(bar.section_order, profile.sidebar.section_order);
    assert!(bar.follow_folder && !bar.tree_enabled);
    assert_eq!(bar.expanded.iter().collect::<Vec<_>>(), [&branch]);
    assert!(!bar.visible("locations") && !bar.visible("tag:红色"));
    assert!(bar.visible("tags") && bar.visible("drives") && bar.visible("footer"));
    assert!(!bar.collapsed("tools") && !bar.favorite_visible(&path));
    bar.reset_display();
    assert!(
        bar.tree_enabled
            && !bar.follow_folder
            && bar.expanded.is_empty()
            && bar.section_order.is_empty()
    );
    assert!(bar.collapsed("tools") && bar.visible("tag:红色") && bar.favorite_visible(&path));
    assert_eq!(bar.group_of(&path), a);
    bar.remove_group(&a).unwrap();
    assert_eq!(bar.group_of(&path), "common");
    assert_eq!(next.favorites, profile.favorites);
    assert!(!path.exists());
}

#[test]
fn upgrades_flattened_favorites_without_resurrecting_deleted_places() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let one = root.join("a");
    let two = root.join("b");
    let deleted = root.join("removed");
    write(
        &root.join(PROFILE),
        json!({
            "favorites":[{"name":"新名称","path":one},{"name":"离线","path":two}],
            "sidebar_groups":[
               {"id":"work","name":"常用位置","collapsed":true,"places":[{"name":"旧名称","path":one},{"name":"已删除","path":deleted}]},
               {"id":"common","name":"常用位置","collapsed":true,"places":[{"path":one},{"path":two}]}
            ],
            "pinned_tags":{"旧标签":2},"drives_collapsed":true
        }),
    );
    let mut profile = Profile::load(root).unwrap();
    assert_eq!(profile.favorites.len(), 2);
    assert_eq!(profile.favorites[0].name, "新名称");
    assert_eq!(
        profile.sidebar.groups[0].name,
        if cfg!(windows) {
            "快速访问"
        } else {
            "个人收藏"
        }
    );
    assert_eq!(profile.sidebar.groups[1].name, "常用位置");
    assert_eq!(profile.sidebar.group_of(&one), "work");
    assert_eq!(profile.sidebar.group_of(&two), "common");
    assert!(profile.sidebar.collapsed("work") && profile.sidebar.collapsed("common"));
    assert!(profile.sidebar.collapsed("drives"));
    assert_eq!(profile.pinned_tags["旧标签"], 2);
    profile.save(root).unwrap();
    let data: Value = serde_json::from_slice(&fs::read(root.join(PROFILE)).unwrap()).unwrap();
    assert!(data.get("sidebar_groups").is_none() && data.get("drives_collapsed").is_none());
    assert_eq!(data["sidebar"]["members"].as_object().unwrap().len(), 1);
    assert!(!data.to_string().contains("removed"));
    profile.sidebar.remove_group("work").unwrap();
    profile.sidebar.reset_display();
    profile.save(root).unwrap();
    let again = Profile::load(root).unwrap();
    assert_eq!(again.sidebar.groups.len(), 1);
    assert!(!again.sidebar.collapsed("drives"));
    assert_eq!(again.sidebar.group_of(&one), "common");
}

#[test]
fn an_unknown_theme_only_resets_the_color_choice() {
    let prefs: Preferences = serde_json::from_value(json!({
        "mode":"dark", "theme":"unknown", "showSidebar":false
    }))
    .unwrap();
    assert_eq!(prefs.theme, ColorTheme::Classic);
    assert_eq!(prefs.mode, "dark");
    assert!(!prefs.show_sidebar);
    assert_eq!(serde_json::to_value(prefs).unwrap()["theme"], "default");
}

#[test]
fn legacy_split_layouts_keep_both_selections_history_frame_and_grid_size() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let target = root.join("offline");
    let data = json!({
        "tabs":[root,{"id":"work","path":target,"view":"grid","gridSize":"large","history":[root,target],"index":1}],
        "active":"work","right":{"tabs":[target,root],"active":1},
        "focused_right":true, "split_ratio":0.65,
        "frame":{"x":8,"y":12,"width":1000,"height":640,"maximized":false}
    });
    let source = root.join(PROFILE);
    write(
        &source,
        json!({"windows":[data],"layouts":[{"name":"旧布局","window":data}]}),
    );
    let bytes = fs::read(&source).unwrap();
    let profile = Profile::load(root).unwrap();
    assert_eq!(fs::read(&source).unwrap(), bytes);
    let window = &profile.layouts[0].window;
    assert_eq!(window, &profile.windows[0]);
    assert!(window.focused_right);
    assert_eq!(window.split_ratio, 0.65);
    assert_eq!(window.frame.as_ref().unwrap().width, 1000.);
    assert_eq!(window.right.as_ref().unwrap().active, 1);
    assert_eq!(window.left.active, 1);
    let selected = window.left.tabs[1].restore();
    assert_eq!(selected.grid_size, crate::browser::GridSize::Large);
    assert_eq!(selected.history, [root.to_owned(), target]);
    assert_eq!(selected.index, 1);
    profile.save(root).unwrap();
    assert_eq!(Profile::load(root).unwrap().layouts, profile.layouts);
}

#[test]
fn old_profiles_get_the_original_assistant_width_and_save_resizes() {
    let dir = tempdir().unwrap();
    write(
        &dir.path().join(PROFILE),
        json!({"preferences":{"sidebarWidth":194}}),
    );
    let mut p = Profile::load(dir.path()).unwrap();
    assert_eq!(p.preferences.chat_width, 356.);
    p.preferences.chat_width = 485.;
    p.save(dir.path()).unwrap();
    let saved = Profile::load(dir.path()).unwrap();
    assert_eq!(saved.preferences.chat_width, 485.);
    assert_eq!(saved.preferences.sidebar_width, 194.);
}

#[cfg(target_os = "macos")]
#[test]
fn reserving_icloud_keeps_existing_groups_and_hidden_drive() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let drive = dirs::home_dir().unwrap().join(crate::cloud::ICLOUD);
    write(
        &root.join(PROFILE),
        json!({
            "favorites":[{"name":"old","path":root}],
            "sidebar":{"groups":[{"id":"icloud","name":"自建"}],
                "members":{(root.display().to_string()):"icloud"},
                "hidden":["icloud",format!("locations:{}",drive.display())],
                "collapsed":["icloud"]}
        }),
    );
    let mut profile = Profile::load(root).unwrap();
    let id = profile.sidebar.group_of(root).to_owned();
    assert_ne!(id, "icloud");
    assert_eq!(profile.sidebar.groups[1].name, "自建");
    assert!(!profile.sidebar.visible(&id) && profile.sidebar.collapsed(&id));
    assert!(profile.sidebar.visible("icloud") && !profile.sidebar.visible("icloud:drive"));
    assert!(profile.delete_custom_group("icloud", true).is_err());
    profile.sidebar.reset_display();
    assert!(profile.sidebar.visible("icloud:drive"));
    assert_eq!(profile.sidebar.group_of(root), id);
    assert_eq!(profile.favorites.len(), 1);
}
