//! 硬件专项必须保留最新快照、完整性与采集根边界，不能由关键词反向推断缺失。
use crate::rules::{DiagnosticInfo, Diagnostics, McuRule, SataRule};
use crate::{
    analyzer::{self, Evidence, Keyword, Scan},
    structured::{Logs, compact_time, model_key, time_key, timestamp},
};
use std::collections::BTreeMap;

#[derive(Clone)]
struct Snapshot {
    ts: String,
    hit: Evidence,
    complete: bool,
    valid: bool,
    flag: bool,
}
impl Snapshot {
    fn newer(&self, old: &Self) -> bool {
        (
            time_key(&self.ts),
            std::cmp::Reverse(&self.hit.file),
            self.hit.line_no,
        ) > (
            time_key(&old.ts),
            std::cmp::Reverse(&old.hit.file),
            old.hit.line_no,
        )
    }
}
fn sata(
    logs: &Logs<'_>,
    rule: &SataRule,
    model: &str,
    scan: &mut Scan,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    if !rule.models.contains(&model_key(model)) {
        return Ok(());
    }
    let mut latest: Option<Snapshot> = None;
    let (start_re, pci_re) = (
        crate::parser_regex!(r"SYS INFO START:([0-9]{14})"),
        crate::parser_regex!(r"(?i)^\s*(?:[0-9a-f]{4}:)?[0-9a-f]{2}:[0-9a-f]{2}\.[0-7]\s+"),
    );
    let mut failed = false;
    for path in logs.primary_paths().filter(|p| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("syslog"))
    }) {
        let (mut current, mut block_time, mut upstream) =
            (None::<usize>, String::new(), String::new());
        let mut snapshots = Vec::<Snapshot>::new();
        if let Err(e) = logs.lines(path, |n, line| {
            let trimmed = line.trim();
            if line.contains("SYS INFO START:") {
                block_time = start_re
                    .captures(line)
                    .map_or(String::new(), |m| compact_time(&m[1]));
                snapshots.push(Snapshot {
                    ts: block_time.clone(),
                    hit: logs.evidence(path, n, ""),
                    complete: false,
                    valid: false,
                    flag: false,
                });
                current = None;
                return;
            }
            if trimmed
                .trim_start_matches('-')
                .eq_ignore_ascii_case("lspci:")
            {
                snapshots.push(Snapshot {
                    ts: if block_time.is_empty() {
                        upstream.clone()
                    } else {
                        block_time.clone()
                    },
                    hit: logs.evidence(path, n, line),
                    complete: false,
                    valid: true,
                    flag: false,
                });
                current = Some(snapshots.len() - 1);
                return;
            }
            if let Some(i) = current {
                let s = &mut snapshots[i];
                if trimmed.starts_with("---") || line.contains("SYS INFO END") {
                    s.complete = true;
                    current = None;
                } else if !trimmed.is_empty() {
                    if !pci_re.is_match(line) {
                        current = None;
                    } else {
                        s.hit.context.push(line.into());
                        s.flag |= rule
                            .present_terms
                            .iter()
                            .any(|term| line.to_lowercase().contains(&term.to_lowercase()));
                    }
                }
            }
            if line.contains("SYS INFO END") {
                block_time.clear();
            }
            let ts = timestamp(line);
            if !ts.is_empty() {
                upstream = ts;
            }
        }) {
            failed = true;
            warnings.push(e);
        }
        analyzer::check_cancel(logs.cancel)?;
        for s in snapshots {
            if latest.as_ref().is_none_or(|l| s.newer(l)) {
                latest = Some(s);
            }
        }
    }
    if !failed
        && let Some(s) = latest
        && s.complete
        && !s.hit.context.is_empty()
        && !s.flag
    {
        let mut hit = s.hit;
        hit.context.insert(0, format!("采集时间：{}", s.ts));
        add(
            scan,
            &rule.info,
            format!("{model} {}", rule.info.result),
            format!("lspci / {}", rule.reference),
            vec![hit],
        );
    }
    Ok(())
}
fn add(scan: &mut Scan, rule: &DiagnosticInfo, result: String, term: String, hits: Vec<Evidence>) {
    let keyword = Keyword {
        term,
        result,
        regex: false,
        context_lines: 0,
        context_direction: String::new(),
        major: rule.major,
        advice: rule.advice.clone(),
        ..Keyword::default()
    };
    scan.rules
        .push(analyzer::diagnostic_result(&rule.category, keyword, hits));
}
enum McuStatus {
    None,
    Low { version: u64, latest: u64 },
    Ok { version: u64, latest: u64 },
    UnknownVersion,
    ReadErrorOnly,
}
// 仅按上一条 kernel: 行识别 rk3x-i2c 超时伪版本（如 -ETIMEDOUT 截断为 0x92），
// 兼容用户态日志插队，避免把前一命令的 i2c read CMD failed 误判为超时伪值。
fn i2c_timeout_mcu_hits(
    logs: &Logs<'_>,
    scan: &Scan,
    warnings: &mut Vec<String>,
) -> Result<std::collections::BTreeSet<(String, usize)>, String> {
    let mut targets = BTreeMap::<String, std::collections::BTreeSet<usize>>::new();
    for r in scan
        .rules
        .iter()
        .filter(|r| r.rule.keyword.term.to_lowercase().contains("mcu_ver"))
    {
        for hit in &r.matches {
            targets
                .entry(hit.file.to_string())
                .or_default()
                .insert(hit.line_no);
        }
    }
    let mut invalid = std::collections::BTreeSet::new();
    if targets.is_empty() {
        return Ok(invalid);
    }
    let i2c_timeout_re = crate::parser_regex!(r"(?i)\brk3x-i2c\b.*\btimeout\b");
    for path in logs.primary_paths() {
        let rel = logs.relative(path);
        let Some(lines) = targets.get(&rel) else {
            continue;
        };
        let mut last_kern_timeout = false;
        let mut found = Vec::new();
        if let Err(e) = logs.lines(path, |n, line| {
            if lines.contains(&n) && last_kern_timeout {
                found.push(n);
            }
            if line.contains(" kernel:") {
                last_kern_timeout = i2c_timeout_re.is_match(line);
            }
        }) {
            warnings.push(e);
            continue;
        }
        analyzer::check_cancel(logs.cancel)?;
        for n in found {
            invalid.insert((rel.clone(), n));
        }
    }
    Ok(invalid)
}
fn hit_order(hit: &Evidence) -> (i128, std::cmp::Reverse<&str>, usize) {
    (
        time_key(&timestamp(&hit.line)),
        std::cmp::Reverse(hit.file.as_ref()),
        hit.line_no,
    )
}
fn mcu(
    logs: &Logs<'_>,
    scan: &mut Scan,
    model: &str,
    rule: &McuRule,
    warnings: &mut Vec<String>,
) -> Result<McuStatus, String> {
    let version_re = crate::parser_regex!(r"(?i)\bmcu_ver\s*:\s*([0-9]+)\b");
    let invalid_hits = i2c_timeout_mcu_hits(logs, scan, warnings)?;
    let mut status = McuStatus::None;
    for r in scan
        .rules
        .iter_mut()
        .filter(|r| r.rule.keyword.term.to_lowercase().contains("mcu_ver"))
    {
        if r.matches.is_empty() {
            continue;
        }
        let (invalid, valid): (Vec<_>, Vec<_>) = r
            .matches
            .iter()
            .partition(|hit| invalid_hits.contains(&(hit.file.to_string(), hit.line_no)));
        let invalid_count = invalid.len();
        if let Some(hit) = valid
            .into_iter()
            .max_by(|a, b| hit_order(a).cmp(&hit_order(b)))
            .cloned()
        {
            r.matches = vec![hit];
            r.count = 1;
            r.rule.keyword.result = "MCU版本".into();
            r.rule.keyword.major = false;
            r.rule.keyword.advice.clear();
            status = McuStatus::UnknownVersion;
            if let Some(&latest) = rule.latest_versions.get(&model_key(model))
                && let Some(m) = version_re.captures(&r.matches[0].line)
                && let Ok(version) = m[1].parse::<u64>()
            {
                let key = if version < latest {
                    r.rule.keyword.major = true;
                    r.rule.keyword.result =
                        format!("MCU 版本过低（当前 {version}，建议升级至 {latest}）");
                    status = McuStatus::Low { version, latest };
                    &rule.below_template
                } else if version == latest {
                    status = McuStatus::Ok { version, latest };
                    &rule.equal_template
                } else {
                    status = McuStatus::Ok { version, latest };
                    &rule.above_template
                };
                r.rule.keyword.advice = key
                    .replace("{version}", &version.to_string())
                    .replace("{latest}", &latest.to_string());
            }
            if invalid_count > 0 {
                let note = format!(
                    "已忽略 {invalid_count} 条紧邻 rk3x-i2c 超时的无效 MCU 版本读取记录，避免误判。"
                );
                if r.rule.keyword.advice.is_empty() {
                    r.rule.keyword.advice = note;
                } else {
                    r.rule.keyword.advice.push_str(&format!("（{note}）"));
                }
            }
        } else if let Some(hit) = invalid
            .into_iter()
            .max_by(|a, b| hit_order(a).cmp(&hit_order(b)))
            .cloned()
        {
            r.matches = vec![hit];
            r.count = 1;
            r.rule.keyword.major = false;
            r.rule.keyword.result = "MCU 版本读取异常（I2C 超时，无法确认版本）".into();
            r.rule.keyword.advice = format!(
                "日志中 {invalid_count} 条 mcu_ver 记录均紧邻 rk3x-i2c 超时（疑似错误码而非真实版本号），无法确认当前 MCU 版本，请结合其他启动日志或现场核查。"
            );
            status = McuStatus::ReadErrorOnly;
        }
    }
    Ok(status)
}
// syslog 与 journal-5days 共用同一条 smbd.service/conf_tool 规则，归并时取 canonical，
// 这里同步更新所有匹配规则，确保报告卡片附带的 MCU 结论不因来源顺序丢失。
fn attach_smbd_mcu_note(scan: &mut Scan, status: McuStatus) {
    let note = match status {
        McuStatus::Low { version, latest } => format!(
            "本次日志同时检出 MCU 版本过低（当前 {version}，建议升级至 {latest}），建议一并按报告中 MCU 提示处理。"
        ),
        McuStatus::Ok { version, latest } => format!(
            "本次日志检出 MCU 版本为 {version}（不低于当前基准 {latest}），请优先按上述步骤排查/恢复 conf_tool。"
        ),
        McuStatus::ReadErrorOnly => {
            "本次日志中的 MCU 版本记录均紧邻 rk3x-i2c 超时，无法确认真实版本，建议现场核查。".into()
        }
        McuStatus::None | McuStatus::UnknownVersion => {
            "本次日志未确认 MCU 版本是否过低，建议结合现场核查。".into()
        }
    };
    for r in scan.rules.iter_mut().filter(|r| {
        let term = &r.rule.keyword.term;
        term.contains(r"smbd\.service") && term.contains("/usr/sbin/conf_tool")
    }) {
        r.rule.keyword.advice.push_str(&format!(" {note}"));
    }
}
#[derive(Default)]
struct FactoryFiles {
    syslogs: Vec<std::path::PathBuf>,
    ugpt: Vec<std::path::PathBuf>,
    listings: Vec<std::path::PathBuf>,
}
fn size_value(s: &str) -> Option<f64> {
    let r = crate::parser_regex!(r"^([0-9]+(?:\.[0-9]+)?)(?:[KMGTPEkmgtpe](?:i?[Bb])?|[Bb])?$");
    r.captures(s).and_then(|m| m[1].parse().ok())
}
fn factory(
    logs: &Logs<'_>,
    rule: &DiagnosticInfo,
    scan: &mut Scan,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let mut groups = BTreeMap::<std::path::PathBuf, FactoryFiles>::new();
    for path in logs.primary_paths() {
        let Some(parent) = path.parent() else {
            continue;
        };
        let dir = parent
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let kind = if dir == "log"
            && crate::parser_regex!(r"^syslog(?:\.[0-9]+)?(?:\.gz)?$").is_match(&name)
        {
            1
        } else if dir == "log" && crate::parser_regex!(r"^ugpt\.log(?:\.[0-9]+)?$").is_match(&name)
        {
            2
        } else if dir == "cmd" && name == "mntfactoryfiles.log" {
            3
        } else {
            continue;
        };
        let files = groups
            .entry(parent.parent().unwrap_or(parent).to_path_buf())
            .or_default();
        match kind {
            1 => files.syslogs.push(path.clone()),
            2 => files.ugpt.push(path.clone()),
            _ => files.listings.push(path.clone()),
        }
    }
    let start_re = crate::parser_regex!(r"SYS INFO START:([0-9]{14})");
    let event_re = crate::parser_regex!(
        r"^([0-9]{4}-[0-9]{2}-[0-9]{2} [0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]+)?)\s+ERROR\b"
    );
    let marker_re = crate::parser_regex!(r#"(?:^|[\s'":])/mnt/factory/ota_success(?:$|[\s'"])"#);
    for (_, files) in groups {
        let mut all = Vec::<Snapshot>::new();
        let mut unknown = false;
        for path in files.syslogs {
            if !logs.may_contain(&path, "SYS INFO START:") {
                continue;
            }
            let mut current = None::<Snapshot>;
            let (mut in_df, mut header, mut bad, mut seen_df) = (false, false, false, false);
            let result = logs.lines(&path, |n, line| {
                let trimmed = line.trim();
                if line.contains("SYS INFO START:") {
                    if let Some(s) = current.take() {
                        all.push(s);
                    }
                    current = Some(Snapshot {
                        ts: start_re
                            .captures(line)
                            .map_or(String::new(), |m| compact_time(&m[1])),
                        hit: logs.evidence(&path, n, ""),
                        complete: false,
                        valid: false,
                        flag: false,
                    });
                    (in_df, header, bad, seen_df) = (false, false, false, false);
                    return;
                }
                let Some(s) = current.as_mut() else {
                    return;
                };
                if line.contains("SYS INFO END") {
                    if in_df {
                        s.complete = true;
                        s.valid &= header && !bad;
                    }
                    all.push(current.take().unwrap());
                    in_df = false;
                    return;
                }
                if trimmed
                    .trim_start_matches('-')
                    .eq_ignore_ascii_case("df -lh:")
                {
                    bad |= seen_df;
                    seen_df = true;
                    in_df = true;
                    s.complete = false;
                    return;
                }
                if in_df && trimmed.starts_with("---") {
                    s.complete = true;
                    s.valid &= header && !bad;
                    in_df = false;
                    return;
                }
                if !in_df || trimmed.is_empty() {
                    return;
                }
                let f: Vec<_> = trimmed.split_whitespace().collect();
                if f[0] == "Filesystem" {
                    if header
                        || f.len() < 7
                        || f[1..7] != ["Size", "Used", "Avail", "Use%", "Mounted", "on"]
                    {
                        bad = true;
                    } else {
                        header = true;
                    }
                    return;
                }
                if !header {
                    bad = true;
                    return;
                }
                if f.last() != Some(&"/mnt/factory") {
                    return;
                }
                if !s.hit.line.is_empty() || f.len() != 6 {
                    bad = true;
                    return;
                }
                if size_value(f[1]).is_none()
                    || size_value(f[2]).is_none()
                    || size_value(f[3]).is_none()
                    || !f[4].ends_with('%')
                    || !f[4]
                        .trim_end_matches('%')
                        .parse::<u32>()
                        .is_ok_and(|p| p <= 100)
                {
                    bad = true;
                    return;
                }
                s.hit = logs.evidence(&path, n, line);
                s.valid = true;
                s.flag = size_value(f[3]) == Some(0.0);
            });
            if let Some(s) = current {
                all.push(s);
            }
            if let Err(e) = result {
                unknown = true;
                warnings.push(e);
            }
        }
        analyzer::check_cancel(logs.cancel)?;
        unknown |= all.iter().any(|s| time_key(&s.ts) == 0);
        let latest = all.iter().max_by_key(|s| time_key(&s.ts));
        let snapshot = latest.filter(|s| {
            !unknown
                && s.complete
                && s.valid
                && !all.iter().any(|other| {
                    time_key(&other.ts) == time_key(&s.ts)
                        && (other.complete != s.complete
                            || other.valid != s.valid
                            || other.hit.line != s.hit.line)
                })
        });
        let mut events = Vec::new();
        let mut read_failed = false;
        for path in files.ugpt {
            if let Err(e) = logs.lines(&path, |n, line| {
                if event_re.is_match(line)
                    && line.contains("No space left on device")
                    && marker_re.is_match(line)
                    && time_key(&timestamp(line)) != 0
                {
                    events.push(logs.evidence(&path, n, line));
                }
            }) {
                read_failed = true;
                warnings.push(e);
            }
        }
        if events.is_empty() && snapshot.is_none_or(|s| !s.flag) {
            continue;
        }
        events.sort_by_key(|e| (time_key(&timestamp(&e.line)), e.file.clone(), e.line_no));
        if events.is_empty() {
            let mut hit = snapshot.unwrap().hit.clone();
            hit.context
                .push("该采集快照的 /mnt/factory 可用空间为 0；不能据此判断升级结果。".into());
            events.push(hit);
        } else {
            events[0].context.push("升级标记写入失败；所示为错误日志记录数，不一定等于升级尝试次数，最终升级结果需结合其他日志确认。".into());
            if read_failed {
                events[0].context.push(
                    "部分升级日志读取失败，错误记录统计不完整；这里只展示已读取的证据。".into(),
                );
            }
            if let Some(s) = snapshot {
                events[0].context.extend([
                    format!(
                        "分区采集快照 {}（{} : {}；不代表升级时或当前状态）：",
                        s.ts, s.hit.file, s.hit.line_no
                    ),
                    s.hit.line.to_string(),
                ]);
            }
        }
        if files.listings.len() == 1 {
            let mut rows = Vec::new();
            let path = &files.listings[0];
            if let Err(e) = logs.lines(path, |n, line| {
                let f: Vec<_> = line.split_whitespace().collect();
                if f.len() >= 9 && f[0].starts_with('-') && f.last() == Some(&"formats.log") {
                    rows.push((size_value(f[4]).is_some(), logs.evidence(path, n, line)));
                }
            }) {
                warnings.push(e);
            }
            if rows.len() == 1 && rows[0].0 {
                let e = &rows[0].1;
                events[0].context.extend([
                    format!("文件清单（{} : {}；采集时间未标明）：", e.file, e.line_no),
                    e.line.to_string(),
                ]);
            }
        }
        add(
            scan,
            rule,
            rule.result.clone(),
            "/mnt/factory / ota_success".into(),
            events,
        );
    }
    Ok(())
}
pub fn collect(
    logs: &Logs<'_>,
    rules: &Diagnostics,
    model: &str,
    scan: &mut Scan,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let mcu_status = mcu(logs, scan, model, &rules.mcu, warnings)?;
    attach_smbd_mcu_note(scan, mcu_status);
    sata(logs, &rules.sata_controller, model, scan, warnings)?;
    factory(logs, &rules.factory_space, scan, warnings)
}
