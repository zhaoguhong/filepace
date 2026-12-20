//! Cooperative task scheduling. A paused transfer releases the mutation guard
//! only at explicit checkpoints, then services runnable queued work. Commit,
//! replacement rollback and source cleanup never yield halfway through.
use std::sync::{Arc, MutexGuard};

use crate::{cancelled, update, Shared, TaskQueue, TaskWork};

pub(crate) struct TaskExecution<'a> {
    shared: &'a Arc<Shared>,
    mutation: Option<MutexGuard<'a, ()>>,
}

impl<'a> TaskExecution<'a> {
    fn new(shared: &'a Arc<Shared>) -> Self {
        Self {
            shared,
            mutation: Some(shared.mutation.lock().unwrap()),
        }
    }

    fn publish(&mut self, id: &str) {
        let changes = self
            .shared
            .tasks
            .lock()
            .unwrap()
            .get_mut(id)
            .map(|task| std::mem::take(&mut task.file_changes))
            .unwrap_or_default();
        if !changes.is_empty() {
            self.shared.publish(changes);
        }
    }

    pub(crate) fn checkpoint(&mut self, id: &str) -> Result<(), String> {
        let pause = self
            .shared
            .tasks
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|task| task.pause_requested && !task.cancelled);
        if pause {
            // Publish already committed files under the mutation lock before
            // another task can mutate those paths or emit its own changes.
            self.publish(id);
            update(self.shared, id, |task| {
                task.status = "paused".into();
                if let Some(clock) = task.transfer_clock.take() {
                    task.transfer_millis = task
                        .transfer_base_millis
                        .saturating_add(clock.elapsed().as_millis().min(u64::MAX as u128) as u64);
                }
            });
            drop(self.mutation.take());
            {
                let mut queue = self.shared.task_queue.lock().unwrap();
                // This worker hands off its queue-consumer role. Its old loop
                // generation is invalid even when this task later resumes.
                queue.running = false;
                queue.generation += 1;
                start_worker(self.shared, &mut queue);
            }
            let tasks = self.shared.tasks.lock().unwrap();
            let tasks = self
                .shared
                .task_wake
                .wait_while(tasks, |tasks| {
                    tasks
                        .get(id)
                        .is_some_and(|task| task.pause_requested && !task.cancelled)
                })
                .unwrap();
            drop(tasks);
            self.mutation = Some(self.shared.mutation.lock().unwrap());
            update(self.shared, id, |task| {
                if !task.cancelled {
                    task.status = "running".into();
                    if task.current_total_bytes.is_some() {
                        task.transfer_base_millis = task.transfer_millis;
                        task.transfer_clock = Some(std::time::Instant::now());
                    }
                }
            });
        }
        crate::check_cancelled(self.shared, id)
    }
}

pub(crate) fn refresh_positions(shared: &Shared, queue: &TaskQueue) {
    let mut tasks = shared.tasks.lock().unwrap();
    for (position, (id, _)) in queue.pending.iter().enumerate() {
        if let Some(task) = tasks.get_mut(id) {
            if task.queue_position != Some(position) {
                task.queue_position = Some(position);
                shared.touch();
            }
        }
    }
}

pub(crate) fn next_job(shared: &Shared, queue: &mut TaskQueue) -> Option<(String, TaskWork)> {
    let mut tasks = shared.tasks.lock().unwrap();
    let position = queue.pending.iter().position(|(id, _)| {
        tasks
            .get(id)
            .is_none_or(|task| !task.pause_requested || task.cancelled)
    })?;
    let job = queue.pending.remove(position);
    if let Some((id, _)) = &job {
        if let Some(task) = tasks.get_mut(id) {
            task.queue_position = None;
            task.status = "running".into();
            task.can_pause = matches!(task.kind.as_str(), "copy" | "move" | "trash" | "metadata");
            shared.touch();
        }
    }
    drop(tasks);
    refresh_positions(shared, queue);
    job
}

pub(crate) fn reorder(shared: &Shared, id: &str, direction: &str) -> Result<(), String> {
    let mut queue = shared.task_queue.lock().unwrap();
    let from = queue
        .pending
        .iter()
        .position(|(task, _)| task == id)
        .ok_or("只能调整等待队列中的任务")?;
    let to = match direction {
        "up" => from.saturating_sub(1),
        "down" => (from + 1).min(queue.pending.len() - 1),
        "first" => 0,
        _ => return Err("无效的队列调整方向".into()),
    };
    if from != to {
        let job = queue.pending.remove(from).unwrap();
        queue.pending.insert(to, job);
        refresh_positions(shared, &queue);
    }
    Ok(())
}

