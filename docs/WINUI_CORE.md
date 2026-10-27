# WinUI 3 第二阶段：核心接入

第二阶段沿用已确认的紧凑主窗口、独立设置窗口、原生 Desktop Acrylic、选择模式和删除确认，接入真实分析及系统功能。HTML 报告和诊断规则保持原实现。第一阶段示例预览仍可独立构建。

主窗口去除“本次任务”和“分析服务已就绪”的常驻底栏文字，无操作反馈时收起底栏。设置窗口默认缩为 580×440，使用紧凑卡片间距；四个分类的控件均按完整显示验证，更多监控文件夹仍可滚动查看。

失败任务的状态图标和文字共用 WinUI 原生 ToolTip，宽度上限 360 DIP、正文自动换行，移出后由系统收起。文件名与时间始终保留，悬停不改变行高、选择或任务操作；状态文字及图标的无障碍帮助提供相同原因。当前失败展示核心错误原文或空原因提示，历史失败明确说明未保存详细原因；沿用现有管道字段与处理记录格式。悬停原因、空原因和历史恢复文案由 `scripts/verify_ui_preview.ps1` 验证；实际缩放和高对比度由 `scripts/verify_winui_display.ps1` 验证。

分析失败项的行内及右键操作只提供删除，不显示归档；批量归档过滤失败项，核心在预览和执行前重新核对失败记录。删除仍沿用原有确认、活动任务与源目录保护。

设置窗口依附主窗口，不单独占用任务栏。点击设置的最小化按钮会隐藏设置并将主窗口最小化到任务栏，恢复主窗口后重新显示设置；两者各自的最大化状态及编辑内容保留，桌面左下角不出现独立的最小化标题条。真实窗口回归使用 `scripts/verify_settings_minimize.ps1`。

## 构建与运行

按 [开发指南](DEVELOPMENT.md) 准备 Windows x64 的 `desktop` 范围后运行统一入口：

```powershell
python build_release.py --winui --no-deploy
& .\dev-data\winui\app\UGREEN-NasDiag.exe --data-dir "$PWD\dev-data\monitor-dev"
```

构建执行全部 Go 测试、`go vet`、.NET 分析器和隔离自启验证。产物为 `dev-data/winui/app` 整个目录，包含同名前端、`ugreen-diag-core.exe`、.NET 和 Windows App SDK 运行时及界面资源；不要只复制 EXE。默认构建仍交付旧版单 EXE，本阶段未生成安装包，也未发布。

开发可用 `--data-dir <独立目录>` 隔离配置、处理记录及运行日志。普通运行沿用 `%APPDATA%/ugreen-tgz-monitor`。界面参数 `--silent`（兼容 `-silent/-s`）静默驻留托盘；CLI 参数原样传入核心，使用调用者工作目录，保留参数、输出及退出码。`--data-dir` 是窗口测试参数，不与 CLI 分析参数混用。

## 接入行为

