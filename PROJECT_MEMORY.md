# ugreen-Log-Analyzer 项目记忆

> 更新至 v2.3.75（2026-10-04）。本文档是开发"记忆"：新会话/新人接手先读这个，
> 代码注释里的版本号注记（v2.3.x）与本文互为索引。

## 一、项目是什么

UGREEN NAS 日志分析器（FAE 工具）：解包诊断包（.tgz/.tgz.temp/.tar.gz）→ 按规则库扫描关键词
→ 生成自包含单文件 HTML 报告（内联 CSS/JS，无外部依赖）。

- 语言/工具链：Go 1.25（`C:\Users\2721\.workbuddy\binaries\go\go\bin\go.exe`），无 Web 框架，纯标准库 + klauspost/compress + modernc.org/sqlite
- 核心就两个源文件：
  - `main.go`（约 2600 行）：主流程、规则引擎、扫描聚合、**devMap 盘位标注体系**、HTML 报告渲染
  - `diag.go`（约 2750 行）：自 v1.8.7 移植的诊断引擎——开关机/异常断电判定、NAS 型号提取、
    应用 Build 版本表、storage_db(SQLite) SMART 历史、CRC/介质根因判定、工单模板
- `rules.json`：21 个文件分组 / 126 条规则（56 条 major 重大故障），内嵌 + exe 同目录/APPDATA 外部覆盖

## 二、版本历史（副本开发期，v2.3.57 → v2.3.64）

