//! 统一命中归并：问题分组与精确事件去重分开，普通规则和存储规则共用计数逻辑。
use crate::{
    analyzer::{self, Evidence, Scan},
    rules::storage::{
        devices,
        history::{Candidate, History, Identity},
        is_storage,
        time::{self, Times},
    },
};
use std::collections::{BTreeMap, BTreeSet};
pub struct Group {
    pub title: String,
    pub term: String,
    pub category: String,
    pub major: bool,
    pub advice: String,
    pub count: usize,
    pub identities: Vec<Identity>,
    pub candidates: Vec<Candidate>,
    pub first: Evidence,
    pub last: Evidence,
    pub sources: Vec<String>,
    pub at: i128,
}
fn problem(line: &str) -> String {
    let mut value = time::message(line);
    macro_rules! replace {
        ($pattern:literal, $replacement:literal) => {
            value = crate::parser_regex!($pattern)
                .replace_all(&value, $replacement)
                .into_owned();
        };
    }
    replace!(r"\[\d+\]", "[#]");
    replace!(r"\bsd\s+\d+:\d+:\d+:\d+", "sd <HOST>");
    replace!(
        r"(?i)\b(?:ata\d+|nvme\d+n\d+(?:p\d+)?|mmcblk\d+(?:p\d+)?|md\d+|dm-\d+|bcache\d+|sd[a-z]+\d*|nvme\d+)\b",
        "<DEV>"
    );
    replace!(
        r"(?i)(\bsd <HOST>:?\s+\[?<DEV>\]?\s+)[^:]*?\s+failed:\s*Result:",
        "${1}<CMD> failed: Result:"
    );
    replace!(r"(?i)\bHard Drive\s+(\d+)\b", "<DEV>");
    replace!(
        r"(?i)\b(sector|logical block|lblock|block|inode|ino|tag|phys_seg|prio class|I/O|QID)(?:\s+#?|#)[0-9]+(?:\s+\([0-9a-f]+\))?",
        "$1 #"
    );
    replace!(r"\bcmd_age=\d+s\b", "cmd_age=#s");
    replace!(r"\b\d+ callbacks suppressed\b", "# callbacks suppressed");
    value.trim().to_string()
}
#[derive(Default)]
struct GroupBuild {
    events: BTreeMap<(String, String), BTreeMap<usize, usize>>,
    count: usize,
    first_at: Option<i128>,
    last_at: Option<i128>,
    first: Option<Evidence>,
    last: Option<Evidence>,
    sources: BTreeSet<String>,
    identities: Vec<Identity>,
    candidates: Vec<Candidate>,
    rule: usize,
}
pub(super) fn collect(
    scan: &mut Scan,
    times: &Times,
    history: &History,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<Vec<Group>, String> {
    let mut builds = BTreeMap::<(usize, String, Vec<Identity>, String), GroupBuild>::new();
    let mut migrated = BTreeSet::new();
    let mut canonical = BTreeMap::new();
    for (index, rule) in scan.rules.iter().enumerate() {
        // 专项规则已输出独立结构化结论，不再次当成普通关键词归并。
        if rule.grouped || rule.matches.is_empty() || rule.rule.file.is_empty() {
            continue;
        }
        let canonical = *canonical
            .entry((&rule.rule.keyword.term, &rule.rule.keyword.result))
            .or_insert(index);
        migrated.insert(index);
        for hit in &rule.matches {
            analyzer::check_cancel(cancel)?;
            let storage = is_storage(&hit.line);
            let at = times.at(&hit.line);
            let nano = at.map_or(0, |t| t.unix_timestamp_nanos());
            let identities: Vec<_> = devices(&hit.line)
                .iter()
                .map(|d| history.identity(d, nano))
                .collect();
            let mut candidates = Vec::new();
            for identity in identities
                .iter()
                .filter(|i| i.serial.is_empty() && i.transport != "usb")
            {
                candidates.extend(
                    history
                        .candidates
                        .get(&identity.block)
                        .cloned()
                        .unwrap_or_default(),
                );
            }
            candidates.sort();
            candidates.dedup();
            let date = at.map_or(String::new(), |t| t.date().to_string());
            let unknown = if at.is_none() && storage {
                format!("{}:{}", hit.file, hit.line_no)
            } else {
                String::new()
            };
            // 盘级身份相同也不能吞掉分区、池、卷和挂载位置的差异。
            let mut location: Vec<_> = crate::parser_regex!(r"(?i)\bpool\d+\b|/?\bvolume\d+\b|\bSN\s+[^\s，）;]+|sn\[[^\]]*\]|slot\[[^\]]*\]|\b(?:sd[a-z]+\d+|nvme\d+n\d+p\d+|mmcblk\d+p\d+)\b").find_iter(&hit.line).map(|m| m.as_str()).collect();
            location.sort_unstable();
            location.dedup();
            let key = (
                canonical,
                format!(
                    "{}\0{}\0{unknown}\0{}",
                    if storage {
                        problem(&hit.line)
                    } else {
                        normalize(&hit.line)
                    },
                    date,
                    location.join("\0")
                ),
                identities.clone(),
                rule.rule.keyword.label.clone(),
            );
            let build = builds.entry(key).or_insert_with(|| GroupBuild {
                identities,
                candidates,
                rule: canonical,
                ..GroupBuild::default()
            });
            build.sources.insert(hit.file.clone());
            if at.is_some() {
                // 精确消息和全部数值参与事件去重；不使用归一化问题文本。
                let precision =
                    if time::short_stamp(&hit.line).is_some() && nano % 1_000_000_000 == 0 {
                        "short"
                    } else {
                        "iso"
                    };
                // 普通多行块中无时间戳的附加内容也是证据，不能仅凭首行相同吞掉不同块。
                let context = if storage {
                    String::new()
                } else {
                    hit.context
                        .iter()
                        .filter(|line| {
                            crate::structured::timestamp(line).is_empty()
                                && time::short_stamp(line).is_none()
                        })
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                let event = (
                    format!("{precision}:{nano}"),
                    format!("{}\0{context}", time::message(&hit.line)),
                );
                *build
                    .events
                    .entry(event)
                    .or_default()
                    // 同文件组的轮转内容沿用现版累加；不同规则来源才按精确事件取最大次数。
                    .entry(index)
                    .or_default() += 1;
            } else {
                build.count += 1;
            }
            if build.first.is_none() || at.is_some() && build.first_at.is_none_or(|t| nano < t) {
                build.first = Some(hit.clone());
                build.first_at = at.map(|_| nano);
            }
            if build.last.is_none() || at.is_some() && build.last_at.is_none_or(|t| nano >= t) {
                build.last = Some(hit.clone());
                build.last_at = at.map(|_| nano);
            }
        }
    }
    let mut groups = Vec::new();
    for &index in &migrated {
        scan.rules[index].count = 0;
        scan.rules[index].grouped = true;
    }
    for (_, mut build) in builds {
        let mut buckets = BTreeMap::<(i128, String), (usize, usize)>::new();
        for ((stamp, text), sources) in &build.events {
            let (kind, nano) = stamp.split_once(':').unwrap();
            let nano = nano.parse::<i128>().unwrap();
            let count = sources.values().copied().max().unwrap_or(0);
            let bucket = buckets
                .entry((nano.div_euclid(1_000_000_000), text.clone()))
                .or_default();
            if kind == "short" {
                bucket.1 += count;
            } else {
                bucket.0 += count;
            }
        }
        build.count += buckets
            .values()
            .map(|(precise, short)| (*precise).max(*short))
            .sum::<usize>();
        scan.rules[build.rule].count += build.count;
        let rule = &scan.rules[build.rule].rule;
        groups.push(Group {
            title: rule.keyword.result.clone(),
            term: rule.keyword.term.clone(),
            category: rule.category.clone(),
            advice: rule.keyword.advice.clone(),
            major: rule.keyword.major,
            count: build.count,
            identities: build.identities,
            candidates: build.candidates,
            first: build.first.unwrap(),
            last: build.last.unwrap(),
            sources: build.sources.into_iter().collect(),
            at: build.last_at.or(build.first_at).unwrap_or(0),
        });
    }
    scan.rules.retain(|r| r.count > 0);
    Ok(groups)
}

fn normalize(line: &str) -> String {
    let mut text =
        crate::parser_regex!(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:[+-]\d{2}:?\d{2})?")
            .replace_all(line, "<TS>")
            .into_owned();
    text = crate::parser_regex!(r"[A-Z][a-z]{2} +\d{1,2} \d{2}:\d{2}:\d{2}")
        .replace_all(&text, "<TS>")
        .into_owned();
    text = crate::parser_regex!(r"\[ *\d+\.\d+\]")
        .replace_all(&text, "[<T>]")
        .into_owned();
    text = crate::parser_regex!(r"0[xX][0-9a-fA-F]+")
        .replace_all(&text, "0x#")
        .into_owned();
    text = crate::parser_regex!(r"\[\d+\]")
        .replace_all(&text, "[#]")
        .into_owned();
    crate::parser_regex!(r"\d+")
        .replace_all(text.trim(), "#")
        .into_owned()
}
