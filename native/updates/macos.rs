//! Install a signed update without opening a Finder window. Only the
//! running app initiates the swap. A separate copy of the old process watches
//! LaunchServices until the new version has reopened the workspace.
use super::Installer;
use std::{
    env,
    ffi::{CString, OsStr, OsString},
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

const EXEC: &str = "Contents/MacOS/filepace";
const STAGE_PREFIX: &str = ".filepace-update-";
const HELPER: &str = "--filepace-watch-update";
const START: &str = "--filepace-update=";
const ROLLBACK: &str = "--filepace-update-rollback";

fn problem(error: impl std::fmt::Display) -> String {
    format!("无法自动安装更新。{error}")
}

// Read the Mach-O header directly. The lipo tool on a user's Mac can be a
// launcher for Xcode's optional command line tools.
#[derive(Debug, PartialEq, Eq)]
enum Build {
    Arm,
    Intel,
    Universal,
}

fn architecture(path: &Path) -> io::Result<Build> {
    const ARM: u32 = 0x0100_000c;
    const INTEL: u32 = 0x0100_0007;
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "无法识别 Filepace 架构");
    let mut exe = File::open(path)?;
    let mut word = || -> io::Result<[u8; 4]> {
        let mut bytes = [0; 4];
        exe.read_exact(&mut bytes)?;
        Ok(bytes)
    };
    let magic = u32::from_be_bytes(word()?);
    match magic {
        // Both 64-bit thin targets are little-endian.
        0xcffa_edfe => match u32::from_le_bytes(word()?) {
            ARM => Ok(Build::Arm),
            INTEL => Ok(Build::Intel),
            _ => Err(invalid()),
        },
        // Universal files use big-endian fat_arch or fat_arch_64 records.
        0xcafe_babe | 0xcafe_babf if u32::from_be_bytes(word()?) == 2 => {
            let first = u32::from_be_bytes(word()?);
            for _ in 0..if magic == 0xcafe_babe { 4 } else { 7 } {
                word()?;
            }
            let second = u32::from_be_bytes(word()?);
            match (first, second) {
                (ARM, INTEL) | (INTEL, ARM) => Ok(Build::Universal),
                _ => Err(invalid()),
            }
        }
        _ => Err(invalid()),
    }
}

pub(crate) fn is_universal() -> bool {
    matches!(
        env::current_exe().and_then(|p| architecture(&p)),
        Ok(Build::Universal)
    )
}

fn current_bundle() -> Result<PathBuf, String> {
    let binary = env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(problem)?;
    let app = binary.ancestors().nth(3).ok_or("请先安装 Filepace。")?;
    if app.extension() != Some(OsStr::new("app"))
        || app.join(EXEC) != binary
        || app.iter().any(|part| part == "AppTranslocation")
    {
        return Err("请先将 Filepace 安装到可写的应用程序目录，再检查更新。".into());
    }
    Ok(app.to_owned())
}

fn run(command: &mut Command, failure: &str) -> Result<(), String> {
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(problem)?;
    if status.success() {
        Ok(())
    } else {
        Err(failure.into())
    }
}

fn validate(app: &Path, version: &str) -> Result<(), String> {
    let info_path = app.join("Contents/Info.plist");
    let binary = app.join(EXEC);
    for path in [app, &info_path, &binary] {
        if fs::canonicalize(path).map_err(problem)? != path {
            return Err("应用路径包含链接，已取消安装。".into());
        }
    }
    let info = plist::Value::from_file(info_path).map_err(problem)?;
    let fields = info.as_dictionary().ok_or("应用信息无效。")?;
    for (key, expected) in [
        ("CFBundleIdentifier", "app.filepace.native"),
        ("CFBundleExecutable", "filepace"),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", version),
        ("CFBundleVersion", version),
    ] {
        if fields.get(key).and_then(plist::Value::as_string) != Some(expected) {
            return Err("应用身份或版本不匹配，已取消安装。".into());
        }
    }
    run(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "--deep"])
            .arg(app),
        "应用代码签名校验失败，已取消安装。",
    )
}

