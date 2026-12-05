# Rust + Tauri 迁移首版

新版位于此独立子目录，旧 Windigo、WinUI/C#、Go 分析器和默认构建入口保留。主窗口按已确认原型实现：现版的标题栏、左侧监控入口、右侧工具栏、任务与历史同列表；紧凑行和三列操作按钮对齐。运行日志移至「设置 → 关于与更新 → 查看运行日志」的独立窗口。

新版的解包、规则扫描、结构化采集、目录监控、串行队列、重试、历史、取消和报告生成均在 Rust 进程内完成；产品构建、安装和运行不启动 Go，不需要 Go 工具链。Tauri 2 稳定版使用系统 WebView2 显示静态 HTML/CSS/JavaScript，无 Node 运行时、Vite 或远程网页依赖。Go 只在开发期对照脚本中使用。

## 当前范围

| 已实现并可验证 | 边界 |
| --- | --- |
| 多选 TGZ / TGZ.TEMP / TAR.GZ、拖放、目录内日志包发现、已解压目录输入 | 目录发现复用现版 `diag_` 命名或首个 tar 头的顶层目录判断；排除根目录下 Temp、链接和已有结果子树 |
| Rust gzip/tar 解包、压缩日志扫描 | 不执行包内程序，不接受越界、Windows 设备路径或包内链接；外层坏包失败后继续后续任务；损坏的内层 gzip 整文件跳过，报告和运行日志提示来源，其余日志继续分析 |
| Rust 类型化内置规则与统一业务规则入口 | 规则定义在 `src-tauri/src/rules/` 独立维护；不再嵌入或读取旧 JSON，首次校验并编译，任务只共享不可变匹配器 |
| 原文证据、来源和行号、噪声过滤、真实计数 | 普通与存储规则统一归并；存储按历史身份与原因区分，跨来源保留同源重复、独有事件及原消息数值，未知时刻不强行去重；SCSI 依同 H:C:T:L/tag 的相邻证据细分 |
| 设备型号、NAS SN、固件与 UGlink ID | 型号按现版来源优先级；设备名、磁盘 SN 不充当 NAS 身份；多 NAS SN 冲突时省略并提示 |
| SMART / NVMe、mdstat RAID 快照、lsblk 原文、storage_db 历史检测与计划 | 保留 RAW 优先、缺失与零值区别、NVMe 数组及按属性名判断；SQLite 随产品编译，只读源库；WAL 或 Windows 长路径在临时副本查询 |
| UGOS 历史盘位/SN、host/Attached/启动边界与 NVMe PCI | 先回查报错时刻，不能用采集快照倒填；来源冲突、无唯一时区或生命周期证据不足保留未知/候选；池卷通过成员 SN、BTRFS/EXT4 与数据库明确证据关联；快照 PCI 单独取最新枚举 |
| DMI 内存条与内置兼容快照核对 | 独立采集打印不混合；完整型号、容量和类型核对，未列入不等于故障；多来源歧义不猜测 |
| MCU、SATA 控制器和 factory 空间专项 | 沿用现版型号基准、最新有效采集和完整性约束；不把截断、空清单或读失败当成硬件异常 |
| 开关机 / pstore / 异常关机通知联合证据 | 直接读取 gzip 轮转，保留来源、时间和终态反证；缺少时区或唯一关联时只展示独立证据；尚未覆盖旧版全部回归样本 |
| 应用版本与原工单 / 售后模板 | 版本横幅与应用中心事件按时间竞争，不读陈旧 `*_version.log`；工单模板编译期直接嵌入现版原文 |
| 原生目录监控、稳定等待及只读候选选择 | 每根一个递归 Windows 监听，后台核对与兼容轮询；启动不补扫，最终包 2 秒、临时包 6 秒且无写入占用才入队；扫描已有包默认不选，确认后重新验证目录、路径及成功/活动记录 |
| 串行任务、自动重试、历史恢复、移除任务 | 普通失败间隔 60 秒最多自动重试 3 次，损坏包不重试；变化输入保留 ID 等待稳定并重置预算。成功/中断项可手动重做或移除，失败项保留原因和待迁移的删除入口；退出取消并等待内部工作，恢复只展示、不重排队 |
| 离线 HTML 报告、外部浏览器/目录打开 | 报告 CSS 与交互 JS 在构建时直接取自现版源码，未修改旧报告主题；按现版布局类输出已迁移内容；未迁移的章节不输出虚假正常结果 |
| 报告身份核验 | 使用现版的卷序列号/文件 ID、大小、FILETIME，文件变化或涉及链接时拒绝打开 |
| 独立设置和运行日志窗口 | 可配置监控目录、启停与完成后打开方式；运行日志保留本次最近 2000 行，可选择复制；诊断导出尚未迁移 |

