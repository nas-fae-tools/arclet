//! 分别保留包版本和服务 Build，同一采集根内的成功证据可结束对应的失败记录。
use crate::{
    analyzer,
    structured::{self, Logs},
};
use std::{collections::BTreeMap, path::PathBuf};

// 包标识、对应服务日志名和报告名称。
const APPLICATIONS: &[(&str, &str, &str)] = &[
    ("com.ugreen.aiconsole", "aiconsole_serv", "模型管理"),
    ("com.ugreen.antivirus", "antivirus_serv", "安全防护"),
    ("com.ugreen.cameramgr", "cameramgr_serv", "监控中心"),
    ("com.ugreen.comic", "comic_serv", "漫画"),
    ("com.ugreen.community", "", "社区"),
    ("com.ugreen.contact", "contact_serv", "联系人"),
    ("com.ugreen.dlna", "dlna_serv", "DLNA"),
    ("com.ugreen.docker", "docker_serv", "Docker"),
    ("com.ugreen.downloadmgr", "download_serv", "下载中心"),
    ("com.ugreen.ebookmgr", "", "电子书"),
    ("com.ugreen.editor", "editor_serv", "文本编辑器"),
    ("com.ugreen.iscsi", "iscsi_serv", "SAN 管理器"),
    ("com.ugreen.kvm", "kvm_serv", "虚拟机"),
    ("com.tencent.marvis", "", "Marvis"),
    ("com.ugreen.music", "music_serv", "音乐"),
    ("com.ugreen.netdisk", "cloud_serv", "网盘工具"),
    ("com.ugreen.note", "note_serv", "笔记"),
    ("com.ugreen.office", "office_serv", "在线文档"),
    ("com.ugreen.photo", "photo_serv", "相册"),
    ("com.ugreen.snapshot", "snapshot_serv", "快照"),
    ("com.ugreen.syncbackup", "syncbackup_serv", "同步与备份"),
    ("com.ugreen.vault", "vault_serv", "保险箱"),
    ("com.ugreen.versionmgr", "", "文件版本浏览器"),
    ("com.ugreen.videomgr", "video_serv", "影视中心"),
    ("com.ugreen.xunlei", "xunlei_serv", "迅雷"),
];

pub fn display_name(package: &str) -> &str {
    APPLICATIONS
        .iter()
        .find_map(|(id, _, name)| (*id == package).then_some(*name))
        .unwrap_or(match package {
            "com.ugreen.docker.firefox" => "Firefox",
            "com.ugreen.docker.halo" => "Halo",
            "com.ugreen.docker.openclaw" => "OpenClaw",
            "com.ugreen.docker.openlist" => "OpenList",
            "com.ugreen.docker.qbittorrent" => "qBittorrent",
            "com.ugreen.docker.siyuan" => "思源",
            _ => package,
        })
}

#[derive(Clone, Debug)]
pub struct Source {
    pub file: String,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct Version {
    pub value: String,
    pub time: String,
    pub source: Source,
}

#[derive(Debug)]
pub struct App {
    pub service: String,
    pub name: &'static str,
    pub package: &'static str,
    pub category: String,
    pub build: Option<Version>,
    pub package_version: Option<Version>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Action {
    Install,
    Update,
    Enable,
    Disable,
    Uninstall,
}

impl Action {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "install" => Self::Install,
            "update" => Self::Update,
            "enable" => Self::Enable,
            "disable" => Self::Disable,
            "uninstall" => Self::Uninstall,
            _ => return None,
        })
    }

    fn failure(self) -> &'static str {
        match self {
            Self::Install => "安装失败",
            Self::Update => "更新失败",
            Self::Enable => "启动失败",
            Self::Disable => "停止失败",
            Self::Uninstall => "卸载失败",
        }
    }
}

#[derive(Debug)]
pub struct Failure {
    pub package: String,
    pub label: &'static str,
    pub time: String,
    pub source: Source,
    pub reason: Option<&'static str>,
}

