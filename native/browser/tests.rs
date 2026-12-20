use super::*;
use std::{
    fs, thread,
    time::{Duration, Instant},
};
use tempfile::tempdir;

#[cfg(target_os = "macos")]
pub(super) fn mark_hidden(path: &Path) {
    assert!(
        std::process::Command::new("/usr/bin/chflags")
            .arg("hidden")
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}

#[cfg(windows)]
pub(super) fn mark_hidden(path: &Path) {
    use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW};
    let flags = fs::metadata(path).unwrap().file_attributes();
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    assert_ne!(
        unsafe { SetFileAttributesW(wide.as_ptr(), flags | FILE_ATTRIBUTE_HIDDEN) },
        0
    );
}

#[test]
fn dotfiles_follow_platform_rules_and_private_staging_stays_hidden() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join(".env"), "sample").unwrap();
    fs::create_dir(root.join(".FILEPACE-stage-temp")).unwrap();
    let mut browser = Browser::new(root.into());
    settle(&mut browser);
    assert_eq!(
        names(&browser, 0),
        if cfg!(windows) { vec![".env"] } else { vec![] }
    );
    browser.set_hidden(true);
    assert_eq!(names(&browser, 0), [".FILEPACE-stage-temp", ".env"]);
}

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
    #[cfg(windows)]
    mark_hidden(&path.join(".private"));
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
    #[cfg(windows)]
    mark_hidden(&path.join(".hidden"));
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
fn searching_and_cancelling_preserve_the_other_panes_rows_columns_and_selection() {
    let root = tempdir().unwrap();
    let path = root.path();
    let sub = path.join("相册");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("嵌套.jpg"), b"nested").unwrap();
    for name in ["a.jpg", "b.jpg", "c.txt"] {
        fs::write(path.join(name), name).unwrap();
    }
    let mut b = Browser::new(path.to_owned());
    b.toggle_split();
    b.set_columns([None, None, Some(path.to_owned()), Some(sub.clone())]);
    settle(&mut b);
    until(&mut b, |b| !b.column(3).loading);
    b.set_filter(1, ".jpg".into());
    b.sort_by(1, Sort::Name);
    b.select(1, 0, false, false);
    b.select(1, 1, true, false);
    b.tab_mut(1).scroll = -40.;
    b.focus(0);
    let version = b.row_version(1);
    let check_peer = |b: &Browser| {
        assert_eq!(b.active_pane, 0);
        assert_eq!(b.row_version(1), version);
        assert_eq!(b.column(2).entries[0].path, sub);
        assert_eq!(b.column(3).entries[0].path, sub.join("嵌套.jpg"));
        assert_eq!(b.tab(1).filter, ".jpg");
        assert_eq!(b.tab(1).scroll, -40.);
        assert_eq!(b.lead(1), Some(1));
        assert_eq!(
            b.selected_paths(1),
            [path.join("b.jpg"), path.join("a.jpg")]
        );
    };
    let query = Search::new(SearchFields {
        query: "嵌套".into(),
        exhaustive: true,
        ..Default::default()
    })
    .unwrap();
    b.search_with(0, query.clone());
    check_peer(&b);
    b.change_search(0, false);
    check_peer(&b);
    b.search_with(0, query);
    settle(&mut b);
    assert_eq!(names(&b, 0), ["嵌套.jpg"]);
    b.select(0, 0, false, false);
    b.new_tab(0, sub.clone());
    b.activate_tab(0, 0);
    settle(&mut b);
    assert_eq!(b.selected_paths(0), [sub.join("嵌套.jpg")]);
    check_peer(&b);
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
fn refreshing_a_range_tracks_only_surviving_paths_and_endpoints() {
    let root = tempdir().unwrap();
    let path = root.path();
    for name in ["b", "c", "e", "g"] {
        fs::write(path.join(name), []).unwrap();
    }
    let mut b = Browser::new(path.to_owned());
    settle(&mut b);
    b.select(0, 3, false, false);
    b.select(0, 1, true, false);
    let original = b.selected_paths(0);
    for name in ["a", "d", "f"] {
        fs::write(path.join(name), []).unwrap();
        b.refresh();
        settle(&mut b);
        assert_eq!(b.selected_paths(0), original);
    }
    assert_eq!(b.tab(0).anchor_index, Some(6));
    assert_eq!(b.lead(0), Some(2));
    b.step(0, 1, true);
    assert_eq!(
        b.selected_paths(0),
        ["d", "e", "f", "g"].map(|n| path.join(n))
    );
    for name in ["b", "c", "d"] {
        fs::remove_file(path.join(name)).unwrap();
    }
    b.refresh();
    settle(&mut b);
    assert_eq!(b.selected_paths(0), ["e", "f", "g"].map(|n| path.join(n)));
    assert_eq!(b.tab(0).anchor_index, Some(3));
    assert_eq!(b.lead(0), None);
    fs::remove_file(path.join("g")).unwrap();
    b.refresh();
    settle(&mut b);
    assert_eq!(b.tab(0).anchor_index, None);
    fs::rename(path.join("e"), path.join("i")).unwrap();
    fs::write(path.join("b"), []).unwrap();
    b.refresh();
    settle(&mut b);
    assert_eq!(b.selected_paths(0), [path.join("f")]);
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
    let mut rapid = Vec::new();
    let mut search = Vec::new();
    let mut cancel = Vec::new();
    let mut peer_switch = Vec::new();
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
        let start = Instant::now();
        b.search_with(
            1,
            Search::new(SearchFields {
                query: ".txt".into(),
                exhaustive: true,
                ..Default::default()
            })
            .unwrap(),
        );
        until(&mut b, |b| !b.entries(1).is_empty());
        search.push(start.elapsed());
        let start = Instant::now();
        b.change_search(1, false);
        cancel.push(start.elapsed());
        assert_eq!(b.entries(1).len(), N);
        assert_eq!(b.tab(0).selected.len(), N);

        let empty = tempdir().unwrap();
        let start = Instant::now();
        for _ in 0..4 {
            b.go(1, empty.path().to_owned());
            b.back(1);
        }
        rapid.push(start.elapsed());
        assert_eq!(b.entries(1).len(), N);
        b.go(1, empty.path().to_owned());
        b.new_tab(1, empty.path().to_owned());
        settle(&mut b);
        for i in 0..17 {
            let now = Instant::now();
            b.activate_tab(1, i % 2);
            peer_switch.push(now.elapsed());
            assert_eq!(b.tab(0).selected.len(), N);
            assert_eq!(b.lead(0), Some(N - 1));
        }
    }
    eprintln!(
        "search to first result {search:?}, cancel to shared list {cancel:?}, four rapid round trips {rapid:?}"
    );
    peer_switch.sort();
    eprintln!(
        "peer switch with {N} selected median {:?}",
        peer_switch[peer_switch.len() / 2]
    );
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
    b.select(0, 2, false, false);
    b.select(0, 1, true, false);
    assert_eq!(
        b.drag_items(0, &other),
        [(file.clone(), false), (other.clone(), false)]
    );
    // Same cardinality and endpoints must never bypass the membership check.
    b.tab_mut(0).selected.remove(&file);
    b.tab_mut(0).selected.insert(root.path().join("missing"));
    assert!(b.drag_items(0, &other).is_empty());
    assert!(b.selected_paths(0).is_empty());
    b.set_filter(0, "file".into());
    // During restoration a path may be selected before it is listed.
    b.tab_mut(0)
        .selected
        .extend([file.clone(), dir.clone(), other]);
    assert!(b.selected_paths(0).is_empty());
    assert!(b.drag_items(0, &file).is_empty());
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
fn a_filtered_rename_blocks_incomplete_actions_until_the_final_listing() {
    let root = tempdir().unwrap();
    let dir = root.path();
    for name in ["a.jpg", "b.jpg", "c.jpg", "d.txt"] {
        fs::write(dir.join(name), name).unwrap();
    }
    let mut b = Browser::new(dir.to_owned());
    b.toggle_split();
    settle(&mut b);
    b.set_filter(0, ".jpg".into());
    b.select_all(0);
    b.select_all(1);
    let original = dir.join("c.jpg");
    let hidden = dir.join("c.txt");
    fs::rename(&original, &hidden).unwrap();
    let change = Arc::new(Changes::new(vec![filepace_engine::FileChange {
        from: original.to_string_lossy().into_owned(),
        to: Some(hidden.to_string_lossy().into_owned()),
        kind: "rename".into(),
    }]));
    b.reconcile(&[change]);
    for side in [0, 1] {
        assert_eq!(b.tab(side).missing_selection, 1);
        assert!(b.selected_paths(side).is_empty());
        assert!(b.selected_items(side).is_empty());
        assert!(b.drag_items(side, &dir.join("a.jpg")).is_empty());
    }
    assert_eq!(b.lead(0), None);
    settle(&mut b);
    assert_eq!(b.selected_paths(0), ["a.jpg", "b.jpg"].map(|n| dir.join(n)));
    assert_eq!(b.selected_paths(1).len(), 4);
    assert!(b.tab(1).selected.contains(&hidden));
    assert_eq!(b.entries(1)[b.lead(1).unwrap()].name, "d.txt");
    assert_eq!(fs::read(hidden).unwrap(), b"c.jpg");
}

