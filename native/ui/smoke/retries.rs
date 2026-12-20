//! Two real windows review the same failures. A single-file retry in one
//! invalidates the exact list in the other before it can submit the batch.
use super::*;
use std::fs;
mod matching;

fn filter(view: &Entity<Files>, value: &str, w: &mut Window, cx: &mut App) {
    let field = view.read(cx).input.clone();
    field.read(cx).focus_handle(cx).focus(w, cx);
    field.update(cx, |field, cx| {
        field.set_value(value, w, cx);
        cx.emit(InputEvent::Change);
    });
}

// Time actual changes to the same active field, including debounce, dispatch,
// result publication and a redraw. Use a short polling interval only here.
async fn filter_latency(handle: AnyWindowHandle, view: &Entity<Files>, cx: &mut gpui::AsyncApp) {
    use std::time::Instant;
    let mut times = Vec::new();
    for query in [
        "日", "日落-", "日落-7", "jpg", "7.J", "无", "日落", "日落-9", "8.", "6.JPG", "4.", "JPG",
    ] {
        let start = Instant::now();
        handle
            .update(cx, |_, w, cx| filter(view, query, w, cx))
            .unwrap();
        let count = loop {
            assert!(start.elapsed() < Duration::from_secs(5));
            cx.background_executor()
                .timer(Duration::from_millis(2))
                .await;
            if let Some(count) = view.read_with(cx, |v, _| v.task_ui.found_files()) {
                break count;
            }
        };
        let expected = match query {
            "日" | "日落-" | "日落" | "jpg" | "JPG" => 9,
            "无" => 0,
            _ => 1,
        };
        assert_eq!(count, expected, "{query}");
        handle.update(cx, |_, w, cx| draw(w, cx)).unwrap();
        times.push(start.elapsed());
    }
    let first = times.remove(0);
    times.sort_unstable();
    eprintln!(
        "Filepace filter to frame: first {first:?}, median {:?} over 11 edits",
        times[5]
    );
}

