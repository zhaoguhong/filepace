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
    sources: impl IntoIterator<Item = &'a Path>,
    mut cancelled: impl FnMut() -> bool,
) -> Option<u64> {
    let mut bytes = 0u64;
    let mut entries = 0usize;
    let started = Instant::now();
    for source in sources {
        let source = crate::fs_safety::entry_path(source).ok()?;
        for entry in walkdir::WalkDir::new(source).follow_links(false) {
            // Preflight improves feedback but must not hold up an otherwise
            // valid transfer indefinitely. Continue with unknown total instead.
            if cancelled() || entries >= 250_000 || started.elapsed() >= Duration::from_secs(2) {
                return None;
            }
            entries += 1;
            let entry = entry.ok()?;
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
    pub(crate) fn matches_selection(&self, current: &Self) -> bool {
        self.path == current.path && self.snapshot == current.snapshot
    }

    pub(crate) fn identity(&self) -> &Identity {
        &self.snapshot.identity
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
    commit_with_recovery(stage, target, parent, replace, shared, id, &mut recovery)?;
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

fn commit_with_recovery(
    stage: &Path,
    target: &Path,
    parent: &Directory,
    replace: Option<&Snapshot>,
    shared: &Shared,
    id: &str,
    recovery: &mut crate::recovery::Guard,
) -> Result<(), String> {
    commit_with_recovery_using_trash(
        stage,
        target,
        parent,
        replace,
        (shared, id),
        recovery,
        |backup| crate::trash_item(shared, backup, target),
    )
}

fn commit_with_recovery_using_trash(
    stage: &Path,
    target: &Path,
    parent: &Directory,
    replace: Option<&Snapshot>,
    (shared, id): (&Shared, &str),
    recovery: &mut crate::recovery::Guard,
    trash_backup: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    parent.check()?;
    check_cancelled(shared, id)?;
    let Some(expected) = replace else {
        recovery.phase("准备提交目标")?;
        rename_exclusive(stage, target).map_err(|error| error.to_string())?;
        recovery.retain();
        crate::recovery::sync_directory(&parent.path)?;
        return Ok(());
    };
    stage
        .symlink_metadata()
        .map_err(|error| error.to_string())?;
    if !expected.matches(target) {
        return Err("目标在确认期间已变更，请重试".into());
    }
    let backup_dir = tempfile::Builder::new()
        .prefix(".filepace-replaced-")
        .tempdir_in(&parent.path)
        .map_err(|error| error.to_string())?;
    let _protected_backup = crate::fs_safety::protect_mutation_path(backup_dir.path());
    let backup = backup_dir
        .path()
        .join(target.file_name().ok_or("目标名称无效")?);
    parent.check()?;
    if !expected.matches(target) {
        return Err("目标在确认期间已变更，请重试".into());
    }
    recovery.backup(&backup)?;
    rename_exclusive(target, &backup).map_err(|error| error.to_string())?;
    recovery.retain();
    let backup_dir = backup_dir.keep();
    let result = parent.check().and_then(|()| {
        if !expected.matches_after_rename(&backup) {
            return Err("目标在替换期间已变更".into());
        }
        rename_exclusive(stage, target).map_err(|error| error.to_string())
    });
    if let Err(error) = result {
        if parent.check().is_ok() && rename_exclusive(&backup, target).is_ok() {
            let _ = fs::remove_dir(&backup_dir);
            recovery.finish()?;
            return Err(format!("无法提交目标，已恢复原目标：{error}"));
        }
        replaced_destination(shared, id, target, false);
        return Err(format!(
            "无法提交目标。原目标保存在 {}：{error}",
            backup.display()
        ));
    }
    if let Err(error) = crate::recovery::sync_directory(&parent.path) {
        replaced_destination(shared, id, target, false);
        return Err(error);
    }
    match trash_backup(&backup) {
        Ok(()) => {
            replaced_destination(shared, id, target, true);
            update(shared, id, |task| task.replaced += 1);
            let _ = fs::remove_dir(backup_dir);
        }
        Err(error) => {
            replaced_destination(shared, id, target, false);
            return Err(format!(
                "目标已提交。旧目标保存在 {}：{error}",
                backup.display()
            ));
        }
    }
    Ok(())
}

// Only the flushes overlap. Staging, checkpoints, conflict handling and
// publication stay on the task thread. Join every flush before any commit.
#[cfg(target_os = "macos")]
pub(crate) const FLUSH_GROUP: usize = 4;

#[cfg(target_os = "macos")]
fn flush_group(files: Vec<Result<fs::File, String>>) -> Vec<Result<Snapshot, String>> {
    debug_assert!(files.len() <= FLUSH_GROUP);
    std::thread::scope(|scope| {
        let workers = files
            .into_iter()
            .map(|file| {
                let file = file?;
                let snapshot = file
                    .metadata()
                    .and_then(|meta| Snapshot::from_file(&file, &meta))
                    .map_err(|err| err.to_string())?;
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
    temporary: tempfile::TempDir,
    stage: Directory,
    _protected: crate::fs_safety::ProtectedPath,
    recovery: crate::recovery::Guard,
    parent: Directory,
}

impl Drop for CopyBatch {
    fn drop(&mut self) {
        if self.stage.check().is_err() {
            self.temporary.disable_cleanup(true);
        }
    }
}

pub(crate) struct Transfer<'a> {
    batch: Option<CopyBatch>,
    shared: &'a Shared,
    id: &'a str,
    moving: bool,
    #[cfg(not(windows))]
    buffer: Vec<u8>,
    pub(crate) journal: Vec<Change>,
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
            #[cfg(not(windows))]
            buffer: Vec::new(),
            journal: Vec::new(),
            published_changes: 0,
            commit_started: false,
            checkpoint: None,
        }
    }

    pub(crate) fn begin_batch(
        &mut self,
        items: &[(Source, Option<PathBuf>)],
        parent: &Directory,
    ) -> Result<(), String> {
        if self.moving || items.len() < 2 {
            return Ok(());
        }
        let mut copies = Vec::with_capacity(items.len());
        for (source, target) in items {
            let Some(target) = target else {
                return Ok(());
            };
            if !source.metadata.is_file()
                || source.metadata.len() > 1024 * 1024
                || is_link(&source.metadata)
                || *target == source.path
                || !crate::fs_safety::missing(target).unwrap_or(false)
            {
                return Ok(());
            }
            copies.push((source.path.clone(), target.clone()));
        }
        parent.check()?;
        let temporary = tempfile::Builder::new()
            .prefix(".filepace-stage-")
            .tempdir_in(&parent.path)
            .map_err(|error| error.to_string())?;
        let protected = crate::fs_safety::protect_mutation_path(temporary.path());
        let stage = Directory::at(temporary.path()).map_err(|error| error.to_string())?;
        let recovery =
            self.shared
                .recovery
                .begin_copies(self.id, &parent.path, temporary.path(), copies)?;
        self.batch = Some(CopyBatch {
            #[cfg(target_os = "macos")]
            prepared: Default::default(),
            temporary,
            stage,
            _protected: protected,
            recovery,
            parent: parent.clone(),
        });
        Ok(())
    }

    // Only pre-stage items covered by the existing durable copy manifest.
    // run() still revalidates each source and resolves any new conflict.
    #[cfg(target_os = "macos")]
    pub(crate) fn prepare_copies(&mut self, items: &[(Source, Option<PathBuf>)]) {
        let Some(batch) = &self.batch else { return };
        let stage = batch.stage.clone();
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
            files.push(self.write_payload(source, &stage.path.join(index.to_string())));
        }
        self.batch
            .as_mut()
            .unwrap()
            .prepared
            .extend(indices.into_iter().zip(flush_group(files)));
    }

    pub(crate) fn finish_batch(&mut self) -> Result<(), String> {
        if let Some(mut batch) = self.batch.take() {
            batch.parent.check()?;
            crate::recovery::sync_directory(&batch.parent.path)?;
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
        !self.commit_started && source.metadata.is_file() && source.check_transferable().is_ok()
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
                Ok(directory) => return self.merge(source, &directory),
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) if error.kind() == ErrorKind::Other => {}
                Err(error) => return Err(error.to_string()),
            }
        }

        let Some((target, replace)) =
            resolve_conflict(self.shared, self.id, Some(&source.path), target.to_owned())?
        else {
            return Ok(false);
        };
        source.check()?;
        parent.check()?;
        self.check_cancelled()?;
        if self.moving && replace.is_none() {
            let mut recovery = self.shared.recovery.begin(
                self.id,
                Some(&source.path),
                &target,
                None,
                true,
                "准备直接移动源项目",
            )?;
            update(self.shared, self.id, |task| {
                task.phase = "直接移动项目".into()
            });
            match rename_exclusive(&source.path, &target) {
                Ok(()) => {
                    self.commit_started = true;
                    recovery.retain();
                    // The rename has committed even if a later directory
                    // flush fails. Preserve its real target for undo and result
                    // reconciliation before doing any more fallible work.
                    self.journal.push(Change::Moved {
                        from: source.path.clone(),
                        to: target.clone(),
                        identity: Identity::at(&target)
                            .ok()
                            .filter(|identity| source.identity().same_file_after_rename(identity))
                            .unwrap_or_else(|| source.snapshot.identity.clone()),
                    });
                    update(self.shared, self.id, |task| task.completed += 1);
                    crate::recovery::sync_directory(&parent.path)?;
                    crate::recovery::sync_directory(&source.parent.path)?;
                    recovery.finish()?;
                    return Ok(true);
                }
                Err(error) if error.kind() == ErrorKind::CrossesDevices => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        self.stage(source, &target, parent, replace.as_ref())?;
        self.record_copy(&target);
        Ok(true)
    }

    fn merge(&mut self, source: &Source, target: &Directory) -> Result<bool, String> {
        let source_directory = Directory::at(&source.path).map_err(|error| error.to_string())?;
        source.check()?;
        let mut all = true;
        for entry in fs::read_dir(&source.path).map_err(|error| error.to_string())? {
            self.checkpoint()?;
            source_directory.check()?;
            let entry = entry.map_err(|error| error.to_string())?;
            let result = Source::at(entry.path())
                .and_then(|child| self.run(&child, &target.path.join(entry.file_name()), target));
            match result {
                Ok(copied) => all &= copied,
                Err(error) => {
                    all = false;
                    update(self.shared, self.id, |task| {
                        task.errors
                            .push(format!("{}: {error}", entry.path().display()))
                    });
                }
            }
        }
        if self.moving && all {
            source.remove()?;
            self.journal.push(Change::RemovedDirectory {
                permissions: source.metadata.permissions(),
                from: source.path.clone(),
                to: target.path.clone(),
            });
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
            let stage = batch.stage.clone();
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
            source.check()?;
            stage.check()?;
            parent.check()?;
            self.check_cancelled()?;
            self.commit_started = true;
            rename_exclusive(&payload, target).map_err(|error| error.to_string())?;
            self.batch.as_mut().unwrap().recovery.retain();
            update(self.shared, self.id, |task| task.completed += 1);
            return Ok(());
        }
        let temporary = tempfile::Builder::new()
            .prefix(".filepace-stage-")
            .tempdir_in(&parent.path)
            .map_err(|error| error.to_string())?;
        let _protected_stage = crate::fs_safety::protect_mutation_path(temporary.path());
        let payload = temporary.path().join("item");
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
            let staged = snapshot_at(&payload)?;
            update(self.shared, self.id, |task| task.phase = "提交目标".into());
            self.commit_started = true;
            commit_with_recovery(
                &payload,
                target,
                parent,
                replace,
                self.shared,
                self.id,
                &mut recovery,
            )?;
            recovery.phase("目标已提交，准备核对并完成源项目处理")?;
            if self.moving {
                if !staged.matches_after_rename(target) {
                    return Err("目标在提交后已变更，保留源项目".into());
                }
                source.remove()?;
                self.journal.push(Change::Moved {
                    from: source.path.clone(),
                    to: target.to_owned(),
                    identity: staged.identity,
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
        fs::create_dir(&payload).map_err(|error| error.to_string())?;
        #[cfg(target_os = "macos")]
        let mut pending = Vec::new();
        for (child, relative) in &children {
            self.checkpoint()?;
            update(self.shared, self.id, |task| {
                task.current = strpath(&child.path);
                task.current_bytes = 0;
                task.current_total_bytes = None;
                task.phase = "准备传输".into();
            });
            child.check_transferable()?;
            let staged = payload.join(relative);
            if child.metadata.is_dir() {
                fs::create_dir(staged).map_err(|error| error.to_string())?;
            } else {
                #[cfg(target_os = "macos")]
                if !self.moving && child.metadata.len() <= 1024 * 1024 {
                    pending.push(Ok(self.write_payload(child, &staged)?));
                    if pending.len() == FLUSH_GROUP {
                        for result in flush_group(std::mem::take(&mut pending)) {
                            result?;
                        }
                    }
                    continue;
                }
                self.copy_file(child, &staged)?;
            }
        }
        #[cfg(target_os = "macos")]
        for result in flush_group(pending) {
            result?;
        }
        for (child, relative) in children.iter().rev() {
            self.check_cancelled()?;
            child.check()?;
            if child.metadata.is_dir() {
                preserve_metadata(child, &payload.join(relative))?;
            }
        }
        preserve_metadata(source, &payload)?;
        source.check()?;

        let mut committed = Vec::new();
        if self.moving {
            for (_, relative) in &children {
                self.check_cancelled()?;
                committed.push(snapshot_at(&payload.join(relative))?);
            }
        }
        let root_identity = Identity::at(&payload).map_err(|error| error.to_string())?;
        update(self.shared, self.id, |task| task.phase = "提交目标".into());
        commit_with_recovery(
            &payload,
            target,
            parent,
            replace,
            self.shared,
            self.id,
            &mut recovery,
        )?;
        recovery.phase("目标目录已提交，准备核对并完成源项目处理")?;
        update(self.shared, self.id, |task| {
            task.completed += children.len() as u64 + 1
        });
        if !self.moving {
            recovery.finish()?;
            return Ok(());
        }
        self.journal.push(Change::MadeDirectory {
            path: target.to_owned(),
            identity: root_identity,
        });
        for ((child, relative), identity) in children.iter().zip(&committed) {
            if child.metadata.is_dir() {
                self.journal.push(Change::MadeDirectory {
                    path: target.join(relative),
                    identity: identity.identity.clone(),
                });
            }
        }
        for ((child, relative), identity) in children.into_iter().zip(committed).rev() {
            self.check_cancelled()?;
            let to = target.join(relative);
            if !identity.matches_after_rename(&to) {
                return Err(format!("目标已变更，保留剩余源项目：{}", to.display()));
            }
            child.remove()?;
            self.journal.push(if child.metadata.is_dir() {
                Change::RemovedDirectory {
                    permissions: child.metadata.permissions(),
                    from: child.path,
                    to,
                }
            } else {
                Change::Moved {
                    from: child.path,
                    to,
                    identity: identity.identity,
                }
            });
        }
        source.remove()?;
        self.journal.push(Change::RemovedDirectory {
            permissions: source.metadata.permissions(),
            from: source.path.clone(),
            to: target.to_owned(),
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
        let output_identity = Identity::at(path).map_err(|error| error.to_string())?;
        update(self.shared, self.id, |task| {
            task.begin_transfer(&source.path, metadata.len());
        });
        if self.buffer.is_empty() {
            self.buffer.resize(1024 * 1024, 0);
        }
        loop {
            self.checkpoint()?;
            if Identity::at(path).as_ref().ok() != Some(&output_identity) {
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
            update(self.shared, self.id, |task| {
                task.advance_transfer(size as u64)
            });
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
            let limit = Instant::now() + Duration::from_secs(3);
            let conflict = loop {
                if let Some(conflict) = state.tasks.lock().unwrap()["task"].conflict.clone() {
                    break conflict.id;
                }
                if Instant::now() >= limit {
                    let _ = act_on_task(&state, "task", Action::Cancel);
                    // Also unblock a worker which reaches the conflict after the deadline.
                    update(&state, "task", |task| task.cancelled = true);
                    state.task_wake.notify_all();
                    panic!("the transfer did not reach the conflict");
                }
                std::thread::sleep(Duration::from_millis(5));
            };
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
            crate::undo::reverse(&mut record, &state, "task").unwrap();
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
        let items = ["changed", "tampered", "valid"].map(|name| {
            let path = root.join(name);
            fs::write(&path, name).unwrap();
            (Source::at(path).unwrap(), Some(out.join(name)))
        });
        let mut transfer = Transfer::new(&state, "task", false);
        transfer.begin_batch(&items, &parent).unwrap();
        transfer.prepare_copies(&items);
        let batch = transfer.batch.as_ref().unwrap();
        assert_eq!(batch.prepared.len(), 3);
        assert!(batch.prepared.values().all(Result::is_ok));
        fs::write(root.join("changed"), b"new source").unwrap();
        fs::write(batch.stage.path.join("1"), b"changed payload").unwrap();
        for (i, (source, target)) in items.iter().enumerate() {
            let result = transfer.run(source, target.as_ref().unwrap(), &parent);
            assert_eq!(result.is_ok(), i == 2);
        }
        transfer.finish_batch().unwrap();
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
    fn copy_total_scans_nested_logical_bytes_and_can_be_cancelled() {
        let (fixture, state) = setup();
        let source_path = fixture.path().join("source");
        let nested = source_path.join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(source_path.join("one"), b"one").unwrap();
        fs::write(nested.join("two"), b"second").unwrap();
        assert_eq!(total_copy_bytes([source_path.as_path()], || false), Some(9));
        assert_eq!(total_copy_bytes([source_path.as_path()], || true), None);
        let target = fixture.path().join("target");
        let source = Source::at(source_path.clone()).unwrap();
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
        assert_eq!(total_copy_bytes([source.as_path()], || false), None);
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
            (&state, "task"),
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
            (&state, "task"),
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
