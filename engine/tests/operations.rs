use filepace_engine::{Decision, Engine, Task, TransferFilter};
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
    assert_eq!(copy.copy_destination, Some(f.destination.clone()));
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
    let rejected = f.wait(&queued, "error");
    assert_eq!(
        rejected.errors,
        [format!("{}: 源项目已变更", source.display())]
    );
    assert_eq!(fs::read(&source).unwrap(), b"replacement");
    assert_eq!(fs::read(f.root.join("previous")).unwrap(), b"selected");
    assert!(!f.destination.join("next").exists());
    assert_eq!(fs::read(f.root.join("name.txt")).unwrap(), b"new");
    assert_eq!(fs::read(f.destination.join("name.txt")).unwrap(), b"old");
}

#[test]
fn undo_refuses_a_recreated_parent_before_restoring_any_selected_file() {
    let f = Fixture::new();
    let album = f.root.join("待整理");
    let saved = f.root.join("原文件夹");
    fs::create_dir(&album).unwrap();
    let first = album.join("sea.jpg");
    let other = f.root.join("sun.jpg");
    fs::write(&first, b"sea").unwrap();
    fs::write(&other, b"sun").unwrap();
    let id = f
        .engine
        .move_items(vec![first.clone(), other.clone()], f.destination.clone())
        .unwrap();
    f.wait(&id, "done");
    fs::rename(&album, &saved).unwrap();
    fs::create_dir(&album).unwrap();
    let undo = f.engine.undo().unwrap();
    let failed = f.wait(&undo, "error");
    assert_eq!(failed.completed, 0);
    assert_eq!(fs::read_dir(&album).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&saved).unwrap().count(), 0);
    assert!(!other.exists());
    assert_eq!(fs::read(f.destination.join("sea.jpg")).unwrap(), b"sea");
    assert_eq!(fs::read(f.destination.join("sun.jpg")).unwrap(), b"sun");
    assert!(f.engine.can_undo());
    fs::remove_dir(&album).unwrap();
    fs::rename(&saved, &album).unwrap();
    assert_eq!(f.wait(&f.engine.undo().unwrap(), "done").completed, 2);
    assert_eq!(fs::read(&first).unwrap(), b"sea");
    assert_eq!(fs::read(&other).unwrap(), b"sun");
    assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 0);
}

