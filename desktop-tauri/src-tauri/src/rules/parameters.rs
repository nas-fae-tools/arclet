//! 专项规则的类型化参数。来源、完整性、时间关联和反证条件由对应 Rust 规则执行。
use super::{DiagnosticInfo, Diagnostics, McuRule, MemoryRule, SataRule};

pub(super) fn diagnostics() -> Diagnostics {
    Diagnostics {
        memory: MemoryRule {
            source: "cmd/dmidecode.log".into(),
            dmi_types: vec![16, 17],
            category: "系统信息".into(),
            result: "内存信息".into(),
        },
        memory_compatibility: super::memory_compatibility::snapshot(),
        mcu: McuRule {
            latest_versions: [
                ("DH4300 Plus".into(), 15),
            ].into_iter().collect(),
            below_template: "旧版 MCU 可能触发内核空指针，导致系统卡死、需断电恢复，并存在硬盘损坏风险。升级系统至 1.17 前，正常关机并取出硬盘后再升级。".into(),
            equal_template: "MCU版本：{version}；当前最新版本：{latest}。已是最新版本。".into(),
            above_template: "MCU版本：{version}；当前最新版本：{latest}。日志版本高于当前已知最新版本，请核对最新发布信息。".into(),
        },
        sata_controller: SataRule {
            models: vec!["DXP4800".into(), "DXP4800 Plus".into(), "DXP4800 Pro".into()],
            present_terms: vec!["SATA controller".into(), "[0106]".into(), "[1b21:1164]".into()],
            reference: "SATA controller [0106] / ASM1164 [1b21:1164]".into(),
            info: DiagnosticInfo {
                    category: "系统日志".into(),
                    result: "SATA 控制器未识别".into(),
                    major: true,
                    advice: "最新 lspci 清单缺少 SATA 控制器（预期 ASM1164 [1b21:1164]），可能导致内置 SATA 硬盘全部无法识别。处理建议：正常关机并断开电源后，检查 SATA Board 与主板的连接，清洁接口金手指并重新连接，开机后复核硬盘识别情况。若仍未恢复，请联系售后进一步排查。".into(),
            },
        },
        factory_space: DiagnosticInfo {
                category: "系统日志".into(),
                result: "/mnt/factory 空间或升级写入异常".into(),
                major: true,
                advice: "建议工程人员先核实 /mnt/factory 的占用及 formats.log 的用途，备份并确认可清理后再处理；不要清空整个分区，之后按官方流程重试升级。".into(),
        },
    }
}

pub(super) const IGNORE_PATTERNS: &[&str] = &[
    "resize-helper\\[\\d+\\]: touch: setting times of '/rootfs/[^']*': Read-only file system",
    "BTRFS error \\(device [^)]*\\): usrquota disabled due to failed to load tree",
];
