# 内存信息、日志、事件监控与窗口布局修订

2026-10-07 完成四项修订。继续使用 WinUI 3 前端、Go 核心和当前用户安装包；报告 HTML 布局、解压输出位置、本次任务交互及用户数据目录保留原设计。本次为本地交付，未发布。

## 内存信息

从日志包内 `cmd/dmidecode.log` 的 Handle 边界读取完整 DMI type 16/17 块，不依赖 dmidecode 版本或固定行数。原“内存信息”折叠块保留原文、来源和真实行号，不推断时间。最大支持容量、各内存条的容量和空槽分别呈现；缺失、为空或平台不支持时省略该项，记录一次简短提示，继续分析。

仅在加载后的内存配置中移除完全匹配旧默认的 syslog 内存规则，不改写外部规则文件。修改过上下文、正则、重要性或处理建议的用户规则继续保留，EXE 同目录、APPDATA、内置规则的读取优先级沿用原设计。

2026-10-11 起，内存来源、DMI 类型、分类和标题统一由内置 `diagnostics.memory` 维护；旧规则缺失的参数从内置 JSON 补齐。完整块解析及原始证据保留方式沿用上述实现，配置错误仅影响对应诊断项。字段及兼容语义见[使用指南](USAGE.md#外部规则)。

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
- 每 2 秒只检查候选，大小和修改时间连续至少 6 秒不变且可读取后入队；分析前再核对。使用路径、大小及修改时间去重，不用创建时间或内容 hash。
- 正常每 60 秒后台核对，溢出、立即扫描及恢复暂停时立即核对。监听不可用而目录可读时每 10 秒兼容轮询，每 60 秒尝试恢复原生监听，恢复后核对。
- 每个根最多一个核对作业，较慢的全目录核对不阻塞候选检查。子目录不可读只影响该区域，保留观察记录；首次不可读区域恢复后先登记已有文件。
- `monitor_status` 事件及快照包含启用状态与各目录 `path/state/mode/error`。状态为 `initializing/ready/partial/unavailable`，模式为 `events/polling`。前端以已生效快照显示状态，兼容轮询通过提示说明；错误和恢复仅在变化时记录。
- 核心尚未就绪时禁用不可保存的设置操作；保存失败恢复原值。暂停继续排空通知，停止新增入队，已有队列、等待写入及重试继续。恢复先核对。
- 移除和退出取消根上下文，以 `CancelIoEx` 结束挂起读取，等读取线程退出后释放句柄；正常退出等待后台工作。保留串行分析、超时和既有重试规则。

普通启动、添加文件夹及核心重启不补扫已有包；监控目录行的“扫描”是明确的手动补扫入口。安装助手发起的更新重启会补扫启用的监控目录。`processed.json` 只支撑去重与清理保护，不恢复往次任务。目录清理和更新交接规则见 [WINUI_UPDATES.md](WINUI_UPDATES.md)。

## 窗口布局

首次及重新打开设置时先移动到主窗口所在显示器，再使用设置窗口自身 DPI 换算外框尺寸；已有窗口保留逻辑尺寸。默认主窗口 600×400、设置 580×440，工作区不足时限制外框，内容纵向滚动。设置 ScrollViewer 禁止水平滚动且内容按视口宽度拉伸，取消内部宽度上限，扩大窗口后也不发生居中偏移。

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
