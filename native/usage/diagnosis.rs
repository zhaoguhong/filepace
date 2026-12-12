//! Every regular file contributes to exactly one group. Evidence is limited to
//! two real paths per group, and no file contents are read.
use super::{Item, rank};
use std::{
    path::Path,
    time::{Duration, SystemTime},
};

#[derive(Clone, Debug)]
pub struct Finding {
    pub label: &'static str,
    pub advice: &'static str,
    pub bytes: u64,
    pub files: u64,
    pub examples: Vec<Item>,
}

impl Finding {
    pub fn priority(&self, total: u64) -> &'static str {
        let bytes = u128::from(self.bytes);
        let total = u128::from(total);
        if bytes == 0 {
            "低"
        } else if bytes * 4 >= total {
            "高"
        } else if bytes * 20 >= total {
            "中"
        } else {
            "低"
        }
    }
}

fn group(path: &Path, category: &str, old: bool) -> (&'static str, &'static str) {
    if path.parent().is_some_and(|parent| {
        parent.iter().any(|name| {
            matches!(
                name.to_str(),
                Some("node_modules" | "__pycache__" | ".cache" | "DerivedData" | ".gradle")
            )
        })
    }) {
        return (
            "依赖与缓存目录",
            "先核对所属工程、锁文件和离线依赖，再使用对应工具管理缓存。",
        );
    }
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "part" | "crdownload" | "partial" | "download" => {
            return (
                "下载片段",
                "请在下载工具中核对进度，保留仍在下载或可以续传的文件。",
            );
        }
        "log" | "tmp" | "bak" | "old" => {
            return (
                "日志、临时与备份文件",
                "先确认程序是否在用，以及排错或恢复时是否仍需这些副本。",
            );
        }
        _ => {}
    }
    match category {
        "压缩包" | "程序与安装包" => (
            "归档与安装文件",
            "核对归档内容、软件版本和获取渠道，确认是否需要保留离线副本。",
        ),
        _ if old => (
            "一年以上未修改",
            "修改时间无法说明使用频率。先核对项目引用和备份，再考虑归档。",
        ),
        "视频" | "音频" => (
            "视频与音频",
            "对照剪辑工程，区分原始素材和导出版本，保留工程引用的源文件。",
        ),
        "图片" => (
            "图片与设计稿",
            "先区分原图、设计源文件和导出图，再按项目整理。",
        ),
        "源代码" => (
            "源代码",
            "核对未提交的改动和工程依赖，归档时保留完整项目结构。",
        ),
        "文档" => ("文档", "核对交付版本和修订记录，将已完成的项目单独归档。"),
        _ => (
            "其他文件",
            "从下方占用最大的文件开始，核对来源和用途后再整理。",
        ),
    }
}

pub(super) fn record(
    findings: &mut Vec<Finding>,
    root: &Path,
    item: &Item,
    category: &str,
    modified: Option<SystemTime>,
    now: SystemTime,
) {
    let old = modified
        .and_then(|m| now.duration_since(m).ok())
        .is_some_and(|age| age >= Duration::from_secs(365 * 86400));
    let (label, advice) = group(
        item.path.strip_prefix(root).unwrap_or(&item.path),
        category,
        old,
    );
    let index = findings
        .iter()
        .position(|f| f.label == label)
        .unwrap_or_else(|| {
            findings.push(Finding {
                label,
                advice,
                files: 0,
                bytes: 0,
                examples: Vec::new(),
            });
            findings.len() - 1
        });
    let finding = &mut findings[index];
    finding.bytes = finding.bytes.saturating_add(item.bytes);
    finding.files += 1;
    if finding.examples.len() < 2 || finding.examples[1].bytes <= item.bytes {
        rank(&mut finding.examples, item.clone(), 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Cancel;
    use std::fs;

    #[test]
    fn all_files_are_grouped_once_with_real_examples_and_priority() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("node_modules")).unwrap();
        for (name, size) in [
            ("node_modules/a.zip", 50),
            ("b.zip", 20),
            ("c.dmg", 15),
            ("d.7z", 8),
            ("video.mp4", 5),
            ("download.part", 2),
        ] {
            fs::write(root.join(name), vec![1; size]).unwrap();
        }
        let report = crate::usage::scan(root, &Cancel::default()).unwrap();
        let groups = report.findings;
        assert_eq!(groups.len(), 4);
        assert_eq!(groups.iter().map(|f| f.bytes).sum::<u64>(), report.bytes);
        assert_eq!(groups.iter().map(|f| f.files).sum::<u64>(), report.files);
        assert_eq!(groups[0].label, "依赖与缓存目录");
        assert_eq!(groups[1].bytes, 43);
        assert_eq!(groups[1].files, 3);
        assert_eq!(groups[1].examples.len(), 2);
        assert_eq!(groups[1].examples[1].path, root.join("c.dmg"));
        assert_eq!(
            groups
                .iter()
                .map(|f| f.priority(report.bytes))
                .collect::<Vec<_>>(),
            ["高", "高", "中", "低"]
        );
        for group in groups {
            for item in group.examples {
                assert_eq!(fs::read(item.path).unwrap(), vec![1; item.bytes as usize]);
            }
        }
    }

    #[test]
    fn modification_age_does_not_claim_access_history() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("old.md");
        let file = fs::File::create(&path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(366 * 86400))
            .unwrap();
        drop(file);
        let result = crate::usage::scan(temp.path(), &Cancel::default()).unwrap();
        assert_eq!(result.findings[0].label, "一年以上未修改");
        assert_eq!(result.findings[0].priority(0), "低");
    }
}
