//! Index only the open filename field. Paths stay in the task's report.
use super::{Engine, TransferFilter, TransferItem, TransferResults};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock, Weak,
    },
};

/// Row indices only. Clearing task history releases its paths even if a
/// window has not yet dismissed a matching result page.
pub struct TransferMatches {
    report: Weak<TransferResults>,
    filter: TransferFilter,
    indices: Vec<usize>,
    failed_check: Option<usize>,
}

/// One open filename field. The engine never caches folded names in its
/// task history. Closing the field drops this table, including any old query.
pub struct TransferSearch {
    report: Weak<TransferResults>,
    filter: TransferFilter,
    failed_check: Option<usize>,
    names: OnceLock<FoldedNames>,
}

// NUL separates filenames so a match never crosses a row or either name.
// Large reports keep scanning the uncached tail instead of losing results.
struct FoldedNames {
    text: String,
    ends: Vec<u32>,
}

impl FoldedNames {
    const LIMIT: usize = 8 * 1024 * 1024;

    fn build(
        report: &TransferResults,
        filter: TransferFilter,
        cancel: &AtomicBool,
    ) -> Option<Self> {
        let capacity = report.count(filter).min(Self::LIMIT / 28);
        let mut names = Self {
            text: String::with_capacity(capacity * 24),
            ends: Vec::with_capacity(capacity),
        };
        for i in 0..capacity {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let item = report.item(filter, i);
            let original = item.source.file_name();
            let target = item.destination.as_deref().and_then(Path::file_name);
            if !names.push(original) || (original != target && !names.push(target)) {
                break;
            }
            names.ends.push(names.text.len() as u32);
        }
        Some(names)
    }

    fn push(&mut self, name: Option<&std::ffi::OsStr>) -> bool {
        let Some(name) = name else { return true };
        let name = name.to_string_lossy();
        let start = self.text.len();
        if name.is_ascii() {
            if start + name.len() >= self.text.capacity() {
                return false;
            }
            self.text.push_str(&name);
            self.text[start..].make_ascii_lowercase();
        } else {
            let folded = name.to_lowercase();
            if start + folded.len() >= self.text.capacity() {
                return false;
            }
            self.text.push_str(&folded);
        }
        self.text.push('\0');
        true
    }

    fn matches(&self, needle: &str, cancel: &AtomicBool, indices: &mut Vec<usize>) -> Option<()> {
        let mut from = 0;
        let mut row = 0;
        for chunk in self.ends.chunks(1024) {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let end = *chunk.last()? as usize;
            for (offset, _) in self.text[from..end].match_indices(needle) {
                while self.ends[row] as usize <= from + offset {
                    row += 1;
                }
                if indices.last() != Some(&row) {
                    indices.push(row);
                }
            }
            from = end;
        }
        Some(())
    }
}

impl TransferSearch {
    pub fn find(&self, query: &str, cancel: &AtomicBool) -> Option<TransferMatches> {
        let report = self.report.upgrade()?;
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let needle = query.trim().to_lowercase();
        let count = report.count(self.filter);
        let mut indices = Vec::new();
        let mut start = 0;
        let cacheable = !needle.is_empty() && !needle.contains('\0');
        if cacheable && self.names.get().is_none() {
            let table = FoldedNames::build(&report, self.filter, cancel)?;
            let _ = self.names.set(table);
        }
        if let Some(names) = self.names.get().filter(|_| cacheable) {
            names.matches(&needle, cancel, &mut indices)?;
            start = names.ends.len();
        }
        let contains =
            |name: &std::ffi::OsStr| name.to_string_lossy().to_lowercase().contains(&needle);
        for i in start..count {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            if needle.is_empty() {
                indices.push(i);
                continue;
            }
            let item = report.item(self.filter, i);
            let original = item.source.file_name();
            let target = item.destination.as_deref().and_then(Path::file_name);
            if original.is_some_and(contains)
                || (original != target && target.is_some_and(contains))
            {
                indices.push(i);
            }
        }
        Some(TransferMatches {
            report: self.report.clone(),
            filter: self.filter,
            indices,
            failed_check: self.failed_check,
        })
    }
}

impl TransferMatches {
    /// Compare original selection rows, never page positions, names, or
    /// offsets into the unfinished list. Both lists are in selection order.
    pub(crate) fn original_rows<'a>(
        &'a self,
        report: &'a Arc<TransferResults>,
    ) -> Option<impl Iterator<Item = usize> + 'a> {
        if self.filter == TransferFilter::Merged || !self.report.ptr_eq(&Arc::downgrade(report)) {
            return None;
        }
        Some(
            self.indices
                .iter()
                .filter_map(move |&i| report.item(self.filter, i).row),
        )
    }

    pub fn count(&self) -> usize {
        self.indices.len()
    }

    pub fn page(&self, offset: usize, limit: usize) -> Vec<TransferItem> {
        self.report.upgrade().map_or_else(Vec::new, |report| {
            report.page(
                self.filter,
                self.indices.iter().copied().skip(offset),
                limit,
                self.failed_check,
            )
        })
    }
}

impl Engine {
    /// Match original and destination file names, including Keep Both suffixes.
    /// Read only the frozen report. Never hold the task mutex during a scan.
    pub fn find_transfer_items(
        &self,
        id: &str,
        filter: TransferFilter,
        query: &str,
        cancel: &AtomicBool,
    ) -> Option<TransferMatches> {
        self.transfer_search(id, filter)?.find(query, cancel)
    }

