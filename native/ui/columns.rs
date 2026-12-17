use super::thumbnails::ArtSize;
use super::*;
use crate::browser::Entry;
use gpui::{Div, TestSupportExt};
use std::sync::{Arc, Weak};

#[derive(Default)]
pub(super) struct Columns {
    scroll: [UniformListScrollHandle; 4],
    current: [Option<PathBuf>; 2],
    focus_sibling: [bool; 2],
    excerpts: [Excerpt; 2],
}

#[derive(Default)]
struct Excerpt {
    item: Weak<Entry>,
    text: Option<String>,
}

fn text_file(entry: &Entry) -> bool {
    entry.cloud.is_none()
        && !entry.is_link
        && !entry.is_dir
        && entry.size > 0
        && crate::file_kind::Kind::for_path(&entry.path, false).is_text()
}

impl Files {
    fn columns_visible(&self, side: usize, window: &Window) -> bool {
        (side == 0 || self.browser.split)
            && self.view(side) == View::Columns
            && self.browser.tab(side).search.is_empty()
            && !self.browser.tab(side).unavailable
            && self.pane_width(side, window) >= 389.
    }

    pub(super) fn column_file_visible(&self, side: usize, window: &Window) -> bool {
        self.columns_visible(side, window)
            && self
                .browser
                .single_entry(side)
                .is_some_and(|e| !e.navigable())
    }

