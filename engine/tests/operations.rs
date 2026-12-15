use filepace_engine::{Decision, Engine, Task};
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

struct Fixture {
    engine: Engine,
    root: PathBuf,
    destination: PathBuf,
    _tmp: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        let destination = root.join("destination");
        fs::create_dir(&destination).unwrap();
        let engine = Engine::new(root.join("data")).unwrap();
        Self {
            engine,
            root,
            destination,
            _tmp: tmp,
        }
    }

    fn wait(&self, id: &str, expected: &str) -> Task {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let task = self
                .engine
                .tasks()
                .into_iter()
                .find(|task| task.id == id)
                .expect("task registered before returning to UI");
            if task.status == expected {
                return task;
            }
            assert!(
                task.active() && Instant::now() < deadline,
                "expected {expected}, got {task:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn conflict(&self) -> (String, String) {
        fs::write(self.root.join("name.txt"), b"new").unwrap();
        fs::write(self.destination.join("name.txt"), b"old").unwrap();
        let id = self
            .engine
            .move_items(vec![self.root.join("name.txt")], self.destination.clone())
            .unwrap();
        let conflict = self.wait(&id, "conflict").conflict.unwrap();
        assert_eq!(conflict.source, Some(self.root.join("name.txt")));
        assert_eq!(conflict.destination, self.destination.join("name.txt"));
        (id, conflict.id)
    }
}