尚未完成全部存储回归：USB 完整枚举描述链、内嵌 lsblk / bcache 全部拓扑路径、候选展示折叠和旧版全部问题分组边界仍需逐项对照，不能称为完整报告等价。桌面待迁移：云端平台登录下载与移动端解密、客户端 ZIP、归档/删除/清理、任务来源与实际采集目录复制、同设备聚合与筛选、托盘/悬浮球、快捷键/自启/单实例转交/资源管理器菜单、报告目录的 Windows 协议打开与浏览器标签复用、主题、自动更新和诊断导出。相应入口禁用或说明待迁移；没有新增 NAS 发现、直连或远程操作。同一数据目录有 Windows 文件共享锁，防止两个实例同时写历史；这不等于现版的单实例转交功能。

规则和解析模块的职责、证据边界及性能复现见 [规则维护](RULES.md)；监控、队列与重试的职责及现版行为依据见 [监控迁移](MONITORING.md)。已迁移路径需要继续与现版对照，不能用关键词一致或合成测试通过替代完整功能等价验收。

主窗口与设置只保留操作、状态及必要错误；迁移范围写在本说明中，避免占据界面。未命中关键词不能表示设备无故障。`prototype/` 仍是已确认的静态示例，和真实产品 `frontend/` 分开，不会进入产品脚本。

## 并行数据和结果保护

- 默认配置与历史存于独立 Tauri 应用数据路径的 `rust-v1`；开发和验证必须传独立 `--data-dir`。
- 本首版不自动读取或迁入旧配置、处理记录、账号或凭据；旧格式导入尚未实现。
- 原包旁优先使用现版同名解压目录；若已存在，首版使用 `_rust2`、`_rust3` 等新目录，避免覆盖现版结果。此行为与旧版重复分析覆盖结果不同。解包、扫描和报告写入均在本次独占暂存目录中进行，成功后才发布；失败或取消回收本次暂存目录，自动重试不会每次留下一个新解压目录。已有用户目录不自动清理。
- 直接分析已解压目录时，仅在其中创建 `report/report-rust.html`；已有该文件时用带时间后缀的新文件。旧 `report/report.html` 原样保留。
- 当前仅支持本机文件路径；UNC 共享和设备命名空间暂不支持。
- 自动打开只用于本次单包成功任务，批次和恢复历史不自动打开。配置失败回退原值。
- 安装标识 `com.ugreen.fae.nasdiag.tauri` 与现版不同，无更新渠道、文件关联、自启或部署动作。

## 构建与启动

Windows x64：稳定 Rust MSVC 工具链、Visual Studio C++ Build Tools / Windows SDK、Node/npm；运行需要 WebView2。已选择 Tauri 2.13.0、tauri-build 2.8.0、CLI 2.13.0 稳定版，Cargo.lock/package-lock.json 固定恢复结果。

```powershell
# 首次开发准备（只复制本仓库现有素材）
python -c "from pathlib import Path; from scripts.tauri_build import prepare; prepare(Path.cwd())"
cd desktop-tauri
npm.cmd ci --ignore-scripts --no-audit --no-fund
cd src-tauri
cargo run -- --data-dir "C:\完整路径\隔离数据"
```

产品构建必须使用仓库统一入口：

```powershell
python build_release.py --tauri --no-deploy
python build_release.py --tauri --installer --no-deploy
```

入口先恢复 npm 本地 CLI、执行 Rust fmt/test/clippy，再构建 EXE 或当前用户 NSIS 安装包。不要求 Go/.NET，不生成旧 `release/latest.json`，不发布或部署。首次构建需下载 crates/npm/NSIS 依赖；只使用项目锁文件与本地构建目录，不改系统设置。

EXE：`src-tauri/target/release/nasdiag-tauri.exe`。安装包：`src-tauri/target/release/bundle/nsis/`。WebView2 是系统共享运行时，安装包采用微软下载引导方式，包大小不包含整个 WebView2。

