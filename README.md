# Menyoo DX12 中文安装器

使用 Rust + Slint 编写的 Windows x64 图形安装器。按下方步骤编译后，双击 `dist/Menyoo-Installer.exe` 运行。

也可以从 [Releases](https://github.com/oakboat/menyoo-dx12-cn-installer/releases) 下载 EXE 或带许可证的 ZIP，校验值见同版本 `SHA256SUMS.txt`。

- 安装模式包括单机修改器、在线合作和完整安装。
- 支持 GitHub 官方直连、安装器内置的公开节点列表加速下载及本地官方 ZIP。默认按内置列表自动尝试节点，也可以在“加速节点”下拉框手动指定节点，所选节点会优先尝试，失败后继续尝试其他节点并回退到官方直连。节点列表根据 `hubporg/ghproxy-next` 公开列表打包，新增或失效的节点需在更新安装器时同步。
- 在线下载核对官方文件大小，以及 GitHub API 提供的 SHA-256 摘要。本地 ZIP 校验结构和 x64 DLL。
- 加载方式包括自动选择、`dxgi.dll`、`version.dll` 和 `mods/MenyooDX12.dll`。mods 模式需要运行程序支持模组加载。
- 更新沿用已安装的模式和加载方式。配置、收藏和自定义内容的处理沿用上游安装脚本。
- 操作前备份安装相关文件，执行失败时尝试文件恢复。卸载使用上游脚本备份用户数据。
- 界面及操作状态为中文，详细引擎日志保留上游原文。
- 安装与更新默认勾选“将 Menyoo 菜单语言设为简体中文”。已有安装可选择运行目录后点击“菜单设为中文”，下次启动运行程序后生效。
- 语言设置写入 `menyooStuff/menyooConfig.ini` 的 `[ui] language = zh-CN`，修改前自动保存原配置备份，支持 UTF-8、UTF-16 和常见 ANSI 配置文件。
- 可选择菜单打开键 `F4`、`F7` 或 `Insert`。默认保留当前配置，新安装采用官方默认 F7。安装 / 更新时可应用所选按键，已有安装也可点击“应用按键”单独修改 `[settings] open_key`，修改前保存 `before-open-key` 配置备份。
- 目录检测显示当前菜单打开键，支持识别官方默认的数值写法 `118` 为 F7。启动器占用 F7 时可选择 F4 或 Insert，退出游戏和启动器后修改，随后重新启动生效。游戏内也可通过 Settings 调整。
- 写入前显示操作预览，包括实际目标、版本、模式、加载文件、脚本处理范围及将备份的现有文件，确认后执行。
- 目录检测显示已安装版本、模式、加载方式、当前菜单语言与中文包状态，操作成功后自动刷新。
- 下载显示速度、剩余大小与预计时间，失败时自动切换公开节点并重试，最多尝试 8 个源。准备和下载阶段可取消，失败后可调整选项并点击重试。
- 自动保存上次目录、下载源、本地 ZIP、安装模式和选项，下次启动恢复并检测目录。
- 检测目标目录中的运行进程和父目录中的启动器，预览中提示配置回写及重启生效。受进程访问权限影响，检测范围会在状态中说明。
- 点击“恢复配置备份”选择 `.bak` 或 `.ini`，确认来源和目标后恢复，恢复前会另存当前配置。支持语言和按键修改备份、之前恢复的备份及卸载备份中的 `menyooConfig.ini`。

选择实际运行程序的 EXE 或其目录，目录检测会检查附近 `bin`、`bins` 等位置。如果有多个候选，通过“选择 EXE”指定。首次安装默认单机模式，可自行切换。

Vodka 选择 `vodka.exe` 所在目录，例如 `D:\vodka`。LARP 选择 `bin\larp.exe` 所在目录，例如 `D:\larp\bin`。识别成功后显示绿色“目录正确”提示及对应的 `menyooStuff` 数据目录。选择上一级目录并成功定位到运行程序时，会显示自动定位说明。手动修改路径后，按回车或点击“检测”重新确认。

日志和下载缓存位于 `%LOCALAPPDATA%/MenyooDX12CnInstaller/`。卸载成功及失败恢复时保留的完整文件副本在其中的 `backups` 下，`files.json` 记录原始路径。完整副本还包含自定义插件、字体及语言文件。

设置保存于同目录的 `settings.json`。菜单语言、按键修改及恢复前的配置备份保存在目标 `menyooStuff` 目录，文件名含 `before-chinese`、`before-open-key` 或 `before-restore`。游戏运行时可能在退出时重新保存配置，建议退出游戏和启动器后修改，随后重新启动生效。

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

## 自动构建与发布

GitHub Actions 在推送 `main`、提交 PR 或手动触发时构建 Windows EXE，运行单元测试与使用官方 ZIP 的隔离安装测试，并上传构建产物。测试仅使用临时目录。

推送与 `Cargo.toml` 版本一致的 `v*` 标签会创建公开 Release，上传独立 EXE、包含许可证与说明的 ZIP 和 SHA-256 校验文件。构建需要 GitHub 托管 Windows runner 和 Actions 的仓库写入权限。

## 项目与许可

安装器源码以 GPL-3.0-only 提供，Slint 采用 GPLv3 许可选项。完整源码位于本项目目录。

内置的 `vendor/install.ps1` 来自 Menyoo DX12 v4.3.0 时的官方脚本，属于 MIT 开源部分。版权与许可见 `vendor/LICENSE-Menyoo.txt`。该脚本通过 Windows 自带 PowerShell 运行。

核心 DLL 适用上游个人非商业使用许可。安装器运行时下载或由用户导入官方 ZIP。核心文件的再分发、重新打包等要求见上游许可证。

[上游项目](https://github.com/joeplenty/menyoo-dx12) · [Slint 许可](https://slint.dev/license/) · [GPLv3](https://www.gnu.org/licenses/gpl-3.0.html)
