//! 流式关键词规则执行：共享不可变匹配器，任务独占计数、上下文和 SCSI 派生结果。
use super::storage::time::FileTimes;
use crate::analyzer::{Evidence, RuleResult, Scan, check_cancel, error, load_rules};
use regex::Regex;
use std::{
    collections::{BTreeMap, VecDeque},
    fs::File,
    io::{BufRead, BufReader, Read},
    sync::{Arc, atomic::AtomicBool},
};

fn file_matches(group: &str, path: &str, base: &str) -> bool {
    if group.contains('/') {
        path.contains(group)
    } else {
        base.starts_with(group)
    }
}

struct FileRules<'a> {
    relative: &'a str,
    indices: &'a [usize],
    matchers: &'a [&'a crate::rules::FileMatcher],
    times: Option<&'a mut FileTimes>,
    missing: &'a mut Option<&'static str>,
}
// 有限前后窗口支持大文件；历史身份与跨来源归并在所有规则采集完成后执行。
fn scan_file(
    reader: impl Read,
    file_rules: FileRules<'_>,
    derived: &mut BTreeMap<(usize, &'static str), usize>,
    scan: &mut Scan,
    ignores: &[Regex],
    cancel: &AtomicBool,
) -> Result<(), String> {
    let FileRules {
        relative,
        indices,
        matchers,
        mut times,
        missing,
    } = file_rules;
    let up = indices
        .iter()
        .map(|&i| {
            if scan.rules[i]
                .rule
                .keyword
                .context_direction
                .eq_ignore_ascii_case("up")
            {
                scan.rules[i].rule.keyword.context_lines
            } else {
                0
            }
        })
        .max()
        .unwrap_or(0);
    let down = indices
        .iter()
        .map(|&i| {
            if !scan.rules[i]
                .rule
                .keyword
                .context_direction
                .eq_ignore_ascii_case("up")
            {
                scan.rules[i].rule.keyword.context_lines
            } else {
                0
            }
        })
        .max()
        .unwrap_or(0);
    // 仅 SCSI 的派生诊断需要额外向前读 8 行。其它日志按实际上下文长度保留。
    let down = if indices
        .iter()
        .any(|&i| scan.rules[i].rule.keyword.term == super::scsi::TERM)
    {
        down.max(super::scsi::WINDOW)
    } else {
        down
    };
    let mut reader = BufReader::with_capacity(64 * 1024, reader);
    let mut ahead = VecDeque::<String>::new();
    let mut behind = VecDeque::<String>::new();
    let mut line_no = 0;
    let mut ended = false;
    let mut bytes = Vec::new();
    let mut hits = Vec::new();
    let source: Arc<str> = relative.into();
    loop {
        check_cancel(cancel)?;
        while !ended && ahead.len() <= down {
            // 与现版 10 MiB 单行上限一致，超出明确失败，避免无界内存分配。
            bytes.clear();
            let n = reader
                .by_ref()
                .take(10 * 1024 * 1024 + 1)
                .read_until(b'\n', &mut bytes)
                .map_err(|e| format!("读取 {relative} 失败：{e}"))?;
            if n > 10 * 1024 * 1024 {
                return Err(format!("日志单行超过 10 MiB，请核对文件：{relative}"));
            }
            if n == 0 {
                ended = true;
                break;
            }
            while bytes.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
                bytes.pop();
            }
            let mut line = String::from_utf8(std::mem::take(&mut bytes))
                .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
            // 与 Logs::lines 一致，结构化证据取自去 NUL 和关键词忽略之前的原文。
            if missing.is_some_and(|marker| line.contains(marker)) {
                *missing = None;
            }
            if let Some(times) = times.as_deref_mut() {
                times.observe(&line);
            }
            if line.as_bytes().contains(&0) {
                line.retain(|c| c != '\0');
            }
            ahead.push_back(line);
        }
        let Some(line) = ahead.pop_front() else {
            break;
        };
        line_no += 1;
        if ignores.iter().any(|p| p.is_match(&line)) {
            scan.ignored += 1;
        } else {
            hits.clear();
            for matcher in matchers {
                matcher.matches(&line, &mut hits);
            }
            hits.sort_unstable();
            hits.dedup();
            let mut hit_line = None;
            for &index in &hits {
                let index = if let Some(title) = crate::rules::scsi::classify(
                    &scan.rules[index].rule.keyword.term,
                    &line,
                    &ahead,
                ) {
                    *derived.entry((index, title)).or_insert_with(|| {
                        let mut rule = scan.rules[index].rule.clone();
                        rule.keyword.result = title.into();
                        let index = scan.rules.len();
                        scan.rules.push(RuleResult {
                            rule,
                            count: 0,
                            matches: Vec::new(),
                            grouped: false,
                        });
                        index
                    })
                } else {
                    index
                };
                let result = &mut scan.rules[index];
                let rule = &result.rule;
                result.count += 1;
                // 上限仅精简上下文，保留所有原文与位置，不丢弃不同故障记录。
                let count = if result.count <= 500 {
                    rule.keyword.context_lines
                } else {
                    0
                };
                let context = if rule.keyword.context_direction.eq_ignore_ascii_case("up") {
                    behind
                        .iter()
                        .skip(behind.len().saturating_sub(count))
                        .cloned()
                        .collect()
                } else {
                    ahead.iter().take(count).cloned().collect()
                };
                // 同行多规则和同一规则的重复原文只共享文本，位置和上下文仍逐条记录。
                let text = hit_line.get_or_insert_with(|| match result.matches.last() {
                    Some(previous) if previous.line.as_ref() == line => Arc::clone(&previous.line),
                    _ => Arc::from(line.as_str()),
                });
                result.matches.push(Evidence {
                    file: Arc::clone(&source),
                    line_no,
                    line: Arc::clone(text),
                    context,
                });
            }
        }
        // 窗口之外的行才可交回读取器，超长行退出窗口后及时释放容量。
        let recycled = if up == 0 {
            Some(line)
        } else {
            behind.push_back(line);
            if behind.len() <= up {
                continue;
            }
            behind.pop_front()
        };
        if let Some(line) = recycled
            && line.capacity() <= 64 * 1024
        {
            bytes = line.into_bytes();
        }
    }
    Ok(())
}

