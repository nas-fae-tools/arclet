# ugreen-Log-Analyzer

UGREEN NAS 诊断包日志分析器(Go,单文件 Windows EXE)。

面向 UGREEN FAE / 售后场景:解包诊断包(diag_*),按可扩展规则库扫描系统/应用日志,输出可检索的 HTML 报告。

## 核心能力

- **异常关机检测**:基于 syslog 开关机标记 + 多重豁免链 + pstore 复位原因(ug_reset_reason)兜底,识别掉电/死机断电/看门狗复位
- **磁盘与 SMART**:HDD(SMART 5/197/198/199)与 NVMe(已用寿命/备用空间/不安全断电)分表,盘位(sata ata1/nvme1)点击可复制 sysinfo 原始信息
- **dm-N 卷组标注**:BTRFS/EXT4 内核报错的 LVM 设备号 → 卷组/挂载点(存储空间N)映射,证据链含 BTRFS device label、EXT4 fsuuid、mapper 路径
- **规则库可扩展**:rules.json 定义文件分组 + 正则规则,命中按「标题 + 排查建议」分层展示
- **开关机时间线**:首末次信息 + 上文时间回溯(无时间戳的 dmidecode 等纯文本块)

## 构建

需要 Go 1.22+ 与 goversioninfo(可选,用于版本资源):

```
goversioninfo -o resource_windows_amd64.syso
go build -o ugreen-Log-Analyzer.exe .
```

resource_windows_amd64.syso 不入库,由 goversioninfo 从 versioninfo.json 生成。

## 用法

```
ugreen-Log-Analyzer.exe -d <诊断包目录> [-o 输出目录] [-clean-gz]
```

支持外层/嵌套诊断包目录,报告输出到 report/report.html。
