//! 内置规则唯一加载入口。只共享不可变定义与编译程序，命中、计数和诊断建议属于各任务。
pub(crate) mod apps;
pub mod boot;
pub mod device;
mod grouping;
mod hardware;
mod keywords;
pub(crate) mod memory;
mod memory_compatibility;
mod parameters;
pub(crate) mod scan;
pub(crate) mod scsi;
pub(crate) mod storage;

use aho_corasick::AhoCorasick;
use regex::{Regex, RegexBuilder, RegexSet, RegexSetBuilder};
use serde::Deserialize;
use std::{collections::BTreeMap, sync::OnceLock};

#[derive(Clone, Default, Deserialize)]
pub struct Keyword {
    pub term: String,
    pub result: String,
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub context_lines: usize,
    #[serde(default)]
    pub context_direction: String,
    #[serde(default)]
    pub major: bool,
    #[serde(default)]
    pub advice: String,
    #[serde(default)]
    pub search_direction: String,
    #[serde(default)]
    pub label: String,
}
#[derive(Clone)]
pub struct Rule {
    pub file: String,
    pub category: String,
    pub keyword: Keyword,
}
#[derive(Deserialize)]
struct FileGroup {
    name: String,
    category: String,
    keywords: Vec<Keyword>,
}
#[derive(Deserialize)]
pub struct MemoryRule {
    pub source: String,
    pub dmi_types: Vec<u8>,
    pub category: String,
    pub result: String,
}
#[derive(Deserialize)]
pub struct CompatibleMemory {
    pub model: String,
    pub capacity: String,
    #[serde(rename = "type")]
    pub kind: String,
}
#[derive(Deserialize)]
pub struct MemoryCompatibility {
    pub source_url: String,
    pub collected_on: String,
    pub models: BTreeMap<String, Vec<CompatibleMemory>>,
}
#[derive(Deserialize)]
pub struct McuRule {
    pub latest_versions: BTreeMap<String, u64>,
    pub below_template: String,
    pub equal_template: String,
    pub above_template: String,
}
#[derive(Deserialize)]
pub struct DiagnosticInfo {
    pub category: String,
    pub result: String,
    #[serde(default)]
    pub major: bool,
    pub advice: String,
}
#[derive(Deserialize)]
pub struct SataRule {
    pub models: Vec<String>,
    pub present_terms: Vec<String>,
    pub reference: String,
    #[serde(flatten)]
    pub info: DiagnosticInfo,
}
#[derive(Deserialize)]
pub struct Diagnostics {
    pub memory: MemoryRule,
    pub memory_compatibility: MemoryCompatibility,
    pub mcu: McuRule,
    pub sata_controller: SataRule,
    pub factory_space: DiagnosticInfo,
}
pub struct BuiltinRules {
    pub rules: Vec<Rule>,
    pub ignores: Vec<Regex>,
    pub diagnostics: Diagnostics,
    pub(crate) matchers: Vec<FileMatcher>,
}
// 同一文件组的字面词一次扫描，正则由 RegexSet 共享搜索；一行同规则多次出现仍只计一次。
// 纯 ASCII 行直接匹配；非 ASCII 仍按 Unicode 小写转换，不改用正则大小写折叠。
pub(crate) struct FileMatcher {
    file: String,
    service_alias: Option<&'static Regex>,
    pub indices: Vec<usize>,
    literals: Option<AhoCorasick>,
    literal_indices: Vec<usize>,
    patterns: RegexSet,
    pattern_indices: Vec<usize>,
}
impl FileMatcher {
    fn matches_file(&self, path: &str, basename: &str) -> bool {
        if self.file.contains('/') {
            path.contains(&self.file)
        } else {
            basename.starts_with(&self.file)
                || self
                    .service_alias
                    .is_some_and(|alias| alias.is_match(basename))
        }
    }

    pub(crate) fn matches(&self, line: &str, hits: &mut Vec<usize>) {
        if let Some(literals) = &self.literals {
            // 纯正则组无需逐行转换大小写。单个字面词每行只计一次，命中即可停止。
            let text = literal_text(line);
            if literals.is_match(text.as_ref()) {
                if let [index] = self.literal_indices.as_slice() {
                    hits.push(*index);
                } else {
                    for hit in literals.find_overlapping_iter(text.as_ref()) {
                        hits.push(self.literal_indices[hit.pattern().as_usize()]);
                    }
                }
            }
        }
        // 大多数行不命中，先用无分配查询，命中时才构造完整的匹配集合。
        if self.pattern_indices.is_empty() || !self.patterns.is_match(line) {
            return;
        }
        if let [index] = self.pattern_indices.as_slice() {
            hits.push(*index);
            return;
        }
        hits.extend(
            self.patterns
                .matches(line)
                .iter()
                .map(|i| self.pattern_indices[i]),
        );
    }
}

