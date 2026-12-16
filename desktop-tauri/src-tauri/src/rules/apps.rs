//! 应用版本规则：保留现版的时间精度和来源竞争顺序，排除陈旧版本副本。
use crate::{analyzer, structured::Logs};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Default, Debug, Serialize)]
pub struct App {
    pub service: String,
    pub name: String,
    pub category: String,
    pub version: String,
    pub time: String,
    pub source: String,
}
const SERVICES: &[(&str, &str)] = &[
    ("video_serv", "影视中心"),
    ("photo_serv", "相册"),
    ("office_serv", "在线文档"),
    ("download_serv", "下载中心"),
    ("syncbackup_serv", "同步与备份"),
    ("cloud_serv", "网盘工具"),
    ("aiconsole_serv", "模型管理"),
    ("docker_serv", "Docker"),
    ("xunlei_serv", "迅雷"),
    ("music_serv", "音乐"),
    ("cameramgr_serv", "监控中心"),
];
fn version_timestamp(line: &str) -> String {
    // 现版 diagFindTS 只取到秒，并保留 T/空格后按字符串比较。同秒来源竞争是
    // 已有报告行为；不能套用历史磁盘的高精度时钟，擅自改选应用中心版本。
    crate::parser_regex!(
        r"\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}|[A-Z][a-z]{2}\s+\d+\s+\d{2}:\d{2}:\d{2}"
    )
    .find(line)
    .map_or(String::new(), |m| m.as_str().to_owned())
}
pub fn collect(
    logs: &Logs<'_>,
    categories: &[(String, String)],
    warnings: &mut Vec<String>,
) -> Result<Vec<App>, String> {
    // 版本表只接受首个 appLog 采集目录，不混入其他设备或 *_version 历史记录。
    let Some(dir) = logs.paths.iter().filter_map(|p| p.parent()).find(|p| {
        p.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("appLog"))
    }) else {
        return Ok(Vec::new());
    };
    let name_re = crate::parser_regex!(r"^(.+?)\.(slog|log)(?:\.(\d+))?$");
    let norm_re = crate::parser_regex!(r"_\d+$");
    let ts_re = crate::parser_regex!(r"-\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}(?:\.\d+)?$");
    let banners = [
        crate::parser_regex!(r"Build version\s*=\s*\[([^\]]+)\]"),
        crate::parser_regex!(r"(?i)\bstarting version\s*[:：]?\s*([0-9][A-Za-z0-9._\-]*)"),
        crate::parser_regex!(
            r"(?i)\bbuild time\s*[:：]?\s*\d+\s*,?\s*version\s*[:：]\s*([0-9][A-Za-z0-9._\-]*)"
        ),
    ];
    let event_re = crate::parser_regex!(
        r"app_name:(com\.ugreen\.[\w.\-]+)[^\]]*?app_version:([0-9][A-Za-z0-9._\-]*)"
    );
    let mut groups = BTreeMap::<String, Vec<(usize, std::path::PathBuf)>>::new();
    let mut events = BTreeMap::<String, App>::new();
    for path in logs.primary_paths() {
        if path.parent() != Some(dir) {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy();
        // 现版先解出轮转日志的明文副本；Rust 直接读 gzip，规则与轮转排序使用原文件名。
        let logical_name = name.strip_suffix(".gz").unwrap_or(&name);
        if name.starts_with("app_serv.")
            && !name.contains("_panic")
            && (name.contains(".slog") || name.contains(".log"))
            && logs.may_contain(path, "app_name:com.ugreen.")
            && let Err(e) = logs.lines(path, |_, line| {
                if !line.contains("app_name:com.ugreen.") {
                    return;
                }
                let lower = line.to_lowercase();
                if !lower.contains("appcenter") && !lower.contains("system_cloud_installation") {
                    return;
                }
                if let Some(m) = event_re.captures(line) {
                    let hit = App {
                        version: m[2].into(),
                        time: version_timestamp(line),
                        source: format!("{name}（应用中心事件）"),
                        ..App::default()
                    };
                    if events.get(&m[1]).is_none_or(|old| hit.time > old.time) {
                        events.insert(m[1].into(), hit);
                    }
                }
            })
        {
            warnings.push(e);
        }
        if let Some(m) = name_re.captures(logical_name) {
            let base = norm_re.replace_all(&m[1], "");
            let base = ts_re.replace_all(&base, "").into_owned();
            if SERVICES.iter().any(|(s, _)| {
                base == *s
                    || base.strip_prefix(s).is_some_and(|suffix| {
                        !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
                    })
            }) {
                groups.entry(base).or_default().push((
                    m.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(0),
                    path.clone(),
                ));
            }
        }
    }
    let mut apps = Vec::new();
    for (service, mut files) in groups {
        analyzer::check_cancel(logs.cancel)?;
        files.sort();
        let mut hits = Vec::new();
        for (_, path) in files {
            let source = path.file_name().unwrap().to_string_lossy().into_owned();
            if let Err(e) = logs.lines(&path, |_, line| {
                if !line.contains("ersion") && !line.contains("uild") {
                    return;
                }
                if line.contains("reqParam") && !line.contains("starting version") {
                    return;
                }
                for r in &banners {
                    if let Some(m) = r.captures(line) {
                        hits.push(App {
                            version: m[1].into(),
                            time: version_timestamp(line),
                            source: source.clone(),
                            ..App::default()
                        });
                        break;
                    }
                }
            }) {
                warnings.push(e);
            }
            if !hits.is_empty() {
                break;
            }
        }
        let base = service.trim_end_matches(|c: char| c.is_ascii_digit());
        let package = if base == "cloud_serv" {
            "com.ugreen.netdisk".into()
        } else {
            format!("com.ugreen.{}", base.trim_end_matches("_serv"))
        };
        if let Some(event) = events.get(&package) {
            hits.push(event.clone());
        }
        hits.sort_by(|a, b| b.time.cmp(&a.time));
        let mut app = hits.first().cloned().unwrap_or_default();
        app.name = SERVICES
            .iter()
            .find(|(s, _)| *s == base)
            .map_or("-", |(_, n)| *n)
            .into();
        app.service = service;
        app.category = categories
            .iter()
            .find(|(name, _)| {
                !name.contains('/')
                    && (*name == app.service
                        || name.ends_with('.')
                            && app.service.starts_with(name.trim_end_matches('.')))
            })
            .map_or("-", |(_, category)| category.as_str())
            .into();
        apps.push(app);
    }
    Ok(apps)
}
