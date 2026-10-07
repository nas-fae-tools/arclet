# 本次任务耗时与分析性能

2026-10-07 完成任务计时、诊断信息采集优化及本地安装包构建。列表沿用两行布局与 600×400 默认窗口，实际处理耗时涵盖解压、扫描、信息整理和报告生成，排除排队、等待文件写入及自动重试间隔。

## 计时与界面

- 处理中每秒显示“已用 12 秒”，结束后显示“耗时 26.7 秒”；一分钟及以上显示“耗时 2分08秒”，一小时及以上显示小时。
- 悬停耗时可查看精确到毫秒的秒数及实际处理次数。等待分析不显示耗时；自动重试累计各次处理时间，手动重新分析创建新任务并重新计时。
- Go 核心通过任务快照和事件传递 `elapsed_ms`、`attempt`；前端用单调时钟补齐事件后的处理时间，由后续核心数据校正。失败和取消返回耗时，核心意外退出时冻结窗口中已知的计时，恢复登记后保留。
- 每秒只刷新原任务的耗时字段，不重建列表或重排任务。时间和耗时保留自然宽度，窄窗口优先省略阶段文字；失败遮罩和原有操作继续保留。
- 隐藏到托盘不停止实际处理计时，重新显示时立即刷新。成功、失败、中断后停止增长。

## 核心实现

机型只采集一次，环境信息复用结果。常规行首时间戳走快速解析路径，每行只解析一次，异常格式保留原解析逻辑；开关机及设备固定标记先检查必要字面量，再执行原正则。独立信息采集最多四路并行，按原顺序组装报告；日志包之间仍串行分析，取消和异常后等待全部工作结束。

列表分别显示“正在整理诊断信息”和“正在生成诊断报告”，文件日志 `monitor.log` 记录解压、扫描、信息整理、报告生成的独立耗时；界面日志后续精简为摘要，见[监控与界面修订](WINUI_MONITORING.md)。诊断规则、优先级、报告 HTML 布局、解压文件夹和报告路径均保持原设计。

## 三次实测

在同一台 Windows 11 专业版 26200、AMD Ryzen 5 7500F（12 逻辑核心）上，使用同一日志包和同一规则，各测三次。原包只读，每次使用新建的独立 TEMP 输出文件夹；未人工清空 Windows 文件缓存。性能数据针对 Go 核心，不包含前端启动和等待文件稳定的时间。

样本：`zymmdiag_EC752JJ41240480D_202610042300.tgz`，130,151,148 字节。优化前记录由修改前核心生成，旧二进制另存为 `dev-data/winui/performance/before-core.exe`；优化后记录使用最终交付目录中的 `ugreen-diag-core.exe`，不是中间优化构建。

| 次数 | 优化前耗时 | 优化后耗时 | 优化前峰值内存 | 优化后峰值内存 |
|---|---:|---:|---:|---:|
| 1 | 27.13 秒 | 5.32 秒 | 278.65 MiB | 291.61 MiB |
| 2 | 27.10 秒 | 6.11 秒 | 258.45 MiB | 282.49 MiB |
| 3 | 27.19 秒 | 8.31 秒 | 287.21 MiB | 279.00 MiB |
| 中位数 | **27.13 秒** | **6.11 秒** | **278.65 MiB** | **282.49 MiB** |

总耗时中位数减少 **77.48%**，达到至少减少 30% 的目标。峰值工作集的中位数增加约 **3.84 MiB（1.38%）**。旧版原先单次 26.73 秒及用户观察到的 42.21 秒不作为此次三次对比的基准。

| 阶段 | 优化前中位数 | 优化后中位数 |
|---|---:|---:|
| 解压 | 约 3.09 秒 | 2.46 秒 |
| 扫描 | 约 2.71 秒 | 2.72 秒 |
| 信息整理及 HTML 生成 | 约 21.40 秒 | 信息整理 0.80 秒，HTML 生成低于 0.01 秒 |

旧核心未分开记录信息整理和 HTML 写入，旧阶段使用日志事件间隔估算；新阶段由核心直接记录。各阶段分别取中位数，不能简单相加作为总耗时。解压和扫描仍受磁盘、缓存及系统调度影响，三次新耗时存在波动，不能保证所有包均达到相同速度。

峰值内存使用 Windows `GetProcessMemoryInfo` 的累计峰值工作集，25 毫秒轮询取样。原始时间、阶段日志、进程峰值和输出位置见[优化前记录](../dev-data/winui/performance/before.json)、[优化后记录](../dev-data/winui/performance/after.json)。

## 诊断内容核对

