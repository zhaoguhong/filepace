use super::*;

pub(super) async fn check(
    root: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let left = root.join("本地文稿/交付");
    let right = root.join("外置备份/交付");
    let long_name = "设计规范与全套源文件-十二月项目最终交付-包含字体及客户反馈-修订稿-v27.pdf";
    for (dir, bytes) in [(&left, 1024), (&right, 8192)] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(long_name), vec![73; bytes]).unwrap();
    }
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| {
                this.act(Action::Go(right.clone()), w, cx);
                this.act(Action::View(View::List), w, cx);
                this.focus_pane(0);
                this.act(Action::Go(left.clone()), w, cx);
                this.act(Action::View(View::List), w, cx);
            });
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading
        && !v.browser.tab(1).loading);
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| {
                assert_eq!(this.browser.entries(0)[0].name, long_name);
                assert_eq!(this.browser.entries(1)[0].name, long_name);
                this.browser.select(0, 0, false, false);
                this.act(Action::Edit(Edit::Filter), w, cx);
                this.browser.set_filter(0, "不匹配".into());
                assert!(this.browser.entries(0).is_empty());
            });
            draw(w, cx);
            key("escape", w, cx);
            assert!(view.read(cx).browser.tab(0).filter.is_empty());
            assert!(
                view.read(cx)
                    .browser
                    .tab(0)
                    .selected
                    .contains(&left.join(long_name))
            );
            capture("transfer.png", w, cx);
            w.click(("copy-across", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(v.panel, Panel::Tasks)
        && v.tasks.iter().any(|t| t.conflict.is_some()));
    handle
        .update(cx, |_, w, cx| {
            assert!(matches!(view.read(cx).panel, Panel::Tasks));
            capture("conflict.png", w, cx);
            w.click(("apply-others", 0usize), cx);
            draw(w, cx);
            w.click(("替换…", 0usize), cx);
            capture("replace-warning.png", w, cx);
            assert_eq!(
                std::fs::read(right.join(long_name)).unwrap(),
                vec![73; 8192]
            );
            key("escape", w, cx);
            draw(w, cx);
            assert!(matches!(view.read(cx).panel, Panel::Tasks));
            w.click(("apply-others", 0usize), cx);
            draw(w, cx);
            w.click(("跳过", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.tasks.first().is_some_and(|t| !t.active()));
    handle
        .update(cx, |_, w, cx| {
            assert!(view.read(cx).message.contains("全部跳过"));
            assert_eq!(std::fs::read(left.join(long_name)).unwrap(), vec![73; 1024]);
            assert_eq!(
                std::fs::read(right.join(long_name)).unwrap(),
                vec![73; 8192]
            );
            capture("skipped.png", w, cx);
            key("escape", w, cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| {
                this.input
                    .update(cx, |field, cx| field.set_value("", w, cx));
                this.panel = panels::TrashView::fixture();
                cx.notify();
            });
            capture("trash-large.png", w, cx);
            view.read(cx).input.clone().update(cx, |field, cx| {
                field.set_value("第999", w, cx);
                cx.emit(InputEvent::Change);
            });
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            let Panel::Trash(trash) = &view.read(cx).panel else {
                panic!()
            };
            assert_eq!(trash.counts(), (11, 0));
            w.click("select-trash", cx);
            let Panel::Trash(trash) = &view.read(cx).panel else {
                panic!()
            };
            assert_eq!(trash.counts(), (11, 10));
            capture("trash-filtered.png", w, cx);
            key("escape", w, cx);
        })
        .unwrap();
    let added = "01-交付说明.txt";
    let changed = "02-校对记录.txt";
    let other = "03-备份备注.txt";
    std::fs::write(left.join(added), "新增说明").unwrap();
    std::fs::write(left.join(changed), "24").unwrap();
    std::fs::write(right.join(changed), "19").unwrap();
    std::fs::write(right.join(other), "目标独有").unwrap();
    for dir in [&left, &right] {
        std::fs::create_dir(dir.join("04-印刷文件")).unwrap();
    }
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| {
                this.focus_pane(0);
                this.act(Action::Compare, w, cx);
            });
        })
        .unwrap();
    for step in 0..2 {
        wait_for!(cx, view, |this| matches!(this.panel, Panel::Compare(_)));
        handle
            .update(cx, |_, w, cx| {
                draw(w, cx);
                assert!(matches!(view.read(cx).panel, Panel::Compare(_)));
                if step == 0 {
                    w.click("compare-content", cx);
                    return;
                }
                w.click(("compare-row", 0usize), cx);
                draw(w, cx);
                w.click(("compare-row", 1usize), cx);
                let Panel::Compare(comparison) = &view.read(cx).panel else {
                    panic!()
                };
                assert_eq!(comparison.counts(), (5, 2));
                capture("compare.png", w, cx);
                w.click("ask-results", cx);
                assert!(!view.read(cx).chat.busy());
                capture("assistant-compare.png", w, cx);
                w.click("return-results", cx);
                assert!(matches!(&view.read(cx).panel,Panel::Compare(v) if v.counts()==(5,2)));
                view.update(cx, |this, cx| this.toggle_chat(w, cx));
                draw(w, cx);
                w.click(("preview-row", 0usize), cx);
            })
            .unwrap();
    }
    wait_for!(cx, view, |this| matches!(
        this.panel,
        Panel::Document { .. }
    ));
    handle.update(cx,|_,w,cx| {
            assert!(matches!(&view.read(cx).panel,Panel::Document{data,..} if matches!(&data.body,crate::preview::Body::Text(source) if source.text.contains("新增说明"))));
            key("escape",w,cx);
            let Panel::Compare(comparison)=&view.read(cx).panel else {panic!()};
            assert_eq!(comparison.counts(),(5,2));
            draw(w,cx);
            w.click("copy-diff",cx);
            assert!(!right.join(added).exists());
            capture("compare-review.png",w,cx);
            w.click("copy-diff",cx);
        }).unwrap();
    wait_for!(cx, view, |v| v.tasks.iter().any(|t| t.conflict.is_some()));
    handle
        .update(cx, |_, w, cx| {
            assert!(matches!(view.read(cx).panel, Panel::Tasks));
            draw(w, cx);
            w.click(("保留两者", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.tasks.first().is_some_and(|t| !t.active()));
    assert_eq!(
        std::fs::read_to_string(left.join(added)).unwrap(),
        "新增说明"
    );
    assert_eq!(
        std::fs::read_to_string(right.join(added)).unwrap(),
        "新增说明"
    );
    assert_eq!(std::fs::read_to_string(left.join(changed)).unwrap(), "24");
    assert_eq!(std::fs::read_to_string(right.join(changed)).unwrap(), "19");
    assert_eq!(
        std::fs::read_to_string(right.join("02-校对记录 (2).txt")).unwrap(),
        "24"
    );
    assert_eq!(
        std::fs::read_to_string(right.join(other)).unwrap(),
        "目标独有"
    );
    assert!(!left.join(other).exists());
    assert_eq!(
        std::fs::read(right.join(long_name)).unwrap(),
        vec![73; 8192]
    );
    std::fs::write(left.join("说明副本.txt"), "新增说明").unwrap();
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| this.act(Action::Duplicates, w, cx));
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(v.panel, Panel::Duplicates(_)));
    handle
        .update(cx, |_, w, cx| {
            assert!(matches!(view.read(cx).panel, Panel::Duplicates(_)));
            capture("duplicates.png", w, cx);
            w.click("verify-duplicates", cx);
        })
        .unwrap();
    wait_for!(
        cx,
        view,
        |v| matches!(&v.panel,Panel::Duplicates(d) if d.verified())
    );
    handle
        .update(cx, |_, w, cx| {
            assert!(matches!(&view.read(cx).panel,Panel::Duplicates(d) if d.verified()));
            capture("duplicates-verified.png", w, cx);
            w.click("ask-results", cx);
            assert!(!view.read(cx).chat.busy());
            capture("assistant-duplicates.png", w, cx);
            w.click("return-results", cx);
            assert!(matches!(&view.read(cx).panel,Panel::Duplicates(d) if d.verified()));
            view.update(cx, |this, cx| this.toggle_chat(w, cx));
            draw(w, cx);
            w.click(("reveal-row", 0usize), cx);
            draw(w, cx);
            let files = view.read(cx);
            assert!(matches!(files.panel, Panel::None));
            let selected = files
                .browser
                .single_entry(files.browser.active_pane)
                .unwrap();
            assert_eq!(std::fs::read_to_string(&selected.path).unwrap(), "新增说明");
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| {
                this.focus_pane(0);
                this.browser.select(0, 0, false, false);
                this.browser.select(0, 1, false, true);
                cx.notify();
            });
            draw(w, cx);
            w.right_click(("left-label", 1usize), cx);
            assert!(matches!(&view.read(cx).panel,Panel::Commands(view) if view.is_menu()));
            assert_eq!(view.read(cx).browser.tab(0).selected.len(), 2);
            capture("context-menu.png", w, cx);
            key("escape", w, cx);
            draw(w, cx);
            w.dispatch_event(
                PlatformInput::MouseDown(gpui::MouseDownEvent {
                    button: MouseButton::Right,
                    position: point(
                        w.viewport_size().width - px(45.),
                        w.viewport_size().height - px(70.),
                    ),
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            draw(w, cx);
            assert!(matches!(&view.read(cx).panel,Panel::Commands(view) if view.is_menu()));
            assert!(view.read(cx).browser.tab(1).selected.is_empty());
            capture("folder-menu.png", w, cx);
            key("escape", w, cx);
            draw(w, cx);
            key(if cfg!(windows) { "ctrl-k" } else { "cmd-k" }, w, cx);
            draw(w, cx);
            assert!(matches!(&view.read(cx).panel,Panel::Commands(view) if !view.is_menu()));
            w.input("工作布局", cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.press("down", cx);
            capture("find-command.png", w, cx);
            w.press("enter", cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            assert!(matches!(view.read(cx).panel, Panel::Layouts(_)));
            key("escape", w, cx);
        })
        .unwrap();
}
