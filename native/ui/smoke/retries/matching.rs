//! A failed prefix and a cancelled suffix share a filename filter. Submit
//! one group from the large window while the smaller one has its own review.
use super::*;

pub(super) async fn check(
    left: &Path,
    right: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    second: AnyWindowHandle,
    other: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let engine = view.read_with(cx, |v, _| v.engine.clone());
    let root = view.read_with(cx, |v, _| v.shared.borrow().dir.clone());
    assert!(left.starts_with(&root));
    let names = [
        "蓝天.jpg",
        "蓝海.jpg",
        "红花.jpg",
        "蓝鲸.jpg",
        "蓝花.jpg",
        "沙滩.jpg",
        "蓝莓.jpg",
        "蓝河.jpg",
    ];
    let paths = names.map(|n| left.join(n));
    for (i, file) in paths.iter().enumerate() {
        fs::write(file, [i as u8]).unwrap();
    }
    for i in [1, 5] {
        fs::write(right.join(names[i]), b"old").unwrap();
    }
    let id = engine.move_items(paths.to_vec(), right.to_owned()).unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id == id && t.conflict.is_some()));
    // Temporarily interrupt journal creation in this disposable profile.
    let log = root.join("transfer-recovery");
    let saved = root.join("临时离线");
    fs::rename(&log, &saved).unwrap();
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
        .is_some_and(|c| c.destination.ends_with(names[5])));
    fs::rename(&saved, &log).unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("取消任务", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.tasks[0].remaining_count == 3
        && v.tasks[0].retry_count == 3);
    wait_for!(cx, other, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id == id && t.remaining_count == 3));
    for (window, files) in [(handle, view), (second, other)] {
        window
            .update(cx, |_, w, cx| {
                if !matches!(files.read(cx).panel, Panel::Tasks) {
                    files.update(cx, |v, cx| v.act(Action::Tasks, w, cx));
                }
                draw(w, cx);
                assert!(w.try_find(("review-remaining", 0usize)).is_some());
                assert!(w.try_find(("batch-retry", 0usize)).is_some());
                w.click(("unfinished", 0usize), cx);
                draw(w, cx);
                filter(files, "蓝", w, cx);
            })
            .unwrap();
        wait_for!(cx, files, |v| v.task_ui.found_files() == Some(5));
    }
    second
        .update(cx, |_, w, cx| {
            capture("matching-small.png", w, cx);
            assert!(w.try_find(("review-remaining", 0usize)).is_none());
            assert!(w.try_find(("batch-retry", 0usize)).is_none());
            w.click(("matching-remaining", 0usize), cx);
            capture("matching-remaining-small.png", w, cx);
            assert_eq!(other.read(cx).task_ui.checked_files(), Some(2));
            key("escape", w, cx);
            draw(w, cx);
            assert_eq!(other.read(cx).task_ui.found_files(), Some(5));
            w.click(("matching-retry", 0usize), cx);
            draw(w, cx);
            assert!(w.try_find("confirm-batch-retry").is_some());
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            capture("matching-list.png", w, cx);
            w.click(("matching-retry", 0usize), cx);
            draw(w, cx);
            key(platform_label("cmd-shift-a", "ctrl-shift-a"), w, cx);
            draw(w, cx);
            assert_eq!(view.read(cx).task_ui.checked_files(), Some(0));
            key(platform_label("cmd-a", "ctrl-a"), w, cx);
            capture("matching-failures.png", w, cx);
            assert_eq!(view.read(cx).task_ui.checked_files(), Some(2));
            w.click("confirm-batch-retry", cx);
        })
        .unwrap();
    wait_for!(cx, other, |v| v.tasks[0].id != id
        && v.tasks[0].status == "done"
        && v.task_ui.found_files() == Some(5));
    second
        .update(cx, |_, w, cx| {
            capture("matching-stale.png", w, cx);
            assert!(w.try_find("confirm-batch-retry").is_none());
            key("escape", w, cx);
            capture("matching-updated.png", w, cx);
            assert!(w.try_find(("matching-retry", 1usize)).is_none());
            w.click(("matching-remaining", 1usize), cx);
            draw(w, cx);
            assert_eq!(other.read(cx).task_ui.checked_files(), Some(2));
            w.click("confirm-batch-retry", cx);
        })
        .unwrap();
    wait_for!(cx, other, |v| v.tasks.len() == 3
        && v.tasks[0].status == "done");
    assert!(
        engine
            .preview_retries(&id)
            .unwrap()
            .sources()
            .eq([paths[2].as_path()])
    );
    assert!(
        engine
            .preview_remaining(&id)
            .unwrap()
            .sources()
            .eq([paths[5].as_path()])
    );
    for (i, file) in paths.iter().enumerate() {
        let target = right.join(names[i]);
        match i {
            1 | 5 => {
                assert_eq!(fs::read(file).unwrap(), [i as u8]);
                assert_eq!(fs::read(target).unwrap(), b"old");
            }
            2 => {
                assert_eq!(fs::read(file).unwrap(), [2]);
                assert!(!target.exists());
            }
            _ => {
                assert!(!file.exists());
                assert_eq!(fs::read(target).unwrap(), [i as u8]);
            }
        }
    }
    for window in [handle, second] {
        window
            .update(cx, |_, w, cx| {
                draw(w, cx);
                key("escape", w, cx);
            })
            .unwrap();
    }
    engine.clear_history();
}