#[test]
fn copy_move_and_undo_work_across_window_handles() {
    let f = Fixture::new();
    let other = f.engine.clone();
    let source = f.root.join("文件夹");
    fs::create_dir_all(source.join("empty")).unwrap();
    let bytes = vec![0x6a; 2 * 1024 * 1024 + 73];
    fs::write(source.join("item"), &bytes).unwrap();
    let revision = other.revision();
    let id = f
        .engine
        .copy(vec![source.clone()], f.destination.clone())
        .unwrap();
    let copy = f.wait(&id, "done");
    assert_eq!(copy.total_bytes, Some(bytes.len() as u64));
    assert_eq!(copy.bytes, bytes.len() as u64);
    assert!(other.revision() > revision);
    assert_eq!(fs::read(source.join("item")).unwrap(), bytes);
    assert_eq!(fs::read(f.destination.join("文件夹/item")).unwrap(), bytes);
    assert!(f.destination.join("文件夹/empty").is_dir());

    let target = f.root.join("moved");
    fs::create_dir(&target).unwrap();
    let id = other
        .move_items(vec![source.clone()], target.clone())
        .unwrap();
    f.wait(&id, "done");
    assert!(!source.exists());
    assert_eq!(fs::read(target.join("文件夹/item")).unwrap(), bytes);
    assert!(f.engine.can_undo());
    let changes = other.take_changes();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].from, source.to_string_lossy());
    assert_eq!(changes[0].to.as_deref(), target.join("文件夹").to_str());
    f.wait(&f.engine.undo().unwrap(), "done");
    assert!(!target.join("文件夹").exists());
    assert_eq!(fs::read(source.join("item")).unwrap(), bytes);
    assert_eq!(fs::read(f.destination.join("文件夹/item")).unwrap(), bytes);
    assert!(!other.can_undo());
    assert_eq!(
        fs::read_dir(f.root.join("data/transfer-recovery"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn conflict_token_and_exit_guard_span_the_whole_transaction() {
    let f = Fixture::new();
    let (id, token) = f.conflict();
    assert!(!f.engine.try_close());
    assert!(f.engine.has_active());
    assert!(f
        .engine
        .resolve(&id, "old-token", Decision::Replace, true)
        .is_err());
    assert_eq!(fs::read(f.root.join("name.txt")).unwrap(), b"new");
    assert_eq!(fs::read(f.destination.join("name.txt")).unwrap(), b"old");
    f.engine
        .resolve(&id, &token, Decision::KeepBoth, false)
        .unwrap();
    f.wait(&id, "done");
    assert!(!f.root.join("name.txt").exists());
    assert_eq!(fs::read(f.destination.join("name.txt")).unwrap(), b"old");
    assert_eq!(
        fs::read(f.destination.join("name (2).txt")).unwrap(),
        b"new"
    );
    f.wait(&f.engine.undo().unwrap(), "done");
    assert!(!f.destination.join("name (2).txt").exists());
    assert_eq!(fs::read(f.root.join("name.txt")).unwrap(), b"new");
    assert_eq!(fs::read(f.destination.join("name.txt")).unwrap(), b"old");
    assert!(f.engine.try_close());
    assert!(f.engine.create_file(f.root.clone(), "late".into()).is_err());
    assert!(!f.root.join("late").exists());
}

#[test]
fn paused_queue_can_resume_after_conflict_cancellation() {
    let f = Fixture::new();
    let (id, _) = f.conflict();
    let source = f.root.join("other.txt");
    fs::write(&source, b"contents").unwrap();
    let queued = f
        .engine
        .copy(vec![source.clone()], f.destination.clone())
        .unwrap();
    f.wait(&queued, "queued");
    f.engine.pause(&queued).unwrap();
    f.wait(&queued, "paused");
    f.engine.cancel(&id).unwrap();
    f.wait(&id, "cancelled");
    assert!(!f.destination.join("other.txt").exists());
    assert!(!f.engine.try_close());
    f.engine.resume(&queued).unwrap();
    f.wait(&queued, "done");
    assert_eq!(fs::read(&source).unwrap(), b"contents");
    assert_eq!(
        fs::read(f.destination.join("other.txt")).unwrap(),
        b"contents"
    );
    assert_eq!(fs::read(f.root.join("name.txt")).unwrap(), b"new");
    assert_eq!(fs::read(f.destination.join("name.txt")).unwrap(), b"old");
    assert!(!f.engine.has_active());
}

#[test]
fn queued_move_refuses_source_changed_after_preparation() {
    let f = Fixture::new();
    let (id, token) = f.conflict();
    let source = f.root.join("next");
    fs::write(&source, b"selected").unwrap();
    let queued = f
        .engine
        .move_items(vec![source.clone()], f.destination.clone())
        .unwrap();
    f.wait(&queued, "queued");
    fs::rename(&source, f.root.join("previous")).unwrap();
    fs::write(&source, b"replacement").unwrap();
    f.engine
        .resolve(&id, &token, Decision::Skip, false)
        .unwrap();
    assert_eq!(f.wait(&id, "done").skipped, 1);
    assert!(!f.wait(&queued, "error").errors.is_empty());
    assert_eq!(fs::read(&source).unwrap(), b"replacement");
    assert_eq!(fs::read(f.root.join("previous")).unwrap(), b"selected");
    assert!(!f.destination.join("next").exists());
    assert_eq!(fs::read(f.root.join("name.txt")).unwrap(), b"new");
    assert_eq!(fs::read(f.destination.join("name.txt")).unwrap(), b"old");
}

#[test]
fn create_and_rename_never_overwrite_and_obey_path_checks() {
    let f = Fixture::new();
    assert!(f
        .engine
        .create_file(f.root.clone(), "../escape".into())
        .is_err());
    assert!(f
        .engine
        .create_directory(f.root.clone(), "..".into())
        .is_err());
    let directory = f.root.join("new");
    f.wait(
        &f.engine
            .create_directory(f.root.clone(), "new".into())
            .unwrap(),
        "done",
    );
    f.wait(
        &f.engine
            .create_file(directory.clone(), "无后缀".into())
            .unwrap(),
        "done",
    );
    let source = directory.join("无后缀");
    assert_eq!(fs::read(&source).unwrap(), b"");
    fs::write(&source, b"keep").unwrap();
    fs::write(directory.join("existing"), b"original").unwrap();
    f.wait(
        &f.engine
            .create_file(directory.clone(), "无后缀".into())
            .unwrap(),
        "error",
    );
    f.wait(
        &f.engine.rename(source.clone(), "existing".into()).unwrap(),
        "error",
    );
    assert_eq!(fs::read(&source).unwrap(), b"keep");
    assert_eq!(fs::read(directory.join("existing")).unwrap(), b"original");
    f.wait(
        &f.engine.rename(source.clone(), "renamed".into()).unwrap(),
        "done",
    );
    assert!(!source.exists());
    assert_eq!(fs::read(directory.join("renamed")).unwrap(), b"keep");
    f.wait(&f.engine.undo().unwrap(), "done");
    assert_eq!(fs::read(&source).unwrap(), b"keep");
    assert!(!directory.join("renamed").exists());
    f.wait(
        &f.engine
            .copy(vec![directory.clone()], directory.clone())
            .unwrap(),
        "error",
    );
    assert!(!directory.join("new").exists());
    f.wait(
        &f.engine
            .move_items(vec![source.clone()], directory.clone())
            .unwrap(),
        "error",
    );
    assert_eq!(fs::read(&source).unwrap(), b"keep");
}

#[test]
fn native_queue_roundtrips_zip_and_rejects_nested_selections() {
    let f = Fixture::new();
    let folder = f.root.join("input");
    fs::create_dir(&folder).unwrap();
    let file = folder.join("data.bin");
    fs::write(&file, b"payload").unwrap();
    assert!(f
        .engine
        .preview_trash(vec![folder.clone(), file.clone()])
        .is_err());
    assert_eq!(fs::read(&file).unwrap(), b"payload");
    f.wait(&f.engine.compress(vec![folder.clone()]).unwrap(), "done");
    let zip = f.root.join("input.zip");
    f.wait(
        &f.engine
            .extract(zip.clone(), f.destination.clone())
            .unwrap(),
        "done",
    );
    assert_eq!(
        fs::read(f.destination.join("input/input/data.bin")).unwrap(),
        b"payload"
    );
    assert_eq!(fs::read(&file).unwrap(), b"payload");
    assert!(zip.is_file());
    assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 1);
}

#[test]
fn trash_rechecks_the_whole_preview_before_moving_anything() {
    let f = Fixture::new();
    let first = f.root.join("first");
    let second = f.root.join("second");
    let saved = f.root.join("saved");
    fs::write(&first, b"first").unwrap();
    fs::write(&second, b"original").unwrap();
    assert!(f.engine.preview_trash(vec![]).is_err());
    let preview = f
        .engine
        .preview_trash(vec![first.clone(), second.clone(), first.clone()])
        .unwrap();
    assert_eq!(preview.paths().collect::<Vec<_>>(), [&first, &second]);
    fs::rename(&second, &saved).unwrap();
    fs::write(&second, b"replaced").unwrap();
    let id = f.engine.trash_confirmed(preview).unwrap();
    assert_eq!(f.wait(&id, "error").completed, 0);
    assert_eq!(fs::read(first).unwrap(), b"first");
    assert_eq!(fs::read(second).unwrap(), b"replaced");
    assert_eq!(fs::read(saved).unwrap(), b"original");
}

#[test]
fn trash_rejects_a_changed_source_after_confirmation_while_queued() {
    let f = Fixture::new();
    let (pending, _) = f.conflict();
    let item = f.root.join("item");
    fs::write(&item, b"initial").unwrap();
    let preview = f.engine.preview_trash(vec![item.clone()]).unwrap();
    let id = f.engine.trash_confirmed(preview).unwrap();
    f.wait(&id, "queued");
    fs::write(&item, b"edited while waiting").unwrap();
    f.engine.cancel(&pending).unwrap();
    f.wait(&pending, "cancelled");
    assert_eq!(f.wait(&id, "error").completed, 0);
    assert_eq!(fs::read(item).unwrap(), b"edited while waiting");
}

#[test]
fn clearing_history_preserves_interruptions_until_individually_acknowledged() {
    let mut f = Fixture::new();
    let folder = f.root.join("data/transfer-recovery");
    let stage = f.root.join("staged");
    fs::write(&stage, b"keep").unwrap();
    let journal = folder.join("one.json");
    let other = folder.join("two.json");
    let record = serde_json::json!({
        "id": "one", "task": "copy", "source": null, "target": f.destination,
        "stage": stage, "backup": null, "moving": false, "phase": "copy"
    });
    fs::write(&journal, record.to_string()).unwrap();
    fs::write(&other, b"unreadable record").unwrap();
    f.engine = Engine::new(f.root.join("data")).unwrap();
    let engine = &f.engine;
    assert_eq!(engine.tasks().len(), 2);
    assert!(engine.tasks().iter().all(Task::is_recovery));
    let completed = engine.create_file(f.root.clone(), "new".into()).unwrap();
    f.wait(&completed, "done");
    assert_eq!(engine.tasks().len(), 3);
    engine.clear_history();
    assert_eq!(engine.tasks().len(), 2);
    assert!(engine.tasks().iter().all(Task::is_recovery));
    assert!(engine.acknowledge_recovery("recovery-../staged").is_err());
    assert_eq!(fs::read_to_string(&journal).unwrap(), record.to_string());
    engine.acknowledge_recovery("recovery-one").unwrap();
    assert!(!journal.exists());
    assert_eq!(engine.tasks().len(), 1);
    assert!(engine.acknowledge_recovery("recovery-one").is_err());
    fs::rename(&other, folder.join("saved")).unwrap();
    fs::write(&other, b"replacement").unwrap();
    assert!(engine.acknowledge_recovery("recovery-two").is_err());
    assert_eq!(engine.tasks().len(), 1);
    assert_eq!(fs::read(other).unwrap(), b"replacement");
    assert_eq!(fs::read(stage).unwrap(), b"keep");
}

#[test]
fn batch_rename_preview_is_checked_again_and_undone_as_one_operation() {
    let f = Fixture::new();
    let one = f.root.join("one");
    let two = f.root.join("two");
    fs::write(&one, b"1").unwrap();
    fs::write(&two, b"2").unwrap();
    let edits = |a: &str, b: &str| vec![(one.clone(), a.to_owned()), (two.clone(), b.to_owned())];
    assert!(f
        .engine
        .preview_batch_rename(edits("same", "SAME"))
        .is_err());
    assert!(f
        .engine
        .preview_batch_rename(edits("../outside", "other"))
        .is_err());
    let preview = f
        .engine
        .preview_batch_rename(edits("first", "second"))
        .unwrap();
    assert_eq!(preview.changes().len(), 2);
    fs::write(f.root.join("second"), b"unrelated").unwrap();
    f.wait(&f.engine.batch_rename(preview).unwrap(), "error");
    assert!(!f.root.join("first").exists());
    assert_eq!(fs::read(f.root.join("second")).unwrap(), b"unrelated");
    assert_eq!(fs::read(&one).unwrap(), b"1");
    assert_eq!(fs::read(&two).unwrap(), b"2");

    let swap = f.engine.preview_batch_rename(edits("two", "one")).unwrap();
    assert_eq!(swap.changes().next(), Some((one.as_path(), two.as_path())));
    assert_eq!(
        f.wait(&f.engine.batch_rename(swap).unwrap(), "done")
            .completed,
        2
    );
    assert_eq!(fs::read(&one).unwrap(), b"2");
    assert_eq!(fs::read(&two).unwrap(), b"1");
    f.wait(&f.engine.undo().unwrap(), "done");
    assert_eq!(fs::read(&one).unwrap(), b"1");
    assert_eq!(fs::read(&two).unwrap(), b"2");
    assert!(!f.engine.can_undo());
    assert_eq!(
        fs::read_dir(f.root.join("data/transfer-recovery"))
            .unwrap()
            .count(),
        0
    );
    assert!(!fs::read_dir(&f.root).unwrap().any(|item| item
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".filepace-stage-")));
}

#[test]
fn replacement_never_displaces_a_source_or_its_siblings() {
    let f = Fixture::new();
    let source = f.destination.join("destination");
    fs::write(&source, b"data").unwrap();
    fs::write(f.destination.join("other"), b"other").unwrap();
    let id = f
        .engine
        .move_items(vec![source.clone()], f.root.clone())
        .unwrap();
    f.wait(&id, "error");
    assert_eq!(fs::read(&source).unwrap(), b"data");
    assert_eq!(fs::read(f.destination.join("other")).unwrap(), b"other");
    let zip = f.destination.join("destination.zip");
    fs::write(&zip, b"must survive").unwrap();
    f.wait(
        &f.engine.extract(zip.clone(), f.root.clone()).unwrap(),
        "error",
    );
    assert_eq!(fs::read(zip).unwrap(), b"must survive");
    assert_eq!(fs::read(source).unwrap(), b"data");
}

#[test]
fn metadata_tasks_recheck_identity_and_skip_duplicate_paths() {
    use std::sync::{Arc, Mutex};
    let f = Fixture::new();
    let (id, _) = f.conflict();
    let original = f.root.join("selected");
    let other = f.root.join("other");
    fs::write(&original, b"selected").unwrap();
    fs::write(&other, b"other").unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let calls = seen.clone();
    let edit = f
        .engine
        .edit_metadata(
            vec![original.clone(), other.clone(), other.clone()],
            move |path| {
                calls.lock().unwrap().push(path.to_owned());
                Ok(())
            },
        )
        .unwrap();
    f.wait(&edit, "queued");
    fs::rename(&original, f.root.join("old")).unwrap();
    fs::write(&original, b"replacement").unwrap();
    f.engine.cancel(&id).unwrap();
    f.wait(&id, "cancelled");
    let result = f.wait(&edit, "error");
    assert_eq!(result.errors.len(), 1);
    assert_eq!(result.completed, 1);
    assert_eq!(&*seen.lock().unwrap(), std::slice::from_ref(&other));
    assert_eq!(fs::read(&original).unwrap(), b"replacement");
    assert_eq!(fs::read(f.root.join("old")).unwrap(), b"selected");
    assert_eq!(fs::read(other).unwrap(), b"other");
}

#[test]
fn restoring_an_unlisted_path_is_rejected_without_touching_it() {
    let f = Fixture::new();
    let path = f.root.join("unlisted");
    fs::write(&path, b"unlisted bytes").unwrap();
    assert!(f
        .engine
        .restore_trash(
            vec![path.to_string_lossy().into_owned()],
            Some(f.destination.clone())
        )
        .is_err());
    assert!(f.engine.restore_trash(vec![], None).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"unlisted bytes");
    assert_eq!(fs::read_dir(f.destination).unwrap().count(), 0);
    assert!(f.engine.tasks().is_empty());
}

#[cfg(unix)]
#[test]
fn metadata_operations_refuse_links_to_unselected_files() {
    let f = Fixture::new();
    let outside = f.root.join("other");
    fs::write(&outside, b"retained").unwrap();
    let link = f.root.join("link");
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    let id = f
        .engine
        .edit_metadata(vec![link.clone()], |_| Err("unexpected edit".into()))
        .unwrap();
    let task = f.wait(&id, "error");
    assert_eq!(task.completed, 0);
    assert!(!task.errors[0].contains("unexpected edit"));
    assert_eq!(fs::read_link(link).unwrap(), outside);
    assert_eq!(fs::read(outside).unwrap(), b"retained");
}

#[test]
fn cut_verifies_every_original_even_before_first_paste_and_after_queueing() {
    use filepace_engine::CutSelection;
    for queued in [false, true] {
        let f = Fixture::new();
        let first = f.root.join("first.txt");
        let second = f.root.join("second.txt");
        let original = f.root.join("saved.txt");
        fs::write(&first, b"first").unwrap();
        fs::write(&second, b"saved").unwrap();
        let files = vec![first.clone(), second.clone()];
        let cut = CutSelection::capture(files.clone(), &false.into()).unwrap();
        assert_eq!(cut.paths(), files);
        let replace = || {
            fs::rename(&second, &original).unwrap();
            fs::write(&second, b"other").unwrap();
        };
        let pending = queued.then(|| f.conflict());
        if !queued {
            replace();
        }
        let id = f.engine.move_cut(cut, f.destination.clone()).unwrap();
        if let Some((pending, _)) = pending {
            f.wait(&id, "queued");
            replace();
            f.engine.cancel(&pending).unwrap();
        }
        assert_eq!(f.wait(&id, "error").completed, 0);
        assert_eq!(fs::read(&first).unwrap(), b"first");
        assert_eq!(fs::read(&second).unwrap(), b"other");
        assert_eq!(fs::read(&original).unwrap(), b"saved");
        assert!(!f.destination.join("first.txt").exists());
        assert!(!f.destination.join("second.txt").exists());
    }
}

#[test]
fn same_folder_copy_has_a_unique_name_and_never_merges_or_overwrites() {
    let f = Fixture::new();
    let file = f.root.join("draft.txt");
    let folder = f.root.join("draft.v1");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("child"), b"child").unwrap();
    fs::write(&file, b"file").unwrap();
    fs::write(f.root.join("draft (2).txt"), b"other").unwrap();
    let id = f
        .engine
        .copy(vec![file.clone(), folder.clone()], f.root.clone())
        .unwrap();
    assert_eq!(
        f.wait(&id, "done").output,
        Some(f.root.join("draft (3).txt"))
    );
    assert_eq!(fs::read(&file).unwrap(), b"file");
    assert_eq!(fs::read(f.root.join("draft (2).txt")).unwrap(), b"other");
    assert_eq!(fs::read(f.root.join("draft (3).txt")).unwrap(), b"file");
    assert_eq!(fs::read(folder.join("child")).unwrap(), b"child");
    assert_eq!(
        fs::read(f.root.join("draft.v1 (2)/child")).unwrap(),
        b"child"
    );
    let id = f
        .engine
        .copy(vec![folder.clone(), folder.join("child")], f.root.clone())
        .unwrap();
    f.wait(&id, "error");
    assert!(!f.root.join("draft.v1 (3)").exists());
}

