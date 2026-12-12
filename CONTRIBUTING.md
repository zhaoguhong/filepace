# Contributing to Filepace

Follow the [setup instructions](README.en.md#run-from-source) to build the Rust workspace. The desktop entry point is `native/main.rs`. Use `native/ui/` for GPUI views, `native/browser.rs` and `native/browser/` for browsing state and directory reads, and `engine/` for file operations.

## Licensing

Submit contributions under the [GNU General Public License, version 3 only](LICENSE) (`GPL-3.0-only`). Keep existing copyright and license notices, including the [notice for earlier MIT code](NOTICE). For new third-party code and assets, identify the source and license and include any required notices.

## Report a problem

Include your operating system, Filepace build or commit, and the steps to reproduce the problem. For a file operation, describe the source and destination folders, how you selected the files, and any keys held during the action. Use sample files and redact personal paths or file contents from screenshots and logs.

## Check a change

From the repository root, run the workspace tests and build the native application.

```sh
cargo test --workspace --locked
cargo build --release --locked --bin filepace
```

For interface changes, run `cargo run --locked --features ui-smoke` in a graphical desktop session. It uses a temporary profile and fixtures, exercises the native window and exits. Review the generated frames in `target/smoke/` on macOS. Keep them out of Git. Check real gestures, input methods and operating-system integrations separately.

For manual tests, point `FILEPACE_DATA_DIR` at a fresh temporary profile and pass a separate temporary folder after `--` to open it. For example, on macOS run the following in a shell.

```sh
work="$(mktemp -d)"
mkdir "$work/files"
FILEPACE_DATA_DIR="$work/profile" cargo run --locked -- "$work/files"
```

On Windows use PowerShell and restore the previous setting after the test.

```powershell
$work = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
$files = New-Item -ItemType Directory -Path (Join-Path $work 'files') -Force
$previous = $env:FILEPACE_DATA_DIR
try {
    $env:FILEPACE_DATA_DIR = Join-Path $work 'profile'
    cargo run --locked -- $files.FullName
} finally {
    $env:FILEPACE_DATA_DIR = $previous
}
```

The profile override isolates native settings and disables system favorites sync. File operations can still affect any folder you open. Use disposable files and compare source and destination contents after every transfer. Exercise both panes, cancellation, conflicts and restart. For drag changes, check moves and modifier-assisted copies within a window, between windows and with Finder or Explorer.

Use `profile-v1.json` for native session fixtures. Check both single-pane and split windows. The [standalone settings exporter](migration/README.md) is separate from the app. Run `cargo test --locked --manifest-path migration/Cargo.toml` when changing it. Launching the exporter accesses the previous installation's WebView data even when `FILEPACE_DATA_DIR` is set.

The application icon source is [icons/icon.svg](icons/icon.svg). Run `cargo run --locked --example icons` on macOS to regenerate the PNG, ICNS and multi-size Windows ICO assets.

## Submit a change

Keep each change focused. Describe the visible behavior and list the platforms and scenarios you tested in the pull request. Distinguish cross-compilation from testing on a running system. Use English Git commit messages, follow [AGENTS.md](AGENTS.md), and record verified scenarios in [docs/scope.md](docs/scope.md). For installer changes, follow the [release checks](docs/releases.md).

## Local macOS replacement

Build and verify the new bundle before closing the installed app. Keep a recoverable backup of the previous app, stage the replacement, and leave application data in place.

After closing Filepace through UI automation, check process termination without querying the closed app's accessibility tree. A stale reference can return Launch Services `-600` (`procNotFound`) and may trigger an “application can no longer be opened” alert. After installation, acquire a fresh app reference using the full installed path. Build and backup copies can share the bundle identifier. Verify that the installed app opens and restores its session.