#[test]
fn undo_accepts_an_album_recreated_by_undo_but_not_an_unrelated_folder() {
    for swap_before_merge in [false, true] {
        let f = Fixture::new();
        let album = f.root.join("相册");
        let target = f.destination.join("相册");
        let original = f.root.join("离线");
        fs::create_dir(&album).unwrap();
        fs::create_dir(&target).unwrap();
        let sea = album.join("sea.jpg");
        fs::write(&sea, b"sea").unwrap();
        let first = f
            .engine
            .move_items(vec![sea.clone()], f.destination.clone())
            .unwrap();
        f.wait(&first, "done");
        if swap_before_merge {
            fs::rename(&album, &original).unwrap();
            fs::create_dir(&album).unwrap();
        }
        fs::write(album.join("sun.jpg"), b"sun").unwrap();
        let second = f
            .engine
            .move_items(vec![album.clone()], f.destination.clone())
            .unwrap();
        f.wait(&second, "done");
        assert!(!album.exists());
        assert_eq!(fs::read(target.join("sun.jpg")).unwrap(), b"sun");
        f.wait(&f.engine.undo().unwrap(), "done");
        assert_eq!(fs::read(album.join("sun.jpg")).unwrap(), b"sun");
        if swap_before_merge {
            f.wait(&f.engine.undo().unwrap(), "error");
            assert!(!sea.exists());
            assert_eq!(fs::read(f.destination.join("sea.jpg")).unwrap(), b"sea");
            fs::rename(&album, f.root.join("unrelated")).unwrap();
            fs::rename(&original, &album).unwrap();
        }
        f.wait(&f.engine.undo().unwrap(), "done");
        assert_eq!(fs::read(&sea).unwrap(), b"sea");
        assert!(!f.destination.join("sea.jpg").exists());
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    }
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
        let t = f.wait(&id, "error");
        assert_eq!(
            (t.completed, t.unstarted_count, t.failed_check),
            (0, 2, Some(1))
        );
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
    let summary = f.engine.task_summaries().pop().unwrap();
    assert_eq!(summary.error_count, 117);
    assert_eq!(summary.errors, task.errors[..1]);
    assert_eq!(summary.id, id);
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
    assert_eq!((failed.unstarted_count, failed.failed_check), (2, Some(1)));
    assert!(!f.destination.join("added").exists());
    let next = report();
    let (block, _) = f.conflict();
    let id = copy(next);
    f.wait(&id, "queued");
    fs::write(f.destination.join("changed"), "keep new").unwrap();
    f.engine.cancel(&block).unwrap();
    f.wait(&block, "cancelled");
    let t = f.wait(&id, "error");
    assert_eq!(
        (t.completed, t.unstarted_count, t.failed_check),
        (0, 2, Some(1))
    );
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
    let duplicates = f.wait(&id, "done");
    assert_eq!(duplicates.completed, 2);
    assert!(duplicates.copy_destination.is_none());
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
fn grouping_reports_a_missing_or_replaced_source_before_creating_the_folder() {
    for queued in [false, true] {
        let f = Fixture::new();
        let files = ["一.jpg", "二.jpg", "三.jpg"].map(|name| f.root.join(name));
        fs::write(&files[0], b"one").unwrap();
        fs::write(&files[2], b"three").unwrap();
        let blocker = queued.then(|| {
            fs::write(&files[1], b"two").unwrap();
            f.conflict().0
        });
        let id = f
            .engine
            .group_in_folder(f.root.clone(), files.to_vec(), "相册".into())
            .unwrap();
        if let Some(blocker) = blocker {
            f.wait(&id, "queued");
            fs::rename(&files[1], f.root.join("saved")).unwrap();
            fs::write(&files[1], b"new").unwrap();
            f.engine.cancel(&blocker).unwrap();
            f.wait(&blocker, "cancelled");
        }
        let t = f.wait(&id, "error");
        assert_eq!(
            (t.transfer_count, t.unstarted_count, t.failed_check),
            (3, 3, Some(1))
        );
        let rows = f
            .engine
            .transfer_items(&id, TransferFilter::Unfinished, 0, 5);
        assert_eq!(rows[1].destination, Some(f.root.join("相册/二.jpg")));
        assert_eq!(rows[1].first_error, Some(0));
        assert!(!f.root.join("相册").exists());
        assert_eq!(fs::read(&files[0]).unwrap(), b"one");
        assert_eq!(fs::read(&files[2]).unwrap(), b"three");
        if queued {
            assert_eq!(fs::read(f.root.join("saved")).unwrap(), b"two");
            assert_eq!(fs::read(&files[1]).unwrap(), b"new");
        }
    }
}

#[test]
fn move_undo_review_checks_the_latest_record_and_only_reverses_the_confirmed_files() {
    use filepace_engine::{MoveUndo, UndoMoveStep};
    let f = Fixture::new();
    let paths: Vec<_> = (0..8)
        .map(|i| {
            let path = f.root.join(format!("海边-{i}.jpg"));
            fs::write(&path, [i]).unwrap();
            path
        })
        .collect();
    let first = f
        .engine
        .move_items(paths[..7].to_vec(), f.destination.clone())
        .unwrap();
    f.wait(&first, "done");
    let stale = f.engine.preview_undo_move().unwrap();
    assert_eq!(stale.task_id(), first);
    assert_eq!(stale.count(), 7);
    for (offset, step) in f
        .engine
        .undo_move_steps(&stale, 5, 5)
        .unwrap()
        .into_iter()
        .enumerate()
    {
        let original = paths[1 - offset].clone();
        assert_eq!(
            step,
            UndoMoveStep::MoveBack {
                current: f.destination.join(original.file_name().unwrap()),
                original,
            }
        );
    }
    assert_eq!(f.engine.undo_move_steps(&stale, 5, 5).unwrap().len(), 2);
    assert!(f
        .engine
        .undo_move_steps(&stale, usize::MAX, 5)
        .unwrap()
        .is_empty());
    let next = f
        .engine
        .move_items(paths[7..].to_vec(), f.destination.clone())
        .unwrap();
    f.wait(&next, "done");
    assert!(f.engine.undo_move_steps(&stale, 0, 1).is_none());
    assert!(f.engine.undo_move(stale).is_err());
    let reviewed = f.engine.preview_undo_move().unwrap();
    let duplicate = f.engine.preview_undo_move().unwrap();
    assert_eq!(reviewed.task_id(), next);
    assert_eq!(reviewed.count(), 1);
    assert!(Fixture::new()
        .engine
        .undo_move(f.engine.preview_undo_move().unwrap())
        .is_err());
    fs::write(&paths[7], b"occupied").unwrap();
    let failed = f.wait(&f.engine.undo_move(reviewed).unwrap(), "error");
    assert_eq!(failed.undo_conflict.as_ref(), Some(&paths[7]));
    assert_eq!(failed.completed, 0);
    assert_eq!(f.wait(&next, "done").move_undo, MoveUndo::NotUndone);
    assert_eq!(fs::read(&paths[7]).unwrap(), b"occupied");
    assert!(f.engine.undo_move(duplicate).is_err());
    fs::remove_file(&paths[7]).unwrap();
    let retry = f.engine.preview_undo_move().unwrap();
    f.wait(&f.engine.undo_move(retry).unwrap(), "done");
    assert_eq!(f.wait(&next, "done").move_undo, MoveUndo::Undone);
    assert_eq!(fs::read(&paths[7]).unwrap(), [7]);
    assert_eq!(f.engine.preview_undo_move().unwrap().task_id(), first);
    for (i, path) in paths[..7].iter().enumerate() {
        assert!(!path.exists());
        assert_eq!(
            fs::read(f.destination.join(path.file_name().unwrap())).unwrap(),
            [i as u8]
        );
    }
    let deleted = f.engine.preview_undo_move().unwrap();
    f.engine.clear_history();
    assert!(f.engine.undo_move(deleted).is_err());
    assert!(f.engine.preview_undo_move().is_none());
    f.wait(&f.engine.undo().unwrap(), "done");
    assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 0);
    for (i, path) in paths.iter().enumerate() {
        assert_eq!(fs::read(path).unwrap(), [i as u8]);
    }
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
    let review = f.engine.preview_undo_move().unwrap();
    assert_eq!(review.count(), 3);
    assert_eq!(
        f.engine.undo_move_steps(&review, 2, 1).unwrap(),
        [filepace_engine::UndoMoveStep::RemoveIfEmpty(target.clone())]
    );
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

#[test]
fn photo_batch_preserves_both_trees_through_retry_and_undo() {
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;

    // Include directory entries and link targets. Never hash the file behind a link.
    let manifest = |root: &std::path::Path| {
        walkdir::WalkDir::new(root)
            .min_depth(1)
            .into_iter()
            .map(|entry| {
                let entry = entry.unwrap();
                let relative = entry.path().strip_prefix(root).unwrap().to_owned();
                let value = if entry.file_type().is_symlink() {
                    format!("link {:?}", fs::read_link(entry.path()).unwrap())
                } else if entry.file_type().is_dir() {
                    "directory".into()
                } else {
                    format!("{:x}", Sha256::digest(fs::read(entry.path()).unwrap()))
                };
                (relative, value)
            })
            .collect::<BTreeMap<_, _>>()
    };
    let f = Fixture::new();
    let album = f.root.join("相册");
    let left = album.join("左");
    let right = album.join("右");
    fs::create_dir_all(left.join("旅途/山")).unwrap();
    fs::create_dir_all(right.join("旅途")).unwrap();
    for (file, bytes) in [
        ("左/空.jpg", ""),
        ("左/海.jpg", "sea"),
        ("右/海.jpg", "ocean"),
        ("左/云.jpg", "cloud"),
        ("右/云.jpg", "sky"),
        ("左/旅途/山/日出.jpg", "sunrise"),
        ("右/旅途/保留.jpg", "local"),
        ("左/夜.jpg", "night"),
        ("右/夜.jpg", "moon"),
    ] {
        fs::write(album.join(file), bytes).unwrap();
    }
    let mut selected: Vec<_> = ["空.jpg", "海.jpg", "云.jpg", "旅途", "夜.jpg"]
        .map(|name| left.join(name))
        .into();
    if cfg!(unix) {
        #[cfg(unix)]
        std::os::unix::fs::symlink("海.jpg", left.join("链接")).unwrap();
        selected.push(left.join("链接"));
    }
    let initial = manifest(&album);
    let id = f.engine.move_items(selected, right.clone()).unwrap();
    let decide = |id: &str, name: &str, decision: Decision, offline: bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let pending = f.wait(id, "conflict").conflict.unwrap();
            if pending.destination == right.join(name) {
                if offline {
                    fs::rename(&right, album.join("暂离")).unwrap();
                    fs::create_dir(&right).unwrap();
                }
                f.engine.resolve(id, &pending.id, decision, false).unwrap();
                break;
            }
            assert!(Instant::now() < deadline, "{pending:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    decide(&id, "海.jpg", Decision::Skip, false);
    decide(&id, "云.jpg", Decision::KeepBoth, false);
    decide(&id, "夜.jpg", Decision::KeepBoth, true);
    let task = f.wait(&id, "error");
    assert_eq!(
        (
            task.completed,
            task.skipped,
            task.replaced,
            task.error_count
        ),
        (3, 1, 0, 1 + usize::from(cfg!(unix)))
    );
    use filepace_engine::TransferOutcome::{Completed, Failed, Skipped};
    let rows = f.engine.transfer_items(&id, TransferFilter::All, 0, 10);
    assert_eq!(task.transfer_count, 5 + usize::from(cfg!(unix)));
    assert_eq!(task.unfinished_count, 2 + usize::from(cfg!(unix)));
    assert_eq!(rows.len(), task.transfer_count);
    assert_eq!(
        rows.iter()
            .take(5)
            .map(|row| row.outcome)
            .collect::<Vec<_>>(),
        [Completed, Skipped, Completed, Completed, Failed]
    );
    assert_eq!(rows[2].destination, Some(right.join("云 (2).jpg")));
    assert_eq!(rows[3].destination, Some(right.join("旅途")));
    let find = |filter, name: &str| {
        f.engine
            .find_transfer_items(&id, filter, name, &false.into())
            .unwrap()
    };
    for name in ["云.JPG", "  云 (2).JPG  "] {
        let found = find(TransferFilter::All, name);
        assert_eq!(found.count(), 1);
        assert_eq!(found.page(0, 1)[0].source, left.join("云.jpg"));
        assert!(found.page(1, 1).is_empty());
        assert_eq!(find(TransferFilter::Unfinished, name).count(), 0);
    }
    let numbered = find(TransferFilter::All, "(2).JPG");
    assert_eq!(numbered.count(), 2);
    assert_eq!(numbered.page(0, 1)[0].outcome, Completed);
    assert_eq!(numbered.page(1, 1)[0].outcome, Failed);
    assert_eq!(find(TransferFilter::Unfinished, "(2).JPG").count(), 1);
    let failed = find(TransferFilter::Unfinished, "夜");
    assert_eq!(failed.page(0, 1)[0].first_error, Some(0));
    assert!(failed.page(usize::MAX, usize::MAX).is_empty());
    assert!(f
        .engine
        .find_transfer_items(&id, TransferFilter::All, "云", &true.into())
        .is_none());
    let failures = f
        .engine
        .transfer_items(&id, TransferFilter::Unfinished, 1, 10);
    assert_eq!(failures[0].source, left.join("夜.jpg"));
    assert_eq!(failures[0].first_error, Some(0));
    if cfg!(unix) {
        assert_eq!(failures[1].source, left.join("链接"));
        assert_eq!(failures[1].first_error, Some(1));
    }
    fs::remove_dir(&right).unwrap();
    fs::rename(album.join("暂离"), &right).unwrap();
    let mut expected = initial.clone();
    for (from, to) in [
        ("左/空.jpg", "右/空.jpg"),
        ("左/云.jpg", "右/云 (2).jpg"),
        ("左/旅途/山", "右/旅途/山"),
        ("左/旅途/山/日出.jpg", "右/旅途/山/日出.jpg"),
    ] {
        let hash = expected.remove(&PathBuf::from(from)).unwrap();
        expected.insert(to.into(), hash);
    }
    expected.remove(&PathBuf::from("左/旅途"));
    assert_eq!(manifest(&album), expected);

    // A new occupant must get a new decision, even after Keep Both in the failed task.
    fs::write(right.join("夜.jpg"), b"new occupant").unwrap();
    expected.insert(
        "右/夜.jpg".into(),
        format!("{:x}", Sha256::digest(b"new occupant")),
    );
    assert_eq!(
        f.engine.retry_destination(&id, 0),
        Some(right.join("夜.jpg"))
    );
    assert!(f.engine.retry_destination(&id, 1).is_none());
    let retry = f.engine.retry_transfer(&id, 0).unwrap();
    assert!(f.engine.retry_transfer(&id, 0).is_err());
    decide(&retry, "夜.jpg", Decision::KeepBoth, false);
    assert_eq!(f.wait(&retry, "done").completed, 1);
    let retried = f.engine.transfer_items(&retry, TransferFilter::All, 0, 10);
    assert_eq!(retried.len(), 1);
    assert_eq!(retried[0].destination, Some(right.join("夜 (2).jpg")));
    assert!(f
        .engine
        .transfer_items(&retry, TransferFilter::Unfinished, 0, 10)
        .is_empty());
    let after_retry = manifest(&album);
    let mut wanted = expected.clone();
    let night = wanted.remove(&PathBuf::from("左/夜.jpg")).unwrap();
    wanted.insert("右/夜 (2).jpg".into(), night);
    assert_eq!(after_retry, wanted);
    f.wait(&f.engine.undo().unwrap(), "done");
    assert_eq!(manifest(&album), expected);

    fs::write(left.join("空.jpg"), b"occupied").unwrap();
    let blocked = manifest(&album);
    let refused = f.wait(&f.engine.undo().unwrap(), "error");
    assert_eq!(refused.completed, 0);
    assert_eq!(manifest(&album), blocked);
    fs::remove_file(left.join("空.jpg")).unwrap();
    assert_eq!(f.wait(&f.engine.undo().unwrap(), "done").completed, 3);
    let mut restored = initial;
    restored.insert(
        "右/夜.jpg".into(),
        expected[&PathBuf::from("右/夜.jpg")].clone(),
    );
    assert_eq!(manifest(&album), restored);
}

#[test]
fn failures_before_cancellation_and_interrupted_files_can_be_reviewed_separately() {
    use filepace_engine::TransferOutcome::{Cancelled, Completed, Failed, NotStarted, Skipped};
    let f = Fixture::new();
    let names = ["完成", "跳过", "林间", "瀑布", "湖边", "空白"];
    let sources = names.map(|s| f.root.join(s));
    for (i, path) in sources.iter().enumerate() {
        fs::write(path, if i == 5 { "" } else { names[i] }).unwrap();
    }
    for i in [1, 4] {
        fs::write(f.destination.join(names[i]), b"existing").unwrap();
    }
    let id = f
        .engine
        .move_items(sources.to_vec(), f.destination.clone())
        .unwrap();
    let skip = wait_for_conflict(&f, &id, names[1]);
    // Interrupt journal creation before either rename. Restore the original
    // directory when the next conflict is waiting for a decision.
    let log = f.root.join("data/transfer-recovery");
    let saved = f.root.join("offline-log");
    fs::rename(&log, &saved).unwrap();
    f.engine
        .resolve(&id, &skip.id, Decision::Skip, false)
        .unwrap();
    wait_for_conflict(&f, &id, names[4]);
    fs::rename(&saved, &log).unwrap();
    assert!(f.engine.preview_retries(&id).is_err());
    assert!(f.engine.retry_destination(&id, 0).is_none());
    f.engine.cancel(&id).unwrap();
    let t = f.wait(&id, "cancelled");
    let rows = f.engine.transfer_items(&id, TransferFilter::All, 0, 10);
    assert_eq!(
        rows.iter().map(|r| r.outcome).collect::<Vec<_>>(),
        [Completed, Skipped, Failed, Failed, Cancelled, NotStarted]
    );
    assert_eq!((t.completed, t.skipped, t.error_count), (1, 1, 2));
    assert!(t
        .errors
        .iter()
        .all(|e| e.contains("文件任务记录目录") && e.ends_with("transfer-recovery")));
    assert_eq!((t.retry_count, t.remaining_count), (2, 2));
    let retry = f.engine.preview_retries(&id).unwrap();
    let resume = f.engine.preview_remaining(&id).unwrap();
    assert!(retry
        .sources()
        .eq(sources[2..4].iter().map(|p| p.as_path())));
    assert!(resume
        .sources()
        .eq(sources[4..].iter().map(|p| p.as_path())));
    assert_eq!(
        f.engine.retry_destination(&id, 1),
        Some(f.destination.join(names[3]))
    );
    let retried = f.engine.retry_batch(retry).unwrap();
    assert_eq!(f.wait(&retried, "done").completed, 2);
    let continued = f.engine.retry_batch(resume).unwrap();
    let conflict = wait_for_conflict(&f, &continued, names[4]);
    f.engine
        .resolve(&continued, &conflict.id, Decision::KeepBoth, false)
        .unwrap();
    assert_eq!(f.wait(&continued, "done").completed, 2);
    assert!(f.engine.retry_transfer(&id, 0).is_err());
    for (i, row) in rows.iter().enumerate() {
        let later = f.engine.later_transfer(&id, row);
        match i {
            0 | 1 => assert!(later.is_none()),
            2 | 3 => assert_eq!(later.unwrap().task_id, retried),
            _ => assert_eq!(later.unwrap().task_id, continued),
        }
        assert_eq!(sources[i].exists(), i == 1);
        let expected = match i {
            1 | 4 => "existing",
            5 => "",
            _ => names[i],
        };
        assert_eq!(
            fs::read(f.destination.join(names[i])).unwrap(),
            expected.as_bytes()
        );
    }
    assert_eq!(fs::read(&sources[1]).unwrap(), names[1].as_bytes());
    assert_eq!(
        fs::read(f.destination.join("湖边 (2)")).unwrap(),
        names[4].as_bytes()
    );
}

#[test]
fn cancelled_move_separates_untouched_items_from_commits_and_conflicts() {
    use filepace_engine::TransferOutcome::{Cancelled, Completed, NotStarted};
    let f = Fixture::new();
    let sources = ["first", "pending", "last"].map(|s| f.root.join(s));
    for source in &sources {
        fs::write(source, b"source").unwrap();
    }
    fs::write(f.destination.join("pending"), b"existing").unwrap();
    let id = f
        .engine
        .move_items(sources.to_vec(), f.destination.clone())
        .unwrap();
    f.wait(&id, "conflict");
    assert!(f.engine.preview_remaining(&id).is_err());
    assert!(f
        .engine
        .transfer_items(&id, TransferFilter::Unfinished, 0, 10)
        .is_empty());
    f.engine.cancel(&id).unwrap();
    let task = f.wait(&id, "cancelled");
    assert_eq!(
        (task.completed, task.error_count, task.unfinished_count),
        (1, 0, 2)
    );
    let rows = f.engine.transfer_items(&id, TransferFilter::All, 0, 3);
    assert_eq!(
        rows.iter().map(|row| row.outcome).collect::<Vec<_>>(),
        [Completed, Cancelled, NotStarted]
    );
    for index in 0..2 {
        let page = f
            .engine
            .transfer_items(&id, TransferFilter::Unfinished, index, 1);
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].source, sources[index + 1]);
        assert_eq!(fs::read(&page[0].source).unwrap(), b"source");
    }
    assert!(f
        .engine
        .transfer_items(&id, TransferFilter::Unfinished, usize::MAX, 5)
        .is_empty());
    assert_eq!(fs::read(f.destination.join("first")).unwrap(), b"source");
    assert_eq!(
        fs::read(f.destination.join("pending")).unwrap(),
        b"existing"
    );
    assert!(!sources[0].exists() && !f.destination.join("last").exists());
    assert_eq!((task.retry_count, task.remaining_count), (0, 2));
    assert!(task.cancelled_item);
    assert!(f.engine.preview_retries(&id).is_err());
    let stale = f.engine.preview_remaining(&id).unwrap();
    let reviewed = f.engine.preview_remaining(&id).unwrap();
    assert!(reviewed.after_cancel());
    assert_eq!(reviewed.destination(), f.destination);
    assert_eq!(reviewed.sources().collect::<Vec<_>>(), &sources[1..]);
    let next = f.engine.retry_batch(reviewed).unwrap();
    assert!(f.engine.retry_batch(stale).is_err());
    assert!(f.engine.preview_remaining(&id).is_err());
    assert_eq!(f.wait(&id, "cancelled").remaining_count, 0);
    let conflict = f.wait(&next, "conflict").conflict.unwrap();
    assert_eq!(conflict.source.as_ref(), Some(&sources[1]));
    f.engine
        .resolve(&next, &conflict.id, Decision::KeepBoth, false)
        .unwrap();
    let done = f.wait(&next, "done");
    assert_eq!(
        (done.completed, done.transfer_count, done.remaining_count),
        (2, 2, 0)
    );
    assert_eq!(
        fs::read(f.destination.join("pending")).unwrap(),
        b"existing"
    );
    for name in ["first", "pending (2)", "last"] {
        assert_eq!(fs::read(f.destination.join(name)).unwrap(), b"source");
    }
    assert!(sources.iter().all(|path| !path.exists()));
    assert_eq!(f.wait(&f.engine.undo().unwrap(), "done").completed, 2);
    assert!(!sources[0].exists());
    assert!(!f.destination.join("pending (2)").exists());
    assert!(!f.destination.join("last").exists());
    assert_eq!(fs::read(f.destination.join("first")).unwrap(), b"source");
    for path in &sources[1..] {
        assert_eq!(fs::read(path).unwrap(), b"source");
    }
    f.wait(&f.engine.undo().unwrap(), "done");
    assert_eq!(fs::read(&sources[0]).unwrap(), b"source");
    assert!(!f.destination.join("first").exists());
    f.engine.clear_history();
    assert!(f
        .engine
        .transfer_items(&id, TransferFilter::All, 0, 10)
        .is_empty());
}

