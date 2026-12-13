//! No shells, listeners or history buffers are created until a user opens a
//! tab. The last handle to the view owns the child through LocalPty.
pub use super::pty::LocalPty;
use super::*;
use gpui_terminal::TerminalBuilder;
use portable_pty::CommandBuilder;

pub type Session = gpui_terminal::Terminal<LocalPty>;

// Only explicit built-ins are accepted here. A custom external application
// from a settings file must never become an implicit in-process shell.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Shell {
    #[cfg(target_os = "macos")]
    Zsh,
    #[cfg(target_os = "macos")]
    Bash,
    #[cfg(windows)]
    Pwsh,
    #[cfg(windows)]
    #[serde(rename = "windowsPowerShell")]
    Windows,
    #[cfg(windows)]
    Cmd,
    #[default]
    #[serde(other)]
    Auto,
}

impl Shell {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动",
            #[cfg(target_os = "macos")]
            Self::Zsh => "zsh",
            #[cfg(target_os = "macos")]
            Self::Bash => "bash",
            #[cfg(windows)]
            Self::Pwsh => "PowerShell 7",
            #[cfg(windows)]
            Self::Windows => "Windows PowerShell",
            #[cfg(windows)]
            Self::Cmd => "CMD",
        }
    }

    pub fn choices(_installed: &[Terminal]) -> Vec<Self> {
        #[cfg(target_os = "macos")]
        {
            vec![Self::Auto, Self::Zsh, Self::Bash]
        }
        #[cfg(windows)]
        {
            let mut choices = vec![Self::Auto];
            for (app, shell) in [
                (Terminal::Pwsh, Self::Pwsh),
                (Terminal::WindowsPowerShell, Self::Windows),
                (Terminal::Cmd, Self::Cmd),
            ] {
                if _installed.contains(&app) {
                    choices.push(shell);
                }
            }
            choices
        }
    }
}

#[cfg(target_os = "macos")]
fn shell(choice: Shell) -> (String, CommandBuilder) {
    #[cfg(not(any(test, feature = "ui-smoke")))]
    let system = std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_file())
        .unwrap_or_else(|| PathBuf::from("/bin/zsh"));
    // The graphical smoke run must not source the user's shell scripts or
    // append test commands to their history.
    #[cfg(any(test, feature = "ui-smoke"))]
    let system = PathBuf::from("/bin/zsh");
    let path = match choice {
        Shell::Auto => system,
        Shell::Bash => PathBuf::from("/bin/bash"),
        Shell::Zsh => PathBuf::from("/bin/zsh"),
    };
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut command = CommandBuilder::new(&path);
    command.env("SHELL", &path);
    if cfg!(any(test, feature = "ui-smoke")) && choice == Shell::Bash {
        command.args(["--noprofile", "--norc", "-i"]);
        command.env("HISTFILE", "/dev/null");
    } else {
        command.arg("-l");
    }
    (name, command)
}

#[cfg(windows)]
fn shell(choice: Shell, directory: &Path) -> Result<(String, CommandBuilder), String> {
    if !windows::has_pseudoconsole() {
        return Err("当前 Windows 版本不支持内置终端，请使用外部终端。".into());
    }
    let (tool, path) = locate(match choice {
        Shell::Auto => Terminal::Auto,
        Shell::Windows => Terminal::WindowsPowerShell,
        Shell::Pwsh => Terminal::Pwsh,
        Shell::Cmd => Terminal::Cmd,
    })?;
    let mut command = CommandBuilder::new(path);
    if tool == Terminal::Cmd {
        if windows::is_share(directory) {
            return Err("内置 CMD 无法在共享目录启动，请选择 PowerShell 或外部终端。".into());
        }
        command.arg("/D");
    } else {
        command.env("FILEPACE_TERMINAL_DIRECTORY", directory);
        command.arg("-NoLogo");
        #[cfg(any(test, feature = "ui-smoke"))]
        command.arg("-NoProfile");
        command.args(["-NoExit", "-Command"]);
        #[cfg(any(test, feature = "ui-smoke"))]
        command.arg(format!(
            "{}; if (Get-Module PSReadLine) {{ Set-PSReadLineOption -HistorySaveStyle SaveNothing }}",
            windows::SET_LOCATION
        ));
        #[cfg(not(any(test, feature = "ui-smoke")))]
        command.arg(windows::SET_LOCATION);
    }
    Ok((tool.label().into(), command))
}

