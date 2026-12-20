use super::*;

fn large_review(n: usize) -> RetryBatch {
    let temp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(temp.path()).unwrap();
    let path = root.join("sample.jpg");
    std::fs::write(&path, b"photo").unwrap();
    let original = Source::at(path).unwrap();
    let destination = Directory::at(&root).unwrap();
    // Only exercise review bookkeeping. These synthetic paths are never submitted.
    let items = (0..n)
        .map(|i| {
            let mut file = original.clone();
            file.path = root.join(format!("左栏-{i:05}.jpg"));
            (file, Some(root.join(format!("右栏-{i:05}.jpg"))))
        })
        .collect();
    RetryBatch::new(
        "photos",
        Selection::Remaining(Arc::new(Remaining {
            rows: OriginalRows::From(17),
            destination,
            items: Arc::new(items),
            indices: (0..n).collect(),
        })),
    )
}

#[test]
fn sparse_remaining_files_do_not_retain_the_complete_plan() {
    let mut review = large_review(4096);
    for i in [0, 311, 4095] {
        review.toggle(i);
    }
    let rest = review.retain_selected().unwrap().unwrap();
    assert_eq!(review.count(), 4093);
    assert_eq!(rest.len(), 3);
    assert!(rest.source(1).path.ends_with("左栏-00311.jpg"));
    assert_eq!(rest.report_rows().collect::<Vec<_>>(), [17, 328, 4112]);
    assert_eq!(
        rest.items.len(),
        3,
        "submitted metadata is still held by the original task"
    );
}

#[test]
#[ignore = "counts retained source and target storage after a nearly complete resubmission"]
fn benchmark_sparse_review() {
    let mut review = large_review(100_000);
    for i in [0, 12345, 99999] {
        review.toggle(i);
    }
    let start = std::time::Instant::now();
    let rest = review.retain_selected().unwrap().unwrap();
    let elapsed = start.elapsed();
    assert_eq!(review.count(), 99_997);
    assert_eq!(rest.len(), 3);
    drop(review);
    let bytes = rest.items.capacity() * std::mem::size_of::<(Source, Option<PathBuf>)>();
    eprintln!(
        "100000 slots, 3 remaining: {} stored, {} bytes of inline array storage, split took {:?}",
        rest.items.len(),
        bytes,
        elapsed
    );
}

#[test]
fn rejecting_a_sparse_resubmission_restores_the_exact_original_review() {
    let engine = Engine(Arc::new(Shared::default()));
    let mut review = large_review(4096);
    let Selection::Remaining(original) = &review.items else {
        unreachable!()
    };
    let original = original.clone();
    let mut tasks = engine.0.tasks.lock().unwrap();
    tasks.insert(
        "photos".into(),
        TaskState {
            id: "photos".into(),
            kind: "move".into(),
            status: "cancelled".into(),
            remaining: Some(original.clone()),
            ..Default::default()
        },
    );
    // The parent cannot be evicted, and all other slots are occupied.
    for n in 1..100 {
        let id = format!("copy-{n}");
        tasks.insert(
            id.clone(),
            TaskState {
                id,
                kind: "copy".into(),
                status: "queued".into(),
                ..Default::default()
            },
        );
    }
    drop(tasks);
    review.toggle(17);
    let error = engine.retry_batch(review).unwrap_err();
    assert!(error.contains("已满"), "{error}");
    let seen = engine.preview_remaining("photos").unwrap();
    assert_eq!(seen.count(), 4096);
    let Selection::Remaining(restored) = &seen.items else {
        unreachable!()
    };
    assert!(Arc::ptr_eq(restored, &original));
}
