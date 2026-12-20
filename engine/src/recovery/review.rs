//! Startup notices are evidence of intent only. Read directory metadata
//! on request. Only an explicit content comparison opens a pair of payloads.
use super::{open_regular_file, Record, Snapshot, Source};
use crate::{fs_safety, Directory, Engine};
use std::{
    io::ErrorKind,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryState {
    File(u64),
    Folder,
    Link,
    Placeholder,
    Missing,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct RecoveryLocation {
    pub path: PathBuf,
    pub state: RecoveryState,
}

#[derive(Debug, Clone)]
pub struct RecoveryItem {
    row: usize,
    comparable: Option<Arc<Comparable>>,
    pub source: Option<RecoveryLocation>,
    pub target: RecoveryLocation,
}

#[derive(Debug)]
pub struct RecoveryPage {
    pub phase: String,
    pub stage: Option<RecoveryLocation>,
    pub backup: Option<RecoveryLocation>,
    pub items: Vec<RecoveryItem>,
}

impl Record {
    pub(super) fn load(path: &Path, stem: &str, folder: &Directory) -> Option<(Source, Self)> {
        let source = Source::at(path.to_owned()).ok()?;
        if !source.regular_file() || source.parent_identity() != *folder.identity() {
            return None;
        }
        let file = open_regular_file(path, false).ok()?;
        let meta = file.metadata().ok()?;
        if fs_safety::is_placeholder(&meta)
            || Snapshot::from_file(&file, &meta).ok()? != source.snapshot
        {
            return None;
        }
        let record: Self = serde_json::from_reader(std::io::BufReader::new(file)).ok()?;
        source.check().ok()?;
        let valid = |p: &PathBuf| {
            p.is_absolute()
                && !p
                    .components()
                    .any(|part| matches!(part, Component::ParentDir))
        };
        if record.id != stem
            || (!record.copies.is_empty() && !record.renames.is_empty())
            || (record.direct_moves
                && (!record.moving
                    || record.renames.is_empty()
                    || record.source.is_some()
                    || record.stage.is_some()
                    || record.backup.is_some()
                    || record.renames.iter().any(|(from, to)| {
                        to.parent() != Some(record.target.as_path())
                            || from.file_name() != to.file_name()
                            || from == to
                    })))
            || !valid(&record.target)
            || !record
                .source
                .iter()
                .chain(&record.stage)
                .chain(&record.backup)
                .all(valid)
            || !record
                .copies
                .iter()
                .chain(&record.renames)
                .all(|(a, b)| valid(a) && valid(b))
        {
            return None;
        }
        Some((source, record))
    }

    pub(super) fn count(&self) -> usize {
        self.copies.len().max(self.renames.len()).max(1)
    }

    fn item(&self, i: usize) -> (Option<&Path>, &Path) {
        if let Some((source, target)) = self.copies.get(i).or_else(|| self.renames.get(i)) {
            (Some(source), target)
        } else {
            (self.source.as_deref(), &self.target)
        }
    }
}

#[derive(Debug)]
struct Comparable {
    size: u64,
    snapshots: [Snapshot; 2],
}

impl RecoveryItem {
    /// Position in the original journal, independent of filters.
    pub fn row(&self) -> usize {
        self.row
    }

    pub fn can_compare(&self) -> bool {
        self.comparable.is_some()
    }
}

// Preserve only paired local files' identities. Never follow a link or
// materialize an online-only file just to offer the comparison button.
struct Observation {
    source: Option<RecoveryState>,
    target: RecoveryState,
    comparable: Option<Arc<Comparable>>,
}

fn observe(path: &Path, cancel: &AtomicBool) -> Result<(RecoveryState, Option<Snapshot>), String> {
    use RecoveryState::*;
    if cancel.load(Ordering::Relaxed) {
        return Err(crate::TASK_CANCELLED.into());
    }
    let state = match fs_safety::check_ancestors(path).and_then(|_| path.symlink_metadata()) {
        Ok(meta) if fs_safety::is_link(&meta) => Link,
        Ok(meta) if fs_safety::is_placeholder(&meta) => Placeholder,
        Ok(meta) if meta.is_dir() => Folder,
        Ok(meta) if meta.is_file() => {
            return Ok((File(meta.len()), Snapshot::at(path, &meta).ok()))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Missing,
        _ => Unknown,
    };
    Ok((state, None))
}

impl Observation {
    fn read(record: &Record, row: usize, cancel: &AtomicBool) -> Result<Self, String> {
        let (from, to) = record.item(row);
        let (source, a) = match from {
            Some(path) => {
                let (state, snapshot) = observe(path, cancel)?;
                (Some(state), snapshot)
            }
            None => (None, None),
        };
        let (target, b) = observe(to, cancel)?;
        let comparable = match (source, target, a, b) {
            (Some(RecoveryState::File(size)), RecoveryState::File(n), Some(a), Some(b))
                if size == n =>
            {
                Some(Arc::new(Comparable {
                    size,
                    snapshots: [a, b],
                }))
            }
            _ => None,
        };
        Ok(Self {
            source,
            target,
            comparable,
        })
    }

    fn item(&self, record: &Record, row: usize) -> RecoveryItem {
        let (from, to) = record.item(row);
        RecoveryItem {
            row,
            comparable: self.comparable.clone(),
            source: from.zip(self.source).map(|(path, state)| RecoveryLocation {
                path: path.to_owned(),
                state,
            }),
            target: RecoveryLocation {
                path: to.to_owned(),
                state: self.target,
            },
        }
    }
}

impl RecoveryLocation {
    fn inspect(path: &Path, cancel: &AtomicBool) -> Result<Self, String> {
        Ok(Self {
            path: path.to_owned(),
            state: observe(path, cancel)?.0,
        })
    }
}

impl Engine {
    fn read_interruption<T>(
        &self,
        id: &str,
        cancel: &AtomicBool,
        inspect: impl FnOnce(Arc<Record>) -> Result<T, String>,
    ) -> Result<T, String> {
        let (journal, record) = self
            .0
            .recovery
            .notices
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or("恢复记录不存在或无法安全核对")?;
        let verify = || {
            if cancel.load(Ordering::Relaxed) {
                return Err(crate::TASK_CANCELLED.to_owned());
            }
            journal
                .check()
                .map_err(|_| "恢复记录已变更，请重新打开 Filepace 核对。".to_owned())
        };
        verify()?;
        let result = inspect(record)?;
        verify()?;
        Ok(result)
    }

    /// Call on a worker after the user opens a recovery notice. A present
    /// path never establishes which version, if any, reached its destination.
    pub fn inspect_recovery(
        &self,
        id: &str,
        offset: usize,
        limit: usize,
        cancel: &AtomicBool,
    ) -> Result<RecoveryPage, String> {
        self.read_interruption(id, cancel, |record| {
            let inspect = |p: &Path| RecoveryLocation::inspect(p, cancel);
            let mut items = Vec::new();
            for i in (offset..record.count()).take(limit.min(100)) {
                items.push(Observation::read(&record, i, cancel)?.item(&record, i));
            }
            let page = RecoveryPage {
                phase: record.phase.clone(),
                stage: record.stage.as_deref().map(inspect).transpose()?,
                backup: record.backup.as_deref().map(inspect).transpose()?,
                items,
            };
            Ok(page)
        })
    }

    /// A single read-only snapshot for filtering. A cancelled or changed
    /// journal never returns a partial set of results.
    pub fn inspect_all_recovery(
        &self,
        id: &str,
        cancel: &AtomicBool,
    ) -> Result<RecoveryOverview, String> {
        self.read_interruption(id, cancel, |record| {
            let location = |path: &Path| RecoveryLocation::inspect(path, cancel);
            let mut views: [Vec<usize>; 5] = Default::default();
            let mut entries = Vec::with_capacity(record.count());
            for i in 0..record.count() {
                let item = Observation::read(&record, i, cancel)?;
                let group = RecoveryGroup::classify(item.source, item.target);
                views[group as usize].push(i);
                entries.push(item);
            }
            Ok(RecoveryOverview {
                entries,
                views,
                stage: record.stage.as_deref().map(location).transpose()?,
                backup: record.backup.as_deref().map(location).transpose()?,
                record,
            })
        })
    }

    /// Compare only the inspected pair. The journal supplies both paths and
    /// the inspection binds them to the files the user saw before clicking.
    pub fn compare_recovery(
        &self,
        id: &str,
        item: &RecoveryItem,
        cancel: &AtomicBool,
    ) -> Result<bool, String> {
        const CHANGED: &str = "文件已变更或无法读取，请重新检查位置。";
        self.read_interruption(id, cancel, |record| {
            let pair = item
                .comparable
                .as_ref()
                .ok_or("只能对比两处大小相同的本地普通文件。")?;
            if item.row >= record.count() {
                return Err(CHANGED.into());
            }
            let (from, to) = record.item(item.row);
            let from = from.ok_or(CHANGED)?;
            if item.source.as_ref().map(|a| a.path.as_path()) != Some(from)
                || item.target.path != to
            {
                return Err(CHANGED.into());
            }
            let check_paths = || {
                for path in [from, to] {
                    fs_safety::check_ancestors(path).map_err(|_| CHANGED)?;
                }
                Ok::<_, String>(())
            };
            check_paths()?;
            let result = crate::comparison::equal_contents(
                [(from, &pair.snapshots[0]), (to, &pair.snapshots[1])],
                pair.size,
                cancel,
                &mut vec![0; 128 * 1024],
            );
            if cancel.load(Ordering::Relaxed) {
                return Err(crate::TASK_CANCELLED.into());
            }
            check_paths()?;
            result.ok_or_else(|| CHANGED.to_owned())
        })
    }

    /// An unverified JSON file is never deleted, even if the user hides its
    /// notification. A later launch can inspect it again.
    pub fn hide_unverified_recovery(&self, id: &str) -> Result<(), String> {
        let mut tasks = self.0.tasks.lock().unwrap();
        if !id.starts_with("recovery-") || tasks.get(id).is_none_or(|t| t.recovery_count != 0) {
            return Err("只能暂时隐藏无法核实的恢复记录".into());
        }
        tasks.remove(id);
        self.0.touch();
        Ok(())
    }
}

/// Only locations seen during this scan, never a claim about file contents
/// or a transfer outcome. Links and placeholders require separate review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryGroup {
    SourceOnly,
    TargetOnly,
    Both,
    Neither,
    Uncertain,
}

impl RecoveryGroup {
    fn classify(from: Option<RecoveryState>, to: RecoveryState) -> Self {
        use RecoveryState::*;
        match (from, to) {
            (Some(File(_) | Folder), Missing) => Self::SourceOnly,
            (Some(Missing), File(_) | Folder) => Self::TargetOnly,
            (Some(File(_) | Folder), File(_) | Folder) => Self::Both,
            (Some(Missing), Missing) => Self::Neither,
            _ => Self::Uncertain,
        }
    }
}

/// The immutable journal owns paths. Only materialize the displayed page.
pub struct RecoveryOverview {
    record: Arc<Record>,
    entries: Vec<Observation>,
    views: [Vec<usize>; 5],
    stage: Option<RecoveryLocation>,
    backup: Option<RecoveryLocation>,
}

impl RecoveryOverview {
    pub fn count(&self, group: Option<RecoveryGroup>) -> usize {
        group.map_or(self.entries.len(), |g| self.views[g as usize].len())
    }

    pub fn page(&self, group: Option<RecoveryGroup>, offset: usize, limit: usize) -> RecoveryPage {
        let items = (offset..self.count(group))
            .take(limit.min(100))
            .map(|slot| {
                let i = group.map_or(slot, |g| self.views[g as usize][slot]);
                self.entries[i].item(&self.record, i)
            })
            .collect();
        RecoveryPage {
            phase: self.record.phase.clone(),
            stage: self.stage.clone(),
            backup: self.backup.clone(),
            items,
        }
    }
}
