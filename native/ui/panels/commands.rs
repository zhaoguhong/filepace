use super::rows::virtual_rows;
use super::*;
use gpui::{Pixels, Point, TestSupportExt};

struct Command {
    icon: &'static str,
    label: &'static str,
    hint: &'static str,
    category: &'static str,
    action: Action,
    enabled: bool,
}

impl Command {
    fn matches(&self, text: &str) -> bool {
        let aliases = match self.action {
            Action::Info => "显示简介 属性 汇总 information properties",
            Action::Locate => "在系统中定位 reveal finder explorer",
            Action::Reveal => "在系统中查看目录 finder explorer",
            Action::Rename => "改名 rename",
            Action::Duplicate => "拷贝 副本 duplicate",
            Action::Preview => "查看 preview",
            Action::Copy(false) => "拷贝 copy",
            Action::Copy(true) => "cut",
            Action::Paste => "paste",
            Action::Trash => "删除 废纸篓 delete",
            Action::Bin => "废纸篓 trash",
            Action::Compare => "比较 差异 compare",
            Action::Duplicates => "查重 去重 相同 duplicates",
            Action::Settings => "偏好 通用 关于 协议 settings",
            Action::ManageSidebar => "管理侧栏 侧边栏 个人收藏 sidebar",
            Action::Split => "分栏 双窗 split",
            Action::Layouts => "保存布局 工作区 已存搜索 layout",
            Action::Terminal(_) => "在此打开终端 命令行 shell terminal",
            Action::EmbeddedTerminal(_) | Action::ToggleTerminal => "内嵌 命令行 shell terminal",
            Action::TerminalPicker | Action::ManageTerminals => "终端设置 terminal",
            Action::Unzip => "解压缩 zip",
            _ => "",
        };
        let search =
            format!("{} {} {} {}", self.label, self.category, self.hint, aliases).to_lowercase();
        text.split_whitespace().all(|word| search.contains(word))
    }
}

pub(in crate::ui) struct Commands {
    items: Vec<Command>,
    matches: Vec<usize>,
    cursor: Option<usize>,
    scroll: UniformListScrollHandle,
    position: Option<Point<Pixels>>,
}

impl Commands {
    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn index_of(&self, label: &str) -> usize {
        self.matches
            .iter()
            .position(|&i| self.items[i].label == label)
            .unwrap()
    }

    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn system_locations(&self) -> usize {
        self.items
            .iter()
            .filter(|item| matches!(item.action, Action::Locate | Action::Reveal))
            .count()
    }

    pub(in crate::ui) fn is_menu(&self) -> bool {
        self.position.is_some()
    }

    pub(in crate::ui) fn filter(&mut self, text: &str) {
        let text = text.trim().to_lowercase();
        self.matches = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, c)| c.matches(&text))
            .map(|(i, _)| i)
            .collect();
        self.matches.sort_by_key(|&i| {
            let cmd = &self.items[i];
            (
                !cmd.enabled && !text.is_empty(),
                cmd.label.to_lowercase() != text,
            )
        });
        // Do not open a selected document on a stray Enter in an empty palette.
        self.cursor = if text.is_empty() {
            None
        } else {
            self.matches.iter().position(|&i| self.items[i].enabled)
        };
        self.scroll = Default::default();
        if let Some(i) = self.cursor {
            self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
    }

    fn step(&mut self, forward: bool) {
        let n = self.matches.len();
        if n == 0 {
            return;
        }
        let mut i = self.cursor.unwrap_or(if forward { n - 1 } else { 0 });
        for _ in 0..n {
            i = if forward {
                (i + 1) % n
            } else {
                (i + n - 1) % n
            };
            if self.items[self.matches[i]].enabled {
                self.cursor = Some(i);
                self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                break;
            }
        }
    }
}

