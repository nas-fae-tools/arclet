//! 仅使用同一采集根的存储信息。日志中的 df 只作为有时间标识的快照，不能当作实时占用。
use super::{capture_root, parent_disk, topology::physical};
use crate::structured::{self, Logs, Structured, source_name_is};
use std::collections::{BTreeMap, BTreeSet};
mod cache;
mod recovery;
pub(crate) use cache::Binding;
pub(crate) use recovery::{Alert, Archive, Capture, Tables, stamp};

#[derive(Default)]
pub struct Group {
    pub title: String,
    pub level: String,
    pub size: String,
    pub system: bool,
    pub registered_pool: bool,
    pub device: String,
    pub life: Option<BTreeMap<&'static str, String>>,
    pub health: Vec<(String, String)>,
    pub spaces: Vec<Space>,
    pub cache_targets: Vec<Binding>,
    pub disks: Vec<(usize, usize)>, // 原快照索引、同类型盘位索引，分组排序不能改变历史定位链接。
    pub raids: Vec<usize>,
    // 指向 storage_db 的登记记录，不能混入当前磁盘索引及 SMART 告警计数。
    pub unseen: Vec<usize>,
    pub history: Vec<HistoricalDisk>,
    pub other_usage: Vec<usize>, // 当前已识别、用途与登记池不同的磁盘快照索引。
    pub suspected_missing: bool,
    pub ambiguous: bool,
    pub historical_raid: String,
    pub historical: bool,
}
impl Group {
    pub fn historical_members_only(&self) -> bool {
        self.disks.is_empty() && !self.unseen.is_empty() && self.raids.is_empty()
    }
}
pub struct HistoricalDisk {
    pub index: usize,
    pub replacement: Option<Replacement>,
}
pub struct Replacement {
    pub current: usize,
    pub created: String,
    pub confirmed: bool,
}
#[derive(Default)]
pub struct Space {
    pub cache: Option<Binding>,
    pub name: String,
    pub mount: String,
    pub fs: String,
    pub size: String,
    pub usage: Option<Usage>,
}
#[derive(Clone, PartialEq, Eq)]
pub struct Usage {
    pub used: String,
    pub available: String,
    pub percent: u32,
    pub stamp: String,
    pub historical: bool,
}

// 启动时的 df 可能只有系统分区。每个挂载点只保留最新一行及其上文时间，
// 同一时刻冲突则保留空值，避免回退到更早的设备或拼接不同表的列。
#[derive(Default)]
pub(crate) struct LogDf {
    context: i128,
    table_at: i128,
    at: i128,
    table: String,
    reading: bool,
    rows: BTreeMap<String, (i128, Option<Mount>)>,
}
impl LogDf {
    pub(super) fn observe(&mut self, line: &str, at: i128) {
        if at > 0 {
            self.context = at;
            self.reading = false;
        } else if line.starts_with("Filesystem") && line.contains("Use%") && line.contains("Avail")
        {
            self.finish_table();
            self.table_at = self.context;
            self.at = self.at.max(self.context);
            self.reading = self.context > 0;
        } else if self.reading && !line.contains('%') && !line.starts_with("/dev/") {
            self.reading = false;
        }
        if self.reading
            && (line.starts_with("Filesystem")
                || line.starts_with("/dev/")
                || line.starts_with(' '))
        {
            self.table.push_str(line);
            self.table.push('\n');
        }
    }
    fn finish_table(&mut self) {
        if self.table.is_empty() {
            return;
        }
        let mut rows = BTreeMap::new();
        let mut conflicts = BTreeSet::new();
        read_df(&self.table, &mut rows, &mut conflicts);
        self.table.clear();
        for (path, row) in rows {
            let value = (!conflicts.contains(&path)).then_some(row);
            let (at, previous) = self.rows.entry(path).or_default();
            if self.table_at > *at {
                *at = self.table_at;
                *previous = value;
            } else if self.table_at == *at && *previous != value {
                *previous = None;
            }
        }
    }
    pub(super) fn finish_file(&mut self) {
        self.finish_table();
        self.context = 0;
        self.reading = false;
    }
}
#[derive(Clone, Default, PartialEq, Eq)]
struct Mount {
    device: String,
    fs: String,
    size: String,
    usage: Option<Usage>,
}