#[test]
fn selected_siblings_follow_simultaneous_renames_and_replacements_once() {
    let root = tempdir().unwrap();
    let dir = root.path();
    for name in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        fs::write(dir.join(name), name).unwrap();
    }
    let mut b = Browser::new(dir.to_owned());
    b.toggle_split();
    settle(&mut b);
    b.select_all(0);
    b.select_box(1, [0, 2, 3, 4, 5, 6].into_iter(), false);
    fs::rename(dir.join("a"), dir.join("temp")).unwrap();
    fs::rename(dir.join("b"), dir.join("a")).unwrap();
    fs::rename(dir.join("temp"), dir.join("b")).unwrap();
    fs::rename(dir.join("c"), dir.join("i")).unwrap();
    fs::rename(dir.join("d"), dir.join("aside")).unwrap();
    fs::write(dir.join("d"), "replacement").unwrap();
    let event = |old: &str, new: Option<&str>| filepace_engine::FileChange {
        from: dir.join(old).to_string_lossy().into_owned(),
        to: new.map(|new| dir.join(new).to_string_lossy().into_owned()),
        kind: "move".into(),
    };
    b.reconcile(&[Arc::new(Changes::new(vec![
        event("a", Some("b")),
        event("b", Some("a")),
        event("c", Some("i")),
        event("d", None),
    ]))]);
    settle(&mut b);
    assert_eq!(
        b.selected_paths(0),
        ["a", "b", "e", "f", "g", "h", "i"].map(|n| dir.join(n))
    );
    assert_eq!(
        b.selected_paths(1),
        ["b", "e", "f", "g", "i"].map(|n| dir.join(n))
    );
    assert_eq!(b.tab(1).anchor.as_ref(), Some(&dir.join("b")));
    assert_eq!(fs::read(dir.join("b")).unwrap(), b"a");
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
    #[cfg(windows)]
    mark_hidden(&child.join(".hidden"));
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