impl Files {
    fn command_items(&self, context: bool) -> Vec<Command> {
        use Action::*;
        let desktop = self.shared.borrow();
        let profile = &desktop.profile;
        let tab = self.browser.tab(self.browser.active_pane);
        // Capture the right-clicked folder now. Delayed reads and a change of
        // selection while the menu is open must never redirect the shell.
        let folder = self
            .browser
            .single_entry(self.browser.active_pane)
            .filter(|entry| context && entry.navigable())
            .map(|entry| entry.path.clone());
        let target = folder.clone().unwrap_or_else(|| tab.path.clone());
        let rename = if tab.selected.len() > 1 {
            "批量重命名"
        } else {
            "重命名"
        };
        let favorite = if desktop.starred(&tab.path) {
            "取消收藏"
        } else {
            "收藏当前目录"
        };
        let sidebar = if profile.preferences.show_sidebar {
            "隐藏侧栏"
        } else {
            "显示侧栏"
        };
        let split = if self.browser.split {
            "切回单栏"
        } else {
            "打开双栏"
        };
        let arrow = if self.browser.active_pane == 0 {
            "arrow-right"
        } else {
            "arrow-left"
        };
        let key = |mac, windows| {
            if cfg!(target_os = "macos") {
                mac
            } else {
                windows
            }
        };

        // Commands stay available even when the corresponding sidebar group
        // or individual item has been hidden.
        let groups = [
            (
                "文件操作",
                vec![
                    ("folder-open", "打开所选项目", key("⌘O", "Enter"), Open),
                    ("app-window", "打开方式…", "", OpenWith),
                    ("plus", "在新标签页打开", "", FolderTab),
                    ("columns-2", "在另一栏打开", "", FolderOther),
                    ("app-window", "在新窗口打开", "", FolderWindow),
                    ("eye", "快速预览", "空格", Preview),
                    (
                        "file-text",
                        if tab.selected.len() > 1 {
                            "所选项目汇总"
                        } else {
                            properties::INFO
                        },
                        key("⌘I", "Alt+Enter"),
                        Info,
                    ),
                    ("folder-plus", "用所选项目新建文件夹", "", GroupSelection),
                    ("pencil", rename, key("Return / F2", "F2"), Rename),
                    ("sparkles", "AI 批量改名", "", Ask(chat::Idea::Rename)),
                    ("folder-tree", "AI 文件分组", "", Ask(chat::Idea::Organize)),
                    ("file-text", "AI 解释文件类型", "", Ask(chat::Idea::Explain)),
                    ("tags", "文件标签", "", Tags),
                    ("copy", "创建副本", key("⌘D", ""), Duplicate),
                    (
                        "external-link",
                        key("在访达中显示", "在资源管理器中显示"),
                        "",
                        Locate,
                    ),
                    (
                        "external-link",
                        "在外部终端打开",
                        "",
                        Terminal(Some(target.clone())),
                    ),
                    (
                        "terminal",
                        "在内置终端打开",
                        "",
                        EmbeddedTerminal(Some(target)),
                    ),
                    ("copy", "复制路径", key("⌥⌘C", "Ctrl+Shift+C"), CopyPath),
                    ("copy", "复制", key("⌘C", "Ctrl+C"), Copy(false)),
                    ("scissors", "剪切", key("⌘X", "Ctrl+X"), Copy(true)),
                    ("clipboard-paste", "粘贴到此文件夹", "", PasteInto),
                    ("clipboard-paste", "粘贴", key("⌘V", "Ctrl+V"), Paste),
                    #[cfg(target_os = "macos")]
                    ("arrow-right", "将项目移到这里", "⌥⌘V", MovePaste),
                    ("archive", "压缩为 ZIP", "", Zip),
                    ("archive-restore", "解压 ZIP…", "", Unzip),
                    (
                        arrow,
                        if self.browser.active_pane == 0 {
                            "复制到右栏"
                        } else {
                            "复制到左栏"
                        },
                        "",
                        CopyToOther(false),
                    ),
                    (
                        arrow,
                        if self.browser.active_pane == 0 {
                            "移到右栏"
                        } else {
                            "移到左栏"
                        },
                        "",
                        CopyToOther(true),
                    ),
                    (
                        "trash",
                        key("移到废纸篓", "移到回收站"),
                        key("⌘⌫", "Del"),
                        Trash,
                    ),
                ],
            ),
            (
                "目录与窗口",
                vec![
                    (
                        "folder-plus",
                        "新建文件夹",
                        key("⇧⌘N", "Ctrl+Shift+N"),
                        Edit(super::Edit::Folder),
                    ),
                    ("file-plus", "新建文件", "", Edit(super::Edit::File)),
                    (
                        "search",
                        "搜索子目录",
                        key("⌘F", "Ctrl+F"),
                        Edit(super::Edit::Search),
                    ),
                    (
                        "list-filter",
                        "筛选当前目录",
                        "/",
                        Edit(super::Edit::Filter),
                    ),
                    ("sparkles", "AI 智能搜索", "", Ask(chat::Idea::Search)),
                    ("refresh-cw", "刷新", key("⌘R", "Ctrl+R"), Refresh),
                    ("plus", "新建标签页", key("⌘T", "Ctrl+T"), NewTab),
                    ("undo-2", "撤销", key("⌘Z", "Ctrl+Z"), Undo),
                    ("star", favorite, "", Favorite),
                    ("columns-2", split, "F6", Split),
                    ("app-window", "在新窗口打开目录", "", NewWindow),
                    (
                        "external-link",
                        key("在访达中打开当前目录", "在资源管理器中打开当前目录"),
                        "",
                        Reveal,
                    ),
                    (
                        "panel-bottom",
                        "显示或收起内置终端",
                        "Ctrl+`",
                        ToggleTerminal,
                    ),
                    ("terminal", "选择终端…", "", TerminalPicker),
                    ("settings-2", "终端设置", "", ManageTerminals),
                    ("trash", "回收站", "", Bin),
                ],
            ),
            (
                "工具与设置",
                vec![
                    ("columns-2", "对比目录", "", Compare),
                    ("chart-pie", "目录分析", "", Usage),
                    ("files", "检查重复文件", "", Duplicates),
                    ("sparkles", "AI 助手", key("⌘J", "Ctrl+J"), Assistant),
                    ("settings-2", "管理 AI 助手", "", ManageAssistants),
                    ("panels-top-left", "工作布局", "", Layouts),
                    ("list-checks", "文件任务", "", Tasks),
                    (
                        "list",
                        "列表视图",
                        key("⌘2", "Ctrl+Shift+6"),
                        View(crate::browser::View::List),
                    ),
                    (
                        "columns-3",
                        "列视图",
                        key("⌘3", "Ctrl+Shift+3"),
                        View(crate::browser::View::Columns),
                    ),
                    (
                        "layout-grid",
                        "图标视图",
                        key("⌘1", "Ctrl+Shift+2"),
                        View(crate::browser::View::Grid),
                    ),
                    (
                        "eye",
                        if self.browser.show_hidden {
                            "不显示隐藏文件"
                        } else {
                            "显示隐藏文件"
                        },
                        "",
                        Hidden,
                    ),
                    (
                        "image",
                        if profile.preferences.show_thumbnails {
                            "隐藏文件缩略图"
                        } else {
                            "显示文件缩略图"
                        },
                        "",
                        Thumbnails,
                    ),
                    ("bookmark", "保存搜索", "", SaveSearch),
                    (
                        "folder-plus",
                        "新建分组",
                        "",
                        Edit(super::Edit::SidebarGroup(None, GroupOrigin::Sidebar)),
                    ),
                    ("settings-2", "侧栏设置", "", ManageSidebar),
                    ("panel-left", sidebar, "", Sidebar),
                    ("settings", "设置", key("⌘,", "Ctrl+,"), Settings),
                ],
            ),
        ];

        let selected = !tab.selected.is_empty();
        let mut items = Vec::new();
        for (category, commands) in groups {
            for (icon, label, hint, action) in commands {
                let enabled = self.can_run(&action);
                if context {
                    let show = if selected {
                        match action {
                            Ask(chat::Idea::Explain) => tab.selected.len() == 1,
                            Ask(chat::Idea::Organize | chat::Idea::Rename) => {
                                tab.selected.len() > 1
                            }
                            Open => tab.selected.len() == 1,
                            OpenWith | Info | GroupSelection | FolderTab | FolderOther
                            | FolderWindow | PasteInto => true,
                            Terminal(_) | EmbeddedTerminal(_) => folder.is_some(),
                            CopyToOther(_) => {
                                self.browser.split
                                    && self.browser.tab(0).path != self.browser.tab(1).path
                            }
                            Unzip => enabled,
                            Preview | Rename | Tags | Duplicate | CopyPath | Copy(_) | Zip
                            | Trash => true,
                            _ => false,
                        }
                    } else {
                        #[cfg(target_os = "macos")]
                        let move_here = matches!(action, MovePaste);
                        #[cfg(windows)]
                        let move_here = false;
                        move_here
                            || matches!(
                                action,
                                Paste
                                    | Edit(
                                        super::Edit::Folder
                                            | super::Edit::File
                                            | super::Edit::Search
                                    )
                                    | Ask(chat::Idea::Search)
                                    | Refresh
                                    | Favorite
                                    | NewTab
                                    | NewWindow
                                    | Terminal(_)
                                    | EmbeddedTerminal(_)
                                    | Usage
                            )
                            || matches!(action, Compare) && self.browser.split
                    };
                    if !show || !enabled {
                        continue;
                    }
                }
                #[cfg(target_os = "macos")]
                if matches!(action, Preview)
                    && let Some(entry) = self
                        .browser
                        .single_entry(self.browser.active_pane)
                        .filter(|e| e.package())
                {
                    items.push(Command {
                        icon: "folder-open",
                        label: "显示包内容",
                        hint: "",
                        action: Action::Go(entry.path.clone()),
                        enabled: true,
                        category,
                    });
                }
                items.push(Command {
                    icon,
                    label,
                    hint,
                    action,
                    enabled,
                    category,
                });
            }
        }
        if context {
            items.push(Command {
                icon: "ellipsis",
                label: "更多操作…",
                hint: key("⌘K", "Ctrl+K"),
                action: Action::Commands,
                enabled: true,
                category: "",
            });
        }
        items
    }