#[test]
fn conflict_policy_only_skips_other_regular_files_in_this_task() {
    let f = Fixture::new();
    let sources = ["first", "second", "folder"].map(|name| f.root.join(name));
    for source in &sources {
        fs::write(source, b"original").unwrap();
    }
    for name in ["first", "second"] {
        fs::write(f.destination.join(name), b"other").unwrap();
    }
    fs::create_dir(f.destination.join("folder")).unwrap();
    fs::write(f.destination.join("folder/keep"), b"untouched").unwrap();
    let id = f
        .engine
        .copy(sources.to_vec(), f.destination.clone())
        .unwrap();
    let conflict = f.wait(&id, "conflict").conflict.unwrap();
    assert!(conflict.can_apply_all);
    assert_eq!(conflict.source_info.unwrap().size, Some(8));
    let info = conflict.destination_info.unwrap();
    assert_eq!(info.size, Some(5));
    assert!(info.modified.is_some());
    f.engine
        .resolve(&id, &conflict.id, Decision::Skip, true)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let folder = loop {
        let next = f.wait(&id, "conflict").conflict.unwrap();
        if next.id != conflict.id {
            break next;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(!folder.can_apply_all);
    assert_eq!(folder.destination_info.unwrap().kind, "文件夹");
    assert!(f
        .engine
        .resolve(&id, &folder.id, Decision::Replace, true)
        .is_err());
    f.engine
        .resolve(&id, &folder.id, Decision::KeepBoth, false)
        .unwrap();
    let done = f.wait(&id, "done");
    assert_eq!((done.completed, done.skipped, done.error_count), (1, 2, 0));
    assert_eq!(
        fs::read(f.destination.join("folder/keep")).unwrap(),
        b"untouched"
    );
    assert_eq!(
        fs::read(f.destination.join("folder (2)")).unwrap(),
        b"original"
    );
    for source in &sources {
        assert_eq!(fs::read(source).unwrap(), b"original");
    }
    for name in ["first", "second"] {
        assert_eq!(fs::read(f.destination.join(name)).unwrap(), b"other");
    }
    let (id, _) = f.conflict();
    f.engine.cancel(&id).unwrap();
    f.wait(&id, "cancelled");
}

#[test]
fn metadata_batch_commits_before_pause_and_cancel_and_only_counts_saved_edits() {
    use std::sync::mpsc;
    for pause in [true, false] {
        let f = Fixture::new();
        let paths = (0..6)
            .map(|i| {
                let path = f.root.join(i.to_string());
                fs::write(&path, b"untouched").unwrap();
                path
            })
            .collect::<Vec<_>>();
        let (started, ready) = mpsc::channel();
        let (go, resume) = mpsc::channel();
        let (save, commits) = mpsc::channel();
        let mut first = true;
        let id = f
            .engine
            .edit_metadata_batched(
                paths.clone(),
                4,
                || Ok(Vec::new()),
                move |batch, path| {
                    batch.push(path.to_owned());
                    if first {
                        first = false;
                        started.send(()).unwrap();
                        resume.recv_timeout(Duration::from_secs(5)).unwrap();
                    }
                    Ok(())
                },
                move |batch| {
                    save.send(batch).unwrap();
                    Ok(())
                },
            )
            .unwrap();
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        if pause {
            f.engine.pause(&id).unwrap();
        } else {
            f.engine.cancel(&id).unwrap();
        }
        go.send(()).unwrap();
        let task = f.wait(&id, if pause { "paused" } else { "cancelled" });
        assert_eq!(task.completed, 1);
        assert_eq!(commits.try_recv().unwrap(), paths[..1]);
        if pause {
            let second = f
                .engine
                .edit_metadata(vec![paths[2].clone()], |_| Ok(()))
                .unwrap();
            f.wait(&second, "done");
            f.engine.resume(&id).unwrap();
            assert_eq!(f.wait(&id, "done").completed, 6);
            assert_eq!(commits.try_recv().unwrap(), paths[1..5]);
            assert_eq!(commits.try_recv().unwrap(), paths[5..]);
        }
        assert!(commits.try_recv().is_err());
        let failed = f
            .engine
            .edit_metadata_batched(
                paths.clone(),
                4,
                || Ok(()),
                |_, _| Ok(()),
                |_| Err("disk unavailable".into()),
            )
            .unwrap();
        let task = f.wait(&failed, "error");
        assert_eq!(task.completed, 0);
        assert!(task.errors[0].contains("disk unavailable"));
        assert!(paths
            .iter()
            .all(|path| fs::read(path).unwrap() == b"untouched"));
    }
}

#[test]
fn task_snapshots_bound_errors_and_allow_paged_review() {
    let f = Fixture::new();
    let paths = (0..117)
        .map(|i| {
            let path = f.root.join(i.to_string());
            fs::write(&path, b"unchanged").unwrap();
            path
        })
        .collect::<Vec<_>>();
    let id = f
        .engine
        .edit_metadata(paths.clone(), |_| Err("read only".into()))
        .unwrap();
    let task = f.wait(&id, "error");
    assert_eq!(task.errors.len(), 100);
    assert_eq!(task.error_count, 117);
    assert_eq!(f.engine.task_errors(&id, 100, 100).len(), 17);
    assert!(f.engine.task_errors(&id, 116, 1)[0].contains("116"));
    assert!(paths
        .iter()
        .all(|path| fs::read(path).unwrap() == b"unchanged"));
}

fn difference_index(report: &filepace_engine::Comparison, name: &str) -> usize {
    report
        .rows()
        .iter()
        .position(|row| row.name() == name)
        .unwrap()
}

#[test]
fn compares_all_names_and_checks_same_size_same_time_content_without_writing() {
    use filepace_engine::{Comparison, DifferenceKind::*};
    let f = Fixture::new();
    let left = f.root.join("left");
    fs::create_dir(&left).unwrap();
    for (dir, contents) in [(&left, b"abc"), (&f.destination, b"def")] {
        let file = dir.join("same-time");
        fs::write(&file, contents).unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_600_000_000))
            .unwrap();
        fs::create_dir(dir.join("folder")).unwrap();
        fs::write(dir.join("folder/file"), contents).unwrap();
        fs::write(dir.join("same-data"), vec![0; 400_000]).unwrap();
    }
    for i in 0..515 {
        fs::write(left.join(format!("doc{i}")), b"untouched").unwrap();
    }
    let cancel = false.into();
    let quick = Comparison::read(&left, &f.destination, false, &cancel).unwrap();
    assert_eq!(quick.rows().len(), 518);
    assert_eq!(
        quick.rows()[difference_index(&quick, "same-time")].kind(),
        Same
    );
    let report = Comparison::read(&left, &f.destination, true, &cancel).unwrap();
    let row = |name| &report.rows()[difference_index(&report, name)];
    assert!(report.by_content());
    assert_eq!(row("same-time").kind(), Changed);
    assert!(row("same-time").can_copy(1));
    assert_eq!(row("same-data").kind(), Same);
    assert_eq!(row("folder").kind(), Folder);
    assert!(!row("folder").can_copy(0));
    assert_eq!(row("doc514").kind(), Left);
    assert!(!row("doc514").can_copy(1));
    assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 3);
    assert_eq!(fs::read(left.join("same-time")).unwrap(), b"abc");
    assert_eq!(fs::read(f.destination.join("same-time")).unwrap(), b"def");
    assert!(Comparison::read(&left, &left, false, &cancel).is_err());
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(Comparison::read(&left, &f.destination, false, &cancel).is_err());
}

