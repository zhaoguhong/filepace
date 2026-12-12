//! The catalog and system indexes are only candidate sources. Re-read native
//! tags and local overrides by file identity before exposing a path to actions.
use super::{Catalog, Result, Tags, default_color, inspect, valid};
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::{Duration, Instant},
};

const MAX_INDEX: usize = 20_000;
const MAX_CHILDREN: usize = 10_000;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) struct Filter {
    pub name: String,
    pub color: u8,
    pub data_dir: PathBuf,
}

impl Filter {
    fn by_color(&self) -> bool {
        default_color(&self.name) == Some(self.color)
    }

    fn matches(&self, tags: &Tags) -> bool {
        if self.by_color() {
            tags.iter().any(|(name, &color)| {
                color == self.color || (color == 0 && default_color(name) == Some(self.color))
            })
        } else {
            tags.contains_key(&self.name)
        }
    }

    pub(crate) fn visit(
        &self,
        current: &Path,
        cancelled: &AtomicBool,
        publish: impl FnMut(PathBuf, &fs::Metadata) -> bool,
    ) -> Result<Option<String>> {
        self.visit_with(current, cancelled, publish, || {
            if cfg!(any(test, feature = "ui-smoke")) {
                return Some(Vec::new());
            }
            let output = filepace_engine::system_process::run(
                self.command()?,
                || cancelled.load(Relaxed),
                Some(Duration::from_secs(4)),
            )
            .ok()?;
            (output.status.success()
                && (output.stdout.is_empty() || output.stdout.last() == Some(&0)))
            .then_some(output.stdout)
        })
    }

    pub(super) fn visit_with(
        &self,
        current: &Path,
        cancelled: &AtomicBool,
        mut publish: impl FnMut(PathBuf, &fs::Metadata) -> bool,
        index: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Result<Option<String>> {
        if !valid(&self.name) || self.color > 7 {
            return Err("标签名称或颜色无效".into());
        }
        if cancelled.load(Relaxed) {
            return Ok(None);
        }
        let db = Catalog::load(&self.data_dir)?;
        let mut shown = HashSet::new();
        // The engine can remember a canonical path while navigation uses a
        // volume alias (e.g. /private/var and /var). Prefer the pane spelling
        // under the active directory before checking visibility or deduping.
        let root = current.canonicalize().ok();
        let mut consider = |path: &Path, expected: Option<&str>| {
            if cancelled.load(Relaxed) {
                return false;
            }
            if !usable(path) {
                return true;
            }
            let Some((meta, source)) = inspect(path) else {
                return true;
            };
            if expected.is_some_and(|id| source.id != id) || !self.matches(&db.item(&source).tags) {
                return true;
            }
            // Different directories often contain the same filename. Merge
            // only aliases of the same full path, keeping real hard links.
            let Ok(actual) = path.canonicalize() else {
                return true;
            };
            let display = root
                .as_deref()
                .and_then(|root| actual.strip_prefix(root).ok())
                .map(|relative| current.join(relative))
                .unwrap_or_else(|| path.to_owned());
            !shown.insert(actual) || publish(display, &meta)
        };

        // Include native records too. Their system labels may have changed
        // since the last edit, so the old tag list cannot be a negative filter.
        for (id, item) in &db.items {
            if !consider(&item.path, Some(id)) {
                return Ok(None);
            }
        }
        if cancelled.load(Relaxed) {
            return Ok(None);
        }
        let mut warnings = Vec::new();
        if let Some(output) = index() {
            for (i, record) in output
                .split(|&b| b == 0)
                .filter(|v| !v.is_empty())
                .enumerate()
            {
                if i == MAX_INDEX {
                    warnings.push("系统标签索引结果过多，仅核对了部分项目");
                    break;
                }
                if let Ok(text) = std::str::from_utf8(record)
                    && !consider(Path::new(text), None)
                {
                    return Ok(None);
                }
            }
        } else {
            warnings.push("系统标签索引暂不可用，已查找本地记录和当前目录");
        }
        if cancelled.load(Relaxed) {
            return Ok(None);
        }
        // Indexes miss fresh edits and unindexed volumes. Only supplement
        // with direct children. Do not walk a disk when a provider is absent.
        let start = Instant::now();
        if let Ok(children) = fs::read_dir(current) {
            for (i, entry) in children.enumerate() {
                if i == MAX_CHILDREN || start.elapsed() > Duration::from_secs(3) {
                    warnings.push("当前目录项目较多，仅核对了部分项目");
                    break;
                }
                if let Ok(entry) = entry
                    && !consider(&entry.path(), None)
                {
                    return Ok(None);
                }
            }
        }
        Ok((!warnings.is_empty()).then(|| warnings.join("。")))
    }

    #[cfg(target_os = "macos")]
    fn command(&self) -> Option<Command> {
        // Never interpolate Spotlight metacharacters. For unusual names and
        // translated color names use a broad, bounded query and exact checks.
        let query = if !self.by_color()
            && self
                .name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '.' | '_'))
        {
            format!("kMDItemUserTags == \"{}\"", self.name)
        } else {
            "kMDItemUserTags == \"*\"".to_owned()
        };
        let mut command = Command::new("/usr/bin/mdfind");
        command.arg("-0").arg(query);
        Some(command)
    }

    #[cfg(windows)]
    fn command(&self) -> Option<Command> {
        // The script itself is fixed. Limit rows before crossing the process
        // boundary and quote the literal inside Windows Search SQL.
        const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$conn = [Data.OleDb.OleDbConnection]::new('Provider=Search.CollatorDSO;Extended Properties="Application=Windows"')
try {
    $conn.Open()
    $cmd = $conn.CreateCommand()
    $where = 'System.Keywords IS NOT NULL'
    if ($env:FILEPACE_TAG_NAME) {
        $where = "System.Keywords = '" + $env:FILEPACE_TAG_NAME.Replace("'", "''") + "'"
    }
    $cmd.CommandText = "SELECT TOP {rows} System.ItemPathDisplay FROM SystemIndex WHERE $where"
    $rows = $cmd.ExecuteReader()
    while ($rows.Read()) {
        if (-not $rows.IsDBNull(0)) { [Console]::Write($rows.GetString(0) + [char]0) }
    }
} finally {
    $conn.Dispose()
}
"#;
        let system = filepace_engine::system_process::system_directory()?;
        let mut command = Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
        command
            .current_dir(system)
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"])
            .arg(SCRIPT.replace("{rows}", &(MAX_INDEX + 1).to_string()))
            .env(
                "FILEPACE_TAG_NAME",
                if self.by_color() { "" } else { &self.name },
            );
        Some(command)
    }
}

fn usable(path: &Path) -> bool {
    if !path.is_absolute() || path.file_name().is_none() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return false;
        }
        if path
            .components()
            .any(|part| matches!(part, Component::Normal(n) if n.to_string_lossy().contains(':')))
        {
            return false;
        }
    }
    !path
        .components()
        .any(|part| matches!(part, Component::ParentDir))
}