    pub(in crate::ui) fn open_commands(
        &mut self,
        position: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.command_items(position.is_some());
        let view = Commands {
            matches: (0..items.len()).collect(),
            items,
            cursor: None,
            scroll: Default::default(),
            position,
        };
        self.panel = Panel::Commands(Box::new(view));
        if position.is_none() {
            self.input.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn command_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Panel::Commands(view) = &mut self.panel else {
            return;
        };
        let key = event.keystroke.key.as_str();
        if event.prefer_character_input || event.keystroke.modifiers != gpui::Modifiers::default() {
            return;
        }
        match key {
            "up" | "down" => view.step(key == "down"),
            "enter" if view.is_menu() && !event.is_held => self.run_command(w, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(in crate::ui) fn run_command(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Panel::Commands(view) = &self.panel else {
            return;
        };
        let Some(i) = view.cursor else {
            return;
        };
        self.execute_command(i, w, cx);
    }

    fn execute_command(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Panel::Commands(view) = &self.panel else {
            return;
        };
        let Some(cmd) = view.matches.get(i).and_then(|idx| view.items.get(*idx)) else {
            return;
        };
        if cmd.enabled && self.can_run(&cmd.action) {
            self.act(cmd.action.clone(), w, cx);
        }
    }

    fn command_reason(&self, action: &Action) -> &'static str {
        let side = self.browser.active_pane;
        let tab = self.browser.tab(side);
        match action {
            _ if tab.restoring_selection() => "正在恢复选区，请稍候或重新选择",
            Action::Ask(chat::Idea::Rename) => "请在同一文件夹选 2 至 10,000 项",
            Action::Back => "没有更早的浏览记录",
            Action::Forward => "没有后续浏览记录",
            Action::Up => "已在根目录",
            Action::SelectAll if tab.unavailable => "当前目录不可用",
            Action::SelectAll => "当前列表为空",
            Action::SaveSearch if tab.search.tag_filter().is_some() => "可从侧栏再次打开此标签",
            Action::Undo if self.engine.has_active() => "请等待文件任务结束",
            Action::Undo => "没有可撤销的操作",
            Action::SaveSearch => "先搜索文件名、类型或日期",
            Action::CopyToOther(_) | Action::Compare if !self.browser.split => "按 F6 打开双栏",
            Action::Compare if tab.path == self.browser.tab(1 - side).path => {
                "请在其中一栏打开另一目录"
            }
            Action::Compare => "请先恢复两栏的目录访问",
            Action::CopyToOther(_) if self.browser.tab(1 - side).unavailable => "目标目录不可用",
            Action::CopyToOther(false) if tab.path == self.browser.tab(1 - side).path => {
                "同一目录请使用创建副本"
            }
            Action::CopyToOther(true) if tab.path == self.browser.tab(1 - side).path => {
                "同一目录无需移动"
            }
            Action::Unzip if !tab.unavailable => "只选择 ZIP 压缩包",
            Action::Paste
            | Action::Unzip
            | Action::Edit(_)
            | Action::Terminal(_)
            | Action::EmbeddedTerminal(_)
            | Action::ToggleTerminal
            | Action::TerminalPicker => "当前目录不可用",
            _ if tab.select_after_load => "等待读取结束后全选",
            _ => "请先选择文件或文件夹",
        }
    }

    fn command_row(&self, i: usize, cx: &Context<Self>) -> Option<Div> {
        let Panel::Commands(view) = &self.panel else {
            return None;
        };
        let cmd = view.items.get(*view.matches.get(i)?)?;
        let p = colors(cx);
        let active = view.cursor == Some(i);
        let menu = view.is_menu();
        let reason = if cmd.enabled {
            cmd.category
        } else {
            self.command_reason(&cmd.action)
        };
        let group_label;
        let label = if menu && matches!(cmd.action, Action::GroupSelection) {
            group_label = format!(
                "用所选的 {} 项新建文件夹",
                self.browser.tab(self.browser.active_pane).selected.len()
            );
            &group_label
        } else {
            cmd.label
        };
        let row = button(("cmd-row", i), cmd.icon, label, p)
            .w_full()
            .justify_start()
            .h(px(if menu { 29. } else { 36. }))
            .gap_2()
            .aria_selected(active)
            .when(active, |el| el.bg(p.selected).text_color(p.accent))
            .when(matches!(cmd.action, Action::Trash), |el| {
                el.text_color(p.danger)
            })
            .child(div().flex_1())
            .when(!menu, |el| {
                el.child(div().text_xs().text_color(p.muted).child(reason))
            })
            .when(!cmd.hint.is_empty(), |el| {
                el.child(div().text_xs().text_color(p.muted).child(cmd.hint))
            })
            .when(!cmd.enabled, |el| inactive(el).aria_description(reason))
            .when(cmd.enabled, |el| {
                el.on_click(cx.listener(move |this, _, w, cx| this.execute_command(i, w, cx)))
            });
        Some(div().child(row.test_support()))
    }

    pub(super) fn command_palette(
        &self,
        view: &Commands,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let height = (window.viewport_size().height - px(270.))
            .clamp(px(150.), px(408.))
            .min(px((view.matches.len().max(1) * 36) as f32));
        col()
            .p_3()
            .gap_2()
            .child(
                row().gap_2().child(icon("search", 16., p.muted)).child(
                    div().flex_1().child(
                        Input::new(&self.input)
                            .cleanable(true)
                            .aria_label("搜索操作或快捷键"),
                    ),
                ),
            )
            .child(virtual_rows(
                "command-list",
                view.matches.len(),
                &view.scroll,
                height,
                Self::command_row,
                cx,
            ))
            .child(
                row()
                    .gap_3()
                    .text_xs()
                    .text_color(p.muted)
                    .pt_2()
                    .border_t_1()
                    .border_color(p.line)
                    .child(format!("{} 个操作", view.matches.len()))
                    .child(div().flex_1())
                    .child("↑ ↓ 选择")
                    .child("回车执行")
                    .child("Esc 关闭"),
            )
    }

    pub(in crate::ui) fn context_menu(
        &self,
        view: &Commands,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let size = window.viewport_size();
        let position = view.position.unwrap_or_default();
        let width = px(260.);
        let height = px(view.matches.len() as f32 * 29.).min(size.height - px(34.));
        let x = position.x.min(size.width - width - px(10.)).max(px(6.));
        let y = position.y.min(size.height - height - px(22.)).max(px(6.));
        div()
            .absolute()
            .inset_0()
            .size_full()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| this.dismiss(w, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, w, cx| this.dismiss(w, cx)),
            )
            .child(
                col()
                    .absolute()
                    .left(x)
                    .top(y)
                    .w(width)
                    .p_1()
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.line)
                    .rounded_lg()
                    .shadow_lg()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(virtual_rows(
                        "context-menu",
                        view.matches.len(),
                        &view.scroll,
                        height,
                        Self::command_row,
                        cx,
                    )),
            )
    }
}