#[test]
fn cancelled_copy_reviews_only_uncommitted_files_and_rechecks_each_identity() {
    let f = Fixture::new();
    let names = ["已完成.jpg", "跳过.jpg", "等待.jpg", "变更.jpg", "空.jpg"];
    let photos = names.map(|name| f.root.join(name));
    for (i, path) in photos.iter().enumerate() {
        fs::write(path, if i == 4 { "" } else { names[i] }).unwrap();
    }
    for name in &names[1..=2] {
        fs::write(f.destination.join(name), b"existing").unwrap();
    }
    let folder = f.root.join("相册");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("inside"), b"untouched").unwrap();
    let mut selected = photos.to_vec();
    selected.insert(3, folder.clone());
    #[cfg(unix)]
    {
        let link = f.root.join("link");
        std::os::unix::fs::symlink(&photos[4], &link).unwrap();
        selected.push(link);
    }
    let id = f.engine.copy(selected, f.destination.clone()).unwrap();
    let first = wait_for_conflict(&f, &id, names[1]);
    f.engine
        .resolve(&id, &first.id, Decision::Skip, false)
        .unwrap();
    wait_for_conflict(&f, &id, names[2]);
    f.engine.cancel(&id).unwrap();
    let cancelled = f.wait(&id, "cancelled");
    assert_eq!(
        (
            cancelled.completed,
            cancelled.skipped,
            cancelled.remaining_count
        ),
        (1, 1, 3)
    );
    let reviewed = f.engine.preview_remaining(&id).unwrap();
    assert_eq!(reviewed.sources().collect::<Vec<_>>(), &photos[2..]);
    fs::rename(&photos[3], f.root.join("原件")).unwrap();
    fs::write(&photos[3], names[3]).unwrap(); // identical bytes, different identity
    fs::write(f.destination.join(names[4]), b"new arrival").unwrap();
    let next = f.engine.retry_batch(reviewed).unwrap();
    let again = wait_for_conflict(&f, &next, names[2]);
    f.engine
        .resolve(&next, &again.id, Decision::KeepBoth, false)
        .unwrap();
    let late = wait_for_conflict(&f, &next, names[4]);
    f.engine
        .resolve(&next, &late.id, Decision::KeepBoth, false)
        .unwrap();
    let done = f.wait(&next, "error");
    assert_eq!(
        (done.completed, done.error_count, done.retry_count),
        (2, 1, 0)
    );
    let failed = f
        .engine
        .transfer_items(&next, TransferFilter::Unfinished, 0, 10);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].source, photos[3]);
    assert_eq!(
        fs::read(f.destination.join(names[0])).unwrap(),
        names[0].as_bytes()
    );
    for name in &names[1..=2] {
        assert_eq!(fs::read(f.destination.join(name)).unwrap(), b"existing");
    }
    assert_eq!(
        fs::read(f.destination.join("等待 (2).jpg")).unwrap(),
        names[2].as_bytes()
    );
    assert!(!f.destination.join(names[3]).exists());
    assert_eq!(
        fs::read(f.destination.join(names[4])).unwrap(),
        b"new arrival"
    );
    assert!(fs::read(f.destination.join("空 (2).jpg"))
        .unwrap()
        .is_empty());
    assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 6);
    for (i, path) in photos.iter().enumerate() {
        let original = if i == 4 { "" } else { names[i] };
        assert_eq!(fs::read(path).unwrap(), original.as_bytes());
    }
    assert_eq!(fs::read(f.root.join("原件")).unwrap(), names[3].as_bytes());
    assert_eq!(fs::read(folder.join("inside")).unwrap(), b"untouched");
}