| 版本 | 内容 | 起因（用户提报） |
|---|---|---|
| 2.3.57 | 原路径项目最后基线（2026-09-24） | — |
| 2.3.58 | devMap 权威盘位映射：sysinfo slot 为权威 + 内核日志 `sd H:C:T:L: [sdX]` 建 host→设备 多数票；**仅 x86 启用**，ARM 维持 v2.3.32 反转启发式 | DXP6800 Ultra（X68004J667008048）内核 ata 顺序与盘位不一致，`ATA6` 实为盘4 |
| 2.3.59 | NVMe PCI 锚定（`nvme nvmeX: pci function` 逐开机事件，报错行按时刻回查）+ devKeys 支持裸控制器名 `nvmeN` | DXP8800PRO：nvme 编号每次开机重排（20 次开机几乎次次互换），APST/I-O 超时报错无法定位到盘 |
| 2.3.60 | 型号提取修复：DMI 正则加词边界防 `HDMI:` 误匹配并禁止跨行；补 hwmon.log `devmode:` 自报型号兜底 | DXP6800 Pro 外接 eGPU，型号被 HDMI 报错日志污染；且该固件开机不打 DMI 行 |
| 2.3.61 | NVMe 健康表加「PCI 物理槽位」列；同盘同类型报错聚簇折叠（最早/最晚完整展示，中间组收进可展开 details） | 用户需求：表格里直接看 PCI 定位盘；报错重复内容太多 |
| 2.3.62 | UGOS 槽位时间线：扫 `storage_serv_ugvolume(.slog/.log)` 的 `slot[ataN] disk[HDD]sdX sn[...]`，报错行按自身时刻取"之前最近一条" | 同一台机器连续换盘排查后 sysinfo 快照整体重排（sdf 消失、sda ata5→ata6），快照只代表"当前" |
| 2.3.63 | 报错标签附带 SN（ugvolume 时间线优先，sysinfo/PCI 链兜底；SATA 与 M.2 都带） | 用户需求：SN 是物理盘唯一标识，换盘后各报错对应各自的 SN |
| 2.3.64 | **修复外接盘 sdh 被误标成内置盘位 ATA1**（`sdh` 歧义三处全修，见下） | DX4600-ZX0422（diag_EC554JJ4922026B4）：一块 1TB USB 外接盘在 kern.log 里设备名恰好是 `sdh`(host9)，报告却标「盘位 ATA1」 |
| 2.3.65 | **「硬盘I/O错误」等只给设备名的规则也标内外**：内部盘带「盘位 + SN」、外接盘标「外接 USB 存储（sdi）」，与内核服务口径一致 | 用户提报：系统日志分类下的 I/O 错误只显示「块设备 sdi/sdh/sdj」，分不出内外盘 |
| 2.3.66 | **修 UPS 断电优雅关机被误判「异常关机/疑似断电」**（补指纹 + 独立宽窗口证据链） | 用户提报：DH4300PLUS（diag_H43001J59J00551D_202610031147）两次关机判定错了，但上下文明确有关机标识 |
| 2.3.67 | **修同一次 UPS 关机被收成两条记录**（关机标记归并窗口 5s → 30s） | 用户提报：开关机记录里同一次关机出现两条一模一样的「UPS 断电，nut 优雅关机」 |
| 2.3.68 | **修 v2.3.66 引入的回归：掉电异常关机全部漏判**（豁免需「标记→开机 ≤ 10 分钟」） | 用户提报：DXP4800（EC671JJ192402DDE）好几次掉电异常关机都没识别出来 |
| 2.3.69 | **BTRFS/LVM 卷组标注**：dm-N → 卷组 poolN（内核 BTRFS device label 证据 + storage_db pool/volume 表交叉），BTRFS 报错标签带「用途/挂载点/文件系统/dm-N」 | 用户提报：EC671 报告里 279 条 BTRFS error 全标 `device dm-0`，分不清是哪个存储池 |
| 2.3.70 | **挂载点改 UGOS 界面叫法**：`/volumeN` → `存储空间N`（整行匹配，非 /volumeN 形态原样保留） | 用户提报：存储空间1就是volume1、存储空间2就是volume2，标签要能直接对上界面 |
| 2.3.71 | **EXT4 卷组标注补链 + 删用途描述**：证据链③ `EXT4-fs (dm-N): mounted filesystem <fsuuid>` ↔ storage_db `volume.extra.fsuuid` → pool；标签去掉 description 段 | 用户提报（X48002J66H002792）：ext4 报错只标「设备 dm-1」没卷组；标签里的「docker及应用」不要 |
| 2.3.72 | **修「内核异常/存储服务异常」空标题**：buildDiagEvidence 补 RichHTML（按文件折叠 + 证据行明细，上限 300 条 + 60vh 滚动），两个标题进默认折叠列表 | 用户提报：X48002 报告硬盘诊断区块多出两个空 h3 |
| 2.3.73 | **NAS型号/SN/系统版本与插盘解耦**：无盘机器也显示设备信息（无盘时标题改「设备信息」，`disksec` 锚点保留） | 用户提报：设备没插盘时，整机信息跟着磁盘表一起消失 |
| 2.3.74 | **修外层目录跑法卷组标注失效**：kernelLogFiles 快路径（`<root>/log/`）找不到时递归收集全树 `kern.log*`（kern.log 优先于轮转号、浅层优先）；顺带修页脚/控制台 `vv2.3.73` 双 v | 用户提报：2.3.73 报告 EXT4 还是「设备 dm-1」——实为用户拖**外层目录**（log/ 在内层 diag_* 里），v2.3.69 起就有的盲区 |
| 2.3.75 | **pstore 复位原因融合 + 豁免 1/3 收紧**：解析 `pstore/ug_reset_reason.log`（collected_at 对齐开机横幅 ≤5min）；豁免 3 加 pstore 守门（reason 非 normal → 照标）；豁免 1 chainPos==2 收紧（链首 run=0 纯横幅 或 evs[i-2] 是开机才豁免）；shutdownTailRe 删 `dockerd\[`/`containerd`/`unmount` 运行期高频误命中（保留 `Unmounting `） | 用户提报（diag_HB670EE20240030B_2610041309）：2026-10-04T12:10:07 掉电漏判——被豁免 1（chainPos==2 无条件豁免，隐含前提"链首已打标"不成立）+ 豁免 3（短会话+近关机误推"人为试机"）双重吞掉；pstore 实锤该次开机复位原因 UNKNOWN |
| 2.3.76 | **开关机表格列宽优化**：时间/事件列 `white-space:nowrap` 不换行（着色样式合并进 kindStyle 避免双 style 属性），说明列 `word-break:break-word` 正常折行 | 用户提报：100% 缩放下时间戳换行成两行没法看日期 |
| 2.3.77 | **盘位点击复制 sysinfo 原始信息**：HDD/NVMe 两张表盘位（ata1/nvme1）可点击，复制六字段 JSON（model/serial/size/name/dev_name/slot，size 原始字节数）；JSON 藏 display:none span，copyText 走 textContent 取值；id 用 dkH{i}/dkN{i} 跨表防冲突 | 用户需求：盘位旁边加复制功能（AskUserQuestion 确认选「盘位文字可点击」方案），TAPD 工单粘贴用 |
| 2.3.78 | **盘位复制提示显眼化**：两张表表头「盘位」列头加 📋 图标（hover 有说明），盘位文字改蓝色+虚线下划线（可点击视觉暗示，不依赖 hover title） | 用户反馈：点击复制功能不明显，只有鼠标悬停才有提示 |
| 2.3.79 | **控制面板新增 uglink 远程连接异常检测**：rules.json ctl_serv 组加规则——（regex），话术引导排查代理容器/透明代理劫持 TLS，建议 *.ugnas.com 直连或加白 | 用户需求（EC661JJ482308586）：客户 NAS ctl_serv.slog 59 条该报错，远程访问异常 |
| 2.3.80 | **规则话术分层 + 同类条目合并**：Keyword/RuleResult 加 advice 字段（result 短标题 + advice 排查建议小字展示）；「网络不可达」三条合并为一条 regex（计数合并） | 用户反馈：①网络不可达有多条要整合；②uglink 话术太长——标题放关键信息、排查方式小字 |
| 2.3.81 | **无时间戳日志的上文时间回溯 + 首末次展示**：Match 加 Time（lookupUpstreamTS 同文件向上回溯 ≤2000 行，支持 ISO/syslog/斜杠 2026/10/05/短斜杠 10/04 22:21:38 推年四种格式）；showLast 放宽（内容相同但时间/位置不同也显示末次）；loc 行「首次/末次 时间」取代「日期 未知日期」；时间仅展示不进分组 key（聚合行为零变化）；顺带删掉无条件日期写入（原来时间+日期双份重复） | 用户需求：内存信息（dmidecode 纯文本块无时间戳，显示「日期 未知日期」且只见首现）要显示第一次和最后一次的信息+时间 |
| 2.3.82 | **首末次展示按用户规则收敛**：showLast 判定改为「信息完全一致则不显示最后一次」——对比整个命中块（Match Last 也存 Context；对比前 stripTsLines 过滤带时间戳的日志行，否则 context 窗口尾部扫进的 rsyslog 行会让对比永远不等）；首次/末次时间始终展示（不依赖 showLast）；上下文提取重构为 First/Last 共用 | 用户澄清：dmidecode 需要按第一次和最后一次输出，信息完全一致则不显示最后一次 |
| 2.3.83 | **ARM 盘位徽章附带 SN**：devGroupLabel 启发式路径加 snOf（报错时刻 ugvolume 时间线 ugSlotAt 优先，回退 sysinfo 快照 serialByDev）——sd 分支输出 `盘位 ATA1（sdb，SN xxx）`、default 分支输出 `设备 nvme0n1（SN xxx）`；盘位编号仍按 ARM 反转启发式，不启用 sysinfo slot 权威映射（v2.3.58 DH2300 语义顾虑维持） | 用户提报（DH4300PLUS，ARM）：报错簇徽章只有「盘位 ATA1（sdb）」，无法对照是哪块物理盘；实测 ugvolume 时间线在 ARM 可用（10-04 sda 与 10-05 sdb 为同一块盘，SN 相同） |
| 2.3.84 | **RAID 成员故障盘点名**：parseMdstat 捕获 mdstat 的 (F) 标记（RAIDArray 加 SlotDev/Failed），渲染层把缺失槽位从「#0 缺失」改为「#0 sdc2（ata1）故障(F)」、成员明细追加故障标记、降级原因点名故障盘 | 用户提报（EC671JJ382402DE9）：md1 RAID5 sdc2[0](F) 被 kick 出阵列，报告只显示「#0 缺失」看不出坏的是哪块盘 |