pub(super) async fn check(
    root: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    // The sidebar drag scenario also has a folder named 待归档.
    let root = root.join("重试核对");
    fs::create_dir(&root).unwrap();
    let left = root.join("待归档");
    let right = root.join("相片存档");
    let saved = root.join("卷暂时离线");
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    let files = [
        "落日.jpg",
        "海岛.jpg",
        "山间.jpg",
        "游船.jpg",
        "巷口.jpg",
        "回家.jpg",
    ];
    for name in files {
        fs::write(left.join(name), name).unwrap();
    }
    fs::write(right.join(files[0]), b"existing").unwrap();
    let engine = view.read_with(cx, |v, _| v.engine.clone());
    engine.clear_history();
    let job = engine
        .move_items(
            files.iter().map(|name| left.join(name)).collect(),
            right.clone(),
        )
        .unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .iter()
        .any(|t| t.id == job && t.conflict.is_some()));
    fs::rename(&right, &saved).unwrap();
    fs::create_dir(&right).unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("保留两者", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .iter()
        .any(|t| t.id == job && t.retry_count == files.len()));
    fs::remove_dir(&right).unwrap();
    fs::rename(&saved, &right).unwrap();

    let desktop = view.read_with(cx, |v, _| v.shared.clone());
    let mut state = crate::one_window(left.clone());
    state.frame = Some(profile::Frame {
        x: 80.,
        y: 100.,
        width: 780.,
        height: 500.,
        maximized: false,
        display: None,
    });
    let id = desktop.borrow_mut().register_window(&state);
    let (second, other) = cx
        .update(|app| create_window(desktop.clone(), id, state, app))
        .await
        .unwrap();
    wait_for!(cx, &other, |v| !v.browser.tab(0).loading
        && v.tasks.iter().any(|t| t.id == job));
    second
        .update(cx, |_, w, cx| {
            other.update(cx, |v, cx| v.act(Action::Tasks, w, cx));
            draw(w, cx);
            w.click(("batch-retry", 0usize), cx);
            capture("retry-batch-small.png", w, cx);
            key(platform_label("cmd-f", "ctrl-f"), w, cx);
            assert!(!other.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            w.click("batch-next", cx);
            capture("retry-batch-last.png", w, cx);
            w.click("batch-prev", cx);
            draw(w, cx);
            w.click("review-select-all", cx);
            draw(w, cx);
            assert_eq!(other.read(cx).task_ui.checked_files(), Some(0));
            assert!(w.try_find("confirm-batch-retry").is_none());
            w.click(("review-row", 1usize), cx);
            draw(w, cx);
            key("right", w, cx);
            draw(w, cx);
            w.click(("review-row", 5usize), cx);
            capture("retry-batch-checked-last.png", w, cx);
            assert_eq!(other.read(cx).task_ui.checked_files(), Some(2));
            key("left", w, cx);
            capture("retry-batch-checked-first.png", w, cx);
            assert!(w.try_find(("review-row", 1usize)).is_some());
            key(platform_label("cmd-shift-a", "ctrl-shift-a"), w, cx);
            draw(w, cx);
            assert_eq!(other.read(cx).task_ui.checked_files(), Some(0));
            key(platform_label("cmd-a", "ctrl-a"), w, cx);
            draw(w, cx);
            assert_eq!(other.read(cx).task_ui.checked_files(), Some(6));
            key("escape", w, cx);
            draw(w, cx);
            assert!(matches!(other.read(cx).panel, Panel::Tasks));
            assert!(w.try_find("confirm-batch-retry").is_none());
            w.click(("batch-retry", 0usize), cx);
            draw(w, cx);
            assert!(w.try_find("confirm-batch-retry").is_some());
            assert!(!engine.has_active());
        })
        .unwrap();

    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("unfinished", 0usize), cx);
            draw(w, cx);
            key(platform_label("cmd-f", "ctrl-f"), w, cx);
            draw(w, cx);
            assert!(view.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            w.input("不存在", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.task_ui.found_files() == Some(0));
    handle
        .update(cx, |_, w, cx| {
            capture("retry-search-empty.png", w, cx);
            assert!(w.try_find(("retry-file", 0usize)).is_none());
            assert!(w.try_find(("batch-retry", 0usize)).is_none());
            filter(view, "落日", w, cx);
            key(platform_label("cmd-f", "ctrl-f"), w, cx);
            w.input("海岛.JPG", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.task_ui.found_files() == Some(1));
    handle
        .update(cx, |_, w, cx| {
            capture("retry-search-one.png", w, cx);
            assert!(w.try_find(("batch-retry", 0usize)).is_none());
            w.click(("retry-file", 0usize), cx);
            draw(w, cx);
            w.click(("confirm-retry", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, &other, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id != job && t.status == "done"));
    second
        .update(cx, |_, w, cx| {
            capture("retry-batch-changed.png", w, cx);
            assert!(w.try_find("confirm-batch-retry").is_none());
            w.click("cancel-batch-retry", cx);
            draw(w, cx);
            key("escape", w, cx);
        })
        .unwrap();
    assert_eq!(fs::read_to_string(right.join(files[1])).unwrap(), files[1]);
    assert!(!left.join(files[1]).exists());
    wait_for!(cx, view, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id != job && t.status == "done"));
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            key("escape", w, cx);
            draw(w, cx);
            assert!(matches!(view.read(cx).panel, Panel::Tasks));
            w.click(("batch-retry", 1usize), cx);
            capture("retry-batch-review.png", w, cx);
            let position = w.find("confirm-batch-retry").bounds().center();
            w.dispatch_event(
                PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position,
                    button: MouseButton::Left,
                    click_count: 2,
                    ..Default::default()
                }),
                cx,
            );
            draw(w, cx);
            w.dispatch_event(
                PlatformInput::MouseUp(gpui::MouseUpEvent {
                    position,
                    button: MouseButton::Left,
                    click_count: 2,
                    ..Default::default()
                }),
                cx,
            );
            draw(w, cx);
            assert!(!engine.has_active());
            assert_eq!(engine.preview_retries(&job).unwrap().count(), 5);
            fs::rename(left.join(files[2]), left.join("原图")).unwrap();
            fs::write(left.join(files[2]), b"changed").unwrap();
            w.click("confirm-batch-retry", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id != job && t.conflict.is_some()));
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("保留两者", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id != job && t.status == "error"));
    handle
        .update(cx, |_, w, cx| {
            let t = &view.read(cx).tasks[0];
            assert_eq!((t.completed, t.unfinished_count, t.error_count), (4, 1, 1));
            draw(w, cx);
            w.click(("unfinished", 0usize), cx);
            capture("retry-batch-result.png", w, cx);
            assert!(w.try_find(("retry-file", 0usize)).is_none());
            key("escape", w, cx);
        })
        .unwrap();
    assert_eq!(fs::read(right.join(files[0])).unwrap(), b"existing");
    assert_eq!(
        fs::read_to_string(right.join("落日 (2).jpg")).unwrap(),
        files[0]
    );
    assert!(!left.join(files[0]).exists());
    assert_eq!(fs::read(left.join(files[2])).unwrap(), b"changed");
    assert_eq!(fs::read_to_string(left.join("原图")).unwrap(), files[2]);
    assert!(!right.join(files[2]).exists());
    for name in &files[3..] {
        assert_eq!(fs::read_to_string(right.join(name)).unwrap(), *name);
        assert!(!left.join(name).exists());
    }
    assert_eq!(fs::read_dir(&right).unwrap().count(), 6);
    assert_eq!(fs::read_dir(&left).unwrap().count(), 2);

    // Missing item seven is beyond the first page. The unfinished filter
    // should land directly on its explanation and offer no automatic retry.
    engine.clear_history();
    let sources = (1..=9)
        .map(|i| left.join(format!("日落-{i}.jpg")))
        .collect::<Vec<_>>();
    for (i, file) in sources.iter().enumerate() {
        if i != 6 {
            fs::write(file, [i as u8]).unwrap();
        }
    }
    let missing = engine.move_items(sources.clone(), right.clone()).unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id == missing && t.failed_check == Some(6)));
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| v.act(Action::Tasks, w, cx));
            draw(w, cx);
            w.click(("unfinished", 0usize), cx);
            capture("retry-preflight.png", w, cx);
            assert!(w.try_find(("results-prev", 0usize)).is_some());
            assert!(w.try_find(("results-next", 0usize)).is_none());
            assert!(w.try_find(("retry-file", 1usize)).is_none());
            filter(view, ".JPG", w, cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.task_ui.found_files() == Some(9));
    if std::env::var_os("FILEPACE_SMOKE_BENCH_FILTER").is_some() {
        filter_latency(handle, view, cx).await;
    }
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert!(w.try_find(("results-prev", 0usize)).is_none());
            w.click(("results-next", 0usize), cx);
            draw(w, cx);
            assert!(w.try_find(("results-prev", 0usize)).is_some());
            assert_eq!(view.read(cx).task_ui.found_files(), Some(9));
            filter(view, "日落-7", w, cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.task_ui.found_files() == Some(1));
    handle
        .update(cx, |_, w, cx| {
            capture("retry-search-failed.png", w, cx);
            assert!(w.try_find(("results-prev", 0usize)).is_none());
            key("escape", w, cx);
            draw(w, cx);
            assert!(w.try_find(("results-prev", 0usize)).is_some());
            filter(view, "日落", w, cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.task_ui.found_files() == Some(9));
    // A different window can clear history with the search field focused.
    engine.clear_history();
    wait_for!(cx, view, |v| v.tasks.is_empty());
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(view.read(cx).task_ui.found_files(), None);
            key("escape", w, cx);
            draw(w, cx);
            assert!(matches!(view.read(cx).panel, Panel::None));
        })
        .unwrap();
    for (i, path) in sources.iter().enumerate() {
        if i != 6 {
            assert_eq!(fs::read(path).unwrap(), [i as u8]);
        }
        assert!(!right.join(path.file_name().unwrap()).exists());
    }
    matching::check(&left, &right, handle, view, second, &other, cx).await;
    remaining(&left, &right, handle, view, second, &other, cx).await;
    selected_copies(&left, &right, handle, view, cx).await;
}