```powershell
cargo test --manifest-path desktop-tauri/src-tauri/Cargo.toml --locked
cargo clippy --manifest-path desktop-tauri/src-tauri/Cargo.toml --locked --all-targets -- -D warnings
python scripts/test_tauri_build.py
```

测试使用合成日志中的真实规则命中，不连接 NAS，不使用原型的定时示例。运行验收脚本与本轮截图、结果另见验证记录；编译成功不等同于全功能迁移完成。

## 临时日志包失败与重试目录修复验证（2026-12-05）

用户提供的 `.tgz.temp` 离线副本复现了两个问题：外层解包成功后，包内一份轮转 gzip 的 CRC 错误使整个分析失败；后续重试反复发布新解压目录。现对内层压缩日志先流式完整校验，损坏项整文件跳过并在报告及运行日志标明来源，其余文件继续分析；访问或 I/O 失败不当作损坏文件忽略。解包、分析与写报告均在独占暂存目录中完成，成功才整体发布，失败与取消回收本次暂存内容，不清理用户已有结果。报告原样式和模板未修改。

- 修复前新增的两项回归均实际失败，修复后通过。统一入口 `python build_release.py --tauri --installer --no-deploy` 完成 **72 项 Rust 测试**、fmt、Clippy `-D warnings`、Release 与 NSIS 打包；另有 2 项 Python 构建测试通过。新增覆盖坏内层 gzip 不贡献部分证据、解包后报告失败、三个阶段取消、目标被其他进程占用，以及真实引擎首次失败加三次自动重试不留解压目录。
- 最终裸 EXE 和安装包内 EXE 分别通过真实窗口 IPC 处理用户包副本，耗时 **15.595 秒 / 21.051 秒**，均一次成功、自动重试为 0、200 条命中、前端异常为 0。每组输入目录均预置旧结果，最终只有原包、保留的旧结果和一个新成功结果，无暂存目录或逐次重试目录；原始缓存包和用户已有目录未操作。这两次耗时受同时运行的验收、缓存与调度影响，不作通用性能比较。
- 对照现版 Go 的真实报告，**26 张表格、487 行的全部单元格一致**，设备身份、规则命中及重点关注标签一致；7 条时间线在统一时间及实际 gzip 来源的显示差异后，证据集合一致。报告 CSS、交互脚本和两份模板原文一致。Go 统计 64 个文件，其中含 22 个 gzip 原件；Rust 直接读取有效 gzip，不生成明文副本，统计 42 个，命中总数均为 200。
- 最终安装包内 EXE 另通过 **18 组实际窗口场景**，覆盖坏包后继续、报告、紧凑布局、设置日志、原生监控与稳定等待、写句柄、历史和取消；前端异常为 0。安装包静态解包为 7 个文件，无 Go 核心；包内 EXE 与裸 EXE 仅 Tauri bundle 类型标记相差 3 字节，包内程序已独立运行。

本轮 EXE 为 **9,886,720 字节（9.429 MiB）**，NSIS 为 **3,435,178 字节（3.276 MiB）**。未执行安装、升级或卸载，未测安装后占用；共享 WebView2 不计入安装包。本轮修复不代表全部现版功能迁移完成，上述待迁移范围继续有效。未提交、推送、上传、发布或修改更新渠道。

本机证据： [构建日志](../dev-data/tauri/temp-archive-repro/build.log)、[最终裸程序真实包结果](../dev-data/tauri/temp-archive-repro/release-product/rust-release-result.json)、[包内程序真实包结果](../dev-data/tauri/temp-archive-repro/package-product/rust-release-result.json)、[现版对照](../dev-data/tauri/temp-archive-repro/comparison.json)、[包内程序窗口验收](../dev-data/tauri/temp-archive-repro/runtime-package/results.json)、[包内容与体积](../dev-data/tauri/temp-archive-repro/package-inspection.json)。

## 原生规则与历史存储阶段验证（2026-12-05，修复前历史记录）

本轮继续使用会话分配的独立分支与工作树，旧 WinUI/C#/Go、旧规则文件和报告资源未修改。关键词与业务判断统一进入 Rust 规则层；历史磁盘、完整 SMART、storage_db 池卷关系、历史身份和跨来源归并已接入。主窗口沿用已确认布局、48px 紧凑行及对齐操作列，移除迁移介绍文字；运行日志仍从设置打开。

