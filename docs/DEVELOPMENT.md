# Windows 开发与迁移验收

合并版使用 Go 分析引擎和 Windigo v0.2.7 原生窗口，统一版本为 1.0.0。运行不依赖 Python、tkinter、WebView2 或独立分析器进程。

## 环境与构建

需要 Windows 10/11 x64、Go 1.27.1+、Python 3 和 goversioninfo v1.7.0。Python 只编排构建，构建脚本只使用标准库。
工具链版本以根目录 `go.mod` 为准，CI 使用同一版本；默认 `GOTOOLCHAIN=auto` 的 Go 启动器按需获取工具链。开发环境不需要修改系统 PATH 或机器级安装。

在仓库根目录运行：

```powershell
go mod download
New-Item -ItemType Directory -Force envs\tools | Out-Null
$buildPreviousGoBin = $env:GOBIN
try {
    $env:GOBIN = "$PWD\envs\tools"
    go install github.com/josephspurrier/goversioninfo/cmd/goversioninfo@v1.7.0
} finally {
    $env:GOBIN = $buildPreviousGoBin
}
python build_release.py --no-deploy
```

构建前从“退出”按钮正常结束正在使用交付 EXE 的本地实例，避免 Windows 锁定文件而无法替换。
脚本运行 Go 测试和静态检查，生成 Windows 版本、图标及 manifest 资源，校验版本后替换 `release\ugreen-NAS-Diag-Tools.exe`。
`release\backup` 按数字版本保留最近 8 个归档。此入口不部署、不发布、不推送。

维护版本只需修改 `internal/buildinfo/version.go` 中的 `Version`；命令行、报告和 Windows 版本资源使用同一版本。
`GO` 和 `GOVERSIONINFO` 可指向明确的本地工具路径；脚本同时支持 PATH 和项目内 `envs\tools\goversioninfo.exe`。

## 从源码运行

```powershell
go run ./cmd/diag-tools
go run ./cmd/diag-tools -d "D:\测试 日志包.tgz" -o "D:\测试 输出"
go test ./...
go vet ./...
```

正式运行配置位于 `%APPDATA%\ugreen-tgz-monitor`。开发时为启动进程临时指定独立 APPDATA，运行结束恢复终端环境：

```powershell
$devPreviousAppData = $env:APPDATA
try {
    $env:APPDATA = "$PWD\dev-data\monitor-dev"
    go run ./cmd/diag-tools
} finally {
    $env:APPDATA = $devPreviousAppData
}
```

独立配置仅用于隔离监控记录和日志；自启写入 HKCU 属于系统交互，验收使用单元测试的独立测试键与快捷方式，不在开发窗口中开启真实自启。
新配置默认不添加监控目录，不开启自启、清理和快捷键。按需要只添加测试目录，退出时使用“退出”，关闭窗口默认隐藏到托盘。

## 实现边界

- `internal/analyzer.Analyze(ctx, options)` 在调用进程内执行，返回实际输出目录、报告路径、文件/命中数和耗时；内部错误不退出进程。
- 单次任务隔离 gzip 明文副本清单、计数和同步对象。取消涵盖解包、日志读取、SQLite 查询与报告写入；任务返回前等待内部工作结束。
- 监控器只有一个分析 worker。坏包告警后跳过，普通失败按原有规则重试；30 分钟超时通过取消执行，不结束应用进程。
- 清理与分析共享操作锁，保护在用、排队和待重试路径。目录输入保存原始路径识别，避免把其中的 HTML 报告当作可删除副本。
- 所有控件、COM、拖放和托盘操作固定在 UI 线程。Windigo 的拖放接口补充 IUnknown/IDropTarget 查询，并固定可重入 COM 数据缓冲；使用 HGLOBAL 句柄读取文件路径。
- CLI 直接调用分析接口；GUI 单实例共用旧端口。报告/目录通过 Windows Shell 打开，分析不调用第二个 EXE。

## 已完成的检查（2026-10-05）

