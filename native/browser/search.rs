//! The index is a candidate source only. Both providers are optional and all
//! matches are re-checked against the current filesystem by the listing worker.
use super::{Entry, category::category};
use chrono::{Local, NaiveDate};
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    path::Path,
    process::Command,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::Duration,
};

pub const CATEGORIES: &[(&str, &str)] = &[
    ("", "不限"),
    ("folder", "文件夹"),
    ("documents", "文档"),
    ("images", "图片"),
    ("videos", "视频"),
    ("audio", "音频"),
    ("archives", "压缩包"),
    ("code", "代码"),
    ("apps", "应用与安装包"),
    ("other", "其他"),
];

/// Keep the original string values (including fractional MiB) when saving a
/// search. Re-evaluate the local calendar date on opening a saved search.
#[derive(Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchFields {
    pub query: String,
    pub category: String,
    pub date: String,
    pub until: String,
    pub size: String,
    pub exhaustive: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
pub struct Search {
    pub(super) tag: Option<crate::tags::Filter>,
    fields: SearchFields,
    needle: String,
    modified_after: Option<i64>,
    modified_before: Option<i64>,
    min_size: Option<u64>,
}

// Compare against the next local midnight for an inclusive end date. A day
// spanning a daylight-saving transition may be shorter or longer than 24h.
fn date_bound(value: &str, end: bool) -> Result<Option<i64>, String> {
    if value.is_empty() {
        return Ok(None);
    }
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .ok()
        .and_then(|date| if end { date.succ_opt() } else { Some(date) })
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .and_then(|midnight| midnight.and_local_timezone(Local).earliest())
        .map(|time| Some(time.timestamp()))
        .ok_or_else(|| "请输入有效日期，例如 2026-01-31".into())
}

impl Search {
    /// A tag is a live view, not a filename query. Keep its scope and catalog
    /// out of the ordinary search form and serialized search fields.
    pub fn tag(name: String, color: u8, data_dir: std::path::PathBuf) -> Self {
        Self {
            tag: Some(crate::tags::Filter {
                name,
                color,
                data_dir,
            }),
            ..Default::default()
        }
    }

    pub fn tag_filter(&self) -> Option<(&str, u8)> {
        self.tag.as_ref().map(|tag| (tag.name.as_str(), tag.color))
    }

