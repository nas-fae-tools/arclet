use super::*;
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Filter {
    pub(super) device: String,
    start: String,
    end: String,
    keyword: String,
    target: String,
    expected: Option<u64>,
    kind: String,
}
impl Filter {
    fn includes(&self, t: &str) -> bool {
        let date = t.get(..10).unwrap_or("");
        (self.start.is_empty() || date >= self.start.as_str())
            && (self.end.is_empty() || date <= self.end.as_str())
    }
    fn validate(&mut self) -> Result<(), String> {
        for d in [&self.start, &self.end] {
            if !d.is_empty()
                && time::Date::parse(d, time::macros::format_description!("[year]-[month]-[day]"))
                    .is_err()
            {
                return Err("请输入有效的处理日期。".into());
            }
        }
        if !self.end.is_empty() && self.start > self.end {
            return Err("开始日期不能晚于结束日期。".into());
        }
        self.target = self.target.trim().to_owned();
        self.keyword = self.keyword.trim().to_owned();
        if !self.target.is_empty() && !self.target.starts_with('/') {
            return Err("对照目录应填写以 / 开头的 NAS 绝对路径。".into());
        }
        Ok(())
    }
}
#[derive(Serialize)]
pub(super) struct Row {
    pub name: String,
    pub src: String,
    pub dst: String,
    pub root: String,
    pub video: String,
    pub pair: String,
    pub id: String,
    pub size: u64,
    pub digest: String,
    pub status: &'static str,
    pub kind: &'static str,
    pub group: usize,
    pub time: String,
    pub flags: Vec<String>,
    pub scope: &'static str,
    pub compare: &'static str,
    pub history: Vec<String>,
    pub skipped: bool,
    pub removed: Option<Evidence>,
    pub events: Vec<usize>,
    pub archive_month: String,
}
impl Row {
    pub fn source_dir(&self) -> &str {
        if self.src.starts_with('/') {
            parent(&self.src)
        } else if self.src.contains("://") {
            "媒体 URI"
        } else {
            "资源标识或未知"
        }
    }
    pub fn matches(&self, tab: usize) -> bool {
        match tab {
            0 => true,
            4 => !self.flags.is_empty(),
            5 => self.group == 2 && self.scope == "其他目录",
            6 => self.skipped,
            7 => self.removed.is_some(),
            _ => self.group == tab,
        }
    }
    fn fields(&self) -> impl Iterator<Item = &str> {
        [&self.name, &self.src, &self.dst, &self.video, &self.id]
            .into_iter()
            .map(String::as_str)
            .chain([self.status])
            .chain(self.flags.iter().map(String::as_str))
            .chain(self.history.iter().map(String::as_str))
    }
}
fn media(name: &str, pair: &str) -> &'static str {
    if !pair.is_empty() {
        return "动态照片";
    }
    match name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "mp4" | "mov" | "avi" | "m4v" | "3gp" | "mkv" | "wmv" | "webm" | "flv" | "mts" | "mpg"
        | "mpeg" => "视频",
        "jpeg" | "jpg" | "png" | "gif" | "heic" | "heif" | "webp" | "bmp" | "tif" | "tiff"
        | "dng" | "arw" | "raw" | "avif" | "nef" | "cr2" | "cr3" | "orf" | "jpe" => "图片",
        _ => "其他",
    }
}
#[derive(Serialize)]
pub(super) struct Table {
    pub name: &'static str,
    pub headers: Vec<&'static str>,
    pub rows: Vec<Vec<String>>,
}
// 只保留当前明细或汇总表的一份索引。切换案例、设备或统计范围时随 Report 释放。
#[derive(Default)]
struct PageIndex {
    table: Option<usize>,
    text: Vec<String>,
    matches: Option<(usize, String, Vec<usize>)>,
}

