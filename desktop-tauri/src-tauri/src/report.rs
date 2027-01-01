use crate::analyzer::Scan;
use std::{borrow::Cow, fmt::Write, path::Path};

const CSS: &str = include_str!("../assets/report.css");
const JS: &str = include_str!("../assets/report.js");

const PAGE_SIZE: usize = 50;
const CHUNK: usize = 64 * 1024;

// 章节共用一个缓冲区。格式化调用只返回 fmt::Error，保留首次写入失败的原始原因，
// 此后停止输出，只有 finish 成功的临时文件才允许发布。
pub(crate) struct Html<'a> {
    buffer: Vec<u8>,
    output: &'a mut dyn FnMut(&[u8]) -> Result<(), String>,
    status: Result<(), String>,
}
impl<'a> Html<'a> {
    fn new(output: &'a mut dyn FnMut(&[u8]) -> Result<(), String>) -> Self {
        Self {
            buffer: Vec::with_capacity(CHUNK),
            output,
            status: Ok(()),
        }
    }
    pub(crate) fn push_str(&mut self, text: &str) {
        let mut bytes = text.as_bytes();
        while !bytes.is_empty() && self.status.is_ok() {
            let size = (CHUNK - self.buffer.len()).min(bytes.len());
            self.buffer.extend_from_slice(&bytes[..size]);
            bytes = &bytes[size..];
            if self.buffer.len() == CHUNK {
                self.status = (self.output)(&self.buffer);
                self.buffer.clear();
            }
        }
    }
    // 开启脚本时 noscript 的正文只是一段文本，展开时才解析当前页。
    // 禁用脚本时浏览器直接展示全部证据。日志和标识仍须在写入时做 HTML 转义，
    // 既防止提前结束 noscript，也避免翻页时把原文当作标签解析。
    pub(crate) fn begin_evidence(&mut self, total: usize) {
        let _ = write!(
            self,
            r#"<div class="evidence-pages" data-groups="{total}"><noscript>"#
        );
    }
    pub(crate) fn page_break(&mut self, index: usize) -> bool {
        if index == 0 || !index.is_multiple_of(PAGE_SIZE) {
            return false;
        }
        self.push_str("</noscript><noscript>");
        true
    }
    pub(crate) fn end_evidence(&mut self) {
        self.push_str("</noscript></div>");
    }
    // 每页独立输出完整的表格或检测列表，禁用脚本时仍是合法 HTML。
    // 迭代器顺序由各章节决定，SMART 原始样本序号不随倒序分页而改变。
    pub(crate) fn record_pages<I: ExactSizeIterator>(
        &mut self,
        mut records: I,
        smart_disk: Option<usize>,
        mut render: impl FnMut(&mut Self, std::iter::Take<&mut I>),
    ) {
        let _ = write!(
            self,
            r#"<div class="record-pages" data-records="{}""#,
            records.len()
        );
        if let Some(index) = smart_disk {
            let _ = write!(
                self,
                r#" data-smart-disk="{index}" data-page-size="{PAGE_SIZE}""#
            );
        }
        self.push_str(">");
        for _ in (0..records.len()).step_by(PAGE_SIZE) {
            self.push_str("<noscript>");
            render(self, records.by_ref().take(PAGE_SIZE));
            self.push_str("</noscript>");
        }
        self.push_str("</div>");
    }
    fn finish(self) -> Result<(), String> {
        self.status?;
        if !self.buffer.is_empty() {
            (self.output)(&self.buffer)?;
        }
        Ok(())
    }
}
impl Write for Html<'_> {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.push_str(text);
        self.status
            .as_ref()
            .map(|_| ())
            .map_err(|_| std::fmt::Error)
    }
}

pub(crate) fn mcu_class(term: &str) -> &str {
    if term.to_ascii_lowercase().contains("mcu_ver") {
        " mcu-version"
    } else {
        ""
    }
}

pub fn escape(value: &str) -> Cow<'_, str> {
    let mut result = String::new();
    let mut start = 0;
    // 五个分隔符都是单字节 ASCII，切片边界不会落在多字节字符中间。
    for (i, byte) in value.bytes().enumerate() {
        let entity = match byte {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => continue,
        };
        if start == 0 {
            result.reserve(value.len() + entity.len());
        }
        result.push_str(&value[start..i]);
        result.push_str(entity);
        start = i + 1;
    }
    if start == 0 {
        return Cow::Borrowed(value);
    }
    result.push_str(&value[start..]);
    Cow::Owned(result)
}

