//! SMART 专项判断，与报告展示分离。按属性名解释 ATA 语义，NVMe 同号属性不能当坏道。
use crate::structured::{Disk, SmartAttr};
#[derive(Default, Debug, serde::Serialize)]
pub struct Snapshot {
    pub realloc: Option<i64>,
    pub pending: Option<i64>,
    pub offline: Option<i64>,
    pub crc: Option<i64>,
    pub label: String,
    pub detail: String,
    pub severity: u8,
}
impl Snapshot {
    fn complete(&self) -> bool {
        self.realloc.is_some() && self.pending.is_some() && self.offline.is_some()
    }
    fn media(&self) -> i64 {
        self.realloc
            .unwrap_or(0)
            .max(self.pending.unwrap_or(0))
            .max(self.offline.unwrap_or(0))
    }
}
pub fn snapshot(attrs: &[SmartAttr], nvme: bool) -> Snapshot {
    let value = |key: &str| {
        attrs
            .iter()
            .find(|a| super::database::attr_key(&a.name) == Some(key))
            .and_then(|a| a.raw.as_i64().or_else(|| a.raw["value"].as_i64()))
    };
    let mut result = Snapshot {
        realloc: value("realloc"),
        pending: value("pending"),
        offline: value("offline"),
        crc: value("crc"),
        ..Snapshot::default()
    };
    let mut parts = Vec::new();
    if result.realloc.is_some_and(|v| v > 0) {
        let v = result.realloc.unwrap();
        parts.push(format!("重映射(id5)={v}"));
        result.severity = if v >= 1000 {
            3
        } else if v >= 100 {
            2
        } else {
            1
        };
    }
    if result.pending.is_some_and(|v| v > 0) {
        let v = result.pending.unwrap();
        parts.push(format!("待映射(id197)={v}"));
        result.severity = result.severity.max(if v >= 1000 { 3 } else { 2 });
    }
    if result.offline.is_some_and(|v| v > 0) {
        parts.push(format!("离线不可纠(id198)={}", result.offline.unwrap()));
        result.severity = 3;
    }
    let joined = parts.join(" / ");
    (result.label, result.detail) = match result.severity {
        1 => (
            "轻微预警".into(),
            format!(
                "{joined} → 盘体开始出现坏道并被替换，建议观察是否持续增长（结合数据库分析历史趋势）"
            ),
        ),
        2 => (
            "警告".into(),
            format!("{joined} → 已有扇区读取出错/等待重映射，数据访问受影响，建议尽快备份数据"),
        ),
        3 => (
            "严重".into(),
            format!(
                "{joined} → 存在不可纠正/大量重映射扇区，数据丢失风险高，立即备份数据并更换硬盘"
            ),
        ),
        _ if nvme => (
            "不适用".into(),
            "NVMe 使用独立健康指标，不按 ATA 属性编号判断介质健康。".into(),
        ),
        _ if result.complete() => (
            "健康".into(),
            "重映射/待映射/离线不可纠均为 0，盘片介质正常".into(),
        ),
        _ => (
            "未确认".into(),
            "缺少完整 ATA 介质属性，不能将缺失值当作健康零值。".into(),
        ),
    };
    result
}
#[derive(Default)]
pub struct Verdict {
    pub title: String,
    pub reason: String,
    pub color: &'static str,
}
pub fn verdict(disks: &[Disk]) -> Verdict {
    let Some((index, maxc)) = disks
        .iter()
        .enumerate()
        .max_by_key(|(i, d)| (d.health.crc.unwrap_or(0), std::cmp::Reverse(*i)))
    else {
        return Verdict {
            title: "UNKNOWN".into(),
            reason: "未获取到硬盘 SMART 数据（无 sysinfo.json 或解析失败）。".into(),
            color: "#6b7280",
        };
    };
    let crc = maxc.health.crc.unwrap_or(0);
    if crc > 1000 && maxc.health.complete() && maxc.health.media() == 0 {
        let peers = disks
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != index)
            .map(|(_, d)| d.health.crc.unwrap_or(0))
            .max()
            .unwrap_or(0);
        if peers > crc * 5 / 100 {
            return Verdict {
                title: "CABLE/CONNECTOR（多盘同高，疑似背板/端口）".into(),
                reason: format!(
                    "硬盘{}({}) 的 UDMA_CRC(id199) raw={crc}，且介质属性(重映射/待映射/离线不可纠)全为 0；同阵列其他盘 CRC 也偏高（最高 {peers}）。→ SATA 信号完整性（线缆/连接器/背板）问题，不是盘片坏道。",
                    index + 1,
                    maxc.info.name
                ),
                color: "#1565c0",
            };
        }
        return Verdict {
            title: "CABLE/CONNECTOR（线缆/接口信号错误）".into(),
            reason: format!(
                "硬盘{}({}) 的 UDMA_CRC(id199) raw={crc} 远高于其他盘，且介质属性(重映射/待映射/离线不可纠)全为 0。→ 优先排查 SATA 线缆/接口/背板信号问题，不要直接废弃硬盘。隔离判定：CRC 跟盘走→盘接口坏(RMA)；跟盘位走→背板/端口坏。",
                index + 1,
                maxc.info.name
            ),
            color: "#1565c0",
        };
    }
    if let Some((index, d)) = disks
        .iter()
        .enumerate()
        .filter(|(_, d)| d.health.media() > 0)
        .max_by_key(|(i, d)| (d.health.media(), std::cmp::Reverse(*i)))
    {
        return Verdict {
            title: "DISK_BODY（盘体介质缺陷）".into(),
            reason: format!(
                "硬盘{}({}) 介质属性非零（重映射(id5)={}/待映射(id197)={}/离线不可纠(id198)={}）→ 盘体盘片/磁头物理缺陷，建议保修换盘并尽快备份数据。",
                index + 1,
                d.info.name,
                d.health.realloc.unwrap_or(0),
                d.health.pending.unwrap_or(0),
                d.health.offline.unwrap_or(0)
            ),
            color: "#c62828",
        };
    }
    Verdict {
        title: "UNKNOWN（CRC 与介质属性未发现明确故障信号）".into(),
        reason: "需结合日志、属性采集完整性及历史趋势进一步判断。".into(),
        color: "#6b7280",
    }
}
