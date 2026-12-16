//! 历史时间规则：按日期保存时区，只接受同主机、同日期、完整消息和启动证据的唯一锚。
use crate::rules::device::timestamp_text;
use crate::{
    analyzer,
    structured::{Logs, timestamp},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
use time::{Date, Month, OffsetDateTime, UtcOffset};

#[derive(Default)]
pub(in crate::rules) struct Times {
    offsets: BTreeMap<Date, BTreeSet<i32>>,
    reference: Option<OffsetDateTime>,
    journal: BTreeMap<String, Option<OffsetDateTime>>,
}
// 关键词扫描时只保留每个文件的日期、时区和最新时间。短格式内核日志需要跨来源校时，
// 由 prepare 按原有轮转顺序处理，不能把扫描顺序当成历史顺序。
#[derive(Default)]
pub(in crate::rules) struct FileTimes {
    offsets: BTreeMap<Date, BTreeSet<i32>>,
    reference: Option<OffsetDateTime>,
    needs_journal: bool,
}
impl FileTimes {
    pub(in crate::rules) fn observe(&mut self, line: &str) {
        if self.needs_journal {
            return;
        }
        if let Some(at) = full(line) {
            if self
                .reference
                .is_none_or(|r| r.date() != at.date() || r.offset() != at.offset())
            {
                self.offsets
                    .entry(at.date())
                    .or_default()
                    .insert(at.offset().whole_seconds());
            }
            if self.reference.is_none_or(|r| at > r) {
                self.reference = Some(at);
            }
        } else if line.contains("kernel:") && short_stamp(line).is_some() {
            self.needs_journal = true;
        }
    }
}
#[derive(Default)]
struct Candidate {
    at: Option<OffsetDateTime>,
    boot: i128,
    ambiguous: bool,
}
#[derive(Default)]
struct Short {
    line: String,
    boot: String,
    per_source: BTreeMap<String, usize>,
    conflict: bool,
    second: Option<OffsetDateTime>,
}
fn zone(offset: UtcOffset) -> String {
    format!(
        "{}{:02}:{:02}",
        if offset.is_negative() { "-" } else { "+" },
        offset.whole_hours().unsigned_abs(),
        offset.minutes_past_hour().unsigned_abs()
    )
}
pub(in crate::rules) fn full(line: &str) -> Option<OffsetDateTime> {
    if let Some((_, at)) = crate::rules::device::leading_iso(line) {
        return Some(at);
    }
    let stamp = timestamp_text(line)?;
    let format = &time::format_description::well_known::Rfc3339;
    // 标准 ISO 时间直接解析借用的切片，格式兼容路径仍处理斜线、空格和紧凑时区。
    if stamp.as_bytes()[10] == b'T'
        && stamp.as_bytes()[4] == b'-'
        && let Ok(at) = OffsetDateTime::parse(stamp, format)
    {
        return Some(at);
    }
    let mut text = stamp.replace('/', "-").replacen(' ', "T", 1);
    if text.len() >= 24
        && matches!(text.as_bytes()[text.len() - 5], b'+' | b'-')
        && !text[text.len() - 5..].contains(':')
    {
        text.insert(text.len() - 2, ':');
    }
    OffsetDateTime::parse(&text, format).ok()
}
pub(in crate::rules) fn message(line: &str) -> String {
    let line = line
        .split_once("insertLog storage_manager ")
        .map_or(line, |(_, s)| s);
    let line = if let Some((_, body)) = line.split_once("kernel:") {
        body.to_string()
    } else {
        let line = crate::parser_regex!(
            r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:[+-]\d{2}:?\d{2})?"
        )
        .replace_all(line, "");
        let line = crate::parser_regex!(r"[A-Z][a-z]{2} +\d{1,2} \d{2}:\d{2}:\d{2}")
            .replace_all(&line, "");
        line.into_owned()
    };
    let line = line.trim();
    if line.starts_with('[')
        && let Some((clock, rest)) = line.split_once(']')
        && clock[1..].trim().parse::<f64>().is_ok()
    {
        return rest.trim().to_string();
    }
    line.to_string()
}
fn journal_message(line: &str) -> Option<String> {
    let (prefix, _) = line.split_once("kernel:")?;
    let prefix =
        if let Some(m) = crate::parser_regex!(r"^\s*20\d\d[-/]\d\d[-/]\d\d[T ]\S+").find(prefix) {
            &prefix[m.end()..]
        } else if let Some(m) =
            crate::parser_regex!(r"^\s*[A-Z][a-z]{2}\s+\d{1,2}\s+\d\d:\d\d:\d\d").find(prefix)
        {
            &prefix[m.end()..]
        } else {
            prefix
        };
    Some(format!("{}\0{}", prefix.trim(), message(line)))
}
pub(in crate::rules) fn short_stamp(line: &str) -> Option<(u8, u8, &str)> {
    let m = crate::parser_regex!(r"^\s*([A-Z][a-z]{2})\s+(\d{1,2})\s+(\d\d:\d\d:\d\d)")
        .captures(line)?;
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|s| *s == &m[1])? as u8
        + 1;
    Some((month, m[2].parse().ok()?, m.get(3)?.as_str()))
}
impl Times {
    fn offset(&self, date: Date) -> Option<UtcOffset> {
        fn unique<'a>(mut seconds: impl Iterator<Item = &'a i32>) -> Option<UtcOffset> {
            let Some(&first) = seconds.next() else {
                return Some(UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC));
            };
            if seconds.any(|&other| first != other) {
                return None;
            }
            UtcOffset::from_whole_seconds(first).ok()
        }
        match self.offsets.get(&date) {
            Some(offsets) => unique(offsets.iter()),
            None => unique(self.offsets.values().flatten()),
        }
    }
    fn short_time(&self, line: &str) -> Option<OffsetDateTime> {
        let reference = self.reference?;
        let (month, date, clock) = short_stamp(line)?;
        let mut date =
            Date::from_calendar_date(reference.year(), Month::try_from(month).ok()?, date).ok()?;
        if date > reference.date().next_day().unwrap_or(reference.date()) {
            date = Date::from_calendar_date(reference.year() - 1, date.month(), date.day()).ok()?;
        }
        let local = format!("{date}T{clock}{}", zone(self.offset(date)?));
        OffsetDateTime::parse(&local, &time::format_description::well_known::Rfc3339).ok()
    }
    pub(in crate::rules) fn at(&self, line: &str) -> Option<OffsetDateTime> {
        if let Some(at) = full(line) {
            return Some(at);
        }
        if short_stamp(line).is_some() {
            return self
                .journal
                .get(line)
                .copied()
                .unwrap_or_else(|| self.short_time(line));
        }
        let stamp = timestamp(line);
        if stamp.is_empty() {
            return None;
        }
        let date = Date::parse(
            stamp.get(..10)?,
            time::macros::format_description!("[year]-[month]-[day]"),
        )
        .ok()?;
        let iso = format!(
            "{}{}",
            stamp.replacen(' ', "T", 1),
            zone(self.offset(date)?)
        );
        OffsetDateTime::parse(&iso, &time::format_description::well_known::Rfc3339).ok()
    }
    pub(in crate::rules) fn nano(&self, line: &str) -> i128 {
        self.at(line).map_or(0, |t| t.unix_timestamp_nanos())
    }
    pub(in crate::rules) fn prepare(
        logs: &Logs<'_>,
        paths: &[PathBuf],
        warnings: &mut Vec<String>,
    ) -> Result<Self, String> {
        let mut result = Self::default();
        let mut pending = Vec::new();
        for path in paths {
            analyzer::check_cancel(logs.cancel)?;
            if let Some(file) = logs.file_times.get(path).filter(|file| !file.needs_journal) {
                for (&day, offsets) in &file.offsets {
                    result.offsets.entry(day).or_default().extend(offsets);
                }
                if file.reference > result.reference {
                    result.reference = file.reference;
                }
                continue;
            }
            let mut boot = String::new();
            if let Err(e) = logs.lines(path, |_, line| {
                if let Some(at) = full(line) {
                    result
                        .offsets
                        // 逐行统计直接使用日期值，只有生成跨来源匹配键时才需要格式化。
                        .entry(at.date())
                        .or_default()
                        .insert(at.offset().whole_seconds());
                    if result.reference.is_none_or(|r| at > r) {
                        result.reference = Some(at);
                    }
                } else if line.contains("kernel:") && short_stamp(line).is_some() {
                    if line.contains("Linux version ") {
                        boot = line.to_string();
                    }
                    if line.contains("Linux version ")
                        || line.contains("scsi host")
                        || !super::devices(line).is_empty()
                    {
                        pending.push((line.to_string(), boot.clone(), logs.relative(path)));
                    }
                }
            }) {
                warnings.push(e);
            }
            analyzer::check_cancel(logs.cancel)?;
        }
        let mut shorts = BTreeMap::<(Date, String), Short>::new();
        for (line, boot, source) in &pending {
            // 无唯一时区的短日志也保留为明确的未知，不能回退本机时区。
            result.journal.insert(line.clone(), None);
            let Some(second) = result.short_time(line) else {
                continue;
            };
            let Some(body) = journal_message(line) else {
                continue;
            };
            let entry = shorts
                .entry((second.date(), body))
                .or_insert_with(|| Short {
                    line: line.clone(),
                    boot: boot.clone(),
                    second: Some(second),
                    ..Short::default()
                });
            *entry.per_source.entry(source.clone()).or_default() += 1;
            entry.conflict |= entry.second != Some(second) || entry.boot != *boot;
            if entry.line != *line {
                entry.conflict = true;
            }
        }
        let mut candidates = BTreeMap::<(Date, String), Candidate>::new();
        if !shorts.is_empty() {
            for path in paths {
                let mut boot = 0;
                if let Err(e) = logs.lines(path, |_, line| {
                    // 启动锚可能单独出现；其它非内核行不参与短时间校准。
                    let is_boot = line.contains("Linux version ");
                    if !is_boot && !line.contains("kernel:") {
                        return;
                    }
                    let Some(at) = full(line) else {
                        return;
                    };
                    if is_boot {
                        boot = at.unix_timestamp_nanos();
                    }
                    let Some(body) = journal_message(line) else {
                        return;
                    };
                    let key = (at.date(), body);
                    if !shorts.contains_key(&key) {
                        return;
                    }
                    let entry = candidates.entry(key).or_insert_with(|| Candidate {
                        at: Some(at),
                        boot,
                        ambiguous: false,
                    });
                    entry.ambiguous |= entry.at != Some(at) || entry.boot != boot;
                }) {
                    warnings.push(e);
                }
                analyzer::check_cancel(logs.cancel)?;
            }
        }
        for (line, boot, _) in pending {
            let Some(key) = journal_key(&line, &result) else {
                continue;
            };
            let s = &shorts[&key];
            let candidate = candidates.get(&key);
            let boot_matches = boot.is_empty()
                || journal_key(&boot, &result)
                    .and_then(|key| Some((candidates.get(&key)?, shorts.get(&key)?)))
                    .is_some_and(|(b, short)| {
                        !b.ambiguous
                            && b.at.is_some_and(|t| {
                                candidate.is_some_and(|c| c.boot == t.unix_timestamp_nanos())
                            })
                            && !short.conflict
                            && short.per_source.values().all(|n| *n == 1)
                    });
            let ambiguous = s.conflict || s.per_source.values().any(|n| *n > 1);
            let mut at = match candidate {
                Some(c) if !c.ambiguous && boot_matches && !ambiguous => c.at,
                Some(c)
                    if !c.ambiguous
                        && boot_matches
                        && !s.conflict
                        && (c.boot == 0 || !boot.is_empty())
                        && c.at.is_some_and(|t| {
                            Some(t.replace_nanosecond(0).unwrap()) == s.second
                        }) =>
                {
                    s.second
                }
                None if boot.is_empty() && !ambiguous => s.second,
                _ => None,
            };
            if at.is_none() && line.contains("Linux version ") {
                at = s.second;
            }
            if result
                .journal
                .get(&line)
                .is_some_and(|previous| previous.is_some() && *previous != at)
            {
                at = None;
            }
            result.journal.insert(line, at);
        }
        Ok(result)
    }
}
fn journal_key(line: &str, times: &Times) -> Option<(Date, String)> {
    Some((times.short_time(line)?.date(), journal_message(line)?))
}
