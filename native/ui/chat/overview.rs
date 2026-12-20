//! A non-recursive summary of loaded rows. This must never enumerate a folder,
//! read file contents or turn a summary row into a selectable file.
use super::*;
use std::collections::BTreeMap;

#[derive(Clone, PartialEq)]
pub(super) struct Rows {
    version: u64,
    selected_rows: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Scope {
    Selection,
    List,
}

impl Scope {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Selection => "选区概况",
            Self::List => "列表概况",
        }
    }

    // A hint opens a review, never a provider request. Don't infer a request
    // for the entire listing from a missing selection or a search instruction.
    fn suggest(question: &str, has_selection: bool) -> Option<Self> {
        let lower = question.to_ascii_lowercase();
        let mentions = |terms: &[&str]| terms.iter().any(|word| lower.contains(word));
        if mentions(&[
            "选中的",
            "已选",
            "我选中",
            "刚选中",
            "所选",
            "选的文件",
            "选区",
            "selected item",
            "selected file",
            "my selection",
        ]) {
            return has_selection.then_some(Self::Selection);
        }
        if mentions(&["搜索", "查找", "找出", "搜一下", "search for", "find files"])
            && !mentions(&["搜索结果", "search results"])
        {
            return None;
        }
        if mentions(&[
            "当前目录",
            "当前文件夹",
            "这个目录",
            "这个文件夹",
            "当前列表",
            "这个列表",
            "搜索结果",
            "筛选结果",
            "this folder",
            "current folder",
            "current directory",
            "search results",
        ]) {
            return Some(Self::List);
        }
        if mentions(&[
            "这些文件",
            "这几个文件",
            "这批文件",
            "这些项目",
            "these files",
            "these items",
        ]) {
            return Some(if has_selection {
                Self::Selection
            } else {
                Self::List
            });
        }
        if has_selection
            && mentions(&[
                "批量改名",
                "批量重命名",
                "按类型分组",
                "按日期分组",
                "rename these",
            ])
        {
            return Some(Self::Selection);
        }
        None
    }

    fn for_turn(question: &str, selected: bool, prior: &[Prior<'_>]) -> Option<Self> {
        if let Some(scope) = Scope::suggest(question, selected) {
            return Some(scope);
        }
        // A comparison follow-up can refer to a different folder implicitly.
        // Never widen a previous selection to the whole new folder.
        let last = prior.last().filter(|p| p.elsewhere())?;
        // A formatting follow-up can have no attachment of its own. Only
        // look back through consecutive turns at that same location. Stop at
        // the first attachment, even if it's a report or an individual item.
        let previous = prior
            .iter()
            .rev()
            .map(|p| p.turn)
            .take_while(|t| t.directory == last.turn.directory && t.side == last.turn.side)
            .find_map(|t| t.context.as_ref())?;
        if previous.directory.is_none()
            || (previous.items.is_empty() && previous.overview.is_none())
        {
            return None;
        }
        let q = question
            .trim()
            .trim_end_matches(['？', '?', '。'])
            .trim_end()
            .to_ascii_lowercase();
        if matches!(
            q.as_str(),
            "这里呢"
                | "这边呢"
                | "那这边呢"
                | "那这里呢"
                | "这个呢"
                | "另一边呢"
                | "what about here"
                | "how about here"
        ) || (["和刚才", "跟刚才", "和上一个", "跟上一个"]
            .iter()
            .any(|word| q.contains(word))
            && ["区别", "对比", "比较", "不同", "差别"]
                .iter()
                .any(|word| q.contains(word)))
        {
            return if previous.selected {
                selected.then_some(Scope::Selection)
            } else {
                Some(Scope::List)
            };
        }
        None
    }
}