#[test]
fn compared_copy_preserves_unselected_data_and_checks_every_source_and_destination() {
    use filepace_engine::Comparison;
    use std::sync::Arc;
    let f = Fixture::new();
    let left = f.root.join("left");
    fs::create_dir(&left).unwrap();
    for (name, bytes) in [("added", "a"), ("changed", "changed"), ("other", "other")] {
        fs::write(left.join(name), bytes).unwrap();
    }
    fs::write(f.destination.join("changed"), "old").unwrap();
    fs::write(f.destination.join("right"), "keep").unwrap();
    let report =
        || Arc::new(Comparison::read(&left, &f.destination, false, &false.into()).unwrap());
    let first = report();
    let picked = |list: &Comparison| {
        vec![
            difference_index(list, "added"),
            difference_index(list, "changed"),
        ]
    };
    let copy = |list: Arc<Comparison>| {
        f.engine
            .copy_compared(list.clone(), 0, picked(&list))
            .unwrap()
    };
    fs::write(left.join("changed"), "replacement").unwrap();
    let failed = f.wait(&copy(first), "error");
    assert_eq!(failed.completed, 0);
    assert!(!f.destination.join("added").exists());
    let next = report();
    let (block, _) = f.conflict();
    let id = copy(next);
    f.wait(&id, "queued");
    fs::write(f.destination.join("changed"), "keep new").unwrap();
    f.engine.cancel(&block).unwrap();
    f.wait(&block, "cancelled");
    assert_eq!(f.wait(&id, "error").completed, 0);
    assert!(!f.destination.join("added").exists());
    let id = copy(report());
    let token = f.wait(&id, "conflict").conflict.unwrap().id;
    f.engine
        .resolve(&id, &token, Decision::KeepBoth, false)
        .unwrap();
    assert_eq!(f.wait(&id, "done").completed, 2);
    assert_eq!(fs::read(left.join("added")).unwrap(), b"a");
    assert_eq!(fs::read(f.destination.join("added")).unwrap(), b"a");
    assert_eq!(fs::read(left.join("changed")).unwrap(), b"replacement");
    assert_eq!(
        fs::read(f.destination.join("changed (2)")).unwrap(),
        b"replacement"
    );
    assert_eq!(
        fs::read(f.destination.join("changed")).unwrap(),
        b"keep new"
    );
    assert_eq!(fs::read(f.destination.join("right")).unwrap(), b"keep");
    assert!(!f.destination.join("other").exists());
}

