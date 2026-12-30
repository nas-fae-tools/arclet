//! 只渲染实际采集数据，继续使用现版报告 DOM 类、指标、工单文本和交互脚本。
use crate::{
    report::escape as e,
    rules::storage::{database, layout, parent_disk},
    structured::{self, Structured},
};
use std::fmt::Write;
mod power;
mod recovery;

fn uglink_url(value: &str) -> Option<reqwest::Url> {
    let value = value.trim();
    // 日志内容只可指向官方入口，避免把采集到的任意地址变成可点击链接。
    if !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return reqwest::Url::parse(&format!("https://ug.link/{value}")).ok();
    }
    let url = reqwest::Url::parse(value).ok()?;
    (url.scheme() == "https"
        && matches!(url.host_str(), Some("ug.link" | "www.ug.link"))
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none())
    .then_some(url)
}

// 每份报告只拼装一次这些章节，按体积优化。逐条证据输出和转义仍按速度优化。
#[cfg_attr(not(debug_assertions), optimize(size))]
pub fn device(html: &mut String, data: &Structured) {
    html.push_str(r#"<section id="device-info" class="device-overview" aria-label="设备信息"><dl class="device-primary">"#);
    for (label, value, missing, class) in [
        ("NAS 型号", &data.device.model, "未识别", " model"),
        ("系统版本", &data.device.system_version, "未采集", ""),
        ("设备 SN", &data.device.sn, "未采集", ""),
        ("UGlink ID", &data.device.uglink_id, "未采集", ""),
    ] {
        let text = e(if value.is_empty() { missing } else { value });
        let content = if label == "UGlink ID" {
            uglink_url(value).map_or(text.clone(), |url| {
                format!(
                    r#"<a href="{}" target="_blank" rel="noopener noreferrer">{text}</a>"#,
                    e(url.as_str())
                )
                .into()
            })
        } else if label == "设备 SN" && !value.is_empty() {
            copy_field(value, "设备 SN").into()
        } else {
            text
        };
        let _ = write!(
            html,
            r#"<div class="device-field{class}"><dt>{label}</dt><dd{}>{content}</dd></div>"#,
            if value.is_empty() {
                r#" class="missing""#
            } else {
                ""
            }
        );
    }
    html.push_str("</dl></section>");
}

#[cfg_attr(not(debug_assertions), optimize(size))]
pub fn attention(
    html: &mut String,
    scan: &crate::analyzer::Scan,
    data: &Structured,
    categories: &[&str],
) {
    // 只汇总规则和快照已有的标记，不把计数解释成独立故障，也不新增判断。
    let mut major = 0;
    let mut major_target = String::new();
    for (ci, category) in categories.iter().enumerate() {
        for (ri, rule) in scan
            .rules
            .iter()
            .filter(|r| r.rule.category == *category)
            .enumerate()
        {
            if rule.rule.keyword.major && rule.count > 0 {
                major += 1;
                if major_target.is_empty() {
                    major_target = format!("rule-{ci}-{ri}");
                }
            }
        }
    }
    let (mut smart, mut hdd_index, mut nvme_index) = (0, 0, 0);
    let mut smart_target = String::new();
    for disk in &data.disks {
        let target = if disk.nvme {
            let id = format!("disk-nvme-{nvme_index}");
            nvme_index += 1;
            id
        } else {
            let id = format!("disk-hdd-{hdd_index}");
            hdd_index += 1;
            id
        };
        if disk.smart.iter().any(|cell| cell.bad) {
            smart += 1;
            if smart_target.is_empty() {
                smart_target = target;
            }
        }
    }
    let abnormal = data.boots.iter().filter(|e| e.abnormal).count();
    let degraded = data.raids.iter().filter(|raid| raid.degraded()).count();
    let raid_target = data
        .raids
        .iter()
        .position(|raid| raid.degraded())
        .map(|i| format!("raid-{i}"))
        .unwrap_or_default();
    let system = data
        .layout
        .iter()
        .position(|group| power::needs_attention(data, group));
    let ups = data.storage.ups.warning();
    if major + smart + abnormal + degraded == 0 && system.is_none() && !ups {
        return;
    }
    html.push_str(r#"<div class="report-attention" aria-label="重点关注"><strong title="规则命中和指标提醒不等于独立故障数；点击可定位首项相关证据。">重点关注</strong>"#);
    for (count, target, label, unit, tone) in [
        (major, major_target.as_str(), "重大规则命中", "项", "major"),
        (degraded, raid_target.as_str(), "阵列降级", "组", "major"),
        (
            smart,
            smart_target.as_str(),
            "SMART 指标提醒",
            "块",
            "notice",
        ),
        (abnormal, "boot-records", "异常关机证据", "条", "notice"),
    ] {
        if count > 0 {
            let _ = write!(
                html,
                r##"<a class="attention-link {tone}" href="#{target}" title="定位首项相关证据" aria-describedby="attention-note"><span>{label}</span> <strong>{count}</strong> <span>{unit}</span></a>"##
            );
        }
    }
    if let Some(i) = system {
        let _ = write!(
            html,
            r##"<a class="attention-link notice" href="#system-disk-{i}">系统盘需关注</a>"##
        );
    }
    if ups {
        html.push_str(r##"<a class="attention-link notice" href="#ups-info">UPS 需关注</a>"##);
    }
    html.push_str(r#"<span id="attention-note" class="attention-note">规则命中和指标提醒不等于独立故障数。</span></div>"#);
}
pub(crate) fn copy_field(value: &str, label: &str) -> String {
    if matches!(value.trim(), "" | "-") {
        return "—".into();
    }
    format!(
        r#"<button type="button" class="disk-copy" title="点击复制{label}" onclick="copyReportText(this.textContent)">{}</button>"#,
        e(value)
    )
}
fn cell(html: &mut crate::report::Html<'_>, text: &str) {
    let text = if matches!(text.trim(), "" | "-") {
        "—"
    } else {
        text
    };
    let _ = write!(html, "<td>{}</td>", e(text));
}
fn metric(html: &mut crate::report::Html<'_>, value: &structured::Cell) {
    // 任务列表恢复历史提醒时按四个 span 的顺序区分 SMART 指标，缺值也要保留位置。
    if matches!(value.text.trim(), "" | "-" | "—") {
        html.push_str(r#"<td><span class="okraw">—</span></td>"#);
        return;
    }
    let _ = write!(
        html,
        r#"<td><span class="{}">{}</span></td>"#,
        if value.bad { "bad" } else { "okraw" },
        e(&value.text)
    );
}

fn cache_label(html: &mut crate::report::Html<'_>, link: &layout::Binding, reverse: bool) {
    html.push_str(r#"<span class="cache-label">"#);
    if reverse {
        if let Some(id) = link.space {
            let _ = write!(html, r##"<a href="#space-{id}">{}</a>"##, e(&link.target));
        } else {
            let _ = write!(
                html,
                "{} · {} · 存储空间待确认",
                e(&link.target),
                e(&link.mode)
            );
        }
    } else if let Some(cache) = &link.cache {
        let _ = write!(
            html,
            r##"<a href="#cache-{}">{}</a>"##,
            e(cache.trim_start_matches("SSD缓存")),
            e(cache)
        );
    } else {
        html.push_str("SSD缓存");
    }
    let _ = write!(html, " · <code>{}</code>", e(&link.kind));
    if !link.historical.is_empty() {
        let _ = write!(
            html,
            r#"<span title="历史 lsblk 设备树，时间为 UTC+8">历史 {}</span>"#,
            e(&link.historical)
        );
    }
    if !reverse || link.space.is_some() {
        let _ = write!(html, " · {}", e(&link.mode));
    }
    html.push_str("</span>");
    if !link.conflict.is_empty() {
        let _ = write!(
            html,
            r#"<details class="cache-evidence"><summary>类型依据冲突</summary>{}</details>"#,
            e(&link.conflict)
        );
    }
}

fn space_row(html: &mut crate::report::Html<'_>, space: &layout::Space) {
    let anchor = space
        .cache
        .as_ref()
        .and_then(|c| c.space)
        .map_or_else(String::new, |id| format!(r#" id="space-{id}""#));
    let _ = write!(
        html,
        r#"<div class="space-row"{anchor}><div class="space-label"><strong>{}</strong> <span>{}</span> <span>{}</span>"#,
        e(&space.name),
        e(&space.fs),
        e(&space.mount)
    );
    if let Some(cache) = &space.cache {
        cache_label(html, cache, false);
    }
    if let Some(usage) = &space.usage
        && usage.historical
    {
        let _ = write!(
            html,
            r#"<span class="past-volume"><span>容量 {}</span><span>历史快照 {}（UTC+8）</span></span>"#,
            e(&space.size),
            e(&usage.stamp)
        );
    }
    html.push_str("</div>");
    if let Some(usage) = &space.usage {
        let (tone, label) = match usage.percent {
            _ if usage.historical => ("past-usage", "当时已用"),
            90.. => ("critical", "已用"),
            80.. => ("warning", "已用"),
            _ => ("", "已用"),
        };
        let _ = write!(
            html,
            r#"<div class="space-usage {tone}"><div>{label} <strong>{}</strong>"#,
            e(&usage.used)
        );
        if !usage.historical {
            let _ = write!(html, " / {}", e(&space.size));
        }
        let period = if usage.historical { "历史" } else { "" };
        let _ = write!(
            html,
            r#" <span>可用 {}</span><b>{}%</b></div><progress aria-label="{} {period}使用率" max="100" value="{}"></progress></div>"#,
            e(&usage.available),
            usage.percent,
            e(&space.name),
            usage.percent.min(100)
        );
    } else {
        let _ = write!(
            html,
            r#"<div class="space-usage">容量 <strong>{}</strong> <span>占用未采集</span></div>"#,
            e(&structured::dash(&space.size))
        );
    }
    html.push_str("</div>");
}
fn part_state(raid: &structured::Raid, part: &str, failed: bool) -> (&'static str, &'static str) {
    if failed {
        ("bad", "故障(F)")
    } else if let Some(state) = raid.special_members.get(part) {
        ("storage-note", state)
    } else if raid.up()
        == raid
            .members
            .iter()
            .filter(|(p, _, failed)| !failed && !raid.special_members.contains_key(p))
            .count()
    {
        ("okraw", "在线")
    } else {
        ("", "阵列成员")
    }
}
fn raid_row(
    html: &mut crate::report::Html<'_>,
    data: &Structured,
    idx: usize,
    group: &layout::Group,
) {
    let arr = &data.raids[idx];
    let up = arr.up();
    let level = if group.level.eq_ignore_ascii_case(&arr.level) {
        ""
    } else {
        &arr.level
    };
    let _ = write!(
        html,
        r#"<div class="raid-line" id="raid-{idx}"><strong>{}</strong> {} "#,
        e(&arr.name),
        e(level)
    );
    if arr.status.is_empty() && arr.online == 0 {
        html.push_str("<span>在线状态未采集</span>");
    } else if arr.degraded() {
        let _ = write!(
            html,
            r#"<span class="bad">{up}/{} 在线 · 降级</span>"#,
            arr.total
        );
    } else {
        let _ = write!(
            html,
            r#"<span class="okraw">{up}/{} 在线</span>"#,
            arr.total
        );
    }
    if !arr.operation.is_empty() {
        let _ = write!(html, r#"<b class="storage-note">{}</b>"#, e(&arr.operation));
    }
    if !group.suspected_missing {
        for (slot, _) in arr.status.match_indices('_') {
            let _ = write!(
                html,
                r#"<span class="bad" title="RAID 逻辑位置">#{slot} 缺失</span>"#
            );
        }
    }
    if arr.up() < arr.total
        && arr.degraded()
        && group.unseen.is_empty()
        && !arr.members.iter().any(|m| m.2)
    {
        html.push_str(r#"<span class="storage-note">身份待确认</span>"#);
    }
    // 跨池或缺少快照时没有可承载阵列状态的对应行，保留 mdstat 中的分区和状态。
    if group.title == layout::UNKNOWN || group.raids.len() > 1 {
        for (part, _, failed) in &arr.members {
            let (tone, state) = part_state(arr, part, *failed);
            let _ = write!(html, r#"<span class="{tone}">{} {state}</span>"#, e(part));
        }
    }
    html.push_str("</div>");
}
fn member_state(
    data: &Structured,
    group: &layout::Group,
    disk: &structured::Disk,
) -> (&'static str, &'static str) {
    let [index] = group.raids.as_slice() else {
        return ("", "待确认");
    };
    let raid = &data.raids[*index];
    let name = layout::member_name(disk);
    if matches!(name.as_str(), "" | "-")
        || !data.storage.notice.is_empty()
        || group.title == layout::UNKNOWN
    {
        return ("", "待确认");
    }
    let mut parts = raid
        .members
        .iter()
        .filter(|(part, _, _)| parent_disk(part) == name);
    let Some((part, _, failed)) = parts.next() else {
        return ("storage-note", "未在阵列");
    };
    if parts.next().is_some() {
        return ("", "待确认");
    }
    part_state(raid, part, *failed)
}
fn registered_state(group: &layout::Group) -> (&'static str, &'static str) {
    if group.suspected_missing {
        ("bad", "缺失")
    } else {
        ("storage-note", "身份待确认")
    }
}
fn missing_evidence(html: &mut crate::report::Html<'_>, data: &Structured, group: &layout::Group) {
    if group.unseen.is_empty() || group.historical_members_only() {
        return;
    }
    html.push_str(r#"<details class="missing-evidence"><summary>查看缺盘判断依据</summary>"#);
    if group.suspected_missing {
        let raid = &data.raids[group.raids[0]];
        let _ = write!(
            html,
            "<div>mdstat.log 显示 {} 在线 {}/{}，在线成员的 SN 均与 storage_db 登记一致。仅下列登记盘未在 sysinfo.json 中识别。</div>",
            e(&raid.name),
            raid.up(),
            raid.total
        );
    } else {
        html.push_str("<div>下列 storage_db 登记盘未在 sysinfo.json 中识别，当前阵列证据不足以唯一确认缺盘。</div>");
    }
    for &idx in &group.unseen {
        let disk = &data.storage.database.disks[idx];
        let _ = write!(
            html,
            "<div>成员 disk_id {} · SN {}",
            disk.id,
            copy_field(&disk.serial, "序列号")
        );
        if let Some(last) = disk.records.last() {
            let _ = write!(
                html,
                " · 最近一次历史 SMART 检测 {} {}",
                e(&last.created),
                e(&database::status_text(last.status))
            );
        }
        html.push_str("</div>");
    }
    html.push_str("</details>");
}
fn disk_history(html: &mut crate::report::Html<'_>, data: &Structured, group: &layout::Group) {
    let db = &data.storage.database;
    let Some(first) = group.history.first() else {
        return;
    };
    let latest = &db.disks[first.index];
    let _ = write!(
        html,
        r#"<details class="disk-history"><summary>历史登记盘（{}）<span>{}"#,
        group.history.len(),
        e(&latest.serial)
    );
    if !latest.last_registered.is_empty() {
        let stamp = database::human_time(&latest.last_registered);
        let _ = write!(html, " · 最后登记 {}", e(stamp.get(..10).unwrap_or(&stamp)));
    }
    html.push_str("</span></summary>");
    for entry in &group.history {
        let disk = &db.disks[entry.index];
        let state = match &entry.replacement {
            Some(r) if r.confirmed => "已替换",
            Some(_) => "疑似已替换",
            None => "历史登记",
        };
        let _ = write!(
            html,
            r#"<div class="history-record"><div title="storage_db · disk_id {}"><strong>{}</strong> {} <span>{}</span> <b>{state}</b></div>"#,
            disk.id,
            copy_field(&disk.model, "型号"),
            copy_field(&disk.serial, "序列号"),
            e(&structured::dash(&layout::bytes(disk.size)))
        );
        if let Some((_, slot)) = data.storage.last_slots.get(disk.serial.trim()) {
            let _ = write!(html, "<div>历史盘位 {}</div>", e(slot));
        }
        if let Some(last) = disk.records.last() {
            let _ = write!(
                html,
                "<div>{}　最近一次 SMART 检测{}</div>",
                e(&database::human_time(&last.created)),
                e(&database::status_text(last.status))
            );
        }
        if !disk.last_registered.is_empty() {
            let _ = write!(
                html,
                "<div>{}　最后登记</div>",
                e(&database::human_time(&disk.last_registered))
            );
        }
        if let Some(new) = &entry.replacement {
            let info = &data.disks[new.current].info;
            let _ = write!(
                html,
                "<div>{}　{} 首次登记",
                e(&database::human_time(&new.created)),
                copy_field(&info.serial, "序列号")
            );
            let label = structured::disk_label(&info.label);
            let position = if label == "-" { &info.slot } else { &label };
            if !matches!(position.as_str(), "" | "-") {
                let _ = write!(html, "（当前{}）", e(position));
            }
            html.push_str("</div>");
        }
        html.push_str("</div>");
    }
    html.push_str("</details>");
}
fn storage_groups(html: &mut crate::report::Html<'_>, data: &Structured, rule_ids: &[String]) {
    if data.layout.is_empty() {
        return;
    }
    html.push_str(r#"<section class="report-section storage-overview"><div class="metric-heading metric-heading-section"><h2 id="disksec">存储与磁盘</h2><p class="metric-note" data-search-ignore>"#);
    if let Some(stamp) = data
        .layout
        .iter()
        .flat_map(|g| &g.spaces)
        .filter_map(|s| s.usage.as_ref())
        .filter(|u| !u.historical)
        .map(|u| &u.stamp)
        .find(|s| !s.is_empty())
    {
        let _ = write!(
            html,
            r#"<span class="storage-usage-time">最新用量快照上文时间 {}（UTC+8）。</span>"#,
            e(stamp)
        );
    }
    let combined = recovery::combined_history(data);
    recovery::heading(html, data, combined);
    html.push_str(r#"</p><div class="storage-switch" role="group" aria-label="存储与磁盘视图" hidden><button type="button" data-view="storage" aria-pressed="true">存储视图</button><button type="button" data-view="disks" aria-pressed="false">硬盘视图</button></div></div>"#);
    // 保留原分组索引，避免折叠历史卡片改变盘位、缓存和错误证据的锚点。
    let first_raid = data.layout.iter().find_map(|g| g.raids.first()).copied();
    if combined {
        recovery::history_summary(html, data, None);
        for (index, group) in data.layout.iter().enumerate() {
            if group.historical {
                storage_card(html, data, rule_ids, index, first_raid);
            }
        }
        html.push_str("</details>");
    }
    for (group_idx, group) in data.layout.iter().enumerate() {
        if group.historical {
            if combined {
                continue;
            }
            recovery::history_summary(html, data, Some(group));
        }
        storage_card(html, data, rule_ids, group_idx, first_raid);
        if group.historical {
            html.push_str("</details>");
        }
    }
    html.push_str(r#"<p class="metric-note" data-search-ignore>RAID 在线/应有取自 mdstat.log，缺失位需结合成员盘核对。SMART 5、197、198 为介质指标，199 为接口 CRC 错误。NVMe 已用寿命 ≥80% 或备用空间低于阈值标红，累计写入按 512000 字节/单位换算。PCI 槽位取最新枚举。</p></section>"#);
}

fn storage_card(
    html: &mut crate::report::Html<'_>,
    data: &Structured,
    rule_ids: &[String],
    group_idx: usize,
    first_raid: Option<usize>,
) {
    let group = &data.layout[group_idx];
    let history = if group.historical {
        " data-historical"
    } else {
        ""
    };
    let _ = write!(
        html,
        r#"<div class="storage-group" data-report-search{history}>"#
    );
    if group.system {
        power::system_disk(html, data, group, group_idx, rule_ids);
    } else {
        let cache = group.title.starts_with("SSD缓存");
        let anchor = if cache {
            format!(
                r#" id="cache-{}""#,
                e(group.title.trim_start_matches("SSD缓存"))
            )
        } else {
            String::new()
        };
        let _ = write!(
            html,
            r#"<div class="storage-title"{anchor}><span class="storage-icon pool" aria-hidden="true"></span><strong>{}</strong>"#,
            e(&group.title)
        );
        // 缺少登记库时，独立的卷和盘位记录已在标题中标明历史来源。
        if group.historical && (cache || !data.storage.database.pools.is_empty()) {
            html.push_str(r#"<b class="past-label">仅历史记录</b>"#);
        } else if group.historical_members_only() {
            html.push_str(r#"<b class="past-label">历史硬盘记录</b>"#);
        }
        if !group.level.is_empty() {
            let _ = write!(html, r#"<b class="storage-level">{}</b>"#, e(&group.level));
        }
        if !group.size.is_empty() {
            let label = if cache {
                "缓存容量"
            } else if group.historical || group.historical_members_only() {
                "登记容量"
            } else {
                "池容量"
            };
            let _ = write!(html, "<span>{label} {}</span>", e(&group.size));
        }
        if group.raids.is_empty() && !group.disks.is_empty() {
            let _ = write!(html, "<span>已识别 {} 块硬盘</span>", group.disks.len());
        }
        if group.historical_members_only() {
            let _ = write!(html, "<span>登记 {} 块</span>", group.unseen.len());
        }
        if cache && group.cache_targets.is_empty() {
            html.push_str(r#"<span class="cache-pending">存储空间、类型及模式待确认</span>"#);
        }
        html.push_str("</div>");
    }
    let pending = group.cache_targets.iter().filter(|t| !t.observed).count();
    for target in &group.cache_targets {
        cache_label(html, target, true);
        if !target.observed && pending != group.cache_targets.len() {
            html.push_str(r#"<span class="cache-pending">运行状态待确认</span>"#);
        }
    }
    if pending > 0 && pending == group.cache_targets.len() {
        html.push_str(r#"<span class="cache-pending">运行状态待确认</span>"#);
    }
    if group.historical_members_only() {
        recovery::group_status(html, data, group);
    }
    for &idx in &group.raids {
        if first_raid == Some(idx) {
            html.push_str(r#"<span id="raidsec"></span>"#);
        }
        raid_row(html, data, idx, group);
    }
    for &idx in &group.other_usage {
        let disk = &data.disks[idx];
        let _ = write!(
            html,
            r#"<span class="storage-note">登记盘 · 当前{} · {}</span>"#,
            e(&structured::disk_usage(&disk.info.used_for)),
            copy_field(&disk.info.serial, "序列号")
        );
    }
    if !group.system {
        if group.title == layout::PAST_DISKS {
            recovery::slots(html, data);
        }
        for space in &group.spaces {
            space_row(html, space);
        }
        disk_tables(html, data, group, group_idx);
        recovery::clues(html, data, group, group_idx);
        missing_evidence(html, data, group);
        disk_history(html, data, group);
    }
    html.push_str("</div>");
}
fn disk_tables(
    html: &mut crate::report::Html<'_>,
    data: &Structured,
    group: &layout::Group,
    group_idx: usize,
) {
    for nvme in [false, true] {
        let rows: Vec<_> = group
            .disks
            .iter()
            .filter(|(idx, _)| data.disks[*idx].nvme == nvme)
            .collect();
        let unseen: Vec<_> = group
            .unseen
            .iter()
            .map(|&idx| (idx, &data.storage.database.disks[idx]))
            .filter(|(_, disk)| disk.kind.eq_ignore_ascii_case("nvme") == nvme)
            .collect();
        if rows.is_empty() && unseen.is_empty() {
            continue;
        }
        let kind = if nvme { "nvme" } else { "hdd" };
        if group.historical_members_only() {
            html.push_str(r#"<div class="table-scroll"><table class="disktbl disk-table past-table" aria-label="历史 SMART 检测记录"><tr><th>历史盘位</th><th>本次状态</th><th>型号</th><th>序列号</th><th>容量</th><th>历史检测</th><th>检测温度</th>"#);
        } else {
            let _ = write!(
                html,
                r#"<div class="table-scroll"><table class="disktbl disk-table" data-disk-kind="{kind}"><tr><th>盘位</th><th>设备</th><th>型号</th><th>序列号</th><th>容量</th><th>阵列状态</th><th>温度</th>"#
            );
        }
        html.push_str("<th>通电时间</th>");
        let show_usage = group.title == layout::UNKNOWN;
        if nvme {
            html.push_str("<th>已用寿命</th><th>可用备用空间</th><th>不安全断电<br>累计次数</th><th>累计写入</th>");
        } else {
            html.push_str("<th>SMART 5<br>重映射扇区</th><th>SMART 197<br>待映射扇区</th><th>SMART 198<br>无法校正扇区</th><th>SMART 199<br>接口 CRC 错误</th>");
        }
        html.push_str("</tr>");
        for &(idx, i) in rows {
            let disk = &data.disks[idx];
            let info = &disk.info;
            let prefix = if nvme { "N" } else { "H" };
            let label = structured::disk_label(&info.label);
            let slot = structured::dash(&info.slot);
            let primary = if label == "-" && slot == "-" {
                "—"
            } else if label == "-" {
                &slot
            } else {
                &label
            };
            let _ = write!(
                html,
                r#"<tr id="disk-{kind}-{i}"><td class="disk-slot" data-label="{}"><button type="button" title="点击复制该盘 sysinfo 原始信息（model/serial/size/name/dev_name/slot）" aria-label="复制 {} 的盘位原始信息" onclick="copyText('dk{prefix}{i}')"><b>{}</b>"#,
                e(&label),
                e(primary),
                e(primary)
            );
            if slot != "-" && slot != primary {
                let _ = write!(html, "<small>{}</small>", e(&slot));
            }
            let _ = write!(
                html,
                r#"</button><span hidden id="dk{prefix}{i}">{}</span></td>"#,
                e(&disk.raw_json)
            );
            html.push_str("<td>");
            if matches!(info.dev_name.trim(), "" | "-") {
                html.push_str("—");
            } else {
                let _ = write!(html, "<code>{}</code>", e(&info.dev_name));
            }
            if nvme
                && let Some(pci) = data.storage.snapshot_pci.get(&info.name)
                && !matches!(pci.trim(), "" | "-")
            {
                let _ = write!(html, "<small>PCI {}</small>", e(pci));
            }
            html.push_str("</td>");
            let _ = write!(
                html,
                "<td>{}</td><td>{}</td>",
                copy_field(&info.model, "型号"),
                copy_field(&info.serial, "序列号")
            );
            cell(html, &disk.size);
            if show_usage {
                let _ = write!(
                    html,
                    "<td>待确认<small>用途：{}</small></td>",
                    e(&structured::disk_usage(&info.used_for))
                );
            } else if group.raids.len() == 1 || !group.unseen.is_empty() {
                let (tone, state) = member_state(data, group, disk);
                let _ = write!(html, r#"<td class="{tone}">{state}</td>"#);
            } else {
                cell(html, "—");
            }
            for value in [
                &if info.temperature > 0 {
                    format!("{}°C", info.temperature)
                } else {
                    "—".into()
                },
                &if info.power_on_hours > 0 {
                    format!("{} h", info.power_on_hours)
                } else {
                    "—".into()
                },
            ] {
                cell(html, value);
            }
            for (column, value) in disk.smart.iter().enumerate() {
                if nvme && column == 2 && value.bad {
                    let _ = write!(html, r#"<td class="storage-note">{}</td>"#, e(&value.text));
                } else {
                    metric(html, value);
                }
            }
            if nvme {
                cell(html, &disk.written);
            }
            html.push_str("</tr>");
        }
        let (tone, state) = registered_state(group);
        for (idx, disk) in unseen {
            if group.historical_members_only() {
                recovery::row(html, data, group, group_idx, idx, disk);
                continue;
            }
            let _ = write!(
                html,
                r#"<tr class="registered {tone}" id="disk-registered-{group_idx}-{idx}" title="型号、序列号和容量来自 storage_db 登记，历史盘位取自同一序列号的日志"><td>"#
            );
            if let Some((_, slot)) = data.storage.last_slots.get(disk.serial.trim()) {
                let _ = write!(html, "历史 {}", e(&slot.to_ascii_uppercase()));
            } else {
                html.push_str("—");
            }
            html.push_str("</td>");
            recovery::unseen_status(html, data);
            let _ = write!(
                html,
                r#"<td>{}</td><td>{}</td>"#,
                copy_field(&disk.model, "型号（来源：storage_db 登记）"),
                copy_field(&disk.serial, "序列号（来源：storage_db 登记）"),
            );
            cell(html, &layout::bytes(disk.size));
            cell(html, state);
            // 历史 SMART 记录只作判断依据，不能填入当前的温度、通电时间及四项指标。
            for _ in 0..6 {
                cell(html, "—");
            }
            html.push_str("</tr>");
        }
        html.push_str("</table></div>");
    }
}
#[cfg_attr(not(debug_assertions), optimize(size))]
pub fn disks(html: &mut crate::report::Html<'_>, data: &Structured, rule_ids: &[String]) {
    // 仅在解析存储章节期间暂缓其绘制。禁用脚本时照常显示原生表格。
    html.push_str(r#"<script>document.documentElement.classList.add('storage-pending')</script>"#);
    storage_groups(html, data, rule_ids);
    html.push_str("<script>");
    html.push_str(include_str!("../assets/report_disks.js"));
    html.push_str(
        "</script><script>document.documentElement.classList.remove('storage-pending')</script>",
    );
    {
        html.push_str(r#"<section class="report-section"><h2 id="diskdiag">硬盘诊断</h2><details class="fold-disk" data-report-search data-t="块设备信息 lsblk"><summary><span>块设备信息</span></summary><div class="fold-body">"#);
        for (source, text) in &data.blocks {
            let _ = write!(
                html,
                r#"<div class="block-device-source"><div class="loc">{}</div><pre class="block-device-raw"><code>{}</code></pre></div>"#,
                e(source),
                e(text)
            );
        }
        html.push_str("</div></details>");
        crate::report_storage::database(html, &data.storage);
        html.push_str("</section>");
    }
}
fn fill(template: &str, values: &[&str]) -> String {
    let mut out = String::new();
    for (i, part) in template.split("%s").enumerate() {
        if i > 0 {
            out.push_str(values[i - 1]);
        }
        out.push_str(part);
    }
    out
}

#[cfg_attr(not(debug_assertions), optimize(size))]
pub fn system(html: &mut crate::report::Html<'_>, data: &Structured) {
    let d = &data.device;
    let basic = fill(
        include_str!("../assets/basic-info.txt"),
        &[&d.system_version, &d.model, &d.sn, &d.uglink_id],
    );
    let after = fill(
        include_str!("../assets/after-sales.txt"),
        &[&d.model, &d.sn],
    );
    // 此 DOM 与原 writeReportHeader 之外的工单模板一致；内容直接来自原模板，不另建报告主题。
    html.push_str(r#"<section class="report-section"><h2 id="sysinfo">系统信息</h2><details class="fold-disk" data-search-persistent><summary><span>📋 工单信息模板（TAPD / 售后，点开后编辑或复制）</span></summary><div class="fold-body"><div class="template-toolbar"><div class="template-tabs" id="infoTemplateTabs" role="tablist" aria-label="信息模板"><span class="template-indicator" aria-hidden="true"></span><button class="btn ghost" type="button" role="tab" id="sysinfoTab" aria-controls="sysinfoPanel" aria-selected="true" tabindex="0" data-text-id="sysinfoText">工单模板</button><button class="btn ghost" type="button" role="tab" id="afterSalesTab" aria-controls="afterSalesPanel" aria-selected="false" tabindex="-1" data-text-id="afterSalesText">售后模板</button></div><button class="btn ghost" id="templateCopyButton" type="button" data-text-id="sysinfoText" onclick="copyText(this.getAttribute('data-text-id'), this)">📋 复制工单模板</button></div>"#);
    let _ = write!(
        html,
        r#"<div role="tabpanel" id="sysinfoPanel" aria-labelledby="sysinfoTab"><textarea class="basic-pre template-editor" id="sysinfoText" aria-labelledby="sysinfoTab" rows="18" autocomplete="off" spellcheck="false">{}</textarea></div><div role="tabpanel" id="afterSalesPanel" aria-labelledby="afterSalesTab" hidden><textarea class="basic-pre template-editor" id="afterSalesText" aria-labelledby="afterSalesTab" rows="11" autocomplete="off" spellcheck="false">{}</textarea></div><p class="hint">可直接修改内容；修改仅在本次打开期间保留，刷新或重新打开后恢复初始内容。</p></div></details>"#,
        e(&basic),
        e(&after)
    );
    if let Some(memory) = &data.memory {
        let count = memory.devices.len();
        let warnings = memory.devices.iter().filter(|d| d.warn).count();
        let _ = write!(
            html,
            r#"<div data-report-search><details class="fold-disk" id="memory-info"><summary><span>{}</span><span class="dsub">{}</span>"#,
            e(&memory.title),
            if count > 0 {
                format!("已安装 {count} 条")
            } else {
                "未采集到内存条信息".into()
            }
        );
        if warnings > 0 {
            let _ = write!(
                html,
                r#"<span class="memory-warn">⚠ {warnings} 条待核对</span>"#
            );
        }
        html.push_str(r#"</summary><div class="fold-body">"#);
        if count > 0 {
            html.push_str(r#"<div class="memory-scroll"><table class="smart-table memory-table" id="memory-table"><thead><tr><th>品牌</th><th>型号</th><th>序列号</th><th>大小</th><th>类型</th><th>官方兼容列表</th></tr></thead><tbody>"#);
            for d in &memory.devices {
                html.push_str("<tr>");
                for value in [&d.brand, &d.model, &d.serial, &d.size, &d.kind] {
                    cell(html, if value.is_empty() { "未提供" } else { value });
                }
                let _ = write!(
                    html,
                    r#"<td{} title="{}">{}</td></tr>"#,
                    if d.warn {
                        r#" class="memory-warn""#
                    } else {
                        ""
                    },
                    e(&d.advice),
                    e(&d.status)
                );
            }
            html.push_str("</tbody></table></div>");
            for d in memory.devices.iter().filter(|d| d.warn) {
                let _ = write!(
                    html,
                    r#"<p class="memory-notice">⚠ {}：{}</p>"#,
                    e(&d.model),
                    e(&d.advice)
                );
            }
        } else {
            html.push_str(
                r#"<p class="hint">未采集到已安装的内存条信息，请展开原始 DMI 核对。</p>"#,
            );
        }
        let _ = write!(
            html,
            r#"<p class="hint">兼容数据：{} · <a href="{}" target="_blank" rel="noopener noreferrer">查看官网 ↗</a></p><details class="memory-raw"><summary>查看原始 DMI</summary>"#,
            e(&memory.collected_on),
            e(&memory.source_url)
        );
        for hit in &memory.evidence {
            let _ = write!(
                html,
                r#"<p class="hint">来源 {} : {}</p><pre>{}</pre>"#,
                e(&hit.file),
                hit.line_no,
                e(&format!("{}\n{}", hit.line, hit.context.join("\n")))
            );
        }
        html.push_str("</details></div></details></div>");
    }
    power::ups(html, &data.storage.ups);
    boots(html, data);
    html.push_str("</section>");
}
fn boots(html: &mut crate::report::Html<'_>, data: &Structured) {
    if data.boots.is_empty() {
        return;
    }
    let boot_count = data.boots.iter().filter(|e| e.kind == "开机").count();
    let abnormal = data.boots.iter().filter(|e| e.abnormal).count();
    let risk = data.boots.iter().filter(|e| e.risk).count();
    let total = data.boots.len();
    let off_count = total - boot_count;
    // 沿用 WinUI 的折叠栏警告；同时有两类证据时保留红色异常关机提示。
    let (fault, warning) = if abnormal > 0 {
        (
            " fault",
            r#"<span class="fic" aria-hidden="true">⚠</span> "#,
        )
    } else if risk > 0 {
        (
            "",
            r#"<span style="color:#b45309" aria-hidden="true">⚠</span> "#,
        )
    } else {
        ("", "")
    };
    let _ = write!(
        html,
        r#"<details class="fold-disk{fault}" id="boot-records" data-report-search><summary><span>{warning}开关机记录</span><span class="dsub">开机 {boot_count} 次 · 关机/重启 {off_count} 次 · 异常 {abnormal} 次 · 风险服务 {risk} 次</span><span class="cnt">{total} 条</span></summary><div class="fold-body"><div class="table-scroll" style="max-height:70vh"><table class="smart-table"><thead><tr><th>时间</th><th>事件</th><th>说明</th></tr></thead><tbody>"#
    );
    for event in &data.boots {
        let (kind, color) = if event.abnormal {
            ("开机（⚠ 异常关机）", "color:#b91c1c;font-weight:700;")
        } else if event.risk {
            ("开机（⚠ 恶意关机服务）", "color:#b45309;font-weight:700;")
        } else {
            (event.kind.as_str(), "")
        };
        let detail = if !event.abnormal_evidence.is_empty() {
            event.abnormal_evidence.as_str()
        } else if event.abnormal {
            "上次会话无正常关机流程，疑似直接断电/死机断电；具体原因需结合日志核对。"
        } else if event.risk {
            "本次开机后检测到 shutdown.service - Auto Shutdown，请核对服务来源。"
        } else {
            &event.detail
        };
        let _ = write!(
            html,
            r#"<tr><td><button class="boot-time-copy" type="button" title="点击复制时间戳" onclick="copyReportText(this.textContent)">{}</button></td><td style="{color}white-space:nowrap">{}</td><td>{}</td></tr>"#,
            e(&event.time),
            e(kind),
            e(detail)
        );
    }
    html.push_str("</tbody></table></div></div></details>");
}

#[cfg(test)]
mod tests {
    use super::uglink_url;

    #[test]
    fn only_official_uglink_addresses_are_clickable() {
        assert_eq!(
            uglink_url("sample-nas_123").unwrap().as_str(),
            "https://ug.link/sample-nas_123"
        );
        assert_eq!(
            uglink_url("https://www.ug.link/sample-nas?x=1&y=2")
                .unwrap()
                .as_str(),
            "https://www.ug.link/sample-nas?x=1&y=2"
        );
        for value in [
            "",
            "bad<id>",
            "javascript:alert(1)",
            "http://ug.link/sample",
            "https://ug.link.evil.test/sample",
            "https://user@ug.link/sample",
            "https://ug.link:8080/sample",
        ] {
            assert!(uglink_url(value).is_none(), "{value}");
        }
    }
}
