//! System menus share the same availability checks as the toolbar. Editing
//! actions are also GPUI input actions so the focused editor takes precedence.
use super::*;
use gpui::{Div, Menu, MenuItem, OsAction, Stateful, component::input};

gpui::actions!(
    filepace_menu,
    [
        Preferences,
        NewFolder,
        NewFile,
        OpenSelection,
        RenameSelection,
        DuplicateSelection,
        PreviewSelection,
        ItemInfo,
        OpenWithApp,
        GroupInFolder,
        FileTags,
        MoveToTrash,
        OpenLocation,
        SearchFolder,
        FilterList,
        Back,
        Forward,
        Parent,
        Reload,
        ListView,
        ColumnsView,
        GridView,
        ToggleSplit,
        ToggleSidebar,
        ToggleHidden,
        NewTab,
        CloseTab,
        CommandPalette,
        Layouts,
        FileTasks,
        Compare,
        Analysis,
        FindDuplicates,
        Assistant,
        ToggleTerminal,
        ExternalTerminal,
    ]
);

pub(crate) fn install(cx: &mut App) {
    use MenuItem as Item;
    cx.bind_keys([gpui::KeyBinding::new(
        if cfg!(windows) { "ctrl-," } else { "cmd-," },
        Preferences,
        None,
    )]);
    cx.set_menus([
        Menu::new("Filepace").items([
            Item::action("设置…", Preferences),
            Item::separator(),
            Item::action("退出 Filepace", crate::Quit),
        ]),
        Menu::new("文件").items([
            Item::action("新建窗口", crate::NewWindow),
            Item::action("新建标签页", NewTab),
            Item::action("关闭标签页", CloseTab),
            Item::separator(),
            Item::action("新建文件夹…", NewFolder),
            Item::action("新建文件…", NewFile),
            Item::separator(),
            Item::action("打开所选项目", OpenSelection),
            Item::action("打开方式…", OpenWithApp),
            Item::action("快速预览", PreviewSelection),
            Item::action(properties::INFO, ItemInfo),
            Item::action("用所选项目新建文件夹", GroupInFolder),
            Item::action("重命名…", RenameSelection),
            Item::action("创建副本", DuplicateSelection),
            Item::action("文件标签…", FileTags),
            Item::separator(),
            Item::action(
                if cfg!(windows) {
                    "移到回收站…"
                } else {
                    "移到废纸篓…"
                },
                MoveToTrash,
            ),
        ]),
        Menu::new("编辑").items([
            Item::os_action("撤销", input::Undo, OsAction::Undo),
            Item::os_action("重做", input::Redo, OsAction::Redo),
            Item::separator(),
            Item::os_action("剪切", input::Cut, OsAction::Cut),
            Item::os_action("复制", input::Copy, OsAction::Copy),
            Item::os_action("粘贴", input::Paste, OsAction::Paste),
            Item::os_action("全选", input::SelectAll, OsAction::SelectAll),
            Item::separator(),
            Item::action("筛选当前列表", FilterList),
            Item::action("搜索文件夹…", SearchFolder),
        ]),
        Menu::new("显示").items([
            Item::action("列表视图", ListView),
            Item::action("列视图", ColumnsView),
            Item::action("图标视图", GridView),
            Item::separator(),
            Item::action("切换双栏", ToggleSplit),
            Item::action("显示或隐藏侧栏", ToggleSidebar),
            Item::action("切换隐藏文件", ToggleHidden),
            Item::action("刷新", Reload),
        ]),
        Menu::new("前往").items([
            Item::action("后退", Back),
            Item::action("前进", Forward),
            Item::action("上一级", Parent),
            Item::separator(),
            Item::action("前往文件夹…", OpenLocation),
            Item::action("工作布局与搜索…", Layouts),
        ]),
        Menu::new("窗口").items([
            Item::action("搜索操作…", CommandPalette),
            Item::action("切换焦点栏", crate::NextPane),
            Item::action("文件任务", FileTasks),
            Item::action("AI 助手", Assistant),
            Item::action("显示或收起内置终端", ToggleTerminal),
            Item::action("在外部终端打开", ExternalTerminal),
            Item::separator(),
            Item::action("对比目录", Compare),
            Item::action("目录分析", Analysis),
            Item::action("检查重复文件", FindDuplicates),
        ]),
    ]);
}

impl Files {
    pub(super) fn menu_actions(
        &self,
        mut root: Stateful<Div>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if !matches!(self.panel, Panel::None) || self.chat.has_focus(window, cx) {
            return root;
        }
        root = root.on_action(cx.listener(|this, _: &ToggleTerminal, w, cx| {
            this.act(Action::ToggleTerminal, w, cx);
        }));
        if self.terminals.maximized() || self.terminals.has_focus(window) {
            return self.terminal_menu_actions(root, cx);
        }
        let side = self.browser.active_pane;
        macro_rules! listen {
            ($($ty:ty => $action:expr),+ $(,)?) => {
                $({
                    let action = $action;
                    if self.can_run(&action) {
                        root = root.on_action(cx.listener(move |this, _: &$ty, w, cx| {
                            // Recheck focus and selection after the system menu closes.
                            if matches!(this.panel, Panel::None)
                                && this.sidebar_popup_target(w, cx).is_none()
                                && !this.chat.has_focus(w, cx)
                                && !this.terminals.maximized()
                                && !this.terminals.has_focus(w)
                                && this.can_run(&action)
                            {
                                this.act(action.clone(), w, cx);
                            }
                        }));
                    }
                })+
            };
        }
        listen! {
            Preferences => Action::Settings,
            ExternalTerminal => Action::Terminal(None),
            NewFolder => Action::Edit(Edit::Folder),
            NewFile => Action::Edit(Edit::File),
            OpenSelection => Action::Open,
            RenameSelection => Action::Rename,
            PreviewSelection => Action::Preview,
            ItemInfo=>Action::Info,
            OpenWithApp=>Action::OpenWith,
            GroupInFolder=>Action::GroupSelection,
            DuplicateSelection => Action::Duplicate,
            FileTags => Action::Tags,
            MoveToTrash => Action::Trash,
            input::Undo => Action::Undo,
            input::Cut => Action::Copy(true),
            input::Copy => Action::Copy(false),
            input::Paste => Action::Paste,
            input::SelectAll => Action::SelectAll,
            SearchFolder => Action::Edit(Edit::Search),
            FilterList => Action::Edit(Edit::Filter),
            ListView => Action::View(View::List),
            ColumnsView => Action::View(View::Columns),
            GridView => Action::View(View::Grid),
            ToggleSplit => Action::Split,
            ToggleSidebar => Action::Sidebar,
            ToggleHidden => Action::Hidden,
            Reload => Action::Refresh,
            Back => Action::Back,
            Forward => Action::Forward,
            Parent => Action::Up,
            OpenLocation => Action::Edit(Edit::Address),
            Layouts => Action::Layouts,
            CommandPalette => Action::Commands,
            crate::NewWindow => Action::NewWindow,
            NewTab => Action::NewTab,
            CloseTab => Action::CloseTab(self.browser.panes[side].active),
            FileTasks => Action::Tasks,
            Assistant => Action::Assistant,
            Compare => Action::Compare,
            Analysis => Action::Usage,
            FindDuplicates => Action::Duplicates,
        }
        root
    }
}
