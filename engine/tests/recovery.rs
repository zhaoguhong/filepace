use filepace_engine::{Engine, RecoveryState};
use serde_json::json;
use std::fs;

#[test]
fn after_restart_pages_report_positions_without_guessing_or_modifying_outcomes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    let data = root.join("profile");
    let log = data.join("transfer-recovery");
    fs::create_dir_all(&log).unwrap();
    let target = root.join("相册");
    let stage = root.join(".filepace-stage-interrupted");
    fs::create_dir(&target).unwrap();
    fs::create_dir(&stage).unwrap();
    fs::write(stage.join("0"), b"in progress").unwrap();
    let pairs: Vec<_> = (0..7)
        .map(|i| {
            let name = format!("风景-{i}.jpg");
            let from = root.join(&name);
            let to = target.join(name);
            fs::write(&from, [i as u8]).unwrap();
            if i < 2 {
                fs::write(&to, [99]).unwrap();
            }
            (from, to)
        })
        .collect();
    let journal = log.join("photos.json");
    let bytes = json!({
        "id": "photos", "task": "copy", "source": null, "target": target,
        "stage": stage, "backup": null, "moving": false, "phase": "复制中", "copies": pairs
    })
    .to_string();
    fs::write(&journal, &bytes).unwrap();
    let engine = Engine::new(data).unwrap();
    let id = "recovery-photos";
    let cancel = false.into();
    let task = &engine.tasks()[0];
    assert_eq!(task.recovery_count, 7);
    assert_eq!(
        (task.transfer_count, task.retry_count, task.remaining_count),
        (0, 0, 0)
    );
    assert!(engine.hide_unverified_recovery(id).is_err());
    assert!(engine.inspect_recovery(id, 0, 4, &true.into()).is_err());
    assert!(engine
        .inspect_recovery(id, usize::MAX, 100, &cancel)
        .unwrap()
        .items
        .is_empty());
    let first = engine.inspect_recovery(id, 0, 4, &cancel).unwrap();
    assert_eq!(first.phase, "复制中");
    assert_eq!(first.stage.unwrap().state, RecoveryState::Folder);
    assert_eq!(first.items.len(), 4);
    assert_eq!(first.items[0].target.state, RecoveryState::File(1));
    assert_eq!(first.items[2].target.state, RecoveryState::Missing);
    let last = engine.inspect_recovery(id, 4, 4, &cancel).unwrap();
    assert_eq!(last.items.len(), 3);
    assert_eq!(last.items[2].source.as_ref().unwrap().path, pairs[6].0);
    assert_eq!(last.items[2].target.path, pairs[6].1);
    fs::write(&pairs[6].1, b"").unwrap();
    let refreshed = engine.inspect_recovery(id, 6, 1, &cancel).unwrap();
    assert_eq!(refreshed.items[0].target.state, RecoveryState::File(0));
    assert_eq!(fs::read_to_string(&journal).unwrap(), bytes);
    engine.acknowledge_recovery(id).unwrap();
    assert!(!journal.exists());
    assert!(engine.inspect_recovery(id, 0, 4, &cancel).is_err());
    for (i, (from, to)) in pairs.iter().enumerate() {
        assert_eq!(fs::read(from).unwrap(), [i as u8]);
        match i {
            0 | 1 => assert_eq!(fs::read(to).unwrap(), [99]),
            6 => assert!(fs::read(to).unwrap().is_empty()),
            _ => assert!(!to.exists()),
        }
    }
    assert_eq!(fs::read(stage.join("0")).unwrap(), b"in progress");
}

#[test]
fn unverified_notices_cannot_remove_data_and_hidden_records_return_next_launch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    let data = root.join("profile");
    let log = data.join("transfer-recovery");
    fs::create_dir_all(&log).unwrap();
    let record = |target| {
        json!({
            "id": "other", "task": "move", "source": null, "target": target,
            "stage": null, "backup": null, "moving": true, "phase": "准备传输"
        })
        .to_string()
    };
    let files = [
        ("broken", "truncated".to_owned()),
        ("unrelated", record(root.join("photo.jpg"))),
        ("other", record(root.join("folder/../photo.jpg"))),
    ];
    for (name, bytes) in &files {
        fs::write(log.join(format!("{name}.json")), bytes).unwrap();
    }
    let engine = Engine::new(data.clone()).unwrap();
    for notice in engine.tasks() {
        assert_eq!(notice.recovery_count, 0);
        assert!(engine.acknowledge_recovery(&notice.id).is_err());
        assert!(engine
            .inspect_recovery(&notice.id, 0, 10, &false.into())
            .is_err());
        engine.hide_unverified_recovery(&notice.id).unwrap();
    }
    assert!(engine.tasks().is_empty());
    let next = Engine::new(data).unwrap();
    assert_eq!(next.tasks().len(), files.len());
    for (name, bytes) in files {
        assert_eq!(
            fs::read_to_string(log.join(format!("{name}.json"))).unwrap(),
            bytes
        );
    }
}