pub(crate) fn execute(shared: &Arc<Shared>, (id, work): (String, TaskWork)) {
    let mut execution = TaskExecution::new(shared);
    let mut clean = true;
    if !cancelled(shared, &id) {
        update(shared, &id, |task| {
            task.status = if task.pause_requested {
                "pausing"
            } else {
                "running"
            }
            .into();
            task.can_pause = matches!(task.kind.as_str(), "copy" | "move" | "trash" | "metadata");
        });
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            work(shared, &id, &mut execution)
        }))
        .unwrap_or_else(|_| Err("文件任务意外停止，请检查源和目标位置".into()));
        if let Err(error) = result {
            clean = error == crate::TASK_CANCELLED;
            update(shared, &id, |task| {
                if !task.cancelled || error != crate::TASK_CANCELLED {
                    task.errors.push(error);
                }
            });
        }
    }
    execution.publish(&id);
    let remaining = crate::retry::finish_selection(shared, &id, clean);
    update(shared, &id, |task| {
        task.remaining = remaining;
        task.conflict = None;
        task.pause_requested = false;
        task.can_pause = false;
        task.status = if task.cancelled && !task.transfer_finished {
            "cancelled"
        } else if !task.errors.is_empty() {
            "error"
        } else {
            "done"
        }
        .into();
    });
}

