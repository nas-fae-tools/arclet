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
        let original = Path::new(&self.original);
        let copy = Path::new(&self.path);
        if !local(&self.original)
            || !local(&self.path)
            || !analyzer::is_archive(original)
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
        .filter_map(|(source, record)| record.archive?.restore(&source))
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

fn local(value: &str) -> bool {
    let path = Path::new(value);
    path.is_absolute()
        && !value.starts_with(r"\\")
        && !value.contains('\0')
        && !path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
}

fn config(old: LegacyConfig) -> Config {
    let defaults = Config::default();
    let watch_dirs: Vec<_> = old
        .watch_dirs
        .unwrap_or_default()
        .into_iter()
        .filter(|dir| local(dir))
        .collect();
    let archive_dir = old
        .archive_dir
        .filter(|dir| {
            local(dir)
                && !watch_dirs.iter().any(|root| {
                    let dir = watch::key(Path::new(dir));
                    let root = watch::key(Path::new(root));
                    dir == root
                        || dir.starts_with(&format!("{root}\\"))
                        || root.starts_with(&format!("{dir}\\"))
                })
        })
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
        hotkey: modifiers.join("+"),
        hotkey_action: choose(old.hotkey_action, &["open", "list"], defaults.hotkey_action),
        cloud_download_dir: old
            .cloud_download_dir
            .filter(|dir| local(dir))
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
    }
}

fn output(source: &Path, record: &Record) -> Option<PathBuf> {
    if local(&record.output_dir) {
        Some(PathBuf::from(&record.output_dir))
    } else if record.output_dir.is_empty() && analyzer::is_archive(source) {
        Some(analyzer::archive_output(source))
    } else {
        None
    }
}

fn millis(seconds: f64) -> u64 {
    (seconds * 1000.0) as u64
}

pub(super) fn read(dir: &Path) -> Result<State, String> {
    paths::without_links(dir)?;
    let mut state = State {
        config: config(read_file(&dir.join("config.json"))?),
        ..State::default()
    };
    let records: BTreeMap<String, Record> = read_file(&dir.join("processed.json"))?;
    for (index, (source, record)) in records.into_iter().enumerate() {
        if !local(&source) || record.time <= 0.0 {
            continue;
        }
        let source_path = Path::new(&source);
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
        // 仅复用旧记录已经保存、且仍能通过 Rust 复核的报告身份。
        // 原包签名与结果身份分别核对，避免把替换文件纳入操作范围。
        let report_info = record.report_info.filter(|identity| {
            succeeded
                && report
                    .as_ref()
                    .is_some_and(|path| paths::report_info(path).ok().as_ref() == Some(identity))
        });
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
        let log_type = client
            .as_ref()
            .map(|client| client.platform.clone())
            .unwrap_or_default();
        let time = millis(record.time);
        let state_name = match record.status.as_str() {
            "ok" | "" => "succeeded",
            "client" if client.as_ref().is_some_and(|client| client.pending) => "interrupted",
            "client" if client_output_id.is_some() || client_archive.is_some() => "succeeded",
            "running" | "client_download" => "interrupted",
            _ => "failed",
        };
        state.tasks.push(Task {
            customer: String::new(),
            id: format!("rust-{time}-{}", index + 1),
            source,
            serial: record.device_serial,
            log_type,
            output: output
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
            report: report
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
            state: state_name.into(),
            stage: String::new(),
            error: if state_name == "succeeded" {
                String::new()
            } else {
                "旧版任务未完成，请重新分析。".into()
            },
            summary: String::new(),
            time,
            extracted_at: (record.extracted_at > 0.0).then(|| millis(record.extracted_at)),
            elapsed_ms: 0,
            historical: true,
            report_info,
            source_info: None,
            source_directory_id: None,
            client_output_id,
            client_archive,
            suppress_auto_open: true,
            signature,
            directory,
            attempt: 0,
            runs: 0,
            waiting_retry: false,
        });
    }
    Ok(state)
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
            if !local(&source) || record.time <= 0.0 {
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
        if watch::key(input) != watch::key(Path::new(&archive.original))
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
