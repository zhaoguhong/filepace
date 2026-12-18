mod names;

use super::*;
use crate::browser::Entry;
use gpui::{
    Div, ExternalDragPayload, ExternalPaths, FileDragPaths, Role, Stateful, TestSupportExt,
    component::Sizable, uniform_list,
};
use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
};

// A second click on a selected name may still be the start of a double
// click. Defer editing for the system interval so opening always wins.
pub(super) fn rename_delay() -> Duration {
    #[cfg(target_os = "macos")]
    {
        Duration::from_secs_f64(objc2_app_kit::NSEvent::doubleClickInterval())
    }
    #[cfg(windows)]
    {
        Duration::from_millis(
            unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() }.into(),
        )
    }
}

type Items = Vec<(PathBuf, bool)>;
#[derive(Default)]
struct Payload {
    items: OnceCell<Items>,
    target: RefCell<Option<Target>>,
    // Items are frozen for this gesture. Pointer motion inside a folder
    // must not recheck every selected path on each frame.
    directory: RefCell<Option<(PathBuf, DirectoryHint)>>,
    folder_count: OnceCell<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DirectoryHint {
    InsideSelection,
    SameParent,
    Other,
}
#[derive(Clone, Default)]
pub(super) struct Drag(Rc<Payload>);

#[derive(Clone)]
pub(super) enum Target {
    Assistant,
    Directory(PathBuf),
    Group(String),
    Tag(String),
}

// A drop in a different Filepace window is delivered as ExternalPaths.
// Only identify it as ours during the lifetime of the source drag view.
#[cfg(target_os = "macos")]
struct SourceDrag(gpui::WeakEntity<Drag>);
#[cfg(target_os = "macos")]
impl gpui::Global for SourceDrag {}

#[cfg(windows)]
fn from_filepace(paths: &[PathBuf], _: &App) -> bool {
    crate::windows_drag::is_source(paths)
}

#[cfg(target_os = "macos")]
fn from_filepace(paths: &[PathBuf], cx: &App) -> bool {
    cx.try_global::<SourceDrag>()
        .and_then(|active| active.0.upgrade())
        .is_some_and(|source| {
            source
                .read(cx)
                .items()
                .iter()
                .map(|(path, _)| path)
                .eq(paths)
        })
}

// FileDrop events don't refresh GPUI's cached modifiers.
#[cfg(target_os = "macos")]
fn copy_modifier() -> bool {
    use objc2_core_graphics::{CGEventFlags, CGEventSource, CGEventSourceStateID};
    CGEventSource::flags_state(CGEventSourceStateID::CombinedSessionState)
        .contains(CGEventFlags::MaskAlternate)
}

#[cfg(windows)]
fn copy_modifier() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL};
    // SAFETY: the high bit reports the current state of the given key.
    unsafe { GetAsyncKeyState(i32::from(VK_CONTROL)) < 0 }
}

impl Drag {
    pub(super) fn items(&self) -> &[(PathBuf, bool)] {
        self.0.items.get().map(Vec::as_slice).unwrap_or_default()
    }

    pub(super) fn allows_hover(&self, target: &Path) -> bool {
        self.destination(target) != DirectoryHint::InsideSelection
    }

    fn destination(&self, target: &Path) -> DirectoryHint {
        if let Some((path, hint)) = self.0.directory.borrow().as_ref()
            && path == target
        {
            return *hint;
        }
        let mut hint = DirectoryHint::Other;
        for (source, dir) in self.items() {
            if *dir && target.starts_with(source) {
                hint = DirectoryHint::InsideSelection;
                break;
            }
            if source.parent() == Some(target) {
                hint = DirectoryHint::SameParent;
            }
        }
        self.0.directory.replace(Some((target.to_owned(), hint)));
        hint
    }

    pub(super) fn clear(&self) {
        self.0.target.borrow_mut().take();
    }

    fn caption(&self, copy: bool) -> (&'static str, String, String) {
        let count = self.items().len();
        let modifier = if cfg!(windows) { "Ctrl" } else { "Option" };
        let note = if copy {
            format!("松开 {modifier} 移动")
        } else {
            format!("按住 {modifier} 复制")
        };
        let action = if copy { "复制" } else { "移动" };
        let icon = if copy { "copy" } else { "arrow-right" };
        match self.0.target.borrow().as_ref() {
            Some(Target::Assistant) => (
                "paperclip",
                format!("向助手引用 {count} 项"),
                "只附名称和属性，不移动文件".into(),
            ),
            Some(Target::Group(group)) => {
                let folders = *self
                    .0
                    .folder_count
                    .get_or_init(|| self.items().iter().filter(|(_, folder)| *folder).count());
                if folders == 0 {
                    return ("folder", "仅可收藏文件夹".into(), String::new());
                }
                (
                    "star",
                    format!("收藏 {folders} 个文件夹到「{group}」"),
                    "文件保留在原位置".into(),
                )
            }
            Some(Target::Tag(tag)) => (
                "tags",
                format!("为 {count} 项添加「{tag}」"),
                "文件保留在原位置".into(),
            ),
            Some(Target::Directory(folder)) => {
                let hint = self.destination(folder);
                if hint == DirectoryHint::InsideSelection {
                    return ("folder", "不能拖到自身或子目录".into(), String::new());
                }
                if hint == DirectoryHint::SameParent && !copy {
                    return (
                        "folder",
                        "已有项目在此目录".into(),
                        format!("按住 {modifier} 复制"),
                    );
                }
                let target = match folder.parent() {
                    Some(parent) if parent.file_name().is_some() => {
                        format!("{} › {}", name(parent), name(folder))
                    }
                    _ => name(folder),
                };
                (icon, format!("{action} {count} 项到 {target}"), note)
            }
            None => (icon, format!("{action} {count} 项"), note),
        }
    }
}