#[test]
fn cross_pane_transfers_leave_a_prepared_target_selection_in_place() {
    let root = tempdir().unwrap();
    let left = root.path().join("left");
    let right = root.path().join("right");
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    for name in ["copy.jpg", "drag.jpg", "move.jpg"] {
        fs::write(left.join(name), name).unwrap();
    }
    for name in ["one.jpg", "two.jpg"] {
        fs::write(right.join(name), name).unwrap();
    }
    let engine = filepace_engine::Engine::new(root.path().join("profile")).unwrap();
    let mut b = Browser::restore([Pane::new(left.clone()), Pane::new(right.clone())], 0, true);
    settle(&mut b);
    b.select_all(1);
    b.tab_mut(1).scroll = -64.;
    let selection = b.selected_paths(1);
    assert_eq!(selection.len(), 2);
    for (index, name) in ["copy.jpg", "drag.jpg", "move.jpg"].into_iter().enumerate() {
        b.select(0, index, false, false);
        let id = if index == 0 {
            engine.copy(b.selected_paths(0), right.clone())
        } else {
            let items = b.drag_items(0, &left.join(name));
            let paths = items.into_iter().map(|item| item.0).collect();
            if name == "drag.jpg" {
                engine.copy(paths, right.clone())
            } else {
                engine.move_items(paths, right.clone())
            }
        }
        .unwrap();
        b.expect_output(1, &id);
        let start = Instant::now();
        while engine.has_active() {
            assert!(start.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(5));
        }
        let task = engine.tasks().into_iter().find(|t| t.id == id).unwrap();
        assert_eq!(task.status, "done", "{:?}", task.errors);
        assert_eq!(fs::read(right.join(name)).unwrap(), name.as_bytes());
        if name != "move.jpg" {
            assert!(task.output.is_some());
            assert_eq!(fs::read(left.join(name)).unwrap(), name.as_bytes());
        } else {
            assert!(!left.join(name).exists());
        }
        b.refresh();
        settle(&mut b);
        assert!(b.tab(1).output_task.is_none());
        assert_eq!(b.active_pane, 0);
        assert_eq!(b.selected_paths(1), selection);
        assert_eq!(b.tab(1).scroll, -64.);
    }
    b.focus(1);
    b.expect_output(1, "local");
    assert_eq!(b.tab(1).output_task.as_deref(), Some("local"));
    b.clear_selection(1);
    b.focus(0);
    b.expect_output(1, "empty");
    assert_eq!(b.tab(1).output_task.as_deref(), Some("empty"));
    b.refresh();
    b.select_all(1);
    b.expect_output(1, "queued");
    assert!(b.tab(1).output_task.is_none());
    settle(&mut b);
    assert_eq!(b.selected_paths(1).len(), 5);
}

