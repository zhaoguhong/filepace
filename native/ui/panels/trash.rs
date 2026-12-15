use super::rows::{Rows, virtual_rows};
use super::*;
use filepace_engine::TrashReport;
use gpui::TestSupportExt;

pub(in crate::ui) struct TrashView {
    report: TrashReport,
    rows: Rows,
    can_select: usize,
    unknown: usize,
    error: Option<String>,
}

impl TrashView {
    pub(in crate::ui) fn index(report: TrashReport) -> (TrashReport, Vec<String>) {
        let keys = report
            .items
            .iter()
            .map(|item| {
                format!(
                    "{}\n{}",
                    item.name,
                    item.original_path.as_deref().unwrap_or("")
                )
                .to_lowercase()
            })
            .collect();
        (report, keys)
    }

    pub(in crate::ui) fn panel((report, keys): (TrashReport, Vec<String>)) -> Panel {
        let can_select = report.items.iter().filter(|item| item.can_restore).count();
        Panel::Trash(Box::new(Self {
            report,
            rows: Rows::new(keys),
            can_select,
            unknown: 0,
            error: None,
        }))
    }

    pub(in crate::ui) fn filter(&mut self, text: &str) {
        self.rows.filter(text, |_| true);
        self.can_select = self
            .rows
            .visible
            .iter()
            .filter(|&&i| self.report.items[i].can_restore)
            .count();
        self.update_counts();
    }

    fn update_counts(&mut self) {
        self.error = None;
        self.unknown = self
            .rows
            .selected
            .iter()
            .filter(|&&i| self.report.items[i].original_path.is_none())
            .count();
    }

    fn toggle_all(&mut self) {
        if self.rows.selected.len() == self.can_select {
            self.rows.selected.clear();
        } else {
            self.rows.selected = self
                .rows
                .visible
                .iter()
                .copied()
                .filter(|&i| self.report.items[i].can_restore)
                .collect();
        }
        self.update_counts();
    }

    fn ids(&self, here: bool) -> Result<Vec<String>, String> {
        if self.rows.selected.is_empty() {
            return Err("请先勾选要恢复的项目".into());
        }
        self.rows
            .selected
            .iter()
            .map(|&i| {
                let item = &self.report.items[i];
                if !item.can_restore || (!here && item.original_path.is_none()) {
                    return Err("无法恢复到原位置，请选择恢复到当前目录".into());
                }
                Ok(item.id.clone())
            })
            .collect()
    }
}

impl Files {
    fn restore_checked(&mut self, here: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Panel::Trash(view) = &mut self.panel else {
            return;
        };
        let tab = self.browser.tab(self.browser.active_pane);
        let result = if here && tab.unavailable {
            Err("当前目录无法访问".to_owned())
        } else {
            view.ids(here).and_then(|ids| {
                self.engine
                    .restore_trash(ids, here.then(|| tab.path.clone()))
            })
        };
        match result {
            Err(e) => view.error = Some(e),
            Ok(id) => {
                self.submitted(Ok(id));
                self.dismiss(window, cx);
                self.panel = Panel::Tasks;
            }
        }
        cx.notify();
    }