#[test]
fn missing_comparison_target_cannot_turn_into_a_directory_merge() {
    use filepace_engine::Comparison;
    let f = Fixture::new();
    let left = f.root.join("left");
    fs::create_dir_all(left.join("folder")).unwrap();
    fs::write(left.join("folder/source"), "source").unwrap();
    let report = Comparison::read(&left, &f.destination, false, &false.into()).unwrap();
    fs::create_dir(f.destination.join("folder")).unwrap();
    fs::write(f.destination.join("folder/existing"), "existing").unwrap();
    let id = f.engine.copy_compared(report.into(), 0, vec![0]).unwrap();
    f.wait(&id, "error");
    assert!(!f.destination.join("folder/source").exists());
    assert_eq!(fs::read(left.join("folder/source")).unwrap(), b"source");
    assert_eq!(
        fs::read(f.destination.join("folder/existing")).unwrap(),
        b"existing"
    );
}

fn zip_fixture(path: &std::path::Path, inside: &str, bytes: &[u8]) {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    zip.start_file(inside, zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(bytes).unwrap();
    zip.finish().unwrap();
}

#[test]
fn extracts_all_selected_archives_only_after_preflight_and_tracks_committed_outputs() {
    let f = Fixture::new();
    let a = f.root.join("A.zip");
    let b = f.root.join("B.ZIP");
    zip_fixture(&a, "dir/a.txt", b"alpha");
    zip_fixture(&b, "b.txt", b"bravo");
    let old = [fs::read(&a).unwrap(), fs::read(&b).unwrap()];
    let invalid = f.root.join("broken.zip");
    fs::write(&invalid, b"bad zip").unwrap();
    let id = f
        .engine
        .extract_many(vec![a.clone(), invalid.clone()], f.destination.clone())
        .unwrap();
    assert_eq!(f.wait(&id, "error").completed, 0);
    assert!(!f.destination.join("A").exists());
    assert_eq!(fs::read(&invalid).unwrap(), b"bad zip");
    let id = f
        .engine
        .extract_many(vec![a.clone(), b.clone()], f.destination.clone())
        .unwrap();
    let task = f.wait(&id, "done");
    assert_eq!(task.completed, 2);
    assert_eq!(task.output, Some(f.destination.join("A")));
    assert_eq!(
        fs::read(f.destination.join("A/dir/a.txt")).unwrap(),
        b"alpha"
    );
    assert_eq!(fs::read(f.destination.join("B/b.txt")).unwrap(), b"bravo");
    assert_eq!(fs::read(&a).unwrap(), old[0]);
    assert_eq!(fs::read(&b).unwrap(), old[1]);
    let id = f
        .engine
        .extract_many(vec![a.clone(), b.clone()], f.destination.clone())
        .unwrap();
    let token = f.wait(&id, "conflict").conflict.unwrap().id;
    f.engine
        .resolve(&id, &token, Decision::Skip, false)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let conflict = f.wait(&id, "conflict").conflict.unwrap();
        if conflict.id != token {
            f.engine
                .resolve(&id, &conflict.id, Decision::KeepBoth, false)
                .unwrap();
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(3));
    }
    let task = f.wait(&id, "done");
    assert_eq!((task.skipped, task.completed), (1, 1));
    assert_eq!(
        fs::read(f.destination.join("B (2)/b.txt")).unwrap(),
        b"bravo"
    );
    assert_eq!(fs::read(&a).unwrap(), old[0]);
    assert_eq!(fs::read(&b).unwrap(), old[1]);
}

