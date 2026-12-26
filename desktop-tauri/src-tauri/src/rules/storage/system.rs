//! 系统盘快照与历史记录分开保存。只有能对应当前系统盘的证据才进入摘要。
use crate::{
    analyzer::{self, Evidence, Scan},
    rules::Keyword,
    structured::{self, Logs, Structured},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Default)]
pub(crate) struct System {
    pub disks: BTreeMap<String, Disk>,
    pub samples: BTreeMap<i128, Sample>,
}
#[derive(Default)]
pub(crate) struct Disk {
    pub models: BTreeSet<String>,
    pub alerts: BTreeMap<&'static str, (usize, Target)>,
    events: BTreeMap<(&'static str, i128, String), Evidence>,
}
pub(crate) enum Target {
    Rule(usize),
    Finding(usize),
}

// 等归并、盘位识别完成再绑定本次报告的实际诊断。跨日志转录可能已并入另一分类的同一规则。
pub(in crate::rules) fn link_diagnostics(data: &mut Structured, scan: &mut Scan) {
    for group in data.layout.iter().filter(|g| g.system) {
        let Some(disk) = data.storage.system.disks.get_mut(&group.device) else {
            continue;
        };
        let mut by_kind: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for ((kind, _, _), hit) in std::mem::take(&mut disk.events).into_iter().rev() {
            by_kind.entry(kind).or_default().push(hit);
        }
        for (kind, hits) in by_kind {
            let count = hits.len();
            let (term, title) = match kind {
                "CQE 恢复" => ("running CQE recovery", "eMMC存储控制器触发CQE恢复"),
                "文件系统恢复" => ("recovery complete", "系统分区文件系统恢复"),
                "文件系统错误" => ("EXT4-fs", "系统盘文件系统错误"),
                "I/O 错误" => ("I/O error", "系统盘读写错误"),
                "CRC 错误" => ("CRC", "系统盘 CRC 错误"),
                _ => ("timeout", "系统盘通信超时"),
            };
            let lines: BTreeSet<_> = hits.iter().map(|hit| hit.line.as_ref()).collect();
            let needle = term.to_ascii_lowercase();
            let matches_line = |hit: &Evidence| lines.contains(hit.line.as_ref());
            let matched = scan.rules.iter().position(|r| {
                if !matches!(r.rule.category.as_str(), "内核服务" | "系统日志") {
                    return false;
                }
                let keyword = &r.rule.keyword;
                if !keyword.term.to_ascii_lowercase().contains(&needle) {
                    return false;
                }
                // 归并后原规则可能只保留其中一个来源，另一个来源的证据可在分组首末条中定位。
                r.matches.iter().any(matches_line)
                    || r.grouped
                        && data.storage.groups.iter().any(|group| {
                            group.category == r.rule.category
                                && group.term == keyword.term
                                && group.title == keyword.result
                                && (matches_line(&group.first) || matches_line(&group.last))
                        })
            });
            let target = if let Some(index) = matched {
                Target::Rule(index)
            } else if let Some((index, _)) = data
                .storage
                .findings
                .iter()
                .enumerate()
                .filter(|(_, f)| !f.state && lines.contains(f.evidence.line.as_ref()))
                .max_by_key(|(_, f)| f.at)
            {
                Target::Finding(index)
            } else {
                // 缺少对应规则时把采集到的证据交给统一的诊断渲染，恢复记录仅作普通提示。
                let keyword = Keyword {
                    term: term.into(),
                    result: title.into(),
                    ..Keyword::default()
                };
                scan.rules
                    .push(analyzer::diagnostic_result("内核服务", keyword, hits));
                Target::Rule(scan.rules.len() - 1)
            };
            disk.alerts.insert(kind, (count, target));
        }
    }
}
#[derive(Default)]
pub(crate) struct Sample {
    pub time: String,
    pub serial: String,
    pub made: String,
    pub codes: BTreeMap<&'static str, String>,
    pub source: String,
    pub line: String,
}

pub(crate) const LABELS: [&str; 3] = ["A 类已用", "B 类已用", "预警状态"];
pub(crate) fn reading(label: &str, raw: &str) -> (String, &'static str) {
    if raw.is_empty() {
        return ("未采集".into(), "");
    }
    if raw == "记录不一致" {
        return (raw.into(), "storage-note");
    }
    let code = u8::from_str_radix(raw.get(2..).unwrap_or_default(), 16).unwrap_or_default();
    if label == LABELS[2] {
        return match code {
            1 => ("正常".into(), "okraw"),
            2 => ("预警".into(), "storage-note"),
            3 => ("紧急".into(), "bad"),
            _ => ("未知".into(), ""),
        };
    }
    match code {
        1..=10 => (
            format!("{}–{}%", (code - 1) * 10, code * 10),
            match code {
                1..=5 => "okraw",
                6..=8 => "life-watch",
                _ => "storage-note",
            },
        ),
        11 => ("已超过预计寿命".into(), "bad"),
        _ => ("未知".into(), ""),
    }
}
impl Sample {
    fn parse(time: String, source: String, field: impl Fn(&str) -> String) -> Self {
        let mut codes = BTreeMap::new();
        for (key, label) in [("chip_a", LABELS[0]), ("chip_b", LABELS[1])] {
            let value = field(key);
            if crate::parser_regex!(r"^0[xX][0-9a-fA-F]{1,2}$").is_match(&value) {
                codes.insert(label, value);
            }
        }
        Self {
            time,
            source,
            codes,
            serial: field("emmc_sn"),
            made: field("production_time"),
            ..Self::default()
        }
    }
}
impl System {
    pub(super) fn service(&mut self, logs: &Logs<'_>, path: &Path, n: usize, line: &str) {
        if !line.contains("[EMMCRemainingLifeTask]")
            || !line.contains("EventId:remaining_life_of_emmc ")
        {
            return;
        }
        let Some((fields, _)) = line
            .split_once("Attr:map[")
            .and_then(|(_, tail)| tail.split_once(']'))
        else {
            return;
        };
        let time = structured::timestamp(line);
        let at = structured::time_key(&time);
        let mut sample = Sample::parse(time, format!("{}:{n}", logs.evidence_path(path)), |name| {
            fields
                .split_whitespace()
                .filter_map(|pair| pair.split_once(':'))
                .find(|(k, _)| *k == name)
                .map_or(String::new(), |(_, v)| v.to_owned())
        });
        if at > 0 && !sample.codes.is_empty() {
            sample.line = line.into();
            self.samples.insert(at, sample);
        }
    }
    pub(super) fn fallback(
        &mut self,
        logs: &Logs<'_>,
        root: &Path,
        warnings: &mut Vec<String>,
    ) -> Result<(), String> {
        // tracking.db 是待上报缓存，同一采样的入库时间可能稍晚，不能重复计数。
        if !self.samples.is_empty() {
            return Ok(());
        }
        let Some(path) = logs.primary_paths().find(|p| {
            structured::source_name_is(p, "tracking.db")
                && p.parent().is_some_and(|dir| {
                    dir.parent() == Some(root)
                        && dir
                            .file_name()
                            .is_some_and(|n| n.eq_ignore_ascii_case("log_serv"))
                })
        }) else {
            return Ok(());
        };
        let rows = match super::database::read_tracking(logs, path, warnings) {
            Ok(rows) => rows,
            Err(e) => {
                crate::analyzer::check_cancel(logs.cancel)?;
                warnings.push(format!(
                    "无法读取 tracking.db 中的 eMMC 寿命记录：{e}。请核对采集文件。"
                ));
                return Ok(());
            }
        };
        for (id, ts, fields) in rows {
            crate::analyzer::check_cancel(logs.cancel)?;
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&fields) else {
                continue;
            };
            let Ok(ms) = ts.parse::<i64>() else { continue };
            if ts.len() != 13 || ms <= 0 {
                continue;
            }
            let sample = Sample::parse(
                super::database::human_time(&ts),
                format!("{} · report_dbs #{id}", logs.evidence_path(path)),
                |k| value[k].as_str().unwrap_or_default().into(),
            );
            if !sample.codes.is_empty() {
                self.samples.insert(i128::from(ms) * 1_000_000, sample);
            }
        }
        Ok(())
    }
}

