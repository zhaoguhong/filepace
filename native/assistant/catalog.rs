//! File discovery never starts commands, reads credentials or loads shell profiles.
use super::{Driver, Provider};
use std::{
    collections::{HashMap, HashSet},
    env,
    path::{Path, PathBuf},
};

const CODEX_ARGS: &[&str] = &[
    "app-server",
    "--disable",
    "shell_tool",
    "--disable",
    "unified_exec",
    "--disable",
    "hooks",
    "--disable",
    "multi_agent",
    "--disable",
    "browser_use",
    "--disable",
    "computer_use",
    "--disable",
    "view_image",
    "--disable",
    "image_generation",
    "--disable",
    "code_mode",
    "--disable",
    "memories",
    "-c",
    "project_doc_max_bytes=0",
    "--disable",
    "apps",
    "--disable",
    "plugins",
    "-c",
    "mcp_servers={}",
    "-c",
    "web_search=\"disabled\"",
];
const CLAUDE_ARGS: &[&str] = &[
    "--print",
    "--output-format",
    "stream-json",
    "--verbose",
    "--include-partial-messages",
    "--no-session-persistence",
    "--safe-mode",
    "--permission-mode",
    "dontAsk",
    "--strict-mcp-config",
    "--mcp-config",
    r#"{"mcpServers":{}}"#,
    "--settings",
    r#"{"disableAllHooks":true}"#,
    "--disable-slash-commands",
    "--tools",
    "",
];

#[derive(Clone, Copy, Debug)]
pub struct Product {
    pub id: &'static str,
    pub label: &'static str,
    pub command: &'static str,
    pub login: &'static str,
    pub help: &'static str,
    driver: Driver,
    args: &'static [&'static str],
    aliases: &'static [&'static str],
}

// Keep aliases separate from alternative transports. An alias takes the
// same flags, while a transport has a different protocol and trust boundary.
pub const CATALOG: &[Product] = &[
    Product {
        id: "codex",
        label: "Codex",
        command: "codex",
        login: "codex login",
        help: "https://developers.openai.com/codex/cli/",
        driver: Driver::Codex,
        args: CODEX_ARGS,
        aliases: &[],
    },
    Product {
        id: "claude",
        label: "Claude Code",
        command: "claude",
        login: "claude auth login",
        help: "https://code.claude.com/docs/en/quickstart",
        driver: Driver::Claude,
        args: CLAUDE_ARGS,
        aliases: &[],
    },
    Product {
        id: "opencode",
        label: "OpenCode",
        command: "opencode",
        login: "opencode auth login",
        help: "https://opencode.ai/docs/",
        driver: Driver::Acp,
        args: &["acp"],
        aliases: &[],
    },
    Product {
        id: "gemini",
        label: "Gemini CLI",
        command: "gemini",
        login: "gemini",
        help: "https://geminicli.com/docs/get-started/installation/",
        driver: Driver::Acp,
        args: &["--acp"],
        aliases: &[],
    },
    Product {
        id: "qwen",
        label: "Qwen Code",
        command: "qwen",
        login: "qwen",
        help: "https://qwenlm.github.io/qwen-code-docs/en/users/quickstart/",
        driver: Driver::Acp,
        args: &["--acp"],
        aliases: &[],
    },
    Product {
        id: "kimi",
        label: "Kimi CLI",
        command: "kimi",
        login: "kimi",
        help: "https://www.kimi.com/code/docs/en/kimi-code-cli/guides/getting-started.html",
        driver: Driver::Acp,
        args: &["acp"],
        aliases: &[],
    },
    Product {
        id: "deepseek",
        label: "DeepSeek Harness",
        command: "dsh",
        login: "dsh",
        help: "https://github.com/deepseek-ai/deepseek-harness",
        driver: Driver::Acp,
        args: &["--profile", "acp"],
        aliases: &[],
    },
    Product {
        id: "codebuddy",
        label: "CodeBuddy Code",
        command: "codebuddy",
        login: "codebuddy",
        help: "https://www.codebuddy.ai/docs/cli/quickstart",
        driver: Driver::Acp,
        args: &["--acp"],
        aliases: &[],
    },
    Product {
        id: "qoder",
        label: "Qoder",
        command: "qoder",
        login: "qoder login",
        help: "https://docs.qoder.com/cli/acp",
        driver: Driver::Acp,
        args: &["--acp"],
        aliases: &["qodercli"],
    },
    Product {
        id: "qoder-cn",
        label: "Qoder CN",
        command: "qodercn",
        login: "qodercn login",
        help: "https://docs.qoder.cn/en/cli/acp",
        driver: Driver::Acp,
        args: &["--acp"],
        aliases: &["qoderclicn"],
    },
    Product {
        id: "cursor",
        label: "Cursor Agent",
        command: "cursor-agent",
        login: "agent login",
        help: "https://cursor.com/download",
        driver: Driver::Acp,
        args: &["acp"],
        aliases: &["agent"],
    },
    Product {
        id: "copilot",
        label: "GitHub Copilot CLI",
        command: "copilot",
        login: "copilot login",
        help: "https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli",
        driver: Driver::Acp,
        args: &["--acp", "--stdio"],
        aliases: &[],
    },
];

