use crate::Desktop;
use nasdiag_tauri::paths;
use std::{
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;
use zip::{ZipWriter, write::SimpleFileOptions};

fn scrub(line: &str) -> String {
    static SECRET: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r#"(?ix) ["']? (?:pass(?:word|wd)?|token|secret|api[_-]?key|authorization|set-cookie|cookie|密码|令牌) ["']? \s* [:=] .* | https?://\S+"#
    ).unwrap()
    });
    SECRET.replace_all(line, "[已隐藏]").into_owned()
}

fn windows_events() -> Result<String, String> {
    // 只导出匹配程序名的事件元数据，避免携带其它程序内容和 WER 转储。
    let script = r#"$ErrorActionPreference='Stop'
$filter = @{LogName='Application'; Id=1000,1001,1002,1026; StartTime=(Get-Date).AddHours(-48)}
try {
  $events = Get-WinEvent -FilterHashtable $filter -MaxEvents 500 -ErrorAction Stop
  $events | Where-Object { $_.Message -match '(?i)(?<![a-z0-9-])nasdiag-tauri\.exe(?![a-z0-9-])' } | ForEach-Object {
    '{0:o}  {1}  {2}  RecordId={3}' -f $_.TimeCreated,$_.Id,$_.ProviderName,$_.RecordId
  }
} catch {
  if ($_.FullyQualifiedErrorId -notlike 'NoMatchingEventsFound*') { exit 1 }
}"#;
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(0x08000000)
        .output()
        .map_err(|err| err.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "无法读取 Windows 应用程序事件（{}）",
            output.status
        ));
    }
    let events = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Ok(if events.is_empty() {
        "最近 48 小时内未发现本应用的错误事件。".into()
    } else {
        events
    })
}

fn export(path: &Path, logs: &[String], settings: &str) -> Result<(), String> {
    let location = path.parent().ok_or("请选择本地保存目录。")?;
    paths::local_path(&location.to_string_lossy())?;
    if path.symlink_metadata().is_ok() {
        paths::without_links(path)?;
    }
    let mut pending = tempfile::NamedTempFile::new_in(location).map_err(|err| err.to_string())?;
    let clock =
        time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    let system = format!(
        "NAS诊断助手 Tauri {}\n打包提交 {}\nWindows {}\n架构 {}\n导出时间 {clock}\n",
        env!("CARGO_PKG_VERSION"),
        option_env!("NASDIAG_BUILD_REVISION").unwrap_or("未记录"),
        webview_windows_version(),
        std::env::consts::ARCH
    );
    let (events, note) = match windows_events() {
        Ok(events) => (events, String::new()),
        Err(error) => (String::new(), format!("\n缺少 Windows 错误事件。{error}\n")),
    };
    let lines = logs
        .iter()
        .map(|line| scrub(line))
        .collect::<Vec<_>>()
        .join("\n");
    let feedback = format!(
        "请补充问题时间、操作步骤、程序版本和是否可以重复出现。\n运行日志可能包含本机路径，请在分享前检查。{note}"
    );
    let mut zip = ZipWriter::new(pending.as_file_mut());
    for (name, content) in [
        ("system.txt", system.as_str()),
        ("logs/settings.json", settings),
        ("logs/runtime.log", lines.as_str()),
        ("windows-errors.txt", events.as_str()),
        ("反馈说明.txt", feedback.as_str()),
    ] {
        zip.start_file(name, SimpleFileOptions::default())
            .map_err(|err| err.to_string())?;
        zip.write_all(content.as_bytes())
            .map_err(|err| err.to_string())?;
    }
    zip.finish().map_err(|err| err.to_string())?;
    pending
        .as_file()
        .sync_all()
        .map_err(|err| err.to_string())?;
    pending.persist(path).map_err(|err| err.to_string())?;
    Ok(())
}

fn webview_windows_version() -> String {
    let key = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
        .open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    key.ok()
        .and_then(|key| key.get_value::<String, _>("CurrentBuild").ok())
        .map_or_else(|| "版本未知".into(), |build| format!("内部版本 {build}"))
}

#[tauri::command]
pub async fn export_diagnostics(
    app: AppHandle,
    window: tauri::WebviewWindow,
) -> Result<Option<PathBuf>, String> {
    let chosen = app
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("导出诊断日志")
        .set_file_name("NASDiag-Tauri-诊断日志.zip")
        .add_filter("ZIP 压缩包", &["zip"]);
    tauri::async_runtime::spawn_blocking(move || {
        let Some(file) = chosen.blocking_save_file() else { return Ok(None); };
        let path = file.into_path().map_err(|err| err.to_string())?;
        let state = app.state::<Desktop>();
        let config = state.engine.configuration();
        let settings = serde_json::to_string_pretty(&serde_json::json!({
            "monitor_enabled": config.monitor_enabled, "watch_folder_count": config.watch_dirs.len(),
            "archive_configured": !config.archive_dir.is_empty(), "cleanup_enabled": config.cleanup_enabled,
            "retention_days": config.retention_days, "floating_ball": config.floating_ball,
            "close_mode": config.close_mode, "open_mode": config.open_mode, "update_check": config.update_check,
        })).map_err(|err| err.to_string())?;
        let logs = state.logs.lock().unwrap().iter().cloned().collect::<Vec<_>>();
        export(&path, &logs, &settings).map_err(|err| format!("无法保存诊断日志：{err}"))?;
        Ok(Some(path))
    }).await.map_err(|err| format!("导出任务失败：{err}"))?
}

#[cfg(test)]
mod tests {
    #[test]
    fn removes_credentials_and_urls_without_losing_the_event_prefix() {
        assert_eq!(
            super::scrub("请求失败 token: sample secret with spaces"),
            "请求失败 [已隐藏]"
        );
        assert_eq!(
            super::scrub("读取 https://example.org/?auth=a 失败"),
            "读取 [已隐藏] 失败"
        );
    }
}
