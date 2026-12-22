//! External application discovery and launch. Directory names always travel as
//! paths or environment values, never interpolated into shell programs.
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;
mod pty;
mod screen;
pub mod session;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Terminal {
    #[default]
    Auto,
    Pwsh,
    WindowsPowerShell,
    Cmd,
    #[serde(rename = "windowsTerminal")]
    Wt,
    GitBash,
    ITerm,
    Ghostty,
    WezTerm,
    Alacritty,
    Warp,
    Custom(PathBuf),
}

impl Terminal {
    pub fn read(value: &serde_json::Value) -> Result<Self, String> {
        serde_json::from_value(value.clone()).map_err(|_| "无法识别终端设置，请重新选择".into())
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Auto if cfg!(target_os = "macos") => "系统终端",
            Self::Auto => "自动选择 PowerShell",
            Self::ITerm => "iTerm2",
            Self::Ghostty => "Ghostty",
            Self::WezTerm => "WezTerm",
            Self::Alacritty => "Alacritty",
            Self::Warp => "Warp",
            Self::Pwsh => "PowerShell 7",
            Self::WindowsPowerShell => "Windows PowerShell",
            Self::Cmd => "CMD",
            Self::Wt => "Windows Terminal",
            Self::GitBash => "Git Bash",
            Self::Custom(_) => "自定义终端",
        }
    }
}

#[cfg(target_os = "macos")]
const BUILTINS: &[Terminal] = &[
    Terminal::Auto,
    Terminal::ITerm,
    Terminal::Ghostty,
    Terminal::WezTerm,
    Terminal::Alacritty,
    Terminal::Warp,
];
#[cfg(windows)]
const BUILTINS: &[Terminal] = &[
    Terminal::Auto,
    Terminal::Wt,
    Terminal::Pwsh,
    Terminal::WindowsPowerShell,
    Terminal::Cmd,
    Terminal::GitBash,
    Terminal::WezTerm,
    Terminal::Alacritty,
];

pub fn installed(custom: &[PathBuf]) -> Vec<Terminal> {
    BUILTINS
        .iter()
        .filter(|choice| locate((*choice).clone()).is_ok())
        .cloned()
        .chain(
            custom
                .iter()
                .filter(|p| valid_custom(p))
                .cloned()
                .map(Terminal::Custom),
        )
        .collect()
}

pub fn valid_custom(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::valid_app(path)
    }
    #[cfg(windows)]
    {
        is_executable(path)
    }
}

pub fn validate_directory(directory: &Path) -> Result<(), String> {
    if directory.is_absolute() && directory.is_dir() {
        Ok(())
    } else {
        Err(format!("终端起始目录不可用 · {}", directory.display()))
    }
}

fn locate(choice: Terminal) -> Result<(Terminal, PathBuf), String> {
    #[cfg(windows)]
    {
        resolve(choice, windows::find)
    }
    #[cfg(target_os = "macos")]
    {
        macos::find(&choice)
            .map(|path| (choice, path))
            .ok_or_else(|| "找不到所选的终端应用，请在设置中重新选择。".into())
    }
}

pub fn launch(directory: &Path, choice: Terminal) -> Result<(), String> {
    validate_directory(directory)?;
    let (tool, path) = locate(choice)?;
    platform::launch(directory, &tool, &path)
}

#[cfg(any(test, windows))]
pub(super) fn is_executable(path: &Path) -> bool {
    path.is_absolute()
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        && path.is_file()
}

#[cfg(any(test, windows))]
fn resolve(
    choice: Terminal,
    find: impl Fn(&Terminal) -> Option<PathBuf>,
) -> Result<(Terminal, PathBuf), String> {
    if choice == Terminal::Auto {
        if let Some(path) = find(&Terminal::Pwsh) {
            return Ok((Terminal::Pwsh, path));
        }
        return find(&Terminal::WindowsPowerShell)
            .map(|path| (Terminal::WindowsPowerShell, path))
            .ok_or_else(|| "找不到 PowerShell".into());
    }
    let path = match &choice {
        Terminal::Custom(path) => is_executable(path).then(|| path.clone()),
        builtin => find(builtin),
    };
    path.map(|path| (choice, path))
        .ok_or_else(|| "找不到所选的命令行程序，请在设置中重新选择。".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_seven_and_respects_explicit_choices() {
        let find = |tool: &Terminal| Some(PathBuf::from(format!("{tool:?}.exe")));
        assert_eq!(resolve(Terminal::Auto, find).unwrap().0, Terminal::Pwsh);
        let legacy_only = |tool: &Terminal| {
            (tool == &Terminal::WindowsPowerShell).then(|| "powershell.exe".into())
        };
        assert_eq!(
            resolve(Terminal::Auto, legacy_only).unwrap().0,
            Terminal::WindowsPowerShell
        );
        for choice in [
            Terminal::WindowsPowerShell,
            Terminal::Cmd,
            Terminal::GitBash,
            Terminal::Wt,
        ] {
            assert_eq!(resolve(choice.clone(), find).unwrap().0, choice);
        }
        assert!(resolve(Terminal::Pwsh, legacy_only).is_err());
    }

    #[test]
    fn imports_old_choices_and_validates_the_custom_executable() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("文件 & spaces");
        std::fs::create_dir(&dir).unwrap();
        let exe = dir.join("shell.EXE");
        std::fs::write(&exe, []).unwrap();
        let imported = serde_json::json!({"custom":exe});
        assert_eq!(
            Terminal::read(&imported).unwrap(),
            Terminal::Custom(exe.clone())
        );
        assert_eq!(
            Terminal::read(&serde_json::json!("windowsPowerShell")).unwrap(),
            Terminal::WindowsPowerShell
        );
        assert!(Terminal::read(&serde_json::json!("unknown")).is_err());
        let choice = Terminal::Custom(exe.clone());
        assert_eq!(resolve(choice.clone(), |_| None).unwrap().1, exe);
        std::fs::remove_file(&exe).unwrap();
        assert!(resolve(choice, |_| Some("other.exe".into())).is_err());
        assert!(!is_executable(Path::new("relative.exe")));
    }
}
