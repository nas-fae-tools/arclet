# NAS诊断助手

`UGREEN-NasDiag` 提供日志包监控、串行分析和 HTML 诊断报告，统一版本从 **1.0.0** 开始。
桌面采用 **WinUI 3 + C#**，由隐藏的 Go 核心执行分析；支持 Windows 10 22H2 / Windows 11 x64。
当前用户安装包附带 .NET 10 和 Windows App SDK 2.5.1，无需另装 Python、WebView2 或应用运行时。

WinUI 已完成[界面预览](docs/WINUI_PREVIEW.md)、[核心接入](docs/WINUI_CORE.md)、[会话规则](docs/WINUI_SESSION.md)和[安装交付](docs/WINUI_INSTALLER.md)。旧版 Windigo 单 EXE 仍由默认构建入口生成，WinUI 使用 `--winui` 或 `--installer` 构建；两类产物保持独立。

本次任务显示实际处理耗时，排队、等待写入和自动重试间隔不计入；计时规则、性能实测及截图见[耗时与性能记录](docs/WINUI_PERFORMANCE.md)。

## 安装与使用

运行 `release\UGREEN-NasDiag-1.0.4-Setup.exe`，按向导安装。默认路径为 `%LOCALAPPDATA%\Programs\NasDiag`，无需管理员权限；从开始菜单打开“NAS诊断助手”。升级或卸载前从托盘完全退出程序，安装器不会强制中断任务。

- 点击“分析…”在系统浏览窗口混选多个日志包及存放日志包的文件夹，再点击系统“打开”按钮。双击文件夹仍用于浏览。所选文件夹递归查找文件名包含 `diag_`（不区分大小写）的 `.tgz`、`.tgz*.temp` 和 `.tar.gz`，兼容 `zymmdiag_`、备注及重复下载名称；排除链接及每个所选根目录下的 `Temp`。完整扫描成功后按路径去重，每包独立入队。手动选择的文件夹无需加入监控清单。
- 拖入日志包或日志文件夹可手动重复分析，不受启动时间和已处理记录限制。改名后不含 `diag_` 的日志包可直接选文件或拖入文件分析；命令行分析也支持任意文件名。
- 在“设置 → 自动监控”中添加或移除监控文件夹。启动及新增监控文件夹先建立监听并登记已有日志包，随后递归处理新增或变化、文件名包含 `diag_`（不区分大小写）的 `.tgz`、`.tgz*.temp`、`.tar.gz`，排除根目录下的 `Temp` 和链接。Windows 原生事件发现文件，每 2 秒仅检查候选包，连续至少 6 秒大小和修改时间不变且可读取后入队。正常监听每 60 秒核对；监听不可用时每 10 秒兼容轮询，并定期恢复。停机新增包不补扫，移除不删除文件，已有文件可手动分析。
- 分析任务串行执行；普通失败间隔 60 秒重试，最多重试 3 次。损坏、不完整包告警后跳过，不重试。
- 主窗口显示实际监控状态和本次任务，完全退出后清空列表；隐藏到托盘保留任务。成功任务点击“打开报告”、双击或按 Enter 打开，行菜单可打开文件夹或重新分析。运行日志位于底部，默认收起，只显示开始、完成摘要、失败、重试及重要状态变化。“自动滚动”放在展开后的日志标题右侧，每次启动默认开启。日志支持上下跨屏拖选及 Ctrl+A / Ctrl+C；选中文字时暂缓跟随，关闭开关后保留阅读位置，详细信息仍写入 `monitor.log`。
- “选择”开启多选，提供全选、移除任务和删除文件。移除任务保留文件；日志包任务删除默认源日志包和解压文件夹，下拉可选择范围，源包不存在时仍可删除解压结果。名称包含 `diag_`（不区分大小写）的目录任务仅可删除解压文件夹，混选“仅源包”时跳过目录任务。确认时直接列出路径并标明已不存在的目标；无源包目录可能是唯一日志副本。失败项仅提供“删除”；活动任务、其它目录输入及包含它们的父目录继续受保护。
- 设置使用“常规 / 外观 / 自动监控 / 快捷键 / 关于与更新”导航，普通有效设置自动保存；快捷键组合编辑后点击“应用”，冲突时保留原组合。
- WinUI 的“外观”提供默认、曜石、柔光、星绘主题，主窗口、设置、按钮和任务列表共用背景。支持导入 PNG/JPG，自定义背景在切换主题和重启后保留；高对比度使用系统配色，退出后恢复所选外观，详见[主题与背景](docs/WINUI_APPEARANCE.md)。
- 损坏或不完整包在任务内显示原因和处理建议，同时任务栏闪烁 6 次、托盘变橙并发送系统气泡，不弹模态窗口、不抢焦点；普通失败继续按原规则重试。主动唤起主窗口或经过 120 秒恢复普通图标，新告警重新计时。隐藏到托盘时没有任务栏按钮，依靠橙色图标和气泡提醒；气泡实际显示受 Windows 通知设置控制。
- 新安装默认完成后打开报告，最新结果在前；可在常规设置中选择“不自动打开”。已有配置沿用打开方式和顺序，包括“不自动打开”。自启、快捷键和自动清理默认关闭。“自动监控”中每行提供扫描、清理和移除；暂停后仍可操作。扫描补分析未处理或已变化的包，跳过相同大小及修改时间的成功记录和活动任务。手动清理忽略保留天数，确认后删除该目录可清理的解压结果、报告及对应源包，默认取消；未分析、已替换或无法确认对应关系的源包保留。手动和自动清理都识别名称包含 `diag_` 的目录，无需源包、报告或处理记录，并兼容原有源包及报告识别；名称含 `diag_` 的普通目录也会列入候选。只处理最外层候选，自动清理按目录修改时间判断过期，保留源包和已登记的目录输入；手动可删除符合名称规则的目录输入自身。两种清理都保护监控根目录、其它目录输入及活动任务。
- “关于与更新”提供版本、自动检查开关和检查更新；发现新版后才显示更新说明和安装操作。发布者固定更新目录为 `https://nasdiag.linyue.vip/nasdiag/`，由 VPS Docker 静态服务提供公开读取，客户端不包含发布凭据。安装版下载校验后等待现有任务结束再覆盖安装，更新重启补扫启用的监控目录；开发目录使用普通安装向导。发布流程、服务器部署和验收范围见[监控目录与在线更新](docs/WINUI_UPDATES.md)。

