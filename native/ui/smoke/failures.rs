use super::*;

pub(super) async fn check(
    root: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let too_big = root.join("大型样图.png");
    std::fs::File::create(&too_big)
        .unwrap()
        .set_len((crate::preview::MAX_IMAGE_MIB + 1) * 1024 * 1024)
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            view.update(cx, |this, cx| {
                this.preview_file(too_big.clone(), None, cx);
                cx.notify();
            });
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(v.panel, Panel::Report { .. }));
    handle
        .update(cx, |_, w, cx| {
            assert!(
                matches!(&view.read(cx).panel,Panel::Report{title:"无法预览",report}
                if report.contains(&format!("{} MiB",crate::preview::MAX_IMAGE_MIB)) && report.contains("大型样图.png"))
            );
            capture("preview-limit.png", w, cx);
            key("escape", w, cx);
        })
        .unwrap();
    let dest = root.join("发布目录");
    let saved = root.join("临时离线");
    let file = root.join("只重试该项.md");
    std::fs::create_dir(&dest).unwrap();
    std::fs::write(&file, b"original").unwrap();
    std::fs::write(dest.join("只重试该项.md"), b"other").unwrap();
    let engine = view.read_with(cx, |v, _| v.engine.clone());
    engine.clear_history();
    let ok = ["海边.jpg", "日出.jpg", "花.jpg", "山.jpg"].map(|name| root.join(name));
    for path in &ok {
        std::fs::write(path, b"committed").unwrap();
    }
    let skip = root.join("跳过.jpg");
    std::fs::write(&skip, b"untouched").unwrap();
    std::fs::write(dest.join("跳过.jpg"), b"existing").unwrap();
    let mut batch = ok.to_vec();
    batch.extend([skip.clone(), file.clone()]);
    let original = engine.copy(batch, dest.clone()).unwrap();
    wait_for!(cx, view, |v| v.tasks.iter().any(|t| t.id == original
        && t.conflict
            .as_ref()
            .is_some_and(|c| c.destination.ends_with("跳过.jpg"))));
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("跳过", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.tasks.iter().any(|t| t.id == original
        && t.skipped == 1
        && t.conflict.is_some()));
    std::fs::rename(&dest, &saved).unwrap();
    std::fs::create_dir(&dest).unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("保留两者", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .iter()
        .any(|t| t.id == original && t.status == "error"));
    assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0);
    std::fs::remove_dir(&dest).unwrap();
    std::fs::rename(&saved, &dest).unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            let task = &view.read(cx).tasks[0];
            assert_eq!(
                (
                    task.completed,
                    task.skipped,
                    task.error_count,
                    task.unfinished_count
                ),
                (4, 1, 1, 2)
            );
            w.click(("all-results", 0usize), cx);
            draw(w, cx);
            w.click(("results-next", 0usize), cx);
            draw(w, cx);
            assert!(w.try_find(("retry-file", 0usize)).is_some());
            w.click(("results-prev", 0usize), cx);
            draw(w, cx);
            w.click(("unfinished", 0usize), cx);
            capture("task-unfinished.png", w, cx);
            assert!(w.try_find(("retry-file", 0usize)).is_none());
            w.click(("retry-file", 1usize), cx);
            draw(w, cx);
            key("escape", w, cx);
            draw(w, cx);
            assert!(matches!(view.read(cx).panel, Panel::Tasks));
            w.click(("retry-file", 1usize), cx);
            assert!(!engine.has_active());
            capture("retry.png", w, cx);
            // The first click above opened the confirmation. Send only the
            // second click here, even if the new control is under the pointer.
            let position = w.find(("confirm-retry", 1usize)).bounds().center();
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
            assert!(!engine.has_active());
            assert!(engine.retry_destination(&original, 0).is_some());
            draw(w, cx);
            w.click(("confirm-retry", 1usize), cx);
            assert!(engine.retry_destination(&original, 0).is_none());
        })
        .unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .iter()
        .any(|t| t.id != original && t.conflict.is_some()));
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("保留两者", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id != original && t.status == "done"));
    assert_eq!(std::fs::read(&skip).unwrap(), b"untouched");
    assert_eq!(std::fs::read(dest.join("跳过.jpg")).unwrap(), b"existing");
    for path in ok {
        assert_eq!(
            std::fs::read(dest.join(path.file_name().unwrap())).unwrap(),
            b"committed"
        );
        assert_eq!(std::fs::read(path).unwrap(), b"committed");
    }
    assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 7);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("all-results", 0usize), cx);
            capture("task-target.png", w, cx);
            w.click(("result-target", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(v.browser.active_pane).loading);
    handle
        .update(cx, |_, w, cx| {
            capture("task-located.png", w, cx);
            let v = view.read(cx);
            assert!(matches!(v.panel, Panel::None));
            assert_eq!(
                v.browser
                    .single_entry(v.browser.active_pane)
                    .unwrap()
                    .path
                    .canonicalize()
                    .unwrap(),
                dest.join("只重试该项 (2).md").canonicalize().unwrap(),
                "{}",
                v.message
            );
        })
        .unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"original");
    assert_eq!(std::fs::read(dest.join("只重试该项.md")).unwrap(), b"other");
    assert_eq!(
        std::fs::read(dest.join("只重试该项 (2).md")).unwrap(),
        b"original"
    );

    // A mixed directory must expose the real children, not just its aggregate.
    let folder = root.join("同名相册");
    let peer = dest.join("同名相册");
    for dir in [&folder, &peer] {
        std::fs::create_dir_all(dir.join("空相册")).unwrap();
    }
    std::fs::write(peer.join("空相册/原有.jpg"), b"kept").unwrap();
    std::fs::write(folder.join("留下.jpg"), b"left").unwrap();
    std::fs::write(folder.join("移走.jpg"), b"moved").unwrap();
    std::fs::write(peer.join("留下.jpg"), b"right").unwrap();
    let merged = engine
        .move_items(vec![folder.clone()], dest.clone())
        .unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .iter()
        .any(|task| task.id == merged && task.conflict.is_some()));
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("跳过", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id == merged && t.status == "done"));
    let items = engine.transfer_items(&merged, filepace_engine::TransferFilter::Merged, 0, 5);
    assert_eq!(items.len(), 3);
    assert!(!folder.join("空相册").exists());
    assert_eq!(
        std::fs::read(peer.join("空相册/原有.jpg")).unwrap(),
        b"kept"
    );
    let skipped = items
        .iter()
        .position(|item| item.outcome == filepace_engine::TransferOutcome::Skipped)
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            let task = &view.read(cx).tasks[0];
            assert_eq!(
                (task.completed, task.skipped, task.has_partial),
                (2, 1, true)
            );
            w.click(("merge-results", 0usize), cx);
            capture("task-merge.png", w, cx);
            w.click(("result-source", skipped), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(v.browser.active_pane).loading);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            let b = &view.read(cx).browser;
            assert_eq!(
                b.single_entry(b.active_pane)
                    .unwrap()
                    .path
                    .canonicalize()
                    .unwrap(),
                folder.join("留下.jpg").canonicalize().unwrap()
            );
        })
        .unwrap();
    assert_eq!(std::fs::read(folder.join("留下.jpg")).unwrap(), b"left");
    assert_eq!(std::fs::read(peer.join("留下.jpg")).unwrap(), b"right");
    assert_eq!(std::fs::read(peer.join("移走.jpg")).unwrap(), b"moved");
    assert!(!folder.join("移走.jpg").exists());
}
