//! 空盘时历史检测独立成表。换槽前后的故障按事件盘位展示，历史值不填入当前读数。
use super::{cell, copy_field, database, e, layout};
use crate::{report::Html, structured::Structured};
use std::fmt::Write;

// 只合并完全离线的登记池。仍有挂载、阵列或当前成员的池必须保持可见。
pub(super) fn combined_history(data: &Structured) -> bool {
    if data.storage.database.pools.is_empty() {
        return data.layout.iter().any(|g| g.title == layout::PAST_DISKS);
    }
    data.layout.iter().all(|g| {
        g.historical
            || g.system
            || !g.registered_pool
                && (g.title == layout::UNKNOWN
                    || g.title.starts_with("SSD缓存")
                    || g.title.starts_with("外部存储")
                    || g.title == "未使用")
    })
}

fn disk_type(disk: &database::DiskHistory) -> &'static str {
    let kind = disk.kind.trim().to_ascii_lowercase();
    match kind.as_str() {
        "hdd" => "机械硬盘",
        "m.2" | "m2" => "M.2 硬盘",
        "ssd" | "nvme" if disk.model.to_ascii_uppercase().contains("M.2") => "M.2 硬盘",
        "nvme" => "NVMe 固态硬盘",
        "sata ssd" | "sata_ssd" => "SATA 固态硬盘",
        "ssd" => "固态硬盘",
        _ => "硬盘",
    }
}