pub(crate) fn bytes(size: i64) -> String {
    if size <= 0 {
        return String::new();
    }
    let mut n = size as f64;
    for unit in ["B", "KB", "MB", "GB", "TB", "PB"] {
        if n < 1024.0 || unit == "PB" {
            return format!(
                "{} {unit}",
                format!("{n:.2}")
                    .trim_end_matches('0')
                    .trim_end_matches('.')
            );
        }
        n /= 1024.0;
    }
    unreachable!()
}
fn amount(raw: &str, unit: i64) -> Option<String> {
    if let Ok(n) = raw.parse::<i64>() {
        return match n {
            0 => Some("0 B".into()),
            1.. => Some(bytes(n.checked_mul(unit)?)),
            _ => None,
        };
    }
    let m = crate::parser_regex!(r"(?i)^(\d+(?:\.\d+)?)([KMGTPE])(?:i?B)?$").captures(raw)?;
    Some(format!("{} {}B", &m[1], m[2].to_ascii_uppercase()))
}

// df -h/-hT 以及以块为单位的 df。保留 df 给出的可用量及百分比，文件系统可能有保留空间。
fn read_df(text: &str, mounts: &mut BTreeMap<String, Mount>, conflicts: &mut BTreeSet<String>) {
    let mut unit = 1024;
    let mut wrapped = "";
    for line in text.lines() {
        let mut fields: Vec<_> = line.split_whitespace().collect();
        if line.starts_with("Filesystem") {
            unit = if line.contains("1B-blocks") {
                1
            } else if line.contains("512-blocks") {
                512
            } else {
                1024
            };
            continue;
        }
        if fields.len() == 1 && fields[0].starts_with("/dev/") {
            wrapped = fields[0];
            continue;
        }
        if !wrapped.is_empty() && !line.starts_with("/dev/") {
            fields.insert(0, wrapped);
        }
        wrapped = "";
        let [dev, rest @ .., total, used, avail, pct, path] = fields.as_slice() else {
            continue;
        };
        if !dev.starts_with("/dev/") || !path.starts_with('/') || rest.len() > 1 {
            continue;
        }
        let (Some(size), Some(used), Some(available), Some(percent)) = (
            amount(total, unit),
            amount(used, unit),
            amount(avail, unit),
            pct.strip_suffix('%').and_then(|s| s.parse().ok()),
        ) else {
            continue;
        };
        let row = Mount {
            device: dev
                .trim_start_matches("/dev/")
                .trim_start_matches("mapper/")
                .into(),
            fs: rest.first().copied().unwrap_or_default().into(),
            size,
            usage: Some(Usage {
                used,
                available,
                percent,
                stamp: String::new(),
                historical: false,
            }),
        };
        if let Some(old) = mounts.get(*path)
            && (old.device != row.device || old.usage.is_some() && old != &row)
        {
            conflicts.insert((*path).into());
        } else {
            mounts.insert((*path).into(), row);
        }
    }
}
fn system_mount(path: &str) -> bool {
    matches!(
        path,
        "/" | "/rootfs" | "/overlay" | "/ugreen" | "/boot" | "/mnt/factory" | "/data"
    )
}
#[derive(Default)]
struct Snapshot {
    volume_paths: BTreeSet<String>,
    physical_disks: BTreeSet<String>,
    unrecognized_disk: bool,
    caches: BTreeMap<String, cache::Evidence>,
    sizes: BTreeMap<String, String>,
    mounts: BTreeMap<String, Mount>,
    conflicts: BTreeSet<String>,
    mmc: BTreeMap<&'static str, String>,
}
impl Snapshot {
    fn lsblk(&mut self, text: &str) {
        let mut last: Option<(String, String)> = None;
        let mut branch = cache::Branch::default();
        for line in text.lines() {
            // lsblk 的树形前缀也可能含空格和多条竖线，先整体去掉再拆分字段。
            let row =
                line.trim_start_matches(|ch: char| ch.is_whitespace() || "│├└─|+-".contains(ch));
            let fields: Vec<_> = row.split_whitespace().collect();
            // 同一逻辑卷的多个挂载点各占一行，/home 等中间行也属于上一设备。
            if let [path] = fields.as_slice()
                && path.starts_with('/')
            {
                if path.starts_with("/volume")
                    && let Some((device, size)) = &last
                {
                    self.mount(path, device, size);
                    branch.record(path, &mut self.caches);
                }
                continue;
            }
            last = None;
            let [name, _, _, size, _, kind, rest @ ..] = fields.as_slice() else {
                continue;
            };
            let Some(token) = crate::parser_regex!(r"([a-zA-Z0-9_.-]+)$").find(name) else {
                continue;
            };
            let name = token.as_str().trim_start_matches('-');
            let depth = line[..line.len() - row.len() + token.start()]
                .chars()
                .count();
            branch.push(depth, name, kind);
            if *kind == "disk" && physical(name) {
                self.physical_disks.insert(name.into());
            } else if *kind == "disk" && !name.starts_with("bcache") && !name.starts_with("zram") {
                self.unrecognized_disk = true;
            }
            let Some(size) = amount(size, 1) else {
                continue;
            };
            if *kind == "disk" && physical(name) {
                self.sizes.insert(name.into(), size.clone());
            }
            if !matches!(
                *kind,
                "disk"
                    | "part"
                    | "lvm"
                    | "crypt"
                    | "dm"
                    | "bcache"
                    | "dmcache"
                    | "lvmcache"
                    | "cache"
            ) {
                continue;
            }
            for path in rest.iter().filter(|s| s.starts_with('/')) {
                self.mount(path, name, &size);
                branch.record(path, &mut self.caches);
            }
            last = Some((name.to_string(), size));
        }
    }
    fn mount(&mut self, path: &str, device: &str, size: &str) {
        if let Some(old) = self.mounts.get(path)
            && old.device != device
        {
            self.conflicts.insert(path.into());
        }
        self.mounts.insert(
            path.into(),
            Mount {
                device: device.into(),
                size: size.into(),
                ..Default::default()
            },
        );
    }
    fn mmc(&mut self, text: &str) {
        for line in text.lines() {
            let fields = crate::parser_regex!(
                r"(?i)(?:DEVICE_LIFE_TIME_EST_TYP_([AB])|PRE_EOL_INFO)\]?\s*[:=]\s*(0x[0-9a-f]{1,2})\b"
            );
            let Some(m) = fields.captures(line) else {
                continue;
            };
            let name = match m.get(1).map(|kind| kind.as_str()) {
                Some("A" | "a") => super::system::LABELS[0],
                Some(_) => super::system::LABELS[1],
                None => super::system::LABELS[2],
            };
            let value = m[2].to_string();
            self.mmc
                .entry(name)
                .and_modify(|old| {
                    if !old.eq_ignore_ascii_case(&value) {
                        *old = "记录不一致".into();
                    }
                })
                .or_insert(value);
        }
    }
}
fn snapshot(logs: &Logs<'_>, data: &Structured) -> Result<Snapshot, String> {
    let mut result = Snapshot::default();
    if !data.storage.notice.is_empty() {
        return Ok(result);
    }
    let root = logs
        .primary_paths()
        .find_map(|p| super::root_for(p, logs.root));
    let mut paths = Vec::new();
    let mut selected = root.clone();
    for path in logs.primary_paths() {
        if ![
            "df.log",
            "lsblk.log",
            "mmc.log",
            "emmc.log",
            "ext_csd.log",
            "mmc_extcsd.log",
        ]
        .iter()
        .any(|n| source_name_is(path, n))
        {
            continue;
        }
        let parent = path.parent().and_then(|p| capture_root(p, logs.root));
        if selected.is_some() && selected != parent {
            if root.is_none() {
                return Ok(result);
            }
            continue;
        }
        selected = parent;
        paths.push(path);
    }
    for path in &paths {
        if source_name_is(path, "lsblk.log")
            && let Some((_, text)) = data
                .blocks
                .iter()
                .find(|(name, _)| name == &logs.evidence_path(path))
        {
            result.lsblk(text);
        }
    }
    let mut standalone_df = false;
    for path in paths {
        if source_name_is(path, "df.log") {
            standalone_df = true;
            read_df(&logs.text(path)?, &mut result.mounts, &mut result.conflicts);
        } else if !source_name_is(path, "lsblk.log") {
            result.mmc(&logs.text(path)?);
        }
    }
    result.volume_paths = result
        .mounts
        .keys()
        .chain(&result.conflicts)
        .filter(|path| path.starts_with("/volume"))
        .cloned()
        .collect();
    result
        .mounts
        .retain(|path, _| !result.conflicts.contains(path));
    let df = &data.storage.df;
    if !standalone_df {
        for (path, current) in &mut result.mounts {
            let Some((at, Some(row))) = df.rows.get(path) else {
                continue;
            };
            // 同名池重建后挂载点与设备名也可能复用，不能把旧日志的用量当作本次快照。
            let db = &data.storage.database;
            if db.volumes.iter().filter(|v| v.mount == *path).any(|vol| {
                *at < vol.created_at
                    || db
                        .pools
                        .iter()
                        .any(|pool| pool.id == vol.pool_id && *at < pool.created_at)
            }) {
                continue;
            }
            // 仅具备卷组标识的数据卷可回看旧表。系统分区会轮换，短设备名可能复用。
            let historical = *at < df.at;
            if current.device != row.device
                || historical
                    && !(crate::parser_regex!(r"^/volume\d+$").is_match(path)
                        && current.device.contains("_pool"))
            {
                continue;
            }
            // 历史 df 的总量经过取整，不能覆盖本次采集的卷容量和文件系统。
            if !historical {
                current.size.clone_from(&row.size);
                current.fs.clone_from(&row.fs);
            }
            current.usage.clone_from(&row.usage);
            if let Some(usage) = &mut current.usage {
                usage.historical = historical;
                usage.stamp = recovery::stamp(*at);
            }
        }
    }
    Ok(result)
}

