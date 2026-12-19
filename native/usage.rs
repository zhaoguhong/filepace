//! Read-only directory analysis. File totals are logical lengths per entry,
//! while disk capacity and availability come from a single volume query.
mod diagnosis;
use crate::tools::Cancel;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};
use walkdir::WalkDir;

#[derive(Clone, Debug)]
pub struct Item {
    pub path: PathBuf,
    pub bytes: u64,
    pub is_dir: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub root: PathBuf,
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
    pub skipped: usize,
    pub disk: Option<(u64, u64)>,
    pub children: Vec<Item>,
    pub largest: Vec<Item>,
    pub categories: Vec<(String, u64)>,
    pub findings: Vec<diagnosis::Finding>,
    pub previous: Option<Box<Report>>,
    pub warning: Option<String>,
}

impl Report {
    /// Preserve the previous snapshot for back navigation. Refresh replaces
    /// this level only, so it never adds a second copy of the same location.
    pub fn update_scan(&mut self, result: Result<Self, String>, descend: bool) {
        match result {
            Ok(mut next) => {
                self.warning = None;
                next.previous = if descend {
                    Some(Box::new(std::mem::take(self)))
                } else {
                    self.previous.take()
                };
                *self = next;
            }
            Err(error) => self.warning = Some(format!("扫描失败，保留上次结果。{error}")),
        }
    }

    pub fn back(&mut self) {
        if let Some(previous) = self.previous.take() {
            *self = *previous;
        }
    }
}

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

pub(crate) fn category(path: &Path) -> &'static str {
    use crate::file_kind::Kind::*;
    match crate::file_kind::Kind::for_path(path, false) {
        Picture | Design => "图片",
        Audio => "音频",
        Video => "视频",
        Word | Spreadsheet | Slides | Text | Book | Pdf | Markdown | Table => "文档",
        Archive => "压缩包",
        Application | Installer => "程序与安装包",
        Code => "源代码",
        Font => "字体",
        Folder | Other => "其他",
    }
}

fn rank(rows: &mut Vec<Item>, item: Item, limit: usize) {
    let index = rows.partition_point(|row| {
        row.bytes > item.bytes || (row.bytes == item.bytes && row.path < item.path)
    });
    if index < limit {
        rows.insert(index, item);
        rows.truncate(limit);
    }
}

pub fn scan(path: &Path, cancel: &Cancel) -> Result<Report, String> {
    collect(path, cancel, Scan::Analysis)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    Direct,
    Recursive,
}

enum Scan {
    Analysis,
    Counts(Depth),
}

pub fn count(path: &Path, depth: Depth, cancel: &Cancel) -> Result<Report, String> {
    collect(path, cancel, Scan::Counts(depth))
}

pub fn volume_space(path: &Path) -> Option<(u64, u64)> {
    fs2::statvfs(path)
        .ok()
        .map(|d| (d.total_space(), d.available_space()))
        .filter(|&(total, free)| total > 0 && free <= total)
}

#[cfg(target_os = "macos")]
fn outside_volume(root: &Path, device: u64, path: &Path, other: u64) -> bool {
    // APFS presents parts of the Data volume through firmlinks at the
    // startup root. Visiting the original mount as well counts them twice.
    device != other
        || (root == Path::new("/")
            && (path == Path::new("/System/Volumes") || path == Path::new("/Volumes")))
}

