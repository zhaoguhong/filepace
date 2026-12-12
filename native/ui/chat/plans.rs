use super::*;
use crate::{browser::Search, ui::panels::BatchRule};
mod group_move;
mod parse;
pub(in crate::ui) use group_move::GroupMove;
use parse::{Group, Plan};
pub(super) use parse::{INSTRUCTIONS, answer_text};

type Item = (PathBuf, bool);

fn plan(turn: &Turn) -> Option<Plan> {
    Plan::read(
        &turn.answer,
        turn.context.as_ref().map_or(0, |a| a.lines.len()),
        turn.asked_on,
    )
}

// A group button changes the selection itself. Only accept the original
// selection or exactly the last group chosen from this same card. The source
// snapshot, including any unsent items, must remain visible in its old order.
fn group_rows(
    browser: &Browser,
    original: &[Item],
    previous: Option<&Group>,
    requested: Option<&Group>,
) -> Option<Vec<usize>> {
    let side = browser.active_pane;
    let current = browser.selected_items(side);
    if current.len() != browser.tab(side).selected.len() {
        return None;
    }
    if current != original {
        let last = previous?;
        if !last
            .items
            .iter()
            .map(|&n| &original[n - 1])
            .eq(current.iter())
        {
            return None;
        }
    }
    let mut rows = Vec::with_capacity(original.len());
    for (index, entry) in browser.entries(side).iter().enumerate() {
        let (path, folder) = &original[rows.len()];
        if entry.path == *path && entry.is_dir == *folder {
            rows.push(index);
            if rows.len() == original.len() {
                break;
            }
        }
    }
    if rows.len() != original.len() {
        return None;
    }
    Some(match requested {
        None => rows,
        Some(group) => group.items.iter().map(|&n| rows[n - 1]).collect(),
    })
}

const STALE: &str = "选区或顺序已变化，请重新选择原项目，或用当前选区重新提问。";

