//! Load a separate, disposable desktop using the normal startup scan.
use super::*;
use std::fs;

pub(super) async fn check(root: &Path, cx: &mut gpui::AsyncApp) {
    let base = root.join("中断核对");
    let data = base.join("profile");
    let log = data.join("transfer-recovery");
    let left = base.join("待整理");
    let right = base.join("归档");
    let stage = right.join(".filepace-stage-recovery");
    fs::create_dir_all(&log).unwrap();
    fs::create_dir_all(&left).unwrap();
    fs::create_dir_all(&stage).unwrap();
    fs::write(stage.join("3"), b"staged").unwrap();
    let pairs: Vec<_> = (0..5)
        .map(|i| {
            let name = format!("日光-{i}.jpg");
            let from = left.join(&name);
            let to = right.join(name);
            fs::write(&from, [i as u8]).unwrap();
            if i < 2 {
                fs::write(&to, [i as u8]).unwrap();
            }
            (from, to)
        })
        .collect();
    let journal = log.join("photos.json");
    let invalid = log.join("unknown.json");
    let extra = log.join("single.json");
    let backup = right.join(".filepace-replaced-test").join("昨日.jpg");
    fs::create_dir(backup.parent().unwrap()).unwrap();
    fs::write(&backup, b"old image").unwrap();
    let old_target = right.join("昨日.jpg");
    fs::write(&old_target, b"new image").unwrap();
    let single = serde_json::json!({
        "id":"single","task":"move","source":left.join("昨日.jpg"),"target":old_target,
        "stage":null,"backup":backup,"moving":true,"phase":"目标已提交，备份待核对"
    })
    .to_string();
    fs::write(&extra, &single).unwrap();
    let record = serde_json::json!({
        "id": "photos", "task": "copy", "source": null, "target": right,
        "stage": stage, "backup": null, "moving": false,
        "phase": "分批复制，源文件保留，部分目标可能已提交", "copies": pairs
    })
    .to_string();
    fs::write(&journal, &record).unwrap();
    fs::write(&invalid, b"truncated").unwrap();
    let mut window = crate::one_window(left.clone());
    window.frame = Some(profile::Frame {
        x: 80.,
        y: 100.,
        width: 780.,
        height: 500.,
        maximized: false,
        display: None,
    });
    let mut profile = profile::Profile::default();
    profile.preferences.mode = "light".into();
    profile.windows.push(window.clone());
    profile.save(&data).unwrap();
    let desktop = crate::Shared::new(std::cell::RefCell::new(crate::Desktop::load(data).unwrap()));
    let (handle, view) = cx
        .update(|app| create_window(desktop.clone(), 0, window, app))
        .await
        .unwrap();
    wait_for!(cx, &view, |v| !v.browser.tab(0).loading
        && v.tasks.len() == 3);
    handle
        .update(cx, |_, w, cx| {
            assert!(matches!(view.read(cx).panel, Panel::Tasks));
            capture("recovery-list.png", w, cx);
            let invalid = view
                .read(cx)
                .tasks
                .iter()
                .position(|t| t.recovery_count == 0)
                .unwrap();
            w.click(("hide-interruption", invalid), cx);
            draw(w, cx);
            let multiple = view
                .read(cx)
                .tasks
                .iter()
                .position(|t| t.recovery_count == 5)
                .unwrap();
            w.click(("review-interruption", multiple), cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| v.task_ui.recovery_start() == Some(0));
    handle
        .update(cx, |_, w, cx| {
            capture("recovery-first.png", w, cx);
            assert!(w.try_find(("locate-interruption", 5usize)).is_none());
            assert!(w.try_find(("compare-interruption", 2usize)).is_none());
            w.click(("compare-interruption", 0usize), cx);
            draw(w, cx);
            assert!(w.try_find("stop-compare").is_some());
            assert!(w.try_find("recovery-remove").is_none());
            key("escape", w, cx);
            draw(w, cx);
            assert!(w.try_find("stop-compare").is_none());
            fs::rename(&pairs[1].1, base.join("saved-original")).unwrap();
            fs::write(&pairs[1].1, [92]).unwrap();
            w.click(("compare-interruption", 1usize), cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| v.task_ui.recovery_verdict(1)
        == Some(Err(())));
    handle
        .update(cx, |_, w, cx| {
            assert_eq!(view.read(cx).task_ui.recovery_verdict(0), None);
            capture("recovery-changed.png", w, cx);
            w.click("recovery-next", cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| v.task_ui.recovery_start() == Some(3));
    handle
        .update(cx, |_, w, cx| {
            capture("recovery-last.png", w, cx);
            key("left", w, cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| v.task_ui.recovery_start() == Some(0));
    handle
        .update(cx, |_, w, cx| {
            // Switch faster than the worker can publish its previous page.
            key("end", w, cx);
            key("home", w, cx);
            key("right", w, cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| v.task_ui.recovery_start() == Some(3));
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert!(w.try_find(("locate-interruption", 7usize)).is_none());
            fs::write(&pairs[3].1, b"").unwrap();
            w.click("recovery-refresh", cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| v.task_ui.recovery_start() == Some(3));
    handle
        .update(cx, |_, w, cx| {
            capture("recovery-updated.png", w, cx);
            w.click("recovery-scan", cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| v.task_ui.recovery_group_size() == Some(5));
    handle
        .update(cx, |_, w, cx| {
            capture("recovery-positions.png", w, cx);
            w.click("positions-source", cx);
            capture("recovery-source.png", w, cx);
            assert_eq!(view.read(cx).task_ui.recovery_group_size(), Some(2));
            assert!(w.try_find("recovery-remove").is_none());
            assert!(w.try_find(("locate-interruption", 1usize)).is_none());
            fs::write(&pairs[4].1, b"late").unwrap();
            w.click("recovery-refresh", cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| v.task_ui.recovery_group_size() == Some(1));
    handle
        .update(cx, |_, w, cx| {
            capture("recovery-source-refreshed.png", w, cx);
            key("escape", w, cx);
            draw(w, cx);
            assert_eq!(view.read(cx).task_ui.recovery_group_size(), Some(5));
            w.click("positions-both", cx);
            draw(w, cx);
            assert_eq!(view.read(cx).task_ui.recovery_group_size(), Some(4));
            key("right", w, cx);
            draw(w, cx);
            assert_eq!(view.read(cx).task_ui.recovery_start(), Some(3));
            key("left", w, cx);
            capture("recovery-both.png", w, cx);
            assert!(w.try_find(("compare-interruption", 3usize)).is_none());
            w.click(("compare-interruption", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| v.task_ui.recovery_verdict(0)
        == Some(Ok(true)));
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("compare-interruption", 1usize), cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| v.task_ui.recovery_verdict(1)
        == Some(Ok(false)));
    handle
        .update(cx, |_, w, cx| {
            capture("recovery-compared.png", w, cx);
            // The third result in this group is the fourth original pair.
            w.click(("locate-interruption", 5usize), cx);
        })
        .unwrap();
    // The first frame after the directory read selects the pending reveal.
    wait_for!(cx, &view, |v| matches!(v.panel, Panel::None)
        && !v.browser.tab(0).loading);
    handle
        .update(cx, |_, w, cx| {
            capture("recovery-located.png", w, cx);
            assert_eq!(
                view.read(cx).browser.single_entry(0).unwrap().path,
                pairs[3].1
            );
            assert_eq!(fs::read_to_string(&journal).unwrap(), record);
            view.update(cx, |v, cx| v.act(Action::Tasks, w, cx));
            draw(w, cx);
            let multiple = view
                .read(cx)
                .tasks
                .iter()
                .position(|t| t.recovery_count == 5)
                .unwrap();
            w.click(("review-interruption", multiple), cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| v.task_ui.recovery_start() == Some(0));
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("inspect-supporting-file", 1usize), cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| matches!(v.panel, Panel::None)
        && !v.browser.tab(0).loading
        && v.browser.tab(0).path == stage);
    handle
        .update(cx, |_, w, cx| {
            capture("recovery-stage.png", w, cx);
            let browser = &view.read(cx).browser;
            assert!(!browser.show_hidden);
            assert_eq!(browser.entries(0).len(), 1);
            assert_eq!(browser.entries(0)[0].path, stage.join("3"));
            let previous = browser.panes[0].active - 1;
            view.update(cx, |v, cx| v.act(Action::Activate(previous), w, cx));
        })
        .unwrap();
    wait_for!(cx, &view, |v| !v.browser.tab(0).loading
        && v.browser.tab(0).path == right);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(
                view.read(cx).browser.single_entry(0).unwrap().path,
                pairs[3].1
            );
            view.update(cx, |v, cx| v.act(Action::Tasks, w, cx));
            draw(w, cx);
            let multiple = view
                .read(cx)
                .tasks
                .iter()
                .position(|t| t.recovery_count == 5)
                .unwrap();
            w.click(("review-interruption", multiple), cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| v.task_ui.recovery_start() == Some(0));
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click("recovery-remove", cx);
            capture("recovery-confirm.png", w, cx);
            key("right", w, cx);
            draw(w, cx);
            assert!(w.try_find("recovery-confirm").is_some());
            assert_eq!(view.read(cx).task_ui.recovery_start(), Some(0));
            key("escape", w, cx);
            draw(w, cx);
            assert!(w.try_find("recovery-confirm").is_none());
            assert_eq!(fs::read_to_string(&journal).unwrap(), record);
            w.click("recovery-remove", cx);
            draw(w, cx);
            w.click("recovery-confirm", cx);
            draw(w, cx);
            assert_eq!(view.read(cx).tasks.len(), 1);
            assert_eq!(fs::read_to_string(&extra).unwrap(), single);
            w.click(("review-interruption", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| v.task_ui.recovery_start() == Some(0));
    handle
        .update(cx, |_, w, cx| {
            capture("recovery-backup.png", w, cx);
            w.click(("inspect-supporting-file", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, &view, |v| matches!(v.panel, Panel::None)
        && !v.browser.tab(0).loading);
    handle
        .update(cx, |_, w, cx| {
            capture("recovery-backup-location.png", w, cx);
            let browser = &view.read(cx).browser;
            assert!(!browser.show_hidden);
            assert_eq!(browser.single_entry(0).unwrap().path, backup);
            view.update(cx, |v, cx| assert!(v.allow_close(cx)));
            w.remove_window();
        })
        .unwrap();
    assert!(!journal.exists());
    assert_eq!(fs::read_to_string(extra).unwrap(), single);
    assert_eq!(fs::read(backup).unwrap(), b"old image");
    assert_eq!(fs::read(old_target).unwrap(), b"new image");
    assert_eq!(fs::read(invalid).unwrap(), b"truncated");
    assert_eq!(fs::read(stage.join("3")).unwrap(), b"staged");
    for (i, (from, to)) in pairs.iter().enumerate() {
        assert_eq!(fs::read(from).unwrap(), [i as u8]);
        match i {
            0 => assert_eq!(fs::read(to).unwrap(), [0]),
            1 => {
                assert_eq!(fs::read(to).unwrap(), [92]);
                assert_eq!(fs::read(base.join("saved-original")).unwrap(), [1]);
            }
            3 => assert!(fs::read(to).unwrap().is_empty()),
            4 => assert_eq!(fs::read(to).unwrap(), b"late"),
            _ => assert!(!to.exists()),
        }
    }
}
