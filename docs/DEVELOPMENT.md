# Rust + Tauri 开发指南

桌面应用和分析器在 Windows x64 上开发与验证。使用稳定 Python 3.15+、Node.js、Rust x64 MSVC 工具链（含 rustfmt、Clippy）、Visual Studio C++ 构建工具和 Windows SDK。Rust 最低版本见 [Cargo.toml](../desktop-tauri/src-tauri/Cargo.toml)。安装包另需 Inno Setup 7.1+。应用运行需要系统 WebView2。

## 准备与构建

在仓库根目录运行：

```powershell
python scripts/dev.py doctor --profile desktop
python scripts/dev.py setup --profile desktop
python build_release.py
& .\desktop-tauri\src-tauri\target\release\nasdiag-tauri.exe --data-dir "$PWD\dev-data\tauri-dev"
```

`doctor` 检查工具，`setup` 依照 Cargo 和 npm 锁文件恢复依赖。统一构建入口先核对 Cargo、Tauri 和 npm 项目版本，打包时提前定位 Inno 编译器。随后准备 Web 资源、恢复 npm CLI，执行 fmt、Rust 测试和 Clippy，最后验证生成程序的版本、渠道及构建提交。Release 使用 ThinLTO 和 8 个代码生成单元，通过 Cargo 的 `trim-paths = "object"` 裁剪编入目标代码的本机源文件路径。Release 构建还会为原生 C 依赖设置 MSVC 的 /pathmap，将断言中的本机用户目录替换为 user。`--tauri` 和 `--no-deploy` 可用于已有构建命令。`CARGO_TARGET_DIR` 可覆盖 Cargo 输出目录。

```powershell
python scripts/dev.py doctor --profile installer
$version = (Get-Content desktop-tauri/src-tauri/tauri.conf.json -Raw | ConvertFrom-Json).version
python build_release.py --installer --release-notes "@docs/releases/v$version.md"
python scripts/verify_tauri_installer.py
```

安装包候选位于 `dev-data/tauri/installer/<版本>/`。可用 `ISCC` 指定 Inno 编译器，用 `NASDIAG_WEBVIEW2_BOOTSTRAP` 指定微软签名的本机引导程序。Beta 构建和导入入口见 [桌面说明](../desktop-tauri/DESKTOP.md#局域网-beta-推送)。

## 回归与隔离

```powershell
python -m pip install -r scripts/requirements-publish.txt
python -m unittest discover -s scripts -p 'test_*.py'
node scripts/verify_tauri_runtime.mjs desktop-tauri/src-tauri/target/release/nasdiag-tauri.exe
node scripts/verify_tauri_report.mjs "C:/隔离样例/report.html"
node scripts/test_cloud_flashing_ui.mjs
```

单个 Beta 构建运行 `python scripts/verify_tauri_installer.py --beta N` 验收。更新交接实测在隔离源码副本中将 `desktop-tauri/src-tauri/assets/release-beta.spki.b64` 设为临时测试公钥，用配套的临时私钥制作两个连续 Beta 构建，分别保留各自的 `nasdiag-tauri.exe` 和 `ugreen-diag-core.exe`。在 Windows 交互桌面运行 `python scripts/verify_tauri_installer.py --beta-handoff <旧构建目录> <新构建目录> <临时私钥文件>`，检查被修改的签名材料、等待退出、覆盖安装和重启。测试使用独立 AppId 和数据目录。

主窗口通过 `initialize`（`defer_documents: true, paged: true`）先取活动任务和最多 50 个历史组，再用返回的游标逐页调用 `history_page`，每次最多 400 条。后续页只补缺失的任务，已收到的更新和移除事件优先。分页启动日志中的「主窗口首批任务已显示」和「主窗口列表已显示」分别记录首批和完整列表的渲染调用完成时间。验收列表时用 `visibleTasks` 核对已加载行，用 `renderedRows` 检查视口附近及保留焦点、菜单或拖动状态的行。

桌面脚本使用独立数据和 WebView2 用户目录，报告脚本使用独立无头 Edge。安装验收使用随机 AppId、测试注册表路径和临时目录。涉及窗口、真实鼠标或显示设置的检查安排在交互式 Windows 桌面；设 `NASDIAG_NATIVE_CLOUD_DRAG_TEST=1` 可在桌面脚本中额外验证主窗口标题栏中部、按钮间隙的拖动，以及云端日志小窗的拖动和标题栏按钮。

在交互式 Windows 桌面设置 `NASDIAG_NATIVE_FILE_DRAG_TEST=1`，再运行同一桌面脚本，只验证任务行原生文件拖出。测试使用独立 Edge 配置和本机回环上传页，移动实际系统鼠标，核对按下、拖动、禁放及允许投放的原生光标，并检查合成包和 TXT 的实际上传字节；运行期间请勿操作鼠标。普通桌面验收另检查任务类型图标、菜单焦点、多选手势及主题移除入口。

默认主题验收需在 Windows 桌面观察首帧、缩放、最小化和托盘恢复。在浅色与深色背景之间移动窗口，核对标题栏的模糊和正文的对比度。WebView2 截图只记录网页层，需另行核对系统合成后的窗口。托盘由主窗口的 `Shell_NotifyIconW` 管理，检查左右键、菜单和唤回时使用隔离实例。

`NASDIAG_NATIVE_THEME_TEST=1` 为同一桌面脚本追加主题原生文件对话框验收。使用新的隔离输出目录，向本次启动的进程发送保存和打开路径，验证制作包内示例可预览导入。默认路径用示例包的隔离副本验证主题预览、应用、替换和恢复。

Windows CI 在 PR 和手动触发时执行 Python 回归和桌面构建。同一 PR 的新提交自动取消旧检查；手动检查各自独立。安装链路变更或手动完整检查额外构建安装包并执行隔离安装。CI 关闭 Cargo 增量编译及 dev、test 的调试符号，减少临时文件和链接开销。本地调试使用项目默认设置。

在 Actions 的 Windows CI 选择 `main` 手动运行完整检查，可为后续 PR 准备 Rust 依赖编译缓存。PR 只恢复缓存，不重复上传；依赖锁文件变化合入后，由 main 检查更新缓存。缓存范围为 Cargo 依赖，应用和安装包按当前提交构建。

成功的 main 手动完整检查还保存当前轮次的安装包、未签名清单及验收程序，保留 7 天；PR 和手动普通检查不提供发布产物。正式发布复用同一 main 提交的成功 CI 当前轮次产物，重新执行隔离安装验收、集中签名及最终附件回读。产物缺失、过期或校验失败时停止发布，不重复编译。独立核对 GitHub 和工具商店，操作见 [正式发布](RELEASING.md)。
