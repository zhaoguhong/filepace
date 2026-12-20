//! Use real rename and recovery paths, but only with temporary files.
use super::*;
use crate::{execute_transfer_plan, plan_transfer, Engine, RecoveryState, TaskState};

fn fixture(n: usize) -> (tempfile::TempDir, Engine, Vec<PathBuf>, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let log = root.join("data/transfer-recovery");
    let out = root.join("out");
    fs::create_dir(&out).unwrap();
    let files = (0..n)
        .map(|i| {
            let path = root.join(format!("晨光-{i}.jpg"));
            fs::write(&path, [i as u8]).unwrap();
            path
        })
        .collect();
    let engine = Engine::new(root.join("data")).unwrap();
    engine.0.tasks.lock().unwrap().insert(
        "task".into(),
        TaskState {
            id: "task".into(),
            kind: "move".into(),
            status: "running".into(),
            ..Default::default()
        },
    );
    (temp, engine, files, out, log)
}

#[test]
fn interrupted_direct_moves_leave_one_reviewable_record_with_all_pairs() {
    let (_temp, engine, files, out, log) = fixture(5);
    let plan = plan_transfer(&files, Some(&out), false, &|| Ok(())).unwrap();
    let parent = plan.folder.as_ref().unwrap();
    let mut op = Transfer::new(&engine.0, "task", true);
    op.begin_batch(&plan.items, parent).unwrap();
    assert_eq!(fs::read_dir(&log).unwrap().count(), 1);
    for (source, target) in &plan.items[..2] {
        op.run(source, target.as_deref().unwrap(), parent).unwrap();
    }
    // Simulate interruption after two successful renames, without finish_batch.
    drop(op);
    let restarted = Engine::new(log.parent().unwrap().to_owned()).unwrap();
    let notices = restarted.tasks();
    assert_eq!(notices.len(), 1);
    let t = &notices[0];
    assert_eq!(t.kind, "move");
    assert_eq!(t.recovery_count, files.len());
    let page = restarted
        .inspect_recovery(&t.id, 0, 5, &false.into())
        .unwrap();
    assert_eq!(page.items.len(), files.len());
    for (i, row) in page.items.iter().enumerate() {
        let from = row.source.as_ref().unwrap();
        let to = &row.target;
        assert_eq!(from.path, files[i]);
        assert_eq!(to.path, out.join(files[i].file_name().unwrap()));
        let (present, missing) = if i < 2 { (to, from) } else { (from, to) };
        assert_eq!(present.state, RecoveryState::File(1));
        assert_eq!(missing.state, RecoveryState::Missing);
        assert_eq!(fs::read(&present.path).unwrap(), [i as u8]);
        assert!(!missing.path.exists());
    }
    restarted.acknowledge_recovery(&t.id).unwrap();
    assert_eq!(fs::read_dir(log).unwrap().count(), 0);
    assert_eq!(fs::read_dir(out).unwrap().count(), 2);
}

