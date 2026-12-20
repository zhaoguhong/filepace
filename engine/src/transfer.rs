use std::{
    fs::{self, Metadata},
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[cfg(not(windows))]
use std::io::{Read, Write};

#[cfg(not(windows))]
use crate::open_regular_file;

use crate::{
    check_cancelled,
    fs_safety::{is_link, rename_exclusive, Directory, Identity, Snapshot},
    resolve_conflict, strpath,
    undo::Change,
    update, FileChange, Shared,
};

// A best-effort metadata scan gives copy jobs a denominator without reading
// file contents. Unknown or unsupported entries leave the total unknown; the
// normal transfer still performs all its own safety checks and error reporting.
pub(crate) fn total_copy_bytes<'a>(
    sources: impl IntoIterator<Item = &'a Source>,
    mut cancelled: impl FnMut() -> bool,
) -> Option<u64> {
    let mut bytes = 0u64;
    let mut entries = 0usize;
    let started = Instant::now();
    let mut exhausted = || {
        entries += 1;
        cancelled() || entries > 250_000 || started.elapsed() >= Duration::from_secs(2)
    };
    for source in sources {
        if exhausted() || is_link(&source.metadata) {
            return None;
        }
        // A selected file's size is already part of its snapshot. A changed
        // file will fail the normal commit checks and invalidate the total.
        if source.metadata.is_file() {
            bytes = bytes.checked_add(source.metadata.len())?;
            continue;
        }
        if !source.metadata.is_dir() || source.check().is_err() {
            return None;
        }
        let root = crate::fs_safety::entry_path(&source.path).ok()?;
        for entry in walkdir::WalkDir::new(root)
            .follow_links(false)
            .follow_root_links(false)
        {
            let entry = entry.ok()?;
            if entry.depth() != 0 && exhausted() {
                return None;
            }
            crate::fs_safety::check_ancestors(entry.path()).ok()?;
            let metadata = entry.path().symlink_metadata().ok()?;
            if is_link(&metadata) {
                return None;
            }
            if metadata.is_file() {
                bytes = bytes.checked_add(metadata.len())?;
            } else if !metadata.is_dir() {
                return None;
            }
        }
    }
    Some(bytes)
}

#[derive(Clone)]
pub(crate) struct Source {
    pub(crate) path: PathBuf,
    parent: Directory,
    pub(crate) snapshot: Snapshot,
    metadata: Metadata,
}

impl Source {
    pub(crate) fn regular_file(&self) -> bool {
        self.metadata.is_file() && !is_link(&self.metadata)
    }

    pub(crate) fn matches_selection(&self, current: &Self) -> bool {
        self.path == current.path && self.snapshot == current.snapshot
    }

    pub(crate) fn identity(&self) -> &Identity {
        &self.snapshot.identity
    }

    pub(crate) fn parent_identity(&self) -> Identity {
        self.parent.identity().clone()
    }

    pub(crate) fn at(path: PathBuf) -> Result<Self, String> {
        let parent = Directory::parent(&path).map_err(|error| error.to_string())?;
        let metadata = path.symlink_metadata().map_err(|error| error.to_string())?;
        let snapshot = Snapshot::at(&path, &metadata).map_err(|error| error.to_string())?;
        Ok(Self {
            path,
            parent,
            snapshot,
            metadata,
        })
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        self.parent.check()?;
        if self.snapshot.matches(&self.path) {
            Ok(())
        } else {
            Err(format!("源项目已变更：{}", self.path.display()))
        }
    }

    pub(crate) fn check_transferable(&self) -> Result<(), String> {
        self.check()?;
        if is_link(&self.metadata) {
            return Err(format!("暂不传输链接：{}", self.path.display()));
        }
        Ok(())
    }

    fn remove(&self) -> Result<(), String> {
        if self.metadata.is_dir() {
            self.parent.check()?;
            if Identity::at(&self.path).as_ref().ok() != Some(&self.snapshot.identity) {
                return Err(format!("源文件夹已变更：{}", self.path.display()));
            }
            fs::remove_dir(&self.path)
        } else {
            self.check()?;
            fs::remove_file(&self.path)
        }
        .map_err(|error| format!("目标已提交，无法移除源项目：{error}"))
    }
}

// Keep the old item in a private sibling directory until the staged item
// commits. A failed rollback leaves the old item at the reported backup path.
pub(crate) fn commit_staged(
    stage: &Path,
    target: &Path,
    parent: &Directory,
    replace: Option<&Snapshot>,
    shared: &Shared,
    id: &str,
) -> Result<(), String> {
    let mut recovery = shared
        .recovery
        .begin(id, None, target, Some(stage), false, "准备传输")?;
    commit_with_recovery_using_trash(
        stage,
        target,
        parent,
        replace,
        &mut Transfer::new(shared, id, false),
        &mut recovery,
        |backup| crate::trash_item(shared, backup, target),
    )?;
    recovery.finish()
}

fn replaced_destination(shared: &Shared, id: &str, target: &Path, trashed: bool) {
    update(shared, id, |task| {
        task.file_changes.push(FileChange {
            from: strpath(target),
            to: None,
            kind: if trashed { "trash" } else { "move" }.into(),
        });
    });
}

// Once the old target has entered this directory it can be the only copy.
// Never let TempDir recursively delete it, even when a commit unwinds.
struct BackupDirectory {
    directory: Directory,
    _protected: crate::fs_safety::ProtectedPath,
}

impl BackupDirectory {
    fn new(parent: &Directory) -> Result<Self, String> {
        parent.check()?;
        let path = tempfile::Builder::new()
            .prefix(".filepace-replaced-")
            .tempdir_in(&parent.path)
            .map_err(|error| error.to_string())?
            .keep();
        let protected = crate::fs_safety::protect_mutation_path(&path);
        let directory = Directory::at(&path).map_err(|e| e.to_string())?;
        Ok(Self {
            directory,
            _protected: protected,
        })
    }

    fn verify(&self, backup: &Path, original: &Snapshot) -> Result<(), String> {
        self.directory.check()?;
        if !original.matches(backup) {
            return Err(format!("旧目标备份已变更，请核对：{}", backup.display()));
        }
        Ok(())
    }
}

impl Drop for BackupDirectory {
    fn drop(&mut self) {
        if self.directory.check().is_ok() {
            let _ = fs::remove_dir(&self.directory.path);
        }
    }
}

fn commit_with_recovery_using_trash(
    stage: &Path,
    target: &Path,
    parent: &Directory,
    replace: Option<&Snapshot>,
    transfer: &mut Transfer<'_>,
    recovery: &mut crate::recovery::Guard,
    trash_backup: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Snapshot, String> {
    let (shared, id) = (transfer.shared, transfer.id);
    parent.check()?;
    check_cancelled(shared, id)?;
    let staged = snapshot_at(stage)?;
    let Some(expected) = replace else {
        recovery.phase("准备提交目标")?;
        parent.check()?;
        check_cancelled(shared, id)?;
        if !staged.matches(stage) {
            return Err("暂存项目已变更，保留源项目".into());
        }
        transfer.commit_started = true;
        rename_exclusive(stage, target).map_err(|error| error.to_string())?;
        transfer.target_committed = true;
        recovery.retain();
        let published = staged
            .after_rename(target)
            .ok_or("目标在提交时已变更，请核对两处")?;
        crate::recovery::sync_directory(&parent.path)?;
        return Ok(published);
    };
    if !expected.matches(target) {
        return Err("目标在确认期间已变更，请重试".into());
    }
    let backup_dir = BackupDirectory::new(parent)?;
    let backup = backup_dir
        .directory
        .path
        .join(target.file_name().ok_or("目标名称无效")?);
    recovery.backup(&backup)?;
    parent.check()?;
    backup_dir.directory.check()?;
    check_cancelled(shared, id)?;
    if !staged.matches(stage) {
        return Err("暂存项目已变更，保留源项目".into());
    }
    if !expected.matches(target) {
        return Err("目标在确认期间已变更，请重试".into());
    }
    // A changed conflict target above this boundary is still safe to
    // retry. Once the backup rename starts, require manual review.
    transfer.commit_started = true;
    rename_exclusive(target, &backup).map_err(|error| error.to_string())?;
    recovery.retain();
    let Some(parked) = expected.after_rename(&backup) else {
        replaced_destination(shared, id, target, false);
        return Err(format!(
            "旧目标在替换时已变更，未继续提交。请核对：{}",
            backup.display()
        ));
    };
    let result = parent.check().and_then(|()| {
        backup_dir.verify(&backup, &parked)?;
        rename_exclusive(stage, target).map_err(|error| error.to_string())
    });
    if let Err(error) = result {
        if parent.check().is_ok()
            && backup_dir.verify(&backup, &parked).is_ok()
            && rename_exclusive(&backup, target).is_ok()
        {
            recovery.finish()?;
            return Err(format!("无法提交目标，已恢复原目标：{error}"));
        }
        replaced_destination(shared, id, target, false);
        return Err(format!(
            "无法提交目标。原目标保存在 {}：{error}",
            backup.display()
        ));
    }
    transfer.target_committed = true;
    let Some(published) = staged.after_rename(target) else {
        replaced_destination(shared, id, target, false);
        return Err(format!(
            "目标在提交时已变更。旧目标保存在 {}",
            backup.display()
        ));
    };
    if let Err(error) = crate::recovery::sync_directory(&parent.path)
        .and_then(|_| backup_dir.verify(&backup, &parked))
    {
        replaced_destination(shared, id, target, false);
        return Err(error);
    }
    match trash_backup(&backup) {
        Ok(()) => {
            replaced_destination(shared, id, target, true);
            update(shared, id, |task| task.replaced += 1);
        }
        Err(error) => {
            replaced_destination(shared, id, target, false);
            return Err(format!(
                "目标已提交。旧目标保存在 {}：{error}",
                backup.display()
            ));
        }
    }
    Ok(published)
}

// Only the flushes overlap. Staging, checkpoints, conflict handling and
// publication stay on the task thread. A group covers at most 16 files of
// 1 MiB each and fits evenly into the recovery manifest's 64 item batch.
// Join every flush before any commit.
#[cfg(target_os = "macos")]
pub(crate) const FLUSH_GROUP: usize = 16;

#[cfg(target_os = "macos")]
struct PendingFlush {
    file: fs::File,
    snapshot: Snapshot,
}

#[cfg(target_os = "macos")]
impl PendingFlush {
    fn new(file: fs::File) -> Result<Self, String> {
        // Capture this write before preparing the next one can pause the job.
        let snapshot = file
            .metadata()
            .and_then(|meta| Snapshot::from_file(&file, &meta))
            .map_err(|err| err.to_string())?;
        Ok(Self { file, snapshot })
    }
}

#[cfg(target_os = "macos")]
fn flush_group(files: Vec<Result<PendingFlush, String>>) -> Vec<Result<Snapshot, String>> {
    debug_assert!(files.len() <= FLUSH_GROUP);
    std::thread::scope(|scope| {
        let workers = files
            .into_iter()
            .map(|file| {
                let PendingFlush { file, snapshot } = file?;
                std::thread::Builder::new()
                    .spawn_scoped(scope, move || {
                        file.sync_all()
                            .map(|()| snapshot)
                            .map_err(|err| err.to_string())
                    })
                    .map_err(|err| err.to_string())
            })
            .collect::<Vec<_>>();
        workers
            .into_iter()
            .map(|worker| worker?.join().map_err(|_| "暂存文件同步失败".to_owned())?)
            .collect()
    })
}

// Only plain, small, non-replacing copies may share an intent. The durable
// manifest lists every possible destination before the first exclusive rename.
struct CopyBatch {
    #[cfg(target_os = "macos")]
    prepared: std::collections::HashMap<usize, Result<Snapshot, String>>,
    stage: StagingDirectory,
    recovery: crate::recovery::Guard,
    parent: Directory,
}

struct StagingDirectory {
    temporary: tempfile::TempDir,
    directory: Directory,
    _protected: crate::fs_safety::ProtectedPath,
}

impl StagingDirectory {
    fn new(parent: &Directory) -> Result<Self, String> {
        parent.check()?;
        let temporary = tempfile::Builder::new()
            .prefix(".filepace-stage-")
            .tempdir_in(&parent.path)
            .map_err(|error| error.to_string())?;
        let protected = crate::fs_safety::protect_mutation_path(temporary.path());
        let directory = Directory::at(temporary.path()).map_err(|error| error.to_string())?;
        Ok(Self {
            temporary,
            directory,
            _protected: protected,
        })
    }
}

impl Drop for StagingDirectory {
    fn drop(&mut self) {
        if self.directory.check().is_err() {
            self.temporary.disable_cleanup(true);
        }
    }
}

mod direct;

pub(crate) struct Transfer<'a> {
    batch: Option<CopyBatch>,
    direct: Option<Box<direct::MoveBatch>>,
    shared: &'a Shared,
    id: &'a str,
    moving: bool,
    buffer: Vec<u8>,
    pub(crate) journal: Vec<Change>,
    // The actual top-level path chosen by conflict resolution, before commit.
    pub(crate) resolved_target: Option<PathBuf>,
    // Remains true if a later flush, trash handoff or source removal failed.
    pub(crate) target_committed: bool,
    published_changes: usize,
    // Never retry an ambiguous failure after touching the destination.
    commit_started: bool,
    checkpoint: Option<&'a mut dyn FnMut() -> Result<(), String>>,
}

