//! 存储结果展示。保留现版 fold-disk / rec / smart-table / identity-candidates 的样式和交互。
use crate::{
    analyzer::Evidence,
    report::{escape as e, mcu_class},
    report_sections::copy_field,
    rules::storage::{
        Candidate, Identity, Storage,
        database::{self, Database, DiskHistory},
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

fn cell(html: &mut crate::report::Html<'_>, text: &str, warning: bool) {
    let class = if warning {
        r#" style="color:#b91c1c;font-weight:700;background:#fee2e2""#
    } else {
        ""
    };
    let _ = write!(
        html,
        "<td{class}>{}</td>",
        e(if text.is_empty() { "-" } else { text })
    );
}
fn badge(html: &mut crate::report::Html<'_>, warnings: &[String]) {
    if !warnings.is_empty() {
        let _ = write!(
            html,
            r#" <span class="dbad">⚠ {}</span>"#,
            e(&warnings.join(" · "))
        );
    }
}
fn disk_summary(
    html: &mut crate::report::Html<'_>,
    disk: &DiskHistory,
    max_detection_count: Option<usize>,
) {
    let count = disk.records.len();
    let _ = write!(
        html,
        r#"<details class="fold-disk" data-report-search><summary class="disk-info"><span>硬盘#{}：{}</span><span class="dsub">{}（{}）</span><span class="dsub">{} {} 条</span>"#,
        disk.id,
        copy_field(&disk.model, "型号"),
        copy_field(&disk.serial, "序列号"),
        e(&disk.size_text()),
        if max_detection_count.is_some() {
            "SMART检测"
        } else {
            "完整记录"
        },
        count
    );
    // 沿用 WinUI 的整数阈值；没有检测记录的盘不参与这条提醒。
    if let Some(max) = max_detection_count
        && count > 0
        && count < max / 2
    {
        let _ = write!(
            html,
            r#"<span class="dbad">⚠ 检测次数远低于其他盘（最多 {max} 次）——可能提前停止上报（早期故障信号）</span>"#,
        );
    }
    badge(html, &disk.warnings());
    html.push_str(r#"</summary><div class="fold-body">"#);
}
pub fn database(html: &mut crate::report::Html<'_>, storage: &Storage) {
    let db = &storage.database;
    if !storage.notice.is_empty() {
        let _ = write!(html, r#"<p class="hint">{}</p>"#, e(&storage.notice));
        return;
    }
    // 现版 v2.2.1 / v2.2.2 已隐藏与 SMART 表重复的结论、CRC 面板；迁移不重新展示。
    if !storage.timeline.is_empty() {
        let _ = write!(
            html,
            r#"<details class="fold-disk" data-report-search><summary><span>诊断事件时间线</span><span class="cnt">{} 条</span></summary><div class="fold-body"><div class="disk-item"><div class="disk-head">诊断事件时间线（最新 → 最早，共 {} 条，展示最新 60 条）</div><p>包含需结合上下文核对的状态，不代表均为故障。</p>"#,
            storage.timeline.len(),
            storage.timeline.len()
        );
        for event in storage.timeline.iter().take(60) {
            let color = match event.kind {
                "state" => "#64748b",
                "db" => "#c62828",
                "slog" => "#ef6c00",
                _ => "#1565c0",
            };
            let _ = write!(
                html,
                r#"<div style="margin:6px 0;padding:6px 10px;border-left:3px solid {color};background:#f9fafb;border-radius:4px;font-size:12.5px"><b style="color:#1565c0">{}</b> [{}] {}</div>"#,
                e(&event.clock),
                e(&event.source),
                e(&event.text)
            );
        }
        html.push_str("</div></div></details>");
    }
    // 明细有显示上限，系统盘摘要所指向的行始终保留，以免产生无效跳转。
    let linked: BTreeSet<_> = storage
        .system
        .disks
        .values()
        .flat_map(|disk| disk.alerts.values())
        .filter_map(|(_, target)| match target {
            crate::rules::storage::system::Target::Finding(index) => Some(*index),
            _ => None,
        })
        .chain(
            storage
                .archive
                .alerts
                .values()
                .chain(storage.archive.pool_alerts.values())
                .flatten()
                .map(|alert| alert.finding),
        )
        .collect();
    for (title, state, service) in [
        ("内核异常", false, false),
        ("SATA 链路状态", true, false),
        ("存储服务异常", false, true),
        ("存储服务状态", true, true),
    ] {
        let mut findings: Vec<_> = storage
            .findings
            .iter()
            .enumerate()
            .filter(|(_, f)| f.state == state && (f.source_kind == "slog") == service)
            .collect();
        findings.sort_by_key(|(_, f)| std::cmp::Reverse(f.at));
        if findings.is_empty() {
            continue;
        }
        let _ = write!(
            html,
            r#"<details class="fold-disk" data-report-search><summary><span>{}</span><span class="cnt">{} 条</span></summary><div class="fold-body">"#,
            e(title),
            findings.len()
        );
        let mut files = std::collections::BTreeMap::<&str, Vec<_>>::new();
        for (index, finding) in findings {
            files
                .entry(&finding.evidence.file)
                .or_default()
                .push((index, finding));
        }
        let _ = write!(
            html,
            r#"<div class="disk-item"><div class="disk-head">{}（按文件折叠，证据行最新在前）</div>"#,
            e(title)
        );
        if state {
            html.push_str(
                "<p>这些记录只表示状态，需结合设备和上下文核对，不能单独判定故障或阵列剔除。</p>",
            );
        }
        let (border, background, text_color) = if state {
            ("#64748b", "#f1f5f9", "#475569")
        } else {
            ("#ef4444", "#fef2f2", "#b91c1c")
        };
        html.push_str(r#"<div style="max-height:60vh;overflow-y:auto">"#);
        let mut shown = 0;
        for (source, mut findings) in files {
            findings.sort_by_key(|(_, f)| std::cmp::Reverse(f.evidence.line_no));
            let first = findings
                .iter()
                .map(|(_, f)| f.evidence.line_no)
                .min()
                .unwrap_or(0);
            let last = findings
                .iter()
                .map(|(_, f)| f.evidence.line_no)
                .max()
                .unwrap_or(0);
            let _ = write!(
                html,
                r#"<details class="fold-disk"><summary><span>{}</span><span class="dsub">行 {}–{}</span><span class="cnt">{} 条</span></summary><div class="fold-body">"#,
                e(source),
                first,
                last,
                findings.len()
            );
            for (index, finding) in findings {
                if shown >= 300 && !linked.contains(&index) {
                    continue;
                }
                shown += 1;
                let clock = crate::structured::timestamp(&finding.evidence.line);
                let _ = write!(
                    html,
                    r#"<div id="disk-finding-{index}" style="margin:6px 0;padding:6px 10px;border-left:3px solid {border};background:{background};border-radius:4px;font-size:12.5px"><b style="color:{text_color}">#{}</b> <span style="color:#6b7280">{} {}</span><br><span>{}</span></div>"#,
                    finding.evidence.line_no,
                    e(&clock),
                    e(&finding.title),
                    e(&finding.evidence.line.chars().take(300).collect::<String>())
                );
            }
            html.push_str("</div></details>");
        }
        if shown >= 300 {
            html.push_str(
                r#"<p class="hint">明细保留前 300 条及硬盘关联记录，其余记录已计入总数。</p>"#,
            );
        }
        html.push_str("</div></div></div></details>");
    }
    if !db.disks.is_empty() {
        html.push_str(r#"<details class="fold-disk" data-report-search><summary><span>数据库分析</span></summary><div class="fold-body"><div class="disk-item"><div class="disk-head">storage_db 数据库分析（按硬盘聚合，含每块盘全部 SMART 检测历史）</div>"#);
        let _ = write!(
            html,
            "<p>SMART 检测失败记录（status=6）：{} 条</p>",
            db.failures
        );
        let max = db.disks.iter().map(|disk| disk.records.len()).max();
        for (index, disk) in db.disks.iter().enumerate() {
            disk_summary(html, disk, max);
            let _ = write!(
                html,
                r#"<div class="loc">注册 {} · 最后注册 {}</div>"#,
                e(&database::human_time(&disk.created)),
                e(&database::human_time(&disk.last_registered))
            );
            if !disk.records.is_empty() {
                let nvme = disk.kind.eq_ignore_ascii_case("nvme");
                html.push_str(r#"<div class="table-scroll" style="max-height:320px;margin-top:6px"><table class="smart-table"><thead><tr><th>时间节点</th><th>类型</th><th>状态</th>"#);
                if nvme {
                    html.push_str("<th>已用寿命</th><th>可用备用空间</th><th>不安全断电</th><th>累计写入</th><th>介质错误</th>");
                } else {
                    html.push_str("<th>Raw_Read_Error_Rate(id1)*</th><th>重映射(id5)</th><th>待映射(id197)</th><th>离线(id198)</th><th>CRC(id199)</th>");
                }
                html.push_str("<th>温度℃</th><th>通电h</th><th>错误计数</th></tr></thead><tbody>");
                for (sample, record) in disk.records.iter().enumerate().rev() {
                    let _ = write!(html, r#"<tr id="smart-record-{index}-{sample}">"#);
                    let clock = database::human_time(&record.created);
                    cell(html, clock.get(..16).unwrap_or(&clock), false);
                    cell(html, &database::run_type(record.run_type), false);
                    cell(
                        html,
                        &database::status_text(record.status),
                        record.status == 6,
                    );
                    if nvme {
                        let (metrics, written) = record.nvme_metrics();
                        for (index, metric) in metrics.iter().enumerate() {
                            cell(html, &metric.text, index != 2 && metric.bad);
                        }
                        cell(html, &written, false);
                        cell(
                            html,
                            &record.number("media_errors"),
                            record.warning("media_errors"),
                        );
                    } else {
                        for key in ["rawread", "realloc", "pending", "offline", "crc"] {
                            cell(
                                html,
                                &record.number(key),
                                database::WARN_KEYS.iter().any(|(k, _)| *k == key)
                                    && record.warning(key),
                            );
                        }
                    }
                    cell(html, &record.temperature, false);
                    cell(html, &record.number("poh"), false);
                    cell(html, &record.number("errors"), false);
                    html.push_str("</tr>");
                }
                html.push_str("</tbody></table></div>");
            } else {
                html.push_str(r#"<div class="loc">该盘无 SMART 检测记录</div>"#);
            }
            html.push_str("</div></details>");
        }
        html.push_str("</div></div></details>");
    }
    html.push_str(r#"<details class="fold-disk" data-report-search><summary><span>完整SMART记录</span></summary><div class="fold-body"><div class="disk-item"><div class="disk-head">storage_db 完整 SMART 记录（每盘每次检测的全部属性明细）</div>"#);
    if db.source.is_empty() {
        html.push_str(
            r#"<div class="loc">未找到 storage_db 数据库文件，无法读取 SMART 检测记录。</div>"#,
        );
    } else {
        plans(html, db);
        if db.disks.is_empty() {
            html.push_str(r#"<div class="loc">storage_db 存在，但未找到硬盘注册记录或 SMART 检测记录。</div>"#);
        }
        for disk in &db.disks {
            disk_summary(html, disk, None);
            for record in disk.records.iter().rev() {
                // NVMe 的健康日志直接提供计数，沿用原单位，不能套用 ATA 的 ID 和归一化阈值。
                let nvme = disk.kind.eq_ignore_ascii_case("nvme") && record.attrs.is_empty();
                let count = if nvme {
                    record.values.values().flatten().count()
                } else {
                    record.attrs.len()
                };
                let failed = if record.status == 6 {
                    r#" class="dbad""#
                } else {
                    ""
                };
                let _ = write!(
                    html,
                    r#"<details class="rec" style="margin-top:6px;border:1px solid #e5e7eb;border-radius:6px;padding:4px 10px"><summary style="cursor:pointer;font-size:12.5px;color:#1565c0;font-weight:600">{} · {} · <span{failed}>{}</span> · {} 项属性"#,
                    e(&database::human_time(&record.created)),
                    e(&database::run_type(record.run_type)),
                    e(&database::status_text(record.status)),
                    count
                );
                badge(html, &database::warnings(&record.values));
                if nvme {
                    html.push_str(r#"</summary><div class="table-scroll"><table class="smart-table"><thead><tr><th>属性名</th><th>RAW</th></tr></thead><tbody>"#);
                    for (&key, &value) in &record.values {
                        let Some(value) = value else { continue };
                        let name = match key {
                            "poh" => "power_on_hours",
                            "errors" => "error_count_total",
                            _ => key,
                        };
                        let _ = write!(html, "<tr><td>{}</td><td>{value}</td></tr>", e(name));
                    }
                    html.push_str("</tbody></table></div></details>");
                    continue;
                }
                html.push_str(r#"</summary><div class="table-scroll"><table class="smart-table" style="margin-top:4px"><thead><tr><th>ID</th><th>属性名</th><th>VALUE</th><th>WORST</th><th>THRESH</th><th>RAW</th></tr></thead><tbody>"#);
                for attr in &record.attrs {
                    html.push_str("<tr>");
                    for value in [
                        attr.id.to_string(),
                        attr.name.clone(),
                        attr.value.to_string(),
                        attr.worst.to_string(),
                        attr.threshold.to_string(),
                    ] {
                        cell(html, &value, false);
                    }
                    cell(html, &attr.raw, attr.warning);
                    html.push_str("</tr>");
                }
                html.push_str("</tbody></table></div></details>");
            }
            if disk.records.is_empty() {
                html.push_str(r#"<div class="loc">该盘无 SMART 检测记录</div>"#);
            }
            html.push_str("</div></details>");
        }
    }
    html.push_str("</div></div></details>");
}
fn plans(html: &mut crate::report::Html<'_>, db: &Database) {
    if db.plans.is_empty() {
        return;
    }
    html.push_str("<p><b>SMART 检测计划（disk_detection_plan）：</b></p>");
    for plan in &db.plans {
        let _ = write!(
            html,
            "<p>计划#{} {}{}：类型 {} · {} · 状态 {}</p>",
            plan.id,
            e(&plan.name),
            if plan.default { "（默认）" } else { "" },
            e(&plan
                .types
                .iter()
                .copied()
                .map(database::run_type)
                .collect::<Vec<_>>()
                .join("/")),
            e(&plan.schedule_text()),
            if plan.enabled { "启用" } else { "停用" }
        );
    }
}
fn evidence_body(html: &mut crate::report::Html<'_>, hit: &Evidence) {
    let _ = write!(html, r#"<span class="hl">{}</span>"#, e(&hit.line));
    for line in &hit.context {
        html.push_str("\n");
        html.push_str(&e(line));
    }
}

fn evidence_time(hit: &Evidence) -> String {
    let stamp = crate::structured::timestamp(&hit.line);
    if !stamp.is_empty() {
        return stamp;
    }
    crate::parser_regex!(r"^[A-Z][a-z]{2} +[0-9]{1,2} [0-9]{2}:[0-9]{2}:[0-9]{2}")
        .find(&hit.line)
        .map_or_else(|| "时间未知".into(), |stamp| stamp.as_str().into())
}

fn same_context(first: &Evidence, last: &Evidence) -> bool {
    let timed = crate::parser_regex!(
        r"^(?:[0-9]{4}[-/][0-9]{2}[-/][0-9]{2}[ T][0-9]{2}:[0-9]{2}:[0-9]{2}|[A-Z][a-z]{2} +[0-9]{1,2} [0-9]{2}:[0-9]{2}:[0-9]{2})"
    );
    first.line == last.line
        && first
            .context
            .iter()
            .filter(|line| !timed.is_match(line))
            .eq(last.context.iter().filter(|line| !timed.is_match(line)))
}
pub fn groups(
    html: &mut crate::report::Html<'_>,
    storage: &Storage,
    category: &str,
    category_index: usize,
    scan: &crate::analyzer::Scan,
) {
    let mut keys = Vec::new();
    for group in storage.groups.iter().filter(|g| g.category == category) {
        if !keys.contains(&(&group.term, &group.title)) {
            keys.push((&group.term, &group.title));
        }
    }
    for (term, title) in keys {
        let mut groups: Vec<_> = storage
            .groups
            .iter()
            .filter(|g| g.category == category && &g.term == term && &g.title == title)
            .collect();
        groups.sort_by_key(|g| std::cmp::Reverse((g.at, g.count)));
        let rule = groups[0];
        let rule_index = scan
            .rules
            .iter()
            .filter(|r| r.rule.category == category)
            .position(|r| &r.rule.keyword.term == term && &r.rule.keyword.result == title)
            .expect("分组对应本次已命中的规则");
        let count: usize = groups.iter().map(|g| g.count).sum();
        let _ = write!(
            html,
            r#"<details class="fold-disk{}{}" id="rule-{category_index}-{rule_index}" data-report-search><summary><span>{}{}</span><span class="dsub">{}</span><span class="cnt">{} 条</span>"#,
            if rule.major { " fault" } else { "" },
            mcu_class(term),
            if rule.major {
                r#"<span class="fic">⚠</span> "#
            } else {
                ""
            },
            e(title),
            if mcu_class(term).is_empty() {
                e(term)
            } else {
                "固件版本记录".into()
            },
            count
        );
        html.push_str(r#"</summary><div class="fold-body">"#);
        if !mcu_class(term).is_empty() {
            let _ = write!(
                html,
                r#"<div class="loc">匹配规则 <code>{}</code></div>"#,
                e(term)
            );
        }
        if !rule.advice.is_empty() {
            let _ = write!(html, r#"<p class="hint">{}</p>"#, e(&rule.advice));
        }
        let mut rows = Vec::<Vec<_>>::new();
        let mut unknown = BTreeMap::new();
        for group in groups {
            if let Some(key) = &group.presentation_key {
                let index = *unknown.entry(key).or_insert_with(|| {
                    rows.push(Vec::new());
                    rows.len() - 1
                });
                rows[index].push(group);
            } else {
                rows.push(vec![group]);
            }
        }
        for mut row in rows {
            // 未锚定记录只在报告内折叠，每条原始证据及扫描计数都保留。
            row.sort_by_key(|g| (&g.first.file, g.first.line_no));
            let group = row[0];
            let count: usize = row.iter().map(|g| g.count).sum();
            if row.len() > 1 {
                let _ = write!(
                    html,
                    r#"<div class="loc"><b>×{count}</b> · {}</div>"#,
                    e(&group.sources.join("、"))
                );
            }
            for evidence_group in row {
                let first = &evidence_group.first;
                let last = &evidence_group.last;
                let _ = write!(
                    html,
                    r#"<div class="match"><div class="evidence-toolbar"><div class="loc"><b>×{}</b> ｜ 首现 {} : 第 {} 行 ｜ 首次 <b>{}</b>"#,
                    evidence_group.count,
                    e(&first.file),
                    first.line_no,
                    e(&evidence_time(first))
                );
                if evidence_group.count > 1 {
                    let _ = write!(
                        html,
                        " ｜ 末次 {} : 第 {} 行 · <b>{}</b>",
                        e(&last.file),
                        last.line_no,
                        e(&evidence_time(last))
                    );
                }
                let first_labels = identity_labels(&evidence_group.identities, &first.line);
                let last_labels = identity_labels(&evidence_group.last_identities, &last.line);
                if first_labels == last_labels {
                    if !first_labels.is_empty() {
                        let _ = write!(html, " ｜ {first_labels}");
                    }
                } else {
                    let _ = write!(html, " ｜ 首次 {first_labels}；末次 {last_labels}");
                }
                candidate_labels(html, &evidence_group.identities, &evidence_group.candidates);
                html.push_str(r#"</div><button class="evidence-copy" type="button" onclick="copyEvidence(this)" data-search-ignore>复制本条证据</button></div><pre>"#);
                evidence_body(html, first);
                if !same_context(first, last) {
                    let _ = write!(
                        html,
                        "\n【末次 · 第 {} 次 · {}】\n",
                        evidence_group.count,
                        e(&evidence_time(last))
                    );
                    evidence_body(html, last);
                }
                html.push_str("</pre></div>");
            }
        }
        html.push_str("</div></details>");
    }
}

fn identity_labels(identities: &[Identity], line: &str) -> String {
    let mut html = String::new();
    for identity in identities {
        let label = identity_label(identity, line);
        let _ = write!(
            html,
            r#"<span class="storage-location" title="{}">{}</span>"#,
            e(&identity.pools.join("；")),
            e(&label)
        );
    }
    html
}

fn identity_label(identity: &Identity, line: &str) -> String {
    if !identity.usb_label.is_empty() {
        return identity.usb_label.clone();
    }
    let mut label = [
        identity.slot.as_str(),
        identity.block.as_str(),
        identity.serial.as_str(),
        identity.pci.as_str(),
        identity.backend.as_str(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    if !identity.pools.is_empty() {
        label.push_str(" · ");
        label.push_str(&identity.pools.join("；"));
    }
    if (identity.block.starts_with("bcache") || identity.block.starts_with("dm-"))
        && !identity.pools.iter().any(|reference| {
            matches!(
                reference.split_whitespace().last(),
                Some("ext4" | "btrfs" | "xfs")
            )
        })
    {
        // 文件系统类型可来自故障原文，卷组和挂载点仍只能由拓扑证据定位。
        let line = line.to_ascii_lowercase();
        let filesystem = if line.contains("ext4-fs") || line.contains("ext4_") {
            "EXT4"
        } else if line.contains("btrfs") {
            "BTRFS"
        } else if line.contains("xfs") {
            "XFS"
        } else {
            ""
        };
        if !filesystem.is_empty() {
            let _ = write!(label, " · {filesystem}");
        }
    }
    if let Some(member) = &identity.member {
        let _ = write!(label, "；盘位 {}（{}", member.slot, member.block);
        if !member.serial.is_empty() {
            let _ = write!(label, "，SN {}", member.serial);
        }
        label.push('）');
    }
    label
}

fn candidate_labels(
    html: &mut crate::report::Html<'_>,
    identities: &[Identity],
    candidates: &[Candidate],
) {
    if !identities
        .iter()
        .any(|i| i.serial.is_empty() && i.transport != "usb")
    {
        return;
    }
    fn field(value: &str) -> &str {
        match value.trim() {
            "" | "-" => "未提供/不确定",
            text => text,
        }
    }
    html.push_str(r#"<span class="identity-candidates">"#);
    for identity in identities
        .iter()
        .filter(|i| i.serial.is_empty() && i.transport != "usb")
    {
        let mut compact = BTreeMap::<&str, BTreeSet<&str>>::new();
        let mut detail = BTreeMap::<String, BTreeSet<&str>>::new();
        for candidate in candidates.iter().filter(|c| c.block == identity.block) {
            compact
                .entry(field(&candidate.slot))
                .or_default()
                .insert(field(&candidate.serial));
            let pools = candidate.pools.join("；");
            let description = format!(
                "dev {} ｜ 盘位 {} ｜ SN {} ｜ 型号 {} ｜ 池卷 {}",
                candidate.block,
                field(&candidate.slot),
                field(&candidate.serial),
                field(&candidate.model),
                field(&pools)
            );
            detail
                .entry(description)
                .or_default()
                .insert(&candidate.source);
        }
        if compact.is_empty() {
            let _ = write!(
                html,
                r#" <span title="无可用同源候选；不按同池其它成员推断故障盘">{} ATA/SN 待确认</span>"#,
                e(&identity.block)
            );
            continue;
        }
        let compact = compact
            .into_iter()
            .map(|(slot, serials)| {
                format!(
                    "{slot} SN {}",
                    serials.into_iter().collect::<Vec<_>>().join(" / ")
                )
            })
            .collect::<Vec<_>>()
            .join("；");
        let details = detail
            .into_iter()
            .map(|(description, evidence)| {
                format!(
                    "{description}；依据：{}",
                    evidence.into_iter().collect::<Vec<_>>().join("；")
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let _ = write!(
            html,
            r#" <span title="{}">{}（待确认）</span>"#,
            e(&format!(
                "采集时参考/候选，非故障时已确认；不选择最新或多数候选。\n{details}"
            )),
            e(&compact)
        );
    }
    html.push_str("</span>");
}