#[test]
fn queued_cancellation_review_is_single_use_and_bound_to_the_original_directory() {
    let f = Fixture::new();
    let (block, _) = f.conflict();
    let source = f.root.join("moon.jpg");
    fs::write(&source, b"selected").unwrap();
    let id = f
        .engine
        .move_items(vec![source.clone()], f.destination.clone())
        .unwrap();
    f.wait(&id, "queued");
    f.engine.cancel(&id).unwrap();
    assert_eq!(f.wait(&id, "cancelled").remaining_count, 1);
    let first = f.engine.preview_remaining(&id).unwrap();
    let second = f.engine.preview_remaining(&id).unwrap();
    let other = Fixture::new();
    assert!(other
        .engine
        .retry_batch(f.engine.preview_remaining(&id).unwrap())
        .is_err());
    let results = std::thread::scope(|scope| {
        let other = scope.spawn(|| f.engine.retry_batch(first));
        let local = f.engine.retry_batch(second);
        [local, other.join().unwrap()]
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    let submitted = results.into_iter().find_map(Result::ok).unwrap();
    f.wait(&submitted, "queued");
    let original = f.root.join("original");
    fs::rename(&f.destination, &original).unwrap();
    fs::create_dir(&f.destination).unwrap();
    f.engine.cancel(&block).unwrap();
    let failed = f.wait(&submitted, "error");
    assert_eq!((failed.completed, failed.unstarted_count), (0, 1));
    assert_eq!(fs::read(&source).unwrap(), b"selected");
    assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&original).unwrap().count(), 1);
    assert_eq!(fs::read(original.join("name.txt")).unwrap(), b"old");
    f.wait(&block, "cancelled");
    let obsolete = f.engine.preview_remaining(&block).unwrap();
    f.engine.clear_history();
    assert!(f.engine.retry_batch(obsolete).is_err());
    assert!(!f.engine.has_active());
}

#[test]
fn empty_folder_merge_is_a_real_move_even_when_every_photo_is_skipped() {
    use filepace_engine::TransferOutcome::{Completed, Partial, Skipped};
    let f = Fixture::new();
    let album = f.root.join("相册");
    let target = f.destination.join("相册");
    for dir in [&album, &target] {
        fs::create_dir_all(dir.join("空目录")).unwrap();
    }
    fs::write(album.join("海.jpg"), b"source").unwrap();
    fs::write(target.join("海.jpg"), b"existing").unwrap();
    fs::write(target.join("空目录/保留"), b"kept").unwrap();
    let id = f
        .engine
        .move_items(vec![album.clone()], f.destination.clone())
        .unwrap();
    let conflict = f.wait(&id, "conflict").conflict.unwrap();
    f.engine
        .resolve(&id, &conflict.id, Decision::Skip, false)
        .unwrap();
    let task = f.wait(&id, "done");
    assert!(!album.join("空目录").exists());
    assert_eq!(fs::read(target.join("空目录/保留")).unwrap(), b"kept");
    assert_eq!(fs::read(album.join("海.jpg")).unwrap(), b"source");
    assert_eq!(fs::read(target.join("海.jpg")).unwrap(), b"existing");
    let rows = f.engine.transfer_items(&id, TransferFilter::Merged, 0, 5);
    assert!(rows
        .iter()
        .any(|r| r.outcome == Completed && r.source == album.join("空目录")));
    assert!(rows
        .iter()
        .any(|r| r.outcome == Skipped && r.source == album.join("海.jpg")));
    assert_eq!(
        f.engine
            .transfer_items(&id, TransferFilter::Unfinished, 0, 1)[0]
            .outcome,
        Partial
    );
    assert!(task.has_partial);
    assert_eq!((task.completed, task.skipped), (1, 1));
    let undo = f.wait(&f.engine.undo().unwrap(), "done");
    assert_eq!(undo.completed, 1);
    assert_eq!(fs::read_dir(album.join("空目录")).unwrap().count(), 0);
    assert_eq!(fs::read(target.join("空目录/保留")).unwrap(), b"kept");
}

