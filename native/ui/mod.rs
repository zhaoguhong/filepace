mod actions;
mod analysis;
mod chat;
mod columns;
#[cfg(any(windows, test, feature = "ui-smoke"))]
mod explorer;
mod files;
mod geometry;
mod marquee;
pub(crate) mod menus;
mod panels;
mod properties;
mod search;
mod shell;
mod shortcuts;
mod sidebar;
#[cfg(feature = "ui-smoke")]
pub(crate) mod smoke;
mod style;
mod tag_cache;
mod tag_picker;
mod terminals;
pub(crate) use terminals::confirm_quit;
mod thumbnails;
mod update_panel;

use crate::{
    Desktop, Shared,
    browser::{Browser, GridSize, Pane, Sort, View},
    profile,
    tools::{self, Cancel, display_size, name},
};
use filepace_engine::{Decision, Engine, TRASH_NAME, Task as FileTask};
use gpui::{
    App, Bounds, ClickEvent, Context, Entity, FocusHandle, KeyDownEvent, MouseButton,
    ScrollStrategy, UniformListScrollHandle, Window, WindowBounds, WindowOptions,
    component::{
        Theme,
        input::{Input, InputEvent, InputState},
    },
    div, point,
    prelude::*,
    px, size,
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::Duration,
};

use actions::{Action, Edit, GroupOrigin};
use panels::SettingsPage;
pub(crate) use style::apply_appearance;
use style::*;

const fn platform_label(mac: &'static str, windows: &'static str) -> &'static str {
    if cfg!(windows) { windows } else { mac }
}

const MOVE_TO_TRASH: &str = platform_label("移到废纸篓", "移到回收站");

// A single poll can observe both a path rewrite and a new copy. Applying the
// rewrite alone would miss an output below a non-recursive directory watcher.
fn completed_destinations<'a>(tasks: &[&'a FileTask], reconciled: bool) -> Option<Vec<&'a Path>> {
    let mut folders = Vec::new();
    for task in tasks {
        let destination = match task.kind.as_str() {
            "copy" => task.copy_destination.as_deref()?,
            "create" | "mkdir" | "zip" | "unzip" => task.output.as_deref()?.parent()?,
            "move" | "rename" | "trash" | "undo" if reconciled => continue,
            _ => return None,
        };
        if !folders.contains(&destination) {
            folders.push(destination);
        }
    }
    Some(folders)
}

#[test]
fn simultaneous_rewrite_and_copy_still_refresh_the_copy_destination() {
    let moved = FileTask {
        kind: "move".into(),
        ..Default::default()
    };
    let copy = FileTask {
        kind: "copy".into(),
        copy_destination: Some("album".into()),
        output: Some("album/trip/first.jpg".into()),
        ..Default::default()
    };
    let create = FileTask {
        kind: "mkdir".into(),
        output: Some("album/trip".into()),
        ..Default::default()
    };
    assert_eq!(
        completed_destinations(&[&moved, &copy, &create], true),
        Some(vec![Path::new("album")])
    );
    assert!(completed_destinations(&[&moved, &copy], false).is_none());
    let unscoped_copy = FileTask {
        kind: "copy".into(),
        ..Default::default()
    };
    assert!(completed_destinations(&[&unscoped_copy], false).is_none());
}

fn create_window(
    app: Shared,
    id: usize,
    state: profile::Window,
    cx: &mut App,
) -> gpui::Task<gpui::Result<(gpui::AnyWindowHandle, Entity<Files>)>> {
    let options = geometry::options(id, state.frame.as_ref(), cx);
    gpui::open_window(options, cx, move |window, cx| {
        window.set_window_title("Filepace");
        cx.new(|cx| Files::new(app, id, state, window, cx))
    })
}

pub fn open(app: Shared, id: usize, state: profile::Window, cx: &mut App) {
    #[cfg(not(feature = "ui-smoke"))]
    let state_owner = app.clone();
    let opened = create_window(app, id, state, cx);
    #[cfg(feature = "ui-smoke")]
    smoke::run(opened, cx);
    #[cfg(not(feature = "ui-smoke"))]
    cx.spawn(async move |cx| {
        if let Err(error) = opened.await {
            eprintln!("创建窗口失败：{error}");
            let mut desktop = state_owner.borrow_mut();
            desktop.flush_error = Some(format!("创建窗口失败：{error}"));
            if !desktop.restoring.is_empty() {
                // Leave the original profile untouched and let setup roll back.
                cx.update(|app| app.quit());
                return;
            }
            desktop.sessions.remove(&id);
            cx.update(|app| {
                if desktop.sessions.is_empty() && desktop.engine.try_close() {
                    app.quit();
                } else {
                    app.refresh_windows();
                }
            });
        }
    })
    .detach();
}

