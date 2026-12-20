//! One durable intent for a bounded run of same-directory photo moves.
//! Each rename still has its own source check, no-clobber commit and undo step.
use super::*;
use crate::recovery::{sync_directory, Guard};

pub(super) struct MoveBatch {
    source: Directory,
    target: Directory,
    recovery: Guard,
}

impl MoveBatch {
    pub(super) fn start(
        shared: &Shared,
        id: &str,
        items: &[(Source, Option<PathBuf>)],
        parent: &Directory,
    ) -> Option<(Self, usize)> {
        let folder = &items.first()?.0.parent;
        if !cfg!(target_os = "macos") || !folder.identity().same_volume(parent.identity()) {
            return None;
        }
        folder.check().ok()?;
        parent.check().ok()?;
        let mut pairs = Vec::with_capacity(items.len());
        for (source, target) in items {
            let Some(target) = target else { break };
            if !source.regular_file()
                || !source.identity().same_volume(parent.identity())
                || source.parent.path != folder.path
                || source.parent.identity() != folder.identity()
                || source.path == *target
                || target.file_name() != source.path.file_name()
                || target.parent() != Some(parent.path.as_path())
                || !crate::fs_safety::missing(target).unwrap_or(false)
            {
                break;
            }
            pairs.push((source.path.clone(), target.clone()));
        }
        let count = pairs.len();
        if count < 2 {
            return None;
        }
        // A group which cannot be recorded falls back to mandatory individual
        // journals. A failed individual write reports that file as retryable.
        let recovery = shared.recovery.begin_moves(id, &parent.path, pairs).ok()?;
        Some((
            Self {
                source: folder.clone(),
                target: parent.clone(),
                recovery,
            },
            count,
        ))
    }

    pub(super) fn finish(mut self) -> Result<(), String> {
        // After the first commit a failed flush or a changed directory must
        // leave the intent on disk for the startup review.
        if self.recovery.committed() {
            self.target.check()?;
            sync_directory(&self.target.path)?;
            self.source.check()?;
            sync_directory(&self.source.path)?;
        }
        self.recovery.finish()
    }
}

impl Transfer<'_> {
    pub(super) fn try_direct(
        &mut self,
        source: &Source,
        target: &Path,
        parent: &Directory,
    ) -> Result<bool, String> {
        let mut individual;
        // Keep Both can choose a different name after the group was recorded.
        // The new path needs its own durable intent before the rename.
        let (recovery, grouped) = match &mut self.direct {
            Some(batch) if batch.recovery.covers_move(&source.path, target)? => {
                (&mut batch.recovery, true)
            }
            _ => {
                individual = self.shared.recovery.begin(
                    self.id,
                    Some(&source.path),
                    target,
                    None,
                    true,
                    "准备直接移动源项目",
                )?;
                (&mut individual, false)
            }
        };
        update(self.shared, self.id, |task| {
            task.phase = "直接移动项目".into()
        });
        // Writing the intent can block. Recheck after it, immediately before commit.
        source.check()?;
        parent.check()?;
        check_cancelled(self.shared, self.id)?;
        match rename_exclusive(&source.path, target) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::CrossesDevices => return Ok(false),
            Err(error) => return Err(error.to_string()),
        }
        self.commit_started = true;
        self.target_committed = true;
        recovery.retain();
        // Publish the actual target for undo even if a later flush fails.
        self.journal.push(Change::Moved {
            original_parent: source.parent_identity(),
            from: source.path.clone(),
            to: target.to_owned(),
            identity: Identity::at(target)
                .ok()
                .filter(|identity| source.identity().same_file_after_rename(identity))
                .unwrap_or_else(|| source.snapshot.identity.clone()),
        });
        update(self.shared, self.id, |task| task.completed += 1);
        if !grouped {
            sync_directory(&parent.path)?;
            sync_directory(&source.parent.path)?;
            recovery.finish()?;
        }
        Ok(true)
    }
}