async fn selected_copies(
    left: &Path,
    right: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let engine = view.read_with(cx, |v, _| v.engine.clone());
    let paths = (1..=7)
        .map(|i| {
            let file = left.join(format!("复验-{i}.jpg"));
            fs::write(&file, [i]).unwrap();
            file
        })
        .collect::<Vec<_>>();
    fs::write(right.join("复验-1.jpg"), b"old").unwrap();
    let id = engine.copy(paths.clone(), right.to_owned()).unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id == id && t.conflict.is_some()));
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| v.act(Action::Tasks, w, cx));
            draw(w, cx);
            w.click(("取消任务", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.tasks[0].remaining_count == 7);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("review-remaining", 0usize), cx);
            draw(w, cx);
            w.click("review-select-all", cx);
            draw(w, cx);
            assert!(w.try_find("confirm-batch-retry").is_none());
            w.click(("review-row", 1usize), cx);
            key("right", w, cx);
            draw(w, cx);
            w.click(("review-row", 6usize), cx);
            capture("remaining-picks.png", w, cx);
            assert_eq!(view.read(cx).task_ui.checked_files(), Some(2));
            w.click("confirm-batch-retry", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.tasks[0].id != id
        && v.tasks[0].status == "done");
    let rest = engine.preview_remaining(&id).unwrap();
    assert!(
        rest.sources()
            .eq([0, 2, 3, 4, 5].map(|i: usize| paths[i].as_path()))
    );
    for (i, path) in paths.iter().enumerate() {
        let file = right.join(path.file_name().unwrap());
        let bytes = [i as u8 + 1];
        assert_eq!(fs::read(path).unwrap(), bytes);
        match i {
            0 => assert_eq!(fs::read(file).unwrap(), b"old"),
            1 | 6 => assert_eq!(fs::read(file).unwrap(), bytes),
            _ => assert!(!file.exists()),
        }
    }
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("review-remaining", 1usize), cx);
            capture("remaining-rest.png", w, cx);
            assert_eq!(view.read(cx).task_ui.checked_files(), Some(5));
            key("escape", w, cx);
            draw(w, cx);
            key("escape", w, cx);
        })
        .unwrap();
    engine.clear_history();
}