impl<'a> Transfer<'a> {
    pub(crate) fn new(shared: &'a Shared, id: &'a str, moving: bool) -> Self {
        Self {
            shared,
            id,
            moving,
            batch: None,
            direct: None,
            buffer: Vec::new(),
            journal: Vec::new(),
            resolved_target: None,
            target_committed: false,
            published_changes: 0,
            commit_started: false,
            checkpoint: None,
        }
    }

    // Return the size of the run, including a single ordinary operation at a
    // conflict. The next item can then start a new run immediately.
    pub(crate) fn begin_batch(
        &mut self,
        items: &[(Source, Option<PathBuf>)],
        parent: &Directory,
    ) -> Result<usize, String> {
        if items.len() < 2 {
            return Ok(items.len());
        }
        if self.moving {
            if let Some((batch, count)) =
                direct::MoveBatch::start(self.shared, self.id, items, parent)
            {
                self.direct = Some(Box::new(batch));
                return Ok(count);
            }
            return Ok(1);
        }
        if parent.check().is_err() {
            return Ok(1);
        }
        let mut copies = Vec::with_capacity(items.len());
        for (source, target) in items {
            let Some(target) = target else { break };
            if !source.regular_file()
                || source.metadata.len() > 1024 * 1024
                || *target == source.path
                || !crate::fs_safety::missing(target).unwrap_or(false)
            {
                break;
            }
            copies.push((source.path.clone(), target.clone()));
        }
        let count = copies.len();
        if count < 2 {
            return Ok(1);
        }
        let stage = StagingDirectory::new(parent)?;
        let recovery = self.shared.recovery.begin_copies(
            self.id,
            &parent.path,
            &stage.directory.path,
            copies,
        )?;
        self.batch = Some(CopyBatch {
            #[cfg(target_os = "macos")]
            prepared: Default::default(),
            stage,
            recovery,
            parent: parent.clone(),
        });
        Ok(count)
    }

    // Only pre-stage items covered by the existing durable copy manifest.
    // run() still revalidates each source and resolves any new conflict.
    #[cfg(target_os = "macos")]
    pub(crate) fn prepare_copies(&mut self, items: &[(Source, Option<PathBuf>)]) {
        let Some(batch) = &self.batch else { return };
        let stage = batch.stage.directory.clone();
        let parent = batch.parent.clone();
        let mut indices = Vec::new();
        let mut files = Vec::new();
        for (source, target) in items.iter().take(FLUSH_GROUP) {
            let Some(target) = target else { break };
            let Some(index) = self
                .batch
                .as_ref()
                .unwrap()
                .recovery
                .copy_index(&source.path, target)
            else {
                break;
            };
            if self.checkpoint().is_err()
                || parent.check().is_err()
                || stage.check().is_err()
                || source.check_transferable().is_err()
                || crate::fs_safety::ensure_mutation_path(&source.path).is_err()
                || crate::fs_safety::ensure_mutation_path(target).is_err()
                || !crate::fs_safety::missing(target).unwrap_or(false)
            {
                break;
            }
            indices.push(index);
            files.push(
                self.write_payload(source, &stage.path.join(index.to_string()))
                    .and_then(PendingFlush::new),
            );
        }
        self.batch
            .as_mut()
            .unwrap()
            .prepared
            .extend(indices.into_iter().zip(flush_group(files)));
    }

    pub(crate) fn finish_batch(&mut self) -> Result<(), String> {
        if let Some(batch) = self.direct.take() {
            batch.finish()?;
        }
        if let Some(mut batch) = self.batch.take() {
            if batch.recovery.committed() {
                batch.parent.check()?;
                crate::recovery::sync_directory(&batch.parent.path)?;
            }
            batch.recovery.finish()?;
        }
        Ok(())
    }

    pub(crate) fn set_checkpoint(&mut self, checkpoint: &'a mut dyn FnMut() -> Result<(), String>) {
        self.checkpoint = Some(checkpoint);
    }

    pub(crate) fn flush_changes(&mut self) {
        let changes = crate::moved_file_changes(&self.journal[self.published_changes..]);
        self.published_changes = self.journal.len();
        if !changes.is_empty() {
            update(self.shared, self.id, |task| {
                task.file_changes.extend(changes)
            });
        }
    }

    pub(crate) fn checkpoint(&mut self) -> Result<(), String> {
        if self.checkpoint.is_some() {
            // Publish before the scheduler can release the mutation lock.
            // Without a scheduler hook, callers (including undo) own journal
            // publication and must not receive an implicit duplicate batch.
            self.flush_changes();
            if let Some(checkpoint) = self.checkpoint.as_mut() {
                checkpoint()?;
            }
        }
        self.check_cancelled()
    }

    fn check_cancelled(&self) -> Result<(), String> {
        check_cancelled(self.shared, self.id)
    }

    // A rewrite can fit within a single filesystem clock tick, even when
    // the change time is available. Check the published bytes before
    // removing a staged move's source. Direct renames do not copy data.
    fn verify_move(
        &mut self,
        source: &Source,
        target: &Path,
        published: &Snapshot,
    ) -> Result<(), String> {
        source.check_transferable()?;
        crate::fs_safety::check_ancestors(target).map_err(|e| e.to_string())?;
        let (shared, id) = (self.shared, self.id);
        update(shared, id, |task| {
            task.current = strpath(&source.path);
            task.phase = "核对移动后的文件内容".into();
        });
        if self.buffer.is_empty() {
            self.buffer.resize(1024 * 1024, 0);
        }
        let equal = crate::comparison::compare_bytes(
            [(&source.path, &source.snapshot), (target, published)],
            source.metadata.len(),
            || crate::cancelled(shared, id),
            &mut self.buffer,
        );
        self.check_cancelled()?;
        if equal != Some(true) {
            return Err(format!(
                "无法确认目标与源文件内容相同，已保留源文件：{}",
                target.display()
            ));
        }
        Ok(())
    }

    // A new target seen as absent during comparison must still be absent.
    // Never silently merge a folder that appeared while the task was queued.
    pub(crate) fn copy_reviewed(
        &mut self,
        source: &Source,
        target: &Path,
        parent: &Directory,
        expected: Option<&Snapshot>,
    ) -> Result<(), String> {
        self.checkpoint()?;
        parent.check()?;
        source.check_transferable()?;
        crate::fs_safety::ensure_mutation_path(&source.path)?;
        crate::fs_safety::ensure_mutation_path(target)?;
        let (target, replace) = if let Some(expected) = expected {
            match crate::resolve_existing(
                self.shared,
                self.id,
                Some(&source.path),
                target.to_owned(),
                Some(expected),
            )? {
                None => return Ok(()),
                Some(result) => result,
            }
        } else {
            if !crate::missing(target).map_err(|error| error.to_string())? {
                return Err(format!(
                    "目标位置已新增同名项目，请重新对比：{}",
                    target.display()
                ));
            }
            (target.to_owned(), None)
        };
        crate::fs_safety::ensure_mutation_path(&target)?;
        self.resolved_target = Some(target.clone());
        self.stage(source, &target, parent, replace.as_ref())
    }

    pub(crate) fn duplicate(&mut self, source: &Source, parent: &Directory) -> Result<(), String> {
        self.checkpoint()?;
        parent.check()?;
        source.check_transferable()?;
        crate::fs_safety::ensure_mutation_path(&source.path)?;
        let target = crate::unique_target(&source.path, source.metadata.is_dir())?;
        crate::fs_safety::ensure_mutation_path(&target)?;
        // Do not merge with a folder or offer replacement if the name is
        // unexpectedly taken while the copy runs.
        self.resolved_target = Some(target.clone());
        self.stage(source, &target, parent, None)?;
        self.record_copy(&target);
        Ok(())
    }

    fn record_copy(&self, target: &Path) {
        if !self.moving {
            update(self.shared, self.id, |t| {
                t.output.get_or_insert_with(|| target.to_owned());
            });
        }
    }

    pub(crate) fn retryable_file(&self, source: &Source) -> bool {
        self.before_commit() && source.regular_file() && source.check_transferable().is_ok()
    }

    pub(crate) fn before_commit(&self) -> bool {
        !self.commit_started && !self.target_committed
    }