| 项目 | 检查结果与范围 |
| --- | --- |
| 分析回归 | 原有 69 个测试及 main 新增的 RAID 故障成员回归完整保留，只改包名；另有连续任务、坏包后继续、取消后继续、清理隔离、报告保留和解包范围测试；全部包合计 88 个测试通过 |
| Go 工具链 | Go 1.27.1 全部测试、静态检查及统一构建通过；EXE 构建信息确认使用 Go 1.27.1，依赖版本保持不变 |
| 配置与队列 | 旧配置/记录/日志格式、串行执行、启动时间过滤、Temp 排除、重试和清理保护测试通过 |
| CLI | 压缩包、`.tgz*.temp`、`.tar.gz`、大写扩展名、嵌套目录、中文/空格路径、自定义输出、输出捕获及退出码 0/1/2/3 通过 |
| 外部规则 | EXE 同目录优先于原分析器 APPDATA，再使用内置规则，实际报告验证通过 |
| 构建 | Windows x64、CGO=0 构建通过；命令行版本 1.0.0、Windows 文件版本 1.0.0.0 校验通过 |
| 原生窗口 | 主窗口、文件选择分析、帮助、托盘注册及唤起、关闭后隐藏、重复启动唤起通过 |
| 监控与进程 | 独立测试目录中的递归监控生成报告，Temp 不处理；启动和分析期间只有一个应用进程，未启动 Python 或独立分析器 |
| 异常提醒 | Windows 实际气泡显示回调已收到；隐藏模式不显示主窗口或抢焦点；另已捕获真实蓝色→橙色托盘及任务栏闪烁效果 |
| 快捷键 | 实际 Ctrl+Alt+F10 按键打开最近结果窗口，不显示隐藏的主窗口 |
| 自启 | 独立 HKCU 测试键的替换/移除无重复；实际 IShellLink 降级保存目标和静默参数通过，短路径与长路径表示同一文件的情况已复现并验证 |
| 清理 | 真实确认窗口的取消/删除、自动清理静默执行、源包及目录输入保留通过 |
| 旧实例冲突 | 运行隔离的旧监控器时，新版显示“请先退出旧版”，退出码 1；测试实例已关闭 |
| DPI | 本机 100% 实际窗口已查看；真实窗口接收 150%/200% 重排消息后控件边界检查通过 |
| 拖放底层 | Windows 标准 COM 封送、可移动内存、原生 DragEnter/Drop 回调及中文路径回归通过；WM_DROPFILES 实际消息可生成报告 |
| 鼠标拖放 | 使用者于 2026-10-05 实机确认实际鼠标拖入通过 |
| 真实诊断包 | 使用者于 2026-10-05 实机确认真实诊断包分析通过；此项依据使用者反馈，诊断包和报告不入库 |

## 迁移状态与剩余验收

实际鼠标拖入和真实诊断包分析已由使用者实机确认通过。旧 Python 运行与独立构建、预览和说明入口已退出维护，历史版本通过 Git 查阅；已有本地构建产物不删除。

未改变用户显示器缩放设置，实际跨显示器/缩放切换仍未验证。自动测试和模拟包验证、使用者的真实包验证分别记录；本次实机确认覆盖使用者验证的诊断包。

## 构建产物

本地 EXE 位于仓库根目录的 `release\ugreen-NAS-Diag-Tools.exe`。
本机工具路径及验收产物索引可记录在不入库的 `DEVELOPMENT.local.md`。
源码迁移不自动部署或发布版本；正式发布按维护者约定另行执行。

## 共同维护与自动检查

任务分支、PR 审查、代码约定及发布分工见 [共同维护指南](../CONTRIBUTING.md)。
针对 `main` 的 PR 和 `main` 推送会在 Windows CI 中使用 `go.mod` 声明的 Go 版本、Python 3.12 和 goversioninfo v1.7.0 执行 `python build_release.py --no-deploy`。
自动检查涵盖 Go 测试、静态检查、EXE 构建及版本资源；Windows 人工交互与跨显示器 DPI 验收另行记录。
