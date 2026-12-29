//! 存储规则统一入口：先确认采集根，再读离线库、建立历史身份，最后归并事件。
pub(crate) mod database;
mod findings;
pub(crate) mod health;
pub(super) mod history;
pub(crate) mod layout;
pub(crate) mod system;
pub(super) mod time;
mod topology;
pub(crate) mod ups;
mod usb;
use super::grouping::Group;
use crate::{
    analyzer::Scan,
    structured::{Disk, Logs},
};
use history::History;
pub(crate) use history::{Candidate, Identity};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct Storage {
    pub(crate) system: system::System,
    pub(crate) ups: ups::Ups,
    df: layout::LogDf,
    pub(crate) capture: layout::Capture,
    pub(crate) archive: layout::Archive,
    pub database: database::Database,
    pub groups: Vec<Group>,
    pub notice: String,
    pub findings: Vec<findings::Finding>,
    pub verdict: health::Verdict,
    pub snapshot_pci: BTreeMap<String, String>,
    pub last_slots: history::SlotMap,
    pub(crate) previous_slots: history::SlotMap,
    pub timeline: Vec<TimelineEvent>,
}
pub struct TimelineEvent {
    pub at: i128,
    pub clock: String,
    pub source: String,
    pub kind: &'static str,
    pub text: String,
}
pub(crate) fn parent_disk(value: &str) -> String {
    let value = value.trim_start_matches("/dev/").to_ascii_lowercase();
    if let Some(m) =
        crate::parser_regex!(r"^(sd[a-z]+)\d+$|^((?:nvme\d+n\d+|mmcblk\d+))p\d+$").captures(&value)
    {
        return m.get(1).or_else(|| m.get(2)).unwrap().as_str().into();
    }
    value
}
pub(super) fn devices(line: &str) -> Vec<String> {
    let mut tokens: BTreeSet<_> = crate::parser_regex!(r"(?i)\b(?:ata\d+|nvme\d+n\d+(?:p\d+)?|mmcblk\d+(?:p\d+)?|md\d+|dm-\d+|bcache\d+|sd[a-z]+\d*|nvme\d+)\b")
        .find_iter(line).map(|m| parent_disk(m.as_str())).collect();
    tokens.extend(
        crate::parser_regex!(r"(?i)\bHard Drive\s+(\d+)\b")
            .captures_iter(line)
            .map(|m| format!("bayata{}", &m[1])),
    );
    if !tokens.iter().any(|t| t.starts_with("sd"))
        && let Some(m) = crate::parser_regex!(r"\bsd\s+(\d+):\d+:\d+:\d+").captures(line)
    {
        tokens.insert(format!("sdh{}", &m[1]));
    }
    tokens.into_iter().collect()
}
pub(super) fn is_storage(line: &str, devices: &[String]) -> bool {
    !devices.is_empty()
        || crate::parser_regex!(
            r"(?i)\bpool\d+\b|/?\bvolume\d+\b|\bSN\s+[^\s，）;]+|sn\[[^\]]*\]|slot\[[^\]]*\]"
        )
        .is_match(line)
        || line.contains("EXT4-fs")
        || line.contains("BTRFS")
        || line.contains("/dev/mapper/")
}
// 根识别和日志归属共用标准采集子目录，避免 cmd/dmesg、log_serv 等把同一份日志拆开。
fn capture_child(directory: &Path) -> bool {
    directory.file_name().is_some_and(|name| {
        ["log", "applog", "log_serv", "cmd"]
            .iter()
            .any(|child| name.eq_ignore_ascii_case(child))
    })
}

fn capture_root(directory: &Path, scan_root: &Path) -> Option<PathBuf> {
    let root = if directory != scan_root && capture_child(directory) {
        directory.parent()?
    } else {
        directory
    };
    Some(root.to_path_buf())
}

