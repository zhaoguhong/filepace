#[cfg(not(windows))]
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let source = "native/preview/apple.m";
    println!("cargo:rerun-if-changed={source}");
    cc::Build::new()
        .file(source)
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .compile("filepace_media");
    for framework in ["AppKit", "CoreGraphics", "ImageIO", "QuickLookThumbnailing"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}

#[cfg(windows)]
fn main() {
    use std::{env, fs, path::PathBuf, process::Command};

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // GPUI reads the main window icon from resource 1. Embed it in the app
    // itself, so launching a portable copy works just like the installed app.
    println!("cargo:rerun-if-changed=icons/icon.ico");
    // gpui-pre-platform supplies the process manifest via windows-manifest.
    // Keep this .res limited to the icon and version to avoid duplicate RT_MANIFEST.
    println!("cargo:rerun-if-changed=packaging/windows.rc");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    let sdk = env::var_os("WindowsSdkDir")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("ProgramFiles(x86)").expect("Windows SDK"))
                .join(r"Windows Kits\10")
        });
    // Cargo finds MSVC without a developer command prompt. rc.exe may
    // therefore be installed but absent from PATH.
    let compiler = fs::read_dir(sdk.join("bin"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join(r"x64\rc.exe"))
        .filter(|path| path.is_file())
        .max()
        .unwrap_or_else(|| PathBuf::from("rc.exe"));
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("filepace.res");
    let version = format!(
        "{},{},{},0",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH")
    );
    let rc = output.with_extension("rc");
    let resources = include_str!("windows.rc")
        .replace("@VERSION_NUMBERS@", &version)
        .replace("@VERSION@", env!("CARGO_PKG_VERSION"));
    fs::write(&rc, resources).expect("write Filepace resource definitions");
    let status = Command::new(compiler)
        .args(["/nologo", "/fo"])
        .arg(&output)
        .arg(rc)
        .status()
        .expect("Windows SDK resource compiler (rc.exe)");
    assert!(status.success(), "Failed to embed Filepace resources");
    println!("cargo:rustc-link-arg-bin=filepace={}", output.display());
}