impl BuiltinRules {
    fn app_category(&self, service: &str) -> &str {
        if service.is_empty() {
            return "-";
        }
        let basename = format!("{service}.slog");
        self.matchers
            .iter()
            .find(|matcher| matcher.matches_file("", &basename))
            .and_then(|matcher| matcher.indices.first())
            .map_or("-", |index| self.rules[*index].category.as_str())
    }
}
fn literal_text(line: &str) -> std::borrow::Cow<'_, str> {
    if line.is_ascii() {
        std::borrow::Cow::Borrowed(line)
    } else {
        std::borrow::Cow::Owned(line.to_lowercase())
    }
}
// Go/RE2 的 Perl 简写字符类与词边界是 ASCII，Rust 默认是 Unicode。
// 只在编译时展开这些简写，保留原规则和 Unicode 大小写折叠；不能整体关闭 Unicode，
// 否则中文规则、否定字符类和 ſ/S 等折叠会改变语义。转义反斜杠按原样保留。
pub(crate) fn re2_regex(pattern: &str, case_insensitive: bool) -> Result<Regex, regex::Error> {
    RegexBuilder::new(&re2_source(pattern))
        .case_insensitive(case_insensitive)
        .build()
}
fn re2_source(pattern: &str) -> String {
    let mut source = String::with_capacity(pattern.len());
    let mut chars = pattern.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            source.push(ch);
            continue;
        }
        match chars.next() {
            Some('d') => source.push_str("[0-9]"),
            Some('D') => source.push_str("[^0-9]"),
            Some('s') => source.push_str(r"[\t\n\f\r ]"),
            Some('S') => source.push_str(r"[^\t\n\f\r ]"),
            Some('w') => source.push_str("[0-9A-Za-z_]"),
            Some('W') => source.push_str("[^0-9A-Za-z_]"),
            Some('b') => source.push_str(r"(?-u:\b)"),
            Some('B') => source.push_str(r"(?-u:\B)"),
            Some(other) => {
                source.push('\\');
                source.push(other);
            }
            None => source.push('\\'),
        }
    }
    source
}
fn compile(pattern: &str) -> Result<Regex, String> {
    re2_regex(pattern, true).map_err(|e| format!("内置规则正则无效：{e}"))
}
fn normalize_map<T>(map: BTreeMap<String, T>) -> Result<BTreeMap<String, T>, String> {
    let mut out = BTreeMap::new();
    for (model, value) in map {
        let key = crate::structured::model_key(&model);
        if key.is_empty() || out.insert(key, value).is_some() {
            return Err("内置诊断规则含空型号或重复的归一化型号，请修正规则后重新构建。".into());
        }
    }
    Ok(out)
}
fn nonempty(values: &[&str]) -> bool {
    values.iter().all(|s| !s.trim().is_empty())
}
fn validate_info(info: &DiagnosticInfo) -> bool {
    nonempty(&[&info.category, &info.result, &info.advice])
}