- 统一入口 `python build_release.py --tauri --installer --no-deploy` 成功，执行 fmt、**68 项 Rust 测试**、Clippy `-D warnings`、Release 构建与 NSIS 打包。2 项 Python 构建分流测试及现版 Go 分析器测试、vet 另行通过。
- 最终裸 EXE 和最终安装包内 EXE **各通过 18 组实际窗口场景**，前端异常均为 0，覆盖真实 IPC 与分析、坏包后继续、队列/历史/取消、原生监控、候选选择、稳定等待、写句柄、紧凑布局及独立日志窗口。4 组原报告交互检查重新通过，含重点关注证据锚点、模板切换与编辑、搜索清空和详情展开；这些窗口场景使用明确的合成材料。
- 最后通过最终 Release 窗口的实际 IPC，将用户授权的真实 TGZ 副本入队：完整分析 **23.855 秒，80 个文件，685 条规则命中记录**，前端异常为 0，正常关闭并等待 worker 结束。原始包保留，未连接 NAS。
- 对照现版 Go 的真实报告，**675 张表格的全部单元格一致**，包括下表各项；设备身份字段、重点关注标签、报告 CSS、交互脚本及两份工单/售后模板原文也一致。时间线展示保留实际 gzip 来源和更完整的时间文本；统一已知显示差异后，52 条事件的证据集合一致，不能把原始 HTML 说成逐字相同。

| 真实包对照范围 | 本轮结果 |
| --- | --- |
| 当前磁盘 / NVMe 快照、PCI、RAID、内存 | 5 块盘、2 个 RAID、1 条内存记录，全部字段一致 |
| 历史 SMART 检测汇总 | 5 张按盘历史表、664 条记录，全部字段一致 |
| 完整 SMART 属性 | 664 张属性表、13,880 行，全部字段一致 |
| 开关机 / 应用版本 | 12 条开关机记录、10 个应用，全部字段一致 |
| 诊断事件时间线 | 两边均为 52 条；统一时间显示及压缩来源格式后证据集合一致 |

两项预期统计差异已经定位：现版 Go 记录 120 个扫描文件，包含解出的明文和 40 个 gzip 原件；Rust 直接读取 gzip，不写额外明文副本，计为 80 个。现版 Go 命中数为 205，Rust 为 685；唯一规则数量差异是控制面板网络规则由 12 变为 492，其余均一致。现版 `extractLiteralHint` 将多分支表达式中的一个分支字面词当作整式的必要条件，漏掉了另一个分支的 480 条真实证据；Rust 由 RegexSet 完整匹配，保留这些记录，不复现漏报。单包单次运行受入口、缓存、磁盘和系统调度影响，本记录不作为通用速度结论。

真实验收曾发现两处回归，均先建立失败用例再修复并重新构建、重跑：重复解包后的数据库路径超过 Windows 打包程序 VFS 的 MAX_PATH，现对长路径只读暂存；应用版本曾误用高精度时间，现恢复现版秒级原文及同秒来源竞争顺序。上一轮失败报告与对照结果仍在忽略目录保留，未作为最终通过记录。

| 最终本地产物 | 字节 | MiB |
| --- | ---: | ---: |
| Release `nasdiag-tauri.exe` | 9,882,112 | 9.424 |
| `NAS诊断助手 Tauri_0.1.0_x64-setup.exe` | 3,433,161 | 3.274 |

静态解包仍为 7 个文件：一个产品 EXE，其余为 NSIS 插件和位图，无 Go 核心。包内 EXE 与裸 EXE 仅 Tauri `UNK` / `NSS` bundle 标记相差 3 字节，其余相同，包内程序已独立实跑。SQLite 是随程序编译的 C 依赖，界面依赖共享 WebView2；安装包大小不包含完整 WebView2。未执行安装、升级或卸载，未测安装后总占用；Windows 10、系统缩放/跨屏、原生文件选择/拖放及默认浏览器/Explorer 打开仍未完成全面实机验收。本次真实包不能覆盖全部换盘、USB、时区、异常启动及归并边界；本说明列出的桌面与存储待迁移范围继续有效，不能称为完整现版替代。未提交、推送、上传、发布或修改更新渠道。

本机证据均在忽略目录：

