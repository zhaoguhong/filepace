use super::*;
use gpui::{Modifiers, Pixels, Point};
type Position = Point<Pixels>;

fn press(w: &mut Window, cx: &mut App, from: Position, toggle: bool) {
    let modifiers = Modifiers {
        platform: toggle && cfg!(target_os = "macos"),
        control: toggle && cfg!(windows),
        ..Default::default()
    };
    w.dispatch_event(
        PlatformInput::MouseDown(gpui::MouseDownEvent {
            position: from,
            button: MouseButton::Left,
            click_count: 1,
            modifiers,
            ..Default::default()
        }),
        cx,
    );
    draw(w, cx);
}

fn motion(w: &mut Window, cx: &mut App, to: Position) {
    w.dispatch_event(
        PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            modifiers: Default::default(),
        }),
        cx,
    );
    draw(w, cx);
    assert!(!cx.has_active_drag());
}

fn release(w: &mut Window, cx: &mut App, to: Position) {
    w.dispatch_event(
        PlatformInput::MouseUp(gpui::MouseUpEvent {
            position: to,
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    draw(w, cx);
}

fn selected(v: &Files, side: usize) -> Vec<usize> {
    let rows = v.browser.entries(side);
    let selected = rows
        .iter()
        .enumerate()
        .filter_map(|(i, e)| v.browser.tab(side).selected.contains(&e.path).then_some(i))
        .collect::<Vec<_>>();
    if let Some(&first) = selected.first() {
        let drag = v.browser.drag_items(side, &rows[first].path);
        assert_eq!(drag.len(), selected.len());
        for ((path, folder), &i) in drag.iter().zip(&selected) {
            assert_eq!(path, &rows[i].path);
            assert_eq!(*folder, rows[i].is_dir);
        }
    }
    selected
}

pub(super) fn check(handle: AnyWindowHandle, view: &Entity<Files>, cx: &mut gpui::AsyncApp) {
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            let original = view.read(cx).browser.tab(0).view;
            let viewport = view.read(cx).scroll[0].0.borrow().base_handle.bounds();
            let blank = |i, w: &Window| {
                point(
                    viewport.left() + px(270.),
                    w.find(("left-label", i)).bounds().center().y,
                )
            };
            let start = blank(1usize, w);
            let end = w.find(("left-label", 4usize)).bounds().center();
            press(w, cx, start, false);
            assert!(
                view.read(cx).marquee.is_some(),
                "list background, viewport {viewport:?}, start {start:?}"
            );
            motion(w, cx, end);
            assert_eq!(view.read(cx).marquee_count(0), Some(4));
            capture("marquee-list.png", w, cx);
            release(w, cx, end);
            assert_eq!(selected(view.read(cx), 0), [1, 2, 3, 4]);
            press(w, cx, blank(2, w), true);
            let top = blank(0, w);
            motion(w, cx, top);
            release(w, cx, top);
            assert_eq!(selected(view.read(cx), 0), [0, 3, 4]);
            press(w, cx, start, false);
            motion(w, cx, end);
            key("escape", w, cx);
            release(w, cx, end);
            assert_eq!(selected(view.read(cx), 0), [0, 3, 4]);
            press(w, cx, start, false);
            release(w, cx, start);
            if cfg!(windows) {
                assert_eq!(selected(view.read(cx), 0), [1]);
                view.update(cx, |v, _| v.browser.clear_selection(0));
            } else {
                assert!(selected(view.read(cx), 0).is_empty());
            }
            press(w, cx, start, false);
            motion(w, cx, end);
            view.update(cx, |v, _| v.browser.sort_by(0, Sort::Name));
            release(w, cx, end);
            assert!(selected(view.read(cx), 0).is_empty());
            view.update(cx, |v, _| v.browser.sort_by(0, Sort::Name));
            for mode in [View::Columns, View::Grid] {
                view.update(cx, |v, cx| v.act(Action::View(mode), w, cx));
                draw(w, cx);
                let b = view.read(cx).scroll[0].0.borrow().base_handle.bounds();
                let cols = view.read(cx).grid_columns(w);
                let start = point(b.left() + px(2.), b.top() + px(2.));
                let last = if mode == View::Grid { cols + 1 } else { 2 };
                let end = w.find(("left-label", last)).bounds().center();
                press(w, cx, start, false);
                motion(w, cx, end);
                if mode == View::Grid {
                    capture("marquee-grid.png", w, cx);
                }
                release(w, cx, end);
                let expected = if mode == View::Grid {
                    vec![0, 1, cols, cols + 1]
                } else {
                    vec![0, 1, 2]
                };
                assert_eq!(selected(view.read(cx), 0), expected);
                view.update(cx, |v, _| v.browser.clear_selection(0));
            }
            view.update(cx, |v, cx| {
                v.act(Action::View(View::List), w, cx);
                v.browser.tab_mut(0).view = original;
                v.save();
            });
            draw(w, cx);
        })
        .unwrap();
}

pub(super) fn split(view: &Entity<Files>, w: &mut Window, cx: &mut App) {
    draw(w, cx);
    let b = view.read(cx).scroll[0].0.borrow().base_handle.bounds();
    let start = point(b.left() + px(2.), b.top() + px(2.));
    let end = w.find(("right-label", 1usize)).bounds().center();
    press(w, cx, start, false);
    motion(w, cx, end);
    release(w, cx, end);
    assert_eq!(selected(view.read(cx), 0), [0, 1]);
    assert_eq!(selected(view.read(cx), 1), [1]);
    assert!(!view.read(cx).engine.has_active());
    view.update(cx, |v, _| v.browser.select(0, 0, false, false));
    draw(w, cx);
}

pub(super) fn edge(view: &Entity<Files>, w: &mut Window, cx: &mut App) {
    let scroll = view.read(cx).scroll[0].0.borrow().base_handle.clone();
    let b = scroll.bounds();
    let start = point(b.left() + px(2.), b.top() + px(2.));
    let end = point(b.right() - px(12.), b.bottom() - px(1.));
    press(w, cx, start, false);
    motion(w, cx, end);
    for _ in 0..12 {
        draw(w, cx);
    }
    let down = scroll.offset().y;
    assert!(down < -px(100.));
    release(w, cx, end);
    let first = selected(view.read(cx), 0);
    assert_eq!(first[0], 0);
    assert!(first.len() > view.read(cx).grid_columns(w) * 5);
    press(w, cx, point(start.x, end.y - px(22.)), false);
    let top = point(end.x, start.y);
    motion(w, cx, top);
    for _ in 0..6 {
        draw(w, cx);
    }
    assert!(scroll.offset().y > down);
    release(w, cx, top);
    assert!(!selected(view.read(cx), 0).is_empty());
    view.update(cx, |v, _| v.browser.clear_selection(0));
}
