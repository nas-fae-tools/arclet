//! 缓存配置归属到卷。数据库负责登记关系，lsblk 只证明本次快照中通向挂载点的设备链。
use super::{Group, bytes, physical, pool_name, registered_members};
use crate::rules::storage::database::{Cache, CacheVolume, Database};
use crate::structured::Structured;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
pub(crate) struct Binding {
    pub cache: Option<String>,
    pub space: Option<usize>,
    pub target: String,
    pub kind: String,
    pub mode: String,
    pub observed: bool,
    pub historical: String,
    pub conflict: String,
}

pub(super) fn name(cache: &Cache) -> Option<String> {
    let n = cache.array.name.strip_prefix("cachePool")?;
    n.parse::<u32>().ok().map(|id| format!("SSD缓存{id}"))
}

fn version(value: &str) -> Option<&'static str> {
    let value = value.trim().to_ascii_lowercase();
    let tag = value
        .split_once("-v")
        .map_or(value.as_str(), |(tag, _)| tag);
    match tag {
        "lvmcache" | "lvm-cache" | "lvm_cache" | "lvm" => Some("lvmcache"),
        "dmcache" | "dm-cache" | "dm_cache" | "dm" => Some("dmcache"),
        "bcache" => Some("bcache"),
        _ => None,
    }
}

fn layer(name: &str) -> Option<&'static str> {
    let name = name.to_ascii_lowercase();
    if crate::parser_regex!(r"^bcache\d+$").is_match(&name) {
        return Some("bcache");
    }
    // dm-N 是通用映射编号，不能据此区分 dmcache 与 LVM 管理的缓存。
    let marker = crate::parser_regex!(r"(?:^|[_-])(lvm[_-]?cache|dm[_-]?cache|bcache)(?:[_-]|$)")
        .captures(&name)?;
    version(&marker[1])
}

#[derive(Default, PartialEq, Eq)]
pub(super) struct Evidence {
    kinds: BTreeSet<&'static str>,
    pools: BTreeSet<String>,
    backends: BTreeSet<(String, String)>,
    disks: BTreeSet<String>,
}

impl Evidence {
    pub fn pool(&self) -> Option<String> {
        (self.pools.len() == 1).then(|| self.pools.first().unwrap().clone())
    }

    // 同池重建卷后也可能复用挂载点，树中明确给出的后端卷须与登记记录一致。
    pub fn matches(&self, vg: &str, lv: &str) -> bool {
        self.backends.iter().all(|(group, volume)| {
            (vg.is_empty() || group == vg) && (lv.is_empty() || volume == lv)
        })
    }
}

#[derive(Default)]
pub(super) struct Branch {
    nodes: Vec<(usize, String, Option<&'static str>)>,
}

impl Branch {
    pub fn push(&mut self, depth: usize, name: &str, kind: &str) {
        while self.nodes.last().is_some_and(|node| node.0 >= depth) {
            self.nodes.pop();
        }
        let marker = layer(name).or_else(|| match kind {
            "lvm"
                if name.ends_with("_cdata")
                    || name.ends_with("_cmeta")
                    || name.ends_with("_corig") =>
            {
                Some("lvmcache")
            }
            "dmcache" | "lvmcache" | "bcache" => version(kind),
            _ => None,
        });
        self.nodes.push((depth, name.into(), marker));
    }

    pub fn parent(&self) -> Option<&str> {
        self.nodes.iter().rev().nth(1).map(|node| node.1.as_str())
    }

    pub fn record(&self, path: &str, mounts: &mut BTreeMap<String, Evidence>) {
        if !path.starts_with("/volume") || !self.nodes.iter().any(|node| node.2.is_some()) {
            return;
        }
        // 同一 bcache 设备会从后端盘、缓存数据和元数据分支重复出现，按挂载点合并。
        let evidence = mounts.entry(path.into()).or_default();
        for (_, node, marker) in &self.nodes {
            if let Some(kind) = marker {
                evidence.kinds.insert(kind);
            }
            if physical(node) {
                evidence.disks.insert(node.clone());
            }
            if let Some(m) = crate::parser_regex!(r"_(pool\d+)[_-]").captures(node) {
                evidence.pools.insert(pool_name(&m[1]));
            }
            if let Some(m) = crate::parser_regex!(
                r"^(.+_pool\d+)-(volume\d+)(?:_(?:corig|bcache_data|dmcache_data))?$"
            )
            .captures(node)
            {
                evidence.backends.insert((m[1].into(), m[2].into()));
            }
        }
    }
}

fn binding(
    cache: Option<&Cache>,
    volume: Option<&CacheVolume>,
    evidence: Option<&Evidence>,
) -> Binding {
    let mut kinds = BTreeSet::new();
    let mut unknown = BTreeSet::new();
    for raw in [cache.map(|c| &c.version), volume.map(|v| &v.version)]
        .into_iter()
        .flatten()
    {
        if let Some(kind) = version(raw) {
            kinds.insert(kind);
        } else if !matches!(raw.trim(), "" | "-") {
            unknown.insert(raw.trim());
        }
    }
    if let Some(v) = volume {
        kinds.extend(layer(&v.lv));
    }
    let registered = kinds.iter().copied().collect::<Vec<_>>().join("、");
    if let Some(e) = evidence {
        kinds.extend(&e.kinds);
    }
    let mut conflict = String::new();
    if kinds.len() > 1 {
        if !registered.is_empty() {
            conflict = format!("storage_db：{registered}");
        }
        if let Some(e) = evidence {
            let detected = e.kinds.iter().copied().collect::<Vec<_>>().join("、");
            conflict.push_str(&format!(" lsblk.log：{detected}"));
        }
    }
    let mode = volume.map_or("", |v| v.mode.trim());
    Binding {
        cache: cache.and_then(name),
        space: None,
        target: String::new(),
        kind: if kinds.len() == 1 {
            kinds.first().unwrap().to_string()
        } else if kinds.is_empty() && !unknown.is_empty() {
            unknown.into_iter().collect::<Vec<_>>().join("、")
        } else {
            "类型待确认".into()
        },
        mode: match mode.to_ascii_lowercase().as_str() {
            "writethrough" => "直写",
            "writeback" => "回写",
            "writearound" => "绕写",
            "passthrough" => "直通",
            "" => "模式待确认",
            _ => mode,
        }
        .into(),
        observed: evidence.is_some() && conflict.is_empty(),
        historical: String::new(),
        conflict,
    }
}

// 老库没有 volume_id 时保留池级登记。挂载点和卷名中的数字都不是数据库主键。
fn destination<'a>(db: &'a Database, cache: &Cache, link: &CacheVolume) -> Option<&'a str> {
    let id = link.volume_id?;
    let mut volumes = db.volumes.iter().filter(|v| v.id == Some(id));
    let vol = volumes.next()?;
    if volumes.next().is_some()
        || vol.mount.is_empty()
        || cache.pool_id.is_some_and(|p| p != vol.pool_id)
        || db.volumes.iter().filter(|v| v.mount == vol.mount).count() != 1
        || db.pools.iter().filter(|p| p.id == vol.pool_id).count() != 1
        || db
            .caches
            .iter()
            .flat_map(|c| &c.volumes)
            .filter(|v| v.volume_id == Some(id))
            .count()
            != 1
    {
        return None;
    }
    Some(&vol.mount)
}