/// Capture travels from the workspace to the pane and then the folder row.
/// The innermost target under the pointer takes precedence.
pub(super) fn drag_hint(el: Stateful<Div>, target: Target, p: Palette) -> Stateful<Div> {
    el.drag_over::<Drag>(move |s, _, _, _| s.bg(p.selected))
        .on_drag_move(move |ev: &gpui::DragMoveEvent<Drag>, _, cx| {
            if ev.bounds.contains(&ev.event.position) {
                *ev.drag(cx).0.target.borrow_mut() = Some(target.clone());
            }
        })
}

impl Render for Drag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = colors(cx);
        let (symbol, title, note) = self.caption(copy_modifier());
        col()
            .max_w(px(280.))
            .bg(p.surface)
            .border_1()
            .border_color(p.line)
            .text_color(p.text)
            .rounded_md()
            .shadow_md()
            .p_2()
            .gap_1()
            .child(
                row().gap_2().child(icon(symbol, 16., p.accent)).child(
                    div()
                        .id("drag-caption")
                        .test_support()
                        .min_w_0()
                        .truncate()
                        .text_ellipsis_middle()
                        .child(title),
                ),
            )
            .when(!note.is_empty(), |el| {
                el.child(div().text_xs().text_color(p.muted).child(note))
            })
    }
}

impl Files {
    #[cfg(windows)]
    pub(super) fn windows_drag(
        &mut self,
        event: &gpui::DragMoveEvent<Drag>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.bounds.contains(&event.event.position) {
            return;
        }
        let paths: Vec<_> = event
            .drag(cx)
            .items()
            .iter()
            .map(|(path, _)| path.clone())
            .collect();
        match crate::windows_drag::start(&paths) {
            Ok(()) => {
                cx.stop_active_drag(window);
            }
            Err(message) => {
                self.message = message;
                cx.notify();
            }
        }
    }

    pub(super) fn finish_reveal(&mut self, side: usize, window: &Window) {
        if let Some(result) = self.browser.finish_reveal(side) {
            match result {
                Ok(index) => {
                    if let Some(y) = self.restore_offsets[side].take() {
                        self.scroll[side]
                            .0
                            .borrow()
                            .base_handle
                            .set_offset(point(px(0.), px(y)));
                    }
                    self.scroll[side].scroll_to_item(
                        index / self.columns(side, window),
                        ScrollStrategy::Nearest,
                    );
                }
                Err(path) => {
                    self.message = format!("未找到「{}」，文件可能已移动或被隐藏。", name(&path))
                }
            }
        }
    }

    pub(super) fn grid_columns(&self, window: &Window) -> usize {
        self.columns(self.browser.active_pane, window)
    }

    pub(super) fn columns(&self, side: usize, window: &Window) -> usize {
        if self.view(side) != View::Grid {
            return 1;
        }
        ((self.pane_width(side, window) - 24.) / self.browser.tab(side).grid_size.width()).max(1.)
            as usize
    }

    // Preserve the same visible file across row/column reflow instead of
    // applying a stale pixel offset to a different number of tiles.
    pub(super) fn change_view(&mut self, side: usize, view: View, grid: GridSize, window: &Window) {
        let tab = self.browser.tab(side);
        let row = if self.view(side) == View::Grid {
            tab.grid_size.height(!tab.search.is_empty())
        } else if self.shared.borrow().profile.preferences.density == "compact" {
            27.
        } else {
            35.
        };
        let scroll = -f32::from(self.scroll[side].0.borrow().base_handle.offset().y);
        let first = (scroll / row).floor() as usize * self.columns(side, window);
        let lead = self.browser.lead(side).filter(|i| {
            self.browser
                .entries(side)
                .get(*i)
                .is_some_and(|e| tab.selected.contains(&e.path))
        });
        let tab = self.browser.tab_mut(side);
        tab.view = Some(view);
        tab.grid_size = grid;
        self.restore_offsets[side] = None;
        self.scroll[side] = UniformListScrollHandle::new();
        let columns = self.columns(side, window);
        if let Some(i) = lead {
            self.scroll[side].scroll_to_item(i / columns, ScrollStrategy::Nearest);
        } else if first > 0 {
            self.scroll[side].scroll_to_item(first / columns, ScrollStrategy::Top);
        }
        self.save();
    }

