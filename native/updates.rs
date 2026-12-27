//! Synchronous update checks and verified installer downloads for background workers.
//! The old latest.json feed is intentionally separate from this release channel.
mod cache;
mod download;
#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(windows)]
pub(crate) mod setup;

pub(crate) use cache::clean_installed;
pub use download::DownloadProgress;

mod scheduler;
pub use scheduler::State;

use base64::{Engine, engine::general_purpose::STANDARD};
use filepace_engine::system_process::run_with_stdout_limit;
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const MANIFEST: &str = "native-latest.json";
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
    pub notes: String,
    name: String,
    size: u64,
    signed: bool,
}

#[derive(Deserialize)]
struct RepositoryRelease {
    tag_name: String,
    #[serde(default)]
    notes: String,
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
    #[cfg(target_os = "macos")]
    if macos::is_universal() {
        return Ok("universal.dmg");
    }
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok("aarch64.dmg"),
        ("macos", "x86_64") => Ok("x64.dmg"),
        ("windows", "x86_64") => Ok("x64-setup.exe"),
        _ => Err("没有适用于此平台的 Filepace 安装包".into()),
    }
}

pub fn check_cancellable(cancel: &AtomicBool) -> Result<Option<Release>, String> {
    clean_installed();
    check_sources(CURRENT, suffix()?, PUBLIC_KEY, cancel, |url, limit| {
        fetch(url, limit, cancel)
    })
}

pub fn open_latest() -> Result<(), String> {
    open_system(std::ffi::OsStr::new(&format!("{RELEASES}/latest")))
        .map_err(|e| format!("无法打开发布页。{e}"))
}

// The two static assets use the normal release download route. Even if the
// latest tag changes between requests, a mismatched pair cannot be trusted.
fn check_sources(
    current: &str,
    platform: &str,
    key: &str,
    cancel: &AtomicBool,
    mut get: impl FnMut(&str, u64) -> Result<Vec<u8>, String>,
) -> Result<Option<Release>, String> {
    let mut request = |url: &str, limit| {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消检查更新".into());
        }
        get(url, limit)
    };
    let url = format!("{RELEASES}/latest/download/{MANIFEST}");
    let primary = (|| -> Result<_, String> {
        let data = request(&url, 64 * 1024)?;
        let release = parse_release(&data)?;
        let version = release.tag_name.strip_prefix('v').ok_or("版本号无效")?;
        let sig = request(&format!("{url}.sig"), MAX_SIGNATURE)?;
        let signature =
            decode_signature(&sig, version, MANIFEST).map_err(|_| "更新清单签名无效")?;
        verify(&mut data.as_slice(), &signature, key).map_err(|_| "更新清单签名校验失败")?;
        let selected = select_release(release, current, platform)?;
        if selected.as_ref().is_some_and(|r| !r.can_install()) {
            return Err("更新清单缺少安装包签名".into());
        }
        Ok(selected)
    })();
    match primary {
        Ok(result) => Ok(result),
        Err(reason) if cancel.load(Ordering::Relaxed) => Err(reason),
        Err(reason) => request(LATEST, 2 * 1024 * 1024)
            .and_then(|json| select(&json, current, platform))
            .map_err(|api| format!("更新清单获取失败（{reason}）。GitHub API 检查失败（{api}）。")),
    }
}

fn parse_release(json: &[u8]) -> Result<RepositoryRelease, String> {
    serde_json::from_slice(json).map_err(|_| "无法解析 GitHub 发布信息".into())
}

fn select(json: &[u8], current: &str, platform: &str) -> Result<Option<Release>, String> {
    let mut release = parse_release(json)?;
    // Only display notes authenticated by the signed native manifest.
    release.notes.clear();
    select_release(release, current, platform)
}

fn select_release(
    release: RepositoryRelease,
    current: &str,
    platform: &str,
) -> Result<Option<Release>, String> {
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
    let asset = |file: &str, max| {
        let url = format!("{RELEASES}/download/v{version}/{file}");
        release.assets.iter().find(|a| {
            a.name == file
                && a.state == "uploaded"
                && (1..=max).contains(&a.size)
                && a.browser_download_url == url
        })
    };
    // New Mac releases include a dedicated archive for each architecture.
    // Older manifests still point to a DMG. Never change the installed
    // architecture or accept an unsigned ZIP as a manual installer.
    let signed = |name: &str| asset(&format!("{name}.sig"), MAX_SIGNATURE).is_some();
    let name = platform
        .strip_suffix(".dmg")
        .map(|arch| format!("Filepace_{version}_{arch}.app.zip"))
        .filter(|name| signed(name) && asset(name, MAX_INSTALLER).is_some())
        .unwrap_or_else(|| format!("Filepace_{version}_{platform}"));
    let Some(installer) = asset(&name, MAX_INSTALLER) else {
        return Ok(None);
    };
    let signed = signed(&name);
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
        notes: release.notes.trim().chars().take(4096).collect(),
        name,
        size: installer.size,
        signed,
    }))
}

fn open_release(version: &str) -> Result<(), String> {
    open_system(std::ffi::OsStr::new(&format!("{RELEASES}/tag/v{version}")))
        .map_err(|e| format!("无法打开发布页。{e}"))
}

