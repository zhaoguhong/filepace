//! Optional, user-confirmed installation into the native profile. Use the
//! same platform manifests as Google's official CLI installers. Never run a
//! downloaded shell script, change PATH or replace an existing executable.
use super::Cancel;
use filepace_engine::system_process::run_with_stdout_limit;
use serde::Deserialize;
use sha2::{Digest, Sha512};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::Ordering,
    time::Duration,
};

const MANIFESTS: &str =
    "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests";
const PACKAGES: &str = "https://storage.googleapis.com/antigravity-public/antigravity-cli/";
const LIMIT: u64 = 512 * 1024 * 1024;
const EXISTS: &str = "程序已存在，未覆盖。请重新检测或手动指定路径。";

pub fn managed(dir: &Path) -> PathBuf {
    dir.join("tools")
        .join("antigravity")
        .join(if cfg!(windows) { "agy.exe" } else { "agy" })
}

pub fn desktop_installed() -> bool {
    #[cfg(target_os = "macos")]
    let roots = dirs::home_dir()
        .map(|p| p.join("Applications"))
        .into_iter()
        .chain([PathBuf::from("/Applications")]);
    #[cfg(windows)]
    let roots = dirs::data_local_dir()
        .map(|p| p.join("Programs"))
        .into_iter()
        .chain(
            ["ProgramFiles", "ProgramFiles(x86)"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(PathBuf::from),
        );
    #[cfg(not(any(windows, target_os = "macos")))]
    let roots = std::iter::empty::<PathBuf>();
    roots.filter(|p| super::catalog::local_path(p)).any(|base| {
        ["Antigravity", "Antigravity IDE", "Google Antigravity"]
            .iter()
            .any(|app| {
                let exe = if cfg!(windows) {
                    base.join(app).join(format!("{app}.exe"))
                } else {
                    base.join(format!("{app}.app/Contents/MacOS/{app}"))
                };
                exe.is_file()
            })
    })
}

fn platform() -> Result<(&'static str, &'static str), String> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok(("darwin_arm64", "darwin-arm/cli_mac_arm64.tar.gz")),
        ("macos", "x86_64") => Ok(("darwin_amd64", "darwin-x64/cli_mac_x64.tar.gz")),
        ("windows", "x86_64") => Ok(("windows_amd64", "windows-x64/cli_windows_x64.exe")),
        _ => Err("请参考 Google 的说明手动安装适合此平台的 CLI。".into()),
    }
}

#[derive(Deserialize)]
struct Package {
    version: String,
    url: String,
    sha512: String,
}

impl Package {
    fn parse(bytes: &[u8], suffix: &str) -> Result<Self, String> {
        let invalid = "Google 的 CLI 安装信息发生变化，请使用官方安装说明。";
        let pkg: Package = serde_json::from_slice(bytes).map_err(|_| invalid)?;
        let v = semver::Version::parse(&pkg.version).map_err(|_| invalid)?;
        let (build, path) = pkg
            .url
            .strip_prefix(PACKAGES)
            .and_then(|s| s.split_once('/'))
            .ok_or(invalid)?;
        if v < semver::Version::new(1, 5, 0)
            || !v.pre.is_empty()
            || !v.build.is_empty()
            || !build
                .strip_prefix(&format!("{v}-"))
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            || path != suffix
            || pkg.sha512.len() != 128
            || !pkg.sha512.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(invalid.into());
        }
        Ok(pkg)
    }

    fn check(&self, path: &Path) -> Result<(), String> {
        let mut file = File::open(path).map_err(io_error)?;
        let mut hash = Sha512::new();
        let size = io::copy(&mut file, &mut hash).map_err(io_error)?;
        if size == 0
            || size > LIMIT
            || !self
                .sha512
                .eq_ignore_ascii_case(&format!("{:x}", hash.finalize()))
        {
            return Err("Google 安装包校验失败，已取消安装。".into());
        }
        Ok(())
    }
}

