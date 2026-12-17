//! Local paths never enter the request. Keep one attachment line per sampled
//! item so that optional directory totals cannot become rename/group indices.
use super::*;
use crate::{
    browser::Entry,
    usage::{self, Depth, Report},
};

#[derive(Clone, PartialEq)]
pub(super) struct Source {
    path: PathBuf,
    description: String,
    modified: u64,
    folder: bool,
    unknown: bool,
}

impl Source {
    pub(super) fn entry(e: &Entry) -> Self {
        let kind = if e.is_link && e.cloud.is_none() {
            "链接".to_owned()
        } else {
            let label = crate::file_kind::Kind::for_path(&e.path, e.is_dir).label(&e.path);
            let label = if label.chars().any(char::is_control) || label.chars().count() > 32 {
                "文件".to_owned()
            } else {
                label
            };
            if e.is_dir {
                label
            } else {
                format!("{label} · {}", display_size(e.size))
            }
        };
        let kind = if let Some(state) = e.cloud {
            format!("{kind} · {}", state.label())
        } else {
            kind
        };
        Self {
            path: e.path.clone(),
            description: format!("{} · {kind}", json!(e.name)),
            modified: e.modified,
            folder: e.is_dir && !e.is_link && e.cloud.is_none(),
            unknown: false,
        }
    }

    pub(super) fn dropped(path: &Path, kind: Option<bool>) -> Option<Self> {
        let file = path.file_name()?.to_string_lossy();
        let label = match kind {
            None => "",
            Some(true) => " · 文件夹",
            Some(false) => " · 文件",
        };
        Some(Self {
            path: path.to_owned(),
            description: format!("{}{label}", json!(file)),
            modified: 0,
            folder: false,
            unknown: true,
        })
    }

    fn line(&self, date: bool) -> String {
        let mut line = self.description.clone();
        if date && !self.unknown {
            let when = i64::try_from(self.modified)
                .ok()
                .filter(|&t| t > 0)
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_else(|| "未知".into());
            line.push_str(&format!(" · 修改时间 {when}"));
        }
        line
    }

