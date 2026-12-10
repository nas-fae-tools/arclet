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

`doctor` 检查工具，`setup` 依照 Cargo 和 npm 锁文件恢复依赖。统一构建入口恢复 npm CLI，执行 fmt、Rust 测试和 Clippy，再验证生成程序的版本、渠道及构建提交。`--tauri` 和 `--no-deploy` 可用于已有构建命令。`CARGO_TARGET_DIR` 可覆盖 Cargo 输出目录。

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
```

更新交接实测可使用同一临时签名密钥制作两个连续 Beta 构建，分别保留各自的 `nasdiag-tauri.exe` 和 `ugreen-diag-core.exe`。在 Windows 交互桌面运行 `python scripts/verify_tauri_installer.py --beta-handoff <旧构建目录> <新构建目录> <临时私钥文件>`，检查被修改的签名材料、等待退出、覆盖安装和重启。测试使用独立 AppId 和数据目录。

桌面脚本使用独立数据和 WebView2 用户目录，报告脚本使用独立无头 Edge。安装验收使用随机 AppId、测试注册表路径和临时目录。涉及窗口、真实鼠标或显示设置的检查安排在交互式 Windows 桌面。

在交互式桌面运行桌面脚本时，可设置 `NASDIAG_NATIVE_FILE_DRAG_TEST=1` 验证日志拖往独立 Windows 附件区，设置 `NASDIAG_NATIVE_BALL_CLOUD_TEST=1` 验证真实鼠标悬停球体时的动画循环和停止。

Windows CI 在 PR 和手动触发时执行 Python 回归和桌面构建。安装链路变更或手动完整检查额外构建安装包并执行隔离安装。在 Actions 的 Windows CI 选择 `main` 手动运行完整检查，可为后续 PR 准备 Rust 依赖编译缓存。缓存范围为 Cargo 依赖，应用和安装包按当前提交构建。正式发布使用集中签名流程，独立核对 GitHub 和工具商店。发布操作见 [正式发布](RELEASING.md)。
