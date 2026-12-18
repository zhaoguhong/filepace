# Filepace

[English](README.en.md) · [下载](https://github.com/zhaoguhong/filepace/releases/latest) · [使用指南](docs/guide.md) · [从源码运行](#从源码运行)

Filepace 是一款适用于 macOS 和 Windows 的双栏文件管理器。你可以在左栏挑照片，在右栏打开归档目录，按空格预览，再把选中的照片复制过去。两栏各自保留标签页、选区和筛选条件。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/workspace-dark.png">
  <img alt="Filepace 双栏工作区。左栏以缩略图浏览旅行照片，右栏以列表显示工作资料。" src="docs/screenshots/workspace-light.png">
</picture>

## 安装与升级

[**Filepace 0.25.0**](https://github.com/zhaoguhong/filepace/releases/tag/v0.25.0) 可在本机提供[文件夹清理建议](docs/guide.md#在本机查询)。Windows「快速访问」里的文件夹可直接打开或拖入文件。要展开[目录树](docs/guide.md#目录树)，请使用「此电脑」下的驱动器或自定义分组。Mac 的「个人收藏」仍支持展开。

| 下载 | 大小 | 适用设备 |
| --- | ---: | --- |
| [macOS Universal](https://github.com/zhaoguhong/filepace/releases/download/v0.25.0/Filepace_0.25.0_universal.dmg) | 33.3 MB | Apple 芯片和 Intel 处理器均可使用。不确定选哪个时，下载这个版本。 |
| [macOS Apple Silicon](https://github.com/zhaoguhong/filepace/releases/download/v0.25.0/Filepace_0.25.0_aarch64.dmg) | 17.2 MB | 适用于搭载 Apple 芯片的 Mac，例如 M 系列。 |
| [macOS Intel](https://github.com/zhaoguhong/filepace/releases/download/v0.25.0/Filepace_0.25.0_x64.dmg) | 18.5 MB | 适用于搭载 Intel 处理器的 Mac，需 macOS 12 或更高版本和支持 Metal 的显卡。 |
| [Windows x64](https://github.com/zhaoguhong/filepace/releases/download/v0.25.0/Filepace_0.25.0_x64-setup.exe) | 9.8 MB | 适用于 64 位 Windows，需要 Direct3D 11。 |

**Mac**　打开 DMG，将 Filepace 拖入「应用程序」。应用使用本地签名，未经 Apple 公证，系统可能提示无法验证开发者。想下载更小的安装包，可以在苹果菜单 →「关于本机」中查看芯片或处理器。Intel 版已通过 Rosetta 测试，尚未在 Intel Mac 上实测。应用内更新会按当前运行架构下载单独版。要保留通用版，请手动下载 macOS Universal。

**Windows**　运行安装程序，安装到当前用户目录。安装程序没有发布者签名，SmartScreen 可能发出提醒。[安装与卸载](docs/windows-installation.md)

**从 0.20.0 或 0.20.1 升级**　打开「设置 → 更新与关于」，点击「检查更新」。若提示「无法从 GitHub 获取更新信息」，可能是网络连接失败或 GitHub 限流。可直接下载上表中的安装包，手动升级一次。从 0.20.2 起，Filepace 优先读取带签名的更新清单。

**自动更新**　从 0.24.0 起，Filepace 默认在后台下载并[校验更新](docs/guide.md#检查更新)，准备好后再提醒你安装。可在「设置 → 更新与关于」关闭后台下载。

手动安装前，请核对 [SHA-256 校验值](https://github.com/zhaoguhong/filepace/releases/download/v0.25.0/SHA256SUMS.txt)，并等文件任务完成。Mac 上请先退出 Filepace。Windows 安装程序会请求正在运行的 Filepace 正常退出。若旧版开着多个窗口，请按 **Ctrl+Q** 保存工作区并退出，然后点「重试」。

<details>
<summary>从 0.14.0 或候选版升级</summary>

0.14.0 可在应用内确认更新。RC.1 和 RC.2 需手动安装。Windows 正式版会沿用已登记的安装目录，并清理默认位置已登记的 Filepace Native 候选版。

首次启动会尝试导入旧版标签页、收藏、布局和兼容的偏好，保留原始数据。如果已有原生版配置，会保留现有偏好和窗口，将旧窗口存为工作布局。详见[备份和迁移](migration/README.md)。

</details>

## 文件整理与终端

- **框选和整理文件**　从空白处拖动框选多个项目，右键选「用所选项目新建文件夹」，就能把它们一起移入新目录。要给单个文件改名，选中后稍等一下，再点文件名即可。
- **[内置终端](docs/guide.md#终端)**　按 <kbd>Ctrl</kbd> + <kbd>&#96;</kbd> 在当前目录打开终端。每个标签页有独立会话，收起面板后命令继续运行。
- **大目录和小文件复制**　选中大量文件后切换名称排序更快。复制许多小文件时，Filepace 会分批处理，减少等待时间。

## 常用操作

| 操作 | macOS | Windows |
| --- | --- | --- |
| 切换单栏和双栏 | F6 | F6 |
| 在两栏间切换焦点 | Tab | Tab |
| 后退或前进 | 鼠标侧键或 ⌘[、⌘] | 鼠标侧键或 Alt+←、Alt+→ |
| 后台打开文件夹或关闭标签页 | 中键点击 | 中键点击 |
| 切到下一个或上一个标签页 | Control+Tab 或 Control+Shift+Tab | Ctrl+Tab 或 Ctrl+Shift+Tab |
| 预览文件 | 空格 | 空格 |
| 筛选当前列表 | `/` | `/` |
| 搜索当前目录及子目录 | ⌘F | Ctrl+F |
| 打开选中项 | ⌘O 或 ⌘↓ | Enter |
| 重命名或批量改名 | Return 或 F2 | F2 |
| 查找操作和快捷键 | ⌘K | Ctrl+K |
| [显示或收起内置终端](docs/guide.md#终端) | <kbd>Ctrl</kbd> + <kbd>&#96;</kbd> | <kbd>Ctrl</kbd> + <kbd>&#96;</kbd> |
| 打开文件助手 | ⌘J | Ctrl+J |

**在 Filepace 的目录列、分栏和窗口之间拖放默认移动。** 要复制，请在松开鼠标时按住 macOS 的 Option 或 Windows 的 Ctrl。从其他应用拖入目录默认复制。

- **对比目录**　先看两栏的差异，必要时逐字节核对同名文件。选中要复制的项目，检查方向后确认。同名子目录只比较当前层。
- **整理文件**　用编号、前后缀或查找替换批量改名，提交前查看完整清单。文件任务支持处理重名冲突，可撤销最近一次符合条件的移动或改名。
- **检查空间**　右键侧栏磁盘可做目录分析或智能诊断。用矩形树图找大文件，按大小和 SHA-256 筛出重复文件，再逐字节复核。分析过程不会删除文件。
- **展开目录树**　点侧栏箭头查看子文件夹，点名称进入目录。拖动文件到子文件夹，停留片刻可继续展开。
- **浏览系统位置**　Mac 保留访达的个人收藏和 iCloud。Windows 可以在 Filepace 里打开「主页」和「此电脑」，查看最近文件、快速访问和磁盘空间。云盘只显示可用的同步目录。
- **预览文件**　查看图片、PDF、Markdown、表格、演示文稿和 ZIP 清单。支持快捷翻页和多选预览。

[文件任务与恢复](docs/guide.md#文件任务与恢复) · [侧栏、收藏与标签](docs/guide.md#侧栏收藏与标签) · [视图与文件预览](docs/guide.md#视图与文件预览)

## AI 助手（可选）

文件管理功能可独立使用。需要 AI 时，在「设置 → AI 助手」里检查已安装的命令行工具。Filepace 支持 Codex、Claude Code、Antigravity、DeepSeek Harness 和 ZCode 等 [14 款助手](docs/guide.md#ai-助手)，也可自定义 ACP 程序。ZCode 需要另装第三方适配器。点击「检查连接」可查看工具提供的模型和推理强度选项。登录和额度由对应工具管理。

例如，按 **⌘J / Ctrl+J** 输入“找出上个月修改、超过 100 MiB 的视频”，核对日期、类型和大小后再搜索。选中文件还可以预览改名或分组建议。实际改名和移动都需要确认。

使用 Antigravity 时，打开「设置 → AI 助手 → Antigravity」。如果只装了桌面版，可以在这里确认安装 Google 官方 CLI，再按提示登录。

文件助手默认跟随当前目录，也可以固定在一个文件夹。试着问“磁盘还剩多少空间？”“哪几个文件最大？”或“今天修改了哪些文件？”。按钮显示「本机查询」时，无需登录 AI，问题和结果都留在本机。

想知道哪些文件值得优先整理，可以在「目录分析」里点「交给文件助手」。在「发送范围」核对清单和历史，也可以选附修改时间、文件夹统计、磁盘空间或整个目录的摘要。清单最多列出前 20 项，整个目录的摘要还会统计隐藏项和未选项。Filepace 不附文件正文或完整路径。

第三方工具可能联网、保存记录并消耗额度。ACP 助手可以使用自身的系统权限，请只选择可信的程序。[了解发送范围和权限](docs/guide.md#ai-助手)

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
