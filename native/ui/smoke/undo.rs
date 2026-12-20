//! Review a move in reverse order, introduce a collision after review, then
//! locate the occupant and verify a second review restores the entire batch.
use super::*;
use std::fs;

pub(super) async fn check(
    root: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let left = root.join("核对撤销/相册");
    let right = root.join("核对撤销/归档");
    fs::create_dir_all(&left).unwrap();
    fs::create_dir(&right).unwrap();
    let files = (0..7)
        .map(|i| {
            let source = left.join(format!("清晨-{i}.jpg"));
            fs::write(&source, [i as u8]).unwrap();
            source
        })
        .collect::<Vec<_>>();
    let engine = view.read_with(cx, |v, _| v.engine.clone());
    engine.clear_history();
    let id = engine.move_items(files.clone(), right.clone()).unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id == id && t.status == "done"));
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| v.act(Action::Tasks, w, cx));
            draw(w, cx);
            w.click(("review-move-undo", 0usize), cx);
            capture("undo-first.png", w, cx);
            w.click("batch-next", cx);
            capture("undo-last.png", w, cx);
            assert!(w.try_find("batch-next").is_none());
            fs::write(&files[0], b"occupied after review").unwrap();
            w.click("confirm-move-undo", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.tasks[0].kind == "undo"
        && v.tasks[0].status == "error");
    assert_eq!(fs::read(&files[0]).unwrap(), b"occupied after review");
    assert_eq!(fs::read_dir(&left).unwrap().count(), 1);
    for (i, source) in files.iter().enumerate() {
        assert_eq!(
            fs::read(right.join(source.file_name().unwrap())).unwrap(),
            [i as u8]
        );
    }
    handle
        .update(cx, |_, w, cx| {
            assert_eq!(view.read(cx).tasks[0].completed, 0);
            capture("undo-occupied.png", w, cx);
            w.click(("undo-conflict", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(v.browser.active_pane).loading
        && matches!(v.panel, Panel::None));
    handle
        .update(cx, |_, w, cx| {
            capture("undo-locate.png", w, cx);
            view.update(cx, |v, cx| {
                let side = v.browser.active_pane;
                assert_eq!(
                    v.browser
                        .single_entry(side)
                        .unwrap()
                        .path
                        .canonicalize()
                        .unwrap(),
                    files[0].canonicalize().unwrap()
                );
                let pane = &v.browser.panes[side];
                assert!(pane.tabs.len() > 1);
                v.act(Action::CloseTab(pane.active), w, cx);
                fs::rename(&files[0], left.join("保留同名照片.jpg")).unwrap();
                v.act(Action::Tasks, w, cx);
            });
            draw(w, cx);
            w.click(("review-move-undo", 1usize), cx);
            draw(w, cx);
            w.click("confirm-move-undo", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.tasks[0].kind == "undo"
        && v.tasks[0].status == "done");
    assert_eq!(fs::read_dir(&right).unwrap().count(), 0);
    assert_eq!(
        fs::read(left.join("保留同名照片.jpg")).unwrap(),
        b"occupied after review"
    );
    for (i, file) in files.iter().enumerate() {
        assert_eq!(fs::read(file).unwrap(), [i as u8]);
    }
    handle
        .update(cx, |_, w, cx| {
            assert_eq!(view.read(cx).tasks[0].completed, 7);
            draw(w, cx);
            assert!(w.try_find(("undo-conflict", 1usize)).is_none());
            w.click(("all-results", 2usize), cx);
            capture("undo-restored.png", w, cx);
            assert!(w.try_find(("result-source", 20usize)).is_some());
            assert!(w.try_find(("result-target", 20usize)).is_none());
            key("escape", w, cx);
        })
        .unwrap();
    engine.clear_history();
}
