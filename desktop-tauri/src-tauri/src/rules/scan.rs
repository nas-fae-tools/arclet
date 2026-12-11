//! 流式关键词规则执行：共享不可变匹配器，任务独占计数、上下文和 SCSI 派生结果。
use crate::analyzer::{Evidence, RuleResult, Scan, check_cancel, error, load_rules};
use flate2::read::MultiGzDecoder;
use regex::Regex;
use std::{
    collections::{BTreeMap, VecDeque},
    fs::File,
    io::{BufRead, BufReader, Read},
    sync::atomic::AtomicBool,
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
    let down = down.max(crate::rules::scsi::WINDOW);
    let mut reader = BufReader::with_capacity(64 * 1024, reader);
    let mut ahead = VecDeque::<String>::new();
    let mut behind = VecDeque::<String>::new();
    let mut line_no = 0;
    let mut ended = false;
    let mut bytes = Vec::new();
    let mut hits = Vec::new();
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
            let text = String::from_utf8_lossy(&bytes);
            let line = if bytes.contains(&0) {
                text.replace('\0', "")
            } else {
                text.into_owned()
            };
            ahead.push_back(line);
        }
        let Some(line) = ahead.pop_front() else {
            break;
        };
        line_no += 1;
        if ignores.iter().any(|p| p.is_match(&line)) {
            scan.ignored += 1;
        } else {
            let literal_text = super::literal_text(&line);
            hits.clear();
            for matcher in matchers {
                matcher.matches(&line, &literal_text, &mut hits);
            }
            hits.sort_unstable();
            hits.dedup();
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
                result.matches.push(Evidence {
                    file: relative.into(),
                    line_no,
                    line: line.clone(),
                    context,
                });
            }
        }
        if up > 0 {
            behind.push_back(line);
            if behind.len() > up {
                behind.pop_front();
            }
        }
    }
    Ok(())
}

pub(crate) fn scan_logs(logs: &crate::structured::Logs<'_>) -> Result<Scan, String> {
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
            Box::new(MultiGzDecoder::new(file))
        } else {
            Box::new(file)
        };
        let mut prefix = vec![0; 4096];
        let n = reader
            .read(&mut prefix)
            .map_err(|e| format!("读取 {relative} 失败：{e}"))?;
        prefix.truncate(n);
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
        let evidence_path = logs.evidence_path(path);
        scan_file(
            std::io::Cursor::new(prefix).chain(reader),
            FileRules {
                relative: &evidence_path,
                indices: &indices,
                matchers: &matchers,
            },
            &mut derived,
            &mut scan,
            &ignores,
            cancel,
        )?;
    }
    scan.rules.retain(|r| r.count > 0);
    Ok(scan)
}