#[derive(Default)]
enum Panel {
    #[default]
    None,
    #[cfg(any(windows, test, feature = "ui-smoke"))]
    Explorer(Box<explorer::Page>),
    Editor(Edit),
    Extension(PathBuf, String),
    Summary(properties::Summary),
    Commands(Box<panels::Commands>),
    Tasks,
    Settings(SettingsPage),
    ChatScope {
        retry: bool,
    },
    GroupMove(Box<chat::GroupMove>),
    TerminalPicker(PathBuf),
    EndTerminals(terminals::End),
    CustomTerminal {
        program: PathBuf,
        directory: PathBuf,
    },
    SystemFavorite {
        entries: Vec<sidebar::PendingFavorite>,
        pin: bool,
        manage: bool,
    },
    ChooseGroup(PathBuf),
    RemoveGroup {
        id: String,
        manage: bool,
    },
    Updates {
        confirm_terminals: Option<(String, Vec<(usize, usize)>)>,
        #[cfg(target_os = "macos")]
        preparing: bool,
        error: Option<String>,
    },
    Layouts(UniformListScrollHandle),
    SavedEdit(Box<panels::SavedEdit>),
    Compare(Box<panels::CompareView>),
    Duplicates(Box<panels::DuplicatesView>),
    Document {
        data: Box<crate::preview::Document>,
        source: bool,
        sheet: usize,
        copied: bool,
    },
    Report {
        title: &'static str,
        report: String,
    },
    Analysis(Box<crate::usage::Report>, analysis::Section),
    ConfirmTrash(filepace_engine::TrashPreview),
    Image {
        path: PathBuf,
        page: usize,
        pending: Option<usize>,
        page_error: Option<String>,
        total: usize,
        image: std::sync::Arc<gpui::RenderImage>,
    },
    Archive(tools::Archive, UniformListScrollHandle),
    Extract {
        sources: std::sync::Arc<[PathBuf]>,
        destination: PathBuf,
        scroll: UniformListScrollHandle,
    },
    Batch(Box<panels::BatchView>),
    UndoBatch(filepace_engine::UndoRenamePreview, UniformListScrollHandle),
    Trash(Box<panels::TrashView>),
    Tags(Vec<PathBuf>, crate::tags::Tags, crate::tags::Item),
    Loading(&'static str, Cancel),
}

const TOOLBAR_HEIGHT: f32 = 46.;

struct Files {
    shared: Shared,
    id: usize,
    engine: Engine,
    tasks: Vec<FileTask>,
    revision: u64,
    conflict_prompt: Option<String>,
    task_ui: panels::TaskUi,
    browser: Browser,
    default_view: View,
    scroll: [UniformListScrollHandle; 2],
    tab_scroll: [gpui::ScrollHandle; 2],
    shown_tab: [Option<usize>; 2],
    restore_offsets: [Option<f32>; 2],
    split_ratio: f32,
    frame: Option<profile::Frame>,
    last_resize: Option<std::time::Instant>,
    focus: FocusHandle,
    dialog_focus: FocusHandle,
    input: Entity<InputState>,
    pending_rename: Option<gpui::Task<()>>,
    prefix: Option<(usize, u64, std::time::Instant, String)>,
    clipboard_stamp: u64,
    marquee: Option<marquee::Marquee>,
    hover_drag: Option<files::HoverDrag>,
    chat: chat::Chat,
    terminals: terminals::Dock,
    tag_color: u8,
    tag_names: crate::tags::Tags,
    tag_load: u64,
    tag_cache: tag_cache::TagCache,
    thumbnails: std::cell::RefCell<thumbnails::Thumbnails>,
    columns: columns::Columns,
    tree: sidebar::Tree,
    sidebar_tab: String,
    sidebar_popup: Option<(String, gpui::WeakFocusHandle)>,
    sidebar_error: Option<String>,
    search_form: Option<search::SearchForm>,
    panel: Panel,
    preview_source: Option<(PathBuf, Option<usize>)>,
    preview_return: Option<Box<Panel>>,
    preview_serial: usize,
    preview_scroll: gpui::ScrollHandle,
    preview_zoom: panels::Zoom,
    message: String,
}

fn restore(state: &profile::Window) -> Browser {
    fn pane(saved: &profile::Pane) -> Pane {
        Pane {
            tabs: saved.tabs.iter().map(profile::SavedTab::restore).collect(),
            active: saved.active,
        }
    }
    let left = pane(&state.left);
    let right = state
        .right
        .as_ref()
        .map(pane)
        .unwrap_or_else(|| pane(&state.left));
    Browser::restore(
        [left, right],
        usize::from(state.focused_right),
        state.right.is_some(),
    )
}

impl Files {
    fn new(
        shared: Shared,
        id: usize,
        state: profile::Window,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                let value = input.read(cx).value().to_string();
                if let Panel::Commands(view) = &mut this.panel
                    && !view.is_menu()
                {
                    match event {
                        InputEvent::PressEnter { .. } => this.run_command(window, cx),
                        InputEvent::Change => {
                            view.filter(&value);
                            cx.notify();
                        }
                        _ => {}
                    }
                    return;
                }
                if let Panel::SavedEdit(edit) = &mut this.panel {
                    match event {
                        InputEvent::PressEnter { .. } if edit.accepts_name() => {
                            this.commit_saved(window, cx)
                        }
                        InputEvent::Change => {
                            edit.error = None;
                            cx.notify();
                        }
                        _ => {}
                    }
                    return;
                }
                if matches!(event, InputEvent::Change) {
                    match &mut this.panel {
                        Panel::Tasks => {
                            this.filter_task_results(value, cx);
                            cx.notify();
                            return;
                        }
                        Panel::Trash(view) => view.filter(&value),
                        Panel::Compare(view) => view.filter(&value),
                        Panel::Duplicates(view) => view.filter(&value),
                        _ => {}
                    }
                    cx.notify();
                }
                if let Panel::Editor(edit) = &this.panel {
                    match event {
                        InputEvent::PressEnter { .. } => {
                            this.submit(edit.clone(), value, window, cx)
                        }
                        InputEvent::Blur if matches!(edit, Edit::Rename(_)) => {
                            this.panel = Panel::None;
                            cx.notify();
                        }
                        InputEvent::Blur if matches!(edit, Edit::Filter) => {
                            this.commit_inline_filter();
                            cx.notify();
                        }
                        InputEvent::Change if matches!(edit, Edit::Filter) => {
                            let side = this.browser.active_pane;
                            this.browser.set_filter(side, value);
                            this.restore_offsets[side] = Some(0.);
                            cx.notify();
                        }
                        _ => {}
                    }
                }
            },
        )
        .detach();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let engine = shared.borrow().engine.clone();
        let tasks = engine.task_summaries();
        let panel = if id == 0 && tasks.iter().any(|t| !t.errors.is_empty()) {
            Panel::Tasks
        } else {
            Panel::None
        };
        let view = match shared.borrow().profile.preferences.default_view.as_str() {
            "grid" => View::Grid,
            "columns" => View::Columns,
            _ => View::List,
        };
        cx.observe_window_bounds(window, |this, window, cx| {
            if let Some(frame) = geometry::read(window, cx)
                && this.frame.as_ref() != Some(&frame)
            {
                this.frame = Some(frame.clone());
                let mut app = this.shared.borrow_mut();
                if let Some(session) = app.sessions.get_mut(&this.id) {
                    session.frame = Some(frame);
                    app.writer.schedule();
                }
            }
        })
        .detach();
        // A button can replace its entire dialog (e.g. Layouts → Remove).
        // The old focus handle is no longer part of the new view tree.
        cx.on_focus_lost(window, |this, w, cx| {
            w.focus_lost_restore_target(cx)
                .as_ref()
                .unwrap_or(&this.focus)
                .focus(w, cx);
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.shared.borrow_mut().system.refresh();
            } else {
                this.pending_rename = None;
                if this.marquee.take().is_some() {
                    cx.notify();
                }
            }
        })
        .detach();
        cx.on_release(|this, cx| {
            this.release_preview(cx);
            this.thumbnails.get_mut().clear(cx);
        })
        .detach();
        let view_handle = cx.weak_entity();
        window.on_window_should_close(cx, move |w, cx| {
            view_handle
                .update(cx, |this, cx| this.request_close(w, cx))
                .unwrap_or(true)
        });
        // Low-frequency fallback for watchers, chat and file task state.
        // Directory snapshots signal the UI directly via watch_directory.
        cx.spawn(async move |this, cx| {
            let mut interval = Duration::from_millis(16);
            loop {
                cx.background_executor().timer(interval).await;
                let Ok(busy) = this.update(cx, |this, cx| this.poll(cx)) else {
                    break;
                };
                interval = Duration::from_millis(if busy { 32 } else { 180 });
            }
        })
        .detach();
        let dir = shared.borrow().dir.clone();
        let mut files = Self {
            id,
            shared,
            engine,
            tasks,
            revision: 0,
            conflict_prompt: None,
            task_ui: Default::default(),
            browser: restore(&state),
            default_view: view,
            scroll: Default::default(),
            tab_scroll: Default::default(),
            shown_tab: [None; 2],
            restore_offsets: [None; 2],
            frame: geometry::read(window, cx).or(state.frame),
            split_ratio: state.split_ratio.clamp(0.25, 0.75),
            last_resize: None,
            focus,
            dialog_focus: cx.focus_handle(),
            input,
            pending_rename: None,
            prefix: None,
            clipboard_stamp: crate::clipboard::revision(),
            marquee: None,
            hover_drag: None,
            chat: chat::Chat::new(window, cx),
            terminals: Default::default(),
            tag_color: 0,
            tag_names: Default::default(),
            tag_load: 0,
            tag_cache: tag_cache::TagCache::new(dir),
            thumbnails: Default::default(),
            columns: Default::default(),
            tree: Default::default(),
            sidebar_tab: "common".into(),
            sidebar_popup: None,
            sidebar_error: None,
            search_form: None,
            panel,
            preview_source: None,
            preview_return: None,
            preview_serial: 0,
            preview_scroll: gpui::ScrollHandle::new(),
            preview_zoom: panels::Zoom::Fit,
            message: String::new(),
        };
        files.refresh_tags(cx);
        files.watch_directory(cx);
        files
    }

    fn watch_directory(&self, cx: &mut Context<Self>) {
        for ready in [self.browser.events(), self.tree.cache.events()] {
            cx.spawn(async move |this, cx| {
                while ready.recv().await.is_ok() {
                    if this.update(cx, |this, cx| this.poll(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) -> bool {
        // This timer first fires on the UI loop after window construction.
        // Opening a single window is insufficient for a multi-window restore.
        {
            let mut desktop = self.shared.borrow_mut();
            if desktop.restoring.remove(&self.id) && desktop.restoring.is_empty() {
                #[cfg(target_os = "macos")]
                crate::updates::macos::confirm_startup();
                #[cfg(windows)]
                crate::updates::setup::notify_ready();
                cx.background_executor()
                    .spawn(async {
                        crate::updates::clean_installed();
                    })
                    .detach();
            }
        }
        #[cfg(windows)]
        if self
            .shared
            .borrow()
            .setup_request
            .as_ref()
            .is_some_and(|event| event.requested())
        {
            let desktop = self.shared.clone();
            let app: &mut App = cx;
            app.defer(move |cx| {
                let approved = {
                    let mut desktop = desktop.borrow_mut();
                    std::mem::take(&mut desktop.update.approved_terminals)
                };
                if terminals::running_sessions(cx)
                    .iter()
                    .all(|id| approved.contains(id))
                {
                    crate::quit_now(&desktop, cx);
                } else {
                    crate::request_quit(desktop, cx);
                }
            });
        }
        crate::favorites::poll(&self.shared, cx);
        let mut desktop = self.shared.borrow_mut();
        let prefs = &desktop.profile.preferences;
        let (check, download) = (prefs.auto_update, prefs.auto_download);
        let updated = desktop.update.poll(check, download, cx);
        drop(desktop);
        if self.shared.borrow_mut().poll_writer() || updated {
            cx.refresh_windows();
        }
        if self
            .last_resize
            .is_some_and(|t| t.elapsed() >= Duration::from_millis(250))
        {
            self.last_resize = None;
            self.save();
        }
        self.sync_assistants(cx);
        let mut changed = self.chat.poll() | self.tag_cache.poll();
        if crate::clipboard::has_cut() {
            let stamp = crate::clipboard::revision();
            if stamp != self.clipboard_stamp {
                cx.refresh_windows();
                changed = true;
            }
            self.clipboard_stamp = stamp;
            crate::clipboard::expire(stamp);
        }
        let revision = self.engine.revision();
        if revision != self.revision {
            let changes = {
                let mut desktop = self.shared.borrow_mut();
                desktop.distribute_changes();
                desktop.pending_changes.remove(&self.id).unwrap_or_default()
            };
            if !changes.is_empty() {
                self.browser.reconcile(&changes);
                self.tree.cache.invalidate(&changes);
                self.save();
            }
            let latest = self.engine.task_summaries();
            let completed: Vec<_> = latest
                .iter()
                .filter(|task| {
                    !task.active() && !self.tasks.iter().any(|t| t.id == task.id && !t.active())
                })
                .collect();
            if !completed.is_empty() {
                self.tag_cache.invalidate();
                if completed.iter().any(|task| task.kind == "metadata") {
                    self.refresh_tags(cx);
                }
                match completed_destinations(&completed, !changes.is_empty()) {
                    Some(folders) if !folders.is_empty() => {
                        self.browser.refresh_destinations(&folders);
                        self.tree.cache.refresh_destinations(&folders);
                    }
                    Some(_) => {}
                    None => self.browser.refresh(),
                }
                if let Some(message) = panels::task_notice(&completed) {
                    self.message = message;
                }
            }

            // Drop the routing state as tasks finish, including jobs
            // removed from history before the next UI poll.
            {
                let mut desktop = self.shared.borrow_mut();
                if !desktop.task_windows.is_empty() {
                    let active: std::collections::HashSet<_> = latest
                        .iter()
                        .filter(|task| task.active())
                        .map(|task| task.id.as_str())
                        .collect();
                    desktop
                        .task_windows
                        .retain(|id, _| active.contains(id.as_str()));
                }
            }
            for side in 0..=usize::from(self.browser.split) {
                let tab = self.browser.tab(side);
                if let Some(id) = &tab.output_task
                    && let Some(t) = latest.iter().find(|t| &t.id == id && !t.active())
                {
                    let tab = self.browser.tab_mut(side);
                    tab.output_task = None;
                    if t.status == "done"
                        && let Some(output) = &t.output
                    {
                        self.browser.reveal_output(side, output);
                    }
                }
            }
            self.task_ui.reconcile(&latest, &self.engine);
            self.tasks = latest;
            self.refresh_filtered_reviews(cx);
            self.revision = revision;
            changed = true;
        }
        changed |= self.browser.poll() | self.tree.cache.poll();
        if changed
            && let Panel::Editor(Edit::Rename(path)) = &self.panel
            && self
                .browser
                .single_entry(self.browser.active_pane)
                .is_none_or(|entry| entry.path != *path)
        {
            self.panel = Panel::None;
        }
        if let Some((task, conflict)) = self
            .tasks
            .iter()
            .find_map(|t| t.conflict.as_ref().map(|conflict| (&t.id, conflict)))
        {
            if self.conflict_prompt.as_ref() != Some(&conflict.id)
                && matches!(self.panel, Panel::None | Panel::Tasks)
                && self.shared.borrow().prompt_window(task) == Some(self.id)
            {
                self.conflict_prompt = Some(conflict.id.clone());
                self.task_ui = Default::default();
                self.panel = Panel::Tasks;
                changed = true;
            }
        } else {
            self.conflict_prompt = None;
        }
        if changed {
            cx.notify();
        }
        self.chat.busy() || self.tasks.iter().any(FileTask::active)
    }

    fn view(&self, side: usize) -> View {
        self.browser.tab(side).view.unwrap_or(self.default_view)
    }

    fn commit_inline_filter(&mut self) {
        if matches!(self.panel, Panel::Editor(Edit::Filter)) {
            self.browser.commit_filter();
            self.panel = Panel::None;
        }
    }

    fn focus_pane(&mut self, side: usize) {
        self.commit_inline_filter();
        self.browser.focus(side);
        if let Some(session) = self.shared.borrow_mut().sessions.get_mut(&self.id) {
            session.focused_right = self.browser.active_pane == 1;
        }
    }

    fn snapshot(&self) -> profile::Window {
        let pane = |side: usize| {
            let pane = &self.browser.panes[side];
            profile::Pane {
                active: pane.active,
                tabs: pane.tabs.iter().map(profile::SavedTab::from).collect(),
            }
        };
        profile::Window {
            left: pane(0),
            right: self.browser.split.then(|| pane(1)),
            focused_right: self.browser.active_pane == 1,
            split_ratio: self.split_ratio,
            frame: self.frame.clone(),
        }
    }

    fn save(&self) {
        let mut app = self.shared.borrow_mut();
        app.sessions.insert(self.id, self.snapshot());
        app.writer.schedule();
    }

    fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        let result = {
            let mut desktop = self.shared.borrow_mut();
            desktop.sessions.insert(self.id, self.snapshot());
            desktop.close(self.id)
        };
        let Err(error) = result else {
            return true;
        };
        if self.engine.has_active() {
            self.release_preview(cx);
            self.preview_source = None;
            self.preview_return = None;
            if let Panel::Loading(_, cancel) = &self.panel {
                cancel.store(true, Ordering::Relaxed);
            }
            self.panel = Panel::Tasks;
        }
        self.message = format!("窗口未关闭，请重试。{error}");
        cx.notify();
        false
    }

    fn navigate(&mut self, side: usize, change: impl FnOnce(&mut Browser)) {
        self.browser.tab_mut(side).scroll =
            self.scroll[side].0.borrow().base_handle.offset().y.into();
        change(&mut self.browser);
        self.restore_offsets[side] = Some(self.browser.tab(side).scroll);
        self.save();
    }

    fn release_preview(&self, cx: &mut App) {
        let image = match &self.panel {
            Panel::Image { image, .. } => Some(image),
            Panel::Document { data, .. } => data.image.as_ref(),
            _ => None,
        };
        if let Some(image) = image {
            cx.drop_image(image.clone(), None);
        }
    }

    fn reset_preview_scroll(&mut self) {
        self.preview_serial = self.preview_serial.wrapping_add(1);
        self.preview_scroll = gpui::ScrollHandle::new();
    }

    fn preview_file(&mut self, path: PathBuf, source: Option<usize>, cx: &mut Context<Self>) {
        use crate::preview::Prepared;
        self.preview_source = Some((path.clone(), source));
        self.reset_preview_scroll();
        self.preview_zoom = panels::Zoom::Fit;
        let file = path.clone();
        self.prepare_cancellable(
            "正在读取预览…",
            cx,
            move |cancel| crate::preview::prepare(&file, cancel),
            move |doc| match doc {
                Prepared::Image(total, image) => Panel::Image {
                    path,
                    page: 1,
                    pending: None,
                    page_error: None,
                    total,
                    image,
                },
                Prepared::Archive(a) => Panel::Archive(a, Default::default()),
                Prepared::Document(data) => Panel::Document {
                    data,
                    source: false,
                    sheet: 0,
                    copied: false,
                },
            },
        );
    }

    fn step_preview(&mut self, forward: bool, window: &Window, cx: &mut Context<Self>) {
        let Some((path, Some(index))) = &self.preview_source else {
            return;
        };
        let side = self.browser.active_pane;
        let entries = self.browser.entries(side);
        let selected = &self.browser.tab(side).selected;
        let Some(start) = entries
            .get(*index)
            .filter(|e| e.path == *path)
            .map(|_| *index)
            .or_else(|| entries.iter().position(|e| e.path == *path))
        else {
            return;
        };
        let mut pos = start;
        while let Some(i) = pos.checked_add_signed(if forward { 1 } else { -1 }) {
            let Some(entry) = entries.get(i) else {
                break;
            };
            pos = i;
            if entry.navigable()
                || entry.is_link
                || (selected.len() > 1 && !selected.contains(&entry.path))
            {
                continue;
            }
            let path = entry.path.clone();
            if selected.len() <= 1 {
                self.browser.select(side, i, false, false);
                self.restore_offsets[side] = None;
                self.scroll[side]
                    .scroll_to_item(i / self.grid_columns(window), ScrollStrategy::Nearest);
            }
            self.preview_file(path, Some(i), cx);
            cx.notify();
            return;
        }
    }

    // Keep the last page on screen while decoding. If several page keys
    // arrive in a burst, only the last outstanding target needs rendering.
    fn show_page(&mut self, next: usize, cx: &mut Context<Self>) {
        let Panel::Image {
            path,
            page,
            total,
            pending,
            page_error,
            ..
        } = &mut self.panel
        else {
            return;
        };
        if next == 0 || next > *total || pending.unwrap_or(*page) == next {
            return;
        }
        *page_error = None;
        cx.notify();
        if pending.replace(next).is_some() {
            return;
        }
        let serial = self.preview_serial;
        let path = path.clone();
        let worker = cx.background_executor().spawn(async move {
            crate::preview::render(&path, next).map(|page| (page.total, page.into_image()))
        });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                if serial != this.preview_serial {
                    return;
                }
                let Panel::Image {
                    page,
                    pending,
                    image,
                    total,
                    page_error,
                    ..
                } = &mut this.panel
                else {
                    return;
                };
                let Some(target) = pending.take() else {
                    return;
                };
                cx.notify();
                if target != next {
                    this.show_page(target, cx);
                    return;
                }
                match result {
                    Ok((count, picture)) => {
                        *page = next;
                        *total = count;
                        cx.drop_image(std::mem::replace(image, picture), None);
                        this.reset_preview_scroll();
                    }
                    Err(e) => *page_error = Some(e),
                }
            });
        })
        .detach();
    }

    fn preview_result(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.preview_return = Some(Box::new(std::mem::take(&mut self.panel)));
        self.preview_file(path, None, cx);
        cx.notify();
    }

    fn explorer_visible(&self) -> bool {
        #[cfg(any(windows, test, feature = "ui-smoke"))]
        {
            matches!(self.panel, Panel::Explorer(_))
        }
        #[cfg(not(any(windows, test, feature = "ui-smoke")))]
        {
            false
        }
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_rename = None;
        if let Panel::Loading(_, cancel) = &self.panel {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some((side, scroll)) = self.browser.cancel_filter() {
            self.restore_offsets[side] = Some(scroll);
        }
        self.release_preview(cx);
        self.panel = Panel::None;
        self.preview_source = None;
        self.preview_return = None;
        self.task_ui = Default::default();
        self.search_form = None;
        self.sidebar_error = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn submitted_to(&mut self, side: usize, result: Result<String, String>) {
        if let Ok(id) = &result {
            self.browser.expect_output(side, id);
        }
        self.submitted(result);
    }

    fn submitted(&mut self, result: Result<String, String>) {
        match result {
            Ok(id) => {
                self.shared.borrow_mut().task_windows.insert(id, self.id);
                self.message.clear();
            }
            Err(e) => self.message = e,
        }
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        if let Panel::Loading(_, cancel) = &self.panel {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Files {
    fn prepare<T: Send + 'static>(
        &mut self,
        title: &'static str,
        cx: &mut Context<Self>,
        job: impl FnOnce() -> Result<T, String> + Send + 'static,
        show: impl FnOnce(T) -> Panel + 'static,
    ) {
        self.prepare_cancellable(title, cx, move |_| job(), show);
    }

    fn prepare_cancellable<T: Send + 'static>(
        &mut self,
        title: &'static str,
        cx: &mut Context<Self>,
        job: impl FnOnce(&Cancel) -> Result<T, String> + Send + 'static,
        show: impl FnOnce(T) -> Panel + 'static,
    ) {
        self.run_job(title, cx, job, move |this, value, _| {
            this.panel = show(value)
        });
    }

    fn run_job<T: Send + 'static>(
        &mut self,
        title: &'static str,
        cx: &mut Context<Self>,
        job: impl FnOnce(&Cancel) -> Result<T, String> + Send + 'static,
        finish: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.release_preview(cx);
        let token = Cancel::default();
        self.panel = Panel::Loading(title, token.clone());
        let worker_token = token.clone();
        let worker = cx
            .background_executor()
            .spawn(async move { job(&worker_token) });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            if token.load(Ordering::Relaxed) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if !matches!(&this.panel, Panel::Loading(_, active) if std::sync::Arc::ptr_eq(active, &token)) {
                    return;
                }
                this.panel = Panel::None;
                match result {
                    Ok(value) => finish(this, value, cx),
                    Err(e) => {
                        if let Some((path,_))=&this.preview_source {
                            this.panel = Panel::Report{title:"无法预览",report:format!("{}\n\n{e}",name(path))};
                        } else { this.message = e; }
                    }
                }
                cx.notify();
            });
        }).detach();
    }
}
