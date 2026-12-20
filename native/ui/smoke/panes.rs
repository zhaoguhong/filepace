//! Exercise a live recursive result while the destination has its own batch.
use super::*;
use crate::browser::{Search, SearchFields};
use std::fs;

pub(super) async fn check(
    root: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let left = root.join("待整理");
    let right = root.join("已挑选");
    fs::create_dir_all(left.join("旅行")).unwrap();
    fs::create_dir(&right).unwrap();
    let source = left.join("旅行/日出.txt");
    fs::write(&source, "清晨").unwrap();
    for i in 0..80 {
        fs::write(right.join(format!("保留-{i:02}.txt")), "保留").unwrap();
    }
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| {
                v.dismiss(w, cx);
                if !v.browser.split {
                    v.act(Action::Split, w, cx);
                }
                for (side, dir) in [left.clone(), right.clone()].into_iter().enumerate() {
                    v.focus_pane(side);
                    v.act(Action::Go(dir), w, cx);
                    v.act(Action::View(View::List), w, cx);
                }
            });
            draw(w, cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading
        && !v.browser.tab(1).loading
        && v.browser.entries(1).len() == 80);
    let (selected, offset) = handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| {
                v.browser.set_filter(1, "保留".into());
                v.browser.select_box(1, 50..52, false);
                v.scroll[1].scroll_to_item(50, ScrollStrategy::Top);
                v.focus_pane(0);
                cx.notify();
            });
            draw(w, cx);
            draw(w, cx);
            view.update(cx, |v, cx| {
                let selected = v.browser.selected_paths(1);
                let y = v.scroll[1].0.borrow().base_handle.offset().y;
                assert_eq!(selected.len(), 2);
                assert!(y < px(0.));
                let query = Search::new(SearchFields {
                    query: "日出".into(),
                    exhaustive: true,
                    ..Default::default()
                })
                .unwrap();
                v.navigate(0, |b| b.search_with(0, query));
                cx.notify();
                (selected, y)
            })
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading
        && v.browser.entries(0).len() == 1);
    let check_peer = |v: &Files| {
        assert_eq!(v.browser.active_pane, 0);
        assert_eq!(v.browser.tab(1).filter, "保留");
        assert_eq!(v.browser.selected_paths(1), selected);
        assert_eq!(v.scroll[1].0.borrow().base_handle.offset().y, offset);
    };
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            view.update(cx, |v, cx| {
                check_peer(v);
                v.browser.select(0, 0, false, false);
                v.act(Action::Preview, w, cx);
            });
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(v.panel, Panel::Document { .. }));
    handle
        .update(cx, |_, w, cx| {
            capture("panes-recursive-preview.png", w, cx);
            key("escape", w, cx);
            draw(w, cx);
            check_peer(view.read(cx));
            view.update(cx, |v, cx| {
                let active = v.browser.panes[0].active;
                v.act(Action::NewTab, w, cx);
                v.act(Action::Activate(active), w, cx);
                v.browser.refresh();
            });
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading
        && !v.browser.tab(1).loading);
    let search_version = view.read_with(cx, |v, _| v.browser.row_version(0));
    handle
        .update(cx, |_, w, cx| {
            capture("panes-recursive.png", w, cx);
            check_peer(view.read(cx));
            view.update(cx, |v, cx| {
                assert_eq!(v.browser.selected_paths(0), std::slice::from_ref(&source));
                v.browser.set_filter(1, String::new());
                v.browser.select_box(1, 50..52, false);
                v.act(Action::CopyToOther(false), w, cx);
            });
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.engine.has_active()
        && !v.browser.tab(1).loading
        && v.browser.entries(1).len() == 81);
    handle
        .update(cx, |_, w, cx| {
            capture("panes-copy-selection.png", w, cx);
            let v = view.read(cx);
            assert_eq!(v.browser.active_pane, 0);
            assert_eq!(
                v.browser.row_version(0),
                search_version,
                "copying out of a search must not rerun that search"
            );
            assert_eq!(v.browser.selected_paths(1), selected);
            assert_eq!(v.browser.selected_paths(0), std::slice::from_ref(&source));
        })
        .unwrap();
    let (original, tabs, before_locate) = handle
        .update(cx, |_, w, cx| {
            let saved = view.update(cx, |v, cx| {
                v.focus_pane(1);
                let pane = &v.browser.panes[1];
                let saved = (
                    pane.active,
                    pane.tabs.len(),
                    v.scroll[1].0.borrow().base_handle.offset().y,
                );
                v.act(Action::Tasks, w, cx);
                saved
            });
            draw(w, cx);
            w.click(("all-results", 0usize), cx);
            draw(w, cx);
            w.click(("result-target", 0usize), cx);
            saved
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(1).loading
        && v.browser.single_entry(1).is_some());
    handle
        .update(cx, |_, w, cx| {
            capture("panes-locate.png", w, cx);
            view.update(cx, |v, cx| {
                assert_eq!(v.browser.active_pane, 1);
                assert_eq!(v.browser.panes[1].tabs.len(), tabs + 1);
                assert_eq!(
                    v.browser
                        .single_entry(1)
                        .unwrap()
                        .path
                        .canonicalize()
                        .unwrap(),
                    right.join("日出.txt").canonicalize().unwrap()
                );
                v.act(Action::Activate(original), w, cx);
            });
            draw(w, cx);
            capture("panes-back.png", w, cx);
            let v = view.read(cx);
            assert_eq!(v.browser.selected_paths(1), selected);
            assert_eq!(v.scroll[1].0.borrow().base_handle.offset().y, before_locate);
            assert_eq!(v.browser.row_version(0), search_version);
            assert_eq!(v.browser.selected_paths(0), std::slice::from_ref(&source));
        })
        .unwrap();
    assert_eq!(fs::read(&source).unwrap(), "清晨".as_bytes());
    assert_eq!(
        fs::read(right.join("日出.txt")).unwrap(),
        fs::read(source).unwrap()
    );
}