#[test]
fn a_changed_move_record_stops_later_commits_but_keeps_undo_for_the_first() {
    let (temp, engine, files, out, log) = fixture(4);
    let state = &engine.0;
    let plan = plan_transfer(&files, Some(&out), false, &|| Ok(())).unwrap();
    plan.prepare_results(state, "task");
    let mut changed = None;
    let result = execute_transfer_plan(state, "task", "move", plan, &mut || {
        if changed.is_none() && state.tasks.lock().unwrap()["task"].completed == 1 {
            let record = fs::read_dir(&log).unwrap().next().unwrap().unwrap().path();
            fs::rename(&record, temp.path().join("saved.json")).unwrap();
            fs::write(&record, b"other record").unwrap();
            changed = Some(record);
        }
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(fs::read(changed.unwrap()).unwrap(), b"other record");
    let task = engine.tasks().pop().unwrap();
    assert_eq!(task.completed, 1);
    update(state, "task", |task| task.status = "error".into());
    assert_eq!(engine.preview_undo_move().unwrap().count(), 1);
    for (i, source) in files.iter().enumerate() {
        let target = out.join(source.file_name().unwrap());
        let (present, missing) = if i == 0 {
            (&target, source)
        } else {
            (source, &target)
        };
        assert!(!missing.exists());
        assert_eq!(fs::read(present).unwrap(), [i as u8]);
    }
}

#[test]
fn a_late_conflict_uses_its_own_target_and_cancellation_commits_only_the_prefix() {
    let (_temp, engine, files, out, log) = fixture(12);
    let plan = plan_transfer(&files, Some(&out), false, &|| Ok(())).unwrap();
    let state = &engine.0;
    plan.prepare_results(state, "task");
    plan.remember_files(state, "task");
    update(state, "task", |task| {
        task.policy = Some(crate::Decision::KeepBoth)
    });
    let old = out.join("晨光-2.jpg");
    let numbered = out.join("晨光-2 (2).jpg");
    let mut inserted = false;
    execute_transfer_plan(state, "task", "move", plan, &mut || {
        let done = state.tasks.lock().unwrap()["task"].completed;
        if done == 2 && !inserted {
            assert_eq!(fs::read_dir(&log).unwrap().count(), 1);
            fs::write(&old, b"old").unwrap();
            inserted = true;
        }
        if done == 4 {
            engine.cancel("task").unwrap();
            return Err(crate::TASK_CANCELLED.into());
        }
        Ok(())
    })
    .unwrap();
    let remaining = crate::retry::finish_selection(state, "task", true);
    update(state, "task", |t| {
        t.status = "cancelled".into();
        t.remaining = remaining;
    });
    let task = engine.tasks().pop().unwrap();
    assert_eq!(
        (task.completed, task.error_count, task.remaining_count),
        (4, 0, 8)
    );
    assert!(engine
        .preview_remaining("task")
        .unwrap()
        .sources()
        .eq(files[4..].iter().map(PathBuf::as_path)));
    assert_eq!(fs::read_dir(log).unwrap().count(), 0);
    assert_eq!(fs::read(&old).unwrap(), b"old");
    assert_eq!(fs::read(&numbered).unwrap(), [2]);
    let rows = engine.transfer_items("task", crate::TransferFilter::All, 0, 12);
    assert_eq!(rows[2].destination.as_ref(), Some(&numbered));
    assert_eq!(engine.preview_undo_move().unwrap().count(), 4);
    for (i, from) in files.iter().enumerate() {
        let target = if i == 2 {
            numbered.clone()
        } else {
            out.join(from.file_name().unwrap())
        };
        let (present, missing) = if i < 4 {
            (&target, from)
        } else {
            (from, &target)
        };
        assert_eq!(fs::read(present).unwrap(), [i as u8]);
        assert!(!missing.exists());
    }
}

#[test]
fn replacing_the_folder_at_the_flush_boundary_preserves_the_committed_run() {
    let (temp, engine, files, out, log) = fixture(66);
    let plan = plan_transfer(&files, Some(&out), false, &|| Ok(())).unwrap();
    let state = &engine.0;
    plan.prepare_results(state, "task");
    let parked = temp.path().join("previous");
    let result = execute_transfer_plan(state, "task", "move", plan, &mut || {
        if !parked.exists() && state.tasks.lock().unwrap()["task"].completed == 64 {
            fs::rename(&out, &parked).unwrap();
            fs::create_dir(&out).unwrap();
        }
        Ok(())
    });
    assert!(result.is_err());
    update(state, "task", |t| t.status = "error".into());
    let task = engine.tasks().pop().unwrap();
    assert_eq!((task.completed, task.unstarted_count), (64, 2));
    assert_eq!(engine.preview_undo_move().unwrap().count(), 64);
    assert_eq!(fs::read_dir(&log).unwrap().count(), 1);
    let check = Engine::new(log.parent().unwrap().to_owned()).unwrap();
    assert_eq!(check.tasks()[0].recovery_count, 64);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    for (i, source) in files.iter().enumerate() {
        let target = parked.join(source.file_name().unwrap());
        let (present, missing) = if i < 64 {
            (&target, source)
        } else {
            (source, &target)
        };
        assert_eq!(fs::read(present).unwrap(), [i as u8]);
        assert!(!missing.exists());
    }
}

#[test]
fn a_replaced_copy_intent_blocks_prepared_payloads_and_preserves_the_new_record() {
    let (temp, engine, files, out, log) = fixture(4);
    let plan = plan_transfer(&files, Some(&out), true, &|| Ok(())).unwrap();
    let parent = plan.folder.as_ref().unwrap();
    let mut op = Transfer::new(&engine.0, "task", false);
    assert_eq!(op.begin_batch(&plan.items, parent).unwrap(), 4);
    op.prepare_copies(&plan.items);
    let record = fs::read_dir(&log).unwrap().next().unwrap().unwrap().path();
    fs::rename(&record, temp.path().join("saved-copy.json")).unwrap();
    fs::write(&record, b"another job").unwrap();
    let target = plan.items[0].1.as_ref().unwrap();
    let result = op.run(&plan.items[0].0, target, parent);
    assert!(
        result.is_err(),
        "copy committed after its durable intent was replaced"
    );
    assert!(op.finish_batch().is_err());
    assert_eq!(fs::read(&record).unwrap(), b"another job");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    for (i, source) in files.iter().enumerate() {
        assert_eq!(fs::read(source).unwrap(), [i as u8]);
    }
}
