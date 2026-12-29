//! 磁盘历史身份规则。采集快照只提供候选，不倒填历史盘位/SN；生命周期按已观察证据划分。
use super::{
    database::Database,
    time::Times,
    topology::{self, Topology, Tree},
    usb::Usb,
};
use crate::{
    analyzer,
    structured::{Disk, Logs},
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::PathBuf,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Identity {
    pub block: String,
    pub slot: String,
    pub serial: String,
    pub pci: String,
    pub transport: String,
    pub epoch: i128,
    pub pools: Vec<String>,
    pub usb_label: String,
    pub backend: String,
    pub member: Option<Box<Identity>>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Candidate {
    pub block: String,
    pub slot: String,
    pub serial: String,
    pub model: String,
    pub source: String,
    pub pools: Vec<String>,
}
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Event<T> {
    pub at: i128,
    pub value: T,
}
#[derive(Clone, PartialEq, Eq)]
struct Slot {
    slot: String,
    serial: String,
}
pub(crate) type SlotMap = BTreeMap<String, (i128, String)>;
#[derive(Default)]
pub(in crate::rules) struct History {
    pub(super) system: super::system::System,
    pub(super) ups: super::ups::Ups,
    pub(super) df: super::layout::LogDf,
    pub(super) tables: super::layout::Tables,
    pub(super) recover: bool,
    pub findings: Vec<super::findings::Finding>,
    boots: Vec<i128>,
    hosts: BTreeMap<u64, Vec<Event<String>>>,
    bindings: BTreeMap<u64, Vec<Event<String>>>,
    ata: BTreeMap<u64, Vec<Event<u64>>>,
    lives: BTreeMap<String, Vec<Event<u64>>>,
    slots: BTreeMap<String, Vec<Event<Slot>>>,
    pci: BTreeMap<String, Vec<Event<String>>>,
    pub candidates: BTreeMap<String, Vec<Candidate>>,
    pool_by_serial: BTreeMap<String, Vec<String>>,
    topology: Topology,
    usb: Usb,
}
pub(super) fn latest<T>(events: &[Event<T>], at: i128) -> Option<&Event<T>> {
    events.get(events.partition_point(|e| e.at <= at).checked_sub(1)?)
}
fn sorted<T: Clone + PartialEq>(map: &mut BTreeMap<impl Ord, Vec<Event<T>>>) {
    for events in map.values_mut() {
        events.sort_by_key(|e| e.at);
        events.dedup();
    }
}
fn pool_refs(db: &Database, pool: &str) -> Vec<String> {
    let Some(p) = db.pools.iter().find(|p| p.name == pool) else {
        return vec![pool.into()];
    };
    let refs: Vec<_> = db
        .volumes
        .iter()
        .filter(|v| v.pool_id == p.id)
        .map(|v| {
            format!("{} {} {} {}", pool, v.lv, v.mount, v.fs)
                .trim()
                .to_string()
        })
        .collect();
    if refs.is_empty() {
        vec![pool.into()]
    } else {
        refs
    }
}
impl History {
    // 换槽后旧设备名可能尚未重新枚举。另一设备上的同盘异槽、同槽异盘都会终止旧绑定。
    fn displaced(&self, chosen: &Event<Slot>, at: i128) -> bool {
        let old = &chosen.value;
        self.slots.values().any(|events| {
            let start = events.partition_point(|e| e.at < chosen.at);
            events[start..].iter().take_while(|e| e.at <= at).any(|e| {
                let other = &e.value;
                let same_slot = other.slot == old.slot;
                let same_disk = other.serial == old.serial;
                same_slot && !same_disk
                    || !same_slot && same_disk && !matches!(old.serial.as_str(), "" | "-")
            })
        })
    }

    // 只比较同一 SN 的有时间记录。当前盘位可以作为对照，不能倒填任何历史事件。
    pub(super) fn slot_records(&self, disks: &[Disk]) -> (SlotMap, SlotMap) {
        let latest = |exclude: &BTreeMap<&str, &str>| {
            let mut records = BTreeMap::<&str, (&str, &Event<Slot>)>::new();
            for (device, events) in &self.slots {
                for event in events {
                    let sn = event.value.serial.as_str();
                    let slot = event.value.slot.as_str();
                    if matches!(sn, "" | "-")
                        || exclude
                            .get(sn)
                            .is_some_and(|s| s.eq_ignore_ascii_case(slot))
                    {
                        continue;
                    }
                    let best = records.entry(sn).or_insert((device, event));
                    if event.at > best.1.at {
                        *best = (device, event);
                    }
                }
            }
            records
                .into_iter()
                .filter(|(_, (device, event))| {
                    !matches!(event.value.slot.as_str(), "" | "-")
                        && self.slot(device, event.at).is_some()
                })
                .map(|(sn, (_, event))| (sn.to_owned(), (event.at, event.value.slot.clone())))
                .collect::<SlotMap>()
        };
        let last = latest(&BTreeMap::new());
        if last.is_empty() {
            return (last, SlotMap::new());
        }
        let mut positions: BTreeMap<_, _> = last
            .iter()
            .map(|(sn, (_, slot))| (sn.as_str(), slot.as_str()))
            .collect();
        let mut serials = BTreeSet::new();
        let mut occupied = BTreeMap::new();
        for disk in disks {
            let sn = disk.info.serial.trim();
            let slot = disk.info.slot.trim();
            if !serials.insert(sn) || matches!(slot, "" | "-") {
                positions.remove(sn);
            }
            if let Some(other) = occupied.insert(slot.to_ascii_lowercase(), sn) {
                positions.remove(other);
                positions.remove(sn);
            } else if let Some(current) = positions.get_mut(sn) {
                *current = slot;
            }
        }
        let mut previous = latest(&positions);
        previous.retain(|sn, _| positions.contains_key(sn.as_str()));
        (last, previous)
    }
    pub fn snapshot_pci(&self, disk: &Disk) -> String {
        // 采集快照的 PCI 展示沿用现版最新枚举；它不能反过来成为历史报错的身份。
        let name = if disk.info.dev_name.is_empty() || disk.info.dev_name == "-" {
            &disk.info.name
        } else {
            &disk.info.dev_name
        };
        let Some(unit) = crate::parser_regex!(r"^nvme\d+").find(name.trim_start_matches("/dev/"))
        else {
            return String::new();
        };
        let Some(events) = self.pci.get(unit.as_str()) else {
            return String::new();
        };
        let Some(last) = events.last() else {
            return String::new();
        };
        if events
            .iter()
            .any(|e| e.at == last.at && e.value != last.value)
        {
            return String::new();
        }
        last.value
            .strip_prefix("0000:")
            .unwrap_or(&last.value)
            .to_string()
    }
    pub fn boot(&self, at: i128) -> i128 {
        self.boots
            .get(self.boots.partition_point(|t| *t <= at).wrapping_sub(1))
            .copied()
            .unwrap_or(0)
    }
    pub(super) fn host_kind(&self, host: u64, at: i128) -> Option<&Event<String>> {
        let events = self.hosts.get(&host)?;
        let best = latest(events, at)?;
        (!events
            .iter()
            .any(|event| event.at == best.at && event.value != best.value))
        .then_some(best)
    }
    pub(super) fn binding(&self, host: u64, at: i128) -> Option<&Event<String>> {
        let events = self.bindings.get(&host)?;
        let binding = latest(events, at)?;
        if binding.at < self.boot(at)
            || events
                .iter()
                .any(|event| event.at == binding.at && event.value != binding.value)
            || self
                .hosts
                .get(&host)
                .is_some_and(|v| v.iter().any(|e| e.at > binding.at && e.at <= at))
        {
            return None;
        }
        Some(binding)
    }
    fn active_before(&self, host: u64, dev: &str, at: i128) -> bool {
        let Some(binding) = self.binding(host, at - 1) else {
            return false;
        };
        binding.value == dev
            && binding.at > 0
            && !self.bindings.keys().any(|h| {
                *h != host
                    && self
                        .binding(*h, at - 1)
                        .is_some_and(|b| b.value == dev && b.at >= binding.at)
            })
    }
    fn transport(&self, dev: &str, at: i128) -> String {
        let mut found: Option<(i128, &str)> = None;
        for host in self.bindings.keys() {
            let Some(b) = self
                .binding(*host, at)
                .filter(|b| b.value == dev && b.at > 0)
            else {
                continue;
            };
            let Some(k) = self
                .host_kind(*host, at)
                .filter(|k| k.at >= self.boot(at) && b.at >= k.at && k.at > 0)
            else {
                continue;
            };
            if found.is_some_and(|(t, kind)| t == b.at && kind != k.value) {
                return String::new();
            }
            if found.is_none_or(|(t, _)| b.at > t) {
                found = Some((b.at, &k.value));
            }
        }
        found.map_or(String::new(), |(_, kind)| kind.to_string())
    }
    fn changed(&self, dev: &str, since: i128, until: i128) -> bool {
        if until <= 0 {
            return false;
        }
        if self.boot(until) > since {
            return true;
        }
        for (host, kinds) in &self.hosts {
            let bindings = self.bindings.get(host).map_or(&[][..], Vec::as_slice);
            for (i, kind) in kinds
                .iter()
                .enumerate()
                .filter(|(_, k)| k.at > since && k.at <= until)
            {
                if self.active_before(*host, dev, kind.at) {
                    return true;
                }
                let end = kinds.get(i + 1).map_or(until, |k| (k.at - 1).min(until));
                if bindings
                    .iter()
                    .any(|b| b.at >= kind.at && b.at <= end && b.value == dev)
                {
                    return true;
                }
            }
        }
        if let Some(lives) = self.lives.get(dev) {
            for (i, life) in lives
                .iter()
                .enumerate()
                .filter(|(_, l)| l.at > since && l.at <= until)
            {
                let registered = self
                    .hosts
                    .get(&life.value)
                    .and_then(|v| latest(v, life.at))
                    .map_or(0, |k| k.at);
                if registered > 0 && registered <= since && (i == 0 || lives[i - 1].at < registered)
                {
                    continue;
                }
                return true;
            }
        }
        let unit = crate::parser_regex!(r"^nvme\d+")
            .find(dev)
            .map(|m| m.as_str());
        unit.and_then(|u| self.pci.get(u))
            .is_some_and(|v| v.iter().any(|e| e.at > since && e.at <= until))
    }
    fn early(&self, dev: &str, at: i128, next: &Event<Slot>) -> bool {
        let boot = self.boot(at);
        if at <= 0
            || next.at <= at
            || next.value.slot.is_empty()
            || boot <= 0
            || boot != self.boot(next.at)
        {
            return false;
        }
        let Some(lives) = self.lives.get(dev) else {
            return false;
        };
        let first = lives.partition_point(|l| l.at < boot);
        let Some(life) = lives.get(first).filter(|l| l.at > 0 && l.at <= next.at) else {
            return false;
        };
        let Some(kind) = self
            .hosts
            .get(&life.value)
            .and_then(|v| latest(v, at))
            .filter(|k| k.at >= boot && k.at > 0 && k.value == "sata")
        else {
            return false;
        };
        if life.at < kind.at || first > 0 && lives[first - 1].at >= kind.at {
            return false;
        }
        if !self
            .binding(life.value, at)
            .is_some_and(|b| b.at >= kind.at && b.value == dev)
            || self.changed(dev, at, next.at)
        {
            return false;
        }
        !self.bindings.iter().any(|(host, v)| {
            v.iter().any(|b| {
                b.at >= kind.at
                    && b.at <= next.at
                    && ((*host == life.value && b.value != dev)
                        || (*host != life.value && b.value == dev))
            })
        })
    }
    fn slot<'a>(&'a self, dev: &'a str, at: i128) -> Option<(&'a str, &'a Slot)> {
        if at <= 0 || self.transport(dev, at) == "usb" {
            return None;
        }
        let Some(events) = self.slots.get(dev) else {
            if crate::parser_regex!(r"^nvme\d+$").is_match(dev) {
                let mut found: Option<(&str, &Slot)> = None;
                for name in self.slots.keys().filter(|n| {
                    n.starts_with(&format!("{dev}n"))
                        && crate::parser_regex!(r"^nvme\d+n\d+$").is_match(n)
                }) {
                    let Some(current) = self.slot(name, at) else {
                        continue;
                    };
                    if found.is_some_and(|(_, previous)| previous != current.1) {
                        return None;
                    }
                    found = Some(if found.is_some() {
                        (dev, current.1)
                    } else {
                        current
                    });
                }
                return found;
            }
            return None;
        };
        let index = events.partition_point(|e| e.at <= at);
        let chosen = if index > 0 && !self.changed(dev, events[index - 1].at, at) {
            &events[index - 1]
        } else {
            let next = events.get(index)?;
            if !self.early(dev, at, next) {
                return None;
            }
            next
        };
        if chosen.at <= 0
            || events
                .iter()
                .any(|e| e.at == chosen.at && e.value != chosen.value)
            || self.displaced(chosen, at.max(chosen.at))
        {
            return None;
        }
        Some((dev, &chosen.value))
    }
    fn block(&self, token: &str, at: i128) -> String {
        if let Some(m) = crate::parser_regex!(r"^sdh(\d+)$").captures(token) {
            return m[1]
                .parse()
                .ok()
                .and_then(|h| self.binding(h, at))
                .map_or_else(|| token.into(), |b| b.value.clone());
        }
        let token = super::parent_disk(token);
        if let Some(slot) = token.strip_prefix("bay") {
            let mut observed = self
                .slots
                .iter()
                .filter_map(|(name, events)| {
                    let (_, value) = self.slot(name, at)?;
                    if value.slot != slot {
                        return None;
                    }
                    latest(events, at).map(|event| (name, event))
                })
                .collect::<Vec<_>>();
            observed.sort_by_key(|(_, event)| event.at);
            if let Some((block, event)) = observed.last()
                && !observed.iter().any(|(_, other)| {
                    other.at == event.at && other.value.serial != event.value.serial
                })
            {
                return (*block).clone();
            }
            return token;
        }
        if let Some(m) = crate::parser_regex!(r"^ata(\d+)$").captures(&token)
            && let Some(e) = m[1]
                .parse::<u64>()
                .ok()
                .and_then(|n| self.ata.get(&n))
                .and_then(|v| latest(v, at))
                .filter(|e| e.at >= self.boot(at))
            && let Some(b) = self.binding(e.value, at)
        {
            return b.value.clone();
        }

        token
    }
    pub fn identity(&self, token: &str, at: i128) -> Identity {
        let block = self.block(token, at);
        let mut identity = Identity {
            block: block.clone(),
            epoch: self.boot(at),
            ..Identity::default()
        };
        if let Some(slot) = token.strip_prefix("bay") {
            identity.slot = slot.to_ascii_uppercase();
        }
        if at <= 0 {
            return identity;
        }
        identity.transport = self.transport(&block, at);
        if identity.transport == "usb" {
            identity.usb_label = self.usb.label(self, &block, at);
        }
        if let Some((block, slot)) = self.slot(&block, at) {
            identity.block = block.into();
            identity.slot = slot.slot.to_uppercase();
            identity.serial = slot.serial.clone();
        }
        if let Some(unit) = crate::parser_regex!(r"^nvme\d+").find(&block)
            && let Some(pci) = self
                .pci
                .get(unit.as_str())
                .and_then(|v| latest(v, at))
                .filter(|e| e.at >= self.boot(at))
        {
            identity.pci = pci.value.clone();
            identity.epoch = identity.epoch.max(pci.at);
        }
        if identity.serial.is_empty() {
            if let Some(life) = self.lives.get(&block).and_then(|v| latest(v, at)) {
                identity.epoch = identity.epoch.max(life.at);
            }
            let epoch = identity.epoch;
            for (host, kinds) in &self.hosts {
                for (i, kind) in kinds
                    .iter()
                    .enumerate()
                    .filter(|(_, k)| k.at <= at && k.at > epoch)
                {
                    let end = kinds.get(i + 1).map_or(at, |k| at.min(k.at - 1));
                    if self.active_before(*host, &block, kind.at)
                        || self.bindings.get(host).is_some_and(|v| {
                            v.iter()
                                .any(|b| b.at >= kind.at && b.at <= end && b.value == block)
                        })
                    {
                        identity.epoch = identity.epoch.max(kind.at);
                    }
                }
            }
        } else {
            identity.pools = self
                .pool_by_serial
                .get(&identity.serial)
                .cloned()
                .unwrap_or_default();
            // 相同 SN 在换盘位后仍必须区分；纯轮转观察不会制造新代次。
            identity.epoch = 0;
        }
        let boot = self.boot(at);
        let next_boot = self
            .boots
            .get(self.boots.partition_point(|t| *t <= at))
            .copied()
            .unwrap_or(i128::MAX);
        if block.starts_with("dm-") || block.starts_with("bcache") {
            let location = self.topology.location(&block, at, boot, next_boot);
            identity.pools = location.refs;
            identity.backend = location.backend;
            if !location.member.is_empty() {
                let member = self.identity(&location.member, at);
                if !member.slot.is_empty() && member.transport != "usb" {
                    identity.member = Some(Box::new(member));
                }
            }
        } else if identity.pools.is_empty()
            && identity.transport != "usb"
            && topology::physical(&block)
        {
            identity.pools = self.topology.physical_refs(&block, at, boot, next_boot);
        }
        identity
    }
    pub(in crate::rules) fn collect(
        logs: &Logs<'_>,
        paths: &[PathBuf],
        times: &Times,
        disks: &[Disk],
        db: &Database,
        warnings: &mut Vec<String>,
    ) -> Result<Self, String> {
        let mut result = Self::default();
        for pool in &db.pools {
            for disk in db
                .disks
                .iter()
                .filter(|d| pool.disk_ids.contains(&d.id) && !d.serial.is_empty())
            {
                result
                    .pool_by_serial
                    .entry(disk.serial.clone())
                    .or_default()
                    .extend(pool_refs(db, &pool.name));
            }
        }
        for disk in disks {
            let block = super::parent_disk(disk.info.dev_name.trim_start_matches("/dev/"));
            let block = if block.is_empty() || block == "-" {
                super::parent_disk(&disk.info.name)
            } else {
                block
            };
            if !topology::physical(&block) {
                continue;
            }
            result
                .candidates
                .entry(block.clone())
                .or_default()
                .push(Candidate {
                    block,
                    slot: disk.info.slot.to_uppercase(),
                    serial: disk.info.serial.clone(),
                    model: disk.info.model.clone(),
                    source: "sysinfo.json（采集时快照）".into(),
                    pools: result
                        .pool_by_serial
                        .get(&disk.info.serial)
                        .cloned()
                        .unwrap_or_default(),
                });
        }
        result.recover = disks.is_empty()
            && (!db.pools.is_empty()
                || !db.caches.is_empty()
                || logs
                    .primary_paths()
                    .any(|p| crate::structured::source_name_is(p, "sysinfo.json")))
            || db.disks.iter().any(|record| {
                (db.pools
                    .iter()
                    .any(|pool| pool.disk_ids.contains(&record.id))
                    || db
                        .caches
                        .iter()
                        .any(|c| c.array.disk_ids.contains(&record.id)))
                    && !disks
                        .iter()
                        .any(|d| d.info.serial.trim() == record.serial.trim())
            });
        for path in paths {
            let filename = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            let dev_source = ["kern", "syslog", "journal", "dmesg", "messages"]
                .iter()
                .any(|prefix| filename.starts_with(prefix));
            let standalone_lsblk = filename.trim_end_matches(".gz") == "lsblk.log";
            let topology_source = dev_source
                || standalone_lsblk
                || ["blkid", "mount", "df.log"]
                    .iter()
                    .any(|prefix| filename.starts_with(prefix));
            let mut tree = Tree::default();
            let mut controllers = super::system::Controllers::default();
            let storage_service = filename.starts_with("storage_serv.slog");
            let finder = super::findings::for_file(path, result.recover);
            let mut pending_hosts = VecDeque::new();
            let mut last_dev = BTreeMap::new();
            if let Err(e) = logs.lines(path, |n, line| {
                if let Some(finder) = finder {
                    finder.scan(logs, path, n, line, times, &mut result.findings);
                }
                let dev_line = dev_source
                    && [
                        "Linux version ",
                        "scsi host",
                        ": SATA max",
                        "pci function",
                        "sd ",
                        "usb ",
                    ]
                    .iter()
                    .any(|prefix| line.contains(prefix));
                let slot_line = line.contains("slot[");
                if storage_service && line.contains("EMMCRemainingLifeTask") {
                    result.system.service(logs, path, n, line);
                }
                if !(topology_source || storage_service && result.recover || dev_line || slot_line)
                {
                    return;
                }
                let at = times.nano(line);
                if dev_source || storage_service {
                    result.df.observe(line, at);
                    if result.recover {
                        result.tables.observe(line, at);
                    }
                }
                if dev_source {
                    controllers.observe(
                        &mut result.system,
                        at,
                        || logs.evidence(path, n, line),
                        line,
                    );
                    if line.contains("upsmon") || line.contains("power-fail shutdown") {
                        result
                            .ups
                            .event(line, || format!("{}:{n}", logs.evidence_path(path)));
                    }
                }
                if topology_source {
                    result
                        .topology
                        .observe(line, at, standalone_lsblk, &mut tree, db);
                }
                if !dev_line && !slot_line {
                    return;
                }
                if dev_line {
                    result.usb.observe(path, line, at);
                }
                if slot_line
                    && let Some(m) = crate::parser_regex!(
                        r"slot\[([^\]]+)\](?:\s|#011)+disk\[[^\]]*\]([a-z0-9]+)"
                    )
                    .captures(line)
                {
                    let sn = crate::parser_regex!(r"sn\[([^\]]*)\]")
                        .captures(line)
                        .map_or(String::new(), |s| s[1].trim().into());
                    let model = crate::parser_regex!(r"model\[([^\]]*)\]")
                        .captures(line)
                        .map_or(String::new(), |s| s[1].trim().into());
                    result
                        .candidates
                        .entry(m[2].into())
                        .or_default()
                        .push(Candidate {
                            block: m[2].into(),
                            slot: m[1].to_uppercase(),
                            serial: sn.clone(),
                            model,
                            source: format!("{}:{n}（日志候选）", logs.evidence_path(path)),
                            pools: result.pool_by_serial.get(&sn).cloned().unwrap_or_default(),
                        });
                    if at > 0 {
                        result.slots.entry(m[2].into()).or_default().push(Event {
                            at,
                            value: Slot {
                                slot: m[1].to_lowercase(),
                                serial: sn,
                            },
                        });
                    }
                }
                if at <= 0 || !dev_line {
                    return;
                }
                if line.contains("Linux version ") {
                    result.boots.push(at);
                    pending_hosts.clear();
                    last_dev.clear();
                }
                if line.contains("scsi host")
                    && let Some(m) = crate::parser_regex!(r"\bscsi host(\d+): (.*)").captures(line)
                {
                    let host = m[1].parse::<u64>().unwrap_or_default();
                    let low = m[2].to_lowercase();
                    let kind = if low.contains("usb-storage") || low.contains("uas") {
                        "usb"
                    } else if low.contains("ahci") || low.contains("sata") {
                        "sata"
                    } else {
                        "unknown"
                    };
                    result.hosts.entry(host).or_default().push(Event {
                        at,
                        value: kind.into(),
                    });
                    last_dev.remove(&host);
                    if kind == "sata" {
                        pending_hosts.push_back(host);
                    } else {
                        pending_hosts.clear();
                    }
                } else if line.contains(": SATA max")
                    && let Some(m) = crate::parser_regex!(r"\bata(\d+): SATA max\b").captures(line)
                    && let Some(host) = pending_hosts.pop_front()
                {
                    result
                        .ata
                        .entry(m[1].parse().unwrap_or_default())
                        .or_default()
                        .push(Event { at, value: host });
                }
                if line.contains("pci function")
                    && let Some(m) =
                        crate::parser_regex!(r"\bnvme (nvme\d+): pci function ([0-9a-fA-F.:-]+)")
                            .captures(line)
                {
                    result.pci.entry(m[1].into()).or_default().push(Event {
                        at,
                        value: m[2].to_lowercase(),
                    });
                }
                if let Some(m) =
                    crate::parser_regex!(r"\bsd (\d+):\d+:\d+:\d+: \[([a-z0-9]+)\]").captures(line)
                {
                    let host = m[1].parse::<u64>().unwrap_or_default();
                    let dev = m[2].to_string();
                    let attached = line.contains("Attached SCSI disk");
                    if attached {
                        result
                            .lives
                            .entry(dev.clone())
                            .or_default()
                            .push(Event { at, value: host });
                    }
                    if attached || last_dev.get(&host) != Some(&dev) {
                        result.bindings.entry(host).or_default().push(Event {
                            at,
                            value: dev.clone(),
                        });
                        last_dev.insert(host, dev);
                    }
                }
            }) {
                warnings.push(e);
            }
            result.df.finish_file();
            result.tables.finish_file();
            result.topology.flush(&mut tree);
            analyzer::check_cancel(logs.cancel)?;
        }
        result.topology.finish(db);
        result.usb.finish(&mut result.hosts);
        result.boots.sort();
        result.boots.dedup();
        sorted(&mut result.hosts);
        sorted(&mut result.bindings);
        sorted(&mut result.ata);
        sorted(&mut result.lives);
        sorted(&mut result.slots);
        sorted(&mut result.pci);
        for values in result.pool_by_serial.values_mut() {
            values.sort();
            values.dedup();
        }
        for values in result.candidates.values_mut() {
            let unique: BTreeSet<_> = values.drain(..).collect();
            values.extend(unique);
        }
        Ok(result)
    }
}