#[test]
fn partial_folder_merge_records_both_child_decisions_and_undo_paths() {
    use filepace_engine::TransferOutcome::{Completed, Partial, Skipped};
    let f = Fixture::new();
    let album = f.root.join("旅行");
    let target = f.destination.join("旅行");
    for dir in [&album, &target] {
        fs::create_dir_all(dir.join("山")).unwrap();
    }
    for name in ["山/日出.jpg", "海.jpg"] {
        fs::write(album.join(name), b"selected").unwrap();
        fs::write(target.join(name), b"existing").unwrap();
    }
    let id = f
        .engine
        .move_items(vec![album.clone()], f.destination.clone())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = std::collections::HashSet::new();
    while seen.len() < 2 {
        let conflict = f.wait(&id, "conflict").conflict.unwrap();
        assert!(Instant::now() < deadline);
        if !seen.insert(conflict.id.clone()) {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        let decision = if conflict.destination == target.join("海.jpg") {
            Decision::KeepBoth
        } else {
            Decision::Skip
        };
        f.engine
            .resolve(&id, &conflict.id, decision, false)
            .unwrap();
    }
    let task = f.wait(&id, "done");
    assert_eq!(
        (task.completed, task.skipped, task.unfinished_count),
        (1, 1, 1)
    );
    let top = f
        .engine
        .transfer_items(&id, TransferFilter::Unfinished, 0, 5);
    assert_eq!(top[0].outcome, Partial);
    assert_eq!(top[0].destination, Some(target.clone()));
    assert_eq!(task.merge_count, 3);
    let merged = f
        .engine
        .find_transfer_items(&id, TransferFilter::Merged, "海 (2)", &false.into())
        .unwrap();
    assert_eq!(merged.count(), 1);
    assert_eq!(merged.page(0, 10)[0].source, album.join("海.jpg"));
    let rows = f.engine.transfer_items(&id, TransferFilter::Merged, 0, 10);
    assert!(rows.iter().any(|r| r.source == album.join("海.jpg")
        && r.outcome == Completed
        && r.destination == Some(target.join("海 (2).jpg"))));
    assert!(rows
        .iter()
        .any(|r| r.source == album.join("山/日出.jpg") && r.outcome == Skipped));
    assert_eq!(fs::read(album.join("山/日出.jpg")).unwrap(), b"selected");
    assert!(!album.join("海.jpg").exists());
    assert_eq!(fs::read(target.join("海 (2).jpg")).unwrap(), b"selected");
    f.wait(&f.engine.undo().unwrap(), "done");
    assert!(!target.join("海 (2).jpg").exists());
    for name in ["山/日出.jpg", "海.jpg"] {
        assert_eq!(fs::read(album.join(name)).unwrap(), b"selected");
        assert_eq!(fs::read(target.join(name)).unwrap(), b"existing");
    }
}

fn wait_for_conflict(f: &Fixture, id: &str, name: &str) -> filepace_engine::Conflict {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let conflict = f.wait(id, "conflict").conflict.unwrap();
        if conflict.destination == f.destination.join(name) {
            return conflict;
        }
        assert!(
            Instant::now() < deadline,
            "expected conflict at {name}, got {conflict:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn interrupted_transfers(f: &Fixture, moving: bool) -> String {
    let mut batch = Vec::new();
    for name in ["已完成", "跳过", "日出", "海边", "空白", "山"] {
        let path = f.root.join(name);
        fs::write(&path, if name == "空白" { "" } else { name }).unwrap();
        if matches!(name, "跳过" | "日出") {
            fs::write(f.destination.join(name), b"old").unwrap();
        }
        batch.push(path);
    }
    let job = if moving {
        f.engine.move_items(batch, f.destination.clone())
    } else {
        f.engine.copy(batch, f.destination.clone())
    }
    .unwrap();
    let first = f.wait(&job, "conflict").conflict.unwrap();
    assert!(first.destination.ends_with("跳过"));
    f.engine
        .resolve(&job, &first.id, Decision::Skip, false)
        .unwrap();
    let next = wait_for_conflict(f, &job, "日出");
    let saved = f.root.join("offline");
    fs::rename(&f.destination, &saved).unwrap();
    fs::create_dir(&f.destination).unwrap();
    f.engine
        .resolve(&job, &next.id, Decision::KeepBoth, true)
        .unwrap();
    let task = f.wait(&job, "error");
    assert_eq!((task.completed, task.skipped, task.error_count), (1, 1, 4));
    assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 0);
    fs::remove_dir(&f.destination).unwrap();
    fs::rename(&saved, &f.destination).unwrap();
    job
}

#[test]
fn matching_reviews_bind_the_original_rows_and_never_select_hidden_files() {
    let f = Fixture::new();
    let names = [
        "蓝天.jpg",
        "蓝海.jpg",
        "落日.jpg",
        "蓝鲸.jpg",
        "红花.jpg",
        "蓝莓.jpg",
        "蓝山.jpg",
    ];
    let paths = names.map(|name| f.root.join(name));
    for (i, path) in paths.iter().enumerate() {
        fs::write(path, [i as u8]).unwrap();
    }
    fs::write(f.destination.join(names[1]), b"old").unwrap();
    fs::write(f.destination.join(names[5]), b"existing").unwrap();
    let id = f
        .engine
        .move_items(paths.to_vec(), f.destination.clone())
        .unwrap();
    let skip = wait_for_conflict(&f, &id, names[1]);
    let log = f.root.join("data/transfer-recovery");
    let saved = f.root.join("offline-log");
    fs::rename(&log, &saved).unwrap();
    f.engine
        .resolve(&id, &skip.id, Decision::Skip, false)
        .unwrap();
    wait_for_conflict(&f, &id, names[5]);
    fs::rename(saved, log).unwrap();
    f.engine.cancel(&id).unwrap();
    let t = f.wait(&id, "cancelled");
    assert_eq!((t.retry_count, t.remaining_count), (3, 2));
    let token = false.into();
    for filter in [TransferFilter::All, TransferFilter::Unfinished] {
        let found = f
            .engine
            .find_transfer_items(&id, filter, "蓝", &token)
            .unwrap();
        assert_eq!(
            found.count(),
            if filter == TransferFilter::All { 5 } else { 4 }
        );
        let (retry, resume) = f.engine.matching_reviews(&id, &found, &token);
        let retry = retry.unwrap();
        let resume = resume.unwrap();
        assert_eq!((retry.count(), retry.total_count()), (1, 3));
        assert!(retry.sources().eq([paths[3].as_path()]));
        assert!(resume
            .sources()
            .eq([paths[5].as_path(), paths[6].as_path()]));
        let stopped = f.engine.matching_reviews(&id, &found, &true.into());
        assert!(stopped.0.is_none() && stopped.1.is_none());
    }

    let found = f
        .engine
        .find_transfer_items(&id, TransferFilter::Unfinished, "蓝", &token)
        .unwrap();
    let (retry, resume) = f.engine.matching_reviews(&id, &found, &token);
    let mut selected = retry.unwrap();
    let stale = selected.clone();
    selected.select_all(false);
    selected.select_all(true);
    selected.toggle(2); // Outside the filtered list.
    assert_eq!(selected.selected_count(), 1);
    let first = f.engine.retry_batch(selected).unwrap();
    assert_eq!(f.wait(&first, "done").completed, 1);
    assert!(f.engine.retry_batch(stale).is_err());
    let mut second = resume.unwrap();
    second.toggle(0);
    let next = f.engine.retry_batch(second).unwrap();
    assert_eq!(f.wait(&next, "done").completed, 1);
    let (retry, resume) = f.engine.matching_reviews(&id, &found, &token);
    assert!(retry.is_none());
    assert!(resume.unwrap().sources().eq([paths[5].as_path()]));
    assert!(f
        .engine
        .preview_retries(&id)
        .unwrap()
        .sources()
        .eq([paths[2].as_path(), paths[4].as_path()]));
    for (i, path) in paths.iter().enumerate() {
        let dest = f.destination.join(names[i]);
        if matches!(i, 0 | 3 | 6) {
            assert!(!path.exists());
            assert_eq!(fs::read(dest).unwrap(), [i as u8]);
        } else {
            assert_eq!(fs::read(path).unwrap(), [i as u8]);
            match i {
                1 => assert_eq!(fs::read(dest).unwrap(), b"old"),
                5 => assert_eq!(fs::read(dest).unwrap(), b"existing"),
                _ => assert!(!dest.exists()),
            }
        }
    }
    f.engine.clear_history();
    let other = Fixture::new();
    let new_job = interrupted_transfers(&other, true);
    let rejected = other.engine.matching_reviews(&new_job, &found, &token);
    assert!(rejected.0.is_none() && rejected.1.is_none());
}

#[test]
fn checked_remaining_files_keep_order_identity_and_disjoint_followups_across_pages() {
    let f = Fixture::new();
    let paths = (0..10)
        .map(|i| {
            let path = f.root.join(format!("photo-{i}.jpg"));
            fs::write(&path, [i as u8]).unwrap();
            path
        })
        .collect::<Vec<_>>();
    fs::write(f.destination.join("photo-1.jpg"), b"old").unwrap();
    let id = f
        .engine
        .move_items(paths.clone(), f.destination.clone())
        .unwrap();
    f.wait(&id, "conflict");
    f.engine.cancel(&id).unwrap();
    assert_eq!(f.wait(&id, "cancelled").remaining_count, 9);
    let stale = f.engine.preview_remaining(&id).unwrap();
    let mut selected = f.engine.preview_remaining(&id).unwrap();
    selected.select_all(false);
    for i in [7, 2, 5] {
        selected.toggle(i);
    }
    let first = f.engine.retry_batch(selected).unwrap();
    assert_eq!(f.wait(&first, "done").completed, 3);
    assert!(f.engine.retry_batch(stale).is_err());
    let mut next = f.engine.preview_remaining(&id).unwrap();
    assert_eq!(
        next.sources().collect::<Vec<_>>(),
        [1, 2, 4, 5, 7, 9].map(|i| paths[i].as_path())
    );
    next.toggle(0);
    fs::rename(&paths[9], f.root.join("saved")).unwrap();
    fs::write(&paths[9], b"new").unwrap();
    let second = f.engine.retry_batch(next).unwrap();
    let t = f.wait(&second, "error");
    assert_eq!((t.completed, t.transfer_count, t.error_count), (4, 5, 1));
    let last = f.engine.preview_remaining(&id).unwrap();
    assert_eq!(last.sources().collect::<Vec<_>>(), [&paths[1]]);
    let rows = f.engine.transfer_items(&id, TransferFilter::All, 0, 10);
    for (i, row) in rows.iter().enumerate() {
        let submitted = f.engine.later_transfer(&id, row);
        if i < 2 {
            assert!(submitted.is_none());
            continue;
        }
        let submitted = submitted.unwrap();
        let linked = if [3, 6, 8].contains(&i) {
            &first
        } else {
            &second
        };
        assert_eq!(&submitted.task_id, linked);
        assert_eq!(submitted.item.unwrap().source, paths[i]);
    }
    for (i, source) in paths.iter().enumerate() {
        let dest = f.destination.join(source.file_name().unwrap());
        match i {
            1 => {
                assert_eq!(fs::read(source).unwrap(), [1]);
                assert_eq!(fs::read(dest).unwrap(), b"old");
            }
            9 => {
                assert_eq!(fs::read(source).unwrap(), b"new");
                assert_eq!(fs::read(f.root.join("saved")).unwrap(), [9]);
                assert!(!dest.exists());
            }
            _ => {
                assert!(!source.exists());
                assert_eq!(fs::read(dest).unwrap(), [i as u8]);
            }
        }
    }
}

#[test]
fn history_cleanup_only_drops_reviewed_jobs_and_preserves_the_follow_up_chain() {
    use filepace_engine::HistoryScope;
    let f = Fixture::new();
    let id = interrupted_transfers(&f, true);
    let done = f.engine.create_file(f.root.clone(), "done".into()).unwrap();
    f.wait(&done, "done");
    let before = f.engine.review_history();
    assert_eq!(
        (before.count(), before.successful(), before.pending_files()),
        (2, 1, 4)
    );
    let retry = f.engine.retry_transfer(&id, 1).unwrap();
    f.wait(&retry, "done");
    assert!(f
        .engine
        .clear_reviewed_history(before, HistoryScope::AllFinished)
        .is_err());
    assert_eq!(f.engine.tasks().len(), 3);
    let plan = f.engine.review_history();
    assert_eq!(
        (plan.count(), plan.successful(), plan.pending_files()),
        (3, 1, 3)
    );
    let after = f
        .engine
        .create_file(f.root.clone(), "later".into())
        .unwrap();
    f.wait(&after, "done");
    f.engine
        .clear_reviewed_history(plan, HistoryScope::Successful)
        .unwrap();
    let current = f.engine.tasks();
    assert_eq!(current.len(), 3);
    assert!(!current.iter().any(|t| t.id == done));
    let rows = f.engine.transfer_items(&id, TransferFilter::All, 0, 6);
    assert_eq!(
        f.engine.later_transfer(&id, &rows[3]).unwrap().task_id,
        retry
    );
    let (conflict, _) = f.conflict();
    let reviewed = f.engine.review_history();
    assert_eq!(reviewed.count(), 3);
    f.engine.cancel(&conflict).unwrap();
    f.wait(&conflict, "cancelled");
    let other = Fixture::new();
    assert!(other
        .engine
        .clear_reviewed_history(f.engine.review_history(), HistoryScope::AllFinished)
        .is_err());
    f.engine
        .clear_reviewed_history(reviewed, HistoryScope::AllFinished)
        .unwrap();
    assert_eq!(f.engine.tasks().len(), 1);
    assert_eq!(f.engine.tasks()[0].id, conflict);
    assert_eq!(f.engine.preview_remaining(&conflict).unwrap().count(), 1);
    assert_eq!(
        fs::read(f.destination.join("海边")).unwrap(),
        "海边".as_bytes()
    );
    assert!(!f.root.join("海边").exists());
    for name in ["done", "later"] {
        assert!(f.root.join(name).is_file());
    }
}

#[test]
fn a_full_history_keeps_the_original_and_unchecked_retries() {
    let f = Fixture::new();
    let original = interrupted_transfers(&f, true);
    let mut selection = f.engine.preview_retries(&original).unwrap();
    selection.select_all(false);
    selection.toggle(1);
    for i in 0..99 {
        let id = f
            .engine
            .create_file(f.root.clone(), format!("entry-{i}"))
            .unwrap();
        f.wait(&id, "done");
    }
    assert_eq!(f.engine.tasks().len(), 100);
    let job = f.engine.retry_batch(selection).unwrap();
    assert_eq!(f.wait(&job, "done").completed, 1);
    let rest = f
        .engine
        .preview_retries(&original)
        .expect("unchecked photos must stay available");
    assert_eq!(rest.count(), 3);
    assert_eq!(
        fs::read(f.destination.join("海边")).unwrap(),
        "海边".as_bytes()
    );
    assert!(!f.root.join("海边").exists());
    for p in rest.sources() {
        assert!(p.is_file());
    }
    let extra = f
        .engine
        .create_file(f.root.clone(), "another".into())
        .unwrap();
    f.wait(&extra, "done");
    assert_eq!(f.engine.tasks().len(), 100);
    assert_eq!(f.engine.preview_retries(&original).unwrap().count(), 3);
    let rows = f
        .engine
        .transfer_items(&original, TransferFilter::All, 0, 6);
    assert_eq!(
        f.engine
            .later_transfer(&original, &rows[3])
            .unwrap()
            .task_id,
        job
    );
    assert!(!f.root.join("海边").exists());
    assert_eq!(fs::read(f.destination.join("日出")).unwrap(), b"old");
}

#[test]
fn checked_retries_leave_unselected_files_available_under_the_original_task() {
    let f = Fixture::new();
    let id = interrupted_transfers(&f, true);
    let mut stale = f.engine.preview_retries(&id).unwrap();
    stale.toggle(2);
    let mut none = f.engine.preview_retries(&id).unwrap();
    none.select_all(false);
    none.toggle(usize::MAX);
    assert_eq!(none.selected_count(), 0);
    assert!(f.engine.retry_batch(none).is_err());
    assert_eq!(f.wait(&id, "error").retry_count, 4);
    let mut selection = f.engine.preview_retries(&id).unwrap();
    assert_eq!(selection.selected_count(), 4);
    selection.select_all(false);
    selection.toggle(3);
    selection.toggle(2);
    assert!(!selection.selected(1) && selection.selected(3));
    let next = f.engine.retry_batch(selection).unwrap();
    let done = f.wait(&next, "done");
    assert_eq!((done.completed, done.transfer_count), (2, 2));
    assert!(f.engine.retry_batch(stale).is_err());
    let remaining = f.engine.preview_retries(&id).unwrap();
    assert_eq!(
        remaining.sources().collect::<Vec<_>>(),
        [f.root.join("日出"), f.root.join("海边")]
    );
    assert_eq!(fs::read(f.root.join("日出")).unwrap(), "日出".as_bytes());
    assert_eq!(fs::read(f.destination.join("日出")).unwrap(), b"old");
    assert_eq!(fs::read(f.root.join("海边")).unwrap(), "海边".as_bytes());
    assert!(!f.destination.join("海边").exists());
    let rows = f
        .engine
        .transfer_items(&id, TransferFilter::Unfinished, 0, 10);
    for (i, row) in rows.iter().enumerate() {
        let latest = f.engine.later_transfer(&id, row);
        if i < 3 {
            assert!(latest.is_none());
        } else {
            assert_eq!(latest.unwrap().item.unwrap().source, row.source);
        }
    }
    assert!(fs::read(f.destination.join("空白")).unwrap().is_empty());
    assert_eq!(fs::read(f.destination.join("山")).unwrap(), "山".as_bytes());
    assert!(!f.root.join("空白").exists() && !f.root.join("山").exists());
    let single = f.engine.retry_transfer(&id, 1).unwrap();
    assert_eq!(f.wait(&single, "done").completed, 1);
    assert_eq!(f.wait(&id, "error").retry_count, 1);
    assert!(!f.root.join("海边").exists());
    assert_eq!(
        fs::read(f.destination.join("海边")).unwrap(),
        "海边".as_bytes()
    );
    assert!(f.engine.retry_destination(&id, 0).is_some());
}

#[test]
fn cancelling_a_queued_retry_keeps_the_reviewed_unstarted_paths() {
    for batch in [true, false] {
        let f = Fixture::new();
        let id = interrupted_transfers(&f, true);
        let (block, _) = f.conflict();
        let reviewed = f.engine.preview_retries(&id).unwrap();
        let mut expected: Vec<_> = reviewed.sources().map(|path| path.to_owned()).collect();
        let retry = if batch {
            f.engine.retry_batch(reviewed).unwrap()
        } else {
            expected.truncate(1);
            f.engine.retry_transfer(&id, 0).unwrap()
        };
        f.wait(&retry, "queued");
        f.engine.cancel(&retry).unwrap();
        let cancelled = f.wait(&retry, "cancelled");
        f.engine.cancel(&block).unwrap();
        f.wait(&block, "cancelled");
        assert_eq!(cancelled.completed, 0);
        assert_eq!(cancelled.transfer_count, expected.len());
        assert_eq!(cancelled.unstarted_count, expected.len());
        assert!(!cancelled.cancelled_item);
        assert_eq!(cancelled.unfinished_count, expected.len());
        assert_eq!(cancelled.remaining_count, expected.len());
        let review = f.engine.preview_remaining(&retry).unwrap();
        assert!(review.after_cancel());
        assert_eq!(review.sources().collect::<Vec<_>>(), expected);
        let matches = f
            .engine
            .find_transfer_items(&id, TransferFilter::Unfinished, "日出", &false.into())
            .unwrap();
        let original = matches.page(0, 1).pop().unwrap();
        let later = f.engine.later_transfer(&id, &original).unwrap();
        assert_eq!(later.task_id, retry);
        assert_eq!(
            later.item.unwrap().outcome,
            filepace_engine::TransferOutcome::NotStarted
        );
        let items = f
            .engine
            .transfer_items(&retry, TransferFilter::Unfinished, 0, 10);
        assert_eq!(items.len(), expected.len());
        for (item, source) in items.iter().zip(expected) {
            assert_eq!(item.outcome, filepace_engine::TransferOutcome::NotStarted);
            assert_eq!(item.source, source);
            let name = source.file_name().unwrap();
            assert_eq!(item.destination, Some(f.destination.join(name)));
            assert!(source.exists());
        }
        assert_eq!(fs::read(f.destination.join("日出")).unwrap(), b"old");
        assert!(!f.destination.join("日出 (2)").exists());
        assert!(!f.destination.join("海边").exists());
        assert!(!f.destination.join("空白").exists());
        assert!(!f.destination.join("山").exists());
        let last = f.engine.retry_batch(review).unwrap();
        let conflict = wait_for_conflict(&f, &last, "日出");
        let active = f.engine.later_transfer(&id, &original).unwrap();
        assert_eq!(active.task_id, last);
        assert!(active.item.is_none());
        f.engine
            .resolve(&last, &conflict.id, Decision::KeepBoth, false)
            .unwrap();
        f.wait(&last, "done");
        let completed = f
            .engine
            .later_transfer(&id, &matches.page(0, 1)[0])
            .unwrap();
        let item = completed.item.unwrap();
        assert_eq!(completed.task_id, last);
        assert_eq!(item.outcome, filepace_engine::TransferOutcome::Completed);
        assert_eq!(item.destination, Some(f.destination.join("日出 (2)")));
        assert_eq!(
            fs::read(f.destination.join("日出 (2)")).unwrap(),
            "日出".as_bytes()
        );
        assert_eq!(fs::read(f.destination.join("日出")).unwrap(), b"old");
        assert!(!original.source.exists());
        assert_eq!(original.outcome, filepace_engine::TransferOutcome::Failed);
        f.engine.clear_history();
        assert!(f.engine.later_transfer(&id, &original).is_none());
        assert!(matches.page(0, 1).is_empty());
    }
}

#[test]
fn batch_retry_excludes_commits_skips_and_changed_files_and_undo_is_scoped() {
    use filepace_engine::TransferOutcome::{Completed, Failed};
    for moving in [false, true] {
        let f = Fixture::new();
        let id = interrupted_transfers(&f, moving);
        let batch = f.engine.preview_retries(&id).unwrap();
        assert_eq!(batch.count(), 4);
        assert_eq!(
            batch.sources().collect::<Vec<_>>(),
            ["日出", "海边", "空白", "山"].map(|n| f.root.join(n))
        );
        assert_eq!(batch.destination(), f.destination);
        // Hold the mutation queue while the files under review change.
        let (block, _) = f.conflict();
        let retry = f.engine.retry_batch(batch).unwrap();
        f.wait(&retry, "queued");
        assert!(f.engine.retry_transfer(&id, 1).is_err());
        assert!(f.engine.preview_retries(&id).is_err());
        fs::rename(f.root.join("海边"), f.root.join("原图")).unwrap();
        fs::write(f.root.join("海边"), b"new source").unwrap();
        fs::write(f.destination.join("山"), b"new destination").unwrap();
        f.engine.cancel(&block).unwrap();
        f.wait(&block, "cancelled");
        for name in ["日出", "山"] {
            let conflict = wait_for_conflict(&f, &retry, name);
            f.engine
                .resolve(&retry, &conflict.id, Decision::KeepBoth, false)
                .unwrap();
        }
        let result = f.wait(&retry, "error");
        assert_eq!(
            (result.completed, result.transfer_count, result.error_count),
            (3, 4, 1)
        );
        assert_eq!(result.retry_count, 0);
        let rows = f.engine.transfer_items(&retry, TransferFilter::All, 0, 8);
        assert_eq!(
            rows.iter().map(|r| r.outcome).collect::<Vec<_>>(),
            [Completed, Failed, Completed, Completed]
        );
        assert_eq!(rows[1].first_error, Some(0));
        let initial = f.engine.transfer_items(&id, TransferFilter::All, 0, 8);
        assert!(f.engine.later_transfer(&id, &initial[0]).is_none());
        assert!(f.engine.later_transfer(&id, &initial[1]).is_none());
        for (source, expected) in initial[2..].iter().zip(&rows) {
            let latest = f.engine.later_transfer(&id, source).unwrap();
            assert_eq!(latest.task_id, retry);
            let result = latest.item.unwrap();
            assert_eq!(result.source, expected.source);
            assert_eq!(result.destination, expected.destination);
            assert_eq!(result.outcome, expected.outcome);
        }
        assert_eq!(fs::read(f.root.join("海边")).unwrap(), b"new source");
        assert_eq!(fs::read_to_string(f.root.join("原图")).unwrap(), "海边");
        assert!(!f.destination.join("海边").exists());
        assert_eq!(
            fs::read_to_string(f.destination.join("已完成")).unwrap(),
            "已完成"
        );
        assert!(!f.destination.join("已完成 (2)").exists());
        assert_eq!(fs::read_to_string(f.root.join("跳过")).unwrap(), "跳过");
        assert_eq!(fs::read(f.destination.join("跳过")).unwrap(), b"old");
        assert_eq!(fs::read(f.destination.join("日出")).unwrap(), b"old");
        assert_eq!(
            fs::read(f.destination.join("山")).unwrap(),
            b"new destination"
        );
        for (name, target) in [("日出", "日出 (2)"), ("山", "山 (2)"), ("空白", "空白")] {
            let expected = if name == "空白" { "" } else { name };
            assert_eq!(
                fs::read_to_string(f.destination.join(target)).unwrap(),
                expected
            );
            assert_eq!(f.root.join(name).exists(), !moving);
            if !moving {
                assert_eq!(fs::read_to_string(f.root.join(name)).unwrap(), expected);
            }
        }
        if moving {
            f.wait(&f.engine.undo().unwrap(), "done");
            for name in ["日出", "山", "空白"] {
                let expected = if name == "空白" { "" } else { name };
                assert_eq!(fs::read_to_string(f.root.join(name)).unwrap(), expected);
            }
            assert!(!f.root.join("已完成").exists());
            assert_eq!(
                fs::read_to_string(f.destination.join("已完成")).unwrap(),
                "已完成"
            );
            assert_eq!(
                fs::read(f.destination.join("山")).unwrap(),
                b"new destination"
            );
            assert_eq!(fs::read(f.destination.join("日出")).unwrap(), b"old");
        }
        assert_eq!(
            f.engine
                .transfer_items(&id, TransferFilter::Unfinished, 0, 8)
                .len(),
            5
        );
    }
}

#[test]
fn batch_retry_requires_the_exact_reviewed_set_and_original_destination() {
    let f = Fixture::new();
    let id = interrupted_transfers(&f, true);
    let stale = f.engine.preview_retries(&id).unwrap();
    let one = f.engine.clone().retry_transfer(&id, 1).unwrap();
    f.wait(&one, "done");
    assert!(f.engine.retry_batch(stale).is_err());
    assert!(!f.engine.has_active());
    let batch = f.engine.preview_retries(&id).unwrap();
    assert_eq!(batch.count(), 3);
    let other = Fixture::new();
    assert!(other.engine.retry_batch(batch).is_err());
    let batch = f.engine.preview_retries(&id).unwrap();
    let saved = f.root.join("offline");
    fs::rename(&f.destination, &saved).unwrap();
    fs::create_dir(&f.destination).unwrap();
    let retry = f.engine.retry_batch(batch).unwrap();
    let failed = f.wait(&retry, "error");
    assert_eq!(
        (
            failed.completed,
            failed.retry_count,
            failed.unfinished_count
        ),
        (0, 0, 3)
    );
    assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 0);
    for name in ["日出", "山", "跳过", "空白"] {
        assert_eq!(
            fs::read_to_string(f.root.join(name)).unwrap(),
            if name == "空白" { "" } else { name }
        );
    }
    assert_eq!(fs::read_to_string(saved.join("已完成")).unwrap(), "已完成");
    assert_eq!(fs::read_to_string(saved.join("海边")).unwrap(), "海边");
    assert_eq!(fs::read(saved.join("日出")).unwrap(), b"old");
}