impl Files {
    pub(super) fn plan_card(&self, i: usize, turn: &Turn, cx: &Context<Self>) -> Option<Div> {
        if turn.error.is_some() || (self.chat.busy() && i + 1 == self.chat.turns.len()) {
            return None;
        }
        let plan = plan(turn)?;
        let p = colors(cx);
        let mut card = col()
            .gap_1()
            .mt_1()
            .rounded_md()
            .p_2()
            .bg(p.sidebar)
            .text_xs();
        let hint = |s: &str| div().text_color(p.muted).child(s.to_owned());
        let action = |id: &'static str, icon: &str, label: &str, group: Option<usize>| {
            button((id, i), icon, label, p)
                .bg(p.selected)
                .text_color(p.accent)
                .on_click(cx.listener(move |this, _, w, cx| this.review_plan(i, group, w, cx)))
                .test_support()
        };
        let items = turn.context.as_ref().and_then(|a| a.selection.as_deref());
        match plan {
            Plan::Invalid => card = card.child(hint("无法校验这份建议。请调整问题后重试。")),
            Plan::Search(search) => {
                card = card
                    .child(hint("搜索条件 · 时间按修改日期"))
                    .child(
                        div()
                            .truncate()
                            .text_ellipsis_middle()
                            .child(turn.directory.display().to_string()),
                    )
                    .child(search.to_string())
                    .child(action("suggest-search", "search", "查看搜索条件", None));
            }
            Plan::Rename(rule) => {
                let Some(paths) = items.filter(|rows| (2..=10_000).contains(&rows.len())) else {
                    return Some(
                        card.child(hint("请附上同一文件夹中的已选项目，再生成改名预览。")),
                    );
                };
                let count = paths.len();
                card = card.child(hint(&format!("本机改名预览 · 共 {count} 项")));
                for (n, (path, folder)) in paths.iter().take(3).enumerate() {
                    let target = rule.target(path, *folder, n).unwrap_or_else(|e| e);
                    let sample = format!("{} → {}", name(path), target);
                    card = card.child(div().truncate().text_ellipsis_middle().child(sample));
                }
                card = card.child(action(
                    "suggest-rename",
                    "pencil",
                    &format!("预览全部 {count} 项改名"),
                    None,
                ));
            }
            Plan::Organize(groups) => {
                let context = turn.context.as_ref()?;
                let count = context.lines.len();
                if let Some(paths) = items {
                    if paths.len() < count {
                        return None;
                    }
                    card = card.child(hint(&format!(
                        "已分组 {count}/{} 项 · 移动前需选择目标并确认",
                        paths.len()
                    )));
                } else {
                    card = card.child(hint("分组预览 · 附上已选项目后可按组选择文件"));
                }
                for (index, group) in groups.iter().enumerate() {
                    let label = format!("选中 {} 项", group.items.len());
                    let mut group_view = col().gap_1();
                    let mut header = row().gap_1().child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(group.label.clone()),
                    );
                    if let Some(paths) = items {
                        let samples = group
                            .items
                            .iter()
                            .take(3)
                            .map(|&n| name(&paths[n - 1].0))
                            .collect::<Vec<_>>()
                            .join("、");
                        header = header
                            .child(
                                button(("select-group", i * 20 + index), "", &label, p)
                                    .text_color(p.accent)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.review_plan(i, Some(index), w, cx)
                                    }))
                                    .test_support(),
                            )
                            .child(
                                button(("move-group", i * 20 + index), "", "移到…", p)
                                    .text_color(p.accent)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.choose_group_folder(i, index, w, cx)
                                    }))
                                    .test_support(),
                            );
                        group_view = group_view
                            .child(header)
                            .child(div().truncate().text_color(p.muted).child(samples));
                    } else {
                        group_view = group_view
                            .child(header.child(hint(&format!("{} 项", group.items.len()))));
                        for &n in &group.items {
                            group_view = group_view.child(
                                div()
                                    .truncate()
                                    .text_color(p.muted)
                                    .child(context.lines[n - 1].clone()),
                            );
                        }
                    }
                    card = card.child(group_view);
                }
                if items.is_some() && turn.active_group.is_some() {
                    card = card.child(action("restore-selection", "", "恢复提问时的选区", None));
                }
            }
        }
        Some(card)
    }

    fn review_plan(
        &mut self,
        i: usize,
        group: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(turn) = self.chat.turns.get(i) else {
            return;
        };
        if !matches!(self.panel, Panel::None)
            || turn.error.is_some()
            || (self.chat.busy() && i + 1 == self.chat.turns.len())
        {
            return;
        }
        let Some(plan) = plan(turn) else { return };
        let side = self.browser.active_pane;
        let tab = self.browser.tab(side);
        cx.notify();
        if side != turn.side || turn.directory != tab.path || tab.unavailable {
            self.chat.notice = Some("请返回提问时的栏和文件夹，再查看建议。".into());
            return;
        }
        self.chat.notice = None;
        if let Plan::Search(search) = plan {
            self.review_search(&search, window, cx);
            return;
        }
        let Some(attachment) = turn.context.as_ref() else {
            return;
        };
        let Some(paths) = attachment.selection.as_deref() else {
            return;
        };
        if side != attachment.side
            || tab.loading
            || paths.is_empty()
            || paths.len() > 10_000
            || paths.len() < attachment.lines.len()
        {
            self.chat.notice = Some(STALE.into());
            return;
        }
        match plan {
            Plan::Rename(rule) => {
                if paths.len() < 2
                    || paths.len() != tab.selected.len()
                    || self.browser.selected_items(side) != paths
                {
                    self.chat.notice = Some(STALE.into());
                    return;
                }
                if paths
                    .iter()
                    .any(|(path, _)| path.parent() != paths[0].0.parent())
                {
                    self.chat.notice = Some("批量改名需要同一文件夹中的项目。".into());
                    return;
                }
                self.open_batch_rule(paths.to_vec(), rule, window, cx);
            }
            Plan::Organize(groups) => {
                let previous = turn.active_group.and_then(|n| groups.get(n));
                let requested = group.and_then(|n| groups.get(n));
                if group.is_some() && requested.is_none() {
                    return;
                }
                let Some(rows) = group_rows(&self.browser, paths, previous, requested) else {
                    self.chat.notice = Some(STALE.into());
                    return;
                };
                for (n, &row) in rows.iter().rev().enumerate() {
                    self.browser.select(side, row, false, n != 0);
                }
                self.chat.turns[i].active_group = group;
                self.restore_offsets[side] = None;
                self.scroll[side]
                    .scroll_to_item(rows[0] / self.grid_columns(window), ScrollStrategy::Nearest);
                self.focus.focus(window, cx);
            }
            Plan::Search(_) | Plan::Invalid => {}
        }
    }
}

#[cfg(feature = "ui-smoke")]
impl Files {
    pub(in crate::ui) fn demo_rule(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let side = self.browser.active_pane;
        let initial = self.browser.lead(side).unwrap();
        self.browser.select(side, 0, false, false);
        self.browser.select(side, 1, false, true);
        let turn = self.chat.turns.last_mut().unwrap();
        turn.answer = "建议保留原文件名并加序号。\n改名模板：归档-{n}-{name}".into();
        turn.context = Attachment::entries(&self.browser, true);
        self.browser.clear_selection(side);
        self.review_plan(0, None, w, cx);
        assert!(matches!(self.panel, Panel::None));
        assert!(self.chat.notice.is_some());
        self.browser.select(side, 0, false, false);
        self.browser.select(side, 1, false, true);
        self.review_plan(0, None, w, cx);
        assert!(matches!(&self.panel,Panel::Batch(view) if view.ready()==(None,None)));
        self.dismiss(w, cx);
        self.browser.select(side, initial, false, false);
    }

