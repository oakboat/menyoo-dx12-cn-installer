# Menyoo DX12 中文安装器

使用 Rust + Slint 编写的 Windows x64 图形安装器。按下方步骤编译后，双击 `dist/Menyoo-Installer.exe` 运行。

- 安装模式包括单机修改器、在线合作和完整安装。
- 支持 GitHub 官方直连、`gh-proxy.com/https://github.com/...` 加速下载及本地官方 ZIP。
- 在线下载核对官方文件大小，以及 GitHub API 提供的 SHA-256 摘要。本地 ZIP 校验结构和 x64 DLL。
- 加载方式包括自动选择、`dxgi.dll`、`version.dll` 和 `mods/MenyooDX12.dll`。mods 模式需要运行程序支持模组加载。
- 更新沿用已安装的模式和加载方式。配置、收藏和自定义内容的处理沿用上游安装脚本。
- 操作前备份安装相关文件，执行失败时尝试文件恢复。卸载使用上游脚本备份用户数据。
- 界面及操作状态为中文，详细引擎日志保留上游原文。
- 安装与更新默认勾选“将 Menyoo 菜单语言设为简体中文”。已有安装可选择运行目录后点击“菜单设为中文”，下次启动运行程序后生效。
- 语言设置写入 `menyooStuff/menyooConfig.ini` 的 `[ui] language = zh-CN`，修改前自动保存原配置备份，支持 UTF-8、UTF-16 和常见 ANSI 配置文件。

选择实际运行程序的 EXE 或其目录，目录检测会检查附近 `bin`、`bins` 等位置。如果有多个候选，通过“选择 EXE”指定。首次安装默认单机模式，可自行切换。

日志和下载缓存位于 `%LOCALAPPDATA%/MenyooDX12CnInstaller/`。卸载成功及失败恢复时保留的完整文件副本在其中的 `backups` 下，`files.json` 记录原始路径。完整副本还包含自定义插件、字体及语言文件。

## 编译

需要 Rust MSVC 工具链、Visual Studio C++ 编译工具和 Windows SDK。克隆仓库后，在项目目录的终端运行以下命令。

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\build.ps1
```

脚本支持 PATH 中的 Cargo，也会优先使用本目录 `.tools` 下已有的工具链。编译产物生成于 `dist` 目录。

```powershell
cargo test --locked
```

完整安装维护测试使用临时目录，需要本地官方发布 ZIP。

```powershell
$env:MENYOO_TEST_ZIP = 'D:\Path\Menyoo-DX12-v4.3.0-Windows-x64.zip'
cargo test --locked official_install_update_uninstall -- --ignored --nocapture
```

## 项目与许可

安装器源码以 GPL-3.0-only 提供，Slint 采用 GPLv3 许可选项。完整源码位于本项目目录。

内置的 `vendor/install.ps1` 来自 Menyoo DX12 v4.3.0 时的官方脚本，属于 MIT 开源部分。版权与许可见 `vendor/LICENSE-Menyoo.txt`。该脚本通过 Windows 自带 PowerShell 运行。

核心 DLL 适用上游个人非商业使用许可。安装器运行时下载或由用户导入官方 ZIP。核心文件的再分发、重新打包等要求见上游许可证。

[上游项目](https://github.com/joeplenty/menyoo-dx12) · [Slint 许可](https://slint.dev/license/) · [GPLv3](https://www.gnu.org/licenses/gpl-3.0.html)