impl PageIndex {
    fn contains<'a>(
        &mut self,
        i: usize,
        fields: impl Iterator<Item = &'a str>,
        query: &str,
    ) -> bool {
        if query.is_empty() {
            return true;
        }
        if query.contains(char::MIN) {
            return fields
                .into_iter()
                .any(|field| field.to_lowercase().contains(query));
        }
        // 分隔符避免跨字段误命中。按需建立小写文本，取消的查询也能复用已处理的行。
        if self.text.len() <= i {
            self.text.resize_with(i + 1, String::new);
        }
        let text = &mut self.text[i];
        if text.is_empty() {
            for field in fields {
                text.push_str(field);
                text.push(char::MIN);
            }
            if text.is_ascii() {
                text.make_ascii_lowercase();
            } else {
                *text = text.to_lowercase();
            }
        }
        text.contains(query)
    }
}

pub(super) struct Report {
    index: PageIndex,
    pub device: String,
    pub label: String,
    pub rows: Vec<Row>,
    pub counts: [usize; 8],
    pub tables: Vec<Table>,
    pub notes: Vec<String>,
    pub coverage: String,
    pub(super) filter: Filter,
}
impl Audit {
    pub fn reference(&self, at: &Evidence) -> String {
        format!("{}:{}", self.files[at.file].name, at.line)
    }
    fn label(&self, id: &str) -> String {
        if let Some(model) = self.models.get(id).filter(|s| !s.is_empty() && *s != id) {
            let suffix: String = id
                .chars()
                .skip(id.chars().count().saturating_sub(8))
                .collect();
            format!("{model} · {suffix}")
        } else {
            id.to_owned()
        }
    }
    fn row(&self, all: &[Event], events: Vec<usize>, target: &str, default_root: &str) -> Row {
        let iter = || events.iter().map(|&i| &all[i]);
        let x = iter()
            .max_by_key(|v| {
                (
                    match v.outcome {
                        Outcome::Uploaded => 3,
                        Outcome::Skipped => 2,
                        Outcome::Failed => 1,
                        Outcome::Pending => 0,
                    },
                    !v.dst.is_empty(),
                    !v.phone,
                    &v.at.time,
                )
            })
            .unwrap();
        let up = iter().rev().find(|e| e.outcome == Outcome::Uploaded);
        let skip = iter().find(|e| e.outcome == Outcome::Skipped);
        let success = iter()
            .rev()
            .find(|e| matches!(e.outcome, Outcome::Uploaded | Outcome::Skipped));
        let fail = iter().rev().find(|e| e.outcome == Outcome::Failed);
        let later_fail = fail.is_some_and(|f| success.is_none_or(|s| f.at.time > s.at.time));
        let removed = [&x.dst, &x.video]
            .into_iter()
            .filter(|p| !p.is_empty())
            .filter_map(|p| self.removed.get(p))
            .filter(|a| !x.at.time.is_empty() && a.time > x.at.time)
            .max_by_key(|a| &a.time)
            .cloned();
        let root = if !target.is_empty() {
            target
        } else {
            iter()
                .rev()
                .find(|e| !e.root.is_empty())
                .map_or(default_root, |e| &e.root)
        };
        let mut flags: Vec<String> = vec![];
        let group = if up.is_some() {
            1
        } else if skip.is_some() && !later_fail {
            2
        } else {
            3
        };
        let status = if let Some(upload) = up {
            if removed.is_some() {
                "上传后移除"
            } else if skip.is_some_and(|s| s.at.time < upload.at.time) {
                "先跳过后上传"
            } else if skip.is_some() {
                "上传后又命中"
            } else if iter().any(|e| e.outcome == Outcome::Failed && e.at.time < upload.at.time) {
                "重试成功"
            } else {
                "已上传"
            }
        } else if group == 2 {
            "已备份跳过"
        } else if skip.is_some() {
            "补传失败"
        } else if fail.is_some() {
            "上传或查重失败"
        } else {
            "未见最终结果"
        };
        if removed.is_some() {
            flags.push("主文件或配套视频有后续移除记录".into())
        }
        if later_fail && let Some(f) = fail {
            flags.push(if f.detail.is_empty() {
                "后续失败".into()
            } else {
                f.detail.clone()
            })
        }
        if success.is_none() && fail.is_none() {
            flags.push(if x.detail.is_empty() {
                "无可核实完成记录".into()
            } else {
                x.detail.clone()
            })
        }
        if x.dst.is_empty() {
            flags.push("无 NAS 实际路径".into())
        }
        if up.is_some() && !iter().any(|v| !v.phone && v.outcome == Outcome::Uploaded) {
            flags.push("仅手机端上传记录".into())
        }
        if let Some(last) = iter().next_back()
            && last.outcome == Outcome::Pending
            && last.at.time > x.at.time
            && last.phone == x.phone
        {
            flags.push("后续检查未见结果".into())
        }
        let pair = iter()
            .rev()
            .find(|v| !v.pair.is_empty())
            .map_or("", |e| e.pair.as_str());
        if !pair.is_empty() && x.video.is_empty() {
            flags.push("动态照片配套视频待核实".into())
        }
        let digest = iter()
            .rev()
            .find(|e| !e.digest.is_empty())
            .map_or("", |e| &e.digest);
        if iter().any(|e| !e.digest.is_empty() && e.digest != digest) {
            flags.push("同路径有多个版本".into())
        }
        let history: Vec<_> = iter()
            .filter(|v| v.outcome == Outcome::Skipped && !v.dst.is_empty())
            .map(|v| v.dst.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if history.len() > 1 {
            flags.push("命中过多个路径".into())
        }
        let scope = if root.is_empty() || x.dst.is_empty() {
            "未知"
        } else if under(&x.dst, root) {
            "目标内"
        } else {
            "其他目录"
        };
        let compare = if scope == "其他目录" {
            flags.push(
                if up.is_some() {
                    "上传到其他目录"
                } else {
                    "目标外已有文件"
                }
                .into(),
            );
            "目标根目录外"
        } else if scope == "目标内" && x.src.starts_with('/') {
            if parent(
                x.dst
                    .strip_prefix(root.trim_end_matches('/'))
                    .unwrap_or_default(),
            ) == parent(&x.src)
            {
                "相对子目录相同"
            } else {
                if group == 2 {
                    flags.push("查重命中不同子目录".into())
                }
                "根内不同子目录"
            }
        } else {
            if group == 2 && root.is_empty() {
                flags.push("目标目录未知".into())
            }
            "无法比较"
        };
        let archive_month = parser_regex!(r"/((?:19|20)\d{2})/(0[1-9]|1[0-2])/")
            .captures(&x.dst)
            .map(|c| format!("{}-{}", &c[1], &c[2]))
            .unwrap_or_default();
        Row {
            name: x.name.clone(),
            src: x.src.clone(),
            dst: x.dst.clone(),
            root: root.to_owned(),
            id: x.id.clone(),
            video: x.video.clone(),
            pair: pair.into(),
            digest: digest.into(),
            size: x.size,
            status,
            group,
            flags,
            scope,
            compare,
            history,
            skipped: skip.is_some(),
            removed,
            kind: media(&x.name, pair),
            time: iter()
                .rev()
                .find(|e| e.outcome == x.outcome)
                .unwrap()
                .at
                .time
                .clone(),
            events,
            archive_month,
        }
    }
    pub fn report(&self, mut filter: Filter, cancel: &AtomicBool) -> Result<Report, String> {
        filter.validate()?;
        if filter.device.is_empty() {
            filter.device = self.preferred.clone()
        }
        let device = &filter.device;
        let events = self.devices.get(device).ok_or("未找到设备，请重新核对。")?;
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut roots = BTreeMap::new();
        let keyword = filter.keyword.to_lowercase();
        for (i, e) in events.iter().enumerate() {
            check_cancel(cancel)?;
            if !e.root.is_empty() {
                *roots.entry(e.root.as_str()).or_insert(0usize) += 1
            }
            if filter.includes(&e.at.time)
                && (keyword.is_empty()
                    || [&e.name, &e.src, &e.id]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&keyword)))
            {
                groups.entry(e.key()).or_default().push(i)
            }
        }
        let default_root = roots
            .into_iter()
            .max_by_key(|v| v.1)
            .map(|v| v.0)
            .or_else(|| self.configs.get(device)?.last().map(|v| v.root.as_str()))
            .unwrap_or_default();
        let mut rows = vec![];
        let mut counts = [0; 8];
        let mut times = BTreeSet::new();
        for indices in groups.into_values() {
            check_cancel(cancel)?;
            let row = self.row(events, indices, &filter.target, default_root);
            if !filter.kind.is_empty() && filter.kind != row.kind {
                continue;
            }
            for (i, n) in counts.iter_mut().enumerate() {
                *n += usize::from(row.matches(i))
            }
            for &i in &row.events {
                times.insert(events[i].at.time.as_str());
            }
            rows.push(row)
        }
        rows.sort_by(|a, b| b.time.cmp(&a.time));
        let mut tables = vec![];
        for name in ["目录汇总", "NAS目录", "月份汇总", "归档月份"] {
            tables.push(group_table(name, &rows, cancel)?)
        }
        let mut checks = Table {
            name: "文件检查",
            headers: vec![
                "图片 ID",
                "NAS 实际路径",
                "手机来源",
                "首次检查",
                "末次检查",
                "批次",
                "检查证据",
                "路径证据",
            ],
            rows: vec![],
        };
        if self.devices.len() == 1 || device == CHECKS {
            for (id, items) in &self.checks {
                check_cancel(cancel)?;
                let selected: Vec<_> = items.iter().filter(|v| filter.includes(&v.time)).collect();
                let Some(first) = selected.first() else {
                    continue;
                };
                let last = selected.last().unwrap();
                let (path, src, reference) = self
                    .paths
                    .get(id)
                    .map(|(p, s, a)| (p.clone(), s.clone(), self.reference(a)))
                    .unwrap_or_default();
                if !keyword.is_empty()
                    && ![id, &path, &src]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&keyword))
                {
                    continue;
                }
                times.insert(&first.time);
                times.insert(&last.time);
                checks.rows.push(vec![
                    id.clone(),
                    path,
                    src,
                    first.time.clone(),
                    last.time.clone(),
                    selected.len().to_string(),
                    self.reference(first),
                    reference,
                ]);
            }
        }
        let mut notes = vec![format!(
            "处理 {} 项，已上传 {} 项，仅跳过 {} 项，未确认 {} 项。",
            counts[0], counts[1], counts[2], counts[3]
        )];
        if !filter.start.is_empty() || !filter.end.is_empty() {
            notes.push(format!(
                "处理日期 {} 至 {}。",
                if filter.start.is_empty() {
                    "不限"
                } else {
                    &filter.start
                },
                if filter.end.is_empty() {
                    "不限"
                } else {
                    &filter.end
                }
            ));
        }
        for (label, value) in [
            ("手机来源或文件名", &filter.keyword),
            ("文件类型", &filter.kind),
            ("NAS 对照目录", &filter.target),
        ] {
            if !value.is_empty() {
                notes.push(format!("{label}：{value}"))
            }
        }
        if counts[4] > 0 {
            notes.push(format!(
                "{} 项需核查，其中 {} 项在目标目录外跳过，{} 项有后续移除记录。",
                counts[4], counts[5], counts[7]
            ))
        }
        if counts[3] > 0 {
            notes.push("未确认项包含失败或缺少结果的记录，请在「未确认」中查看处理记录。".into());
        }
        let missing_video = rows
            .iter()
            .filter(|row| row.kind == "动态照片" && row.video.is_empty())
            .count();
        if missing_video > 0 {
            notes.push(format!("{missing_video} 项动态照片未记录配套视频路径。"))
        }
        if let Some(n) = filter.expected {
            notes.push(format!(
                "手机预期 {n} 项，预期与可见数差 {} 项。差额不能直接认定为丢失。",
                i128::from(n) - counts[0] as i128
            ))
        }
        if device == &self.phone {
            for (k, (v, at)) in &self.stats {
                notes.push(format!(
                    "手机全日志末次{k} {} {v}（{}）",
                    at.time,
                    self.reference(at)
                ))
            }
        }
        if !checks.rows.is_empty() {
            notes.push(format!(
                "文件检查包含 {} 个 ID，仅证明检查时存在，无法确认手机删除。",
                checks.rows.len()
            ))
        }
        notes.extend(self.warnings.clone());
        notes.push(
            "按设备和手机来源去重。日志无法确认未入队文件或 NAS 当前库存，请保留原件。".into(),
        );
        tables.push(checks);
        tables.push(Table {
            name: "配置记录",
            headers: vec!["记录时间", "目标目录", "过滤重复", "手机选择范围", "证据"],
            rows: self
                .configs
                .get(device)
                .into_iter()
                .flatten()
                .map(|v| {
                    vec![
                        v.at.time.clone(),
                        v.root.clone(),
                        v.dedup.clone(),
                        v.sources.clone(),
                        self.reference(&v.at),
                    ]
                })
                .collect(),
        });
        tables.push(Table {
            name: "日志来源",
            headers: vec!["日志分卷", "行数", "首次相关记录", "最后相关记录"],
            rows: self
                .files
                .iter()
                .map(|v| {
                    vec![
                        v.name.clone(),
                        v.lines.to_string(),
                        v.start.clone(),
                        v.end.clone(),
                    ]
                })
                .collect(),
        });
        times.remove("");
        let coverage = if let (Some(a), Some(b)) = (times.first(), times.last()) {
            format!("{a} 至 {b}")
        } else {
            "无时间记录".into()
        };
        Ok(Report {
            index: PageIndex::default(),
            device: device.clone(),
            label: self.label(device),
            rows,
            counts,
            notes,
            coverage,
            tables,
            filter,
        })
    }
}