#[test]
fn renamed_pairs_and_changed_journals_stay_read_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap();
    let data = root.join("profile");
    let log = data.join("transfer-recovery");
    fs::create_dir_all(&log).unwrap();
    let source = root.join("old");
    let target = root.join("new");
    let backup = root.join("saved");
    fs::write(&target, b"new").unwrap();
    fs::write(&backup, b"original").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &source).unwrap();
    let path = log.join("rename.json");
    fs::write(
        &path,
        json!({
            "id": "rename", "task": "rename", "source": root, "target": root,
            "stage": null, "backup": backup, "moving": true, "phase": "批量改名",
            "renames": [[source, target]]
        })
        .to_string(),
    )
    .unwrap();
    let engine = Engine::new(data).unwrap();
    let id = "recovery-rename";
    let review = engine.inspect_recovery(id, 0, 5, &false.into()).unwrap();
    assert_eq!(review.backup.unwrap().state, RecoveryState::File(8));
    assert_eq!(review.items[0].target.path, target);
    #[cfg(unix)]
    assert_eq!(
        review.items[0].source.as_ref().unwrap().state,
        RecoveryState::Link
    );
    fs::rename(&path, root.join("previous")).unwrap();
    fs::write(&path, b"changed").unwrap();
    assert!(engine.inspect_recovery(id, 0, 5, &false.into()).is_err());
    assert!(engine.acknowledge_recovery(id).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"changed");
    assert_eq!(fs::read(&target).unwrap(), b"new");
    assert_eq!(fs::read(&backup).unwrap(), b"original");
}

#[test]
fn read_only_location_groups_preserve_order_and_distinguish_missing_from_unknown() {
    use filepace_engine::RecoveryGroup::*;
    let temp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(temp.path()).unwrap();
    let left = root.join("left");
    let right = root.join("right");
    let data = root.join("data");
    let log = data.join("transfer-recovery");
    for folder in [&left, &right, &log] {
        fs::create_dir_all(folder).unwrap();
    }
    let pairs = (0..64)
        .map(|i| {
            let file = format!("照片-{i}.jpg");
            let from = left.join(&file);
            let to = right.join(&file);
            if matches!(i % 4, 0 | 2) {
                fs::write(&from, [i as u8]).unwrap();
            }
            if matches!(i % 4, 1 | 2) {
                fs::write(&to, [255 - i as u8]).unwrap();
            }
            (from, to)
        })
        .collect::<Vec<_>>();
    let bytes = json!({"id":"move","task":"task","source":null,"target":right,"stage":null,
        "backup":null,"moving":true,"phase":"分批移动","renames":pairs,"direct_moves":true})
    .to_string();
    let record = log.join("move.json");
    fs::write(&record, &bytes).unwrap();
    let engine = Engine::new(data).unwrap();
    let id = "recovery-move";
    let cancel = false.into();
    assert!(engine.inspect_all_recovery(id, &true.into()).is_err());
    let scan = engine.inspect_all_recovery(id, &cancel).unwrap();
    assert_eq!(scan.count(None), 64);
    for (r, group) in [SourceOnly, TargetOnly, Both, Neither]
        .into_iter()
        .enumerate()
    {
        assert_eq!(scan.count(Some(group)), 16);
        let last = scan.page(Some(group), 14, 3);
        assert_eq!(last.items.len(), 2);
        for (n, item) in last.items.iter().enumerate() {
            let pair = &pairs[(14 + n) * 4 + r];
            assert_eq!(item.source.as_ref().unwrap().path, pair.0);
            assert_eq!(item.target.path, pair.1);
        }
    }
    assert_eq!(scan.count(Some(Uncertain)), 0);
    assert!(scan.page(None, usize::MAX, 1).items.is_empty());
    fs::write(&pairs[0].1, b"").unwrap();
    assert_eq!(
        scan.page(None, 0, 1).items[0].target.state,
        RecoveryState::Missing
    );
    let fresh = engine.inspect_all_recovery(id, &cancel).unwrap();
    assert_eq!(fresh.count(Some(SourceOnly)), 15);
    assert_eq!(fresh.count(Some(Both)), 17);
    assert_eq!(
        fresh.page(Some(Both), 0, 1).items[0].target.state,
        RecoveryState::File(0)
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&pairs[2].0, &pairs[3].0).unwrap();
        let links = engine.inspect_all_recovery(id, &cancel).unwrap();
        assert_eq!(links.count(Some(Neither)), 15);
        assert_eq!(links.count(Some(Uncertain)), 1);
        assert_eq!(
            links.page(Some(Uncertain), 0, 1).items[0]
                .source
                .as_ref()
                .unwrap()
                .state,
            RecoveryState::Link
        );
    }
    assert_eq!(fs::read_to_string(&record).unwrap(), bytes);
    fs::rename(&record, root.join("saved.json")).unwrap();
    fs::write(&record, b"new").unwrap();
    assert!(engine.inspect_all_recovery(id, &cancel).is_err());
    assert!(engine.acknowledge_recovery(id).is_err());
    assert_eq!(fs::read(record).unwrap(), b"new");
    for (i, (from, to)) in pairs.iter().enumerate() {
        if matches!(i % 4, 0 | 2) {
            assert_eq!(fs::read(from).unwrap(), [i as u8]);
        }
        if matches!(i % 4, 1 | 2) {
            assert_eq!(fs::read(to).unwrap(), [255 - i as u8]);
        }
    }
}

