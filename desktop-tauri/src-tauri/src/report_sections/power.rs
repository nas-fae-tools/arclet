//! 报告中的系统盘摘要与 UPS。分区、历史及证据按需展开；盘位和寿命值可单独复制。
use super::{copy_field, disk_tables, e, layout, space_row};
use crate::{
    report::Html,
    rules::storage::{database, system, ups::Ups},
    structured::Structured,
};
use std::fmt::Write;

pub(super) fn needs_attention(data: &Structured, group: &layout::Group) -> bool {
    group.system
        && (data
            .storage
            .system
            .disks
            .get(&group.device)
            .is_some_and(|disk| disk.alerts.keys().any(|kind| *kind != "文件系统恢复"))
            || group.life.as_ref().is_some_and(|codes| {
                codes.iter().any(|(name, raw)| {
                    matches!(system::reading(name, raw).1, "storage-note" | "bad")
                })
            }))
}

fn usage(html: &mut Html<'_>, group: &layout::Group) {
    // 常规观察可写层，高占用时优先呈现最接近写满的分区。只采用 df 的实际百分比。
    let Some((space, usage)) = group
        .spaces
        .iter()
        .filter_map(|s| Some((s, s.usage.as_ref()?)))
        .max_by_key(|(s, u)| {
            (
                u.percent >= 80,
                u.percent < 80 && s.mount == "/overlay",
                u.percent,
            )
        })
    else {
        return;
    };
    let tone = match usage.percent {
        90.. => "critical",
        80.. => "warning",
        _ => "",
    };
    let _ = write!(
        html,
        r#"<span class="space-usage system-usage {tone}" title="已用 {} / {}，可用 {}">{} <progress aria-label="{} 使用率" value="{}" max="100"></progress><b>{}%</b></span>"#,
        e(&usage.used),
        e(&space.size),
        e(&usage.available),
        e(&space.mount),
        e(&space.mount),
        usage.percent.min(100),
        usage.percent
    );
}
fn life_guide(html: &mut Html<'_>, codes: &std::collections::BTreeMap<&str, String>, index: usize) {
    let _ = write!(
        html,
        r#"<div class="life-guide" id="life-guide-{index}" role="region" aria-label="eMMC 寿命范围说明" data-search-ignore hidden><strong>eMMC 已用寿命</strong><p>A、B 分别估算两类存储区域的磨损，每档代表 10% 的预计寿命消耗。</p><table><thead><tr><th>原始值</th><th>已用范围</th><th>提醒</th><th>当前</th></tr></thead><tbody>"#
    );
    for code in 0..=11 {
        let raw = format!("0x{code:02X}");
        let (value, tone) = system::reading(system::LABELS[0], &raw);
        let label = match code {
            0 => "未定义",
            1..=5 => "正常",
            6..=8 => "关注",
            9..=10 => "较高",
            _ => "警告",
        };
        let current = [(system::LABELS[0], "A"), (system::LABELS[1], "B")]
            .into_iter()
            .filter(|(key, _)| {
                codes.get(*key).is_some_and(|v| {
                    u8::from_str_radix(v.get(2..).unwrap_or_default(), 16) == Ok(code)
                })
            })
            .map(|(_, name)| name)
            .collect::<Vec<_>>()
            .join(" / ");
        let class = if current.is_empty() { "" } else { "current" };
        let _ = write!(
            html,
            r#"<tr class="{class}"><td><code>{raw}</code></td><td>{value}</td><td class="{tone}">{label}</td><td>{current}</td></tr>"#
        );
    }
    html.push_str(r#"</tbody></table><strong>寿命预警（PRE_EOL）</strong><p>0x00 未定义　0x01 正常　0x02 预警　0x03 紧急</p>"#);
    html.push_str("</div>");
}
fn health(html: &mut Html<'_>, group: &layout::Group, index: usize) {
    html.push_str(r#"<span class="system-health">"#);
    if let Some(codes) = &group.life {
        for label in system::LABELS {
            let raw = codes.get(label).map_or("", String::as_str);
            let (value, tone) = system::reading(label, raw);
            let _ = write!(html, r#"<span>{label} <b class="{tone}">{}</b>"#, e(&value));
            if raw.starts_with('0') {
                let _ = write!(html, " <code>{}</code>", copy_field(raw, "寿命原始值"));
            }
            html.push_str("</span>");
        }
        let _ = write!(
            html,
            r#"<button type="button" class="life-guide-toggle" aria-controls="life-guide-{index}" aria-expanded="false">寿命范围 <span aria-hidden="true">ⓘ</span></button>"#
        );
    } else if group.health.is_empty() {
        html.push_str("寿命未采集");
    }
    for (label, value) in &group.health {
        let _ = write!(
            html,
            "<span>{} <strong>{}</strong></span>",
            e(label),
            e(value)
        );
    }
    usage(html, group);
    html.push_str("</span>");
}
fn life_history(html: &mut Html<'_>, system: &system::System) {
    let Some(last) = system.samples.values().next_back() else {
        return;
    };
    html.push_str(r#"<div class="system-meta">"#);
    if !last.serial.is_empty() {
        let _ = write!(
            html,
            "<span>SN {}</span>",
            copy_field(&last.serial, "序列号")
        );
    }
    if !last.made.is_empty() {
        let _ = write!(html, "<span>生产日期 {}</span>", e(&last.made));
    }
    let _ = write!(
        html,
        r#"<span>最新采样 {}</span></div><details class="system-evidence"><summary>寿命历史 · {} 条采样</summary>"#,
        e(&database::human_time(&last.time)),
        system.samples.len()
    );
    // 同一芯片的连续相同读数仅保留最新一条原文；变更及换盘边界始终分开。
    let mut previous: Option<&system::Sample> = None;
    for sample in system.samples.values().rev() {
        if previous.is_some_and(|p| p.serial == sample.serial && p.codes == sample.codes) {
            continue;
        }
        previous = Some(sample);
        let _ = write!(
            html,
            r#"<div class="system-meta"><span>{}</span><span>{}</span>"#,
            e(&database::human_time(&sample.time)),
            e(&sample.source)
        );
        for (label, raw) in &sample.codes {
            let _ = write!(
                html,
                "<span>{label} {} {}</span>",
                e(&system::reading(label, raw).0),
                copy_field(raw, "寿命原始值")
            );
        }
        html.push_str("</div>");
        if !sample.line.is_empty() {
            let _ = write!(
                html,
                r#"<button type="button" class="evidence-copy" data-search-ignore onclick="copyReportText(this.nextElementSibling.textContent)">复制原始日志</button><pre>{}</pre>"#,
                e(&sample.line)
            );
        }
    }
    html.push_str("</details>");
}
pub(super) fn system_disk(
    html: &mut Html<'_>,
    data: &Structured,
    group: &layout::Group,
    index: usize,
    rule_ids: &[String],
) {
    let info = &data.storage.system;
    let disk = info.disks.get(&group.device);
    let model = disk
        .filter(|d| d.models.len() == 1)
        .and_then(|d| d.models.first())
        .or_else(|| {
            group
                .disks
                .first()
                .map(|(idx, _)| &data.disks[*idx].info.model)
        });
    let _ = write!(
        html,
        r#"<details class="system-disk" id="system-disk-{index}"><summary><span class="storage-title"><span class="storage-icon system" aria-hidden="true"></span><strong>系统盘</strong><b class="storage-level">{}</b>"#,
        e(&group.level)
    );
    if let Some(model) = model.filter(|s| !matches!(s.as_str(), "" | "-")) {
        html.push_str(&copy_field(model, "型号"));
    }
    if !group.size.is_empty() {
        let _ = write!(html, "<span>整盘 {}</span>", e(&group.size));
    }
    html.push_str(r#"<span class="system-alerts">"#);
    if let Some(disk) = disk {
        for (kind, (count, target)) in &disk.alerts {
            let id = match target {
                system::Target::Rule(i) => rule_ids[*i].clone(),
                system::Target::Finding(i) => format!("disk-finding-{i}"),
            };
            let tone = match *kind {
                "文件系统恢复" => "",
                "CQE 恢复" => "storage-note",
                _ => "bad",
            };
            let _ = write!(
                html,
                r##"<a class="{tone}" href="#{id}" title="查看诊断记录">{kind} {count} 条</a>"##
            );
        }
    }
    html.push_str(r#"</span><span class="system-toggle">详情</span></span>"#);
    health(html, group, index);
    let _ = write!(
        html,
        r#"</summary><div class="system-body"><div class="system-meta">{}</div>"#,
        e(&group.title)
    );
    for space in &group.spaces {
        space_row(html, space);
    }
    if group.life.is_some() {
        life_history(html, info);
    }
    disk_tables(html, data, group, index);
    html.push_str("</div></details>");
    if let Some(codes) = &group.life {
        life_guide(html, codes, index);
    }
}

fn ups_device(html: &mut Html<'_>, ups: &Ups) {
    html.push_str(r#"<dl class="ups-device">"#);
    for label in ["品牌", "型号", "序列号", "通信状态"] {
        let _ = write!(html, "<div><dt>{label}</dt><dd>");
        match ups.field(label) {
            Some(v) if matches!(label, "型号" | "序列号") => {
                html.push_str(&copy_field(v, label))
            }
            Some(v) => html.push_str(&e(v)),
            None if label == "通信状态" && ups.status.contains(&"通信中断") => {
                html.push_str("通信中断")
            }
            None => html.push_str(r#"<span class="muted">未采集</span>"#),
        }
        html.push_str("</dd></div>");
    }
    html.push_str("</dl>");
    let metrics = ["电池电量", "负载率", "预计续航"];
    if metrics.iter().any(|name| ups.field(name).is_some()) {
        html.push_str(r#"<dl class="ups-metrics">"#);
        for label in metrics {
            let Some(value) = ups.field(label) else {
                continue;
            };
            let _ = write!(html, "<div><dt>{label}</dt><dd>{}", e(value));
            if let Some(percent) = value.strip_suffix('%') {
                let n = percent.parse::<f64>().unwrap_or_default();
                let low = ups
                    .field("低电量阈值")
                    .and_then(|v| v.strip_suffix('%')?.parse::<f64>().ok());
                let tone = match label {
                    "电池电量" if ups.status.contains(&"电量低") || low.is_some_and(|v| n <= v) => {
                        "critical"
                    }
                    "电池电量" => "battery",
                    _ if ups.status.contains(&"过载") || n > 100. => "critical",
                    _ => "load",
                };
                let _ = write!(
                    html,
                    r#"<span class="space-usage {tone}"><progress aria-label="{label}" max="100" value="{}"></progress></span>"#,
                    n.min(100.)
                );
            }
            html.push_str("</dd></div>");
        }
        html.push_str("</dl>");
    }
    html.push_str(r#"<dl class="ups-power">"#);
    for (name, value) in &ups.fields {
        if !matches!(*name, "品牌" | "型号" | "序列号" | "连接方式" | "通信状态")
            && !metrics.contains(name)
        {
            let _ = write!(html, "<div><dt>{name}</dt><dd>{}</dd></div>", e(value));
        }
    }
    html.push_str("</dl>");
}

pub(super) fn ups(html: &mut Html<'_>, ups: &Ups) {
    let connected = !ups.source.is_empty();
    let status = if !ups.status.is_empty() {
        ups.status.join(" · ")
    } else if connected {
        "已采集设备信息".into()
    } else if let Some(usb) = &ups.usb {
        usb.label.into()
    } else if !ups.events.is_empty() {
        "有历史事件".into()
    } else {
        return;
    };
    let tone = if status == "USB UPS 已断开"
        || ups.status.iter().any(|s| {
            matches!(
                *s,
                "电量低" | "离线" | "通信中断" | "强制关机" | "过载" | "需更换电池"
            )
        }) {
        "bad"
    } else if ups.status.contains(&"电池供电") {
        "storage-note"
    } else if ups.status.contains(&"市电供电") {
        "okraw"
    } else {
        "dsub"
    };
    let open = if connected || !ups.events.is_empty() {
        " open"
    } else {
        ""
    };
    let _ = write!(
        html,
        r#"<details class="fold-disk" id="ups-info" data-report-search{open}><summary><span>UPS 信息</span><span class="ups-status {tone}">{}</span>"#,
        e(&status)
    );
    if let Some(mode) = ups.field("连接方式") {
        let _ = write!(html, r#"<span class="dsub">{mode}连接</span>"#);
    } else if !connected && let Some(usb) = &ups.usb {
        let _ = write!(
            html,
            r#"<span class="dsub">USB 检测 {}</span>"#,
            e(&database::human_time(&usb.time))
        );
    }
    let mut events = std::collections::BTreeMap::new();
    for event in ups.events.values().rev() {
        events
            .entry(event.label)
            .or_insert_with(Vec::new)
            .push(event);
    }
    for (i, (label, records)) in events.iter().enumerate() {
        let tone = if matches!(*label, "恢复市电" | "通信恢复") {
            "okraw"
        } else {
            "storage-note"
        };
        let _ = write!(
            html,
            r##"<a class="ups-event {tone}" href="#ups-event-{i}">{label} {} 条</a>"##,
            records.len()
        );
    }
    html.push_str(r#"</summary><div class="fold-body">"#);
    if connected {
        ups_device(html, ups);
    }
    if connected || !ups.events.is_empty() {
        html.push_str(r#"<details class="ups-records"><summary>查看检测记录</summary>"#);
    }
    if connected {
        let _ = write!(
            html,
            r#"<div class="loc">设备快照 · {}</div>"#,
            e(&ups.source)
        );
    }
    if let Some(usb) = &ups.usb {
        let _ = write!(
            html,
            r#"<div class="system-meta">{}　{}　{}</div>"#,
            e(&database::human_time(&usb.time)),
            usb.label,
            e(&usb.source)
        );
    }
    for (i, (label, records)) in events.iter().enumerate() {
        let _ = write!(
            html,
            r#"<div class="ups-event-list" id="ups-event-{i}"><strong>{label}</strong>"#
        );
        for event in records {
            let _ = write!(
                html,
                r#"<div class="system-meta">{}　{}</div>"#,
                e(&database::human_time(&event.time)),
                e(&event.source)
            );
        }
        html.push_str("</div>");
    }
    if connected || !ups.events.is_empty() {
        html.push_str("</details>");
    }
    html.push_str("</div></details>");
}