impl Release {
    pub fn open_page(&self) -> Result<(), String> {
        open_release(&self.version)
    }

    pub fn can_install(&self) -> bool {
        self.signed
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn download(
        &self,
        cancel: &AtomicBool,
        progress: &DownloadProgress,
    ) -> Result<Installer, String> {
        if !self.signed {
            return Err("此版本未提供安装包签名，请查看官方发布页".into());
        }
        let url = format!("{RELEASES}/download/v{}/{}", self.version, self.name);
        // Never trust a cached signature. Fetch the one for this exact asset.
        let bytes = fetch(&format!("{url}.sig"), MAX_SIGNATURE, cancel)?;
        let installer = cache::get(self, &bytes, PUBLIC_KEY, cache::directory(), |file| {
            download::transfer(&url, self.size, file, cancel, progress)
        })?;
        progress.downloaded.store(self.size, Ordering::Relaxed);
        Ok(installer)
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

pub(crate) fn curl(url: &str, limit: u64, timeout: &str) -> Result<Command, String> {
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
    let mut command = curl(url, limit, "20")?;
    // Keep the final HTTP status separate from the bounded payload. Never
    // display raw response bodies or curl diagnostics containing proxy URLs.
    command.args(["--write-out", "%{http_code}"]);
    let output = run_with_stdout_limit(
        command,
        || cancel.load(Ordering::Relaxed),
        Some(Duration::from_secs(24)),
        limit + 3,
    )
    .map_err(|e| match e.kind() {
        io::ErrorKind::Interrupted if cancel.load(Ordering::Relaxed) => "已取消检查更新".into(),
        io::ErrorKind::Interrupted => "连接 GitHub 超时".into(),
        _ => format!("无法连接 GitHub。{e}"),
    })?;
    response(output.status.code(), output.stdout)
}

fn response(code: Option<i32>, mut bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let len = bytes.len().saturating_sub(3);
    let status = &bytes[len..];
    match (code, status) {
        (Some(0), b"200") => {
            bytes.truncate(len);
            return Ok(bytes);
        }
        (Some(28), _) => Err("连接 GitHub 超时"),
        (Some(5 | 6), _) => Err("无法解析 GitHub 或代理服务器的地址"),
        (Some(7), _) => Err("无法连接 GitHub，请检查网络或代理设置"),
        (Some(35 | 60), _) => Err("无法建立安全连接，请检查系统时间和证书"),
        (_, b"403") => Err("GitHub 拒绝访问，可能已达到请求上限（HTTP 403）"),
        (_, b"429") => Err("GitHub 请求过于频繁，请稍后重试（HTTP 429）"),
        (_, b"404") => Err("发布文件不存在（HTTP 404）"),
        _ => Err("无法从 GitHub 获取更新信息，请检查网络后重试"),
    }
    .map_err(String::from)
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
    _temporary: Option<tempfile::TempDir>,
    #[cfg(target_os = "macos")]
    signature: Vec<u8>,
}

impl Installer {
    #[cfg(any(test, feature = "ui-smoke"))]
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
            _temporary: Some(dir),
            #[cfg(target_os = "macos")]
            signature: Vec::new(),
        }
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub(super) fn is_archive(&self) -> bool {
        self.path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".app.zip"))
    }

    pub(crate) fn manual_download(&self) -> Result<(), String> {
        if self.is_archive() {
            return open_release(&self.version);
        }
        let folder = self.path.parent().ok_or("无法定位安装包文件夹")?;
        open_system(folder.as_os_str()).map_err(|e| format!("无法打开安装包文件夹。{e}"))
    }

    #[cfg(windows)]
    fn keep_for_setup(&mut self, keep: bool) {
        if let Some(dir) = &mut self._temporary {
            dir.disable_cleanup(keep);
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn still_valid(&self) -> bool {
        #[cfg(any(test, feature = "ui-smoke"))]
        if self.version == "test" {
            return true;
        }
        self.verify(&self.path).is_ok()
    }

    #[cfg(target_os = "macos")]
    fn verify(&self, image: &std::path::Path) -> Result<(), String> {
        let ensure_unchanged = || {
            if file_stamp(fs::symlink_metadata(&self.path).map_err(io_error)?) != self.stamp {
                return Err("安装包在校验后发生变化，请重新下载".to_owned());
            }
            Ok(())
        };
        ensure_unchanged()?;
        let name = self
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("安装包名称无效")?;
        let signature = decode_signature(&self.signature, &self.version, name)?;
        // The private mount copy can gain new quarantine metadata while
        // mounted. Verify its bytes and identity on both sides of the mount.
        let size = self._verified.metadata().map_err(io_error)?.len();
        let mut file = cache::open(image, size)?;
        let stamp = file_stamp(file.metadata().map_err(io_error)?);
        verify(&mut file, &signature, PUBLIC_KEY)?;
        if file_stamp(fs::symlink_metadata(image).map_err(io_error)?) != stamp {
            return Err("安装包在校验期间发生变化，请重新下载".into());
        }
        ensure_unchanged()
    }
}

#[cfg(test)]
mod tests;