fn io_error(error: io::Error) -> String {
    format!("无法准备 Antigravity CLI。{error}")
}

fn run(cmd: Command, stop: &Cancel, timeout: u64, msg: &str) -> Result<Vec<u8>, String> {
    let output = run_with_stdout_limit(
        cmd,
        || stop.load(Ordering::Acquire),
        Some(Duration::from_secs(timeout)),
        64 * 1024,
    );
    if stop.load(Ordering::Acquire) {
        return Err("已取消安装".into());
    }
    output
        .ok()
        .filter(|o| o.status.success())
        .map(|o| o.stdout)
        .ok_or_else(|| msg.into())
}

#[cfg(target_os = "macos")]
fn prepare(payload: &Path, stop: &Cancel) -> Result<tempfile::TempPath, String> {
    use std::{io::Read, os::unix::fs::PermissionsExt, process::Stdio};
    let mut staged = tempfile::NamedTempFile::new_in(payload.parent().ok_or("找不到安装目录")?)
        .map_err(io_error)?;
    // Stream only this regular payload. Never extract archive paths or symlinks.
    let mut child = Command::new("/usr/bin/tar")
        .arg("-xzOf")
        .arg(payload)
        .arg("antigravity")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(io_error)?;
    let bytes = io::copy(
        &mut child.stdout.take().unwrap().take(LIMIT + 1),
        &mut staged,
    );
    let status = child.wait().map_err(io_error)?;
    if !status.success() || !(1..=LIMIT).contains(&bytes.map_err(io_error)?) {
        return Err("无法解压 Google 安装包".into());
    }
    staged
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o700))
        .map_err(io_error)?;
    let path = staged.into_temp_path();
    let mut verify = Command::new("/usr/bin/codesign");
    verify
        .args([
            "--verify",
            "--strict",
            "-R=anchor apple generic and certificate leaf[subject.OU] = EQHXZ8M8AV",
        ])
        .arg(&path);
    run(
        verify,
        stop,
        45,
        "无法验证 Google 的开发者签名，已取消安装。",
    )?;
    Ok(path)
}

