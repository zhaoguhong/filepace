//! A comparison is a read-only snapshot of one level. A user can explicitly
//! authorize a separate copy using row indices, never lossy display names.
use super::*;
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    io::Read,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DifferenceKind {
    Left,
    Right,
    Changed,
    Same,
    Folder,
    Unchecked,
}

struct Item {
    info: ConflictInfo,
    snapshot: Option<Snapshot>,
    folder: bool,
}

pub struct Difference {
    name: OsString,
    sides: [Option<Item>; 2],
    kind: DifferenceKind,
}

impl Difference {
    pub fn name(&self) -> &OsStr {
        &self.name
    }

    pub fn kind(&self) -> DifferenceKind {
        self.kind
    }

    pub fn info(&self, side: usize) -> Option<&ConflictInfo> {
        self.sides.get(side)?.as_ref().map(|v| &v.info)
    }

    pub fn can_copy(&self, from: usize) -> bool {
        let Some(Some(source)) = self.sides.get(from) else {
            return false;
        };
        if self.name.to_str().is_none() || source.snapshot.is_none() {
            return false;
        }
        match self.kind {
            DifferenceKind::Left | DifferenceKind::Right => true,
            DifferenceKind::Changed => self.sides.iter().all(|s| {
                s.as_ref()
                    .is_some_and(|item| item.info.size.is_some() && item.snapshot.is_some())
            }),
            _ => false,
        }
    }
}

pub struct Comparison {
    roots: [Directory; 2],
    rows: Vec<Difference>,
    content: bool,
}

fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("已取消对比".into())
    } else {
        Ok(())
    }
}

fn inspect(path: &Path) -> Item {
    let metadata = path.symlink_metadata().ok();
    let snapshot = metadata
        .as_ref()
        .filter(|meta| !is_link(meta) && (meta.is_file() || meta.is_dir()))
        .and_then(|meta| Snapshot::at(path, meta).ok());
    let info = metadata
        .as_ref()
        .map(ConflictInfo::from_metadata)
        .unwrap_or(ConflictInfo {
            kind: "无法读取",
            size: None,
            modified: None,
        });
    let folder = metadata.is_some_and(|meta| meta.is_dir() && !is_link(&meta));
    Item {
        snapshot,
        info,
        folder,
    }
}

/// Compare the bytes of the original files in bounded chunks. Keep metadata
/// changes during the scan out of the "same" category.
pub(super) fn equal_contents(
    files: [(&Path, &Snapshot); 2],
    size: u64,
    cancel: &AtomicBool,
    scratch: &mut [u8],
) -> Option<bool> {
    compare_bytes(files, size, || cancel.load(Ordering::Relaxed), scratch)
}

pub(super) fn compare_bytes(
    files: [(&Path, &Snapshot); 2],
    size: u64,
    mut cancelled: impl FnMut() -> bool,
    scratch: &mut [u8],
) -> Option<bool> {
    if scratch.len() < 2 || cancelled() {
        return None;
    }
    let open = |(path, snapshot): (&Path, &Snapshot)| {
        let meta = path.symlink_metadata().ok()?;
        if is_placeholder(&meta) || meta.len() != size {
            return None;
        }
        let file = open_regular_file(path, false).ok()?;
        let actual = Snapshot::from_file(&file, &file.metadata().ok()?).ok()?;
        (actual == *snapshot).then_some(file)
    };
    let mut left = open(files[0])?;
    let mut right = open(files[1])?;
    let (x, y) = scratch.split_at_mut(scratch.len() / 2);
    let mut remaining = size;
    let mut same = true;
    while remaining > 0 {
        if cancelled() {
            return None;
        }
        let n = remaining.min(x.len() as u64) as usize;
        left.read_exact(&mut x[..n]).ok()?;
        right.read_exact(&mut y[..n]).ok()?;
        if x[..n] != y[..n] {
            same = false;
            break;
        }
        remaining -= n as u64;
    }
    files
        .iter()
        .all(|(path, snapshot)| snapshot.matches(path))
        .then_some(same)
}

fn compare_pair(
    roots: &[Directory; 2],
    name: &OsStr,
    a: &Item,
    b: &Item,
    cancel: &AtomicBool,
    scratch: &mut [u8],
) -> Option<bool> {
    equal_contents(
        [
            (&roots[0].path.join(name), a.snapshot.as_ref()?),
            (&roots[1].path.join(name), b.snapshot.as_ref()?),
        ],
        a.info.size?,
        cancel,
        scratch,
    )
}