- [最终真实包 Release 结果](../dev-data/tauri/rules-storage-real/rust-release-result.json)、[现版 Go 结果](../dev-data/tauri/rules-storage-real/go-result.json)、[逐字段对照](../dev-data/tauri/rules-storage-real/comparison.json)
- [最终裸程序运行结果](../dev-data/tauri/runtime-rules-complete/results.json)、[最终包内程序运行结果](../dev-data/tauri/runtime-package-rules-complete/results.json)
- [最终包内容及体积](../dev-data/tauri/rules-storage-real/package-inspection.json)、[最终报告交互](../dev-data/tauri/report-rules-complete/results.json)
- [最终主窗口（合成验收样本）](../dev-data/tauri/runtime-package-rules-complete/02-real-results.png)、[目录管理](../dev-data/tauri/runtime-package-rules-complete/11-directory-settings.png)、[候选选择](../dev-data/tauri/runtime-package-rules-complete/10-scan-candidates.png)

## 目录监控迁移验证（2026-12-05，历史记录）

本轮在原独立分支继续实现，未切分支或创建工作树。新增代码集中在 `engine.rs`、`watch.rs`、`watch_windows.rs` 及对应前端接入；旧 WinUI/C#/Go、报告样式及默认构建保留。监控与重试全部在 Rust 进程内运行。

- 统一入口 `python build_release.py --tauri --installer --no-deploy` 成功，实际执行 fmt、48 项 Rust 测试及 Clippy `-D warnings`，完成 Release 与 NSIS 构建。2 项 Python 构建分流测试另行通过。
- 19 项库测试连续执行 10 轮通过，覆盖原生通知、初始化竞态、稳定等待、共享写句柄、暂停/移除根、变化输入、同 ID 三次自动重试、坏包不重试、取消 join、真实目录联接、旧 Rust 配置字段兼容和只读扫描归属。时限缩短和临时 I/O/取消注入只用于私有测试入口；其中一轮遇到真实 Windows 目录发布错误 5，按既有预算以同 ID 重试后成功，没有重复创建任务。
- **当前 Release EXE 和当前 NSIS 包内 EXE 分别通过 18 组实际窗口场景**，前端异常均为 0：真实规则与结构化报告、坏包后继续、48px 行高和按钮对齐、菜单资格、600×300 CSS 视口、目录页直达、独立运行日志、原生监听、产品默认 2/6 秒时限、旧文件时间戳、暂停/恢复、移入子树与哈希改名包、Temp/产物排除、只读候选与批次策略、不可读状态恢复及日志去重、真实写句柄与移除根后继续、无 Go 子进程、历史与停机基线、运行中退出取消。
- 当前真实报告在独立无头 Edge 中通过 4 组交互：原样式与结构化数据、原工单/售后模板切换及临时编辑、搜索高亮/清空、详情展开。未把主窗口样式套入报告。
- 最新安装包静态解包共有 7 个文件：一个产品 `nasdiag-tauri.exe`，其余为 NSIS 插件和位图，没有 Go 核心。包内 EXE 与裸 EXE 只在 Tauri 的 `UNK` / `NSS` bundle type 标记处相差 3 字节，其余一致；包内程序已独立运行验证。

| 当前本地产物 | 字节 | MiB |
| --- | ---: | ---: |
| Release `nasdiag-tauri.exe` | 7,748,096 | 7.389 |
| `NAS诊断助手 Tauri_0.1.0_x64-setup.exe` | 2,511,421 | 2.395 |

安装包不包含完整 WebView2，共享运行时需由系统提供或安装引导下载。本轮没有安装、升级或卸载，因此未测安装后总占用及干净系统运行时下载；Windows 10、实际系统缩放/跨屏、原生文件选择和拖放、默认浏览器/Explorer 打开也未完成全面实机验收。旧 WinUI/Go 全量构建未重跑；没有读取旧凭据、连接真实 NAS、提交、推送、上传、发布或更改更新渠道。

本机证据均在忽略目录：

- [当前裸程序运行结果](../dev-data/tauri/runtime-monitor-final/results.json)、[当前包内程序运行结果](../dev-data/tauri/runtime-package-monitor-final/results.json)
- [当前包内容及体积](../dev-data/tauri/package-inspection-monitor-final.json)、[当前报告交互](../dev-data/tauri/report-monitor-final/results.json)
- [10 轮库测试](../dev-data/tauri/monitor-regression-final/results.json)
- [实际主窗口](../dev-data/tauri/runtime-package-monitor-final/09-monitored-results.png)、[候选选择](../dev-data/tauri/runtime-package-monitor-final/10-scan-candidates.png)、[目录管理](../dev-data/tauri/runtime-package-monitor-final/11-directory-settings.png)、[写入等待](../dev-data/tauri/runtime-package-monitor-final/12-waiting-write.png)