#[test]
fn one_extraction_must_not_displace_a_different_selected_archive() {
    let f = Fixture::new();
    fs::create_dir(f.destination.join("A")).unwrap();
    let a = f.root.join("A.zip");
    let b = f.destination.join("A/B.zip");
    zip_fixture(&a, "a", b"a");
    zip_fixture(&b, "b", b"b");
    let old = [fs::read(&a).unwrap(), fs::read(&b).unwrap()];
    let id = f
        .engine
        .extract_many(vec![a.clone(), b.clone()], f.destination.clone())
        .unwrap();
    assert_eq!(f.wait(&id, "error").completed, 0);
    assert_eq!(fs::read(a).unwrap(), old[0]);
    assert_eq!(fs::read(b).unwrap(), old[1]);
    assert!(!f.destination.join("A/a").exists());
}

#[test]
fn duplicates_in_search_results_keep_their_own_parents() {
    let f = Fixture::new();
    let a = f.root.join("a.txt");
    let b = f.destination.join("a.txt");
    fs::write(&a, b"left").unwrap();
    fs::write(&b, b"right").unwrap();
    let id = f.engine.duplicate(vec![a.clone(), b.clone()]).unwrap();
    assert_eq!(f.wait(&id, "done").completed, 2);
    for (item, expected) in [(&a, "left"), (&b, "right")] {
        assert_eq!(fs::read_to_string(item).unwrap(), expected);
        assert_eq!(
            fs::read_to_string(item.with_file_name("a (2).txt")).unwrap(),
            expected
        );
    }
}

#[test]
fn batch_rename_reports_original_row_and_undo_only_accepts_the_reviewed_operation() {
    let f = Fixture::new();
    let a = f.root.join("一.txt");
    let b = f.root.join("二.txt");
    let c = f.root.join("三.txt");
    let d = f.root.join("四.txt");
    for path in [&a, &b, &c, &d] {
        fs::write(path, path.file_name().unwrap().to_str().unwrap()).unwrap();
    }
    for name in ["一.txt", "三.txt", "../bad"] {
        let problem = f
            .engine
            .check_batch_rename(vec![(a.clone(), "一.txt".into()), (b.clone(), name.into())])
            .unwrap_err();
        assert_eq!(problem.index, Some(1));
        assert!(!problem.message.is_empty());
    }
    let change = |first: &PathBuf, second: &PathBuf, prefix: &str| {
        let plan = f
            .engine
            .check_batch_rename(vec![
                (first.clone(), format!("{prefix}-1.txt")),
                (second.clone(), format!("{prefix}-2.txt")),
            ])
            .unwrap();
        let id = f.engine.batch_rename(plan).unwrap();
        f.wait(&id, "done");
    };
    change(&a, &b, "甲");
    let other = f.engine.clone();
    let review = other.preview_undo_rename().unwrap();
    assert_eq!(review.changes().len(), 2);
    assert_eq!(
        review.changes().next(),
        Some((f.root.join("甲-1.txt").as_path(), a.as_path()))
    );
    change(&c, &d, "乙");
    let task = f.wait(&other.undo_rename(review).unwrap(), "error");
    assert!(task.errors.join("").contains("撤销记录已变化"));
    for (path, contents) in [
        ("甲-1.txt", "一.txt"),
        ("甲-2.txt", "二.txt"),
        ("乙-1.txt", "三.txt"),
        ("乙-2.txt", "四.txt"),
    ] {
        assert_eq!(fs::read_to_string(f.root.join(path)).unwrap(), contents);
    }
    for _ in 0..2 {
        let review = other.preview_undo_rename().unwrap();
        f.wait(&f.engine.undo_rename(review).unwrap(), "done");
    }
    assert!(other.preview_undo_rename().is_none());
    for path in [&a, &b, &c, &d] {
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            path.file_name().unwrap().to_str().unwrap()
        );
    }
}

