# Native desktop verification

## Filepace 0.24.0 · update preferences and platform navigation · 2026-12-18

On Apple Silicon, 293 workspace tests passed with 8 skipped. The locked release build and Clippy with the graphical harness passed. Tests covered existing update opt-outs, cancellation, shared verified files, retry delays, replacing superseded downloads and the classic Windows layout with tags and a custom group. The Explorer window fixture exercised Home, drive disclosure independent of navigation, the This PC overview and both disk tools.

## Desktop CI · 2026-12-18

Two runs of [the same commit](https://github.com/zhaoguhong/filepace/commit/3c2c4b3304cf1801e8b6599a8938b8b18cc817b0) ran concurrently and passed. All four jobs restored their caches and passed both exporter tests. Both Mac hosts built all three disk images. Update signing was disabled.

| Workflow | Mac host and workspace tests passed | Windows x64 workspace tests passed | Elapsed |
| --- | --- | ---: | ---: |
| [Push](https://github.com/zhaoguhong/filepace/actions/runs/50229349619) | Intel · 288 | 258 | 10m 37s |
| [Installer verification](https://github.com/zhaoguhong/filepace/actions/runs/50229364717) | Apple Silicon · 288 | 258 | 7m 45s |

- **Runner availability.** Five of the 28 main branch pushes from 0.20.0 RC.1 through the 0.23.0 documentation update failed. GitHub could not assign a Mac runner on [December 14](https://github.com/zhaoguhong/filepace/actions/runs/49274742172), [December 15](https://github.com/zhaoguhong/filepace/actions/runs/49506411176) and [December 17](https://github.com/zhaoguhong/filepace/actions/runs/50106975945). The other failures occurred during [Windows tests](https://github.com/zhaoguhong/filepace/actions/runs/48968341447) and [Universal disk image packaging](https://github.com/zhaoguhong/filepace/actions/runs/50017095705). The old packaging log did not identify the failing command.
- **Workflow checks.** Replaying those 28 change sets against the push filter excluded six documentation-only changes and kept all 22 others. Checked runner selection, concurrency and signing conditions with the GitHub Actions parser and evaluator. Verified that manual runs and explicit retries keep separate concurrency groups. Both actionlint and ShellCheck passed.
- **Image capacity.** With diagnostics enabled, [Intel](https://github.com/zhaoguhong/filepace/actions/runs/50228112155/job/154911404329) and [Apple Silicon](https://github.com/zhaoguhong/filepace/actions/runs/50228154849/job/154911549552) both reported insufficient space while copying the Universal executable into the image. On a host with 311 GiB free, a 79 MiB test image reproduced that error. Reserving 64 MiB above the payload fixed both builds. The downloaded Universal DMG compressed to 31.7 MiB and had 63.3 MiB free on a 143 MiB volume.
- **Packaging failures.** Nine local fault-injection tests covered transient creation and detachment failures, a partial image, persistent contention, denied creation, failed verification, failed mounting, an invalid signature and a notice mismatch. Only transient busy errors recovered. Failed checks preserved the existing app and left no test image mounted.
- **Installers.** Launched temporary copies of the local Mac builds twelve times on Apple Silicon, including Intel slices under Rosetta. Verified the Windows sidebar, PDF preview and standard-user install, upgrade, launch and uninstall. Checked the downloaded artifact names, archive digests, source tree, Windows executable and Mac disk images against the build logs and commit.

## Filepace 0.23.0 release · 2026-12-18

[Desktop checks and installers](https://github.com/zhaoguhong/filepace/actions/runs/50218811291) built [the tagged commit](https://github.com/zhaoguhong/filepace/commit/804f411b402b80edbfa01ac04cb5da06ac0a5011). macOS passed 288 workspace tests with 8 skipped, Windows passed 258 with 7 skipped, and both platforms passed the two exporter tests. Both jobs verified a fresh Google CLI installation and ACP help without authorization. The Windows job checked native sidebar discovery, exercised Home, This PC and directory tree interactions with temporary data, and tested installation, launch, upgrade and removal under a standard account.

- **Windows exit.** On a Windows runner using software rendering, the process could exit abnormally after showing PDF thumbnails. Initializing WinRT on the UI thread alone did not resolve the issue. After activating the Windows PDF component before creating the Direct3D window, Filepace passed [24 consecutive launches and exits](https://github.com/zhaoguhong/filepace/actions/runs/50218214942) with the same application code as the release. The run cycled eight times through PDF thumbnails and two-page previews, tree transfers and Explorer navigation. The release job repeated each scenario. The installed app also exited cleanly after browsing a folder containing a PDF and preserved its bytes.
- **Publisher checks.** Windows used WinVerifyTrust and required both the common name and the organization on the verified leaf certificate to match Google LLC. Tests rejected a malformed executable and a non-Google program. The genuine download passed the digest, publisher and ACP checks.
- **Additional UI checks.** On macOS a temporary copy of the graphical harness resized the sidebar, delivered an external drop event to a nested folder and compared both copies byte by byte. Reordered, hid and restored iCloud and checked that rename and delete controls were absent. Ran the simulated Explorer pages in a dark 780 × 620 window. Tested the back control, Alt+Left and Esc.
- **Restore and refresh.** An isolated macOS test persisted 17 expanded roots and 17 subfolders, reloaded them, toggled hidden folders and watched an external create and a cross-root rename. Verified the bytes in both destination folders and the absence of the original entry. Collapsing and reopening the group picked up another rename.
- **Assistant connection.** In a disposable Mac profile the settings panel recognized a signed Google CLI in the managed path, offered sign-in and connection checks, and opened the chosen default from Command-J without changing the active folder. A probe in a separate empty home returned the expected sign-in prompt. The tests did not authorize an account.
- **Packages.** Matched the Windows installer, Mac images, legacy app and source checksums to the build logs. Mounted all three disk images read-only and checked the app signatures, architectures, executable sections, notices, metadata and legacy archive. Launched temporary copies twelve times on Apple Silicon, including Intel slices under Rosetta, with clean, old single-pane and split sessions. Checked the x64 installer and embedded executable, versions and notices. Compared the public archive to the tagged tree and the separately built and tested source archive.
- **Updates.** Verified all 16 [published assets](https://github.com/zhaoguhong/filepace/releases/tag/v0.23.0), 415 third-party package versions, native signatures, legacy signatures and both latest feeds. The updater downloaded and verified all three platform packages without starting installation. Repeated the unauthenticated GitHub request on macOS with the 0.20.1 client settings. The 0.20.0 and 0.20.1 update code selected and verified all three installers from that response, including Windows x64. Checked that the previous release and tag were unchanged.

## Filepace 0.23.0 · sidebar, folder tree and Antigravity · 2026-12-18

On macOS 15.6.1, the native Apple Silicon debug tests and Intel release tests under Rosetta each passed 288 workspace tests with eight opt-in tests skipped. Both standalone exporter tests passed. The optimized Apple Silicon build, both formatting checks, workflow lint and Clippy with UI smoke support on macOS and the Windows GNU cross-target passed. The native UI harness ran on Apple Silicon and under Rosetta with disposable profiles.

- **Sidebar.** Kept Finder shortcuts, restored a hidden group, reordered custom and built-in sections, and checked that saved pins and custom groups survive a restart. Tested a simulated Explorer inventory with and without Gallery and WSL, redirected known-folder fallback, hidden cloud paths, recent file selection, returning from This PC, opening drives, and launching analysis and diagnosis for two different temporary roots.
- **Directory tree.** Expanded a bookmark without navigating, dragged a file over a child until it opened and dropped into a deeper folder. Checked destination bytes, source removal, the other pane’s selection and contents, and creation of a new folder under the clicked child. Tested navigation, automatic following, disabling the tree, manual state on restart, a target past the first 48 folders and exclusion of a symlink loop.
- **Antigravity.** Confirmed the desktop-only setup screen and cancellation before download. Tested a real Google CLI download in a disposable profile, SHA-512, Apple signature, ACP help, refusal to overwrite the binary and an isolated unauthenticated ACP handshake. A simulated ACP agent exercised browser sign-in requests, discovery, model choice and two follow-up requests. No personal account authorization or paid model call was performed.

## Filepace 0.22.0 release · 2026-12-18

[Desktop checks and installers](https://github.com/zhaoguhong/filepace/actions/runs/50114770738) built [the release commit](https://github.com/zhaoguhong/filepace/commit/d234ebc99af2f3f1449e88d1525923ed55fdece9). macOS passed 281 workspace tests with seven skipped. Windows passed 250 with five skipped. Both exporter tests passed on each platform. The Mac job built from the source archive. The installer, legacy app archive and source hashes matched the build logs. The public source tree matched the tag and the tree used for the offline release build.

- **Windows.** Earlier installer checks sometimes sent clicks before a folder was saved. The test now waits for the initial folder to be saved after a resize and checks each navigation separately. The release job and a [second Windows job](https://github.com/zhaoguhong/filepace/actions/runs/50115217440/job/154522463962) both verified folder double-click, mouse Back and Forward, upgrade, silent restart, session preservation and uninstall with a standard account. The second workflow's redundant Mac build was stopped after the release workflow succeeded.
- **Intel compatibility.** The local x86_64 release suite passed 281 tests with seven opt-in checks skipped. The x86_64 UI harness passed under Rosetta.
- **Packages.** Mounted the three Mac disk images read-only. Checked signatures, application metadata, bundled notices, architectures, executable sections and the legacy archive. Ran twelve launches from temporary copies on Apple Silicon, including Intel slices under Rosetta, a clean profile, a legacy tab layout and a split session. No physical Intel Mac was used. Checked the Windows installer contents, executable architecture, version and notices.
- **Assistant.** An extra isolated UI run found the test installer in Downloads, selected two images in Pictures and opened the rename preview. Confirmed creation of a ZIP and compared each decompressed entry and each original with the saved bytes.
- **Updates.** Verified all 16 [published assets](https://github.com/zhaoguhong/filepace/releases/tag/v0.22.0), 415 third-party package versions, native signatures, legacy signatures and both latest feeds. The updater downloaded and verified all three platform packages without starting installation. The older 0.20.0 and 0.20.1 selection logic accepted the public API results. Checked that the previous release and tag were unchanged.

## Filepace 0.22.0 · local file assistant · 2026-12-18

On macOS 15.6.1 with Apple Silicon, 281 workspace tests passed and seven opt-in tests were skipped. Both exporter tests passed. Checked formatting, the optimized build, Clippy on macOS and the Windows GNU target, and the native UI harness with temporary data.

- **Local results.** Asked for available space, inspected the used-space bar, reviewed the outgoing summary and confirmed that the mock assistant received a single aggregate line without file entries. Scanned a selected folder and reopened its report. Checked that local questions and results stay out of outgoing history.
- **Scope.** Switched panes, pinned the right folder, focused the other pane, returned without adding a tab and unpinned. In a narrow dark window, selected the two largest files from a result without touching the other pane. Opened today's search in a new tab, selected its results and checked the original tab’s selection.
- **Attachments and actions.** Changed a selection after attaching it, refreshed the stale list and removed it. Changed the selection during ZIP review and checked that no archive was created. Tests also covered changes outside the 20-item sample and resetting per-row and volume statistics after removing a reference. No live model request was used in these checks.

## Finder sidebar, assistant resizing and project link · 2026-12-18

On Apple Silicon macOS, 277 workspace tests passed with seven opt-in checks skipped. The standalone exporter passed both tests. Formatting, the release build and Clippy passed. Clippy also checked the Windows GNU target, including the UI harness. Verified the local app signature and the app in the read-only disk image.

- **Sidebar.** In the native window with temporary fixtures, checked Personal Favorites, the four iCloud entries, Locations and Tags. Hid and restored the iCloud group and Shared separately, checked the saved visibility and verified that the group has no delete button. Tests covered folder aliases, missing synced folders, duplicate pins, another provider, a legacy group ID and a previously hidden drive. The harness did not open live Finder views or change system favorites.
- **File assistant.** Dragged the left edge in both directions in a docked panel and in a floating panel over a smaller split window. Checked the default width with an older profile and saved and reloaded a different width.
- **About.** Matched the displayed GitHub address to the Git remote and checked the open and copy controls in the native window. The harness did not launch a browser or replace the clipboard for this check.

## File assistant directory and disk space · 2026-12-18

On Apple Silicon macOS, 272 workspace tests passed with seven opt-in checks skipped. Formatting, Clippy and the release build passed. Verified the disk image and checked the app signature in the local bundle and on the mounted image.

- **Disk space.** In a temporary profile, opened the volume summary from the composer, unchecked it, then asked about free space without a file list. The native window showed the active directory and the capacity figures before confirmation. The mock request had one summary line and no file entries. The reply displayed bold text and a list.
- **Folder scope.** Tests covered an empty folder, a recursive summary without file or subfolder names, and rejection of the summary after switching panes or directories. Switching panes invalidated it even when both panes showed the same path.

## Filepace 0.21.0 release · 2026-12-17

The [release workflow](https://github.com/zhaoguhong/filepace/actions/runs/50038724958) built commit `37409d8`. macOS passed 270 workspace tests with seven opt-in checks skipped. Windows passed 242 with five skipped. The separate exporter passed two on each system. GitHub could not assign a Mac on the first attempt. The rerun used the same commit and the original Windows artifact.

- **Installers.** On macOS 15.6.1, mounted all three DMGs read-only and checked signatures, versions, licenses and executable architectures. Native Apple Silicon and Rosetta launches of the matching single-architecture and Universal apps each opened one window with a fresh profile and restored two windows on two further launches. The single-pane and split session data and sample file stayed unchanged. Both Universal slices matched the corresponding signed single-architecture builds section by section. The legacy Mac archive contained the same app files as the Apple Silicon DMG.
- **Memory.** On the same M2 Pro, alternated three launches per build with empty profiles and one small local folder. Four seconds after launch the native process footprint was 44.91–46.53 MB for Apple Silicon and 44.83–45.65 MB for Universal. Under Rosetta the corresponding measurements were 48.64–49.17 MB for Intel and 48.80–49.34 MB for Universal. These idle samples do not measure peak memory or performance on Intel hardware.
- **Windows.** The standard-user job installed over 0.14.0 and RC.2, tested lock protection, silent restart, split sessions and preservation of original data. The installed app opened a folder on double-click, responded to simulated Back and Forward, exited and uninstalled. The unpacked NSIS payload contained the expected x64 executable and license files.
- **Storage and ACP.** In a separate temporary harness, a read-only mounted image was skipped during a parent scan and counted when explicitly selected. A local ACP test program received arguments with spaces and Chinese text, changed a model and reasoning level and streamed a response. Filepace refused requests for a terminal, file access and a permission grant. All four opt-in benchmarks passed. On 100,000 temporary local files, the dual-pane model produced its first entries in 7.6–8.0 ms and both complete lists in 249–253 ms across three runs. These timings exclude rendering and cloud locations.
- **Downloads.** All 16 [published assets](https://github.com/zhaoguhong/filepace/releases/tag/v0.21.0) matched the staged files after public download. The 227 archive entries matched the tagged tree and the source archive used for a clean offline build. The license inventory covered 415 third-party package versions across three targets. Checked four native installer signatures, the signed manifest and both legacy signatures. The native updater downloaded and verified each platform installer without launching it. The older 0.20.0 and 0.20.1 checks accepted all three platform downloads through the GitHub API. The previous release assets and notes stayed unchanged.

## Filepace 0.21.0 · assistant, storage and cloud locations · 2026-12-17

Checked the scenarios in [issue #1](https://github.com/zhaoguhong/filepace/issues/1) on an M2 Pro running macOS 15.6.1. The workspace passed 270 tests with seven opt-in checks skipped on each architecture, using the native debug suite and x86_64 release tests under Rosetta. Both release executables built. The standalone exporter passed two tests. Formatting and Clippy passed for the Mac workspace, and Clippy also passed for the Windows GNU target including the graphical harness.

- **File assistant.** In a temporary profile, exercised list and selection attachments, references, direct and recursive counts, disk space, whole-folder analysis, optional subfolder names and the two-step review. Checked the outgoing request against the displayed summary and the original item indices. Cancelling regeneration kept the previous answer. Confirming replaced it. The mock assistant received no full file paths or file bodies. Separate tests cover changed lists, stale selections, truncated samples, links, cancellation and volume boundaries.
- **Storage.** Used the sidebar menu to analyze a temporary volume fixture, checked independent pane state and opened local tools from the assistant. The analysis, duplicate, comparison and archive actions produced drafts. The usage report measures logical lengths. A startup disk scan excludes the alternate Data tree and other mounts.
- **Connections.** Checked the model picker, effort controls, ZCode and custom ACP settings on screen. In isolated temporary environments, DeepSeek Harness 0.3.0-rc.3 returned three model choices and accepted an effort change to off. ZCode 4.0.0 via zcode-acp-server 0.118.1 returned two choices and accepted low in plan mode. Both probes changed models without sending a prompt. Separate fixtures cover npx discovery, argument handling and rejected configuration changes. No paid or signed-in conversations were tested.
- **Cloud storage.** Found the system iCloud Drive root without listing its documents. Temporary folders covered missing roots and duplicate locations. Synthetic online-only and downloading states exercised sidebar and file-list rendering. Live downloads and Windows cloud accounts were not tested.
- **Graphical suite.** Both architectures passed. An initial Rosetta run timed out on the combined icon, HEIC and queue check. An unchanged rerun passed and the captured grid showed both previews. Later tracing showed previously ready thumbnails becoming unavailable during a refresh. The harness now drives layout until all grid previews are ready together and reports each condition. Repeated Rosetta runs passed. The original cause is unconfirmed. Intel hardware and macOS 13.7.8 were not available.

## Universal Mac supplement to 0.20.2 · 2026-12-17

Verified the public Apple Silicon and Intel installers against the release digests and pinned key, combined their executables with `lipo`, and packaged the result with the tagged Mac script. Both slices passed ad hoc signature checks. The downloaded Universal DMG matched the tested file and its [detached signature](https://github.com/zhaoguhong/filepace/actions/runs/50016676314) verified. All 16 GitHub assets matched the checksums or the local checksum file. The original installers and update manifests kept their original identifiers and digests. The four installer links displayed English labels.

On an M2 Pro with macOS 15.6.1, the Universal bundle opened a window natively and under Rosetta. Three alternating native launches per build opened the same temporary folder with fresh profiles. Process physical footprint sampled four seconds after launch was 43.7–44.6 MB for Universal and 43.8–45.1 MB for Apple Silicon. These idle measurements do not cover peak memory or Intel hardware.

## Intel Mac supplement to 0.20.2 · 2026-12-17

The [0.20.2 release](https://github.com/zhaoguhong/filepace/releases/tag/v0.20.2) now includes the Intel DMG and its signature. The published source archive matched tag `684dc0d`. A clean extraction produced the x86_64 release with the locked dependencies and macOS 12.0 deployment target. The existing notices covered all 372 third-party packages, including `core_detect`, `multiversion` and `target-features` listed under Windows in the original inventory.

The [signing job](https://github.com/zhaoguhong/filepace/actions/runs/50011612819) checked the pinned image and the original signed manifest before adding the Intel entries. All 14 asset digests matched. The Apple Silicon and Windows installers, their signatures and the legacy feed retained the original bytes. The Intel download and the native feed verified against the embedded update key through the public download routes. On macOS 15.6.1 under Rosetta, the app copied from the downloaded DMG reopened two temporary windows on both launches. The sample file and profile stayed unchanged.

## Intel Mac packaging · 2026-12-17

On Apple Silicon with macOS 15.6.1, both the native workspace and the x86_64 release tests under Rosetta passed 257 tests with five skipped each. The Intel executable reports a macOS 12.0 deployment target. Both DMGs passed read-only mount, signature and content checks. The Intel app copied from its DMG opened two windows twice from a temporary profile with single-pane and split sessions. The profile and sample file stayed unchanged.

The native graphical suite passed. The first Rosetta run timed out waiting for the app icon, HEIC thumbnail and idle queue. Two unchanged reruns passed, including a captured grid showing both images. The timeout cause remains unknown. Intel hardware, older Metal GPUs and macOS 12 still need hands-on checks.

Local packaging checks used both Mac DMGs, a placeholder Windows installer and a disposable signing key. All three native signatures and the signed manifest verified. The updater selected the matching installer for each target and rejected the other Mac architecture. The legacy manifest retained its Apple Silicon and Windows entries.

## Filepace 0.20.2 release · 2026-12-15

The [release workflow](https://github.com/zhaoguhong/filepace/actions/runs/49504687278) built commit `684dc0d`. The macOS workspace passed 257 tests with five skipped. Windows passed 231 with four skipped. Both platforms passed the two separate exporter tests. Both passed the case-only rename, undo, replacement protection, Unicode batch rename and hidden file checks.

A standard Windows user installed the stable package over 0.14.0 and RC.2. Setup respected a locked executable, removed the registered preview and reopened Filepace for the legacy updater. The split session was imported and the original data remained unchanged. A separate temporary profile recorded the expected folders after a simulated double-click, Back and Forward. Silent reinstallation while running closed Filepace normally, retained the active folder and left the expected executable digest. Uninstall preserved the profile and sample file. Physical mouse input, interactive prompts, older multi-window clients and clipboard exchanges with Explorer remain unverified.

All 12 [published assets](https://github.com/zhaoguhong/filepace/releases/tag/v0.20.2) matched the staged bytes after download. The source archive matched the tagged tree. The Windows payload was x64 and included the license and notices. The Apple Silicon app copied from the release DMG matched the updater archive, passed local code signature checks and opened a native window with a temporary profile.

A local probe used the published release metadata with the 0.20.0 and 0.20.1 selection and signature checks for both installers. A separate test of the new updater fetched the signed manifest through the public latest-download route with API calls disabled, downloaded and authenticated both installers and checked that equal or older releases were ignored. The public legacy manifest and both legacy signatures verified.

## Cross-platform file manager review · 2026-12-15

On macOS, undoing a rename from `Report.txt` to `REPORT.txt` originally failed because both names resolved to the same file. Batch preview also rejected `École.txt` to `école.txt`. After the fixes, tests enumerated the exact names and checked file contents after rename and undo. Substituting another file before undo still blocked the operation and preserved both files.

The macOS graphical test used a disposable profile. Middle-click opened a folder in a background tab and closed a tab without disturbing the selection. With ten tabs in a narrow pane, activating the last tab scrolled it into view. Closing it while the opposite pane was focused preserved that focus. The test also exercised Control+Tab in both directions, Shift selection, paging through 640 images, the shifted punctuation event for hidden files, folder double-clicks, terminals and transfers.

The final workspace run passed 257 tests and skipped five. Tests included a macOS hidden directory flag, visibility under an explicitly opened hidden directory, Explorer-style address strings and padded clipboard data. The optimized macOS build, macOS and Windows GNU cross-target Clippy with the UI harness, and compilation of both NSIS modes passed. The release run above subsequently covered Windows file attributes and silent installation. Physical keyboard layouts and shell clipboard exchanges remain untested.

## Mouse navigation, update checks and Windows setup · 2026-12-15

On Apple Silicon the graphical harness reproduced the missing Back action before the fix. After the fix, simulated side buttons moved one folder per press in the focused tab, stopped at each end of its history and left the other tab and pane selection intact. The Settings dialog blocked navigation. The full graphical suite passed with a temporary profile and screen captures disabled. The thumbnail check drove layout frames while waiting for the last grid image.

The workspace passed 250 tests and skipped five. The release build and Clippy with the UI harness passed on macOS. A disposable key and placeholder installers exercised the release signing script. Local fixtures checked signed discovery for both platforms without the API, downgrade prevention, invalid manifests, fallback, cancellation and HTTP errors including 403. The graphical test checked that manual download was available after a failed check.

Windows GNU cross-target Clippy and NSIS compilation for both installer modes passed locally. The NSIS checks used a placeholder payload. The Windows test script now exercises side buttons and reinstalls over a running app. The release run above subsequently verified the scripted steps. Interactive restart and physical mouse input remain untested.

## Folder double-clicks in 0.20.1 · 2026-12-14

Before the fix, double-clicking the right side of a folder row in the macOS graphical harness left the parent directory open. After the fix, double-clicking outside the name and icon entered the folder in both List and Grid. The harness also verified double-clicking a selected name while rename was pending, dragging a selection rectangle, cancelling with Escape and sorting during a drag. Several runs timed out waiting for the last thumbnail in the 640-image test. Two consecutive runs of the complete suite passed with display sleep inhibited and screen captures disabled.

The macOS workspace run passed 246 tests and skipped five. The release build and Clippy with the UI harness passed, including a Windows GNU cross-target Clippy check. A separate temporary macOS build exercised the Windows click handling branch and verified that a stationary single click on the row selected it. Physical mouse input on Windows remains untested.

In two preliminary Windows builds the dedicated test executable passed the click assertions but returned an error on shutdown. The [release run](https://github.com/zhaoguhong/filepace/actions/runs/49274742385) exercised the installed executable directly. A disposable standard user installed 0.20.1 over 0.14.0 and RC.2. The test dispatched two left mouse presses and releases on the right side of a folder row using Windows messages. Closing the window saved the path of the third child folder. Both the updater-launched process and the manual launch exited with code zero. The Windows workspace passed 220 tests and skipped four.

All ten [published files](https://github.com/zhaoguhong/filepace/releases/tag/v0.20.1) matched the staged bytes. The source archive matched commit `4be650b`. Both macOS bundles matched and the DMG copy opened a window with a temporary profile. The legacy endpoint returned the new manifest and both legacy signatures verified. The anonymous GitHub API quota was exhausted on the test network, so the 0.20.0 updater test used the authenticated latest release response. The original selection and download code selected 0.20.1 for both targets and verified the public installer downloads on macOS.

## Stable upgrade path · 2026-12-14

On Apple Silicon, 246 workspace tests passed and five opt-in tests were skipped. The local release build, macOS and Windows GNU cross-target Clippy with the UI harness, and NSIS compilation of both installer modes passed. Fixtures checked split sessions, active tabs and history, saved layouts, preferences, favorite groups, native profile precedence and non-overwriting tag import. An isolated WebKit SQLite fixture recovered UTF-16 data from the write-ahead log and left both source files unchanged. Update selection tests covered mixed legacy and native downloads with and without a matching signature asset. The graphical run finished with 137 frames, including both terminal scenarios and file operations. Both standalone exporter tests passed.

The [release run](https://github.com/zhaoguhong/filepace/actions/runs/49229917471) passed 220 Windows tests and skipped four. A disposable standard user installed the published 0.14.0 and RC.2 packages together. Locking the old executable blocked replacement. The stable installer then replaced 0.14.0, removed the RC entry, shortcut and executable, and preserved an unrelated file. A second installation using the legacy updater arguments relaunched Filepace and imported a split session without changing the original. Uninstall preserved the temporary profile. The Windows settings reader used a LevelDB fixture. The full update prompt in a running 0.14.0 client and custom install paths were not exercised.

Both macOS distribution formats contained identical signed bundles. The DMG copy opened a native window with a disposable profile. All ten public [0.20.0 assets](https://github.com/zhaoguhong/filepace/releases/tag/v0.20.0) matched the local release files. Both native signatures and both version-bound legacy signatures verified against the existing public key. The legacy latest URL returned the published manifest. Source entries matched commit `1e63855`.

## Release candidate 0.20.0-rc.2 · 2026-12-13

On Apple Silicon, 242 locked workspace tests passed and five opt-in tests were skipped. Formatting checks, the release build and all-target Clippy with `ui-smoke` passed. The graphical run completed with temporary files and a disposable profile, including the terminal, split view, marquee selection and file operations. The [desktop workflow](https://github.com/zhaoguhong/filepace/actions/workflows/desktop.yml) records the separate installer checks for each commit. See [remaining coverage](#remaining-coverage-and-feature-limits) for interactions that still need hands-on testing.

## Directory selection and copy performance · 2026-12-13

On Apple Silicon, the locked workspace run passed 242 tests and skipped five opt-in tests. Formatting, the release build and Clippy for all targets with `ui-smoke` passed on macOS. Windows GNU passed cross-target Clippy only. Tests covered folder-first name reversal with a Shift anchor, filter cancellation, history after a move out and back, mixed and non-Unicode paths, and replacement or removal of the tag catalog. Copy tests rejected a changed source and a modified staging file, then published the unaffected item. A separate test cancelled a partially committed batch and checked its recovery record.

Release probes used temporary directories and profiles. With both panes showing 100,000 entries and all rows selected in one pane, the median time to reverse name order fell from 73.01 ms to 0.018 ms. Handling a rename in an unrelated directory fell from 239.22 ms to 0.013 ms. These timings exclude rendering. Five saved selections retained all 500,000 names, using 8 MB of name data instead of 44 MB of full paths. Both figures exclude container overhead. With 50,000 local tag records, the median for nine successive batches of 96 rows fell from 30.05 ms to 2.94 ms. The visible-row worker releases its decoded catalog after two idle seconds.

In a separate hidden GPUI window, the median over three refreshes with the same selection fell from 391 ms to 337 ms end to end. The main thread spent 43 ms applying the result, down from 130 ms. The small-copy benchmark checked every source and destination byte. A single run with 1,000 selected files took 3.43 s compared with 6.29 s previously. Copying the entire folder took 3.14 s compared with 5.71 s. macOS still syncs every payload before publication, with at most four concurrent flushes. Measurements depend on filesystem caches and system load.

The graphical smoke run completed with 137 captured frames. The previous macOS bundle passed signature and extracted-backup checks. The mounted DMG and the installed app passed verification. Filepace quit normally before the bundle exchange. The restarted process matched the packaged binary, held the original profile lock and populated both panes. The profile hash was unchanged before quit, after quit and after relaunch.

## File operations and platform shortcuts · 2026-12-13

On Apple Silicon, 237 workspace tests passed and five were ignored. Formatting, the release build, macOS Clippy and Windows GNU cross-target Clippy passed. Both macOS scripts compiled. Interactive Finder authorization, the system application picker and Windows shell dialogs were outside the graphical run. Windows still needs a live desktop check.

The native harness used a temporary profile and files. It located P03.txt by typing, cancelled an extension change, checked the inline folder shortcut and the filename stem selection, and verified that the new text file was selected after refresh. The context menu opened one summary for two files and a folder containing another file, with 13 bytes in total. During a file drag the list scrolled down and back up, opened a folder after hovering and restored the previous path on Esc. The source contents were intact and the destination remained empty of the dragged file.

Engine tests verified the actual output path for a numbered copy and a multi-archive extraction. Grouping rejected an existing directory, moved two files into an exclusive new folder, and restored both on one undo. A browser test verified the saved scroll offset and child selection on returning to a parent.

The previous application was archived, extracted and compared. The mounted image and installed signature passed verification. The restarted executable matched the packaged build, opened a visible window at its previous size and acquired the original profile lock. The saved profile was byte-identical across restart.

## Marquee selection · 2026-12-13

On Apple Silicon, 235 workspace tests passed and five were ignored. The release build, formatting and Clippy with the desktop harness passed. Windows GNU passed cross-target Clippy. Windows gestures and drag exchanges with external apps still need hands-on checks.

The macOS graphical harness dispatched mouse events in List, Grid and the current folder in Columns. It verified the live rectangle count, reverse Command toggling, Esc, clearing on a blank click and cancelling across a sort. Crossing the pane divider left the other pane's selection intact and started no file task. The next drag from a name still reached the intended destination and the conflict check preserved both files. A stationary pointer scrolled a 640-image grid in both directions and the selection retained offscreen items.

The mounted disk image and local signature passed verification. The prior app was archived and checked before replacement. The installed executable matched the packaged app, opened a visible window at the saved size and acquired the original workspace lock. The profile was byte-identical across restart.

## Separate creation icons · 2026-12-13

The macOS desktop test opened the folder and file editors directly from their respective toolbar icons and verified the default file name `新建文件.txt`. The toolbar capture showed both icons side by side without text or a dropdown. The workspace tests passed on macOS with 233 passed and five ignored.

## Compact toolbar and inline rename · 2026-12-13

On Apple Silicon, 233 workspace tests passed and five were ignored. Formatting, release build, macOS Clippy and Windows GNU cross-target Clippy passed. Windows gestures still need a live desktop check.

The macOS graphical run used temporary files. It opened the folder editor from New and the file editor from its dropdown, checked that Undo was initially hidden, and verified that double-clicking a selected folder cancelled a pending rename and opened the folder. In column view, two spaced clicks on a name started inline editing. Return and F2 also started editing. The name selection excluded the extension. Esc left the original bytes intact. In icon view, the test replaced a Chinese file stem, committed with Enter, and used the toolbar to undo. The test checked the extension, names and file contents after both operations. The list view test renamed a folder with a child open in another window.

The mounted disk image, local code signature and archived previous application were verified. After installation the new executable matched the verified bundle, opened a visible window at the saved size and acquired the original profile lock. The profile was byte-identical across restart.

## File transfers and workspace restoration · 2026-12-13

On Apple Silicon, 233 workspace tests passed and five were ignored. The release build, formatting, and all-target Clippy checks passed. Clippy ran with and without the graphical harness on macOS and the Windows GNU cross-target. The native graphical run used a disposable profile. Windows hardware, separate physical volumes, a full disk, and a production update installer were outside this run.

- Reopened a full search with 3,000 selected files. No partial list was available to a file operation while results arrived. Removing one file before the next visit left 2,999 selections after the read. A controlled first batch also covered drag payloads and manual reselection.
- Retried a missing folder, then observed a second external write. A pending report location followed a name swap, rejected a deleted target and left an unrelated search subscription intact.
- Replaced a queued creation or compression input and verified that the original and replacement contents survived. Undo restored nested source directory modes after a staged move and a merge. A 64 MiB sparse file with data at both ends occupied 32 KiB before and after copying on this Mac.
- Copied 67 files across a batch boundary and skipped one conflict. A separate partial batch test checked cancellation, retained intent on simulated interruption, and startup reporting without changing either source or a committed destination.
- Simulated a profile write failure and a failed installer handoff. Both left file operations available. A retry saved the final preference. The graphical run checked deferred appearance saves and cancellation of an update with a hidden terminal in another window. A 780 × 500 capture showed both terminal paths in full.
- Verified the mounted disk image, signature and installed executable. The previous application was archived, extracted and compared before replacement. The installed build acquired the original workspace lock and opened a visible window at its saved size. The six-tab profile was byte-identical after launch. The installed window's accessibility tree was unavailable, so individual live tabs were not inspected.

Two ignored release benchmarks ran separately with temporary fixtures. With 100,000 items selected in the other pane, the median model time to activate an empty tab was 1.084 µs across 51 switches, excluding drawing. Copying 60 selected small files took 346 ms at the median of three runs. Single runs for 500 and 1,000 files took 2.78 s and 6.26 s. Each run checked source and destination bytes. Use the optional `run_ui_smoke` workflow input only on runners with a graphical session.

## macOS terminal colors · 2026-12-12

On Apple Silicon, 222 workspace tests passed and four were ignored. With `TERM=dumb` and `NO_COLOR=1` inherited from the launcher, the graphical run showed blue folders for plain `ls` and a colored default login prompt in Tokyo Night. The native PTY regression test checked raw directory color escapes, plain output through `ls | cat`, loading a temporary home’s `.zshenv` and preserving a custom prompt. The signed local bundle matched the verified DMG build. Windows was cross-checked with Clippy only.

## Terminal appearance and file locations · 2026-12-12

On Apple Silicon, 220 workspace tests passed and four were ignored. The graphical smoke run used a temporary profile. It opened Terminal from both Settings and the launch chooser, saved a font, size and Tokyo Night palette, checked the live style against the saved preferences, and verified that the shell PID stayed the same. A Metal capture showed green ANSI output on the dark background. The file, folder and empty-space menus omitted both system location actions. Both remained in the command palette. A verified duplicate was selected in Filepace. Browser tests covered a nested result, a filtered tab, manual cancellation and independent pane focus.

The release build, DMG verification and local signature checks passed. Clippy passed for all targets on macOS and the Windows GNU cross-target with and without `ui-smoke`. Windows was not run on a device.

## Terminal integration · 2026-12-12

On Apple Silicon, the default and `ui-smoke` builds each passed 218 workspace tests (148 app, 43 engine and 27 integration). The full graphical run completed with 125 Metal captures, including 12 terminal views. Formatting and Clippy passed, including all targets in both feature configurations on macOS and the Windows GNU cross-target.

- **Folder selection and settings.** The native window checked both right-click entries on a folder and on empty space. The custom launch confirmation showed the correct program and directory. Changes to defaults and visibility in one window appeared in the other window. A saved single-program preference survived adding another app, switching defaults and reopening the profile. Missing custom apps stayed out of the launcher.
- **Native terminal.** The graphical test ran real shells with isolated startup settings. It combined ordinary keys with simulated IME composition to look up a Chinese filename. It exercised panel resizing, light and dark themes, maximize and restore, hiding a running tab, normal exit, failure and retry after a directory returned. Terminal keystrokes left the file selection and pane layout intact. Two same-named folders in split view returned different file contents. A 780 × 500 window cycled through five sessions and confirmed closing a live tab or window. A quit action from another window found the hidden sessions.
- **Process lifetime.** Tests checked zsh and bash in separate directories, a canceled startup, terminal size and exit status. A 32 KiB write while the foreground program stopped reading allowed immediate resize and shutdown. A separate release-mode probe used an isolated zsh login profile for 12 sessions. Ctrl+C interrupted a foreground task, six explicit exits returned the expected code and six partially typed commands stayed unsubmitted on close. All 12 shells exited and the sample file was unchanged.
- **External launch.** The Mac detected Terminal, iTerm2 and Warp. A temporary receiving app verified the actual Launch Services handoff for a directory containing Chinese text, spaces and shell punctuation. Individual third-party apps, physical input methods and Windows ConPTY still need hands-on testing.
- **Packaging.** Built the Apple Silicon disk image, verified the mounted contents and ad hoc signature, and launched the app twice with a temporary profile containing two windows. Neither launch started a shell. The DMG measured 15,397,572 bytes, up 478,123 bytes from 14,919,449 bytes for a local rebuild of `91f9a69` with the same packaging script.

## Release candidate 0.20.0-rc.1 · 2026-12-12

On Apple Silicon, 210 workspace tests and both standalone exporter tests passed. The graphical smoke run used temporary files and simulated assistant replies. The app copied from the local DMG opened twice with a temporary profile. Both launches restored two windows, four tabs, the active pane and the assistant preferences. The sample files were unchanged.

For results on the exact release commit, see the [desktop workflow](https://github.com/zhaoguhong/filepace/actions/workflows/desktop.yml). The manual installer run includes a Windows standard-user installation, native window launch and uninstall. The table below records the earlier local review.

## Development build review · 2026-12-12

Tested `0.15.0-dev` on Apple Silicon with macOS 15.6.1 and Rust 1.100.1. The table covers this review. The scenarios below also include earlier checks of the native branch. See [remaining platform checks](#remaining-coverage-and-feature-limits) before publishing a stable build.

| Area | Verified locally |
| --- | --- |
| Workspace | 140 application tests, 43 engine unit tests and 27 file operation integration tests passed with both default features and `ui-smoke`. These configurations run substantially the same tests. |
| Optional checks | Three optimized benchmarks, the no-message CLI check and both [standalone exporter](../migration/README.md) tests passed separately. The exporter was never launched against user data. |
| Static checks | Formatting and Clippy passed for the workspace and exporter. Workspace Clippy covered all targets with default features and `ui-smoke` on macOS and the Windows GNU cross-target. |
| Desktop | The full native smoke run completed with 113 Metal captures. Fixtures used temporary files, independent pane selections and simulated assistant replies. |
| Packaging | Built the arm64 release, mounted its DMG read-only, compared the app and license files and verified the ad hoc signature. The extracted app opened twice with a temporary profile. |
| Windows | NSIS 3.13 compiled the per-user installer script with a sample payload and warnings treated as errors. A Windows MSVC build and real installation are still required. |
| Automation | Checked workflow syntax, remote action tags, shell syntax and the source archive layout. The local review does not exercise GitHub-hosted runners or production signing. |

### Regression checks

- **Saved layouts.** Original single-pane and split data now use the same decoder in saved layouts and open windows. The fixture kept the tab order, active tab, history, right pane focus, split ratio, frame and grid size. Loading left the original bytes unchanged. Saving and reopening preserved the decoded layouts.
- **Assistant state.** A draft started before discovery survived connecting. A partially typed `@` reference survived switching away and back. The sender checked the visible list again even for a single item. A tab change triggered a fresh read, so the graphical test waited for the listing to finish before sending. A changed or stale selection still blocked a retry.
- **Update verification.** Tests use a dedicated key for signature checks. They cover platform and asset matching, the native version floor, invalid keys, corruption and replay. The app and the offline signing script now read the same [public key](../packaging/update.pub).
- **Local upgrade.** Verified the signed arm64 bundle against a read-only DMG mount. Two isolated launches opened two windows with a split pane and a legacy single-pane session. Four tab paths, pane focus, assistant settings and sample files were preserved. Verified the extracted backup, waited for normal exit and release of the profile lock, then swapped the staged and installed apps. The new process opened a visible window from the installed path, acquired the original profile lock and left the saved profile byte-for-byte intact at startup.

## Assistant connections and file context

- **Connections.** Fixture executables covered discovery of all 12 products, alternate command names, separate Codex and Claude Code adapters, explicit paths and missing overrides. Protocol tests exercised model selection, streaming, cancellation and denial of file and terminal requests. A separate no-message check opened a temporary read-only thread with the installed Codex CLI and returned nine models. Claude Code reported a logged-in session. Live checks sent no questions or file lists. Other products and generated replies were tested with fixtures.
- **Conversation and file context.** The native window exercised assistant settings, an `@` reference, separate drafts, switching connections, losing and restoring a connection, reopening a conversation, excluding history and regenerating a reply. A stale selection stopped a retry. The report tests checked the information shared from disk usage, duplicate groups and pane comparisons. Returning to a report restored the original results and filters.
- **File operations.** A 126-file fixture kept 20 metadata rows in the request and generated all 126 target names locally. Tests covered changing the selection or sort order, malformed responses, duplicate group membership and restoring the selection after reviewing groups. A simulated folder-picker result opened the group move review. Separate engine tests checked the source and destination contents after a move and rejected a replacement source. The search preview resolved the previous calendar month across a year boundary without running the search. Filter tests included both date endpoints and the strict size threshold.

## Browsing, transfers and recovery

- **Cut, copy and move.** Tests replace a cut source before pasting, after queueing and after a previous paste in another window. They check the bytes at each location. A separate macOS probe used a private named pasteboard in a temporary build. It checked rejected stale and repeated cuts and a regular copy. Same-folder copies of files and folders use exclusive numbered targets. Overlapping source and target trees are rejected.
- **Directories and sessions.** Tests cover a data-ready signal without polling, shared reads, independent sorting and selection, deferring and cancelling Select All, retrying a failed refresh without stale rows, and restoring a cancelled inline filter. A 10,000-change batch and simultaneous name swaps retain the original path mapping. Tests also cover saving while a write is in flight, restoring an off-screen frame, and importing legacy single-pane and split sessions.
- **Two windows.** In a 780 × 500 second window, a simulated drag to a different same-name folder showed its destination. Escape cancelled it. A second drop raised a conflict only in that window. The test skipped the file and checked both copies. A rename and undo in the first window updated the other window’s nested folder, inactive tab and persisted paths without changing either selection. Closing the origin while a reviewed copy awaited a decision transferred the prompt to the remaining window.
- **Task decisions.** The UI compared a 1 KiB source with an 8 KiB target. Escape backed out of a replacement warning and Skip preserved both files. The task reported one skipped item and zero files copied. Tests cover scoped regular-file conflict policies, partial progress, paged errors and a single eligible retry. The UI replaced a destination folder with a new one, checked refusal, restored the original folder and retried one file with a fresh decision.
- **Compare and inspect.** Tests compare equal-length, equal-timestamp files with differing contents, check both endpoints again before copying and protect unrelated files. The UI switched to byte comparison, selected differences, previewed a file, returned to the selection, checked the direction and copied with Keep Both. Duplicate reports cover SHA-256 grouping, optional byte verification, cancellation and read-only review. A simulated 10,000-item Trash listing filtered to 11 entries and selected only the 10 eligible entries.
- **Organize.** The desktop test extracted two ZIPs into a chosen pane and checked their original bytes and both outputs. It found a conflicting rename row, applied a text replacement and reviewed and undid the rename. Other checks cover prefix and suffix rules, extension preservation, stale undo rejection, saved layout and search edits, and retaining saved search fields.
- **Browsing and preview.** The UI navigated a sibling and child column, opened a text excerpt, displayed grid thumbnails, stepped between previews, turned a PDF page and showed a readable error for a large image. Tests cover bounds on decoded images, links, orientation and cache eviction. Further checks cover context menus, command search, Tab and Shift+Tab focus, matching path suffixes, and filenames that differ only by a number or a grapheme.

## Appearance, sidebar and settings

- **Appearance.** In a macOS GPUI window, selected each of the five themes in light and dark modes. Checked the saved preferences, active palette and unchanged file selection for all ten combinations. Changed the theme from a second 780 × 500 window and checked that both windows updated. Reviewed the settings thumbnails at that size. Contrast tests cover text, secondary labels and accent colors.
- **Volumes.** Read the startup disk's capacity on macOS. In a separate test profile with simulated volumes, checked that 384 GB used out of 512 GB filled 75% of the track within one pixel. Hovering showed the path, used space, percentage, available space and total. Checked duplicate names and eject controls. Unit tests cover empty, full and invalid capacity values. Remote volumes skip the capacity lookup.
- **Profiles.** Checked startup with old session files, preferences and an interrupted import. Filepace left them untouched and loaded only its native profile. Tested single-pane and split sessions, and checked that settings no longer offered an import action.
- **Sidebar interactions.** The macOS GPUI fixture used three temporary folders and simulated system pins. A secondary click outlined the requested shortcut. Delete and Space left the file selection untouched. Keyboard activation opened a new tab, and the other-pane command preserved the original selection. The fixture moved a favorite up, dragged it back, moved it between groups, created a destination group, rejected a duplicate name, renamed and reordered the group, cancelled deletion and then confirmed it. Removing a local shortcut left the sample file byte-for-byte intact.
- **System favorites.** Tested local hiding and restoration, manual ordering across a profile reload and reordered system snapshots, return to system order, and returning a grouped pin to Personal Favorites. The fixture cancelled both pin and unpin prompts. A second edit while the unpin prompt was open invalidated the pending change. Dropping a private shortcut outside a bookmark group left it private. No writes to real Finder favorites were requested by these tests.

## File icons and previews

- **Browsing.** Checked PNG, JPEG, HEIC, SVG and PDF thumbnails in Grid, List, compact rows, Columns and search. Resized the grid with the footer and keyboard, saved the per-tab size and retained selection. Turned content thumbnails off and on. Checked application icons against two distinct system applications. A temporary app bundle showed metadata on Space and its contents through the package command.
- **Cache and refresh.** The window test jumped between distant rows in a 640-image folder, checked the last image by pixel color, switched to List, replaced the image at the same path, refreshed and checked the new color. It verified that the other images were not all loaded. The per-window cache reserves up to 24 MiB for decoded thumbnails and 512 entries. That budget excludes the full preview, active decoders and GPU resources.
- **Reading.** Switched Markdown, CSV and JSON between display and source. Exercised long-document scrolling, reset on source change, DOCX text, separate XLSX worksheets and ordered PPTX text. Tests cover decoding, truncation, external references, links and read-only handling. Space showed the correct PDF page count. Tested fit, width, zoom, rapid reversal during a pending page turn, page rotation and a sparse 40 MiB PDF. Checked JPEG orientation, a padded 16 MiB image, alpha and invalid inputs.
- **Limits.** Image and PDF file size limits are 256 MiB and 512 MiB on macOS and 64 MiB each on Windows. Additional dimension, format and decoding limits apply. The text sample is at most 64 KiB. Markdown disables raw HTML, external image loading and active links. Office previews extract bounded text and cached values, without reproducing full layouts. At most eight visible worksheets or 40 slides are considered. Tables are limited to 80 rows, 16 columns and 256 characters per cell. Additional formats depend on installed system preview providers. The interactive Quick Look window was not exercised.

## Local measurements

Run `cargo test -p filepace --locked --release benchmark_ -- --ignored --nocapture --test-threads=1`. The directory benchmark creates 100,000 temporary files and checks that both panes share entry objects. Timings exclude fixture setup, thumbnail decoding, drawing and physical input. The first batch is sampled at 5 ms intervals.

| Operation | Pass 1 | Pass 2 | Pass 3 |
| --- | ---: | ---: | ---: |
| First nonempty batch | 6.65 ms | 6.36 ms | 6.31 ms |
| Both panes fully listed | 290.85 ms | 276.08 ms | 266.55 ms |
| Refresh | 299.88 ms | 286.41 ms | 291.19 ms |
| Select all in one pane | 19.02 ms | 18.09 ms | 20.66 ms |

A synthetic drag of 100,000 paths took 5.35–5.55 ms to evaluate a new destination. The next 1,000 updates at that destination took 0.55–0.56 ms in total. This measurement excludes platform drag handling and file transfer. Separate batches of 100, 500 and 1,000 tags took 31.37, 85.50 and 154.18 ms, including local metadata writes. The tests checked the catalog and file contents.

### Earlier instrumented builds

Separate instrumented copies of the native UI used the same disposable data and intervals. Each run entered 30 new folders containing 20 small text files each, waiting 215–367 ms before each navigation. The interval starts at `Action::Go` and ends as the first nonempty pane is constructed. The driver checked readiness about every 4 ms and requested a frame. Physical key presses, rendering completion and display latency are outside the measurement.

| Per independent process | Initial build | Optimized run 1 | Run 2 | Final run |
| --- | ---: | ---: | ---: | ---: |
| Median until pane construction | 91.84 ms | 4.28 ms | 5.23 ms | 5.29 ms |
| P95 until pane construction | 184.25 ms | 6.04 ms | 5.84 ms | 7.80 ms |
| RSS increase after 24 previews | 155.1 MiB | 41.3 MiB | 35.7 MiB | 42.3 MiB |

The optimized runs were taken at three points during UI refinements. Each opened and closed 24 different 1,000 × 800 PNGs, sampled process RSS with `ps` before the first preview and again two seconds after the last close. Initially GPUI retained all 24 cached assets. In the optimized probes none of the weak references to the previous render images could be upgraded after closing. RSS includes allocator, window and graphics resources. It does not isolate the cache or establish a long-term leak. Two separate 300-image runs also ended with zero tracked images still live. In the last run, RSS started at 116.4 MiB and measured 167.4, 167.9 and 171.2 MiB after 100, 200 and 300 images.

## Remaining coverage and feature limits

- macOS uses the legacy CoreServices shared list API. On the test Mac a standalone executable received an empty list, so only a packaged app connects to Finder. Locations filters Finder volume entries by the mounted set. The computer entry browses `/Volumes`. Network opens Finder’s Network application. Other virtual devices and Finder preferences may differ. Live Windows Quick Access and the macOS authorization flow still need hands-on checks.
- Physical cross-window gestures, modifier changes during a drag, exchanges with Finder or Explorer via the general clipboard, cross-volume moves on separate devices, live trash and restore, OS permission prompts and input methods need hands-on checks. The Quick Look entry and custom Windows terminal were not launched during this run. Windows OLE, Shell metadata and PDF tests still need execution on Windows.
- System indexes can return incomplete results. Full Scan stays on the same volume. Searches display at most 10,000 matches. Columns depend on pane width. Folder comparison covers the current level, with optional byte checks for ordinary files. Matching subdirectories are not recursively compared. Copying a selected folder includes its contents. Duplicate candidates use logical file sizes and SHA-256 with optional byte verification. Hard links and shared storage can reduce the space actually recoverable.
- Sidebar tag searches recheck local records and up to 20,000 index candidates. The supplemental check stops after 10,000 immediate children of the current folder or three seconds. Unindexed items outside that folder can be missing. The window test used a local fixture with live index queries disabled.
- No paid prompts were sent. Actual model replies, ACP agent behavior, provider logging and Windows process handling still need live verification. The group destination picker used a simulated result.
- Production-signed updates and the separate Windows settings exporter need further checks. Preview packages use local signing only. See [release checks](releases.md) before distribution.
