use super::*;
use crate::ui::panels::button;
use crate::usage::Report;
use gpui::{Div, FontWeight, TestSupportExt, relative};
mod layout;
mod map;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Section {
    Children,
    Largest,
    Categories,
    Treemap,
    Diagnosis,
}

fn share(bytes: u64, total: u64) -> String {
    let value = bytes as f64 * 100. / total.max(1) as f64;
    if bytes > 0 && value < 0.1 {
        "<0.1%".into()
    } else {
        format!("{value:.1}%")
    }
}

fn delta(now: u64, then: u64, format: impl Fn(u64) -> String) -> String {
    match now.cmp(&then) {
        std::cmp::Ordering::Less => format!("减少 {}", format(then - now)),
        std::cmp::Ordering::Greater => format!("增加 {}", format(now - then)),
        _ => "无变化".into(),
    }
}

impl Files {
    pub(super) fn analyze_folder(
        &mut self,
        path: PathBuf,
        section: Section,
        cx: &mut Context<Self>,
    ) {
        self.prepare_cancellable(
            "正在统计目录…",
            cx,
            move |cancel| crate::usage::scan(&path, cancel),
            move |usage| Panel::Analysis(Box::new(usage), section),
        );
    }

    pub(super) fn locate_result(&mut self, path: &Path, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(w, cx);
        let side = self.browser.active_pane;
        self.navigate(side, |b| b.reveal_result(side, path));
    }

    /// A failed drill-down keeps the last complete result and its navigation.
    fn scan_folder(&mut self, target: Option<PathBuf>, cx: &mut Context<Self>) {
        let Panel::Analysis(mut current, section) = std::mem::take(&mut self.panel) else {
            return;
        };
        let down = target.is_some();
        let path = target.unwrap_or_else(|| current.root.clone());
        self.prepare_cancellable(
            "正在统计目录…",
            cx,
            move |cancel| Ok(crate::usage::scan(&path, cancel)),
            move |result| {
                current.update_scan(result, down);
                Panel::Analysis(current, section)
            },
        );
    }