    fn column_excerpt(&mut self, side: usize, entry: Option<Arc<Entry>>, cx: &mut Context<Self>) {
        let slot = &mut self.columns.excerpts[side];
        let Some(entry) = entry.filter(|e| text_file(e)) else {
            *slot = Excerpt::default();
            return;
        };
        let key = Arc::downgrade(&entry);
        if slot.item.ptr_eq(&key) {
            return;
        }
        *slot = Excerpt {
            item: key.clone(),
            text: None,
        };
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            // Avoid opening files the user just passes with the arrow keys.
            executor.timer(Duration::from_millis(140)).await;
            if !this
                .read_with(cx, |view, _| view.columns.excerpts[side].item.ptr_eq(&key))
                .unwrap_or(false)
            {
                return;
            }
            let text = executor
                .spawn(async move { crate::preview::excerpt(&entry.path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let slot = &mut this.columns.excerpts[side];
                if slot.item.ptr_eq(&key) && text.is_some() {
                    slot.text = text;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn prepare_columns(&mut self, window: &Window, cx: &mut Context<Self>) {
        let mut paths = [None, None, None, None];
        for side in 0..2 {
            let visible = self.columns_visible(side, window);
            let selected = if visible {
                self.browser.single_entry(side).cloned()
            } else {
                None
            };
            let path = &self.browser.tab(side).path;
            let show_child = selected
                .as_ref()
                .is_some_and(|e| !e.navigable() || !e.is_link);
            if visible && (!show_child || self.pane_width(side, window) >= 620.) {
                paths[side * 2] = path.parent().map(Path::to_owned);
            }
            if let Some(entry) = selected
                .as_ref()
                .filter(|e| e.navigable() && !e.is_link && e.cloud.is_none())
            {
                paths[side * 2 + 1] = Some(entry.path.clone());
            }
            if visible && self.columns.current[side].as_ref() != Some(path) {
                self.columns.current[side] = Some(path.clone());
                self.columns.focus_sibling[side] = true;
            }
            self.column_excerpt(side, selected, cx);
        }
        for (slot, path) in paths.iter().enumerate() {
            if self.browser.column(slot).path != *path {
                self.columns.scroll[slot] = Default::default();
                if slot.is_multiple_of(2) {
                    self.columns.focus_sibling[slot / 2] = true;
                }
            }
        }
        self.browser.set_columns(paths);
        for side in 0..2 {
            if self.columns.focus_sibling[side] {
                let column = self.browser.column(2 * side);
                if !column.loading && column.path.is_some() {
                    if let Some(index) = column
                        .entries
                        .iter()
                        .position(|e| e.path == self.browser.tab(side).path)
                    {
                        self.columns.scroll[2 * side]
                            .scroll_to_item(index, ScrollStrategy::Nearest);
                    }
                    self.columns.focus_sibling[side] = false;
                }
            }
        }
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn current_excerpt(&self, side: usize) -> Option<&str> {
        self.columns.excerpts[side].text.as_deref()
    }

    fn column_width(&self, slot: usize, window: &Window) -> gpui::Pixels {
        let width = self.pane_width(slot / 2, window);
        let share = if width < 620. {
            0.41
        } else if slot.is_multiple_of(2) {
            0.25
        } else {
            0.33
        };
        px((width * share).clamp(144., if slot.is_multiple_of(2) { 212. } else { 310. }))
    }

    fn column_item(&self, slot: usize, index: usize, cx: &Context<Self>) -> Option<Div> {
        let side = slot / 2;
        let column = self.browser.column(slot);
        let item = column.entries.get(index)?;
        let active = item.path == self.browser.tab(side).path;
        let p = colors(cx);
        let path = item.path.clone();
        let full = item.tooltip();
        let is_dir = item.navigable();
        let link = row()
            .id((
                ["siblings-l", "children-l", "siblings-r", "children-r"][slot],
                index,
            ))
            .h(px(32.))
            .w_full()
            .gap_1()
            .px_1()
            .rounded(p.radius)
            .cursor_pointer()
            .role(gpui::Role::ListItem)
            .aria_selected(active)
            .aria_label(item.name.clone())
            .when(active, |el| el.bg(p.selected).text_color(p.accent))
            .when(!active, |el| el.hover(move |s| s.bg(p.hover)))
            .child(self.item_art(item, ArtSize::Column, cx))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_ellipsis_middle()
                    .child(item.name.clone()),
            )
            .when_some(item.cloud, |el, state| {
                el.aria_description(state.label())
                    .child(icon(state.icon(), 14., p.accent))
            })
            .when(is_dir, |el| el.child(icon("chevron-right", 12., p.muted)))
            .tooltip(move |w, cx| gpui::component::tooltip::Tooltip::new(full.clone()).build(w, cx))
            .on_click(cx.listener(move |this, _, w, cx| {
                let current = this.browser.column(slot);
                if !current.entries.get(index).is_some_and(|e| e.path == path) {
                    return;
                }
                this.focus_pane(side);
                if is_dir {
                    this.act(Action::Go(path.clone()), w, cx);
                } else {
                    this.focus.focus(w, cx);
                    this.preview_file(path.clone(), None, cx);
                    cx.notify();
                }
                cx.stop_propagation();
            }));
        let link = self.folder_middle_click(link, side, Some(slot), index, item, cx);
        let link = self.draggable(link, side, Some(slot), item, cx);
        let link = if is_dir {
            self.drop_target(link, item.path.clone(), cx)
        } else {
            link
        };
        Some(div().px_1().child(link.test_support()))
    }

    pub(super) fn folder_column(&self, slot: usize, window: &Window, cx: &Context<Self>) -> Div {
        let column = self.browser.column(slot);
        let Some(folder) = column.path.as_ref() else {
            return col();
        };
        let p = colors(cx);
        let parent = slot.is_multiple_of(2);
        let target = folder.clone();
        let full = target.display().to_string();
        let scroll = &self.columns.scroll[slot];
        let count = column.entries.len();
        let heading = row()
            .id(("column-folder", slot))
            .h(px(31.))
            .w_full()
            .px_2()
            .gap_1()
            .flex_shrink_0()
            .border_b_1()
            .border_color(p.line)
            .text_xs()
            .cursor_pointer()
            .text_color(p.muted)
            .hover(move |s| s.bg(p.hover))
            .child(icon(
                if parent { "arrow-up" } else { "folder-open" },
                14.,
                p.muted,
            ))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_ellipsis_middle()
                    .child(name(folder)),
            )
            .child(if column.loading {
                "…".to_string()
            } else {
                count.to_string()
            })
            .tooltip(move |w, cx| gpui::component::tooltip::Tooltip::new(full.clone()).build(w, cx))
            .on_click(cx.listener(move |this, _, w, cx| {
                this.focus_pane(slot / 2);
                this.act(Action::Go(target.clone()), w, cx);
            }));
        let mut body = col()
            .id(("side-column", slot))
            .h_full()
            .w(self.column_width(slot, window))
            .flex_shrink_0()
            .gap_1()
            .border_color(p.line)
            .when(parent, |el| el.border_r_1())
            .when(!parent, |el| el.border_l_1())
            .child(heading.test_support());
        if let Some(error) = &column.error {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(p.danger)
                    .p_2()
                    .child(error.clone()),
            );
        }
        if count > 0 {
            body = body.child(
                div()
                    .relative()
                    .min_h_0()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        gpui::uniform_list(
                            ("column-list", slot),
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .filter_map(|i| this.column_item(slot, i, cx))
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(scroll)
                        .size_full(),
                    )
                    .child(
                        gpui::component::scroll::Scrollbar::vertical(scroll).viewport_from_layout(),
                    ),
            );
        } else if column.error.is_none() {
            body = body.child(
                div()
                    .text_color(p.muted)
                    .text_xs()
                    .p_2()
                    .child(if column.loading {
                        "正在读取…"
                    } else if parent {
                        "没有其他文件夹"
                    } else {
                        "此文件夹为空"
                    }),
            );
        }
        div()
            .h_full()
            .flex_shrink_0()
            .child(self.drop_target(body, folder.clone(), cx))
    }

    pub(super) fn file_column(&self, side: usize, window: &Window, cx: &Context<Self>) -> Div {
        let Some(entry) = self.browser.single_entry(side) else {
            return col();
        };
        let p = colors(cx);
        let full = entry.tooltip();
        let kind = crate::file_kind::Kind::for_path(&entry.path, entry.is_dir).label(&entry.path);
        let mut body = col()
            .w(self.column_width(side * 2 + 1, window))
            .h_full()
            .flex_shrink_0()
            .border_l_1()
            .border_color(p.line)
            .child(
                row()
                    .h(px(31.))
                    .flex_shrink_0()
                    .px_2()
                    .border_b_1()
                    .border_color(p.line)
                    .text_xs()
                    .text_color(p.muted)
                    .child("文件预览"),
            );
        let picture = col()
            .items_center()
            .gap_2()
            .p_2()
            .child(self.item_art(
                entry,
                ArtSize::Inspector(
                    (f32::from(self.column_width(side * 2 + 1, window)) - 20.).min(184.),
                ),
                cx,
            ))
            .child(
                div()
                    .id(("selected-name", side))
                    .w_full()
                    .text_center()
                    .truncate()
                    .text_ellipsis_middle()
                    .child(entry.name.clone())
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(full.clone()).build(w, cx)
                    }),
            )
            .child(
                div()
                    .text_color(p.muted)
                    .text_xs()
                    .truncate()
                    .child(if entry.is_dir {
                        kind
                    } else {
                        format!("{} · {}", kind, display_size(entry.size))
                    }),
            )
            .when_some(entry.cloud, |el, state| {
                el.child(
                    row()
                        .gap_1()
                        .text_xs()
                        .text_color(p.muted)
                        .child(icon(state.icon(), 14., p.accent))
                        .child(state.label()),
                )
            })
            .child(
                button(("column-preview", side), "eye", "预览", p)
                    .bg(p.selected)
                    .text_color(p.accent)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.focus_pane(side);
                        this.act(Action::Preview, w, cx);
                    }))
                    .test_support(),
            );
        body = body.child(picture);
        if let Some(text) = &self.columns.excerpts[side].text {
            body = body.child(
                div()
                    .id(("excerpt", side))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .m_2()
                    .border_t_1()
                    .border_color(p.line)
                    .pt_2()
                    .text_xs()
                    .text_color(p.muted)
                    .child(text.clone()),
            );
        }
        body
    }
}