// 控制器编号不能直接当作块设备号。每次启动都从内核枚举重新建立绑定。
#[derive(Default)]
pub(super) struct Controllers(BTreeMap<String, String>);
impl Controllers {
    pub(super) fn observe(
        &mut self,
        system: &mut System,
        at: i128,
        evidence: impl FnOnce() -> Evidence,
        line: &str,
    ) {
        if line.contains("Linux version ") {
            self.0.clear();
        }
        if !line.contains("mmc") {
            return;
        }
        if let Some(c) =
            crate::parser_regex!(r"\b(mmcblk\d+): (mmc\d+):[0-9a-fA-F]+\s+(\S+)\s+[0-9.]+ [GM]iB")
                .captures(line)
        {
            self.0.insert(c[2].into(), c[1].into());
            system
                .disks
                .entry(c[1].into())
                .or_default()
                .models
                .insert(c[3].into());
            return;
        }
        let kind = if line.contains("running CQE recovery") {
            "CQE 恢复"
        } else if line.contains("EXT4-fs") && line.contains("recovery complete") {
            "文件系统恢复"
        } else if line.contains("I/O error") {
            "I/O 错误"
        } else if line.contains("EXT4-fs error") || line.contains("Remounting filesystem read-only")
        {
            "文件系统错误"
        } else if crate::parser_regex!(r"(?i)\bcrc (?:error|failure)\b").is_match(line) {
            "CRC 错误"
        } else if crate::parser_regex!(r"(?i)\b(?:timeout|timed out)\b").is_match(line) {
            "通信超时"
        } else {
            return;
        };
        let dev = if let Some(c) = crate::parser_regex!(r"\b(mmcblk\d+)(?:p\d+)?\b").captures(line)
        {
            c[1].to_string()
        } else if let Some(c) = crate::parser_regex!(r"\b(mmc\d+):").captures(line)
            && let Some(dev) = self.0.get(&c[1])
        {
            dev.clone()
        } else {
            return;
        };
        let hit = evidence();
        // 相同时间的跨文件转录只展示一次，保留内核时间不同的相邻恢复记录。
        let message = if at > 0 {
            line.split_once("kernel:")
                .map_or(line, |(_, text)| text)
                .to_string()
        } else {
            format!("{}:{}", hit.file, hit.line_no)
        };
        system
            .disks
            .entry(dev)
            .or_default()
            .events
            .entry((kind, at, message))
            .or_insert(hit);
    }
}
