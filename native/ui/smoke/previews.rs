use super::*;

pub(super) async fn pdf_pages(
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    side: usize,
    cx: &mut gpui::AsyncApp,
) {
    let source = view.read_with(cx, |f, _| f.browser.tab(side).path.join("印刷色样.pdf"));
    let before = std::fs::read(&source).unwrap();
    handle
        .update(cx, |_, window, cx| {
            key("escape", window, cx);
            draw(window, cx);
            view.update(cx, |this, cx| {
                this.focus_pane(side);
                if this.view(side) != View::Grid {
                    this.act(Action::View(View::Grid), window, cx);
                }
                let i = this
                    .browser
                    .entries(side)
                    .iter()
                    .position(|e| e.name == "印刷色样.pdf")
                    .unwrap();
                this.browser.select(side, i, false, false);
                cx.notify();
            });
            draw(window, cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| {
        v.browser
            .entries(side)
            .iter()
            .find(|e| e.name == "印刷色样.pdf")
            .is_some_and(|e| v.thumbnails.borrow().has(e, crate::preview::TILE, true))
    });
    handle
        .update(cx, |_, window, cx| {
            assert!(view.read(cx).thumbnails.borrow().count() > 0);
            capture("thumbnails.png", window, cx);
            key("space", window, cx);
        })
        .unwrap();
    let mut old_pages = Vec::new();
    for page in [1, 2] {
        wait_for!(
            cx,
            view,
            |v| matches!(v.panel, Panel::Image {page:n,pending:None, .. } if n==page)
        );
        handle
            .update(cx, |_, window, cx| {
                assert!(
                    matches!(view.read(cx).panel,Panel::Image{page:p,total:2,..} if p==page),
                    "{}",
                    view.read(cx).message
                );
                draw(window, cx);
            })
            .unwrap();
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
        handle
            .update(cx, |_, window, cx| {
                if let Panel::Image { image, .. } = &view.read(cx).panel {
                    old_pages.push(std::sync::Arc::downgrade(image));
                }
                capture(&format!("preview-{page}.png"), window, cx);
                key(if page == 1 { "right" } else { "space" }, window, cx);
            })
            .unwrap();
    }
    handle
        .update(cx, |_, window, cx| {
            assert!(matches!(view.read(cx).panel, Panel::None));
            draw(window, cx);
            draw(window, cx);
            assert_eq!(old_pages.len(), 2);
            assert!(old_pages.iter().all(|image| image.upgrade().is_none()));
        })
        .unwrap();
    assert_eq!(std::fs::read(source).unwrap(), before);
    eprintln!("Filepace PDF thumbnail, page turn and release OK");
}

pub(super) async fn check(handle: AnyWindowHandle, view: &Entity<Files>, cx: &mut gpui::AsyncApp) {
    wait_for!(cx, view, |v| {
        v.browser
            .entries(1)
            .iter()
            .find(|e| e.name == "渐变色卡.png")
            .is_some_and(|e| v.thumbnails.borrow().has(e, crate::preview::TILE, true))
    });
    pdf_pages(handle, view, 1, cx).await;
    handle
        .update(cx, |_, window, cx| {
            view.update(cx, |this, cx| {
                let entries = this.browser.entries(1);
                let image = entries
                    .iter()
                    .position(|e| e.name == "渐变色卡.png")
                    .unwrap();
                this.browser.select(1, image, false, true);
                assert_eq!(this.browser.tab(1).selected.len(), 2);
                this.act(Action::Preview, window, cx);
            });
        })
        .unwrap();
    for (name, key_name) in [
        ("印刷色样.pdf", "down"),
        ("渐变色卡.png", "up"),
        ("印刷色样.pdf", "space"),
    ] {
        wait_for!(cx, view, |v| matches!(v.panel, Panel::Image { .. }));
        handle
            .update(cx, |_, w, cx| {
                assert!(
                    matches!(&view.read(cx).panel,Panel::Image{path,..} if path.ends_with(name))
                );
                assert_eq!(view.read(cx).browser.tab(1).selected.len(), 2);
                draw(w, cx);
                key(key_name, w, cx);
            })
            .unwrap();
    }
    handle
        .update(cx, |_, window, cx| {
            view.update(cx, |this, cx| {
                let i = this
                    .browser
                    .entries(1)
                    .iter()
                    .position(|e| e.name == "印刷色样.pdf")
                    .unwrap();
                this.browser.select(1, i, false, false);
                cx.notify();
            });
            draw(window, cx);
            key(
                if cfg!(windows) {
                    "delete"
                } else {
                    "cmd-backspace"
                },
                window,
                cx,
            );
        })
        .unwrap();
    wait_for!(cx, view, |v| !matches!(v.panel, Panel::Loading(..)));
    let (source, target) = handle
        .update(cx, |_, window, cx| {
            assert!(matches!(view.read(cx).panel, Panel::ConfirmTrash(_)));
            capture("trash.png", window, cx);
            key("escape", window, cx);
            #[cfg(target_os = "macos")]
            {
                view.update(cx, |this, _| {
                    this.panel = panels::TrashView::panel(panels::TrashView::index(
                        filepace_engine::TrashReport {
                            items: vec![],
                            warnings: vec![],
                            access_denied: true,
                        },
                    ));
                });
                capture("trash-permission.png", window, cx);
                key("escape", window, cx);
            }
            assert!(matches!(view.read(cx).panel, Panel::None));
            view.update(cx, |this, cx| {
                let home = &this.browser.tab(1).path;
                let source = home.join("印刷色样.pdf");
                let target = home.join("发布素材");
                assert!(source.is_file() && this.engine.tasks().is_empty());
                this.browser.go(0, target.clone());
                this.browser.focus(1);
                this.act(Action::CopyToOther(false), window, cx);
                (source, target.join("印刷色样.pdf"))
            })
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.engine.has_active());
    let contents = crate::preview::fixture::pdf_fixture();
    assert_eq!(std::fs::read(&source).unwrap(), contents);
    assert_eq!(std::fs::read(&target).unwrap(), contents);
    // Only moves and renames have undo records. Move to a separate folder,
    // then prove undo restores the original without disturbing the copy.
    let moved = source
        .parent()
        .unwrap()
        .join("项目归档")
        .join(source.file_name().unwrap());
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| {
                this.browser.go(0, moved.parent().unwrap().into());
                this.browser.focus(1);
                this.act(Action::CopyToOther(true), w, cx);
            })
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.engine.has_active());
    assert_eq!(std::fs::read(&moved).unwrap(), contents);
    assert!(!source.exists());
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| this.act(Action::Undo, w, cx))
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.engine.has_active());
    assert_eq!(std::fs::read(source).unwrap(), contents);
    assert!(!moved.exists());
    assert_eq!(std::fs::read(target).unwrap(), contents);
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| this.act(Action::Usage, w, cx))
        })
        .unwrap();
    wait_for!(cx, view, |v| !matches!(v.panel, Panel::Loading(..)));
    handle
        .update(cx, |_, w, cx| {
            assert!(matches!(&view.read(cx).panel,Panel::Analysis(data,_) if data.files==13));
            capture("analysis.png", w, cx);
            for (mode, file) in [
                (analysis::Section::Treemap, "treemap.png"),
                (analysis::Section::Diagnosis, "diagnosis.png"),
            ] {
                view.update(cx, |this, cx| {
                    if let Panel::Analysis(_, section) = &mut this.panel {
                        *section = mode;
                        cx.notify();
                    }
                });
                capture(file, w, cx);
            }
            draw(w, cx);
            w.click("ask-analysis", cx);
            assert!(view.read(cx).chat.visible && !view.read(cx).chat.busy());
            capture("assistant-analysis.png", w, cx);
            w.click("open-biggest", cx);
            assert!(matches!(
                &view.read(cx).panel,
                Panel::Analysis(_, analysis::Section::Largest)
            ));
            key("escape", w, cx);
            view.update(cx, |this, cx| {
                this.act(Action::Assistant, w, cx);
                this.browser.focus(1);
                let target = this.browser.tab(1).path.join("会议纪要.md");
                this.act(Action::Edit(Edit::Tag(vec![target])), w, cx);
                this.tag_color = 6;
                this.input
                    .update(cx, |input, cx| input.set_value("待确认", w, cx));
            });
            capture("tag-color.png", w, cx);
            view.update(cx, |this, cx| {
                let Panel::Editor(edit) = &this.panel else {
                    panic!("Expected a tag editor")
                };
                this.submit(edit.clone(), "待确认".into(), w, cx);
            });
        })
        .unwrap();
    wait_for!(cx, view, |v| {
        v.tag_names.get("待确认") == Some(&6) && !v.browser.tab(1).loading
    });
    handle
        .update(cx, |_, w, cx| {
            assert_eq!(view.read(cx).tag_names.get("待确认"), Some(&6));
            w.click("disclose-locations", cx);
            w.click("sidebar-link-tags:待确认", cx);
            assert_eq!(
                view.read(cx).browser.tab(1).search.tag_filter(),
                Some(("待确认", 6))
            );
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(1).loading);
    handle
        .update(cx, |_, w, cx| {
            let this = view.read(cx);
            assert_eq!(this.browser.entries(1).len(), 1);
            let file = &this.browser.entries(1)[0];
            assert_eq!(file.name, "会议纪要.md");
            assert_eq!(
                std::fs::read_to_string(&file.path).unwrap(),
                "Filepace,测试资料\n".repeat(82)
            );
            assert!(this.browser.tab(0).search.is_empty());
            capture("tag-results.png", w, cx);
        })
        .unwrap();
}
