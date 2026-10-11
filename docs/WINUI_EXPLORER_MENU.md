# 资源管理器单选右键菜单

安装器默认勾选“添加资源管理器右键分析与归档菜单”，升级保留上次选择。选中一个日志包或文件夹后，可使用“用 NAS诊断助手分析”或“用 NAS诊断助手归档”。Windows 11 使用新式菜单时，入口位于“显示更多选项”；使用传统菜单时直接显示。多选时隐藏入口，不添加文件夹空白处菜单。

支持 `.tgz`、`.tar.gz` 和文件名包含 `.tgz` 且以 `.temp` 结尾的日志包，大小写不敏感。右键文件夹与程序内“分析…”一致：递归发现文件名包含 `diag_` 的日志包，不直接分析已解压目录；链接与根目录下的 `Temp` 仍沿用现有扫描规则。显式选择日志包允许改名。

归档入口只处理一个原包，或从核心处理记录能唯一定位原包的结果目录；不会递归归档目录内的包。它显示主窗口，使用与任务行、右键和批量工具栏相同的预览、确认、进度及取消流程。未设置归档目录时先进入设置。只移动原包，报告留在原位置，具体规则见[原包归档](WINUI_ARCHIVE.md)。

## 分析入口的后台行为

- 未启动时后台建立主实例，等待核心初始化后扫描和入队；连续提交的请求暂存在内存中，逐个处理。
- 已运行时转交到当前实例，不显示隐藏窗口、不激活已有窗口。完成后打开报告或文件夹的行为沿用用户设置。
- 空目录、输入失效、服务失败或更新准备会显示中文操作反馈、写入统一运行日志；悬浮球可见时在球旁气泡显示通知，关闭或不可用时回退普通系统通知。Windows 通知设置可能抑制系统提示，可从托盘或悬浮球打开窗口查看完整原因。
- 启动转交失败使用中文启动错误提示；旧版本或不同权限的实例不会被强行接管。失败请求不会在之后自动重试。

## 安装与实现

只在当前用户 `HKCU\Software\Classes` 下注册独立动词 `NasDiag.Analyze` 和 `NasDiag.Archive`，不修改默认文件关联。`AllFilesystemObjects` 配合规范 AQS 文件名条件过滤日志包，兼容 Windows 11 将有效 TGZ/TAR.GZ 作为压缩文件夹呈现的行为；`Directory` 提供真实文件夹入口。所有入口设置 `MultiSelectModel=Single`，直接调用带引号的 EXE 和 `%1` 路径，不经过命令解释器。

专用 GUI 参数是 `--shell-analyze <路径>`、`--shell-archive <路径>`，每次只接受一个输入且两种操作不能混用。原 CLI 路径参数、输出及退出码不变。开发验证可同时使用 `--data-dir <目录>`。预览模式不注册菜单、不执行实际分析或归档。

单实例组件保留原 TCP `HELLO/SHOW` 行为，分析请求通过当前用户、当前会话的命名管道转交。管道启用 `CurrentUserOnly`，接收确认只代表请求已暂存，不代表分析成功；路径扫描和入队仍使用已有 `archive_inputs`、`enqueue` 接口。

管道在主实例生命周期内保持 `FirstPipeInstance` 独占，每次连接结束后断开并复用。完全退出会取消未完成的 TCP 与管道读取，异步等待两路监听结束后关闭窗口；不在退出期间重建管道，也不阻塞 UI 线程等待监听。桌面回归覆盖连续 100 次在转交完成、等待连接和读取未完成请求时退出并立即重启，以及请求超时后的再次转交。

归档通过同一命名管道传递 `{action:"archive",path:"..."}`，旧分析路径字符串协议继续兼容。归档必须由主实例完成核心预览并等待用户确认；接收转交不会直接移动文件。

升级启用菜单时刷新 EXE 路径。取消勾选或卸载时核对实际调用命令，只删除本安装拥有的动词；指向其它版本的入口保留。便携版没有菜单注册开关。

## 验证

```powershell
dotnet run --project desktop/Ugreen.Desktop.Tests -c Release -p:RunAnalyzersDuringBuild=true
python scripts/verify_winui_installer.py --payload dev-data/winui/app
pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/verify_shell_analysis.ps1
pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/verify_shell_archive.ps1
python scripts/verify_winui_cli.py
```

桌面测试使用独立注册表键、端口与管道；真实 Shell 菜单枚举使用随机临时动词。安装测试使用隔离 AppId 和数据目录。实际 Explorer 验收使用随机临时菜单和 `--data-dir`，结束后核对并删除测试入口；仅关闭本次创建的程序与 Explorer 窗口。单实例端口被其它程序使用时不运行此验收，不关闭已有实例。

原生窗口结果写入 `dev-data/shell-analysis/verification/shell-analysis-results.json`；安装与 CLI 结果位于对应脚本的输出目录。Windows 10 的实际 Explorer 行为需在 Windows 10 设备单独验收，不能用 Windows 11 结果代替。

当前实际 Explorer 验收（2026-10-09）：Windows 11 上 50 项检查通过，覆盖格式和目录入口、单选点击后台生成报告、多选及混选隐藏、窗口显示状态保留、损坏包与服务失败反馈。Windows 10、右键请求恰逢更新准备以及各完成后打开设置的实际系统行为尚未单独验收。

原包归档专项（2026-10-11）：Windows 11 上 16 项真实 Explorer 检查通过，覆盖冷启动、后台分析实例转交、确认、取消、执行及临时菜单清理；安装生命周期 45 项通过，涵盖两种动词的升级路径与归属保护。完整覆盖及限制见[归档验收记录](WINUI_ARCHIVE.md#本次验收2026-10-11)。

管道退出回归（2026-10-11）：旧实现已在本地复现退出后“管道忙”；修复后连续 100 次退出重启及未完成请求超时后的转交通过。Windows 11 上 8 轮真实窗口正常关闭并立即重启通过，包含未完成 TCP 和管道请求，全程无需强制结束进程。最终安装包构建、全部 Go 测试、`go vet`、.NET 隔离检查及 CLI 6 项通过，编译零警告、零错误；真实 Explorer 分析 50 项、归档 16 项和原包归档 28 项重新验证通过。

开发工具采用 MSIX 隔离注册表时，直接启动的子进程注册成功也可能只写入开发环境的视图，实际 Explorer 看不到。本脚本通过当前用户的 WMI 进程创建服务执行临时菜单注册和清理，不提升权限。传统菜单在本机没有 UIA 子项，且可由不同的 Explorer 进程承载，因此读取原生菜单文本和坐标后用真实鼠标点击；不能仅检查注册表或按文件夹窗口的 PID 查找弹窗。

实现参考：[微软单选动词说明](https://learn.microsoft.com/en-us/windows/win32/shell/how-to-employ-the-verb-selection-model)、[规范 AQS 语法](https://learn.microsoft.com/en-us/windows/win32/search/-search-3x-advancedquerysyntax)、[当前用户命名管道选项](https://learn.microsoft.com/en-us/dotnet/api/system.io.pipes.pipeoptions?view=net-10.0)。
