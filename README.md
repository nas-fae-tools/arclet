# UGREEN NAS 诊断工具

`ugreen-NAS-Diag-Tools` 将诊断包监控和日志分析合并为一个 Go 程序，统一版本从 **1.0.0** 开始。
Windows 10/11 x64 用户只需一个 EXE，无需安装 Python、tkinter 或 WebView2。
窗口采用 Windigo v0.2.7 和 Windows 原生控件；分析任务直接在当前进程内执行。

## 使用

启动 `release\ugreen-NAS-Diag-Tools.exe`：

- 选择日志包或已解压目录，输出自包含 HTML 报告；日志包支持 `.tgz`、`.tgz*.temp` 和 `.tar.gz`。
- 把 `.tgz` / `.tgz*.temp` 拖入窗口可手动重复分析，不受启动时间和已处理记录限制。
- 添加监控文件夹后递归扫描，只处理启动后新建且不小于 1 KB 的目标包，排除监控根目录下的 `Temp`。
- 分析任务串行执行；普通失败间隔 60 秒重试，最多重试 3 次。损坏、不完整包告警后跳过，不重试。
- 支持托盘、关闭后隐藏、最近结果、全局快捷键、自启、自动及手动清理，以及报告/文件夹打开方式。
- 不完整包通过任务栏闪烁、橙色托盘和 Windows 气泡提醒，不唤起主窗口；告警 120 秒后自动恢复。
- 新安装默认关闭自启、快捷键和自动清理。清理保留源包及作为输入的已解压日志目录，跳过分析中、排队中和待重试任务的目录；手动清理先确认。

分析器保留原有规则、诊断算法和报告布局：异常关机/开关机时间线、pstore 复位原因、HDD/NVMe SMART、盘位映射、LVM 卷组/存储空间映射、应用版本及系统/应用日志规则。

默认报告路径是 `<实际输出目录>\report\report.html`：压缩包使用其旁的同名目录，已解压目录使用自身；命令行 `-o` 可以指定报告输出位置。
窗口右侧的“?”打开可选择、可复制的帮助说明。

## 命令行

```powershell
.\release\ugreen-NAS-Diag-Tools.exe -version
.\release\ugreen-NAS-Diag-Tools.exe -d "D:\诊断包\NAS 日志.tgz" -open
.\release\ugreen-NAS-Diag-Tools.exe -d "D:\已解压 日志" -o "D:\分析结果" -n 500 -clean-gz
.\release\ugreen-NAS-Diag-Tools.exe --silent
```

| 参数 | 行为 |
|---|---|
| `-d` | 分析目录或压缩包；无分析参数时启动窗口 |
| `-o` | 报告输出目录；压缩包同时解压到该目录 |
| `-n` | 每条规则最大展开条目数，默认 500 |
| `-clean-gz` | 删除本次创建的 gzip 明文副本，保留原压缩日志和原有明文 |
| `-open` | 成功后通过系统默认浏览器打开报告 |
| `-version` | 输出统一版本和构建日期 |
| `--silent` / `-s` | 静默启动窗口，仅显示托盘 |

退出码：成功/帮助 `0`，分析失败 `1`，参数错误 `2`，压缩包不完整或损坏 `3`。
命令行模式保留标准输出/错误管道，脚本可捕获日志和退出码；窗口模式不弹出控制台。
单次任务默认 30 分钟超时，取消后等待内部解压、扫描工作结束再处理下一任务；退出程序也会先取消当前任务。

## 旧版兼容

继续使用 `%APPDATA%\ugreen-tgz-monitor\` 的 `config.json`、`processed.json` 和 UTF-8 轮转日志 `monitor.log`（2 MB、3 份备份）。
保留旧配置字段及成功/失败处理记录；`extractor` 可读取、保存，但不执行其指定程序。
目录分析记录增加 `output_dir`，以便最近结果打开实际目录。

外部 `rules.json` 优先级：**EXE 同目录 → `%APPDATA%\ugreen-Log-Analyzer\` → 内置规则**。规则库、蓝色/橙色图标和 DPI manifest 编译进 EXE。

窗口模式复用旧版单实例端口 `127.0.0.1:53217`。重复启动新版显示已有窗口；旧版运行时提示先退出旧版。
启动不会改写自启入口；用户主动开启或更新自启时，复用旧 `ugreen-TGZ-Monitor` 注册表值/快捷方式并移除重复入口。

## 开发与构建

需要 Go **1.27.1+**、Windows x64、`goversioninfo` 和 Python 3（只用标准库编排构建；EXE 运行不依赖 Python）。
项目工具链版本以根目录 `go.mod` 为准；开启默认 `GOTOOLCHAIN=auto` 的 Go 启动器会按需获取对应工具链。

```powershell
go mod download
New-Item -ItemType Directory -Force envs\tools
$env:GOBIN = "$PWD\envs\tools"
go install github.com/josephspurrier/goversioninfo/cmd/goversioninfo@v1.7.0
python build_release.py --no-deploy
```

构建脚本按 `GO` / `GOVERSIONINFO` 环境变量、PATH、项目 `envs\tools` 查找工具；仅当前构建进程设置 Windows x64 和 `CGO_ENABLED=0`。
构建会执行 `go test ./...`、`go vet ./...`，生成并校验 Windows 版本资源和命令行版本后替换 `release\ugreen-NAS-Diag-Tools.exe`。
按数字版本归档到 `release\backup`，保留最近 8 个版本。默认只在项目内构建，不部署、推送或发布。

统一版本在 [internal/buildinfo/version.go](internal/buildinfo/version.go) 维护。源码启动与检查：

```powershell
go run ./cmd/diag-tools
go run ./cmd/diag-tools -d "D:\测试 日志"
go test ./...
go vet ./...
```

`go run` 使用 Windows 默认界面资源；交付 EXE 必须使用统一构建入口以包含版本、图标和 PerMonitorV2 manifest。
验证时为测试进程单独设置 `APPDATA`，监控、清理和自启测试使用独立目录/测试注册表键，避免影响实际用户数据。

## 代码结构

```text
cmd/diag-tools/       单一窗口/命令行入口、Windows manifest
internal/analyzer/   原 Go 分析引擎、内置规则及回归测试
internal/monitor/    兼容配置、目录扫描、串行队列、重试和清理
internal/desktop/    原生窗口、OLE 拖放、托盘、快捷键和自启
internal/buildinfo/  统一版本信息
build_release.py     唯一维护的构建入口
```

统一使用根目录的 Go 模块和构建入口。原 Python 监控器及两个工具的独立构建入口已退出维护，旧源码由 Git 历史保留。
旧版 tag 及 Release 不变；后续正式发布统一使用 `vX.Y.Z` 与合并 EXE，正式发布需另行授权。
开发与验收说明见 [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md)。实际鼠标拖入及真实诊断包分析已由使用者实机确认通过；实际跨显示器 DPI 切换仍待验证。
共同维护流程见 [CONTRIBUTING.md](CONTRIBUTING.md)。针对 `main` 的 PR 和 `main` 推送会运行 Windows 自动测试、静态检查、构建及版本校验。
