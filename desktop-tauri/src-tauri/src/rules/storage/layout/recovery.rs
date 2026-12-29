//! 空盘采集时只恢复有登记关系或带时间的历史数据。历史对象不进入当前磁盘及阵列列表。
use super::{Group, HistoricalDisk, PAST_DISKS, Snapshot, cache, pool_name};
use crate::rules::storage::{
    database::{Database, Pool, record_time},
    devices,
    history::History,
    time,
};
use crate::structured::{self, Structured};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::AtomicBool,
};

#[derive(Default, PartialEq, Eq)]
pub(crate) enum Capture {
    #[default]
    Current,
    NoDataDisks,
    Incomplete,
}

pub(super) fn classify(
    data: &Structured,
    snap: &Snapshot,
    groups: &BTreeMap<String, Group>,
    devices: &BTreeMap<String, String>,
) -> Capture {
    let db = &data.storage.database;
    if !data.storage.notice.is_empty()
        || db.pools.is_empty()
            && db.caches.is_empty()
            && (db.pool_table_empty
                || data.storage.last_slots.is_empty()
                || !snap.volume_paths.is_empty()
                || data.skipped_disks && snap.physical_disks.is_empty())
    {
        return Capture::Current;
    }
    let auxiliary = |name: &str| {
        name.starts_with("系统盘 /dev/")
            || name.starts_with("SSD缓存")
            || name.starts_with("外部存储")
            || name == "未使用"
    };
    if groups
        .iter()
        .any(|(name, g)| !auxiliary(name) && name != super::UNKNOWN && !g.disks.is_empty())
    {
        return if data.skipped_disks {
            Capture::Incomplete
        } else {
            Capture::Current
        };
    }
    // 底层仍能看到数据盘、卷、未归属阵列或不明设备时，即使 sysinfo 清单为空也不能判作空盘。
    if data.skipped_disks
        || groups.contains_key(super::UNKNOWN)
        || snap.physical_disks.is_empty()
        || snap.unrecognized_disk
        || !snap.volume_paths.is_empty()
        || snap
            .physical_disks
            .iter()
            .any(|d| !devices.get(d).is_some_and(|name| auxiliary(name)))
        || groups
            .iter()
            .any(|(name, g)| !auxiliary(name) && !g.raids.is_empty())
    {
        return Capture::Incomplete;
    }
    Capture::NoDataDisks
}

// 缺少登记库时，旧卷组名可能属于已经删除的池。只展示卷和盘位快照，不据此重建存储池。
pub(super) fn without_pools(data: &Structured, groups: &mut BTreeMap<String, Group>) {
    groups.entry(PAST_DISKS.into()).or_default();
    for (path, (at, sample)) in &data.storage.df.rows {
        let Some(row) = sample else { continue };
        if !crate::parser_regex!(r"^.+_pool\d+-volume\d+$").is_match(&row.device)
            || !crate::parser_regex!(r"^/volume\d+$").is_match(path)
        {
            continue;
        }
        let mut row = row.clone();
        if let Some(usage) = &mut row.usage {
            usage.historical = true;
            usage.stamp = stamp(*at);
        }
        let group = groups.entry("历史存储空间".into()).or_default();
        super::add_space(
            group,
            path,
            super::space_name(path),
            "",
            String::new(),
            Some(row),
        );
    }
}

pub(crate) fn stamp(at: i128) -> String {
    ::time::OffsetDateTime::from_unix_timestamp_nanos(at)
        .ok()
        .and_then(|t| {
            t.to_offset(::time::macros::offset!(+8))
                .format(::time::macros::format_description!(
                    "[year]-[month]-[day] [hour]:[minute]"
                ))
                .ok()
        })
        .unwrap_or_default()
}

pub(super) fn restore_volumes(data: &Structured, pool: &Pool, group: &mut Group, snap: &Snapshot) {
    if pool.vg.is_empty() {
        return;
    }
    for space in &mut group.spaces {
        let Some(vol) = data
            .storage
            .database
            .volumes
            .iter()
            .find(|v| v.pool_id == pool.id && v.mount == space.mount)
        else {
            continue;
        };
        if vol.lv.is_empty()
            || snap.volume_paths.contains(&vol.mount)
            || snap.conflicts.contains(&vol.mount)
        {
            continue;
        }
        let Some((at, Some(row))) = data.storage.df.rows.get(&vol.mount) else {
            continue;
        };
        if *at >= pool.created_at.max(vol.created_at)
            && row.device == format!("{}-{}", pool.vg, vol.lv)
            && (space.fs.is_empty() || row.fs.is_empty() || space.fs.eq_ignore_ascii_case(&row.fs))
            && let Some(mut usage) = row.usage.clone()
        {
            usage.historical = true;
            usage.stamp = stamp(*at);
            space.usage = Some(usage);
        }
    }
}

