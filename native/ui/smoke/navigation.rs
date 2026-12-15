use super::*;

pub(super) async fn check(
    root: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let project = root.join("客户项目");
    let current = project.join("十二月发布");
    let child = current.join("01-交付资料");
    std::fs::create_dir_all(&child).unwrap();
    for folder in ["上月归档", "下月规划", "参考资料"] {
        std::fs::create_dir(project.join(folder)).unwrap();
    }
    for name in ["01-交付清单.md", "02-说明.txt", "03-设计稿.pdf"] {
        std::fs::write(child.join(name), "交付清单").unwrap();
    }
    let brief = "项目会议纪要\n\n活动物料已齐备，请在交付前确认以下内容。\n\n1. 封面配色\n2. 现场照片\n3. 印刷版文件";
    std::fs::write(current.join("02-项目会议纪要.md"), brief).unwrap();
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| {
                this.focus_pane(0);
                this.act(Action::Split, w, cx);
                this.act(Action::Go(current.clone()), w, cx);
            });
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading);
    // Middle-click must leave the current folder and selection in place.
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            let middle = gpui::test::ClickOptions::new().with_button(MouseButton::Middle);
            let pane = &view.read(cx).browser.panes[0];
            let active = pane.active;
            let count = pane.tabs.len();
            w.click(("left-label", 1usize), cx);
            w.click_with_options(("left-label", 0usize), middle, cx);
            draw(w, cx);
            let browser = &view.read(cx).browser;
            assert_eq!(browser.panes[0].active, active);
            assert_eq!(browser.panes[0].tabs[count].path, child);
            assert_eq!(browser.lead(0), Some(1));
            key("ctrl-shift-tab", w, cx);
            draw(w, cx);
            let prev = (active + count) % (count + 1);
            assert_eq!(view.read(cx).browser.panes[0].active, prev);
            key("ctrl-tab", w, cx);
            draw(w, cx);
            assert_eq!(view.read(cx).browser.panes[0].active, active);
            w.click_with_options(
                ("tab", count),
                gpui::test::ClickOptions::new().with_button(MouseButton::Middle),
                cx,
            );
            draw(w, cx);
            assert_eq!(view.read(cx).browser.panes[0].tabs.len(), count);
            assert_eq!(view.read(cx).browser.tab(0).path, current);
            assert_eq!(view.read(cx).browser.lead(0), Some(1));
            key("shift-home", w, cx);
            assert_eq!(view.read(cx).browser.selected_paths(0).len(), 2);
            key("shift-end", w, cx);
            assert_eq!(view.read(cx).browser.selected_paths(0).len(), 1);
            key("escape", w, cx);
            #[cfg(target_os = "macos")]
            {
                let hidden = view.read(cx).browser.show_hidden;
                key("cmd->", w, cx);
                assert_ne!(view.read(cx).browser.show_hidden, hidden);
                key("cmd->", w, cx);
                assert_eq!(view.read(cx).browser.show_hidden, hidden);
            }
        })
        .unwrap();
    // Exercise the parts of a folder row and tile outside the name and icon,
    // where dragging starts a box selection.
    for mode in [View::List, View::Grid] {
        handle
            .update(cx, |_, w, cx| {
                view.update(cx, |v, cx| v.act(Action::View(mode), w, cx));
                draw(w, cx);
                let row = gpui::ElementId::Path(child.as_path().into());
                let bounds = w.find(row.clone()).bounds();
                let offset = point(bounds.size.width - px(30.), px(12.));
                w.click_with_options(
                    row,
                    gpui::test::ClickOptions::new()
                        .with_offset(offset)
                        .with_count(2),
                    cx,
                );
                assert_eq!(
                    view.read(cx).browser.tab(0).path,
                    child,
                    "double-clicking a folder must enter it"
                );
            })
            .unwrap();
        wait_for!(cx, view, |v| !v.browser.tab(0).loading
            && v.browser.entries(0).len() == 3);
        handle
            .update(cx, |_, w, cx| {
                view.update(cx, |v, cx| v.act(Action::Back, w, cx));
            })
            .unwrap();
        wait_for!(cx, view, |v| !v.browser.tab(0).loading);
    }
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| v.act(Action::View(View::Columns), w, cx));
            draw(w, cx);
            assert_eq!(
                view.read(cx).browser.column(0).path.as_deref(),
                Some(project.as_path())
            );
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading
        && v.browser.column(0).entries.len() == 4);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(view.read(cx).browser.column(0).entries.len(), 4);
            w.click(("left-label", 0usize), cx);
            draw(w, cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| v.browser.column(1).entries.len() == 3);
    handle
        .update(cx, |_, w, cx| {
            assert_eq!(view.read(cx).browser.column(1).entries.len(), 3);
            capture("columns-child.png", w, cx);
            w.click(("children-l", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(v.panel, Panel::Document { .. }));
    handle.update(cx,|_,w,cx|{
            assert!(matches!(&view.read(cx).panel,Panel::Document{data,..} if matches!(&data.body,crate::preview::Body::Text(source) if source.text.contains("交付清单"))));
            key("escape",w,cx);draw(w,cx);
            w.click(("left-label",1usize),cx);
            draw(w,cx);
        }).unwrap();
    wait_for!(cx, view, |v| v.current_excerpt(0) == Some(brief));
    handle
        .update(cx, |_, w, cx| {
            assert_eq!(view.read(cx).current_excerpt(0), Some(brief));
            assert_eq!(view.read(cx).browser.tab(0).path, current);
            capture("columns-file.png", w, cx);
            key("up", w, cx);
            key("right", w, cx);
            assert_eq!(view.read(cx).browser.tab(0).path, child);
            key("left", w, cx);
            assert_eq!(view.read(cx).browser.tab(0).path, current);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            if view.read(cx).browser.selected_paths(0) != std::slice::from_ref(&child) {
                w.click(("left-label", 0usize), cx);
                draw(w, cx);
            }
            assert_eq!(
                view.read(cx).browser.selected_paths(0),
                std::slice::from_ref(&child)
            );
            w.click(("left-label", 0usize), cx);
            assert!(view.read(cx).pending_rename.is_some());
            w.double_click(("left-label", 0usize), cx);
            assert!(view.read(cx).pending_rename.is_none());
            assert_eq!(view.read(cx).browser.tab(0).path, child);
            key("left", w, cx);
            assert_eq!(view.read(cx).browser.tab(0).path, current);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("left-label", 1usize), cx);
            draw(w, cx);
            assert!(matches!(view.read(cx).panel, Panel::None));
        })
        .unwrap();
    cx.background_executor().timer(files::rename_delay()).await;
    handle
        .update(cx, |_, w, cx| {
            w.click(("left-label", 1usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(
        v.panel,
        Panel::Editor(Edit::Rename(_))
    ));
    handle
        .update(cx, |_, w, cx| {
            capture("toolbar-rename.png", w, cx);
            assert!(w.try_find("inline-rename").is_some());
            assert_eq!(
                view.read(cx).input.read(cx).selected_value().as_ref(),
                "02-项目会议纪要"
            );
            key("escape", w, cx);
            draw(w, cx);
            #[cfg(target_os = "macos")]
            {
                key("enter", w, cx);
                draw(w, cx);
                assert!(w.try_find("inline-rename").is_some());
                key("escape", w, cx);
                draw(w, cx);
            }
            w.dispatch_action(Box::new(menus::RenameSelection), cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert!(matches!(
                view.read(cx).panel,
                Panel::Editor(Edit::Rename(_))
            ));
            w.input("测试选择", cx);
            draw(w, cx);
            w.dispatch_action(Box::new(gpui::component::input::SelectAll), cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(view.read(cx).browser.tab(0).selected.len(), 1);
            assert_eq!(
                view.read(cx).input.read(cx).selected_value().as_ref(),
                "测试选择.md"
            );
            key("escape", w, cx);
            draw(w, cx);
            assert!(matches!(view.read(cx).panel, Panel::None));
            view.update(cx, |this, cx| this.act(Action::Edit(Edit::Address), w, cx));
            draw(w, cx);
            key("tab", w, cx);
            draw(w, cx);
            assert!(view.read(cx).dialog_focus.contains_focused(w, cx));
            assert!(!view.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            capture("dialog-focus.png", w, cx);
            key("shift-tab", w, cx);
            draw(w, cx);
            assert!(view.read(cx).input.read(cx).focus_handle(cx).is_focused(w));
            key("escape", w, cx);
            draw(w, cx);
            w.dispatch_action(Box::new(gpui::component::input::SelectAll), cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            assert_eq!(view.read(cx).browser.tab(0).selected.len(), 2);
            assert_eq!(
                std::fs::read_to_string(current.join("02-项目会议纪要.md")).unwrap(),
                brief
            );
            assert!(!current.join("测试选择.md").exists());
            view.update(cx, |this, cx| this.act(Action::Settings, w, cx));
            draw(w, cx);
            for _ in 0..12 {
                key("tab", w, cx);
                assert!(view.read(cx).dialog_focus.contains_focused(w, cx));
            }
            key("escape", w, cx);
        })
        .unwrap();

    // Replace just a file's stem, verify the bytes and undo from the toolbar.
    let original = current.join("02-项目会议纪要.md");
    let renamed = current.join("新标题.md");
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| {
                v.act(Action::View(View::Grid), w, cx);
                v.browser.select(0, 1, false, false);
                v.focus.focus(w, cx);
            });
            draw(w, cx);
            key("f2", w, cx);
            draw(w, cx);
            assert!(w.try_find("inline-rename").is_some());
            w.input("新标题", cx);
            capture("toolbar-grid.png", w, cx);
            assert_eq!(view.read(cx).input.read(cx).value().as_ref(), "新标题.md");
        })
        .unwrap();
    handle.update(cx, |_, w, cx| w.press("enter", cx)).unwrap();
    wait_for!(cx, view, |v| v.engine.can_undo()
        && v.browser.selected_paths(0) == std::slice::from_ref(&renamed)
        && !v.browser.tab(0).loading);
    assert!(!original.exists());
    assert_eq!(std::fs::read_to_string(&renamed).unwrap(), brief);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click("undo-2", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.engine.has_active()
        && v.browser.selected_paths(0) == std::slice::from_ref(&original)
        && !v.browser.tab(0).loading);
    assert!(!renamed.exists());
    assert_eq!(std::fs::read_to_string(&original).unwrap(), brief);
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| v.act(Action::View(View::Columns), w, cx));
        })
        .unwrap();
}