#[test]
fn reveal_waits_for_the_right_tab_and_respects_manual_selection() {
    let root = tempdir().unwrap();
    let folder = root.path().join("folder");
    fs::create_dir(&folder).unwrap();
    let file = folder.join("result");
    fs::write(&file, "untouched").unwrap();
    let mut b = Browser::new(root.path().to_owned());
    b.toggle_split();
    settle(&mut b);
    b.select(1, 0, false, false);
    b.reveal_result(0, &file);
    b.focus(1);
    assert!(b.selected_paths(0).is_empty());
    settle(&mut b);
    assert_eq!(b.finish_reveal(0), Some(Ok(0)));
    assert_eq!(b.active_pane, 1);
    assert_eq!(b.selected_paths(1), [folder]);
    assert_eq!(b.selected_paths(0), std::slice::from_ref(&file));
    b.reveal_result(0, &file);
    b.clear_selection(0);
    assert!(b.finish_reveal(0).is_none());
    assert!(b.selected_paths(0).is_empty());
    b.set_filter(0, "absent".into());
    b.reveal_result(0, &file);
    settle(&mut b);
    assert_eq!(b.finish_reveal(0), Some(Ok(0)));
    assert_eq!(b.panes[0].tabs[1].filter, "absent");
    assert_eq!(fs::read(file).unwrap(), b"untouched");
}

#[test]
fn restored_selection_must_be_complete_before_drag_or_submission() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    for i in 0..3 {
        fs::write(path.join(format!("{i}.txt")), b"original").unwrap();
    }
    let mut b = Browser::new(path.to_owned());
    settle(&mut b);
    b.select_all(0);
    // Supply the first search batch deterministically, without racing the worker.
    let key = b.tab(0).query(false);
    b.refresh();
    b.directories.limit_rows(&key, 1);
    b.update_rows(0);
    let first = path.join("0.txt");
    assert!(b.tab(0).restoring_selection());
    assert_eq!(b.tab(0).selected.len(), 3);
    assert!(b.selected_paths(0).is_empty());
    assert!(b.selected_items(0).is_empty());
    assert!(b.drag_items(0, &first).is_empty());
    settle(&mut b);
    assert_eq!(b.selected_paths(0).len(), 3);
    b.refresh();
    b.directories.limit_rows(&key, 1);
    b.update_rows(0);
    b.select(0, 0, false, false);
    settle(&mut b);
    assert_eq!(b.selected_paths(0), [first]);
}

#[test]
fn retry_missing_directory_resubscribes_to_external_writes() {
    let temp = tempdir().unwrap();
    let dir = temp.path().join("offline");
    let mut b = Browser::new(dir.clone());
    until(&mut b, |b| b.tab(0).unavailable);
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("one"), b"1").unwrap();
    b.refresh();
    settle(&mut b);
    assert!(b.tab(0).watching);
    fs::write(dir.join("two"), b"2").unwrap();
    until(&mut b, |b| b.entries(0).len() == 2);
    assert_eq!(names(&b, 0), ["one", "two"]);
}

#[test]
fn reveal_follows_swaps_and_rejects_replacements_without_refreshing_unrelated_search() {
    let root = tempdir().unwrap();
    let left = root.path().join("left");
    let right = root.path().join("right");
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    fs::write(left.join("one"), b"two").unwrap();
    fs::write(left.join("two"), b"one").unwrap();
    fs::write(right.join("keep.txt"), b"other").unwrap();
    let mut b = Browser::new(left.clone());
    b.toggle_split();
    b.go(1, right);
    b.search_with(
        1,
        Search::new(SearchFields {
            query: ".txt".into(),
            exhaustive: true,
            ..Default::default()
        })
        .unwrap(),
    );
    settle(&mut b);
    let shared = b.entries(1)[0].clone();
    let change = |a: &str, to: Option<&str>| filepace_engine::FileChange {
        from: left.join(a).to_string_lossy().into_owned(),
        to: to.map(|b| left.join(b).to_string_lossy().into_owned()),
        kind: "rename".into(),
    };
    b.reveal_result(0, &left.join("one"));
    b.reconcile(&[Arc::new(Changes::new(vec![
        change("one", Some("two")),
        change("two", Some("one")),
    ]))]);
    assert!(!b.tab(1).loading);
    settle(&mut b);
    assert!(b.finish_reveal(0).unwrap().is_ok());
    assert_eq!(fs::read(&b.selected_paths(0)[0]).unwrap(), b"one");
    assert!(Arc::ptr_eq(&shared, &b.entries(1)[0]));
    b.reveal_result(0, &left.join("one"));
    b.reconcile(&[Arc::new(Changes::new(vec![change("one", None)]))]);
    settle(&mut b);
    assert!(b.finish_reveal(0).unwrap().is_err());
    assert!(b.selected_paths(0).is_empty());
}

