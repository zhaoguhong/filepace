use super::*;
use std::time::{Duration, Instant};

fn wait(engine: &Engine, id: String) -> filepace_engine::Task {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let task = engine
            .tasks()
            .into_iter()
            .find(|task| task.id == id)
            .unwrap();
        if !task.active() {
            return task;
        }
        assert!(
            Instant::now() < deadline,
            "metadata task timed out: {task:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn apply(engine: &Engine, dir: &Path, paths: &[PathBuf], add: Tags, remove: Vec<String>) {
    let id = edit(engine, dir, paths.to_vec(), add, remove).unwrap();
    let task = wait(engine, id);
    assert!(task.errors.is_empty(), "{task:?}");
    assert_eq!(task.completed, paths.len() as u64);
}

#[test]
fn reads_legacy_records_by_file_id_after_external_rename() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let before = dir.join("before");
    let moved = dir.join("moved");
    fs::create_dir(&before).unwrap();
    let id = open(&before).unwrap().id;
    let legacy = serde_json::json!({
        "names": {"Work": 4},
        "items": {id: {"path": before, "tags": {"Work": 4}, "local": true}},
    });
    fs::write(dir.join(DATABASE), serde_json::to_vec(&legacy).unwrap()).unwrap();
    fs::rename(&before, &moved).unwrap();
    fs::create_dir(&before).unwrap();
    let current = read(dir, &moved).unwrap();
    assert!(current.local);
    assert_eq!(current.tags["Work"], 4);
    assert!(!read(dir, &before).unwrap().tags.contains_key("Work"));
    let engine = Engine::new(dir.to_owned()).unwrap();
    apply(
        &engine,
        dir,
        std::slice::from_ref(&moved),
        Tags::new(),
        vec!["Work".into()],
    );
    assert!(!read(dir, &moved).unwrap().tags.contains_key("Work"));
    assert!(fs::read_dir(moved).unwrap().next().is_none());
}

