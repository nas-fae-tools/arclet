use super::{input::Kind, *};

pub(super) fn stamp(line: &str) -> String {
    parser_regex!(r"(\d{4}-\d\d-\d\d)(?: [+-][\d.]+)?[ T](\d\d:\d\d:\d\d(?:\.\d+)?)")
        .captures(line.get(..100).unwrap_or(line))
        .map(|c| format!("{} {}", &c[1], &c[2]))
        .unwrap_or_default()
}
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(_) | Value::Bool(_) => v.to_string(),
        _ => String::new(),
    }
}
fn first(v: &Value, a: &str, b: &str) -> String {
    text(v.get(a).unwrap_or(&v[b]))
}
fn capture(line: &str, re: &regex::Regex) -> String {
    re.captures(line)
        .map(|c| c[1].to_owned())
        .unwrap_or_default()
}
#[derive(Default)]
pub(super) struct Parser {
    pub audit: Audit,
    records: Vec<(Evidence, Record)>,
    pending: Option<Value>,
    bad: usize,
}
enum Record {
    Rpc(String, bool, Box<Event>),
    Reply(String, bool, Outcome, Vec<Value>, String),
    Aux(String, String, bool),
    Config(String, String, Value),
    Check(Vec<String>, bool),
    Remove(String),
    Old(String, Box<Event>),
    OldResult(String, String, Outcome),
    OldMatch(String, String, String),
    Mobile(Box<Event>, String),
    Device(String),
    Asset(String, String),
    Harmony(Value),
    LegacyPath(String),
    LegacyDest(String, String),
    Stat(String, String),
    Root(String),
}
use Record::*;
impl Parser {
    pub fn merge(&mut self, mut other: Self) {
        self.records.append(&mut other.records);
        self.bad += other.bad
    }
    pub fn empty(&self) -> bool {
        self.records.is_empty()
    }
    pub fn interested(&self, kind: Kind, line: &str) -> bool {
        match kind {
            Kind::New => line.contains("[request_id=") || line.contains("Operation:\"REMOVE\""),
            Kind::Old => line.contains("photo") || line.contains("PicRealPath"),
            Kind::Phone => {
                self.pending.is_some()
                    || [
                        "backup",
                        "Backup",
                        "boundKey=",
                        "MediaQueryHelper",
                        "数量.已刷新",
                    ]
                    .iter()
                    .any(|v| line.contains(v))
            }
        }
    }
    pub fn push(&mut self, k: Kind, line: &str, at: Evidence) {
        let record = match k {
            Kind::New => nas(line),
            Kind::Old => old(line),
            Kind::Phone => self.mobile(line),
        };
        match record {
            Ok(Some(record)) => self.records.push((at, record)),
            Err(()) => self.bad += 1,
            _ => (),
        }
    }
    fn mobile(&mut self, line: &str) -> Parsed {
        if let Some(fields) = &mut self.pending {
            let part = line.trim().trim_end_matches(',');
            if part.starts_with('"') {
                if let Some((key, val)) = part.split_once(':') {
                    let key = key.trim().trim_matches('"');
                    if matches!(
                        key,
                        "uuid" | "device_id" | "backup_root_path" | "hash" | "path"
                    ) {
                        fields[key] = serde_json::from_str(val).map_err(|_| ())?;
                    }
                    if key == "path" && fields["uuid"].is_string() {
                        return Ok(self.pending.take().map(Harmony));
                    }
                }
                return Ok(None);
            }
            if !line.starts_with('[') {
                return Ok(None);
            }
            self.pending = None;
        }
        if line.contains("/photo/backup/diff")
            && let Some((_, body)) = line.split_once("body=")
        {
            if let Ok(v) = serde_json::from_str::<Value>(body) {
                return Ok(Some(Harmony(v)));
            }
            self.pending = Some(json!({}));
            return Ok(None);
        }
        if let Some(c) =
            parser_regex!(r"\[backup_v2\] 上传结果 Item=(.*?)\((b\d+)\).*? Result=(\{.*\})")
                .captures(line)
        {
            let x: Value = serde_json::from_str(&c[3]).map_err(|_| ())?;
            let r = &x["records"][0];
            if !r.is_object() {
                return Err(());
            }
            return Ok(Some(Mobile(
                Box::new(Event {
                    name: c[1].into(),
                    task: c[2].into(),
                    src: text(&r["path"]),
                    dst: text(&r["picture_path"]),
                    id: text(&r["picture_id"]),
                    outcome: if x["is_backed_up"] == true {
                        Outcome::Skipped
                    } else {
                        Outcome::Uploaded
                    },
                    ..Default::default()
                }),
                text(&x["installation_id"]),
            )));
        }
        if let Some(c) = parser_regex!(r"boundKey=.*?:([0-9a-fA-F]{32})-").captures(line) {
            return Ok(Some(Device(c[1].into())));
        }
        if line.contains("数量.已刷新")
            && let Some(c) =
                parser_regex!(r"状态=(\w+) 剩余=(\d+).*?失败=(\d+).*?已成功=(\d+)").captures(line)
        {
            return Ok(Some(Stat(
                "队列".into(),
                format!(
                    "状态 {}，剩余 {}，失败 {}，成功 {}",
                    &c[1], &c[2], &c[3], &c[4]
                ),
            )));
        }
        if line.contains("[MediaQueryHelper]")
            && let Some((_, info)) = line.split_once("媒体文件查询完成")
        {
            return Ok(Some(Stat(
                "媒体扫描".into(),
                info.chars().take(200).collect(),
            )));
        }
        if line.contains("[AlbumBackup")
            && let Some(c) = parser_regex!(r" Item=(.*?)\((b\d+)\)").captures(line)
        {
            let src = capture(line, parser_regex!(r"assetInfo：Id=([^，, ]+)"));
            if line.contains(" -> .failed(") || line.contains(" -> .completed(") {
                let outcome = if line.contains(" -> .failed(") {
                    Outcome::Failed
                } else if line.contains("bySuccess") {
                    Outcome::Uploaded
                } else {
                    Outcome::Pending
                };
                let detail = line
                    .split(" -> .")
                    .last()
                    .unwrap_or_default()
                    .chars()
                    .take(180)
                    .collect();
                return Ok(Some(Mobile(
                    Box::new(Event {
                        src,
                        task: c[2].into(),
                        name: c[1].into(),
                        outcome,
                        detail,
                        ..Default::default()
                    }),
                    String::new(),
                )));
            }
            if !src.is_empty() {
                return Ok(Some(Asset(c[2].into(), src)));
            }
        }
        if line.contains("[PhotoBackupManager]") {
            let s = line.split_once("][:0, ][").map_or(line, |v| v.1);
            if let Some((_, path)) = s.split_once("uploadPath ") {
                return Ok(Some(LegacyPath(
                    path.rsplit_once(' ').map_or(path, |v| v.0).into(),
                )));
            }
            if let Some((_, dest)) = s.split_once("upload backupDiff v2 code: 200 ")
                && let Some((name, path)) = dest.split_once(" /")
            {
                return Ok(Some(LegacyDest(name.into(), format!("/{path}"))));
            }
            if s.contains("uploadSetting") && s.contains("un:") {
                return Ok(Some(Stat("队列".into(), s.chars().take(130).collect())));
            }
            let mut event = Event::default();
            if let Some((_, name)) = s.split_once("upload backupDiff 已经上传过 ") {
                event.name = name.into();
                event.outcome = Outcome::Skipped
            } else if let Some((_, item)) = s.split_once("upload code: 200 ") {
                let (name, size) = item.rsplit_once(' ').ok_or(())?;
                event.name = name.into();
                event.size = size.parse().unwrap_or(0);
                event.outcome = Outcome::Uploaded
            } else if let Some((_, item)) = s.split_once("重试上传 ") {
                event.name = item.split('，').next().unwrap_or_default().into();
                event.outcome = Outcome::Failed;
                event.detail = "手机记录重试".into()
            } else {
                return Ok(None);
            }
            return Ok(Some(Mobile(Box::new(event), String::new())));
        }
        if let Some(c) = parser_regex!(r#""backup_root_path"\s*:\s*"([^"]+)""#).captures(line) {
            return Ok(Some(Root(c[1].into())));
        }
        Ok(None)
    }
}
type Parsed = Result<Option<Record>, ()>;
fn nas(s: &str) -> Parsed {
    if s.contains("Operation:\"REMOVE\"") {
        return Ok(parser_regex!(r#"FilePath:"([^"]+)""#)
            .captures(s)
            .map(|c| Remove(c[1].into())));
    }
    if s.contains("[FileCheck]Response: success,")
        && let Some(c) = parser_regex!(r#""exist_picture_ids"\s*:\s*\[([^\]]*)(\]?)"#).captures(s)
    {
        let mut parts: Vec<_> = c[1].split(',').collect();
        let truncated = c[2].is_empty();
        if truncated {
            parts.pop();
        }
        let ids: BTreeSet<String> = parts
            .into_iter()
            .map(str::trim)
            .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
            .map(String::from)
            .collect();
        return Ok(Some(Check(ids.into_iter().collect(), truncated)));
    }
    if s.contains("uploadWithBody path:") || s.contains("unexpected EOF") {
        let rid = capture(s, parser_regex!(r"\[request_id=([^\]]+)\]"));
        if !rid.is_empty() {
            return Ok(Some(Aux(
                rid,
                capture(s, parser_regex!(r#"lpMovPath:"([^"]+)""#)),
                s.contains("unexpected EOF"),
            )));
        }
    }
    let rpc = parser_regex!(
        r"\[request_id=([^\]]+)\]\s+\[(Diff|BackupUpload|UpdateBackupConfig)\](Request|Response):\s*(.*)"
    );
    let Some(c) = rpc.captures(s) else {
        return Ok(None);
    };
    let rid = c[1].to_owned();
    let upload = &c[2] == "BackupUpload";
    let raw = c[4].trim();
    if &c[2] == "UpdateBackupConfig" {
        let Some(body) = raw.strip_prefix("success,") else {
            return Ok(None);
        };
        let mut v: Value = serde_json::from_str(body).map_err(|_| ())?;
        return Ok(Some(Config(
            text(&v["device_id"]),
            text(&v["device_name"]),
            v.get_mut("backup_config").ok_or(())?.take(),
        )));
    }
    if &c[3] == "Request" {
        let mut q: Value = serde_json::from_str(raw).map_err(|_| ())?;
        let meta = if q["file_infos"].is_array() {
            q["file_infos"].take()
        } else if let Some(v) = q["MetaData"].as_str() {
            serde_json::from_str(v).map_err(|_| ())?
        } else {
            q.get_mut("MetaData").ok_or(())?.take()
        };
        let items = meta.as_array().ok_or(())?;
        let a = items.first().ok_or(())?;
        let src = text(&a["path"]);
        let name = a["name"].as_str().unwrap_or_else(|| leaf(&src)).to_owned();
        let mut device = first(&q, "device_id", "DeviceID");
        if device.is_empty() {
            device = UNKNOWN.into()
        }
        let size = items.iter().fold(0u64, |n, v| {
            n.saturating_add(text(&v["size"]).parse().unwrap_or(0))
        });
        let event = Event {
            device,
            src,
            name,
            digest: text(&a["hash"]),
            task: first(&q, "uuid", "UUID"),
            root: first(&q, "backup_root_path", "Folder"),
            size,
            pair: text(&meta[1]["name"]),
            ..Default::default()
        };
        return Ok(Some(Rpc(rid, upload, Box::new(event))));
    }
    let Some(body) = raw.strip_prefix("success,") else {
        return Ok(Some(Reply(
            rid,
            upload,
            Outcome::Failed,
            vec![],
            String::new(),
        )));
    };
    let mut v: Value = serde_json::from_str(body).map_err(|_| ())?;
    if !v.is_object() {
        return Err(());
    }
    let outcome = if upload {
        Outcome::Uploaded
    } else if v["is_backed_up"] == true {
        Outcome::Skipped
    } else {
        Outcome::Pending
    };
    let records = v["records"]
        .as_array_mut()
        .map(std::mem::take)
        .unwrap_or_default();
    Ok(Some(Reply(
        rid,
        upload,
        outcome,
        records,
        text(&v["installation_id"]),
    )))
}
fn old(s: &str) -> Parsed {
    if s.contains("v2 check photo req:") {
        let request = parser_regex!(
            r"PhoneBackupPath:(.*?) IsDefaultBackupPath:.*?PhoneName:(.*?) PhoneVersion:.*?PhoneId:(\S+).*?PicName:(.*?) PicKind:\d+ PicMd5:(\w+) PicRealPath:(.*?) PicModTime:\d+ .*?PicSize:(\d+)"
        );
        let c = request.captures(s).ok_or(())?;
        return Ok(Some(Old(
            c[2].into(),
            Box::new(Event {
                root: c[1].into(),
                device: c[3].into(),
                name: c[4].into(),
                digest: c[5].into(),
                src: c[6].into(),
                size: c[7].parse().unwrap_or(0),
                ..Default::default()
            }),
        )));
    }
    if let Some(c) =
        parser_regex!(r"file md5:([^,]+),param PicRealPath (.*?) info PicRealPath (.+)").captures(s)
    {
        return Ok(Some(OldMatch(c[1].into(), c[2].into(), c[3].into())));
    }
    if s.contains("v2 diff photo result,")
        && let Some(c) = parser_regex!(r"md5: (.*?), path: (/.+)").captures(s)
    {
        return Ok(Some(OldResult(c[1].into(), c[2].into(), Outcome::Skipped)));
    }
    if let Some(c) = parser_regex!(r"upload photo: (.*), md5: ([a-fA-F0-9]+) success").captures(s) {
        return Ok(Some(OldResult(c[2].into(), c[1].into(), Outcome::Uploaded)));
    }
    Ok(None)
}

#[derive(Default)]
struct Phones {
    items: Vec<Event>,
    ids: BTreeSet<String>,
    install: BTreeSet<String>,
    assets: HashMap<String, BTreeSet<String>>,
    harmony: HashMap<String, Value>,
    legacy: HashMap<String, BTreeSet<String>>,
    dest: HashMap<String, String>,
    root: String,
}
impl Phones {
    fn attach(
        self,
        audit: &mut Audit,
        events: &[Event],
        cancel: &AtomicBool,
    ) -> Result<Vec<Event>, String> {
        if self.ids.len() > 1 {
            return Err("手机日志包含多个设备 ID，请分别选择各手机的解密日志。".into());
        }
        if self.items.is_empty() {
            return Ok(vec![]);
        }
        let explicit = self.ids.first();
        let mut tasks: HashMap<&str, BTreeSet<(&str, &str)>> = HashMap::new();
        let mut paths: HashMap<&str, BTreeSet<&str>> = HashMap::new();
        for e in events {
            if !e.task.is_empty() {
                tasks
                    .entry(&e.task)
                    .or_default()
                    .insert((&e.device, &e.src));
            }
            if !e.src.is_empty() {
                paths.entry(&e.src).or_default().insert(&e.device);
            }
        }
        let mut votes = BTreeSet::new();
        let mut matched_paths = BTreeSet::new();
        let mut by_task = false;
        let mut items = self.items;
        for e in &mut items {
            check_cancel(cancel)?;
            if let Some(v) = self.harmony.get(&e.task) {
                if let Some(path) = v["path"].as_str() {
                    e.src = path.into()
                }
                e.root = text(&v["backup_root_path"]);
                e.digest = text(&v["hash"]);
            }
            if e.root.is_empty() {
                e.root = self.root.clone()
            }
            if e.src.is_empty() {
                let sources = if e.task.is_empty() {
                    self.legacy.get(&e.name)
                } else {
                    self.assets.get(&e.task)
                };
                if let Some(src) = sources.filter(|s| s.len() == 1).and_then(|s| s.first()) {
                    e.src = src.clone();
                    if e.task.is_empty() && e.outcome == Outcome::Skipped {
                        e.dst = self.dest.get(&e.name).cloned().unwrap_or_default()
                    }
                }
            }
            if let Some(&(dev, src)) = tasks
                .get(e.task.as_str())
                .filter(|s| s.len() == 1)
                .and_then(|s| s.first())
                && explicit.is_none_or(|id| id == dev)
                && dev != UNKNOWN
            {
                votes.insert(dev);
                by_task = true;
                if e.src.is_empty() || self.assets.contains_key(&e.task) {
                    e.src = src.to_owned()
                }
            } else if let Some(&dev) = paths
                .get(e.src.as_str())
                .filter(|s| s.len() == 1)
                .and_then(|s| s.first())
                && dev != UNKNOWN
            {
                votes.insert(dev);
                matched_paths.insert(e.src.clone());
            }
        }
        let device = if let Some(id) = explicit {
            id.as_str()
        } else if votes.len() == 1 && (by_task || matched_paths.len() >= 3) {
            votes.first().copied().unwrap_or(PHONE)
        } else {
            PHONE
        };
        if !events.is_empty() && !events.iter().any(|e| e.device == device) {
            audit
                .warnings
                .push("无法唯一关联两端设备，手机结果独立展示。".into())
        }
        audit.phone = device.into();
        for e in &mut items {
            e.device = device.into()
        }
        Ok(items)
    }
}

impl Parser {
    pub fn finish(mut self, cancel: &AtomicBool) -> Result<Audit, String> {
        let mut audit = self.audit;
        let mut events: Vec<Event> = vec![];
        let mut phones = Phones::default();
        let mut installs = BTreeSet::new();
        let mut pending: HashMap<(String, bool), Vec<usize>> = HashMap::new();
        let mut old_pending: HashMap<String, Vec<usize>> = HashMap::new();
        let mut aliases = HashMap::new();
        let (mut orphan, mut truncated) = (0, 0);
        // 轮转分卷按时间复原。相同时刻先读旧分卷，同一文件严格保留原始行序。
        let rotations: Vec<u32> = audit
            .files
            .iter()
            .map(|s| {
                capture(&s.name, parser_regex!(r"(?i)\.slog\.(\d+)"))
                    .parse()
                    .unwrap_or(0)
            })
            .collect();
        self.records.sort_by(|(a, _), (b, _)| {
            a.time
                .cmp(&b.time)
                .then_with(|| rotations[b.file].cmp(&rotations[a.file]))
        });
        for (at, record) in self.records {
            check_cancel(cancel)?;
            match record {
                Rpc(rid, upload, mut event) => {
                    event.at = at;
                    pending.entry((rid, upload)).or_default().push(events.len());
                    events.push(*event);
                }
                Aux(rid, path, eof) => {
                    if let Some(&[i]) = pending.get(&(rid, true)).map(Vec::as_slice) {
                        if !path.is_empty() {
                            events[i].video = path
                        }
                        if eof {
                            events[i].detail = "传输中断 unexpected EOF".into();
                            events[i].outcome = Outcome::Failed;
                        }
                    }
                }
                Reply(rid, upload, outcome, records, installation) => {
                    if !installation.is_empty() {
                        installs.insert(installation);
                    }
                    for v in &records {
                        let id = text(&v["picture_id"]);
                        let path = text(&v["picture_path"]);
                        if !id.is_empty() && !path.is_empty() {
                            audit.paths.insert(id, (path, text(&v["path"]), at.clone()));
                        }
                    }
                    // 复用请求 ID 时，只消费同接口唯一的未决请求。交错的候选全部保留为未确认。
                    let indices = pending.remove(&(rid, upload)).unwrap_or_default();
                    let &[index] = indices.as_slice() else {
                        orphan += 1;
                        continue;
                    };
                    let e = &mut events[index];
                    e.request = Some(std::mem::replace(&mut e.at, at));
                    e.outcome = outcome;
                    if let Some(r) = records.first() {
                        e.dst = text(&r["picture_path"]);
                        e.id = text(&r["picture_id"])
                    }
                    if upload && outcome == Outcome::Uploaded && e.dst.is_empty() {
                        e.outcome = Outcome::Pending;
                        e.detail = "未返回落点".into()
                    }
                    if outcome == Outcome::Pending {
                        e.detail = "查重未命中，未见后续成功".into()
                    }
                    if outcome == Outcome::Failed && e.detail.is_empty() {
                        e.detail = if upload {
                            "上传接口失败"
                        } else {
                            "查重接口失败"
                        }
                        .into()
                    }
                }
                Config(dev, model, v) => {
                    audit.models.insert(dev.clone(), model);
                    audit.configs.entry(dev).or_default().push(super::Config {
                        root: text(&v["backup_root_path"]),
                        dedup: text(&v["filter_duplicate"]),
                        sources: v["backup_source"]
                            .as_array()
                            .map(|a| a.iter().map(text).collect::<Vec<_>>().join(", "))
                            .unwrap_or_default(),
                        at,
                    });
                }
                Check(ids, cut) => {
                    truncated += usize::from(cut);
                    for id in ids {
                        audit.checks.entry(id).or_default().push(at.clone())
                    }
                }
                Remove(path) => {
                    audit.removed.insert(path, at);
                }
                Old(model, mut e) => {
                    e.at = at;
                    audit.models.insert(e.device.clone(), model);
                    old_pending
                        .entry(e.digest.clone())
                        .or_default()
                        .push(events.len());
                    events.push(*e)
                }
                OldMatch(hash, src, dst) => {
                    aliases.insert((hash, dst), src);
                }
                OldResult(hash, dst, outcome) => {
                    let Some(indices) = old_pending.get(&hash) else {
                        continue;
                    };
                    let candidates: Vec<_> = indices
                        .iter()
                        .rev()
                        .copied()
                        .filter(|&i| {
                            events[i].outcome == Outcome::Pending
                                && (outcome == Outcome::Skipped || under(&dst, &events[i].root))
                        })
                        .collect();
                    let exact: Vec<_> = candidates
                        .iter()
                        .copied()
                        .filter(|&i| {
                            let e = &events[i];
                            let relative = dst
                                .strip_prefix(e.root.trim_end_matches('/'))
                                .unwrap_or(&dst);
                            relative == e.src
                                || outcome == Outcome::Skipped
                                    && (dst.ends_with(&e.src)
                                        || aliases.get(&(hash.clone(), relative.into()))
                                            == Some(&e.src))
                        })
                        .collect();
                    let matches = if exact.is_empty() { candidates } else { exact };
                    if let Some(&i) = matches.first()
                        && matches.iter().all(|&j| {
                            events[j].device == events[i].device && events[j].src == events[i].src
                        })
                    {
                        let e = &mut events[i];
                        e.request = Some(std::mem::replace(&mut e.at, at));
                        e.dst = dst;
                        e.outcome = outcome;
                    } else {
                        orphan += 1
                    }
                }
                Mobile(mut e, install) => {
                    if !install.is_empty() {
                        phones.install.insert(install);
                    }
                    e.phone = true;
                    e.at = at;
                    phones.items.push(*e)
                }
                Device(id) => {
                    phones.ids.insert(id);
                }
                Asset(task, id) => {
                    phones.assets.entry(task).or_default().insert(id);
                }
                Harmony(v) => {
                    let id = text(&v["device_id"]);
                    if !id.is_empty() {
                        phones.ids.insert(id);
                    }
                    let task = text(&v["uuid"]);
                    if !task.is_empty() {
                        phones.harmony.insert(task, v);
                    }
                }
                LegacyPath(path) => {
                    phones
                        .legacy
                        .entry(leaf(&path).into())
                        .or_default()
                        .insert(path);
                }
                LegacyDest(name, path) => {
                    phones.dest.insert(name, path);
                }
                Root(root) => phones.root = root,
                Stat(k, v) => {
                    audit.stats.insert(k, (v, at));
                }
            }
        }
        if installs.len() > 1
            || phones.install.len() > 1
            || !phones.install.is_empty() && !installs.is_empty() && phones.install != installs
        {
            return Err("相册服务安装标识不一致，请分别核对各设备日志。".into());
        }
        if orphan > 0 {
            audit
                .warnings
                .push(format!("{orphan} 条响应缺少唯一请求，未归属到设备。"))
        }
        if self.bad > 0 {
            audit
                .warnings
                .push(format!("{} 行记录不完整或无法解析。", self.bad))
        }
        if truncated > 0 {
            audit
                .warnings
                .push(format!("{truncated} 批文件检查被截断，仅统计完整 ID。"))
        }
        let phone = phones.attach(&mut audit, &events, cancel)?;
        events.extend(phone);
        events.sort_by(|a, b| a.at.time.cmp(&b.at.time));
        for e in events {
            audit.preferred = e.device.clone();
            audit.devices.entry(e.device.clone()).or_default().push(e)
        }
        if !audit.phone.is_empty() {
            audit.preferred = audit.phone.clone()
        }
        if !audit.checks.is_empty() && audit.devices.len() != 1 {
            audit.devices.insert(CHECKS.into(), vec![]);
            if audit.preferred.is_empty() {
                audit.preferred = CHECKS.into()
            }
        }
        if audit.devices.is_empty() {
            return Err(format!(
                "未找到可核对的相册备份结果，请检查日志时间和解密状态。{}",
                audit.warnings.join(" ")
            ));
        }
        Ok(audit)
    }
}