async fn remaining(
    left: &Path,
    right: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    second: AnyWindowHandle,
    other: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let engine = view.read_with(cx, |v, _| v.engine.clone());
    let files = ["完成.jpg", "跳过.jpg", "重名.jpg", "变更.jpg", "空.jpg"];
    let paths = files.map(|name| left.join(name));
    for (i, path) in paths.iter().enumerate() {
        fs::write(path, if i == 4 { "" } else { files[i] }).unwrap();
    }
    for name in &files[1..=2] {
        fs::write(right.join(name), b"old").unwrap();
    }
    let id = engine.move_items(paths.to_vec(), right.to_owned()).unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id == id && t.conflict.is_some()));
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| v.act(Action::Tasks, w, cx));
            draw(w, cx);
            w.click(("跳过", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.tasks[0]
        .conflict
        .as_ref()
        .is_some_and(|c| c.destination.ends_with(files[2])));
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("取消任务", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.tasks[0].remaining_count == 3);
    wait_for!(cx, other, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id == id && t.remaining_count == 3));
    second
        .update(cx, |_, w, cx| {
            other.update(cx, |v, cx| v.act(Action::Tasks, w, cx));
            capture("remaining-list-small.png", w, cx);
            w.click(("review-remaining", 0usize), cx);
            capture("remaining-review-small.png", w, cx);
            key("escape", w, cx);
            draw(w, cx);
            assert!(w.try_find("confirm-batch-retry").is_none());
            assert!(!engine.has_active());
            w.click(("review-remaining", 0usize), cx);
            draw(w, cx);
            assert!(w.try_find("confirm-batch-retry").is_some());
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("unfinished", 0usize), cx);
            capture("remaining-before.png", w, cx);
            w.click(("review-remaining", 0usize), cx);
            capture("remaining-review.png", w, cx);
            fs::rename(&paths[3], left.join("保存原件")).unwrap();
            fs::write(&paths[3], b"changed").unwrap();
            w.click("confirm-batch-retry", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.tasks[0].id != id
        && v.tasks[0].conflict.is_some());
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("保留两者", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.tasks[0].status == "error");
    wait_for!(cx, other, |v| v.tasks[0].status == "error");
    second
        .update(cx, |_, w, cx| {
            capture("remaining-stale.png", w, cx);
            assert!(w.try_find("confirm-batch-retry").is_none());
            w.click("cancel-batch-retry", cx);
            draw(w, cx);
            w.click(("review-move-undo", 0usize), cx);
            capture("move-undo-small.png", w, cx);
            assert!(w.try_find("confirm-move-undo").is_some());
            key("escape", w, cx);
            draw(w, cx);
            assert!(w.try_find("confirm-move-undo").is_none());
            w.click(("review-move-undo", 0usize), cx);
            draw(w, cx);
            assert!(!engine.has_active());
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            let t = &view.read(cx).tasks[0];
            assert_eq!((t.completed, t.transfer_count, t.error_count), (2, 3, 1));
            draw(w, cx);
            w.click(("all-results", 0usize), cx);
            capture("remaining-after.png", w, cx);
            assert!(w.try_find(("review-remaining", 1usize)).is_none());
            w.click(("all-results", 0usize), cx);
            draw(w, cx);
            w.click(("unfinished", 1usize), cx);
            capture("remaining-follow-up.png", w, cx);
            assert!(w.try_find(("later-target", 10usize)).is_none());
            assert!(w.try_find(("result-source", 11usize)).is_none());
            assert!(w.try_find(("result-source", 12usize)).is_some());
            assert!(w.try_find(("later-target", 12usize)).is_none());
            assert!(w.try_find(("later-target", 13usize)).is_some());
            w.click(("later-target", 11usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(v.browser.active_pane).loading
        && matches!(v.panel, Panel::None));
    handle
        .update(cx, |_, w, cx| {
            capture("remaining-located.png", w, cx);
            view.update(cx, |v, cx| {
                let side = v.browser.active_pane;
                assert_eq!(
                    v.browser
                        .single_entry(side)
                        .unwrap()
                        .path
                        .canonicalize()
                        .unwrap(),
                    right.join("重名 (2).jpg").canonicalize().unwrap()
                );
                let pane = &v.browser.panes[side];
                assert!(pane.tabs.len() > 1);
                v.act(Action::CloseTab(pane.active), w, cx);
            });
        })
        .unwrap();
    assert_eq!(fs::read(right.join(files[0])).unwrap(), files[0].as_bytes());
    assert_eq!(fs::read(&paths[1]).unwrap(), files[1].as_bytes());
    for name in &files[1..=2] {
        assert_eq!(fs::read(right.join(name)).unwrap(), b"old");
    }
    assert_eq!(
        fs::read(right.join("重名 (2).jpg")).unwrap(),
        files[2].as_bytes()
    );
    assert_eq!(fs::read(&paths[3]).unwrap(), b"changed");
    assert_eq!(
        fs::read(left.join("保存原件")).unwrap(),
        files[3].as_bytes()
    );
    assert!(!right.join(files[3]).exists());
    assert!(fs::read(right.join(files[4])).unwrap().is_empty());
    for i in [0, 2, 4] {
        assert!(!paths[i].exists());
    }
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| v.act(Action::Tasks, w, cx));
            draw(w, cx);
            assert!(w.try_find(("review-move-undo", 1usize)).is_none());
            w.click(("review-move-undo", 0usize), cx);
            capture("move-undo-review.png", w, cx);
            w.click("confirm-move-undo", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.kind == "undo" && t.status == "done"));
    wait_for!(cx, other, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.kind == "undo" && t.status == "done"));
    second
        .update(cx, |_, w, cx| {
            capture("move-undo-stale.png", w, cx);
            assert!(w.try_find("confirm-move-undo").is_none());
            w.click("cancel-batch-retry", cx);
            draw(w, cx);
            other.update(cx, |v, cx| assert!(v.allow_close(cx)));
            w.remove_window();
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(
                view.read(cx).tasks[1].move_undo,
                filepace_engine::MoveUndo::Undone
            );
            w.click(("unfinished", 2usize), cx);
            capture("move-undo-history.png", w, cx);
            assert!(w.try_find(("result-source", 21usize)).is_some());
            assert!(w.try_find(("later-target", 21usize)).is_none());
            assert!(w.try_find(("review-move-undo", 1usize)).is_none());
            key("escape", w, cx);
        })
        .unwrap();
    assert_eq!(fs::read(right.join(files[0])).unwrap(), files[0].as_bytes());
    assert_eq!(fs::read(right.join(files[2])).unwrap(), b"old");
    assert_eq!(fs::read(&paths[2]).unwrap(), files[2].as_bytes());
    assert!(fs::read(&paths[4]).unwrap().is_empty());
    assert!(!right.join("重名 (2).jpg").exists());
    assert!(!right.join(files[4]).exists());
    assert_eq!(fs::read(&paths[3]).unwrap(), b"changed");
    engine.clear_history();
}
