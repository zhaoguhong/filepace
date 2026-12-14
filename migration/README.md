# 旧版 Filepace 设置备份工具

此工具把旧版 WebView 中的设置导出到本地 JSON 文件，供你自行备份。请在导出前退出旧版应用。通常无需运行此工具。

0.20.0 正式版首次使用默认配置时，会优先读取本目录的有效 `webview-export-v1.json`，否则尝试从旧版的本地存储副本中读取兼容设置。请在第一次启动正式版之前完成可选导出。之后不会重复导入。使用 `FILEPACE_DATA_DIR` 的测试配置不参与迁移。

旧版窗口、标签页和本地文件标签来自旧配置目录中的独立文件。已有原生版工作区时，原生偏好和窗口优先，旧窗口会保存为布局，收藏按路径去重。已有的原生文件标签库不会被覆盖。部分配色会采用相近的原生主题。自定义命令、诊断程序和未完成的文件任务不会导入。旧文件保持原样。

| 系统 | 原生版数据目录 |
| --- | --- |
| macOS | `~/Library/Application Support/app.filepace.native/` |
| Windows | `%APPDATA%\app.filepace.native\` |

## 导出 WebView 内的设置

旧版的偏好、收藏分组、工作布局、最近目录、搜索条件、置顶标签、存储基线和诊断工具选择保存在 WebView 中。这里的独立小工具沿用旧版正式包的应用标识和页面来源，在原系统账户下读取这些设置。它不调用外部诊断程序，也不导出其他应用的账户信息。只有导出工具使用 Tauri，原生版可独立安装运行。

从仓库根目录构建，使用默认 Cargo 输出目录。macOS 需要 Xcode，Windows 需要 MSVC 构建工具和 WebView2。先关闭旧版，在原来使用 Filepace 的同一系统账户下操作。

```sh
cargo build --locked --release --manifest-path migration/Cargo.toml
```

macOS 必须通过带有旧标识的应用包打开工具，以便访问旧版的 WKWebView 数据。

```sh
bash migration/package-macos.sh
open -n "migration/target/release/Filepace Settings Export.app"
```

Windows 使用 PowerShell 直接打开工具。

```powershell
.\migration\target\release\filepace-export.exe
```

点击「导出到原生版数据目录」。导出结果为 `webview-export-v1.json`，其中含本地路径，请妥善保管。已有同名文件时工具会停止，避免覆盖。

如果提示找不到旧设置，请检查登录账户、旧版正式包是否保存过设置，以及 macOS 启动的是应用包。通过开发服务器运行的旧版与正式包使用不同的页面来源。工具不会读取开发服务器的存储。

## 许可证

旧版设置导出工具与主程序分别构建，同样采用 [GPL-3.0-only](../LICENSE)。macOS 的独立工具包内附许可证和[版权声明](../NOTICE)。单独分发 Windows 工具时，请一并提供这两份文件及此版本的对应源码。

## 测试

导出工具始终访问旧版正式包的存储。单元测试使用样例数据，不会打开旧版存储。

```sh
cargo test --locked --manifest-path migration/Cargo.toml
```
