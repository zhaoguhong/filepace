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

Run the installer normally or pass `/S` for unattended installation. The installer uses `RequestExecutionLevel user` and the current user's shell folders. Quit Filepace before uninstalling or replacing a preview with another preview. Use Installed apps to uninstall, or run the installed `uninstall.exe` with `/S`.

| Item | Location |
| --- | --- |
| Executable, uninstaller, `LICENSE.txt` and `NOTICE.txt` | `%LOCALAPPDATA%\Filepace\` |
| Start menu | `Filepace` |
| Uninstall information | `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Filepace` |
| Native profile | `%APPDATA%\app.filepace.native\` |

Stable packages reuse the registered Filepace directory, including custom locations. They wait for the previous executable to close and stage the replacement on the same volume. A registered preview at `%LOCALAPPDATA%\Programs\Filepace` is removed after replacement, including its Filepace Native shortcut and registration. Unrelated files stay in place. The Tauri updater passes `/S /UPDATE` and setup reopens Filepace. Preview packages retain their separate location and registration.

The native app passes `/UPDATE /PASSIVE=<pid>` after the user chooses **Install and restart**. Setup verifies the caller against the registered executable, extracts the replacement, backs up the executable and requests an application-wide exit. Setup waits up to 30 seconds for the old process to exit. If the workspace cannot be saved, a transfer is running or a new terminal needs confirmation, the running program can refuse to quit. Setup never kills it.

The new app signals readiness once all restored windows have entered the UI loop. If it fails to launch or exits before confirmation, setup restores the previous executable and reopens it. If the new process is still running after 45 seconds without confirming readiness, setup leaves the backup in place and displays its location. Close Filepace before recovering that copy. Windows security prompts can still appear.

When launched with `/UPDATE` in interactive mode, setup shows a foreground confirmation before asking the running app to exit. The client tracks the setup process. Cancelling leaves the current workspace open and keeps the verified download available for another attempt. The `/S /UPDATE` flow remains unattended.

During an interactive stable upgrade, setup requests a normal exit from the registered copy and reopens it after successful replacement. Filepace saves the workspace before quitting. If setup reports that Filepace is still in use, finish any file transfers, respond to terminal prompts and choose **Retry**. Versions without support for an application-wide exit request can close automatically with one window. With multiple windows in those versions, press **Ctrl+Q** in Filepace to preserve the whole session, then retry. Setup never forces termination. A silent install stops if the executable remains locked and only restarts Filepace with `/UPDATE`.

Uninstall removes the installed files and registration, keeping the profile and user files.

## Verification

Pushes that build installers and manual installer builds run [a smoke test](../packaging/test-windows.ps1) under a temporary standard account on its disposable Windows runner. It compares the installed executable's SHA-256 digest with the Cargo release build, checks the Start menu shortcut, version registration and license files, and opens a native window without a WebView2 child. It opens a folder containing a valid PDF, resizes the installed window and waits for that folder to appear in the saved session. After exit it checks that the PDF bytes are unchanged. Then it sends a double-click and both mouse side buttons, checking the saved folder after each action. For stable builds it repeats setup while the app is running and checks the saved folder on exit. It also cancels an interactive update, confirms the next attempt and checks the restarted window. The test also rejects a mismatched caller, deploys a test executable that exits before acknowledging startup, verifies rollback and checks a successful passive update. After uninstalling silently, it verifies shortcut and registration removal and checks that the temporary profile and sample file remain. Record actual results in [the platform notes](scope.md).

Before distributing a release, also check these scenarios on real Windows desktops.

1. Install offline with a standard account on a machine without WebView2. Confirm that no UAC prompt appears. Repeat with WebView2 already installed.
2. Open a temporary directory with Chinese characters and spaces in its name. Check keyboard navigation, text composition, Explorer integration and mixed monitor scaling.
3. Copy, move, rename and recycle temporary files. Verify source and destination bytes. Check that access to a restricted directory fails without prompting for elevation.
4. Leave multiple windows open, run the stable installer and check that the saved session returns on restart. Repeat with a running terminal and a file transfer to check exit protection. Uninstall and check that the profile, unrelated files and unrelated installations are intact.
5. Check SmartScreen and publisher signature status separately. The preview packaging script produces unsigned installers.
