//! 只渲染实际采集数据，继续使用现版报告 DOM 类、指标、工单文本和交互脚本。
use crate::{
    report::escape as e,
    structured::{self, Structured},
};
use std::fmt::Write;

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
    if major + smart + abnormal == 0 {
        return;
    }
    html.push_str(r#"<div class="report-attention" aria-label="重点关注"><strong title="规则命中和指标提醒不等于独立故障数；点击可定位首项相关证据。">重点关注</strong>"#);
    for (count, target, label, unit, tone) in [
        (major, major_target.as_str(), "重大规则命中", "项", "major"),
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
    html.push_str(r#"<span id="attention-note" class="attention-note">规则命中和指标提醒不等于独立故障数。</span></div>"#);
}
fn cell(html: &mut crate::report::Html<'_>, text: &str) {
    let _ = write!(html, "<td>{}</td>", e(text));
}
fn metric(html: &mut crate::report::Html<'_>, value: &structured::Cell) {
    let _ = write!(
        html,
        r#"<td><span class="{}">{}</span></td>"#,
        if value.bad { "bad" } else { "okraw" },
        e(&value.text)
    );
}
pub fn disks(html: &mut crate::report::Html<'_>, data: &Structured) {
    if !data.disks.is_empty() {
        html.push_str(r#"<section class="report-section"><div class="metric-heading metric-heading-section"><h2 id="disksec">磁盘与 SMART 信息</h2><p class="metric-note" data-search-ignore>红色为 SMART 指标提醒；累计值不能直接代表本次故障。点击盘位可复制原始信息。</p></div>"#);
        for nvme in [false, true] {
            let rows: Vec<_> = data.disks.iter().filter(|d| d.nvme == nvme).collect();
            if rows.is_empty() {
                continue;
            }
            if nvme {
                html.push_str(r#"<div class="metric-heading"><h3>NVMe/SSD 健康信息（关键指标）</h3><p class="metric-note" data-search-ignore>不安全断电为累计记录，需结合开关机证据核对；其余红色指标请结合用途与原始记录判断。</p></div>"#);
            }
            html.push_str(r#"<div data-report-search><div class="table-scroll"><table class="disktbl disk-table"><tr><th>盘位 📋</th><th>设备</th>"#);
            if nvme {
                html.push_str("<th>PCI<br>物理槽位</th>");
            }
            html.push_str("<th>型号</th><th>序列号</th><th>容量</th><th>硬盘名</th><th>用途</th><th>温度</th><th>通电时间</th>");
            if nvme {
                html.push_str("<th>已用寿命<br>Percentage Used</th><th>可用备用空间<br>Available Spare</th><th>不安全断电<br>Unsafe Shutdowns</th><th>累计写入<br>Data Units Written</th>");
            } else {
                html.push_str("<th>SMART 5<br>重映射扇区</th><th>SMART 197<br>待映射扇区</th><th>SMART 198<br>无法校正扇区</th><th>SMART 199<br>接口 CRC 错误</th>");
            }
            html.push_str("</tr>");
            for (i, disk) in rows.iter().enumerate() {
                let info = &disk.info;
                let kind = if nvme { "nvme" } else { "hdd" };
                let prefix = if nvme { "N" } else { "H" };
                let _ = write!(
                    html,
                    r#"<tr id="disk-{kind}-{i}"><td style="cursor:pointer;white-space:nowrap" title="点击复制该盘 sysinfo 原始信息（model/serial/size/name/dev_name/slot）" onclick="copyText('dk{prefix}{i}')"><b style="border-bottom:1px dashed #0ea5e9;color:#0369a1">{}</b><span hidden id="dk{prefix}{i}">{}</span></td>"#,
                    e(&structured::dash(&info.slot)),
                    e(&disk.raw_json)
                );
                let _ = write!(
                    html,
                    "<td><code>{}</code></td>",
                    e(&structured::dash(&info.dev_name))
                );
                if nvme {
                    cell(
                        html,
                        &structured::dash(
                            data.storage
                                .snapshot_pci
                                .get(&info.name)
                                .map_or("", String::as_str),
                        ),
                    );
                }
                for value in [
                    &structured::dash(&info.model),
                    &structured::dash(&info.serial),
                    &disk.size,
                    &structured::disk_label(&info.label),
                    &structured::disk_usage(&info.used_for),
                    &if info.temperature > 0 {
                        format!("{}°C", info.temperature)
                    } else {
                        "-".into()
                    },
                    &if info.power_on_hours > 0 {
                        format!("{} 小时", info.power_on_hours)
                    } else {
                        String::new()
                    },
                ] {
                    cell(html, value);
                }
                for value in &disk.smart {
                    metric(html, value);
                }
                if nvme {
                    cell(html, &disk.written);
                }
                html.push_str("</tr>");
            }
            html.push_str("</table></div>");
            if nvme {
                html.push_str(r#"<details class="metric-help" data-search-ignore><summary>NVMe 指标与物理槽位说明</summary><p class="hint">已用寿命 ≥80% 标红；可用备用空间低于阈值标红；不安全断电为累计记录，不能直接归因于本次故障；累计写入按 Data Units Written × 512000 字节换算。PCI 物理槽位取采集日志的最新枚举，未确认时显示“-”。</p></details>"#);
            } else {
                html.push_str(r#"<details class="metric-help" data-search-ignore><summary>指标说明与复制方法</summary><p class="hint">盘位可点击，复制 sysinfo 原始六字段。SMART 5 / 197 / 198 / 199 的 raw 值不为 0 显示红色；5/197/198 对应介质指标，199 对应接口 CRC 错误，不能把接口错误直接判为盘体坏道。累计值需结合用途和日志证据判断。</p></details>"#);
            }
            html.push_str("</div>");
        }
        html.push_str("</section>");
    }
    if !data.raids.is_empty() {
        html.push_str(r#"<section class="report-section"><div class="metric-heading metric-heading-section"><h2 id="raidsec">RAID 成员状态</h2><p class="metric-note" data-search-ignore>来源 mdstat.log（/proc/mdstat 快照）；在线/应有不一致或状态含缺失位（_）请结合成员盘证据核对，优先保护数据。</p></div><div data-report-search><div class="table-scroll"><table class="disktbl"><tr><th>阵列</th><th>级别</th><th>成员盘数量（在线/应有）</th><th>成员明细</th><th>降级状态</th></tr>"#);
        let slot_of = |part: &str| {
            let base = part.trim_end_matches(|c: char| c.is_ascii_digit());
            let base = if base.starts_with("nvme") || base.starts_with("mmcblk") {
                base.trim_end_matches('p')
            } else {
                base
            };
            data.disks
                .iter()
                .find(|d| d.info.name.trim_start_matches("/dev/") == base)
                .map_or(String::new(), |d| {
                    if d.info.slot.is_empty() {
                        String::new()
                    } else {
                        format!("（{}）", d.info.slot)
                    }
                })
        };
        for arr in &data.raids {
            let up = arr.status.matches('U').count();
            let up = if up == 0 { arr.online } else { up };
            let missing = arr.total.saturating_sub(up);
            html.push_str("<tr>");
            cell(html, &arr.name);
            cell(html, &arr.level);
            let _ = write!(
                html,
                r#"<td{}>{up}/{}</td><td>"#,
                if missing > 0 { r#" class="bad""# } else { "" },
                arr.total
            );
            let mut parts = Vec::new();
            for (dev, _, failed) in &arr.members {
                parts.push(format!(
                    "{}{}{}",
                    e(dev),
                    e(&slot_of(dev)),
                    if *failed {
                        r#" <span class="bad">⚠ 故障(F)</span>"#
                    } else {
                        ""
                    }
                ));
            }
            for (slot, status) in arr.status.chars().enumerate() {
                if status == '_' {
                    let text = arr
                        .members
                        .iter()
                        .find(|(_, s, f)| *s == slot && *f)
                        .map_or(format!("#{slot} 缺失"), |(dev, _, _)| {
                            format!("#{slot} {dev}{} 故障(F)", slot_of(dev))
                        });
                    parts.push(format!(r#"<span class="bad">{}</span>"#, e(&text)));
                }
            }
            html.push_str(&parts.join("、"));
            html.push_str("</td>");
            if missing > 0 {
                let _ = write!(
                    html,
                    r#"<td><span class="bad">⚠ 降级：缺少 {missing} 块成员盘</span></td>"#
                );
            } else {
                html.push_str(r#"<td><span class="okraw">正常</span></td>"#);
            }
            html.push_str("</tr>");
        }
        html.push_str("</table></div></div></section>");
    }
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
pub fn apps(html: &mut crate::report::Html<'_>, data: &Structured) {
    if data.apps.is_empty() {
        return;
    }
    let _ = write!(
        html,
        r#"<details class="fold-disk" data-report-search data-t="应用版本 app version build"><summary><span>应用版本</span><span class="dsub">共 {} 个应用服务，点击展开</span><span class="cnt">{} 条</span></summary><div class="fold-body"><div class="table-scroll" style="max-height:70vh;margin-top:6px"><table class="smart-table"><thead><tr><th style="min-width:150px">服务 / 应用</th><th>应用中文名</th><th>分类(config)</th><th>Build 版本(最新)</th><th>记录时间</th><th>来源日志</th></tr></thead><tbody>"#,
        data.apps.len(),
        data.apps.len()
    );
    for app in &data.apps {
        html.push_str("<tr>");
        for value in [&app.service, &app.name, &app.category] {
            cell(html, value);
        }
        if app.version.is_empty() {
            html.push_str(r#"<td class="no-build">— 未输出 Build 行</td><td colspan="2" class="no-build" style="font-size:12px">该应用日志内未发现 Build version 横幅（日志保留期内可能未重启过，或本身不打版本横幅）</td>"#);
        } else {
            let clock = crate::rules::storage::database::human_time(&app.time);
            for value in [&app.version, &clock, &app.source] {
                cell(html, value);
            }
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table></div></div></details>");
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