// 只采集带时间上下文的连续表格，文件轮转和下一条带时间日志都终止本表。
#[derive(Default)]
pub(crate) struct Tables {
    context: i128,
    tree: String,
    md: String,
    raids: Vec<(i128, structured::Raid)>,
    caches: BTreeMap<String, (i128, Option<cache::Evidence>)>,
}
impl Tables {
    pub fn observe(&mut self, line: &str, at: i128) {
        if at > 0 {
            self.finish_file();
            self.context = at;
            return;
        }
        if self.context == 0 {
            return;
        }
        let row = line.trim_start();
        if row.starts_with("NAME") && row.contains("MAJ:MIN") && row.contains("TYPE") {
            self.finish_table();
            self.tree.push_str(line);
        } else if row.starts_with("md") && row.contains(": active ") {
            self.finish_table();
            self.md.push_str(row);
        } else if !self.md.is_empty() && line.starts_with(char::is_whitespace) && !row.is_empty() {
            self.md.push('\n');
            self.md.push_str(line);
        } else if !self.tree.is_empty() && (row.contains(':') || row.contains("/volume")) {
            self.tree.push('\n');
            self.tree.push_str(line);
        } else if !self.tree.is_empty() || !self.md.is_empty() {
            self.finish_table();
        }
    }
    fn finish_table(&mut self) {
        if !self.md.is_empty() {
            for raid in structured::parse_mdstat(&self.md) {
                self.raids.push((self.context, raid));
            }
            self.md.clear();
        }
        if !self.tree.is_empty() {
            let mut snap = Snapshot::default();
            snap.lsblk(&self.tree);
            for path in snap.mounts.keys().filter(|p| p.starts_with("/volume")) {
                let mut tree = snap.caches.remove(path);
                if snap.conflicts.contains(path) {
                    tree = None;
                }
                let entry = self.caches.entry(path.clone()).or_default();
                if self.context > entry.0 {
                    *entry = (self.context, tree);
                } else if self.context == entry.0 && entry.1 != tree {
                    entry.1 = None;
                }
            }
            self.tree.clear();
        }
    }
    pub fn finish_file(&mut self) {
        self.finish_table();
        self.context = 0;
    }
}

struct Array {
    at: i128,
    members: BTreeSet<String>,
    raid: structured::Raid,
}
#[derive(Default)]
pub(crate) struct Archive {
    arrays: Vec<Array>,
    pub(super) caches: BTreeMap<String, (i128, Option<cache::Evidence>)>,
    pub alerts: BTreeMap<String, Vec<Alert>>,
    pub pool_alerts: BTreeMap<String, Vec<Alert>>,
    pub latest_boot: i128,
}

pub(crate) struct Alert {
    pub finding: usize,
    pub count: usize,
    pub slot: String,
}

impl Archive {
    pub(in crate::rules::storage) fn collect(
        history: &mut History,
        db: &Database,
        moved: bool,
        cancel: &AtomicBool,
    ) -> Result<Self, String> {
        let tables = std::mem::take(&mut history.tables);
        let mut archive = Self {
            caches: tables.caches,
            latest_boot: history.boot(i128::MAX),
            ..Self::default()
        };
        for (at, raid) in tables.raids {
            crate::analyzer::check_cancel(cancel)?;
            if !raid.matches_members(raid.total.saturating_sub(raid.online)) {
                continue;
            }
            let members: BTreeSet<_> = raid
                .members
                .iter()
                .map(|(part, _, _)| history.identity(part, at).serial)
                .collect();
            if members.len() == raid.online && !members.contains("") && !members.contains("-") {
                archive.arrays.push(Array { at, members, raid });
            }
        }
        archive.arrays.sort_by_key(|a| std::cmp::Reverse(a.at));
        if history.recover || moved {
            archive.link_alerts(history, db, cancel)?;
        }
        Ok(archive)
    }

