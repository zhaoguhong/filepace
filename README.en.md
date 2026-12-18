# Filepace

[简体中文](README.md) · [Downloads](https://github.com/zhaoguhong/filepace/releases/latest) · [User guide](docs/guide.en.md) · [Run from source](#run-from-source)

Filepace is a dual-pane file manager for macOS and Windows. Browse photos on the left, open the archive folder on the right, press Space to preview a photo and copy your picks across. Each pane keeps its own tabs, selection and filters.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/workspace-dark.png">
  <img alt="Filepace with travel photo thumbnails in the left pane and a list of project files on the right." src="docs/screenshots/workspace-light.png">
</picture>

## Install or upgrade

[**Filepace 0.25.0**](https://github.com/zhaoguhong/filepace/releases/tag/v0.25.0) adds [local folder cleanup suggestions](docs/guide.en.md#run-local-queries). On Windows, open folders or drop files directly on Quick Access shortcuts. Expand the [folder tree](docs/guide.en.md#folder-tree) under This PC or in custom groups. Mac favorites still expand. The interface is in Simplified Chinese.

| Download | Size | Compatibility |
| --- | ---: | --- |
| [macOS Universal](https://github.com/zhaoguhong/filepace/releases/download/v0.25.0/Filepace_0.25.0_universal.dmg) | 33.3 MB | Works on Apple silicon and Intel Macs. Choose this if you’re unsure. |
| [macOS Apple Silicon](https://github.com/zhaoguhong/filepace/releases/download/v0.25.0/Filepace_0.25.0_aarch64.dmg) | 17.2 MB | For Macs with Apple silicon, including M-series chips. |
| [macOS Intel](https://github.com/zhaoguhong/filepace/releases/download/v0.25.0/Filepace_0.25.0_x64.dmg) | 18.5 MB | For Intel Macs with macOS 12 or later and a Metal-capable GPU. |
| [Windows x64](https://github.com/zhaoguhong/filepace/releases/download/v0.25.0/Filepace_0.25.0_x64-setup.exe) | 9.8 MB | For 64-bit Windows. Requires Direct3D 11. |

**Mac** Open the DMG and drag Filepace into Applications. The app is signed ad hoc and lacks Apple notarization. Gatekeeper may warn you. For a smaller download, check the chip or processor under Apple menu → About This Mac. The Intel build has been tested under Rosetta. Testing on Intel hardware is still pending. In-app updates use the smaller build for the running architecture. Download Universal manually to keep both architectures.

**Windows** Run the installer for the current user. The installer is unsigned and may trigger a SmartScreen warning. [Install and uninstall](docs/windows-installation.md)

**Upgrading from 0.20.0 or 0.20.1** Choose 设置 → 更新与关于 → 检查更新. A connection failure or API rate limit can prevent these versions from fetching update information. If the check fails, use the installer above for a one-time manual upgrade. Starting with 0.20.2, Filepace checks a signed manifest first.

**Automatic updates** Since 0.24.0, Filepace [downloads and verifies updates](docs/guide.en.md#updates) in the background by default and asks before installation. You can disable automatic downloads in Settings → Updates & About.

Before a manual upgrade, compare the [SHA-256 digests](https://github.com/zhaoguhong/filepace/releases/download/v0.25.0/SHA256SUMS.txt) and finish any file tasks. On Mac, quit Filepace first. Windows setup asks the running app to quit. If an older version has several windows open, press **Ctrl+Q** to save the workspace and quit, then choose Retry.

<details>
<summary>Upgrading from 0.14.0 or a release candidate</summary>

In 0.14.0, confirm the update in the app. RC.1 and RC.2 require a manual install. On Windows the stable installer reuses the registered location and removes the registered default Filepace Native preview.

On first launch, Filepace imports compatible settings, favorites, layouts and tabs without changing the original data. If a native profile already exists, it keeps your preferences and saves previous windows as layouts. See [backup and migration](migration/README.md).

</details>

## Selection, terminal and batch copy

- **Select and organize files.** Drag from empty space to select several items. Right-click to move them into a new folder in one step. To rename one file, select it, pause and click its name again.
- **Work in a [terminal](docs/guide.en.md#terminals).** Press <kbd>Ctrl</kbd> + <kbd>&#96;</kbd> to start a shell in the active folder. Each tab keeps its own session. Commands keep running when you hide the panel.
- **Browse large folders.** Changing the sort order with many items selected is faster. Filepace also batches small file copies.

## Everyday shortcuts

| Action | macOS | Windows |
| --- | --- | --- |
| Toggle split view | F6 | F6 |
| Switch panes | Tab | Tab |
| Go back or forward | Mouse side buttons or Command+[ and Command+] | Mouse side buttons or Alt+← and Alt+→ |
| Open a folder in a background tab or close a tab | Middle-click | Middle-click |
| Next or previous tab | Control+Tab or Control+Shift+Tab | Ctrl+Tab or Ctrl+Shift+Tab |
| Preview files | Space | Space |
| Filter the current list | `/` | `/` |
| Search this folder and its subfolders | Command+F | Ctrl+F |
| Open the selected item | Command+O or Command+↓ | Enter |
| Rename one or more items | Return or F2 | F2 |
| Find a command or shortcut | Command+K | Ctrl+K |
| [Show or hide the built-in terminal](docs/guide.en.md#terminals) | <kbd>Ctrl</kbd> + <kbd>&#96;</kbd> | <kbd>Ctrl</kbd> + <kbd>&#96;</kbd> |
| Open the file assistant | Command+J | Ctrl+J |

**Dragging between Filepace columns, panes and windows moves items by default.** To copy, hold Option on macOS or Ctrl on Windows as you drop. Dropping files into a folder from another application copies them by default.

- **Compare folders.** Inspect differences at the current level and optionally compare matching files byte by byte. Select items and review the copy direction before confirming. Matching subfolders are not compared recursively.
- **Organize files.** Preview a batch rename with numbering, prefixes, suffixes or text replacement. Resolve name conflicts in File Tasks and undo the latest eligible move or rename.
- **Review disk usage.** Right-click a drive in the sidebar to analyze it or run Smart Diagnosis. Find large files in a treemap, group potential duplicates by size and SHA-256, then verify their contents. Analysis leaves your files untouched.
- **Browse the folder tree.** Click an arrow to expand a folder and its name to open it. Pause over a folder while dragging to reveal its children.
- **Find system locations.** On Mac, use Finder favorites and iCloud. On Windows, open Home (主页) and This PC (此电脑) in Filepace to find recent files, pinned folders and drive capacity. Cloud shortcuts lead to available sync folders.
- **Preview files.** Page through images, PDFs, Markdown, spreadsheets, presentations and ZIP listings. Select multiple files to browse just those items.

[File tasks and recovery](docs/guide.en.md#file-tasks-and-recovery) · [Sidebar, favorites and tags](docs/guide.en.md#customize-the-sidebar-and-tags) · [File previews](docs/guide.en.md#icons-and-file-previews)

## Optional AI assistant

All file management features work without an AI account. Filepace supports [14 command-line assistants](docs/guide.en.md#ai-assistant), including Codex, Claude Code, Antigravity, DeepSeek Harness and ZCode, plus a custom ACP program. ZCode requires a separate third-party adapter. Choose 检查连接 under 设置 → AI 助手 to see which models and reasoning levels a tool offers. Each tool manages its own login and usage limits.

For Antigravity, open Settings → AI Assistant → Antigravity. If you only have the desktop app, you can confirm installation of Google's official CLI here, then sign in when prompted.

For example, press **Command+J / Ctrl+J** and ask for “videos larger than 100 MiB modified last month”. Review the dates, type and size filters before running the search. You can also preview a rename or group files by topic. Filepace asks for confirmation before renaming or moving files.

The assistant follows the active folder unless you pin it. Try “How much free space is left?”, “Largest files” or “Files modified today”. When the button reads 本机查询, the query and results stay local and no AI account is needed.

For help deciding what to organize first, choose 交给文件助手 in Directory Analysis. Review the outgoing list and history under 发送范围. You can include modification times, folder counts, disk space or a summary of the whole directory. The list shows at most 20 items. The directory summary also counts hidden and unselected items. Filepace omits file contents and full paths.

External tools may go online, keep logs and use account quota. ACP agents retain their own system permissions. Choose tools you trust. [Review what gets shared](docs/guide.en.md#ai-assistant).

## Run from source

Install rustup to use the toolchain pinned in [rust-toolchain.toml](rust-toolchain.toml). On macOS install Xcode and the Metal tools. On Windows install the MSVC C++ build tools and a Windows SDK that includes `rc.exe` and `fxc.exe`.

Run this command at the repository root. A normal launch uses your local profile and operates on real files.

```sh
cargo run --locked
```

To try sample files first, run `cargo run --locked --features ui-smoke`. It opens a native window with a temporary profile, exercises the interface and exits.

[Development and tests](CONTRIBUTING.md) · [Platform checks and limitations](docs/scope.md) · [Packaging and releases](docs/releases.md)

## License

The native app, file engine and standalone settings exporter use [GPL-3.0-only](LICENSE). Earlier MIT releases retain their original terms. See [NOTICE](NOTICE) for the original copyright and permission notice. Third-party components retain their own licenses.