impl Rows {
    // Remember row indices instead of retaining every path for large selections.
    // The version changes whenever a layout or projection replaces these rows.
    pub(super) fn selection(b: &Browser) -> Option<Self> {
        let side = b.active_pane;
        let tab = b.tab(side);
        let selected_rows = b
            .entries(side)
            .iter()
            .enumerate()
            .filter_map(|(i, row)| tab.selected.contains(&row.path).then_some(i))
            .collect::<Vec<_>>();
        (selected_rows.len() == tab.selected.len()).then_some(Self {
            version: b.row_version(side),
            selected_rows,
        })
    }

    pub(super) fn stale(&self, b: &Browser, selected: bool) -> bool {
        let side = b.active_pane;
        let tab = b.tab(side);
        if tab.loading || tab.unavailable || self.version != b.row_version(side) {
            return true;
        }
        if !selected {
            return false;
        }
        tab.select_after_load
            || tab.restoring_selection()
            || tab.selected.len() != self.selected_rows.len()
            || self.selected_rows.iter().any(|&i| {
                b.entries(side)
                    .get(i)
                    .is_none_or(|e| !tab.selected.contains(&e.path))
            })
    }
}

impl Attachment {
    pub(super) fn list_label(b: &Browser, selected: bool) -> String {
        let side = b.active_pane;
        let tab = b.tab(side);
        let mut parts = Vec::new();
        if b.split {
            parts.push(if side == 0 { "左栏" } else { "右栏" });
        }
        if !tab.search.is_empty() {
            parts.push("搜索结果");
        }
        if !tab.filter.trim().is_empty() {
            parts.push("已筛选");
        }
        parts.push(if selected {
            "已选项目"
        } else {
            "当前列表"
        });
        parts.join(" · ")
    }

    pub(super) fn overview(b: &Browser, scope: Scope) -> Result<Self, &'static str> {
        let side = b.active_pane;
        let tab = b.tab(side);
        let selected = scope == Scope::Selection;
        if tab.loading
            || tab.unavailable
            || (selected && (tab.select_after_load || tab.restoring_selection()))
        {
            return Err("请等列表载入完成后再查看概况。");
        }
        let mut selected_rows = Vec::new();
        let mut kinds = BTreeMap::<_, (usize, u64)>::new();
        let (mut files, mut folders, mut links, mut bytes) = (0usize, 0usize, 0usize, 0u64);
        for (i, e) in b.entries(side).iter().enumerate() {
            if selected {
                if !tab.selected.contains(&e.path) {
                    continue;
                }
                selected_rows.push(i);
            }
            if e.is_link && e.cloud.is_none() {
                links += 1;
            } else if e.is_dir {
                folders += 1;
            } else {
                files += 1;
                bytes = bytes.saturating_add(e.size);
                let (count, total) = kinds.entry(crate::usage::category(&e.path)).or_default();
                *count += 1;
                *total = total.saturating_add(e.size);
            }
        }
        if selected && (selected_rows.is_empty() || selected_rows.len() != tab.selected.len()) {
            return Err("请先在当前列表中选择项目。");
        }
        let total = files + folders + links;
        let mut counts = Vec::new();
        if files > 0 {
            counts.push(format!("{files} 个文件，合计 {}", display_size(bytes)));
        }
        if folders > 0 {
            counts.push(format!("{folders} 个文件夹（未统计内部文件）"));
        }
        if links > 0 {
            counts.push(format!("{links} 个链接（未统计目标）"));
        }
        let mut lines = vec![if total == 0 {
            "当前列表没有显示任何项目".into()
        } else {
            counts.join(" · ")
        }];
        if !kinds.is_empty() {
            let mut kinds = kinds.into_iter().collect::<Vec<_>>();
            kinds.sort_by_key(|(_, (count, bytes))| std::cmp::Reverse((*bytes, *count)));
            lines.push(
                kinds
                    .into_iter()
                    .map(|(name, (count, bytes))| {
                        format!("{name} {count} 个（{}）", display_size(bytes))
                    })
                    .collect::<Vec<_>>()
                    .join("，"),
            );
        }
        Ok(Self {
            side,
            directory: Some(tab.path.clone()),
            selected,
            total,
            label: format!("{} · {total} 项概况", Self::list_label(b, selected)),
            overview: Some(lines),
            review: Review::new(b, selected),
            rows: Some(Rows {
                version: b.row_version(side),
                selected_rows,
            }),
            ..Default::default()
        })
    }
}

