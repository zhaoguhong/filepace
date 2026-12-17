//! These results belong to the window. Only a separately reviewed, aggregate
//! attachment may leave it. Never interpret a path or command from chat text.
use super::*;
use crate::{
    browser::{Search, SearchFields},
    favorites::Location,
    usage::{self, Report},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Task {
    Location,
    Capacity,
    Size,
    SelectedFolder,
    Largest,
    Today,
    Installers,
    Zip,
}

pub(super) enum ResultCard {
    Capacity(u64, u64),
    Folder(Box<Report>, analysis::Section),
    Search(Box<Search>),
    ConfirmScan,
    Zip(Vec<(PathBuf, bool)>),
    Message(String),
}

fn intent(question: &str) -> Option<Task> {
    let text = question
        .trim()
        .trim_end_matches(['。', '？', '?', '!', '！'])
        .to_ascii_lowercase();
    if metadata::asks_about_space(&text)
        || matches!(
            text.as_str(),
            "磁盘剩余"
                | "还剩多少容量"
                | "剩余容量"
                | "存储空间"
                | "硬盘还剩多少"
                | "还剩多少空间"
                | "磁盘空间够用吗"
        )
    {
        return Some(Task::Capacity);
    }
    // Restrict potentially expensive operations to short, unambiguous requests.
    let q = text
        .trim_start_matches("请")
        .trim_start_matches("帮我")
        .trim_start_matches("看看");
    let q = q.trim().strip_prefix("查看一下").unwrap_or(q.trim());
    match q {
        "当前目录"
        | "当前路径"
        | "当前目录是哪个"
        | "当前目录是什么"
        | "当前目录在哪里"
        | "你在哪个目录"
        | "默认目录是哪个"
        | "文件助手的默认目录是哪个"
        | "pwd" => Some(Task::Location),
        "选中的文件夹有多大" | "统计所选文件夹" | "所选文件夹大小" => {
            Some(Task::SelectedFolder)
        }
        "查看当前目录大小"
        | "统计文件夹大小"
        | "查看文件夹大小"
        | "这个文件夹多大"
        | "这个目录多大"
        | "文件夹有多大"
        | "当前目录多大"
        | "当前文件夹大小"
        | "这个文件夹占多少空间"
        | "这个文件夹有多大"
        | "这个目录有多大"
        | "当前文件夹有多大"
        | "当前目录有多大"
        | "文件夹大小"
        | "当前目录大小"
        | "统计当前目录大小"
        | "folder size" => Some(Task::Size),
        "这个目录里哪些文件最大"
        | "找大文件"
        | "大文件"
        | "哪些文件最占空间"
        | "当前目录下最大的文件"
        | "这个文件夹里哪些文件最大"
        | "列出最大的文件"
        | "哪几个文件最大"
        | "哪些文件最大"
        | "哪个文件最大"
        | "最大的文件"
        | "查找大文件"
        | "找出大文件"
        | "最大的几个文件"
        | "largest files" => Some(Task::Largest),
        "今天有哪些文件被修改了"
        | "今天改过的文件"
        | "今天更新了哪些文件"
        | "今天修改了哪些文件"
        | "今天改了哪些文件"
        | "今天修改的文件"
        | "查找今天修改的文件"
        | "今天修改了什么"
        | "files modified today" => Some(Task::Today),
        _ => None,
    }
}

impl Chat {
    pub(super) fn local_task(&self, question: &str) -> Option<Task> {
        if self.attachment.is_some() {
            return None;
        }
        intent(question)
    }

    fn push_local(&mut self, turn: Turn, result: ResultCard) {
        self.notice = None;
        self.choosing = false;
        self.show_history = false;
        self.show_tools = false;
        if self.turns.len() >= 30 {
            self.turns.remove(0);
        }
        self.turns.push(Turn {
            local: Some(result),
            ..turn
        });
        self.scroll.scroll_to_bottom();
    }
}

impl Files {
    pub(super) fn chat_root(&self) -> &Path {
        self.chat
            .pinned
            .as_deref()
            .unwrap_or(&self.browser.tab(self.browser.active_pane).path)
    }

    pub(super) fn detached(&self) -> bool {
        self.chat_root() != self.browser.tab(self.browser.active_pane).path
    }

    fn chat_volume(&self, root: &Path) -> Option<PathBuf> {
        self.shared
            .borrow()
            .system
            .locations
            .iter()
            .filter_map(|location| {
                if let Location::Volume { folder, .. } = location
                    && root.starts_with(&folder.path)
                {
                    Some(folder.path.clone())
                } else {
                    None
                }
            })
            .max_by_key(|p| p.components().count())
    }

    pub(super) fn run_local(
        &mut self,
        task: Task,
        question: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.chat.busy() || self.chat.attachment.is_some() {
            return;
        }
        let side = self.browser.active_pane;
        let root = if task == Task::SelectedFolder {
            let Some(entry) = self
                .browser
                .single_entry(side)
                .filter(|e| e.is_dir && !e.is_link && !self.detached())
            else {
                self.chat.notice = Some("请先在文件区选择一个普通文件夹。".into());
                cx.notify();
                return;
            };
            entry.path.clone()
        } else {
            self.chat_root().to_owned()
        };
        let today = chrono::Local::now().date_naive();
        let turn = Turn {
            question,
            directory: root.clone(),
            side,
            asked_on: today,
            ..Default::default()
        };
        if self.detached() && matches!(task, Task::Today | Task::Installers | Task::Zip) {
            self.chat.notice = Some("请返回固定目录后再操作列表。".into());
            cx.notify();
            return;
        }
        match task {
            Task::Location => {
                self.chat.draft("", w, cx);
                let mode = if self.chat.pinned.is_some() {
                    "已固定此目录"
                } else {
                    "跟随当前标签页"
                };
                let description = format!(
                    "本机工具{mode}。\n{}\n\n外部助手在独立临时目录中启动，不会自动收到此路径或文件清单。",
                    root.display()
                );
                self.chat.push_local(turn, ResultCard::Message(description));
            }
            Task::Today | Task::Installers => {
                let fields = if task == Task::Today {
                    SearchFields {
                        date: today.to_string(),
                        until: today.to_string(),
                        ..Default::default()
                    }
                } else {
                    SearchFields {
                        category: "apps".into(),
                        ..Default::default()
                    }
                };
                let search = match Search::new(fields) {
                    Ok(s) => s,
                    Err(e) => {
                        self.chat.notice = Some(e);
                        cx.notify();
                        return;
                    }
                };
                self.chat.draft("", w, cx);
                // Leave the user's original selection, filter and scroll position intact.
                self.navigate(side, |b| {
                    if b.tab(side).search != search {
                        b.new_tab(side, root);
                    }
                    b.search_with(side, search.clone())
                });
                self.chat
                    .push_local(turn, ResultCard::Search(Box::new(search)));
            }
            Task::Zip => {
                let tab = self.browser.tab(side);
                let items = self.browser.selected_items(side);
                if !self.can_run(&Action::Zip)
                    || tab.loading
                    || items.len() != tab.selected.len()
                    || items.iter().any(|(path, _)| path.parent() != Some(&root))
                {
                    self.chat.notice = Some("请在同一个目录选好要压缩的项目。".into());
                    cx.notify();
                    return;
                }
                self.chat.push_local(turn, ResultCard::Zip(items));
            }
            Task::Capacity | Task::Size | Task::Largest | Task::SelectedFolder => {
                if task != Task::Capacity
                    && (root.parent().is_none() || self.chat_volume(&root).as_ref() == Some(&root))
                {
                    self.chat.draft("", w, cx);
                    self.chat.push_local(turn, ResultCard::ConfirmScan);
                    return;
                }
                let owner = self.chat.input.clone();
                let title = if task == Task::Capacity {
                    "正在读取卷容量…"
                } else {
                    "正在本机统计目录…"
                };
                self.chat.draft("", w, cx);
                self.run_job(
                    title,
                    cx,
                    move |cancel| {
                        let result = if task == Task::Capacity {
                            usage::volume_space(&root)
                                .map(|(total, free)| ResultCard::Capacity(total, free))
                                .ok_or_else(|| {
                                    "无法读取所在卷的空间，请检查目录权限和磁盘连接。".to_owned()
                                })
                        } else {
                            let section = if task == Task::Largest {
                                analysis::Section::Largest
                            } else {
                                analysis::Section::Children
                            };
                            usage::scan(&root, cancel)
                                .map(|r| ResultCard::Folder(Box::new(r), section))
                        };
                        Ok(result.unwrap_or_else(ResultCard::Message))
                    },
                    move |this, result, _| {
                        if this.chat.input == owner {
                            this.chat.push_local(turn, result);
                        }
                    },
                );
            }
        }
        cx.notify();
    }

    fn share_local(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.chat.busy()
            || self.chat.attachment.is_some()
            || !self.chat.input.read(cx).value().trim().is_empty()
        {
            self.chat.notice = Some("请先处理当前草稿。".into());
            cx.notify();
            return;
        }
        let Some(turn) = self.chat.turns.get(i) else {
            return;
        };
        let (summary, question) = match &turn.local {
            Some(ResultCard::Capacity(total, free)) => (
                Attachment::capacity((*total, *free)),
                "根据卷容量和可用空间，建议下一步检查哪些项目？",
            ),
            Some(ResultCard::Folder(report, _)) => (
                Attachment::report(report),
                "根据目录统计给出清理建议，说明先检查哪些项目以及如何核对。",
            ),
            _ => return,
        };
        self.chat.attachment = Some(summary);
        self.chat.notice = None;
        self.chat.draft(question, w, cx);
        self.show_scope(false, w, cx);
    }

    fn choose_largest(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(turn) = self.chat.turns.get(i) else {
            return;
        };
        let Some(ResultCard::Folder(report, _)) = &turn.local else {
            return;
        };
        let side = self.browser.active_pane;
        let tab = self.browser.tab(side);
        let rows: Vec<_> = report
            .largest
            .iter()
            .take(2)
            .filter_map(|item| {
                self.browser
                    .entries(side)
                    .iter()
                    .position(|e| e.path == item.path && !e.is_dir && e.size == item.bytes)
            })
            .collect();
        if turn.side != side || tab.path != turn.directory || tab.loading || rows.len() != 2 {
            self.chat.notice = Some("列表已变化或文件在子目录中，请逐项定位。".into());
        } else {
            self.browser.select_box(side, rows.iter().copied(), false);
            self.scroll[side]
                .scroll_to_item(rows[0] / self.grid_columns(w), ScrollStrategy::Nearest);
            self.chat.notice = None;
        }
        cx.notify();
    }

    fn confirm_zip(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(turn) = self.chat.turns.get(i) else {
            return;
        };
        let Some(ResultCard::Zip(items)) = &turn.local else {
            return;
        };
        let side = self.browser.active_pane;
        let tab = self.browser.tab(side);
        if self.chat.busy()
            || turn.side != side
            || turn.directory != tab.path
            || tab.loading
            || self.detached()
            || !self.can_run(&Action::Zip)
            || items.len() != tab.selected.len()
            || *items != self.browser.selected_items(side)
        {
            self.chat.notice = Some("目录或选区已变化，请重新选择后再压缩。".into());
            cx.notify();
            return;
        }
        self.chat.turns[i].local = Some(ResultCard::Message(
            "已提交压缩任务，可在任务列表查看进度。".into(),
        ));
        self.chat.notice = None;
        self.act(Action::Zip, w, cx);
    }

    pub(super) fn local_card(
        &self,
        i: usize,
        t: &Turn,
        result: &ResultCard,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let root = &t.directory;
        let full_path = root.display().to_string();
        let mut card = col().gap_2().flex_shrink_0().child(
            row()
                .gap_1()
                .text_xs()
                .text_color(p.muted)
                .child(icon("hard-drive", 15., p.accent))
                .child("本机结果 · 未发送")
                .child(div().flex_1())
                .child(
                    div()
                        .id(("local-path", i))
                        .max_w(px(150.))
                        .min_w_0()
                        .truncate()
                        .text_ellipsis_middle()
                        .child(name(root))
                        .tooltip(move |w, cx| {
                            gpui::component::tooltip::Tooltip::new(full_path.clone()).build(w, cx)
                        }),
                ),
        );
        let action = |id: &'static str, glyph: &str, label: &str| {
            button((id, i), glyph, label, p)
                .text_xs()
                .bg(p.sidebar)
                .test_support()
        };
        let mut buttons = row().flex_wrap().gap_1();
        let scan = |path: PathBuf, label: &str| {
            action("local-scan", "chart-pie", label).on_click(cx.listener(move |this, _, _, cx| {
                this.analyze_folder(path.clone(), analysis::Section::Diagnosis, cx)
            }))
        };
        match result {
            ResultCard::Message(message) => card = card.child(message.clone()),
            ResultCard::ConfirmScan => {
                card = card.child("这会扫描整个卷，可能需要较长时间，可随时取消。");
                buttons = buttons.child(scan(root.clone(), "确认分析整盘"));
            }
            ResultCard::Capacity(total, free) => {
                let used = 1. - *free as f64 / *total as f64;
                card = card
                    .child(
                        row()
                            .gap_1()
                            .items_baseline()
                            .child(
                                div()
                                    .text_size(px(21.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(display_size(*free)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(format!("可用  /  共 {}", display_size(*total))),
                            ),
                    )
                    .child(
                        div().h(px(7.)).w_full().rounded_md().bg(p.line).child(
                            div()
                                .h_full()
                                .rounded_md()
                                .bg(p.accent)
                                .w(gpui::relative(used as f32)),
                        ),
                    )
                    .child(div().text_xs().text_color(p.muted).child(format!(
                        "已用 {}（{:.1}%）· 尚未扫描目录",
                        display_size(total - free),
                        100. * used
                    )));
                let volume = self.chat_volume(root);
                if root.parent().is_some() && volume.as_ref() != Some(root) {
                    let path = root.clone();
                    buttons =
                        buttons.child(action("local-folder", "folder", "分析此目录").on_click(
                            cx.listener(move |this, _, w, cx| {
                                if this.chat_root() == path
                                    && this.chat.attachment.is_none()
                                    && this.chat.input.read(cx).value().trim().is_empty()
                                {
                                    this.run_local(
                                        Task::Largest,
                                        "这个目录里哪些文件最大？".into(),
                                        w,
                                        cx,
                                    )
                                } else {
                                    this.analyze_folder(
                                        path.clone(),
                                        analysis::Section::Children,
                                        cx,
                                    )
                                }
                            }),
                        ));
                }
                if let Some(path) = volume {
                    buttons =
                        buttons.child(action("local-volume", "hard-drive", "分析整盘…").on_click(
                            cx.listener(move |this, _, _, cx| {
                                if !this.chat.busy() {
                                    this.chat.push_local(
                                        Turn {
                                            question: "分析所在卷".into(),
                                            directory: path.clone(),
                                            ..Default::default()
                                        },
                                        ResultCard::ConfirmScan,
                                    );
                                    cx.notify();
                                }
                            }),
                        ));
                }
            }
            ResultCard::Folder(report, section) => {
                card = card
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                        "{} · {} 个文件",
                        display_size(report.bytes),
                        report.files
                    )))
                    .child(div().text_xs().text_color(p.muted).child(format!(
                        "含子目录 · 文件逻辑大小 · 跳过 {} 项",
                        report.skipped
                    )));
                for (n, item) in report.largest.iter().take(3).enumerate() {
                    let path = item.path.clone();
                    let label = path
                        .strip_prefix(root)
                        .unwrap_or(&path)
                        .display()
                        .to_string();
                    card = card.child(
                        row()
                            .gap_1()
                            .text_xs()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_ellipsis_middle()
                                    .child(label),
                            )
                            .child(display_size(item.bytes))
                            .child(
                                glyph(("locate-large", i * 3 + n), "folder-open", "定位文件", p)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.locate_result(&path, w, cx)
                                    }))
                                    .test_support(),
                            ),
                    );
                }
                let section = *section;
                buttons = buttons.child(action("local-results", "list", "查看结果").on_click(
                    cx.listener(move |this, _, w, cx| {
                        if let Some(ResultCard::Folder(report, _)) =
                            this.chat.turns.get(i).and_then(|t| t.local.as_ref())
                        {
                            this.panel = Panel::Analysis(report.clone(), section);
                            this.dialog_focus.focus(w, cx);
                            cx.notify();
                        }
                    }),
                ));
                if t.side == self.browser.active_pane
                    && self.browser.tab(t.side).path == *root
                    && report.largest.len() >= 2
                    && report
                        .largest
                        .iter()
                        .take(2)
                        .all(|item| item.path.parent() == Some(root))
                {
                    buttons =
                        buttons.child(action("local-choose", "check", "选中最大的 2 项").on_click(
                            cx.listener(move |this, _, w, cx| this.choose_largest(i, w, cx)),
                        ));
                }
            }
            ResultCard::Search(search) => {
                let side = self.browser.active_pane;
                let tab = self.browser.tab(side);
                card = card.child(search.to_string());
                if t.side == side && tab.path == *root && tab.search == **search && !tab.unavailable
                {
                    if tab.loading {
                        card = card.child("正在搜索…");
                    } else {
                        let n = self.browser.entries(side).len();
                        card = card.child(format!("文件区显示 {n} 项"));
                        if n > 0 {
                            buttons = buttons.child(
                                action("local-all", "check", "选中结果").on_click(cx.listener(
                                    move |this, _, w, cx| this.act(Action::SelectAll, w, cx),
                                )),
                            );
                        }
                    }
                } else {
                    card = card.child("已离开这次搜索。");
                    if tab.path == *root && t.side == side && !tab.unavailable {
                        let search = search.clone();
                        buttons = buttons.child(
                            action("local-search-again", "search", "重新搜索").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let path = this.browser.tab(side).path.clone();
                                    this.navigate(side, |b| {
                                        b.new_tab(side, path);
                                        b.search_with(side, *search.clone());
                                    });
                                    cx.notify();
                                }),
                            ),
                        );
                    }
                }
            }
            ResultCard::Zip(items) => {
                card = card
                    .child(format!(
                        "在原目录中创建 ZIP，保留原文件。共 {} 项",
                        items.len()
                    ))
                    .children(
                        items
                            .iter()
                            .take(3)
                            .map(|(p, _)| div().text_xs().truncate().child(name(p))),
                    );
                buttons =
                    buttons
                        .child(action("local-zip", "file-archive", "确认压缩").on_click(
                            cx.listener(move |this, _, w, cx| this.confirm_zip(i, w, cx)),
                        ))
                        .child(action("cancel-zip", "x", "取消").on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.chat.turns[i].local =
                                    Some(ResultCard::Message("已取消压缩。".into()));
                                cx.notify();
                            },
                        )));
            }
        }
        if matches!(result, ResultCard::Capacity(..) | ResultCard::Folder(..)) {
            buttons = buttons.child(
                action("local-share", "sparkles", "核对摘要并提问")
                    .text_color(p.accent)
                    .on_click(cx.listener(move |this, _, w, cx| this.share_local(i, w, cx))),
            );
        }
        card.child(buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_folder_questions_trigger_walks() {
        for (text, task) in [
            ("查看磁盘使用情况，给我清理建议", Task::Capacity),
            ("这个文件夹有多大？", Task::Size),
            ("哪几个文件最大？", Task::Largest),
            ("今天修改了哪些文件？", Task::Today),
            ("你在哪个目录？", Task::Location),
        ] {
            assert_eq!(intent(text), Some(task));
        }
        for text in [
            "怎么用脚本查找大文件？",
            "今天修改的文件如何打包？",
            "整理下载目录",
            "删除最大的文件",
            "",
        ] {
            assert_eq!(intent(text), None);
        }
    }

    #[test]
    fn local_queries_and_paths_stay_out_of_subsequent_requests() {
        let local = Turn {
            local: Some(ResultCard::Capacity(500, 100)),
            question: "private".into(),
            answer: "private".into(),
            ..Default::default()
        };
        assert!(history(&[local], true).is_empty());
        let turn = Turn {
            directory: "/private".into(),
            context: Some(Attachment::capacity((500, 100))),
            ..Default::default()
        };
        let request = turn.request();
        assert!(!request.to_string().contains("private"));
        assert_eq!(request["summary"].as_array().unwrap().len(), 1);
    }
}