    pub(in crate::ui) fn demo_plans(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.browser.active_pane;
        let original = self.browser.lead(side).unwrap();
        let i = self.chat.turns.len();
        self.browser.select(side, 0, false, false);
        self.browser.select(side, 1, false, true);
        let selected = self.browser.selected_items(side);
        let before = self.browser.tab(side).search.clone();
        self.chat.turns.push(Turn {
            side,
            asked_on: chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            directory: self.browser.tab(side).path.clone(),
            context: Attachment::snapshot(&self.browser, true, true),
            answer: r#"FILEPACE {"action":"organize","groups":[{"label":"资料","items":[1]},{"label":"归档","items":[2]}]}"#.into(),
            ..Default::default()
        });
        assert!(self.plan_card(i, &self.chat.turns[i], cx).is_some());
        let original_paths = self.chat.turns[i]
            .context
            .as_mut()
            .unwrap()
            .selection
            .take();
        assert!(self.plan_card(i, &self.chat.turns[i], cx).is_some());
        self.review_plan(i, Some(0), window, cx);
        assert_eq!(self.browser.selected_items(side), selected);
        self.chat.turns[i].context.as_mut().unwrap().selection = original_paths;
        self.demo_group_move(i, window, cx);
        for n in [0, 1] {
            self.review_plan(i, Some(n), window, cx);
            assert_eq!(self.browser.selected_items(side), selected[n..n + 1]);
        }
        self.review_plan(i, None, window, cx);
        assert_eq!(self.browser.selected_items(side), selected);
        self.chat.turns[i].answer =
            r#"FILEPACE {"action":"affix","prefix":"归档-","suffix":""}"#.into();
        self.browser.clear_selection(side);
        self.review_plan(i, None, window, cx);
        assert!(matches!(self.panel, Panel::None));
        assert!(self.chat.notice.is_some());
        self.browser.select(side, 0, false, false);
        self.browser.select(side, 1, false, true);
        self.review_plan(i, None, window, cx);
        assert!(matches!(&self.panel, Panel::Batch(view) if view.ready() == (None, None)));
        self.dismiss(window, cx);
        self.chat.turns[i].answer = r#"FILEPACE {"action":"search","period":"last_month","category":"videos","over_mib":100}"#.into();
        let Plan::Search(query) = plan(&self.chat.turns[i]).unwrap() else {
            panic!()
        };
        assert_eq!(query.fields().date, "2025-12-01");
        assert_eq!(query.fields().until, "2025-12-31");
        self.chat.turns[i].side = 1 - side;
        self.review_plan(i, None, window, cx);
        assert!(matches!(self.panel, Panel::None));
        self.chat.turns[i].side = side;
        self.review_plan(i, None, window, cx);
        assert!(matches!(self.panel, Panel::Editor(Edit::Search)));
        assert_eq!(self.browser.tab(side).search, before);
        self.dismiss(window, cx);
        self.chat.turns.pop();
        self.browser.select(side, original, false, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    #[test]
    fn sample_stays_bounded_and_group_selection_rejects_stale_or_reordered_inputs() {
        let dir = tempfile::tempdir().unwrap();
        for n in 1..=126 {
            fs::write(dir.path().join(format!("{n:02}.txt")), "demo").unwrap();
        }
        let mut b = Browser::new(dir.path().into());
        let deadline = Instant::now() + Duration::from_secs(5);
        while b.tab(0).loading {
            b.poll();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        b.select(0, 0, false, false);
        let single = Attachment::entries(&b, true).unwrap();
        let list = Attachment::entries(&b, false).unwrap();
        assert!(single.matches(&b) && list.matches(&b));
        b.select(0, 1, false, false);
        assert!(!single.matches(&b));
        assert!(list.matches(&b));
        b.select_all(0);
        let attachment = Attachment::entries(&b, true).unwrap();
        let original = attachment.selection.as_deref().unwrap();
        assert_eq!(original.len(), 126);
        assert_eq!(attachment.lines.len(), 20);
        let first = Group {
            label: "资料".into(),
            items: vec![1, 3],
        };
        let second = Group {
            label: "图片".into(),
            items: vec![2, 4],
        };
        let rows = group_rows(&b, original, None, Some(&first)).unwrap();
        assert_eq!(rows, [0, 2]);
        b.select(0, rows[0], false, false);
        assert!(group_rows(&b, original, None, Some(&second)).is_none());
        b.select(0, rows[1], false, true);
        assert_eq!(
            group_rows(&b, original, Some(&first), Some(&second)).unwrap(),
            [1, 3]
        );
        assert_eq!(
            group_rows(&b, original, Some(&first), None).unwrap().len(),
            126
        );
        b.sort_by(0, Sort::Name);
        assert!(!list.matches(&b));
        assert!(group_rows(&b, original, Some(&first), Some(&second)).is_none());
        assert!(group_rows(&b, original, Some(&first), None).is_none());
        let turn = Turn {
            answer: r#"FILEPACE {"action":"number","template":"归档-{n}-{name}"}"#.into(),
            context: Some(attachment),
            ..Default::default()
        };
        let Plan::Rename(rule) = plan(&turn).unwrap() else {
            panic!()
        };
        let paths = turn.context.as_ref().unwrap().selection.as_ref().unwrap();
        let names = paths
            .iter()
            .enumerate()
            .map(|(index, (path, folder))| rule.target(path, *folder, index).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(names.len(), 126);
        assert_eq!(names[125], "归档-126-126.txt");
        let data = turn.request().to_string();
        assert!(!data.contains("126.txt"));
        assert!(!data.contains(dir.path().to_str().unwrap()));
    }
}
