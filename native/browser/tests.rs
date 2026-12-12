use super::*;
use std::{
    fs, thread,
    time::{Duration, Instant},
};
use tempfile::tempdir;

fn until(browser: &mut Browser, ready: impl Fn(&Browser) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        browser.poll();
        if ready(browser) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {:?}",
            browser.tab(0).path
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn settle(browser: &mut Browser) {
    until(browser, |b| b.visible().all(|side| !b.tab(side).loading));
    for side in browser.visible() {
        assert_eq!(browser.tab(side).error, None);
    }
}

fn names(browser: &Browser, side: usize) -> Vec<&str> {
    browser
        .entries(side)
        .iter()
        .map(|row| row.name.as_str())
        .collect()
}

#[test]
fn panes_share_a_directory_but_not_navigation_selection_or_order() {
    let root = tempdir().unwrap();
    let path = root.path();
    fs::create_dir(path.join("folder")).unwrap();
    for (name, bytes) in [
        ("Test10", "a"),
        ("test2", "bbb"),
        ("Test3", "cc"),
        (".private", ""),
    ] {
        fs::write(path.join(name), bytes).unwrap();
    }
    let mut b = Browser::new(path.to_owned());
    b.toggle_split();
    settle(&mut b);
    assert_eq!(names(&b, 0), ["folder", "test2", "Test3", "Test10"]);
    assert!(Arc::ptr_eq(&b.entries(0)[1], &b.entries(1)[1]));
    b.select(0, 2, false, false);
    assert_eq!(b.step(0, -1, true), Some(1));
    assert_eq!(
        b.selected_paths(0),
        [path.join("test2"), path.join("Test3")]
    );
    b.select(0, 2, false, true);
    assert_eq!(b.selected_paths(0), [path.join("test2")]);
    b.sort_by(1, Sort::Size);
    assert_eq!(names(&b, 1), ["folder", "Test10", "Test3", "test2"]);
    b.sort_by(1, Sort::Size);
    assert_eq!(b.entries(1)[0].name, "folder");
    b.set_filter(1, "TEST1".into());
    b.select_all(1);
    assert_eq!(b.selected_paths(1), [path.join("Test10")]);
    assert_eq!(b.selected_paths(0), [path.join("test2")]);
    b.set_hidden(true);
    assert_eq!(b.entries(0).len(), 5);
    b.go(1, path.join("folder"));
    settle(&mut b);
    assert!(b.entries(1).is_empty());
    assert_eq!(b.entries(0).len(), 5);
    b.toggle_split();
    assert_eq!(b.active_pane, 0);
    assert_eq!(b.tab(0).path, path.join("folder"));
    assert_eq!(b.panes[0].tabs.len(), 2);
    b.activate_tab(0, 0);
    assert_eq!(b.selected_paths(0), [path.join("test2")]);
}

#[test]
fn tabs_preserve_location_state_through_back_forward_and_branch_changes() {
    let root = tempdir().unwrap();
    let path = root.path();
    for dir in ["before", "after"] {
        fs::create_dir(path.join(dir)).unwrap();
    }
    let mut b = Browser::new(path.to_owned());
    settle(&mut b);
    b.set_filter(0, "be".into());
    b.select(0, 0, false, false);
    b.tab_mut(0).scroll = 42.5;
    b.go(0, "before".into());
    settle(&mut b);
    assert_eq!(b.tab(0).scroll, 0.0);
    b.back(0);
    // A recent complete snapshot is available immediately, while revalidating.
    assert!(b.tab(0).loading);
    assert_eq!(b.selected_paths(0), [path.join("before")]);
    assert_eq!(b.tab(0).scroll, 42.5);
    assert_eq!(b.tab(0).filter, "be");
    b.new_tab(0, path.join("after"));
    b.activate_tab(0, 0);
    b.forward(0);
    assert_eq!(b.tab(0).path, path.join("before"));
    b.back(0);
    b.go(0, "after".into());
    b.forward(0);
    assert_eq!(b.tab(0).history, [path.to_path_buf(), path.join("after")]);
    b.close_tab(0, 1);
    b.close_tab(0, 0);
    assert_eq!(b.panes[0].tabs.len(), 1);
    b.go(0, "..".into());
    assert_eq!(b.tab(0).path, path);
}

#[test]
fn recursive_results_exclude_hidden_subtrees_and_never_follow_links() {
    let root = tempdir().unwrap();
    let path = root.path();
    for dir in ["子目录", ".hidden"] {
        fs::create_dir(path.join(dir)).unwrap();
        fs::write(path.join(dir).join("年度报告.PDF"), "test").unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(path.join("子目录"), path.join("alias")).unwrap();
    let mut b = Browser::new(path.to_owned());
    b.search(0, "报告.pdf".into());
    settle(&mut b);
    assert_eq!(b.entries(0).len(), 1);
    assert_eq!(b.entries(0)[0].path, path.join("子目录/年度报告.PDF"));
    b.set_hidden(true);
    settle(&mut b);
    assert_eq!(b.entries(0).len(), 2);
    b.set_filter(0, "no match".into());
    assert!(b.entries(0).is_empty());
    b.search(0, String::new());
    settle(&mut b);
    assert!(b.entries(0).iter().all(|entry| entry.is_dir));
}

#[test]
fn cancelled_reads_cannot_publish_over_newer_locations_or_filter_changes() {
    let root = tempdir().unwrap();
    let path = root.path();
    fs::create_dir(path.join("target")).unwrap();
    for i in 0..300 {
        fs::write(path.join(format!("{i}.txt")), []).unwrap();
    }
    fs::write(path.join("target/only"), "content").unwrap();
    let mut b = Browser::new(path.to_owned());
    b.toggle_split();
    b.go(0, path.join("target"));
    settle(&mut b);
    assert_eq!(names(&b, 0), ["only"]);
    assert_eq!(b.entries(1).len(), 301);
    b.search(1, ".txt".into());
    b.search(1, "only".into());
    settle(&mut b);
    assert_eq!(names(&b, 1), ["only"]);
    b.go(0, path.join("missing"));
    until(&mut b, |b| !b.tab(0).loading);
    assert!(b.tab(0).error.is_some());
    assert!(b.entries(0).is_empty());
    b.back(0);
    settle(&mut b);
    assert_eq!(names(&b, 0), ["only"]);
}

#[test]
fn explicit_resubmission_refreshes_nested_matches_only_for_the_requested_query() {
    let dir = tempdir().unwrap();
    let nested = dir.path().join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("first.txt"), []).unwrap();
    let search = Search::new(SearchFields {
        query: ".txt".into(),
        exhaustive: true,
        ..Default::default()
    })
    .unwrap();
    let mut browser = Browser::new(dir.path().to_owned());
    browser.toggle_split();
    browser.search_with(0, search.clone());
    settle(&mut browser);
    assert_eq!(names(&browser, 0), ["first.txt"]);
    fs::write(nested.join("second.txt"), []).unwrap();
    browser.search_with(0, search.clone());
    assert!(browser.tab(0).loading);
    assert!(!browser.tab(1).loading);
    settle(&mut browser);
    assert_eq!(names(&browser, 0), ["first.txt", "second.txt"]);
    browser.select(0, 1, false, false);

    // A second pane can submit a saved query already active in the first.
    fs::remove_file(nested.join("first.txt")).unwrap();
    browser.search_with(1, search);
    assert!(browser.tab(0).loading && browser.tab(1).loading);
    settle(&mut browser);
    assert_eq!(names(&browser, 0), ["second.txt"]);
    assert!(Arc::ptr_eq(&browser.entries(0)[0], &browser.entries(1)[0]));
    assert_eq!(browser.selected_paths(0), [nested.join("second.txt")]);
    assert!(browser.selected_paths(1).is_empty());
}

#[test]
fn refresh_keeps_visible_rows_and_prunes_a_deleted_selection_on_completion() {
    let root = tempdir().unwrap();
    let item = root.path().join("document");
    fs::write(&item, "first").unwrap();
    let mut b = Browser::new(root.path().to_owned());
    settle(&mut b);
    b.select(0, 0, false, false);
    fs::remove_file(&item).unwrap();
    b.refresh();
    assert!(b.tab(0).loading);
    assert_eq!(names(&b, 0), ["document"]);
    assert!(b.tab(0).selected.contains(&item));
    settle(&mut b);
    assert!(b.entries(0).is_empty());
    assert!(b.tab(0).selected.is_empty());
}

#[test]
fn native_watcher_updates_both_views_after_an_external_write() {
    let root = tempdir().unwrap();
    let mut b = Browser::new(root.path().to_owned());
    b.toggle_split();
    settle(&mut b);
    let file = root.path().join("external.txt");
    fs::write(&file, "hello").unwrap();
    until(&mut b, |b| !b.entries(0).is_empty());
    assert_eq!(b.entries(1)[0].size, 5);
    assert_eq!(fs::read(&file).unwrap(), b"hello");
}

#[test]
fn closing_the_last_tab_in_either_pane_keeps_only_the_other_pane() {
    let root = tempdir().unwrap();
    let child = root.path().join("child");
    fs::create_dir(&child).unwrap();
    for side in [0, 1] {
        let mut b = Browser::new(root.path().to_owned());
        b.toggle_split();
        b.new_tab(1 - side, child.clone());
        b.tab_mut(1 - side).scroll = -75.0;
        b.focus(side);
        b.close_tab(side, 0);
        assert!(!b.split);
        assert_eq!(b.active_pane, 0);
        assert_eq!(b.panes[0].tabs.len(), 2);
        assert_eq!(b.panes[0].active, 1);
        assert_eq!(b.tab(0).path, child);
        assert_eq!(b.tab(0).scroll, -75.0);
        settle(&mut b);
    }
}

/// Model-only benchmark. Fixture creation, rendering and physical input latency
/// are excluded. Re-run with cargo test --release benchmark_directory -- --ignored --nocapture
#[test]
#[ignore = "creates 100,000 temporary files"]
fn benchmark_directory() {
    const N: usize = 100_000;
    let root = tempdir().unwrap();
    for i in 0..N {
        fs::write(root.path().join(format!("项目{i:05}.txt")), []).unwrap();
    }
    let mut first = Vec::new();
    let mut complete = Vec::new();
    let mut refresh = Vec::new();
    let mut selections = Vec::new();
    let mut filters = Vec::new();
    let mut all = Vec::new();
    for _ in 0..3 {
        let start = Instant::now();
        let mut b = Browser::new(root.path().to_owned());
        b.toggle_split();
        until(&mut b, |b| !b.entries(0).is_empty());
        first.push(start.elapsed());
        settle(&mut b);
        complete.push(start.elapsed());
        assert_eq!(b.entries(0).len(), N);
        assert_eq!(b.entries(1).len(), N);
        assert!(Arc::ptr_eq(&b.entries(0)[N - 1], &b.entries(1)[N - 1]));
        let start = Instant::now();
        b.refresh();
        settle(&mut b);
        refresh.push(start.elapsed());
        b.select(0, N - 1, false, false);
        for i in 1..=1000 {
            let start = Instant::now();
            let next = b.step(0, -1, false);
            let selected = b.selected_paths(0);
            selections.push(start.elapsed());
            assert_eq!(next, Some(N - 1 - i));
            assert_eq!(selected[0], b.entries(0)[N - 1 - i].path);
        }
        for (key, count) in [
            ("1", 40_951),
            ("12", 3_970),
            ("123", 300),
            ("1234", 20),
            ("12345", 1),
        ] {
            let start = Instant::now();
            b.set_filter(0, key.to_string());
            filters.push(start.elapsed());
            assert_eq!(b.entries(0).len(), count);
            assert_eq!(b.entries(1).len(), N);
        }
        b.set_filter(0, String::new());
        assert_eq!(b.entries(0).len(), N);
        let start = Instant::now();
        b.select_all(0);
        all.push(start.elapsed());
        assert_eq!(b.tab(0).selected.len(), N);
        assert_eq!(b.lead(0), Some(N - 1));
        assert!(b.tab(1).selected.is_empty());
    }
    eprintln!("select all {N} items in one pane {all:?}");
    selections.sort();
    eprintln!(
        "dual pane, {N} items; first {first:?}, complete {complete:?}, refresh {refresh:?}, selection P95 {:?}, filters {filters:?}",
        selections[selections.len() * 95 / 100]
    );
}

#[test]
fn dragging_selected_items_preserves_order_and_never_picks_an_invisible_source() {
    let root = tempdir().unwrap();
    let file = root.path().join("file");
    let dir = root.path().join("folder");
    let other = root.path().join("other");
    fs::create_dir(&dir).unwrap();
    fs::write(&file, []).unwrap();
    fs::write(&other, []).unwrap();
    let mut b = Browser::new(root.path().to_owned());
    settle(&mut b);
    b.select(0, 1, false, false);
    b.select(0, 0, false, true);
    assert_eq!(
        b.drag_items(0, &file),
        [(dir.clone(), true), (file.clone(), false)]
    );
    assert_eq!(b.drag_items(0, &other), [(other.clone(), false)]);
    b.set_filter(0, "file".into());
    // During restoration a path may be selected before it is listed.
    b.tab_mut(0)
        .selected
        .extend([file.clone(), dir.clone(), other]);
    assert_eq!(b.selected_paths(0), std::slice::from_ref(&file));
    assert_eq!(b.drag_items(0, &file), [(file, false)]);
    assert!(b.drag_items(0, &dir).is_empty());
}

#[test]
fn legacy_category_date_and_size_survive_navigation_and_filter_only_searches() {
    let dir = tempdir().unwrap();
    let nested = dir.path().join("reports");
    fs::create_dir(&nested).unwrap();
    for (name, n) in [
        ("active.PDF", 1049),
        ("small.pdf", 1048),
        ("old.pdf", 4096),
        ("wrong.zip", 2048),
    ] {
        let file = fs::File::create(nested.join(name)).unwrap();
        file.set_len(n).unwrap();
        if name == "old.pdf" {
            file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(946684800))
                .unwrap();
        }
    }
    let fields: SearchFields = serde_json::from_value(serde_json::json!({
        "path":dir.path(),"id":"old","name":"大文档","pinned":true,
        "query":"","category":"documents","date":"2001-01-01","size":"0.001"
    }))
    .unwrap();
    let search = Search::new(fields.clone()).unwrap();
    let mut b = Browser::new(dir.path().to_owned());
    b.search_with(0, search.clone());
    settle(&mut b);
    assert_eq!(names(&b, 0), ["active.PDF"]);
    assert_eq!(b.tab(0).search_text(), "");
    assert!(!b.tab(0).search.is_empty());
    b.go(0, nested);
    b.back(0);
    settle(&mut b);
    assert_eq!(b.tab(0).search, search);
    assert_eq!(names(&b, 0), ["active.PDF"]);
    b.search_with(
        0,
        Search::new(SearchFields {
            query: "pdf".into(),
            exhaustive: true,
            ..Default::default()
        })
        .unwrap(),
    );
    settle(&mut b);
    assert_eq!(names(&b, 0), ["active.PDF", "old.pdf", "small.pdf"]);
    assert_eq!(b.tab(0).search_text(), "pdf");
    b.search_with(
        0,
        Search::new(SearchFields {
            category: "folder".into(),
            ..Default::default()
        })
        .unwrap(),
    );
    settle(&mut b);
    assert_eq!(names(&b, 0), ["reports"]);
    for value in [
        SearchFields {
            date: "2023-02-29".into(),
            ..fields.clone()
        },
        SearchFields {
            size: "-1".into(),
            ..fields.clone()
        },
        SearchFields {
            size: "NaN".into(),
            ..fields.clone()
        },
        SearchFields {
            category: "unknown".into(),
            ..fields
        },
    ] {
        assert!(Search::new(value).is_err());
    }
}