fn collect(path: &Path, cancel: &Cancel, mode: Scan) -> Result<Report, String> {
    let check = || {
        if cancel.load(Ordering::Relaxed) {
            Err("已取消")
        } else {
            Ok(())
        }
    };
    check()?;
    // A trailing slash can make lstat dereference a directory symlink.
    let root = std::path::absolute(path.components().as_path()).map_err(|e| e.to_string())?;
    let meta = root.symlink_metadata().map_err(|e| e.to_string())?;
    if !meta.is_dir() || is_link(&meta) {
        return Err("请选择普通文件夹，无法分析链接或文件".into());
    }
    if filepace_engine::is_placeholder(&meta) {
        return Err("文件夹尚未下载，无法统计".into());
    }
    let mut report = Report {
        root,
        ..Report::default()
    };
    // WalkDir opens a directory before applying its depth limit. For an
    // explicitly one-level request, never even open a child directory.
    if matches!(mode, Scan::Counts(Depth::Direct)) {
        for entry in fs::read_dir(&report.root).map_err(|e| e.to_string())? {
            check()?;
            match entry.and_then(|item| item.metadata()) {
                Ok(info) if !is_link(&info) && info.is_dir() => report.folders += 1,
                Ok(info) if !is_link(&info) && info.is_file() => {
                    report.files += 1;
                    report.bytes = report.bytes.saturating_add(info.len());
                }
                _ => report.skipped += 1,
            }
        }
        check()?;
        return Ok(report);
    }
    #[cfg(target_os = "macos")]
    let device = std::os::unix::fs::MetadataExt::dev(&meta);
    let mut totals = HashMap::<&str, u64>::new();
    let now = std::time::SystemTime::now();
    // WalkDir visits each subtree consecutively. Retain only the active
    // top-level folder plus the bounded rankings, even for very wide trees.
    let mut folder: Option<Item> = None;
    let mut walker = WalkDir::new(&report.root)
        .follow_links(false)
        .follow_root_links(false)
        .min_depth(1)
        .into_iter();
    loop {
        check()?;
        let Some(next) = walker.next() else { break };
        let entry = match next {
            Ok(entry) => entry,
            Err(error) if error.depth() == 0 => return Err(error.to_string()),
            Err(_) => {
                report.skipped += 1;
                continue;
            }
        };
        let direct = entry.depth() == 1;
        if direct && let Some(previous) = folder.take() {
            rank(&mut report.children, previous, 100);
        }
        let meta = match entry.metadata() {
            Ok(meta)
                if !is_link(&meta)
                    && (meta.is_file()
                        || (meta.is_dir() && !filepace_engine::is_placeholder(&meta))) =>
            {
                meta
            }
            _ => {
                if entry.file_type().is_dir() {
                    walker.skip_current_dir();
                }
                report.skipped += 1;
                continue;
            }
        };
        if meta.is_dir() {
            #[cfg(target_os = "macos")]
            if outside_volume(
                &report.root,
                device,
                entry.path(),
                std::os::unix::fs::MetadataExt::dev(&meta),
            ) {
                walker.skip_current_dir();
                report.skipped += 1;
                continue;
            }
            report.folders += 1;
            if direct && matches!(mode, Scan::Analysis) {
                folder = Some(Item {
                    path: entry.into_path(),
                    bytes: 0,
                    is_dir: true,
                });
            }
            continue;
        }
        let bytes = meta.len();
        report.bytes = report.bytes.saturating_add(bytes);
        report.files += 1;
        if matches!(mode, Scan::Counts(_)) {
            continue;
        }
        let category = category(entry.path());
        let total = totals.entry(category).or_default();
        *total = total.saturating_add(bytes);
        let file = Item {
            path: entry.into_path(),
            bytes,
            is_dir: false,
        };
        diagnosis::record(
            &mut report.findings,
            &report.root,
            &file,
            category,
            meta.modified().ok(),
            now,
        );
        if direct {
            rank(&mut report.children, file.clone(), 100);
        } else if let Some(parent) = &mut folder {
            parent.bytes = parent.bytes.saturating_add(bytes);
        }
        rank(&mut report.largest, file, 20);
    }
    if let Some(last) = folder {
        rank(&mut report.children, last, 100);
    }
    report.categories = totals.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    report
        .findings
        .sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then(a.label.cmp(b.label)));
    report
        .categories
        .sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    if matches!(mode, Scan::Analysis) {
        report.disk = volume_space(&report.root);
    }
    check()?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn startup_scan_excludes_other_mounts_and_the_duplicate_data_tree() {
        let root = Path::new("/");
        for path in ["/System/Volumes", "/Volumes"] {
            assert!(outside_volume(root, 1, Path::new(path), 1));
        }
        for path in ["/Users", "/Applications", "/System", "/System/Library"] {
            assert!(!outside_volume(root, 1, Path::new(path), 1));
        }
        let external = Path::new("/Volumes/Photos");
        assert!(outside_volume(root, 1, external, 2));
        assert!(!outside_volume(external, 2, &external.join("Library"), 2));
        assert!(outside_volume(external, 2, &external.join("Other"), 3));
    }

    #[test]
    fn assistant_counts_respect_depth_and_never_follow_links_or_collect_names() {
        let temp = tempfile::tempdir().unwrap();
        let d = temp.path().join("sample");
        fs::create_dir_all(d.join("one/two")).unwrap();
        fs::write(d.join("a"), b"123").unwrap();
        fs::write(d.join("one/two/b"), b"45678").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(temp.path(), d.join("cycle")).unwrap();
        let cancel = Cancel::default();
        for (depth, expected) in [(Depth::Direct, (1, 1, 3)), (Depth::Recursive, (2, 2, 8))] {
            let r = count(&d, depth, &cancel).unwrap();
            assert_eq!((r.files, r.folders, r.bytes), expected);
            assert!(
                r.disk.is_none()
                    && r.largest.is_empty()
                    && r.children.is_empty()
                    && r.findings.is_empty()
            );
            #[cfg(unix)]
            assert_eq!(r.skipped, 1);
        }
        #[cfg(unix)]
        assert!(count(&d.join("cycle"), Depth::Recursive, &cancel).is_err());
        assert!(count(&d.join("a"), Depth::Direct, &cancel).is_err());
        cancel.store(true, Ordering::Relaxed);
        assert!(count(&d, Depth::Recursive, &cancel).is_err());
        assert_eq!(fs::read(d.join("one/two/b")).unwrap(), b"45678");
    }

    #[test]
    fn refresh_preserves_drill_down_history_and_failed_scan_keeps_last_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("nested");
        let cancel = Cancel::default();
        fs::create_dir(&nested).unwrap();
        fs::write(nested.join("first"), b"A").unwrap();
        let mut report = scan(dir.path(), &cancel).unwrap();
        report.update_scan(scan(&nested, &cancel), true);
        fs::write(nested.join("second"), b"B").unwrap();
        report.update_scan(scan(&nested, &cancel), false);
        assert_eq!(report.bytes, 2);
        report.update_scan(scan(&nested.join("missing"), &cancel), true);
        assert!(report.warning.is_some());
        assert_eq!(report.root, nested);
        assert_eq!(report.bytes, 2);
        report.back();
        assert_eq!(report.root, dir.path());
        assert_eq!(report.bytes, 1);
        assert!(report.previous.is_none() && report.warning.is_none());
    }

    #[test]
    fn totals_include_nested_files_and_empty_directories() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("一/sub")).unwrap();
        fs::create_dir(root.join("empty")).unwrap();
        fs::write(root.join("一/sub/x.JPG"), b"12345").unwrap();
        fs::write(root.join("一/y.txt"), b"abc").unwrap();
        fs::write(root.join("photo.png"), b"123456").unwrap();
        let report = scan(root, &Cancel::default()).unwrap();
        assert_eq!(report.root, root);
        assert_eq!((report.bytes, report.files, report.skipped), (14, 3, 0));
        assert!(
            report
                .disk
                .is_some_and(|(total, free)| total > 0 && free <= total)
        );
        assert_eq!(
            report.categories,
            [("图片".to_owned(), 11), ("文档".to_owned(), 3)]
        );
        assert_eq!(report.children.len(), 3);
        assert!(report.children[0].is_dir);
        assert_eq!(report.children[0].path, root.join("一"));
        assert_eq!(report.children[0].bytes, 8);
        assert!(!report.children[1].is_dir);
        assert_eq!(report.children[2].path, root.join("empty"));
        assert_eq!(report.children[2].bytes, 0);
        assert_eq!(report.largest[1].path, root.join("一/sub/x.JPG"));
        assert_eq!(fs::read(root.join("一/y.txt")).unwrap(), b"abc");
    }

    #[test]
    fn truncates_rankings_only_and_checks_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        for size in 1..=110 {
            fs::write(dir.path().join(size.to_string()), vec![0; size]).unwrap();
        }
        let cancel = Cancel::default();
        let report = scan(dir.path(), &cancel).unwrap();
        assert_eq!((report.files, report.bytes), (110, 6105));
        assert_eq!(report.children.len(), 100);
        assert_eq!(report.children[99].bytes, 11);
        assert_eq!(report.largest.len(), 20);
        assert_eq!(report.largest[19].bytes, 91);
        assert!(scan(&dir.path().join("1"), &cancel).is_err());
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(scan(dir.path(), &cancel).unwrap_err(), "已取消");
    }

    #[cfg(unix)]
    #[test]
    fn skips_links_to_external_directories_and_files() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("inside");
        fs::create_dir(&root).unwrap();
        let file = dir.path().join("outside");
        fs::write(&file, b"not counted").unwrap();
        symlink(dir.path(), root.join("cycle")).unwrap();
        symlink(&file, root.join("link")).unwrap();
        let report = scan(&root, &Cancel::default()).unwrap();
        assert_eq!((report.files, report.bytes, report.skipped), (0, 0, 2));
        assert!(report.children.is_empty());
        assert!(scan(&root.join("cycle"), &Cancel::default()).is_err());
        assert!(scan(&root.join("cycle/"), &Cancel::default()).is_err());
    }
}