    fn link_alerts(
        &mut self,
        history: &History,
        db: &Database,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        // 设备名只在事件时刻解析。无法归到唯一 SN 的挂载/组装错误最多归到卷或池。
        #[derive(PartialEq, Eq, PartialOrd, Ord)]
        enum Owner {
            Disk(String, String),
            Pool(String),
        }
        let mut rows = BTreeMap::new();
        for (index, finding) in history.findings.iter().enumerate() {
            crate::analyzer::check_cancel(cancel)?;
            if finding.state || finding.at <= 0 {
                continue;
            }
            let line = &finding.evidence.line;
            let mut serials = BTreeSet::new();
            let mut slots = BTreeSet::new();
            for dev in devices(line) {
                let identity = history.identity(&dev, finding.at);
                let member = identity.member.as_deref().unwrap_or(&identity);
                if member.transport != "usb" && !matches!(member.serial.as_str(), "" | "-") {
                    serials.insert(member.serial.clone());
                    if !matches!(member.slot.as_str(), "" | "-") {
                        slots.insert(member.slot.clone());
                    }
                }
            }
            for sn in crate::parser_regex!(r"\bsn\[([^\]]+)\]").captures_iter(line) {
                serials.insert(sn[1].trim().to_owned());
            }
            let owner = if serials.len() == 1 {
                let serial = serials.pop_first().unwrap();
                if matches!(serial.as_str(), "" | "-")
                    || db
                        .disks
                        .iter()
                        .filter(|d| d.serial.trim() == serial)
                        .count()
                        > 1
                {
                    continue;
                }
                // 同一 SN 换槽前后的错误要分别保留，不能把旧槽的次数计入新槽。
                let slot = if slots.len() == 1 {
                    slots.pop_first().unwrap()
                } else {
                    String::new()
                };
                Owner::Disk(serial, slot)
            } else if serials.is_empty() {
                let mut pools = BTreeSet::new();
                for name in crate::parser_regex!(r"(?:^|[^a-zA-Z0-9])(pool\d+|/volume\d+)\b")
                    .captures_iter(line)
                {
                    for pool in &db.pools {
                        if finding.at < pool.created_at {
                            continue;
                        }
                        if pool.name == name[1]
                            || db.volumes.iter().any(|v| {
                                v.pool_id == pool.id
                                    && v.mount == name[1]
                                    && finding.at >= v.created_at
                            })
                        {
                            pools.insert(pool_name(&pool.name));
                        }
                    }
                }
                if pools.len() != 1 {
                    continue;
                }
                Owner::Pool(pools.pop_first().unwrap())
            } else {
                continue;
            };
            let key = (owner, &finding.title, crate::rules::grouping::problem(line));
            rows.entry(key).or_insert_with(Vec::new).push(index);
        }
        for ((owner, _, _), indices) in rows {
            // 只合并同一次启动、同一原因的记录。轮转或转录中的同一消息按单一来源最大次数计算。
            let latest = *indices
                .iter()
                .max_by_key(|&&i| history.findings[i].at)
                .unwrap();
            let boot = history.boot(history.findings[latest].at);
            let mut events = BTreeMap::new();
            for i in indices {
                let f = &history.findings[i];
                if history.boot(f.at) != boot {
                    continue;
                }
                let by_source = events
                    .entry((f.at, time::message(&f.evidence.line)))
                    .or_insert_with(BTreeMap::new);
                *by_source.entry(&f.evidence.file).or_insert(0usize) += 1;
            }
            let count = events
                .values()
                .filter_map(|sources| sources.values().max())
                .sum();
            let (targets, slot) = match owner {
                Owner::Disk(id, slot) => (self.alerts.entry(id).or_default(), slot),
                Owner::Pool(name) => (self.pool_alerts.entry(name).or_default(), String::new()),
            };
            targets.push(Alert {
                finding: latest,
                count,
                slot,
            });
        }
        for alerts in self
            .alerts
            .values_mut()
            .chain(self.pool_alerts.values_mut())
        {
            alerts.sort_by_key(|a| std::cmp::Reverse(history.findings[a.finding].at));
        }
        Ok(())
    }

    // md 编号会复用。先在该次启动内把每个分区映射到 SN，再核对同一个登记阵列。
    pub(super) fn restore_raid(&self, group: &mut Group, pool: &Pool, data: &Structured) {
        let db = &data.storage.database;
        if pool.ambiguous_members || pool.devices <= 0 || group.unseen.len() != pool.disk_ids.len()
        {
            return;
        }
        let mut matching = self.arrays.iter().filter(|a| {
            a.at >= pool.created_at
                && a.raid.total as i64 == pool.devices
                && a.raid.level.eq_ignore_ascii_case(&pool.level)
                && a.members.iter().all(|sn| {
                    group
                        .unseen
                        .iter()
                        .any(|&idx| db.disks[idx].serial.trim() == sn)
                })
        });
        let Some(last) = matching.next() else { return };
        if matching
            .take_while(|a| a.at == last.at)
            .any(|a| a.members != last.members || a.raid.name != last.raid.name)
        {
            return;
        }
        group.historical_raid = format!(
            "{} · 当时阵列成员 {}/{}",
            stamp(last.at),
            last.raid.online,
            last.raid.total
        );
        // 只有满员快照和明确更早的登记、检测记录同时成立，才把多余成员移入历史区。
        if last.raid.online != last.raid.total || group.unseen.len() <= last.raid.total {
            return;
        }
        let earlier = |idx: usize| {
            let disk = &db.disks[idx];
            let registered = record_time(&disk.last_registered);
            registered > 0
                && registered < last.at
                && data
                    .storage
                    .last_slots
                    .get(disk.serial.trim())
                    .is_none_or(|(at, _)| *at < last.at)
                && disk.records.iter().all(|r| {
                    let at = record_time(&r.created);
                    at > 0 && at < last.at
                })
        };
        group.unseen.retain(|&index| {
            if last.members.contains(db.disks[index].serial.trim()) || !earlier(index) {
                return true;
            }
            group.history.push(HistoricalDisk {
                index,
                replacement: None,
            });
            false
        });
        group.history.sort_by_key(|disk| {
            std::cmp::Reverse(record_time(&db.disks[disk.index].last_registered))
        });
        group.ambiguous = group.unseen.len() != last.raid.total;
    }
}
