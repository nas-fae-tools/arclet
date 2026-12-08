# 开发环境与 AI 接手指南

独立 Rust + Tauri 迁移首版的范围、依赖、隔离启动和构建说明见 [desktop-tauri/README.md](../desktop-tauri/README.md)。使用 `python build_release.py --tauri --no-deploy` 或 `--tauri --installer --no-deploy`，不调用 Go/.NET，不改旧版默认构建与更新渠道。当前尚未覆盖完整现版功能。

新 AI 先读根目录 [AGENTS.md](../AGENTS.md)，检查工作区，再按本指南准备环境。Windows 10/11 x64 支持完整开发；Linux/macOS 支持 Go 分析器开发。当前桌面为 WinUI 3/C# 前端加隐藏 Go 核心，旧 Windigo 单 EXE 保留兼容，架构和协议见 [核心接入说明](WINUI_CORE.md)。

## 版本与安装

统一使用最新稳定工具链和项目依赖，下面版本于 **2026-10-10** 从官方来源核对。版本记录在普通项目声明中；新环境按声明恢复，不能通过浮动依赖悄悄改变产品。后续升级再次核对官方稳定版、更新声明并完成对应验证，排除预发行版本。

| 工具 | 本次稳定版本与声明 | 官方安装入口 |
| --- | --- | --- |
| Git | 安装当前稳定版，用于检出和检查改动 | [Git](https://git-scm.com/downloads) |
| Python | 3.15.0+，构建和环境脚本只使用标准库；发布验签另见 `scripts/requirements-publish.txt` | [Python](https://www.python.org/downloads/) |
| Go | 1.27.2+，`go.mod`；CI 读取同一声明 | [Go](https://go.dev/doc/install) |
| .NET SDK | 10.0.401，`global.json`；允许稳定 10.0 系列功能带升级 | [.NET 10 SDK](https://dotnet.microsoft.com/download/dotnet/10.0) |
| Windows SDK 编译工具 | 10.0.28000.2705，桌面项目的 `Microsoft.Windows.SDK.BuildTools` 引用 | [官方 NuGet 包](https://www.nuget.org/packages/Microsoft.Windows.SDK.BuildTools)；由 setup 恢复 |
| goversioninfo | v1.7.0，`scripts/dev.py` | [项目](https://github.com/josephspurrier/goversioninfo)；由 setup 安装 |
| Inno Setup | 7.1.0+，只用于 installer 范围 | [Inno Setup](https://jrsoftware.org/isdl.php)，选择稳定 x64 编译器 |

Windows 安装 Git、Python x64、Go x64 和 .NET 10 x64 **SDK**；安装 Python 时启用命令行入口，打开新终端确认 `python --version`。安装器开发再安装 Inno Setup x64。无需复制本机虚拟环境，也无需额外安装 Visual Studio 或依赖固定的 Windows Kits 目录；WinUI 依赖和 SDK 编译工具随 NuGet 恢复。应用最低系统版本仍按项目和安装脚本声明，不随构建 SDK 版本改变。

Linux/macOS 按上述官方入口安装 Go 和 Python 3.15 稳定版。Go 下载包需与 `uname -m` 对应；macOS 可用官方 pkg，Linux 可按 Go 安装页解压并加入当前终端 PATH。Python 使用官方安装包或源码安装指引；发行版默认 Python 若过旧，另装 3.15，不替换系统 Python。无需安装 .NET、Windows SDK、goversioninfo 或 Inno Setup。

Go 模块和传递依赖记录在 `go.mod`/`go.sum`；包含上游构建工具的传递模块以普通 `indirect` 引用选择最新版本。`go mod tidy` 会移除当前包未导入的工具版本声明，不能替代全量升级；升级后用 `go list -m -u all` 核对完整模块图。所有 NuGet 依赖记录在两个 `.csproj`，已有传递依赖需要升级时使用普通 `PackageReference` 指定稳定版本，并用 `dotnet list <项目> package --outdated --include-transitive` 核对。本次 WinUI、InteractiveExperiences 和 UIAutomation 包已经是最新稳定版；Drawing/EventLog、WebView2 和 Windows SDK 构建包已升级。版本查询入口为 [Go 下载](https://go.dev/dl/)、[NuGet](https://www.nuget.org/)、各工具官方发行页；`doctor` 不联网查询最新版。

## 准备依赖与检查

`scripts/dev.py` 从自身路径定位仓库；命令可从任何目录调用，路径含中文或空格时使用引号。`--profile` 必填：

| 范围 | 支持平台 | setup 行为 | doctor 额外检查 |
| --- | --- | --- | --- |
| `analyzer` | Windows/Linux/macOS | `go mod download` | Go 和 Python |
| `desktop` | Windows x64 | 分析器依赖、goversioninfo、两个 .NET 项目 restore | .NET SDK、goversioninfo、恢复后的 Windows SDK 工具 |
| `installer` | Windows x64 | desktop 的全部依赖 | Inno Setup 版本与路径 |

安装基础工具后，在新检出中运行：

```powershell
git clone <仓库地址> "D:\开发 项目\ugreen"
Set-Location -LiteralPath "D:\开发 项目\ugreen"
python scripts/dev.py setup --profile desktop
python scripts/dev.py doctor --profile desktop
git diff --exit-code
```

新检出先运行 doctor 也可以，但尚未准备的资源工具和 SDK 会显示缺失。doctor 只检查平台、实际工具路径和版本，失败返回非零及中文安装指引，不下载；setup 允许恢复依赖并按 Go 默认 `GOTOOLCHAIN=auto` 下载所需工具链，可重复执行，不改系统环境变量、产品配置或已跟踪源码。installer 使用同一命令，将范围改为 `installer`。

Linux/macOS：

```bash
python3.15 scripts/dev.py setup --profile analyzer
python3.15 scripts/dev.py doctor --profile analyzer
go test ./internal/analyzer
go vet ./internal/analyzer
git diff --exit-code
```

工具查找统一为：验收脚本的显式路径参数 → `GO` / `DOTNET` / `GOVERSIONINFO` / `ISCC` → PATH → 仓库 `envs/` → Windows 常规安装目录。相对覆盖路径按仓库根目录解释，显式错误路径直接报错。多个版本共存时可在当前终端设置，例如 `$env:DOTNET = 'D:\开发 工具\dotnet\dotnet.exe'`；不要持久更改用户或机器环境。仓库内对应路径为 `envs/go/bin/go`、`envs/dotnet/dotnet`、`envs/tools/goversioninfo`、`envs/inno/ISCC.exe`（Windows 可执行文件带 `.exe`）。

setup 总将 goversioninfo 安装到 `envs/tools`；若覆盖变量或 PATH 指向旧工具，准备后 doctor 仍会报版本不符，需要修正当前终端选择。Go doctor 可使用已缓存的项目工具链，缓存缺失时提示运行 setup；`GOTOOLCHAIN=local` 会阻止 setup 自动补充旧启动器缺少的工具链。

## 构建与验证

继续使用唯一产品构建入口，不另建包装脚本。构建前从托盘“退出”正常结束正在使用对应产物目录的开发实例，避免文件被锁。以下 Windows 命令在仓库目录执行：

```powershell
python -m unittest discover -s scripts -p 'test_*.py'
python build_release.py --no-deploy
python build_release.py --winui --no-deploy
python scripts/verify_winui_cli.py
```

默认构建执行全部 Go 测试和静态检查，生成图标、manifest、版本资源并校验 CLI 与 Windows 版本，替换 `release/UGREEN-NasDiag.exe`；数字版本归档在 `release/backup`，保留最近 8 个版本。WinUI 构建额外运行 .NET 分析器及隔离检查，生成 `dev-data/winui/app` 整个自包含目录，必须保留全部运行文件。CLI 烟测覆盖帮助、版本、相对目录分析和退出码 0/1/2/3。

测试按行为边界维护：共享格式转换在单元层覆盖输入边界，整份报告用混合样本核对解析、转义和数据对应；队列稳定时限使用已有模拟时钟验证，管道层保留真实请求、事件、副作用和代表性的分析完成链路。避免把无交互关系的分类、上下文、路径组合全部相乘，或为同一场景反复生成报告、枚举 Shell 菜单。独立的错误、兼容、安全和竞态场景继续保留。

比较效率时使用 `go test -count=1 ./...` 和相同构建状态，区分 Go 子测试、Python 测试方法与 .NET 控制台断言数；不能仅合并名称来宣称减少用例。Python 全量发现还会运行发布签名回归，新环境按 `scripts/requirements-publish.txt` 安装依赖；这些回归使用临时文件、测试密钥及模拟传输，不执行真实发布。

统一入口的 WinUI、界面预览和安装包构建仅保留 `zh-CN`、`en-us` 两种 WinUI 原生语言资源。构建成功后裁剪其他语种的已知 `.mui` 文件和空语言目录，已有构建目录也按同一规则处理；`Assets`、`Microsoft.UI.Xaml`、`.pri`、`.xbf` 及其他运行文件保留。不要自行删除剩余资源目录。

安装器沿用原命令，不增加专用工作流：

```powershell
python scripts/dev.py setup --profile installer
python scripts/dev.py doctor --profile installer
python build_release.py --installer --no-deploy --release-notes '@docs/releases/v1.0.6.md'
```

`--installer` 会清空专用 `dev-data/winui/app` 产物目录再重建，生成 `release/UGREEN-NasDiag-<版本>-Setup.exe` 和本地 `latest.json`，并检查安装包信息；不能在产物目录存放配置或诊断数据。此过程只生成本地交付材料。进一步的隔离安装生命周期验收使用 `python scripts/verify_winui_installer.py`，会使用随机 AppId、测试注册表键和临时目录；更新验收见 [在线更新说明](WINUI_UPDATES.md)。

产品版本仍由 `internal/buildinfo/version.go` 维护；正式发布同步 WinUI 项目版本和更新说明，并按 [共同维护指南](../CONTRIBUTING.md) 完成授权和发布检查。

## 隔离启动与数据

开发运行 WinUI 时显式使用独立数据目录：

```powershell
& .\dev-data\winui\app\UGREEN-NasDiag.exe --data-dir "$PWD\dev-data\monitor-dev"
```

旧版源码启动及 CLI 验证为测试进程临时指定独立 APPDATA，结束恢复：

```powershell
$devPreviousAppData = $env:APPDATA
try {
    $env:APPDATA = "$PWD\dev-data\legacy-data"
    go run ./cmd/diag-tools
    # CLI 使用复制的测试输入与独立输出；需要时替换上面的 GUI 命令。
    # go run ./cmd/diag-tools -d "$PWD\dev-data\fixtures\测试 包.tgz" -o "$PWD\dev-data\analysis-output"
} finally {
    $env:APPDATA = $devPreviousAppData
}
```

`--data-dir` 隔离配置和处理记录；分析只使用编译进程序的内置规则，不读取 EXE 同目录或 APPDATA 中的旧 `rules.json`。CLI 参数不能与 GUI 的 `--data-dir` 混用。不在开发窗口开启真实自启或文件关联；系统集成验证使用已有独立注册表键、AppId、快捷方式和临时目录。只添加测试监控目录，退出使用“退出”，关闭窗口可能只是隐藏到托盘。

`envs/`、`dev-data/`、`release/`、`bin/`、`obj/` 及 `DEVELOPMENT.local.md` 已忽略。新环境重新下载工具和依赖，不复制这些目录。真实诊断包、报告、缓存和验收产物不入库；本机工具路径可写在 `DEVELOPMENT.local.md`，不能成为其它 AI 必需的说明。

## 常见问题

| 现象 | 处理 |
| --- | --- |
| 缺少工具、版本过旧或预发行 | 按 doctor 的官方链接安装稳定版，检查输出的实际路径；修正当前终端覆盖变量或 PATH |
| .NET 提示找不到兼容 SDK | 安装 `global.json` 要求的 SDK，不是只装 Runtime；`dotnet --list-sdks` 检查，再设置正确的 DOTNET |
| 缺少 SDK 工具或 goversioninfo | 运行 setup；NuGet 恢复 Windows SDK 构建工具，无需手工引用本机 Kits；doctor 检查最终选择 |
| 依赖下载失败 | 检查网络及 Go/NuGet 官方源连通性，按环境配置代理后重复 setup；不禁用 TLS 或下载校验 |
| 非 Windows 或 ARM 上执行 desktop/installer | 改用 analyzer；完整桌面开发需 Windows x64 |
| 中文、空格路径或从其它目录调用失败 | 使用完整脚本路径和引号，例如 `python 'D:\开发 项目\ugreen\scripts\dev.py' doctor --profile desktop` |
| 构建产物无法替换 | 从托盘退出使用该产物的实例；不要结束其它用户实例或删除数据目录 |
| 准备后源码变化 | 检查 diff，保留已有改动；setup 不使用 `go get`、`go mod tidy` 或更新包命令，缺失声明应作为仓库修复处理 |

## 当前实现与验收边界

- `internal/analyzer.Analyze(ctx, options)` 在 Go 核心进程或旧 CLI 进程内执行；单次任务隔离解包清单、计数和同步对象，取消返回前等待内部工作结束。
- 队列只有一个分析 worker；坏包告警跳过，普通失败按原规则重试。清理与分析共享操作保护，不删除源数据、活动任务或无法确认归属的文件。
- WinUI/C# 管理 UI、COM、托盘及系统集成，通过 JSON 行管道调用隐藏核心；CLI 参数透传核心并保留调用者目录。监控细节见 [监控说明](WINUI_MONITORING.md)，历史恢复与操作资格见 [会话规则](WINUI_SESSION.md)。
- Windows CI 仅在 Windows x64 运行，保留环境回归、全部 Go 测试和静态检查、旧版兼容构建、WinUI/.NET 检查及 CLI 烟测。CI 环境准备后检查已跟踪文件无变化。
- `actions/setup-python` 尚未收录 Python 3.15 稳定包时，CI 从 Python 官方 HTTPS 地址获取 Windows 安装器，将 3.15.0 安装到 runner 临时目录，不降级或采用预发行。
- 真实窗口、鼠标拖放、托盘、通知及跨显示器 DPI 按影响单独验收。交叉编译和模拟 DPI 消息不能替代原生平台或实际显示器验证；记录日期及覆盖范围。

## 新版能力采用（2026-10-10）

按性能与稳定性优先采用适用能力，保留现有操作流程：

| 更新 | 项目中的收益与采用方式 |
| --- | --- |
| Go 1.27.2 | 标准库、编译器及运行时修复随重新构建生效；涉及 JSON 管道、报告模板、文件和 HTTPS 路径，见 [官方补丁说明](https://go.dev/doc/devel/release#go1.27.2) |
| compress 1.20.1 | 现有 gzip 路径直接采用新版 flate 修复与优化，包括截断 Huffman 数据返回意外 EOF；见 [发行说明](https://github.com/klauspost/compress/releases/tag/v1.20.1) |
| SQLite 1.60.1 + libc 1.77.1 | 采用上游 WAL 内存映射读取错误保护、参数绑定优化和 Linux 内存操作优化；libc 与 SQLite 要求匹配。复杂自定义页缓存没有当前性能证据，不额外实现；见 [变更记录](https://gitlab.com/cznic/sqlite/-/blob/v1.60.1/CHANGELOG.md) |
| .NET 10.0.12 / SDK 10.0.401 | 自包含目录重建并包含更新后的运行时；WinUI 本身已是最新稳定组件，不将运行时补丁描述为新增桌面功能 |
| Inno 7.1 | doctor 使用新的只读 `--version`；安装器启用 `SetupArchitecture=x64`，采用原生 x64 引擎和高熵 ASLR，沿用原 AppId、当前用户安装及数据保护。见 [官方修订记录](https://jrsoftware.org/files/is-whatsnew.htm) |

上述上游性能结论不等于本项目实测提速比例；使用相同源码、规则和隔离样本对比后才能报告量化结果。已有 2026-10-07 性能记录保留在 [耗时与性能说明](WINUI_PERFORMANCE.md)。

## 本次环境迁移验证（2026-10-10）

| 检查 | 实际结果与范围 |
| --- | --- |
| 环境回归 | 16 项通过；覆盖缺失工具、错误覆盖路径、Go 缓存与禁止下载、Python/.NET 版本、平台/架构限制、SDK 恢复、旧 Inno 拒绝、中文空格路径及重复准备 |
| 最新版本核对 | `go list -m -u all` 无待升级模块；两个 .NET 项目的 `--outdated --include-transitive` 无待升级稳定包 |
| Windows 构建 | 全部 Go 测试及 vet、旧版兼容构建、WinUI 构建和隔离 .NET 检查通过；WinUI 零警告、零错误 |
| 全新检出 | 本地 Git 新检出叠加本次未提交源码，目录含中文和空格，使用空 Go/NuGet 缓存；从非仓库目录首次及重复执行 installer setup/doctor 均通过，准备和构建后已跟踪源码无变化 |
| CLI | 干净构建的 6 个烟测场景及连续 20 次非仓库目录版本调用通过；首次本机增量产物曾有一次启动失败，后续重跑与干净构建未复现 |
| 安装器 | Inno 7.1 原生 x64 构建与 40 项隔离生命周期验收通过；另用真实 Inno 6 x86 安装器验证向 x64 覆盖升级，沿用登记和中文空格目录，配置/处理记录原字节保留，升级后 CLI 和 x64 卸载通过。测试安装已正常卸载 |
| Linux | 现有 Ubuntu WSL 中 Go 1.27.2 原生分析器测试及 vet 通过；WSL 下载源 TLS 超时后复用本次已恢复的模块源码缓存。此环境未安装 Python 3.15，未执行原生 Linux 的完整 setup/doctor |
| macOS | darwin/arm64 分析器交叉编译及 vet 通过；没有原生 macOS 执行结果 |
| CI | 工作流通过 actionlint；本次未推送，GitHub 托管的 Windows/Linux/macOS 作业尚未运行 |

环境、构建、CLI 和安装结果保存在本机忽略目录 `dev-data/environment-portability-*/`，不要求其它电脑持有这些产物。本次不新增真实窗口、鼠标拖放、托盘或跨显示器 DPI 验收，也未在 Windows 10 实机运行；以下历史记录保持原日期和覆盖范围。

以下为历史验收事实，保留当时版本和范围，不表示最新依赖已经通过相同实机验收。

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

## 桌面界面验收（2026-10-06）

以下保留旧版界面修订前的验收事实；后续第一阶段术语修订已将新配置的 `open_mode` 默认改为 `report`，显式已有配置（含 `none`）保持原值。WinUI 第一阶段的最新交互及实测范围见 [预览说明](WINUI_PREVIEW.md)。

主窗口集中显示监控状态、最近结果及手动分析入口；监控文件夹管理移入设置的“目录管理”页。设置使用无外框的顶部导航，避免页签与内容区层层嵌套。新配置的 `open_mode` 为 `none`、`recent_sort` 为 `new`；已有字段值仍保留。

| 项目 | 检查结果与范围 |
| --- | --- |
| 主窗口与设置 | 独立 APPDATA 下实际查看首次使用、已有结果、四个设置页、中文按钮和长路径；关闭设置恢复主窗口操作 |
| 设置交互 | 有效值自动保存、无效数字就地提示、关闭快捷键及自动清理后参数置灰；组合草稿需应用，真实注册冲突保留旧组合及配置；方向键切换设置页、Esc 关闭恢复父窗口通过 |
| 监控与结果 | 通过原生文件夹选择器添加、选择后移除并保留文件；新建包生成报告，启动前文件、过小包及 Temp 不处理；连续分析成功后立即显示最新结果 |
| 后台与异常 | `none` 模式完成不打开外部窗口；不完整包显示文件名、原因与日志入口；隐藏时的异常不显示主窗口、不改变前台焦点 |
| 重试与报告丢失 | 实际制造输出目录冲突并移除障碍，60 秒后重试成功，旧错误提示撤下；报告暂时移走后显示缺失提示，不打开其它结果 |
| 日志 | 主窗口底部展开、实时更新；展开后滚至最近日志，保留原生文本选择和复制 |
| 缩放与配色 | 100% 实际交付 EXE 已查看；同进程验证窗口收到 150%/200% DPI 消息后检查字体、控件边界并捕获主窗口及各设置页，200% 主窗口按屏幕工作区缩小；模拟 640×340 逻辑视口，主窗口与设置使用原生纵向滚动，实际 Tab 跳至底部按钮后自动露出焦点通过；高对比度遵循系统颜色和原生按钮绘制 |

新版主窗口、设置、异常及 DPI 验收截图保存在本机忽略目录 `dev-data/ui-review/`。DPI 消息验证不等同于真实跨显示器切换；系统高对比度实机显示、实际跨显示器切换仍待验收。所有 GUI 验证使用隔离配置和测试包，不开启真实用户自启。

## 迁移状态与剩余验收（截至 2026-10-06）

实际鼠标拖入和真实诊断包分析已由使用者实机确认通过。旧 Python 运行与独立构建、预览和说明入口已退出维护，历史版本通过 Git 查阅；已有本地构建产物不删除。

未改变用户显示器缩放设置，实际跨显示器/缩放切换仍未验证。自动测试和模拟包验证、使用者的真实包验证分别记录；本次实机确认覆盖使用者验证的诊断包。

## 构建产物

本地 EXE 位于仓库根目录的 `release\UGREEN-NasDiag.exe`。
本机工具路径及验收产物索引可记录在不入库的 `DEVELOPMENT.local.md`。
源码迁移不自动部署或发布版本；正式发布按维护者约定另行执行。

## 共同维护与自动检查

任务分支、PR 审查、代码约定及发布分工见 [共同维护指南](../CONTRIBUTING.md)。
`Windows CI` 在面向 `main` 的 PR 或手动运行时执行；仅修改 `.md` 文档的 PR 跳过运行，普通推送不自动运行。

常规检查在 Windows x64 执行环境与 CI 范围回归、全部 Go 测试和静态检查、旧版兼容/WinUI 构建、隔离 .NET 检查及 CLI 烟测。普通界面、业务逻辑和配置改动不准备 Inno Setup、不构建安装包或执行安装生命周期验收。

安装器、更新安装交接、系统集成、版本及依赖声明、打包与构建环境脚本或对应 CI 工作流变更时，额外从官方签名安装器准备 Inno Setup 7.1 x64，经统一入口构建安装包并执行隔离安装生命周期验收。具体路径由 `scripts/ci_scope.py` 维护；依据 PR 合并提交相对主分支的差异判断，包括重命名和删除，读取差异失败会终止检查。手动运行 `Windows CI` 的“完整检查”默认勾选，可取消以仅运行常规检查；命令行可使用 `gh workflow run windows-ci.yml --ref <分支> -f full_check=true`。

CI 不上传大型安装包，不自动创建 Release 或更新生产源。正式发布流程不受 PR 范围判断影响，仍验证同一提交的成功 CI，并完整构建、隔离安装验收与签名；详见[正式发布操作入口](RELEASING.md)。Go 读取 `go.mod`，.NET 读取 `global.json`，Python 使用本指南规定的稳定系列；实际步骤见 `.github/workflows/windows-ci.yml`。Windows 人工交互与跨显示器 DPI 验收另行记录。

Windows CI 另运行发布脚本隔离回归，验签依赖按 `scripts/requirements-publish.txt` 安装。正式 Release 的 NAS 同步任务、维护者配置与恢复入口集中见[在线更新发布规范](WINUI_UPDATES.md#github-正式-release-同步-nas)；它按指定标签授权下载已签名 Release 附件，不改变本地构建和普通 CI 的不部署约定。
