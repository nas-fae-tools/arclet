# ugreen-nas-diag-tools

UGREEN NAS FAE 诊断工具链（原 `ugreen-Log-Analyzer` + `ugreen-TGZ-Monitor` 两仓合并，历史完整保留）。

一个仓库、两个独立子项目——**各自独立版本号、独立构建、独立 Release**（tag 前缀区分：`log-analyzer-vX.Y.Z` / `tgz-monitor-vA.B.C`）。

| 子项目 | 技术栈 | 当前版本 | 用途 |
|---|---|---|---|
| [log-analyzer/](log-analyzer/) | Go（单文件 EXE） | v2.3.83 | 诊断包日志解压与智能分析 |
| [tgz-monitor/](tgz-monitor/) | Python/tkinter（PyInstaller） | v17.3.9 | 诊断包（tgz）监控巡检 |

典型流程：**TGZ-Monitor** 盯诊断包目录、预检包结构 → **Log-Analyzer** 解包深挖，产出可检索的 HTML 报告。

## 子项目

### 1. log-analyzer — 日志解压分析器

解包诊断包（diag_*），按可扩展规则库扫描系统/应用日志，输出可检索的 HTML 报告。

- **异常关机检测**：syslog 开关机标记 + 多重豁免链 + pstore 复位原因（ug_reset_reason）兜底
- **磁盘与 SMART**：HDD/NVMe 分表，盘位点击复制 sysinfo 原始信息；ARM 盘位徽章附带 SN
- **dm-N 卷组标注**：BTRFS/EXT4 报错的 LVM 设备号 → 卷组/挂载点（存储空间N）映射
- **规则库可扩展**：rules.json 正则规则，「标题 + 排查建议」分层展示
- **开关机时间线**：首末次信息 + 上文时间回溯

详见 [log-analyzer/README.md](log-analyzer/README.md)。

### 2. tgz-monitor — 诊断包监控

监控诊断包目录变化、预检包结构，为排障流程提供包级追踪；三路告警（任务栏闪烁 + 托盘橙色 + 气泡通知）。

详见 [tgz-monitor/](tgz-monitor/) 内 `PROJECT_MEMORY.md`。

## 构建

- **log-analyzer**：Go 1.22+，`goversioninfo -o resource_windows_amd64.syso && go build -o ugreen-Log-Analyzer.exe .`（syso 不入库）
- **tgz-monitor**：必须在带 tkinter 的专用 venv（`envs/tgz-build`）打包，`build_release.py` 静默出 `_build_out.txt`

## 发布约定

- Release tag：`log-analyzer-vX.Y.Z` / `tgz-monitor-vA.B.C`，附件为对应 EXE
- 子项目各自版本独立演进，互不影响