## 结构化诊断阶段验证（2026-12-05，历史记录）

以下是本次目录监控迁移前的验证和产物大小，不能替代当前版本的构建验收。

在 Windows 11 x64、Rust 1.97.1、Tauri 2.13.0、系统 WebView2 上重新构建与验收，使用独立数据目录和明确标为合成的日志。产品、安装包与运行均无 Go 伴随程序；旧版 Go 只用于开发对照。

- 统一入口 `python build_release.py --tauri --installer --no-deploy` 成功，Rust fmt、31 项测试及 Clippy `-D warnings` 通过；2 项 Python 构建分流测试通过。测试覆盖设备身份、SMART 空值、内存兼容、MCU/SATA/factory 最新证据、开关机联合条件、来源隔离、串行任务、取消及原模板资源。
- 复现并修正了 Go/RE2 与 Rust 默认 Unicode 字符类、词边界的差异。中文紧邻 MCU 版本号的输入在修复前漏报，修复后恢复现版命中和建议；同时保留 Unicode 大小写匹配，相关正反例有回归测试。
- 最新 Release EXE 和 NSIS 包内 EXE **分别通过 10 组实际运行场景**：真实结构化报告与正则兼容、坏包后继续、紧凑列表及按钮对齐、任务操作资格、600×300 CSS 视口、设置与独立日志、无 Go 子进程、正常关闭、历史恢复及运行中退出取消。没有捕获到前端异常。
- 在独立无头 Edge 中对最新真实报告执行 4 组交互检查：原样式和结构化内容、原工单/售后模板切换及临时编辑、搜索/高亮/清空、详情展开。没有操作用户浏览器配置、鼠标或剪贴板。
- 静态解包最新安装包，产品载荷只有 `nasdiag-tauri.exe`，其余是 NSIS 插件和素材。包内 EXE 与构建目录 EXE 仅 Tauri 的 `UNK` / `NSS` bundle type 标记相差 3 字节；包内程序已独立实跑。

| 该阶段本地产物 | 字节 | MiB |
| --- | ---: | ---: |
| Release `nasdiag-tauri.exe` | 7,505,408 | 7.158 |
| `NAS诊断助手 Tauri_0.1.0_x64-setup.exe` | 2,435,986 | 2.323 |

安装包不含完整 WebView2。未执行真实安装、升级或卸载，安装后总占用和干净系统上的 WebView2 下载流程未验收；Windows 10、系统缩放/跨屏、原生拖放/文件选择、默认浏览器与 Explorer 打开仍未做完整实机验收。旧 WinUI/Go 全量构建未重跑；未提交、推送、上传、发布或更改更新渠道。

本机材料位于忽略目录：

- [最新 Release 运行结果](../dev-data/tauri/runtime-structured-final/results.json)
- [最新安装包内程序运行结果](../dev-data/tauri/runtime-package-structured-final/results.json)
- [最新包内容核对](../dev-data/tauri/package-inspection-structured-final.json)
- [最新报告交互结果](../dev-data/tauri/report-structured-final/results.json)
- [最新真实主窗口](../dev-data/tauri/runtime-package-structured-final/02-real-results.png)、[独立日志窗口](../dev-data/tauri/runtime-package-structured-final/04-runtime-logs.png)

报告交互复现（需先运行窗口验收脚本生成合成报告；使用独立无头 Edge）：

```powershell
node scripts/verify_tauri_report.mjs C:/完整路径/report-rust.html dev-data/tauri/新的报告验证目录
```

## 结构化诊断性能对照（2026-12-05，原生规则迁移前的历史记录）

使用 Release 开发测量程序，对同字节合成输入各执行 3 次真实分析和报告写入，下表为中位数。6 类样本的文件数和命中数一致；内存样本 32 条 DIMM 的 6 个字段，以及启动样本 200 次启动的时间、事件和异常标志逐项一致。另有中文紧邻 MCU 版本号的对照，核对现版规则命中为 1，且 DH4300 Plus 版本 13 的升级风险建议一致。不能据此认定全部诊断已与现版等价。

