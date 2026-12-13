//! Hand folders to Launch Services. Only the explicitly chosen application
//! receives the path. Never feed filenames to a running shell as text.
use super::*;
use percent_encoding::{NON_ALPHANUMERIC, percent_encode};
use std::{os::unix::fs::PermissionsExt, process::Command};

pub(super) fn valid_app(app: &Path) -> bool {
    if !app.is_absolute()
        || !app
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("app"))
    {
        return false;
    }
    let contents = app.join("Contents");
    let Ok(info) = plist::Value::from_file(contents.join("Info.plist")) else {
        return false;
    };
    let Some(exe) = info
        .as_dictionary()
        .and_then(|info| info.get("CFBundleExecutable"))
        .and_then(|exe| exe.as_string())
    else {
        return false;
    };
    Path::new(exe).file_name().is_some_and(|name| name == exe)
        && contents
            .join("MacOS")
            .join(exe)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub(super) fn find(tool: &Terminal) -> Option<PathBuf> {
    let names: &[&str] = match tool {
        Terminal::Auto => &["/System/Applications/Utilities/Terminal.app"],
        Terminal::ITerm => &["iTerm.app", "iTerm2.app"],
        Terminal::Ghostty => &["Ghostty.app"],
        Terminal::WezTerm => &["WezTerm.app"],
        Terminal::Alacritty => &["Alacritty.app"],
        Terminal::Warp => &["Warp.app"],
        Terminal::Custom(path) => return valid_app(path).then(|| path.clone()),
        _ => return None,
    };
    std::iter::once(PathBuf::from("/Applications"))
        .chain(dirs::home_dir().map(|home| home.join("Applications")))
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|path| valid_app(path))
}

fn command_for(directory: &Path, tool: &Terminal, app: &Path) -> Command {
    let mut open = Command::new("/usr/bin/open");
    open.arg("-a").arg(app);
    match tool {
        Terminal::Warp => {
            let path = percent_encode(directory.as_os_str().as_encoded_bytes(), NON_ALPHANUMERIC);
            open.arg(format!("warp://action/new_tab?path={path}"));
        }
        Terminal::WezTerm => {
            open.args(["-n", "--args", "start", "--cwd"]).arg(directory);
        }
        Terminal::Alacritty => {
            open.args(["-n", "--args", "--working-directory"])
                .arg(directory);
        }
        _ => {
            open.arg(directory);
        }
    }
    open
}

pub(super) fn launch(directory: &Path, tool: &Terminal, app: &Path) -> Result<(), String> {
    let result = command_for(directory, tool, app)
        .output()
        .map_err(|e| e.to_string())?;
    if result.status.success() {
        Ok(())
    } else {
        Err(format!(
            "无法启动 {}。{}",
            app.display(),
            String::from_utf8_lossy(&result.stderr).trim()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_is_a_single_argument_or_encoded_uri() {
        let folder = Path::new("/tmp/a b & $x;[1]?中文#c");
        for tool in [
            Terminal::Auto,
            Terminal::Alacritty,
            Terminal::WezTerm,
            Terminal::ITerm,
        ] {
            let command = command_for(folder, &tool, Path::new("/Applications/A B.app"));
            assert_eq!(command.get_program(), "/usr/bin/open");
            assert_eq!(command.get_args().last(), Some(folder.as_os_str()));
        }
        let cmd = command_for(folder, &Terminal::Warp, Path::new("/Applications/Warp.app"));
        let uri = cmd.get_args().last().unwrap().to_str().unwrap();
        assert!(uri.starts_with("warp://action/new_tab?path=%2Ftmp%2F"));
        assert!(!uri.contains(['&', '#', ' ']));
    }

    #[test]
    fn finds_system_terminal_and_rejects_ordinary_folders() {
        let actual = find(&Terminal::Auto).unwrap();
        assert!(valid_custom(&actual));
        let tmp = tempfile::tempdir().unwrap();
        let fake = tmp.path().join("Test.app");
        std::fs::create_dir(&fake).unwrap();
        assert!(locate(Terminal::Custom(fake)).is_err());
        assert!(!valid_custom(Path::new("Terminal.app")));
        assert!(locate(Terminal::Cmd).is_err());
    }
}