fn pool_name(name: &str) -> String {
    if let Some(m) = crate::parser_regex!(r"(?i)^pool(\d+)$").captures(name) {
        format!("存储池{}", &m[1])
    } else {
        name.into()
    }
}
fn space_name(name: &str) -> String {
    if let Some(m) = crate::parser_regex!(r"(?i)^/?volume(\d+)$").captures(name) {
        format!("存储空间{}", &m[1])
    } else {
        name.into()
    }
}
pub(crate) const UNKNOWN: &str = "归属待确认";
pub(crate) const PAST_DISKS: &str = "历史硬盘记录";
fn add_space(
    group: &mut Group,
    mount: &str,
    name: String,
    fs: &str,
    capacity: String,
    row: Option<Mount>,
) {
    let row = row.unwrap_or_default();
    group.spaces.push(Space {
        cache: None,
        name,
        mount: mount.into(),
        fs: if row.fs.is_empty() { fs.into() } else { row.fs },
        size: if row.size.is_empty()
            || (!capacity.is_empty() && row.usage.as_ref().is_some_and(|u| u.historical))
        {
            capacity
        } else {
            row.size
        },
        usage: row.usage,
    });
}
pub(crate) fn member_name(disk: &structured::Disk) -> String {
    let info = &disk.info;
    let dev = parent_disk(&info.dev_name);
    if physical(&dev) {
        dev
    } else {
        parent_disk(&info.name)
    }
}
fn disk_pool(data: &Structured, disk: &structured::Disk) -> String {
    let db = &data.storage.database;
    let usage = structured::disk_usage(&disk.info.used_for);
    if usage.starts_with("SSD缓存") || usage.starts_with("外部存储") || usage == "未使用" {
        return usage;
    }
    let mut candidates = BTreeSet::new();
    if usage.starts_with("存储池") {
        candidates.insert(usage);
    }
    let serial = disk.info.serial.trim();
    if !matches!(serial, "" | "-") {
        for record in db.disks.iter().filter(|r| r.serial.trim() == serial) {
            for cache in &db.caches {
                if cache.array.disk_ids.contains(&record.id)
                    && let Some(title) = cache::name(cache)
                {
                    candidates.insert(title);
                }
            }
            for pool in db.pools.iter().filter(|p| p.disk_ids.contains(&record.id)) {
                candidates.insert(pool_name(&pool.name));
            }
        }
    }
    if candidates.len() == 1 {
        candidates.pop_first().unwrap()
    } else {
        UNKNOWN.into()
    }
}