#[test]
fn optional_comparison_reads_only_the_reviewed_pair_and_rejects_a_substitution() {
    use filepace_engine::RecoveryGroup::Both;
    let temp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(temp.path()).unwrap();
    let data = root.join("profile");
    let log = data.join("transfer-recovery");
    let to = root.join("out");
    fs::create_dir_all(&log).unwrap();
    fs::create_dir(&to).unwrap();
    let files = [
        "missing",
        "equal",
        "different",
        "empty",
        "shorter",
        "folder",
        "link",
    ];
    let pairs = files.map(|name| (root.join(name), to.join(name)));
    for (i, (from, target)) in pairs.iter().enumerate().take(5) {
        let mut bytes = if i == 3 {
            Vec::new()
        } else {
            vec![21u8; 160 * 1024 + 7]
        };
        fs::write(from, &bytes).unwrap();
        match i {
            0 => continue,
            2 => *bytes.last_mut().unwrap() = 23,
            4 => {
                bytes.pop();
            }
            _ => {}
        }
        fs::write(target, bytes).unwrap();
    }
    fs::create_dir(&pairs[5].0).unwrap();
    fs::create_dir(&pairs[5].1).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&pairs[1].0, &pairs[6].0).unwrap();
        fs::copy(&pairs[1].1, &pairs[6].1).unwrap();
    }
    let journal = log.join("pairs.json");
    let bytes = json!({"id":"pairs","task":"copy","source":null,"target":to,
        "stage":null,"backup":null,"moving":false,"phase":"复制中","copies":pairs})
    .to_string();
    fs::write(&journal, &bytes).unwrap();
    let engine = Engine::new(data).unwrap();
    let id = "recovery-pairs";
    let cancel = false.into();
    let page = engine.inspect_recovery(id, 0, 10, &cancel).unwrap();
    for i in [0, 4, 5, 6] {
        assert!(!page.items[i].can_compare());
        assert!(engine
            .compare_recovery(id, &page.items[i], &cancel)
            .is_err());
    }
    let scan = engine.inspect_all_recovery(id, &cancel).unwrap();
    let rows = scan.page(Some(Both), 0, 3).items;
    assert!(rows[0].can_compare());
    assert!(engine.compare_recovery(id, &rows[0], &cancel).unwrap());
    assert!(!engine.compare_recovery(id, &rows[1], &cancel).unwrap());
    assert!(engine.compare_recovery(id, &rows[2], &cancel).unwrap());
    assert!(engine.compare_recovery(id, &rows[0], &true.into()).is_err());
    let mut altered = rows[0].clone();
    altered.target.path = pairs[2].1.clone();
    assert!(engine.compare_recovery(id, &altered, &cancel).is_err());
    let parked = root.join("parked");
    fs::rename(&pairs[1].1, &parked).unwrap();
    fs::copy(&parked, &pairs[1].1).unwrap();
    assert!(engine.compare_recovery(id, &rows[0], &cancel).is_err());
    assert!(engine
        .compare_recovery(id, &page.items[1], &cancel)
        .is_err());
    let refreshed = engine.inspect_recovery(id, 1, 1, &cancel).unwrap();
    assert!(engine
        .compare_recovery(id, &refreshed.items[0], &cancel)
        .unwrap());
    assert_eq!(fs::read_to_string(journal).unwrap(), bytes);
    assert_eq!(
        fs::read(&pairs[1].0).unwrap(),
        fs::read(&pairs[1].1).unwrap()
    );
    assert_eq!(fs::read(&pairs[2].1).unwrap().last(), Some(&23));
    engine.acknowledge_recovery(id).unwrap();
    assert!(engine
        .compare_recovery(id, &refreshed.items[0], &cancel)
        .is_err());
}