pub(super) fn history_summary(
    html: &mut Html<'_>,
    data: &Structured,
    single: Option<&layout::Group>,
) {
    let storage = &data.storage;
    let incomplete = storage.capture == layout::Capture::Incomplete;
    html.push_str(r#"<details class="storage-history"><summary><span class="history-message">"#);
    if let Some(group) = single {
        let _ = write!(html, "<strong>{}</strong>", e(&group.title));
        if group.registered_pool && !group.level.is_empty() {
            let _ = write!(html, "<span>{}</span>", e(&group.level));
        } else if let [link] = group.cache_targets.as_slice()
            && link.space.is_some()
        {
            let _ = write!(html, "<span>{}</span>", e(&link.target));
        }
        if incomplete || group.ambiguous || group.unseen.is_empty() {
            html.push_str("<span>识别情况待确认</span>");
        } else {
            let mut kinds = std::collections::BTreeMap::new();
            for &index in &group.unseen {
                let kind = disk_type(&storage.database.disks[index]);
                *kinds.entry(kind).or_insert(0usize) += 1;
            }
            let counts = kinds
                .into_iter()
                .map(|(kind, count)| {
                    let gap = if kind.starts_with(|c: char| c.is_ascii()) {
                        " "
                    } else {
                        ""
                    };
                    format!("{count} 块{gap}{kind}")
                })
                .collect::<Vec<_>>();
            let _ = write!(html, "<span>{}未识别</span>", counts.join("、"));
        }
    } else if storage.database.pools.is_empty() {
        html.push_str("<strong>缺少存储池登记信息</strong>");
    } else {
        let pools = data.layout.iter().filter(|g| g.registered_pool);
        let count = pools.clone().count();
        let uncertain = count != storage.database.pools.len()
            || pools.clone().any(|g| g.ambiguous || g.unseen.is_empty());
        if incomplete || uncertain {
            html.push_str("<strong>存储池识别情况待确认</strong>");
        } else {
            html.push_str("<strong>所有存储池均未识别</strong>");
        }
        if !uncertain {
            let members: usize = pools.map(|g| g.unseen.len()).sum();
            let prefix = if incomplete { "登记 " } else { "" };
            let _ = write!(
                html,
                "<span>{prefix}{count} 个存储池 · {members} 块硬盘</span>"
            );
        }
    }
    html.push_str(r#"</span><span class="history-action"><span>查看历史</span><span>收起历史</span></span></summary>"#);
}

pub(super) fn heading(html: &mut Html<'_>, data: &Structured, combined: bool) {
    // 标题只统计本次采集，登记盘数留在各自的卡片中。外接盘也会排除“仅系统盘”。
    let mut systems = 0;
    let mut caches = 0;
    let mut disks = 0;
    let mut missing = 0;
    for group in &data.layout {
        if group.system {
            systems += 1;
        } else if group.title.starts_with("SSD缓存") {
            caches += group.disks.len();
        } else if !group.title.starts_with("外部存储")
            && !matches!(group.title.as_str(), "未使用" | layout::UNKNOWN)
        {
            disks += group.disks.len();
        }
        if group.suspected_missing {
            missing += group.unseen.len();
        }
    }
    match data.storage.capture {
        layout::Capture::Current if missing > 0 => {
            let _ = write!(
                html,
                r#"<strong class="storage-note">本次识别到 {disks} 块内置数据盘</strong>　阵列缺少 {missing} 块成员盘 · 缓存 SSD {caches} 块"#
            );
        }
        layout::Capture::Current
            if data.storage.database.pool_table_empty && data.layout.iter().all(|g| g.system) =>
        {
            html.push_str("本次无登记存储池");
        }
        layout::Capture::Current if !combined => {
            html.push_str("点击型号或序列号复制，点击盘位复制原始信息。SMART 红色为指标提醒，不安全断电为累计记录。");
        }
        layout::Capture::NoDataDisks | layout::Capture::Current => {
            if systems > 0 && data.layout.iter().all(|g| g.system || g.disks.is_empty()) {
                html.push_str("本次仅识别到系统盘");
            } else {
                if caches > 0 {
                    let _ = write!(html, "缓存 SSD {caches} 块");
                }
                if systems > 0 {
                    if caches > 0 {
                        html.push_str(" · ");
                    }
                    let _ = write!(html, "系统盘 {systems} 块");
                }
            }
        }
        layout::Capture::Incomplete => html.push_str("硬盘采集信息不完整或存在冲突"),
    }
}

pub(super) fn group_status(html: &mut Html<'_>, data: &Structured, group: &layout::Group) {
    html.push_str(r#"<div class="raid-line past-status">"#);
    if !group.historical_raid.is_empty() {
        let _ = write!(
            html,
            r#"<span title="历史 mdstat，按当时的成员序列号核对，时间为 UTC+8">{}</span>"#,
            e(&group.historical_raid)
        );
    }
    if data.mdstat_read && data.storage.capture != layout::Capture::Incomplete {
        html.push_str("<span>本次未见阵列</span>");
    } else {
        html.push_str("<span>本次阵列状态待确认</span>");
    }
    html.push_str("</div>");
}

pub(super) fn unseen_status(html: &mut Html<'_>, data: &Structured) {
    if data.storage.capture == layout::Capture::Incomplete {
        html.push_str("<td>待确认</td>");
    } else {
        html.push_str(r#"<td class="not-detected">未识别</td>"#);
    }
}

pub(super) fn slots(html: &mut Html<'_>, data: &Structured) {
    let mut slots: Vec<_> = data.storage.last_slots.iter().collect();
    slots.sort_by_key(|(_, (at, slot))| (slot, std::cmp::Reverse(*at)));
    html.push_str(r#"<div class="table-scroll"><table class="disktbl past-slots"><tr><th>历史盘位</th><th>本次状态</th><th>序列号</th><th>记录时间（UTC+8）</th><th>排查记录</th></tr>"#);
    for (sn, (at, slot)) in slots {
        let _ = write!(html, "<tr><td>{}</td>", e(&slot.to_ascii_uppercase()));
        // 缺库时盘位日志中也可能包含本次仍能识别的缓存盘。
        if data.disks.iter().any(|disk| disk.info.serial.trim() == sn) {
            cell(html, "已识别");
        } else {
            unseen_status(html, data);
        }
        let _ = write!(
            html,
            "<td>{}</td><td>{}</td><td>",
            copy_field(sn, "序列号"),
            layout::stamp(*at)
        );
        if let Some(alerts) = data.storage.archive.alerts.get(sn) {
            html.push_str(r#"<details class="disk-clues"><summary>"#);
            let _ = write!(html, "{} · ", e(alert_slot(&alerts[0])));
            html.push_str(&e(&data.storage.findings[alerts[0].finding].title));
            html.push_str("</summary>");
            events(html, data, alerts);
            html.push_str("</details>");
        } else {
            html.push_str("—");
        }
        html.push_str("</td></tr>");
    }
    html.push_str("</table></div>");
}

fn sample_link(html: &mut Html<'_>, index: usize, sample: usize, record: &database::Record) {
    let time = database::human_time(&record.created);
    let short = time.get(5..16).unwrap_or(&time);
    let _ = write!(
        html,
        r##"<a class="past-link" href="#smart-record-{index}-{sample}" title="{} · {} · 检测{}，查看历史记录">{}</a>"##,
        e(&time),
        e(&database::run_type(record.run_type)),
        e(&database::status_text(record.status)),
        e(short)
    );
}

pub(super) fn row(
    html: &mut Html<'_>,
    data: &Structured,
    group: &layout::Group,
    group_idx: usize,
    index: usize,
    disk: &database::DiskHistory,
) {
    let sample = disk.last_sample();
    let _ = write!(
        html,
        r#"<tr id="disk-registered-{group_idx}-{index}" class="past-disk"><td>"#
    );
    if let Some((_, slot)) = data.storage.last_slots.get(disk.serial.trim()) {
        html.push_str(&e(&slot.to_ascii_uppercase()));
    } else {
        html.push_str("—");
    }
    html.push_str("</td>");
    if group.ambiguous {
        html.push_str(r#"<td><span class="storage-note">身份待确认</span></td>"#);
    } else {
        unseen_status(html, data);
    }
    let _ = write!(
        html,
        "<td>{}</td><td>{}</td>",
        copy_field(&disk.model, "型号（来源：storage_db 登记）"),
        copy_field(&disk.serial, "序列号（来源：storage_db 登记）")
    );
    cell(html, &layout::bytes(disk.size));
    if let Some((i, record)) = sample {
        html.push_str("<td>");
        sample_link(html, index, i, record);
        html.push_str("</td>");
        let temperature = if record.temperature.is_empty() {
            String::new()
        } else {
            format!("{}°C", record.temperature)
        };
        cell(html, &temperature);
        let hours = record
            .values
            .get("poh")
            .copied()
            .flatten()
            .map(|v| format!("{v} h"))
            .unwrap_or_default();
        cell(html, &hours);
        if disk.kind.eq_ignore_ascii_case("nvme") {
            let (metrics, written) = record.nvme_metrics();
            for (i, m) in metrics.iter().enumerate() {
                if i == 2 && m.bad {
                    let _ = write!(html, r#"<td class="storage-note">{}</td>"#, e(&m.text));
                } else {
                    super::metric(html, m);
                }
            }
            cell(html, &written);
        } else {
            for (key, _) in database::WARN_KEYS {
                let tone = if record.warning(key) {
                    if key == "crc" { "storage-note" } else { "bad" }
                } else if record.status == 1 {
                    "okraw"
                } else {
                    ""
                };
                let value = record.number(key);
                if value == "-" {
                    cell(html, "—");
                } else {
                    let _ = write!(
                        html,
                        r#"<td><span class="{tone}">{}</span></td>"#,
                        e(&value)
                    );
                }
            }
        }
    } else {
        for _ in 0..7 {
            cell(html, "—");
        }
    }
    html.push_str("</tr>");
}

fn alert_slot(alert: &layout::Alert) -> &str {
    if alert.slot.is_empty() {
        "盘位待确认"
    } else {
        &alert.slot
    }
}

fn events(html: &mut Html<'_>, data: &Structured, alerts: &[layout::Alert]) {
    for alert in alerts {
        let finding = &data.storage.findings[alert.finding];
        let at = layout::stamp(finding.at);
        let when = if finding.at < data.storage.archive.latest_boot {
            "启动前 · "
        } else {
            ""
        };
        let _ = write!(
            html,
            r#"<div class="disk-event"><time title="UTC+8">{when}{}</time>"#,
            e(&at)
        );
        if !alert.slot.is_empty() {
            let _ = write!(html, "<span>当时 {}</span>", e(&alert.slot));
        }
        let _ = write!(
            html,
            r##"<a href="#disk-finding-{}" title="{}:{}">{} · {} 次</a></div>"##,
            alert.finding,
            e(&finding.evidence.file),
            finding.evidence.line_no,
            e(&finding.title),
            alert.count
        );
    }
}

fn disk_summary(
    html: &mut Html<'_>,
    data: &Structured,
    row_id: &str,
    sn: &str,
    current: Option<&str>,
    warnings: &[(&str, &str)],
    alerts: &[layout::Alert],
) {
    let storage = &data.storage;
    let _ = write!(
        html,
        r#"<details class="disk-clues" data-disk-row="{row_id}"><summary><b>SN {}</b>"#,
        e(sn)
    );
    let movement = storage
        .previous_slots
        .get(sn)
        .zip(storage.last_slots.get(sn));
    if let Some(((_, old), (_, last))) = movement {
        let from = old.to_ascii_uppercase();
        if let Some(slot) = current {
            let _ = write!(
                html,
                "<span>历史 {} → 本次 {}</span>",
                e(&from),
                e(&slot.to_ascii_uppercase())
            );
        } else {
            let _ = write!(
                html,
                "<span>历史盘位 {} → {}</span>",
                e(&from),
                e(&last.to_ascii_uppercase())
            );
        }
    }
    for (color, label) in warnings {
        let _ = write!(html, r#"<span class="{color}">{label}</span>"#);
    }
    let limit = if movement.is_some() { 3 } else { 2 };
    for alert in alerts.iter().take(limit) {
        let title = &storage.findings[alert.finding].title;
        let short = match title.as_str() {
            "DID_TIME_OUT（命令超时）" => "命令超时",
            "块层 I/O 错误" => "I/O 错误",
            _ => title.split('（').next().unwrap_or(title),
        };
        let _ = write!(
            html,
            "<span>{} · {} {} 次</span>",
            e(alert_slot(alert)),
            e(short),
            alert.count
        );
    }
    if alerts.len() > limit {
        let _ = write!(html, "等 {} 项", alerts.len());
    }
    html.push_str("</summary>");
    if let Some(((before, old), (after, last))) = movement {
        let _ = write!(
            html,
            "<div><span>盘位记录（UTC+8）</span><span>{} · {}</span>",
            layout::stamp(*before),
            e(&old.to_ascii_uppercase())
        );
        // 新盘位有时只有采集清单能证明，不能把最后一次旧槽的时间写到新槽上。
        if let Some(slot) = current.filter(|slot| !slot.eq_ignore_ascii_case(last)) {
            let _ = write!(
                html,
                "<span>本次采集 · {}</span>",
                e(&slot.to_ascii_uppercase())
            );
        } else {
            let _ = write!(
                html,
                "<span>{} · {}</span>",
                layout::stamp(*after),
                e(&last.to_ascii_uppercase())
            );
        }
        html.push_str("</div>");
    }
}

pub(super) fn clues(
    html: &mut Html<'_>,
    data: &Structured,
    group: &layout::Group,
    group_idx: usize,
) {
    let storage = &data.storage;
    let archive = &storage.archive;
    if !group.unseen.is_empty()
        && let Some(alerts) = archive.pool_alerts.get(&group.title)
    {
        html.push_str(r#"<details class="disk-clues"><summary>存储池排查记录</summary>"#);
        events(html, data, alerts);
        html.push_str("</details>");
    }
    for &index in &group.unseen {
        let disk = &storage.database.disks[index];
        let sample = disk.last_sample();
        let alerts = archive
            .alerts
            .get(disk.serial.trim())
            .map_or(&[][..], Vec::as_slice);
        let failed = disk.records.last().is_some_and(|r| r.status == 6);
        let mut warnings = Vec::new();
        if let Some((_, record)) = sample {
            if disk.kind.eq_ignore_ascii_case("nvme") {
                if record.nvme_metrics().0.iter().take(2).any(|m| m.bad)
                    || record.warning("media_errors")
                {
                    warnings.push(("bad", "NVMe 历史指标异常"));
                }
            } else {
                if ["realloc", "pending", "offline"]
                    .iter()
                    .any(|key| record.warning(key))
                {
                    warnings.push(("bad", "历史介质异常"));
                }
                if record.warning("crc") {
                    warnings.push(("storage-note", "历史接口异常"));
                }
            }
        }
        if failed {
            warnings.push(("bad", "最近一次检测失败"));
        }
        let sn = disk.serial.trim();
        if alerts.is_empty() && !group.historical_members_only() && sample.is_some() {
            warnings.push(("", "历史 SMART"));
        }
        if alerts.is_empty() && warnings.is_empty() && !storage.previous_slots.contains_key(sn) {
            continue;
        }
        let row_id = format!("disk-registered-{group_idx}-{index}");
        disk_summary(html, data, &row_id, sn, None, &warnings, alerts);
        if let Some((i, record)) = sample {
            html.push_str("<div>");
            sample_link(html, index, i, record);
            if disk.kind.eq_ignore_ascii_case("nvme") {
                let (metrics, written) = record.nvme_metrics();
                let _ = write!(
                    html,
                    "<span>已用寿命 {} · 备用空间 {} · 不安全断电 {} · 累计写入 {} · 介质错误 {}</span>",
                    e(&metrics[0].text),
                    e(&metrics[1].text),
                    e(&metrics[2].text),
                    e(&written),
                    e(&record.number("media_errors"))
                );
            } else {
                for (key, label) in database::WARN_KEYS {
                    let _ = write!(html, "<span>{label} {}</span>", e(&record.number(key)));
                }
            }
            html.push_str("</div>");
        }
        if failed && let Some(last) = disk.records.last() {
            let _ = write!(
                html,
                r##"<div><a href="#smart-record-{index}-{}">{} · SMART 检测失败</a></div>"##,
                disk.records.len() - 1,
                e(&database::human_time(&last.created))
            );
        }
        events(html, data, alerts);
        html.push_str("</details>");
    }
    for &(index, position) in &group.disks {
        let info = &data.disks[index].info;
        let sn = info.serial.trim();
        if !storage.previous_slots.contains_key(sn) {
            continue;
        }
        let alerts = archive.alerts.get(sn).map_or(&[][..], Vec::as_slice);
        let kind = if data.disks[index].nvme {
            "nvme"
        } else {
            "hdd"
        };
        let row_id = format!("disk-{kind}-{position}");
        disk_summary(html, data, &row_id, sn, Some(info.slot.trim()), &[], alerts);
        events(html, data, alerts);
        html.push_str("</details>");
    }
}
