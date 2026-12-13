//! Read-only duplicate analysis. Group by length before opening any file.
//! A content check is explicit because it reads the matching files again.
use super::*;
use sha2::{Digest, Sha256};
use std::io::Read;
use walkdir::WalkDir;

pub struct DuplicateGroups {
    pub groups: Vec<(u64, Vec<PathBuf>)>,
    pub skipped: usize,
}

struct Candidate {
    path: PathBuf,
    snapshot: Snapshot,
}

fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("已取消检查".into())
    } else {
        Ok(())
    }
}

fn hash_file(
    path: PathBuf,
    size: u64,
    cancel: &AtomicBool,
    buffer: &mut [u8],
) -> Option<([u8; 32], Candidate)> {
    let mut hash = Sha256::new();
    if is_placeholder(&path.symlink_metadata().ok()?) {
        return None;
    }
    let mut file = open_regular_file(&path, false).ok()?;
    let meta = file.metadata().ok()?;
    if meta.len() != size {
        return None;
    }
    let snapshot = Snapshot::from_file(&file, &meta).ok()?;
    let mut remaining = size;
    while remaining > 0 {
        check(cancel).ok()?;
        let n = remaining.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..n]).ok()?;
        hash.update(&buffer[..n]);
        remaining -= n as u64;
    }
    if !snapshot.matches(&path) {
        return None;
    }
    Some((hash.finalize().into(), Candidate { path, snapshot }))
}

fn verify(
    candidates: &mut Vec<Candidate>,
    size: u64,
    cancel: &AtomicBool,
    buffer: &mut [u8],
) -> Result<(), String> {
    let mut checked = Vec::<Candidate>::with_capacity(candidates.len());
    for file in candidates.drain(..) {
        check(cancel)?;
        if !file.snapshot.matches(&file.path) {
            continue;
        }
        // If the reference changed, an already checked member can take its
        // place. Keep the group read-only even on partial I/O failures.
        while checked
            .last()
            .is_some_and(|prev| !prev.snapshot.matches(&prev.path))
        {
            checked.pop();
        }
        if let Some(other) = checked.last() {
            if comparison::equal_contents(
                [(&other.path, &other.snapshot), (&file.path, &file.snapshot)],
                size,
                cancel,
                buffer,
            ) != Some(true)
            {
                continue;
            }
        }
        checked.push(file);
    }
    checked.retain(|file| file.snapshot.matches(&file.path));
    *candidates = checked;
    check(cancel)
}

impl DuplicateGroups {
    pub fn read(root: &Path, by_content: bool, cancel: &AtomicBool) -> Result<Self, String> {
        let mut by_size = HashMap::<u64, Vec<PathBuf>>::new();
        let mut skipped = 0;
        let mut scan = WalkDir::new(root).follow_root_links(false).into_iter();
        while let Some(item) = scan.next() {
            check(cancel)?;
            let Ok(entry) = item else {
                skipped += 1;
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                skipped += 1;
                continue;
            };
            if is_link(&meta) || is_placeholder(&meta) {
                if entry.file_type().is_dir() {
                    scan.skip_current_dir();
                }
                skipped += 1;
                continue;
            }
            if meta.is_file() {
                by_size
                    .entry(meta.len())
                    .or_default()
                    .push(entry.into_path());
            }
        }
        let mut groups = Vec::new();
        let mut buffer = vec![0; 256 * 1024];
        for (size, paths) in by_size.into_iter().filter(|(_, v)| v.len() > 1) {
            let mut hashes = HashMap::<[u8; 32], Vec<Candidate>>::new();
            for path in paths {
                check(cancel)?;
                match hash_file(path, size, cancel, &mut buffer) {
                    Some((hash, file)) => hashes.entry(hash).or_default().push(file),
                    None => skipped += 1,
                }
            }
            for mut files in hashes.into_values().filter(|v| v.len() > 1) {
                let count = files.len();
                // hash_file already opened each empty file and verified its
                // length. Recheck its snapshot below without reopening pairs.
                if by_content && size != 0 {
                    verify(&mut files, size, cancel, &mut buffer)?;
                } else {
                    files.retain(|file| file.snapshot.matches(&file.path));
                }
                skipped += count - files.len();
                if files.len() > 1 {
                    let mut paths = files.into_iter().map(|file| file.path).collect::<Vec<_>>();
                    paths.sort();
                    groups.push((size, paths));
                }
            }
        }
        let extra =
            |(size, files): &(u64, Vec<PathBuf>)| size.saturating_mul((files.len() - 1) as u64);
        groups.sort_unstable_by(|a, b| extra(b).cmp(&extra(a)).then_with(|| a.1[0].cmp(&b.1[0])));
        check(cancel)?;
        Ok(Self { groups, skipped })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn orders_by_redundant_logical_bytes_and_keeps_folders_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in ["a", "b", "c", "d"] {
            fs::write(root.join(name), b"sample").unwrap();
        }
        for name in ["e", "f"] {
            fs::write(root.join(name), b"longer value").unwrap();
        }
        fs::write(root.join("g"), b"unique").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("a"), root.join("link")).unwrap();
        let cancel = AtomicBool::new(false);
        for mode in [false, true] {
            let found = DuplicateGroups::read(root, mode, &cancel).unwrap();
            assert_eq!(found.groups.len(), 2);
            assert_eq!(found.groups[0].1.len(), 4);
            assert_eq!(found.groups[1].1.len(), 2);
            assert_eq!(found.skipped, usize::from(cfg!(unix)));
        }
        assert_eq!(fs::read(root.join("g")).unwrap(), b"unique");
        cancel.store(true, Ordering::Relaxed);
        assert!(DuplicateGroups::read(root, true, &cancel).is_err());
    }

    #[test]
    fn verification_drops_stale_or_unequal_candidates_even_if_grouped_together() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let mut scratch = vec![0; 8192];
        let mut files = Vec::new();
        for i in 0..4 {
            let path = dir.path().join(i.to_string());
            let mut bytes = vec![8; 65537];
            if i == 2 {
                bytes[65536] = 7;
            }
            fs::write(&path, bytes).unwrap();
            files.push(hash_file(path, 65537, &cancel, &mut scratch).unwrap().1);
        }
        fs::write(&files[0].path, b"moved").unwrap();
        verify(&mut files, 65537, &cancel, &mut scratch).unwrap();
        assert_eq!(files.len(), 2);
        assert!(files[0].path.ends_with("1") && files[1].path.ends_with("3"));
    }
}
