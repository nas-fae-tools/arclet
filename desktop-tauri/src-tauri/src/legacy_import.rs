use super::{Config, State, Task, analyzer, paths, watch};
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Default, Deserialize)]
#[serde(default)]
struct LegacyConfig {
    open_mode: Option<String>,
    recent_sort: String,
    monitor_enabled: Option<bool>,
    watch_dirs: Option<Vec<String>>,
    archive_dir: Option<String>,
    clean_enabled: Option<bool>,
    clean_days: Option<u32>,
    floating_ball_enabled: Option<bool>,
    close_to_tray: Option<bool>,
    update_check: Option<bool>,
    tool_store_url: Option<String>,
    hotkey_enabled: bool,
    hotkey_ctrl: bool,
    hotkey_alt: bool,
    hotkey_shift: bool,
    hotkey_win: bool,
    hotkey_key: String,
    hotkey_action: Option<String>,
    cloud_download_dir: Option<String>,
    cloud_query_days: Option<u32>,
    cloud_list_type: Option<String>,
    cloud_serial_history_limit: Option<u32>,
    ticket_reminder_gap: Option<u32>,
    ticket_comparison_mode: Option<String>,
    ticket_resume_reminder_enabled: Option<bool>,
    ticket_excluded_shifts: Option<Vec<String>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Record {
    output_dir: String,
    status: String,
    device_serial: String,
    size: u64,
    mtime_ns: i64,
    time: f64,
    extracted_at: f64,
    hidden: bool,
    report_info: Option<paths::ReportInfo>,
    client: Option<ClientRecord>,
    archive: Option<LegacyArchive>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ClientRecord {
    platform: String,
    output_identity: String,
    result_archive: String,
    result_info: Option<paths::ReportInfo>,
    pending: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LegacyArchive {
    original: String,
    path: String,
    completed: bool,
    original_info: Option<paths::ReportInfo>,
    copy_info: Option<paths::ReportInfo>,
}

impl LegacyArchive {
    fn restore(&self, source: &str) -> Option<(String, super::file_operations::ArchiveRecord)> {
        let original = local_drive(&self.original)?;
        let copy = local_drive(&self.path)?;
        let original = Path::new(&original);
        let copy = Path::new(&copy);
        if !analyzer::is_archive(original)
            || !analyzer::is_archive(copy)
            || watch::key(original) == watch::key(copy)
            || ![watch::key(original), watch::key(copy)].contains(&watch::key(Path::new(source)))
        {
            return None;
        }
        super::file_operations::ArchiveRecord::from_legacy(
            original,
            copy,
            self.original_info.as_ref()?,
            self.copy_info.as_ref()?,
            self.completed,
        )
        .ok()
        .map(|record| (watch::key(original), record))
    }
}

pub(super) fn archives(
    dir: &Path,
) -> Result<BTreeMap<String, super::file_operations::ArchiveRecord>, String> {
    let records: BTreeMap<String, Record> = read_file(&dir.join("processed.json"))?;
    Ok(records
        .into_iter()
        .filter_map(|(source, record)| record.archive?.restore(&local_drive(&source)?))
        .collect())
}

fn read_file<T: Default + DeserializeOwned>(path: &Path) -> Result<T, String> {
    if !path.exists() {
        return Ok(T::default());
    }
    paths::without_links(path)?;
    let data = fs::read(path).map_err(|e| format!("无法读取旧文件 {}：{e}", path.display()))?;
    serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))
        .map_err(|e| format!("旧文件 {} 格式无效，原文件已保留：{e}", path.display()))
}

fn choose(value: Option<String>, accepted: &[&str], fallback: String) -> String {
    value
        .filter(|v| accepted.contains(&v.as_str()))
        .unwrap_or(fallback)
}

fn local_drive(value: &str) -> Option<String> {
    let path = value.replace('/', "\\");
    let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
    let bytes = path.as_bytes();
    if !matches!(bytes, [letter, b':', b'\\', ..] if letter.is_ascii_alphabetic())
        || path.chars().any(char::is_control)
        || path[3..]
            .split('\\')
            .filter(|part| !part.is_empty())
            .any(|part| paths::archive_member(part).is_err())
    {
        return None;
    }
    Some(
        Path::new(path)
            .components()
            .collect::<PathBuf>()
            .to_string_lossy()
            .into_owned(),
    )
}

fn local(value: &str) -> bool {
    local_drive(value).is_some()
}

pub(super) fn overlap(a: &str, b: &str) -> bool {
    let a = watch::key(Path::new(a));
    let b = watch::key(Path::new(b));
    a == b
        || a.strip_prefix(&b)
            .is_some_and(|rest| rest.starts_with('\\'))
        || b.strip_prefix(&a)
            .is_some_and(|rest| rest.starts_with('\\'))
}

pub(super) fn read_config(dir: &Path) -> Result<Option<(Config, usize)>, String> {
    let path = dir.join("config.json");
    match fs::symlink_metadata(&path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("无法访问 WinUI 配置：{error}")),
    }
    let old: LegacyConfig = read_file(&path)?;
    let skipped = old
        .watch_dirs
        .iter()
        .flatten()
        .filter(|path| !local(path))
        .count();
    Ok(Some((config(old), skipped)))
}

