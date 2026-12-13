use super::*;
use std::fs;

pub(super) async fn check(
    root: &Path,
    handle: AnyWindowHandle,
    v: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let dir = root.join("文件操作");
    let folder = dir.join("参考资料");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("目录.txt"), b"ref").unwrap();
    for i in 0..60 {
        fs::write(dir.join(format!("P{i:02}.txt")), b"notes").unwrap();
    }
    handle
        .update(cx, |_, w, cx| {
            v.update(cx, |f, cx| {
                f.dismiss(w, cx);
                f.focus_pane(0);
                if f.browser.split {
                    f.act(Action::Split, w, cx);
                }
                f.act(Action::Go(dir.clone()), w, cx);
                f.act(Action::View(View::List), w, cx);
            });
            draw(w, cx);
        })
        .unwrap();
    wait_for!(cx, v, |f| !f.browser.tab(0).loading
        && f.browser.entries(0).len() == 61);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            key("p", w, cx);
            key("0", w, cx);
            key("3", w, cx);
            assert_eq!(v.read(cx).browser.single_entry(0).unwrap().name, "P03.txt");
            key("f2", w, cx);
            draw(w, cx);
            v.update(cx, |f, cx| {
                f.submit(Edit::Rename(dir.join("P03.txt")), "P03.md".into(), w, cx)
            });
            capture("file-ops-extension.png", w, cx);
            assert!(matches!(v.read(cx).panel, Panel::Extension(..)));
            key("escape", w, cx);
            assert_eq!(fs::read(dir.join("P03.txt")).unwrap(), b"notes");
            draw(w, cx);
            key(
                if cfg!(windows) {
                    "ctrl-shift-n"
                } else {
                    "cmd-shift-n"
                },
                w,
                cx,
            );
            capture("file-ops-create.png", w, cx);
            assert!(w.try_find("inline-create").is_some());
            key("escape", w, cx);
            draw(w, cx);
            w.click("file-plus", cx);
            draw(w, cx);
            assert_eq!(
                v.read(cx).input.read(cx).selected_value().as_ref(),
                "新建文件"
            );
            key("enter", w, cx);
        })
        .unwrap();
    wait_for!(cx, v, |f| !f.engine.has_active()
        && !f.browser.tab(0).loading
        && f.browser.entries(0).len() == 62
        && f.browser.tab(0).output_task.is_none());
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(
                v.read(cx).browser.single_entry(0).unwrap().name,
                "新建文件.txt"
            );
            v.update(cx, |f, cx| {
                f.browser.select_box(0, 0..3, false);
                f.scroll[0].scroll_to_item(0, ScrollStrategy::Top);
                f.open_commands(Some(point(px(300.), px(150.))), w, cx);
            });
            capture("file-ops-menu.png", w, cx);
            let Panel::Commands(c) = &v.read(cx).panel else {
                panic!()
            };
            w.click(("cmd-row", c.index_of("所选项目汇总")), cx);
        })
        .unwrap();
    wait_for!(cx, v, |f| matches!(f.panel, Panel::Summary(_)));
    handle
        .update(cx, |_, w, cx| {
            capture("file-ops-info.png", w, cx);
            let Panel::Summary(report) = &v.read(cx).panel else {
                panic!()
            };
            assert_eq!(report.bytes, 13);
            key("escape", w, cx);
            v.update(cx, |f, cx| {
                f.browser.select(0, 1, false, false);
                f.scroll[0].scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            });
            draw(w, cx);
            let from = w.find(("left-label", 1usize)).bounds().center();
            let to = w.find(("left-label", 0usize)).bounds().center();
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
            let scroll = v.read(cx).scroll[0].0.borrow().base_handle.clone();
            let edge = point(from.x, scroll.bounds().bottom() - px(1.));
            let top = point(from.x, scroll.bounds().top() + px(1.));
            for position in [point(from.x + px(18.), from.y), edge, top, to] {
                if position == top {
                    for _ in 0..4 {
                        draw(w, cx);
                    }
                    assert!(scroll.offset().y < -px(30.));
                }
                if position == to {
                    for _ in 0..7 {
                        draw(w, cx);
                    }
                    assert_eq!(scroll.offset().y, px(0.));
                }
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
        .timer(Duration::from_millis(800))
        .await;
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(v.read(cx).browser.tab(0).path, folder);
            key("escape", w, cx);
            draw(w, cx);
            w.dispatch_event(
                PlatformInput::MouseUp(gpui::MouseUpEvent {
                    button: MouseButton::Left,
                    position: point(px(350.), px(165.)),
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            assert_eq!(v.read(cx).browser.tab(0).path, dir);
            assert!(!v.read(cx).engine.has_active());
            assert_eq!(fs::read(dir.join("P00.txt")).unwrap(), b"notes");
            assert!(!folder.join("P00.txt").exists());
        })
        .unwrap();
    eprintln!("Filepace file operations smoke OK");
}