#[test]
fn retry_one_uncommitted_file_rechecks_both_ends_and_asks_again() {
    for (moving, change) in [
        (false, "none"),
        (true, "none"),
        (true, "source"),
        (false, "destination"),
    ] {
        let f = Fixture::new();
        let ok = f.root.join("ok.txt");
        let failed = f.root.join("failed.txt");
        fs::write(&ok, b"first").unwrap();
        fs::write(&failed, b"second").unwrap();
        fs::write(f.destination.join("failed.txt"), b"keep").unwrap();
        let sources = vec![ok.clone(), failed.clone()];
        let id = if moving {
            let cut = filepace_engine::CutSelection::capture(sources, &false.into()).unwrap();
            f.engine.move_cut(cut, f.destination.clone())
        } else {
            f.engine.copy(sources, f.destination.clone())
        }
        .unwrap();
        let conflict = f.wait(&id, "conflict").conflict.unwrap();
        let saved = f.root.join("saved");
        fs::rename(&f.destination, &saved).unwrap();
        fs::create_dir(&f.destination).unwrap();
        f.engine
            .resolve(&id, &conflict.id, Decision::KeepBoth, true)
            .unwrap();
        let task = f.wait(&id, "error");
        assert_eq!((task.completed, task.error_count), (1, 1));
        assert_eq!(fs::read(saved.join("ok.txt")).unwrap(), b"first");
        assert_eq!(fs::read(saved.join("failed.txt")).unwrap(), b"keep");
        assert_eq!(fs::read(&failed).unwrap(), b"second");
        assert_eq!(ok.exists(), !moving);
        assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 0);
        assert_eq!(
            f.engine.retry_destination(&id, 0),
            Some(f.destination.join("failed.txt"))
        );
        if change != "destination" {
            fs::remove_dir(&f.destination).unwrap();
            fs::rename(&saved, &f.destination).unwrap();
        }
        if change == "source" {
            fs::rename(&failed, f.root.join("original.txt")).unwrap();
            fs::write(&failed, b"replacement").unwrap();
        }
        let retry = f.engine.retry_transfer(&id, 0).unwrap();
        assert!(f.engine.clone().retry_transfer(&id, 0).is_err());
        assert!(f.engine.retry_destination(&id, 0).is_none());
        if change == "none" {
            let conflict = f.wait(&retry, "conflict").conflict.unwrap();
            f.engine
                .resolve(&retry, &conflict.id, Decision::KeepBoth, false)
                .unwrap();
            let done = f.wait(&retry, "done");
            assert_eq!(done.completed, 1);
            assert_eq!(
                fs::read(f.destination.join("failed (2).txt")).unwrap(),
                b"second"
            );
            assert_eq!(fs::read(f.destination.join("ok.txt")).unwrap(), b"first");
            assert_eq!(fs::read(f.destination.join("failed.txt")).unwrap(), b"keep");
            assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 3);
            assert_eq!(failed.exists(), !moving);
            if !moving {
                assert_eq!(fs::read(&failed).unwrap(), b"second");
            }
        } else {
            assert_eq!(f.wait(&retry, "error").completed, 0);
            assert!(f.engine.retry_destination(&retry, 0).is_none());
            if change == "source" {
                assert_eq!(fs::read(f.root.join("original.txt")).unwrap(), b"second");
                assert_eq!(fs::read(&failed).unwrap(), b"replacement");
                assert_eq!(fs::read(f.destination.join("failed.txt")).unwrap(), b"keep");
            } else {
                assert_eq!(fs::read(&failed).unwrap(), b"second");
                assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 0);
            }
        }
    }
}

#[test]
fn queued_creation_and_compression_refuse_replaced_inputs() {
    for replace_folder in [true, false] {
        let f = Fixture::new();
        let (block, token) = f.conflict();
        let dir = f.root.join("folder");
        fs::create_dir(&dir).unwrap();
        let file = dir.join("input.txt");
        let other = dir.join("other");
        fs::write(&file, b"original").unwrap();
        fs::write(&other, b"second").unwrap();
        let mut jobs = vec![
            f.engine.compress(vec![file.clone()]).unwrap(),
            f.engine
                .compress(vec![other.clone(), file.clone()])
                .unwrap(),
        ];
        if replace_folder {
            jobs.push(f.engine.create_file(dir.clone(), "new".into()).unwrap());
            jobs.push(
                f.engine
                    .create_directory(dir.clone(), "sub".into())
                    .unwrap(),
            );
        }
        for job in &jobs {
            f.wait(job, "queued");
        }
        let backup = f.root.join("backup");
        let original = if replace_folder {
            fs::rename(&dir, &backup).unwrap();
            fs::create_dir(&dir).unwrap();
            fs::write(&other, b"second").unwrap();
            backup.join("input.txt")
        } else {
            fs::rename(&file, &backup).unwrap();
            backup
        };
        fs::write(&file, b"replaced").unwrap();
        f.engine
            .resolve(&block, &token, Decision::Skip, false)
            .unwrap();
        for job in &jobs {
            assert_eq!(f.wait(job, "error").completed, 0);
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        assert_eq!(fs::read(&original).unwrap(), b"original");
        assert_eq!(fs::read(&file).unwrap(), b"replaced");
        assert_eq!(fs::read(&other).unwrap(), b"second");
        assert_eq!(fs::read(f.root.join("name.txt")).unwrap(), b"new");
        assert_eq!(fs::read(f.destination.join("name.txt")).unwrap(), b"old");
    }
}

#[test]
#[ignore = "measures batches of small files with a durable recovery journal"]
fn benchmark_small_copies() {
    for count in [60, 500, 1000] {
        let f = Fixture::new();
        let folder = f.root.join("inputs");
        fs::create_dir(&folder).unwrap();
        let paths = (0..count)
            .map(|i| {
                let file = folder.join(format!("file-{i}.txt"));
                fs::write(&file, format!("content-{i}")).unwrap();
                file
            })
            .collect::<Vec<_>>();
        for run in 0..if count == 60 { 3 } else { 1 } {
            for as_folder in [run % 2 != 0, run % 2 == 0] {
                let dest = f.destination.join(format!("out-{run}-{as_folder}"));
                fs::create_dir(&dest).unwrap();
                let input = if as_folder {
                    vec![folder.clone()]
                } else {
                    paths.clone()
                };
                let start = Instant::now();
                let task = f.engine.copy(input, dest.clone()).unwrap();
                let deadline = start + Duration::from_secs(180);
                while f.engine.has_active() {
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(1));
                }
                eprintln!("n={count} folder={as_folder} {:?}", start.elapsed());
                f.wait(&task, "done");
                let out = if as_folder { dest.join("inputs") } else { dest };
                assert_eq!(fs::read_dir(&out).unwrap().count(), count);
                for (i, file) in paths.iter().enumerate() {
                    let expected = format!("content-{i}");
                    assert_eq!(fs::read(file).unwrap(), expected.as_bytes());
                    assert_eq!(
                        fs::read(out.join(file.file_name().unwrap())).unwrap(),
                        expected.as_bytes()
                    );
                }
            }
        }
    }
}