#[test]
fn wake_without_polling_and_cancelled_filter_restore_the_original_selection() {
    let root = tempdir().unwrap();
    let dir = root.path();
    fs::write(dir.join("一.txt"), b"1").unwrap();
    fs::write(dir.join("二.md"), b"2").unwrap();
    fs::write(dir.join("三.md"), b"3").unwrap();
    let mut b = Browser::new(dir.to_owned());
    let events = b.events();
    let deadline = Instant::now() + Duration::from_secs(5);
    while events.try_recv().is_err() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(2));
    }
    assert!(b.poll());
    assert_eq!(b.entries(0).len(), 3);
    b.toggle_split();
    b.select(1, 0, false, false);
    let other = b.selected_paths(1);
    b.set_filter(0, ".md".into());
    b.select(0, 1, false, false);
    let picked = b.selected_paths(0);
    b.begin_filter(0, -175.);
    b.set_filter(0, "一".into());
    assert_eq!(names(&b, 0), ["一.txt"]);
    assert_eq!(b.cancel_filter(), Some((0, -175.)));
    assert_eq!(b.tab(0).filter, ".md");
    assert_eq!(b.selected_paths(0), picked);
    assert_eq!(b.lead(0), Some(1));
    assert_eq!(b.selected_paths(1), other);
    b.begin_filter(0, -10.);
    b.set_filter(0, "一".into());
    b.commit_filter();
    assert!(b.cancel_filter().is_none());
    assert_eq!(b.tab(0).filter, "一");
}

