//! 仅使用同一采集根的存储信息。日志中的 df 只作为有时间标识的快照，不能当作实时占用。
use super::{capture_root, parent_disk, topology::physical};
use crate::structured::{self, Logs, Structured, source_name_is};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Group {
    pub title: String,
    pub level: String,
    pub size: String,
    pub system: bool,
    pub device: String,
    pub life: Option<BTreeMap<&'static str, String>>,
    pub health: Vec<(String, String)>,
    pub spaces: Vec<Space>,
    pub disks: Vec<(usize, usize)>, // 原快照索引、同类型盘位索引，分组排序不能改变历史定位链接。
    pub raids: Vec<usize>,
    // 指向 storage_db 的登记记录，不能混入当前磁盘索引及 SMART 告警计数。
    pub unseen: Vec<usize>,
    pub other_usage: Vec<usize>, // 当前已识别、用途与登记池不同的磁盘快照索引。
    pub suspected_missing: bool,
}
#[derive(Default)]
pub struct Space {
    pub name: String,
    pub mount: String,
    pub fs: String,
    pub size: String,
    pub usage: Option<Usage>,
}
#[derive(PartialEq, Eq)]
pub struct Usage {
    pub used: String,
    pub available: String,
    pub percent: u32,
    pub stamp: String,
}

// 部分固件把 df -lh 嵌在内核日志中，表格本身没有时间戳。复用历史扫描，按最近的
// 上文时间选择整张表，避免从不同时间的记录拼出一张不存在的磁盘快照。
#[derive(Default)]
pub(crate) struct LogDf {
    context: i128,
    stamp: String,
    at: i128,
    table: String,
    reading: bool,
}
impl LogDf {
    pub(super) fn observe(&mut self, line: &str, at: i128) {
        if at > 0 {
            self.context = at;
            self.reading = false;
        } else if line.starts_with("Filesystem") && line.contains("Use%") && line.contains("Avail")
        {
            self.reading = self.context > 0 && self.context >= self.at;
            if self.reading {
                self.at = self.context;
                self.table.clear();
                self.stamp = time::OffsetDateTime::from_unix_timestamp_nanos(self.at)
                    .ok()
                    .and_then(|t| {
                        t.to_offset(time::macros::offset!(+8))
                            .format(time::macros::format_description!(
                                "[year]-[month]-[day] [hour]:[minute]"
                            ))
                            .ok()
                    })
                    .unwrap_or_default();
            }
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
    pub(super) fn keep_latest(&mut self, other: Self) {
        if other.at > self.at && other.table.contains("/dev/") {
            *self = other;
        }
    }
}
#[derive(Default, PartialEq, Eq)]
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
    sizes: BTreeMap<String, String>,
    mounts: BTreeMap<String, Mount>,
    conflicts: BTreeSet<String>,
    mmc: BTreeMap<&'static str, String>,
}
impl Snapshot {
    fn lsblk(&mut self, text: &str) {
        let mut last: Option<(String, String)> = None;
        for line in text.lines() {
            let fields: Vec<_> = line.split_whitespace().collect();
            if let [path] = fields.as_slice()
                && path.starts_with("/volume")
            {
                if let Some((device, size)) = &last {
                    self.mount(path, device, size);
                }
                continue;
            }
            last = None;
            let [name, _, _, size, _, kind, rest @ ..] = fields.as_slice() else {
                continue;
            };
            let Some(name) = crate::parser_regex!(r"([a-zA-Z0-9_.-]+)$")
                .find(name)
                .map(|m| m.as_str().trim_start_matches('-'))
            else {
                continue;
            };
            let Some(size) = amount(size, 1) else {
                continue;
            };
            if *kind == "disk" && physical(name) {
                self.sizes.insert(name.into(), size.clone());
            }
            if !matches!(*kind, "disk" | "part" | "lvm" | "crypt") {
                continue;
            }
            if let Some(path) = rest.first()
                && path.starts_with('/')
            {
                self.mount(path, name, &size);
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
    result
        .mounts
        .retain(|path, _| !result.conflicts.contains(path));
    let df = &data.storage.df;
    if !standalone_df && !df.table.is_empty() {
        let mut rows = BTreeMap::new();
        read_df(&df.table, &mut rows, &mut result.conflicts);
        for (path, mut row) in rows {
            // 设备名可能随重启变化。当前挂载和设备都能对上才采用日志用量。
            if let Some(current) = result.mounts.get_mut(&path)
                && current.device == row.device
                && current.usage.is_none()
                && !result.conflicts.contains(&path)
                && let Some(usage) = &mut row.usage
            {
                usage.stamp = df.stamp.clone();
                *current = row;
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
        name,
        mount: mount.into(),
        fs: if row.fs.is_empty() { fs.into() } else { row.fs },
        size: if row.size.is_empty() {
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

// 登记成员与当前阵列做双向核对。旧盘、替换盘、热备盘和采集缺项都可能造成差集，
// 只有在线成员逐一吻合、登记差集与缺口数相等时，才能确定缺失集合。逻辑缺口不对应物理盘位。
fn registered_members(data: &Structured, group: &mut Group, pool: &super::database::Pool) {
    let db = &data.storage.database;
    let mut registered = BTreeSet::new();
    let mut unique = !data.skipped_disks;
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
            .any(|other| other.id != pool.id && other.disk_ids.contains(id))
            || db
                .disks
                .iter()
                .any(|other| other.id != *id && other.serial.trim() == sn)
        {
            unique = false;
        }
    }
    let [index] = group.raids.as_slice() else {
        return;
    };
    let raid = &data.raids[*index];
    if !unique
        || !raid.matches_gaps(group.unseen.len())
        || group.disks.len() != raid.online
        || !pool.level.eq_ignore_ascii_case(&raid.level)
        || pool.devices != raid.total as i64
        || pool.disk_ids.len() != raid.total
        || registered.len() != raid.total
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
    group.suspected_missing = true;
}

pub(crate) fn collect(logs: &Logs<'_>, data: &Structured) -> Result<Vec<Group>, String> {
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
        }
    }
    for pool in &db.pools {
        crate::analyzer::check_cancel(logs.cancel)?;
        let group = groups.entry(pool_name(&pool.name)).or_default();
        group.level = match pool.level.to_ascii_lowercase().as_str() {
            "basic" => "Basic".into(),
            "raid1" if pool.devices == 1 => "Basic（单盘）".into(),
            _ => pool.level.to_ascii_uppercase(),
        };
        group.size = bytes(pool.size);
        for vol in db.volumes.iter().filter(|v| v.pool_id == pool.id) {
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
    for cache in &db.caches {
        if let Some(n) = cache.name.strip_prefix("cachePool")
            && let Some(group) = groups.get_mut(&format!("SSD缓存{n}"))
            && let Some(pool) = db.pools.iter().find(|p| p.id == cache.pool_id)
        {
            let mode = match cache.mode.as_str() {
                "writethrough" => "直写",
                "writeback" => "回写",
                other => other,
            };
            group.level = format!("{} · {mode}", pool_name(&pool.name));
        }
    }
    for (path, row) in snap.mounts {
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
                .map_or_else(|| UNKNOWN.into(), |m| pool_name(&m[1]))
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
        }
    }
    let mut result: Vec<_> = groups
        .into_iter()
        .map(|(title, mut group)| {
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
        } else if g.title == UNKNOWN {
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
    Ok(result)
}
