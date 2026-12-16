use crate::analyzer::Scan;
use std::{fmt::Write, path::Path};

const CSS: &str = include_str!("../assets/report.css");
const JS: &str = include_str!("../assets/report.js");

pub(crate) fn mcu_class(term: &str) -> &str {
    if term.to_ascii_lowercase().contains("mcu_ver") {
        " mcu-version"
    } else {
        ""
    }
}

pub fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

// 保留现版报告的布局类、折叠证据、搜索、复制和内联资源。
// 只输出 Rust 已实际扫描的数据；未迁移的结构化章节不生成空结果冒充正常。
pub fn render(
    input: &Path,
    root: &Path,
    scan: &Scan,
    data: &crate::structured::Structured,
    elapsed_ms: u64,
    task_id: Option<&str>,
) -> String {
    let folder_link = task_id
        .filter(|id| crate::paths::valid_report_task_id(id))
        .map_or_else(
            || "../".to_owned(),
            |id| format!("nasdiag-tauri-report://open-folder/{id}"),
        );
    let source_action = task_id
        .filter(|id| crate::paths::valid_report_task_id(id))
        .filter(|_| !input.is_dir() && crate::analyzer::is_archive(input))
        .map_or(String::new(), |id| {
            format!(r#"<a href="nasdiag-tauri-report://locate-source/{id}">定位日志包</a>"#)
        });
    let mut categories: Vec<&str> = Vec::new();
    for r in &scan.rules {
        if r.rule.category != "lsblk" && !categories.contains(&r.rule.category.as_str()) {
            categories.push(&r.rule.category);
        }
    }
    let issues: usize = scan.rules.iter().map(|r| r.count).sum();
    let title = if data.device.sn.is_empty() {
        escape(&root.file_name().unwrap_or_default().to_string_lossy())
    } else {
        escape(&data.device.sn)
    };
    let name = escape(&input.file_name().unwrap_or_default().to_string_lossy());
    let clock =
        time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    let now = clock
        .format(
            &time::format_description::parse_borrowed::<2>(
                "[year]-[month]-[day] [hour]:[minute]:[second]",
            )
            .unwrap(),
        )
        .unwrap();
    let version = env!("CARGO_PKG_VERSION");
    let mut overview = String::new();
    crate::report_sections::device(&mut overview, data);
    let mut attention = String::new();
    crate::report_sections::attention(&mut attention, scan, data, &categories);
    let mut html = format!(
        r##"<!DOCTYPE html>
<html lang="zh-CN"><head><meta charset="UTF-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{title} · 系统日志分析报告</title><style>{CSS}</style></head><body class="tauri-report"><div class="wrap">
<header class="report-header"><div class="report-heading"><div class="report-heading-title"><h1>系统日志分析报告</h1><div class="source-name"><span>分析对象</span><span class="input-name">{name}</span></div></div><div class="meta"><span>工具 {version}</span><span>生成于 {now}</span></div></div>
{overview}
<div id="report-details" class="report-details" hidden><dl><div><dt>分析对象</dt><dd>{}</dd></div><div><dt>日志目录</dt><dd id="folderPath">{}</dd></div><div><dt>过滤噪声</dt><dd>{} 行</dd></div></dl></div>
<div class="report-insights"><div class="report-statistics"><div class="summary"><span><strong class="num">{}</strong><span>命中分类</span></span><span><strong class="num">{}</strong><span>命中规则</span></span><span><strong class="num">{issues}</strong><span>规则命中记录</span></span></div><div class="scan-meta">扫描 {} 个文件 · 耗时 {:.2} 秒</div></div><div class="report-secondary">{attention}<div class="report-actions"><button type="button" aria-controls="report-details" aria-expanded="false" onclick="toggleReportDetails(this)">查看详情</button><a href="{folder_link}" title="打开当前日志目录">打开日志目录</a>{source_action}<button type="button" onclick="copyText('folderPath')">复制路径</button></div></div></div></header>
<div class="report-tools"><div class="chapter-bar"><nav class="toc" aria-label="报告章节"><a href="#device-info">设备信息</a>"##,
        escape(&input.to_string_lossy()),
        escape(&root.to_string_lossy()),
        scan.ignored,
        categories.len(),
        scan.rules.len(),
        scan.files,
        elapsed_ms as f64 / 1000.0
    );
    for (id, label, show) in [
        ("disksec", "磁盘与SMART", !data.disks.is_empty()),
        ("raidsec", "RAID 成员状态", !data.raids.is_empty()),
        ("diskdiag", "硬盘诊断", true),
        ("sysinfo", "系统信息", true),
    ] {
        if show {
            let _ = write!(html, r##"<a href="#{id}">{label}</a>"##);
        }
    }
    for (i, category) in categories.iter().enumerate() {
        let fault = if scan
            .rules
            .iter()
            .any(|r| r.rule.category == *category && r.rule.keyword.major)
        {
            r#" class="fault""#
        } else {
            ""
        };
        let count: usize = scan
            .rules
            .iter()
            .filter(|r| r.rule.category == *category)
            .map(|r| r.count)
            .sum();
        let _ = write!(
            html,
            r##"<a href="#cat{i}"{fault}>{}（{count}）</a>"##,
            escape(category)
        );
    }
    if !data.apps.is_empty() && !categories.contains(&"应用中心") {
        html.push_str(r##"<a href="#appver">应用中心</a>"##);
    }
    html.push_str(r##"</nav><button class="chapter-more" type="button" aria-expanded="false" aria-controls="chapter-menu" hidden><span>更多章节</span><svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true"><path d="m4 6 4 4 4-4"/></svg></button><div id="chapter-menu" class="chapter-menu" aria-label="全部报告章节" hidden></div></div><div class="report-search" role="search"><span id="report-search-status" role="status" aria-live="polite" aria-atomic="true">搜索范围：磁盘、诊断条目与日志原文</span><div class="search-field"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" aria-hidden="true"><circle cx="10.8" cy="10.8" r="6.8"/><path d="m16 16 4.5 4.5"/></svg><input id="q" type="search" aria-label="搜索磁盘、诊断条目、来源文件及日志原文" placeholder="搜索关键词或原文" aria-describedby="report-search-status"><button id="search-clear" type="button" hidden>清空</button></div></div></div>"##);
    if issues == 0 {
        html.push_str(r#"<p class="empty">未命中规则，不代表设备无故障。</p>"#);
    }
    for warning in &data.warnings {
        let _ = write!(html, r#"<p class="hint">{}</p>"#, escape(warning));
    }
    crate::report_sections::disks(&mut html, data);
    crate::report_sections::system(&mut html, data);
    let mut apps_written = false;
    for (ci, category) in categories.iter().enumerate() {
        let fault = if scan
            .rules
            .iter()
            .any(|r| r.rule.category == *category && r.rule.keyword.major)
        {
            r#" class="fault""#
        } else {
            ""
        };
        let _ = write!(
            html,
            r#"<section class="report-section"><h2 id="cat{ci}"{fault}>{}</h2>"#,
            escape(category)
        );
        if *category == "应用中心" {
            crate::report_sections::apps(&mut html, data);
            apps_written = true;
        }
        crate::report_storage::groups(&mut html, &data.storage, category, ci, scan);
        for (ri, result) in scan
            .rules
            .iter()
            .filter(|r| r.rule.category == *category)
            .enumerate()
            .filter(|(_, r)| !r.grouped)
        {
            let kw = &result.rule.keyword;
            let fault = if kw.major { " fault" } else { "" };
            let mcu = mcu_class(&kw.term);
            let warn = if kw.major {
                r#"<span class="fic">⚠</span> "#
            } else {
                ""
            };
            let _ = write!(
                html,
                r#"<details class="fold-disk{fault}{mcu}" id="rule-{ci}-{ri}" data-report-search data-t="{}"><summary><span>{warn}{}</span><span class="dsub">{}</span><span class="cnt">{} 条</span></summary>"#,
                escape(&format!("{} {}", kw.term, kw.result).to_lowercase()),
                escape(&kw.result),
                if mcu.is_empty() {
                    escape(&kw.term)
                } else {
                    "固件版本记录".into()
                },
                result.count
            );
            html.push_str(r#"<div class="fold-body">"#);
            if !mcu.is_empty() {
                let _ = write!(
                    html,
                    r#"<div class="loc">匹配规则 <code>{}</code></div>"#,
                    escape(&kw.term)
                );
            }
            if !kw.advice.is_empty() {
                let _ = write!(html, r#"<p class="hint">{}</p>"#, escape(&kw.advice));
            }
            for evidence in &result.matches {
                let _ = write!(
                    html,
                    r#"<div class="match"><div class="evidence-toolbar"><div class="loc">{} : 第 {} 行</div><button class="evidence-copy" type="button" onclick="copyEvidence(this)" data-search-ignore>复制本条证据</button></div><pre><span class="hl">{}</span>"#,
                    escape(&evidence.file),
                    evidence.line_no,
                    escape(&evidence.line)
                );
                for context in &evidence.context {
                    html.push('\n');
                    html.push_str(&escape(context));
                }
                html.push_str("</pre></div>");
            }
            html.push_str("</div></details>");
        }
        html.push_str("</section>");
    }
    if !apps_written && !data.apps.is_empty() {
        html.push_str(r#"<section class="report-section"><h2 id="appver">应用中心</h2>"#);
        crate::report_sections::apps(&mut html, data);
        html.push_str("</section>");
    }
    let _ = write!(
        html,
        r#"<div class="foot">NAS诊断助手 {version}</div></div><script>{JS}</script></body></html>"#
    );
    html
}
