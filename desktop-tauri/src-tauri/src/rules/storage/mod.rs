//! 存储规则统一入口：先确认采集根，再读离线库、建立历史身份，最后归并事件。
pub(crate) mod database;
mod findings;
pub(crate) mod health;
pub(super) mod history;
pub(super) mod time;
mod topology;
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
    pub database: database::Database,
    pub groups: Vec<Group>,
    pub notice: String,
    pub findings: Vec<findings::Finding>,
    pub verdict: health::Verdict,
    pub snapshot_pci: BTreeMap<String, String>,
    pub timeline: Vec<TimelineEvent>,
}
pub struct TimelineEvent {
    pub at: i128,
    pub clock: String,
    pub source: String,
    pub kind: &'static str,
    pub text: String,
}
pub(super) fn parent_disk(value: &str) -> String {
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
pub(super) fn is_storage(line: &str) -> bool {
    !devices(line).is_empty()
        || crate::parser_regex!(
            r"(?i)\bpool\d+\b|/?\bvolume\d+\b|\bSN\s+[^\s，）;]+|sn\[[^\]]*\]|slot\[[^\]]*\]"
        )
        .is_match(line)
        || line.contains("EXT4-fs")
        || line.contains("BTRFS")
        || line.contains("/dev/mapper/")
}
fn root_for(path: &Path) -> Option<PathBuf> {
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
    let dir = path.parent()?;
    Some(
        if dir
            .file_name()
            .is_some_and(|n| ["log", "applog"].iter().any(|s| n.eq_ignore_ascii_case(s)))
        {
            dir.parent()?.to_path_buf()
        } else {
            dir.to_path_buf()
        },
    )
}
fn database_name(name: &str) -> bool {
    crate::parser_regex!(r"(?i)^storage[\s_.-]*db(\.\w+)?$").is_match(name)
}
fn source_paths(logs: &Logs<'_>, root: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = logs
        .primary_paths()
        .filter(|p| {
            let Some(parent) = p.parent() else {
                return false;
            };
            let within = parent == root
                || parent.parent() == Some(root)
                    && parent.file_name().is_some_and(|n| {
                        ["log", "applog", "log_serv", "cmd"]
                            .iter()
                            .any(|s| n.eq_ignore_ascii_case(s))
                    });
            let low = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            within
                && [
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
                .any(|s| low.starts_with(s))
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
    let roots: BTreeSet<_> = logs.primary_paths().filter_map(|p| root_for(p)).collect();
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
                && p.file_name()
                    .is_some_and(|n| database_name(&n.to_string_lossy()))
        })
        .min_by_key(|p| {
            (
                p.file_name().unwrap_or_default() != "storage_db",
                (*p).clone(),
            )
        });
    let database = if let Some(path) = db_path {
        database::read(logs, path, warnings)?
    } else {
        database::Database::default()
    };
    let times = time::Times::prepare(logs, &paths, warnings)?;
    let history = History::collect(logs, &paths, &times, disks, &database, warnings)?;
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
            source: f.evidence.file.clone(),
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
    Ok(Storage {
        database,
        groups,
        notice: String::new(),
        findings: history.findings,
        verdict: health::verdict(disks),
        snapshot_pci,
        timeline,
    })
}
