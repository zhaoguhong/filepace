use super::*;

#[derive(Clone)]
pub(super) enum Edit {
    Address,
    Filter,
    Search,
    Folder,
    FolderAt(PathBuf),
    File,
    Group(Vec<PathBuf>),
    Rename(PathBuf),
    Tag(Vec<PathBuf>),
    SidebarGroup(Option<String>, GroupOrigin),
}

#[derive(Clone)]
pub(super) enum GroupOrigin {
    Sidebar,
    Settings,
    Move(PathBuf),
}

impl Edit {
    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::Address => "前往文件夹",
            Self::Filter => "筛选当前列表",
            Self::Search => "搜索当前文件夹和子文件夹",
            Self::Folder | Self::FolderAt(_) => "新建文件夹",
            Self::File => "新建文件",
            Self::Group(_) => "用所选项目新建文件夹",
            Self::Rename(_) => "重命名",
            Self::Tag(_) => "新增标签",
            Self::SidebarGroup(None, GroupOrigin::Move(_)) => "将收藏移到新分组",
            Self::SidebarGroup(None, _) => "新建收藏分组",
            Self::SidebarGroup(Some(_), _) => "重命名分组",
        }
    }
}

#[derive(Clone)]
pub(super) enum Action {
    Go(PathBuf),
    #[cfg(any(windows, test, feature = "ui-smoke"))]
    Explorer(explorer::Kind),
    #[cfg(any(windows, test, feature = "ui-smoke"))]
    Place(crate::favorites::Place),
    #[cfg(target_os = "macos")]
    Finder(&'static str),
    Back,
    Forward,
    Up,
    Refresh,
    Split,
    Hidden,
    Thumbnails,
    ResizeGrid(i8),
    Sidebar,
    View(View),
    Activate(usize),
    NewTab,
    CloseTab(usize),
    NewWindow,
    Edit(Edit),
    Open,
    Info,
    OpenWith,
    FolderTab,
    FolderWindow,
    FolderOther,
    PasteInto,
    GroupSelection,
    #[cfg(target_os = "macos")]
    MovePaste,
    Copy(bool),
    CopyPath,
    Duplicate,
    Locate,
    Paste,
    CopyToOther(bool),
    Undo,
    Trash,
    Zip,
    Unzip,
    Favorite,
    Bin,
    Tags,
    FilterTag(String, u8),
    Preview,
    Compare,
    Usage,
    Analyze(PathBuf, analysis::Section),
    Duplicates,
    Tasks,
    Commands,
    Settings,
    ManageSidebar,
    Assistant,
    Ask(chat::Idea),
    ManageAssistants,
    Layouts,
    SaveSearch,
    DarkMode,
    SetTheme(profile::ColorTheme),
    Compact,
    ClearFilter,
    ClearSearch,
    FullScan,
    Reveal,
    Terminal(Option<PathBuf>),
    EmbeddedTerminal(Option<PathBuf>),
    ToggleTerminal,
    TerminalPicker,
    ManageTerminals,
    SelectAll,
    Rename,
}

impl Files {
    pub(super) fn can_run(&self, action: &Action) -> bool {
        let side = self.browser.active_pane;
        let tab = self.browser.tab(side);
        let selected =
            !tab.selected.is_empty() && !tab.select_after_load && !tab.restoring_selection();
        match action {
            Action::GroupSelection => {
                selected && tab.selected.len() > 1 && tab.search.is_empty() && !tab.unavailable
            }
            Action::FolderTab | Action::FolderWindow | Action::FolderOther | Action::PasteInto => {
                selected
                    && self
                        .browser
                        .single_entry(side)
                        .is_some_and(|e| e.navigable())
            }
            Action::OpenWith => {
                selected && self.browser.single_entry(side).is_some_and(|e| !e.is_dir)
            }
            #[cfg(target_os = "macos")]
            Action::MovePaste => !tab.unavailable,
            Action::Info
            | Action::Copy(_)
            | Action::Open
            | Action::Rename
            | Action::Trash
            | Action::Zip
            | Action::CopyPath
            | Action::Duplicate
            | Action::Preview
            | Action::Tags
            | Action::Locate => selected,
            Action::Ask(chat::Idea::Rename) => {
                selected && (2..=10_000).contains(&tab.selected.len())
            }
            Action::Ask(chat::Idea::Organize | chat::Idea::Explain) => selected,
            Action::Unzip => {
                selected
                    && !tab.unavailable
                    && tab.selected.iter().all(|path| {
                        path.extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
                    })
            }
            Action::Paste
            | Action::Edit(Edit::Folder | Edit::File)
            | Action::Terminal(_)
            | Action::EmbeddedTerminal(_)
            | Action::TerminalPicker => !tab.unavailable,
            Action::ToggleTerminal => self.terminals.has_tabs() || !tab.unavailable,
            Action::CopyToOther(_) => {
                selected
                    && self.browser.split
                    && !self.browser.tab(1 - side).unavailable
                    && self.browser.tab(1 - side).path != tab.path
            }
            Action::Compare => {
                self.browser.split
                    && !tab.unavailable
                    && !self.browser.tab(1 - side).unavailable
                    && self.browser.tab(1 - side).path != tab.path
            }
            Action::Back => tab.index > 0,
            Action::Forward => tab.index + 1 < tab.history.len(),
            Action::Up => tab.path.parent().is_some(),
            Action::SelectAll => tab.loading || !self.browser.entries(side).is_empty(),
            Action::Undo => self.engine.can_undo(),
            Action::SaveSearch => !tab.search.is_empty() && tab.search.tag_filter().is_none(),
            _ => true,
        }
    }