## 二·十二、v2.3.75 pstore 复位原因融合（掉电漏判根治）

**pstore/ug_reset_reason.log 是什么**：新固件 x86_intel 每次开机把**上次**复位原因落盘
`/proc/ug_stability/ug_reset_reason`，诊断包收集为 `pstore/ug_reset_reason.log`。每条记录
`# collected_at:`（距开机横幅 <2s）+ `Reason`（poweroff/normal_reboot/unknown…）。
**正常关机/重启必有软件原因**；掉电/死机/拔电时 software reason unavailable → UNKNOWN。
这是比 syslog 标记行更底层的证据（syslog 会轮转丢失、乱序回写，pstore 不会）。
⚠ 对齐必须用 collected_at（记录内 "Boot Time" 与横幅差 ~85s 是 EFI RTC 未同步的固有偏差）。

**HB670 漏判根因（两道豁免连环吞）**：
1. 豁免 1：chainPos==2 无条件豁免的隐含前提是"链首已因无标记死亡打了标"，但链首 12:05
   前面是 11:57 正常关机标记（正常开机，不打标）→ 前提不成立，12:10 被白豁免。
2. 豁免 3：前会话仅运行 2min44s（≤bootChainWindow）+ 距上次正常关机 8min07s（≤kexecChainWindow）
   → 误推"人为断电试机/入库停用"。pstore UNKNOWN 证明根本没走正常关机，推测不成立。

**修法**：
- 豁免 3 加 pstore 守门：本次开机 reason 非 normal（unknown 等）→ 不豁免照标；
  poweroff/normal_reboot 或无 pstore（旧固件）→ 维持旧行为。
- 豁免 1 chainPos==2 收紧：链首 run=0（纯内核横幅即复位，崩溃链特征，
  TestExtractBootEventsQuickFollowUpBootExempt 守护）或 evs[i-2] 也是开机（链首在无标记链中）
  才豁免；kexec 二段由豁免 2 覆盖不受影响。
