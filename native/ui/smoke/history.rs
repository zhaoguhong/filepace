//! Measurements include opening the real task panel and drawing one GPUI
//! frame. File creation, transfers and screenshot encoding stay outside it.
use super::*;
use std::{fs, time::Instant};

pub(super) async fn check(
    root: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let left = root.join("任务记录/未整理");
    let right = root.join("任务记录/归档");
    fs::create_dir_all(&left).unwrap();
    fs::create_dir(&right).unwrap();
    let engine = view.read_with(cx, |v, _| v.engine.clone());
    engine.clear_history();
    let first = left.join("湖边.jpg");
    let second = left.join("森林.jpg");
    fs::write(&first, b"first").unwrap();
    fs::write(&second, b"second").unwrap();
    fs::write(right.join("湖边.jpg"), b"old").unwrap();
    let id = engine
        .copy(vec![first.clone(), second.clone()], right.clone())
        .unwrap();
    wait_for!(cx, view, |v| v
        .tasks
        .first()
        .is_some_and(|t| t.id == id && t.conflict.is_some()));
    engine.cancel(&id).unwrap();
    wait_for!(cx, view, |v| v.tasks[0].remaining_count == 2);
    handle
        .update(cx, |_, w, cx| {
            if matches!(view.read(cx).panel, Panel::Tasks) {
                key("escape", w, cx);
            }
        })
        .unwrap();

    for i in 1..=99 {
        let path = left.join(format!("照片-{i:02}.jpg"));
        fs::write(&path, [i]).unwrap();
        engine.copy(vec![path], right.clone()).unwrap();
    }
    wait_for!(cx, view, |v| v.tasks.len() == 100
        && v.tasks.iter().all(|t| !t.active()));
    for i in 1..=99 {
        let name = format!("照片-{i:02}.jpg");
        assert_eq!(fs::read(left.join(&name)).unwrap(), [i]);
        assert_eq!(fs::read(right.join(name)).unwrap(), [i]);
    }
    handle
        .update(cx, |_, w, cx| {
            let repeats = if std::env::var_os("FILEPACE_SMOKE_BENCH_HISTORY").is_some() {
                12
            } else {
                1
            };
            let mut times = Vec::new();
            for n in 0..repeats {
                assert!(matches!(view.read(cx).panel, Panel::None));
                let start = Instant::now();
                view.update(cx, |v, cx| v.act(Action::Tasks, w, cx));
                draw(w, cx);
                times.push(start.elapsed());
                if n + 1 < repeats {
                    key("escape", w, cx);
                    draw(w, cx);
                }
            }
            if times.len() > 1 {
                let first = times.remove(0);
                times.sort_unstable();
                eprintln!(
                    "Filepace 100 tasks to frame: first {first:?}, median {:?} over 11 opens",
                    times[5]
                );
            }
            capture("history-list.png", w, cx);
            assert!(w.try_find(("all-results", 8usize)).is_none());
            w.click("history-next", cx);
            draw(w, cx);
            w.click("history-prev", cx);
            draw(w, cx);
            assert!(w.try_find("history-prev").is_none());
            w.click("history-attention", cx);
            capture("history-flagged.png", w, cx);
            assert!(w.try_find("history-next").is_none());
            assert!(w.try_find("clear").is_none());
            w.click(("review-remaining", 0usize), cx);
            draw(w, cx);
            assert_eq!(view.read(cx).task_ui.checked_files(), Some(2));
            key("escape", w, cx);
            draw(w, cx);
            w.click("history-all", cx);
            draw(w, cx);
            w.click("clear", cx);
            capture("history-clear.png", w, cx);
            assert!(w.try_find("history-clean").is_some());
            key("escape", w, cx);
            draw(w, cx);
            assert_eq!(view.read(cx).tasks.len(), 100);
            w.click("clear", cx);
            draw(w, cx);
            w.click("history-clean", cx);
            capture("history-retained.png", w, cx);
            assert_eq!(view.read(cx).tasks.len(), 1);
            assert_eq!(view.read(cx).tasks[0].id, id);
            assert!(w.try_find(("review-remaining", 0usize)).is_some());
            w.click("clear", cx);
            draw(w, cx);
            assert!(w.try_find("history-clean").is_none());
            w.click("history-clear-all", cx);
            draw(w, cx);
            assert!(view.read(cx).tasks.is_empty());
            key("escape", w, cx);
        })
        .unwrap();
    assert_eq!(fs::read(&first).unwrap(), b"first");
    assert_eq!(fs::read(&second).unwrap(), b"second");
    assert_eq!(fs::read(right.join("湖边.jpg")).unwrap(), b"old");
    assert!(!right.join("森林.jpg").exists());
    for i in 1..=99 {
        let name = format!("照片-{i:02}.jpg");
        assert_eq!(fs::read(left.join(&name)).unwrap(), [i]);
        assert_eq!(fs::read(right.join(name)).unwrap(), [i]);
    }
    engine.clear_history();
}