    fn count(&self, depth: Depth, cancel: &Cancel) -> String {
        if !self.folder {
            return String::new();
        }
        let Ok(info) = usage::count(&self.path, depth, cancel) else {
            return " · 未能统计".into();
        };
        let level = match depth {
            Depth::Direct => "仅一层",
            Depth::Recursive => "递归",
        };
        let mut text = format!(
            " · {level}共 {} 项（{} 个文件，{} 个文件夹） · 文件合计 {}",
            info.files + info.folders,
            info.files,
            info.folders,
            display_size(info.bytes)
        );
        if info.skipped > 0 {
            text.push_str(&format!(" · 另跳过 {} 项", info.skipped));
        }
        text
    }
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct Details {
    counts: Option<(Depth, Vec<String>)>,
    disk: Option<String>,
    report_disk: Option<(u64, u64)>,
    analysis: Vec<String>,
    folders: Vec<String>,
    show_folders: bool,
}

fn space((total, free): (u64, u64)) -> String {
    format!(
        "所在卷总容量 {} · 可用 {}",
        display_size(total),
        display_size(free)
    )
}

fn overview(report: &Report) -> Vec<String> {
    let mut lines = vec![format!(
        "整个目录递归统计 · {} 个文件，{} 个文件夹 · 文件逻辑大小 {} · 跳过 {} 项",
        report.files,
        report.folders,
        display_size(report.bytes),
        report.skipped
    )];
    if !report.categories.is_empty() {
        let grouped = report
            .categories
            .iter()
            .map(|(k, n)| format!("{k} {}", display_size(*n)))
            .collect::<Vec<_>>();
        lines.push(format!("按类型 · {}", grouped.join("，")));
    }
    for f in report.findings.iter().take(5) {
        lines.push(format!(
            "智能诊断 · {} · {} 个文件 · {} · {}",
            f.label,
            f.files,
            display_size(f.bytes),
            f.advice
        ));
    }
    if report.warning.is_some() {
        lines.push("重新扫描失败，以上为上次的统计。".to_owned());
    }
    lines
}

fn largest_folders(report: &Report) -> Vec<String> {
    report
        .children
        .iter()
        .filter(|item| item.is_dir)
        .take(5)
        .filter_map(|item| {
            Some(format!(
                "子文件夹 {} · {}",
                json!(item.path.file_name()?.to_string_lossy()),
                display_size(item.bytes)
            ))
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Extra {
    Date,
    Counts(Depth),
    Disk,
    Analysis,
    Names,
    ReadAttributes,
}

impl Attachment {
    pub(super) fn refresh_lines(&mut self) {
        self.lines = self
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let mut line = item.line(self.include_date);
                if let Some((_, rows)) = &self.details.counts
                    && let Some(count) = rows.get(i)
                {
                    line.push_str(count);
                }
                line
            })
            .collect();
    }

    pub(super) fn report(report: &Report) -> Self {
        Self {
            label: "目录分析 · 统计摘要".into(),
            lines: overview(report),
            details: Details {
                disk: report.disk.map(space),
                report_disk: report.disk,
                folders: largest_folders(report),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub(super) fn summary(&self) -> impl Iterator<Item = &String> {
        let d = &self.details;
        d.disk
            .iter()
            .chain(&d.analysis)
            .chain(d.folders.iter().filter(|_| d.show_folders))
    }

    pub(super) fn needs_review(&self) -> bool {
        self.include_date
            || self.details.counts.is_some()
            || self.summary().next().is_some()
            || (self.items.is_empty() && !self.lines.is_empty())
    }

    fn volume_path(&self) -> Option<&Path> {
        self.directory
            .as_deref()
            .or_else(|| self.items.first()?.path.parent())
    }

    fn included(&self, option: Extra) -> bool {
        let d = &self.details;
        match option {
            Extra::Date => self.include_date,
            Extra::Counts(depth) => d.counts.as_ref().is_some_and(|(n, _)| *n == depth),
            Extra::Disk => d.disk.is_some(),
            Extra::Analysis => !d.analysis.is_empty(),
            Extra::Names => d.show_folders,
            Extra::ReadAttributes => false,
        }
    }

    fn toggle(&mut self, option: Extra, cancel: &Cancel) -> Result<(), String> {
        let on = !self.included(option);
        match option {
            Extra::Date => self.include_date = on,
            Extra::Counts(depth) => {
                self.details.counts = on.then(|| {
                    (
                        depth,
                        self.items.iter().map(|s| s.count(depth, cancel)).collect(),
                    )
                });
            }
            Extra::Disk => {
                self.details.disk = if on {
                    let disk = self
                        .details
                        .report_disk
                        .or_else(|| self.volume_path().and_then(usage::volume_space))
                        .ok_or("无法读取所在卷的容量和可用空间。")?;
                    Some(if self.references {
                        format!("首项的父目录 · {}", space(disk))
                    } else {
                        space(disk)
                    })
                } else {
                    None
                };
            }
            Extra::Analysis => {
                if on {
                    let directory = self
                        .directory
                        .as_ref()
                        .ok_or("请先附加当前列表或已选项目。")?;
                    let report = usage::scan(directory, cancel)
                        .map_err(|_| "无法统计当前目录，请检查读取权限。")?;
                    self.details.analysis = overview(&report);
                    self.details.folders = largest_folders(&report);
                } else {
                    self.details.analysis.clear();
                    self.details.folders.clear();
                }
                self.details.show_folders = false;
            }
            Extra::Names => self.details.show_folders = on,
            Extra::ReadAttributes => {
                for item in self.items.iter_mut().filter(|s| s.unknown) {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return Err("已取消".into());
                    }
                    if let Ok(meta) = item.path.symlink_metadata() {
                        *item = Source::entry(&Entry::read(item.path.clone(), &meta));
                    }
                }
                if self.items.iter().any(|s| s.unknown) {
                    return Err("部分引用无法读取，请检查文件和访问权限。".into());
                }
            }
        }
        if !self.items.is_empty() {
            self.refresh_lines();
        }
        Ok(())
    }
}

impl Files {
    fn change_metadata(&mut self, option: Extra, cx: &mut Context<Self>) {
        let Some(source) = self.chat.attachment.as_mut() else {
            return;
        };
        let Panel::ChatScope { retry } = self.panel else {
            return;
        };
        self.chat.notice = None;
        if source.included(option) || matches!(option, Extra::Date | Extra::Names) {
            self.chat.notice = source.toggle(option, &Cancel::default()).err();
            cx.notify();
            return;
        }
        if !source.matches(&self.browser) {
            self.chat.notice = Some("清单已变化，请返回并更新附件。".into());
            cx.notify();
            return;
        }
        let original = source.clone();
        let owner = self.chat.input.clone();
        let mut draft = original.clone();
        self.run_job(
            "正在本机统计文件信息…",
            cx,
            move |cancel| {
                let result = draft.toggle(option, cancel);
                Ok(result.map(|_| draft))
            },
            move |this, result, _| {
                if this.chat.input != owner || this.chat.attachment.as_ref() != Some(&original) {
                    return;
                }
                this.panel = Panel::ChatScope { retry };
                match result {
                    Ok(data) if data.matches(&this.browser) => this.chat.attachment = Some(data),
                    Ok(_) => {
                        this.chat.notice = Some("统计期间清单已变化，请返回并更新附件。".into())
                    }
                    Err(message) => this.chat.notice = Some(message),
                }
            },
        );
    }

    pub(super) fn metadata_controls(&self, a: &Attachment, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let mut choices = row().flex_wrap().gap_1().flex_shrink_0();
        let mut options = Vec::new();
        if a.items.iter().any(|s| s.unknown) {
            options.push(("attributes", "读取拖入项属性", Extra::ReadAttributes));
        }
        if a.items.iter().any(|s| !s.unknown) {
            options.push(("modified", "修改时间", Extra::Date));
        }
        if a.items.iter().any(|s| s.folder) {
            options.extend([
                ("direct", "仅统计一层", Extra::Counts(Depth::Direct)),
                ("recursive", "递归统计", Extra::Counts(Depth::Recursive)),
            ]);
        }
        if a.volume_path().is_some() || a.details.report_disk.is_some() {
            options.push((
                "volume",
                if a.references {
                    "首项所在卷"
                } else {
                    "磁盘空间"
                },
                Extra::Disk,
            ));
        }
        if a.directory.is_some() {
            options.push(("analysis", "整个目录摘要", Extra::Analysis));
        }
        if !a.details.folders.is_empty() {
            options.push(("folder-names", "附上最多 5 个子目录名", Extra::Names));
        }
        if options.is_empty() {
            return choices;
        }
        for (id, label, option) in options {
            let checked = a.included(option);
            choices = choices.child(
                crate::ui::panels::button(
                    id,
                    if checked { "square-check" } else { "square" },
                    label,
                    p,
                )
                .when(checked, |el| el.bg(p.selected).text_color(p.accent))
                .aria_selected(checked)
                .on_click(cx.listener(move |this, _, _, cx| this.change_metadata(option, cx)))
                .test_support(),
            );
        }
        col()
            .gap_1()
            .flex_shrink_0()
            .child(choices)
            .when(!a.items.is_empty(), |el| {
                el.child(div().text_xs().text_color(p.muted).child(if a.references {
                    "统计只涉及引用的文件夹。仅一层的大小不含更深层文件。"
                } else {
                    "统计只涉及清单中的文件夹。整个目录摘要覆盖当前目录全部层级，含隐藏项和未选项。"
                }))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    fn browser(dir: &Path) -> Browser {
        let mut b = Browser::new(dir.to_owned());
        let limit = Instant::now() + Duration::from_secs(5);
        while b.tab(0).loading {
            b.poll();
            assert!(Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(5));
        }
        b
    }

    #[test]
    fn enriched_selection_preserves_indices_and_checks_the_snapshot_before_send() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("never-send");
        fs::create_dir_all(dir.join("Photos/hidden-child")).unwrap();
        fs::create_dir(dir.join("other-private-folder")).unwrap();
        fs::write(dir.join("Photos/first.txt"), b"hello").unwrap();
        fs::write(dir.join("Photos/hidden-child/deep.txt"), b"private-body").unwrap();
        fs::write(dir.join("Date.pdf"), b"example").unwrap();
        let mut b = browser(&dir);
        for a in ["Photos", "Date.pdf"] {
            let i = b.entries(0).iter().position(|e| e.name == a).unwrap();
            b.select(0, i, false, true);
        }
        let cancel = Cancel::default();
        let mut context = Attachment::entries(&b, true).unwrap();
        let base = context.lines.clone();
        assert!(base[1].contains("PDF 文稿") && !base[1].contains("修改时间"));
        assert!(!context.needs_review());
        assert!(context.matches(&b));
        for option in [
            Extra::Date,
            Extra::Counts(Depth::Direct),
            Extra::Disk,
            Extra::Analysis,
        ] {
            context.toggle(option, &cancel).unwrap();
            assert!(context.matches(&b) && context.needs_review());
            assert_eq!(context.lines.len(), 2);
        }
        assert!(context.lines[0].contains("仅一层共 2 项（1 个文件，1 个文件夹）"));
        assert!(context.lines[0].contains(&display_size(5)));
        assert!(context.lines[1].contains("修改时间"));
        context
            .toggle(Extra::Counts(Depth::Recursive), &cancel)
            .unwrap();
        assert!(context.lines[0].contains("递归共 3 项（2 个文件，1 个文件夹）"));
        assert!(context.lines[0].contains(&display_size(17)));
        let turn = Turn {
            context: Some(context.clone()),
            answer: "ok".into(),
            ..Default::default()
        };
        let sent = turn.request();
        assert_eq!(sent["attachment"], json!(context.lines));
        assert_eq!(
            sent["summary"],
            json!(context.summary().collect::<Vec<_>>())
        );
        let plain = sent.to_string();
        assert!(plain.contains("所在卷总容量") && plain.contains("可用"));
        assert!(plain.contains("整个目录递归统计 · 3 个文件"));
        for secret in [
            "never-send",
            "hidden-child",
            "deep.txt",
            "private-body",
            "other-private-folder",
            "first.txt",
        ] {
            assert!(!plain.contains(secret));
        }
        assert_eq!(history(&[turn], true)[0]["user"], sent);
        context.toggle(Extra::Names, &cancel).unwrap();
        assert!(
            context
                .summary()
                .any(|l| l.contains("other-private-folder"))
        );
        assert!(context.matches(&b));
        let mut plain = context.clone();
        for opt in [
            Extra::Analysis,
            Extra::Disk,
            Extra::Date,
            Extra::Counts(Depth::Recursive),
        ] {
            plain.toggle(opt, &cancel).unwrap();
        }
        assert_eq!(plain.lines, base);
        assert!(!plain.needs_review() && plain.summary().next().is_none());
        b.clear_selection(0);
        assert!(!context.matches(&b));
        let whole = Attachment::entries(&b, false).unwrap();
        b.go(0, dir.join("Photos"));
        assert!(!whole.matches(&b));
        assert_eq!(
            fs::read(dir.join("Photos/hidden-child/deep.txt")).unwrap(),
            b"private-body"
        );
    }

    #[test]
    fn mentions_and_drops_share_only_confirmed_properties_and_never_synthesize_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("Album");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("nested-do-not-send"), b"secret").unwrap();
        let file = tmp.path().join("notes.txt");
        fs::write(&file, b"secret").unwrap();
        let b = browser(tmp.path());
        let mut data = Attachment {
            references: true,
            items: vec![
                Source::entry(&b.entries(0)[0]),
                Source::dropped(&file, None).unwrap(),
            ],
            ..Default::default()
        };
        data.refresh_lines();
        assert_eq!(data.lines[1], r#""notes.txt""#);
        let cancel = Cancel::default();
        for opt in [
            Extra::ReadAttributes,
            Extra::Counts(Depth::Recursive),
            Extra::Date,
        ] {
            data.toggle(opt, &cancel).unwrap();
        }
        assert!(data.lines[0].contains("递归共 1 项"));
        assert!(data.lines[1].contains("纯文本") && data.lines[1].contains("修改时间"));
        let request = Turn {
            context: Some(data),
            ..Default::default()
        }
        .request()
        .to_string();
        for private in [
            "nested-do-not-send",
            "secret",
            &tmp.path().to_string_lossy(),
        ] {
            assert!(!request.contains(private));
        }
    }

    #[test]
    fn handed_off_analysis_uses_original_volume_and_only_opted_in_child_names() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("Top")).unwrap();
        fs::write(root.path().join("Top/private.txt"), b"private-body").unwrap();
        let cancel = Cancel::default();
        let mut report = usage::scan(root.path(), &cancel).unwrap();
        report.warning = Some("private-error".into());
        report.disk = Some((1000, 100));
        let mut data = Attachment::report(&report);
        assert!(!data.lines.join(" ").contains("private"));
        assert!(data.lines.join(" ").contains("上次"));
        assert_eq!(
            data.summary().cloned().collect::<Vec<_>>(),
            [space((1000, 100))]
        );
        data.toggle(Extra::Disk, &cancel).unwrap();
        assert!(data.summary().next().is_none());
        data.toggle(Extra::Disk, &cancel).unwrap();
        data.toggle(Extra::Names, &cancel).unwrap();
        let summary = data.summary().cloned().collect::<Vec<_>>().join(" ");
        assert!(
            summary.contains("Top")
                && summary.contains(&space((1000, 100)))
                && !summary.contains("private")
        );
        assert!(data.needs_review());
    }
}
