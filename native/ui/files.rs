mod names;

use super::*;
use crate::browser::Entry;
use gpui::{
    Div, ExternalDragPayload, ExternalPaths, FileDragPaths, Role, Stateful, TestSupportExt,
    uniform_list,
};
use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
};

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

    pub(super) fn grid_columns(&self, window: &Window) -> usize {
        self.columns(self.browser.active_pane, window)
    }

    fn columns(&self, side: usize, window: &Window) -> usize {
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
        if paths.is_empty() || !matches!(self.panel, Panel::None) {
            return;
        }
        if !copy && paths.iter().any(|p| p.parent() == Some(&target)) {
            self.message = "文件已在该目录中".into();
        } else {
            self.submitted(if copy {
                self.engine.copy(paths, target)
            } else {
                self.engine.move_items(paths, target)
            });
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

    fn file(
        &self,
        side: usize,
        index: usize,
        item: &std::sync::Arc<Entry>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = colors(cx);
        let tab = self.browser.tab(side);
        let selected = tab.selected.contains(&item.path);
        let grid = self.view(side) == View::Grid;
        let detailed = self.view(side) == View::List;
        use super::thumbnails::ArtSize;
        let compact = self.shared.borrow().profile.preferences.density == "compact";
        let path = item.path.clone();
        let is_dir = item.navigable();
        let click_path = path.clone();
        let tag_dots =
            if !item.is_link && self.shared.borrow().profile.sidebar.visible("badges:tags") {
                self.tag_cache.dots(&item.path, item.modified, p)
            } else {
                None
            };
        let full_name = item.path.display().to_string();
        let entries = self.browser.entries(side);
        let neighbors = [index.checked_sub(1), Some(index + 1)]
            .into_iter()
            .flatten()
            .filter_map(|i| entries.get(i))
            .map(|e| e.name.as_str());
        let label = names::display_name(&item.name, neighbors, grid);
        let element = div()
            .relative()
            .id(gpui::ElementId::Path(item.path.as_path().into()))
            .role(Role::ListItem)
            .aria_label(item.name.clone())
            .aria_selected(selected)
            .tooltip(move |w, cx| {
                gpui::component::tooltip::Tooltip::new(full_name.clone()).build(w, cx)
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
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, w, cx| {
                    let Some(index) = this.resolve_row(side, index, &path) else {
                        return;
                    };
                    this.focus_pane(side);
                    if !this.browser.tab(side).selected.contains(&path) {
                        this.browser.select(side, index, false, false);
                    }
                    this.open_commands(Some(ev.position), w, cx);
                    cx.stop_propagation();
                }),
            )
            .child(self.item_art(
                item,
                if grid {
                    ArtSize::Grid(tab.grid_size)
                } else if compact {
                    ArtSize::Compact
                } else {
                    ArtSize::Row
                },
                cx,
            ))
            .child(
                div()
                    .id((
                        if side == 0 {
                            "left-label"
                        } else {
                            "right-label"
                        },
                        index,
                    ))
                    .test_support()
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_middle()
                    .when(!grid, |el| el.flex_1())
                    .when(grid, |el| el.w_full().text_center())
                    .child(label),
            )
            .when_some(tag_dots, |el, dots| {
                el.child(dots.when(grid, |el| el.absolute().top_1().right_1()))
            })
            .when(item.is_link, |el| {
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
            .on_scroll(cx.listener(move |this, _, _, _| {
                this.restore_offsets[side] = None;
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, w, cx| {
                    this.focus_pane(side);
                    this.browser.clear_selection(side);
                    this.open_commands(Some(ev.position), w, cx);
                    cx.stop_propagation();
                }),
            )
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
                                    strip.child(this.file(side, index, item, cx))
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