// 只有在线成员逐一吻合时才解释登记差集。阵列满员时额外登记属于历史记录，
// 降级时差集必须恰好等于缺口数。阵列逻辑编号不能作为物理盘位。
fn registered_members(data: &Structured, group: &mut Group, pool: &super::database::Pool) {
    let db = &data.storage.database;
    let mut registered = BTreeSet::new();
    let mut unique = true;
    for id in &pool.disk_ids {
        let Ok(index) = db.disks.binary_search_by_key(id, |d| d.id) else {
            continue;
        };
        let sn = db.disks[index].serial.trim();
        if matches!(sn, "" | "-") || !registered.insert(sn) {
            continue;
        }
        let mut matches = data
            .disks
            .iter()
            .enumerate()
            .filter(|(_, d)| d.info.serial.trim() == sn);
        match (matches.next(), matches.next()) {
            (None, _) => group.unseen.push(index),
            (Some((idx, _)), None) => {
                if !group.disks.iter().any(|(n, _)| *n == idx) {
                    group.other_usage.push(idx);
                }
            }
            _ => unique = false,
        }
        if db
            .pools
            .iter()
            .chain(db.caches.iter().map(|cache| &cache.array))
            .any(|other| !std::ptr::eq(other, pool) && other.disk_ids.contains(id))
            || db
                .disks
                .iter()
                .any(|other| other.id != *id && other.serial.trim() == sn)
        {
            unique = false;
        }
    }
    group.ambiguous = pool.ambiguous_members
        || registered.len() != pool.disk_ids.len()
        || (pool.devices > 0 && registered.len() as i64 != pool.devices)
        || !unique
        || !group.other_usage.is_empty();
    if group.historical_members_only() && unique && group.other_usage.is_empty() {
        data.storage.archive.restore_raid(group, pool, data);
    }
    let [index] = group.raids.as_slice() else {
        return;
    };
    let raid = &data.raids[*index];
    let full = raid.online == raid.total;
    let missing = if full { 0 } else { group.unseen.len() };
    if group.unseen.is_empty()
        || data.skipped_disks
        || pool.ambiguous_members
        || !unique
        || !group.other_usage.is_empty()
        || !raid.matches_members(missing)
        || group.disks.len() != raid.online
        || !pool.level.eq_ignore_ascii_case(&raid.level)
        || pool.devices != raid.total as i64
        || pool.disk_ids.len() != registered.len()
        || registered.len() != raid.online + group.unseen.len()
    {
        return;
    }
    let mut active = BTreeSet::new();
    for (part, _, _) in &raid.members {
        let parent = parent_disk(part);
        let Some((idx, _)) = group
            .disks
            .iter()
            .find(|(idx, _)| member_name(&data.disks[*idx]) == parent)
        else {
            return;
        };
        let sn = data.disks[*idx].info.serial.trim();
        if !registered.contains(sn) || !active.insert(sn) {
            return;
        }
    }
    if !full {
        group.suspected_missing = true;
        return;
    }
    group.history = historical_disks(data, group);
    group.unseen.clear();
}