- shutdownTailRe 删三个运行期高频词（HB670 包实测 containerd 11066 次/dockerd[ 2984 次/
  开机服务行 unmount 32 次），它们把 tailPending 喂成恒真、宽窗口豁免形同虚设。

**测试**：TestExtractBootEventsPstoreUnknownOverridesExempt（HB670 场景复刻）、
PstorePoweroffKeepsExempt（正常关机维持豁免）、NoPstoreLegacyBehavior（旧固件向后兼容）。

## 二·十一、v2.3.74 外层目录盲区（重要：用户真实跑法是外层！）

**现象**：同一台包，`-d 内层 diag_..._2610031532` 出 5 处卷组标签；`-d 外层 diag_..._202610031532` 出 0 处
（裸「设备 dm-1」）。用户报告落在外层 `report\` → 用户真实跑法就是外层（拖拽/TGZ-Monitor 解压产物）。

**根因**：`kernelLogFiles(root)` 只看 `<root>/log/kern.log*`（非递归）。外层没有 `log/`（在内层 diag_* 里）
→ dm-N↔pool 证据链（BTRFS label / EXT4 uuid 桥）全空 → `poolLabel` 返回空 → 分组标签退化为「设备 dm-N」。
规则扫描、findStorageDB 都是递归的，唯独这条链瞎——v2.3.69 引入时就带病，74 才暴露。

**修法**：快路径命中即用（`-d 内层` 行为不变，零回归风险）；找不到才递归 Walk 收集
`kern.log` / `kern.log.N`（跳过 .gz），排序 = kernLogPrio（kern.log=0 最新）→ 浅层 → 文件名。
回归用例 `TestKernelLogFilesNestedRoot`（嵌套兜底 / 快路径优先 / 轮转序）。

**教训**：**验证新功能必须覆盖用户的真实跑法（外层目录 / 拖拽），不能只用 -d 内层**。
同包双跑法（外层+内层）今后作为 dm 相关功能的固定回归项。

## 二·九、v2.3.69~71 dm-N 卷组标注 + 存储空间友好名（pool_map.go）

**为什么需要**：BTRFS/EXT4 内核报错只给 LVM 设备号 dm-N（如 `BTRFS error (device dm-0 state EA)`、
`EXT4-fs (dm-1): I/O error`），不给盘位也不给卷组名，用户无法判断是哪个池。

**三条证据链（都在内核日志，每次开机稳定复现，dm-N 编号跨开机不变）**：
1. `BTRFS: device label pool1 devid 1 transid ... /dev/dm-0 scanned by (udev-worker)` → dm-0 = pool1，最直接。
   ⚠ **仅 btrfs 卷打印**（v2.3.71 认知修正）——纯 ext4 机器一条都没有，v2.3.69 在 ext4 包上全空。
2. `/dev/mapper/ug_<SN>_<ts>_poolN-volumeM` → 补充 pool 存在性 + VG/LV 名（不含 dm 号，关联不了 dm-N）。
3. **v2.3.71 EXT4 uuid 桥**：`EXT4-fs (dm-1): mounted filesystem d6d7327e-... r/w` → dm-1 的 fsuuid
   → storage_db `volume.extra.fsuuid` 同值 → volume → pool → 挂载点。BTRFS 挂载行不带 uuid，
   所以链①③各自覆盖自家文件系统、天然互补。

**scanPoolMapping 顺序（v2.3.71 调整）**：先读 storage_db 建 uuidToPool 查表，再扫内核日志
（链③扫描时就要查 uuid→pool，顺序不能反）。storage_db 变体匹配复用 findStorageDB。

**storage_db 字段事实（两台真机验证）**：
- `volume.name` 就是 volume1/2/3，**不是**友好名；「存储空间N」是 UGOS 界面按编号渲染的。
- `volume.extra` JSON：`filesystem`（btrfs/ext4）+ `fsuuid`（与内核挂载行同值）+ `description`
  （用户自命名，如 "docker及应用"/"1# Basic"）——**v2.3.71 起标签不用 description**（用户要求删除）。
- `pool` 表：name（poolN）、vg_name。

**poolLabel 渲染规则（三态）**：
- 有映射：`卷组 pool1（存储空间1，btrfs，dm-0）`（v2.3.70 友好名；v2.3.71 删用途描述）。
- 有 dm 证据但该 dm-N 查不到映射：`LVM 设备 dm-9（未找到所属卷组映射）`——诚实呈现不编造。
- 无任何 dm 证据：返回空（保持沉默，不产出无意义标签）。

**v2.3.70 friendlyVolumeName**：整行匹配 `^/volume(\d+)$` 且 n>0 才转「存储空间N」；
`/volume0`、`/volume`、`/volume1/sub`、`/mnt/usb1` 等非标准形态**原样保留**（回归用例
`TestFriendlyVolumeName` 全覆盖）。

**回归用例**：`TestPoolLabelDmToPool`（含非标准挂载原样）、`TestFriendlyVolumeName`（8 边界）、
`TestScanPoolMappingExt4UUIDBridge`（v2.3.71，真实包 X48002J66H002792 数据逐字复刻 + sqlite 建库端到端）。

## 二·十、v2.3.72/73 报告渲染修复

**v2.3.72 空标题 bug（历史遗留，非 v2.3.71 回归）**：
- `buildDiagEvidence`（v1.8.7 移植）只填 `kw.Files` 结构、从不设置 `RichHTML/BasicInfo`，
  而硬盘诊断区块的渲染只吃这两个字段 → 「内核异常」「存储服务异常」渲染成空 `<h3>`。
  **所有历史包均如此**（out_test_6800/8800/657cb 验证过），X48002 包用户提报才暴露。
- 修法：buildDiagEvidence 按「数据库分析」同款折叠样式产出 RichHTML——外层 disk-item +
  按文件 `<details class="fold-disk">`（摘要带行号范围/最新时间，来自 fileSummary——
  v1.8.5 移植的死代码首次启用）+ 证据行（红左边框，行号 + 命中词 + 原文）。
- **展示上限 300 条**（`maxEvidenceShow`）+ 60vh 滚动容器：X48002 包内核异常 5908 条/
  存储服务异常 2122 条，全量渲染会让 report.html 无谓膨胀 1~2MB（故障时间线只展示最新
  60 条是同一思路）。各文件折叠条计数仍展示真实命中数，截断只影响明细行。
- main.go 折叠名单加入两个名字（与 数据库分析/完整SMART记录/故障时间线 同分支）。

**v2.3.73 设备信息与插盘解耦**：
- 原「NAS型号/SN/系统版本」meta 行整体在 `if len(in.Disks) > 0` 内 → 无盘整机信息消失。
- 修法：metaHTML 单独计算；有盘标题「磁盘与 SMART 信息」、无盘标题「设备信息」，
  共用 `id="disksec"` 锚点（顶部导航「磁盘与SMART」链接两种情况都有效）。
- **无盘验证法（可复用）**：合成最小包——`sysinfo.json`（`{"sn":"...","systemVersion":"...",
  "deviceName":"..."}`）+ `log/kern.log`（含 `DMI: UGREEN DXP4800` 行喂 extractNASModel），
  无 storage_db / 无磁盘 → 跑分析验证「设备信息」标题 + meta 行 + 无空磁盘表。

## 二·八、v2.3.68 修 v2.3.66 的回归（4 次掉电全漏判）——教训最重

**现象**：DXP4800（`diag_EC671JJ192402DDE_202609301537`）7 次开机只对应 3 次关机标记，
**一条「异常关机」都没有**。用户截图三处全是掉电：
- 09-28 21:16:54 最后一条是 `ug_wdt: fed by=ug_watchdogd`，**戛然而止** → 21:19:43 开机（间隔 2.8 分钟）
- 09-28 21:40:49 戛然而止 → 21:43:23 开机
- 09-30 00:11:29 戛然而止 → 07:45:31 开机

**根因（v2.3.66 引入的回归）**：`shutdownTailAge`（关机退出类证据累计）**只增不减、从不失效**。
19:45 那次**正常 reboot** 的标记之后，即使会话又跑了数小时、关机后再无一处退出证据，
`shutdownTailAge` 仍 >0 → 后续 4 次开机 `snapTailMarker` 全为 true
（debug 实测 `tailMarker` 恒 true、`tailAge` 一路涨到 590）。
**后果：规则 a（lastAct-lastMark > markerQuietWindow = 10min）永远轮不到执行** ——
它在第 1018 行被 `if evs[i].snapTailMarker { continue }` 提前短路掉了。

**🔴 走过的弯路（第一版修法无效）**：先试"给 shutdownTailAge 加行距衰减"（`shutdownTailWindow=600`），
**实测完全无效** —— 日志里 `storageStop` / `dockerd` / `Unmount` 这类词**每隔几行就命中一次**
`shutdownTailRe`，行距被不断归零（debug 实测 `tailGap` 恒为 ~100），衰减形同虚设。
**行距根本区分不了"关机尾巴"和"业务日志"** —— 只有 `storageStop` 独占行才算强证据。

**正确修法：豁免时额外要求「标记 → 本次开机 ≤ markerQuietWindow」**（用**时间**，不用行距）。
- 依据：正常关机的尾巴与开机横幅之间是**秒级~分钟级**；而"标记后跑了很久才掉电"会远超这个间隔。
- 实测该包 19:45 标记 → 21:17 最后活动 = **91.5 分钟**，正是规则 a 要抓的形态。
- 效果（debug）：4 次掉电全部「交由规则 a 判定」→ 报告 **4 次异常关机**；
  而 3 次正常重启（19:45 / 09-24 / 08-29，标记后 19~85 秒开机）仍正确豁免。

**教训**：
1. **"宽窗口豁免"类逻辑必须有时效**。无时效的豁免会跨会话"续命"，把后续所有事件吞掉。
2. **判定"会话是否还在跑"要用时间**（`lastAct - lastMark`），行距会被高频噪声词不断刷新而失效。
3. 加豁免逻辑后**必须用真实包回归**：v2.3.66 的两个用例（89/211 行 UPS 尾巴）都过了，
   但 EC671 这种"标记后长时间运行再掉电"的形态没覆盖到 —— 测试覆盖不足比 bug 更危险。
4. `BootEvent` 里的 `dbgLinesSinceMark` / `dbgTailAge` / `dbgTailPending` 三个字段
   只服务 `UGLA_DEBUG=1` 的判定过程输出，**不参与判定**（保留着方便下次排障）。

## 二·七、v2.3.67 同一次关机被收成两条（阈值卡在边界上）

**现象**：v2.3.66 修好后，同一次 UPS 优雅关机在开关机记录里出现**两条**一模一样的记录。

**根因：关机标记去重窗口 5 秒，对 UPS 流程不够。**
nut 优雅关机把 5 个关机指纹摊在 **5.68 秒**内：
```
20:12:49.323  nut-monitor: Executing automatic power-fail shutdown   ← 首条，被收录
20:12:54.770  shutdown: -----do /sbin/shutdown proc info-----      ← 距首条 5.45s，越过 5s 阈值 → 又收一条
20:12:54.976  acpid: exiting
20:12:55.000  nut-server/upsd: mainloop: Interrupted system call
```
实测两次的**首尾间隔分别是 5.448 / 5.055 秒**，都刚好越过 `< 5*time.Second` 阈值
（07-09 那次只差 0.055 秒被切开）——典型的"阈值卡在数据边界上"。

**修法**：归并窗口 `5s` → `30s`（`markerDedupWindow` 常量，抽到函数内并加注释说明来源）。
- 30s 覆盖整个 nut 流程（含 `blkdeactivate complete` 存储卸载）。
- 真实两次关机间隔必然远大于 30s（人手动关机也要几十秒），不会误合并。
- 原注释里"真实两次关机间隔必然远大于 5s"这个论断仍然成立，只是 5s 对 UPS 流程不够宽。

**修复效果（真实包）**：8 次关机对 8 次开机，一一配平；原先 9 次（含 2 条重复）。
回归用例 `TestExtractBootEventsUPSNoDuplicateMarker` 逐条复刻真实时间戳。

## 二·六、v2.3.66 修 UPS 优雅关机误判（两个叠加根因）

**现象**：DH4300PLUS（RK3588C）两台被标「开机（⚠ 异常关机）上次会话无正常关机流程，疑似直接断电/死机断电」，
但日志里关机流程**完整得很**。

**证据**（两次一模一样）：
```
nut-monitor: Executing automatic power-fail shutdown        ← UPS 断电，nut 发 FSD
shutdown: -----do /sbin/shutdown proc info-----             ← ⚠ 注意多一段路径
shutdown: 452388:/sbin/shutdown -h now
avahi-daemon: Got SIGTERM, quitting / Leaving mDNS multicast group ...（逐网卡）
dockerd: Processing signal 'terminated' / stopping restart-manager
acpid: exiting
Running storage shutdown script...  ← 无 syslog 前缀的裸行
/sbin/blkdeactivate complete                              ← 存储卸载完成
```

**根因一：指纹不匹配（`bootOffRe`）**
原有 `do shutdown proc info` 匹配不到这批固件打的 `do /sbin/shutdown proc info`（**多一段路径**）
→ 整个关机指纹块一条都没收到。
补：`do /sbin/shutdown proc info`、`Executing automatic power-fail shutdown`、
`acpid: exiting`、`mainloop: Interrupted system call`（后两个是 nut 优雅关机的旁证）。

**根因二：证据窗太小**
关机标记距开机横幅 **09-15 = 211 行**、**07-09 = 89 行**，而 `tailMarkerLines = 48` → 证据落在窗外作废。

**⚠ 关键教训：一味调大 tailMarkerLines 是错的！**
第一版直接 `48 → 320`，**测试立刻挂了**：
`TestExtractBootEventsMarkerThenHiddenSession` 守的是"关机标记后仍在跑数日的会话要标异常"，
窗口一放宽就把它误豁免了（320 行 > 该用例的 120 行心跳）。
**所以不能只靠行数**——行数无法区分"关机尾巴"与"业务心跳"。

**正确做法：独立计数 + 内容判据（`shutdownTailRe`）**
- `shutdownTailAge` 独立累加，只统计命中关机退出类字样的行
  （`shutdown:` / `Got SIGTERM` / `Leaving mDNS` / `stopping restart-manager` /
  `Processing signal 'terminated'` / `mainloop: Interrupted system call` / `port_close_start` /
  `acpid: exiting` / `blkdeactivate` / `Unmount` / `upsmon|upsd|dockerd|containerd`）
  —— 这些**业务运行期不会出现**，出现即说明"正在关机流程中"。
- 开机横幅处 `shutdownTailAge > 0` → 置 `shutdownTailPending` → `snapTailMarker` 也为 true。
- **命中新的关机标记时重置计数**（`shutdownTailAge = 0; shutdownTailPending = false`），
  否则会跨关机累积、把下一次会话也误豁免。
- 判据是"出现即足够"而不是"攒够 N 行"，因为 UPS 尾巴里这些日志本身就密集。

**文案新增**：`正常关机流程（UPS 断电，nut 优雅关机）` —— 与"电源键""存储卸载"区分开，
便于一眼看出是**市电断电**还是人为按电源。

**修复效果（真实包）**：两次误判消失，08-01 与 07-06 两次也顺带从"系统重启流程"修正；
「上次会话无正常关机流程」全文消失。
回归用例 `TestExtractBootEventsUPSGracefulShutdown` 覆盖 89 / 211 两种真实行距。

版本号三处联动：`versioninfo.json`（Patch + FileVersion/ProductVersion 字符串）、
`build_release.py`（VER3/VER4）、构建命令 `-ldflags "-X main.version=vX.Y.Z -X main.buildDate=..."`。

## 三、盘位标注体系（最核心的领域知识）

**标注优先级**（`authoritativeLabel`，仅 x86；ARM 不启用权威映射，走 v2.3.32 反转启发式）：

1. **UGOS 槽位时间线**（v2.3.62）：`storage_serv_ugvolume.slog` / 根目录 `ugvolume.log`，
   行格式 `slot[ata4]<分隔>disk[HDD]sdf<分隔>model[...]<分隔>sn[WD-1F04BXBU]<分隔>wwn[...]`。
   报错行按自身时刻取"之前最近一条" = 报错当时的权威盘位+SN（掉线盘、换盘前的历史报错都准）。
2. **sysinfo 快照**：slot 字段（sdf→ata4）+ serial。只代表"当前"，换盘后会整体重排。
3. **PCI 链兜底**（NVMe）：报错行设备名对不上快照/时间线时（换盘、重编号），
   报错时刻控制器号→PCI（`nvme nvmeX: pci function A` 行）→ sysinfo 快照链换算槽位/SN；
   快照里没有的盘标 `M.2（PCI 56:00.0）`。
4. **旧启发式**：x86 host+1=ATA 口、ARM 反转——已知在这些机型上会错，仅作无证据时的兜底。
5. **v2.3.65 新增：无 host 直证时用 sysinfo 槽位表判内外**。有些规则命中行**只有设备名、
   不带 `sd H:C:T:L:` host 地址**——典型是 `I/O error, dev sdi, sector N op 0x0:(READ)`。
   此时 `reScsiHostAddr` 匹配不到 → 旧启发式拿不到 host → 退化成"块设备 xxx"。
   但 **sysinfo 槽位表本身就是完整证据源**：内部 SATA/M.2 全在册，外接 USB 盘不在。
   所以「块设备名不在表里 + 行内无 host 直证（`hasHostInLine`）」→ 判「外接 USB 存储（sdi）」。
   - ⚠️ **必须同时要求"行内无 host 直证"**：行内若带 `sd H:C:T:L: [sdX]`（内核同句直证），
     说明 host→设备 有多数票证据，旧启发式能算对盘位，此时**不能**抢在前面改判外接。
     （v2.3.64 的 sdf 回归用例正是这种形态，第一版没加这个约束已被测试拦下。）
   - 内部盘走原有 slotLbl 路径，标签形如 `盘位 ata2（sdb，SN VR2AKRZK）`，与内核服务完全一致。
   - `hasHostInLine` 要求 host 地址与 `[sdX]` **在同一行内同现**，避免把上下文里另一条 sd 行误当本行证据。

**关键事实（实测，勿推翻）**：
- UGOS 的 slot `ataN` 与 label `Hard Drive N` 一一对应 = 物理盘位号；但**跨插拔/换盘会重排**，
  不是稳定标识。M.2 的 slot `nvmeN` ↔ `M.2 Hard Drive N` 同理。
- 内核 nvme 控制器编号（nvme0/1/2）**每次开机按探测顺序重排**；PCI 地址（01:00.0/56:00.0/57:00.0）
  才是 M.2 物理槽位的稳定标识。
- scsi host 与 ata 口不保证 host=ata-1（多控制器异步探测），scsi host 与盘位更无固定关系
  （实测 sdb=host3、sdd=host2）。所以**一切靠证据链，不做算术推算**。
- sd 设备名字母跨开机也会重排（探测顺序），同一物理盘在不同开机可能是 sdc 也可能是 sdf——
  跨时间定位物理盘只有 SN 和 PCI 可靠。
- ugvolume 时间戳**无时区后缀**，必须按本机时区（≈NAS 时区）解释（`parseDiagTSLocal`），
  否则与带 +08:00 的内核时间戳错位 8 小时，"最近一条"查询选错记录。
- slog 的分隔符是**字面文本 `#011`**（制表符转义），部分文件是真实制表符，正则两种都要兼容。
- **`sdh` 是歧义设备名（v2.3.64 血泪）**：devKeys 在"只有 host 地址、无块设备名"时会造
  **合成 token `sdh<host>`**（如 sdh5=host5），但真实设备名也可能是 `sdh`（第 8 个 sd 名字母）。
  判据**必须**用 `reSdhSynthetic = ^sdh(\d+)$`（要求带数字），**不能用 `strings.HasPrefix(t,"sdh")`** ——
  裸 `sdh` 会被 `TrimPrefix` 成空串、`Atoi("")=0`（error 被丢弃）→ host=0 → 误标 ATA1，且设备名被置空。
  旧代码共 3 处踩这个坑（`devGroupLabel` / `authoritativeLabel.isBlockSd` / `clusterGroups.keyOf`），已全修。
- **sd 名字母跨开机重排（DX4600 包实证）**：同一台机器多次开机，sda~sdd 的 host 号会互相交换
  （实测出现过 sda=host1/sdd=host0、sdb=host2/sdc=host3）。所以**历史报错时刻的盘位不能靠
  "当前快照的 sd→host 映射"反推**，只能靠 ugvolume 时间线 / SN / PCI 这类跨时间稳定锚。

## 四、构建与部署（每次发版的固定动作）

1. 改版本号三处（见上）。
2. `goversioninfo -o resource_windows_amd64.syso`（`C:\Users\2721\go\bin\goversioninfo.exe`；
   必须显式 -o，否则版本资源丢失；旧 syso 先删）。
3. `go test ./...`（不过不产 exe）。
4. `go build -ldflags "-X main.version=vX.Y.Z -X main.buildDate=日期" -o ugreen-Log-Analyzer.exe .`
5. **覆盖 `D:\ugreen-Log-Analyzer.exe`**（用户明确要求：每次更新都要做）。
6. **桌面交付归档 = `C:\Users\2721\Desktop\工具\监控+日志解压\ugreen-Log-Analyzer\`**
   （用户 2026-10-03 再次确认：以后每次发版都要更新到该路径；覆盖式写入
   `ugreen-Log-Analyzer-vX.Y.Z.exe`，**只保留最新 8 个版本**，超出按数字版本号删最旧的。
   这与项目内 `release\backup\` 是两套独立轮转，各 8 个。）
7. 归档 `release\ugreen-Log-Analyzer.exe` + `release\backup\ugreen-Log-Analyzer-vX.Y.Z.exe`
   （**保留最近 8 个版本**，按数字版本号轮转；build_release.py 的 [4]/[4b] 步骤已固化，
   抽成共用 `rotate()` 函数，桌面与项目 backup 各调一次）。
8. `build_release.py`（PROJ 已指向副本路径）一键做完全部步骤。

> ⚠️ 历史教训：v2.3.58~2.3.63 发版时只跑了项目内归档，**漏了桌面目录**，
> 导致桌面停在 v2.3.57（8 个名额被 2.3.50~57 占满轮转掉新版）。
> 已于 2026-10-03 从 release\backup 回填补齐，桌面现为 v2.3.55~63（缺 2.3.60，见下）。
> 现在 [4] 步骤会在日志里打印桌面实际保留清单，发版后请核对这一行。

已知缺口：v2.3.60 无备份（产物被覆盖，且未归档到桌面）；v2.3.58/59 的备份是无版本资源的开发构建。

## 五、验证流程（新功能的固定流程）

1. 单元测试：`go vet .` + `go test ./...`，新逻辑必须带用例（现有 40+ 用例：
   开关机判定 16 个、devMap/盘位标注约 10 个、NVMe/SN/时间线、mdstat、型号、SMART 等）。
2. **真实包验证**：本地留有三类基准包——
   - 6800 Ultra（换盘史复杂，`out_test_6800` / WXWork 缓存目录）：SATA 标注回归
   - 8800 Pro（`out_test_8800`）：NVMe PCI 标注回归（73 处 nvme2/PCI 56:00.0/SN S7DPNJ0W906028T）
   - EE720（eGPU 场景）：型号提取回归（NAS型号=DXP6800 Pro）
   - Downloads\657cb8360cc8：ugvolume 时间线 + SN 场景
3. 用户确认后：D:\ 覆盖 + backup 轮转。

## 六、验证包（本地基准，回归必跑）

| 包 | 验证什么 | 路径 |
|---|---|---|
| **DXP4800 EC671JJ192402DDE** | **v2.3.68 掉电异常关机回归**：4 次掉电必须标异常；3 次正常重启不得误标 | `C:\Users\2721\Downloads\diag_EC671JJ192402DDE_202609301537\diag_EC671JJ192402DDE_2609301537` |
| **DH4300PLUS H43001J59J00551D** | v2.3.66 开关机判定回归（UPS 优雅关机不得标异常）+ v2.3.67 不得出现重复关机记录 | `C:\Users\2721\Documents\WXWork\1688855090527629\Cache\File\2026-10\diag_H43001J59J00551D_202610031147\diag_H43001J59J00551D_2610031147` |
| **DX4600-ZX0422** | v2.3.64 sdh 外接盘标注回归（ATA1 必须为 0；sdh 标「外接 USB 存储（sdh）」） | `C:\Users\2721\Documents\WXWork\1688855090527629\Cache\File\2026-10\diag_EC554JJ4922026B4_202610030854(1)\diag_EC554JJ4922026B4_2610030856` |
| 6800 Ultra | SATA 标注回归（换盘史复杂） | `out_test_6800` / WXWork 缓存 |
| 8800 Pro | NVMe PCI 标注回归（73 处 nvme2/PCI 56:00.0/SN S7DPNJ0W906028T） | `out_test_8800` |
| EE720 | 型号提取回归（eGPU 场景，NAS型号=DXP6800 Pro） | 本地 |
| 657cb8360cc8 | ugvolume 时间线 + SN 场景 | `Downloads\` |

跑法：`_vXXX_test.exe -d "<包路径>" -o "<输出目录>" -clean-gz`，然后 grep 报告里的盘位标签。
**注意**：`devGroupLabel` 的入参是 `-d`（不是位置参数）；给 Python 传路径要用 `C:/...` 斜杠形式。

## 七、踩坑记录（都是真实翻过的车）

- `DMI:` 正则曾匹配进 `HDMI:`（无词边界）且 `[^,/]+` 跨行吞日志 → 型号被污染成整段报错。
- devKeys 曾把日志路径里的 `sdk.go` 认成块设备 `sdk`（`块设备 sdk` 误标）——既有 quirk，未修，
  改动需谨慎（影响分组 key）。
- scanDevEvidence 的文件去重按 base name（跨目录同名只扫一次）；ugvolume 文件在 appLog 和根目录都有。
- `-o` 参数：工具会自动在指定目录下再建 `report` 子目录——要覆盖 `X\report\report.html`
  应传 `-o X`（不是 `-o X\report`）。
- 对用户目录跑分析会解压 .gz 明文副本，务必带 `-clean-gz`（用户原包不留残留）。
- 开关机异常判定体系（豁免规则、恶意 shutdown.service 等）全在 `diag.go` extractBootEvents
  注释里，是历次用户提报的积累，**改动前先读注释**。
- Git Bash 下给 perl 传含 `\\` 的正则会被折叠一层：写四重反斜杠 `\\\\`。

## 八、已知边界 / 待办候选

- devKeys 的 `sdk.go`→`sdk` 误识别（见上）。
- 同盘跨日期的报错仍按天分簇（用户暂接受；要合并改 clusterGroups 的 key 一行）。
- 分组跨开机合并时（同文本同日期）以首现时刻的槽位/SN 为准，组内首末原文可核对。
- ugvolume 无记录且无 sysinfo 的老包 → 标注回退旧启发式（可能与盘位不符，属证据不足）。
- rules.json 无 NVMe APST 规则（每开机一条的信息性报错，暂未加入避免噪声）。
