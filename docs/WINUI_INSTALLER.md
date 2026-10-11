# WinUI 3 第四阶段：安装交付与验收

本阶段交付当前用户 Inno Setup 安装包，包含 WinUI 前端、隐藏 Go 核心、.NET 10 和 Windows App SDK 2.5.1 自包含运行文件。保持 600×400 主窗口、580×440 独立设置窗口及原生 Desktop Acrylic；诊断算法、HTML 报告、解压文件夹和报告路径保持现有实现。

实际 150% 验收发现原生 TitleBar 将系统按钮的物理像素留白再次缩放，导致设置远离最小化。现按 XAML 缩放换算模板留白列，并在缩放变化时更新；保留原生按钮与拖动。新增位置及真实鼠标点击检查，100%/150% 和高对比度均通过。修复前失败记录保留在 `dev-data/winui/installation/display-before-fix`。

## 构建与安装

按 [开发指南](DEVELOPMENT.md) 准备 Windows x64 的 `installer` 范围后运行统一入口；工具链与全部项目依赖采用已核对的最新稳定版：

```powershell
python build_release.py --installer --no-deploy
```

安装包按版本命名为 `release/UGREEN-NasDiag-<版本>-Setup.exe`。它使用中文原生安装向导，当前用户安装，不要求管理员权限；开始菜单快捷方式默认创建，桌面快捷方式默认不选。安装最低系统版本为 Windows 10 22H2（19045），支持 Windows 11 x64。

默认目录：`%LOCALAPPDATA%\Programs\NasDiag`。前端仍名为 `UGREEN-NasDiag.exe`，核心为 `ugreen-diag-core.exe`，其余运行时和界面资源必须保留在同一目录。安装资源排除调试符号、日志、配置、处理记录和外部规则。

安装器继续跳过欢迎页，完成页通过原生 `WizardImageFile` 显示 656×1256 的透明机器人插画，保持 164:314 的图像比例；其它向导页面使用现有品牌图标。所有步骤的标题与说明沿同一左侧基线排列，复选框保留原生缩进；布局使用向导实际缩放后的尺寸。插画不增加操作步骤或改变安装、升级、卸载行为。资源及制作提示见[插画资源](ILLUSTRATIONS.md)。

`--installer` 隐含 `--winui`；`--ui-preview` 不能与安装包构建组合。Go 核心每次构建都重新生成并核对 Windows 版本资源，避免沿用旧版本和原单 EXE 名称。默认不带参数的构建仍生成旧版单 EXE，不被 WinUI 产物覆盖。

Inno 编译器按 `ISCC` 环境变量、PATH、`envs/inno/ISCC.exe` 及标准安装目录查找。历史安装验收使用 Inno Setup 6.7.3（2026-10-06）；当前环境版本以开发指南为准。运行安装后的软件不依赖开发工具，也无需额外安装应用运行时。

2026-10-10 起使用 Inno Setup 7.1 稳定版和 `SetupArchitecture=x64`，生成原生 x64 安装器并启用高熵 ASLR；AppId、当前用户安装、64 位登记方式及升级/卸载数据保护沿用原实现。此架构调整需用隔离安装和升级验收确认，不改向导操作流程。