#[cfg(windows)]
fn verify_windows(payload: &Path, stop: &Cancel) -> Result<(), String> {
    let system = filepace_engine::system_process::system_directory().ok_or("无法定位系统目录")?;
    let mut verify = Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    verify.current_dir(system).env("FILEPACE_AGY",payload)
        .args(["-NoProfile","-NonInteractive","-Command", r#"
$ErrorActionPreference = 'Stop'
$s = Get-AuthenticodeSignature -LiteralPath $env:FILEPACE_AGY
if ($s.Status -ne 'Valid' -or $s.SignerCertificate.GetNameInfo('SimpleName', $false) -ne 'Google LLC') { exit 1 }
"#]);
    run(
        verify,
        stop,
        60,
        "无法验证 Google 的发布者签名，已取消安装。",
    )?;
    Ok(())
}

pub fn install(dir: &Path, stop: &Cancel) -> Result<String, String> {
    if stop.load(Ordering::Acquire) {
        return Err("已取消安装".into());
    }
    let (platform, suffix) = platform()?;
    let target = managed(dir);
    if !super::catalog::local_path(&target) {
        return Err("请在本机用户目录安装。".into());
    }
    if target.symlink_metadata().is_ok() {
        return Err(EXISTS.into());
    }
    let mut manifest = crate::updates::curl(&format!("{MANIFESTS}/{platform}.json"), 65536, "25")?;
    manifest.args(["--max-redirs", "0"]);
    let pkg = Package::parse(
        &run(manifest, stop, 30, "无法获取 Google 安装信息，请检查网络。")?,
        suffix,
    )?;
    let parent = target.parent().ok_or("找不到安装目录")?;
    fs::create_dir_all(parent).map_err(io_error)?;
    let payload = tempfile::Builder::new()
        .suffix(if cfg!(windows) { ".exe" } else { ".tar.gz" })
        .tempfile_in(parent)
        .map_err(io_error)?
        .into_temp_path();
    let mut download = crate::updates::curl(&pkg.url, LIMIT, "600")?;
    download
        .args(["--max-redirs", "0", "--output"])
        .arg(&payload);
    run(
        download,
        stop,
        610,
        "下载安装包失败，请检查网络和磁盘空间。",
    )?;
    pkg.check(&payload)?;
    #[cfg(target_os = "macos")]
    let payload = prepare(&payload, stop)?;
    #[cfg(windows)]
    verify_windows(&payload, stop)?;
    if stop.load(Ordering::Acquire) {
        return Err("已取消安装".into());
    }
    payload.persist_noclobber(target).map_err(|e| {
        if e.error.kind() == io::ErrorKind::AlreadyExists {
            EXISTS.to_owned()
        } else {
            io_error(e.error)
        }
    })?;
    Ok(pkg.version)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_release_origin_architecture_digest_and_no_overwrite() {
        let temp = tempfile::tempdir().unwrap();
        let target = managed(temp.path());
        let cancel = Cancel::default();
        cancel.store(true, Ordering::Release);
        assert_eq!(install(temp.path(), &cancel).unwrap_err(), "已取消安装");
        assert!(!target.exists());
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"keep").unwrap();
        assert_eq!(
            install(temp.path(), &Cancel::default()).unwrap_err(),
            EXISTS
        );
        let (_, suffix) = platform().unwrap();
        let bytes = |url: &str| {
            serde_json::to_vec(&serde_json::json!({
                "version":"1.6.0","url":url,"sha512":format!("{:x}", Sha512::digest(b"keep"))
            }))
            .unwrap()
        };
        let url = format!("{PACKAGES}1.6.0-12345/{suffix}");
        for invalid in [
            url.replace("googleapis.com", "other.com"),
            url.replace("-12345", "-../"),
            format!("{url}?redirect"),
            url.replace("1.6.0", "1.7.0"),
        ] {
            assert!(Package::parse(&bytes(&invalid), suffix).is_err());
        }
        let pkg = Package::parse(&bytes(&url), suffix).unwrap();
        assert!(pkg.check(&target).is_ok());
        fs::write(&target, b"changed").unwrap();
        assert!(pkg.check(&target).is_err());
    }

    #[test]
    #[ignore = "downloads and verifies the official CLI in an isolated temporary profile"]
    fn verify_google_install_in_temp_profile() {
        let temp = tempfile::tempdir().unwrap();
        install(temp.path(), &Cancel::default()).unwrap();
        let exe = managed(temp.path());
        assert!(exe.is_file());
        assert!(super::super::catalog::validate_path(exe.to_str().unwrap()).is_ok());
        let mut probe = Command::new(&exe);
        probe
            .args(["acp", "--help"])
            .current_dir(temp.path())
            .env_clear()
            .env("HOME", temp.path())
            .env("CFFIXED_USER_HOME", temp.path())
            .env("USERPROFILE", temp.path())
            .env("LOCALAPPDATA", temp.path())
            .env("APPDATA", temp.path())
            .env("TMPDIR", temp.path())
            .env("TEMP", temp.path())
            .env("TMP", temp.path());
        for name in ["SystemRoot", "WINDIR", "PATH"] {
            if let Some(v) = std::env::var_os(name) {
                probe.env(name, v);
            }
        }
        let out =
            run_with_stdout_limit(probe, || false, Some(Duration::from_secs(30)), 65536).unwrap();
        assert!(out.status.success());
        assert!(
            out.stdout
                .windows(3)
                .chain(out.stderr.windows(3))
                .any(|w| w == b"acp")
        );
        assert_eq!(
            install(temp.path(), &Cancel::default()).unwrap_err(),
            EXISTS
        );
    }
}