pub(crate) fn start_worker(shared: &Arc<Shared>, queue: &mut TaskQueue) {
    if queue.running || queue.pending.is_empty() {
        return;
    }
    queue.running = true;
    queue.generation += 1;
    let generation = queue.generation;
    let shared = shared.clone();
    std::thread::spawn(move || loop {
        let job = {
            let mut queue = shared.task_queue.lock().unwrap();
            if queue.generation != generation {
                return;
            }
            let job = next_job(&shared, &mut queue);
            if job.is_none() {
                queue.running = false;
            }
            job
        };
        let Some(job) = job else {
            return;
        };
        execute(&shared, job);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        act_on_task,
        fs_safety::Directory,
        transfer::{Source, Transfer},
        Action, TaskState,
    };
    use std::{
        fs,
        path::Path,
        time::{Duration, Instant},
    };

    fn wait(shared: &Shared, id: &str, expected: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let task = shared.tasks.lock().unwrap()[id].snapshot();
            if task.status == expected {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{id}: expected {expected}, got {} ({:?})",
                task.status,
                task.errors
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn add_copy(shared: &Arc<Shared>, id: &str, source: &Path, target: &Path, moving: bool) {
        let source = Source::at(source.to_owned()).unwrap();
        let target = target.to_owned();
        let parent = Directory::parent(&target).unwrap();
        shared.tasks.lock().unwrap().insert(
            id.into(),
            TaskState {
                id: id.into(),
                kind: if moving { "move" } else { "copy" }.into(),
                status: "queued".into(),
                can_pause: true,
                ..Default::default()
            },
        );
        let work: TaskWork = Box::new(move |shared, id, execution| {
            let mut paused_once = false;
            let mut checkpoint = || {
                // Deterministically pause only once bytes are in a private stage.
                if !paused_once && shared.tasks.lock().unwrap()[id].bytes > 0 {
                    paused_once = true;
                    act_on_task(shared, id, Action::Pause).unwrap();
                }
                execution.checkpoint(id)
            };
            let mut transfer = Transfer::new(shared, id, moving);
            transfer.set_checkpoint(&mut checkpoint);
            // Staging forces the move fixture through cross-volume semantics.
            let result = transfer.stage(&source, &target, &parent, None);
            transfer.flush_changes();
            result
        });
        let mut queue = shared.task_queue.lock().unwrap();
        queue.pending.push_back((id.into(), work));
        refresh_positions(shared, &queue);
    }

    #[test]
    fn independently_resumes_and_cancels_two_paused_transfers_while_small_job_runs() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let bytes = vec![42; 3 * 1024 * 1024];
        let source_a = root.join("a.bin");
        let source_b = root.join("b.bin");
        let target_a = root.join("out-a.bin");
        let target_b = root.join("out-b.bin");
        let small = root.join("small.txt");
        fs::write(&source_a, &bytes).unwrap();
        fs::write(&source_b, &bytes).unwrap();
        let shared = Arc::new(Shared::default());
        add_copy(&shared, "a", &source_a, &target_a, true);
        add_copy(&shared, "b", &source_b, &target_b, false);
        shared.tasks.lock().unwrap().insert(
            "small".into(),
            TaskState {
                status: "queued".into(),
                kind: "copy".into(),
                ..Default::default()
            },
        );
        let small_target = small.clone();
        shared.task_queue.lock().unwrap().pending.push_back((
            "small".into(),
            Box::new(move |_, _, _| {
                fs::write(&small_target, b"small task finished").map_err(|e| e.to_string())
            }),
        ));
        {
            let mut queue = shared.task_queue.lock().unwrap();
            refresh_positions(&shared, &queue);
            start_worker(&shared, &mut queue);
        }
        wait(&shared, "a", "paused");
        wait(&shared, "b", "paused");
        wait(&shared, "small", "done");
        assert_eq!(fs::read(&small).unwrap(), b"small task finished");
        assert_eq!(fs::read(&source_a).unwrap(), bytes);
        assert_eq!(fs::read(&source_b).unwrap(), bytes);
        assert!(!target_a.exists() && !target_b.exists());
        let paused_bytes = shared.tasks.lock().unwrap()["b"].bytes;
        act_on_task(&shared, "a", Action::Resume).unwrap();
        wait(&shared, "a", "done");
        assert_eq!(fs::read(&target_a).unwrap(), bytes);
        assert!(!source_a.exists());
        assert_eq!(shared.tasks.lock().unwrap()["b"].status, "paused");
        assert_eq!(shared.tasks.lock().unwrap()["b"].bytes, paused_bytes);
        act_on_task(&shared, "b", Action::Cancel).unwrap();
        wait(&shared, "b", "cancelled");
        assert_eq!(fs::read(&source_b).unwrap(), bytes);
        assert!(!target_b.exists());
        // Completion status is published while the execution still owns the
        // guard, so wait for its release instead of racing the final unwind.
        assert!(shared.mutation.lock().is_ok());
    }

    #[test]
    fn queue_reordering_skips_paused_jobs_and_keeps_positions() {
        let shared = Arc::new(Shared::default());
        for id in ["a", "b", "c"] {
            shared.tasks.lock().unwrap().insert(
                id.into(),
                TaskState {
                    id: id.into(),
                    status: "queued".into(),
                    can_pause: true,
                    ..Default::default()
                },
            );
            shared
                .task_queue
                .lock()
                .unwrap()
                .pending
                .push_back((id.into(), Box::new(|_, _, _| Ok(()))));
        }
        reorder(&shared, "c", "first").unwrap();
        assert_eq!(shared.tasks.lock().unwrap()["c"].queue_position, Some(0));
        reorder(&shared, "a", "down").unwrap();
        assert_eq!(shared.tasks.lock().unwrap()["a"].queue_position, Some(2));
        assert!(reorder(&shared, "a", "invalid").is_err());
        act_on_task(&shared, "c", Action::Pause).unwrap();
        let job = next_job(&shared, &mut shared.task_queue.lock().unwrap()).unwrap();
        assert_eq!(job.0, "b");
        assert_eq!(shared.tasks.lock().unwrap()["c"].queue_position, Some(0));
        assert!(reorder(&shared, "b", "up").is_err());
        execute(&shared, job);
        assert_eq!(shared.tasks.lock().unwrap()["b"].status, "done");
        act_on_task(&shared, "c", Action::Cancel).unwrap();
        let job = next_job(&shared, &mut shared.task_queue.lock().unwrap()).unwrap();
        execute(&shared, job);
        assert_eq!(shared.tasks.lock().unwrap()["c"].status, "cancelled");
    }

    #[test]
    fn cancellation_removes_waiting_work_while_another_task_owns_the_mutation_lock() {
        let shared = Shared::default();
        for id in ["first", "second"] {
            shared.tasks.lock().unwrap().insert(
                id.into(),
                TaskState {
                    status: "queued".into(),
                    ..Default::default()
                },
            );
            shared.task_queue.lock().unwrap().pending.push_back((
                id.into(),
                Box::new(|_, _, _| panic!("queued work must not run")),
            ));
        }
        let _running = shared.mutation.lock().unwrap();
        act_on_task(&shared, "first", Action::Cancel).unwrap();
        let tasks = shared.tasks.lock().unwrap();
        assert_eq!(tasks["first"].status, "cancelled");
        assert_eq!(tasks["first"].queue_position, None);
        assert_eq!(tasks["second"].queue_position, Some(0));
        assert_eq!(shared.task_queue.lock().unwrap().pending.len(), 1);
    }

    #[test]
    #[cfg(not(windows))]
    fn rejects_changed_source_after_paused_move_and_preserves_both_locations() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let source = root.join("source.bin");
        let target = root.join("target.bin");
        let bytes = vec![7; 3 * 1024 * 1024];
        fs::write(&source, &bytes).unwrap();
        let shared = Arc::new(Shared::default());
        add_copy(&shared, "a", &source, &target, true);
        start_worker(&shared, &mut shared.task_queue.lock().unwrap());
        wait(&shared, "a", "paused");
        fs::write(&source, b"changed outside Filepace").unwrap();
        act_on_task(&shared, "a", Action::Resume).unwrap();
        wait(&shared, "a", "error");
        assert_eq!(fs::read(&source).unwrap(), b"changed outside Filepace");
        assert!(!target.exists());
    }
    #[test]
    #[cfg(target_os = "macos")]
    fn cancelling_prepared_copies_counts_only_the_published_group() {
        use crate::{transfer::FLUSH_GROUP, TransferFilter, TransferOutcome};
        let fixture = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(fixture.path()).unwrap();
        let engine = crate::Engine::new(root.join("profile")).unwrap();
        let dest = root.join("output");
        fs::create_dir(&dest).unwrap();
        let sources = (0..FLUSH_GROUP * 2)
            .map(|i| {
                let path = root.join(format!("{i}.jpg"));
                fs::write(&path, [i as u8]).unwrap();
                path
            })
            .collect::<Vec<_>>();
        let target = dest.clone();
        let files = sources.clone();
        let id = engine
            .prepare("copy", String::new(), move |state, id| {
                let plan = crate::TransferPlan::prepare(state, id, &files, Some(&target), true)?;
                plan.remember_files(state, id);
                Ok(Box::new(move |state, id, execution| {
                    let mut cancelled = false;
                    crate::execute_transfer_plan(state, id, "copy", plan, &mut || {
                        if !cancelled && state.tasks.lock().unwrap()[id].bytes > FLUSH_GROUP as u64
                        {
                            cancelled = true;
                            act_on_task(state, id, Action::Cancel)?;
                        }
                        execution.checkpoint(id)
                    })
                }))
            })
            .unwrap();
        wait(&engine.0, &id, "cancelled");
        let t = engine.tasks().pop().unwrap();
        assert_eq!(t.completed, FLUSH_GROUP as u64);
        assert!(t.bytes > t.completed);
        assert_eq!((t.unfinished_count, t.error_count), (FLUSH_GROUP, 0));
        assert_eq!(t.remaining_count, FLUSH_GROUP);
        assert_eq!(fs::read_dir(&dest).unwrap().count(), FLUSH_GROUP);
        let items = engine.transfer_items(&id, TransferFilter::All, 0, 100);
        assert_eq!(items.len(), sources.len());
        for (i, (file, item)) in sources.iter().zip(items).enumerate() {
            assert_eq!(fs::read(file).unwrap(), [i as u8]);
            let path = dest.join(file.file_name().unwrap());
            if i < FLUSH_GROUP {
                assert_eq!(fs::read(path).unwrap(), [i as u8]);
                assert_eq!(item.outcome, TransferOutcome::Completed);
            } else {
                assert!(!path.exists());
                assert_ne!(item.outcome, TransferOutcome::Completed);
            }
        }
        assert_eq!(
            fs::read_dir(root.join("profile/transfer-recovery"))
                .unwrap()
                .count(),
            0
        );
        let review = engine.preview_remaining(&id).unwrap();
        assert_eq!(
            review.sources().collect::<Vec<_>>(),
            &sources[FLUSH_GROUP..]
        );
        let next = engine.retry_batch(review).unwrap();
        wait(&engine.0, &next, "done");
        assert_eq!(fs::read_dir(&dest).unwrap().count(), sources.len());
        for (i, source) in sources.iter().enumerate() {
            assert_eq!(fs::read(source).unwrap(), [i as u8]);
            assert_eq!(
                fs::read(dest.join(source.file_name().unwrap())).unwrap(),
                [i as u8]
            );
        }
    }

    #[test]
    fn paused_copy_totals_yield_the_queue_and_never_authorize_a_new_source() {
        for cancel in [false, true] {
            let fixture = tempfile::tempdir().unwrap();
            let root = dunce::canonicalize(fixture.path()).unwrap();
            let engine = crate::Engine::new(root.join("profile")).unwrap();
            let dest = root.join("output");
            fs::create_dir(&dest).unwrap();
            let first = root.join("one");
            let second = root.join("two");
            fs::write(&first, b"one").unwrap();
            fs::write(&second, b"original").unwrap();
            let sources = [first.clone(), second.clone()];
            let target = dest.clone();
            let id = engine
                .prepare("copy", String::new(), move |state, id| {
                    let plan =
                        crate::TransferPlan::prepare(state, id, &sources, Some(&target), true)?;
                    plan.remember_files(state, id);
                    Ok(Box::new(move |state, id, execution| {
                        let mut calls = 0;
                        crate::execute_transfer_plan(state, id, "copy", plan, &mut || {
                            calls += 1;
                            if calls == 2 {
                                act_on_task(state, id, Action::Pause)?;
                            }
                            execution.checkpoint(id)
                        })
                    }))
                })
                .unwrap();
            wait(&engine.0, &id, "paused");
            assert_eq!(engine.0.tasks.lock().unwrap()[&id].phase, "正在统计总量");
            assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);

            let small = root.join("small");
            fs::write(&small, b"small").unwrap();
            let job = engine.copy(vec![small.clone()], dest.clone()).unwrap();
            wait(&engine.0, &job, "done");
            assert_eq!(fs::read(dest.join("small")).unwrap(), b"small");
            assert_eq!(fs::read(&small).unwrap(), b"small");
            if cancel {
                engine.cancel(&id).unwrap();
                wait(&engine.0, &id, "cancelled");
                let t = engine.tasks().into_iter().find(|t| t.id == id).unwrap();
                assert_eq!((t.completed, t.unstarted_count, t.error_count), (0, 2, 0));
                assert_eq!(t.remaining_count, 2);
                assert!(!t.cancelled_item);
                assert!(!dest.join("one").exists());
                assert_eq!(fs::read(&second).unwrap(), b"original");
            } else {
                fs::rename(&second, root.join("backup")).unwrap();
                fs::write(&second, b"new").unwrap();
                engine.resume(&id).unwrap();
                wait(&engine.0, &id, "error");
                let t = engine.tasks().into_iter().find(|t| t.id == id).unwrap();
                assert_eq!((t.completed, t.error_count, t.total_bytes), (1, 1, None));
                assert_eq!(fs::read(dest.join("one")).unwrap(), b"one");
                assert_eq!(fs::read(root.join("backup")).unwrap(), b"original");
                assert_eq!(fs::read(&second).unwrap(), b"new");
            }
            assert_eq!(fs::read(first).unwrap(), b"one");
            assert!(!dest.join("two").exists());
        }
    }

    #[test]
    fn late_cancel_cannot_hide_a_fully_committed_transfer() {
        let fixture = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(fixture.path()).unwrap();
        let source = root.join("photo.jpg");
        let destination = root.join("archive");
        fs::write(&source, b"photo").unwrap();
        fs::create_dir(&destination).unwrap();
        let plan = crate::plan_transfer(
            std::slice::from_ref(&source),
            Some(&destination),
            false,
            &|| Ok(()),
        )
        .unwrap();
        let shared = Arc::new(Shared::default());
        shared.tasks.lock().unwrap().insert(
            "move".into(),
            TaskState {
                kind: "move".into(),
                status: "queued".into(),
                ..Default::default()
            },
        );
        plan.remember_files(&shared, "move");
        let job: TaskWork = Box::new(move |state, id, execution| {
            crate::execute_transfer_plan(state, id, "move", plan, &mut || {
                execution.checkpoint(id)
            })?;
            // Cancel arrives after commit but before the worker publishes status.
            act_on_task(state, id, Action::Cancel)
        });
        execute(&shared, ("move".into(), job));
        assert!(!source.exists());
        assert_eq!(fs::read(destination.join("photo.jpg")).unwrap(), b"photo");
        let tasks = shared.tasks.lock().unwrap();
        assert_eq!(tasks["move"].completed, 1);
        assert_eq!(tasks["move"].status, "done");
        assert!(tasks["move"].remaining.is_none());
        assert!(tasks["move"].errors.is_empty());
    }

    #[test]
    fn cancelling_a_conflict_keeps_the_first_move_without_a_spurious_error() {
        let fixture = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(fixture.path()).unwrap();
        let source = root.join("photo.jpg");
        let next = root.join("next.jpg");
        let destination = root.join("archive");
        fs::write(&source, b"photo").unwrap();
        fs::write(&next, b"next").unwrap();
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("next.jpg"), b"archive").unwrap();
        let engine = crate::Engine::new(root.join("profile")).unwrap();
        let id = engine
            .move_items(vec![source.clone(), next.clone()], destination.clone())
            .unwrap();
        wait(&engine.0, &id, "conflict");
        engine.cancel(&id).unwrap();
        wait(&engine.0, &id, "cancelled");
        assert!(!source.exists());
        assert_eq!(fs::read(destination.join("photo.jpg")).unwrap(), b"photo");
        assert_eq!(fs::read(next).unwrap(), b"next");
        assert_eq!(fs::read(destination.join("next.jpg")).unwrap(), b"archive");
        let task = engine.tasks().pop().unwrap();
        assert_eq!((task.completed, task.skipped, task.error_count), (1, 0, 0));
        assert!(engine.can_undo());
    }

    #[test]
    fn cancelled_paused_batch_retains_undo_for_committed_move() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let first = root.join("first.txt");
        let second = root.join("second.txt");
        let destination = root.join("destination");
        fs::create_dir(&destination).unwrap();
        fs::write(&first, b"first original").unwrap();
        fs::write(&second, b"second original").unwrap();
        let sources = vec![first.clone(), second.clone()];
        let plan = crate::plan_transfer(&sources, Some(&destination), false, &|| Ok(())).unwrap();
        let shared = Arc::new(Shared::default());
        shared.tasks.lock().unwrap().insert(
            "batch".into(),
            TaskState {
                kind: "move".into(),
                status: "queued".into(),
                can_pause: true,
                ..Default::default()
            },
        );
        let job: TaskWork = Box::new(move |state, id, execution| {
            let mut paused = false;
            let mut checkpoint = || {
                if !paused && state.tasks.lock().unwrap()[id].completed == 1 {
                    paused = true;
                    act_on_task(state, id, Action::Pause).unwrap();
                }
                execution.checkpoint(id)
            };
            crate::execute_transfer_plan(state, id, "move", plan, &mut checkpoint)
        });
        shared
            .task_queue
            .lock()
            .unwrap()
            .pending
            .push_back(("batch".into(), job));
        start_worker(&shared, &mut shared.task_queue.lock().unwrap());
        wait(&shared, "batch", "paused");
        assert!(!first.exists());
        assert_eq!(
            fs::read(destination.join("first.txt")).unwrap(),
            b"first original"
        );
        assert_eq!(fs::read(&second).unwrap(), b"second original");
        act_on_task(&shared, "batch", Action::Cancel).unwrap();
        wait(&shared, "batch", "cancelled");
        let mut record = shared
            .undo
            .lock()
            .unwrap()
            .pop()
            .expect("committed first move must remain undoable");
        shared
            .tasks
            .lock()
            .unwrap()
            .insert("undo".into(), TaskState::default());
        crate::undo::reverse(&mut record, &shared, "undo").unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"first original");
        assert_eq!(fs::read(&second).unwrap(), b"second original");
        assert!(!destination.join("first.txt").exists());
        assert!(!destination.join("second.txt").exists());
    }
    #[test]
    fn rechecks_queued_source_after_paused_boundary_before_move() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let source = root.join("source.txt");
        let destination = root.join("destination");
        fs::create_dir(&destination).unwrap();
        fs::write(&source, b"original").unwrap();
        let sources = vec![source.clone()];
        let plan = crate::plan_transfer(&sources, Some(&destination), false, &|| Ok(())).unwrap();
        let shared = Arc::new(Shared::default());
        shared.tasks.lock().unwrap().insert(
            "move".into(),
            TaskState {
                kind: "move".into(),
                status: "queued".into(),
                can_pause: true,
                ..Default::default()
            },
        );
        let job: TaskWork = Box::new(move |state, id, execution| {
            let mut paused = false;
            let mut checkpoint = || {
                if !paused {
                    paused = true;
                    act_on_task(state, id, Action::Pause).unwrap();
                }
                execution.checkpoint(id)
            };
            crate::execute_transfer_plan(state, id, "move", plan, &mut checkpoint)
        });
        shared
            .task_queue
            .lock()
            .unwrap()
            .pending
            .push_back(("move".into(), job));
        start_worker(&shared, &mut shared.task_queue.lock().unwrap());
        wait(&shared, "move", "paused");
        fs::write(&source, b"changed after selection").unwrap();
        act_on_task(&shared, "move", Action::Resume).unwrap();
        wait(&shared, "move", "error");
        assert_eq!(fs::read(&source).unwrap(), b"changed after selection");
        assert!(!destination.join("source.txt").exists());
    }
}