pub(super) fn attach(
    data: &Structured,
    groups: &mut BTreeMap<String, Group>,
    snapshot: &super::Snapshot,
    devices: &BTreeMap<String, String>,
) {
    let db = &data.storage.database;
    let mut mounts = BTreeMap::new();
    for cache in &db.caches {
        let Some(key) = name(cache) else { continue };
        if db
            .caches
            .iter()
            .filter(|other| {
                other.array.name == cache.array.name || other.array.id == cache.array.id
            })
            .count()
            != 1
        {
            continue;
        }
        let group = groups.entry(key).or_default();
        let array = &cache.array;
        group.size = bytes(cache.array_size);
        group.level = if array.devices == 1 && array.level.eq_ignore_ascii_case("raid1") {
            "Basic（单盘）".into()
        } else {
            array.level.to_ascii_uppercase()
        };
        if !array.disk_ids.is_empty() {
            registered_members(data, group, array);
        }
        for volume in cache
            .volumes
            .iter()
            .map(Some)
            .chain(cache.volumes.is_empty().then_some(None))
        {
            if let Some(path) = volume.and_then(|v| destination(db, cache, v)) {
                mounts.insert(path, (cache, volume));
            } else {
                let mut pending = binding(Some(cache), volume, None);
                pending.target = db
                    .pools
                    .iter()
                    .find(|p| Some(p.id) == cache.pool_id)
                    .map_or_else(|| "存储池待确认".into(), |p| pool_name(&p.name));
                group.cache_targets.push(pending);
            }
        }
    }
    let mut targets = Vec::new();
    for (title, group) in groups.iter_mut() {
        let historical = group.historical_members_only();
        for space in &mut group.spaces {
            let path = space.mount.as_str();
            let tree = snapshot
                .caches
                .get(path)
                .filter(|e| e.pools.is_empty() || e.pool().as_ref() == Some(title));
            let registration = mounts.get(path);
            if tree.is_none() && registration.is_none() {
                continue;
            }
            let mut link = binding(
                registration.map(|r| r.0),
                registration.and_then(|r| r.1),
                tree,
            );
            // 旧设备树只补登记中缺失的类型。挂载点、VG 和 LV 都一致才引用，不能证明本次在运行。
            if historical
                && tree.is_none()
                && !snapshot.volume_paths.contains(path)
                && !snapshot.conflicts.contains(path)
                && let Some((cache, _)) = registration
                && link.kind == "类型待确认"
                && link.conflict.is_empty()
                && let Some((at, Some(old))) = data.storage.archive.caches.get(path)
                && let Some(vol) = db.volumes.iter().find(|v| v.mount == path)
                && let Some(pool) = db.pools.iter().find(|p| p.id == vol.pool_id)
                && *at
                    >= pool
                        .created_at
                        .max(vol.created_at)
                        .max(cache.array.created_at)
                && !pool.vg.is_empty()
                && !vol.lv.is_empty()
                && !old.backends.is_empty()
                && old.matches(&pool.vg, &vol.lv)
                && old.pool().as_ref() == Some(title)
                && old.kinds.len() == 1
            {
                link.kind = old.kinds.first().unwrap().to_string();
                link.historical = super::recovery::stamp(*at);
            }
            if registration.is_none()
                && let Some(tree) = tree
            {
                let names: BTreeSet<_> = tree
                    .disks
                    .iter()
                    .filter_map(|d| devices.get(d))
                    .filter(|n| n.starts_with("SSD缓存"))
                    .collect();
                if names.len() == 1 {
                    link.cache = names.first().map(|s| (*s).clone());
                }
            }
            link.target = format!("{title} / {}", space.name);
            link.space = Some(targets.len());
            space.cache = Some(link.clone());
            targets.push(link);
        }
    }
    for link in targets {
        if let Some(group) = link.cache.as_ref().and_then(|name| groups.get_mut(name)) {
            group.cache_targets.push(link);
        }
    }
}