    fn drop_files(
        &mut self,
        target: PathBuf,
        paths: Vec<PathBuf>,
        copy: bool,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() || !(matches!(self.panel, Panel::None) || self.explorer_visible()) {
            return;
        }
        if self
            .hover_drag
            .take()
            .is_some_and(|d| d.original.iter().any(Option::is_some))
        {
            self.save();
        }
        if !copy && paths.iter().any(|p| p.parent() == Some(&target)) {
            self.message = "文件已在该目录中".into();
        } else {
            let side = (0..=usize::from(self.browser.split))
                .find(|&s| self.browser.tab(s).path == target)
                .unwrap_or(self.browser.active_pane);
            self.submitted_to(
                side,
                if copy {
                    self.engine.copy(paths, target)
                } else {
                    self.engine.move_items(paths, target)
                },
            );
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn drop_target(
        &self,
        el: Stateful<Div>,
        target: PathBuf,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let folder = target.clone();
        let p = colors(cx);
        drag_hint(el, Target::Directory(target.clone()), p)
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(p.selected))
            .on_drop(cx.listener(move |this, drag: &Drag, _, cx| {
                this.drop_files(
                    folder.clone(),
                    drag.items().iter().map(|(path, _)| path.clone()).collect(),
                    copy_modifier(),
                    cx,
                );
            }))
            .on_drop(cx.listener(move |this, files: &ExternalPaths, _, cx| {
                let copy = !from_filepace(files.paths(), cx) || copy_modifier();
                this.drop_files(target.clone(), files.paths().to_vec(), copy, cx);
            }))
    }

    pub(super) fn draggable(
        &self,
        element: Stateful<Div>,
        side: usize,
        slot: Option<usize>,
        item: &Entry,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let drag = Drag::default();
        let source = item.path.clone();
        let files = cx.weak_entity();
        element
            .on_drag(drag, move |d, _, _, cx| {
                let items = if let Some(index) = slot {
                    files
                        .read_with(cx, |this, _| {
                            this.browser
                                .column(index)
                                .entries
                                .iter()
                                .find(|e| e.path == source)
                                .map(|e| vec![(source.clone(), e.is_dir)])
                                .unwrap_or_default()
                        })
                        .unwrap_or_default()
                } else {
                    files
                        .read_with(cx, |this, _| this.browser.drag_items(side, &source))
                        .unwrap_or_default()
                };
                let _ = d.0.items.set(items);
                let view = cx.new(|_| d.clone());
                #[cfg(target_os = "macos")]
                cx.set_global(SourceDrag(view.downgrade()));
                view
            })
            .external_drag_payload(|d: &Drag, _, _| {
                (!d.items().is_empty()).then(|| {
                    ExternalDragPayload::Files(FileDragPaths::new(d.items().iter().cloned()))
                })
            })
    }

    fn defer_rename(&mut self, side: usize, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(rename_delay());
        self.pending_rename = Some(cx.spawn_in(w, async move |this, cx| {
            timer.await;
            let _ = this.update_in(cx, |this, w, cx| {
                if this.focus.is_focused(w)
                    && matches!(this.panel, Panel::None)
                    && this.browser.active_pane == side
                    && this
                        .browser
                        .single_entry(side)
                        .is_some_and(|entry| entry.path == path)
                {
                    this.act(Action::Rename, w, cx);
                }
            });
        }));
    }

    pub(super) fn folder_middle_click(
        &self,
        element: Stateful<Div>,
        side: usize,
        slot: Option<usize>,
        index: usize,
        item: &Entry,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if !item.navigable() {
            return element;
        }
        let path = item.path.clone();
        element.on_aux_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
            if !ev.is_middle_click() || !matches!(this.panel, Panel::None) {
                return;
            }
            let valid = match slot {
                Some(slot) => this
                    .browser
                    .column(slot)
                    .entries
                    .get(index)
                    .is_some_and(|row| row.path == path),
                None => this.resolve_row(side, index, &path).is_some(),
            };
            if valid {
                this.browser.background_tab(side, path.clone());
                this.save();
                cx.stop_propagation();
                cx.notify();
            }
        }))
    }

    fn file(
        &self,
        side: usize,
        index: usize,
        item: &std::sync::Arc<Entry>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = colors(cx);
        let tab = self.browser.tab(side);
        let selected = self.marquee_selected(side, index, tab.selected.contains(&item.path));
        let grid = self.view(side) == View::Grid;
        let detailed = self.view(side) == View::List;
        use super::thumbnails::ArtSize;
        let compact = self.shared.borrow().profile.preferences.density == "compact";
        let path = item.path.clone();
        let is_dir = item.navigable();
        let click_path = path.clone();
        let tag_dots = if !item.is_link
            && item.cloud.is_none()
            && self.shared.borrow().profile.sidebar.visible("badges:tags")
        {
            self.tag_cache.dots(&item.path, item.modified, p)
        } else {
            None
        };
        let full_name = item.tooltip();
        let entries = self.browser.entries(side);
        let neighbors = [index.checked_sub(1), Some(index + 1)]
            .into_iter()
            .flatten()
            .filter_map(|i| entries.get(i))
            .map(|e| e.name.as_str());
        let active = side == self.browser.active_pane;
        let editing = active
            && matches!(&self.panel, Panel::Editor(Edit::Rename(file)) if *file == item.path);
        let label_area = row()
            .min_w_0()
            .when(!grid, |el| el.flex_1())
            .when(grid, |el| el.w_full().justify_center());
        let label_area = if editing {
            label_area
                .id("inline-rename")
                .bg(p.surface)
                .rounded(p.radius)
                .text_color(p.text)
                .on_click(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(|this, ev: &gpui::MouseDownEvent, w, cx| {
                    if ev.button == MouseButton::Left
                        && let Panel::Editor(edit @ Edit::Rename(_)) = &this.panel
                    {
                        let value = this.input.read(cx).value().to_string();
                        if value.is_empty() {
                            this.dismiss(w, cx);
                        } else {
                            this.submit(edit.clone(), value, w, cx);
                        }
                    }
                }))
                .child(
                    Input::new(&self.input)
                        .small()
                        .h(px(24.))
                        .aria_label("重命名"),
                )
                .test_support()
                .into_any_element()
        } else {
            let label = names::display_name(&item.name, neighbors, grid);
            let editable =
                selected && active && tab.selected.len() == 1 && matches!(self.panel, Panel::None);
            let text = div()
                .id((
                    if side == 0 {
                        "left-label"
                    } else {
                        "right-label"
                    },
                    index,
                ))
                .min_w_0()
                .max_w_full()
                .truncate()
                .text_ellipsis_middle()
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .when(grid, |el| el.text_center())
                .when(editable, |el| {
                    let name_path = item.path.clone();
                    el.on_click(cx.listener(move |this, ev: &ClickEvent, w, cx| {
                        if matches!(ev, ClickEvent::Mouse(_))
                            && ev.standard_click()
                            && ev.click_count() == 1
                            && ev.modifiers() == gpui::Modifiers::default()
                            && this.focus.is_focused(w)
                            && this
                                .browser
                                .single_entry(side)
                                .is_some_and(|entry| entry.path == name_path)
                        {
                            this.defer_rename(side, name_path.clone(), w, cx);
                            cx.stop_propagation();
                        }
                    }))
                })
                .child(label)
                .test_support();
            label_area.child(text).into_any_element()
        };
        let element = div()
            .relative()
            .id(gpui::ElementId::Path(item.path.as_path().into()))
            .role(Role::ListItem)
            .aria_label(item.name.clone())
            .aria_selected(selected)
            .when(crate::clipboard::dimmed(&item.path), |el| el.opacity(0.48))
            .when(!editing, |el| {
                el.tooltip(move |w, cx| {
                    gpui::component::tooltip::Tooltip::new(full_name.clone()).build(w, cx)
                })
            })
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .min_w_0()
            .rounded(p.radius)
            .text_color(if item.hidden { p.muted } else { p.text })
            .when(grid, |el| {
                el.flex_col()
                    .justify_center()
                    .flex_1()
                    .h(px(tab.grid_size.height(!tab.search.is_empty())))
            })
            .when(!grid, |el| {
                el.w_full().h(px(if compact { 27. } else { 35. }))
            })
            .when(selected, |el| {
                if side == self.browser.active_pane {
                    el.bg(p.selected).text_color(p.accent)
                } else {
                    el.bg(p.hover)
                }
            })
            .when(!selected, |el| el.hover(move |s| s.bg(p.hover)))
            .on_click(cx.listener(move |this, ev: &ClickEvent, w, cx| {
                let Some(index) = this.resolve_row(side, index, &click_path) else {
                    return;
                };
                this.focus.focus(w, cx);
                this.focus_pane(side);
                let m = ev.modifiers();
                #[cfg(windows)]
                if ev.click_count() == 2 && m.alt && !m.control && !m.platform && !m.shift {
                    this.browser.select(side, index, false, false);
                    this.act(Action::Info, w, cx);
                    cx.stop_propagation();
                    return;
                }
                if ev.click_count() == 2
                    && is_dir
                    && (if cfg!(windows) { m.control } else { m.platform })
                {
                    this.navigate(side, |b| b.new_tab(side, click_path.clone()));
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                this.browser.select(
                    side,
                    index,
                    m.shift,
                    if cfg!(target_os = "macos") {
                        m.platform
                    } else {
                        m.control
                    },
                );
                if ev.click_count() == 2 {
                    if is_dir {
                        this.act(Action::Go(click_path.clone()), w, cx);
                    } else {
                        this.act(Action::Open, w, cx);
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .on_any_mouse_down(cx.listener(move |this, ev: &gpui::MouseDownEvent, w, cx| {
                if ev.button != MouseButton::Right
                    && !(cfg!(target_os = "macos")
                        && ev.button == MouseButton::Left
                        && ev.modifiers.control)
                {
                    return;
                }
                let Some(index) = this.resolve_row(side, index, &path) else {
                    return;
                };
                this.focus_pane(side);
                if !this.browser.tab(side).selected.contains(&path) {
                    this.browser.select(side, index, false, false);
                }
                this.open_commands(Some(ev.position), w, cx);
                cx.stop_propagation();
            }))
            .child(
                self.item_art(
                    item,
                    if grid {
                        ArtSize::Grid(tab.grid_size)
                    } else if compact {
                        ArtSize::Compact
                    } else {
                        ArtSize::Row
                    },
                    cx,
                )
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default()),
            )
            .child(label_area)
            .when_some(tag_dots, |el, dots| {
                el.child(dots.when(grid, |el| el.absolute().top_1().right_1()))
            })
            .when_some(item.cloud, |el, state| {
                el.aria_description(state.label()).child(
                    row()
                        .gap_1()
                        .flex_shrink_0()
                        .when(grid, |el| {
                            el.absolute()
                                .top_1()
                                .left_1()
                                .rounded_md()
                                .bg(p.surface)
                                .p_1()
                        })
                        .child(icon(state.icon(), 15., p.accent))
                        .when(detailed && !self.browser.split, |el| {
                            el.child(div().text_xs().text_color(p.muted).child(state.label()))
                        }),
                )
            })
            .when(item.is_link && item.cloud.is_none(), |el| {
                el.child(
                    div()
                        .when(grid, |el| el.absolute().top_1().right_1())
                        .child(icon("arrow-up-right", 12., p.muted)),
                )
            })
            .when(!tab.search.is_empty(), |el| {
                el.child(
                    div()
                        .when(grid, |el| el.w_full().text_center())
                        .when(!grid, |el| el.flex_1())
                        .truncate()
                        .text_ellipsis_middle()
                        .text_xs()
                        .text_color(p.muted)
                        .child({
                            let parent = item.path.parent().unwrap_or(Path::new(""));
                            if tab.search.tag_filter().is_some() {
                                parent
                            } else {
                                if parent == tab.path {
                                    Path::new("当前目录")
                                } else {
                                    parent.strip_prefix(&tab.path).unwrap_or(parent)
                                }
                            }
                            .display()
                            .to_string()
                        }),
                )
            })
            .when(!tab.search.is_empty(), |el| {
                let path = item.path.clone();
                el.child(
                    glyph(
                        ("reveal-tag", index),
                        "external-link",
                        "在系统中定位文件",
                        p,
                    )
                    .when(grid, |el| el.absolute().top_0().left_0())
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.reveal_path(&path);
                        cx.stop_propagation();
                    })),
                )
            })
            .when(detailed, |el| {
                el.when(!self.browser.split, |el| {
                    let kind =
                        crate::file_kind::Kind::for_path(&item.path, item.is_dir).label(&item.path);
                    el.child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .truncate()
                            .w(px(96.))
                            .child(kind),
                    )
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .text_right()
                        .flex_shrink_0()
                        .w(px(if self.browser.split { 61. } else { 77. }))
                        .child(if item.is_dir {
                            "—".into()
                        } else {
                            display_size(item.size)
                        }),
                )
                .when(!self.browser.split, |el| {
                    let time = chrono::DateTime::from_timestamp(item.modified as i64, 0)
                        .map(|t| {
                            t.with_timezone(&chrono::Local)
                                .format("%Y-%m-%d %H:%M")
                                .to_string()
                        })
                        .unwrap_or_default();
                    el.child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .text_right()
                            .flex_shrink_0()
                            .w(px(144.))
                            .child(time),
                    )
                })
            })
            .when(is_dir && self.view(side) == View::Columns, |el| {
                el.child(icon("chevron-right", 14., p.muted))
            });
        if editing {
            return element;
        }
        let element = self.folder_middle_click(element, side, None, index, item, cx);
        let element = self.draggable(element, side, None, item, cx);
        if is_dir {
            self.drop_target(element, item.path.clone(), cx)
        } else {
            element
        }
    }

    // The list can reorder between drawing a row and receiving its click.
    fn resolve_row(&self, side: usize, index: usize, path: &Path) -> Option<usize> {
        let entries = self.browser.entries(side);
        if entries.get(index).is_some_and(|entry| entry.path == path) {
            Some(index)
        } else {
            entries.iter().position(|e| e.path == path)
        }
    }

    fn header(&self, side: usize, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let tab = self.browser.tab(side);
        let heading = |label: &'static str, sort: Sort| {
            row()
                .id((label, side))
                .cursor_pointer()
                .gap_1()
                .child(label)
                .when(tab.sort == sort, |el| {
                    el.child(icon(
                        if tab.descending {
                            "chevron-down"
                        } else {
                            "chevron-up"
                        },
                        12.,
                        p.accent,
                    ))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.focus_pane(side);
                    this.browser.sort_by(side, sort);
                    this.save();
                    this.restore_offsets[side] = Some(0.);
                    cx.notify();
                }))
        };
        row()
            .text_xs()
            .text_color(p.muted)
            .gap(px(8.))
            .h(px(31.))
            .flex_shrink_0()
            .px(px(22.))
            .mb(px(4.))
            .border_b_1()
            .border_color(p.line)
            .child(heading("名称", Sort::Name).flex_1())
            .when(self.view(side) == View::List, |el| {
                el.when(!self.browser.split, |el| {
                    el.child(div().w(px(96.)).child("类型"))
                })
                .child(
                    heading("大小", Sort::Size)
                        .w(px(if self.browser.split { 61. } else { 77. }))
                        .justify_end(),
                )
                .when(!self.browser.split, |el| {
                    el.child(
                        heading("修改时间", Sort::Modified)
                            .w(px(144.))
                            .justify_end(),
                    )
                })
            })
    }

    pub(super) fn list(
        &mut self,
        side: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = colors(cx);
        let tab = self.browser.tab(side);
        let count = self.browser.entries(side).len();
        let columns = self.columns(side, window);
        let mut area = col()
            .id(("area", side))
            .role(Role::List)
            .size_full()
            .flex_1()
            .px(px(12.))
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev, w, cx| {
                    this.begin_marquee(side, ev, w, cx);
                }),
            )
            .on_scroll(cx.listener(move |this, _, _, _| {
                this.pending_rename = None;
                this.restore_offsets[side] = None;
            }))
            .on_any_mouse_down(cx.listener(move |this, ev: &gpui::MouseDownEvent, w, cx| {
                if ev.button != MouseButton::Right
                    && !(cfg!(target_os = "macos")
                        && ev.button == MouseButton::Left
                        && ev.modifiers.control)
                {
                    return;
                }
                this.focus_pane(side);
                this.browser.clear_selection(side);
                this.open_commands(Some(ev.position), w, cx);
                cx.stop_propagation();
            }))
            .on_click(cx.listener(move |this, _, w, cx| {
                this.focus_pane(side);
                this.focus.focus(w, cx);
                this.browser.clear_selection(side);
                cx.notify();
            }));
        if let Some(error) = &tab.error {
            area = area.child(
                div()
                    .id(("read-status", side))
                    .text_xs()
                    .text_color(if tab.unavailable { p.danger } else { p.muted })
                    .p_2()
                    .line_clamp(2)
                    .child(error.clone())
                    .tooltip({
                        let error = error.clone();
                        move |w, cx| {
                            gpui::component::tooltip::Tooltip::new(error.clone()).build(w, cx)
                        }
                    }),
            );
        }
        if count == 0 {
            let text = if tab.loading {
                "正在读取…"
            } else if tab.unavailable {
                "无法显示目录"
            } else if !tab.filter.is_empty() || !tab.search.is_empty() {
                "没有匹配的项目"
            } else {
                "此文件夹为空"
            };
            area = area.child(
                col()
                    .justify_center()
                    .items_center()
                    .gap_3()
                    .flex_1()
                    .text_color(p.muted)
                    .child(icon("folder-open", 36., p.muted))
                    .child(text)
                    .when(tab.unavailable && !tab.loading, |el| {
                        el.child(
                            row()
                                .gap_2()
                                .child(
                                    button(("retry", side), "refresh-cw", "重试", p)
                                        .bg(p.selected)
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            this.focus_pane(side);
                                            this.act(Action::Refresh, w, cx);
                                            cx.stop_propagation();
                                        })),
                                )
                                .child(
                                    button(("go-up", side), "arrow-up", "返回上级", p).on_click(
                                        cx.listener(move |this, _, w, cx| {
                                            this.focus_pane(side);
                                            this.act(Action::Up, w, cx);
                                            cx.stop_propagation();
                                        }),
                                    ),
                                ),
                        )
                    }),
            );
        } else {
            if let Some(value) = self.restore_offsets[side] {
                let handle = self.scroll[side].0.borrow();
                handle.base_handle.set_offset(point(px(0.), px(value)));
                if !tab.loading || value == 0. || handle.base_handle.max_offset().y >= px(-value) {
                    self.restore_offsets[side] = None;
                }
            }
            let list = uniform_list(
                ("files", side),
                count.div_ceil(columns),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let entries = this.browser.entries(side);
                    range
                        .map(|i| {
                            let mut strip = row().w_full();
                            for index in i * columns..(i + 1) * columns {
                                strip = if let Some(item) = entries.get(index) {
                                    strip.child(this.file(side, index, item, cx).test_support())
                                } else {
                                    strip.child(div().flex_1())
                                };
                            }
                            strip
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll[side])
            .size_full();
            area = area.relative().child(list).child(
                gpui::component::scroll::Scrollbar::vertical(&self.scroll[side])
                    .viewport_from_layout(),
            );
        }
        if tab.unavailable {
            area
        } else {
            self.drop_target(area, tab.path.clone(), cx)
        }
    }

    pub(super) fn contents(&mut self, side: usize, window: &Window, cx: &mut Context<Self>) -> Div {
        let mut area = row().flex_1().min_h_0().overflow_hidden();
        if self.browser.column(2 * side).path.is_some() {
            area = area.child(self.folder_column(2 * side, window, cx));
        }
        area = area.child(
            col()
                .h_full()
                .flex_1()
                .child(self.header(side, cx))
                .when(
                    side == self.browser.active_pane
                        && matches!(
                            self.panel,
                            Panel::Editor(Edit::Folder | Edit::File | Edit::Group(_))
                        ),
                    |el| {
                        let p = colors(cx);
                        let file = matches!(self.panel, Panel::Editor(Edit::File));
                        let mut line =
                            row()
                                .id("inline-create")
                                .mx(px(12.))
                                .h(px(36.))
                                .px_2()
                                .gap_2()
                                .flex_shrink_0()
                                .rounded(p.radius)
                                .bg(p.selected)
                                .on_mouse_down_out(cx.listener(
                                    |this, ev: &gpui::MouseDownEvent, w, cx| {
                                        if ev.button == MouseButton::Left
                                            && matches!(
                                                this.panel,
                                                Panel::Editor(
                                                    Edit::Folder | Edit::File | Edit::Group(_)
                                                )
                                            )
                                        {
                                            this.dismiss(w, cx);
                                        }
                                    },
                                ))
                                .child(icon(
                                    if file { "file-plus" } else { "folder-plus" },
                                    18.,
                                    p.accent,
                                ))
                                .child(div().min_w_0().flex_1().child(
                                    Input::new(&self.input).small().h(px(26.)).aria_label(
                                        if file {
                                            "新建文件"
                                        } else {
                                            "新建文件夹"
                                        },
                                    ),
                                ));
                        if let Panel::Editor(Edit::Group(paths)) = &self.panel {
                            line = line.child(
                                div()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(format!("移入 {} 项", paths.len())),
                            );
                        }
                        el.child(
                            line.child(
                                glyph("confirm-create", "check", "确定 · Enter", p).on_click(
                                    cx.listener(|this, _, w, cx| {
                                        if let Panel::Editor(edit) = &this.panel {
                                            this.submit(
                                                edit.clone(),
                                                this.input.read(cx).value().to_string(),
                                                w,
                                                cx,
                                            );
                                        }
                                    }),
                                ),
                            )
                            .child(
                                glyph("cancel-create", "x", "取消 · Esc", p)
                                    .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
                            )
                            .test_support(),
                        )
                    },
                )
                .child(self.list(side, window, cx)),
        );
        if self.browser.column(2 * side + 1).path.is_some() {
            area = area.child(self.folder_column(2 * side + 1, window, cx));
        } else if self.column_file_visible(side, window) {
            area = area.child(self.file_column(side, window, cx));
        }
        area
    }
}