#[test]
fn preflight_failure_identifies_one_missing_source_without_transferring_its_peers() {
    use filepace_engine::TransferOutcome::NotStarted;
    for moving in [false, true] {
        let f = Fixture::new();
        let sources: Vec<_> = (0..9)
            .map(|n| f.root.join(format!("日落-{n}.jpg")))
            .collect();
        for (i, path) in sources.iter().enumerate() {
            if i != 6 {
                fs::write(path, [i as u8]).unwrap();
            }
        }
        let id = if moving {
            f.engine.move_items(sources.clone(), f.destination.clone())
        } else {
            f.engine.copy(sources.clone(), f.destination.clone())
        }
        .unwrap();
        let t = f.wait(&id, "error");
        assert_eq!(
            (t.completed, t.transfer_count, t.unfinished_count),
            (0, 9, 9)
        );
        assert_eq!((t.error_count, t.retry_count), (1, 0));
        assert_eq!((t.unstarted_count, t.failed_check), (9, Some(6)));
        assert!(t.errors[0].contains("找不到项目或链接目标"));
        let search = f
            .engine
            .find_transfer_items(&id, TransferFilter::Unfinished, "-6.", &false.into())
            .unwrap();
        assert_eq!(search.count(), 1);
        assert_eq!(search.page(0, 1)[0].first_error, Some(0));
        assert_eq!(
            f.engine
                .transfer_items(&id, TransferFilter::Unfinished, 5, 5)[1]
                .first_error,
            Some(0)
        );
        let rows = f
            .engine
            .transfer_items(&id, TransferFilter::Unfinished, 0, 20);
        assert_eq!(rows.len(), 9);
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row.source, sources[i]);
            assert_eq!(row.outcome, NotStarted);
            assert_eq!(row.first_error, (i == 6).then_some(0));
            if i != 6 {
                assert_eq!(fs::read(&row.source).unwrap(), [i as u8]);
            }
        }
        assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 0);
        assert!(!f.engine.can_undo());
        f.engine.clear_history();
        assert!(search.page(0, 1).is_empty());
    }
}

