//! Synchronous update checks and opt-in installer downloads for background workers.
//! The old latest.json feed is intentionally separate from this release channel.
use base64::{Engine, engine::general_purpose::STANDARD};
use filepace_engine::system_process::run_with_stdout_limit;
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const LATEST: &str = "https://api.github.com/repos/zhaoguhong/filepace/releases/latest";
const RELEASES: &str = "https://github.com/zhaoguhong/filepace/releases";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const MAX_INSTALLER: u64 = 512 * 1024 * 1024;
const MAX_SIGNATURE: u64 = 8192;
// Filepace's existing offline update key. Only accept new signatures bound
// to the native channel, exact version and platform-specific installer name.
const PUBLIC_KEY: &str = include_str!("../packaging/update.pub").trim_ascii();

#[derive(Debug, Clone)]
pub struct Release {
    pub version: String,
    name: String,
    size: u64,
    signed: bool,
}

#[derive(Deserialize)]
struct RepositoryRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    state: String,
    browser_download_url: String,
}

fn suffix() -> Result<&'static str, String> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok("aarch64.dmg"),
        ("macos", "x86_64") => Ok("x64.dmg"),
        ("windows", "x86_64") => Ok("x64-setup.exe"),
        _ => Err("没有适用于此平台的 Filepace 安装包".into()),
    }
}

pub fn check() -> Result<Option<Release>, String> {
    check_cancellable(&AtomicBool::new(false))
}

pub fn check_cancellable(cancel: &AtomicBool) -> Result<Option<Release>, String> {
    let platform = suffix()?;
    let json = fetch(LATEST, 2 * 1024 * 1024, cancel)?;
    select(&json, CURRENT, platform)
}

fn select(json: &[u8], current: &str, platform: &str) -> Result<Option<Release>, String> {
    let release: RepositoryRelease =
        serde_json::from_slice(json).map_err(|_| "无法解析 GitHub 发布信息")?;
    let Some(version) = release
        .tag_name
        .strip_prefix('v')
        .and_then(|v| Version::parse(v).ok())
    else {
        return Ok(None);
    };
    let installed = Version::parse(current).map_err(|_| "无法读取当前 Filepace 版本")?;
    if release.draft
        || release.prerelease
        || !version.pre.is_empty()
        || !version.build.is_empty()
        || version < Version::new(0, 15, 0)
        || version <= installed
    {
        return Ok(None);
    }
    let name = format!("Filepace_{version}_{platform}");
    let asset = |file: &str, max| {
        let url = format!("{RELEASES}/download/v{version}/{file}");
        release.assets.iter().find(|a| {
            a.name == file
                && a.state == "uploaded"
                && (1..=max).contains(&a.size)
                && a.browser_download_url == url
        })
    };
    let Some(installer) = asset(&name, MAX_INSTALLER) else {
        return Ok(None);
    };
    let signed = asset(&format!("{name}.sig"), MAX_SIGNATURE).is_some();
    if !signed
        && release
            .assets
            .iter()
            .any(|a| matches!(a.name.as_str(), "latest.json" | "Filepace.app.tar.gz"))
    {
        return Ok(None);
    }
    Ok(Some(Release {
        version: version.to_string(),
        name,
        size: installer.size,
        signed,
    }))
}

impl Release {
    pub fn open_page(&self) -> Result<(), String> {
        open_system(std::ffi::OsStr::new(&format!(
            "{RELEASES}/tag/v{}",
            self.version
        )))
        .map_err(|e| format!("无法打开发布页。{e}"))
    }

    pub fn can_install(&self) -> bool {
        self.signed
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    /// Called only for an explicit request. The private temporary directory
    /// is removed on failure, cancellation, or dropping the prompt.
    pub fn download(&self, cancel: &AtomicBool) -> Result<Installer, String> {
        if !self.signed {
            return Err("此版本未提供安装包签名，请查看官方发布页".into());
        }
        let url = format!("{RELEASES}/download/v{}/{}", self.version, self.name);
        let bytes = fetch(&format!("{url}.sig"), MAX_SIGNATURE, cancel)?;
        let signature = decode_signature(&bytes, &self.version, &self.name)?;
        let mut builder = tempfile::Builder::new();
        builder.prefix("filepace-update-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let dir = builder.tempdir().map_err(io_error)?;
        let path = dir.path().join(&self.name);
        download_to(
            &url,
            self.size,
            File::create_new(&path).map_err(io_error)?,
            cancel,
        )?;
        mark_download(&path).map_err(io_error)?;
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1); // FILE_SHARE_READ blocks replacement until ShellExecute.
        }
        let mut file = options.open(&path).map_err(io_error)?;
        #[cfg(target_os = "macos")]
        let stamp = file_stamp(file.metadata().map_err(io_error)?);
        verify(&mut file, &signature, PUBLIC_KEY)?;
        Ok(Installer {
            #[cfg(target_os = "macos")]
            stamp,
            version: self.version.clone(),
            path,
            _verified: file,
            dir,
        })
    }
}

fn decode_signature(bytes: &[u8], version: &str, name: &str) -> Result<Signature, String> {
    // Accept both minisign text and the previous transport's base64 envelope.
    let invalid = "无法读取 Filepace 更新签名";
    let text = std::str::from_utf8(bytes).map_err(|_| invalid)?.trim();
    let decoded;
    let payload = if text.starts_with("untrusted comment: ") {
        text
    } else {
        decoded = STANDARD.decode(text).map_err(|_| invalid)?;
        std::str::from_utf8(&decoded).map_err(|_| invalid)?
    };
    let signature = Signature::decode(payload).map_err(|_| invalid)?;
    let expected = format!("filepace-native version:{version} file:{name}");
    if signature.trusted_comment() != expected {
        return Err("安装包签名与原生版本或平台不符".into());
    }
    Ok(signature)
}