    pub(crate) fn run(
        &mut self,
        source: &Source,
        target: &Path,
        parent: &Directory,
    ) -> Result<bool, String> {
        self.commit_started = false;
        self.checkpoint()?;
        crate::fs_safety::ensure_mutation_path(&source.path)?;
        crate::fs_safety::ensure_mutation_path(target)?;
        source.check_transferable()?;
        parent.check()?;
        update(self.shared, self.id, |task| {
            task.current = strpath(&source.path);
            task.current_bytes = 0;
            task.current_total_bytes = None;
            task.phase = "准备传输".into();
        });

        if source.metadata.is_dir() {
            match Directory::at(target) {
                Ok(directory) => {
                    let result = self.merge(source, &directory);
                    self.resolved_target = None;
                    return result;
                }
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) if error.kind() == ErrorKind::Other => {}
                Err(error) => return Err(error.to_string()),
            }
        }

        // A conflict can appear after the manifest was written. Finish the
        // prior run before waiting for a choice which may change the target.
        if (self.direct.is_some() || self.batch.is_some())
            && !crate::fs_safety::missing(target).unwrap_or(false)
        {
            self.finish_batch()?;
        }
        let Some((target, replace)) =
            resolve_conflict(self.shared, self.id, Some(&source.path), target.to_owned())?
        else {
            return Ok(false);
        };
        self.resolved_target = Some(target.clone());
        source.check()?;
        parent.check()?;
        self.check_cancelled()?;
        if self.moving && replace.is_none() && self.try_direct(source, &target, parent)? {
            return Ok(true);
        }
        self.stage(source, &target, parent, replace.as_ref())?;
        self.record_copy(&target);
        Ok(true)
    }

    fn merge(&mut self, source: &Source, target: &Directory) -> Result<bool, String> {
        let source_directory = Directory::at(&source.path).map_err(|error| error.to_string())?;
        source.check()?;
        target.check()?;
        let mut all = true;
        let mut empty = true;
        for entry in fs::read_dir(&source.path).map_err(|error| error.to_string())? {
            empty = false;
            self.checkpoint()?;
            source_directory.check()?;
            let entry = entry.map_err(|error| error.to_string())?;
            let planned = target.path.join(entry.file_name());
            let prior_commit = std::mem::take(&mut self.target_committed);
            self.resolved_target = None;
            let before = self
                .shared
                .tasks
                .lock()
                .unwrap()
                .get(self.id)
                .map(crate::TaskState::progress)
                .unwrap_or_default();
            let result =
                Source::at(entry.path()).and_then(|child| self.run(&child, &planned, target));
            let cancelled = result.as_ref().err().map(String::as_str)
                == Some(crate::TASK_CANCELLED)
                && crate::cancelled(self.shared, self.id);
            all &= matches!(result, Ok(true));
            let mut row = crate::TransferItem::new(
                entry.path(),
                self.resolved_target.take().or(Some(planned)),
            );
            update(self.shared, self.id, |task| {
                if let Some(error) = result.err().filter(|_| !cancelled) {
                    task.errors.push(crate::transfer_results::item_error(
                        &row.source.to_string_lossy(),
                        &error,
                    ));
                }
                row.finish(before, task.progress(), self.target_committed, cancelled);
                task.results_mut().merged.push(row);
            });
            self.target_committed |= prior_commit;
            if cancelled {
                return Err(crate::TASK_CANCELLED.into());
            }
        }
        if self.moving && all {
            target.check()?;
            source.remove()?;
            // A nonempty merge already counts the children. An empty
            // directory has no child to account for its actual removal.
            self.journal.push(Change::RemovedDirectory {
                original: source.identity().clone(),
                original_parent: source.parent_identity(),
                permissions: source.metadata.permissions(),
                from: source.path.clone(),
                to: target.path.clone(),
                counted: empty,
            });
            if empty {
                update(self.shared, self.id, |task| task.completed += 1);
            }
        }
        Ok(all)
    }

    pub(crate) fn stage(
        &mut self,
        source: &Source,
        target: &Path,
        parent: &Directory,
        replace: Option<&Snapshot>,
    ) -> Result<(), String> {
        let shared = self.shared;
        self.stage_using_trash(source, target, parent, replace, |backup| {
            crate::trash_item(shared, backup, target)
        })
    }

    fn stage_using_trash(
        &mut self,
        source: &Source,
        target: &Path,
        parent: &Directory,
        replace: Option<&Snapshot>,
        trash_backup: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        self.checkpoint()?;
        source.check_transferable()?;
        parent.check()?;
        if let Some((batch, index)) =
            self.batch
                .as_ref()
                .filter(|_| replace.is_none())
                .and_then(|batch| {
                    batch
                        .recovery
                        .copy_index(&source.path, target)
                        .map(|index| (batch, index))
                })
        {
            let stage = batch.stage.directory.clone();
            stage.check()?;
            let payload = stage.path.join(index.to_string());
            #[cfg(target_os = "macos")]
            let prepared = self.batch.as_mut().unwrap().prepared.remove(&index);
            #[cfg(not(target_os = "macos"))]
            let prepared: Option<Result<Snapshot, String>> = None;
            if let Some(snapshot) = prepared {
                if !snapshot?.matches(&payload) {
                    return Err("暂存文件已变更，保留源项目".into());
                }
            } else {
                self.copy_file(source, &payload)?;
            }
            self.batch.as_ref().unwrap().recovery.check()?;
            source.check()?;
            stage.check()?;
            parent.check()?;
            self.check_cancelled()?;
            self.commit_started = true;
            rename_exclusive(&payload, target).map_err(|error| error.to_string())?;
            self.target_committed = true;
            self.batch.as_mut().unwrap().recovery.retain();
            update(self.shared, self.id, |task| task.completed += 1);
            return Ok(());
        }
        let stage = StagingDirectory::new(parent)?;
        let payload = stage.directory.path.join("item");
        let mut recovery = self.shared.recovery.begin(
            self.id,
            Some(&source.path),
            target,
            Some(&payload),
            self.moving,
            "复制到暂存位置，源项目保留",
        )?;
        if !source.metadata.is_dir() {
            self.copy_file(source, &payload)?;
            source.check()?;
            stage.directory.check()?;
            update(self.shared, self.id, |task| task.phase = "提交目标".into());
            let published = commit_with_recovery_using_trash(
                &payload,
                target,
                parent,
                replace,
                self,
                &mut recovery,
                trash_backup,
            )?;
            recovery.phase("目标已提交，准备核对并完成源项目处理")?;
            if self.moving {
                parent.check()?;
                self.verify_move(source, target, &published)?;
                parent.check()?;
                source.remove()?;
                self.journal.push(Change::Moved {
                    original_parent: source.parent_identity(),
                    from: source.path.clone(),
                    to: target.to_owned(),
                    identity: published.identity,
                });
            }
            update(self.shared, self.id, |task| task.completed += 1);
            recovery.finish()?;
            return Ok(());
        }

        let mut children = Vec::new();
        update(self.shared, self.id, |task| {
            task.phase = "扫描文件夹".into()
        });
        for entry in walkdir::WalkDir::new(&source.path)
            .follow_links(false)
            .follow_root_links(false)
            .min_depth(1)
        {
            self.checkpoint()?;
            let entry = entry.map_err(|error| error.to_string())?;
            let relative = entry
                .path()
                .strip_prefix(&source.path)
                .map_err(|error| error.to_string())?;
            children.push((Source::at(entry.path().to_owned())?, relative.to_owned()));
        }
        source.check()?;
        stage.directory.check()?;
        fs::create_dir(&payload).map_err(|error| error.to_string())?;
        let staged_root = Directory::at(&payload).map_err(|error| error.to_string())?;
        let mut committed = Vec::with_capacity(children.len());
        #[cfg(target_os = "macos")]
        let mut pending = Vec::new();
        for (child, relative) in &children {
            self.checkpoint()?;
            staged_root.check()?;
            update(self.shared, self.id, |task| {
                task.current = strpath(&child.path);
                task.current_bytes = 0;
                task.current_total_bytes = None;
                task.phase = "准备传输".into();
            });
            child.check_transferable()?;
            let staged = payload.join(relative);
            if child.metadata.is_dir() {
                fs::create_dir(&staged).map_err(|error| error.to_string())?;
            } else {
                #[cfg(target_os = "macos")]
                if !self.moving && child.metadata.len() <= 1024 * 1024 {
                    let file = PendingFlush::new(self.write_payload(child, &staged)?)?;
                    committed.push(file.snapshot.clone());
                    pending.push(Ok(file));
                    if pending.len() == FLUSH_GROUP {
                        for result in flush_group(std::mem::take(&mut pending)) {
                            result?;
                        }
                    }
                    continue;
                }
                self.copy_file(child, &staged)?;
            }
            // A later file can pause the whole folder transfer. Bind each
            // completed payload before yielding, not just before publication.
            committed.push(snapshot_at(&staged)?);
        }
        #[cfg(target_os = "macos")]
        for result in flush_group(pending) {
            result?;
        }
        stage.directory.check()?;
        staged_root.check()?;
        for (index, (child, relative)) in children.iter().enumerate().rev() {
            self.check_cancelled()?;
            child.check()?;
            let staged = payload.join(relative);
            if child.metadata.is_dir() {
                if Identity::at(&staged).ok().as_ref() != Some(&committed[index].identity) {
                    return Err("暂存目录已变更，保留源项目".into());
                }
                preserve_metadata(child, &staged)?;
                if self.moving {
                    committed[index] = snapshot_at(&staged)?;
                }
            } else if !committed[index].matches(&staged) {
                return Err("暂存文件已变更，保留源项目".into());
            }
        }
        preserve_metadata(source, &payload)?;
        source.check()?;

        update(self.shared, self.id, |task| task.phase = "提交目标".into());
        let root_snapshot = commit_with_recovery_using_trash(
            &payload,
            target,
            parent,
            replace,
            self,
            &mut recovery,
            trash_backup,
        )?;
        recovery.phase("目标目录已提交，准备核对并完成源项目处理")?;
        if !self.moving {
            update(self.shared, self.id, |task| {
                task.completed += children.len() as u64 + 1
            });
            recovery.finish()?;
            return Ok(());
        }
        parent.check()?;
        if !root_snapshot.matches(target) {
            return Err("目标目录在提交后已变更，保留源项目".into());
        }
        // An interrupted copy with no source removals must not create an
        // undo entry that deletes empty destination folders.
        let mut created = vec![Change::MadeDirectory {
            path: target.to_owned(),
            identity: root_snapshot.identity,
        }];
        for ((child, relative), identity) in children.iter().zip(&committed) {
            if child.metadata.is_dir() {
                created.push(Change::MadeDirectory {
                    path: target.join(relative),
                    identity: identity.identity.clone(),
                });
            }
        }
        for ((child, relative), identity) in children.into_iter().zip(committed).rev() {
            self.check_cancelled()?;
            let to = target.join(relative);
            // Renaming the top-level folder did not rename its children.
            // Preserve their original change-time check as well.
            if child.regular_file() {
                self.verify_move(&child, &to, &identity)?;
            } else if !identity.matches(&to) {
                return Err(format!("目标已变更，保留剩余源项目：{}", to.display()));
            }
            child.remove()?;
            self.journal.append(&mut created);
            update(self.shared, self.id, |task| task.completed += 1);
            self.journal.push(if child.metadata.is_dir() {
                Change::RemovedDirectory {
                    original: child.identity().clone(),
                    original_parent: child.parent_identity(),
                    permissions: child.metadata.permissions(),
                    from: child.path,
                    to,
                    counted: true,
                }
            } else {
                Change::Moved {
                    original_parent: child.parent_identity(),
                    from: child.path,
                    to,
                    identity: identity.identity,
                }
            });
        }
        source.remove()?;
        self.journal.append(&mut created);
        update(self.shared, self.id, |task| task.completed += 1);
        self.journal.push(Change::RemovedDirectory {
            original: source.identity().clone(),
            original_parent: source.parent_identity(),
            permissions: source.metadata.permissions(),
            from: source.path.clone(),
            to: target.to_owned(),
            counted: true,
        });
        recovery.finish()?;
        Ok(())
    }

    #[cfg(windows)]
    fn copy_file(&mut self, source: &Source, path: &Path) -> Result<(), String> {
        use std::{ffi::c_void, os::windows::fs::OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::{
            CopyFileExW, COPY_FILE_COPY_SYMLINK, COPY_FILE_FAIL_IF_EXISTS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, PROGRESS_CANCEL, PROGRESS_CONTINUE,
        };
        // Deny source replacement and writing while the native pathname-based
        // copier is using it. Its read-only handle also verifies our snapshot.
        let input = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&source.path)
            .map_err(|error| error.to_string())?;
        let metadata = input.metadata().map_err(|error| error.to_string())?;
        if is_link(&metadata)
            || !metadata.is_file()
            || Snapshot::from_file(&input, &metadata).map_err(|error| error.to_string())?
                != source.snapshot
        {
            return Err(format!("源项目已变更：{}", source.path.display()));
        }
        struct Progress<'a, 'b> {
            shared: &'a Shared,
            id: &'a str,
            bytes: u64,
            checkpoint: &'a mut Option<&'b mut dyn FnMut() -> Result<(), String>>,
        }
        unsafe extern "system" fn progress(
            _total: i64,
            transferred: i64,
            _stream_size: i64,
            _stream_transferred: i64,
            _stream_number: u32,
            _reason: u32,
            _source: *mut c_void,
            _target: *mut c_void,
            data: *const c_void,
        ) -> u32 {
            // No Rust unwind may cross the Windows callback boundary.
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let context = unsafe { &mut *(data as *mut Progress<'_, '_>) };
                // Account for the completed native chunk before a checkpoint:
                // Windows may report the entire payload in one final callback.
                // A pause must expose those bytes and may still stop before commit.
                let bytes = transferred.max(0) as u64;
                let delta = bytes.saturating_sub(context.bytes);
                context.bytes = bytes;
                update(context.shared, context.id, |task| {
                    task.advance_transfer(delta)
                });
                if context
                    .checkpoint
                    .as_mut()
                    .is_some_and(|checkpoint| checkpoint().is_err())
                    || crate::cancelled(context.shared, context.id)
                {
                    return PROGRESS_CANCEL;
                }
                PROGRESS_CONTINUE
            }))
            .unwrap_or(PROGRESS_CANCEL)
        }
        self.check_cancelled()?;
        update(self.shared, self.id, |task| {
            task.begin_transfer(&source.path, metadata.len());
        });
        let from = crate::fs_safety::wide_path(&source.path).map_err(|error| error.to_string())?;
        let to = crate::fs_safety::wide_path(path).map_err(|error| error.to_string())?;
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_SPARSE_FILE;
        let flags = COPY_FILE_FAIL_IF_EXISTS | COPY_FILE_COPY_SYMLINK;
        let mut context = Progress {
            shared: self.shared,
            id: self.id,
            bytes: 0,
            checkpoint: &mut self.checkpoint,
        };
        let result = unsafe {
            CopyFileExW(
                from.as_ptr(),
                to.as_ptr(),
                Some(progress),
                &mut context as *mut _ as *const c_void,
                std::ptr::null_mut(),
                flags,
            )
        };
        if result == 0 {
            let error = std::io::Error::last_os_error();
            self.check_cancelled()?;
            return Err(error.to_string());
        }
        source.check()?;
        self.check_cancelled()?;
        // Keep native streams/attributes, then reconstruct holes explicitly:
        // CopyFileExW does not accept COPY_FILE_ENABLE_SPARSE_COPY.
        let copied = path.symlink_metadata().map_err(|error| error.to_string())?;
        if is_link(&copied) {
            return Err("源项目在复制期间已变更，保留源项目".into());
        }
        if copied.len() != metadata.len() {
            return Err("暂存文件长度不符，保留源项目".into());
        }
        let readonly = copied.permissions().readonly();
        if readonly {
            clear_readonly(path, copied.permissions()).map_err(|error| error.to_string())?;
        }
        let flush = (|| -> Result<(), String> {
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
                .map_err(|error| error.to_string())?;
            if metadata.file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE != 0 {
                crate::windows_sparse::restore(&input, &file, metadata.len(), || {
                    self.check_cancelled()
                })?;
                source.check()?;
                source_times(&metadata)
                    .and_then(|times| file.set_times(times))
                    .map_err(|error| error.to_string())?;
            }
            file.sync_all().map_err(|error| error.to_string())
        })();
        let restore =
            fs::set_permissions(path, copied.permissions()).map_err(|error| error.to_string());
        flush?;
        restore?;
        Ok(())
    }

    #[cfg(not(windows))]
    fn copy_file(&mut self, source: &Source, path: &Path) -> Result<(), String> {
        self.write_payload(source, path)?
            .sync_all()
            .map_err(|error| error.to_string())
    }

    #[cfg(not(windows))]
    fn write_payload(&mut self, source: &Source, path: &Path) -> Result<fs::File, String> {
        let mut input = open_regular_file(&source.path, false)?;
        let metadata = input.metadata().map_err(|error| error.to_string())?;
        let opened = Snapshot::from_file(&input, &metadata).map_err(|error| error.to_string())?;
        if opened != source.snapshot {
            return Err(format!("源项目已变更：{}", source.path.display()));
        }
        #[cfg(target_os = "macos")]
        if try_clone_sparse(&input, &metadata, path)? {
            let cloned = snapshot_at(path)?;
            update(self.shared, self.id, |task| {
                task.begin_transfer(&source.path, metadata.len());
                task.advance_transfer(metadata.len());
            });
            self.checkpoint()?;
            source.check()?;
            if !cloned.matches(path) {
                return Err("暂存文件已变更，保留源项目".into());
            }
            let output = open_regular_file(path, false)?;
            if output.metadata().map_err(|e| e.to_string())?.len() != metadata.len() {
                return Err("克隆文件长度不符，保留源项目".into());
            }
            preserve_metadata(source, path)?;
            return Ok(output);
        }
        let mut output = fs::File::create_new(path).map_err(|error| error.to_string())?;
        let mut written = 0u64;
        update(self.shared, self.id, |task| {
            task.begin_transfer(&source.path, metadata.len());
        });
        if self.buffer.is_empty() {
            self.buffer.resize(1024 * 1024, 0);
        }
        loop {
            // A truncated stage can keep its inode and the open writer's old
            // offset. Resuming into that hole would silently lose source bytes.
            let before = output.metadata().map_err(|error| error.to_string())?;
            let staged =
                Snapshot::from_file(&output, &before).map_err(|error| error.to_string())?;
            self.checkpoint()?;
            if before.len() != written || !staged.matches(path) {
                return Err("暂存文件在暂停期间已变更，保留源项目".into());
            }
            let size = input
                .read(&mut self.buffer)
                .map_err(|error| error.to_string())?;
            if size == 0 {
                break;
            }
            output
                .write_all(&self.buffer[..size])
                .map_err(|error| error.to_string())?;
            written += size as u64;
            update(self.shared, self.id, |task| {
                task.advance_transfer(size as u64)
            });
        }
        if written != metadata.len() {
            return Err("暂存文件长度不符，保留源项目".into());
        }
        source.check()?;
        preserve_metadata(source, path)?;
        Ok(output)
    }
}

