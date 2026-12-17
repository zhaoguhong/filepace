//! Summarise immutable native results. The original report and its filter stay
//! in this window, so returning to a review never needs an AI-generated path.
use super::*;
use filepace_engine::{Comparison, DifferenceKind};

fn duplicates(data: &tools::Duplicates, visible: &[usize]) -> Attachment {
    let method = if data.verified {
        "已逐字节复核"
    } else {
        "大小和 SHA-256 相同，尚未逐字节复核"
    };
    let mut lines = vec![
        format!(
            "{method}。全部 {} 组，共 {} 项，跳过 {} 项。每组留一份的逻辑重复量 {}，非实际释放量。",
            data.groups,
            data.items.len(),
            data.skipped,
            display_size(data.extra)
        ),
        format!(
            "当前显示 {} 项，以下仅列前 20 项的文件名，不含所在目录。",
            visible.len()
        ),
    ];
    lines.extend(
        visible
            .iter()
            .take(20)
            .filter_map(|&i| data.items.get(i))
            .map(|d| {
                format!(
                    "第 {} 组 · 共 {} 份 · 每份 {} · {}",
                    d.group,
                    d.count,
                    display_size(d.size),
                    json!(name(&d.path))
                )
            }),
    );
    Attachment {
        label: "重复文件 · 核对摘要".into(),
        lines,
        ..Default::default()
    }
}

fn comparison(data: &Comparison, visible: &[usize]) -> Attachment {
    use DifferenceKind::*;
    let mode = if data.by_content() {
        "同名普通文件逐字节核对"
    } else {
        "仅对比类型、大小和修改时间，没有核对内容"
    };
    let label = |k: DifferenceKind| match k {
        Left => "仅左栏",
        Right => "仅右栏",
        Changed => "差异",
        Same if data.by_content() => "内容相同",
        Same => "属性相同",
        Folder => "同名文件夹，未递归",
        Unchecked => "尚未核对",
    };
    let mut counts = [0usize; 6];
    for d in data.rows() {
        counts[d.kind() as usize] += 1;
    }
    let mut lines = vec![
        format!(
            "当前层级，{mode}。全部 {} 项，当前筛选显示 {} 项。",
            data.rows().len(),
            visible.len()
        ),
        [Left, Right, Changed, Same, Folder, Unchecked]
            .map(|k| format!("{} {} 项", label(k), counts[k as usize]))
            .join(" · "),
    ];
    for d in visible.iter().take(20).filter_map(|&i| data.rows().get(i)) {
        let size = |side| {
            d.info(side).map_or_else(
                || "无".into(),
                |info| {
                    info.size
                        .map(display_size)
                        .unwrap_or_else(|| info.kind.to_owned())
                },
            )
        };
        lines.push(format!(
            "{} · {} · 左 {} / 右 {}",
            json!(d.name().to_string_lossy()),
            label(d.kind()),
            size(0),
            size(1)
        ));
    }
    Attachment {
        label: "双栏差异 · 对比摘要".into(),
        lines,
        ..Default::default()
    }
}

impl Files {
    pub(in crate::ui) fn chat_analysis(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Panel::Analysis(report, _) = &self.panel else {
            return;
        };
        self.discuss(
            Attachment::report(report),
            "结合磁盘可用空间和目录统计给出清理建议。按优先级说明先检查哪些项目、如何核对。区分逻辑大小和实际可释放空间，不直接建议删除。",
            w,
            cx,
        );
    }

