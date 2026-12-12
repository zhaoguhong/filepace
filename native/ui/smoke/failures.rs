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
    let original = engine.copy(vec![file.clone()], dest.clone()).unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .iter()
        .any(|t| t.id == original && t.conflict.is_some()));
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
            w.click(("retry-file", 0usize), cx);
            assert!(!engine.has_active());
            capture("retry.png", w, cx);
            w.click(("confirm-retry", 0usize), cx);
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
    wait_for!(cx, view, |v| !v.engine.has_active());
    assert_eq!(std::fs::read(&file).unwrap(), b"original");
    assert_eq!(std::fs::read(dest.join("只重试该项.md")).unwrap(), b"other");
    assert_eq!(
        std::fs::read(dest.join("只重试该项 (2).md")).unwrap(),
        b"original"
    );
}
