use super::*;
use std::process::Command;
use std::{
    env,
    os::windows::{ffi::OsStrExt, process::CommandExt},
};
use windows_sys::Win32::System::Threading::CREATE_NEW_CONSOLE;

// portable-pty loads these exports lazily and panics if they are absent.
// Keep the file manager and external launchers usable on older systems.
pub(super) fn has_pseudoconsole() -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    // SAFETY: kernel32 is already loaded. These names are static and NUL terminated.
    unsafe {
        let module = GetModuleHandleW(::windows::core::w!("kernel32.dll").as_ptr());
        !module.is_null()
            && [
                c"CreatePseudoConsole",
                c"ResizePseudoConsole",
                c"ClosePseudoConsole",
            ]
            .iter()
            .all(|name| GetProcAddress(module, name.as_ptr().cast()).is_some())
    }
}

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
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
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
            filepace_engine::system_process::system_directory()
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
                            && (version_seven(path) || version_seven(&path.with_extension("dll")))
                    })
            }),
        Terminal::WezTerm | Terminal::Alacritty => {
            let (folder, exe) = if *tool == Terminal::WezTerm {
                ("WezTerm", "wezterm-gui.exe")
            } else {
                ("Alacritty", "alacritty.exe")
            };
            program_dirs
                .chain(env_dir("LOCALAPPDATA").map(|dir| dir.join("Programs")))
                .map(|dir| dir.join(folder).join(exe))
                .chain(path_dirs().map(|dir| dir.join(exe)))
                .find(|path| path.is_file())
        }
        Terminal::Wt => aliases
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

pub(super) fn launch(directory: &Path, tool: &Terminal, path: &Path) -> Result<(), String> {
    command_for(directory, tool, path)
        .spawn()
        .map(drop)
        .map_err(|e| format!("无法启动 {}：{e}", path.display()))
}

pub(super) const SET_LOCATION: &str =
    "Set-Location -LiteralPath $env:FILEPACE_TERMINAL_DIRECTORY -ErrorAction Stop";

pub(super) fn is_share(directory: &Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(directory.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)))
}

fn command_for(directory: &Path, tool: &Terminal, path: &Path) -> Command {
    let mut command = Command::new(path);
    command.current_dir(directory);
    match tool {
        Terminal::Pwsh | Terminal::WindowsPowerShell => {
            // Windows PowerShell can interpret brackets in its inherited cwd as wildcards.
            command
                .env("FILEPACE_TERMINAL_DIRECTORY", directory)
                .args(["-NoLogo", "-NoProfile", "-NoExit", "-Command", SET_LOCATION])
                .creation_flags(CREATE_NEW_CONSOLE);
        }
        Terminal::WezTerm => {
            command.args(["start", "--cwd"]).arg(directory);
        }
        Terminal::Alacritty => {
            command.arg("--working-directory").arg(directory);
        }
        Terminal::Wt => {
            command.args(["-d", "."]);
        }
        Terminal::GitBash => {
            command.arg(format!("--cd={}", directory.display()));
        }
        Terminal::Cmd => {
            command.arg("/D").creation_flags(CREATE_NEW_CONSOLE);
            // cmd cannot inherit a UNC working directory. pushd maps the share
            // for this session only. Keep the path out of the command text.
            if is_share(directory) {
                command
                    .env("FILEPACE_TERMINAL_DIRECTORY", directory)
                    .args(["/E:ON", "/V:OFF", "/K"])
                    .raw_arg(r#"pushd "%FILEPACE_TERMINAL_DIRECTORY%""#);
            }
        }
        Terminal::Custom(_) => {
            command.creation_flags(CREATE_NEW_CONSOLE);
        }
        _ => unreachable!("only resolved Windows terminals reach command_for"),
    }
    command
}

#[test]
fn discovered_powershells_start_in_the_requested_directory() {
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().join("文件夹 & [1]");
    std::fs::create_dir(&directory).unwrap();
    let directory = std::path::absolute(directory).unwrap();
    // TEMP can contain an 8.3 user name that PowerShell expands in $PWD.
    // Keep the original spelling for launch and compare resolved paths.
    let expected = directory.canonicalize().unwrap();
    for (tool, major) in [(Terminal::WindowsPowerShell, "5"), (Terminal::Pwsh, "7")] {
        let Some(path) = find(&tool) else {
            assert_eq!(tool, Terminal::Pwsh);
            continue;
        };
        let result = command_for(&directory, &tool, &path)
            .creation_flags(CREATE_NO_WINDOW)
            .arg("; [Console]::OutputEncoding = [Text.Encoding]::UTF8; [Console]::WriteLine($PWD.Path); [Console]::WriteLine($PSVersionTable.PSVersion.Major); exit")
            .output().unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success()
                && stdout.lines().any(|line| line == major)
                && stdout.lines().any(|line| {
                    let reported = Path::new(line.trim_start_matches('\u{feff}'));
                    reported.is_absolute()
                        && reported
                            .canonicalize()
                            .is_ok_and(|actual| actual == expected)
                }),
            "{} in {}: {}\n{}",
            path.display(),
            directory.display(),
            stdout,
            String::from_utf8_lossy(&result.stderr)
        );
    }
}