分析器保留原有规则、诊断算法和报告布局：异常关机/开关机时间线、pstore 复位原因、HDD/NVMe SMART、盘位映射、LVM 卷组/存储空间映射、应用版本及系统/应用日志规则。

“内存信息”读取 `cmd/dmidecode.log` 的完整 DMI type 16/17 原文，显示来源和真实行号，不推断时间。最大支持容量、内存条容量及空槽分别保留；文件缺失或平台不支持时省略该项，不影响其它诊断。旧默认 syslog 内存规则只在加载后的内存中替换，不改写用户规则文件。

“系统日志 → MCU版本”识别 syslog 的 `mcu_ver:13` 等版本，只展示日志时间最新的一条记录，保留其原文、时间与来源；重复和历史版本不再分别展示。仅硬件型号确认是 **DH4300 Plus** 时根据这条记录提示当前最新版本 **15**：低于 15 需要升级、15 已是最新，高于 15 提示核对发布信息。其它及未知型号不套用该升级建议，设备名称不能代替硬件型号。旧外部规则缺少 MCU 项时只在内存中补齐，已有 MCU 规则沿用，磁盘上的规则不改写。

“系统日志 → DXP4800 Plus SATA控制器未识别”检查 syslog 中最新的 `lspci` 快照。仅型号确认是 **DXP4800 Plus**、PCI 清单完整且非空、未发现 SATA 控制器时标红提示“内置 SATA 机械硬盘无法识别”；正常参考为 ASM1164 `[1b21:1164]`，不固定 PCI 地址。处理建议为正常关机并断开电源后，清洁 SATA Board 接口的金手指 PIN，重新连接后开机复核；若仍未恢复，联系售后进一步排查。历史正常记录不能掩盖最新缺失，恢复后的最新正常记录不再告警；采集缺失、失败或截断不推断硬件故障。报告保留清单原文、来源和行号，优先使用 `SYS INFO START` 采集时间；旧外部规则也可获得此项诊断，不改写用户规则文件。

默认报告路径是 `<实际输出文件夹>\report\report.html`：日志包使用其旁的同名解压文件夹，日志文件夹使用自身；命令行 `-o` 可以指定报告输出位置。HTML 报告的布局及文字保持现有实现。
设置窗口底部的“使用说明”可查看帮助。旧版 `release\UGREEN-NasDiag.exe` 使用原生 Win32 界面，显示“最近结果”，保留原有帮助、气泡提醒和日志复制入口。

## 命令行

```powershell
$diagProgram = "$env:LOCALAPPDATA\Programs\NasDiag\UGREEN-NasDiag.exe"
& $diagProgram -version
& $diagProgram -d "D:\诊断包\NAS 日志.tgz" -open
& $diagProgram -d "D:\已解压 日志" -o "D:\分析结果" -n 500 -clean-gz
& $diagProgram --silent
```

