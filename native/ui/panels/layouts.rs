use super::{rows::virtual_rows, *};
use crate::profile::{Layout, Profile};
use gpui::TestSupportExt;
use serde_json::Value;
use std::rc::Rc;

#[derive(Clone)]
enum Saved {
    Layout(Layout),
    Search(Value),
}

impl Saved {
    fn label(&self) -> &str {
        match self {
            Self::Layout(layout) => &layout.name,
            Self::Search(value) => value["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| value["query"].as_str())
                .unwrap_or("已保存的搜索"),
        }
    }

    fn set_label(&mut self, label: &str) -> Result<(), String> {
        match self {
            Self::Layout(l) => l.name = label.into(),
            Self::Search(v) if v.is_object() => v["name"] = label.into(),
            _ => return Err("搜索记录格式有误，无法改名".into()),
        }
        Ok(())
    }

    fn description(&self) -> String {
        match self {
            Self::Layout(layout) => {
                let pane = |side: &profile::Pane| {
                    side.tabs
                        .get(side.active)
                        .map(|t| t.path.display().to_string())
                        .unwrap_or_default()
                };
                let state = &layout.window;
                match &state.right {
                    Some(right) => format!(
                        "双栏 · {} 个标签页  {}  ⇄  {}",
                        state.left.tabs.len() + right.tabs.len(),
                        pane(&state.left),
                        pane(right)
                    ),
                    None => format!(
                        "单栏 · {} 个标签页  {}",
                        state.left.tabs.len(),
                        pane(&state.left)
                    ),
                }
            }
            Self::Search(value) => search::saved_search(value)
                .map(|(path, search)| format!("{search}  ·  {}", path.display()))
                .unwrap_or_else(|e| e),
        }
    }

    fn current(&self, files: &Files) -> Result<Self, String> {
        match self {
            Self::Layout(layout) => Ok(Self::Layout(Layout {
                name: layout.name.clone(),
                window: files.snapshot(),
            })),
            Self::Search(value) => {
                let tab = files.browser.tab(files.browser.active_pane);
                if tab.search.is_empty() || tab.search.tag_filter().is_some() {
                    return Err("先在当前栏搜索，再用搜索条件更新这条记录".into());
                }
                let mut next = value.clone();
                let dest = next.as_object_mut().ok_or("原搜索记录格式有误")?;
                let fields = serde_json::json!(tab.search.fields());
                dest.extend(fields.as_object().unwrap().clone());
                dest.insert(
                    "path".into(),
                    tab.path.to_str().ok_or("路径无法保存")?.into(),
                );
                Ok(Self::Search(next))
            }
        }
    }

    fn matches(&self, profile: &Profile, index: usize) -> bool {
        match self {
            Self::Layout(layout) => profile.layouts.get(index) == Some(layout),
            Self::Search(search) => profile.saved_searches.get(index) == Some(search),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Create,
    Rename,
    Update,
    Remove,
}

pub(in crate::ui) struct SavedEdit {
    operation: Operation,
    original: Rc<Saved>,
    index: usize,
    next: Option<Saved>,
    pub(in crate::ui) error: Option<String>,
    pub(super) scroll: UniformListScrollHandle,
}

impl SavedEdit {
    pub(super) fn title(&self) -> &'static str {
        match self.operation {
            Operation::Create => "保存当前布局",
            Operation::Rename => "重命名",
            Operation::Update => "用当前内容更新",
            Operation::Remove => "移除保存的记录",
        }
    }

    pub(in crate::ui) fn accepts_name(&self) -> bool {
        matches!(self.operation, Operation::Create | Operation::Rename)
    }

    fn commit(&self, profile: &mut Profile, label: &str) -> Result<(), String> {
        if self.operation != Operation::Create && !self.original.matches(profile, self.index) {
            return Err("此记录已在其他窗口更改，请返回后重新选择".into());
        }
        if self.operation == Operation::Remove {
            match self.original.as_ref() {
                Saved::Layout(_) => {
                    profile.layouts.remove(self.index);
                }
                Saved::Search(_) => {
                    profile.saved_searches.remove(self.index);
                }
            }
            return Ok(());
        }
        let mut next = self
            .next
            .clone()
            .unwrap_or_else(|| self.original.as_ref().clone());
        if self.accepts_name() {
            let name = label.trim();
            if name.is_empty() {
                return Err("请输入名称".into());
            }
            if name.chars().count() > 100 || name.chars().any(char::is_control) {
                return Err("请使用不超过 100 字的单行名称".into());
            }
            next.set_label(name)?;
        }
        match next {
            Saved::Layout(layout) => {
                if self.accepts_name()
                    && profile.layouts.iter().enumerate().any(|(i, l)| {
                        (self.operation == Operation::Create || i != self.index)
                            && l.name == layout.name
                    })
                {
                    return Err("已有同名布局，请换一个名称或更新已有布局".into());
                }
                if self.operation == Operation::Create {
                    profile.layouts.push(layout);
                } else {
                    profile.layouts[self.index] = layout;
                }
            }
            Saved::Search(search) => {
                if self.operation == Operation::Update {
                    let candidate = search::saved_search(&search)?;
                    if profile.saved_searches.iter().enumerate().any(|(i, v)| {
                        i != self.index
                            && search::saved_search(v).is_ok_and(|item| item == candidate)
                    }) {
                        return Err("已有相同位置和条件的搜索".into());
                    }
                }
                profile.saved_searches[self.index] = search;
            }
        }
        Ok(())
    }
}

impl Files {
    fn edit_saved(
        &mut self,
        operation: Operation,
        original: Rc<Saved>,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Panel::Layouts(scroll) = &self.panel else {
            return;
        };
        let (next, error) = if operation == Operation::Update {
            match original.current(self) {
                Ok(next) => (Some(next), None),
                Err(error) => (None, Some(error)),
            }
        } else {
            (None, None)
        };
        let edit = SavedEdit {
            operation,
            original,
            index,
            next,
            error,
            scroll: scroll.clone(),
        };
        if edit.accepts_name() {
            self.input.update(cx, |state, cx| {
                state.set_value(edit.original.label().to_string(), w, cx);
                state.focus(w, cx);
                state.select_all(w, cx);
            });
        } else {
            self.dialog_focus.focus(w, cx);
        }
        self.panel = Panel::SavedEdit(Box::new(edit));
        cx.notify();
    }

    pub(in crate::ui) fn commit_saved(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Panel::SavedEdit(edit) = &mut self.panel else {
            return;
        };
        if edit.operation == Operation::Update && edit.next.is_none() {
            return;
        }
        let label = self.input.read(cx).value().to_string();
        let mut app = self.shared.borrow_mut();
        if let Err(error) = edit.commit(&mut app.profile, &label) {
            edit.error = Some(error);
            cx.notify();
            return;
        }
        app.save();
        self.message = app.flush_error.clone().unwrap_or_default();
        drop(app);
        self.cancel_overlay(w, cx);
        cx.refresh_windows();
    }

    fn open_saved(&mut self, item: &Saved, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if !item.matches(&self.shared.borrow().profile, index) {
            cx.notify();
            return;
        }
        match item {
            Saved::Search(_) => self.apply_saved_search(index, w, cx),
            Saved::Layout(layout) => {
                self.dismiss(w, cx);
                let hidden = self.browser.show_hidden;
                self.browser = restore(&layout.window);
                self.browser.set_hidden(hidden);
                self.watch_directory(cx);
                self.scroll = Default::default();
                self.split_ratio = layout.window.split_ratio.clamp(0.25, 0.75);
                self.restore_offsets = [None; 2];
                self.save();
                cx.notify();
            }
        }
    }

    fn saved_row(&self, row_index: usize, cx: &Context<Self>) -> Option<Div> {
        let p = colors(cx);
        let app = self.shared.borrow();
        let layouts = &app.profile.layouts;
        let (index, item, glyph) = if let Some(layout) = layouts.get(row_index) {
            (row_index, Saved::Layout(layout.clone()), "panels-top-left")
        } else {
            let index = row_index - layouts.len();
            (
                index,
                Saved::Search(app.profile.saved_searches.get(index)?.clone()),
                "search",
            )
        };
        let update = matches!(item, Saved::Layout(_)) || self.can_run(&Action::SaveSearch);
        let item = Rc::new(item);
        let edit = |operation| {
            let item = item.clone();
            cx.listener(move |this, _: &ClickEvent, w, cx| {
                this.edit_saved(operation, item.clone(), index, w, cx)
            })
        };
        let description = item.description();
        let selected = item.clone();
        let label = button(("use-saved", row_index), glyph, "", p)
            .h(px(52.))
            .flex_1()
            .flex_shrink(1.)
            .min_w_0()
            .aria_label(format!("打开 {}", item.label()))
            .child(
                col()
                    .flex_1()
                    .gap_1()
                    .child(div().truncate().child(item.label().to_string()))
                    .child(
                        div()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_xs()
                            .text_color(p.muted)
                            .child(description.clone()),
                    ),
            )
            .tooltip(move |w, cx| {
                gpui::component::tooltip::Tooltip::new(description.clone()).build(w, cx)
            })
            .on_click(cx.listener(move |this, _, w, cx| this.open_saved(&selected, index, w, cx)))
            .test_support();
        Some(
            row()
                .w_full()
                .h(px(58.))
                .pr_2()
                .gap_1()
                .child(label)
                .child(
                    button(("rename-saved", row_index), "", "改名", p)
                        .on_click(edit(Operation::Rename))
                        .test_support(),
                )
                .child(
                    button(("update-saved", row_index), "", "更新", p)
                        .when(update, |el| el.on_click(edit(Operation::Update)))
                        .when(!update, |el| {
                            inactive(el).tooltip(|w, cx| {
                                gpui::component::tooltip::Tooltip::new("请先在当前栏搜索")
                                    .build(w, cx)
                            })
                        })
                        .test_support(),
                )
                .child(
                    button(("remove-saved", row_index), "", "移除", p)
                        .text_color(p.danger)
                        .on_click(edit(Operation::Remove))
                        .test_support(),
                ),
        )
    }

    pub(super) fn layout_panel(
        &self,
        scroll: &UniformListScrollHandle,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let app = self.shared.borrow();
        let layouts = app.profile.layouts.len();
        let searches = app.profile.saved_searches.len();
        let count = layouts + searches;
        let height = (window.viewport_size().height - px(260.))
            .clamp(px(110.), px(430.))
            .min(px(count as f32 * 58.));
        col()
            .gap_2()
            .p_3()
            .child(
                row()
                    .gap_2()
                    .child(
                        button("save-layout", "plus", "保存当前布局", p)
                            .bg(p.selected)
                            .text_color(p.accent)
                            .on_click(cx.listener(|this, _, w, cx| {
                                let name = name(&this.browser.tab(this.browser.active_pane).path);
                                let layout = Layout {
                                    name,
                                    window: this.snapshot(),
                                };
                                this.edit_saved(
                                    Operation::Create,
                                    Rc::new(Saved::Layout(layout)),
                                    0,
                                    w,
                                    cx,
                                );
                            }))
                            .test_support(),
                    )
                    .when(self.can_run(&Action::SaveSearch), |el| {
                        el.child(
                            button("save-current-search", "bookmark", "保存当前搜索", p)
                                .on_click(cx.listener(|this, _, _, cx| this.save_search(cx))),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(format!("{layouts} 个布局 · {searches} 条搜索")),
                    ),
            )
            .when(count > 0, |el| {
                el.child(virtual_rows(
                    "saved-items",
                    count,
                    scroll,
                    height,
                    Self::saved_row,
                    cx,
                ))
            })
            .when(count == 0, |el| {
                el.child(
                    col()
                        .h(px(116.))
                        .gap_2()
                        .items_center()
                        .justify_center()
                        .child(icon("panels-top-left", 24., p.muted))
                        .child("在这里保存常用的双栏目录、标签页和搜索条件"),
                )
            })
            .child(
                div().text_xs().text_color(p.muted).child(
                    "打开布局会切换当前窗口的标签页。要更新已保存的搜索，请先在当前栏搜索。",
                ),
            )
            .when(!self.message.is_empty(), |el| {
                el.child(div().text_color(p.accent).child(self.message.clone()))
            })
    }

    pub(super) fn saved_edit_panel(&self, edit: &SavedEdit, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let removing = edit.operation == Operation::Remove;
        let confirm = match edit.operation {
            Operation::Update => "确认更新",
            Operation::Remove => "确认移除",
            _ => "保存",
        };
        let enabled = edit.operation != Operation::Update || edit.next.is_some();
        col()
            .p_3()
            .gap_2()
            .when(!edit.accepts_name(), |el| {
                el.child(edit.original.label().to_owned())
            })
            .when(edit.accepts_name(), |el| {
                el.child(Input::new(&self.input).cleanable(true).aria_label("名称"))
            })
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child(edit.original.description()),
            )
            .when_some(edit.next.as_ref(), |el, next| {
                el.child(div().mt_2().child("更新为"))
                    .child(div().text_color(p.accent).child(next.description()))
            })
            .when(removing, |el| {
                el.child("仅移除此条记录，所有文件和当前标签页会保留。")
            })
            .when_some(edit.error.clone(), |el, error| {
                el.child(div().text_color(p.danger).child(error))
            })
            .child(
                row()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("cancel-saved", "", "返回", p)
                            .on_click(cx.listener(|this, _, w, cx| this.cancel_overlay(w, cx))),
                    )
                    .child(
                        button("commit-saved", "", confirm, p)
                            .bg(p.selected)
                            .text_color(if removing { p.danger } else { p.accent })
                            .when(enabled, |el| {
                                el.on_click(cx.listener(|this, _, w, cx| this.commit_saved(w, cx)))
                            })
                            .when(!enabled, inactive)
                            .test_support(),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_edits_preserve_migrated_fields_and_refuse_stale_indexes() {
        let mut profile = Profile::default();
        let dir = tempfile::tempdir().unwrap();
        let original = serde_json::json!({"name":"旧条件","path":dir.path(),"id":"before","query":"foo","pinned":true,"custom":[1,2]});
        profile.saved_searches.push(original.clone());
        let mut edit = SavedEdit {
            original: Rc::new(Saved::Search(original)),
            operation: Operation::Rename,
            index: 0,
            next: None,
            error: None,
            scroll: Default::default(),
        };
        assert!(edit.commit(&mut profile, " ").is_err());
        edit.commit(&mut profile, "  合同  ").unwrap();
        assert_eq!(profile.saved_searches[0]["name"], "合同");
        assert_eq!(profile.saved_searches[0]["custom"][1], 2);
        edit.operation = Operation::Remove;
        assert!(edit.commit(&mut profile, "").is_err());
        assert_eq!(profile.saved_searches.len(), 1);
        edit.original = Rc::new(Saved::Search(profile.saved_searches[0].clone()));
        edit.commit(&mut profile, "").unwrap();
        assert!(profile.saved_searches.is_empty());
        edit.original = Rc::new(Saved::Layout(Layout::default()));
        edit.operation = Operation::Create;
        edit.commit(&mut profile, "工作").unwrap();
        assert!(edit.commit(&mut profile, "工作").is_err());
        assert_eq!(profile.layouts.len(), 1);
    }
}