impl Product {
    pub fn adapter(&self) -> Option<&'static str> {
        match self.id {
            "codex" => Some("codex-acp"),
            "claude" => Some("claude-agent-acp"),
            _ => None,
        }
    }
}

impl Provider {
    pub fn external_tools(&self) -> bool {
        self.driver == Driver::Acp
    }

    pub fn supports_model(&self) -> bool {
        self.id != "fixture"
    }

    pub fn efforts(&self) -> &'static [&'static str] {
        match self.driver {
            Driver::Codex => &["low", "medium", "high", "xhigh"],
            // Only sent to ACP agents if explicitly advertised by the session.
            Driver::Claude | Driver::Acp => &["low", "medium", "high", "xhigh", "max"],
        }
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        validate_model(&self.model)?;
        if !self.effort.is_empty() && !self.efforts().contains(&self.effort.as_str()) {
            return Err("不支持该推理强度，请恢复默认设置".into());
        }
        Ok(())
    }
}

// Claude takes the model as a CLI argument. Enforce the same bounded,
// flag-free model identifiers everywhere, including Windows npm shims.
pub fn validate_model(model: &str) -> Result<(), String> {
    if [
        "sk-",
        "ghp_",
        "github_pat_",
        "gho_",
        "AIza",
        "AKIA",
        "xoxb-",
    ]
    .iter()
    .any(|prefix| model.starts_with(prefix))
    {
        return Err("这里只能填写模型 ID，请勿粘贴密钥或访问令牌".into());
    }
    if model.len() > 192
        || model.starts_with('-')
        || !model
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_/:@+[]".contains(&c))
    {
        return Err("请输入有效的模型 ID，请勿填写命令、参数或空格".into());
    }
    Ok(())
}

fn add_node_versions(dirs: &mut Vec<PathBuf>, base: &Path, bin: &str) {
    if !local_path(base) {
        return;
    }
    if let Ok(entries) = base.read_dir() {
        let mut versions: Vec<_> = entries.flatten().take(128).map(|e| e.path()).collect();
        versions.sort_by_cached_key(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .and_then(|s| semver::Version::parse(s.trim_start_matches('v')).ok())
        });
        dirs.extend(
            versions
                .into_iter()
                .rev()
                .filter(|v| v.is_dir())
                .take(16)
                .map(|v| v.join(bin)),
        );
    }
}

pub(super) fn locations() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path) = env::var_os("PATH") {
        dirs.extend(env::split_paths(&path).filter(|p| p.is_absolute()));
    }
    if let Some(home) = dirs::home_dir() {
        for dir in [
            ".local/bin",
            ".opencode/bin",
            ".bun/bin",
            ".npm-global/bin",
            ".volta/bin",
            ".qoder/bin",
            ".qoder-cn/bin",
            ".codebuddy/bin",
            ".kimi/bin",
            ".cursor/bin",
            ".dsh/bin",
            ".local/share/pnpm",
        ] {
            dirs.push(home.join(dir));
        }
        add_node_versions(&mut dirs, &home.join(".nvm/versions/node"), "bin");
        add_node_versions(
            &mut dirs,
            &home.join(".local/share/fnm/node-versions"),
            "installation/bin",
        );
        #[cfg(target_os = "macos")]
        add_node_versions(
            &mut dirs,
            &home.join("Library/Application Support/fnm/node-versions"),
            "installation/bin",
        );
    }
    #[cfg(target_os = "macos")]
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    #[cfg(windows)]
    {
        if let Some(dir) = dirs::config_dir() {
            dirs.push(dir.join("npm"));
            add_node_versions(&mut dirs, &dir.join("nvm"), "");
        }
        if let Some(dir) = dirs::data_local_dir() {
            for suffix in [
                "Programs/OpenAI/Codex/bin",
                "Microsoft/WinGet/Links",
                "pnpm",
                "Programs/cursor/resources/app/bin",
            ] {
                dirs.push(dir.join(suffix));
            }
            add_node_versions(&mut dirs, &dir.join("fnm/node-versions"), "installation");
        }
        if let Some(dir) = env::var_os("ProgramFiles") {
            dirs.push(PathBuf::from(dir).join("nodejs"));
        }
    }
    let mut seen = HashSet::new();
    dirs.retain(|dir| local_path(dir) && seen.insert(dir.clone()));
    dirs
}