// The update archive has a fixed layout produced by packaging/macos.sh.
// Never use an archive-provided path or mode as an extraction destination.
const DIRECTORIES: [&str; 5] = [
    "",
    "Contents/",
    "Contents/MacOS/",
    "Contents/Resources/",
    "Contents/_CodeSignature/",
];
const FILES: [&str; 6] = [
    EXEC,
    "Contents/Info.plist",
    "Contents/Resources/Filepace.icns",
    "Contents/Resources/LICENSE.txt",
    "Contents/Resources/NOTICE.txt",
    "Contents/_CodeSignature/CodeResources",
];

fn unpack(archive: &Path, staged: &Path) -> Result<(), String> {
    let invalid = "更新压缩包的内容、大小或权限无效。";
    let input = io::BufReader::new(File::open(archive).map_err(problem)?);
    let mut zip = zip::ZipArchive::new(input).map_err(problem)?;
    if zip.len() > DIRECTORIES.len() + FILES.len()
        || zip.has_duplicate_names()
        || zip.has_overlapping_files().map_err(problem)?
    {
        return Err(invalid.into());
    }
    let mut remaining = 256 * 1024 * 1024u64;
    let mut files = Vec::new();
    for i in 0..zip.len() {
        let entry = zip.by_index_data(i).map_err(problem)?;
        let name = std::str::from_utf8(entry.name_raw())
            .ok()
            .and_then(|s| s.strip_prefix("Filepace.app/"))
            .ok_or(invalid)?;
        let mode = entry.unix_mode().ok_or(invalid)?;
        if entry.encrypted() || entry.is_symlink() || mode & 0o7000 != 0 {
            return Err(invalid.into());
        }
        if entry.is_dir() {
            if mode & 0o170000 != 0o040000 || !DIRECTORIES.contains(&name) || entry.size() != 0 {
                return Err(invalid.into());
            }
        } else {
            let &path = FILES.iter().find(|&&path| path == name).ok_or(invalid)?;
            if mode & 0o170000 != 0o100000 || entry.size() == 0 {
                return Err(invalid.into());
            }
            remaining = remaining.checked_sub(entry.size()).ok_or(invalid)?;
            files.push((i, path, entry.size()));
        }
    }
    if files.len() != FILES.len() {
        return Err(invalid.into());
    }
    for dir in DIRECTORIES {
        fs::create_dir(staged.join(dir)).map_err(problem)?;
    }
    for (i, path, size) in files {
        let mut entry = zip.by_index(i).map_err(problem)?.take(size + 1);
        let mut out = File::create_new(staged.join(path)).map_err(problem)?;
        if io::copy(&mut entry, &mut out).map_err(problem)? != size {
            return Err(invalid.into());
        }
        let mode = if path == EXEC { 0o755 } else { 0o644 };
        out.set_permissions(fs::Permissions::from_mode(mode))
            .map_err(problem)?;
        out.sync_all().map_err(problem)?;
    }
    Ok(())
}

