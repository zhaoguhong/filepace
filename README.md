# Filepace

[English](README.en.md) · [下载](https://github.com/zhaoguhong/filepace/releases) · [使用指南](docs/guide.md) · [从源码运行](#从源码运行)

Filepace 是一款适用于 macOS 和 Windows 的双栏文件管理器。你可以在左栏挑照片，在右栏打开归档目录，按空格预览，再把选中的照片复制过去。两栏各自保留标签页、选区和筛选条件。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/workspace-dark.png">
  <img alt="Filepace 双栏工作区。左栏以缩略图浏览旅行照片，右栏以列表显示工作资料。" src="docs/screenshots/workspace-light.png">
</picture>

## 安装与升级

当前分支为 **0.20.0-rc.1 原生候选版**，用 Rust 和 GPUI 构建，运行时无需 WebView。请在 [GitHub Releases](https://github.com/zhaoguhong/filepace/releases) 核对版本和 SHA-256 校验值。若尚无对应平台的原生安装包，可[从源码运行](#从源码运行)。

| 平台 | 安装方式 |
| --- | --- |
| macOS · Apple Silicon | 打开 `_aarch64.dmg`，将 Filepace 拖入「应用程序」。预览包使用本地签名，未经 Apple 公证。 |
| Windows · x64 | 运行 `_x64-setup.exe`，安装到当前用户目录。需要 Direct3D 11。[安装与卸载](docs/windows-installation.md) |

从 [v0.14.0](https://github.com/zhaoguhong/filepace/releases/tag/v0.14.0) 升级时，请先退出旧版。原生版使用独立配置，不会自动导入旧版 WebView 的设置。要保留旧设置的副本，可使用[独立备份工具](migration/README.md)。

## 常用操作

| 操作 | macOS | Windows |
| --- | --- | --- |
| 切换双栏，切换焦点 | F6，Tab | F6，Tab |
| 预览文件 | 空格 | 空格 |
| 筛选当前列表 | `/` | `/` |
| 搜索当前目录及子目录 | ⌘F | Ctrl+F |
| 重命名或批量改名 | F2 | F2 |
| 查找操作和快捷键 | ⌘K | Ctrl+K |
| 打开文件助手 | ⌘J | Ctrl+J |

**在 Filepace 的目录列、分栏和窗口之间拖放默认移动。** 要复制，请在松开鼠标时按住 macOS 的 Option 或 Windows 的 Ctrl。从其他应用拖入目录默认复制。

- **对比目录**　先看两栏的差异，必要时逐字节核对同名文件。选中要复制的项目，检查方向后确认。同名子目录只比较当前层。
- **整理文件**　用编号、前后缀或查找替换批量改名，提交前查看完整清单。文件任务支持处理重名冲突，可撤销最近一次符合条件的移动或改名。
- **检查空间**　用矩形树图找大文件，按大小和 SHA-256 筛出重复文件，再逐字节复核。分析过程不会删除文件。
- **预览文件**　查看图片、PDF、Markdown、表格、演示文稿和 ZIP 清单。支持快捷翻页和多选预览。

[文件任务与恢复](docs/guide.md#文件任务与恢复) · [侧栏、收藏与标签](docs/guide.md#侧栏收藏与标签) · [视图与文件预览](docs/guide.md#视图与文件预览)

## AI 助手（可选）

文件管理功能可独立使用。需要 AI 时，在「设置 → AI 助手」里检查已安装的命令行工具。Filepace 可检测 Codex、Claude Code、Gemini CLI、OpenCode 等 [12 款助手](docs/guide.md#ai-助手)。登录、可选模型和额度由对应工具管理。

例如，按 **⌘J / Ctrl+J** 输入“找出上个月修改、超过 100 MiB 的视频”，核对日期、类型和大小后再搜索。选中文件还可以预览改名或分组建议。实际改名和移动都需要确认。

发送前点「发送范围」查看清单和历史。每次附上选区时，最多列出前 20 项的名称和属性，不附文件正文或完整路径。第三方工具可能联网、保存记录并消耗额度。[了解发送范围和权限](docs/guide.md#ai-助手)

## 从源码运行

安装 rustup，仓库用 [rust-toolchain.toml](rust-toolchain.toml) 指定工具链。macOS 需要 Xcode 和 Metal 工具。Windows 需要 MSVC C++ 构建工具和包含 `rc.exe`、`fxc.exe` 的 Windows SDK。

在仓库根目录执行以下命令。普通启动会使用本机配置，文件操作会直接影响磁盘上的文件。

```sh
cargo run --locked
```

想先试用示例文件，可以运行 `cargo run --locked --features ui-smoke`。它会用临时配置打开窗口，自动演示并检查操作，然后退出。

[开发与测试](CONTRIBUTING.md) · [平台验证与已知限制](docs/scope.md) · [打包与发布](docs/releases.md)

## 许可证

原生应用、文件引擎和独立设置导出工具采用 [GPL-3.0-only](LICENSE)。此前按 MIT 许可证发布的版本保留原有授权，原版权与许可声明见 [NOTICE](NOTICE)。第三方组件沿用各自的许可证。