fn verify(file: &mut impl Read, signature: &Signature, key: &str) -> Result<(), String> {
    let invalid = "安装包签名校验失败，已取消安装";
    let key = PublicKey::from_base64(key).map_err(|_| invalid)?;
    let mut verifier = key.verify_stream(signature).map_err(|_| invalid)?;
    let mut buf = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buf).map_err(io_error)?;
        if count == 0 {
            break;
        }
        verifier.update(&buf[..count]);
    }
    verifier.finalize().map_err(|_| invalid.into())
}

fn io_error(e: io::Error) -> String {
    format!("无法处理更新文件。{e}")
}

fn curl(url: &str, limit: u64, timeout: &str) -> Result<Command, String> {
    #[cfg(windows)]
    let bin = filepace_engine::system_process::system_directory()
        .ok_or("未找到 Windows 系统目录")?
        .join("curl.exe");
    #[cfg(not(windows))]
    let bin = "/usr/bin/curl";
    let mut command = Command::new(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    // -q must be the first argument to ignore machine-specific curl options.
    command.args([
        "-q",
        "--silent",
        "--fail",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--location",
        "--max-redirs",
        "4",
        "--user-agent",
        concat!("Filepace/", env!("CARGO_PKG_VERSION")),
        "--connect-timeout",
        "8",
        "--max-time",
        timeout,
        "--max-filesize",
        &limit.to_string(),
        url,
    ]);
    Ok(command)
}

fn fetch(url: &str, limit: u64, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    let output = run_with_stdout_limit(
        curl(url, limit, "20")?,
        || cancel.load(Ordering::Relaxed),
        Some(Duration::from_secs(24)),
        limit,
    )
    .map_err(|e| format!("无法连接 GitHub。{e}"))?;
    if !output.status.success() {
        return Err("无法从 GitHub 获取更新信息，请稍后重试".into());
    }
    Ok(output.stdout)
}

fn download_to(
    url: &str,
    size: u64,
    mut destination: File,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut child = curl(url, size, "300")?
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(io_error)?;
    // Bound even responses without Content-Length and older system curl builds.
    let source = child.stdout.take().expect("piped curl output");
    let reader = std::thread::spawn(move || {
        let bytes = io::copy(&mut source.take(size + 1), &mut destination)?;
        destination.sync_all()?;
        Ok::<_, io::Error>(bytes)
    });
    while !reader.is_finished() {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    let status = child.wait().map_err(io_error)?;
    let bytes = reader
        .join()
        .map_err(|_| "读取安装包失败")?
        .map_err(io_error)?;
    if bytes != size || !status.success() || cancel.load(Ordering::Relaxed) {
        return Err("安装包下载不完整，已取消安装".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn mark_download(path: &std::path::Path) -> io::Result<()> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    xattr::set(
        path,
        "com.apple.quarantine",
        format!("0081;{time:x};Filepace;").as_bytes(),
    )
}

#[cfg(windows)]
fn mark_download(path: &std::path::Path) -> io::Result<()> {
    let mut zone = path.as_os_str().to_owned();
    zone.push(":Zone.Identifier");
    fs::write(zone, b"[ZoneTransfer]\r\nZoneId=3\r\n")
}

#[cfg(not(any(windows, target_os = "macos")))]
fn mark_download(_: &std::path::Path) -> io::Result<()> {
    Err(io::Error::other("不支持此系统"))
}

#[cfg(target_os = "macos")]
fn file_stamp(meta: fs::Metadata) -> (u64, u64, i64, i64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
}

#[cfg(not(windows))]
fn open_system(target: &std::ffi::OsStr) -> io::Result<()> {
    open::that(target)
}

#[cfg(windows)]
fn open_system(target: &std::ffi::OsStr) -> io::Result<()> {
    use windows::{
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        core::{HSTRING, PCWSTR, w},
    };
    let target = HSTRING::from(target);
    // Use the shell's normal prompts. Never fall back to a second launcher if
    // the user declines one of them.
    let code = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &target,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if code.0 as isize > 32 {
        Ok(())
    } else {
        Err(io::Error::other("系统取消或拒绝了打开请求"))
    }
}

#[derive(Debug)]
pub struct Installer {
    #[cfg(target_os = "macos")]
    stamp: (u64, u64, i64, i64),
    version: String,
    path: PathBuf,
    _verified: File,
    dir: tempfile::TempDir,
}

impl Installer {
    #[cfg(feature = "ui-smoke")]
    pub(crate) fn smoke_fixture() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("placeholder");
        let file = File::create_new(&path).unwrap();
        Self {
            #[cfg(target_os = "macos")]
            stamp: file_stamp(file.metadata().unwrap()),
            version: "test".into(),
            path,
            _verified: file,
            dir,
        }
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// Only after user confirmation and a successful task/quit check. Leave
    /// the image or interactive setup in OS temp for the native launcher.
    pub fn launch(self) -> Result<(), String> {
        #[cfg(feature = "ui-smoke")]
        if self.version == "test" {
            return Err("模拟安装器未启动".into());
        }
        #[cfg(target_os = "macos")]
        if file_stamp(fs::symlink_metadata(&self.path).map_err(io_error)?) != self.stamp {
            return Err("安装包在校验后发生变化，请重新下载".into());
        }
        open_system(self.path.as_os_str()).map_err(|e| format!("无法打开安装包。{e}"))?;
        let _ = self.dir.keep();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