// OnceLock 只初始化一次，按体积优化校验和编译，逐行匹配沿用 Release 的速度优化。
#[cfg_attr(not(debug_assertions), optimize(size))]
fn load() -> Result<BuiltinRules, String> {
    // 规则定义由 Rust 源码维护；旧版 JSON 不参与新版构建或运行。
    // 各任务单独保存结果，避免互相污染建议和计数。
    let mut diagnostics = parameters::diagnostics();
    let memory = &mut diagnostics.memory;
    memory.source = memory.source.replace('\\', "/");
    if memory.source.is_empty()
        || memory
            .source
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
        || memory.source.contains([':', '\0'])
        || memory.dmi_types.is_empty()
        || !nonempty(&[&memory.category, &memory.result])
    {
        return Err(
            "内置内存采集参数无效，source 必须是包内相对路径且 dmi_types 不能为空。".into(),
        );
    }
    let compatibility = &mut diagnostics.memory_compatibility;
    let url = tauri::Url::parse(&compatibility.source_url)
        .map_err(|e| format!("内置内存兼容来源无效：{e}"))?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || time::Date::parse(
            &compatibility.collected_on,
            time::macros::format_description!("[year]-[month]-[day]"),
        )
        .is_err()
        || compatibility.models.is_empty()
    {
        return Err("内置内存兼容快照必须包含有效官网 HTTPS 地址、采集日期和机型。".into());
    }
    compatibility.models = normalize_map(std::mem::take(&mut compatibility.models))?;
    for entries in compatibility.models.values() {
        for entry in entries {
            if entry.model.trim().is_empty() || crate::memory::capacity(&entry.capacity).is_none() {
                return Err("内置内存兼容条目的型号或容量无效。".into());
            }
        }
    }
    let mcu = &mut diagnostics.mcu;
    mcu.latest_versions = normalize_map(std::mem::take(&mut mcu.latest_versions))?;
    if mcu.latest_versions.is_empty()
        || mcu.latest_versions.values().any(|v| *v == 0)
        || [
            &mcu.below_template,
            &mcu.equal_template,
            &mcu.above_template,
        ]
        .iter()
        .any(|s| {
            s.trim().is_empty()
                || s.replace("{version}", "")
                    .replace("{latest}", "")
                    .contains(['{', '}'])
        })
    {
        return Err("内置 MCU 型号版本基准或提示模板无效。".into());
    }
    let sata = &mut diagnostics.sata_controller;
    sata.models = sata
        .models
        .iter()
        .map(|s| crate::structured::model_key(s))
        .collect();
    if sata.models.is_empty()
        || sata.models.iter().any(String::is_empty)
        || sata.present_terms.is_empty()
        || sata.present_terms.iter().any(|s| s.trim().is_empty())
        || sata.reference.trim().is_empty()
        || !validate_info(&sata.info)
        || !validate_info(&diagnostics.factory_space)
    {
        return Err("内置 SATA/factory 诊断参数不完整，请修正后重新构建。".into());
    }
    let mut rules = Vec::new();
    let mut matchers = Vec::new();
    for group in keywords::file_groups() {
        let (mut literals, mut patterns) = (Vec::new(), Vec::new());
        let (mut literal_indices, mut pattern_indices) = (Vec::new(), Vec::new());
        let start = rules.len();
        for keyword in group.keywords {
            if keyword.regex {
                patterns.push(re2_source(&keyword.term));
                pattern_indices.push(rules.len());
            } else {
                literals.push(keyword.term.to_lowercase());
                literal_indices.push(rules.len());
            }
            rules.push(Rule {
                file: group.name.clone(),
                category: group.category.clone(),
                keyword,
            });
        }
        matchers.push(FileMatcher {
            service_alias: keywords::service_alias(&group.name),
            file: group.name,
            indices: (start..rules.len()).collect(),
            literals: if literals.is_empty() {
                None
            } else {
                Some(
                    AhoCorasick::builder()
                        .ascii_case_insensitive(true)
                        .build(&literals)
                        .map_err(|e| format!("内置关键词无效：{e}"))?,
                )
            },
            literal_indices,
            patterns: RegexSetBuilder::new(&patterns)
                .case_insensitive(true)
                .build()
                .map_err(|e| format!("内置规则正则无效：{e}"))?,
            pattern_indices,
        });
    }
    let ignores = parameters::IGNORE_PATTERNS
        .iter()
        .map(|p| compile(p))
        .collect::<Result<_, _>>()?;
    Ok(BuiltinRules {
        rules,
        ignores,
        diagnostics,
        matchers,
    })
}
pub fn builtin() -> Result<&'static BuiltinRules, String> {
    static BUILTIN: OnceLock<Result<BuiltinRules, String>> = OnceLock::new();
    BUILTIN.get_or_init(load).as_ref().map_err(Clone::clone)
}

