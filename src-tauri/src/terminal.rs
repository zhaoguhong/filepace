use std::path::{Path, PathBuf};
#[cfg(any(windows, target_os = "macos"))]
use std::process::Command;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Terminal {
    #[default]
    Auto,
    Pwsh,
    WindowsPowerShell,
    Cmd,
    WindowsTerminal,
    GitBash,
    Custom(PathBuf),
}

fn directory_for(path: &str, in_parent: bool) -> Result<PathBuf, String> {
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let directory = if in_parent {
        absolute.parent().ok_or("找不到上一级文件夹")?
    } else {
        &absolute
    };
    let directory = crate::canonical(&crate::strpath(directory))?;
    if !directory.is_dir() {
        return Err("命令行的起始位置必须是文件夹".into());
    }
    Ok(directory)
}

#[tauri::command]
pub async fn open_terminal(
    path: String,
    in_parent: bool,
    terminal: Option<Terminal>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let directory = directory_for(&path, in_parent)?;
        launch(&directory, terminal.unwrap_or_default())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(windows)]
use windows::launch;

#[cfg(target_os = "macos")]
fn launch(directory: &Path, _choice: Terminal) -> Result<(), String> {
    let status = Command::new("/usr/bin/open")
        .args(["-b", "com.apple.Terminal"])
        .arg(directory)
        .status()
        .map_err(|e| format!("无法打开终端：{e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("无法打开终端：{status}"))
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn launch(_directory: &Path, _choice: Terminal) -> Result<(), String> {
    Err("当前系统暂不支持打开命令行".into())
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

#[cfg(windows)]
#[tauri::command]
pub async fn installed_terminals() -> Result<Vec<Terminal>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        [
            Terminal::Pwsh,
            Terminal::WindowsPowerShell,
            Terminal::Cmd,
            Terminal::WindowsTerminal,
            Terminal::GitBash,
        ]
        .into_iter()
        .filter(|tool| windows::find(tool).is_some())
        .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        env,
        os::windows::{ffi::OsStrExt, process::CommandExt},
    };
    use windows_sys::Win32::System::Threading::CREATE_NEW_CONSOLE;

    fn env_dir(key: &str) -> Option<PathBuf> {
        env::var_os(key)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
    }

    fn path_dirs() -> impl Iterator<Item = PathBuf> {
        let paths = env::var_os("PATH").unwrap_or_default();
        env::split_paths(&paths)
            .filter(|dir| dir.is_absolute())
            .collect::<Vec<_>>()
            .into_iter()
    }

    // A portable PowerShell 6 installation also has pwsh.exe.
    fn version_seven(path: &Path) -> bool {
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
        };
        let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            let size = GetFileVersionInfoSizeW(name.as_ptr(), std::ptr::null_mut());
            if size == 0 {
                return false;
            }
            let mut data = vec![0u8; size as usize];
            if GetFileVersionInfoW(name.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
                return false;
            }
            let mut info = std::ptr::null_mut();
            let mut len = 0;
            if VerQueryValueW(
                data.as_ptr().cast(),
                [b'\\' as u16, 0].as_ptr(),
                &mut info,
                &mut len,
            ) == 0
                || len < size_of::<VS_FIXEDFILEINFO>() as u32
                || info.is_null()
            {
                return false;
            }
            info.cast::<VS_FIXEDFILEINFO>()
                .read_unaligned()
                .dwProductVersionMS
                >> 16
                == 7
        }
    }

    pub(super) fn find(tool: &Terminal) -> Option<PathBuf> {
        let program_dirs = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
            .into_iter()
            .filter_map(env_dir);
        let aliases = env_dir("LOCALAPPDATA").map(|dir| dir.join("Microsoft/WindowsApps"));
        match tool {
            Terminal::WindowsPowerShell | Terminal::Cmd => {
                let name = if *tool == Terminal::Cmd {
                    "cmd.exe"
                } else {
                    "WindowsPowerShell/v1.0/powershell.exe"
                };
                crate::system_process::system_directory()
                    .map(|dir| dir.join(name))
                    .filter(|path| path.is_file())
            }
            Terminal::Pwsh => program_dirs
                .map(|dir| dir.join("PowerShell/7/pwsh.exe"))
                .chain(aliases.iter().flat_map(|dir| {
                    [
                        dir.join("Microsoft.PowerShell_8wekyb3d8bbwe/pwsh.exe"),
                        dir.join("pwsh.exe"),
                    ]
                }))
                .find(|path| path.is_file())
                .or_else(|| {
                    path_dirs()
                        .chain(dirs::home_dir().map(|dir| dir.join(".dotnet/tools")))
                        .map(|dir| dir.join("pwsh.exe"))
                        .find(|path| {
                            path.is_file()
                                && (version_seven(path)
                                    || version_seven(&path.with_extension("dll")))
                        })
                }),
            Terminal::WindowsTerminal => aliases
                .into_iter()
                .chain(path_dirs())
                .map(|dir| dir.join("wt.exe"))
                .find(|path| path.is_file()),
            Terminal::GitBash => program_dirs
                .chain(env_dir("LOCALAPPDATA").map(|dir| dir.join("Programs")))
                .map(|dir| dir.join("Git/git-bash.exe"))
                .chain(path_dirs().flat_map(|dir| {
                    let launcher = dir.join("git-bash.exe");
                    let from_git = dir
                        .parent()
                        .filter(|_| dir.join("git.exe").is_file())
                        .map(|parent| parent.join("git-bash.exe"));
                    std::iter::once(launcher).chain(from_git)
                }))
                .find(|path| path.is_file()),
            _ => None,
        }
    }

    pub(super) fn launch(directory: &Path, choice: Terminal) -> Result<(), String> {
        let (tool, path) = resolve(choice, find)?;
        command_for(directory, &tool, &path)
            .spawn()
            .map(drop)
            .map_err(|e| format!("无法启动 {}：{e}", path.display()))
    }

    fn command_for(directory: &Path, tool: &Terminal, path: &Path) -> Command {
        let mut command = Command::new(path);
        command.current_dir(directory);
        match tool {
            Terminal::Pwsh | Terminal::WindowsPowerShell => {
                // Windows PowerShell can interpret brackets in its inherited cwd as wildcards.
                command
                    .env("FILEPACE_TERMINAL_DIRECTORY", directory)
                    .args(["-NoLogo", "-NoProfile", "-NoExit", "-Command",
                        "Set-Location -LiteralPath $env:FILEPACE_TERMINAL_DIRECTORY -ErrorAction Stop"])
                    .creation_flags(CREATE_NEW_CONSOLE);
            }
            Terminal::WindowsTerminal => {
                command.args(["-d", "."]);
            }
            Terminal::GitBash => {
                command.arg(format!("--cd={}", directory.display()));
            }
            Terminal::Cmd => {
                command.arg("/D").creation_flags(CREATE_NEW_CONSOLE);
                // cmd cannot inherit a UNC working directory. pushd maps the share
                // for this session only. Keep the path out of the command text.
                use std::path::{Component, Prefix};
                if matches!(directory.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)))
                {
                    command
                        .env("FILEPACE_TERMINAL_DIRECTORY", directory)
                        .args(["/E:ON", "/V:OFF", "/K"])
                        .raw_arg(r#"pushd "%FILEPACE_TERMINAL_DIRECTORY%""#);
                }
            }
            Terminal::Custom(_) => {
                command.creation_flags(CREATE_NEW_CONSOLE);
            }
            Terminal::Auto => unreachable!(),
        }
        command
    }

    #[test]
    fn discovered_powershells_start_in_the_requested_directory() {
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("文件夹 & [1]");
        std::fs::create_dir(&directory).unwrap();
        let directory = dunce::canonicalize(directory).unwrap();
        std::fs::write(directory.join("terminal-location-check.txt"), b"here").unwrap();
        for (tool, major) in [(Terminal::WindowsPowerShell, "5"), (Terminal::Pwsh, "7")] {
            let Some(path) = find(&tool) else {
                assert_eq!(tool, Terminal::Pwsh);
                continue;
            };
            let result = command_for(&directory, &tool, &path)
                .creation_flags(CREATE_NO_WINDOW)
                .arg("; [Console]::OutputEncoding = [Text.Encoding]::UTF8; [Console]::WriteLine($PWD.Path); [Console]::WriteLine($PSVersionTable.PSVersion.Major); if ((Get-Content -LiteralPath './terminal-location-check.txt' -Raw) -eq 'here') { [Console]::WriteLine('FILEPACE_LOCATION_OK') }; exit")
                .output().unwrap();
            let stdout = String::from_utf8_lossy(&result.stdout);
            assert!(
                result.status.success()
                    && stdout.lines().any(|line| line == major)
                    && stdout.lines().any(|line| line == "FILEPACE_LOCATION_OK"),
                "{} in {}: {}\n{}",
                path.display(),
                directory.display(),
                stdout,
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }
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
            Terminal::WindowsTerminal,
        ] {
            assert_eq!(resolve(choice.clone(), find).unwrap().0, choice);
        }
        assert!(resolve(Terminal::Pwsh, legacy_only).is_err());
    }

    #[test]
    fn resolves_custom_programs_and_working_directories() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("文件 & spaces");
        std::fs::create_dir(&dir).unwrap();
        let exe = dir.join("shell.EXE");
        std::fs::write(&exe, []).unwrap();
        let expected = dunce::canonicalize(&dir).unwrap();
        assert_eq!(
            directory_for(dir.to_str().unwrap(), false).unwrap(),
            expected
        );
        assert_eq!(
            directory_for(exe.to_str().unwrap(), true).unwrap(),
            expected
        );
        assert!(directory_for(exe.to_str().unwrap(), false).is_err());
        let choice = Terminal::Custom(exe.clone());
        assert_eq!(resolve(choice.clone(), |_| None).unwrap().1, exe);
        std::fs::remove_file(&exe).unwrap();
        assert!(resolve(choice, |_| Some("other.exe".into())).is_err());
        assert!(!is_executable(Path::new("relative.exe")));
    }
}