fn config(old: LegacyConfig) -> Config {
    let defaults = Config::default();
    let watch_dirs: Vec<_> = old
        .watch_dirs
        .unwrap_or_default()
        .into_iter()
        .filter_map(|dir| local_drive(&dir))
        .collect();
    let archive_dir = old
        .archive_dir
        .and_then(|dir| local_drive(&dir))
        .filter(|dir| !watch_dirs.iter().any(|root| overlap(dir, root)))
        .unwrap_or_default();
    let mut modifiers = Vec::new();
    if old.hotkey_enabled && !old.hotkey_key.is_empty() && !old.hotkey_key.contains('+') {
        for (enabled, name) in [
            (old.hotkey_ctrl, "Ctrl"),
            (old.hotkey_alt, "Alt"),
            (old.hotkey_shift, "Shift"),
            (old.hotkey_win, "Super"),
        ] {
            if enabled {
                modifiers.push(name);
            }
        }
        if !modifiers.is_empty() {
            modifiers.push(&old.hotkey_key);
        }
    }
    Config {
        analysis_limit: defaults.analysis_limit,
        open_mode: choose(
            old.open_mode,
            &["none", "report", "folder", "both"],
            defaults.open_mode,
        ),
        task_order: if old.recent_sort == "old" {
            "oldest"
        } else {
            "newest"
        }
        .into(),
        monitor_enabled: old.monitor_enabled.unwrap_or(defaults.monitor_enabled),
        watch_dirs,
        archive_dir,
        cleanup_enabled: old.clean_enabled.unwrap_or(defaults.cleanup_enabled),
        cleanup_kinds: defaults.cleanup_kinds,
        retention_days: old
            .clean_days
            .map(|days| days.clamp(1, 90))
            .unwrap_or(defaults.retention_days),
        floating_ball: old.floating_ball_enabled.unwrap_or(defaults.floating_ball),
        close_mode: if old.close_to_tray.unwrap_or(true) {
            "tray"
        } else {
            "exit"
        }
        .into(),
        update_check: old.update_check.unwrap_or(defaults.update_check),
        tool_store_url: old.tool_store_url.unwrap_or(defaults.tool_store_url),
        tool_store_external_url: defaults.tool_store_external_url,
        receive_beta_updates: defaults.receive_beta_updates,
        hotkey: modifiers.join("+"),
        hotkey_action: choose(old.hotkey_action, &["open", "list"], defaults.hotkey_action),
        cloud_download_dir: old
            .cloud_download_dir
            .and_then(|dir| local_drive(&dir))
            .unwrap_or_default(),
        cloud_query_days: old
            .cloud_query_days
            .filter(|days| [1, 3, 7].contains(days))
            .unwrap_or(defaults.cloud_query_days),
        cloud_list_type: choose(
            old.cloud_list_type,
            &["", "firmware", "client", "player"],
            defaults.cloud_list_type,
        ),
        cloud_auto_clipboard: defaults.cloud_auto_clipboard,
        cloud_serial_history_limit: old
            .cloud_serial_history_limit
            .filter(|value| *value <= 10)
            .unwrap_or(defaults.cloud_serial_history_limit),
        ticket_gap: old
            .ticket_reminder_gap
            .filter(|value| *value <= 100)
            .unwrap_or(defaults.ticket_gap),
        ticket_mode: choose(
            old.ticket_comparison_mode,
            &["same_shift", "all_online", "exclude_shifts"],
            defaults.ticket_mode,
        ),
        ticket_resume: old
            .ticket_resume_reminder_enabled
            .unwrap_or(defaults.ticket_resume),
        ticket_excluded_shifts: old
            .ticket_excluded_shifts
            .unwrap_or_default()
            .into_iter()
            .filter(|name| name.len() <= 80 && !name.chars().any(char::is_control))
            .take(30)
            .collect(),
        ticket_smart_excluded_shifts: Vec::new(),
    }
}