// 所有业务规则从同一入口执行；采集器输出类型化证据，报告只消费结果。
// 显式顺序保留设备身份先于兼容性、历史定位先于归并的约束，无需动态注册或规则 DSL。
pub(crate) fn evaluate(
    logs: &device::Logs<'_>,
    scan: &mut crate::analyzer::Scan,
) -> Result<device::Structured, String> {
    let rules = builtin()?;
    let mut data = device::collect_snapshot(logs, scan)?;
    data.memory = memory::collect(
        logs,
        &rules.diagnostics,
        &data.device.model,
        &mut data.warnings,
    )?;
    hardware::collect(
        logs,
        &rules.diagnostics,
        &data.device.model,
        scan,
        &mut data.warnings,
    )?;
    data.apps = apps::collect(logs, rules, &mut data.warnings)?;
    // 开关机只追加专项结论（无关键词来源文件），存储归并只处理普通关键词。
    // 两者共享只读日志，独立收集结果，按原顺序合并。取消也要等任务内线程退出。
    let has_syslog = logs.primary_paths().any(|path| {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("syslog"))
    });
    std::thread::scope(|scope| -> Result<(), String> {
        let collect_boot = || {
            let mut rules = Vec::new();
            let mut warnings = Vec::new();
            let events = boot::collect(logs, &mut rules, &mut warnings)?;
            Ok::<_, String>((events, rules, warnings))
        };
        if has_syslog
            && let Ok(worker) = std::thread::Builder::new().spawn_scoped(scope, collect_boot)
        {
            let mut storage_warnings = Vec::new();
            let storage = storage::collect(logs, &data.disks, scan, &mut storage_warnings);
            let (events, rules, warnings) = worker
                .join()
                .map_err(|_| "开关机分析线程异常退出，请重新分析。")??;
            data.boots = events;
            scan.rules.extend(rules);
            data.warnings.extend(warnings);
            data.storage = storage?;
            data.warnings.extend(storage_warnings);
        } else {
            data.boots = boot::collect(logs, &mut scan.rules, &mut data.warnings)?;
            data.storage = storage::collect(logs, &data.disks, scan, &mut data.warnings)?;
        }
        Ok(())
    })?;
    (data.layout, data.storage.capture) = storage::layout::collect(logs, &data)?;
    storage::system::link_diagnostics(&mut data, scan);
    crate::analyzer::check_cancel(logs.cancel)?;
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::compile;

    #[test]
    fn bulk_matchers_preserve_per_rule_unicode_overlap_and_count_semantics() {
        let builtin = super::builtin().unwrap();
        for line in [
            "前mcu_ver:13後",
            "BTRFS error (device dm-0): parent transid verify failed",
            "sd 0:0:0:0: [sda] tag#7 FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK",
            "BUG: kernel NULL pointer dereference BUG: kernel NULL pointer dereference",
            "POSTGRES No space left on device",
            "cloudhttp/doh/alidns connect: network is unreachable",
            "cloudhttp/client lookup center.ugnas.com: Temporary failure in name resolution",
            "ſYSTEM",
            "１２３４５６７８９０",
            "unmarked removeDevice faultyDevice",
            "",
        ] {
            let lower = line.to_lowercase();
            for matcher in &builtin.matchers {
                let mut actual = Vec::new();
                matcher.matches(line, &mut actual);
                actual.sort_unstable();
                actual.dedup();
                let expected: Vec<_> = matcher
                    .indices
                    .iter()
                    .copied()
                    .filter(|&i| {
                        let kw = &builtin.rules[i].keyword;
                        if kw.regex {
                            compile(&kw.term).unwrap().is_match(line)
                        } else {
                            lower.contains(&kw.term.to_lowercase())
                        }
                    })
                    .collect();
                assert_eq!(actual, expected, "{}: {line}", matcher.file);
            }
        }
    }

    #[test]
    fn shared_rules_preserve_go_ascii_classes_and_unicode_case_folding() {
        // 期望值已用 Go regexp 实跑核对；只改变字符类和边界，不关闭 Unicode 大小写折叠。
        for (pattern, text, expected) in [
            (r"\bmcu_ver\s*:\s*([0-9]+)\b", "前mcu_ver:13後", true),
            (r"\d{10,}", "１２３４５６７８９０", false),
            (r"\s", "\u{a0}", false),
            (r"\s", "\u{b}", false),
            (r"\w", "ſ", true),
            (r"(?-i:\w)", "ſ", false),
            (r"\bSYSTEM\b", "前ſYSTEM後", false),
            (r"\\d", r"\d", true),
            (r"[\da]+", "12aaa", true),
            (r"[\da]+", "１２", false),
        ] {
            assert_eq!(
                compile(pattern).unwrap().is_match(text),
                expected,
                "{pattern}: {text}"
            );
        }
    }
}