impl Files {
    pub(super) fn suggest_overview(&self, question: &str, prior: &[Prior<'_>]) -> Option<Scope> {
        if self.chat.attachment.is_some() || self.detached() || question.trim().is_empty() {
            return None;
        }
        let tab = self.browser.tab(self.browser.active_pane);
        let selected = !tab.selected.is_empty();
        Scope::for_turn(question, selected, prior)
    }

    pub(super) fn attach_overview(&mut self, scope: Scope) {
        if self.detached() {
            self.chat.notice = Some("请先返回固定目录，或取消固定。".into());
            return;
        }
        match Attachment::overview(&self.browser, scope) {
            Ok(a) => {
                self.chat.attachment = Some(a);
                self.chat.notice = None;
            }
            Err(message) => self.chat.notice = Some(message.into()),
        }
    }

    pub(super) fn preview_context(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(scope) =
            self.suggest_overview(&self.chat.input.read(cx).value(), &self.prior_turns(false))
        {
            self.attach_overview(scope);
        }
        self.show_scope(false, w, cx);
    }
}

#[cfg(feature = "ui-smoke")]
impl Files {
    pub(in crate::ui) fn demo_overview(&self, selected: bool, names: bool) {
        assert!(matches!(self.panel, Panel::ChatScope { .. }));
        assert!(!self.chat.busy());
        let attachment = self.chat.attachment.as_ref().unwrap();
        let side = self.browser.active_pane;
        let expected = if selected {
            self.browser.tab(side).selected.len()
        } else {
            self.browser.entries(side).len()
        };
        assert!(attachment.matches(&self.browser));
        assert_eq!(attachment.total, expected);
        assert_eq!(attachment.selected, selected);
        assert_eq!(
            attachment.lines.len(),
            if names { expected.min(20) } else { 0 }
        );
        assert_eq!(attachment.overview.is_some(), !names);
    }

    pub(in crate::ui) fn demo_overview_sent(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.chat.poll();
        assert_eq!(self.chat.turns.len(), 1);
        let turn = &self.chat.turns[0];
        assert!(turn.error.is_none() && !turn.answer.is_empty());
        let request = turn.request();
        assert_eq!(request["attachment"], json!([]));
        assert!(!request["summary"].as_array().unwrap().is_empty());
        assert!(!request.to_string().contains("工作资料"));
        // An action can continue the conversation without replacing its turns.
        self.chat.begin_draft(None, "换个分组方式", w, cx);
        assert_eq!(self.prior_turns(false).len(), 1);
        self.chat.reset(w, cx);
    }