// 保留现版报告的布局类、折叠证据、复制和内联资源。
// 只输出 Rust 已实际扫描的数据；未迁移的结构化章节不生成空结果冒充正常。
pub fn render(
    input: &Path,
    root: &Path,
    scan: &Scan,
    data: &crate::structured::Structured,
    elapsed_ms: u64,
    task_id: Option<&str>,
    mut output: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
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
        root.file_name().unwrap_or_default().to_string_lossy()
    } else {
        Cow::Borrowed(data.device.sn.as_str())
    };
    let title = escape(&title);
    let name = input.file_name().unwrap_or_default().to_string_lossy();
    let name = escape(&name);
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
    let mut html = Html::new(&mut output);
    let _ = write!(
        html,
        r##"<!DOCTYPE html>
<html lang="zh-CN"><head><meta charset="UTF-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{title} · 系统日志分析报告</title><style>{CSS}</style></head><body class="tauri-report"><div class="wrap">
<header class="report-header"><div class="report-heading"><h1>系统日志分析报告</h1><details class="report-origin" open><summary>报告详情</summary><div class="report-origin-body"><div class="source-name"><span>分析对象</span><span class="input-name">{name}</span></div><div class="meta"><span>工具 {version}</span><span>生成于 {now}</span></div></div></details></div>
{overview}
<div class="report-insights"><div class="report-statistics"><div class="summary"><span><strong class="num">{}</strong><span>命中分类</span></span><span><strong class="num">{}</strong><span>命中规则</span></span><span><strong class="num">{issues}</strong><span>规则命中记录</span></span></div><div class="scan-meta">扫描 {} 个文件 · 耗时 {:.2} 秒</div></div><div class="report-secondary">{attention}<div class="report-actions"><a href="{folder_link}" title="打开当前日志目录">打开日志目录</a>{source_action}<button type="button" data-path="{folder_path}" onclick="copyReportText(this.dataset.path)">复制路径</button></div></div></div></header>
<div class="report-tools"><div class="chapter-bar"><nav class="toc" aria-label="报告章节"><a href="#device-info">设备信息</a>"##,
        categories.len(),
        scan.rules.len(),
        scan.files,
        elapsed_ms as f64 / 1000.0,
        folder_path = escape(&root.to_string_lossy()),
    );
    for (id, label, show) in [
        ("disksec", "存储与磁盘", !data.layout.is_empty()),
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
    html.push_str(r##"</nav><button class="chapter-more" type="button" aria-expanded="false" aria-controls="chapter-menu" hidden><span>更多章节</span><svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true"><path d="m4 6 4 4 4-4"/></svg></button><div id="chapter-menu" class="chapter-menu" aria-label="全部报告章节" hidden></div></div></div>"##);
    if issues == 0 && data.apps.failures.is_empty() {
        html.push_str(r#"<p class="empty">未命中规则，不代表设备无故障。</p>"#);
    }
    for warning in &data.warnings {
        let _ = write!(html, r#"<p class="hint">{}</p>"#, escape(warning));
    }
    let mut rule_ids = vec![String::new(); scan.rules.len()];
    for (ci, category) in categories.iter().enumerate() {
        // 与下面渲染时使用的分类内序号一致，已归并的条目也占用序号。
        for (ri, (idx, _)) in scan
            .rules
            .iter()
            .enumerate()
            .filter(|(_, r)| r.rule.category == *category)
            .enumerate()
        {
            rule_ids[idx] = format!("rule-{ci}-{ri}");
        }
    }
    crate::report_sections::disks(&mut html, data, &rule_ids);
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
            crate::report_apps::render(&mut html, &data.apps, &categories);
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
                r#"<details class="fold-disk{fault}{mcu}" id="rule-{ci}-{ri}" data-t="{}"><summary><span>{warn}{}</span><span class="dsub">{}</span><span class="cnt">{} 条</span></summary>"#,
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
            html.begin_evidence(result.matches.len());
            for (index, evidence) in result.matches.iter().enumerate() {
                html.page_break(index);
                let _ = write!(
                    html,
                    r#"<div class="match"><div class="evidence-toolbar"><div class="loc">{} : 第 {} 行</div><button class="evidence-copy" type="button" onclick="copyEvidence(this)">复制本条证据</button></div><pre><span class="hl">{}</span>"#,
                    escape(&evidence.file),
                    evidence.line_no,
                    escape(&evidence.line)
                );
                for context in &evidence.context {
                    html.push_str("\n");
                    html.push_str(&escape(context));
                }
                html.push_str("</pre></div>");
            }
            html.end_evidence();
            html.push_str("</div></details>");
        }
        html.push_str("</section>");
    }
    if !apps_written && !data.apps.is_empty() {
        html.push_str(r#"<section class="report-section"><h2 id="appver">应用中心</h2>"#);
        crate::report_apps::render(&mut html, &data.apps, &categories);
        html.push_str("</section>");
    }
    let _ = write!(
        html,
        r#"<div class="foot">NAS诊断助手 {version}</div></div><script>{JS}</script></body></html>"#
    );
    html.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_keeps_utf8_bytes_and_stops_after_a_failed_chunk() {
        let text = "中".repeat(CHUNK);
        let mut bytes = Vec::new();
        let mut output = |part: &[u8]| {
            if bytes.len() == CHUNK {
                return Err("写入失败".to_string());
            }
            bytes.extend_from_slice(part);
            Ok(())
        };
        let mut html = Html::new(&mut output);
        html.push_str(&text);
        html.push_str("后续内容");
        assert_eq!(html.finish().unwrap_err(), "写入失败");
        assert_eq!(bytes, text.as_bytes()[..CHUNK]);
    }

    #[test]
    fn escape_preserves_unicode_and_escapes_each_delimiter_once() {
        assert!(matches!(escape("中文日志"), Cow::Borrowed(_)));
        assert_eq!(
            escape("<&\"'中文🙂>&lt;"),
            "&lt;&amp;&quot;&#39;中文🙂&gt;&amp;lt;"
        );
    }
}