// A non-interactive launcher can suppress colour for its own logs. Filepace
// creates a new interactive PTY, so don't propagate that pair of defaults.
// Keep explicit preferences inherited from an interactive parent.
fn terminal_environment(command: &mut CommandBuilder) {
    if command.get_env("TERM") == Some("dumb".as_ref())
        && command.get_env("NO_COLOR") == Some("1".as_ref())
    {
        command.env_remove("NO_COLOR");
    }
    #[cfg(target_os = "macos")]
    if command.get_env("CLICOLOR").is_none()
        && command
            .get_env("NO_COLOR")
            .is_none_or(|value| value.is_empty())
    {
        command.env("CLICOLOR", "1");
    }
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("TERM_PROGRAM", "Filepace");
}

#[cfg(target_os = "macos")]
fn zsh_startup(command: &mut CommandBuilder) -> std::io::Result<Option<tempfile::TempDir>> {
    use std::os::unix::fs::PermissionsExt;

    if command.get_env("SHELL") != Some("/bin/zsh".as_ref()) {
        return Ok(None);
    }
    #[cfg(any(test, feature = "ui-smoke"))]
    {
        command.env_remove("ZDOTDIR");
        command.env("HISTFILE", "/dev/null");
    }
    // A custom startup location owns its own shell integration.
    #[cfg(not(any(test, feature = "ui-smoke")))]
    if command.get_env("ZDOTDIR").is_some()
        || !command
            .get_env("HOME")
            .is_some_and(|home| Path::new(home).is_absolute())
    {
        return Ok(None);
    }
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()?;
    #[cfg(any(test, feature = "ui-smoke"))]
    {
        let home = dir.path().join("home");
        std::fs::create_dir(&home)?;
        command.env("HOME", home);
    }
    std::fs::write(dir.path().join(".zshenv"), include_str!("zshenv.zsh"))?;
    command.env("ZDOTDIR", dir.path());
    Ok(Some(dir))
}