    pub(super) fn plain(query: String) -> Self {
        let query = query.trim().to_owned();
        Self {
            needle: query.to_lowercase(),
            fields: SearchFields {
                query,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub fn new(mut fields: SearchFields) -> Result<Self, String> {
        fields.query = fields.query.trim().to_owned();
        fields.date = fields.date.trim().to_owned();
        fields.until = fields.until.trim().to_owned();
        fields.size = fields.size.trim().to_owned();
        if !CATEGORIES.iter().any(|(key, _)| *key == fields.category) {
            return Err("无法识别这个文件类型".into());
        }
        let modified_after = date_bound(&fields.date, false)?;
        let modified_before = date_bound(&fields.until, true)?;
        if let (Some(start), Some(end)) = (modified_after, modified_before)
            && start >= end
        {
            return Err("结束日期不能早于开始日期".into());
        }
        let min_size = if fields.size.is_empty() {
            None
        } else {
            let greater = fields.size.strip_prefix('>');
            let bytes = greater
                .unwrap_or(&fields.size)
                .trim()
                .parse::<f64>()
                .ok()
                .map(|n| n * 1_048_576.)
                .filter(|n| n.is_finite() && *n >= 0. && *n < u64::MAX as f64)
                .ok_or("最小大小应为非负数，单位为 MiB")?;
            Some(if greater.is_some() {
                bytes.floor() as u64 + 1
            } else {
                bytes.ceil() as u64
            })
        };
        if fields.category == "folder" && min_size.is_some() {
            return Err("文件夹没有文件大小，请清空最小大小".into());
        }
        let search = Self {
            tag: None,
            needle: fields.query.to_lowercase(),
            fields,
            modified_after,
            modified_before,
            min_size,
        };
        if search.is_empty() {
            return Ok(Self::default());
        }
        Ok(search)
    }

    pub(super) fn use_full_scan(&mut self) {
        self.fields.exhaustive = true;
    }

    pub fn fields(&self) -> &SearchFields {
        &self.fields
    }

    pub fn is_empty(&self) -> bool {
        self.tag.is_none()
            && self.needle.is_empty()
            && self.fields.category.is_empty()
            && self.modified_after.is_none()
            && self.modified_before.is_none()
            && self.min_size.is_none()
    }

    pub(super) fn matches(&self, entry: &Entry) -> bool {
        self.tag.is_none()
            && entry.matches(&self.needle)
            && (self.fields.category.is_empty()
                || self.fields.category == category(&entry.name, entry.is_dir))
            && self
                .min_size
                .is_none_or(|n| !entry.is_dir && entry.size >= n)
            && self
                .modified_after
                .is_none_or(|t| entry.modified as i128 >= i128::from(t))
            && self
                .modified_before
                .is_none_or(|t| i128::from(entry.modified) < i128::from(t))
    }
}

impl fmt::Display for Search {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some((name, _)) = self.tag_filter() {
            return write!(f, "标签 · {name}");
        }
        let fields = &self.fields;
        let mut labels = Vec::new();
        if !fields.query.is_empty() {
            labels.push(fields.query.clone());
        }
        if !fields.category.is_empty()
            && let Some((_, title)) = CATEGORIES.iter().find(|(key, _)| *key == fields.category)
        {
            labels.push((*title).into());
        }
        match (self.modified_after, self.modified_before) {
            (Some(_), Some(_)) => labels.push(format!("{} 至 {}", fields.date, fields.until)),
            (Some(_), None) => labels.push(format!("{} 起", fields.date)),
            (None, Some(_)) => labels.push(format!("截至 {}", fields.until)),
            _ => {}
        }
        if self.min_size.is_some() {
            if let Some(size) = fields.size.strip_prefix('>') {
                labels.push(format!("> {} MiB", size.trim()));
            } else {
                labels.push(format!("≥ {} MiB", fields.size));
            }
        }
        if fields.exhaustive {
            labels.push("完整扫描".into());
        }
        f.write_str(&labels.join(" · "))
    }
}

/// NUL delimiters preserve spaces and newlines inside names. Any provider
/// error, timeout, truncated output or oversized response triggers a scan.
pub(super) fn index(root: &Path, search: &Search, cancelled: &AtomicBool) -> Option<Vec<u8>> {
    let text = &search.fields.query;
    if search.fields.exhaustive || text.is_empty() || cancelled.load(Relaxed) {
        return None;
    }
    let command = native_query(root, text)?;
    let output = filepace_engine::system_process::run(
        command,
        || cancelled.load(Relaxed),
        Some(Duration::from_secs(4)),
    )
    .ok()?;
    // Windows applies TOP before Filepace checks type, size, dates and
    // hidden ancestors. Never publish a truncated candidate set as complete.
    #[cfg(windows)]
    if windows_index_capped(&output.stdout) {
        return None;
    }
    (output.status.success() && output.stdout.last() == Some(&0)).then_some(output.stdout)
}

#[cfg(any(windows, test))]
const WINDOWS_INDEX_ROWS: usize = 10_001;

#[cfg(any(windows, test))]
fn windows_index_capped(records: &[u8]) -> bool {
    records
        .split_inclusive(|&b| b == 0)
        .nth(WINDOWS_INDEX_ROWS - 1)
        .is_some()
}

#[cfg(target_os = "macos")]
fn native_query(root: &Path, text: &str) -> Option<Command> {
    // mdfind accepts query syntax and switches even without a shell. Use
    // plain names only; literal punctuation is always safe in the scanner.
    if text.starts_with('-')
        || !text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_'))
    {
        return None;
    }
    let mut cmd = Command::new("/usr/bin/mdfind");
    cmd.args(["-0", "-onlyin"]).arg(root).arg("-name").arg(text);
    Some(cmd)
}

#[cfg(windows)]
fn native_query(root: &Path, text: &str) -> Option<Command> {
    // Wildcards have different meanings in Search SQL. Never interpret
    // these as a pattern when the user asked for a literal substring.
    if text.contains(['%', '_', '[', ']', '*', '?', '\0']) {
        return None;
    }
    let root = root.to_str()?;
    let root = root.strip_prefix(r"\\?\").unwrap_or(root);
    if !matches!(Path::new(root).components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
    {
        return None;
    }
    // No user data is interpolated into PowerShell source. Escape SQL
    // literals within the fixed script and bound both query time and rows.
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$scope = $env:FILEPACE_SEARCH_ROOT.Replace("'", "''").Replace('\', '/')
$name = $env:FILEPACE_SEARCH_TEXT.Replace("'", "''")
$conn = [Data.OleDb.OleDbConnection]::new('Provider=Search.CollatorDSO;Extended Properties="Application=Windows"')
try {
    $conn.Open()
    $cmd = $conn.CreateCommand()
    $cmd.CommandText = "SELECT TOP {rows} System.ItemPathDisplay FROM SystemIndex WHERE SCOPE='file:$scope' AND System.FileName LIKE '%$name%'"
    $rows = $cmd.ExecuteReader()
    while ($rows.Read()) {
        if (-not $rows.IsDBNull(0)) { [Console]::Write($rows.GetString(0) + [char]0) }
    }
} finally {
    $conn.Dispose()
}
"#;
    let sys = filepace_engine::system_process::system_directory()?;
    let mut cmd = Command::new(sys.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    cmd.current_dir(sys)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"])
        .arg(SCRIPT.replace("{rows}", &WINDOWS_INDEX_ROWS.to_string()))
        .env("FILEPACE_SEARCH_ROOT", root)
        .env("FILEPACE_SEARCH_TEXT", text);
    Some(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_range_includes_the_entire_last_day_and_strict_size_excludes_equal_bytes() {
        use std::{
            fs::File,
            time::{Instant, UNIX_EPOCH},
        };
        let dir = tempfile::tempdir().unwrap();
        let search = Search::new(SearchFields {
            date: "2024-02-01".into(),
            until: "2024-02-29".into(),
            size: ">1".into(),
            category: "videos".into(),
            ..Default::default()
        })
        .unwrap();
        let start = search.modified_after.unwrap() as u64;
        let end = search.modified_before.unwrap() as u64;
        assert_eq!(search.min_size, Some(1_048_577));
        for (name, modified, size) in [
            ("before.mp4", start - 1, 1_048_577),
            ("first.mp4", start, 1_048_577),
            ("equal.mp4", start, 1_048_576),
            ("last.mp4", end - 1, 1_048_577),
            ("after.mp4", end, 1_048_577),
        ] {
            let file = File::create(dir.path().join(name)).unwrap();
            file.set_len(size).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(modified))
                .unwrap();
        }
        let mut browser = super::super::Browser::new(dir.path().into());
        browser.search_with(0, search);
        let deadline = Instant::now() + Duration::from_secs(5);
        while browser.tab(0).loading {
            browser.poll();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            browser
                .entries(0)
                .iter()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>(),
            ["first.mp4", "last.mp4"]
        );
    }

    #[test]
    fn windows_candidate_cap_is_detected_before_metadata_filters() {
        let mut records = b"C:\\root\\name.txt\0".repeat(WINDOWS_INDEX_ROWS - 1);
        assert!(!windows_index_capped(&records));
        records.extend_from_slice(b"C:\\root\\name.pdf\0");
        assert!(windows_index_capped(&records));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn spotlight_receives_plain_name_as_one_argument() {
        let dir = tempfile::tempdir().unwrap();
        let cmd = native_query(dir.path(), "报告 2026.PDF").unwrap();
        assert_eq!(cmd.get_program(), "/usr/bin/mdfind");
        assert_eq!(cmd.get_args().last().unwrap(), "报告 2026.PDF");
        for literal in ["-live", "x' *", "a || b"] {
            assert!(native_query(dir.path(), literal).is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_search_only_interpolates_data_after_sql_escaping() {
        let root = Path::new(r"\\?\C:\team's reports");
        let text = "O'Brien $(x)";
        let cmd = native_query(root, text).unwrap();
        assert!(
            cmd.get_program()
                .to_string_lossy()
                .ends_with("powershell.exe")
        );
        assert!(
            cmd.get_args()
                .all(|arg| !arg.to_string_lossy().contains(text))
        );
        assert!(
            cmd.get_envs()
                .any(|(_, value)| value.is_some_and(|s| s == text))
        );
        assert!(native_query(root, "a%").is_none());
        assert!(native_query(Path::new(r"\\server\share"), "document").is_none());
    }
}