    pub(in crate::ui) fn demo_cross_folder(&self, include: bool) {
        assert!(matches!(self.panel, Panel::ChatScope { .. }));
        assert!(!self.chat.busy());
        assert_eq!(self.chat.turns.len(), 1);
        self.demo_overview(false, false);
        assert_eq!(self.chat.attachment.as_ref().unwrap().side, 0);
        let prior = self.prior_turns(false);
        assert_eq!(prior.len(), usize::from(include));
        if include {
            assert_eq!(prior[0].request()["location"], "其他目录 1 · 另一栏");
            assert!(!prior[0].request().to_string().contains("独立备份"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    fn loaded(b: &mut Browser) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while b.tab(b.active_pane).loading {
            b.poll();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn suggestions_distinguish_selection_list_search_and_general_questions() {
        for question in [
            "按类型整理这些文件",
            "刚选的文件占多大",
            "Explain the Selected Files",
        ] {
            assert_eq!(Scope::suggest(question, true), Some(Scope::Selection));
        }
        assert_eq!(Scope::suggest("选中的文件", false), None);
        assert_eq!(
            Scope::suggest("这个文件夹主要是些什么？", true),
            Some(Scope::List)
        );
        assert_eq!(Scope::suggest("分析搜索结果", false), Some(Scope::List));
        for text in [
            "上次的规则可以重用吗",
            "在当前目录找出视频",
            "什么是 PDF？",
            "find files in this folder",
        ] {
            assert_eq!(Scope::suggest(text, true), None);
        }
    }

    #[test]
    fn overview_excludes_nested_items_names_contents_paths_and_filter_text() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("private-root");
        fs::create_dir_all(root.join("secret-folder")).unwrap();
        fs::write(root.join("secret-folder/do-not-list.png"), b"private-image").unwrap();
        fs::write(root.join("secret.txt"), b"private-body").unwrap();
        fs::write(root.join("unrelated.png"), b"image").unwrap();
        let mut browser = Browser::new(root.clone());
        loaded(&mut browser);
        let all = Attachment::overview(&browser, Scope::List).unwrap();
        assert!(all.matches(&browser));
        assert_eq!(all.total, 3);
        assert!(all.summary().next().unwrap().contains("17 B"));
        assert!(all.summary().nth(1).unwrap().contains("图片 1 个"));
        browser.set_filter(0, "secret".to_string());
        assert!(!all.matches(&browser));
        assert!(all.stale(&browser));
        let filtered = Attachment::overview(&browser, Scope::List).unwrap();
        assert!(filtered.matches(&browser) && filtered.needs_review());
        assert_eq!(filtered.total, 2);
        let sent = Turn {
            context: Some(filtered),
            ..Default::default()
        }
        .request();
        assert_eq!(sent["attachment"], json!([]));
        assert_eq!(sent["scope"], "已筛选 · 当前列表 · 2 项概况");
        let data = sent.to_string();
        assert!(
            data.contains("1 个文件，合计 12 B")
                && data.contains("1 个文件夹")
                && data.contains("文档 1 个（12 B）")
        );
        for secret in [
            "图片",
            "secret",
            "private",
            "do-not-list",
            "unrelated",
            ".txt",
            &root.to_string_lossy(),
        ] {
            assert!(!data.contains(secret), "{data}");
        }
        assert_eq!(fs::read(root.join("secret.txt")).unwrap(), b"private-body");
        assert_eq!(
            fs::read(root.join("secret-folder/do-not-list.png")).unwrap(),
            b"private-image"
        );
    }

    #[test]
    fn overview_counts_beyond_the_name_sample_and_checks_equal_size_selections_and_panes() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..72 {
            fs::write(
                dir.path().join(format!("undisclosed-{i:02}.pdf")),
                b"sample",
            )
            .unwrap();
        }
        let mut b = Browser::new(dir.path().to_path_buf());
        loaded(&mut b);
        b.toggle_split();
        b.focus(1);
        loaded(&mut b);
        assert!(Attachment::overview(&b, Scope::Selection).is_err());
        b.select_box(1, 0..21, false);
        let selected = Attachment::overview(&b, Scope::Selection).unwrap();
        assert_eq!(selected.label, "右栏 · 已选项目 · 21 项概况");
        assert!(selected.matches(&b));
        assert!(
            selected
                .summary()
                .nth(1)
                .unwrap()
                .contains("文档 21 个（126 B）")
        );
        assert!(selected.selection.is_none() && selected.lines.is_empty());
        assert_eq!(Attachment::entries(&b, true).unwrap().lines.len(), 20);
        b.focus(0);
        assert!(!selected.matches(&b));
        b.focus(1);
        b.select(1, 20, false, true);
        b.select(1, 21, false, true);
        assert!(!selected.matches(&b));
        assert!(selected.stale(&b));
        assert!(b.tab(0).selected.is_empty());
        b.select_box(1, 0..71, false);
        let large = Attachment::overview(&b, Scope::Selection).unwrap();
        b.select(1, 70, false, true);
        b.select(1, 71, false, true);
        assert!(large.stale(&b));
        assert!(
            !large.matches(&b),
            "all rows must be rechecked before sending"
        );
    }

    #[test]
    fn replacing_a_layout_invalidates_an_overview_at_the_same_location() {
        let dir = tempfile::tempdir().unwrap();
        let listed = |name: &str| {
            fs::write(dir.path().join(name), b"sample").unwrap();
            let mut b = Browser::new(dir.path().into());
            loaded(&mut b);
            b.select(0, 0, false, false);
            b
        };
        let original = listed("first.png");
        let list = Attachment::overview(&original, Scope::List).unwrap();
        let selection = Attachment::overview(&original, Scope::Selection).unwrap();
        drop(original);
        fs::remove_file(dir.path().join("first.png")).unwrap();
        let restored = listed("second.zip");
        for old in [list, selection] {
            assert!(!old.matches(&restored));
            assert!(old.stale(&restored));
        }
    }

    #[test]
    fn selection_review_follows_changes_outside_the_sample_and_lead() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..100 {
            fs::write(dir.path().join(format!("photo-{i:03}.jpg")), b"").unwrap();
        }
        let mut b = Browser::new(dir.path().into());
        loaded(&mut b);
        b.select_box(0, 0..99, false);
        let original = Attachment::overview(&b, Scope::Selection).unwrap();
        let names = Attachment::entries(&b, true).unwrap();
        // A marquee swaps a middle row and lands back on the same last row.
        b.select_box(0, (0..99).map(|i| if i == 83 { 99 } else { i }), false);
        assert_eq!(b.lead(0), Some(98));
        for a in [&original, &names] {
            assert!(!a.matches(&b));
            assert!(a.stale(&b));
        }
        b.select_box(0, 0..99, false);
        for a in [&original, &names] {
            assert!(a.matches(&b));
            assert!(!a.stale(&b));
        }
        b.sort_by(0, crate::browser::Sort::Name);
        assert!(!names.matches(&b));
        assert!(names.stale(&b));
    }

    #[test]
    #[ignore = "measures local attachment validation on 10,000 temporary files"]
    fn benchmark_attachment_review() {
        use std::hint::black_box;
        let dir = tempfile::tempdir().unwrap();
        for i in 0..10_000 {
            fs::write(dir.path().join(format!("photo-{i:05}.jpg")), b"").unwrap();
        }
        let mut b = Browser::new(dir.path().into());
        loaded(&mut b);
        b.select_all(0);
        assert_eq!(b.tab(0).selected.len(), 10_000);
        let names = Attachment::entries(&b, true).unwrap();
        let summary = Attachment::overview(&b, Scope::Selection).unwrap();
        for (label, a) in [("sample", names), ("summary", summary)] {
            let mut elapsed = Vec::new();
            for _ in 0..7 {
                let start = Instant::now();
                for _ in 0..100 {
                    assert!(!black_box(&a).stale(black_box(&b)));
                }
                elapsed.push(start.elapsed());
            }
            elapsed.sort();
            eprintln!(
                "{label}, 100 review checks, median {:?} ({elapsed:?})",
                elapsed[3]
            );
            assert!(a.matches(&b));
        }
    }

    #[test]
    fn sampled_names_recheck_selection_beyond_the_rename_limit() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..10_002 {
            fs::write(dir.path().join(format!("photo-{i:05}.jpg")), b"").unwrap();
        }
        let mut b = Browser::new(dir.path().into());
        loaded(&mut b);
        b.select_box(0, 0..10_001, false);
        let list = Attachment::entries(&b, true).unwrap();
        assert!(list.matches(&b));
        assert_eq!(list.lines.len(), 20);
        assert!(list.selection.is_none(), "rename remains unavailable");
        b.select(0, 10_000, false, true);
        b.select(0, 10_001, false, true);
        assert_eq!(b.tab(0).selected.len(), list.total);
        assert!(!list.matches(&b));
        assert!(list.stale(&b));
    }

    #[test]
    fn search_terms_are_not_added_to_the_request() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("secret-query.txt"), b"not-sent").unwrap();
        let mut b = Browser::new(dir.path().to_path_buf());
        loaded(&mut b);
        b.search_with(
            0,
            crate::browser::Search::new(crate::browser::SearchFields {
                query: "secret-query".to_owned(),
                exhaustive: true,
                ..Default::default()
            })
            .unwrap(),
        );
        loaded(&mut b);
        assert!(
            Attachment::entries(&b, false)
                .unwrap()
                .label
                .contains("搜索结果")
        );
        let summary = Attachment::overview(&b, Scope::List).unwrap();
        let sent = Turn {
            context: Some(summary),
            ..Default::default()
        }
        .request()
        .to_string();
        assert!(sent.contains("搜索结果"));
        assert!(!sent.contains("secret-query"));
    }

