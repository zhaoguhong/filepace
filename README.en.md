# Filepace

[简体中文](README.md) · [Downloads](https://github.com/zhaoguhong/filepace/releases) · [User guide](docs/guide.en.md) · [Run from source](#run-from-source)

Filepace is a dual-pane file manager for macOS and Windows. Browse photos on the left, open the archive folder on the right, press Space to preview a photo and copy your picks across. Each pane keeps its own tabs, selection and filters.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/workspace-dark.png">
  <img alt="Filepace with travel photo thumbnails in the left pane and a list of project files on the right." src="docs/screenshots/workspace-light.png">
</picture>

## Install or upgrade

This branch contains the **0.20.0-rc.1 native release candidate**. The Rust and GPUI desktop app runs without a WebView. Check the version and SHA-256 digest on [GitHub Releases](https://github.com/zhaoguhong/filepace/releases). If your platform has no native installer yet, [run from source](#run-from-source). The current interface is in Simplified Chinese.

| Platform | Installation |
| --- | --- |
| macOS · Apple Silicon | Open the file ending in `_aarch64.dmg` and drag Filepace into Applications. Preview builds use an ad hoc signature and lack Apple notarization. |
| Windows · x64 | Run the file ending in `_x64-setup.exe` to install for the current user. Direct3D 11 is required. [Install and uninstall](docs/windows-installation.md) |

Quit [v0.14.0](https://github.com/zhaoguhong/filepace/releases/tag/v0.14.0) before upgrading. The native app uses a separate profile and does not import WebView settings. The optional [standalone exporter](migration/README.md) can save a backup of your previous settings.

## Everyday shortcuts

| Action | macOS | Windows |
| --- | --- | --- |
| Toggle split view, switch panes | F6, Tab | F6, Tab |
| Preview files | Space | Space |
| Filter the current list | `/` | `/` |
| Search this folder and its subfolders | Command+F | Ctrl+F |
| Rename one or more items | F2 | F2 |
| Find a command or shortcut | Command+K | Ctrl+K |
| Open the file assistant | Command+J | Ctrl+J |

**Dragging between Filepace columns, panes and windows moves items by default.** To copy, hold Option on macOS or Ctrl on Windows as you drop. Dropping files into a folder from another application copies them by default.

- **Compare folders.** Inspect differences at the current level and optionally compare matching files byte by byte. Select items and review the copy direction before confirming. Matching subfolders are not compared recursively.
- **Organize files.** Preview a batch rename with numbering, prefixes, suffixes or text replacement. Resolve name conflicts in File Tasks and undo the latest eligible move or rename.
- **Review disk usage.** Find large files in a treemap, group potential duplicates by size and SHA-256, then verify their contents. Analysis leaves your files untouched.
- **Preview files.** Page through images, PDFs, Markdown, spreadsheets, presentations and ZIP listings. Select multiple files to browse just those items.

[File tasks and recovery](docs/guide.en.md#file-tasks-and-recovery) · [Sidebar, favorites and tags](docs/guide.en.md#customize-the-sidebar-and-tags) · [File previews](docs/guide.en.md#icons-and-file-previews)

## Optional AI assistant

All file management features work without an AI account. Filepace can detect [12 command-line assistants](docs/guide.en.md#ai-assistant), including Codex, Claude Code, Gemini CLI and OpenCode. Check your installed tools under 设置 → AI 助手. Each tool manages its own login, models and usage limits.

For example, press **Command+J / Ctrl+J** and ask for “videos larger than 100 MiB modified last month”. Review the dates, type and size filters before running the search. You can also preview a rename or group files by topic. Filepace asks for confirmation before renaming or moving files.

Review the outgoing list and history under 发送范围. Each attached selection includes names and attributes for up to the first 20 items. Filepace omits file contents and full paths. External tools may go online, keep logs and use account quota. [Review what gets shared](docs/guide.en.md#ai-assistant).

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