fn group_table(name: &'static str, rows: &[Row], cancel: &AtomicBool) -> Result<Table, String> {
    let mut groups = BTreeMap::new();
    for row in rows {
        check_cancel(cancel)?;
        let keys = match name {
            "目录汇总" => vec![row.source_dir(), parent(&row.dst)],
            "NAS目录" => vec![parent(&row.dst)],
            "月份汇总" => vec![row.time.get(..7).unwrap_or_default()],
            _ => vec![row.archive_month.as_str()],
        };
        let (counts, paths) = groups
            .entry(keys)
            .or_insert_with(|| ([0usize; 12], BTreeSet::new()));
        for (j, n) in counts.iter_mut().take(8).enumerate() {
            *n += usize::from(row.matches(j))
        }
        counts[8] += usize::from(row.kind == "图片");
        counts[9] += usize::from(row.kind == "视频");
        counts[10] += usize::from(row.kind == "动态照片");
        counts[11] += usize::from(row.group == 2 && row.compare == "根内不同子目录");
        if !row.dst.is_empty() {
            paths.insert(&row.dst);
        }
    }
    let mut headers = match name {
        "目录汇总" => vec!["手机目录", "NAS 目录"],
        "NAS目录" => vec!["NAS 目录"],
        "月份汇总" => vec!["处理月份"],
        _ => vec!["归档月份"],
    };
    headers.extend([
        "项目数",
        "已上传",
        "仅跳过",
        "未确认",
        "需核查",
        "目标外跳过",
        "曾被跳过",
        "后续移除",
        "图片",
        "视频",
        "动态照片",
        "根内跨目录跳过",
        "不同主路径数",
    ]);
    let rows = groups
        .into_iter()
        .map(|(keys, (counts, paths))| {
            let mut line: Vec<_> = keys
                .iter()
                .map(|&v| {
                    if v.is_empty() {
                        "未记录".to_owned()
                    } else {
                        v.to_owned()
                    }
                })
                .collect();
            line.extend(counts.map(|n| n.to_string()));
            line.push(paths.len().to_string());
            line
        })
        .collect();
    Ok(Table {
        name,
        headers,
        rows,
    })
}
impl Report {
    pub fn summary(&self, a: &Audit, inputs: &[Input]) -> Value {
        let devices: Vec<_> = a
            .devices
            .keys()
            .map(|id| json!({"id":id,"label":a.label(id)}))
            .collect();
        let tables: Vec<_> = self
            .tables
            .iter()
            .filter(|t| !t.rows.is_empty())
            .map(|t| t.name)
            .collect();
        let sources: Vec<_> = inputs
            .iter()
            .map(|i| {
                json!({
                    "id":i.task, "phone":i.phone,
                    "name":i.path.file_name().unwrap_or_default().to_string_lossy()
                })
            })
            .collect();
        let linked = a
            .devices
            .get(&a.phone)
            .is_some_and(|events| events.iter().any(|e| !e.phone));
        json!({
            "linked":linked,
            "label":self.label, "devices":devices, "inputs":sources, "counts":self.counts,
            "notes":self.notes, "filter":self.filter, "coverage":self.coverage, "tables":tables
        })
    }
    pub fn page(&mut self, args: &Value, cancel: &AtomicBool) -> Result<Value, String> {
        check_cancel(cancel)?;
        let query = args["query"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let offset = args["offset"].as_u64().unwrap_or_default() as usize;
        let tab = args["tab"].as_u64().unwrap_or_default() as usize;
        let table = self.tables.iter().position(|t| args["page"] == t.name);
        if self.index.table != table {
            self.index = PageIndex {
                table,
                ..Default::default()
            };
        }
        let table = table.map(|i| &self.tables[i]);
        let len = table.map_or(self.rows.len(), |t| t.rows.len());
        let mut total = len;
        let mut indices = Vec::new();
        if query.is_empty() && (table.is_some() || tab == 0) {
            indices.extend((offset..len).take(60));
        } else {
            if !self
                .index
                .matches
                .as_ref()
                .is_some_and(|(t, q, _)| *t == tab && *q == query)
            {
                let mut found = Vec::new();
                for i in 0..len {
                    check_cancel(cancel)?;
                    let matched = if let Some(table) = table {
                        self.index
                            .contains(i, table.rows[i].iter().map(String::as_str), &query)
                    } else {
                        let row = &self.rows[i];
                        row.matches(tab) && self.index.contains(i, row.fields(), &query)
                    };
                    if matched {
                        found.push(i);
                    }
                }
                self.index.matches = Some((tab, query, found));
            }
            let (_, _, found) = self.index.matches.as_ref().unwrap();
            total = found.len();
            indices.extend(found.iter().skip(offset).take(60).copied());
        }
        let mut list = Vec::with_capacity(indices.len());
        if let Some(table) = table {
            for i in indices {
                list.push(json!(table.rows[i]));
            }
            return Ok(json!({"rows":list,"total":total,"headers":table.headers}));
        }
        for i in indices {
            let r = &self.rows[i];
            let status = if r.matches(5) {
                "目标外跳过"
            } else if r.flags.iter().any(|s| s.contains("配套视频待核实")) {
                "配套视频待核实"
            } else {
                r.status
            };
            list.push(json!({
                "index":i, "name":r.name, "kind":r.kind, "status":status,
                "group":r.group, "review":!r.flags.is_empty(), "path":r.dst,
                "reason":r.flags.first(), "time":r.time
            }))
        }
        Ok(json!({"rows":list,"total":total}))
    }
    pub fn detail(&self, audit: &Audit, args: &Value) -> Result<Value, String> {
        let row = args["index"]
            .as_u64()
            .and_then(|i| self.rows.get(i as usize))
            .ok_or("请重新选择文件。")?;
        let mut timeline = vec![];
        let mut add = |at: &Evidence, status: &str, phone: bool| {
            timeline.push(
                json!({"at":at,"source":audit.files[at.file].name,"status":status,"phone":phone}),
            )
        };
        for &i in &row.events {
            let e = &audit.devices[&self.device][i];
            if let Some(at) = &e.request {
                add(at, "发起请求", false)
            }
            let status = match e.outcome {
                Outcome::Uploaded => "上传成功",
                Outcome::Skipped => "已备份跳过",
                Outcome::Failed => "上传或查重失败",
                Outcome::Pending => "未见最终结果",
            };
            let label = if e.detail.is_empty() {
                status.to_owned()
            } else {
                format!("{status} · {}", e.detail)
            };
            add(&e.at, &label, e.phone);
        }
        if let Some(at) = &row.removed {
            add(at, "后续移除记录", false)
        }
        timeline.sort_by(|a, b| a["at"]["time"].as_str().cmp(&b["at"]["time"].as_str()));
        Ok(json!({"row":row,"timeline":timeline}))
    }
}