fn local_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        // Reject UNC, verbatim, drive-relative and device paths before
        // requesting attributes. Do not probe shares during discovery.
        if !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
        {
            return false;
        }
    }
    path.is_absolute()
}

fn executable(path: &Path) -> bool {
    if !local_path(path) {
        return false;
    }
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    #[cfg(windows)]
    if !path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("cmd"))
    {
        return false;
    }
    meta.is_file()
}

pub fn validate_path(path: &str) -> Result<PathBuf, String> {
    let path = path.trim();
    let path = if let Some(relative) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\"))
    {
        dirs::home_dir().ok_or("无法定位个人目录")?.join(relative)
    } else {
        PathBuf::from(path)
    };
    if !local_path(&path) {
        return Err("请指定本机可执行文件的完整路径，不要附加参数".into());
    }
    if !executable(&path) {
        return Err(if cfg!(windows) {
            "请选择本机 .exe 或 .cmd 文件"
        } else {
            "请检查文件是否存在并具备执行权限"
        }
        .into());
    }
    Ok(path)
}

fn find(dirs: &[PathBuf], command: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    let suffixes = [".exe", ".cmd"];
    #[cfg(not(windows))]
    let suffixes = [""];
    dirs.iter()
        .flat_map(|d| suffixes.map(|s| d.join(format!("{command}{s}"))))
        .find(|p| {
            if !executable(p) {
                return false;
            }
            // A generic "agent" may belong to an unrelated application.
            // Users can explicitly select an unbranded executable by path.
            command != "agent"
                || p.canonicalize().is_ok_and(|real| {
                    real.components().any(|c| {
                        c.as_os_str()
                            .to_string_lossy()
                            .to_ascii_lowercase()
                            .contains("cursor")
                    })
                })
        })
}

fn scan(
    dirs: &[PathBuf],
    paths: &HashMap<String, String>,
    bundled_codex: &[PathBuf],
) -> Vec<Provider> {
    let mut providers = Vec::new();
    for product in CATALOG {
        let mut add = |method: &'static str,
                       driver: Driver,
                       args: &'static [&'static str],
                       command: &str,
                       aliases: &[&str]| {
            let binary = match paths.get(method).filter(|p| !p.trim().is_empty()) {
                // Never switch away from a configured path without consent.
                Some(path) => validate_path(path).ok(),
                None => find(dirs, command)
                    .or_else(|| aliases.iter().find_map(|alias| find(dirs, alias)))
                    .or_else(|| {
                        (method == "codex")
                            .then(|| find(bundled_codex, command))
                            .flatten()
                    }),
            };
            if let Some(executable) = binary {
                providers.push(Provider {
                    id: product.id,
                    method,
                    label: product.label,
                    executable,
                    driver,
                    args,
                    model: String::new(),
                    effort: String::new(),
                });
            }
        };
        add(
            product.id,
            product.driver,
            product.args,
            product.command,
            product.aliases,
        );
        if let Some(adapter) = product.adapter() {
            add(adapter, Driver::Acp, &[], adapter, &[]);
        }
    }
    providers
}

