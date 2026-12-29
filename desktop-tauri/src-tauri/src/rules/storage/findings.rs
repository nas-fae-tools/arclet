//! 存储专项故障/状态规则，保留现版顺序：每行只记第一条，状态不冒充故障。
use super::time::Times;
use crate::{analyzer::Evidence, structured::Logs};
use regex::{RegexSet, RegexSetBuilder};
use std::sync::LazyLock;

pub struct Finding {
    pub title: String,
    pub state: bool,
    pub evidence: Evidence,
    pub at: i128,
    pub source_kind: &'static str,
}
struct Pattern {
    title: &'static str,
    expression: &'static str,
    state: bool,
}
const KERNEL: &[Pattern] = &[
    Pattern {
        title: "link is slow to respond（机械早期预警）",
        expression: "(?i)link is slow to respond",
        state: false,
    },
    Pattern {
        title: "failed command: READ FPDMA QUEUED",
        expression: "(?i)failed command: READ FPDMA QUEUED",
        state: false,
    },
    Pattern {
        title: "failed command: WRITE DMA",
        expression: "(?i)failed command: WRITE DMA",
        state: false,
    },
    Pattern {
        title: "failed command: READ DMA",
        expression: "(?i)failed command: READ DMA",
        state: false,
    },
    Pattern {
        title: "UNC 不可纠正读取错误（盘片物理缺陷）",
        expression: "error: \\{ UNC \\}",
        state: false,
    },
    Pattern {
        title: "SCSI Medium Error",
        expression: "(?i)Sense Key.*Medium Error",
        state: false,
    },
    Pattern {
        title: "介质格式损坏（物理损坏）",
        expression: "(?i)Medium format corrupted",
        state: false,
    },
    Pattern {
        title: "块层 I/O 错误",
        expression: "I/O error, dev ",
        state: false,
    },
    Pattern {
        title: "Buffer I/O error（文件系统缓冲读取失败）",
        expression: "Buffer I/O error",
        state: false,
    },
    Pattern {
        title: "分区表读取失败（原因待核对）",
        expression: "(?i)unable to read.*partition table",
        state: false,
    },
    Pattern {
        title: "SATA link down（空端口也可能出现，需结合上下文核对）",
        expression: "(?i)SATA link down",
        state: true,
    },
    Pattern {
        title: "COMRESET failed（SATA 通信复位失败）",
        expression: "(?i)COMRESET failed",
        state: false,
    },
    Pattern {
        title: "DID_BAD_TARGET（设备从总线消失）",
        expression: "DID_BAD_TARGET",
        state: false,
    },
    Pattern {
        title: "DID_TIME_OUT（命令超时）",
        expression: "DID_TIME_OUT",
        state: false,
    },
    Pattern {
        title: "cmd_age=N s（盘挂起）",
        expression: "cmd_age=\\d+s",
        state: false,
    },
    Pattern {
        title: "ATA 端口冻结需复位",
        expression: "exception Emask .* action 0xe frozen",
        state: false,
    },
    Pattern {
        title: "SAS HBA(mpi3mr) 上下文",
        expression: "mpi3mr",
        state: false,
    },
    Pattern {
        title: "SMART Prefailure Attribute",
        expression: "SMART Prefailure Attribute",
        state: false,
    },
    Pattern {
        title: "Raw_Read_Error_Rate changed",
        expression: "(?i)Raw_Read_Error_Rate changed from",
        state: false,
    },
    Pattern {
        title: "Reallocated_Sector_Ct changed",
        expression: "(?i)Reallocated_Sector_Ct changed from",
        state: false,
    },
    Pattern {
        title: "Current_Pending_Sector changed",
        expression: "(?i)Current_Pending_Sector changed from",
        state: false,
    },
    Pattern {
        title: "Offline_Uncorrectable changed",
        expression: "(?i)Offline_Uncorrectable changed from",
        state: false,
    },
    Pattern {
        title: "SMART 自检失败",
        expression: "(?i)Previous self-test completed.*error",
        state: false,
    },
    Pattern {
        title: "NVMe 响应超时或控制器复位",
        expression: r"(?i)\bnvme\d+.*(?:timed? ?out|reset(?:ting)? controller)",
        state: false,
    },
    Pattern {
        title: "SATA 命令超时或链路复位",
        expression: r"(?i)\bata\d+.*(?:timed? ?out|hard resetting link|soft resetting link)",
        state: false,
    },
    Pattern {
        title: "文件系统挂载失败",
        expression: r"(?i)(?:failed to mount|mount.*(?:failed|failure)).*(?:/volume\d+|pool\d+|sd[a-z]+\d+|dm-\d+)|(?:/volume\d+|pool\d+).*mount.*failed",
        state: false,
    },
];
const SERVICE: &[Pattern] = &[
    Pattern {
        title: "盘体失联但 SATA 线仍连接（盘体电子故障）",
        expression: "(?i)sata disk.*is not found.*but sata line is connect",
        state: false,
    },
    Pattern {
        title: "CRITICAL I/O error",
        expression: "(?i)CRITICAL.*I/O error",
        state: false,
    },
    Pattern {
        title: "SmartStatus Passed=false（SMART 健康检查失败）",
        expression: "(?i)SmartStatus.*Passed.*false",
        state: false,
    },
    Pattern {
        title: "DiskCheckFail=true",
        expression: "(?i)DiskCheckFail.*true",
        state: false,
    },
    Pattern {
        title: "分区表/GPT 不可读",
        expression: "(?i)partition.*not found.*skip auto recover",
        state: false,
    },
    Pattern {
        title: "RAID 无法组装（磁盘列表为空）",
        expression: "(?i)RaidAssemble.*error.*empty disk list",
        state: false,
    },
    Pattern {
        title: "RAID 组装失败",
        expression: "(?i)RaidAssemble.*(?:error|fail)",
        state: false,
    },
    Pattern {
        title: "文件系统挂载失败",
        expression: r"(?i)(?:failed to mount|mount.*(?:failed|failure)).*(?:/volume\d+|pool\d+)|(?:/volume\d+|pool\d+).*mount.*failed",
        state: false,
    },
    Pattern {
        title: "存储池成员盘缺失",
        expression: "(?i)pool.*disk.*notFound",
        state: false,
    },
    Pattern {
        title: "磁盘无响应 power-state unknown",
        expression: "(?i)power-state \"unknown\"",
        state: false,
    },
    Pattern {
        title: "磁盘无响应 exit status 5",
        expression: "exit status 5",
        state: false,
    },
    Pattern {
        title: "DID_BAD_TARGET",
        expression: "DID_BAD_TARGET",
        state: false,
    },
    Pattern {
        title: "I/O error",
        expression: "(?i)I/O error",
        state: false,
    },
    Pattern {
        title: "外接设备状态缓存删除失败（需结合移除记录核对）",
        expression: "(?i)extDiskStatCache\\.DeleteExtDiskByDevName\\(.*\\) error: disk .* not exist",
        state: false,
    },
    Pattern {
        title: "kicked（需结合上下文核对）",
        expression: "(?i)\\bkicked\\b",
        state: true,
    },
    Pattern {
        title: "faulty（需结合上下文核对）",
        expression: "(?i)\\bfaulty\\b",
        state: true,
    },
    Pattern {
        title: "marked（需结合上下文核对）",
        expression: "(?i)\\bmarked\\b",
        state: true,
    },
    Pattern {
        title: "removed（需结合上下文核对）",
        expression: "(?i)\\bremoved\\b",
        state: true,
    },
];
fn set(patterns: &[Pattern]) -> RegexSet {
    RegexSetBuilder::new(
        patterns
            .iter()
            .map(|p| super::super::re2_source(p.expression)),
    )
    .build()
    .expect("内置存储规则")
}

