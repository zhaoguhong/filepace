//! Exercise disclosure, active pane following, real hover and a verified
//! move into a subfolder with a disposable profile.
use super::*;
use std::fs;

pub(super) async fn check(
    root: &Path,
    handle: AnyWindowHandle,
    v: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let album = root.join("摄影项目");
    let shoot = album.join("城市影像");
    let final_dir = shoot.join("交付");
    let source = root.join("待归档");
    let other = root.join("客户资料");
    let test_file = "桥梁.txt";
    let bytes = b"bridge transfer";
    for path in [
        &final_dir,
        &source,
        &other,
        &album.join("风景摄影"),
        &shoot.join("原片"),
    ] {
        fs::create_dir_all(path).unwrap();
    }
    fs::write(source.join(test_file), bytes).unwrap();
    fs::write(other.join("简报.txt"), b"untouched").unwrap();
    fs::write(album.join("说明.txt"), b"not a directory").unwrap();
    handle
        .update(cx, |_, w, cx| {
            v.update(cx, |f, cx| {
                f.dismiss(w, cx);
                f.chat.visible = false;
                f.terminals.visible = false;
                {
                    let mut app = f.shared.borrow_mut();
                    app.profile.preferences.show_sidebar = true;
                    app.profile.preferences.sidebar_width = 230.;
                    app.profile.sidebar = Default::default();
                    app.profile.favorites = vec![profile::Favorite {
                        name: "摄影项目".into(),
                        path: album.clone(),
                    }];
                    #[cfg(windows)]
                    {
                        let group = app.profile.sidebar.add_group("项目").unwrap();
                        app.profile.sidebar.set_group(&album, &group);
                    }
                    app.system.locations.clear();
                    app.system.available = false;
                }
                f.focus_pane(0);
                if !f.browser.split {
                    f.act(Action::Split, w, cx);
                }
                f.navigate(1, |b| b.go(1, other.clone()));
                f.focus_pane(0);
                f.act(Action::Go(source.clone()), w, cx);
                f.act(Action::View(View::List), w, cx);
                f.tree.scroll.set_offset(Default::default());
            });
            draw(w, cx);
        })
        .unwrap();
    wait_for!(cx, v, |f| !f.browser.tab(0).loading
        && !f.browser.tab(1).loading
        && f.browser.entries(0).len() == 1
        && f.browser.entries(1).len() == 1);
    let group = v.read_with(cx, |f, _| {
        f.shared
            .borrow()
            .profile
            .sidebar
            .group_of(&album)
            .to_owned()
    });
    let toggle = format!("tree-toggle-{group}:0");
    let branch = format!("sidebar-link-tree:0:{}", shoot.display());
    let leaf = format!("sidebar-link-tree:0:{}", final_dir.display());
    handle
        .update(cx, |_, w, cx| {
            v.update(cx, |f, cx| {
                f.browser.select(1, 0, false, false);
                f.browser.select(0, 0, false, false);
                f.focus_pane(0);
                cx.notify();
            });
            draw(w, cx);
            assert!(w.try_find(branch.clone()).is_none());
            w.click(toggle.clone(), cx);
            draw(w, cx);
            let f = v.read(cx);
            assert_eq!(f.browser.active_pane, 0);
            assert_eq!(f.browser.tab(0).path, source);
            assert_eq!(f.browser.tab(1).path, other);
            assert!(f.browser.tab(0).selected.contains(&source.join(test_file)));
            assert!(f.browser.tab(1).selected.contains(&other.join("简报.txt")));
        })
        .unwrap();
    wait_for!(cx, v, |f| !f.tree.cache.children(&album).loading);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(v.read(cx).tree.cache.children(&album).rows.len(), 2);
            let from = w.find(("left-label", 0usize)).bounds().center();
            let to = w.find(branch.clone()).bounds().center();
            w.dispatch_event(
                PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position: from,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            draw(w, cx);
            for position in [point(from.x + px(20.), from.y), to] {
                w.dispatch_event(
                    PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Default::default(),
                    }),
                    cx,
                );
                draw(w, cx);
            }
            assert!(cx.has_active_drag());
        })
        .unwrap();
    cx.background_executor()
        .timer(Duration::from_millis(820))
        .await;
    handle.update(cx, |_, w, cx| draw(w, cx)).unwrap();
    wait_for!(cx, v, |f| !f.tree.cache.children(&shoot).loading);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            let to = w.find(leaf.clone()).bounds().center();
            w.dispatch_event(
                PlatformInput::MouseMove(gpui::MouseMoveEvent {
                    position: to,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Default::default(),
                }),
                cx,
            );
            draw(w, cx);
            w.dispatch_event(
                PlatformInput::MouseUp(gpui::MouseUpEvent {
                    button: MouseButton::Left,
                    position: to,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            draw(w, cx);
        })
        .unwrap();
    wait_for!(cx, v, |f| !f.engine.has_active()
        && final_dir.join(test_file).is_file());
    assert_eq!(fs::read(final_dir.join(test_file)).unwrap(), bytes);
    assert!(!source.join(test_file).exists());
    assert_eq!(fs::read(other.join("简报.txt")).unwrap(), b"untouched");
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(v.read(cx).shared.borrow().profile.favorites.len(), 1);
            assert_eq!(v.read(cx).browser.tab(0).path, source);
            assert!(
                v.read(cx)
                    .browser
                    .tab(1)
                    .selected
                    .contains(&other.join("简报.txt"))
            );
            w.right_click(leaf.clone(), cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.within("popup-menu").click(5usize, cx);
            draw(w, cx);
            v.update(cx, |view, cx| {
                let Panel::Editor(edit @ Edit::FolderAt(path)) = &view.panel else {
                    panic!("expected the clicked folder's editor");
                };
                assert_eq!(path, &final_dir);
                view.submit(edit.clone(), "新建归档".into(), w, cx);
            });
        })
        .unwrap();
    wait_for!(cx, v, |f| !f.engine.has_active()
        && final_dir.join("新建归档").is_dir());
    assert!(!source.join("新建归档").exists());
    assert_eq!(fs::read(final_dir.join(test_file)).unwrap(), bytes);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(leaf.clone(), cx);
            assert_eq!(v.read(cx).browser.tab(0).path, final_dir);
            assert_eq!(v.read(cx).browser.tab(1).path, other);
            w.click(toggle.clone(), cx);
            draw(w, cx);
            assert!(w.try_find(leaf.clone()).is_none());
            w.click("sidebar-settings", cx);
            draw(w, cx);
            w.click("manage-common", cx);
            draw(w, cx);
            w.click("sidebar-follow", cx);
            draw(w, cx);
            assert!(v.read(cx).shared.borrow().profile.sidebar.follow_folder);
            w.click("done-settings", cx);
            draw(w, cx);
            let f = v.read(cx);
            assert_eq!(f.browser.tab(f.browser.active_pane).path, final_dir);
            assert!(matches!(f.panel, Panel::None));
        })
        .unwrap();
    wait_for!(cx, v, |f| !f.tree.cache.children(&album).loading);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert!(w.try_find(branch.clone()).is_some());
        })
        .unwrap();
    wait_for!(cx, v, |f| !f.tree.cache.children(&shoot).loading
        && !f.browser.tab(0).loading);
    handle
        .update(cx, |_, w, cx| {
            capture("sidebar-tree.png", w, cx);
            assert!(w.try_find(leaf.clone()).is_some());
            assert_eq!(v.read(cx).browser.tab(1).selected.len(), 1);
            w.click("sidebar-settings", cx);
            draw(w, cx);
            w.click("manage-common", cx);
            draw(w, cx);
            w.click("sidebar-tree", cx);
            w.click("done-settings", cx);
            draw(w, cx);
            assert!(w.try_find(leaf).is_none() && w.try_find(toggle).is_none());
        })
        .unwrap();
    eprintln!("Filepace sidebar tree smoke OK");
}