#[test]
fn reactivated_search_never_publishes_a_partial_selection() {
    let root = tempdir().unwrap();
    let peer = tempdir().unwrap();
    for i in 0..3000 {
        fs::write(root.path().join(format!("file-{i:04}.txt")), []).unwrap();
    }
    let mut b = Browser::new(root.path().to_owned());
    b.search_with(
        0,
        Search::new(SearchFields {
            query: ".txt".into(),
            exhaustive: true,
            ..Default::default()
        })
        .unwrap(),
    );
    settle(&mut b);
    b.select_all(0);
    let expected = b.selected_paths(0);
    assert_eq!(expected.len(), 3000);
    b.new_tab(0, peer.path().to_owned());
    b.activate_tab(0, 0);
    assert!(b.tab(0).restoring_selection());
    assert!(b.selected_paths(0).is_empty());
    until(&mut b, |b| {
        if b.tab(0).loading {
            assert!(matches!(b.selected_paths(0).len(), 0 | 3000));
            false
        } else {
            true
        }
    });
    assert_eq!(b.selected_paths(0), expected);
    b.activate_tab(0, 1);
    fs::remove_file(&expected[0]).unwrap();
    b.activate_tab(0, 0);
    assert!(b.selected_paths(0).is_empty());
    settle(&mut b);
    assert_eq!(b.selected_paths(0), &expected[1..]);
}

#[test]
fn shift_ranges_cross_the_anchor_and_rebuild_after_toggle_or_sort() {
    let root = tempdir().unwrap();
    for i in 0..9 {
        fs::write(root.path().join(format!("{i}.jpg")), []).unwrap();
    }
    fs::create_dir(root.path().join("folder")).unwrap();
    let mut b = Browser::new(root.path().to_owned());
    settle(&mut b);
    let count = b.entries(0).len();
    for anchor in 0..count {
        for old in 0..count {
            for next in 0..count {
                b.select(0, anchor, false, false);
                b.select(0, old, true, false);
                b.select(0, next, true, false);
                let range = &b.entries(0)[anchor.min(next)..=anchor.max(next)];
                let expected = range.iter().map(|r| r.path.clone()).collect::<Vec<_>>();
                assert_eq!(b.selected_paths(0), expected);
                assert_eq!(b.lead(0), Some(next));
            }
        }
    }
    b.select_all(0);
    b.select(0, 6, false, true);
    b.step(0, -1, true);
    assert_eq!(b.tab(0).selected.len(), 2);
    b.select(0, 0, true, false);
    b.sort_by(0, Sort::Name);
    // The directory stayed first, but file 5 is now at index 4.
    b.step(0, 1, true);
    assert_eq!(
        b.selected_paths(0),
        ["8.jpg", "7.jpg", "6.jpg", "5.jpg"].map(|s| root.path().join(s))
    );
}

#[test]
fn a_grid_drag_checks_holes_even_when_its_endpoints_suggest_a_full_range() {
    let dir = tempdir().unwrap();
    for i in 0..15 {
        fs::write(dir.path().join(format!("photo-{i:02}")), []).unwrap();
    }
    let mut b = Browser::new(dir.path().to_owned());
    settle(&mut b);
    // Three columns selected from right to left across three five-wide rows.
    // Nine hits, but the first and last indices (3 and 11) miss both edges.
    let hits = [3, 2, 1, 8, 7, 6, 13, 12, 11];
    let paths = |indices: &[usize]| {
        indices
            .iter()
            .map(|i| dir.path().join(format!("photo-{i:02}")))
            .collect::<Vec<_>>()
    };
    b.select_box(0, hits.into_iter(), false);
    let visible = paths(&[1, 2, 3, 6, 7, 8, 11, 12, 13]);
    assert_eq!(b.selected_paths(0), visible);
    let dragged = b.drag_items(0, &visible[0]);
    assert_eq!(
        dragged.into_iter().map(|(p, _)| p).collect::<Vec<_>>(),
        visible
    );
    b.select(0, 9, true, false);
    assert_eq!(b.selected_paths(0), paths(&[3, 4, 5, 6, 7, 8, 9]));
    b.select_box(0, hits.into_iter(), false);
    for i in [0, 14, 1, 13] {
        b.select(0, i, false, true);
    }
    assert_eq!(b.selected_paths(0), paths(&[0, 2, 3, 6, 7, 8, 11, 12, 14]));
    b.sort_by(0, Sort::Name);
    b.select_box(0, [0, 1, 7].into_iter(), true);
    assert_eq!(b.selected_paths(0), paths(&[13, 12, 11, 8, 6, 3, 2, 0]));
}