fn historical_disks(data: &Structured, group: &Group) -> Vec<HistoricalDisk> {
    let db = &data.storage.database;
    let slots = &data.storage.last_slots;
    let mut old: Vec<_> = group
        .unseen
        .iter()
        .map(|&index| {
            (
                structured::time_key(&db.disks[index].last_registered),
                index,
            )
        })
        .collect();
    old.sort_by_key(|&(at, _)| std::cmp::Reverse(at));
    let current: Vec<_> = group
        .disks
        .iter()
        .filter_map(|&(idx, _)| {
            let sn = data.disks[idx].info.serial.trim();
            let disk = db.disks.iter().find(|d| d.serial.trim() == sn)?;
            Some((idx, disk, structured::time_key(&disk.created)))
        })
        .collect();

    // 登记时间只用于寻找一天内先后出现、双向唯一的候选。最后登记不是拔盘时间，
    // 有更晚的旧盘检测记录时不能据此推断换盘，也不能用今天的盘位倒填旧盘。
    let nearby = |last: i128, first: i128| {
        last > 0 && first > last && first - last <= time::Duration::DAY.whole_nanoseconds()
    };
    let replacement = |last, index: usize| {
        let disk = &db.disks[index];
        let mut candidates = current.iter().filter(|(_, _, first)| nearby(last, *first));
        let &(idx, new, first) = candidates.next()?;
        if candidates.next().is_some()
            || old
                .iter()
                .any(|&(at, other)| other != index && nearby(at, first))
            || disk
                .records
                .iter()
                .any(|r| structured::time_key(&r.created) >= first)
        {
            return None;
        }
        let old_slot = slots.get(disk.serial.trim());
        let new_slot = slots.get(new.serial.trim());
        let current_slot = data.disks[idx].info.slot.trim();
        if old_slot.is_some_and(|(at, _)| *at >= first) {
            return None;
        }
        let confirmed = match (old_slot, new_slot) {
            (Some((before, from)), Some((after, to))) => {
                if from != to || *after < first || !to.eq_ignore_ascii_case(current_slot) {
                    return None;
                }
                nearby(*before, first) && *after - first <= time::Duration::DAY.whole_nanoseconds()
            }
            _ => false,
        };
        Some(Replacement {
            current: idx,
            created: new.created.clone(),
            confirmed,
        })
    };
    old.iter()
        .map(|&(last, index)| HistoricalDisk {
            index,
            replacement: replacement(last, index),
        })
        .collect()
}