| 参数 | 行为 |
|---|---|
| `-d` | 分析日志文件夹或日志包；无分析参数时启动窗口 |
| `-o` | 报告输出文件夹；日志包同时解压到该文件夹 |
| `-n` | 每条规则最大展开条目数，默认 500 |
| `-clean-gz` | 删除本次创建的 gzip 明文副本，保留原压缩日志和原有明文 |
| `-open` | 成功后通过系统默认浏览器打开报告 |
| `-version` | 输出统一版本和构建日期 |
| `--silent` / `-s` | 静默启动窗口，仅显示托盘 |

退出码：成功/帮助 `0`，分析失败 `1`，参数错误 `2`，日志包不完整或损坏 `3`。
命令行模式保留标准输出/错误管道，脚本可捕获日志和退出码；窗口模式不弹出控制台。
单次任务默认 30 分钟超时，取消后等待内部解压、扫描工作结束再处理下一任务；退出程序也会先取消当前任务。

## 旧版兼容

继续使用 `%APPDATA%\ugreen-tgz-monitor\` 的 `config.json`、`processed.json` 和 UTF-8 轮转日志 `monitor.log`（2 MB、3 份备份）。
保留旧配置字段及成功/失败处理记录；`extractor` 可读取、保存，但不执行其指定程序。
目录分析记录增加 `output_dir`，以便最近结果打开实际目录；源日志包记录增加可选 `mtime_ns`，配合大小去重。旧记录仍可读取，原 `time` 继续表示处理时间。本次任务与报告归属信息不写入处理记录。

外部 `rules.json` 优先级：**EXE 同目录 → `%APPDATA%\ugreen-Log-Analyzer\` → 内置规则**。规则库、蓝色/橙色图标和 DPI manifest 编译进 EXE。

窗口模式复用旧版单实例端口 `127.0.0.1:53217`。重复启动新版显示已有窗口；旧版运行时提示先退出旧版。
普通启动不会改写自启入口；用户主动开启或更新自启时，复用旧 `ugreen-TGZ-Monitor` 注册表值/快捷方式并移除重复入口。安装时迁移已启用的旧入口及旧 EXE 旁的规则，已有有效设置优先；新安装不开启自启。升级保留设置、规则和处理记录，卸载只移除本安装的自启入口和程序组件，保留用户数据及诊断文件。

软件展示名为“NAS诊断助手”，主程序为 `UGREEN-NasDiag.exe`。改名升级沿用原 AppId 和原安装目录，自启迁移到新程序；仅迁移指向本安装旧前端的快捷方式，并清理本安装的已知旧前端组件。其它位置的旧程序、用户规则和诊断文件保留。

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
构建会执行 `go test ./...`、`go vet ./...`，生成并校验 Windows 版本资源和命令行版本后替换 `release\UGREEN-NasDiag.exe`。
按数字版本归档到 `release\backup`，保留最近 8 个版本。默认只在项目内构建，不部署、推送或发布。

WinUI 构建还需要 .NET 10 SDK 和 Windows SDK；安装包还需要 Inno Setup 6.5+。使用同一入口：

```powershell
python build_release.py --winui --no-deploy
python build_release.py --installer --no-deploy
```

`--winui` 生成 `dev-data\winui\app` 整个自包含目录，复制运行时须保留整个目录；`--installer` 同时生成 `release\UGREEN-NasDiag-<版本>-Setup.exe` 和 `release\latest.json` 更新清单，可用 `--release-notes '说明'` 或 `--release-notes @文件路径` 指定更新说明。两者都会执行 Go 测试、`go vet`、.NET 静态分析及隔离自启/安装迁移检查，并重新生成 Go 核心版本资源。Inno 编译器按 `ISCC` 环境变量、PATH、`envs\inno` 和标准安装目录查找。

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
internal/bridge/     Go 核心的 JSON 管道、本次任务及操作保护
internal/buildinfo/  统一版本信息
desktop/            WinUI 前端、系统集成和隔离检查
installer/          当前用户 Inno Setup 安装包及中文向导
scripts/            UI、CLI、安装生命周期和显示验收
build_release.py     唯一维护的构建入口
```

统一使用根目录的 Go 模块和构建入口。原 Python 监控器及两个工具的独立构建入口已退出维护，旧源码由 Git 历史保留。
旧版 tag 及 Release 不变；后续正式发布统一使用 `vX.Y.Z`，正式发布需另行授权。
开发与验收说明见 [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md)。实际鼠标拖入及真实诊断包分析已由使用者实机确认通过；实际跨显示器 DPI 切换仍待验证。
共同维护流程见 [CONTRIBUTING.md](CONTRIBUTING.md)。针对 `main` 的 PR 和 `main` 推送会运行 Windows 自动测试、静态检查、构建及版本校验。