pub(crate) fn scan_logs(logs: &mut crate::structured::Logs<'_>) -> Result<Scan, String> {
    let root = logs.root;
    let cancel = logs.cancel;
    let (rules, ignores) = load_rules()?;
    let builtin = crate::rules::builtin()?;
    let mut derived = BTreeMap::new();
    let mut scan = Scan {
        rules,
        files: 0,
        ignored: 0,
    };
    let mut prefix = [0; 4096];
    let mut file_times = BTreeMap::new();
    let mut absent_markers = BTreeMap::new();
    for path in logs.primary_paths() {
        check_cancel(cancel)?;
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let relative = path
            .strip_prefix(root)
            .map_err(error)?
            .to_string_lossy()
            .replace('\\', "/");
        let match_path = logs
            .match_root
            .join(&relative)
            .to_string_lossy()
            .replace('\\', "/");
        let matchers: Vec<_> = builtin
            .matchers
            .iter()
            .filter(|m| file_matches(&m.file, &match_path, &name))
            .collect();
        let indices: Vec<_> = matchers
            .iter()
            .flat_map(|m| m.indices.iter().copied())
            .collect();
        if indices.is_empty() {
            continue;
        }
        let file = File::open(path).map_err(|e| format!("读取 {relative} 失败：{e}"))?;
        let mut reader: Box<dyn Read> = if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("gz"))
        {
            Box::new(crate::analyzer::gzip_reader(file))
        } else {
            Box::new(file)
        };
        let n = reader
            .read(&mut prefix)
            .map_err(|e| format!("读取 {relative} 失败：{e}"))?;
        let prefix = &prefix[..n];
        if n == 0
            || prefix
                .iter()
                .filter(|&&b| (b > 0 && b < 0x20 && !b"\n\r\t".contains(&b)) || b == 0x7f)
                .count()
                * 10
                > n * 3
        {
            continue;
        }
        scan.files += 1;
        let times = super::storage::time_source(&name.to_ascii_lowercase())
            .then(|| file_times.entry(path.clone()).or_default());
        // 每类只检查一个必要字面量，首次出现后停止检查，不缓存日志正文。
        let mut missing = [
            ("syslog", "SYS INFO START:"),
            ("kern", "DMI:"),
            ("ctl_serv", r#""uglink":"#),
            ("entry_serv.", "abnormal_shutdown"),
            ("app_serv.", "app_name:com.ugreen."),
        ]
        .into_iter()
        .find_map(|(prefix, marker)| name.starts_with(prefix).then_some(marker));
        scan_file(
            std::io::Cursor::new(prefix).chain(reader),
            FileRules {
                relative: &relative,
                indices: &indices,
                matchers: &matchers,
                times,
                missing: &mut missing,
            },
            &mut derived,
            &mut scan,
            &ignores,
            cancel,
        )?;
        if let Some(marker) = missing {
            absent_markers.insert(path.clone(), marker);
        }
    }
    scan.rules.retain(|r| r.count > 0);
    logs.file_times = file_times;
    logs.absent_markers = absent_markers;
    Ok(scan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_scans_can_exclude_structured_markers() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        std::fs::write(path("syslog"), "ordinary\n").unwrap();
        std::fs::write(path("syslog.1"), "ordinary\nSYS INFO START:invalid").unwrap();
        std::fs::write(path("kern.log"), [1; 4096]).unwrap();
        std::fs::write(path("entry_serv.log"), "abnormal_\0shutdown").unwrap();
        let cancel = AtomicBool::new(false);
        let mut logs = crate::structured::Logs::new(dir.path(), &cancel).unwrap();
        assert!(logs.may_contain(&path("syslog"), "SYS INFO START:"));
        scan_logs(&mut logs).unwrap();
        assert!(!logs.may_contain(&path("syslog"), "SYS INFO START:"));
        assert!(logs.may_contain(&path("syslog"), "lspci:"));
        assert!(logs.may_contain(&path("syslog.1"), "SYS INFO START:"));
        assert!(logs.may_contain(&path("kern.log"), "DMI:"));
        assert!(!logs.may_contain(&path("entry_serv.log"), "abnormal_shutdown"));
    }

    #[test]
    fn recycled_lines_keep_independent_positions_and_context() {
        let dir = tempfile::tempdir().unwrap();
        let hit = "BUG: kernel NULL pointer dereference Oops: general protection fault";
        let mut log = format!("{hit}\r\n").into_bytes();
        log.extend_from_slice(b"left\0right\xff\n");
        log.extend_from_slice(&b"padding\n".repeat(80));
        log.extend_from_slice(format!("{hit}\n最后一行").as_bytes());
        std::fs::write(dir.path().join("dmesg.txt"), log).unwrap();
        let cancel = AtomicBool::new(false);
        let mut logs = crate::structured::Logs::new(dir.path(), &cancel).unwrap();
        let scan = scan_logs(&mut logs).unwrap();
        let first = &scan.rules[0].matches;
        assert_eq!((first[0].line_no, first[1].line_no), (1, 83));
        assert_eq!(first[0].context[0], "leftright�");
        assert_eq!(first[1].context, ["最后一行"]);
        assert_eq!(&*first[1].line, hit);
        assert!(Arc::ptr_eq(&first[0].file, &first[1].file));
        assert!(Arc::ptr_eq(&first[0].line, &scan.rules[1].matches[0].line));
    }
}