- 主按钮统一混选多个日志包和存放日志包的目录，目录经后台递归扫描后按路径去重，每包独立入队；拖入日志包及已解压日志文件夹继续直接入队。真实阶段、错误和日志通过事件更新现有任务对象。当前改名、MCU 与运行日志的验收见 [NAS诊断助手优化记录](NASDIAG_OPTIMIZATION.md)。
- 主列表按完整输出目录聚合本次任务与 `processed.json` 对应的历史，每个目录只显示运行、等待或最新结果的一行，重新分析失败也不保留第二行。默认显示最近 5 条结果，可调整数量或展开全部；本次未成功任务始终可见。核心保留独立任务编号及日志，重启只恢复展示；隐藏到托盘和核心中断保留当前窗口任务。
- 自动监控、立即扫描及“分析已有日志包…”使用核心串行队列；暂停只停止发现，已有队列继续。
- 设置由核心统一写入。写入失败恢复原值；快捷键候选仅点击“应用”生效，冲突保留旧组合。
- 常规设置的“报告布局”使用 `report_layout=single/sidebar`，默认 `single`；旧配置缺省或无效值在读取时恢复单页，配置请求中的无效值拒绝保存。布局通过每次任务的分析选项传递，只影响之后生成的报告，不改变已有报告、规则和统计。左右布局默认显示概览，分析对象、路径操作和统计位于概览；摘要引用既有结果并跳转独立面板，磁盘指标可定位到对应行，各摘要分类显示条目数并独立展开隐藏项。左右布局不提供搜索，单页原有筛选不变。磁盘概况和 `lsblk` 规则位于硬盘诊断，工单和售后模板位于系统信息；其余规则沿用原始分类。规则可展开日志文件，点击文件定位到该来源；内存目录定位到基本信息面板中的内存区域。一级分类默认展开，选择内容不自动收起其它组；交互见[报告与诊断](USAGE.md#报告与诊断)。
- 完成后四个选项复用 `open_mode=none/report/folder/both`，两个窗口同步，新配置默认 `report`，已有有效设置保持原值。兼容新增可选 `monitor_enabled`，旧配置缺省启用；旧版桌面不使用此新开关。
- 关闭可隐藏到托盘，托盘提供显示、设置、暂停/启用和完全退出。第二次启动沿用 `127.0.0.1:53217` 的 `HELLO/SHOW` 协议显示原窗口；CLI 不参与单实例限制。
- 仅损坏、不完整日志包触发告警：任务栏闪烁 6 次、间隔 600 毫秒，托盘变橙；悬浮球可见时在球旁气泡显示六秒通知，结束后恢复当前任务状态，避免重复发送系统通知。悬浮球关闭、主窗口显示或球体不可用时回退系统气泡；不弹模态窗口、不主动唤起窗口。打开主窗口或经过 120 秒解除提醒，新告警重置计时；Explorer 重建托盘后保留当前颜色。系统通知显示遵循 Windows 设置。
- 自启复用当前用户 `ugreen-TGZ-Monitor` Run 项；注册表受限制时回退到启动快捷方式。开启/关闭时移除重复入口，启动时不改写旧入口；安装时迁移留待第四阶段。
- 日志包任务删除默认源日志包和解压文件夹，源包缺失时仍可删除结果；名称包含 `diag_` 的目录任务只删除自身解压文件夹。继续原生确认，混选仅源包时跳过目录任务。任务事件、快照和恢复中的 `can_delete` 由核心重新计算，不信任前端提供的资格。核心只接受已知任务 ID，执行前保护活动任务、其它父子目录输入、监控根目录和涉及链接的路径；分析/清理进行中拒绝删除，不在请求超时之后执行迟来的删除。移除任务保留文件。
- 手动清理展示解压目录，默认保留源包；仅开启「同时删除源日志包」时列出按处理记录核对的对应源包。忽略保留天数，确认期间范围扩大则取消并要求重新确认。`cleanup_list` 在 `mode="all"` 时的 `outputs`、`sources` 始终返回 JSON 数组，无候选或保留源包时返回 `[]`，不返回 `null`。目录输入仅名称含 `diag_` 的目标自身可删除，继续保护其它输入、监控根和链接。
- 报告打开前继续按完整路径核对并复用已有标签；Shell 打开后的短暂确认只读当前标签，不恢复/最小化浏览器、不切换候选或反复抢前台。主动查找只允许恢复有目标标题或本会话曾核对目标路径的最小化窗口，不扫描恢复所有无关窗口。首次遇到最小化且目标藏在非当前标签、没有已确认窗口线索时，可能回退 Shell 打开新标签；这是避免无证据唤醒无关窗口的保守边界，标题相同仍必须核对完整路径。
- 核心失联在原窗口内提示，活动项标记中断；恢复创建新核心，未完成项可重试。核心属于 Windows Job Object，正常退出先取消并等待，前端异常退出由系统终止核心及其子进程。

## 管道协议

重定向 stdin/stdout 使用 UTF-8 JSON，每行一条；stderr 只用于核心错误日志。请求 `id` 对应回复 `id`；异步 `task`、`alert`、`log`、`removed`、`clean_done` 事件与回复可交错，由写锁确保完整 JSON。`alert` 仅在坏包失败任务更新之后发送一次，复用该任务快照的 `source`、`error`，普通失败、快照及恢复不发送提醒。任务 ID 独立于请求 ID，并在核心重启后避免冲突。

请求包括 `initialize`、`snapshot`、`restore`（第三阶段新增，仅登记当前窗口任务，不恢复队列）、`config`、`monitor`、`scan`、`enqueue`、`archive_inputs`、`existing`、`scan_candidates`、`scan_folder`、`cleanup_list`、`cleanup`、`delete`、`remove`、`shutdown`。`archive_inputs` 只读展开本次所选路径，不修改监控清单；扫描失败不返回部分批次，成功后由前端复用 `enqueue(mode="reanalyze")` 表达本次明确手动分析意图。主窗拖入、悬浮球拖入、文件选择、Shell 分析（含启动参数和单实例转交）及任务“重新分析/重试”共用该意图：不按成功历史过滤，但正在分析或已排队的同包不重复添加。`enqueue(mode="new")` 保留仅接收未成功输入的协议语义，不用于这些手动入口；自动监控和监控目录补扫继续沿用原去重规则。旧客户端缺少模式时保留原手动分析语义。`existing` 保留监控目录限制。配置请求是已有配置的字段补丁；删除请求传任务 ID 和范围 `0=源包/1=解压文件夹/2=两者`，不接受任意文件路径。

`scan_candidates(root)` 只读返回 `found/skipped/candidates`，每项包含 `path/size/mtime_ns`，按修改时间从新到旧排列。`scan_folder(root, mode="selected", paths=[...])` 只提交明确选择的包；空选择、无效模式、越界、链接、Temp 或文件信息无法读取时拒绝整批，提交时重新核对监控清单及成功/活动记录。两者在后台执行，25 秒扫描超时不提交任务。原 `scan_folder(root)` 保留显式批量扫描兼容，不再由更新重启自动调用。选择或补扫多个不同包时任务增加可选 `suppress_auto_open=true`，稳定等待、重试、事件和快照保留此标记，WinUI 只更新列表；单包及缺少字段的旧快照继续沿用完成后设置。该标记不写入用户配置或处理记录，也不影响手动打开结果及坏包提醒。本次实测见[按需扫描与轻量说明](WINUI_MONITORING.md#按需扫描与轻量说明2026-10-11)。

`initialize`、`snapshot` 和终态事件复用处理记录恢复目录历史，任务增加可选 `extracted_at`、`historical` 与 `output_state`。`historical` 用于禁止自动打开与告警重放；`output_state` 区分可访问、已缺失和暂不可访问。确认输出目录缺失的结果不恢复展示，也不计入最近或全部记录数量，内部去重记录保留；暂不可访问时保留并提示。`recent_count` 控制 WinUI 聚合后的最近结果展示（默认 5，1–20），核心仍返回全部有效历史与独立任务，管道和处理记录格式不变；`remove` 保存按输出路径生效的隐藏标记并移除同目录已结束任务，活动和待重试任务由核心保护。具体行为见[任务历史与报告归属](WINUI_SESSION.md)。

## 验证与阶段边界

手动原包归档新增 `archive_preview`、`archive`、`archive_cancel`；前端确认服务端预览后，核心串行执行完整复制、保存映射和删除原包，归档事件独立于分析完成事件。任务的 `can_archive/archive_state/archive_hint` 由核心刷新；归档不改变报告路径和分析时间。配置、记录字段、恢复及入口规则见[原包归档](WINUI_ARCHIVE.md)。现有 `archive_inputs` 仍只发现待分析包。

```powershell
python scripts/verify_winui_cli.py
powershell -NoProfile -STA -ExecutionPolicy Bypass -File scripts/verify_scan_selection.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_winui_core.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_ui_preview.ps1 `
  -PreviewExe dev-data/winui/app/UGREEN-NasDiag.exe `
  -OutputDirectory dev-data/winui/preview-regression
```

核心 UI 验证在独立临时目录执行真实分析和删除，不写用户正式自启入口。自启测试只写独立测试注册表键/快捷方式，验证路径引用、静默参数和入口互斥，不代表已实测 Windows 登录流程或注册表策略拒绝。测试目录保留以便复核。

本机实测环境为 Windows 11 专业版 26200、100% 缩放。实际主窗口、设置、运行日志、损坏包删除、保存失败、快捷键冲突和核心中断截图位于 `dev-data/winui/verification`；逐项记录为 `core-results.json` 和 `cli-results.json`。第一阶段界面回归单独记录在 `dev-data/winui/validation.json` 和 `preview-regression`。Windows 10、150%/200%、跨屏、高对比度、Explorer 重启后的托盘恢复及实际登录自启仍需实机验收。

2026-10-06 本次验证结果：

| 检查 | 结果 |
|---|---|
| 统一入口构建 | Go 全部测试、`go vet` 通过；.NET 分析器/编译 0 警告、0 错误 |
| 真实 WinUI 与核心 | 47 项通过，9 张实际运行截图；包含暂停/恢复、损坏包删除、配置回退、报告丢失、快捷键冲突、静默启动、托盘驻留、单实例和核心清理 |
| CLI | 6 项通过，原退出码及相对输入路径报告已核对 |
| 自启适配 | 6 项隔离检查通过，验证 Run 与 Shell 快捷方式及中文/空格路径 |
| 界面回归 | 224 项通过，44 张实际示例窗口截图；包含 580×440 设置窗口尺寸及四个分类的控件裁切检查 |
| 删除与清理保护 | 活动队列、目录输入、Windows 目录联接及清理确认范围变化通过测试 |

关键截图：[真实结果](../dev-data/winui/verification/03-main-real-result.png)、[独立设置](../dev-data/winui/verification/02-settings-monitor.png)、[损坏包](../dev-data/winui/verification/05-failure.png)、[删除确认](../dev-data/winui/verification/06-delete-confirm.png)、[核心中断](../dev-data/winui/verification/09-core-interrupted.png)。

以上记录保留第二阶段验收事实。上述后续会话规则已在[第三阶段](WINUI_SESSION.md)完成，当前实现以第三阶段记录为准。第二阶段交付时监控采用旧规则：递归 TGZ/TGZ.TEMP、启动后创建且至少 1KB、2 秒轮询，不处理停机新增包；手动分析也支持 TAR.GZ，后续统一自动发现范围。不能把这一版视为第三阶段会话规则的完整交付。

第四阶段仍需 Inno Setup 安装包、升级与自启迁移、卸载保留数据和目标系统完整验收。

以上为第二阶段交付时的边界；安装包及后续实测已在[第四阶段安装记录](WINUI_INSTALLER.md)交付。

## 悬停原因与失败项操作验收（2026-10-18）

Windows 11 专业版 26200，`python build_release.py --winui --no-deploy` 通过全部 Go 测试、`go vet` 和 .NET 隔离检查，WinUI 编译 0 警告、0 错误。最终短文案的真实控件校验 [8 项](../dev-data/winui/failure-tooltip/copy-final/results.json)通过；独立数据目录及安装测试身份下，真实前端与核心的 [19 项](../dev-data/winui/failure-tooltip/core-focused-uia/results.json)通过，覆盖失败包只保留删除、混选过滤、取消保留原包、D→C 跨卷归档、报告内容保留、实际删除及重启恢复。本轮核心验收使用 UI Automation 操作真实控件，不包含鼠标输入及截图。

原生悬停显示专项 [105 项、10 张截图](../dev-data/winui/failure-tooltip/display-focused/results.json)通过，覆盖 100%/150%、浅色/深色及系统高对比度，核对图标和文字触发、长原因换行、360 DIP 宽度、屏幕边界、文件名不遮挡、布局稳定与移出收起；缩放及高对比度已恢复。200% 为当前显示器不支持的缩放，Windows 10 及跨显示器未实测。

完整界面回归在监控目录说明的 Escape 焦点检查中断；后续鼠标复核期间，输入桌面被另一项验收切换，未将完整界面回归记为通过。最终短文案另通过上述控件校验；构建日志和本轮现场均位于忽略目录 `dev-data/winui/failure-tooltip`。未改动正在运行的正式程序或用户数据，未提交或发布。