| 合成样本 | Rust 耗时 / 峰值工作集 | 现版 Go 耗时 / 峰值工作集 |
| --- | ---: | ---: |
| 200 个小文件 | 81 ms / 9.47 MiB | 1390 ms / 32.14 MiB |
| 20 万行，20 次关键词命中 | 194 ms / 9.43 MiB | 820 ms / 78.03 MiB |
| 2 万条重复关键词命中 | 71 ms / 24.11 MiB | 1204 ms / 22.70 MiB |
| 32 条 DIMM | 12 ms / 9.14 MiB | 38 ms / 17.42 MiB |
| 20 万行，200 次启动 | 518 ms / 14.33 MiB | 821 ms / 59.39 MiB |

Rust 128 条关键词规则首次初始化约 17–19 ms，每任务复用约 0.05–0.12 ms；固定解析式首次使用另行初始化。**密集命中样本的 Rust 内存更高**，因为尚未迁移完整归并，当前保留全部原文；后续优化不能丢失不同设备或原因的证据。Go 仍执行部分 Rust 未迁移的历史定位和存储阶段，所以这组数据用于发现局部开销，不能推出完整迁移后的性能优势。缓存、磁盘与系统调度会影响结果，非真实大包压力测试。

本机原始记录：[开发期对照结果](../dev-data/tauri/benchmark-structured-final/results.json)。复现方法见 [规则维护](RULES.md)。

## 初次首版验证记录（2026-12-05）

以下是增加结构化诊断前的历史记录与产物大小，不能作为当前代码的构建或性能结论。

环境为 Windows 11 Enterprise 10.0.26100 x64、Rust 1.97.1、Node 24.22.2、系统 WebView2。全程在本会话分支及独立数据目录执行，未连接真实 NAS、读取旧凭据或修改发布源。

- 统一入口 `python build_release.py --tauri --installer --no-deploy` 成功，实际执行 Rust fmt、11 项核心测试、clippy `-D warnings`、Release 构建及 NSIS 打包。
- `python scripts/test_tauri_build.py` 的 2 项构建分流测试通过，包含裸程序/安装包不解析 Go/.NET 工具、拒绝混用 WinUI 选项。
- 真实 Release EXE 通过 9 项运行场景：坏包后继续处理正常包、真实规则命中和 HTML 生成、48px 行高及按钮对齐、失败项操作资格、600×300 CSS 视口、设置与独立运行日志、无 Go 子进程、正常退出/历史恢复，以及处理中退出取消后恢复为中断。未捕获到前端 JS 异常。
- 用 7-Zip 独立解包安装包，包内产品程序只有 `nasdiag-tauri.exe`，其余是 NSIS 安装器插件和素材，没有 Go 核心。包内 EXE 又独立通过上述 9 项场景。Tauri 打包时将 bundle type 标记从 `UNK` 改为 `NSS`，所以包内 EXE 与构建目录 EXE 相差 3 字节；其余字节一致，未把两者误称为完全相同文件。
- 浏览器中另验原报告脚本：搜索、高亮、无结果提示、清空恢复和查看详情正常；样式资源与现版内容一致。没有使用用户剪贴板进行自动复制测试。

| 本地产物 | 实际字节 | MiB |
| --- | ---: | ---: |
| Release `nasdiag-tauri.exe` | 6,910,464 | 6.590 |
| `NAS诊断助手 Tauri_0.1.0_x64-setup.exe` | 2,238,340 | 2.135 |

安装包不包含完整 WebView2。**没有执行安装、升级或卸载**，因此安装后总磁盘占用、干净系统缺 WebView2 的下载安装流程尚未验证；Windows 10、实际系统缩放/跨屏、原生文件选择/实际拖放、默认浏览器和 Explorer 打开也未做完整实机验收。旧 WinUI/Go 完整构建未重跑。未提交、推送或发布。

本机证据均在忽略目录：

- [Release 运行结果](../dev-data/tauri/runtime-release-final/results.json)
- [安装包内主程序运行结果](../dev-data/tauri/runtime-installer-payload/results.json)
- [安装包解包核对](../dev-data/tauri/package-inspection-final.json)
- [实际主窗口](../dev-data/tauri/runtime-installer-payload/08-interrupted-restored.png)、[设置](../dev-data/tauri/runtime-installer-payload/03-settings.png)、[独立运行日志](../dev-data/tauri/runtime-installer-payload/04-runtime-logs.png)

复现实际窗口验收（仅对指定隔离实例启用本机 CDP，不接管鼠标）：

```powershell
node scripts/verify_tauri_runtime.mjs desktop-tauri/src-tauri/target/release/nasdiag-tauri.exe dev-data/tauri/新验证目录 9331
```
