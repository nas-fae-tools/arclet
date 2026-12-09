# NAS诊断助手 v1.0.x 历史验收

现行 Rust + Tauri 开发与验证见 [开发指南](DEVELOPMENT.md)。

2026-10-07，本次功能面向当前 WinUI 主界面，版本使用 1.0.0。保留工作树已有改动，完成本地构建与验收；未推送或发布。

本文保留当时的规则加载和验收记录；当前分析仅使用内置规则，旧外部规则文件保留但不再生效，见[使用指南](USAGE.md#内置规则)。

## 最终行为

- 主界面和空列表共用普通“分析…”入口。系统 IFileOpenDialog 可混选日志包与目录，仅使用原生“打开 / 取消”；双击目录仍浏览，文件名输入框保留系统校验与键盘提交。
- 目录在后台递归查找 `.tgz`、`.tgz*.temp`、`.tar.gz`。按绝对路径去重，跳过链接和每个所选根目录下的 `Temp`；直接选择与扫描发现的同一包只入队一次。扫描只读，不改监控清单或处理记录。完整成功后每包独立入队，空目录明确提示，失败整批不入队。底栏长路径可悬停查看完整中文原因，原文同步保留在运行日志。
- “系统日志”增加普通信息项“MCU版本”。支持 `mcu_ver:13` 和冒号两侧空格，只保留日志时间最新的一条记录，保留其原文、时间、来源、行号与现有折叠布局；重复和历史版本不再分别展示。只有硬件型号确认是 DH4300 Plus 时，根据最新记录以 15 为最新基准：低于 15 提示升级，15 提示已是最新，高于 15 提示核对发布信息。其它与未知型号只保留证据。旧外部规则只在内存中补齐，已有 MCU 规则沿用，用户规则文件不改写。
- 运行日志使用原生只读 RichEditBox 的内部滚动区。上下拖选越过边缘可继续滚动，支持 Ctrl+A / Ctrl+C；追加日志保留选择，选中文字时暂缓自动跟随，清除选择后恢复。“自动滚动”放在展开后的标题右侧，收起时隐藏，不独占内容行。
- 主窗口和设置窗口均将标题栏图标与标题的间距缩至 8 逻辑像素，保留原生标题栏、拖动与系统按钮。

| 项目 | 名称 |
|---|---|
| 窗口、托盘、快捷方式、卸载列表 | NAS诊断助手 |
| 主程序 | `UGREEN-NasDiag.exe` |
| 安装包 | `UGREEN-NasDiag-1.0.0-Setup.exe` |
| 新安装默认目录 | `%LOCALAPPDATA%\Programs\NasDiag` |

升级继续使用原 AppId `{92F5D547-7D7E-40D1-A724-3FC2D11A97B0}` 和已登记的安装位置。迁移自启及指向本安装旧前端的快捷方式，仅清理本安装已知的旧前端组件。设置、外部规则、处理记录与诊断文件保留；运行互斥量保护安装与卸载，不强制结束任务。拖入已解压目录和 CLI 的直接目录分析保持原有语义。

## 验收记录

2026-10-11 起，内存、MCU 与 SATA 的结构化诊断参数统一维护在内置 `rules.json` 的 `diagnostics` 中。MCU 默认仍为 DH4300 Plus / 15，匹配条目从原 `files/keywords` 读取；建议在最新证据和硬件型号确认后生成，HTML 只展示结果。SATA 默认型号、识别词和建议保持原行为，核心继续核对最新清单完整性。存储报错沿用现有规则及严格定位、归并算法。

旧外部规则和用户修改继续保留，缺失参数从内置规则补齐；单项参数错误不替换其它有效规则，也不改写用户文件。规则覆盖、错误隔离及单个任务不重新读取规则为当时的回归范围；当前规则说明见[内置规则](USAGE.md#内置规则)。下面表格保留 2026-10-07 的原验收范围。

本机环境：Windows 11 专业版 10.0.26200 x64。安装验收使用独立测试 AppId、TEMP 安装目录和 HKCU 测试键；界面验证从该安装目录运行。最终覆盖安装逐字节核对主程序、前端 DLL 和 Go 核心与最新构建产物一致；Windows 文件描述与产品名称均为“NAS诊断助手”，产品版本为 `1.0.0`。

| 验证 | 结果与证据 |
|---|---|
| 构建与静态检查 | `python build_release.py --installer --no-deploy` 成功；全部 Go 测试、`go vet` 通过；.NET 编译与分析 0 警告、0 错误，32 项隔离检查通过 |
| MCU 与扫描核心测试 | 包含给定样例、13/14/15/16 版本提示、按时间仅保留最新一条（跨文件、乱序、时区与微秒精度）、轮转与压缩 syslog、其它/未知型号、外部规则不改写；包含混选、重复路径、子目录、格式、空目录、取消、真实 NTFS 权限错误与只读协议。真实 Windows 目录联接的跳过与显式拒绝测试通过；文件符号链接测试因账户缺少创建权限跳过 |
| 安装生命周期 | 32 项通过；首次安装、旧名称覆盖升级、沿用非默认安装位置、快捷方式/自启迁移、数据保留、互斥保护及重装偏好；[记录](../dev-data/winui/nasdiag-installation-final/installer-results.json) |
| 最终产物覆盖安装 | 通过；[产物核对](../dev-data/winui/nasdiag-installation-final/final-payload-results.json) |
| 隔离安装清理 | 程序及测试卸载登记已移除，测试自启键已清理；保留配置、验收数据与截图，没有本次核心孤儿进程；[清理记录](../dev-data/winui/nasdiag-installation-final/cleanup-results.json) |
| 原生选择与扫描界面 | 54 项通过；多包、多目录、混选、递归、中文空格路径、取消、空目录、真实权限错误、目录双击浏览，文件名输入框的键盘提交与鼠标确认均通过；[记录](../dev-data/winui/nasdiag-installation-final/inputs/analysis-inputs-results.json) |
| 日志选择与复制 | 11 项通过；上下真实鼠标拖选、系统剪贴板复制、选择与位置保持、只读保护、恢复跟随及标题开关；[记录](../dev-data/winui/nasdiag-installation-final/log-selection/log-selection-results.json) |
| WinUI 界面回归 | 232 项通过、45 张真实截图；标题栏拖动、设置、浅色/深色、窄窗口、多选、删除、运行日志及帮助；[记录](../dev-data/winui/nasdiag-installation-final/validation.json) |
| 真实核心与 CLI | 核心 84 项通过、15 张截图，包含真实分析、日志跟随、监控暂停/恢复、删除保护、服务恢复和正常退出；CLI 6 个场景通过，直接目录分析与退出码保留；[核心记录](../dev-data/winui/nasdiag-installation-final/core/core-results.json)、[CLI 记录](../dev-data/winui/nasdiag-installation-final/cli/cli-results.json) |
| 显示与标题 | 显示 54 项通过、9 张截图，100% / 150% 实际缩放、存活窗口动态缩放与高对比度，系统设置已恢复；另完成设置深色与 560 像素窄窗口检查；[显示记录](../dev-data/winui/nasdiag-installation-final/display/display-results.json)、[标题截图记录](../dev-data/winui/nasdiag-installation-final/titlebars/titlebar-results.json) |

本次结果单独记录，未沿用其他 WinUI 文档中的历史检查数量。界面预览使用明确标注的示例数据；原生选择与核心验收使用本次创建的真实日志包。

## 实际截图

- [紧凑日志标题与主窗口](../dev-data/winui/nasdiag-installation-final/log-selection/01-header.png)
- [向下拖选](../dev-data/winui/nasdiag-installation-final/log-selection/02-drag-down.png)
- [向上拖选](../dev-data/winui/nasdiag-installation-final/log-selection/03-drag-up.png)
- [深色日志标题](../dev-data/winui/nasdiag-installation-final/log-selection/04-dark-header.png)
- [设置窗口的紧凑标题](../dev-data/winui/nasdiag-installation-final/preview/settings-general.png)
- [设置窗口深色](../dev-data/winui/nasdiag-installation-final/titlebars/02-settings-dark.png)
- [设置窗口窄窗口](../dev-data/winui/nasdiag-installation-final/titlebars/03-settings-narrow.png)
- [原生系统窗口混选日志包与目录](../dev-data/winui/nasdiag-installation-final/inputs/03-mixed-selection.png)
- [扫描失败的完整路径与中文原因](../dev-data/winui/nasdiag-installation-final/inputs/08-permission-error-detail.png)
- [MCU 报告的原文、来源与升级提示](../dev-data/winui/nasdiag-installation-final/mcu-report.png)

## 验证边界

Windows 10、跨显示器移动和实际 Windows 登录自启未实测；本机显示器不支持 200% 缩放，未将其记为通过。自启已验证注册表与快捷方式迁移、路径引用、静默参数和有效关闭偏好；不把隔离入口测试视作登录流程验证。安装验证结束后仅卸载本次隔离程序并清理其测试注册表键，保留测试数据、报告与截图；正式安装及自启入口不修改。

## 规则统一验收（2026-10-11）

本次在 Windows x64 上验证内置规则统一，版本保持 `1.0.7`。分析器测试覆盖 MCU 基准 16 及三种模板、内存来源和 DMI 类型替换、SATA 型号和识别词替换、缺失字段补齐、单项错误隔离、用户文件不改写及任务中途修改规则后下一任务生效。原最新记录、时区、轮转日志、SATA 恢复与截断清单、完整 DMI 原文、换盘换位及不同卷严格归并的回归继续通过。

通过统一入口分别执行 `build_release.py --no-deploy` 和 `build_release.py --winui --no-deploy`；全部 Go 测试和 `go vet ./...` 通过，WinUI 编译 0 警告、0 错误，隔离 .NET 检查通过。旧版与 WinUI CLI 各验证版本、帮助、未知参数、缺失输入、损坏日志包和目录分析六个场景，退出码与报告生成符合预期：[旧版结果](../dev-data/diagnostic-rules/legacy-cli/cli-results.json)、[WinUI 结果](../dev-data/diagnostic-rules/winui-cli/cli-results.json)。CLI 使用独立 APPDATA。

WinUI CLI 首轮 `-version` 曾返回“启动分析失败：无法管理分析服务生命周期。”；原样重跑六项全部通过，原因尚未确认，未修改生命周期实现。本次未做真实窗口或浏览器视觉验收，未重新验收安装、自启及文件关联；工作区原有无关改动保留，未提交、推送或发布。