impl Comparison {
    /// Same-named directories are explicitly marked as unexamined inside.
    /// Link entries, unreadable items and special files cannot become inputs
    /// to a copy. No file list is silently truncated.
    pub fn read(
        left: &Path,
        right: &Path,
        content: bool,
        cancel: &AtomicBool,
    ) -> Result<Self, String> {
        check(cancel)?;
        let directory = |path: &Path| Directory::at(&canonical(path)?).map_err(|e| e.to_string());
        let roots = [directory(left)?, directory(right)?];
        if roots[0].path == roots[1].path {
            return Err("两栏指向同一目录，请在其中一栏打开另一个文件夹".into());
        }
        // Keep only the name and presence bits until we emit each result.
        // Snapshots and metadata then live solely in the final row buffer.
        let mut entries = BTreeMap::<OsString, [bool; 2]>::new();
        for (side, root) in roots.iter().enumerate() {
            for entry in fs::read_dir(&root.path)
                .map_err(|e| format!("无法读取 {}：{e}", root.path.display()))?
            {
                check(cancel)?;
                let entry = entry.map_err(|e| e.to_string())?;
                entries.entry(entry.file_name()).or_default()[side] = true;
            }
        }
        let mut rows = Vec::with_capacity(entries.len());
        let mut scratch = vec![0; if content { 256 * 1024 } else { 0 }];
        use DifferenceKind::*;
        for (name, present) in entries {
            check(cancel)?;
            let sides = std::array::from_fn(|side| {
                present[side].then(|| inspect(&roots[side].path.join(&name)))
            });
            let kind = match &sides {
                _ if sides.iter().flatten().any(|item| item.snapshot.is_none())
                    || name.to_str().is_none() =>
                {
                    Unchecked
                }
                [Some(_), None] => Left,
                [None, Some(_)] => Right,
                [Some(a), Some(b)] if a.folder && b.folder => Folder,
                [Some(a), Some(b)] if a.folder != b.folder || a.info.size != b.info.size => Changed,
                [Some(a), Some(b)] if content => {
                    match compare_pair(&roots, &name, a, b, cancel, &mut scratch) {
                        Some(true) => Same,
                        Some(false) => Changed,
                        None => Unchecked,
                    }
                }
                [Some(a), Some(b)] if a.info.modified.is_none() || b.info.modified.is_none() => {
                    Unchecked
                }
                [Some(a), Some(b)] if a.info.modified == b.info.modified => Same,
                [Some(_), Some(_)] => Changed,
                _ => Unchecked,
            };
            rows.push(Difference { name, sides, kind });
        }
        check(cancel)?;
        roots[0].check()?;
        roots[1].check()?;
        Ok(Self {
            roots,
            rows,
            content,
        })
    }

    pub fn rows(&self) -> &[Difference] {
        &self.rows
    }
    pub fn by_content(&self) -> bool {
        self.content
    }
    pub fn root(&self, side: usize) -> &Path {
        &self.roots[side].path
    }

    pub fn path(&self, i: usize, side: usize) -> Option<PathBuf> {
        let row = self.rows.get(i)?;
        row.info(side)?;
        Some(self.root(side).join(row.name()))
    }
}

impl Engine {
    /// Call only on explicit confirmation. Verify the whole selection at the
    /// head of the queue, then check each target again during its own commit.
    pub fn copy_compared(
        &self,
        report: Arc<Comparison>,
        from: usize,
        rows: Vec<usize>,
    ) -> Result<String, String> {
        if from > 1 || rows.is_empty() {
            return Err("请先选择复制方向和差异项目".into());
        }
        let current = strpath(report.root(from));
        self.prepare("copy", current, move |state, id| {
            let check = || check_cancelled(state, id);
            let mut paths = Vec::with_capacity(rows.len());
            let mut destinations = HashMap::with_capacity(rows.len());
            for &i in &rows {
                check()?;
                let row = report
                    .rows
                    .get(i)
                    .filter(|row| row.can_copy(from))
                    .ok_or("选中项不支持从该侧复制")?;
                paths.push(report.root(from).join(&row.name));
                let dst = report.root(1 - from).join(&row.name);
                let snapshot = row.sides[1 - from]
                    .as_ref()
                    .and_then(|item| item.snapshot.clone());
                if destinations.insert(dst, snapshot).is_some() {
                    return Err("请勿重复提交同一个差异项目".into());
                }
            }
            let mut plan =
                TransferPlan::prepare(state, id, &paths, Some(report.root(1 - from)), true)?;
            report.roots[0].check()?;
            report.roots[1].check()?;
            if plan.items.len() != rows.len() {
                return Err("选择范围已变化，请重新对比".into());
            }
            for (index, ((source, _), i)) in plan.items.iter().zip(rows).enumerate() {
                check()?;
                if report.rows[i].sides[from]
                    .as_ref()
                    .and_then(|item| item.snapshot.as_ref())
                    != Some(&source.snapshot)
                {
                    update(state, id, |task| task.failed_check(index));
                    return Err(format!(
                        "对比后源项目已变更，请重新对比：{}",
                        source.path.display()
                    ));
                }
            }
            plan.reviewed = Some(destinations);
            Ok(Box::new(move |state, id, execution| {
                if let Some(folder) = plan.folder.as_ref() {
                    folder.check()?;
                }
                for (index, (source, target)) in plan.items.iter().enumerate() {
                    execution.checkpoint(id)?;
                    source.check_transferable().inspect_err(|_| {
                        update(state, id, |task| task.failed_check(index));
                    })?;
                    let target = target.as_ref().ok_or("复制目标无效")?;
                    let expected = plan
                        .reviewed
                        .as_ref()
                        .and_then(|map| map.get(target))
                        .ok_or("未核对的复制目标")?;
                    let same = match expected {
                        None => missing(target).map_err(|e| e.to_string())?,
                        Some(snapshot) => snapshot.matches(target),
                    };
                    if !same {
                        update(state, id, |task| task.failed_check(index));
                        return Err(format!(
                            "对比后目标已变更，请重新对比：{}",
                            target.display()
                        ));
                    }
                }
                execute_transfer_plan(state, id, "copy", plan, &mut || execution.checkpoint(id))
            }))
        })
    }
}