    pub(super) fn analysis(&self, report: &Report, section: Section, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let app = self.shared.borrow();
        let root = &report.root;
        let mut top = col().p_3().rounded_lg().gap_2().bg(p.sidebar);
        top = top.child(
            row()
                .gap_2()
                .when(report.previous.is_some(), |el| {
                    el.child(
                        button("usage-up", "chevron-left", "返回", p)
                            .bg(p.surface)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Panel::Analysis(current, _) = &mut this.panel {
                                    current.back();
                                    cx.notify();
                                }
                            })),
                    )
                })
                .child(div().flex_1().truncate().child(root.display().to_string()))
                .child(self.dialog_control(
                    "open-analysis",
                    "folder-open",
                    "打开目录",
                    Action::Go(root.clone()),
                    cx,
                ))
                .child(
                    button("scan", "refresh-cw", "重新扫描", p)
                        .on_click(cx.listener(|this, _, _, cx| this.scan_folder(None, cx))),
                ),
        );
        top = top.child(
            row()
                .gap_3()
                .items_center()
                .child(
                    div()
                        .text_size(px(23.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(display_size(report.bytes)),
                )
                .child(format!(
                    "{} 个文件   ·   跳过 {} 项",
                    report.files, report.skipped
                ))
                .child(div().flex_1())
                .child(
                    button("ask-analysis", "sparkles", "交给文件助手", p)
                        .bg(p.selected)
                        .text_color(p.accent)
                        .on_click(cx.listener(|this, _, w, cx| this.chat_analysis(w, cx)))
                        .test_support(),
                ),
        );
        if let Some((capacity, free)) = report.disk {
            top = top.child(
                row()
                    .gap_2()
                    .text_color(p.muted)
                    .text_xs()
                    .child(icon("hard-drive", 14., p.muted))
                    .child(format!(
                        "所在磁盘可用 {}，总容量 {}",
                        display_size(free),
                        display_size(capacity)
                    )),
            );
        }
        let previous = app
            .profile
            .storage_baselines
            .iter()
            .find(|v| v["path"].as_str().map(Path::new) == Some(root));
        let mut baseline = row().gap_2();
        if let Some(counts) = previous.map(|v| &v["counts"])
            && let (Some(bytes), Some(files)) = (counts["bytes"].as_u64(), counts["files"].as_u64())
        {
            baseline = baseline.child(format!(
                "与基线相比，大小{}，文件数{}",
                delta(report.bytes, bytes, display_size),
                delta(report.files, files, |count| format!("{count} 个"))
            ));
        } else {
            baseline = baseline.child(
                div()
                    .text_color(p.muted)
                    .child("保存本次统计，供下次扫描时对照"),
            );
        }
        baseline=baseline.child(div().flex_1()).child(button("baseline","bookmark",if previous.is_some(){"更新基线"}else{"保存基线"},p)
            .bg(p.surface).on_click(cx.listener(|this,_,_,cx|{
                if let Panel::Analysis(report,_)=&this.panel {
                    let Some(path)=report.root.to_str() else {this.message="此路径无法写入配置文件".into();return;};
                    let mut app=this.shared.borrow_mut();
                    let saved=&mut app.profile.storage_baselines;
                    saved.retain(|v|v["path"].as_str()!=Some(path));
                    saved.push(serde_json::json!({"path":path,"scannedAt":chrono::Local::now().timestamp_millis(),
                        "counts":{"bytes":report.bytes,"files":report.files,"skipped":report.skipped}}));
                    app.save();
                    cx.refresh_windows();
                }
            })));
        let mut body = col().p_3().gap_2().child(top.child(baseline));
        if let Some(message) = &report.warning {
            body = body.child(div().text_xs().text_color(p.danger).child(message.clone()));
        }
        let mut switches = row().gap_2();
        for (mode, label) in [
            (Section::Treemap, "矩形树图"),
            (Section::Children, "当前目录"),
            (Section::Largest, "最大文件"),
            (Section::Categories, "按类型"),
            (Section::Diagnosis, "智能诊断"),
        ] {
            switches = switches.child(
                button(label, "", label, p)
                    .when(mode == section, |el| el.bg(p.selected).text_color(p.accent))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Panel::Analysis(_, section) = &mut this.panel {
                            *section = mode;
                            cx.notify();
                        }
                    })),
            );
        }
        body = body.child(switches);
        if section == Section::Treemap {
            return body.child(map::treemap(report, cx));
        }
        if section == Section::Diagnosis {
            return body.child(diagnosis(report, cx));
        }
        let metric = |label: String, bytes: u64, (glyph, color): (&'static str, gpui::Hsla)| {
            let fraction = if report.bytes == 0 {
                0.
            } else {
                bytes as f32 / report.bytes as f32
            };
            row()
                .w_full()
                .gap_2()
                .px_2()
                .h(px(29.))
                .child(icon(glyph, 16., color))
                .child(div().flex_1().truncate().child(label))
                .child(
                    div()
                        .rounded_full()
                        .h(px(7.))
                        .w(px(138.))
                        .bg(p.sidebar)
                        .child(
                            div()
                                .w(relative(fraction.min(1.)))
                                .rounded_full()
                                .h_full()
                                .bg(p.folder),
                        ),
                )
                .child(
                    div()
                        .w(px(56.))
                        .text_right()
                        .text_xs()
                        .text_color(p.muted)
                        .child(format!("{:.1}%", fraction * 100.)),
                )
                .child(div().w(px(84.)).text_right().child(display_size(bytes)))
        };
        if section == Section::Categories {
            for (category, bytes) in &report.categories {
                body = body.child(metric(category.clone(), *bytes, ("files", p.folder)));
            }
        } else {
            let items = if section == Section::Largest {
                &report.largest
            } else {
                &report.children
            };
            for (i, item) in items.iter().enumerate() {
                let label = item
                    .path
                    .strip_prefix(root)
                    .unwrap_or(&item.path)
                    .display()
                    .to_string();
                let line = metric(label, item.bytes, file_icon(&item.path, item.is_dir, p));
                if item.is_dir {
                    let target = item.path.clone();
                    let drill = item.path.clone();
                    body = body.child(
                        line.child(
                            glyph(("report-drill", i), "chevron-right", "分析此文件夹", p)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.scan_folder(Some(drill.clone()), cx);
                                })),
                        )
                        .id(("scan-folder", i))
                        .rounded_md()
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.hover))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.act(Action::Go(target.clone()), w, cx)
                        })),
                    );
                } else {
                    let path = item.path.clone();
                    body = body.child(
                        line.id(("scan-item", i))
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.hover))
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.locate_result(&path, w, cx)),
                            ),
                    );
                }
            }
            body = body.child(div().px_2().text_xs().text_color(p.muted).child(
                if section == Section::Largest {
                    "按逻辑大小显示前 20 个文件"
                } else {
                    "按逻辑大小显示前 100 项，点击文件夹即可打开"
                },
            ));
        }
        body
    }
}

