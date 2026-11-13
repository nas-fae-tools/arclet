# NAS诊断助手

`UGREEN-NasDiag` 监控并串行分析绿联 NAS 日志包，生成带原文与来源的 HTML 诊断报告。
桌面产品支持 **Windows 10 22H2 / Windows 11 x64**；Linux/macOS 仅支持 Go 分析器开发与测试。

## AI 接手入口

先读开发规范，再按任务选择源码、专题文档和验证范围。

| 入口 | 用途 |
| --- | --- |
| [AGENTS.md](AGENTS.md) | 开发规范、安全边界、模块文档与验证矩阵 |
| [开发指南](docs/DEVELOPMENT.md) | 工具准备、构建、隔离启动、检查与故障处理 |
| [共同维护指南](CONTRIBUTING.md) | 分支、提交、PR、版本与正式发布 |
| [使用指南](docs/USAGE.md) | 安装、监控、诊断、CLI、清理及兼容行为 |

专题文档保留了不同阶段的实现与验收记录，按日期区分历史记录和当前行为；本次改动的验证需重新执行。

## 架构与源码

**WinUI 3/C# 前端 ⇄ UTF-8 JSON 行管道 ⇄ 隐藏的 Go 核心**。前端负责窗口与系统集成，核心负责分析、队列、监控、持久记录和文件操作资格。协议见[核心接入](docs/WINUI_CORE.md#管道协议)，历史与报告归属见[会话规则](docs/WINUI_SESSION.md)。

| 源码入口 | 职责 |
| --- | --- |
| [desktop/Ugreen.Desktop/](desktop/Ugreen.Desktop/) | 当前 WinUI 前端、托盘、快捷键、外观和更新客户端 |
| [desktop/Ugreen.Desktop.Tests/](desktop/Ugreen.Desktop.Tests/) | .NET 隔离检查 |
| [cmd/diag-tools/](cmd/diag-tools/) | Go 核心服务、CLI 与旧版窗口启动入口 |
| [internal/analyzer/](internal/analyzer/) | 分析引擎、内置规则、HTML 报告与回归测试 |
| [internal/monitor/](internal/monitor/) | 配置、处理记录、目录发现、串行队列、重试与清理 |
| [internal/bridge/](internal/bridge/) | 管道请求与事件、任务历史、报告归属和操作保护 |
| [internal/desktop/](internal/desktop/) | 旧 Windigo/Win32 桌面兼容 |
| [internal/updater/](internal/updater/) | 已下载安装包的退出交接与覆盖安装 |
| [installer/](installer/) | 当前用户 Inno Setup 安装包 |
| [scripts/](scripts/) | 环境准备及 CLI、桌面、安装和更新验收 |

统一版本维护在 [internal/buildinfo/version.go](internal/buildinfo/version.go)，发布时同步 [WinUI 项目版本](desktop/Ugreen.Desktop/Ugreen.Desktop.csproj)。工具与依赖版本以项目声明和开发指南为准，不在首页重复维护。

## 最短开发路径

Windows x64：按开发指南安装基础工具后，在仓库根目录执行：

```powershell
git status --short --branch
python scripts/dev.py setup --profile desktop
python scripts/dev.py doctor --profile desktop
python build_release.py --winui --no-deploy
& .\dev-data\winui\app\UGREEN-NasDiag.exe --data-dir "$PWD\dev-data\monitor-dev"
```

开发启动使用独立数据目录；CLI 和旧版入口还需按[隔离说明](docs/DEVELOPMENT.md#隔离启动与数据)设置测试进程的 `APPDATA`。报告仅使用编译进程序的[内置规则](docs/USAGE.md#内置规则)，旧外部自定义规则不再生效。Linux/macOS 使用 `analyzer` 范围，命令见[准备依赖与检查](docs/DEVELOPMENT.md#准备依赖与检查)。

[build_release.py](build_release.py) 是唯一产品构建入口，本地构建不部署或发布：

| 构建选项 | 产物 |
| --- | --- |
| `--winui` | 当前桌面的完整自包含目录 `dev-data/winui/app/` |
| `--installer` | WinUI 安装包 `release/UGREEN-NasDiag-<版本>-Setup.exe` 与 `release/latest.json` |
| 默认构建 | 旧 Windigo 单 EXE `release/UGREEN-NasDiag.exe` |

安装器需准备 `installer` 范围，会清空并重建专用 WinUI 产物目录；配置和诊断数据放在独立目录。运行或复制 WinUI 产物须保留整个自包含目录。

按 [AGENTS.md 的模块矩阵](AGENTS.md#架构与阅读入口)选择验证；完整构建与隔离验收命令见[构建与验证](docs/DEVELOPMENT.md#构建与验证)。CI 见 [windows-ci.yml](.github/workflows/windows-ci.yml)，真实桌面交互按影响单独验收。

## 使用与下载

[最新正式版](https://github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/releases/latest) · [使用指南](docs/USAGE.md) · [导出问题诊断日志](docs/DIAGNOSTIC_LOGS.md)

下载 `UGREEN-NasDiag-<版本>-Setup.exe` 安装；安装包包含所需应用运行时，无需开发工具。