#[test]
fn selecting_all_during_refresh_waits_for_the_final_rows_and_can_be_cancelled() {
    let root = tempdir().unwrap();
    let dir = root.path();
    fs::write(dir.join("one"), b"1").unwrap();
    let mut b = Browser::new(dir.to_owned());
    b.toggle_split();
    settle(&mut b);
    fs::write(dir.join("two"), b"2").unwrap();
    b.refresh();
    b.select_all(0);
    assert!(b.tab(0).select_after_load && b.selected_paths(0).is_empty());
    b.select_all(1);
    b.clear_selection(1);
    settle(&mut b);
    assert_eq!(b.selected_paths(0).len(), 2);
    assert!(b.selected_paths(1).is_empty());
    b.refresh();
    b.select_all(0);
    b.select(0, 0, false, false);
    settle(&mut b);
    assert_eq!(b.selected_paths(0).len(), 1);
}

#[test]
fn failed_refresh_discards_stale_rows_and_retry_recovers() {
    let root = tempdir().unwrap();
    let dir = root.path().join("folder");
    let other = root.path().join("moved");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("one"), b"1").unwrap();
    let mut b = Browser::new(dir.clone());
    settle(&mut b);
    b.select_all(0);
    fs::rename(&dir, &other).unwrap();
    b.refresh();
    until(&mut b, |b| !b.tab(0).loading);
    assert!(b.tab(0).unavailable);
    assert!(b.entries(0).is_empty());
    assert!(b.tab(0).selected.is_empty());
    fs::rename(other, &dir).unwrap();
    b.refresh();
    settle(&mut b);
    assert!(!b.tab(0).unavailable);
    assert_eq!(names(&b, 0), ["one"]);
}