#[test]
fn destination_and_overlap_errors_remain_batch_wide() {
    let f = Fixture::new();
    let source = f.root.join("album");
    let child = source.join("photo.jpg");
    fs::create_dir(&source).unwrap();
    fs::write(&child, b"image").unwrap();
    for target in [f.destination.clone(), f.root.join("not-mounted")] {
        let job = f
            .engine
            .copy(vec![source.clone(), child.clone()], target)
            .unwrap();
        let task = f.wait(&job, "error");
        assert_eq!(
            (task.completed, task.unstarted_count, task.failed_check),
            (0, 2, None)
        );
        assert_eq!(task.error_count, 1);
        let rows = f
            .engine
            .transfer_items(&job, TransferFilter::Unfinished, 0, 10);
        assert!(rows.iter().all(|row| row.first_error.is_none()));
        assert_eq!(fs::read(&child).unwrap(), b"image");
        assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 0);
    }
}

#[test]
fn sparse_continuation_maps_filtered_files_back_to_the_original_photo_rows() {
    let f = Fixture::new();
    let paths = (0..260u16)
        .map(|i| {
            let path = f.root.join(format!("旅行-{i:03}.jpg"));
            fs::write(&path, i.to_le_bytes()).unwrap();
            path
        })
        .collect::<Vec<_>>();
    fs::write(f.destination.join("旅行-001.jpg"), b"old").unwrap();
    let id = f
        .engine
        .move_items(paths.clone(), f.destination.clone())
        .unwrap();
    f.wait(&id, "conflict");
    f.engine.cancel(&id).unwrap();
    assert_eq!(f.wait(&id, "cancelled").remaining_count, 259);
    let mut batch = f.engine.preview_remaining(&id).unwrap();
    for i in [1, 130, 259] {
        batch.toggle(i - 1);
    }
    let first = f.engine.retry_batch(batch).unwrap();
    assert_eq!(f.wait(&first, "done").completed, 256);
    let token = false.into();
    let found = f
        .engine
        .find_transfer_items(&id, TransferFilter::Unfinished, "-130", &token)
        .unwrap();
    let second = f.engine.matching_reviews(&id, &found, &token).1.unwrap();
    assert_eq!((second.count(), second.total_count()), (1, 3));
    assert!(second.sources().eq([paths[130].as_path()]));
    let second = f.engine.retry_batch(second).unwrap();
    assert_eq!(f.wait(&second, "done").completed, 1);
    let last = f.engine.preview_remaining(&id).unwrap();
    assert!(last
        .sources()
        .eq([paths[1].as_path(), paths[259].as_path()]));
    for (i, path) in paths.iter().enumerate() {
        let dest = f.destination.join(path.file_name().unwrap());
        let row = f
            .engine
            .transfer_items(&id, TransferFilter::All, i, 1)
            .pop()
            .unwrap();
        let later = f.engine.later_transfer(&id, &row);
        let expected = (i as u16).to_le_bytes();
        match i {
            1 | 259 => {
                assert!(later.is_none());
                assert_eq!(fs::read(path).unwrap(), expected);
                if i == 1 {
                    assert_eq!(fs::read(dest).unwrap(), b"old")
                } else {
                    assert!(!dest.exists())
                }
            }
            _ => {
                if i == 0 {
                    assert!(later.is_none())
                } else {
                    let next = later.unwrap();
                    assert_eq!(&next.task_id, if i == 130 { &second } else { &first });
                    assert_eq!(&next.item.unwrap().source, path);
                }
                assert!(!path.exists());
                assert_eq!(fs::read(dest).unwrap(), expected);
            }
        }
    }
}