#[test]
fn small_copy_batches_keep_committed_items_and_handle_a_later_conflict() {
    let f = Fixture::new();
    let files = (0..67)
        .map(|i| {
            let path = f.root.join(format!("file-{i:02}"));
            fs::write(&path, [i]).unwrap();
            path
        })
        .collect::<Vec<_>>();
    let existing = f.destination.join("file-65");
    fs::write(&existing, b"old").unwrap();
    let id = f.engine.copy(files.clone(), f.destination.clone()).unwrap();
    let conflict = f.wait(&id, "conflict").conflict.unwrap();
    f.engine
        .resolve(&id, &conflict.id, Decision::Skip, false)
        .unwrap();
    assert_eq!(f.wait(&id, "done").completed, 66);
    for (index, path) in files.iter().enumerate() {
        assert_eq!(fs::read(path).unwrap(), [index as u8]);
        let dest = fs::read(f.destination.join(path.file_name().unwrap())).unwrap();
        if index == 65 {
            assert_eq!(dest, b"old");
        } else {
            assert_eq!(dest, [index as u8]);
        }
    }
    assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 67);
    assert_eq!(
        fs::read_dir(f.root.join("data/transfer-recovery"))
            .unwrap()
            .count(),
        0
    );
}

#[cfg(target_os = "macos")]
#[test]
fn sparse_copy_preserves_holes_and_independent_contents_on_apfs() {
    use std::os::unix::fs::{FileExt, MetadataExt};
    let f = Fixture::new();
    let source = f.root.join("sparse");
    let dest = f.destination.join("sparse");
    let file = fs::File::create_new(&source).unwrap();
    let len = 64 * 1024 * 1024;
    file.set_len(len).unwrap();
    file.write_all_at(b"first", 0).unwrap();
    file.write_all_at(b"last", len - 4).unwrap();
    file.sync_all().unwrap();
    let job = f
        .engine
        .copy(vec![source.clone()], f.destination.clone())
        .unwrap();
    f.wait(&job, "done");
    let before = file.metadata().unwrap().blocks() * 512;
    let after = fs::metadata(&dest).unwrap().blocks() * 512;
    eprintln!("sparse allocated: {before} -> {after}");
    if before < len / 2 {
        assert!(after < len / 2);
    }
    for path in [&source, &dest] {
        let bytes = fs::read(path).unwrap();
        assert_eq!(bytes.len(), len as usize);
        assert!(bytes.starts_with(b"first") && bytes.ends_with(b"last"));
        assert!(bytes[5..bytes.len() - 4].iter().all(|b| *b == 0));
    }
    fs::write(dest, b"independent").unwrap();
    assert_eq!(file.metadata().unwrap().len(), len);
}

#[test]
fn failed_installer_handoff_reopens_registration() {
    let f = Fixture::new();
    let engine = f.engine.clone();
    let failure = engine.close_with(|| {
        assert!(f
            .engine
            .create_file(f.root.clone(), "blocked".into())
            .is_err());
        Err("installer failure".into())
    });
    assert_eq!(failure.unwrap_err(), "installer failure");
    let id = f
        .engine
        .create_file(f.root.clone(), "after".into())
        .unwrap();
    f.wait(&id, "done");
    assert!(!f.root.join("blocked").exists());
    assert_eq!(fs::read(f.root.join("after")).unwrap(), b"");
}

#[test]
fn group_is_exclusive_and_one_undo_restores_both_sources() {
    let f = Fixture::new();
    let files = vec![f.root.join("one"), f.root.join("two")];
    for (i, path) in files.iter().enumerate() {
        fs::write(path, [i as u8]).unwrap();
    }
    let group = |label: &str| {
        f.engine
            .group_in_folder(f.root.clone(), files.clone(), label.into())
            .unwrap()
    };
    f.wait(&group("destination"), "error");
    assert!(files.iter().all(|p| p.exists()));
    assert!(f
        .engine
        .group_in_folder(f.root.clone(), files.clone(), "../bad".into())
        .is_err());
    let target = f.root.join("组");
    assert_eq!(f.wait(&group("组"), "done").output.as_ref(), Some(&target));
    for (i, path) in files.iter().enumerate() {
        assert!(!path.exists());
        assert_eq!(
            fs::read(target.join(path.file_name().unwrap())).unwrap(),
            [i as u8]
        );
    }
    f.wait(&f.engine.undo().unwrap(), "done");
    assert!(!target.exists());
    for (i, path) in files.iter().enumerate() {
        assert_eq!(fs::read(path).unwrap(), [i as u8]);
    }
}

#[test]
fn case_only_rename_and_undo_preserve_the_spelling_and_bytes() {
    let f = Fixture::new();
    let source = f.destination.join("Report.txt");
    fs::write(&source, b"original").unwrap();
    let check = |expected: &str| {
        let mut files = fs::read_dir(&f.destination).unwrap();
        let file = files.next().unwrap().unwrap();
        assert_eq!(file.file_name(), expected);
        assert_eq!(fs::read(file.path()).unwrap(), b"original");
        assert!(files.next().is_none());
    };
    f.wait(
        &f.engine.rename(source, "REPORT.txt".into()).unwrap(),
        "done",
    );
    check("REPORT.txt");
    f.wait(&f.engine.undo().unwrap(), "done");
    check("Report.txt");
}

#[test]
fn undo_case_only_rename_rejects_an_external_replacement() {
    let f = Fixture::new();
    let from = f.destination.join("Report.txt");
    let renamed = f.destination.join("REPORT.txt");
    let original = f.root.join("preserved");
    fs::write(&from, b"original").unwrap();
    f.wait(&f.engine.rename(from, "REPORT.txt".into()).unwrap(), "done");
    fs::rename(&renamed, &original).unwrap();
    fs::write(&renamed, b"replacement").unwrap();
    f.wait(&f.engine.undo().unwrap(), "error");
    assert_eq!(fs::read(original).unwrap(), b"original");
    assert_eq!(fs::read(renamed).unwrap(), b"replacement");
}

#[test]
fn batch_rename_recognizes_unicode_case_aliases_and_can_reverse_them() {
    let f = Fixture::new();
    let edits: Vec<_> = [("École.txt", "école.txt"), ("Foo.TXT", "foo.txt")]
        .into_iter()
        .map(|(name, target)| {
            let file = f.destination.join(name);
            fs::write(&file, name).unwrap();
            (file, target.to_owned())
        })
        .collect();
    let plan = f.engine.preview_batch_rename(edits.clone()).unwrap();
    f.wait(&f.engine.batch_rename(plan).unwrap(), "done");
    let check = |reversed: bool| {
        let names: Vec<_> = fs::read_dir(&f.destination)
            .unwrap()
            .map(|file| file.unwrap().file_name())
            .collect();
        for (source, target) in &edits {
            let original = source.file_name().unwrap();
            let name = if reversed { original } else { target.as_ref() };
            assert!(names.iter().any(|n| n == name));
            assert_eq!(
                fs::read_to_string(f.destination.join(name)).unwrap(),
                original.to_str().unwrap()
            );
        }
        assert_eq!(names.len(), 2);
    };
    check(false);
    f.wait(&f.engine.undo().unwrap(), "done");
    check(true);
}