pub fn discover_with(paths: &HashMap<String, String>) -> Vec<Provider> {
    #[cfg(target_os = "macos")]
    let bundled_codex: Vec<_> = dirs::home_dir()
        .map(|home| home.join("Applications"))
        .into_iter()
        .chain([PathBuf::from("/Applications")])
        .flat_map(|apps| {
            [
                apps.join("Codex.app/Contents/Resources"),
                apps.join("ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS"),
            ]
        })
        .collect();
    #[cfg(not(target_os = "macos"))]
    let bundled_codex = Vec::new();
    scan(&locations(), paths, &bundled_codex)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn binary(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_owned()
        });
        fs::write(&path, b"fixture, must never execute").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        path
    }

    #[test]
    fn discovers_twelve_products_once_and_keeps_alternate_methods_separate() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        for product in CATALOG {
            binary(dir, product.command);
            for alias in product.aliases {
                binary(dir, alias);
            }
        }
        binary(dir, "codex-acp");
        binary(dir, "claude-agent-acp");
        let found = scan(&[dir.to_owned(), dir.to_owned()], &HashMap::new(), &[]);
        assert_eq!(found.len(), 14);
        assert_eq!(found.iter().map(|p| p.id).collect::<HashSet<_>>().len(), 12);
        let methods: Vec<_> = found.iter().map(|p| p.method).collect();
        assert_eq!(
            methods[..4],
            ["codex", "codex-acp", "claude", "claude-agent-acp"]
        );
        for p in &found {
            let args: &[&str] = match p.method {
                "codex" => CODEX_ARGS,
                "claude" => CLAUDE_ARGS,
                "codex-acp" | "claude-agent-acp" => &[],
                "deepseek" => &["--profile", "acp"],
                "kimi" | "opencode" | "cursor" => &["acp"],
                "copilot" => &["--acp", "--stdio"],
                _ => &["--acp"],
            };
            assert_eq!(p.args, args);
            assert_eq!(p.external_tools(), !matches!(p.method, "codex" | "claude"));
        }
    }

    #[test]
    fn honors_explicit_path_and_never_falls_back_from_a_missing_override() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        binary(dir, "qwen");
        let custom = binary(dir, "custom qwen");
        let paths = HashMap::from([("qwen".into(), custom.to_string_lossy().into_owned())]);
        let dirs = &[dir.to_owned()];
        assert_eq!(scan(dirs, &paths, &[])[0].executable, custom);
        fs::rename(&custom, dir.join("moved")).unwrap();
        assert!(scan(dirs, &paths, &[]).is_empty());
        assert!(validate_path("qwen --acp").is_err());
        assert!(validate_path(dir.to_str().unwrap()).is_err());
    }

    #[test]
    fn recognizes_alternate_binary_names_and_ignores_unrelated_agent() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        binary(dir, "qodercli");
        binary(dir, "qoderclicn");
        binary(dir, "agent");
        let bundle = dir.join("bundle");
        fs::create_dir(&bundle).unwrap();
        binary(&bundle, "codex");
        binary(&bundle, "claude");
        let found = scan(&[dir.to_owned()], &HashMap::new(), &[bundle]);
        assert_eq!(
            found.iter().map(|p| p.id).collect::<Vec<_>>(),
            ["codex", "qoder", "qoder-cn"]
        );
    }

    #[cfg(windows)]
    #[test]
    fn excludes_windows_share_device_and_relative_paths() {
        for path in [
            r"\\server\share\qwen.exe",
            r"\\?\C:\bin\qwen.exe",
            r"\\.\qwen.exe",
            r"C:qwen.cmd",
            r"\qwen.exe",
        ] {
            assert!(!local_path(Path::new(path)));
        }
        assert!(local_path(Path::new(r"C:\Program Files\Qwen\qwen.exe")));
    }

    #[test]
    fn validates_model_and_effort_before_launch() {
        for model in [
            "",
            "gpt-5.4",
            "anthropic/claude-sonnet-4-6",
            "sonnet[1m]",
            "local:qwen-3",
        ] {
            validate_model(model).unwrap();
        }
        for invalid in [
            "sk-example",
            "github_pat_test",
            "--model",
            "one two",
            "a&b",
            "foo\nbar",
            "x%HOME%",
            "x|y",
            "$(cmd)",
        ] {
            assert!(validate_model(invalid).is_err());
        }
        let tmp = tempfile::tempdir().unwrap();
        binary(tmp.path(), "codex");
        let mut p = scan(&[tmp.path().to_owned()], &HashMap::new(), &[]).remove(0);
        p.effort = "--unsafe".into();
        assert!(p.validate().is_err());
    }

    /// Explicit local smoke test for trusted macOS Homebrew installations.
    /// Does not send a question or print raw tool responses or account data.
    #[cfg(all(target_os = "macos", not(feature = "ui-smoke")))]
    #[test]
    #[ignore = "starts installed Codex and Claude CLIs for a no-message check"]
    fn homebrew_native_handshakes_without_prompts() {
        use crate::assistant::{Event, probe};
        use std::time::Duration;
        let dir = PathBuf::from("/opt/homebrew/bin");
        let providers = scan(std::slice::from_ref(&dir), &HashMap::new(), &[]);
        let mut failures = 0;
        for command in ["codex", "claude"] {
            let Some(provider) = providers
                .iter()
                .find(|p| p.method == command && p.executable == dir.join(command))
            else {
                println!("{command}: skipped (not installed)");
                continue;
            };
            assert!(!provider.external_tools());
            let check = probe(provider.clone());
            let mut count = 0;
            let mut summary = String::new();
            loop {
                match check
                    .events
                    .recv_timeout(Duration::from_secs(25))
                    .expect("no status")
                {
                    Event::Models(models) => count = models.len(),
                    Event::Delta(status) => summary = status,
                    Event::Finished(Ok(())) => {
                        println!("{command}: {summary}, {count} models");
                        break;
                    }
                    Event::Finished(Err(error)) => {
                        println!("{command}: {error}");
                        failures += 1;
                        break;
                    }
                }
            }
        }
        assert_eq!(failures, 0);
    }
}