#[test]
fn box_selection_preserves_drag_order_and_shift_anchor() {
    let dir = tempdir().unwrap();
    for name in ["a", "b", "c", "d", "e"] {
        fs::write(dir.path().join(name), name).unwrap();
    }
    let mut browser = Browser::new(dir.path().to_owned());
    settle(&mut browser);
    browser.select_box(0, [4, 3, 1, 0].into_iter(), false);
    assert_eq!(browser.lead(0), Some(0));
    let ordered = |names: &[&str]| names.iter().map(|s| dir.path().join(s)).collect::<Vec<_>>();
    assert_eq!(browser.selected_paths(0), ordered(&["a", "b", "d", "e"]));
    browser.select(0, 2, true, false);
    assert_eq!(browser.selected_paths(0), ordered(&["c", "d", "e"]));
    browser.select_box(0, 1..4, true);
    assert_eq!(browser.selected_paths(0), ordered(&["b", "e"]));
    browser.select_box(0, 0..0, false);
    assert!(browser.selected_paths(0).is_empty());
    assert!(browser.lead(0).is_none());
}

#[test]
fn going_up_reselects_child_and_restores_parent_offset() {
    let dir = tempdir().unwrap();
    let child = dir.path().join("项目");
    fs::create_dir(&child).unwrap();
    let mut b = Browser::new(dir.path().into());
    settle(&mut b);
    b.tab_mut(0).scroll = -210.;
    b.go(0, child.clone());
    settle(&mut b);
    b.up(0);
    settle(&mut b);
    assert_eq!(b.tab(0).scroll, -210.);
    assert_eq!(b.finish_reveal(0), Some(Ok(0)));
    assert_eq!(b.selected_paths(0), [child]);
}

#[test]
fn reverse_name_order_preserves_folder_groups_and_shift_anchor() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    for name in ["a", "b"] {
        fs::create_dir(dir.join(name)).unwrap();
    }
    for name in ["f1", "f10", "f2"] {
        fs::write(dir.join(name), []).unwrap();
    }
    let mut b = Browser::new(dir.to_owned());
    settle(&mut b);
    b.select(0, 1, false, false);
    b.select(0, 3, true, false);
    b.sort_by(0, Sort::Name);
    assert_eq!(names(&b, 0), ["b", "a", "f10", "f2", "f1"]);
    assert_eq!(b.lead(0), Some(3));
    b.select(0, 2, true, false);
    assert_eq!(b.selected_paths(0), ["b", "a", "f10"].map(|s| dir.join(s)));
    b.sort_by(0, Sort::Name);
    assert_eq!(b.lead(0), Some(4));
}

#[test]
fn compact_history_follows_moves_undo_and_filter_cancel() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let data = dir.join("data");
    let peer = dir.join("peer");
    fs::create_dir(&data).unwrap();
    fs::create_dir(&peer).unwrap();
    for i in 0..150 {
        fs::write(data.join(format!("项目{i}")), []).unwrap();
    }
    let mut b = Browser::new(data.clone());
    settle(&mut b);
    b.select_all(0);
    b.begin_filter(0, 0.);
    b.set_filter(0, "项目5".into());
    b.cancel_filter();
    assert_eq!(b.selected_paths(0).len(), 150);
    b.go(0, peer.clone());
    settle(&mut b);
    assert!(matches!(
        b.tab(0).positions[&0].selected,
        SavedSelection::Names { .. }
    ));
    let original = data.join("项目1");
    let away = peer.join("moved");
    let restored = data.join("restored");
    for (from, to) in [(&original, &away), (&away, &restored)] {
        fs::rename(from, to).unwrap();
        b.reconcile(&[Arc::new(Changes::new(vec![filepace_engine::FileChange {
            from: from.to_string_lossy().into_owned(),
            to: Some(to.to_string_lossy().into_owned()),
            kind: "move".into(),
        }]))]);
        settle(&mut b);
    }
    b.back(0);
    settle(&mut b);
    assert_eq!(b.selected_paths(0).len(), 150);
    assert!(b.tab(0).selected.contains(&restored));
    assert!(!b.tab(0).selected.contains(&original));
}

#[test]
fn history_preserves_mixed_and_non_unicode_paths() {
    let mut paths: HashSet<_> = (0..140)
        .map(|i| PathBuf::from("same").join(i.to_string()))
        .collect();
    assert!(SavedSelection::pack(&paths).is_some());
    paths.insert(PathBuf::from("other/file"));
    assert!(SavedSelection::pack(&paths).is_none());
    assert_eq!(SavedSelection::from(paths.clone()).restore(), paths);
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        paths.remove(Path::new("other/file"));
        paths.insert(Path::new("same").join(std::ffi::OsStr::from_bytes(b"x\xff")));
        assert_eq!(SavedSelection::from(paths.clone()).restore(), paths);
    }
}