    pub(in crate::ui) fn discuss_results(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (summary, prompt) = match &self.panel {
            Panel::Duplicates(view) => {
                let (data, rows) = view.assistant_rows();
                (
                    duplicates(data, rows),
                    "请按组分析重复量，给出优先核对的组和保留依据。区分已核对与待核对，不能仅凭文件名决定删除。",
                )
            }
            Panel::Compare(view) => {
                let Some((data, rows)) = view.assistant_rows() else {
                    return;
                };
                (
                    comparison(data, rows),
                    "请总结双栏差异，分别说明单侧文件、冲突和未核对项目的处理顺序。不要假定哪一侧是最新版。",
                )
            }
            Panel::Archive(data, _) => {
                let mut lines = vec![format!(
                    "ZIP 共 {} 项，解压后共 {}，以下为前 20 项的名称和大小。",
                    data.entries.len(),
                    display_size(data.size)
                )];
                lines.extend(data.entries.iter().take(20).map(|(path, size)| {
                    let base = path
                        .trim_end_matches(['/', '\\'])
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or_default();
                    let kind = if path.ends_with('/') {
                        "目录".into()
                    } else {
                        display_size(*size)
                    };
                    let depth = path
                        .trim_end_matches(['/', '\\'])
                        .split(['/', '\\'])
                        .count();
                    format!(
                        "第 {depth} 层 · {} · {kind}",
                        json!(base.chars().take(200).collect::<String>())
                    )
                }));
                (
                    Attachment {
                        label: "ZIP 目录摘要".into(),
                        lines,
                        ..Default::default()
                    },
                    "结合条目名称、层级和大小，概括压缩包结构，建议如何安排解压位置和检查空间。",
                )
            }
            _ => return,
        };
        self.discuss(summary, prompt, w, cx);
    }

    fn discuss(&mut self, data: Attachment, prompt: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.chat.busy() {
            self.message = "助手正在回复，请结束本轮后再分析".into();
            cx.notify();
            return;
        }
        let saved = matches!(
            self.panel,
            Panel::Duplicates(_) | Panel::Compare(_) | Panel::Analysis(..)
        )
        .then(|| {
            (
                Box::new(std::mem::take(&mut self.panel)),
                self.input.read(cx).value().to_string(),
            )
        });
        self.dismiss(w, cx);
        if !self.chat.visible {
            self.toggle_chat(w, cx);
        }
        self.chat.begin_draft(Some(data), prompt, w, cx);
        self.chat.report = saved;
    }

    pub(super) fn report_links(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let mut links = row().gap_1().text_xs().px_3().py_1().flex_shrink_0();
        if let Some((panel, _)) = &self.chat.report {
            let link = |key, label, section: Option<analysis::Section>| {
                button(key, "", label, p)
                    .text_color(p.accent)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Some((mut source, query)) = this.chat.report.take() {
                            if let (Panel::Analysis(_, mode), Some(new)) = (&mut *source, section) {
                                *mode = new;
                            }
                            if matches!(*source, Panel::Duplicates(_) | Panel::Compare(_)) {
                                this.input
                                    .update(cx, |input, cx| input.set_value(query, w, cx));
                            }
                            this.panel = *source;
                            this.dialog_focus.focus(w, cx);
                            cx.notify();
                        }
                    }))
                    .test_support()
            };
            links = links.child(icon("arrow-left", 14., p.accent)).child(link(
                "return-results",
                match **panel {
                    Panel::Duplicates(_) => "返回重复文件",
                    Panel::Compare(_) => "返回双栏对比",
                    _ => "返回目录分析",
                },
                None,
            ));
            if matches!(**panel, Panel::Analysis(..)) {
                links = links
                    .child(link(
                        "open-biggest",
                        "最大文件",
                        Some(analysis::Section::Largest),
                    ))
                    .child(link(
                        "open-categories",
                        "按类型",
                        Some(analysis::Section::Categories),
                    ));
            }
        }
        links
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reports_keep_paths_and_file_contents_local() {
        let dir = tempfile::tempdir().unwrap();
        let l = dir.path().join("secret-left");
        let r = dir.path().join("secret-right");
        std::fs::create_dir(&l).unwrap();
        std::fs::create_dir(&r).unwrap();
        for f in [l.join("a.txt"), l.join("b.txt"), r.join("a.txt")] {
            std::fs::write(f, "body-only").unwrap();
        }
        let cancel = Cancel::default();
        for verified in [false, true] {
            let dup = tools::duplicates(&l, verified, &cancel).unwrap();
            let cmp = Comparison::read(&l, &r, verified, &cancel).unwrap();
            let d = duplicates(&dup, &[0]).lines.join(" ");
            let c = comparison(&cmp, &[0, 1]).lines.join(" ");
            assert!(d.contains(if verified {
                "已逐字节复核"
            } else {
                "尚未逐字节复核"
            }));
            assert!(c.contains(if verified {
                "内容相同"
            } else {
                "没有核对内容"
            }));
            assert!(c.contains("仅左栏 1 项"));
            for text in [&c, &d] {
                assert!(!text.contains("secret-") && !text.contains("body-only"));
            }
        }
    }
}