pub(super) struct Matcher {
    patterns: &'static [Pattern],
    set: RegexSet,
    kind: &'static str,
}
pub(super) fn for_file(path: &std::path::Path, recover: bool) -> Option<&'static Matcher> {
    static KERN: LazyLock<Matcher> = LazyLock::new(|| Matcher {
        patterns: KERNEL,
        set: set(KERNEL),
        kind: "kern",
    });
    static SMART: LazyLock<Matcher> = LazyLock::new(|| Matcher {
        patterns: &KERNEL[17..],
        set: set(&KERNEL[17..]),
        kind: "kern",
    });
    static SLOG: LazyLock<Matcher> = LazyLock::new(|| Matcher {
        patterns: SERVICE,
        set: set(SERVICE),
        kind: "slog",
    });
    let name = path.file_name()?.to_string_lossy();
    if name.starts_with("kern.log")
        || recover
            && ["syslog", "journal", "messages", "dmesg"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
    {
        Some(&KERN)
    } else if name.starts_with("syslog") {
        Some(&SMART)
    } else if name.starts_with("storage_serv") {
        Some(&SLOG)
    } else {
        None
    }
}
impl Matcher {
    pub(super) fn scan(
        &self,
        logs: &Logs<'_>,
        path: &std::path::Path,
        n: usize,
        line: &str,
        times: &Times,
        out: &mut Vec<Finding>,
    ) {
        if self.set.is_match(line)
            && let Some(index) = self.set.matches(line).iter().next()
        {
            let pattern = &self.patterns[index];
            out.push(Finding {
                title: pattern.title.into(),
                state: pattern.state,
                evidence: logs.evidence(path, n, line),
                at: times.nano(line),
                source_kind: self.kind,
            });
        }
    }
}