#[cfg(windows)]
#[allow(
    clippy::permissions_set_readonly_false,
    reason = "On Windows this only clears the READONLY attribute; Unix mode bits do not apply."
)]
fn clear_readonly(path: &Path, mut permissions: fs::Permissions) -> std::io::Result<()> {
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions)
}

#[cfg(target_os = "macos")]
fn try_clone_sparse(input: &fs::File, metadata: &Metadata, path: &Path) -> Result<bool, String> {
    use std::{
        ffi::CString,
        os::{
            fd::AsRawFd,
            unix::{ffi::OsStrExt, fs::MetadataExt},
        },
    };
    if metadata.blocks().saturating_mul(512) >= metadata.len() {
        return Ok(false);
    }
    // Darwin <sys/clonefile.h>. Clone the already verified descriptor. The
    // kernel requires a new destination, as does create_new on fallback.
    const CLONE_NOOWNERCOPY: u32 = 0x0002;
    const CLONE_ACL: u32 = 0x0004;
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    Ok(unsafe {
        libc::fclonefileat(
            input.as_raw_fd(),
            libc::AT_FDCWD,
            path.as_ptr(),
            CLONE_NOOWNERCOPY | CLONE_ACL,
        )
    } == 0)
}

fn snapshot_at(path: &Path) -> Result<Snapshot, String> {
    path.symlink_metadata()
        .and_then(|metadata| Snapshot::at(path, &metadata))
        .map_err(|error| error.to_string())
}

fn source_times(metadata: &Metadata) -> std::io::Result<fs::FileTimes> {
    Ok(fs::FileTimes::new()
        .set_accessed(metadata.accessed()?)
        .set_modified(metadata.modified()?))
}