fn copy_image(image: &Path, candidate: &Path) -> Result<(), String> {
    // Keep the mount outside the staging tree. Never recursively clean up
    // anything below a volume that could not be detached.
    let mount = tempfile::tempdir().map_err(problem)?.keep();
    let result = run(
        Command::new("/usr/bin/hdiutil")
            .args([
                "attach",
                "-readonly",
                "-nobrowse",
                "-noautoopen",
                "-mountpoint",
            ])
            .arg(&mount)
            .arg(image),
        "无法只读挂载新版磁盘映像。",
    );
    if let Err(error) = result {
        let _ = fs::remove_dir(mount);
        return Err(error);
    }
    let source = mount.join("Filepace.app");
    let copy = if fs::symlink_metadata(&source).is_ok_and(|m| m.is_dir()) {
        run(
            Command::new("/usr/bin/ditto").arg(&source).arg(candidate),
            "无法复制新版应用，请检查剩余空间和安装目录权限。",
        )
    } else {
        Err("磁盘映像中没有 Filepace 应用。".into())
    };
    for _ in 0..3 {
        if run(
            Command::new("/usr/bin/hdiutil").arg("detach").arg(&mount),
            "",
        )
        .is_ok()
        {
            let _ = fs::remove_dir(mount);
            return copy;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    Err("无法卸载更新磁盘映像，请稍后重试。".into())
}

fn swap(installed: &Path, staged: &Path) -> Result<(), String> {
    let from = CString::new(installed.as_os_str().as_bytes()).map_err(problem)?;
    let to = CString::new(staged.as_os_str().as_bytes()).map_err(problem)?;
    // SAFETY: both NUL-terminated paths live through the call. No destructive
    // two-step fallback on volumes that do not support RENAME_SWAP.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(problem(io::Error::last_os_error()));
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
struct Identity {
    device: u64,
    inode: u64,
    binary: (u64, u64, i64, i64),
}

fn identity(app: &Path) -> Result<Identity, String> {
    let dir = fs::symlink_metadata(app).map_err(problem)?;
    let file = fs::symlink_metadata(app.join(EXEC)).map_err(problem)?;
    if !dir.is_dir() || !file.is_file() {
        return Err("应用路径已更改。".into());
    }
    Ok(Identity {
        device: dir.dev(),
        inode: dir.ino(),
        binary: super::file_stamp(file),
    })
}

struct Pair {
    installed: PathBuf,
    staged: PathBuf,
    original: Identity,
    candidate: Identity,
}

impl Pair {
    fn new(installed: PathBuf, folder: &Path) -> Result<Self, String> {
        let staged = folder.join("Filepace.app");
        Ok(Self {
            original: identity(&installed)?,
            candidate: identity(&staged)?,
            installed,
            staged,
        })
    }

    fn check(&self, swapped: bool) -> Result<(), String> {
        let (installed, staged) = if swapped {
            (&self.candidate, &self.original)
        } else {
            (&self.original, &self.candidate)
        };
        if &identity(&self.installed)? != installed || &identity(&self.staged)? != staged {
            return Err("安装目录在更新期间发生变化，已保留原文件。".into());
        }
        Ok(())
    }

    fn exchange(&self, swapped: bool) -> Result<(), String> {
        self.check(swapped)?;
        swap(&self.installed, &self.staged)
    }
}

pub(crate) struct Prepared {
    pair: Pair,
    folder: tempfile::TempDir,
    watcher: Child,
}

pub(crate) fn prepare(installer: &Installer) -> Result<Prepared, String> {
    #[cfg(feature = "ui-smoke")]
    if installer.version() == "test" {
        return Err("模拟安装器未启动".into());
    }
    let app = current_bundle()?;
    let parent = app.parent().ok_or("未找到安装目录。")?;
    validate(&app, env!("CARGO_PKG_VERSION"))?;
    let folder = tempfile::Builder::new()
        .prefix(STAGE_PREFIX)
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)
        .map_err(|_| "安装目录不可写，请从发布页手动安装更新。")?;
    let staged = folder.path().join("Filepace.app");
    // Mounting can update the quarantine metadata (and ctime). Preserve
    // the cache and its file identity by mounting a separate verified copy.
    let temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .map_err(problem)?;
    let image = temp.path().join(if installer.is_archive() {
        "update.zip"
    } else {
        "update.dmg"
    });
    run(
        Command::new("/usr/bin/ditto")
            .arg(&installer.path)
            .arg(&image),
        "无法准备更新文件。",
    )?;
    installer.verify(&image)?;
    if installer.is_archive() {
        unpack(&image, &staged)?;
    } else {
        copy_image(&image, &staged)?;
    }
    installer.verify(&image)?;
    validate(&staged, installer.version())?;
    if architecture(&app.join(EXEC)).map_err(problem)?
        != architecture(&staged.join(EXEC)).map_err(problem)?
    {
        return Err("更新包与当前应用架构不一致。".into());
    }
    let pair = Pair::new(app, folder.path())?;
    let mut watcher = Command::new(pair.installed.join(EXEC))
        .arg(HELPER)
        .arg(folder.path().file_name().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(problem)?;
    let mut ready = [0];
    if watcher
        .stdout
        .take()
        .unwrap()
        .read_exact(&mut ready)
        .is_err()
        || ready != [1]
    {
        drop(watcher.stdin.take());
        let _ = watcher.wait();
        return Err("无法启动更新助手。".into());
    }
    Ok(Prepared {
        pair,
        folder,
        watcher,
    })
}

impl Prepared {
    pub(crate) fn launch(mut self) -> Result<(), String> {
        // A failed exchange leaves the existing app running. Release the
        // temporary directory immediately afterwards: it now holds the backup.
        self.pair.exchange(false)?;
        self.folder.disable_cleanup(true);
        if self.watcher.stdin.take().unwrap().write_all(&[1]).is_err() {
            let _ = self.watcher.wait();
            self.pair.exchange(true)?;
            self.folder.disable_cleanup(false);
            return Err("更新助手已退出，已恢复原版本。".into());
        }
        Ok(())
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        if self.watcher.stdin.take().is_some() {
            // The user cancelled or a file task started while preparing.
            let _ = self.watcher.wait();
            if !identity(&self.pair.staged).is_ok_and(|id| id == self.pair.candidate) {
                self.folder.disable_cleanup(true);
            }
        }
    }
}

fn stage_dir(app: &Path, name: &str) -> Result<PathBuf, String> {
    if !name
        .strip_prefix(STAGE_PREFIX)
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric()))
    {
        return Err("无效的更新目录。".into());
    }
    let dir = app.parent().ok_or("未找到安装目录。")?.join(name);
    let metadata = fs::symlink_metadata(&dir).map_err(problem)?;
    // SAFETY: geteuid only returns the effective user ID of this process.
    if !metadata.is_dir()
        || metadata.mode() & 0o077 != 0
        || metadata.uid() != unsafe { libc::geteuid() }
    {
        return Err("更新目录权限无效。".into());
    }
    Ok(dir)
}

// Only called after loading the profile and opening the restored windows.
// The marker belongs to this particular install, not to a global preference.
pub(crate) fn confirm_startup() {
    if let Some(name) = env::args_os().nth(1).and_then(|s| s.into_string().ok())
        && let Some(name) = name.strip_prefix(START)
        && let Ok(app) = current_bundle()
        && let Ok(dir) = stage_dir(&app, name)
    {
        let _ = File::create_new(dir.join("started"));
    }
}

fn open_command(app: &Path) -> Command {
    let mut cmd = Command::new("/usr/bin/open");
    cmd.arg("-n")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(dir) = env::var_os("FILEPACE_DATA_DIR") {
        let mut setting = OsString::from("FILEPACE_DATA_DIR=");
        setting.push(dir);
        cmd.arg("--env").arg(setting);
    }
    cmd.arg(app);
    cmd
}

fn restarted(app: &Path, dir: &Path, name: &str) -> bool {
    // LaunchServices still performs normal Gatekeeper checks. -W lets us
    // distinguish an early exit from a slow startup or a pending system prompt.
    let Ok(mut process) = open_command(app)
        .args(["-W", "--args"])
        .arg(format!("{START}{name}"))
        .spawn()
    else {
        return false;
    };
    let marker = dir.join("started");
    loop {
        if marker.is_file() {
            // This process is only the waiting open(1) command. The app is
            // an independent LaunchServices process and remains running.
            let _ = process.kill();
            let _ = process.wait();
            return true;
        }
        if !matches!(process.try_wait(), Ok(None)) {
            return marker.is_file();
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

pub(crate) fn run_helper() -> Option<Result<(), String>> {
    if env::args_os().nth(1).as_deref() != Some(OsStr::new(HELPER)) {
        return None;
    }
    Some(watch())
}

fn watch() -> Result<(), String> {
    // Do not accept a caller-provided destination. Only a process launched
    // by this very copy of Filepace can act as its update watcher.
    let app = current_bundle()?;
    let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: getppid has no preconditions, proc_pidpath writes at most the
    // provided number of bytes into this valid buffer.
    let parent = unsafe { libc::getppid() };
    let len = unsafe { libc::proc_pidpath(parent, path.as_mut_ptr().cast(), path.len() as u32) };
    if len <= 0 || OsStr::from_bytes(&path[..len as usize]) != app.join(EXEC) {
        return Err("无法确认更新请求。".into());
    }
    let name = env::args_os()
        .nth(2)
        .and_then(|s| s.into_string().ok())
        .ok_or("无效的更新请求。")?;
    let dir = stage_dir(&app, &name)?;
    let pair = Pair::new(app, &dir)?;
    io::stdout()
        .write_all(&[1])
        .and_then(|_| io::stdout().flush())
        .map_err(problem)?;
    let mut commit = [0];
    if io::stdin().read_exact(&mut commit).is_err() || commit != [1] {
        return Ok(());
    }
    // Wait until the original process releases its exclusive profile lock.
    while unsafe { libc::getppid() } == parent {
        std::thread::sleep(Duration::from_millis(100));
    }
    pair.check(true)?;
    let started = restarted(&pair.installed, &dir, &name);
    if !started {
        pair.exchange(true)?;
        run(
            open_command(&pair.installed).args(["--args", ROLLBACK]),
            "原版本已恢复，请手动打开 Filepace。",
        )?;
    }
    // A replacement by another installer while we waited is not ours to delete.
    pair.check(started)?;
    fs::remove_dir_all(&pair.staged).map_err(problem)?;
    let _ = fs::remove_file(dir.join("started"));
    fs::remove_dir(dir).map_err(problem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_zip_round_trip_keeps_only_the_app_binary_executable() {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join("Filepace.app");
        for dir in DIRECTORIES {
            fs::create_dir(app.join(dir)).unwrap();
        }
        for path in FILES {
            fs::write(app.join(path), path).unwrap();
        }
        let archive = temp.path().join("update.zip");
        let staged = temp.path().join("staged.app");
        run(
            Command::new("/usr/bin/zip").current_dir(temp.path()).args([
                "-q",
                "-r",
                "-X",
                "update.zip",
                "Filepace.app",
            ]),
            "create test archive",
        )
        .unwrap();
        unpack(&archive, &staged).unwrap();
        for path in FILES {
            let file = staged.join(path);
            assert_eq!(fs::read_to_string(&file).unwrap(), path);
            assert_eq!(
                fs::metadata(file).unwrap().mode() & 0o777,
                if path == EXEC { 0o755 } else { 0o644 }
            );
        }
    }

    #[test]
    fn archive_rejects_links_unexpected_names_and_traversal_before_extracting() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("update.zip");
        let staged = temp.path().join("staged.app");
        for replacement in ["../escape", "Contents/Extra", EXEC] {
            let mut writer = zip::ZipWriter::new(File::create(&archive).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            for path in FILES {
                if path == EXEC && replacement == EXEC {
                    writer
                        .add_symlink(format!("Filepace.app/{EXEC}"), "../escape", options)
                        .unwrap();
                } else {
                    let name = if path == EXEC { replacement } else { path };
                    writer
                        .start_file(format!("Filepace.app/{name}"), options)
                        .unwrap();
                    writer.write_all(b"fixture").unwrap();
                }
            }
            writer.finish().unwrap();
            assert!(unpack(&archive, &staged).is_err());
            assert!(!staged.exists());
            assert!(!temp.path().join("escape").exists());
        }
    }

    #[test]
    fn architecture_distinguishes_both_thin_targets_and_universal() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("filepace");
        for (cpu, expected) in [(12, Build::Arm), (7, Build::Intel)] {
            fs::write(&path, [0xcf, 0xfa, 0xed, 0xfe, cpu, 0, 0, 1]).unwrap();
            assert_eq!(architecture(&path).unwrap(), expected);
        }
        for (magic, stride) in [(0xbe, 20), (0xbf, 32)] {
            let mut fat = vec![0xca, 0xfe, 0xba, magic, 0, 0, 0, 2, 1, 0, 0, 7];
            fat.resize(8 + stride, 0);
            fat.extend([1, 0, 0, 12]);
            fs::write(&path, &fat).unwrap();
            assert_eq!(architecture(&path).unwrap(), Build::Universal);
            fat.pop();
            fs::write(&path, &fat).unwrap();
            assert!(architecture(&path).is_err());
        }
    }

    fn bundle(app: &Path, bytes: &[u8]) {
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::write(app.join(EXEC), bytes).unwrap();
    }

    #[test]
    fn rollback_restores_both_bundles_without_overwriting_a_changed_target() {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join("已安装 Filepace.app");
        let folder = temp.path().join(".filepace-update-check");
        let stage = folder.join("Filepace.app");
        bundle(&app, b"original");
        bundle(&stage, b"new");
        let pair = Pair::new(app.clone(), &folder).unwrap();
        pair.exchange(false).unwrap();
        assert_eq!(fs::read(app.join(EXEC)).unwrap(), b"new");
        assert_eq!(fs::read(stage.join(EXEC)).unwrap(), b"original");
        pair.exchange(true).unwrap();
        assert_eq!(fs::read(app.join(EXEC)).unwrap(), b"original");
        assert_eq!(fs::read(stage.join(EXEC)).unwrap(), b"new");
        pair.exchange(false).unwrap();
        fs::rename(&app, temp.path().join("relocated.app")).unwrap();
        bundle(&app, b"unrelated");
        assert!(pair.exchange(true).is_err());
        assert_eq!(fs::read(app.join(EXEC)).unwrap(), b"unrelated");
        assert_eq!(fs::read(stage.join(EXEC)).unwrap(), b"original");
    }

    #[test]
    fn startup_confirmation_requires_a_private_real_sibling() {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join("Filepace.app");
        let name = ".filepace-update-check";
        let folder = temp.path().join(name);
        fs::create_dir(&folder).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(stage_dir(&app, name).unwrap(), folder);
        assert!(stage_dir(&app, ".filepace-update-check/..").is_err());
        std::os::unix::fs::symlink(&folder, temp.path().join(".filepace-update-link")).unwrap();
        assert!(stage_dir(&app, ".filepace-update-link").is_err());
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(stage_dir(&app, name).is_err());
    }

    #[test]
    fn failed_handoff_restores_the_old_app_and_cleans_the_stage() {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join("Filepace.app");
        let folder = tempfile::tempdir_in(temp.path()).unwrap();
        let stage = folder.path().to_owned();
        bundle(&app, b"original");
        bundle(&stage.join("Filepace.app"), b"candidate");
        let pair = Pair::new(app.clone(), &stage).unwrap();
        let mut watcher = Command::new("/usr/bin/true")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let pipe = watcher.stdin.take();
        watcher.wait().unwrap();
        watcher.stdin = pipe;
        let update = Prepared {
            pair,
            folder,
            watcher,
        };
        assert!(update.launch().unwrap_err().contains("已恢复原版本"));
        assert_eq!(fs::read(app.join(EXEC)).unwrap(), b"original");
        assert!(!stage.exists());
    }
}
