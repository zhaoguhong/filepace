use super::*;
use crate::browser::{CATEGORIES, Search, SearchFields};
use crate::ui::panels::button;
use gpui::Div;
use serde_json::Value;

pub(super) struct SearchForm {
    category: usize,
    date: Entity<InputState>,
    until: Entity<InputState>,
    size: Entity<InputState>,
    exhaustive: bool,
    error: Option<String>,
}

pub(super) fn saved_search(value: &Value) -> Result<(PathBuf, Search), String> {
    let path = value
        .get("path")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or("已保存的搜索缺少有效的文件夹路径")?;
    let fields: SearchFields =
        serde_json::from_value(value.clone()).map_err(|_| "无法读取保存的搜索条件")?;
    let search = Search::new(fields)?;
    if search.is_empty() {
        return Err("此搜索没有有效的条件".into());
    }
    Ok((path, search))
}

impl Files {
    pub(super) fn prepare_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fields = self
            .browser
            .tab(self.browser.active_pane)
            .search
            .fields()
            .clone();
        self.set_search_fields(&fields, window, cx);
    }

    /// Opening a suggested query is an edit only. The normal Search action
    /// submits it after the user has checked the scope and filters.
    pub(super) fn review_search(
        &mut self,
        search: &Search,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_inline_filter();
        self.dismiss(window, cx);
        let fields = search.fields();
        self.set_search_fields(fields, window, cx);
        self.panel = Panel::Editor(Edit::Search);
        self.input.update(cx, |state, cx| {
            state.set_value(fields.query.clone(), window, cx);
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        cx.notify();
    }

    fn set_search_fields(
        &mut self,
        fields: &SearchFields,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut day = |value: &str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("YYYY-MM-DD")
                    .default_value(value.to_owned())
            })
        };
        let date = day(&fields.date);
        let until = day(&fields.until);
        let size = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("1.5 或 >1.5")
                .default_value(fields.size.clone())
        });
        for field in [&date, &until, &size] {
            cx.subscribe_in(field, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && matches!(this.panel, Panel::Editor(Edit::Search))
                {
                    let query = this.input.read(cx).value().to_string();
                    this.submit_search(query, window, cx);
                }
            })
            .detach();
        }
        self.search_form = Some(SearchForm {
            date,
            until,
            size,
            category: CATEGORIES
                .iter()
                .position(|(key, _)| *key == fields.category)
                .unwrap_or(0),
            exhaustive: fields.exhaustive,
            error: None,
        });
    }

    pub(super) fn search_panel(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let Some(form) = self.search_form.as_ref() else {
            return col();
        };
        let mut categories = row().flex_wrap().gap_1();
        for (i, (_, title)) in CATEGORIES.iter().enumerate() {
            categories = categories.child(
                button(("search-kind", i), "", title, p)
                    .when(form.category == i, |el| {
                        el.bg(p.selected).text_color(p.accent)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(form) = &mut this.search_form {
                            form.category = i;
                            form.error = None;
                            cx.notify();
                        }
                    })),
            );
        }
        let label = |title: &'static str| div().text_xs().text_color(p.muted).child(title);
        col()
            .p_3()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .truncate()
                    .text_ellipsis_middle()
                    .child(format!(
                        "范围 · {}",
                        self.browser.tab(self.browser.active_pane).path.display()
                    )),
            )
            .child(label("文件名包含"))
            .child(Input::new(&self.input).cleanable(true))
            .child(categories)
            .child(
                row()
                    .gap_3()
                    .child(
                        col()
                            .flex_1()
                            .gap_1()
                            .child(label("修改日期起"))
                            .child(Input::new(&form.date).cleanable(true)),
                    )
                    .child(
                        col()
                            .flex_1()
                            .gap_1()
                            .child(label("修改日期止（含）"))
                            .child(Input::new(&form.until).cleanable(true)),
                    )
                    .child(
                        col()
                            .flex_1()
                            .gap_1()
                            .child(label("最小大小（MiB）"))
                            .child(Input::new(&form.size).cleanable(true)),
                    ),
            )
            .child(label(if form.exhaustive || self.browser.show_hidden {
                "逐层读取本卷目录，不跟随链接。大目录耗时较长，最多显示 1 万项。"
            } else {
                "优先用系统索引。找不到新文件时可选完整扫描，最多显示 1 万项。"
            }))
            .when_some(form.error.clone(), |el, error| {
                el.child(div().text_xs().text_color(p.danger).child(error))
            })
            .child(
                row()
                    .gap_2()
                    .justify_between()
                    .child(
                        button(
                            "scan-all",
                            if form.exhaustive {
                                "square-check"
                            } else {
                                "square"
                            },
                            "完整扫描",
                            p,
                        )
                        .when(form.exhaustive, |el| el.bg(p.selected).text_color(p.accent))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(form) = &mut this.search_form {
                                form.exhaustive = !form.exhaustive;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(
                                button("ai-search", "sparkles", "AI 智能搜索", p)
                                    .text_color(p.accent)
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        let query = this.input.read(cx).value();
                                        this.act(Action::Ask(chat::Idea::Search), w, cx);
                                        if !query.trim().is_empty() && !this.chat.busy() {
                                            this.chat.draft(
                                                &format!(
                                                    "在当前文件夹和子文件夹搜索 {}",
                                                    query.trim()
                                                ),
                                                w,
                                                cx,
                                            );
                                        }
                                    })),
                            )
                            .child(
                                button("cancel", "", "取消", p)
                                    .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
                            )
                            .child(
                                button("confirm", "search", "搜索", p)
                                    .bg(p.selected)
                                    .text_color(p.accent)
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        let query = this.input.read(cx).value().to_string();
                                        this.submit_search(query, w, cx);
                                    })),
                            ),
                    ),
            )
    }

    pub(super) fn submit_search(
        &mut self,
        query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = &mut self.search_form else {
            return;
        };
        let result = Search::new(SearchFields {
            query,
            category: CATEGORIES[form.category].0.to_owned(),
            date: form.date.read(cx).value().to_string(),
            until: form.until.read(cx).value().to_string(),
            size: form.size.read(cx).value().to_string(),
            exhaustive: form.exhaustive,
        });
        let search = match result {
            Ok(search) => search,
            Err(error) => {
                form.error = Some(error);
                cx.notify();
                return;
            }
        };
        let side = self.browser.active_pane;
        self.dismiss(window, cx);
        self.browser.search_with(side, search);
        self.restore_offsets[side] = Some(0.);
    }

    pub(super) fn save_search(&mut self, cx: &mut Context<Self>) {
        let tab = self.browser.tab(self.browser.active_pane);
        if tab.search.is_empty() || tab.search.tag_filter().is_some() {
            return;
        }
        let Some(path) = tab.path.to_str() else {
            self.message = "文件夹路径无法保存".into();
            return;
        };
        let mut app = self.shared.borrow_mut();
        if app.profile.saved_searches.iter().any(|value| {
            saved_search(value).is_ok_and(|(path, search)| path == tab.path && search == tab.search)
        }) {
            self.message = "此搜索已保存".into();
            return;
        }
        let mut value = serde_json::json!(tab.search.fields());
        value["path"] = path.into();
        value["name"] = tab.search.to_string().into();
        value["id"] = format!("native-{}", chrono::Utc::now().timestamp_micros()).into();
        value["pinned"] = false.into();
        app.profile.saved_searches.push(value);
        app.save();
        self.message = app
            .flush_error
            .clone()
            .unwrap_or_else(|| "搜索已保存到工作布局".into());
        drop(app);
        cx.refresh_windows();
    }

    pub(super) fn apply_saved_search(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(saved) = self
            .shared
            .borrow()
            .profile
            .saved_searches
            .get(index)
            .map(saved_search)
        else {
            return;
        };
        self.dismiss(window, cx);
        let (path, search) = match saved {
            Ok(saved) => saved,
            Err(error) => {
                self.message = error;
                return;
            }
        };
        let side = self.browser.active_pane;
        self.message.clear();
        self.navigate(side, |browser| {
            if browser.tab(side).path != path {
                browser.go(side, path);
            }
            browser.search_with(side, search);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_query_only_and_migrated_searches_without_broadening_invalid_ones() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = json!({"path":dir.path(),"query":"旧版"});
        let (_, text) = saved_search(&legacy).unwrap();
        assert_eq!(text.fields().query, "旧版");
        let filter = json!({"path":dir.path(),"name":"最近照片","query":"","category":"images","date":"2020-01-01","size":"1.25","id":"photo","pinned":true});
        let (path, search) = saved_search(&filter).unwrap();
        assert_eq!(path, dir.path());
        assert_eq!(search.fields().size, "1.25");
        assert_eq!(search.fields().category, "images");
        assert_eq!(search.fields().date, "2020-01-01");
        assert!(search.fields().until.is_empty());
        let range =
            json!({"path": dir.path(), "date":"2024-02-01","until":"2024-02-29","size":">100"});
        let (_, month) = saved_search(&range).unwrap();
        assert_eq!(month.to_string(), "2024-02-01 至 2024-02-29 · > 100 MiB");
        let mut saved = serde_json::json!(month.fields());
        saved["path"] = json!(dir.path());
        assert_eq!(saved_search(&saved).unwrap().1, month);
        assert!(
            saved_search(&json!({"path": dir.path(), "date":"2024-03-01","until":"2024-02-29"}))
                .is_err()
        );
        assert!(saved_search(&json!({"path": dir.path(), "until":"2024-02-29"})).is_ok());
        assert!(saved_search(&json!({"path":"../","query":"file"})).is_err());
        assert!(saved_search(&json!({"path":dir.path(),"query":"file","date":"bad"})).is_err());
    }
}