#[derive(Default)]
pub struct Applications {
    pub apps: Vec<App>,
    pub failures: Vec<Failure>,
}

impl Applications {
    pub fn is_empty(&self) -> bool {
        self.apps.is_empty() && self.failures.is_empty()
    }
}

fn source(file: &str, line: usize) -> Source {
    Source {
        file: file.into(),
        line,
    }
}

fn field<'a>(fields: &'a str, key: &str, separator: char) -> Option<&'a str> {
    fields.split_ascii_whitespace().find_map(|word| {
        let (name, value) = word.split_once(separator)?;
        (name == key).then_some(value)
    })
}

fn package_id(value: &str) -> bool {
    value.starts_with("com.")
        && (5..=128).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

struct Event {
    at: i128,
    time: String,
    source: Source,
    version: Option<String>,
    reason: Option<&'static str>,
}

impl Event {
    fn new(file: &str, line_no: usize, line: &str) -> Option<Self> {
        let time = structured::timestamp(line);
        let at = structured::time_key(&time);
        (at != 0).then(|| Self {
            at,
            time,
            source: source(file, line_no),
            version: None,
            reason: None,
        })
    }

    fn version(&self) -> Option<Version> {
        Some(Version {
            value: self.version.clone()?,
            time: self.time.clone(),
            source: self.source.clone(),
        })
    }
}

#[derive(Default)]
struct PackageEvents {
    successes: BTreeMap<Action, Event>,
    failures: BTreeMap<Action, Event>,
    latest_version: Option<(i128, Version)>,
}

impl PackageEvents {
    fn success(&mut self, action: Action, event: Event) {
        if action != Action::Uninstall
            && self
                .latest_version
                .as_ref()
                .is_none_or(|(at, _)| event.at > *at)
            && let Some(version) = event.version()
        {
            self.latest_version = Some((event.at, version));
        }
        keep_latest(&mut self.successes, action, event);
    }

    fn package_version(&self) -> Option<Version> {
        let (at, version) = self.latest_version.as_ref()?;
        self.successes
            .get(&Action::Uninstall)
            .is_none_or(|removed| removed.at < *at)
            .then(|| version.clone())
    }
}

fn keep_latest(events: &mut BTreeMap<Action, Event>, action: Action, event: Event) {
    if events.get(&action).is_none_or(|current| {
        event.at > current.at
            || event.at == current.at && current.version.is_none() && event.version.is_some()
    }) {
        events.insert(action, event);
    }
}

#[derive(Default)]
struct BootBatch {
    id: String,
    failures: BTreeMap<String, Event>,
}

#[derive(Default)]
struct Events {
    packages: BTreeMap<String, PackageEvents>,
    active_boot: Option<BootBatch>,
    latest_boot: Option<(i128, BootBatch)>,
}

impl Events {
    fn observe(&mut self, file: &str, line_no: usize, line: &str) {
        if line.contains("app_name:") {
            let pattern = crate::parser_regex!(
                r"(?i)\bSystem_appcenter_(install|update|enable|disable|uninstall)_(success|fail)\b[^\[]*map\[([^\]]*)\]"
            );
            let Some(hit) = pattern.captures(line) else {
                return;
            };
            let Some(action) = Action::parse(&hit[1].to_ascii_lowercase()) else {
                return;
            };
            let Some(package) = field(&hit[3], "app_name", ':').filter(|value| package_id(value))
            else {
                return;
            };
            let Some(mut event) = Event::new(file, line_no, line) else {
                return;
            };
            event.version = field(&hit[3], "app_version", ':')
                .filter(|value| {
                    crate::parser_regex!(r"^[0-9][A-Za-z0-9._-]{0,63}$").is_match(value)
                })
                .map(str::to_owned);
            let package_events = self.packages.entry(package.into()).or_default();
            if hit[2].eq_ignore_ascii_case("success") {
                package_events.success(action, event);
            } else {
                keep_latest(&mut package_events.failures, action, event);
            }
        } else if let Some((_, fields)) = line.split_once("external_app_start ")
            && field(fields, "phase", '=') == Some("end")
            && field(fields, "result", '=') == Some("success")
            && let Some(package) = field(fields, "app_id", '=').filter(|value| package_id(value))
            && let Some(event) = Event::new(file, line_no, line)
        {
            self.packages
                .entry(package.into())
                .or_default()
                .success(Action::Enable, event);
        } else if line.contains("boot_startup_") {
            self.boot(file, line_no, line);
        }
    }

    fn boot(&mut self, file: &str, line_no: usize, line: &str) {
        if let Some((_, fields)) = line.split_once("boot_startup_begin ") {
            self.active_boot = field(fields, "boot_id", '=').map(|id| BootBatch {
                id: id.into(),
                ..BootBatch::default()
            });
        } else if let Some((_, fields)) = line.split_once("boot_startup_item ")
            && let Some(batch) = &mut self.active_boot
            && field(fields, "state", '=') == Some("failed")
            && let Some(package) = field(fields, "app_id", '=').filter(|value| package_id(value))
            && let Some(mut event) = Event::new(file, line_no, line)
        {
            if fields.contains("wait docker app manager")
                && fields.contains("context deadline exceeded")
            {
                event.reason = Some("等待 Docker 应用管理器超时");
            }
            if batch
                .failures
                .get(package)
                .is_none_or(|old| event.at > old.at)
            {
                batch.failures.insert(package.into(), event);
            }
        } else if let Some((_, fields)) = line.split_once("boot_startup_ready ")
            && let Some(batch) = self.active_boot.take()
            && field(fields, "boot_id", '=') == Some(batch.id.as_str())
            && let Some(event) = Event::new(file, line_no, line)
            && self
                .latest_boot
                .as_ref()
                .is_none_or(|(at, _)| event.at > *at)
        {
            // 较早批次仍留在原始日志，仅提取最近完成批次的明确失败项。
            self.latest_boot = Some((event.at, batch));
        }
    }

    fn collect_failures(mut self) -> Vec<Failure> {
        if let Some((_, batch)) = self.latest_boot {
            for (package, event) in batch.failures {
                let outcomes = self.packages.entry(package).or_default();
                keep_latest(&mut outcomes.failures, Action::Enable, event);
            }
        }
        let mut failures = Vec::new();
        for (package, outcomes) in self.packages {
            for (action, failure) in outcomes.failures {
                // 启动成功不能证明一次更新成功，恢复须匹配原动作，或已有卸载结果。
                if [action, Action::Uninstall].iter().any(|action| {
                    outcomes
                        .successes
                        .get(action)
                        .is_some_and(|success| success.at > failure.at)
                }) {
                    continue;
                }
                failures.push((
                    failure.at,
                    Failure {
                        package: package.clone(),
                        label: action.failure(),
                        time: failure.time,
                        source: failure.source,
                        reason: failure.reason,
                    },
                ));
            }
        }
        failures.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        failures.into_iter().map(|(_, failure)| failure).collect()
    }
}

fn collect_build(
    logs: &Logs<'_>,
    mut files: Vec<(usize, PathBuf)>,
    warnings: &mut Vec<String>,
) -> Option<Version> {
    let banners = [
        crate::parser_regex!(r"Build version\s*=\s*\[([^\]]+)\]"),
        crate::parser_regex!(r"(?i)\bstarting version\s*[:：]?\s*([0-9][A-Za-z0-9._\-]*)"),
        crate::parser_regex!(
            r"(?i)\bbuild time\s*[:：]?\s*\d+\s*,?\s*version\s*[:：]\s*([0-9][A-Za-z0-9._\-]*)"
        ),
    ];
    let version_time = crate::parser_regex!(
        r"\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}|[A-Z][a-z]{2}\s+\d+\s+\d{2}:\d{2}:\d{2}"
    );
    files.sort();
    for (_, path) in files {
        let file = logs.evidence_path(&path);
        let mut best: Option<Version> = None;
        if let Err(err) = logs.lines(&path, |line_no, line| {
            if (!line.contains("ersion") && !line.contains("uild"))
                || line.contains("reqParam") && !line.contains("starting version")
            {
                return;
            }
            let Some(hit) = banners.iter().find_map(|pattern| pattern.captures(line)) else {
                return;
            };
            let time = version_time.find(line).map_or("", |m| m.as_str());
            if best.as_ref().is_none_or(|old| time > old.time.as_str()) {
                best = Some(Version {
                    value: hit[1].into(),
                    time: time.into(),
                    source: source(&file, line_no),
                });
            }
        }) {
            warnings.push(err);
            continue;
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

pub fn collect(
    logs: &Logs<'_>,
    rules: &super::BuiltinRules,
    warnings: &mut Vec<String>,
) -> Result<Applications, String> {
    let Some(dir) = logs.primary_paths().filter_map(|p| p.parent()).find(|p| {
        p.file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("appLog"))
    }) else {
        return Ok(Applications::default());
    };
    let log_name = crate::parser_regex!(r"^(.+?)\.(?:slog|log)(?:\.(\d+))?$");
    let instance = crate::parser_regex!(r"_\d+$");
    let dated = crate::parser_regex!(r"-\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}(?:\.\d+)?$");
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    let mut events = Events::default();
    // 从旧到新读取应用中心，以便启动批次可以跨轮转闭合。
    let mut center = Vec::new();
    for path in logs.primary_paths().filter(|p| p.parent() == Some(dir)) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let Some(hit) = log_name.captures(name.strip_suffix(".gz").unwrap_or(&name)) else {
            continue;
        };
        let rank = hit
            .get(2)
            .and_then(|m| m.as_str().parse::<usize>().ok())
            .unwrap_or(0);
        if &hit[1] == "app_serv" {
            center.push((rank, path));
            continue;
        }
        let base = instance.replace_all(&hit[1], "");
        let service = dated.replace_all(&base, "");
        let canonical = service.trim_end_matches(|c: char| c.is_ascii_digit());
        if APPLICATIONS
            .iter()
            .any(|(_, service, _)| !service.is_empty() && *service == canonical)
        {
            groups
                .entry((canonical.to_owned(), service.into_owned()))
                .or_default()
                .push((rank, path.clone()));
        }
    }
    center.sort_by_key(|&(rank, path)| (std::cmp::Reverse(rank), path));
    for (_, path) in center {
        let file = logs.evidence_path(path);
        if let Err(error) = logs.lines(path, |line_no, line| events.observe(&file, line_no, line)) {
            warnings.push(error);
            events.active_boot = None;
        }
    }
    let mut apps = Vec::new();
    for &(package, service, name) in APPLICATIONS {
        analyzer::check_cancel(logs.cancel)?;
        let package_version = events
            .packages
            .get(package)
            .and_then(PackageEvents::package_version);
        let mut found_service = false;
        for ((_, instance), files) in groups
            .iter_mut()
            .filter(|((canonical, _), _)| canonical == service)
        {
            found_service = true;
            apps.push(App {
                name,
                package,
                service: instance.clone(),
                category: rules.app_category(service).into(),
                build: collect_build(logs, std::mem::take(files), warnings),
                package_version: package_version.clone(),
            });
        }
        if !found_service && package_version.is_some() {
            apps.push(App {
                name,
                package,
                service: service.into(),
                category: rules.app_category(service).into(),
                build: None,
                package_version,
            });
        }
    }
    analyzer::check_cancel(logs.cancel)?;
    Ok(Applications {
        apps,
        failures: events.collect_failures(),
    })
}