#[test]
fn destination_refresh_preserves_unrelated_search_and_reloads_affected_columns() {
    let root = tempdir().unwrap();
    let source = root.path().join("left");
    let target = root.path().join("right");
    let nested = target.join("album");
    fs::create_dir(&source).unwrap();
    fs::create_dir_all(&nested).unwrap();
    fs::write(source.join("first.jpg"), b"first").unwrap();
    fs::write(source.join("second.jpg"), b"second").unwrap();
    let mut b = Browser::new(source.clone());
    b.toggle_split();
    b.go(1, target.clone());
    let photos = Search::new(SearchFields {
        query: ".jpg".into(),
        exhaustive: true,
        ..Default::default()
    })
    .unwrap();
    b.search_with(0, photos.clone());
    settle(&mut b);
    b.select_all(0);
    b.tab_mut(0).scroll = 87.;
    let version = b.row_version(0);
    let original = b.entries(0)[1].clone();
    b.set_columns([None, None, None, Some(nested.clone())]);
    until(&mut b, |b| !b.column(3).loading);
    fs::write(nested.join("first.jpg"), b"first").unwrap();
    b.refresh_destinations(&[&target.canonicalize().unwrap()]);
    assert!(!b.tab(0).loading && b.tab(1).loading && b.column(3).loading);
    until(&mut b, |b| !b.column(3).loading && !b.tab(1).loading);
    assert_eq!(b.column(3).entries[0].name, "first.jpg");
    assert_eq!(b.row_version(0), version);
    assert!(Arc::ptr_eq(&b.entries(0)[1], &original));
    assert_eq!(b.tab(0).scroll, 87.);
    assert_eq!(b.selected_paths(0).len(), 2);
    b.go(0, root.path().into());
    b.search_with(0, photos);
    b.go(1, nested.clone());
    settle(&mut b);
    assert_eq!(b.entries(0).len(), 3);
    fs::write(nested.join("second.jpg"), b"second").unwrap();
    b.refresh_destinations(&[&target]);
    assert!(b.tab(0).loading && b.tab(1).loading);
    settle(&mut b);
    assert_eq!(b.entries(0).len(), 4);
    assert_eq!(names(&b, 1), ["first.jpg", "second.jpg"]);
}

#[cfg(unix)]
#[test]
fn destination_refresh_resolves_aliases_and_drops_stale_idle_lists() {
    let root = tempdir().unwrap();
    let dest = root.path().join("target");
    let alias = root.path().join("via-link");
    let other = root.path().join("unrelated");
    fs::create_dir(&dest).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(dest.join("old"), []).unwrap();
    std::os::unix::fs::symlink(&dest, &alias).unwrap();
    let mut b = Browser::new(alias);
    settle(&mut b);
    let actual = dest.canonicalize().unwrap();
    b.refresh_destinations(&[&actual]);
    assert!(b.tab(0).loading);
    settle(&mut b);
    b.go(0, other);
    settle(&mut b);
    let version = b.row_version(0);
    fs::remove_file(dest.join("old")).unwrap();
    fs::write(dest.join("new"), []).unwrap();
    b.refresh_destinations(&[&actual]);
    assert_eq!(b.row_version(0), version);
    b.back(0);
    assert!(
        b.entries(0).is_empty(),
        "the removed path cannot be actionable"
    );
    settle(&mut b);
    assert_eq!(names(&b, 0), ["new"]);
}