pub(crate) fn root_for(path: &Path, scan_root: &Path) -> Option<PathBuf> {
    let directory = path.parent()?;
    // pstore 的 dmesg-ramoops 是上次会话的崩溃快照，不是独立的硬盘采集。
    if directory
        .strip_prefix(scan_root)
        .ok()?
        .components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case("pstore"))
    {
        return None;
    }
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    let name = name.trim_end_matches(".gz");
    if !(name.starts_with("kern.log")
        || name.starts_with("syslog")
        || name.starts_with("dmesg")
        || name.starts_with("messages")
        || name.starts_with("journal")
        || name.starts_with("storage_serv")
        || name == "sysinfo.json"
        || name == "mdstat.log"
        || database_name(name))
    {
        return None;
    }
    capture_root(directory, scan_root)
}
fn database_name(name: &str) -> bool {
    crate::parser_regex!(r"(?i)^storage[\s_.-]*db(\.\w+)?$").is_match(name)
}
pub(super) fn time_source(name: &str) -> bool {
    [
        "kern",
        "syslog",
        "journal",
        "dmesg",
        "messages",
        "storage_serv",
        "ugvolume",
        "lsblk",
        "blkid",
        "mount",
        "df.log",
    ]
    .iter()
    .any(|s| name.starts_with(s))
}
fn source_paths(logs: &Logs<'_>, root: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = logs
        .primary_paths()
        .filter(|p| {
            let Some(parent) = p.parent() else {
                return false;
            };
            let within = parent == root || parent.parent() == Some(root) && capture_child(parent);
            let low = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            within && time_source(&low)
        })
        .cloned()
        .collect();
    paths.sort_by_key(|p| {
        let name = p
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let base = name.trim_end_matches(".gz");
        let rotation = base
            .rsplit_once('.')
            .and_then(|(_, n)| n.parse::<i32>().ok())
            .unwrap_or(0);
        (name.contains("ugvolume"), -rotation, p.clone())
    });
    paths
}
pub(super) fn collect(
    logs: &Logs<'_>,
    disks: &[Disk],
    scan: &mut Scan,
    warnings: &mut Vec<String>,
) -> Result<Storage, String> {
    let mut roots: BTreeSet<_> = logs
        .primary_paths()
        .filter_map(|p| root_for(p, logs.root))
        .collect();
    // 仅有分区快照和缓存库的精简日志也可能带一层解包目录。
    if roots.is_empty() {
        roots.extend(
            logs.primary_paths()
                .filter(|p| crate::structured::source_name_is(p, "lsblk.log"))
                .filter_map(|p| capture_root(p.parent()?, logs.root)),
        );
    }
    if roots.len() > 1 {
        return Ok(Storage {
            notice: "发现多个采集目录，已省略硬盘诊断；请分别选择采集目录单独分析。".into(),
            ..Storage::default()
        });
    }
    let root = roots.first().map_or(logs.root, PathBuf::as_path);
    let paths = source_paths(logs, root);
    let db_path = logs
        .primary_paths()
        .filter(|p| {
            p.parent() == Some(root)
                && p.file_name().is_some_and(|n| {
                    let name = n.to_string_lossy().to_ascii_lowercase();
                    database_name(name.strip_suffix(".gz").unwrap_or(&name))
                })
        })
        .min_by_key(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            let lower = name.to_ascii_lowercase();
            (
                lower.trim_end_matches(".gz") != "storage_db",
                name != "storage_db",
                (*p).clone(),
            )
        });
    let database = if let Some(path) = db_path {
        database::read(logs, path, warnings)?
    } else {
        database::Database::default()
    };
    let times = time::Times::prepare(logs, &paths, warnings)?;
    let mut history = History::collect(logs, &paths, &times, disks, &database, warnings)?;
    history.system.fallback(logs, root, warnings)?;
    history.ups.collect(logs, root, warnings)?;
    let groups = super::grouping::collect(scan, &times, &history, logs.cancel)?;
    let snapshot_pci = disks
        .iter()
        .map(|disk| (disk.info.name.clone(), history.snapshot_pci(disk)))
        .collect();
    let mut timeline: Vec<_> = history
        .findings
        .iter()
        .map(|f| TimelineEvent {
            at: f.at,
            clock: crate::structured::timestamp(&f.evidence.line).replace('T', " "),
            source: f.evidence.file.to_string(),
            kind: if f.state { "state" } else { f.source_kind },
            text: format!(
                "{} — {}",
                f.title,
                f.evidence.line.chars().take(160).collect::<String>()
            ),
        })
        .collect();
    for disk in &database.disks {
        timeline.extend(
            disk.records
                .iter()
                .filter(|r| r.status == 6)
                .map(|r| TimelineEvent {
                    at: times.nano(&r.created),
                    clock: database::human_time(&r.created),
                    source: "storage_db".into(),
                    kind: "db",
                    text: format!(
                        "SMART 检测失败 disk#{} {} {}",
                        disk.id, disk.model, disk.serial
                    ),
                }),
        );
    }
    timeline.sort_by_key(|event| std::cmp::Reverse(event.at));
    let (last_slots, previous_slots) = history.slot_records(disks);
    let archive = layout::Archive::collect(
        &mut history,
        &database,
        !previous_slots.is_empty(),
        logs.cancel,
    )?;
    Ok(Storage {
        archive,
        capture: layout::Capture::default(),
        last_slots,
        previous_slots,
        system: history.system,
        ups: history.ups,
        df: history.df,
        database,
        groups,
        notice: String::new(),
        findings: history.findings,
        verdict: health::verdict(disks),
        snapshot_pci,
        timeline,
    })
}