fn diagnosis(report: &Report, cx: &Context<Files>) -> Div {
    let p = colors(cx);
    let mut body = col().gap_2().child(
        div()
            .text_xs()
            .text_color(p.muted)
            .child("本机按文件信息分组。占比 ≥ 25% 为高优先级，≥ 5% 为中优先级。"),
    );
    if let Some((total, free)) = report.disk
        && total > 0
        && free < total / 10
    {
        body = body.child(
            row()
                .gap_2()
                .text_color(p.danger)
                .child(icon("hard-drive", 16., p.danger))
                .child(format!(
                    "磁盘可用空间仅剩 {}，请先核对占比较高的项目。",
                    share(free, total)
                )),
        );
    }
    if report.findings.is_empty() {
        return body.child(
            div()
                .p_2()
                .text_color(p.muted)
                .child("未扫描到可分析的文件。"),
        );
    }
    for (i, group) in report.findings.iter().enumerate() {
        let priority = group.priority(report.bytes);
        let (tone, shade) = match priority {
            "高" => (p.accent, p.selected),
            "中" => (p.text, p.sidebar),
            _ => (p.muted, p.sidebar),
        };
        let mut card = col()
            .p_3()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(p.line)
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .text_xs()
                            .bg(shade)
                            .text_color(tone)
                            .child(format!("{priority}优先级")),
                    )
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(group.label))
                    .child(
                        div()
                            .text_color(p.muted)
                            .text_xs()
                            .child(format!("{} 个文件", group.files)),
                    )
                    .child(div().flex_1())
                    .child(div().text_color(p.muted).child(display_size(group.bytes)))
                    .child(
                        div()
                            .text_color(p.accent)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(share(group.bytes, report.bytes)),
                    ),
            )
            .child(div().text_sm().child(group.advice));
        for (n, item) in group.examples.iter().enumerate() {
            let path = item.path.clone();
            let label = path
                .strip_prefix(&report.root)
                .unwrap_or(&path)
                .display()
                .to_string();
            let (glyph, tone) = file_icon(&path, false, p);
            card = card.child(
                row()
                    .gap_2()
                    .text_xs()
                    .child(icon(glyph, 15., tone))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(div().text_color(p.muted).child(display_size(item.bytes)))
                    .child(
                        button(("locate-group", i * 2 + n), "folder-open", "定位", p)
                            .text_color(p.accent)
                            .h(px(24.))
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.locate_result(&path, w, cx)),
                            ),
                    ),
            );
        }
        body = body.child(card);
    }
    body.child(
        div()
            .text_xs()
            .text_color(p.muted)
            .child("每组列出最大的两个文件。点击定位可在 Filepace 中核对文件，分析不会改动文件。"),
    )
}