fn output(source: &Path, record: &Record) -> Option<PathBuf> {
    if let Some(dir) = local_drive(&record.output_dir) {
        Some(PathBuf::from(dir))
    } else if record.output_dir.is_empty() && analyzer::is_archive(source) {
        Some(analyzer::archive_output(source))
    } else {
        None
    }
}

fn millis(seconds: f64) -> u64 {
    (seconds * 1000.0) as u64
}

pub(super) fn read_history(dir: &Path) -> Result<Option<State>, String> {
    read_history_matching(dir, |_| true)
}

pub(super) fn read_history_matching(
    dir: &Path,
    include: impl Fn(&Path) -> bool,
) -> Result<Option<State>, String> {
    let path = dir.join("processed.json");
    match fs::symlink_metadata(&path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("无法访问 WinUI 处理记录：{error}")),
    }
    let records: BTreeMap<String, Record> = read_file(&path)?;
    // 先比较同一输出的所有记录。隐藏、失败及筛选外的记录也可能更新过该目录。
    let mut latest = BTreeMap::new();
    for (source, record) in &records {
        let Some(dir) = local_drive(source).and_then(|source| output(Path::new(&source), record))
        else {
            continue;
        };
        if !record.time.is_finite() || record.time <= 0.0 {
            continue;
        }
        let entry = latest
            .entry(watch::key(&dir))
            .or_insert((record.time, Some(source.clone())));
        if record.time > entry.0 {
            *entry = (record.time, Some(source.clone()));
        } else if record.time == entry.0
            && entry.1.as_ref().is_some_and(|previous| previous != source)
        {
            entry.1 = None;
        }
    }
    let mut state = State::default();
    for (index, (source, record)) in records.into_iter().enumerate() {
        let record_key = source;
        let Some(source) = local_drive(&record_key) else {
            continue;
        };
        let source_path = Path::new(&source);
        if !record.time.is_finite() || record.time <= 0.0 || !include(source_path) {
            continue;
        }
        let directory = record.client.is_none() && !analyzer::is_archive(source_path);
        let succeeded = record.status == "ok" || record.status.is_empty();
        let signature = (!directory && record.mtime_ns > 0).then_some(watch::Signature {
            size: record.size,
            mtime_ns: record.mtime_ns,
        });
        if succeeded && let Some(signature) = signature {
            state.processed.insert(watch::key(source_path), signature);
        }
        if let Some((key, archive)) = record
            .archive
            .as_ref()
            .and_then(|archive| archive.restore(&source))
        {
            state.archives.insert(key, archive);
        }
        if record.hidden {
            continue;
        }
        let output = output(source_path, &record);
        let report = output
            .as_ref()
            .map(|dir| dir.join("report").join("report.html"));
        let mut report_info = None;
        let mut legacy_report_info = None;
        let mut report_unavailable = String::new();
        if succeeded {
            let checked = (|| {
                let report = report.as_ref().ok_or("旧记录未保存可核验的报告目录。")?;
                let actual = paths::report_info(report)?;
                if let Some(expected) = record.report_info {
                    if actual != expected {
                        return Err("报告文件已修改或被替换，请重新分析。".into());
                    }
                    report_info = Some(expected);
                } else {
                    // WinUI 旧记录没有报告身份时，只将最新成功输出用于打开报告。
                    let output = output.as_ref().unwrap();
                    if latest
                        .get(&watch::key(output))
                        .and_then(|entry| entry.1.as_ref())
                        != Some(&record_key)
                    {
                        return Err("同一目录有更新或冲突的处理记录，无法确认原报告。".into());
                    }
                    legacy_report_info = Some(actual);
                }
                Ok::<(), String>(())
            })();
            if let Err(reason) = checked {
                report_unavailable = reason;
            }
        }
        let client = record.client.filter(|_| record.status == "client");
        let client_output_id = client
            .as_ref()
            .filter(|client| !client.output_identity.is_empty())
            .map(|client| client.output_identity.clone());
        let client_archive = client
            .as_ref()
            .filter(|client| local(&client.result_archive))
            .and_then(|client| {
                client
                    .result_info
                    .clone()
                    .map(|identity| (PathBuf::from(&client.result_archive), identity))
            });
        let source_info = signature
            .filter(|expected| {
                paths::without_links(source_path).is_ok()
                    && watch::Signature::read(source_path).ok().as_ref() == Some(expected)
            })
            .and_then(|_| paths::report_info(source_path).ok());
        let log_type = client
            .as_ref()
            .map(|client| client.platform.clone())
            .unwrap_or_else(|| {
                if analyzer::is_archive(source_path) {
                    "固件".into()
                } else {
                    String::new()
                }
            });
        let time = millis(record.time);
        let state_name = match record.status.as_str() {
            "ok" | "" => "succeeded",
            "client" if client.as_ref().is_some_and(|client| client.pending) => "interrupted",
            "client" if client_output_id.is_some() || client_archive.is_some() => "succeeded",
            "running" | "client_download" => "interrupted",
            _ => "failed",
        };
        state.tasks.push(Task {
            save_pending: false,
            capture: None,
            smart: None,
            serial_conflict: false,
            customer: String::new(),
            id: format!("rust-{time}-{}", index + 1),
            source,
            serial: record.device_serial,
            log_type,
            output: output
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
            report: report
                .filter(|_| report_info.is_some() || legacy_report_info.is_some())
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
            state: state_name.into(),
            stage: String::new(),
            error: if state_name == "succeeded" {
                String::new()
            } else {
                "旧版任务未完成，请重新分析。".into()
            },
            summary: if !report_unavailable.is_empty() {
                "原报告不可用".into()
            } else {
                String::new()
            },
            time,
            extracted_at: (record.extracted_at > 0.0).then(|| millis(record.extracted_at)),
            elapsed_ms: 0,
            historical: true,
            report_info,
            legacy_report_info,
            report_unavailable,
            source_info,
            source_incomplete: false,
            source_directory_id: None,
            client_output_id,
            client_archive,
            suppress_auto_open: true,
            signature,
            directory,
            attempt: 0,
            runs: 0,
            waiting_retry: false,
            completion_feedback: false,
        });
    }
    Ok(Some(state))
}