// The source drag already owns a frozen list of paths. Browsing under it
// must never replace the original selection or persist a cancelled visit.
pub(super) struct HoverDrag {
    pointer: gpui::Point<gpui::Pixels>,
    source: Option<Drag>,
    candidate: Option<(usize, PathBuf, std::time::Instant)>,
    original: [Option<crate::browser::Tab>; 2],
    focus: usize,
    entered_at: Option<gpui::Point<gpui::Pixels>>,
}

impl Files {
    pub(super) fn track_drag(&mut self, pointer: gpui::Point<gpui::Pixels>, source: Option<Drag>) {
        self.tree.drag_position(pointer);
        let state = self.hover_drag.get_or_insert_with(|| HoverDrag {
            pointer,
            source,
            candidate: None,
            original: Default::default(),
            focus: self.browser.active_pane,
            entered_at: None,
        });
        state.pointer = pointer;
    }

    pub(super) fn update_drag_hover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut hover) = self.hover_drag.take() else {
            return;
        };
        if !cx.has_active_drag() || !matches!(self.panel, Panel::None) {
            for (side, tab) in hover.original.into_iter().enumerate() {
                if let Some(tab) = tab {
                    self.restore_offsets[side] = Some(tab.scroll);
                    self.browser.restore_hover(side, tab);
                }
            }
            self.browser.focus(hover.focus);
            return;
        }
        let pos = hover.pointer;
        let mut candidate = None;
        for side in 0..=usize::from(self.browser.split) {
            let state = self.scroll[side].0.borrow();
            let scroll = &state.base_handle;
            let b = scroll.bounds();
            let entries = self.browser.entries(side);
            if !b.contains(&pos) || entries.is_empty() || b.is_empty() {
                continue;
            }
            let Some(layout) = state.last_item_size else {
                continue;
            };
            let offset = scroll.offset();
            let rate = |distance: gpui::Pixels| ((32. - f32::from(distance)) / 32.).clamp(0., 1.);
            let speed = 14. * (rate(pos.y - b.top()) - rate(b.bottom() - pos.y));
            let y = (offset.y + px(speed)).clamp(-scroll.max_offset().y, px(0.));
            if y != offset.y {
                self.restore_offsets[side] = None;
                scroll.set_offset(point(offset.x, y));
                window.request_animation_frame();
                break;
            }
            // Don't drill down through an arbitrary chain of folders while
            // the pointer is stationary after entering the first one.
            if hover.entered_at.is_some_and(|p| (pos - p).magnitude() < 5.) {
                break;
            }
            hover.entered_at = None;
            let cols = self.columns(side, window);
            let h = f32::from(layout.contents.height) / entries.len().div_ceil(cols) as f32;
            let r = (f32::from(pos.y - b.top() - offset.y) / h) as usize;
            let c = (f32::from(pos.x - b.left()) * cols as f32 / f32::from(b.size.width)) as usize;
            if c < cols
                && let Some(entry) = entries.get(r * cols + c)
                && entry.navigable()
                && !entry.is_link
                && hover
                    .source
                    .as_ref()
                    .is_none_or(|d| d.destination(&entry.path) != DirectoryHint::InsideSelection)
            {
                candidate = Some((side, entry.path.clone()));
            }
            break;
        }
        if let Some((side, path)) = candidate {
            let since = hover
                .candidate
                .take()
                .filter(|(s, p, _)| *s == side && *p == path)
                .map_or_else(std::time::Instant::now, |(_, _, t)| t);
            if since.elapsed() >= Duration::from_millis(700) {
                self.browser.tab_mut(side).scroll =
                    self.scroll[side].0.borrow().base_handle.offset().y.into();
                hover.original[side].get_or_insert_with(|| self.browser.tab(side).clone());
                self.browser.go(side, path);
                self.restore_offsets[side] = Some(0.);
                hover.entered_at = Some(pos);
            } else {
                hover.candidate = Some((side, path, since));
                window.request_animation_frame();
            }
        } else {
            hover.candidate = None;
        }
        self.hover_drag = Some(hover);
    }
}

