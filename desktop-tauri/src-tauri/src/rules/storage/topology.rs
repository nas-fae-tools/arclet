//! 卷组拓扑的原始证据与按时刻查询。设备数字和卷号没有可推导关系。
use super::{
    database::{Database, Volume},
    history::{Event, latest},
    parent_disk,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Reference {
    pool: String,
    lv: String,
    mount: String,
    fs: String,
}
impl Reference {
    fn pool(pool: &str) -> Self {
        Self {
            pool: pool.to_ascii_lowercase(),
            lv: String::new(),
            mount: String::new(),
            fs: String::new(),
        }
    }
    fn volume(pool: &str, v: &Volume) -> Self {
        Self {
            pool: pool.into(),
            lv: v.lv.clone(),
            mount: v.mount.clone(),
            fs: v.fs.clone(),
        }
    }
    fn text(&self) -> String {
        [&self.pool, &self.lv, &self.mount, &self.fs]
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Default)]
pub(super) struct Topology {
    attachments: BTreeMap<String, Vec<Event<String>>>,
    volumes: BTreeMap<String, Vec<Event<Reference>>>,
    static_volumes: BTreeMap<String, Vec<Event<Reference>>>,
    dm_names: BTreeMap<String, Vec<Event<Reference>>>,
    metadata: BTreeMap<String, Vec<Event<Reference>>>,
    members: BTreeMap<String, BTreeMap<i128, BTreeSet<String>>>,
    mounts: Vec<(String, String, i128)>,
    uuid_labels: BTreeMap<String, BTreeSet<String>>,
    database_pools: BTreeMap<String, Vec<String>>,
}
#[derive(Default)]
pub(super) struct Tree {
    at: i128,
    lines: Vec<TreeLine>,
}
struct TreeLine {
    depth: usize,
    name: String,
    dm: String,
    mount: String,
}
#[derive(Default)]
pub(super) struct Location {
    pub backend: String,
    pub refs: Vec<String>,
    pub member: String,
}

pub(super) fn physical(block: &str) -> bool {
    crate::parser_regex!(r"^(?:sd[a-z]+|nvme\d+n\d+|mmcblk\d+)$").is_match(block)
}

fn unique_at<T: PartialEq>(events: &[Event<T>], at: i128, boot: i128) -> Option<&T> {
    let event = latest(events, at)?;
    if event.at < boot
        || events
            .iter()
            .rev()
            .skip_while(|e| e.at > event.at)
            .take_while(|e| e.at == event.at)
            .any(|e| e.value != event.value)
    {
        return None;
    }
    Some(&event.value)
}
fn push<T>(map: &mut BTreeMap<String, Vec<Event<T>>>, key: &str, at: i128, value: T) {
    map.entry(key.into()).or_default().push(Event { at, value });
}

impl Topology {
    pub fn observe(
        &mut self,
        line: &str,
        at: i128,
        standalone_lsblk: bool,
        tree: &mut Tree,
        db: &Database,
    ) {
        // cmd/lsblk 的旧采集有乱码树前缀，仅当完整 VG/LV 与数据库吻合时接受精确卷。
        if standalone_lsblk
            && let Some(m) = crate::parser_regex!(
                r"([A-Za-z0-9_]+_(pool\d+))-([A-Za-z0-9_]+)\s+253:(\d+)\s+.*\blvm\b"
            )
            .captures(line)
        {
            for pool in db.pools.iter().filter(|p| p.name == m[2] && p.vg == m[1]) {
                for volume in db
                    .volumes
                    .iter()
                    .filter(|v| v.pool_id == pool.id && v.lv == m[3])
                {
                    push(
                        &mut self.static_volumes,
                        &format!("dm-{}", &m[4]),
                        0,
                        Reference::volume(&pool.name, volume),
                    );
                }
            }
            return;
        }
        if !standalone_lsblk && at == 0 && line.contains(':') && let Some(m) =
            crate::parser_regex!(r"^([\s│├└─|\\-]*)([A-Za-z0-9_.-]+)\s+(\d+):(\d+)\s+[01]\s+\S+\s+[01]\s+\S+(?:\s+(.*))?$").captures(line)
        {
            tree.lines.push(TreeLine {
                depth: m[1].chars().count() / 2,
                name: m[2].to_ascii_lowercase(),
                dm: if &m[3] == "253" { format!("dm-{}", &m[4]) } else { String::new() },
                mount: m.get(5).and_then(|v| v.as_str().split_whitespace().next()).filter(|s| s.starts_with('/')).unwrap_or_default().into(),
            });
            return;
        }
        if let Some(last) = tree.lines.last_mut()
            && let Some(m) = crate::parser_regex!(r"^\s+(/volume\d+)\s*$").captures(line)
            && !crate::parser_regex!(r"^/volume\d+$").is_match(&last.mount)
        {
            last.mount = m[1].into();
            return;
        }
        self.flush(tree);
        if at > 0 {
            tree.at = at;
        }
        if line.contains("device label")
            && let Some(m) =
                crate::parser_regex!(r"device label\s+(pool\d+)\b.*?/dev/(dm-\d+)\b").captures(line)
        {
            push(&mut self.volumes, &m[2], at, Reference::pool(&m[1]));
        }
        if line.contains("mounted filesystem")
            && let Some(m) = crate::parser_regex!(r"EXT4-fs \((dm-\d+|bcache\d+)\): mounted filesystem ([0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12})").captures(line) {
            self.mounts.push((m[1].into(), m[2].to_ascii_lowercase(), at));
        }
        if (line.contains("LABEL=") || line.contains("label="))
            && let Some(m) = crate::parser_regex!(r#"(?i)\bLABEL="(pool\d+)""#).captures(line)
            && let Some(u) =
                crate::parser_regex!(r#"(?i)\bUUID="([0-9a-fA-F-]{36})""#).captures(line)
        {
            self.uuid_labels
                .entry(u[1].to_ascii_lowercase())
                .or_default()
                .insert(m[1].to_ascii_lowercase());
        }
        if line.contains("bch_cached_dev_attach()")
            && let Some(m) = crate::parser_regex!(
                r"bcache:\s*bch_cached_dev_attach\(\)\s*Caching\s+(dm-\d+)\s+as\s+(bcache\d+)"
            )
            .captures(line)
        {
            push(&mut self.attachments, &m[2], at, m[1].to_string());
        }
        if line.contains("dm device")
            && let Some(m) = crate::parser_regex!(
                r"dm device\s+([A-Za-z0-9_]+?_(pool\d+))-([A-Za-z0-9_]+)\s*\((dm-\d+)\)"
            )
            .captures(line)
        {
            let mut volume = Reference::pool(&m[2]);
            volume.lv = m[3].into();
            push(&mut self.dm_names, &m[4], at, volume.clone());
            push(&mut self.volumes, &m[4], at, volume);
        }
        if line.contains("/dev/mapper/")
            && let Some(m) =
                crate::parser_regex!(r"/dev/mapper/([A-Za-z0-9_]+?_(pool\d+))-([A-Za-z0-9_]+)")
                    .captures(line)
        {
            let mut volume = Reference::pool(&m[2]);
            volume.lv = m[3].into();
            if let Some(on) =
                crate::parser_regex!(r"\bon\s+(/\S*)\s+type\s+([a-zA-Z0-9]+)").captures(line)
            {
                volume.mount = on[1].into();
                volume.fs = on[2].to_ascii_lowercase();
            } else {
                if let Some(df) = crate::parser_regex!(r"\s\d+%\s+(/\S*)\s*$").captures(line) {
                    volume.mount = df[1].into();
                }
                if let Some(kind) =
                    crate::parser_regex!(r#"(?i)\bTYPE="([a-zA-Z0-9]+)""#).captures(line)
                {
                    volume.fs = kind[1].to_ascii_lowercase();
                }
            }
            push(&mut self.metadata, &m[2], tree.at, volume);
        }
    }

    pub fn flush(&mut self, tree: &mut Tree) {
        if tree.lines.len() > 1 {
            let mut ancestors: Vec<&TreeLine> = Vec::new();
            for line in &tree.lines {
                while ancestors
                    .last()
                    .is_some_and(|parent| parent.depth >= line.depth)
                {
                    ancestors.pop();
                }
                if let Some(m) =
                    crate::parser_regex!(r"(?i)_(pool\d+)(?:_|-|$)").captures(&line.name)
                {
                    let pool = m[1].to_ascii_lowercase();
                    let mut volume = Reference::pool(&pool);
                    volume.mount = line.mount.clone();
                    if !line.dm.is_empty() {
                        push(&mut self.volumes, &line.dm, tree.at, volume.clone());
                    }
                    if !line.mount.is_empty() {
                        push(&mut self.metadata, &pool, tree.at, volume);
                    }
                    let members = self
                        .members
                        .entry(pool)
                        .or_default()
                        .entry(tree.at)
                        .or_default();
                    members.extend(
                        ancestors
                            .iter()
                            .map(|up| parent_disk(&up.name))
                            .filter(|name| physical(name)),
                    );
                }
                ancestors.push(line);
            }
        }
        tree.lines.clear();
    }

    pub fn finish(&mut self, db: &Database) {
        for (dev, uuid, at) in std::mem::take(&mut self.mounts) {
            let mut exact = db
                .volumes
                .iter()
                .filter(|v| v.uuid.eq_ignore_ascii_case(&uuid));
            if let Some(v) = exact.next() {
                if exact.all(|other| other == v)
                    && let Some(pool) = db.pools.iter().find(|p| p.id == v.pool_id)
                {
                    push(
                        &mut self.volumes,
                        &dev,
                        at,
                        Reference::volume(&pool.name, v),
                    );
                }
            } else if let Some(labels) = self.uuid_labels.get(&uuid)
                && labels.len() == 1
            {
                let mut volume = Reference::pool(labels.first().unwrap());
                volume.fs = "ext4".into();
                push(&mut self.volumes, &dev, at, volume);
            }
        }
        for pool in &db.pools {
            let mut entries: Vec<_> = db
                .volumes
                .iter()
                .filter(|v| v.pool_id == pool.id)
                .map(|v| Reference::volume(&pool.name, v).text())
                .collect();
            entries.sort();
            entries.dedup();
            self.database_pools.insert(pool.name.clone(), entries);
        }
        for events in self
            .volumes
            .values_mut()
            .chain(self.metadata.values_mut())
            .chain(self.static_volumes.values_mut())
            .chain(self.dm_names.values_mut())
        {
            events.sort_by_key(|e| e.at);
            events.dedup();
        }
        for events in self.attachments.values_mut() {
            events.sort_by_key(|e| e.at);
            events.dedup();
        }
    }

    fn volume(&self, device: &str, at: i128, boot: i128) -> Option<&Reference> {
        let events = self.volumes.get(device).map_or(&[][..], Vec::as_slice);
        if latest(events, at).is_some_and(|e| e.at > 0 && e.at >= boot) {
            return unique_at(events, at, boot);
        }
        // 采集时的 cmd 快照只补没有历史映射的设备，不能替代冲突或另一启动时期。
        if events.iter().any(|e| e.at > 0) {
            return None;
        }
        self.static_volumes
            .get(device)
            .and_then(|v| unique_at(v, 0, 0))
            .or_else(|| unique_at(events, 0, 0))
    }

    fn members_at(
        &self,
        pool: &str,
        at: i128,
        boot: i128,
        next_boot: i128,
    ) -> Option<&BTreeSet<String>> {
        let snapshots = self.members.get(pool)?;
        snapshots
            .range(boot..=at)
            .next_back()
            .or_else(|| {
                // 现版在报错早于采集树时使用同一启动内最早的成员快照。
                snapshots.range(at..next_boot).next()
            })
            .map(|(_, members)| members)
    }

    fn refs(&self, volume: &Reference, at: i128, boot: i128) -> Vec<String> {
        if volume.lv.is_empty()
            && volume.mount.is_empty()
            && volume.fs.is_empty()
            && let Some(refs) = self.database_pools.get(&volume.pool)
            && !refs.is_empty()
        {
            return refs.clone();
        }
        let mut volume = volume.clone();
        if let Some(metadata) = self.metadata.get(&volume.pool) {
            let matching: Vec<_> = metadata
                .iter()
                .filter(|e| e.at == 0 || e.at >= boot && e.at <= at)
                .filter(|e| {
                    volume.lv.is_empty()
                        || volume.lv == e.value.lv
                        || !volume.mount.is_empty() && volume.mount == e.value.mount
                        || volume
                            .lv
                            .strip_suffix("_bcache_data")
                            .is_some_and(|lv| lv == e.value.lv)
                })
                .collect();
            for (target, mount) in [(&mut volume.mount, true), (&mut volume.fs, false)] {
                if !target.is_empty() {
                    continue;
                }
                let values: BTreeSet<_> = matching
                    .iter()
                    .map(|e| if mount { &e.value.mount } else { &e.value.fs })
                    .filter(|s| !s.is_empty())
                    .collect();
                if values.len() == 1 {
                    target.clone_from(values.first().unwrap());
                } else if mount && volume.lv.is_empty() {
                    let preferred: Vec<_> = values
                        .into_iter()
                        .filter(|v| crate::parser_regex!(r"^/volume\d+$").is_match(v))
                        .collect();
                    if preferred.len() == 1 {
                        target.clone_from(preferred[0]);
                    }
                }
            }
        }
        vec![volume.text()]
    }

    pub fn location(&self, device: &str, at: i128, boot: i128, next_boot: i128) -> Location {
        let backend = self
            .attachments
            .get(device)
            .and_then(|events| unique_at(events, at, boot));
        let direct = self.volume(device, at, boot);
        let backend_volume = backend.and_then(|name| {
            self.volume(name, at, boot).or_else(|| {
                // 旧版可用同一启动中的 [DM] 关闭记录核对已确认的后端。
                // 当前或后续若还有其它身份，不能用关闭记录倒填。
                let known = self.volumes.get(name)?;
                let mut observed = known.iter().filter(|e| e.at >= boot && e.at < next_boot);
                let names = self.dm_names.get(name)?;
                let value = &names.iter().find(|e| e.at > at && e.at < next_boot)?.value;
                observed
                    .all(|e| e.at > at && e.value == *value)
                    .then_some(value)
            })
        });
        if matches!((direct, backend_volume), (Some(a), Some(b)) if a.pool != b.pool) {
            return Location::default();
        }
        let Some(volume) = direct.or(backend_volume) else {
            return Location {
                backend: backend.cloned().unwrap_or_default(),
                ..Location::default()
            };
        };
        let mut result = Location {
            refs: self.refs(volume, at, boot),
            backend: backend.cloned().unwrap_or_default(),
            ..Location::default()
        };
        if device.starts_with("bcache")
            && let Some(members) = self.members_at(&volume.pool, at, boot, next_boot)
            && members.len() == 1
        {
            result.member = members.first().unwrap().clone();
        }
        result
    }

    pub fn physical_refs(
        &self,
        device: &str,
        at: i128,
        boot: i128,
        next_boot: i128,
    ) -> Vec<String> {
        self.members
            .keys()
            .filter(|pool| {
                self.members_at(pool, at, boot, next_boot)
                    .is_some_and(|members| members.contains(device))
            })
            .flat_map(|pool| self.refs(&Reference::pool(pool), at, boot))
            .collect()
    }
}