    pub(super) fn change_preference(&mut self, action: Action, cx: &mut Context<Self>) {
        use Action::*;
        if matches!(action, Hidden) {
            self.browser.set_hidden(!self.browser.show_hidden);
            cx.notify();
            return;
        }
        let mut app = self.shared.borrow_mut();
        let prefs = &mut app.profile.preferences;
        match action {
            Thumbnails => prefs.show_thumbnails = !prefs.show_thumbnails,
            Sidebar => prefs.show_sidebar = !prefs.show_sidebar,
            Compact => {
                prefs.density = if prefs.density == "compact" {
                    "comfortable"
                } else {
                    "compact"
                }
                .into()
            }
            DarkMode => {
                prefs.mode = if Theme::global(cx).is_dark() {
                    "light"
                } else {
                    "dark"
                }
                .into();
                apply_appearance(prefs, cx);
            }
            SetTheme(theme) => {
                if prefs.theme == theme {
                    return;
                }
                prefs.theme = theme;
                apply_appearance(prefs, cx);
            }
            _ => unreachable!(),
        }
        app.writer.schedule();
        cx.refresh_windows();
    }

    pub(super) fn act(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        use Action::*;
        let side = self.browser.active_pane;
        let path = self.browser.tab(side).path.clone();
        self.prefix = None;
        self.commit_inline_filter();
        self.dismiss(window, cx);
        self.message.clear();
        if (self.browser.tab(side).unavailable
            && matches!(
                action,
                Paste | Edit(super::Edit::File | super::Edit::Folder) | Unzip
            ))
            || (matches!(action, CopyToOther(_))
                && self.browser.split
                && self.browser.tab(1 - side).unavailable)
        {
            self.message = "目标目录无法读取，请先重试或选择其他目录".into();
            cx.notify();
            return;
        }
        let tab = self.browser.tab(side);
        if tab.restoring_selection()
            && matches!(
                action,
                Rename
                    | Tags
                    | Copy(_)
                    | CopyToOther(_)
                    | CopyPath
                    | Duplicate
                    | Trash
                    | Zip
                    | Unzip
                    | Open
                    | Locate
                    | Preview
                    | Ask(chat::Idea::Rename | chat::Idea::Organize | chat::Idea::Explain)
            )
        {
            self.message = tab.selection_message();
            cx.notify();
            return;
        }
        let engine = self.engine.clone();
        match action {
            #[cfg(target_os = "macos")]
            Finder(resource) => {
                let task = cx.background_executor().spawn(async move {
                    let path = Path::new("/System/Library/CoreServices/Finder.app/Contents")
                        .join(resource);
                    open::that(path)
                });
                cx.spawn(async move |this, cx| {
                    if let Err(e) = task.await {
                        let _ = this.update(cx, |this, cx| {
                            this.message = format!("无法在访达中打开该项目。{e}");
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
            #[cfg(any(windows, test, feature = "ui-smoke"))]
            Explorer(kind) => self.open_explorer(kind, cx),
            #[cfg(any(windows, test, feature = "ui-smoke"))]
            Place(place) => {
                #[cfg(windows)]
                if let Err(err) = crate::favorites::open_place(place) {
                    self.message = err;
                }
                #[cfg(not(windows))]
                let _ = place;
            }
            Go(to) => self.navigate(side, |b| b.go(side, to)),
            Back => self.navigate(side, |b| b.back(side)),
            Forward => self.navigate(side, |b| b.forward(side)),
            Up => self.navigate(side, |b| b.up(side)),
            Refresh => {
                self.shared.borrow_mut().system.refresh();
                self.tag_cache.invalidate();
                self.refresh_tags(cx);
                self.browser.refresh();
                self.tree.cache.refresh();
            }
            FilterTag(label, color) => {
                let dir = self.shared.borrow().dir.clone();
                self.browser
                    .search_with(side, crate::browser::Search::tag(label, color, dir));
                self.restore_offsets[side] = Some(0.);
            }
            Split => {
                for i in 0..2 {
                    self.browser.tab_mut(i).scroll =
                        self.scroll[i].0.borrow().base_handle.offset().y.into();
                }
                self.browser.toggle_split();
                self.restore_offsets = [Some(self.browser.tab(0).scroll), Some(0.)];
                self.save();
            }
            View(mode) => self.change_view(side, mode, self.browser.tab(side).grid_size, window),
            ResizeGrid(delta) => {
                let old = self.browser.tab(side).grid_size;
                let next = old.step(delta);
                if old != next {
                    self.change_view(side, super::View::Grid, next, window);
                }
            }
            Hidden | Sidebar | Compact | DarkMode | SetTheme(_) | Thumbnails => {
                self.change_preference(action, cx)
            }
            Activate(index) => self.navigate(side, |b| b.activate_tab(side, index)),
            NewTab => self.navigate(side, |b| b.new_tab(side, path)),
            NewWindow => Desktop::open(self.shared.clone(), crate::one_window(path), cx),
            CloseTab(index) => self.close_tab(side, index, window, cx),
            Edit(edit) => self.edit(edit, window, cx),
            Paste => {
                self.submitted_to(side, crate::clipboard::paste(&engine, path, false));
                cx.refresh_windows();
            }
            #[cfg(target_os = "macos")]
            MovePaste if !self.browser.tab(side).unavailable => {
                self.submitted_to(side, crate::clipboard::paste(&engine, path, true));
                cx.refresh_windows();
            }
            FolderTab | FolderOther | FolderWindow | PasteInto => {
                let Some(folder) = self
                    .browser
                    .single_entry(side)
                    .filter(|e| e.navigable())
                    .map(|e| e.path.clone())
                else {
                    return;
                };
                match action {
                    FolderTab => self.navigate(side, |b| b.new_tab(side, folder)),
                    FolderOther => {
                        if !self.browser.split {
                            self.act(Split, window, cx);
                        }
                        self.navigate(1 - side, |b| b.go(1 - side, folder));
                        self.focus_pane(1 - side);
                    }
                    FolderWindow => {
                        Desktop::open(self.shared.clone(), crate::one_window(folder), cx)
                    }
                    PasteInto => {
                        self.submitted(crate::clipboard::paste(&engine, folder, false));
                        cx.refresh_windows();
                    }
                    _ => unreachable!(),
                }
            }
            #[cfg(target_os = "macos")]
            MovePaste => self.message = "目标目录不可用".into(),
            Undo => {
                if let Some(preview) = engine.preview_undo_rename() {
                    self.panel = Panel::UndoBatch(preview, Default::default());
                } else {
                    self.submitted(engine.undo());
                }
            }
            Rename => {
                let selected = self.browser.selected_items(side);
                match selected.as_slice() {
                    [] => self.message = "请先选择文件或文件夹".into(),
                    [(path, _)] => self.edit(super::Edit::Rename(path.clone()), window, cx),
                    _ => self.open_batch(selected, "{n}-{name}", window, cx),
                }
            }
            SelectAll => self.browser.select_all(side),
            Favorite => self.toggle_favorite(path, cx),
            ManageSidebar => self.show_settings(SettingsPage::Sidebar, window, cx),
            Bin => {
                self.input
                    .update(cx, |field, cx| field.set_value("", window, cx));
                self.prepare(
                    platform_label("正在读取废纸篓", "正在读取回收站"),
                    cx,
                    move || engine.list_trash().map(panels::TrashView::index),
                    panels::TrashView::panel,
                );
            }
            Tasks => self.panel = Panel::Tasks,
            Commands => self.open_commands(None, window, cx),
            Settings => self.show_settings(SettingsPage::General, window, cx),
            Layouts => self.panel = Panel::Layouts(Default::default()),
            SaveSearch => self.save_search(cx),
            Assistant => self.toggle_chat(window, cx),
            Ask(idea) => self.start_idea(idea, window, cx),
            ManageAssistants => self.open_assistants(window, cx),
            ClearFilter => {
                self.browser.set_filter(side, String::new());
                self.restore_offsets[side] = Some(0.);
            }
            ClearSearch | FullScan => {
                self.browser.change_search(side, matches!(action, FullScan));
                self.restore_offsets[side] = Some(0.);
            }
            Compare => {
                if self.browser.split {
                    self.compare_folders(false, window, cx);
                } else {
                    self.message = "请先打开双栏并选择要对比的目录".into();
                }
            }
            Usage => self.analyze_folder(path, analysis::Section::Children, cx),
            Analyze(root, section) => self.analyze_folder(root, section, cx),
            Duplicates => {
                self.input
                    .update(cx, |field, cx| field.set_value("", window, cx));
                self.prepare_cancellable(
                    "正在核对文件大小和 SHA-256…",
                    cx,
                    move |cancel| tools::duplicates(&path, false, cancel),
                    panels::DuplicatesView::panel,
                );
            }
            Reveal => {
                if let Err(e) = open::that_detached(&path) {
                    self.message = e.to_string();
                }
            }
            Terminal(folder) => self.external_terminal(folder.unwrap_or(path), window, cx),
            EmbeddedTerminal(folder) => self.new_terminal(folder.unwrap_or(path), window, cx),
            ToggleTerminal => self.toggle_terminal(window, cx),
            TerminalPicker => self.show_terminals(path, window, cx),
            ManageTerminals => self.show_settings(SettingsPage::Terminal, window, cx),
            _ => {
                let selected = self.browser.selected_paths(side);
                let Some(first) = selected.first().cloned() else {
                    self.message = if self.browser.tab(side).select_after_load {
                        "读取结束后才会全选。请稍后再操作，或按 Esc 取消全选。"
                    } else {
                        "请先选择文件或文件夹"
                    }
                    .into();
                    return;
                };
                match action {
                    GroupSelection => {
                        if selected.len() > 1 && self.browser.tab(side).search.is_empty() {
                            self.edit(super::Edit::Group(selected), window, cx);
                        }
                    }
                    Info if selected.len() > 1 => self.prepare_cancellable(
                        "正在统计项目…",
                        cx,
                        move |cancel| properties::summary(selected, cancel),
                        Panel::Summary,
                    ),
                    Info | OpenWith => {
                        let with = matches!(action, OpenWith);
                        if selected.len() == 1 && self.can_run(&action) {
                            self.run_job(
                                "正在打开系统窗口…",
                                cx,
                                move |_| properties::native(&first, with),
                                |_, _, _| {},
                            );
                        }
                    }
                    Tags => {
                        let dir = self.shared.borrow().dir.clone();
                        self.prepare_cancellable(
                            "正在读取标签",
                            cx,
                            move |cancel| {
                                let mut names = crate::tags::sidebar(&dir)?;
                                let mut reader = crate::tags::BatchReader::default();
                                for chunk in selected[1..].chunks(128) {
                                    if cancel.load(Ordering::Relaxed) {
                                        return Err("已取消".into());
                                    }
                                    for tags in reader.read(&dir, chunk)? {
                                        for (name, color) in tags {
                                            names.entry(name).or_insert(color);
                                        }
                                    }
                                }
                                Ok((selected, names, crate::tags::read(&dir, &first)?))
                            },
                            |(paths, names, item)| Panel::Tags(paths, names, item),
                        );
                    }
                    Open => {
                        if self
                            .browser
                            .entries(side)
                            .iter()
                            .any(|e| e.path == first && e.navigable())
                        {
                            self.navigate(side, |b| b.go(side, first));
                        } else if let Err(e) = open::that_detached(&first) {
                            self.message = e.to_string();
                        }
                    }
                    Duplicate => self.submitted_to(side, engine.duplicate(selected)),
                    Locate => cx.reveal_path(&first),
                    CopyPath => {
                        if let Some(paths) = selected
                            .iter()
                            .map(|p| p.to_str())
                            .collect::<Option<Vec<_>>>()
                        {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                paths.join(if cfg!(windows) { "\r\n" } else { "\n" }),
                            ));
                            self.message = format!("已复制 {} 个路径", paths.len());
                        } else {
                            self.message = "路径包含剪贴板不支持的字符".into();
                        }
                    }
                    Copy(false) => {
                        self.message = crate::clipboard::copy(&selected)
                            .map(|_| "已复制到剪贴板".to_owned())
                            .unwrap_or_else(|e| e);
                        cx.refresh_windows();
                    }
                    Copy(true) => {
                        let stamp = crate::clipboard::revision();
                        self.run_job(
                            "正在核对剪切项目…",
                            cx,
                            move |cancel| filepace_engine::CutSelection::capture(selected, cancel),
                            move |this, selection, cx| {
                                this.message = crate::clipboard::cut(selection, stamp)
                                    .map(|_| "已剪切，粘贴后移动".to_owned())
                                    .unwrap_or_else(|e| e);
                                cx.refresh_windows();
                            },
                        );
                    }
                    CopyToOther(moving) => {
                        if !self.browser.split {
                            self.message = "请先打开双栏".into();
                            return;
                        }
                        let dest = self.browser.tab(1 - side).path.clone();
                        self.submitted_to(
                            1 - side,
                            if moving {
                                engine.move_items(selected, dest)
                            } else {
                                engine.copy(selected, dest)
                            },
                        );
                    }
                    Trash => self.prepare(
                        "正在核对所选项目…",
                        cx,
                        move || engine.preview_trash(selected),
                        Panel::ConfirmTrash,
                    ),
                    Zip => self.submitted_to(side, engine.compress(selected)),
                    Unzip if self.can_run(&Action::Unzip) => {
                        self.panel = Panel::Extract {
                            sources: selected.into(),
                            destination: path,
                            scroll: Default::default(),
                        };
                    }
                    Unzip => self.message = "请只选择 ZIP 压缩包".into(),
                    Preview => {
                        let entries = self.browser.entries(side);
                        let source = self
                            .browser
                            .lead(side)
                            .filter(|i| entries.get(*i).is_some_and(|e| e.path == first))
                            .or_else(|| entries.iter().position(|e| e.path == first));
                        self.preview_file(first, source, cx);
                    }
                    _ => unreachable!(),
                }
            }
        }
        cx.notify();
    }

    pub(super) fn close_tab(
        &mut self,
        side: usize,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.browser.panes[side].tabs.len() || !matches!(self.panel, Panel::None) {
            return;
        }
        if self.browser.panes[side].tabs.len() > 1 {
            self.navigate(side, |b| b.close_tab(side, index));
        } else if self.browser.split {
            if side == 0 {
                self.scroll.swap(0, 1);
                self.restore_offsets.swap(0, 1);
                self.tab_scroll.swap(0, 1);
            }
            self.shown_tab = [None; 2];
            self.browser.close_tab(side, index);
            self.save();
        } else if self.request_close(window, cx) {
            window.remove_window();
        }
    }

    fn edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(edit, Edit::Filter) {
            let side = self.browser.active_pane;
            self.browser.begin_filter(
                side,
                self.scroll[side].0.borrow().base_handle.offset().y.into(),
            );
        }
        if matches!(edit, Edit::Search) {
            self.prepare_search(window, cx);
        }
        let tab = self.browser.tab(self.browser.active_pane);
        let value = match &edit {
            Edit::Address => tab.path.to_string_lossy().into_owned(),
            Edit::Filter => tab.filter.clone(),
            Edit::Search => tab.search_text().to_owned(),
            Edit::Rename(file) => name(file),
            Edit::Tag(_) => {
                self.tag_color = 0;
                String::new()
            }
            Edit::Folder | Edit::FolderAt(_) | Edit::Group(_) => "新建文件夹".into(),
            Edit::File => "新建文件.txt".into(),
            Edit::SidebarGroup(id, _) => self
                .shared
                .borrow()
                .profile
                .sidebar
                .groups
                .iter()
                .find(|g| Some(&g.id) == id.as_ref())
                .map(|g| g.name.clone())
                .unwrap_or_default(),
        };
        let mut value = value;
        if matches!(edit, Edit::File | Edit::Folder | Edit::Group(_)) {
            let names = self
                .browser
                .entries(self.browser.active_pane)
                .iter()
                .map(|e| e.name.as_str())
                .collect::<std::collections::HashSet<_>>();
            let mut n = 2;
            while names.contains(value.as_str()) {
                value = if matches!(edit, Edit::File) {
                    format!("新建文件 {n}.txt")
                } else {
                    format!("新建文件夹 {n}")
                };
                n += 1;
            }
        }
        let mut selection_end = if matches!(edit, Edit::File) {
            value.len() - 4
        } else {
            value.len()
        };
        if let Edit::Rename(file) = &edit {
            let side = self.browser.active_pane;
            let Some(entry) = self.browser.single_entry(side).filter(|e| e.path == *file) else {
                return;
            };
            if !entry.is_dir
                && let Some(stem) = Path::new(&value).file_stem()
            {
                selection_end = stem.len();
            }
            if let Some(i) = self.browser.lead(side) {
                self.restore_offsets[side] = None;
                self.scroll[side]
                    .scroll_to_item(i / self.grid_columns(window), ScrollStrategy::Nearest);
            }
        }
        self.panel = Panel::Editor(edit);
        self.input.update(cx, |state, cx| {
            state.set_value(value, window, cx);
            state.focus(window, cx);
            state.set_selected_range(0..selection_end, cx);
        });
    }

    pub(super) fn submit(
        &mut self,
        edit: Edit,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let side = self.browser.active_pane;
        let path = self.browser.tab(side).path.clone();
        if matches!(edit, Edit::Search) {
            self.submit_search(value, window, cx);
            return;
        }
        if let Edit::SidebarGroup(id, origin) = &edit {
            self.submit_group(id.as_deref(), origin, &value, window, cx);
            return;
        }
        if value.is_empty() && !matches!(edit, Edit::Search | Edit::Filter) {
            return;
        }
        #[cfg(windows)]
        let value = if matches!(edit, Edit::Address) {
            match windows_address(&value, |name| std::env::var(name).ok()) {
                Some(address) => address,
                None => {
                    self.message = "请粘贴单个文件夹路径，或输入完整的盘符和目录。".into();
                    cx.notify();
                    return;
                }
            }
        } else {
            value
        };
        if matches!(edit, Edit::Filter) {
            self.browser.commit_filter();
        }
        self.dismiss(window, cx);
        match edit {
            Edit::SidebarGroup(..) => unreachable!(),
            Edit::Address => self.navigate(side, |b| b.go(side, value.into())),
            Edit::Filter => self.browser.set_filter(side, value),
            Edit::Search => self.browser.search(side, value),
            Edit::Group(selected) => {
                self.submitted_to(side, self.engine.group_in_folder(path, selected, value))
            }
            Edit::Folder => self.submitted_to(side, self.engine.create_directory(path, value)),
            Edit::FolderAt(target) => self.submitted(self.engine.create_directory(target, value)),
            Edit::File => self.submitted_to(side, self.engine.create_file(path, value)),
            Edit::Tag(paths) => {
                let dir = self.shared.borrow().dir.clone();
                self.submitted(crate::tags::edit(
                    &self.engine,
                    &dir,
                    paths,
                    [(value.trim().to_owned(), self.tag_color)].into(),
                    vec![],
                ));
            }
            Edit::Rename(file) => {
                if value != name(&file)
                    && self
                        .browser
                        .single_entry(side)
                        .is_some_and(|entry| entry.path == file)
                {
                    if !self.browser.single_entry(side).unwrap().is_dir
                        && file.extension().is_some()
                        && file.extension() != Path::new(&value).extension()
                    {
                        self.panel = Panel::Extension(file, value);
                        self.dialog_focus.focus(window, cx);
                    } else {
                        self.submitted(self.engine.rename(file, value));
                    }
                }
            }
        }
    }
}

// Accept Explorer's "Copy as path" and common folder aliases only in the
// address field. Never expand environment variables in real entry names.
#[cfg(any(windows, test))]
fn windows_address(value: &str, folder: impl FnOnce(&str) -> Option<String>) -> Option<String> {
    let value = value.trim();
    let value = value
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(value);
    if value.is_empty() || value.contains(['"', '\r', '\n', '\0']) {
        return None;
    }
    if let Some((name, rest)) = value.strip_prefix('%').and_then(|v| v.split_once('%'))
        && (rest.is_empty() || rest.starts_with(['/', '\\']))
    {
        let name = name.to_ascii_uppercase();
        if matches!(
            name.as_str(),
            "USERPROFILE"
                | "APPDATA"
                | "LOCALAPPDATA"
                | "TEMP"
                | "TMP"
                | "PUBLIC"
                | "WINDIR"
                | "PROGRAMFILES"
                | "ONEDRIVE"
        ) {
            let base = folder(&name)?;
            return Some(format!("{}{}", base.trim_end_matches(['/', '\\']), rest));
        }
    }
    // Joining a drive-relative path like D:docs to a pane discards its
    // absolute prefix. A bare drive letter is a request for the drive root.
    if value.as_bytes()[0].is_ascii_alphabetic() && value.as_bytes().get(1) == Some(&b':') {
        match value.as_bytes().get(2) {
            None => return Some(format!(r"{value}\")),
            Some(b'/' | b'\\') => {}
            _ => return None,
        }
    }
    Some(value.to_owned())
}

#[cfg(test)]
#[test]
fn explorer_addresses_accept_a_single_quoted_path_and_known_folder_variables() {
    let parse = |s: &str| {
        windows_address(s, |name| {
            assert_eq!(name, "USERPROFILE");
            Some(r"C:\Users\Some One".into())
        })
    };
    for (input, expected) in [
        (r#""D:\临时 文件""#, r"D:\临时 文件"),
        (r#""\\server\share\合同""#, r"\\server\share\合同"),
        (r"%UserProfile%\Desktop", r"C:\Users\Some One\Desktop"),
        ("D:", r"D:\"),
        (r"folder\%TEMP%", r"folder\%TEMP%"),
        ("%TOKEN%", "%TOKEN%"),
    ] {
        assert_eq!(parse(input).as_deref(), Some(expected));
    }
    for input in ["C:child", "a\r\nb", " \"\" ", "\"D:\\a"] {
        assert_eq!(parse(input), None);
    }
}