    pub(super) fn trash_panel(&self, view: &TrashView, window: &Window, cx: &Context<Self>) -> Div {
        let report = &view.report;
        let p = colors(cx);
        let mut body = col().gap_2().p_3();
        let retry = || {
            button("reload-trash", "refresh-cw", "重新读取", p)
                .on_click(cx.listener(|this, _, window, cx| this.act(Action::Bin, window, cx)))
                .test_support()
        };
        let restricted = cfg!(target_os = "macos") && report.access_denied;
        #[cfg(target_os = "macos")]
        if restricted {
            let settings = button("trash-privacy", "external-link", "打开系统设置", p)
                .bg(p.selected)
                .text_color(p.accent)
                .on_click(cx.listener(|this, _, _, cx| this.open_trash_settings(cx)))
                .test_support();
            let help = "要读取和恢复受限项目，请在「隐私与安全性 → 完全磁盘访问权限」中启用 Filepace。如果列表里没有 Filepace，点「+」添加。";
            let note =
                "此权限也允许访问其他应用的数据。授权后请重新读取，或按系统提示重启 Filepace。";
            body = body.child(
                col()
                    .gap_2()
                    .bg(p.sidebar)
                    .rounded_lg()
                    .p_3()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("废纸篓访问受限"),
                    )
                    .child(div().text_sm().line_height(px(21.)).child(help))
                    .child(
                        div()
                            .text_sm()
                            .line_height(px(21.))
                            .text_color(p.muted)
                            .child(note),
                    )
                    .child(row().gap_2().child(settings).child(retry())),
            );
        }
        if !restricted && report.items.is_empty() {
            body = body.child(row().justify_end().child(retry()));
        }
        for warning in &report.warnings {
            body = body.child(div().text_color(p.danger).child(warning.clone()));
        }
        if report.items.is_empty() && !restricted && report.warnings.is_empty() {
            body = body.child(format!("没有可显示的{TRASH_NAME}项目"));
        }
        if report.items.is_empty() {
            return body;
        }
        let count = view.rows.visible.len();
        let selected = view.rows.selected.len();
        let all = selected > 0 && selected == view.can_select;
        let tab = self.browser.tab(self.browser.active_pane);
        let restore = |here: bool| {
            let enabled = selected > 0
                && if here {
                    !tab.unavailable
                } else {
                    view.unknown == 0
                };
            button(
                if here { "trash-here" } else { "trash-back" },
                "",
                if here {
                    "恢复到当前目录"
                } else {
                    "恢复到原位置"
                },
                p,
            )
            .when(!enabled, inactive)
            .when(enabled, |el| {
                el.bg(if here { p.sidebar } else { p.selected })
                    .text_color(p.accent)
                    .on_click(cx.listener(move |this, _, w, cx| this.restore_checked(here, w, cx)))
            })
        };
        let height = (window.viewport_size().height - px(if restricted { 490. } else { 330. }))
            .clamp(px(116.), px(414.));
        body = body
            .child(
                row()
                    .gap_2()
                    .child(div().text_color(p.muted).child("文件名或原路径"))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.input)
                                .aria_label(format!("搜索{TRASH_NAME}"))
                                .cleanable(true),
                        ),
                    )
                    .when(!restricted, |el| el.child(retry())),
            )
            .child(
                row()
                    .gap_2()
                    .child(
                        button(
                            "select-trash",
                            if all { "square-check" } else { "square" },
                            if all {
                                "取消全选"
                            } else {
                                "全选可恢复项"
                            },
                            p,
                        )
                        .when(view.can_select == 0, inactive)
                        .when(view.can_select > 0, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                if let Panel::Trash(view) = &mut this.panel {
                                    view.toggle_all();
                                    cx.notify();
                                }
                            }))
                        })
                        .test_support(),
                    )
                    .child(div().flex_1())
                    .child(div().text_xs().text_color(p.muted).child(format!(
                        "显示 {count} / {} 项  ·  已选 {selected} 项",
                        report.items.len()
                    ))),
            )
            .child(virtual_rows(
                "trash-items",
                count,
                &view.rows.scroll,
                height,
                |this, i, cx| {
                    let Panel::Trash(view) = &this.panel else {
                        return None;
                    };
                    let index = *view.rows.visible.get(i)?;
                    let item = view.report.items.get(index)?;
                    let p = colors(cx);
                    let checked = view.rows.selected.contains(&index);
                    let original = item
                        .original_path
                        .clone()
                        .unwrap_or_else(|| "无原位置记录".into());
                    let full = original.clone();
                    let time = item
                        .deleted_at
                        .and_then(|stamp| chrono::DateTime::from_timestamp(stamp, 0))
                        .map(|date| {
                            date.with_timezone(&chrono::Local)
                                .format("%Y-%m-%d %H:%M")
                                .to_string()
                        })
                        .unwrap_or_default();
                    let (symbol, tint) = file_icon(Path::new(&item.name), item.is_dir, p);
                    let label = if !item.can_restore {
                        "仅可查看".into()
                    } else if item.is_dir {
                        "文件夹".into()
                    } else {
                        item.size.map(display_size).unwrap_or_default()
                    };
                    let el = row()
                        .id(("trash-row", index))
                        .h(px(52.))
                        .px_2()
                        .w_full()
                        .gap_2()
                        .rounded_md()
                        .aria_label(item.name.clone())
                        .aria_selected(checked)
                        .tooltip(move |w, cx| {
                            gpui::component::tooltip::Tooltip::new(full.clone()).build(w, cx)
                        })
                        .when(checked, |el| el.bg(p.selected))
                        .when(item.can_restore, |el| {
                            el.cursor_pointer()
                                .hover(move |s| s.bg(p.hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Panel::Trash(view) = &mut this.panel
                                        && view.rows.visible.get(i) == Some(&index)
                                        && view.report.items[index].can_restore
                                    {
                                        view.rows.toggle(index);
                                        view.update_counts();
                                        cx.notify();
                                    }
                                }))
                        })
                        .child(if item.can_restore {
                            icon(
                                if checked { "square-check" } else { "square" },
                                16.,
                                if checked { p.accent } else { p.muted },
                            )
                            .into_any_element()
                        } else {
                            div().w(px(16.)).into_any_element()
                        })
                        .child(icon(symbol, 18., tint))
                        .child(
                            col()
                                .flex_1()
                                .gap_1()
                                .child(
                                    div()
                                        .truncate()
                                        .text_ellipsis_middle()
                                        .child(item.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.muted)
                                        .truncate()
                                        .text_ellipsis_middle()
                                        .child(original),
                                ),
                        )
                        .child(
                            col()
                                .gap_1()
                                .text_xs()
                                .text_color(p.muted)
                                .items_end()
                                .child(label)
                                .child(time),
                        );
                    Some(div().child(el.test_support()))
                },
                cx,
            ))
            .child(
                div()
                    .border_t_1()
                    .border_color(p.line)
                    .pt_2()
                    .text_xs()
                    .text_color(p.muted)
                    .truncate()
                    .text_ellipsis_middle()
                    .child(format!("当前目录  ·  {}", tab.path.display())),
            )
            .when_some(view.error.clone(), |el, error| {
                el.child(div().text_xs().text_color(p.danger).child(error))
            })
            .child(
                row()
                    .gap_2()
                    .child(div().flex_1().text_xs().text_color(p.muted).child(
                        if view.unknown > 0 {
                            format!("{} 项无原位置，请恢复到当前目录", view.unknown)
                        } else {
                            "仅恢复勾选的可见项目".into()
                        },
                    ))
                    .child(restore(true))
                    .child(restore(false)),
            );
        body
    }

    #[cfg(target_os = "macos")]
    fn open_trash_settings(&self, cx: &mut Context<Self>) {
        let request = cx.background_executor().spawn(async {
            open_settings(|url| {
                let mut open = std::process::Command::new("/usr/bin/open");
                open.args(["-b", "com.apple.systempreferences", url]);
                filepace_engine::system_process::run(open, || false, Some(Duration::from_secs(5)))
                    .is_ok_and(|output| output.status.success())
            })
        });
        cx.spawn(async move |this, cx| {
            if request.await {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if let Panel::Trash(view) = &mut this.panel
                    && view.report.access_denied
                {
                    let report = &mut view.report;
                    let message = "未能打开系统设置，请从苹果菜单手动打开。";
                    if !report.warnings.iter().any(|warning| warning == message) {
                        report.warnings.push(message.into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

#[cfg(target_os = "macos")]
fn open_settings(mut open: impl FnMut(&str) -> bool) -> bool {
    // Only direct the user to the pane. Permission is granted by macOS.
    open("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles")
        || open("x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension")
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn trash_opens_privacy_settings_only_if_the_detail_link_fails() {
    let mut attempts = Vec::new();
    assert!(open_settings(|url| {
        attempts.push(url.to_string());
        true
    }));
    assert_eq!(attempts.len(), 1);
    assert!(attempts[0].ends_with("?Privacy_AllFiles"));
    attempts.clear();
    assert!(open_settings(|url| {
        attempts.push(url.to_string());
        url.ends_with("PrivacySecurity.extension")
    }));
    assert_eq!(attempts.len(), 2);
    assert!(!open_settings(|_| false));
}

#[cfg(any(test, feature = "ui-smoke"))]
impl TrashView {
    pub(in crate::ui) fn fixture() -> Panel {
        let items = (0..10_000)
            .map(|i| filepace_engine::TrashItem {
                id: format!("item-{i}"),
                name: format!("海报设计-第{i}版.png"),
                original_path: (i != 9999).then(|| {
                    format!(
                        "/Users/Example/{}/海报设计-第{i}版.png",
                        if i == 9997 { "交付资料" } else { "文稿" }
                    )
                }),
                deleted_at: Some(1_780_650_000 - i * 60),
                size: Some(2000 + i as u64),
                is_dir: false,
                can_restore: i != 9998,
            })
            .collect();
        Self::panel(Self::index(TrashReport {
            items,
            warnings: vec![],
            access_denied: false,
        }))
    }

    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn counts(&self) -> (usize, usize) {
        (self.rows.visible.len(), self.rows.selected.len())
    }
}

#[test]
fn large_trash_search_disables_unsafe_restores_and_keeps_only_checked_matches() {
    let Panel::Trash(mut view) = TrashView::fixture() else {
        panic!()
    };
    view.filter("第999");
    assert_eq!(view.rows.visible.len(), 11);
    view.toggle_all();
    assert_eq!(view.ids(true).unwrap().len(), 10);
    assert!(view.ids(false).is_err());
    assert!(!view.rows.selected.contains(&9998));
    view.filter("交付资料");
    assert_eq!(view.ids(false).unwrap(), ["item-9997"]);
    view.filter("第100版.PNG");
    assert!(view.rows.selected.is_empty());
    view.toggle_all();
    assert_eq!(view.ids(true).unwrap(), ["item-100"]);
    view.filter("");
    assert_eq!(view.rows.visible.len(), 10_000);
    assert_eq!(view.ids(false).unwrap(), ["item-100"]);
}
