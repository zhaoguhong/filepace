//! Verify a second real window, including an inactive tab, through the same
//! change distributor and session writer used by the desktop application.
use super::*;
use std::fs;

pub(super) async fn check(
    root: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let parent = root.join("多窗口测试");
    let original = parent.join("交付");
    let child = original.join("附件");
    let backup = root.join("独立备份/附件");
    let renamed = parent.join("已归档");
    let filename = "01-最终说明.txt";
    for (folder, contents) in [
        (&child, b"first".as_slice()),
        (&backup, b"backup".as_slice()),
    ] {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join(filename), contents).unwrap();
        fs::write(folder.join("02-修改记录.md"), "第二份").unwrap();
    }
    let desktop = view.read_with(cx, |v, _| v.shared.clone());
    let mut state = crate::one_window(child.clone());
    state.left.tabs[0].history = vec![parent.clone(), original.clone(), child.clone()];
    state.left.tabs[0].index = 2;
    state
        .left
        .tabs
        .push(profile::SavedTab::new(original.clone()));
    state.right = Some(crate::one_window(backup.clone()).left);
    state.frame = Some(profile::Frame {
        x: 80.,
        y: 100.,
        width: 780.,
        height: 500.,
        maximized: false,
        display: None,
    });
    handle
        .update(cx, |_, w, cx| view.update(cx, |v, cx| v.dismiss(w, cx)))
        .unwrap();
    let id = desktop.borrow_mut().register_window(&state);
    let (second, other) = cx
        .update(|app| create_window(desktop.clone(), id, state, app))
        .await
        .unwrap();
    wait_for!(cx, &other, |v| !v.browser.tab(0).loading
        && !v.browser.tab(1).loading);
    // Side buttons follow the active tab even with the pointer over the other pane.
    use gpui::NavigationDirection::{Back, Forward};
    let side_button =
        |direction| gpui::test::ClickOptions::new().with_button(MouseButton::Navigate(direction));
    second
        .update(cx, |_, w, cx| {
            other.update(cx, |v, cx| v.toggle_chat(w, cx));
            assert_eq!(other.read(cx).dock_width(w), 0.);
            workspace::check_chat_resize(w, cx, &other);
            draw(w, cx);
            w.click("chat-pane", cx);
            assert_eq!(other.read(cx).browser.active_pane, 1);
            draw(w, cx);
            w.click("chat-pin", cx);
            other.update(cx, |v, cx| {
                v.focus_pane(0);
                cx.notify();
            });
            draw(w, cx);
            capture("assistant-pinned.png", w, cx);
            w.click("chat-return", cx);
            assert_eq!(other.read(cx).browser.active_pane, 1);
            assert_eq!(other.read(cx).browser.panes[0].tabs.len(), 2);
            draw(w, cx);
            w.click("chat-pin", cx);
            other.update(cx, |v, cx| {
                v.demo_connect_fixture();
                v.chat.draft("这个文件夹有哪些类型的文件？", w, cx);
            });
            draw(w, cx);
            w.click("send-chat", cx);
            other.read(cx).demo_overview(false, false);
            draw(w, cx);
            w.click("scope-send", cx);
            other.update(cx, |v, _| {
                v.chat.poll();
            });
            draw(w, cx);
            w.click("chat-pane", cx);
            assert_eq!(other.read(cx).browser.active_pane, 0);
            other.update(cx, |v, cx| v.chat.draft("和刚才的有什么区别？", w, cx));
            draw(w, cx);
            w.click("send-chat", cx);
            other.read(cx).demo_cross_folder(true);
            capture("assistant-cross-folder.png", w, cx);
            w.click("here-history", cx);
            other.read(cx).demo_cross_folder(false);
            draw(w, cx);
            w.click("recent-history", cx);
            other.read(cx).demo_cross_folder(true);
            key("escape", w, cx);
            other.update(cx, |v, cx| v.demo_reset(w, cx));
            draw(w, cx);
            w.click("idea-largest", cx);
        })
        .unwrap();
    wait_for!(cx, &other, |v| matches!(v.panel, Panel::None));
    second
        .update(cx, |_, w, cx| {
            draw(w, cx);
            capture("assistant-largest.png", w, cx);
            w.click(("local-choose", 0usize), cx);
            assert_eq!(other.read(cx).browser.tab(0).selected.len(), 2);
            assert!(other.read(cx).browser.tab(1).selected.is_empty());
            draw(w, cx);
            w.click("chat-tools", cx);
            draw(w, cx);
            w.click("idea-zip", cx);
            draw(w, cx);
            other.update(cx, |v, cx| {
                v.browser.select(0, 0, false, false);
                cx.notify();
            });
            draw(w, cx);
            w.click(("local-zip", 1usize), cx);
            other.update(cx, |v, cx| {
                v.demo_local_reset(w, cx);
                v.browser.clear_selection(0);
            });
            assert_eq!(fs::read_dir(&child).unwrap().count(), 2);
            draw(w, cx);
            w.click("idea-today", cx);
            assert_eq!(other.read(cx).browser.panes[0].tabs.len(), 3);
            assert!(!other.read(cx).browser.tab(0).search.is_empty());
        })
        .unwrap();
    wait_for!(cx, &other, |v| !v.browser.tab(0).loading);
    second
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(other.read(cx).browser.entries(0).len(), 2);
            w.click(("local-all", 0usize), cx);
            assert_eq!(other.read(cx).browser.tab(0).selected.len(), 2);
            assert!(other.read(cx).browser.panes[0].tabs[0].selected.is_empty());
            other.update(cx, |v, cx| {
                v.browser.close_tab(0, 2);
                v.browser.activate_tab(0, 0);
                v.toggle_chat(w, cx);
            });
            // A newly activated tab can be well outside a narrow pane.
            other.update(cx, |v, cx| {
                for _ in 0..8 {
                    v.browser.background_tab(0, original.clone());
                }
                v.act(Action::Activate(9), w, cx);
            });
            draw(w, cx);
            assert!(other.read(cx).tab_scroll[0].offset().x < px(0.));
            w.click(("right-label", 1usize), cx);
            w.click_with_options(
                ("tab", 9usize),
                gpui::test::ClickOptions::new().with_button(MouseButton::Middle),
                cx,
            );
            assert_eq!(other.read(cx).browser.panes[0].tabs.len(), 9);
            assert_eq!(other.read(cx).browser.active_pane, 1);
            other.update(cx, |v, cx| {
                for i in (2..9).rev() {
                    v.close_tab(0, i, w, cx);
                }
                v.focus_pane(0);
                v.act(Action::Activate(0), w, cx);
            });
            draw(w, cx);
            assert_eq!(other.read(cx).tab_scroll[0].offset().x, px(0.));
        })
        .unwrap();
    wait_for!(cx, &other, |v| !v.browser.tab(0).loading);
    second
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("left-label", 0usize), cx);
            for (direction, expected) in [
                (Back, &original),
                (Back, &parent),
                (Back, &parent),
                (Forward, &original),
                (Forward, &child),
                (Forward, &child),
            ] {
                w.click_with_options(("right-label", 0usize), side_button(direction), cx);
                let browser = &other.read(cx).browser;
                assert_eq!(&browser.tab(0).path, expected);
                assert_eq!(browser.active_pane, 0);
                assert_eq!(browser.panes[0].tabs[1].path, original);
                assert_eq!(browser.tab(1).path, backup);
                assert_eq!(browser.selected_paths(1), [backup.join("02-修改记录.md")]);
            }
        })
        .unwrap();
    wait_for!(cx, &other, |v| !v.browser.tab(0).loading);
    terminal::check_split(second, &other, handle, view, cx).await;
    // Shared appearance must not affect the other window's pane or selection.
    let selected = view.read_with(cx, |v, _| v.browser.tab(0).selected.clone());
    second
        .update(cx, |_, w, cx| {
            other.update(cx, |v, cx| v.act(Action::Settings, w, cx));
            draw(w, cx);
            w.click_with_options("theme-青松", side_button(Back), cx);
            assert!(matches!(other.read(cx).panel, Panel::Settings(_)));
            assert_eq!(other.read(cx).browser.tab(0).path, child);
            w.click("theme-青松", cx);
            capture("theme-small.png", w, cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(
                colors(cx),
                profile::ColorTheme::Pine.palette(Theme::global(cx).is_dark())
            );
            assert_eq!(view.read(cx).browser.tab(0).selected, selected);
            assert_eq!(
                view.read(cx).shared.borrow().profile.preferences.theme,
                profile::ColorTheme::Pine
            );
            capture("theme-other-window.png", w, cx);
        })
        .unwrap();
    second
        .update(cx, |_, w, cx| {
            w.click("theme-经典蓝", cx);
            w.click("done-settings", cx);
        })
        .unwrap();
    second
        .update(cx, |_, w, cx| {
            other.update(cx, |v, cx| {
                v.dismiss(w, cx);
                v.browser.select(0, 0, false, false);
                v.browser.select(1, 1, false, false);
                v.focus_pane(0);
                v.save();
            });
            super::marquee::split(&other, w, cx);
            capture("second-window.png", w, cx);
            let start = w.find(("left-label", 0usize)).bounds().center();
            let end = w.find(("right-label", 1usize)).bounds().center();
            let motion = |w: &mut Window, position, pressed_button, cx: &mut App| {
                w.dispatch_event(
                    PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position,
                        pressed_button,
                        modifiers: Default::default(),
                    }),
                    cx,
                );
                draw(w, cx);
            };
            motion(w, start, None, cx);
            w.dispatch_event(
                PlatformInput::MouseDown(gpui::MouseDownEvent {
                    button: MouseButton::Left,
                    position: start,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            draw(w, cx);
            motion(
                w,
                point(start.x + px(18.), start.y),
                Some(MouseButton::Left),
                cx,
            );
            motion(w, end, Some(MouseButton::Left), cx);
            assert!(cx.has_active_drag());
            capture("drag-target.png", w, cx);
            assert!(w.try_find("drag-caption").is_some());
            key("escape", w, cx);
            assert!(!cx.has_active_drag());
            w.dispatch_event(
                PlatformInput::MouseUp(gpui::MouseUpEvent {
                    button: MouseButton::Left,
                    position: end,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            assert!(!other.read(cx).engine.has_active());
            assert_eq!(fs::read(child.join(filename)).unwrap(), b"first");
            assert_eq!(fs::read(backup.join(filename)).unwrap(), b"backup");
            w.drag_to(("left-label", 0usize), ("right-label", 1usize), cx);
        })
        .unwrap();
    wait_for!(cx, &other, |v| matches!(v.panel, Panel::Tasks)
        && v.tasks.iter().any(|task| task.conflict.is_some()));
    wait_for!(cx, view, |v| v
        .tasks
        .iter()
        .any(|task| task.conflict.is_some()));
    second
        .update(cx, |_, w, cx| {
            let conflict = other
                .read(cx)
                .tasks
                .iter()
                .find_map(|t| t.conflict.as_ref())
                .unwrap();
            assert_eq!(
                conflict.source.as_ref().unwrap().canonicalize().unwrap(),
                child.join(filename).canonicalize().unwrap()
            );
            assert_eq!(
                conflict.destination.canonicalize().unwrap(),
                backup.join(filename).canonicalize().unwrap()
            );
            capture("drag-conflict.png", w, cx);
            assert!(matches!(view.read(cx).panel, Panel::None));
            w.click(("跳过", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, &other, |v| v
        .tasks
        .first()
        .is_some_and(|task| !task.active() && task.skipped == 1));
    assert_eq!(fs::read(child.join(filename)).unwrap(), b"first");
    assert_eq!(fs::read(backup.join(filename)).unwrap(), b"backup");
    second
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("unfinished", 0usize), cx);
            capture("task-skipped-small.png", w, cx);
            key("escape", w, cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| {
                v.act(Action::Go(parent.clone()), w, cx);
                v.act(Action::View(View::List), w, cx);
            });
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading
        && v.browser.entries(0).len() == 1);
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| {
                v.browser.select(0, 0, false, false);
                assert_eq!(v.browser.selected_paths(0), std::slice::from_ref(&original));
                v.act(Action::Rename, w, cx);
            });
            draw(w, cx);
            w.input("已归档", cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.press("enter", cx);
        })
        .unwrap();
    let target = renamed.join("附件");
    wait_for!(cx, &other, |v| v.browser.tab(0).path == target
        && !v.browser.tab(0).loading
        && !v.browser.tab(1).loading);
    assert!(!original.exists());
    assert_eq!(fs::read(target.join(filename)).unwrap(), b"first");
    let check = |v: &Files, location: &Path| {
        let browser = &v.browser;
        assert_eq!(browser.active_pane, 0);
        assert_eq!(browser.panes[0].tabs[1].path, location.parent().unwrap());
        assert_eq!(browser.tab(0).path, location);
        assert!(browser.tab(0).error.is_none());
        assert_eq!(browser.selected_paths(0), [location.join(filename)]);
        assert_eq!(browser.tab(1).path, backup);
        assert_eq!(browser.selected_paths(1), [backup.join("02-修改记录.md")]);
    };
    second
        .update(cx, |_, w, cx| {
            check(other.read(cx), &target);
            capture("second-renamed.png", w, cx);
        })
        .unwrap();
    desktop.borrow_mut().save();
    let saved = profile::Profile::load(root).unwrap();
    assert_eq!(saved.windows.len(), 2);
    let session = &saved.windows[1];
    assert_eq!(session.left.tabs[1].path, renamed);
    assert_eq!(session.left.tabs[0].path, target);
    assert_eq!(session.right.as_ref().unwrap().tabs[0].path, backup);
    assert!(session.frame.is_some());
    let restored = restore(session);
    assert_eq!(restored.tab(0).path, target);
    assert_eq!(restored.tab(1).path, backup);
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| v.act(Action::Undo, w, cx))
        })
        .unwrap();
    wait_for!(cx, &other, |v| v.browser.tab(0).path == child
        && !v.browser.tab(0).loading
        && !v.browser.tab(1).loading);
    assert_eq!(fs::read(child.join(filename)).unwrap(), b"first");
    assert_eq!(fs::read(backup.join(filename)).unwrap(), b"backup");
    assert!(!renamed.exists());
    second
        .update(cx, |_, w, cx| {
            check(other.read(cx), &child);
            other.update(cx, |v, cx| v.act(Action::Compare, w, cx));
        })
        .unwrap();
    wait_for!(cx, &other, |v| matches!(v.panel, Panel::Compare(_)));
    second
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click("compare-content", cx);
        })
        .unwrap();
    wait_for!(cx, &other, |v| matches!(v.panel, Panel::Compare(_)));
    second
        .update(cx, |_, w, cx| {
            capture("compare-small.png", w, cx);
            w.click(("compare-row", 0usize), cx);
            draw(w, cx);
            w.click("copy-diff", cx);
            capture("compare-small-review.png", w, cx);
            assert!(!other.read(cx).engine.has_active());
            // Submit the reviewed copy, then close the originating window
            // while it is waiting. The remaining window must take over.
            w.click("copy-diff", cx);
        })
        .unwrap();
    wait_for!(cx, &other, |v| matches!(v.panel, Panel::Tasks)
        && v.tasks.iter().any(|task| task.conflict.is_some()));
    wait_for!(cx, view, |v| v
        .tasks
        .iter()
        .any(|task| task.conflict.is_some()));
    second
        .update(cx, |_, w, cx| {
            assert!(matches!(view.read(cx).panel, Panel::None));
            other.update(cx, |v, cx| assert!(v.allow_close(cx)));
            w.remove_window();
        })
        .unwrap();
    assert_eq!(desktop.borrow().sessions.len(), 1);
    wait_for!(cx, view, |v| matches!(v.panel, Panel::Tasks)
        && v.tasks.iter().any(|task| task.conflict.is_some()));
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("跳过", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.engine.has_active()
        && v.tasks.first().is_some_and(|task| task.skipped == 1));
    assert_eq!(fs::read(child.join(filename)).unwrap(), b"first");
    assert_eq!(fs::read(backup.join(filename)).unwrap(), b"backup");
    assert!(desktop.borrow().task_windows.is_empty());
}