pub(super) fn legacy_report(
    dir: &Path,
    requested: &Path,
    input: Option<&Path>,
) -> Result<PathBuf, String> {
    let records: BTreeMap<String, Record> = read_file(&dir.join("processed.json"))?;
    let requested = watch::key(requested);
    let (output, source, record) = records
        .into_iter()
        .filter_map(|(source, record)| {
            let source = local_drive(&source)?;
            if record.time <= 0.0 {
                return None;
            }
            let output = output(Path::new(&source), &record)?;
            (watch::key(&output) == requested).then_some((output, source, record))
        })
        .max_by(|a, b| a.2.time.total_cmp(&b.2.time))
        .ok_or("旧报告对应的分析记录已不存在。")?;
    let identity = paths::report_info(&output.join("report").join("report.html"))?;
    if record.status != "ok" || record.report_info.as_ref() != Some(&identity) {
        return Err("旧报告已更新或被替换，请重新分析。".into());
    }
    let Some(input) = input else {
        return Ok(output);
    };
    let source_path = Path::new(&source);
    if !analyzer::is_archive(input) || !analyzer::is_archive(source_path) {
        return Err("旧报告没有对应的原包。".into());
    }
    if let Some(archive) = &record.archive {
        if local_drive(&archive.original)
            .is_none_or(|original| watch::key(input) != watch::key(Path::new(&original)))
            && watch::key(input) != watch::key(source_path)
        {
            return Err("旧报告的原包记录不匹配。".into());
        }
        return archive
            .restore(&source)
            .ok_or("旧报告的归档身份无法核对。")?
            .1
            .checked_destination();
    }
    if watch::key(input) != watch::key(source_path) || record.mtime_ns <= 0 {
        return Err("旧报告的原包记录不匹配。".into());
    }
    let source_path = paths::local_path(&source)?;
    if watch::Signature::read(&source_path).ok()
        != Some(watch::Signature {
            size: record.size,
            mtime_ns: record.mtime_ns,
        })
    {
        return Err("旧报告的原包已变化。".into());
    }
    Ok(source_path)
}