#[test]
fn invalid_changes_and_corrupt_catalog_do_not_overwrite_files() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let file = dir.join("original");
    let db = dir.join(DATABASE);
    let engine = Engine::new(dir.to_owned()).unwrap();
    fs::write(&file, b"original bytes").unwrap();
    for (label, color) in [(" ", 0), ("tag\n4", 1), ("too large", 8)] {
        assert!(
            edit(
                &engine,
                dir,
                vec![file.clone()],
                Tags::from([(label.to_owned(), color)]),
                vec![]
            )
            .is_err()
        );
    }
    fs::write(&db, b"malformed").unwrap();
    let task = wait(
        &engine,
        edit(
            &engine,
            dir,
            vec![file.clone()],
            Tags::from([("tag".into(), 1)]),
            vec![],
        )
        .unwrap(),
    );
    assert!(!task.errors.is_empty());
    assert_eq!(fs::read(db).unwrap(), b"malformed");
    assert_eq!(fs::read(&file).unwrap(), b"original bytes");
    assert!(open(&file).unwrap().tags.is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn finder_reads_queued_edits_without_replacing_files_or_folders() {
    use std::os::unix::fs::MetadataExt;
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let engine = Engine::new(dir.to_owned()).unwrap();
    let file = dir.join("图片.dat");
    let folder = dir.join("folder");
    fs::write(&file, b"original\0bytes").unwrap();
    fs::create_dir(&folder).unwrap();
    let paths = [file.clone(), folder];
    let mut inodes = vec![];
    // Foundation and the file manager must agree about how tags are encoded.
    let foundation = |path: &Path, script: &str| {
        let output = std::process::Command::new("/usr/bin/osascript")
            .args(["-l", "JavaScript", "-e", script])
            .arg(path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    for path in &paths {
        inodes.push(path.metadata().unwrap().ino());
        foundation(
            path,
            r#"ObjC.import('Foundation'); function run(a) { return $.NSURL.fileURLWithPath(a[0]).setResourceValueForKeyError($(['Existing']), $.NSURLTagNamesKey, null); }"#,
        );
        assert!(read(dir, path).unwrap().tags.contains_key("Existing"));
    }
    apply(
        &engine,
        dir,
        &paths,
        Tags::from([("Review".into(), 4)]),
        vec![],
    );
    for path in &paths {
        let item = read(dir, path).unwrap();
        assert!(!item.local);
        assert_eq!(item.tags.len(), 2);
        assert_eq!(item.tags["Review"], 4);
    }
    apply(&engine, dir, &paths, Tags::new(), vec!["Existing".into()]);
    for (path, inode) in paths.iter().zip(inodes) {
        let labels = foundation(
            path,
            r#"ObjC.import('Foundation'); function run(a){ let ref=Ref(); $.NSURL.fileURLWithPath(a[0]).getResourceValueForKeyError(ref,$.NSURLTagNamesKey,null); return ObjC.deepUnwrap(ref[0]).join(','); }"#,
        );
        assert_eq!(labels, "Review");
        assert_eq!(path.metadata().unwrap().ino(), inode);
    }
    assert_eq!(fs::read(&file).unwrap(), b"original\0bytes");
}

#[cfg(target_os = "macos")]
#[test]
fn local_edits_leave_read_only_native_tags_intact_and_reject_symlinks() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let engine = Engine::new(dir.to_owned()).unwrap();
    let file = dir.join("read-only");
    fs::write(&file, "content").unwrap();
    let paths = std::slice::from_ref(&file);
    apply(
        &engine,
        dir,
        paths,
        Tags::from([("Shared".into(), 2)]),
        vec![],
    );
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
    apply(
        &engine,
        dir,
        paths,
        Tags::from([("Private".into(), 3)]),
        vec!["Shared".into()],
    );
    let item = read(dir, &file).unwrap();
    assert!(item.local);
    assert_eq!(item.tags, Tags::from([("Private".into(), 3)]));
    assert_eq!(
        open(&file).unwrap().tags,
        Tags::from([("Shared".into(), 2)])
    );
    let alias = dir.join("alias");
    symlink(&file, &alias).unwrap();
    assert!(read(dir, &alias).is_err());
    let task = wait(
        &engine,
        edit(
            &engine,
            dir,
            vec![alias],
            Tags::from([("hidden".into(), 1)]),
            vec![],
        )
        .unwrap(),
    );
    assert!(!task.errors.is_empty());
    assert_eq!(fs::read(&file).unwrap(), b"content");
    assert_eq!(
        open(&file).unwrap().tags,
        Tags::from([("Shared".into(), 2)])
    );
}

#[cfg(windows)]
#[test]
fn windows_shell_jpeg_keywords_preserve_pixels_and_track_committed_file_identity() {
    use std::os::windows::fs::MetadataExt;
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let engine = Engine::new(dir.to_owned()).unwrap();
    let file = dir.join("sample.jpg");
    image::RgbImage::from_pixel(8, 8, image::Rgb([24, 100, 162]))
        .save(&file)
        .unwrap();
    let original = image::open(&file).unwrap().to_rgb8();
    let created = file.metadata().unwrap().creation_time();
    let check_saved = |expected: &Tags| {
        let (_, current) = inspect(&file).unwrap();
        assert_eq!(file.metadata().unwrap().creation_time(), created);
        assert_eq!(image::open(&file).unwrap().to_rgb8(), original);
        assert!(current.tags.keys().eq(expected.keys()));
        let db = Catalog::load(dir).unwrap();
        if expected.is_empty() {
            assert!(db.items.is_empty());
        } else {
            // Even if Commit used a replacement, the newly opened file
            // must have the only catalog record and all the original colors.
            assert_eq!(db.items.len(), 1);
            let record = &db.items[&current.id];
            assert!(!record.local);
            assert_eq!(record.tags, *expected);
            assert_eq!(
                record.path.canonicalize().unwrap(),
                file.canonicalize().unwrap()
            );
        }
        current.id
    };
    let paths = std::slice::from_ref(&file);
    let mut tags = Tags::from([("Review".into(), 3), ("项目".into(), 5)]);
    apply(&engine, dir, paths, tags.clone(), vec![]);
    let item = read(dir, &file).unwrap();
    assert!(!item.local);
    assert_eq!(item.tags, tags);
    let first = check_saved(&tags);
    tags.insert("Review".into(), 7);
    apply(&engine, dir, paths, tags.clone(), vec![]);
    assert_eq!(
        check_saved(&tags),
        first,
        "recoloring must not rewrite the JPEG"
    );
    tags.remove("项目");
    apply(&engine, dir, paths, Tags::new(), vec!["项目".into()]);
    check_saved(&tags);
    apply(&engine, dir, paths, Tags::new(), tags.into_keys().collect());
    check_saved(&Tags::new());

    // A Shell replacement must never silently separate two hard links.
    let linked = dir.join("linked.jpg");
    fs::hard_link(&file, &linked).unwrap();
    let before = fs::read(&linked).unwrap();
    let identity = open(&linked).unwrap().id;
    let private = Tags::from([("Local".into(), 4)]);
    apply(&engine, dir, paths, private.clone(), vec![]);
    for name in [&file, &linked] {
        assert_eq!(open(name).unwrap().id, identity);
        assert_eq!(fs::read(name).unwrap(), before);
        assert!(open(name).unwrap().tags.is_empty());
        let item = read(dir, name).unwrap();
        assert!(item.local);
        assert_eq!(item.tags, private);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn malformed_finder_data_is_not_overwritten() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let engine = Engine::new(dir.to_owned()).unwrap();
    let file = dir.join("sample");
    fs::write(&file, b"bytes").unwrap();
    let key = "com.apple.metadata:_kMDItemUserTags";
    xattr::set(&file, key, b"broken plist").unwrap();
    let task = wait(
        &engine,
        edit(
            &engine,
            dir,
            vec![file.clone()],
            Tags::from([("tag".into(), 1)]),
            vec![],
        )
        .unwrap(),
    );
    assert!(!task.errors.is_empty());
    assert_eq!(xattr::get(&file, key).unwrap().unwrap(), b"broken plist");
    assert_eq!(fs::read(&file).unwrap(), b"bytes");
    assert!(!dir.join(DATABASE).exists());
}

fn local_records(root: &Path, entries: &[(&Path, &str, u8)]) {
    let mut db = Catalog::default();
    for &(path, name, color) in entries {
        let source = open(path).unwrap();
        db.names.insert(name.to_owned(), color);
        db.items.insert(
            source.id,
            Record {
                path: path.to_owned(),
                tags: Tags::from([(name.to_owned(), color)]),
                local: true,
                removed: BTreeSet::new(),
            },
        );
    }
    db.save(root, NamedTempFile::new_in(root).unwrap()).unwrap();
}

#[test]
fn sidebar_collapses_localized_defaults_and_batch_handles_missing_rows_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let red = root.join("red");
    let custom = root.join("custom");
    let green = root.join("green");
    for path in [&red, &custom, &green] {
        fs::create_dir(path).unwrap();
    }
    local_records(
        root,
        &[
            (&red, "Red", 6),
            (&green, "綠色", 0),
            (&custom, "自己的标签", 4),
        ],
    );
    let names = sidebar(root).unwrap();
    assert_eq!(names.len(), 8);
    for (name, color) in [
        ("灰色", 1),
        ("绿色", 2),
        ("紫色", 3),
        ("蓝色", 4),
        ("黄色", 5),
        ("红色", 6),
        ("橙色", 7),
        ("自己的标签", 4),
    ] {
        assert_eq!(names[name], color);
    }
    let batch = BatchReader::default()
        .read(
            root,
            &[red.clone(), root.join("missing"), custom, green, red],
        )
        .unwrap();
    assert_eq!(batch.len(), 5);
    assert_eq!(batch[0]["Red"], 6);
    assert!(batch[1].is_empty());
    assert_eq!(batch[2]["自己的标签"], 4);
    assert_eq!(batch[3]["綠色"], 2);
    assert_eq!(batch[0], batch[4]);
}

#[test]
fn global_tag_rows_keep_distinct_full_paths_and_leave_the_other_pane_alone() {
    use crate::browser::{Browser, Search};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let here = root.join("here");
    let a = root.join("a/same");
    let b = root.join("b/same");
    let c = root.join("c/same");
    for path in [&here, &a, &b, &c] {
        fs::create_dir_all(path).unwrap();
    }
    local_records(root, &[(&a, "项目", 6), (&b, "项目", 6), (&c, "Red", 6)]);
    let mut browser = Browser::new(here.clone());
    browser.toggle_split();
    let settle = |browser: &mut Browser| {
        let start = Instant::now();
        while browser.tab(0).loading || browser.tab(1).loading {
            browser.poll();
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(browser.tab(1).error, None);
    };
    let search = Search::tag("项目".into(), 6, root.to_owned());
    assert_eq!(search.tag_filter(), Some(("项目", 6)));
    assert_eq!(search.to_string(), "标签 · 项目");
    assert_eq!(search.fields().query, "");
    assert!(!search.is_empty());
    browser.search_with(1, search);
    settle(&mut browser);
    assert!(browser.entries(0).is_empty());
    assert!(browser.tab(0).search.is_empty());
    assert_eq!(browser.entries(1).len(), 2);
    browser.select(1, 1, false, false);
    assert_eq!(browser.selected_paths(1), [b]);
    assert_eq!(browser.drag_items(1, &a), [(a, true)]);
    browser.search_with(1, Search::tag("红色".into(), 6, root.to_owned()));
    settle(&mut browser);
    assert!(browser.selected_paths(1).is_empty());
    assert_eq!(browser.entries(1).len(), 3);
    browser.search(1, String::new());
    settle(&mut browser);
    assert_eq!(browser.tab(1).path, here);
    assert!(browser.entries(1).is_empty());
    assert!(browser.tab(1).search.tag_filter().is_none());
}

#[test]
fn tag_lookup_rechecks_stale_records_index_candidates_and_direct_children_only() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let here = root.join("here");
    let child = here.join("child");
    let deeper = here.join("nested/deeper");
    let old_child = root.join("old_child");
    let old_deeper = root.join("old_deeper");
    for path in [&here.join("nested"), &old_child, &old_deeper] {
        fs::create_dir_all(path).unwrap();
    }
    local_records(root, &[(&old_child, "项目", 5), (&old_deeper, "项目", 5)]);
    fs::rename(&old_child, &child).unwrap();
    fs::rename(&old_deeper, &deeper).unwrap();
    fs::create_dir(&old_child).unwrap();
    let alias = here.join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&deeper, &alias).unwrap();
    let filter = Filter {
        name: "项目".into(),
        color: 5,
        data_dir: root.to_owned(),
    };
    let cancelled = AtomicBool::new(false);
    let mut paths = vec![];
    filter
        .visit_with(
            &here,
            &cancelled,
            |path, _| {
                paths.push(path);
                true
            },
            || Some(Vec::new()),
        )
        .unwrap();
    assert_eq!(paths.as_slice(), std::slice::from_ref(&child));
    paths.clear();
    let mut data = Vec::new();
    for path in [&alias, &old_child, &old_deeper, &child, &deeper, &deeper] {
        data.extend_from_slice(path.to_str().unwrap().as_bytes());
        data.push(0);
    }
    filter
        .visit_with(
            &here,
            &cancelled,
            |path, _| {
                paths.push(path);
                true
            },
            || Some(data),
        )
        .unwrap();
    paths.sort();
    assert_eq!(paths, [child, deeper]);
    cancelled.store(true, Ordering::Relaxed);
    filter
        .visit_with(
            &here,
            &cancelled,
            |_, _| panic!("published after cancellation"),
            || panic!("queried index after cancellation"),
        )
        .unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn finder_sidebar_merges_favorites_and_registered_colors_without_losing_custom_choices() {
    let prefs = plist::to_value(&serde_json::json!({
        "FavoriteTagNames":["Blue","工作","只收藏"],
        "values":{"FinderTagDict":{"value":{"FinderTags":[
            {"n":"工作","l":6}, {"n":"个人","l":5}, {"n":"已收录","l":4}
        ]}}}
    }))
    .unwrap();
    let mut names = Tags::from([("已收录".to_owned(), 3)]);
    native::merge_finder_tags(&mut names, &prefs);
    assert_eq!(names["工作"], 6);
    assert_eq!(names["个人"], 5);
    assert_eq!(names["只收藏"], 0);
    assert_eq!(names["已收录"], 3);
}

#[test]
#[ignore = "creates 1,600 temporary files and updates real platform metadata"]
fn benchmark_batch_tags() {
    for count in [100, 500, 1000] {
        let temp = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let engine = Engine::new(dir.to_owned()).unwrap();
        let paths = (0..count)
            .map(|idx| {
                let file = data.path().join(format!("项目{idx}.txt"));
                fs::write(&file, b"original").unwrap();
                file
            })
            .collect::<Vec<_>>();
        let now = Instant::now();
        apply(
            &engine,
            dir,
            &paths,
            Tags::from([("项目".to_owned(), 4)]),
            vec![],
        );
        eprintln!(
            "TAG n={count} elapsed={:?}, catalog={} bytes",
            now.elapsed(),
            fs::metadata(dir.join(DATABASE)).unwrap().len()
        );
        assert_eq!(Catalog::load(dir).unwrap().items.len(), count);
        let tags = BatchReader::default().read(dir, &paths).unwrap();
        assert!(tags.iter().all(|item| item.get("项目") == Some(&4)));
        for path in paths {
            assert_eq!(fs::read(path).unwrap(), b"original");
        }
    }
}

#[test]
fn tag_batches_preserve_catalog_and_local_tags_across_flushes() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let data = tempfile::tempdir().unwrap();
    let engine = Engine::new(dir.to_owned()).unwrap();
    let paths = (0..130)
        .map(|idx| {
            let path = data.path().join(format!("资料{idx}.txt"));
            fs::write(&path, b"unchanged").unwrap();
            path
        })
        .collect::<Vec<_>>();
    let local = open(&paths[65]).unwrap().id;
    fs::write(
        dir.join(DATABASE),
        serde_json::to_vec(&serde_json::json!({
            "names": {"自用": 3},
            "items": {local: {"path": paths[65], "tags": {"自用": 3}, "local": true}}
        }))
        .unwrap(),
    )
    .unwrap();
    apply(
        &engine,
        dir,
        &paths,
        Tags::from([("试验".into(), 2)]),
        vec![],
    );
    assert!(
        BatchReader::default()
            .read(dir, &paths)
            .unwrap()
            .iter()
            .all(|tags| tags.get("试验") == Some(&2))
    );
    assert_eq!(read(dir, &paths[65]).unwrap().tags["自用"], 3);
    assert!(open(&paths[65]).unwrap().tags.is_empty());
    apply(&engine, dir, &paths, Tags::new(), vec!["试验".into()]);
    let current = BatchReader::default().read(dir, &paths).unwrap();
    assert!(current.iter().all(|tags| !tags.contains_key("试验")));
    assert_eq!(current[65]["自用"], 3);
    assert!(
        paths
            .iter()
            .all(|path| fs::read(path).unwrap() == b"unchanged")
    );
}

#[test]
fn batch_reader_notices_replacements_corruption_and_removal() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let file = dir.join("sample.txt");
    fs::write(&file, b"original").unwrap();
    let mut reader = BatchReader::default();
    let paths = std::slice::from_ref(&file);
    for color in [4, 4, 2] {
        local_records(dir, &[(&file, "custom", color)]);
        assert_eq!(reader.read(dir, paths).unwrap()[0]["custom"], color);
    }
    fs::write(dir.join(DATABASE), br#"{"names":{},"items":{}}"#).unwrap();
    assert!(!reader.read(dir, paths).unwrap()[0].contains_key("custom"));
    fs::write(dir.join(DATABASE), b"").unwrap();
    assert!(reader.read(dir, paths).is_err());
    fs::remove_file(dir.join(DATABASE)).unwrap();
    assert!(!reader.read(dir, paths).unwrap()[0].contains_key("custom"));
}