#[cfg(test)]
mod drag_tests {
    use super::*;

    #[test]
    fn hints_follow_the_drop_target_and_the_last_modifier() {
        let payload = Drag::default();
        let folder = PathBuf::from("工作资料");
        let child = folder.join("素材");
        payload
            .0
            .items
            .set(vec![(child.clone(), true), (folder.join("说明.md"), false)])
            .unwrap();
        let hint = |target| {
            payload.clear();
            payload.0.target.replace(Some(target));
            payload.caption(false).1
        };
        assert!(hint(Target::Directory(folder.clone())).contains("已有"));
        assert!(payload.caption(true).1.contains("复制 2 项"));
        assert!(hint(Target::Directory(child.join("成片"))).contains("不能"));
        assert!(payload.caption(true).1.contains("不能"));
        assert!(hint(Target::Directory(PathBuf::from("外置备份"))).contains("移动 2 项"));
        assert!(hint(Target::Group("作品".into())).contains("收藏 1 个文件夹"));
        assert!(hint(Target::Tag("红色".into())).contains("2 项"));
        assert!(hint(Target::Directory(folder)).contains("已有"));
        payload.clear();
        assert_eq!(payload.caption(false).1, "移动 2 项");
    }

    #[test]
    #[ignore = "benchmarks drag feedback on a large synthetic selection"]
    fn benchmark_drag_feedback() {
        let payload = Drag::default();
        let files = (0..100_000)
            .map(|i| (PathBuf::from(format!("工作区/照片/项目{i:05}.png")), false))
            .collect();
        payload.0.items.set(files).unwrap();
        let mut first = Vec::new();
        let mut repeated = Vec::new();
        for i in 0..3 {
            let folder = format!("外置备份/目标{i}");
            let target = PathBuf::from(&folder);
            payload
                .0
                .target
                .replace(Some(Target::Directory(target.clone())));
            let start = std::time::Instant::now();
            let text = payload.caption(false);
            first.push(start.elapsed());
            assert!(text.1.contains("移动 100000 项"));
            let start = std::time::Instant::now();
            for j in 0..1000 {
                payload.clear();
                payload
                    .0
                    .target
                    .replace(Some(Target::Directory(target.clone())));
                std::hint::black_box(payload.caption(j % 2 == 0));
            }
            repeated.push(start.elapsed());
        }
        eprintln!("drag 100000 paths: first target {first:?}, 1000 repeated updates {repeated:?}");
    }
}
