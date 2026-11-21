# 内存信息、日志、事件监控与窗口布局修订

2026-10-07 完成四项修订。继续使用 WinUI 3 前端、Go 核心和当前用户安装包；报告 HTML 布局、解压输出位置、本次任务交互及用户数据目录保留原设计。本次为本地交付，未发布。

## 内存信息

从日志包内 `cmd/dmidecode.log` 的 Handle 边界读取完整 DMI type 16/17 块，不依赖 dmidecode 版本或固定行数。原“内存信息”折叠块保留原文、来源和真实行号，不推断时间。最大支持容量、各内存条的容量和空槽分别呈现；缺失、为空或平台不支持时省略该项，记录一次简短提示，继续分析。

内存来源、DMI 类型、分类和标题由内置 `diagnostics.memory` 维护；分析只使用内置规则，旧外部文件保留但不再读取。完整块解析及原始证据保留方式沿用上述实现；内置诊断参数校验失败会终止分析。规则维护方式见[使用指南](USAGE.md#内置规则)。

两个实际样本均使用独立 TEMP 输出，原包只读：

| 样本 | 最大支持容量 | 已安装容量 | 空槽 | 原文真实行号 |
|---|---:|---:|---:|---|
| EC752JJ41240480D | 64 GB | 16 GB × 2 | 0 | type 16：7；type 17：16、51 |
| EC554JJ2123078F3 | 32 GB | 8 GB | 1 | type 16：5；type 17：14、49 |

报告对比通过：[EC752 记录](../dev-data/winui-monitoring/memory-EC752/comparison.json)、[EC554 记录](../dev-data/winui-monitoring/memory-EC554/comparison.json)。除内存条目及相应计数外，分别 **253、508 个完整命中组**及其它报告内容相同，包括全部上下文、来源行号、首次/末次、开关机和盘位信息。只忽略验证输出位置、生成时间、耗时及原来同优先级组的展示顺序。此次单次分析记录用于内容验证，不作为新的性能优化结论；原性能实测见 [WINUI_PERFORMANCE.md](WINUI_PERFORMANCE.md)。

## 界面日志

分析器增加可选 `OnWarning`；详细解压、扫描和阶段性能信息只写入 `monitor.log`，CLI 继续保留详细输出。界面保留开始、文件名/命中数/耗时完成摘要、失败和重试、重要警告、监控及清理状态变化。删除与清理逐路径信息留在文件日志，界面显示简短完成摘要。输入消失等分析器之外的失败也写入界面摘要，避免只有列表显示错误。

底部继续使用原生 Expander，默认收起。展开内容右上方增加原生“自动滚动”开关，每次进程启动默认开启，只保存在窗口内存。关闭后继续收集日志并保持阅读位置，折叠和托盘恢复保留选择；开启立即定位末尾。连续请求合并，低优先级回调完成布局后滚动，不调用 Focus 或清除文本选择，无复制按钮。

## 自动监控

每个规范化根使用一个递归 `ReadDirectoryChangesW` 句柄和 64 KiB 通知缓冲区。首次读取先提交，再在后台登记已有文件；初始化通知保留到清单完成后处理，合并通知也保留初始化来源，避免新文件已被扫描到而误判为旧文件。初始化溢出会提示并重新建立清单。

- 原生事件合并新增、修改及重命名，移入目录只检查局部子树。相同签名的重复通知不重置稳定时间，删除或移走的未入队候选被移除。
- 最终包（`.tgz`、`.tar.gz`）大小和修改时间连续稳定 2 秒、支持的 `.tgz*.temp` 临时包稳定 6 秒后确认；相同签名的重复通知不延长等待，重命名也不直接证明下载完成。候选与已入队等待写入的任务共用一个可重置定时器，只检查已到期文件；空闲时停止该定时器，不为每个文件创建线程或定时器。
- Windows 以只读且不共享写权限的短期句柄检查占用；暂不可读或仍被写入占用时每 1 秒重试。原 2 秒维护节奏保留，但不读取尚未到期候选的元数据。分析前后仍复核文件签名；去重只使用路径、大小及修改时间，不用创建时间或内容 hash。稳定窗口与占用检查无法绝对识别关闭文件后的延迟续传。
- 正常每 60 秒后台核对，溢出、立即扫描及恢复暂停时立即核对。监听不可用而目录可读时每 10 秒兼容轮询，每 60 秒尝试恢复原生监听，恢复后核对。
- 每个根最多一个核对作业，较慢的全目录核对不阻塞候选检查。子目录不可读只影响该区域，保留观察记录；首次不可读区域恢复后先登记已有文件。
- `monitor_status` 事件及快照包含启用状态与各目录 `path/state/mode/error`。状态为 `initializing/ready/partial/unavailable`，模式为 `events/polling`。前端以已生效快照显示状态，兼容轮询通过提示说明；错误和恢复仅在变化时记录。
- 核心尚未就绪时禁用不可保存的设置操作；保存失败恢复原值。暂停继续排空通知，停止新增入队，已有队列、等待写入及重试继续。恢复先核对。
- 移除和退出取消根上下文，以 `CancelIoEx` 结束挂起读取，等读取线程退出后释放句柄；正常退出等待后台工作。保留串行分析、超时和既有重试规则。

普通启动、添加文件夹及核心重启不补扫已有包；监控目录行的“扫描…”先只读展示候选，用户选择并确认后才补分析。安装助手发起的更新重启与普通启动相同，只登记已有包，不再触发全目录补扫；安装期间新增包也先登记，由用户手动选择。`processed.json` 支撑去重、清理保护及历史展示；只恢复仍有输出目录或暂不可访问的结果，不恢复往次队列。输出确认缺失时移出列表，内部处理记录保留，未变化的旧包不会因此重新解压。目录扫描、清理和更新交接规则见 [WINUI_UPDATES.md](WINUI_UPDATES.md)。

## 升级后历史包重跑修复（2026-10-17）

现场默认产品目录仍为 `%APPDATA%/ugreen-tgz-monitor`；1.0.12 到 1.0.13 未修改该路径或记录格式，不需要迁移其它目录。只读核对发现 306 条处理记录中 202 条成功记录缺 `mtime_ns`。`monitor.log` 显示 18:58:28 初始化、18:58:30 自动清理 7 个输出、18:58:41 开始重新分析 10 月 5 日旧包；同包在轮转日志中已有 10 月 5/6 日排队证据。

直接触发点是 `MainWindow.Update.cs` 原 `ResumeAfterUpdate → ScanAfterUpdateAsync → scan_folder`：匹配更新版本就遍历所有监控根，绕过普通启动基线；`internal/monitor/update.go` 原 `skipScanned` 又要求成功记录的修改时间完全匹配，旧成功记录缺字段便成为候选。清理本身保留处理记录，输出缺失并不是当前去重条件，不应把时间相邻误判为“清理删除记录”。

v1.0.14 当时将已清理成功记录也恢复展示并标注“报告已清理”，仍尊重用户主动隐藏，不重放队列、告警或自动打开。继续沿用加锁、临时文件原子替换的 `processed.json`；无需新增 SQLite 依赖或迁移个人记录。当时的 28 条混合新旧格式记录经过三次管道启动和快照，七条缺失输出仍显示，重复输入零入队，原记录字节不变。当前确认缺失的输出不再恢复展示，内部去重仍保留，以[任务历史与报告归属](WINUI_SESSION.md)为准。

本次移除更新自动补扫，继续使用现有冷启动基线；同路径同大小的旧成功记录保守跳过，不补写推测签名。初始化重复通知也不重放该签名，但运行中实际观察到签名变化仍处理。该版曾把新拖入与明确重新分析分开准入（手动行为已由下节纠正）；输出清理、历史隐藏、版本号及报告可用性均不使成功源包自动重新入队。回归覆盖真实隔离清理后重开 Store、旧字段、冷启动及旧成功/中断状态不恢复队列、初始化通知、同大小修改时间变化和真实 JSON 管道重复输入。

## 手动拖入语义纠正（v1.0.15，2026-10-17）

用户明确：拖入就是要求重新分析该包。v1.0.14 主窗与悬浮球共用入口误发 `mode="new"`，成功历史因此拦截再次拖入；Shell 入口缺少模式，虽兼容手动语义但与其它入口不明确一致。现将主窗、悬浮球、文件选择、Shell 启动/单实例转交及任务重做统一到明确的 `mode="reanalyze"`。只放开成功历史限制，核心现有活动/排队去重与操作保护保留；状态提示不再将历史成功列为跳过原因。

自动监控、立即扫描、监控目录候选/补扫仍按成功记录去重；更新重启不补扫、普通启动只登记已有包、历史仅恢复展示的规则不变。保留 `mode="new"` 协议兼容，不将自动 scan 改成手动重做。源码回归覆盖成功包连续重做、同批/排队/运行重复只保留一个任务，以及原有监控、清理后重启和历史恢复用例。实际本地检查结果与环境限制以本次验收记录为准，不沿用上述历史全测通过结论。

## 窗口布局

首次及重新打开设置时先移动到主窗口所在显示器，再使用设置窗口自身 DPI 换算外框尺寸；已有窗口保留逻辑尺寸。默认主窗口 600×360、设置 580×350，工作区不足时限制外框，内容纵向滚动。设置 ScrollViewer 禁止水平滚动且内容按视口宽度拉伸，取消内部宽度上限，扩大窗口后也不发生居中偏移。目录管理采用紧凑行和分组间距，监控路径与扫描、清理、移除操作保持同排；窄窗口路径省略但保留完整路径提示和无障碍名称，操作按钮保持 32×32。

DPI 变化沿用原生窗口处理，只更新标题栏留白及工作区限制，不添加缩放变换。窗口位置/尺寸变化后再刷新标题栏边距，避免系统按钮指标晚于 XAML 更新。日志展开增加的高度按逻辑尺寸记录，缩放后收起仍固定左上角，保留原生 Desktop Acrylic。

## 验证记录

| 检查 | 结果和实测范围 |
|---|---|
| Go | 全部 `go test ./...`、`go vet ./...` 通过；新增 DMI 完整块、版本、空槽、缺失及自定义规则保护测试 |
| 原生监控 | 真正调用 Windows 目录通知，覆盖初始化新增、旧创建/修改时间、重命名、移入子树、持续写入、重复通知、Temp 排除、删除候选及退出；核对空闲不每 2 秒遍历 |
| 容错 | 注入溢出、监听失败、读取失败及慢遍历，验证补偿、10 秒轮询、60 秒恢复、部分路径恢复清单及候选不等待全目录核对；这些不是远程目录或网络故障的实机验收 |
| 正式核心与界面 | [84 项、15 张截图](../dev-data/winui-monitoring/core/core-results.json)，含旧修改时间新增包、不可读/恢复状态、日志开关、配置回滚、托盘、核心恢复、受保护删除和报告归属 |
| 完整界面回归 | [232 项、45 张截图](../dev-data/winui-monitoring/validation.json)，含选择、失败删除、长名称、窄窗口和日志开关 |
| 显示 | [54 项、9 张截图](../dev-data/winui-monitoring/display/display-results.json)：100%/150%、存活窗口 100%→150%、四个设置分类、扩大设置、标题栏点击、日志折叠及高对比度；结束后恢复系统设置 |
| .NET | 分析器开启并按警告视为错误构建，0 警告、0 错误；25 项隔离系统及计时检查通过 |
| CLI | [6 个场景](../dev-data/winui-monitoring/cli/cli-results.json)通过，原参数、相对输出及退出码保留 |
| 安装 | [26 项隔离生命周期检查](../dev-data/winui-monitoring/installation/installer-results.json)通过，覆盖首次安装、升级、自启迁移、规则/数据保留、运行中互斥和卸载 |

另一台电脑的故障仅有用户描述：监控 `%USERPROFILE%\Downloads`，运行期间新增包后等待约 5 分钟未出现任务。本机采用隔离 Downloads 类目录和真实核心验证新增发现、旧时间戳及异常恢复，**未复现、未在那台电脑确认修复**。交付后的真实状态和 `monitor.log` 能区分初始化、目录不可读及兼容轮询。

本机仅一个显示器，**跨显示器未实测**；单屏动态 DPI 检查不认定为跨屏通过。当前显示器不支持 200%，Windows 10、实际登录自启、真实网络监听降级也未实机验证。工具链没有 C 编译器，未运行 `go test -race`；普通测试和静态检查通过。

## 复现与交付

```powershell
python build_release.py --installer
python build_release.py --ui-preview
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_ui_preview.ps1 -OutputDirectory dev-data/winui-monitoring/preview
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_winui_core.ps1 -Output dev-data/winui-monitoring/core
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_winui_display.ps1 -Executable dev-data/winui-preview/app/UGREEN-NasDiag.exe -Output dev-data/winui-monitoring/display
python scripts/verify_winui_cli.py --output dev-data/winui-monitoring/cli
python scripts/verify_winui_installer.py --output dev-data/winui-monitoring/installation
```

UI 脚本在同一交互桌面上顺序运行，安装验证等待窗口全部退出；测试使用隔离配置、临时源包和安装身份，不更改正式用户数据或启动入口。实际样本使用原包只读及独立输出。

安装包：[UGREEN-NasDiag-1.0.0-Setup.exe](../release/UGREEN-NasDiag-1.0.0-Setup.exe)。开发目录 `dev-data/winui/app` 必须整体保留，预览目录独立。

实际截图：[主窗口](../dev-data/winui-monitoring/core/03-main-real-result.png)、[运行日志](../dev-data/winui-monitoring/core/04-log-auto-scroll.png)、[独立设置](../dev-data/winui-monitoring/core/02-settings-monitor.png)、[监控异常](../dev-data/winui-monitoring/core/05-monitor-unavailable.png)、[动态 150% 设置](../dev-data/winui-monitoring/display/settings-live-150.png)、[扩大设置](../dev-data/winui-monitoring/display/settings-maximized-150.png)、[动态缩放后收起日志](../dev-data/winui-monitoring/display/main-live-150-collapsed.png)。

## 按需扫描与轻量说明（2026-10-11）

目录“扫描…”现在只读获取候选，原生虚拟化 ListView 默认不选。按修改时间从新到旧展示名称、时间和大小，悬停查看完整路径；全选、取消全选及“分析所选（N）”只操作本次清单。取消或关闭设置不入队，空选择不会回退为全目录分析。核心提交前重新核对监控目录、路径、Windows 重解析点、文件信息及成功/活动记录，按最终包 2 秒、临时包 6 秒的统一稳定规则等待并串行处理；显式批量补扫协议保留，更新重启不再自动调用。

多包选择及补扫使用任务内的可选 `suppress_auto_open` 标记，只更新列表；单包沿用完成后设置，自动重试保留标记，永久配置不变。核心事件继续按顺序更新任务和完成动作，全列表排序、统计、计时器及悬浮球合并为一次低优先级刷新；列表差分只移动变化的行，选择和滚动位置继续保留。

设置底部的使用说明改为原生 Flyout，保留分析、监控、扫描、结果、管理和完全退出六条短说明。右上角 ×、Esc、点击外部均可关闭，关闭后焦点返回入口；窄窗口正文可纵向滚动，跟随主题及系统高对比度。

Windows 11 上使用同一生成方式的 1,000 个隔离 TGZ 包（每包 142 字节）对比，所有源包、配置和输出位于新建 TEMP 目录，监控暂停。计时包含 UI Automation 操作及等待界面反馈：

| 操作 | 修改前 | 修改后 |
|---|---|---|
| 点击目录扫描 | 2.251 秒，自动加入 1,000 个任务 | 0.400 秒，列出 1,000 个候选，入队 0 个 |
| 全选并明确提交 | 与扫描同时发生 | 0.703 秒，加入 1,000 个所选任务 |
| 窗口消息响应 | 30 次检测，0 次超过 1 秒 | 扫描/取消后及提交后分别检测 30 次，均无超时 |
| 原生滚动和关闭 | 原有自动入队流程 | 候选与千包任务列表能滚动到末尾，设置和说明能正常关闭 |

原始结果：[修改前](../dev-data/winui/scan-selection/scan-before.json)、[修改后](../dev-data/winui/scan-selection/scan-selection-results.json)。修改前未复现用户报告的整机卡死；这些小型包验证目录规模与交互，不能据此推断大量真实大包的分析耗时或峰值内存。

| 验证 | 本次实际结果 |
|---|---|
| Go 与 WinUI | 全部 Go 测试、`go vet`、统一 WinUI 构建及隔离 .NET 检查通过；编译 0 警告、0 错误 |
| 按需扫描 | [49 项通过](../dev-data/winui/scan-selection/scan-selection-results.json)，覆盖千包清单、取消、关闭设置、选择提交、重复去重及原生滚动；开启“完成后打开目录”后，真实多包分析不打开 Explorer，单包只打开对应目录，配置不变 |
| 核心与目录操作 | [105 项通过](../dev-data/winui/scan-core-regression/core-results.json)，覆盖监控、稳定等待、文件变化、核心中断/恢复、删除/清理及目录移除 |
| 历史列表 | [49 项通过](../dev-data/winui/scan-history-regression/history-results.json)，包含旧记录、报告归属、选择及滚动位置保持 |
| 显示与说明 | [81 项通过](../dev-data/winui/scan-display-regression/display-results.json)，实际 100%/150%、动态 DPI 及高对比度；系统显示设置已恢复。另验证 400×360 窄窗口的深色说明、正文滚动及 Esc 关闭 |
| 综合界面 | [245 项、46 张截图通过](../dev-data/winui/scan-preview-final/validation.json)，包含设置、原生说明、日志、选择与任务操作 |

综合脚本首轮在日志收起时读到了原生缩窗后、XAML 下一次布局前的过渡尺寸；使用修改前提交 `f0f3af9` 的正式 WinUI 构建和原脚本也[复现同一失败](../dev-data/winui/scan-preview-before-runtime/collapse-failure.json)。现仅对连续两组窗口尺寸相同的布局断言列表高度，保留至少三组稳定样本、所有样本的位置检查及最终窗口尺寸检查；产品日志动画实现未修改。修正采样后当前正式 WinUI 构建的综合脚本通过。

复现入口为 `scripts/verify_scan_selection.ps1`，修改前比较使用 `-Before`；需要交互式 Windows 桌面。源码回归另覆盖取消上下文、无效/空选择整批拒绝、联接越界、文件变化、目录移除、旧记录及自动重试标记。所有桌面脚本在同一桌面顺序执行。

截图：[候选清单](../dev-data/winui/scan-selection/01-candidates.png)、[轻量说明](../dev-data/winui/scan-selection/03-usage-help.png)、[窄窗口深色说明](../dev-data/winui/scan-selection/04-narrow-dark-help.png)、[高对比度说明](../dev-data/winui/scan-display-regression/usage-help-high-contrast.png)。200% 为显示器不支持，Windows 10 及跨显示器未实测。

## 事件与截止时间调度验收（2026-11-21）

Windows 11 x64 本地隔离目录，以 `16824d5` 为修改前版本。相同测量工具使用真实原生监听、队列与 worker，仅替换分析函数以分离调度耗时；从最后写入（重命名场景从最终重命名）到入队计时，每种场景各一次，不代表延迟分位数。

| 场景 | 修改前入队 | 修改后入队 | 到期候选元数据检查次数，前 → 后 |
|---|---:|---:|---:|
| 直接写入最终包 | 9.990 秒 | 2.001 秒 | 3 → 1 |
| 临时文件重命名为最终包 | 7.990 秒 | 2.001 秒 | 3 → 1 |
| 每秒写入一次，共八次 | 8.973 秒 | 2.001 秒 | 6 → 1 |

修改前开始执行分别为 9.991、7.991、8.974 秒，修改后为 2.002、2.002、2.002 秒。计数仅包含候选到期检查的 `Lstat`，不包含事件发现、必要的签名复核与分析读取；各场景完成后另观察 2.1 秒，候选检查新增均为 0，全场景观察期均未增加全目录核对。[修改前记录](../dev-data/monitor-deadline-verification/before-performance.log)、[修改后记录](../dev-data/monitor-deadline-verification/after-performance.log)。

另使用最终构建的实际 Go 核心，经 JSON 管道处理三份隔离合成日志包，不替换分析器：直接写入、最终重命名、连续写入分别约 2.006、2.007、2.006 秒入队，约 2.007、2.008、2.007 秒开始分析，均成功生成报告。这是管道事件接收时间，小包报告耗时不能外推到真实大包。[实际核心计时](../dev-data/monitor-deadline-verification/real-core-timing.json)。

`go test ./...`、`go vet ./...` 与 `python build_release.py --winui --no-deploy` 通过；统一构建包含 .NET 检查与编译分析器，0 警告、0 错误。扩展现有格式、写入及原生事件回归，另以一个混合场景覆盖不同截止时间、真实 Windows 共享写入句柄、1 秒重试、等待任务通知重计时、暂停及空闲取消调度。原 10 秒兼容轮询、60 秒监听恢复和去重回归保留；故障注入不代表远程目录实机验收。

复用 `scripts/verify_winui_core.ps1`，将连续写入改为保持允许共享读取的真实写句柄，稳定前断言改为不足 2 秒；[147 项通过、21 张截图](../dev-data/monitor-deadline-verification/core-final/core-results.json)，覆盖暂停/恢复、写入占用、文件变化、核心中断及任务去重。本轮桌面实测为 100%（96 DPI），未重新实测其它缩放、高对比度、Windows 10 或网络共享。仅本地 EXE 交付，正式发布继续暂停，未操作 NAS 更新源。