pub fn start(
    directory: &Path,
    choice: Shell,
    still_open: impl FnOnce() -> bool,
) -> Result<(String, Session), String> {
    validate_directory(directory)?;
    #[cfg(windows)]
    let (name, mut command) = shell(choice, directory)?;
    #[cfg(target_os = "macos")]
    let (name, mut command) = shell(choice);
    // Directory checks and PATH searches can outlive the tab, especially
    // on shares. Do not start a login shell for an abandoned request.
    if !still_open() {
        return Err("已取消启动终端。".into());
    }
    command.cwd(directory);
    for (key, _) in std::env::vars_os() {
        let variable = key.to_string_lossy();
        if ["ITERM_", "WARP_", "VTE_", "KONSOLE_"]
            .iter()
            .any(|prefix| variable.starts_with(prefix))
            || matches!(
                variable.as_ref(),
                "TERM_PROGRAM_VERSION" | "TERM_SESSION_ID" | "WT_SESSION" | "WT_PROFILE_ID"
            )
        {
            command.env_remove(key);
        }
    }
    terminal_environment(&mut command);
    #[cfg(target_os = "macos")]
    let startup = zsh_startup(&mut command).map_err(|e| format!("无法准备 zsh 环境。{e}"))?;
    #[cfg(windows)]
    let startup = None;
    command.env("PWD", directory);
    TerminalBuilder::new()
        .connect(move |sink| LocalPty::spawn(command, sink, startup))
        .map(|terminal| (name.clone(), terminal))
        .map_err(|error| format!("无法在 {} 启动 {name}。{error}", directory.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::{
        fs, thread,
        time::{Duration, Instant},
    };

    #[test]
    fn colour_preferences_from_interactive_launchers_survive() {
        let mut cmd = CommandBuilder::new("/bin/zsh");
        cmd.env("TERM", "xterm-256color");
        cmd.env("NO_COLOR", "1");
        cmd.env_remove("CLICOLOR");
        terminal_environment(&mut cmd);
        assert_eq!(cmd.get_env("NO_COLOR"), Some("1".as_ref()));
        assert!(cmd.get_env("CLICOLOR").is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn login_zsh_colours_plain_ls_but_keeps_pipes_and_custom_prompts_clean() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("workspace");
        fs::create_dir_all(cwd.join("Folder")).unwrap();
        let (_, mut cmd) = shell(Shell::Zsh);
        cmd.env_clear();
        cmd.env("PATH", "/usr/bin:/bin");
        cmd.env("SHELL", "/bin/zsh");
        cmd.env("TERM", "dumb");
        cmd.env("NO_COLOR", "1");
        terminal_environment(&mut cmd);
        assert!(cmd.get_env("NO_COLOR").is_none());
        let _startup = zsh_startup(&mut cmd).unwrap().unwrap();
        let home = Path::new(cmd.get_env("HOME").unwrap());
        fs::write(home.join(".zshenv"), "export TEST_INIT=loaded\n").unwrap();
        // script gives the login shell a real terminal and lets the test
        // inspect raw bytes before the terminal emulator consumes the SGRs.
        let run = || {
            let result = std::process::Command::new("/usr/bin/script")
                .args([
                    "-q",
                    "/dev/null",
                    "/bin/zsh",
                    "-ilc",
                    r#"for hook in "${precmd_functions[@]}"; do "$hook"; done
                    print -P "$PS1"
                    print "INIT=$TEST_INIT"
                    ls
                    print PIPE
                    ls | cat"#,
                ])
                .env_clear()
                .envs(cmd.iter_full_env_as_str())
                .current_dir(&cwd)
                .output()
                .unwrap();
            assert!(result.status.success());
            String::from_utf8(result.stdout).unwrap().replace('\r', "")
        };
        let output = run();
        let (tty, pipe) = output.split_once("PIPE\n").unwrap();
        assert!(tty.contains("INIT=loaded"), "{tty:?}");
        assert!(tty.contains("\x1b[34mworkspace"), "{tty:?}");
        assert!(tty.contains("\x1b[34mFolder"), "{tty:?}");
        assert_eq!(pipe.trim(), "Folder");
        fs::write(home.join(".zshrc"), "PS1='my-prompt'\n").unwrap();
        let custom = run();
        assert!(custom.contains("my-prompt"));
        assert!(!custom.contains("\x1b[34mworkspace"));
    }

    #[test]
    fn rejects_a_missing_or_relative_directory_before_spawning() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(start(Path::new("."), Shell::Auto, || true).is_err());
        assert!(start(&tmp.path().join("missing"), Shell::Auto, || true).is_err());
        assert!(launch(Path::new("."), Terminal::Auto).is_err());
    }

    #[test]
    fn closed_tab_does_not_start_a_delayed_shell() {
        let tmp = tempfile::tempdir().unwrap();
        let ticket = std::sync::Arc::new(());
        let pending = std::sync::Arc::downgrade(&ticket);
        drop(ticket);
        let result = start(tmp.path(), Shell::Auto, || pending.upgrade().is_some());
        assert!(matches!(result, Err(error) if error.contains("已取消")));
    }

    #[cfg(unix)]
    fn wait_until(mut ready: impl FnMut() -> bool) {
        let start = Instant::now();
        while !ready() {
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "terminal timed out"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    #[test]
    fn sessions_keep_their_directory_and_release_the_shell() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("素材 [1] & $(false); '");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("sample"), b"original").unwrap();
        let (_, first) = start(&folder, Shell::Auto, || true).unwrap();
        let (_, second) = start(tmp.path(), Shell::Bash, || true).unwrap();
        assert_ne!(first.process_id(), second.process_id());
        first
            .resize(gpui_terminal::GridSize {
                columns: 105,
                rows: 14,
            })
            .unwrap();
        first
            .write(b"test -f sample && echo FIRST$((20+22)); stty size; exit 7\r")
            .unwrap();
        second
            .write(b"test ! -e sample && echo OTHER$((5+6))\r")
            .unwrap();
        let screen = |session: &Session| {
            session.with_grid(|g| {
                (0..g.size().rows)
                    .map(|row| g.row_text(row))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
        };
        wait_until(|| first.exit_report().is_some() && screen(&second).contains("OTHER11"));
        assert_eq!(first.exit_report().unwrap().code, Some(7));
        let output = screen(&first);
        assert!(
            output.contains("FIRST42") && output.contains("14 105"),
            "{output}"
        );
        assert_eq!(first.process_id(), None);
        let pid = second.process_id().unwrap() as libc::pid_t;
        drop(second);
        // Signal 0 only probes for the shell; never signal another process.
        wait_until(|| unsafe { libc::kill(pid, 0) == -1 });
        assert_eq!(fs::read(folder.join("sample")).unwrap(), b"original");
    }

    #[cfg(unix)]
    #[test]
    fn pending_input_does_not_stall_the_window_or_block_shutdown() {
        let tmp = tempfile::tempdir().unwrap();
        let (_, session) = start(tmp.path(), Shell::Auto, || true).unwrap();
        session
            .write(b"stty raw -echo; echo PENDING$((2+3)); sleep 5; exit\r")
            .unwrap();
        wait_until(|| {
            session.with_grid(|grid| {
                (0..grid.size().rows).any(|r| grid.row_text(r).contains("PENDING5"))
            })
        });
        let begin = Instant::now();
        session.write(&[b'x'; 32 * 1024]).unwrap();
        session
            .resize(gpui_terminal::GridSize {
                columns: 92,
                rows: 13,
            })
            .unwrap();
        assert!(begin.elapsed() < Duration::from_millis(400));
        session.terminate().unwrap();
        wait_until(|| session.exit_report().is_some());
        assert!(begin.elapsed() < Duration::from_secs(3));
        assert!(session.write(b"unused").is_err());
    }
}