    pub fn transfer_search(&self, id: &str, filter: TransferFilter) -> Option<TransferSearch> {
        let (report, failed_check) = self.finished_report(id)?;
        Some(TransferSearch {
            report: Arc::downgrade(&report),
            filter,
            failed_check,
            names: OnceLock::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Shared, TaskState};
    use std::path::PathBuf;

    fn history(rows: Vec<TransferItem>) -> Engine {
        let engine = Engine(Arc::new(Shared::default()));
        let mut task = TaskState {
            id: "photos".into(),
            status: "cancelled".into(),
            kind: "move".into(),
            ..Default::default()
        };
        task.results_mut().rows = rows;
        engine.0.tasks.lock().unwrap().insert(task.id.clone(), task);
        engine
    }

    #[test]
    fn indexed_queries_agree_with_a_full_scan_across_names_chunks_and_unicode() {
        let mut rows = Vec::new();
        for i in 0..3_100 {
            let (source, target) = match i {
                0 => ("ABC".to_owned(), "DEF".to_owned()),
                1 => ("GHI".to_owned(), "JKL".to_owned()),
                32 => ("İstanbul.图".into(), "ΟΣ".into()),
                1023 | 1024 | 2049 => ("云.JPG".into(), "云 (2).jpg".into()),
                _ => {
                    let name = format!("IMG-{i}.JPG");
                    (name.clone(), name)
                }
            };
            rows.push(TransferItem::new(
                PathBuf::from("old").join(source),
                Some(PathBuf::from("new").join(target)),
            ));
        }
        let engine = history(rows);
        let search = engine
            .transfer_search("photos", TransferFilter::Unfinished)
            .unwrap();
        let cancel = AtomicBool::new(true);
        assert!(search.find("img", &cancel).is_none());
        assert!(search.names.get().is_none());
        cancel.store(false, Ordering::Relaxed);
        let (report, _) = engine.finished_report("photos").unwrap();
        for query in [
            "jpg", "云 (2)", "云", "IMG", "i\u{307}", "ΟΣ", "cde", "fg", "c\0d", "old", "  ",
            " 10", "GHI", "云.JPG",
        ] {
            let needle = query.trim().to_lowercase();
            let expected: Vec<_> = report
                .rows
                .iter()
                .enumerate()
                .filter_map(|(i, item)| {
                    let yes = |p: &Path| {
                        p.file_name()
                            .unwrap()
                            .to_string_lossy()
                            .to_lowercase()
                            .contains(&needle)
                    };
                    (yes(&item.source) || item.destination.as_deref().is_some_and(yes)).then_some(i)
                })
                .collect();
            let found = search.find(query, &cancel).unwrap();
            assert_eq!(found.indices, expected, "{query:?}");
        }
        assert_eq!(search.names.get().unwrap().ends.len(), 3_100);
        cancel.store(true, Ordering::Relaxed);
        assert!(search.find("IMG", &cancel).is_none());
        drop(report);
        engine.clear_history();
        assert!(search.find("IMG", &false.into()).is_none());
    }

    #[test]
    fn long_filenames_over_the_index_budget_still_match_the_uncached_tail() {
        let rows = (0..100)
            .map(|i| {
                let source = format!("{}-{i}.jpg", "山".repeat(60));
                let target = format!("{}-{i}.jpg", "河".repeat(60));
                TransferItem::new(source.into(), Some(target.into()))
            })
            .collect();
        let engine = history(rows);
        let search = engine
            .transfer_search("photos", TransferFilter::All)
            .unwrap();
        assert_eq!(search.find(".JPG", &false.into()).unwrap().count(), 100);
        assert!(matches!(search.names.get().unwrap().ends.len(), 1..100));
        for query in ["河-99", "山-99"] {
            assert_eq!(search.find(query, &false.into()).unwrap().indices, [99]);
        }
    }

    #[test]
    #[ignore = "release benchmark for filename filtering across 100,000 transfer results"]
    fn benchmark_result_filter() {
        use std::time::Instant;
        let rows = (0..100_000)
            .map(|i| {
                let prefix = ["日出", "IMG", "海边", "DSC"][i % 4];
                let name = format!("{prefix}_{i:05}");
                let suffix = if i % 10 == 0 { " (2)" } else { "" };
                TransferItem::new(
                    PathBuf::from(format!("photos/left/{name}.JPG")),
                    Some(PathBuf::from(format!("photos/right/{name}{suffix}.JPG"))),
                )
            })
            .collect();
        let engine = history(rows);
        let cancel = AtomicBool::new(false);
        let cases = [
            ("I", 25_000),
            ("Im", 25_000),
            ("IMG_", 25_000),
            ("日出", 25_000),
            (".jPg", 100_000),
            ("(2)", 10_000),
            ("99999", 1),
            ("不存在", 0),
        ];
        let mut timings = vec![Vec::new(); cases.len()];
        let mut totals = Vec::new();
        for n in 0..16 {
            let total = Instant::now();
            let search = engine
                .transfer_search("photos", TransferFilter::All)
                .unwrap();
            for (i, (query, expected)) in cases.iter().enumerate() {
                let start = Instant::now();
                let found = search.find(query, &cancel).unwrap();
                assert_eq!(found.count(), *expected);
                if n > 0 {
                    timings[i].push(start.elapsed());
                }
            }
            if n > 0 {
                totals.push(total.elapsed());
            }
            if n == 0 {
                let storage = search.names.get().unwrap();
                eprintln!(
                    "Index capacity {} bytes for {} rows",
                    storage.text.capacity() + storage.ends.capacity() * std::mem::size_of::<u32>(),
                    storage.ends.len()
                );
            }
        }
        for ((query, _), mut samples) in cases.into_iter().zip(timings) {
            samples.sort_unstable();
            eprintln!("100k results {query:?} median {:?}", samples[7]);
        }
        totals.sort_unstable();
        eprintln!("100k results / 8 queries median {:?}", totals[7]);
    }
}