fn preserve_metadata(source: &Source, path: &Path) -> Result<(), String> {
    let metadata = &source.metadata;
    source_times(metadata)
        .and_then(|times| fs::set_times_nofollow(path, times))
        .map_err(|error| error.to_string())?;
    #[cfg(target_os = "macos")]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let from =
            CString::new(source.path.as_os_str().as_bytes()).map_err(|error| error.to_string())?;
        let to = CString::new(path.as_os_str().as_bytes()).map_err(|error| error.to_string())?;
        let flags = libc::COPYFILE_ACL | libc::COPYFILE_XATTR | libc::COPYFILE_NOFOLLOW;
        if unsafe { libc::copyfile(from.as_ptr(), to.as_ptr(), std::ptr::null_mut(), flags) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    for name in xattr::list(&source.path).map_err(|error| error.to_string())? {
        if let Some(value) = xattr::get(&source.path, &name).map_err(|error| error.to_string())? {
            xattr::set(path, &name, &value).map_err(|error| error.to_string())?;
        }
    }
    fs::set_permissions(path, metadata.permissions()).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{act_on_task, Action, TaskState};
    use std::time::{Duration, Instant};

    fn setup() -> (tempfile::TempDir, Shared) {
        let state = Shared::default();
        state
            .tasks
            .lock()
            .unwrap()
            .insert("task".into(), TaskState::default());
        (tempfile::tempdir().unwrap(), state)
    }

    #[test]
    fn checkpoint_without_scheduler_keeps_journal_publication_with_the_caller() {
        let (fixture, state) = setup();
        let source_path = fixture.path().join("source.txt");
        let target = fixture.path().join("target.txt");
        fs::write(&source_path, b"original moved bytes").unwrap();
        let source = Source::at(source_path.clone()).unwrap();
        let parent = Directory::parent(&target).unwrap();
        let mut operation = Transfer::new(&state, "task", true);
        assert!(operation.run(&source, &target, &parent).unwrap());
        assert_eq!(operation.journal.len(), 1);
        assert!(!source_path.exists());
        assert_eq!(fs::read(&target).unwrap(), b"original moved bytes");
        // Exercise the boundary deterministically instead of relying on the
        // platform's read_dir ordering to visit another entry after the move.
        operation.checkpoint().unwrap();
        assert!(state.tasks.lock().unwrap()["task"].file_changes.is_empty());
        update(&state, "task", |task| {
            task.file_changes
                .extend(crate::moved_file_changes(&operation.journal));
        });
        let tasks = state.tasks.lock().unwrap();
        let changes = &tasks["task"].file_changes;
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].from, strpath(&source_path));
        assert_eq!(changes[0].to, Some(strpath(&target)));
    }

    fn wait_for_conflict(state: &Shared) -> String {
        let limit = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(conflict) = state.tasks.lock().unwrap()["task"].conflict.clone() {
                return conflict.id;
            }
            if Instant::now() >= limit {
                let _ = act_on_task(state, "task", Action::Cancel);
                // Also unblock a worker which reaches the conflict after the deadline.
                update(state, "task", |task| task.cancelled = true);
                state.task_wake.notify_all();
                panic!("the transfer did not reach the conflict");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn refuses_a_replaced_source_during_conflict() {
        let (fixture, state) = setup();
        let source_path = fixture.path().join("source.txt");
        let original = fixture.path().join("original.txt");
        let target = fixture.path().join("target.txt");
        fs::write(&source_path, b"selected").unwrap();
        fs::write(&target, b"existing").unwrap();
        let source = Source::at(source_path.clone()).unwrap();
        let parent = Directory::parent(&target).unwrap();
        std::thread::scope(|scope| {
            let worker =
                scope.spawn(|| Transfer::new(&state, "task", true).run(&source, &target, &parent));
            let conflict = wait_for_conflict(&state);
            let swap = fs::rename(&source_path, &original)
                .and_then(|()| fs::write(&source_path, b"different file"));
            assert!(act_on_task(
                &state,
                "task",
                Action::Resolve("stale", crate::Decision::Replace, true)
            )
            .is_err());
            act_on_task(
                &state,
                "task",
                Action::Resolve(&conflict, crate::Decision::KeepBoth, false),
            )
            .unwrap();
            swap.unwrap();
            assert!(worker.join().unwrap().unwrap_err().contains("源项目已变更"));
        });
        assert_eq!(fs::read(original).unwrap(), b"selected");
        assert_eq!(fs::read(source_path).unwrap(), b"different file");
        assert_eq!(fs::read(target).unwrap(), b"existing");
        assert!(!fixture.path().join("target (2).txt").exists());
        assert!(state.tasks.lock().unwrap()["task"].policy.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn staged_move_preserves_the_source_on_interrupted_or_truncated_write() {
        for truncate in [false, true] {
            let (fixture, state) = setup();
            let root = dunce::canonicalize(fixture.path()).unwrap();
            let from = root.join("source.jpg");
            let to = root.join("target.jpg");
            let bytes = vec![47; 2 * 1024 * 1024];
            fs::write(&from, &bytes).unwrap();
            let source = Source::at(from.clone()).unwrap();
            let mut injected = false;
            let mut interrupt = || {
                if !injected && state.tasks.lock().unwrap()["task"].bytes > 0 {
                    injected = true;
                    if !truncate {
                        return Err("simulated write failure".to_owned());
                    }
                    assert_eq!(state.tasks.lock().unwrap()["task"].bytes, 1024 * 1024);
                    // The writer retains its old offset and would leave a hole.
                    fs::write(staging_path(&root).join("item"), b"").unwrap();
                }
                Ok(())
            };
            let mut operation = Transfer::new(&state, "task", true);
            operation.set_checkpoint(&mut interrupt);
            let result = operation.stage(&source, &to, &Directory::at(&root).unwrap(), None);
            assert!(result.is_err(), "truncate={truncate}");
            assert!(operation.journal.is_empty());
            assert!(!operation.target_committed);
            assert!(operation.retryable_file(&source));
            drop(operation);
            assert!(injected);
            assert_eq!(state.tasks.lock().unwrap()["task"].completed, 0);
            assert_eq!(fs::read(&from).unwrap(), bytes);
            assert!(!to.exists());
            assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        }
    }

    #[test]
    fn staged_move_counts_only_removed_sources_if_a_child_changes_after_commit() {
        let (fixture, state) = setup();
        let root = dunce::canonicalize(fixture.path()).unwrap();
        let from = root.join("source");
        let to = root.join("target");
        let old = root.join("test-trash");
        fs::create_dir_all(from.join("nested")).unwrap();
        fs::write(from.join("nested/photo.jpg"), b"source").unwrap();
        fs::write(&to, b"old target").unwrap();
        let mut operation = Transfer::new(&state, "task", true);
        let result = operation.stage_using_trash(
            &Source::at(from.clone()).unwrap(),
            &to,
            &Directory::at(&root).unwrap(),
            Some(&snapshot_at(&to).unwrap()),
            |backup| {
                fs::rename(backup, &old).unwrap();
                fs::write(from.join("nested/photo.jpg"), b"edited source").unwrap();
                Ok(())
            },
        );
        assert!(result.unwrap_err().contains("源项目已变更"));
        assert!(operation.target_committed);
        assert!(
            operation.journal.is_empty(),
            "no source moved, nothing to undo"
        );
        assert_eq!(
            fs::read(from.join("nested/photo.jpg")).unwrap(),
            b"edited source"
        );
        assert_eq!(fs::read(to.join("nested/photo.jpg")).unwrap(), b"source");
        assert_eq!(fs::read(&old).unwrap(), b"old target");
        let tasks = state.tasks.lock().unwrap();
        assert_eq!((tasks["task"].completed, tasks["task"].replaced), (0, 1));
    }

    #[test]
    fn an_empty_merge_cannot_remove_the_source_after_a_destination_swap() {
        let (fixture, state) = setup();
        let root = dunce::canonicalize(fixture.path()).unwrap();
        let from = root.join("empty");
        let to = root.join("target");
        fs::create_dir(&from).unwrap();
        fs::create_dir(&to).unwrap();
        let source = Source::at(from.clone()).unwrap();
        let target = Directory::at(&to).unwrap();
        fs::rename(&to, root.join("original")).unwrap();
        fs::create_dir(&to).unwrap();
        let mut op = Transfer::new(&state, "task", true);
        assert!(op.merge(&source, &target).is_err());
        assert!(op.journal.is_empty());
        assert_eq!(state.tasks.lock().unwrap()["task"].completed, 0);
        for dir in [from, to, root.join("original")] {
            assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn staged_folder_rechecks_earlier_files_when_resuming_copy_and_move() {
        for moving in [true, false] {
            changed_staged_child(moving);
        }
    }

    #[cfg(unix)]
    fn changed_staged_child(moving: bool) {
        let (fixture, state) = setup();
        let root = dunce::canonicalize(fixture.path()).unwrap();
        let from = root.join("source");
        let to = root.join("target");
        fs::create_dir(&from).unwrap();
        for name in ["a.jpg", "b.jpg"] {
            fs::write(from.join(name), name).unwrap();
        }
        let mut injected = false;
        let mut modify = || {
            let task = state.tasks.lock().unwrap()["task"].snapshot();
            if !injected && task.bytes > 0 && task.current_bytes == 0 {
                let stage = staging_path(&root);
                let earlier = fs::read_dir(stage.join("item"))
                    .unwrap()
                    .flatten()
                    .find(|e| e.metadata().unwrap().len() != 0)
                    .unwrap();
                fs::write(earlier.path(), b"edited during pause").unwrap();
                injected = true;
            }
            Ok(())
        };
        let mut operation = Transfer::new(&state, "task", moving);
        operation.set_checkpoint(&mut modify);
        let result = operation.stage(
            &Source::at(from.clone()).unwrap(),
            &to,
            &Directory::at(&root).unwrap(),
            None,
        );
        drop(operation);
        assert!(injected);
        assert!(result.is_err());
        assert!(!to.exists());
        for name in ["a.jpg", "b.jpg"] {
            assert_eq!(fs::read(from.join(name)).unwrap(), name.as_bytes());
        }
    }

    #[cfg(unix)]
    fn staging_path(root: &Path) -> PathBuf {
        fs::read_dir(root)
            .unwrap()
            .flatten()
            .find(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".filepace-stage-")
            })
            .unwrap()
            .path()
    }

    #[cfg(unix)]
    #[test]
    fn staged_move_never_cleans_up_a_replaced_work_directory() {
        let (fixture, state) = setup();
        let root = dunce::canonicalize(fixture.path()).unwrap();
        let from = root.join("source");
        let to = root.join("target");
        fs::write(&from, b"source").unwrap();
        let mut replace = || {
            if state.tasks.lock().unwrap()["task"].bytes > 0 {
                let stage = staging_path(&root);
                fs::rename(&stage, root.join("original-stage")).unwrap();
                fs::create_dir(&stage).unwrap();
                fs::write(stage.join("unrelated.jpg"), b"unrelated").unwrap();
            }
            Ok(())
        };
        let mut operation = Transfer::new(&state, "task", true);
        operation.set_checkpoint(&mut replace);
        let result = operation.stage(
            &Source::at(from.clone()).unwrap(),
            &to,
            &Directory::at(&root).unwrap(),
            None,
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&from).unwrap(), b"source");
        assert!(!to.exists());
        assert_eq!(
            fs::read(staging_path(&root).join("unrelated.jpg")).unwrap(),
            b"unrelated"
        );
    }

    #[test]
    fn replace_checks_the_reviewed_file_and_undo_leaves_the_old_one_in_trash() {
        for swap in [false, true] {
            let (fixture, state) = setup();
            let root = dunce::canonicalize(fixture.path()).unwrap();
            let from = root.join("source.jpg");
            let to = root.join("target.jpg");
            let old = root.join("reviewed.jpg");
            let trash = root.join("test-trash");
            fs::write(&from, b"source").unwrap();
            fs::write(&to, b"target").unwrap();
            let modified = to.metadata().unwrap().modified().unwrap();
            let source = Source::at(from.clone()).unwrap();
            let parent = Directory::at(&root).unwrap();
            let mut operation = Transfer::new(&state, "task", true);
            let (actual, expected) = std::thread::scope(|scope| {
                let worker =
                    scope.spawn(|| resolve_conflict(&state, "task", Some(&from), to.clone()));
                let conflict = wait_for_conflict(&state);
                let edit = if swap {
                    fs::rename(&to, &old)
                        .and_then(|()| fs::write(&to, b"newest"))
                        .and_then(|()| {
                            fs::OpenOptions::new()
                                .write(true)
                                .open(&to)?
                                .set_modified(modified)
                        })
                } else {
                    Ok(())
                };
                act_on_task(
                    &state,
                    "task",
                    Action::Resolve(&conflict, crate::Decision::Replace, false),
                )
                .unwrap();
                edit.unwrap();
                worker.join().unwrap().unwrap().expect("replacement target")
            });
            let result = operation.stage_using_trash(
                &source,
                &actual,
                &parent,
                expected.as_ref(),
                |backup| fs::rename(backup, &trash).map_err(|error| error.to_string()),
            );
            let task = state.tasks.lock().unwrap()["task"].snapshot();
            if swap {
                assert!(result.unwrap_err().contains("目标在确认期间已变更"));
                assert!(operation.retryable_file(&source));
                assert!(!operation.target_committed);
                assert!(operation.journal.is_empty());
                assert_eq!((task.completed, task.replaced), (0, 0));
                assert!(!trash.exists());
                assert_eq!(fs::read(&old).unwrap(), b"target");
                assert_eq!(fs::read(&to).unwrap(), b"newest");
                assert_eq!(fs::read(&from).unwrap(), b"source");
                continue;
            }
            result.unwrap();
            assert!(operation.target_committed);
            assert_eq!((task.completed, task.replaced), (1, 1));
            assert!(!from.exists());
            assert_eq!(fs::read(&to).unwrap(), b"source");
            assert_eq!(fs::read(&trash).unwrap(), b"target");
            let mut record = crate::undo::UndoRecord {
                label: "撤销移动",
                origin: None,
                changes: operation.journal,
                pending_modes: Vec::new(),
            };
            fs::write(&from, b"new occupant").unwrap();
            assert!(crate::undo::reverse(&mut record, &state, "task")
                .unwrap_err()
                .contains("已有同名项目"));
            assert_eq!(fs::read(&from).unwrap(), b"new occupant");
            assert_eq!(fs::read(&to).unwrap(), b"source");
            fs::rename(&from, root.join("saved.jpg")).unwrap();
            crate::undo::reverse(&mut record, &state, "task").unwrap();
            assert_eq!(fs::read(&from).unwrap(), b"source");
            assert!(!to.exists());
            assert_eq!(fs::read(&trash).unwrap(), b"target");
        }
    }

    #[test]
    fn move_verification_requires_equal_bytes_even_when_both_snapshots_match() {
        let (fixture, state) = setup();
        let root = dunce::canonicalize(fixture.path()).unwrap();
        let from = root.join("source");
        let to = root.join("target");
        let mut bytes = vec![9; 1024 * 1024 + 1];
        fs::write(&from, &bytes).unwrap();
        let source = Source::at(from.clone()).unwrap();
        let mut operation = Transfer::new(&state, "task", true);
        *bytes.last_mut().unwrap() = 8;
        fs::write(&to, &bytes).unwrap();
        let published = snapshot_at(&to).unwrap();
        assert!(operation.verify_move(&source, &to, &published).is_err());
        assert_eq!(fs::read(&to).unwrap(), bytes);
        *bytes.last_mut().unwrap() = 9;
        assert_eq!(fs::read(&from).unwrap(), bytes);
        fs::write(&to, &bytes).unwrap();
        let published = snapshot_at(&to).unwrap();
        operation.verify_move(&source, &to, &published).unwrap();
        state
            .tasks
            .lock()
            .unwrap()
            .get_mut("task")
            .unwrap()
            .cancelled = true;
        assert_eq!(
            operation.verify_move(&source, &to, &published).unwrap_err(),
            crate::TASK_CANCELLED
        );
        assert_eq!(fs::read(&from).unwrap(), bytes);
        assert_eq!(fs::read(&to).unwrap(), bytes);
    }

    #[test]
    fn staged_move_keeps_source_when_published_bytes_change_with_size_and_mtime_restored() {
        for directory in [false, true] {
            let (fixture, state) = setup();
            let root = dunce::canonicalize(fixture.path()).unwrap();
            let from = root.join("source");
            let to = root.join("target");
            let old = root.join("test-trash");
            let (input, output) = if directory {
                fs::create_dir(&from).unwrap();
                (from.join("image.jpg"), to.join("image.jpg"))
            } else {
                (from.clone(), to.clone())
            };
            fs::write(&input, b"source").unwrap();
            fs::write(&to, b"old target").unwrap();
            let mut operation = Transfer::new(&state, "task", true);
            let result = operation.stage_using_trash(
                &Source::at(from.clone()).unwrap(),
                &to,
                &Directory::at(&root).unwrap(),
                Some(&snapshot_at(&to).unwrap()),
                |backup| {
                    fs::rename(backup, &old).unwrap();
                    let stamp = output.metadata().unwrap().modified().unwrap();
                    fs::write(&output, b"edited").unwrap();
                    fs::OpenOptions::new()
                        .write(true)
                        .open(&output)
                        .unwrap()
                        .set_modified(stamp)
                        .unwrap();
                    Ok(())
                },
            );
            assert!(
                result.is_err(),
                "edited destination accepted, folder={directory}"
            );
            assert!(operation.target_committed && operation.journal.is_empty());
            assert_eq!(state.tasks.lock().unwrap()["task"].completed, 0);
            assert_eq!(fs::read(&input).unwrap(), b"source");
            assert_eq!(fs::read(output).unwrap(), b"edited");
            assert_eq!(fs::read(old).unwrap(), b"old target");
        }
    }

    #[test]
    fn staged_move_keeps_empty_source_if_destination_is_swapped_during_commit() {
        let (fixture, state) = setup();
        let root = dunce::canonicalize(fixture.path()).unwrap();
        let from = root.join("source");
        let to = root.join("target");
        let old = root.join("test-trash");
        fs::create_dir(&from).unwrap();
        fs::write(&to, b"old target").unwrap();
        let mut operation = Transfer::new(&state, "task", true);
        let result = operation.stage_using_trash(
            &Source::at(from.clone()).unwrap(),
            &to,
            &Directory::at(&root).unwrap(),
            Some(&snapshot_at(&to).unwrap()),
            |backup| {
                fs::rename(backup, &old).unwrap();
                fs::rename(&to, root.join("moved")).unwrap();
                fs::write(&to, b"new occupant").unwrap();
                Ok(())
            },
        );
        assert!(result.is_err());
        assert!(from.is_dir());
        assert!(operation.journal.is_empty());
        assert_eq!(state.tasks.lock().unwrap()["task"].completed, 0);
        assert_eq!(fs::read(to).unwrap(), b"new occupant");
        assert_eq!(fs::read(old).unwrap(), b"old target");
    }

    #[test]
    fn staged_directory_and_merge_report_real_paths_in_both_directions() {
        for merge in [false, true] {
            let (fixture, state) = setup();
            let root = dunce::canonicalize(fixture.path()).unwrap();
            let from = root.join("source");
            let to = root.join("target");
            fs::create_dir_all(from.join("nested/empty")).unwrap();
            fs::write(from.join("nested/data"), b"moved contents").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&from, fs::Permissions::from_mode(0o700)).unwrap();
                fs::set_permissions(from.join("nested"), fs::Permissions::from_mode(0o750))
                    .unwrap();
            }
            let mut operation = Transfer::new(&state, "task", true);
            let source = Source::at(from.clone()).unwrap();
            if merge {
                fs::create_dir_all(to.join("nested")).unwrap();
                fs::write(to.join("nested/keep"), b"untouched").unwrap();
                assert!(operation
                    .merge(&source, &Directory::at(&to).unwrap())
                    .unwrap());
            } else {
                operation
                    .stage(&source, &to, &Directory::parent(&to).unwrap(), None)
                    .unwrap();
            }
            assert!(!from.exists());
            assert_eq!(fs::read(to.join("nested/data")).unwrap(), b"moved contents");
            assert!(to.join("nested/empty").is_dir());
            let forward = crate::moved_file_changes(&operation.journal);
            for (src, dest) in [(&from, &to), (&from.join("nested"), &to.join("nested"))] {
                assert!(forward
                    .iter()
                    .any(|event| event.from == strpath(src) && event.to == Some(strpath(dest))));
            }
            let mut record = crate::undo::UndoRecord {
                label: "撤销移动",
                origin: None,
                changes: operation.journal,
                pending_modes: Vec::new(),
            };
            state
                .tasks
                .lock()
                .unwrap()
                .get_mut("task")
                .unwrap()
                .file_changes
                .clear();
            let count = state.tasks.lock().unwrap()["task"].completed;
            assert_eq!(count, if merge { 2 } else { 4 });
            crate::undo::reverse(&mut record, &state, "task").unwrap();
            assert_eq!(state.tasks.lock().unwrap()["task"].completed, count * 2);
            assert!(from.join("nested/empty").is_dir());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(from.metadata().unwrap().permissions().mode() & 0o777, 0o700);
                assert_eq!(
                    from.join("nested").metadata().unwrap().permissions().mode() & 0o777,
                    0o750
                );
            }
            assert_eq!(
                fs::read(from.join("nested/data")).unwrap(),
                b"moved contents"
            );
            assert!(!to.join("nested/data").exists());
            let tasks = state.tasks.lock().unwrap();
            let back = &tasks["task"].file_changes;
            for (src, dest) in [(&to, &from), (&to.join("nested"), &from.join("nested"))] {
                assert_eq!(
                    back.iter()
                        .any(|event| event.from == strpath(src) && event.to == Some(strpath(dest))),
                    !merge
                );
            }
            if merge {
                assert_eq!(fs::read(to.join("nested/keep")).unwrap(), b"untouched");
            } else {
                assert!(!to.exists());
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn prepared_copies_recheck_source_and_payload_before_publication() {
        let (fixture, state) = setup();
        let root = fixture.path().canonicalize().unwrap();
        state.recovery.initialize(root.join("log"), &state).unwrap();
        let out = root.join("out");
        fs::create_dir(&out).unwrap();
        let parent = Directory::at(&out).unwrap();
        let items = ["paused", "tampered", "valid", "changed"].map(|name| {
            let path = root.join(name);
            fs::write(&path, name).unwrap();
            (Source::at(path).unwrap(), Some(out.join(name)))
        });
        let mut injected = false;
        let mut edit_first = || {
            if !injected
                && state.tasks.lock().unwrap()["task"]
                    .current
                    .ends_with("tampered")
            {
                fs::write(staging_path(&out).join("0"), b"broken").unwrap();
                injected = true;
            }
            Ok(())
        };
        let mut transfer = Transfer::new(&state, "task", false);
        transfer.set_checkpoint(&mut edit_first);
        transfer.begin_batch(&items, &parent).unwrap();
        transfer.prepare_copies(&items);
        let batch = transfer.batch.as_ref().unwrap();
        assert_eq!(batch.prepared.len(), 4);
        assert!(batch.prepared.values().all(Result::is_ok));
        fs::write(root.join("changed"), b"new source").unwrap();
        fs::write(batch.stage.directory.path.join("1"), b"changed payload").unwrap();
        for (i, (source, target)) in items.iter().enumerate() {
            let result = transfer.run(source, target.as_ref().unwrap(), &parent);
            assert_eq!(result.is_ok(), i == 2);
        }
        transfer.finish_batch().unwrap();
        drop(transfer);
        assert!(injected);
        assert_eq!(fs::read(root.join("paused")).unwrap(), b"paused");
        assert_eq!(fs::read(root.join("changed")).unwrap(), b"new source");
        assert_eq!(fs::read(root.join("tampered")).unwrap(), b"tampered");
        assert_eq!(fs::read(root.join("valid")).unwrap(), b"valid");
        assert_eq!(fs::read(out.join("valid")).unwrap(), b"valid");
        assert_eq!(fs::read_dir(out).unwrap().count(), 1);
    }

    #[test]
    fn partial_batch_preserves_sources_and_only_reports_interrupted_intent() {
        for interrupted in [false, true] {
            let (fixture, state) = setup();
            let root = fixture.path().canonicalize().unwrap();
            let log = root.join("log");
            state.recovery.initialize(log.clone(), &state).unwrap();
            let out = root.join("out");
            fs::create_dir(&out).unwrap();
            let parent = Directory::at(&out).unwrap();
            let items = ["first", "second"].map(|name| {
                let path = root.join(name);
                fs::write(&path, name).unwrap();
                (Source::at(path).unwrap(), Some(out.join(name)))
            });
            let mut transfer = Transfer::new(&state, "task", false);
            transfer.begin_batch(&items, &parent).unwrap();
            #[cfg(target_os = "macos")]
            transfer.prepare_copies(&items);
            assert_eq!(fs::read_dir(&log).unwrap().count(), 1);
            transfer
                .run(&items[0].0, &out.join("first"), &parent)
                .unwrap();
            if !interrupted {
                update(&state, "task", |t| t.cancelled = true);
                assert!(transfer
                    .run(&items[1].0, &out.join("second"), &parent)
                    .is_err());
                transfer.finish_batch().unwrap();
            }
            drop(transfer);
            let restart = Shared::default();
            restart.recovery.initialize(log.clone(), &restart).unwrap();
            let notices = restart.tasks.lock().unwrap();
            assert_eq!(notices.len(), usize::from(interrupted));
            if interrupted {
                let notice = notices.values().next().unwrap();
                assert_eq!(notice.kind, "copy");
                for name in ["first", "second"] {
                    assert!(notice.errors.iter().any(|text| text.contains(name)));
                }
            }
            assert_eq!(fs::read(root.join("first")).unwrap(), b"first");
            assert_eq!(fs::read(root.join("second")).unwrap(), b"second");
            assert_eq!(fs::read(out.join("first")).unwrap(), b"first");
            assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
            assert!(!out.join("second").exists());
        }
    }

    #[test]
    fn staged_copy_flushes_contents_and_clears_its_recovery_record() {
        let (fixture, state) = setup();
        let directory = fixture.path().join("journal");
        state
            .recovery
            .initialize(directory.clone(), &state)
            .unwrap();
        let source_path = fixture.path().join("source");
        let target = fixture.path().join("target");
        fs::write(&source_path, b"durable staged contents").unwrap();
        let source = Source::at(source_path.clone()).unwrap();
        Transfer::new(&state, "task", false)
            .stage(&source, &target, &Directory::parent(&target).unwrap(), None)
            .unwrap();
        assert_eq!(fs::read(&source_path).unwrap(), b"durable staged contents");
        assert_eq!(fs::read(&target).unwrap(), b"durable staged contents");
        let task = state.tasks.lock().unwrap()["task"].clone();
        assert_eq!(task.bytes, 23);
        assert_eq!(task.current_bytes, 23);
        assert_eq!(task.current_total_bytes, Some(23));
        assert_eq!(fs::read_dir(directory).unwrap().count(), 0);
        assert!(!fs::read_dir(fixture.path()).unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".filepace-stage-")));
    }

    #[test]
    #[ignore = "times copy progress totals after source snapshots are prepared"]
    fn benchmark_copy_totals() {
        let (fixture, state) = setup();
        let dir = dunce::canonicalize(fixture.path()).unwrap();
        let sources = (0..10_000)
            .map(|i| {
                let path = dir.join(format!("照片-{i:05}.jpg"));
                fs::write(&path, [1; 128]).unwrap();
                Source::at(path).unwrap()
            })
            .collect::<Vec<_>>();
        let mut elapsed = Vec::new();
        for _ in 0..7 {
            let started = Instant::now();
            let total = total_copy_bytes(&sources, || crate::cancelled(&state, "task"));
            elapsed.push(started.elapsed());
            assert_eq!(total, Some(1_280_000));
        }
        elapsed.sort();
        eprintln!("10,000 top-level file sizes {elapsed:?}");
    }

    #[test]
    fn copy_total_scans_nested_logical_bytes_and_can_be_cancelled() {
        let (fixture, state) = setup();
        let source_path = fixture.path().join("source");
        let nested = source_path.join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(source_path.join("one"), b"one").unwrap();
        fs::write(nested.join("two"), b"second").unwrap();
        let source = Source::at(source_path.clone()).unwrap();
        assert_eq!(total_copy_bytes([&source], || false), Some(9));
        assert_eq!(total_copy_bytes([&source], || true), None);
        let target = fixture.path().join("target");
        Transfer::new(&state, "task", false)
            .run(&source, &target, &Directory::parent(&target).unwrap())
            .unwrap();
        assert_eq!(fs::read(source_path.join("one")).unwrap(), b"one");
        assert_eq!(fs::read(nested.join("two")).unwrap(), b"second");
        assert_eq!(fs::read(target.join("one")).unwrap(), b"one");
        assert_eq!(fs::read(target.join("nested/two")).unwrap(), b"second");
        assert_eq!(state.tasks.lock().unwrap()["task"].bytes, 9);
    }

    #[cfg(unix)]
    #[test]
    fn copy_total_is_unknown_for_links_and_does_not_follow_them() {
        let fixture = tempfile::tempdir().unwrap();
        let target = fixture.path().join("outside");
        fs::write(&target, b"data").unwrap();
        let source = fixture.path().join("link");
        std::os::unix::fs::symlink(&target, &source).unwrap();
        let link = Source::at(source).unwrap();
        assert_eq!(total_copy_bytes([&link], || false), None);
        assert_eq!(fs::read(target).unwrap(), b"data");
    }

    #[test]
    fn committed_move_changes_report_the_actual_keep_both_target() {
        let (fixture, state) = setup();
        let source_path = fixture.path().join("source.txt");
        let target = fixture.path().join("target.txt");
        fs::write(&source_path, b"move me").unwrap();
        fs::write(&target, b"existing").unwrap();
        update(&state, "task", |task| {
            task.policy = Some(crate::Decision::KeepBoth)
        });
        let source = Source::at(source_path.clone()).unwrap();
        let mut transfer = Transfer::new(&state, "task", true);
        transfer
            .run(&source, &target, &Directory::parent(&target).unwrap())
            .unwrap();
        let changes = crate::moved_file_changes(&transfer.journal);
        let actual_target = fixture.path().join("target (2).txt");
        assert_eq!(changes.len(), 1);
        assert!(transfer.target_committed);
        assert_eq!(transfer.resolved_target.as_ref(), Some(&actual_target));
        assert_eq!(changes[0].from, strpath(&source_path));
        assert_eq!(changes[0].to, Some(strpath(&actual_target)));
        assert_eq!(changes[0].kind, "move");
        assert!(!source_path.exists());
        assert_eq!(fs::read(target).unwrap(), b"existing");
        assert_eq!(fs::read(actual_target).unwrap(), b"move me");
    }

    #[test]
    fn copy_progress_discards_a_scan_total_after_a_skip_or_changed_size() {
        let (fixture, state) = setup();
        let source_path = fixture.path().join("source");
        let target = fixture.path().join("target");
        fs::write(&source_path, b"new contents").unwrap();
        fs::write(&target, b"keep existing contents").unwrap();
        update(&state, "task", |task| {
            task.total_bytes = Some(12);
            task.policy = Some(crate::Decision::Skip);
        });
        let source = Source::at(source_path.clone()).unwrap();
        assert!(!Transfer::new(&state, "task", false)
            .run(&source, &target, &Directory::parent(&target).unwrap())
            .unwrap());
        assert_eq!(state.tasks.lock().unwrap()["task"].total_bytes, None);
        assert_eq!(fs::read(&target).unwrap(), b"keep existing contents");
        assert_eq!(fs::read(&source_path).unwrap(), b"new contents");

        update(&state, "task", |task| {
            task.skipped = 0;
            task.total_bytes = Some(24);
        });
        let copied = fixture.path().join("copied");
        assert!(Transfer::new(&state, "task", false)
            .run(&source, &copied, &Directory::parent(&copied).unwrap())
            .unwrap());
        update(&state, "task", |task| task.status = "done".into());
        assert_eq!(state.tasks.lock().unwrap()["task"].total_bytes, None);
        assert_eq!(fs::read(copied).unwrap(), b"new contents");
        assert_eq!(fs::read(source_path).unwrap(), b"new contents");
    }

    #[test]
    fn committed_replacement_invalidates_the_old_destination_snapshot() {
        let (fixture, state) = setup();
        let source_path = fixture.path().join("source");
        let target = fixture.path().join("filepace-replacement-regression.txt");
        fs::write(&source_path, b"new source contents").unwrap();
        fs::write(&target, b"old destination contents").unwrap();
        let old_destination = snapshot_at(&target).unwrap();
        let stage = fixture.path().join("stage");
        fs::copy(&source_path, &stage).unwrap();
        let trashed = fixture.path().join("test-trash");
        let mut recovery = state
            .recovery
            .begin(
                "task",
                Some(&source_path),
                &target,
                Some(&stage),
                false,
                "准备传输",
            )
            .unwrap();
        commit_with_recovery_using_trash(
            &stage,
            &target,
            &Directory::parent(&target).unwrap(),
            Some(&old_destination),
            &mut Transfer::new(&state, "task", false),
            &mut recovery,
            |backup| fs::rename(backup, &trashed).map_err(|error| error.to_string()),
        )
        .unwrap();
        assert_eq!(fs::read(&source_path).unwrap(), b"new source contents");
        assert_eq!(fs::read(&target).unwrap(), b"new source contents");
        assert_eq!(fs::read(trashed).unwrap(), b"old destination contents");
        assert!(!old_destination.matches(&target));
        let tasks = state.tasks.lock().unwrap();
        let changes = &tasks["task"].file_changes;
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].from, strpath(&target));
        assert_eq!(changes[0].to, None);
        assert_eq!(changes[0].kind, "trash");
    }

    #[test]
    fn backup_cleanup_and_handoff_only_accept_the_original_entry() {
        let fixture = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(fixture.path()).unwrap();
        let parent = Directory::at(&root).unwrap();
        let empty = BackupDirectory::new(&parent).unwrap();
        let path = empty.directory.path.clone();
        drop(empty);
        assert!(!path.exists());

        let slot = BackupDirectory::new(&parent).unwrap();
        let folder = slot.directory.path.clone();
        let file = folder.join("old.jpg");
        fs::write(&file, b"old").unwrap();
        let original = snapshot_at(&file).unwrap();
        slot.verify(&file, &original).unwrap();
        fs::rename(&file, folder.join("saved.jpg")).unwrap();
        fs::write(&file, b"new").unwrap();
        assert!(slot.verify(&file, &original).is_err());
        drop(slot);
        assert_eq!(fs::read(&file).unwrap(), b"new");
        assert_eq!(fs::read(folder.join("saved.jpg")).unwrap(), b"old");

        let swapped = BackupDirectory::new(&parent).unwrap();
        let path = swapped.directory.path.clone();
        let parked = path.join("important");
        fs::write(&parked, b"keep").unwrap();
        let snapshot = snapshot_at(&parked).unwrap();
        fs::rename(&path, root.join("offline")).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(swapped.verify(&parked, &snapshot).is_err());
        drop(swapped);
        assert!(path.is_dir(), "the new empty directory must stay");
        assert_eq!(fs::read(root.join("offline/important")).unwrap(), b"keep");
    }

    #[test]
    fn committed_replacement_retains_old_content_when_trash_fails() {
        let (fixture, state) = setup();
        let source = fixture.path().join("source");
        let target = fixture.path().join("target");
        let stage = fixture.path().join("stage");
        fs::write(&source, b"new source contents").unwrap();
        fs::write(&target, b"old destination contents").unwrap();
        fs::copy(&source, &stage).unwrap();
        let old_destination = snapshot_at(&target).unwrap();
        let mut recovery = state
            .recovery
            .begin(
                "task",
                Some(&source),
                &target,
                Some(&stage),
                false,
                "准备传输",
            )
            .unwrap();
        let mut retained = None;
        let result = commit_with_recovery_using_trash(
            &stage,
            &target,
            &Directory::parent(&target).unwrap(),
            Some(&old_destination),
            &mut Transfer::new(&state, "task", false),
            &mut recovery,
            |backup| {
                retained = Some(backup.to_owned());
                Err("simulated trash failure".into())
            },
        );
        assert!(result.unwrap_err().contains("旧目标保存在"));
        assert_eq!(fs::read(&source).unwrap(), b"new source contents");
        assert_eq!(fs::read(&target).unwrap(), b"new source contents");
        assert_eq!(
            fs::read(retained.unwrap()).unwrap(),
            b"old destination contents"
        );
        let tasks = state.tasks.lock().unwrap();
        let changes = &tasks["task"].file_changes;
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].from, strpath(&target));
        assert_eq!(changes[0].to, None);
        assert_eq!(changes[0].kind, "move");
    }

    #[cfg(windows)]
    #[test]
    fn native_copy_preserves_alternate_streams_readonly_and_contents() {
        let (fixture, state) = setup();
        let source_path = fixture.path().join("source.txt");
        let target = fixture.path().join("target.txt");
        fs::write(&source_path, b"primary data").unwrap();
        fs::write(
            format!("{}:filepace-test", source_path.display()),
            b"alternate stream",
        )
        .unwrap();
        let mut permissions = fs::metadata(&source_path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&source_path, permissions).unwrap();
        let source = Source::at(source_path.clone()).unwrap();
        Transfer::new(&state, "task", false)
            .stage(&source, &target, &Directory::parent(&target).unwrap(), None)
            .unwrap();
        assert_eq!(fs::read(&source_path).unwrap(), b"primary data");
        assert_eq!(fs::read(&target).unwrap(), b"primary data");
        assert_eq!(
            fs::read(format!("{}:filepace-test", target.display())).unwrap(),
            b"alternate stream"
        );
        assert!(fs::metadata(&target).unwrap().permissions().readonly());
        for path in [&source_path, &target] {
            clear_readonly(path, fs::metadata(path).unwrap().permissions()).unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    fn native_copy_preserves_sparse_allocation_and_contents() {
        use std::{
            io::{Seek, SeekFrom, Write},
            os::windows::{fs::MetadataExt, io::AsRawHandle},
        };
        use windows_sys::Win32::{
            Storage::FileSystem::FILE_ATTRIBUTE_SPARSE_FILE,
            System::{Ioctl::FSCTL_SET_SPARSE, IO::DeviceIoControl},
        };
        let (fixture, state) = setup();
        let source_path = fixture.path().join("source.bin");
        let target = fixture.path().join("target.bin");
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&source_path)
            .unwrap();
        let mut returned = 0;
        assert_ne!(
            unsafe {
                DeviceIoControl(
                    file.as_raw_handle(),
                    FSCTL_SET_SPARSE,
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    0,
                    &mut returned,
                    std::ptr::null_mut(),
                )
            },
            0
        );
        file.set_len(8 * 1024 * 1024).unwrap();
        file.write_all(b"first").unwrap();
        file.seek(SeekFrom::End(-4)).unwrap();
        file.write_all(b"last").unwrap();
        file.sync_all().unwrap();
        drop(file);
        fs::write(
            format!("{}:sparse-metadata", source_path.display()),
            b"sparse alternate stream",
        )
        .unwrap();
        let mut permissions = fs::metadata(&source_path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&source_path, permissions).unwrap();
        let source = Source::at(source_path.clone()).unwrap();
        Transfer::new(&state, "task", false)
            .stage(&source, &target, &Directory::parent(&target).unwrap(), None)
            .unwrap();
        assert_ne!(
            fs::metadata(&target).unwrap().file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE,
            0
        );
        assert_eq!(fs::read(&source_path).unwrap(), fs::read(&target).unwrap());
        assert_eq!(
            fs::read(format!("{}:sparse-metadata", target.display())).unwrap(),
            b"sparse alternate stream"
        );
        assert!(fs::metadata(&target).unwrap().permissions().readonly());
        let wide = crate::fs_safety::wide_path(&target).unwrap();
        let mut high = 0;
        let allocated = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetCompressedFileSizeW(
                wide.as_ptr(),
                &mut high,
            )
        };
        assert_eq!(high, 0);
        assert!(
            allocated < 1024 * 1024,
            "the 8 MiB hole was allocated: {allocated}"
        );
        for path in [&source_path, &target] {
            clear_readonly(path, fs::metadata(path).unwrap().permissions()).unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    fn native_copy_never_overwrites_an_existing_stage() {
        let (fixture, state) = setup();
        let source_path = fixture.path().join("source.txt");
        let target = fixture.path().join("target.txt");
        fs::write(&source_path, b"source data").unwrap();
        fs::write(&target, b"existing data").unwrap();
        let source = Source::at(source_path.clone()).unwrap();
        assert!(Transfer::new(&state, "task", false)
            .copy_file(&source, &target)
            .is_err());
        assert_eq!(fs::read(source_path).unwrap(), b"source data");
        assert_eq!(fs::read(target).unwrap(), b"existing data");
    }

    #[cfg(unix)]
    #[test]
    fn same_volume_move_preserves_directory_metadata_and_hard_links() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let (fixture, state) = setup();
        let original = fixture.path().join("original");
        let target = fixture.path().join("target");
        fs::create_dir(&original).unwrap();
        fs::write(original.join("file"), b"contents").unwrap();
        let alias = fixture.path().join("alias");
        fs::hard_link(original.join("file"), &alias).unwrap();
        fs::set_permissions(&original, fs::Permissions::from_mode(0o700)).unwrap();
        let mtime = std::time::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        fs::set_times(&original, fs::FileTimes::new().set_modified(mtime)).unwrap();
        let source = Source::at(original.clone()).unwrap();
        let parent = Directory::parent(&target).unwrap();
        assert!(Transfer::new(&state, "task", true)
            .run(&source, &target, &parent)
            .unwrap());
        assert!(!original.exists());
        assert_eq!(fs::read(target.join("file")).unwrap(), b"contents");
        assert_eq!(
            fs::metadata(&alias).unwrap().ino(),
            fs::metadata(target.join("file")).unwrap().ino()
        );
        assert_eq!(fs::metadata(&target).unwrap().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(target).unwrap().modified().unwrap(), mtime);
    }

    #[cfg(unix)]
    #[test]
    fn replacement_keeps_the_original_target_if_staging_fails() {
        let (fixture, state) = setup();
        let original = fixture.path().join("original");
        let target = fixture.path().join("target");
        fs::create_dir(&original).unwrap();
        fs::write(original.join("file"), b"source").unwrap();
        std::os::unix::fs::symlink(original.join("file"), original.join("link")).unwrap();
        fs::write(&target, b"old target").unwrap();
        update(&state, "task", |task| {
            task.policy = Some(crate::Decision::Replace)
        });
        let source = Source::at(original.clone()).unwrap();
        let parent = Directory::parent(&target).unwrap();
        assert!(Transfer::new(&state, "task", true)
            .run(&source, &target, &parent)
            .is_err());
        assert_eq!(fs::read(original.join("file")).unwrap(), b"source");
        assert_eq!(fs::read(target).unwrap(), b"old target");
        assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 2);
        assert!(state.tasks.lock().unwrap()["task"].file_changes.is_empty());
    }
}

#[cfg(all(test, target_os = "macos"))]
mod direct_tests;