pub(crate) fn collect(logs: &Logs<'_>, data: &Structured) -> Result<(Vec<Group>, Capture), String> {
    let db = &data.storage.database;
    let mut snap = snapshot(logs, data)?;
    let mut groups = BTreeMap::<String, Group>::new();
    let mut device_groups = BTreeMap::<String, String>::new();
    // UGOS 的根分区会轮换，按实际挂载设备定位，不能固定为 mmcblk0 或第一块 NVMe。
    let systems: BTreeSet<_> = snap
        .mounts
        .iter()
        .filter(|(path, _)| matches!(path.as_str(), "/" | "/rootfs" | "/overlay" | "/ugreen"))
        .map(|(_, row)| parent_disk(&row.device))
        .filter(|name| physical(name))
        .collect();
    for dev in &systems {
        let name = format!("系统盘 /dev/{dev}");
        let group = groups.entry(name.clone()).or_default();
        group.system = true;
        group.device = dev.clone();
        group.size = snap.sizes.get(dev).cloned().unwrap_or_default();
        group.level = if dev.starts_with("mmcblk") {
            "eMMC"
        } else if dev.starts_with("nvme") {
            "NVMe"
        } else {
            "系统磁盘"
        }
        .into();
        // 寿命采样没有块设备名，设备清单或挂载关系显示多块 eMMC 时不能猜测归属。
        if dev.starts_with("mmcblk")
            && !snap
                .sizes
                .keys()
                .chain(&systems)
                .any(|n| n.starts_with("mmcblk") && n != dev)
        {
            let mut codes = snap.mmc.clone();
            if let Some(sample) = data.storage.system.samples.values().next_back() {
                for (&label, raw) in &sample.codes {
                    codes.entry(label).or_insert_with(|| raw.clone());
                }
            }
            group.life = Some(codes);
        }
        device_groups.insert(dev.clone(), name);
    }
    let mut volume_mounts = BTreeSet::new();
    for vol in &db.volumes {
        if !volume_mounts.insert(&vol.mount) {
            snap.mounts.remove(&vol.mount);
            snap.caches.remove(&vol.mount);
            snap.conflicts.insert(vol.mount.clone());
        }
    }
    for pool in &db.pools {
        crate::analyzer::check_cancel(logs.cancel)?;
        let group = groups.entry(pool_name(&pool.name)).or_default();
        group.registered_pool = true;
        group.level = match pool.level.to_ascii_lowercase().as_str() {
            "basic" => "Basic".into(),
            "raid1" if pool.devices == 1 => "Basic（单盘）".into(),
            _ => pool.level.to_ascii_uppercase(),
        };
        group.size = bytes(pool.size);
        for vol in db.volumes.iter().filter(|v| v.pool_id == pool.id) {
            if snap
                .caches
                .get(&vol.mount)
                .is_some_and(|tree| !tree.matches(&pool.vg, &vol.lv))
            {
                snap.caches.remove(&vol.mount);
            }
            // 挂载点相同但 VG/LV 有冲突时，不拿另一卷的用量填充数据库记录。
            let row = snap.mounts.remove(&vol.mount).filter(|m| {
                if systems.contains(&parent_disk(&m.device)) {
                    return false;
                }
                if !m.device.contains("_pool") {
                    return true;
                }
                if pool.vg.is_empty() {
                    return m.device.ends_with(&format!("_{}-{}", pool.name, vol.lv));
                }
                m.device == format!("{}-{}", pool.vg, vol.lv)
            });
            add_space(
                group,
                &vol.mount,
                space_name(&vol.name),
                &vol.fs,
                bytes(vol.size),
                row,
            );
        }
    }
    let mut indices = [0, 0];
    for (idx, disk) in data.disks.iter().enumerate() {
        crate::analyzer::check_cancel(logs.cancel)?;
        let dev = member_name(disk);
        let name = if systems.contains(&dev) {
            device_groups[&dev].clone()
        } else {
            disk_pool(data, disk)
        };
        let group = groups.entry(name.clone()).or_default();
        if group.system && group.size.is_empty() && disk.info.size > 0 {
            group.size = disk.size.clone();
        }
        if group.system {
            if disk.nvme {
                if let Some(wear) = disk.smart.first().filter(|v| v.text != "-") {
                    group.health.push(("已用寿命".into(), wear.text.clone()));
                }
                group.health.push((
                    "介质错误".into(),
                    disk.media_errors.map_or("未采集".into(), |n| n.to_string()),
                ));
                if disk.smart.first().is_none_or(|v| v.text == "-") {
                    group.health.push(("已用寿命".into(), "未采集".into()));
                }
            } else if let Some(value) = &disk.wear {
                group.health.push(("SMART".into(), value.clone()));
            }
        }
        let index = &mut indices[usize::from(disk.nvme)];
        group.disks.push((idx, *index));
        *index += 1;
        if !dev.is_empty() {
            device_groups
                .entry(dev)
                .and_modify(|old| {
                    if old != &name {
                        *old = UNKNOWN.into()
                    }
                })
                .or_insert(name);
        }
    }
    snap.caches
        .retain(|mount, _| !snap.conflicts.contains(mount));
    for (path, row) in std::mem::take(&mut snap.mounts) {
        let dev = parent_disk(&row.device);
        let name = if systems.contains(&dev) && system_mount(&path) {
            device_groups[&dev].clone()
        } else if let Some(group) = device_groups
            .get(&dev)
            .filter(|n| n.starts_with("外部存储"))
        {
            group.clone()
        } else if crate::parser_regex!(r"^/volume\d+$").is_match(&path) {
            crate::parser_regex!(r"_(pool\d+)-")
                .captures(&row.device)
                .map(|m| pool_name(&m[1]))
                .or_else(|| snap.caches.get(&path)?.pool())
                .unwrap_or_else(|| UNKNOWN.into())
        } else {
            continue;
        };
        let label = if systems.contains(&dev) || name.starts_with("外部存储") {
            format!("/dev/{}", row.device)
        } else {
            space_name(&path)
        };
        add_space(
            groups.entry(name).or_default(),
            &path,
            label,
            "",
            String::new(),
            Some(row),
        );
    }
    for (index, raid) in data.raids.iter().enumerate() {
        let names: BTreeSet<_> = raid
            .members
            .iter()
            .map(|(part, _, _)| {
                device_groups
                    .get(&parent_disk(part))
                    .map_or(UNKNOWN, String::as_str)
            })
            .collect();
        let key = if names.len() == 1 && data.storage.notice.is_empty() {
            *names.first().unwrap()
        } else {
            UNKNOWN
        };
        groups.entry(key.into()).or_default().raids.push(index);
    }
    for pool in &db.pools {
        crate::analyzer::check_cancel(logs.cancel)?;
        let title = pool_name(&pool.name);
        if !pool.disk_ids.is_empty()
            && db
                .pools
                .iter()
                .filter(|p| pool_name(&p.name) == title)
                .count()
                == 1
            && let Some(group) = groups.get_mut(&title)
        {
            registered_members(data, group, pool);
            if group.historical_members_only() {
                recovery::restore_volumes(data, pool, group, &snap);
            }
        }
    }
    cache::attach(data, &mut groups, &snap, &device_groups);
    let capture = recovery::classify(data, &snap, &groups, &device_groups);
    if capture != Capture::Current && db.pools.is_empty() && db.caches.is_empty() {
        recovery::without_pools(data, &mut groups);
    }
    let mut result: Vec<_> = groups
        .into_iter()
        .map(|(title, mut group)| {
            // 成员盘可能只有历史记录，但本次仍有卷挂载或缓存设备链。此时只置灰历史表。
            group.historical = !group.system
                && group.disks.is_empty()
                && group.raids.is_empty()
                && group.other_usage.is_empty()
                && (capture != Capture::Current || !group.unseen.is_empty())
                && !group
                    .spaces
                    .iter()
                    .any(|s| snap.volume_paths.contains(&s.mount))
                && !group.cache_targets.iter().any(|link| link.observed);
            group.title = title;
            group
        })
        .collect();
    result.sort_by_key(|g| {
        let rank = if g.system {
            6
        } else if g.title.starts_with("SSD缓存") {
            2
        } else if g.title == "未使用" {
            3
        } else if g.title.starts_with("外部存储") {
            4
        } else if g.title == UNKNOWN || g.title == PAST_DISKS {
            5
        } else {
            1
        };
        let number = g
            .title
            .trim_start_matches(|c: char| !c.is_ascii_digit())
            .parse::<u32>()
            .unwrap_or_default();
        (rank, number)
    });
    Ok((result, capture))
}