[报告对比记录](../dev-data/winui/performance/report-comparison.json)通过：修改前后各 **254 个完整规则命中组**，差异组为 0。按规则逐组比较完整 HTML，包含命中计数、首次/末次记录、文件行号、盘位和全部上下文；命中组以外的报告内容也一致，包括开关机判定和设备信息。

仅忽略独立输出位置、生成时间、耗时及同优先级组已有的不稳定展示顺序，保留日志原文和专业字段。时间戳另有 784 种组合的普通测试，比较快速路径与原解析逻辑，包括异常小数、时区、候选位置及无效拼接。

## 验证记录

| 检查 | 本次结果 |
|---|---|
| 统一构建入口 | Go 全部测试、`go vet`、Windows 资源及安装包构建通过；WinUI/.NET 静态分析 0 警告、0 错误 |
| .NET 隔离检查 | 25 项通过，新增单调计时、排队、重试间隔、累计、冻结、格式和新任务重置检查 |
| Go 计时测试 | 覆盖失败/取消、17 秒排队和 60 秒重试间隔不计入、自动重试累计、手动重新分析、快照及中断冻结 |
| 真实核心交互 | 71 项通过、13 张截图，包含写入等待、队列、报告归属、失败删除、配置、托盘及核心恢复 |
| 完整界面回归 | 228 项通过、44 张截图，新增完成/处理/等待耗时及窄窗口阶段省略检查 |
| 真实计时专项 | 29 项通过、6 张截图，使用原包副本检查处理中增长、选择/滚动保留、托盘、成功/失败冻结、中断恢复、新任务及窄窗口多选；见[逐项记录](../dev-data/winui/timing/timing-results.json) |
| 显示验收 | 36 项通过、6 张截图，实测 100%/150% 和高对比度，核对标题栏、设置、阶段/时间/耗时及操作无重叠，结束后恢复系统设置；见[显示记录](../dev-data/winui/performance-verification/display/display-results.json) |
| CLI | 6 个场景通过，成功/帮助、分析错误、参数错误、坏包及相对路径输出保留原退出码 |
| 安装生命周期 | 26 项通过，使用同一安装脚本和最终产物的隔离测试安装，核对首次安装、模拟升级、卸载、数据与规则保留、自启入口迁移及运行中阻止覆盖 |

本次实际运行平台为 Windows 11，Windows 10、跨屏、实际登录自启尚未实机验证；当前显示器不支持 200%，未实测该缩放。本机 `CGO_ENABLED=0` 且未检测到 C 编译器，未运行 `go test -race`；普通测试和 `go vet` 已通过。自动重试计时由可控时钟的 Go/.NET 测试覆盖，未对真实样本人为制造三次超时重试。

逐项结果位于 `dev-data/winui/performance-verification` 和 `dev-data/winui/timing`。UI 脚本只能在同一交互桌面上顺序运行；安装测试也须等待所有程序窗口完全退出，否则正常的安装互斥保护会阻止安装。测试未修改正式用户配置、自启入口或源日志包。

实际截图：

- [处理中](../dev-data/winui/timing/01-processing.png)
- [已完成](../dev-data/winui/timing/02-completed.png)
- [多选](../dev-data/winui/timing/03-selection.png)
- [560 窄窗口多选](../dev-data/winui/timing/04-narrow.png)
- [失败任务](../dev-data/winui/timing/05-failed.png)
- [核心中断](../dev-data/winui/timing/06-interrupted.png)
- [独立设置](../dev-data/winui/performance-verification/core/02-settings-monitor.png)

## 复现与交付

```powershell
python build_release.py --installer --no-deploy
python scripts/measure_analysis.py --exe dev-data/winui/app/ugreen-diag-core.exe `
  --package "C:\日志包\zymmdiag_EC752JJ41240480D_202610042300.tgz" `
  --output dev-data/winui/performance --label after --count 3
python scripts/compare_analysis_reports.py --before dev-data/winui/performance/before.json `
  --after dev-data/winui/performance/after.json --output dev-data/winui/performance/report-comparison.json
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_task_timing.ps1 `
  -Package "C:\日志包\zymmdiag_EC752JJ41240480D_202610042300.tgz"
```

测量脚本保留第一次输出用于核对报告，第二、三次仅清理脚本新建的 TEMP 测试文件夹。复测优化前使用保存的旧核心，`--label before`；报告对比依赖测量记录中的第一次输出，需保留该目录。

安装包：[UGREEN-NasDiag-1.0.0-Setup.exe](../release/UGREEN-NasDiag-1.0.0-Setup.exe)，约 82.5 MiB。开发启动目录为 `dev-data/winui/app`，必须保留整个目录。本次为本地构建，未发布。