#[test]
#[ignore = "measures ordinary same-volume photo moves with durable intent records"]
fn benchmark_photo_moves() {
    for (count, mixed) in [(16, false), (64, false), (260, false), (260, true)] {
        let f = Fixture::new();
        let files: Vec<_> = (0..count)
            .map(|i| {
                let path = f.root.join(format!("春日-{i:04}.jpg"));
                fs::write(&path, format!("file-{i}")).unwrap();
                path
            })
            .collect();
        let collision = |i| mixed && [8, 72, 136, 200, 258].contains(&i);
        for (i, file) in files.iter().enumerate() {
            if collision(i) {
                fs::write(f.destination.join(file.file_name().unwrap()), b"old").unwrap();
            }
        }
        let check = |moved: bool| {
            for (i, source) in files.iter().enumerate() {
                let target = f.destination.join(source.file_name().unwrap());
                let target = if collision(i) {
                    assert_eq!(fs::read(target).unwrap(), b"old");
                    f.destination.join(format!("春日-{i:04} (2).jpg"))
                } else {
                    target
                };
                let (here, gone) = if moved {
                    (&target, source)
                } else {
                    (source, &target)
                };
                assert!(!gone.exists());
                assert_eq!(fs::read(here).unwrap(), format!("file-{i}").as_bytes());
            }
            assert_eq!(
                fs::read_dir(f.root.join("data/transfer-recovery"))
                    .unwrap()
                    .count(),
                0
            );
        };
        let mut samples = Vec::new();
        for _ in 0..3 {
            let input = files.clone();
            let dest = f.destination.clone();
            let start = Instant::now();
            let id = f.engine.move_items(input, dest).unwrap();
            if mixed {
                let conflict = wait_for_conflict(&f, &id, "春日-0008.jpg");
                f.engine
                    .resolve(&id, &conflict.id, Decision::KeepBoth, true)
                    .unwrap();
            }
            while f.engine.has_active() {
                assert!(start.elapsed() < Duration::from_secs(120));
                std::thread::sleep(Duration::from_millis(1));
            }
            samples.push(start.elapsed());
            assert_eq!(f.wait(&id, "done").completed as usize, count);
            check(true);
            let undo = f.engine.undo().unwrap();
            assert_eq!(f.wait(&undo, "done").completed as usize, count);
            check(false);
        }
        samples.sort_unstable();
        eprintln!(
            "photo moves n={count} mixed={mixed} median={:?} samples={samples:?}",
            samples[1]
        );
    }
}

#[test]
#[ignore = "times small copies interrupted by five Keep Both decisions"]
fn benchmark_mixed_photo_copies() {
    let mut samples = Vec::new();
    for _ in 0..3 {
        let f = Fixture::new();
        let collision = |i| [8, 72, 136, 200, 258].contains(&i);
        let files: Vec<_> = (0..260)
            .map(|i| {
                let name = format!("春日-{i:04}.jpg");
                let from = f.root.join(&name);
                fs::write(&from, format!("file-{i}")).unwrap();
                if collision(i) {
                    fs::write(f.destination.join(&name), b"old").unwrap();
                }
                from
            })
            .collect();
        let input = files.clone();
        let dest = f.destination.clone();
        let start = Instant::now();
        let id = f.engine.copy(input, dest).unwrap();
        let conflict = wait_for_conflict(&f, &id, "春日-0008.jpg");
        f.engine
            .resolve(&id, &conflict.id, Decision::KeepBoth, true)
            .unwrap();
        while f.engine.has_active() {
            assert!(start.elapsed() < Duration::from_secs(120));
            std::thread::sleep(Duration::from_millis(1));
        }
        samples.push(start.elapsed());
        assert_eq!(f.wait(&id, "done").completed, 260);
        assert_eq!(
            fs::read_dir(f.root.join("data/transfer-recovery"))
                .unwrap()
                .count(),
            0
        );
        assert_eq!(fs::read_dir(&f.destination).unwrap().count(), 265);
        for (i, src) in files.iter().enumerate() {
            let target = f.destination.join(src.file_name().unwrap());
            let output = if collision(i) {
                assert_eq!(fs::read(target).unwrap(), b"old");
                f.destination.join(format!("春日-{i:04} (2).jpg"))
            } else {
                target
            };
            let data = format!("file-{i}");
            assert_eq!(fs::read(src).unwrap(), data.as_bytes());
            assert_eq!(fs::read(output).unwrap(), data.as_bytes());
        }
    }
    samples.sort_unstable();
    eprintln!(
        "photo copies n=260 mixed=true median={:?} samples={samples:?}",
        samples[1]
    );
}
