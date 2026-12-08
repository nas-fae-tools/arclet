# NAS 诊断助手

NAS 诊断助手监控并串行分析绿联 NAS 日志，生成可离线查看的 HTML 诊断报告。正式桌面版使用 **Rust + Tauri 2**，支持 **Windows 10 22H2 和 Windows 11 x64**。

## 安装与使用

下载 `UGREEN-NasDiag-<版本>-Setup.exe` 即可安装。从 WinUI 覆盖升级时，新版会导入支持的设置、监控目录和处理历史。已升级的用户可在「设置 → 关于与更新」核对更新及恢复 WinUI 数据。正式更新通过工具商店提供，Beta 更新需要在设置中开启。

- [最新正式版](https://github.com/nas-fae-tools/ugreen-nas-diag-tools/releases/latest)
- [桌面使用与迁移](desktop-tauri/DESKTOP.md)
- [导出问题诊断日志](docs/DIAGNOSTIC_LOGS.md)

## 架构与源码

Rust 负责解包、分析、报告、监控、串行任务和文件操作。Tauri 使用系统 WebView2 显示本地 HTML、CSS 和 JavaScript。早期 WinUI 与 Go 实现保留在仓库中，供兼容和迁移验证。

| 源码入口 | 职责 |
| --- | --- |
| [desktop-tauri/src-tauri/src/](desktop-tauri/src-tauri/src/) | Rust 分析、监控、任务、报告和 Windows 集成 |
| [desktop-tauri/frontend/](desktop-tauri/frontend/) | 主窗、设置、悬浮球、云端日志和更新界面 |
| [installer/](installer/) | Windows x64 Inno Setup 安装包 |
| [scripts/](scripts/) | 构建、桌面回归、安装验收和发布 |

## 本地开发

在 Windows x64 上准备稳定版 Rust MSVC 工具链、Visual Studio C++ 构建工具、Node.js 与 Python。打包另需 Inno Setup。使用仓库统一入口构建，并通过独立目录启动：

```powershell
python build_release.py --tauri --no-deploy
& .\desktop-tauri\src-tauri\target\release\nasdiag-tauri.exe --data-dir "$PWD\dev-data\tauri-dev"
```

增加 `--installer` 可生成本地候选，输出到 `dev-data/tauri/installer/<版本>/`。Tauri 版本见 [Cargo.toml](desktop-tauri/src-tauri/Cargo.toml)，打包会核对前端与 Tauri 配置中的版本。

- [Rust 与 Tauri 开发说明](desktop-tauri/README.md)
- [监控与任务](desktop-tauri/MONITORING.md)
- [诊断规则](desktop-tauri/RULES.md)
- [贡献指南](CONTRIBUTING.md)
- [正式发布](docs/RELEASING.md)