/// Compare both refresh policies on identical, already loaded directories.
/// This measures model completion including polling, not transfer or drawing.
#[test]
#[ignore = "compares copy refresh policies with 100,000 temporary files"]
fn benchmark_copy_refresh() {
    let root = tempdir().unwrap();
    let left = root.path().join("left");
    let right = root.path().join("right");
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    const COUNT: usize = 100_000;
    for n in 0..COUNT {
        fs::write(left.join(format!("相片-{n:05}.jpg")), []).unwrap();
    }
    fs::write(right.join("相片-00000.jpg"), []).unwrap();
    let mut b = Browser::new(left);
    b.toggle_split();
    b.go(1, right.clone());
    settle(&mut b);
    b.select_all(0);
    let destination = right.canonicalize().unwrap();
    let mut all = Vec::new();
    let mut scoped = Vec::new();
    for round in 0..5 {
        for targeted in [round % 2 == 1, round % 2 == 0] {
            let version = b.row_version(0);
            let start = Instant::now();
            if targeted {
                b.refresh_destinations(&[&destination]);
            } else {
                b.refresh();
            }
            assert!(b.tab(1).loading);
            settle(&mut b);
            let elapsed = start.elapsed();
            assert_eq!(b.row_version(0) == version, targeted);
            assert_eq!(b.tab(0).selected.len(), COUNT);
            assert_eq!(b.entries(1).len(), 1);
            if targeted {
                scoped.push(elapsed);
            } else {
                all.push(elapsed);
            }
        }
    }
    all.sort();
    scoped.sort();
    eprintln!("copy refresh, {COUNT} selected, all panes {all:?}, destination only {scoped:?}");
    // Time only the synchronous change notification, before polling for
    // the refreshed directory. Keep the same 100,000 selected paths.
    let mut renamed = Vec::new();
    let mut old = b.tab(0).path.join("相片-50000.jpg");
    let mut new = b.tab(0).path.join("相片-50000b.jpg");
    for _ in 0..7 {
        fs::rename(&old, &new).unwrap();
        let change = Arc::new(Changes::new(vec![filepace_engine::FileChange {
            from: old.to_string_lossy().into_owned(),
            to: Some(new.to_string_lossy().into_owned()),
            kind: "rename".into(),
        }]));
        let now = Instant::now();
        b.reconcile(&[change]);
        renamed.push(now.elapsed());
        assert!(b.tab(0).restoring_selection());
        assert!(b.selected_paths(0).is_empty());
        settle(&mut b);
        assert_eq!(b.tab(0).selected.len(), COUNT);
        assert!(!b.tab(0).selected.contains(&old));
        assert!(b.tab(0).selected.contains(&new));
        std::mem::swap(&mut old, &mut new);
    }
    renamed.sort();
    eprintln!("apply a single same-directory rename, {COUNT} selected {renamed:?}");
}

#[test]
fn locating_a_result_preserves_the_batch_in_its_original_tab() {
    let root = tempdir().unwrap();
    let path = root.path();
    for name in ["a.jpg", "b.jpg", "c.jpg"] {
        fs::write(path.join(name), name).unwrap();
    }
    let mut b = Browser::new(path.to_owned());
    b.toggle_split();
    settle(&mut b);
    b.select_box(0, 0..2, false);
    b.select_all(1);
    b.tab_mut(0).scroll = 56.;
    let peer_version = b.row_version(1);
    let result = path.join("c.jpg");
    b.reveal_result(0, &result);
    assert_eq!(b.panes[0].tabs.len(), 2);
    assert_eq!(b.finish_reveal(0), Some(Ok(2)));
    assert_eq!(b.selected_paths(0), std::slice::from_ref(&result));
    assert_eq!(b.row_version(1), peer_version);
    assert_eq!(b.selected_paths(1).len(), 3);
    b.activate_tab(0, 0);
    assert_eq!(
        b.selected_paths(0),
        [path.join("a.jpg"), path.join("b.jpg")]
    );
    assert_eq!(b.tab(0).scroll, 56.);
    b.activate_tab(0, 1);
    b.reveal_result(0, &result.canonicalize().unwrap());
    assert_eq!(b.panes[0].tabs.len(), 2, "reuse a plain one-item tab");
    assert_eq!(b.finish_reveal(0), Some(Ok(2)));
    assert_eq!(b.selected_paths(0), [result]);
}

#[cfg(unix)]
#[test]
fn locating_a_resolved_file_reuses_its_directory_alias() {
    let root = tempdir().unwrap();
    let folder = root.path().join("photos");
    let alias = root.path().join("alias");
    let other = root.path().join("other");
    fs::create_dir(&folder).unwrap();
    fs::create_dir(&other).unwrap();
    std::os::unix::fs::symlink(&folder, &alias).unwrap();
    for dir in [&folder, &other] {
        fs::write(dir.join("a.jpg"), b"photo").unwrap();
    }
    let mut b = Browser::new(alias.clone());
    settle(&mut b);
    let target = folder.join("a.jpg").canonicalize().unwrap();
    b.reveal_result(0, &target);
    assert_eq!(b.panes[0].tabs.len(), 1);
    assert_eq!(b.finish_reveal(0), Some(Ok(0)));
    assert_eq!(b.selected_paths(0), [alias.join("a.jpg")]);
    b.reveal_output(0, &target);
    assert_eq!(b.finish_reveal(0), Some(Ok(0)));
    b.reveal_result(0, &other.join("a.jpg").canonicalize().unwrap());
    assert_eq!(b.panes[0].tabs.len(), 2);
    settle(&mut b);
    assert_eq!(b.finish_reveal(0), Some(Ok(0)));
    assert_eq!(b.tab(0).path, other.canonicalize().unwrap());
}
