//! 内存规则：完整 DMI 解析和型号、容量、类型联合核对，不由报告层判定兼容性。
use crate::rules::{Diagnostics, MemoryCompatibility, MemoryRule};
use crate::{
    analyzer::{self, Evidence},
    structured::{Logs, fields, model_key},
};
use serde::Serialize;

#[derive(Default, Debug, Serialize)]
pub struct Dimm {
    pub brand: String,
    pub model: String,
    pub serial: String,
    pub size: String,
    pub kind: String,
    pub status: String,
    pub advice: String,
    pub warn: bool,
}
#[derive(Debug, Serialize)]
pub struct Memory {
    pub title: String,
    pub evidence: Vec<Evidence>,
    pub devices: Vec<Dimm>,
    pub source_url: String,
    pub collected_on: String,
}
fn value(s: &str) -> String {
    if [
        "unknown",
        "not specified",
        "not provided",
        "none",
        "to be filled by o.e.m.",
        "default string",
    ]
    .contains(&s.trim().to_lowercase().as_str())
    {
        String::new()
    } else {
        s.trim().into()
    }
}
pub(crate) fn capacity(s: &str) -> Option<u64> {
    let cap_re = crate::parser_regex!(r"(?i)^([0-9]+)\s*(KB|MB|GB|TB|KIB|MIB|GIB|TIB)$");
    let m = cap_re.captures(s.trim())?;
    let number = m[1].parse::<u64>().ok()?;
    let shift = match m[2].to_uppercase().as_str() {
        "KB" | "KIB" => 10,
        "MB" | "MIB" => 20,
        "GB" | "GIB" => 30,
        _ => 40,
    };
    if number == 0 || number > u64::MAX >> shift {
        None
    } else {
        Some(number << shift)
    }
}
fn compatibility(device: &mut Dimm, model: &str, rule: &MemoryCompatibility) {
    let entries = rule.models.get(&model_key(model));
    let unable = if model.is_empty() {
        "未提供 NAS 硬件型号"
    } else if entries.is_none() {
        "规则快照未包含该机型"
    } else {
        ""
    };
    if !unable.is_empty() {
        device.status = "无法核对".into();
        device.advice = unable.into();
        return;
    }
    let entries = entries.unwrap();
    if entries.is_empty() || device.model.is_empty() {
        device.status = "无法核对".into();
        device.advice = if entries.is_empty() {
            "官网该机型暂无内存兼容数据"
        } else {
            "内存型号未提供"
        }
        .into();
        return;
    }
    let mut found = false;
    let size = capacity(&device.size);
    for entry in entries {
        if !entry.model.trim().eq_ignore_ascii_case(device.model.trim()) {
            continue;
        }
        found = true;
        if size.is_some() && size != capacity(&entry.capacity) {
            continue;
        }
        if !entry.kind.is_empty()
            && !device.kind.is_empty()
            && !entry.kind.trim().eq_ignore_ascii_case(&device.kind)
        {
            continue;
        }
        device.status = "已列入".into();
        return;
    }
    device.warn = true;
    if found {
        device.status = "规格待核对".into();
        device.advice =
            "型号已列入该机型官方兼容列表，但容量或类型与认证条目不一致，请核对。".into();
    } else {
        device.status = "未列入".into();
        device.advice =
            "官方兼容列表可能更新滞后，未列入不代表不兼容，请结合实际使用情况判断。".into();
    }
}
pub fn parse(
    text: &str,
    source: &str,
    rule: &MemoryRule,
    model: &str,
    compatibility_rule: &MemoryCompatibility,
) -> Option<Memory> {
    let lines: Vec<_> = text.lines().collect();
    let handle = crate::parser_regex!(r"^Handle\s+[^,]+,\s*DMI type (\d+),");
    let starts: Vec<_> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| crate::parser_regex!(r"^#\s*dmidecode\b").is_match(l.trim()))
        .map(|(i, _)| i)
        .collect();
    let starts = if starts.is_empty() { vec![0] } else { starts };
    let types = &rule.dmi_types;
    let mut evidence = Vec::new();
    for (i, start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(lines.len());
        let mut first = None;
        let mut last = 0;
        for n in *start..end {
            if let Some(m) = handle.captures(lines[n].trim()) {
                let dmi_type = m[1].parse::<u16>().unwrap_or(u16::MAX);
                if !types.iter().any(|t| u16::from(*t) == dmi_type) {
                    continue;
                }
                let block_end = (n + 1..end)
                    .find(|j| handle.is_match(lines[*j].trim()))
                    .unwrap_or(end);
                if block_end <= n + 1 {
                    continue;
                }
                first.get_or_insert(n);
                last = block_end;
            }
        }
        if let Some(first) = first {
            while last > first + 1 && lines[last - 1].trim().is_empty() {
                last -= 1;
            }
            if last > first + 1 {
                evidence.push(Evidence {
                    file: source.into(),
                    line_no: first + 1,
                    line: lines[first].into(),
                    context: lines[first + 1..last].iter().map(|s| (*s).into()).collect(),
                });
            }
        }
    }
    let hit = evidence.last()?;
    let mut devices = Vec::new();
    if types.contains(&17) {
        let text = format!("{}\n{}", hit.line, hit.context.join("\n"));
        let lines: Vec<_> = text.lines().collect();
        for (n, line) in lines.iter().enumerate() {
            if let Some(m) = handle.captures(line.trim())
                && &m[1] == "17"
            {
                let end = (n + 1..lines.len())
                    .find(|j| handle.is_match(lines[*j].trim()))
                    .unwrap_or(lines.len());
                let data = fields(&lines[n + 1..end].join("\n"));
                if data.is_empty()
                    || data
                        .get("Size")
                        .is_some_and(|s| s.eq_ignore_ascii_case("No Module Installed"))
                {
                    continue;
                }
                let field = |k: &str| value(data.get(k).map_or("", String::as_str));
                let mut dimm = Dimm {
                    brand: field("Manufacturer"),
                    model: field("Part Number"),
                    serial: field("Serial Number"),
                    size: field("Size"),
                    kind: field("Type"),
                    ..Dimm::default()
                };
                compatibility(&mut dimm, model, compatibility_rule);
                devices.push(dimm);
            }
        }
    }
    Some(Memory {
        title: rule.result.clone(),
        evidence,
        devices,
        source_url: compatibility_rule.source_url.clone(),
        collected_on: compatibility_rule.collected_on.clone(),
    })
}
pub fn collect(
    logs: &Logs<'_>,
    diagnostics: &Diagnostics,
    model: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<Memory>, String> {
    let rule = &diagnostics.memory;
    let source = &rule.source;
    let lower_source = source.to_lowercase();
    let suffix = format!("/{lower_source}");
    let mut paths: Vec<_> = logs
        .paths
        .iter()
        .filter(|p| {
            let s = logs.relative(p).to_lowercase();
            s == lower_source || s.ends_with(&suffix)
        })
        .collect();
    if let Some(exact) = paths
        .iter()
        .find(|p| logs.relative(p).eq_ignore_ascii_case(source))
    {
        paths = vec![*exact];
    }
    if paths.len() != 1 {
        warnings.push(if paths.is_empty() {
            format!("未提供 {source}，内存信息未生成。")
        } else {
            format!("发现多个 {source}，无法确认唯一采集来源，已省略内存信息。")
        });
        return Ok(None);
    }
    let path = paths[0];
    let result = match logs.text(path) {
        Ok(text) => parse(
            &text,
            &logs.evidence_path(path),
            rule,
            model,
            &diagnostics.memory_compatibility,
        ),
        Err(e) => {
            warnings.push(e);
            None
        }
    };
    analyzer::check_cancel(logs.cancel)?;
    if result.is_none() {
        warnings.push(format!("{source} 未包含有效内存信息，已省略该项。"));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compatibility_preserves_exact_part_capacity_and_duplicate_dimms() {
        let d = &crate::rules::builtin().unwrap().diagnostics;
        let mut text = "# dmidecode 3.6\n".to_owned();
        for (handle, size, part) in [
            (1, "16 GB", "M425R2GA3BB0-CQKOL"),
            (2, "16 GB", "M425R2GA3BB0-CQKOL"),
            (3, "8 GB", "M425R2GA3BB0-CQKOL"),
            (4, "16 GB", "M425R2GA3BB0-CQKOL-OTHER"),
            (5, "16 GB", "Not Specified"),
            (6, "No Module Installed", ""),
        ] {
            text += &format!(
                "Handle 0x{handle:02}, DMI type 17, 92 bytes\nMemory Device\n Size: {size}\n Manufacturer: Samsung <test>\n Part Number: {part}\n Serial Number: SAME\n Type: DDR5\n"
            );
        }
        let memory = parse(
            &text,
            "cmd/dmidecode.log",
            &d.memory,
            "DXP4800 Plus",
            &d.memory_compatibility,
        )
        .unwrap();
        assert_eq!(
            memory
                .devices
                .iter()
                .map(|d| d.status.as_str())
                .collect::<Vec<_>>(),
            ["已列入", "已列入", "规格待核对", "未列入", "无法核对"]
        );
        assert_eq!(memory.evidence.len(), 1);
        assert_eq!(capacity("32768 MB"), capacity("32 GB"));
        assert_eq!(capacity("18446744073709551615 TB"), None);
        let truncated = "Handle 0x01, DMI type 17, 92 bytes";
        assert!(parse(truncated, "x", &d.memory, "x", &d.memory_compatibility).is_none());
    }
}
