# Windows current-user installation

Filepace ships as an x64 NSIS installer. It runs with the rights of the current user. The installed Rust desktop app requires a Direct3D 11 adapter and has no WebView2 dependency. Installation does not download a browser runtime.

## Build the installer

Use the x64 MSVC Rust toolchain, Visual Studio C++ build tools, a Windows SDK with `rc.exe` and `fxc.exe`, and NSIS 3. Run these commands from the repository root in PowerShell.

```powershell
cargo test --workspace --locked
cargo build --locked --release --bin filepace
.\packaging\windows.ps1
```

The script checks the x64 application header and compares the embedded version with `Cargo.toml`. It creates `target\release\bundle\Filepace_<version>_x64-setup.exe` and prints the SHA-256 digest. A native Windows build embeds the Filepace icon and version information. GPUI supplies the process manifest with per-monitor DPI awareness. A cross-platform `cargo check` cannot validate those resources or the release shaders.

## Install and remove

Run the installer normally or pass `/S` for unattended installation. The installer uses `RequestExecutionLevel user` and the current user's shell folders. Close Filepace before replacing or removing it. Use Installed apps to uninstall, or run the installed `uninstall.exe` with `/S`.

| Item | Location |
| --- | --- |
| Executable, uninstaller, `LICENSE.txt` and `NOTICE.txt` | `%LOCALAPPDATA%\Filepace\` |
| Start menu | `Filepace` |
| Uninstall information | `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Filepace` |
| Native profile | `%APPDATA%\app.filepace.native\` |

Stable packages reuse the registered Filepace directory, including custom locations. They wait for the previous executable to close and stage the replacement on the same volume. A registered preview at `%LOCALAPPDATA%\Programs\Filepace` is removed after replacement, including its Filepace Native shortcut and registration. Unrelated files stay in place. The Tauri updater passes `/S /UPDATE` and setup reopens Filepace. Preview packages retain their separate location and registration.

Uninstall removes the installed files and registration, keeping the profile and user files.

## Verification

The manual installer-artifact workflow runs [a smoke test](../packaging/test-windows.ps1) under a temporary standard account on its disposable Windows runner. It compares the installed executable's SHA-256 digest with the Cargo release build, checks the Start menu shortcut, version registration and license files, and opens a native window without a WebView2 child. After closing the app and uninstalling silently, it verifies shortcut and registration removal and checks that the temporary profile and sample file remain. Record actual results in [the platform notes](scope.md).

Before distributing a release, also check these scenarios on real Windows desktops.

1. Install offline with a standard account on a machine without WebView2. Confirm that no UAC prompt appears. Repeat with WebView2 already installed.
2. Open a temporary directory with Chinese characters and spaces in its name. Check keyboard navigation, text composition, Explorer integration and mixed monitor scaling.
3. Copy, move, rename and recycle temporary files. Verify source and destination bytes. Check that access to a restricted directory fails without prompting for elevation.
4. Close the app, reinstall a newer build, and confirm the saved session returns. Uninstall and check that the profile, unrelated files and unrelated installations are intact.
5. Check SmartScreen and publisher signature status separately. The preview packaging script produces unsigned installers.
