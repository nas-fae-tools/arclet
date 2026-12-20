use crate::{
    apps::{Applications, Source, Version, display_name},
    report::{Html, escape as e},
    rules::storage::database::human_time,
};
use std::fmt::Write;

fn location(html: &mut Html<'_>, source: &Source) {
    let _ = write!(html, "{} · 第 {} 行", e(&source.file), source.line);
}

fn evidence(html: &mut Html<'_>, label: &str, version: &Version) {
    let _ = write!(
        html,
        "<div>{label} · {} · {} · ",
        e(&version.value),
        e(&human_time(&version.time))
    );
    location(html, &version.source);
    html.push_str("</div>");
}

pub fn render(html: &mut Html<'_>, data: &Applications, categories: &[&str]) {
    if !data.apps.is_empty() {
        let _ = write!(
            html,
            r#"<details class="fold-disk" data-report-search data-t="应用版本 app version build"><summary><span>应用版本</span><span class="dsub">共 {} 个应用服务，点击展开</span><span class="cnt">{} 条</span></summary><div class="fold-body"><div class="table-scroll app-table" style="max-height:70vh;margin-top:6px"><table class="smart-table"><thead><tr><th style="min-width:150px">服务 / 应用</th><th>应用中文名</th><th>分类(config)</th><th>Build 版本(最新)</th><th>记录时间</th><th>来源日志</th></tr></thead><tbody>"#,
            data.apps.len(),
            data.apps.len()
        );
        for app in &data.apps {
            let (preferred, source_label) = if let Some(build) = &app.build {
                (Some(build), "")
            } else {
                (app.package_version.as_ref(), "（应用中心事件）")
            };
            let service = if app.service.is_empty() {
                app.package
            } else {
                &app.service
            };
            let _ = write!(
                html,
                "<tr><td>{}</td><td>{}</td><td>",
                e(service),
                e(app.name)
            );
            if let Some(index) = categories
                .iter()
                .position(|category| *category == app.category)
            {
                let _ = write!(
                    html,
                    r##"<a class="app-category-link" href="#cat{index}">{}</a>"##,
                    e(&app.category)
                );
            } else {
                html.push_str(&e(&app.category));
            }
            html.push_str("</td><td>");
            if let Some(version) = preferred {
                let _ = write!(
                    html,
                    r#"<details class="app-evidence"><summary title="查看版本来源">{}</summary><div class="app-source">"#,
                    e(&version.value)
                );
            } else {
                html.push_str(r#"<details class="app-evidence"><summary title="查看应用标识">未采集</summary><div class="app-source">"#);
            }
            if let Some(package) = &app.package_version {
                evidence(html, "应用包", package);
            }
            if let Some(build) = &app.build {
                evidence(html, "服务 Build", build);
            }
            let _ = write!(html, "<div><code>{}</code>", e(app.package));
            if !app.service.is_empty() {
                let _ = write!(html, " · <code>{}</code>", e(&app.service));
            }
            html.push_str("</div></div></details></td>");
            if let Some(version) = preferred {
                let file = version
                    .source
                    .file
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(&version.source.file);
                let _ = write!(
                    html,
                    "<td>{}</td><td>{}{source_label}</td>",
                    e(&human_time(&version.time)),
                    e(file)
                );
            } else {
                html.push_str("<td>—</td><td>—</td>");
            }
            html.push_str("</tr>");
        }
        html.push_str("</tbody></table></div></div></details>");
    }
    if !data.failures.is_empty() {
        let _ = write!(
            html,
            r#"<details class="fold-disk" data-report-search><summary><span class="bad">应用失败</span><span class="cnt">{} 条</span></summary><div class="fold-body">"#,
            data.failures.len()
        );
        for failure in &data.failures {
            let _ = write!(
                html,
                r#"<details class="app-evidence"><summary>{} · {}</summary><div class="app-source"><div>{} · "#,
                e(display_name(&failure.package)),
                failure.label,
                e(&human_time(&failure.time))
            );
            location(html, &failure.source);
            html.push_str("</div>");
            if let Some(reason) = failure.reason {
                let _ = write!(html, "<div>{reason}</div>");
            }
            html.push_str("</div></details>");
        }
        html.push_str("</div></details>");
    }
}
