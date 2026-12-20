use std::{
    collections::{HashMap, HashSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use crate::{
    cancelled,
    fs_safety::{check_ancestors, missing, rename_exclusive, Directory, Identity},
    strpath,
    transfer::{Source, Transfer},
    update, FileChange, Shared,
};
mod review;
pub(crate) use review::{ExpectedUndo, MoveToken};
pub use review::{MoveUndo, UndoMovePreview, UndoMoveStep};

pub(crate) enum Change {
    BatchRename(std::sync::Arc<[crate::batch_rename::Renamed]>),
    Moved {
        from: PathBuf,
        original_parent: Identity,
        to: PathBuf,
        identity: Identity,
    },
    MadeDirectory {
        path: PathBuf,
        identity: Identity,
    },
    RemovedDirectory {
        from: PathBuf,
        original_parent: Identity,
        original: Identity,
        to: PathBuf,
        permissions: fs::Permissions,
        // Mirror the forward count. A merge of a nonempty directory
        // counts its children, while a staged tree counts every entry.
        counted: bool,
    },
}

pub(crate) struct RestoredFolder {
    directory: Directory,
    original: Identity,
    permissions: fs::Permissions,
}

pub(crate) struct UndoRecord {
    pub(crate) label: &'static str,
    pub(crate) origin: Option<MoveToken>,
    pub(crate) changes: Vec<Change>,
    pub(crate) pending_modes: Vec<RestoredFolder>,
}

pub(crate) fn record(
    shared: &Shared,
    label: &'static str,
    changes: Vec<Change>,
    move_id: Option<&str>,
) {
    if changes.is_empty() {
        return;
    }
    let mut history = shared.undo.lock().unwrap();
    if history.len() == 20 {
        history.remove(0);
    }
    history.push(UndoRecord {
        label,
        origin: move_id.map(MoveToken::new),
        changes,
        pending_modes: Vec::new(),
    });
    drop(history);
    shared.touch();
}

fn verify_item(path: &Path, identity: &Identity) -> Result<(), String> {
    check_ancestors(path).map_err(|error| error.to_string())?;
    if Identity::at(path).as_ref().ok() != Some(identity) {
        return Err(format!("项目已移动或替换：{}", path.display()));
    }
    Ok(())
}

fn verify_original(path: &Path, shared: &Shared, id: &str) -> Result<(), String> {
    check_ancestors(path).map_err(|error| error.to_string())?;
    if !missing(path).map_err(|error| error.to_string())? {
        update(shared, id, |task| {
            task.undo_conflict = Some(path.to_owned())
        });
        return Err(format!("原位置已有同名项目：{}", path.display()));
    }
    Ok(())
}

fn verify_move(
    from: &Path,
    to: &Path,
    identity: &Identity,
    shared: &Shared,
    id: &str,
) -> Result<(), String> {
    verify_item(to, identity)?;
    // On case-insensitive volumes the old spelling may still resolve to
    // the item we just renamed. The commit still uses rename_exclusive.
    if from.parent() == to.parent()
        && from
            .file_name()
            .and_then(|n| n.to_str())
            .zip(to.file_name().and_then(|n| n.to_str()))
            .is_some_and(|(old, new)| old != new && old.to_lowercase() == new.to_lowercase())
        && Identity::at(from).as_ref().ok() == Some(identity)
    {
        return Ok(());
    }
    verify_original(from, shared, id)
}

fn verify_parent(
    from: &Path,
    original: &Identity,
    recreated: &HashMap<PathBuf, Identity>,
) -> Result<(), String> {
    let parent = from.parent().ok_or("原位置无效")?;
    let expected = recreated.get(parent).unwrap_or(original);
    match Identity::at(parent) {
        Ok(found) if &found == expected => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            Err(format!("原文件夹已不存在：{}", parent.display()))
        }
        _ => Err(format!(
            "原文件夹已变更，请核对后再撤销：{}",
            parent.display()
        )),
    }
}

/// An earlier move out of an album can precede a later merge that removed
/// the album itself. Reconnect those earlier records only for the exact
/// folder identity restored by this undo, never by pathname alone.
fn reconnect_parents(shared: &Shared, restored: &[RestoredFolder]) {
    if restored.is_empty() {
        return;
    }
    let known: HashMap<_, _> = restored
        .iter()
        .map(|folder| (folder.directory.path.as_path(), folder))
        .collect();
    for record in shared.undo.lock().unwrap().iter_mut() {
        for change in &mut record.changes {
            let (from, parent) = match change {
                Change::Moved {
                    from,
                    original_parent,
                    ..
                }
                | Change::RemovedDirectory {
                    from,
                    original_parent,
                    ..
                } => (from, original_parent),
                _ => continue,
            };
            if let Some(folder) = from.parent().and_then(|p| known.get(p)) {
                if *parent == folder.original {
                    *parent = folder.directory.identity().clone();
                    if let Some(origin) = record.origin.as_mut() {
                        origin.attempt += 1;
                    }
                }
            }
        }
    }
}

pub(crate) fn reverse(record: &mut UndoRecord, shared: &Shared, id: &str) -> Result<(), String> {
    // Merged and cross-volume moves can remove the original parent. Trust
    // only directories recreated by this undo, including a previous attempt.
    let mut recreated = HashMap::new();
    for folder in &record.pending_modes {
        let dir = &folder.directory;
        dir.check()?;
        recreated.insert(dir.path.clone(), dir.identity().clone());
    }
    let restoring: HashSet<_> = record
        .changes
        .iter()
        .filter_map(|change| match change {
            Change::RemovedDirectory { from, .. } => Some(from.as_path()),
            _ => None,
        })
        .collect();
    // Find collisions before moving any item, including within a merged folder.
    for change in &record.changes {
        if cancelled(shared, id) {
            return Err("任务已取消".into());
        }
        let (from, original_parent) = match change {
            Change::BatchRename(_) => continue,
            Change::Moved {
                from,
                to,
                identity,
                original_parent,
            } => {
                verify_move(from, to, identity, shared, id)?;
                (from, original_parent)
            }
            Change::MadeDirectory { path, identity } => {
                verify_item(path, identity)?;
                continue;
            }
            Change::RemovedDirectory {
                from,
                original_parent,
                ..
            } => {
                verify_original(from, shared, id)?;
                (from, original_parent)
            }
        };
        let parent = from.parent().ok_or("原位置无效")?;
        if !restoring.contains(parent) {
            verify_parent(from, original_parent, &recreated)?;
        }
    }

    // A directory created by this move can follow the reverse mapping only
    // when undo actually removes it. A pre-existing merge destination stays
    // put, even though the source directory is recreated.
    let mut restored = std::collections::HashMap::new();
    while let Some(change) = record.changes.last() {
        if cancelled(shared, id) {
            return Err("任务已取消".into());
        }
        match change {
            Change::BatchRename(changes) => crate::batch_rename::reverse(changes, shared, id)?,
            Change::Moved {
                from,
                to,
                identity,
                original_parent,
            } => {
                update(shared, id, |task| task.current = strpath(to));
                #[cfg(windows)]
                let _paused = crate::directory_watches::pause(to);
                verify_move(from, to, identity, shared, id)?;
                verify_parent(from, original_parent, &recreated)?;
                match rename_exclusive(to, from) {
                    Ok(()) => update(shared, id, |task| {
                        task.completed += 1;
                        task.file_changes.push(FileChange {
                            from: strpath(to),
                            to: Some(strpath(from)),
                            kind: "move".into(),
                        });
                    }),
                    Err(error) if error.kind() == ErrorKind::CrossesDevices => {
                        let source = Source::at(to.clone())?;
                        verify_item(to, identity)?;
                        let parent = Directory::parent(from).map_err(|error| error.to_string())?;
                        if parent.identity()
                            != recreated.get(&parent.path).unwrap_or(original_parent)
                        {
                            return Err(format!("原文件夹已变更：{}", parent.path.display()));
                        }
                        let mut operation = Transfer::new(shared, id, true);
                        let result = operation.stage(&source, from, &parent, None);
                        update(shared, id, |task| {
                            task.file_changes
                                .extend(crate::moved_file_changes(&operation.journal));
                        });
                        result?;
                    }
                    Err(error) => return Err(error.to_string()),
                }
            }
            Change::MadeDirectory { path, identity } => {
                verify_item(path, identity)?;
                match fs::remove_dir(path) {
                    Ok(()) => update(shared, id, |task| {
                        task.file_changes.push(FileChange {
                            from: strpath(path),
                            to: restored.remove(path),
                            kind: "move".into(),
                        })
                    }),
                    // Retain any files added after the original move.
                    Err(error) if error.kind() == ErrorKind::DirectoryNotEmpty => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
            Change::RemovedDirectory {
                from,
                original_parent,
                original,
                to,
                permissions,
                counted,
            } => {
                verify_original(from, shared, id)?;
                verify_parent(from, original_parent, &recreated)?;
                #[cfg(unix)]
                let created = {
                    use std::os::unix::fs::DirBuilderExt;
                    fs::DirBuilder::new().mode(0o700).create(from)
                };
                #[cfg(not(unix))]
                let created = fs::create_dir(from);
                created.map_err(|error| error.to_string())?;
                let directory = Directory::at(from).map_err(|e| e.to_string())?;
                recreated.insert(from.clone(), directory.identity().clone());
                record.pending_modes.push(RestoredFolder {
                    directory,
                    original: original.clone(),
                    permissions: permissions.clone(),
                });
                restored.insert(to.clone(), strpath(from));
                update(shared, id, |task| {
                    task.completed += u64::from(*counted);
                    task.file_changes.push(FileChange {
                        from: strpath(from),
                        to: Some(strpath(from)),
                        kind: "move".into(),
                    })
                });
            }
        }
        record.changes.pop();
    }
    // Parents were recreated first. Restore their access modes last so a
    // restrictive parent never blocks child restoration or a later retry.
    reconnect_parents(shared, &record.pending_modes);
    while let Some(folder) = record.pending_modes.last() {
        let dir = &folder.directory;
        let permissions = &folder.permissions;
        dir.check()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(&dir.path)
                .map_err(|e| e.to_string())?;
            dir.check()?;
            file.set_permissions(permissions.clone())
                .map_err(|e| e.to_string())?;
        }
        #[cfg(windows)]
        if permissions.readonly() {
            fs::set_permissions(&dir.path, permissions.clone()).map_err(|e| e.to_string())?;
        }
        record.pending_modes.pop();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{copy_entry, TaskState};

    #[test]
    fn merged_move_undo_leaves_unrelated_files_and_can_retry_a_collision() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let source = root.join("source");
        let target = root.join("target");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&target).unwrap();
        fs::write(source.join("moved.txt"), b"moved").unwrap();
        fs::write(source.join("same.txt"), b"skipped source").unwrap();
        fs::write(target.join("same.txt"), b"existing target").unwrap();
        let shared = Shared::default();
        shared.tasks.lock().unwrap().insert(
            "task".into(),
            TaskState {
                policy: Some(crate::Decision::Skip),
                ..Default::default()
            },
        );
        let mut record = UndoRecord {
            label: "撤销移动",
            origin: None,
            changes: Vec::new(),
            pending_modes: Vec::new(),
        };
        assert!(!copy_entry(&source, &target, &shared, "task", true, &mut record.changes).unwrap());
        assert_eq!(record.changes.len(), 1);
        assert!(!source.join("moved.txt").exists());
        assert_eq!(fs::read(target.join("moved.txt")).unwrap(), b"moved");
        // Directory enumeration order differs across platforms. If the moved
        // item precedes the skipped item, its forward mutation is flushed at
        // the next transfer checkpoint; undo must append its inverse exactly
        // once regardless of when that earlier event was published.
        let forward_changes = shared.tasks.lock().unwrap()["task"].file_changes.len();
        fs::write(source.join("moved.txt"), b"new at original path").unwrap();
        assert!(reverse(&mut record, &shared, "task").is_err());
        assert_eq!(record.changes.len(), 1);
        assert_eq!(
            shared.tasks.lock().unwrap()["task"].file_changes.len(),
            forward_changes,
            "a rejected undo must not publish any inverse mutation"
        );
        assert_eq!(fs::read(target.join("moved.txt")).unwrap(), b"moved");
        assert_eq!(
            fs::read(source.join("moved.txt")).unwrap(),
            b"new at original path"
        );
        fs::remove_file(source.join("moved.txt")).unwrap();
        reverse(&mut record, &shared, "task").unwrap();
        assert!(record.changes.is_empty());
        assert_eq!(fs::read(source.join("moved.txt")).unwrap(), b"moved");
        assert_eq!(
            fs::read(source.join("same.txt")).unwrap(),
            b"skipped source"
        );
        assert_eq!(
            fs::read(target.join("same.txt")).unwrap(),
            b"existing target"
        );
        assert!(!target.join("moved.txt").exists());
        let tasks = shared.tasks.lock().unwrap();
        let changes = &tasks["task"].file_changes;
        assert_eq!(changes.len(), forward_changes + 1);
        let changes = &changes[forward_changes..];
        assert_eq!(changes[0].from, strpath(&target.join("moved.txt")));
        assert_eq!(changes[0].to, Some(strpath(&source.join("moved.txt"))));
    }

    #[test]
    fn restores_a_directory_tree_and_checks_renamed_file_identity() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let source = root.join("source");
        let target = root.join("target");
        fs::create_dir_all(source.join("empty")).unwrap();
        fs::write(source.join("item.txt"), b"contents").unwrap();
        let shared = Shared::default();
        shared
            .tasks
            .lock()
            .unwrap()
            .insert("task".into(), TaskState::default());
        let mut record = UndoRecord {
            label: "撤销移动",
            origin: None,
            changes: Vec::new(),
            pending_modes: Vec::new(),
        };
        assert!(copy_entry(&source, &target, &shared, "task", true, &mut record.changes).unwrap());
        assert!(!source.exists());
        reverse(&mut record, &shared, "task").unwrap();
        assert!(source.join("empty").is_dir());
        assert_eq!(fs::read(source.join("item.txt")).unwrap(), b"contents");
        assert!(!target.exists());

        let from = source.join("item.txt");
        let to = source.join("renamed.txt");
        rename_exclusive(&from, &to).unwrap();
        record.changes.push(Change::Moved {
            from: from.clone(),
            original_parent: Identity::at(from.parent().unwrap()).unwrap(),
            to: to.clone(),
            identity: Identity::at(&to).unwrap(),
        });
        rename_exclusive(&to, &source.join("elsewhere.txt")).unwrap();
        fs::write(&to, b"unrelated").unwrap();
        assert!(reverse(&mut record, &shared, "task").is_err());
        assert!(!from.exists());
        assert_eq!(fs::read(&to).unwrap(), b"unrelated");
    }
}