#[test]
fn rename_and_undo_follow_subfolders_histories_tabs_and_two_windows() {
    let root = tempdir().unwrap();
    let dir = root.path();
    // The runner's %TEMP% can use an 8.3 alias. Match the resolved parent
    // published in the engine's change batch, without the verbatim prefix.
    #[cfg(windows)]
    let resolved = dir.canonicalize().unwrap();
    #[cfg(windows)]
    let dir = resolved
        .to_str()
        .and_then(|p| p.strip_prefix(r"\\?\"))
        .map(Path::new)
        .filter(|path| path.is_absolute())
        .unwrap_or(&resolved);
    let a = dir.join("交付");
    let b = dir.join("已归档");
    fs::create_dir_all(a.join("child")).unwrap();
    fs::write(a.join("child/one"), b"contents").unwrap();
    let mut window = Browser::new(dir.to_owned());
    window.toggle_split();
    window.go(1, a.clone());
    window.go(1, a.join("child"));
    let mut other = Browser::new(a.clone());
    other.new_tab(0, a.join("child"));
    settle(&mut window);
    settle(&mut other);
    window.select(0, 0, false, false);
    window.select(1, 0, false, false);
    let engine = filepace_engine::Engine::new(root.path().join("profile")).unwrap();
    for (target, id) in [
        (&b, Some(engine.rename(a.clone(), "已归档".into()).unwrap())),
        (&a, None),
    ] {
        let id = id.unwrap_or_else(|| engine.undo().unwrap());
        let start = Instant::now();
        while engine.has_active() {
            assert!(start.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(5));
        }
        let task = engine.tasks().into_iter().find(|t| t.id == id).unwrap();
        assert_eq!(task.status, "done", "{}: {:?}", task.kind, task.errors);
        let batches = engine
            .take_change_batches()
            .into_iter()
            .map(|batch| Arc::new(Changes::new(batch)))
            .collect::<Vec<_>>();
        window.reconcile(&batches);
        other.reconcile(&batches);
        settle(&mut window);
        settle(&mut other);
        assert_eq!(window.tab(1).path, target.join("child"));
        assert_eq!(&window.tab(1).history[1], target);
        assert_eq!(window.selected_paths(0), std::slice::from_ref(target));
        assert_eq!(window.selected_paths(1), [target.join("child/one")]);
        assert_eq!(&other.panes[0].tabs[0].path, target);
        assert_eq!(other.tab(0).path, target.join("child"));
        assert_eq!(fs::read(target.join("child/one")).unwrap(), b"contents");
        assert!(!if target == &a { &b } else { &a }.exists());
    }
}

#[test]
fn swaps_are_simultaneous_but_a_later_commit_uses_the_new_name() {
    let root = tempdir().unwrap();
    let dir = root.path();
    let mut saved = crate::one_window(dir.join("one/child"));
    let change = |a: &str, b: &str| filepace_engine::FileChange {
        from: dir.join(a).to_string_lossy().into_owned(),
        to: Some(dir.join(b).to_string_lossy().into_owned()),
        kind: "rename".into(),
    };
    Changes::new(vec![change("one", "two"), change("two", "one")]).apply_saved(&mut saved);
    assert_eq!(saved.left.tabs[0].path, dir.join("two/child"));
    Changes::new(vec![change("two", "three")]).apply_saved(&mut saved);
    assert_eq!(saved.left.tabs[0].path, dir.join("three/child"));
    assert_eq!(saved.left.tabs[0].history, [dir.join("three/child")]);
}

#[test]
fn switching_to_a_full_scan_and_closing_search_keeps_the_separate_name_filter() {
    let root = tempdir().unwrap();
    let sub = root.path().join("资料");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("说明.md"), "text").unwrap();
    fs::write(sub.join("说明.txt"), "text").unwrap();
    fs::write(root.path().join("根目录.md"), "text").unwrap();
    let mut browser = Browser::new(root.path().to_owned());
    browser.search(0, "说明".to_string());
    browser.set_filter(0, ".md".to_string());
    browser.change_search(0, true);
    settle(&mut browser);
    assert!(browser.tab(0).search.fields().exhaustive);
    assert!(!browser.tab(0).used_index);
    assert_eq!(names(&browser, 0), ["说明.md"]);
    browser.change_search(0, false);
    settle(&mut browser);
    assert!(browser.tab(0).search.is_empty());
    assert_eq!(browser.tab(0).filter, ".md");
    assert_eq!(names(&browser, 0), ["根目录.md"]);
}

#[test]
fn columns_share_main_listings_and_never_change_pane_selection() {
    let root = tempdir().unwrap();
    let here = root.path().join("当前");
    let child = here.join("下级");
    fs::create_dir_all(&child).unwrap();
    fs::create_dir(root.path().join("同级")).unwrap();
    fs::write(root.path().join("不列出.txt"), b"regular").unwrap();
    fs::write(child.join("说明.txt"), b"text").unwrap();
    fs::write(child.join(".hidden"), b"private").unwrap();
    let mut browser = Browser::new(here.clone());
    browser.toggle_split();
    browser.go(1, child.clone());
    settle(&mut browser);
    browser.select(0, 0, false, false);
    browser.select(1, 0, false, false);
    let paths = [
        Some(root.path().to_owned()),
        Some(child.clone()),
        None,
        None,
    ];
    browser.set_columns(paths.clone());
    until(&mut browser, |b| {
        !b.column(0).loading && !b.column(1).loading
    });
    assert_eq!(browser.column(0).entries.len(), 2);
    assert!(browser.column(0).entries.iter().all(|entry| entry.is_dir));
    assert_eq!(browser.column(1).entries.len(), 1);
    assert!(Arc::ptr_eq(
        &browser.entries(1)[0],
        &browser.column(1).entries[0]
    ));
    assert_eq!(browser.selected_paths(0), std::slice::from_ref(&child));
    assert_eq!(browser.selected_paths(1), [child.join("说明.txt")]);
    fs::write(child.join("new"), b"added").unwrap();
    browser.refresh();
    until(&mut browser, |b| b.column(1).entries.len() == 2);
    assert_eq!(browser.active_pane, 1);
    browser.set_columns(Default::default());
    assert!(browser.column(0).entries.is_empty() && browser.column(1).entries.is_empty());
    assert_eq!(browser.single_entry(0).unwrap().path, child);
    assert_eq!(browser.single_entry(1).unwrap().name, "说明.txt");
}

#[cfg(target_os = "macos")]
#[test]
fn application_search_stays_outside_packages_until_explicit_navigation() {
    let root = tempdir().unwrap();
    let bundle = root.path().join("Example.app");
    let contents = bundle.join("Contents");
    fs::create_dir_all(&contents).unwrap();
    fs::write(contents.join("Icon.png"), b"sample").unwrap();
    let mut b = Browser::new(root.path().into());
    settle(&mut b);
    let app = &b.entries(0)[0];
    assert!(app.is_dir && app.package() && !app.navigable());
    let query = |s: &str| {
        Search::new(SearchFields {
            category: s.to_owned(),
            exhaustive: true,
            ..Default::default()
        })
        .unwrap()
    };
    b.search_with(0, query("apps"));
    settle(&mut b);
    assert_eq!(names(&b, 0), ["Example.app"]);
    b.search_with(0, query("images"));
    settle(&mut b);
    assert!(b.entries(0).is_empty());
    b.go(0, bundle);
    settle(&mut b);
    b.search_with(0, query("images"));
    settle(&mut b);
    assert_eq!(names(&b, 0), ["Icon.png"]);
}