    #[test]
    fn followup_uses_the_last_list_in_the_same_place_after_a_format_change() {
        let tmp = tempfile::tempdir().unwrap();
        let old = tmp.path().join("A/photos");
        let new = tmp.path().join("B/photos");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(old.join("private.png"), b"a").unwrap();
        fs::write(new.join("private.zip"), b"bbbb").unwrap();
        let mut b = Browser::new(old.clone());
        loaded(&mut b);
        let mut turns = [
            Turn {
                question: "这个文件夹里哪种类型占用最多？".into(),
                answer: "图片 1 B".into(),
                directory: old.clone(),
                context: Some(Attachment::overview(&b, Scope::List).unwrap()),
                ..Default::default()
            },
            Turn {
                question: "改成两列".into(),
                answer: "图片 | 1 B".into(),
                directory: old.clone(),
                ..Default::default()
            },
        ];
        b.go(0, new.clone());
        loaded(&mut b);
        let prior = Prior::collect(&turns, HistoryScope::Recent, &new, 0);
        let scope = Scope::for_turn("这边呢", false, &prior).unwrap();
        assert_eq!(scope, Scope::List);
        let data = Attachment::overview(&b, scope).unwrap();
        assert_eq!(data.summary().nth(1).unwrap(), "压缩包 1 个（4 B）");
        assert!(data.needs_review() && data.lines.is_empty());
        assert_eq!(Scope::for_turn("那这边呢？", false, &prior), Some(scope));
        assert_eq!(Scope::for_turn("谢谢", false, &prior), None);
        for history in [HistoryScope::Here, HistoryScope::Off] {
            let limited = Prior::collect(&turns, history, &new, 0);
            assert_eq!(Scope::for_turn("这边呢", false, &limited), None);
        }
        let same = Prior::collect(&turns, HistoryScope::Recent, &old, 0);
        assert_eq!(Scope::for_turn("这边呢", false, &same), None);

        // No fallback across another pane, another folder or a newer report.
        let suggest = |turns: &[Turn], selected| {
            let prior = Prior::collect(turns, HistoryScope::Recent, &new, 0);
            Scope::for_turn("这边呢？", selected, &prior)
        };
        turns[1].side = 1;
        assert_eq!(suggest(&turns, false), None);
        turns[1].side = 0;
        turns[1].directory = tmp.path().join("C/photos");
        assert_eq!(suggest(&turns, false), None);
        turns[1].directory = old;
        turns[1].context = Some(Attachment::default());
        assert_eq!(suggest(&turns, false), None);
        turns[1].context = None;
        turns[0].context.as_mut().unwrap().selected = true;
        assert_eq!(suggest(&turns, false), None);
        assert_eq!(suggest(&turns, true), Some(Scope::Selection));
    }
}
