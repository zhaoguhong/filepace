//! Read-only background tools. Never use a lossy display name to address a file.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub fn display_size(bytes: u64) -> String {
    let mut number = bytes as f64;
    for unit in ["B", "KB", "MB", "GB", "TB", "PB"] {
        if number < 1024.0 || unit == "PB" {
            return if unit == "B" {
                format!("{bytes} B")
            } else {
                format!("{number:.1} {unit}")
            };
        }
        number /= 1024.0;
    }
    unreachable!()
}

pub fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub type Cancel = Arc<AtomicBool>;

pub struct Archive {
    pub path: PathBuf,
    pub entries: Vec<(String, u64)>,
    pub size: u64,
}

pub fn archive(path: PathBuf, cancel: &Cancel) -> Result<Archive, String> {
    let zip =
        zip::ZipArchive::new(crate::preview::open_regular(&path)?).map_err(|e| e.to_string())?;
    if zip.len() > 250_000 {
        return Err("ZIP 内超过 25 万项，无法预览".into());
    }
    let mut entries = Vec::with_capacity(zip.len());
    let mut size = 0u64;
    for i in 0..zip.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        let item = zip.by_index_data(i).map_err(|e| e.to_string())?;
        let name = item.name().map_err(|e| e.to_string())?.into_owned();
        size = size.checked_add(item.size()).ok_or("ZIP 总大小超出范围")?;
        entries.push((name, item.size()));
    }
    Ok(Archive {
        path,
        entries,
        size,
    })
}

pub struct Duplicate {
    pub path: PathBuf,
    pub group: usize,
    pub count: usize,
    pub size: u64,
}
pub struct Duplicates {
    pub root: PathBuf,
    pub items: Vec<Duplicate>,
    pub keys: Vec<String>,
    pub groups: usize,
    pub skipped: usize,
    pub extra: u64,
    pub verified: bool,
}

pub fn duplicates(root: &Path, verified: bool, cancel: &Cancel) -> Result<Duplicates, String> {
    let filepace_engine::DuplicateGroups { groups, skipped } =
        filepace_engine::DuplicateGroups::read(root, verified, cancel)?;
    let mut report = Duplicates {
        root: root.to_owned(),
        items: Vec::new(),
        keys: Vec::new(),
        groups: groups.len(),
        skipped,
        extra: 0,
        verified,
    };
    for (i, (size, files)) in groups.into_iter().enumerate() {
        let count = files.len();
        report.extra = report
            .extra
            .saturating_add(size.saturating_mul((count - 1) as u64));
        for path in files {
            if cancel.load(Ordering::Relaxed) {
                return Err("已取消检查".into());
            }
            report.keys.push(path.to_string_lossy().to_lowercase());
            report.items.push(Duplicate {
                path,
                group: i + 1,
                count,
                size,
            });
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn read_only_reports_use_real_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let other = root.join("other");
        fs::create_dir(&other).unwrap();
        for (name, data) in [("一.txt", "abc"), ("二.txt", "abc"), ("三.txt", "def")] {
            fs::write(root.join(name), data).unwrap();
        }
        let cancel = Cancel::default();
        let report = duplicates(root, false, &cancel).unwrap();
        assert_eq!(
            (report.groups, report.items.len(), report.skipped),
            (1, 2, 0)
        );
        assert!(
            report.items.iter().any(|f| f.path.ends_with("一.txt"))
                && report.items.iter().any(|f| f.path.ends_with("二.txt"))
        );
        let comparison = filepace_engine::Comparison::read(root, &other, false, &cancel).unwrap();
        assert!(
            comparison
                .rows()
                .iter()
                .any(|row| row.kind() == filepace_engine::DifferenceKind::Left)
        );
        let doc = crate::preview::prepare(&root.join("一.txt"), &cancel).unwrap();
        assert!(
            matches!(doc,crate::preview::Prepared::Document(d) if matches!(&d.body,crate::preview::Body::Text(s) if s.text=="abc"))
        );
        assert_eq!(fs::read(root.join("三.txt")).unwrap(), b"def");
    }
}