2026-10-10 已通过新工具链构建、40 项隔离生命周期检查，以及从真实 Inno 6 x86 安装器向 x64 安装器覆盖升级和卸载的专项验证；用户配置与处理记录保持原字节。具体环境与未验证范围见 [本次迁移记录](DEVELOPMENT.md#本次环境迁移验证2026-10-10)。

## 升级、自启与卸载

安装 AppId 固定为 `{92F5D547-7D7E-40D1-A724-3FC2D11A97B0}`，覆盖升级沿用已有安装位置和快捷方式偏好。升级及卸载前从托盘完全退出；前端的 GUI、托盘和 CLI 生命周期均持有安装互斥量，安装器不强制关闭任务。取消运行中的卸载不会先删除自启入口。

安装完成后，隐藏的安装入口复用现有自启适配，按以下规则迁移：

- 有效 `config.json` 的 `autostart` 优先，配置文件原字节保持；新安装没有旧入口时不开启自启。
- 没有旧配置字段但 Run 或启动快捷方式已启用时，只补入启用偏好。新入口指向安装后的同名 EXE，并带 `--silent`；移除重复快捷方式。
- 有效关闭偏好清除陈旧入口，不因为曾有旧入口而重新启用。
- 旧自启 EXE 旁的 `rules.json` 只在目标没有外部规则时迁移，不覆盖安装目录中已有的用户规则。
- 配置损坏时保留原文件并提示修复；安装入口结果和中文错误写入用户数据目录的 `installer.log`。

数据继续使用 `%APPDATA%\ugreen-tgz-monitor` 的配置、处理记录和运行日志。规则优先级保持：EXE 同目录 → `%APPDATA%\ugreen-Log-Analyzer` → 内置规则。新配置完成后默认打开报告，已有 `none/report/folder/both` 及其它有效设置全部保留。

卸载移除已部署的程序组件、快捷方式和本安装拥有的自启入口。若同名自启入口已经改为其它程序，则保留。设置、处理记录、外部规则、源日志包、日志文件夹、解压文件夹及报告均保留；旧程序目录也不删除。重新安装沿用保留的偏好。

资源管理器开关同时维护 `NasDiag.Analyze` 和 `NasDiag.Archive`。升级刷新两种命令的安装路径；取消选择或卸载仅删除仍属于当前安装的动词，保留被其它安装接管的入口。归档文件夹及其中原包属于用户数据，卸载保留；使用规则见[原包归档](WINUI_ARCHIVE.md)。

## 验收方式与记录

安装生命周期验收使用相同安装脚本和最终自包含产物，但使用独立测试 AppId、TEMP 安装/数据目录及 HKCU 测试键。测试键不是正式 Run 项，测试快捷方式也不放入真正的 Startup。验证安装器完成页的“打开 NAS诊断助手”也显式传入测试数据目录，不能依赖自动化脚本取消勾选来隔离。UI 和 CLI 验证从该安装目录启动，真实分析、删除及配置变更仅发生在脚本创建的隔离目录。

```powershell
python scripts/verify_winui_installer.py
# installer-results.json 中 executable 为本次隔离安装后的程序路径。
python scripts/verify_winui_cli.py --executable "<安装后的 EXE>" --output dev-data/winui/installation/cli
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_winui_core.ps1 `
  -Executable "<安装后的 EXE>" -Output dev-data/winui/installation/core
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_ui_preview.ps1 `
  -PreviewExe "<安装后的 EXE>" -OutputDirectory dev-data/winui/installation/preview
```

2026-10-07，Windows 11 专业版 26200 实测：

| 检查 | 结果与范围 |
|---|---|
| 统一入口 | Go 全部测试、`go vet`、Windows 核心版本资源及安装构建通过；.NET 静态分析/编译 0 警告、0 错误；旧版单 EXE 兼容构建通过 |
| .NET 隔离检查 | 17 项通过，包括自启适配、报告文件身份及安装迁移/卸载 |
| 安装生命周期 | 26 项通过，包括首次安装、中文空格路径、版本登记、旧核心覆盖修复、数据和外部规则保留、自启迁移、运行中阻止升级/卸载、重新安装和其它程序入口保护 |
| 安装后真实核心 | 71 项通过，13 张实际截图，覆盖分析、监控会话、报告归属、受保护的删除、配置回退、快捷键冲突、托盘及核心恢复 |
| 安装后 CLI | 6 个场景通过，核对成功/帮助 0、分析失败 1、参数错误 2、损坏包 3 及相对输入路径生成报告 |
| 安装后界面回归 | 224 项通过，44 张实际示例窗口截图，覆盖标题栏、菜单同步、失败删除、多选、日志展开/收起、长名称、窄窗口、独立设置及深色 |
| 显示实测 | 30 项通过，6 张截图；实际切换 100%/150% 系统缩放和高对比度，核对 DPI、标题栏设置对齐和实际鼠标点击、主操作、日志和设置四分类无裁切，结束后确认系统设置恢复 |
| 日志动画专项 | 12 轮展开/收起、96 个采样均无窗口或列表位移；记录为 `log-probe/samples.json` |

完整 UI 回归曾遇到动画采样与选择模式切换时的瞬时读取失败。专项记录捕获了窗口在两次读取之间缩放的情况；验证脚本现只组合窗口尺寸一致的采样，仍检查所有采样的左上角，并至少要求三个稳定采样。选择模式等待切换状态与批量栏同时更新后再检查，最终完整回归通过。失败时保留诊断采样和实际截图，避免把旧的成功记录当作本次结果。

升级验收通过模拟 `0.9.0` 卸载登记和旧核心占位文件，检查同一 AppId 覆盖恢复；没有使用实际已发布的 `0.9.0` 安装包。自启验证核对 Run、Shell 快捷方式及迁移行为，不代表实际 Windows 登录流程已测试。

逐项记录位于 `dev-data/winui/installation`：`installer-results.json`、`cli/cli-results.json`、`core/core-results.json`、`validation.json`、`display/display-results.json`。本次安装向导截图在 `wizard`，安装后的真实分析截图在 `core`，完整 UI 示例回归在 `preview`。验收后卸载隔离测试安装并移除它的登记及测试键，保留临时测试数据供复核；清理记录为 `cleanup-results.json`。

[验证汇总](../dev-data/winui/installation/verification-summary.json)列出最终产物、检查数量、65 张实际截图及未实测范围。

截图入口：

- [主窗口：真实分析结果](../dev-data/winui/installation/core/03-main-real-result.png)
- [独立设置：自动监控](../dev-data/winui/installation/core/02-settings-monitor.png)
- [监控菜单](../dev-data/winui/installation/preview/monitor-menu.png)
- [多选与批量操作](../dev-data/winui/installation/preview/tasks-selected.png)
- [统一运行日志](../dev-data/winui/installation/core/04-running-log.png)
- [损坏日志包](../dev-data/winui/installation/core/05-failure.png)
- [原生删除确认](../dev-data/winui/installation/core/06-delete-confirm.png)
- [核心中断](../dev-data/winui/installation/core/09-core-interrupted.png)
- [150% 主窗口](../dev-data/winui/installation/display/main-150.png)
- [高对比度主窗口](../dev-data/winui/installation/display/main-high-contrast.png)
- [高对比度设置](../dev-data/winui/installation/display/settings-high-contrast.png)
- [安装向导](../dev-data/winui/installation/wizard/installer-directory.png)

本机显示器系统缩放上限为 175%，200% 未实测。Windows 10、跨显示器 DPI、实际登录自启及 Explorer 重启后的托盘恢复仍未实机验证。`go test -race` 因当前 CGO 禁用且无 C 编译器未成功执行；普通 Go 测试和 `go vet` 已通过。

本阶段完成本地安装交付，安装包未签名、未发布。
