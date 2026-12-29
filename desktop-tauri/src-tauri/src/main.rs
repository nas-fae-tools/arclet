#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analysis_picker;
mod appearance;
mod ball;
mod ball_drop_target;
mod cloud;
mod cloud_clipboard;
mod desktop;
mod diagnostics;
mod file_drag;
mod installer;
mod mobile;
mod notifications;
mod report_open;
mod session_store;
mod task_menu;
mod tickets;
mod update;
mod update_apply;
mod window_appearance;

use nasdiag_tauri::engine::{ConfigPatch, Engine, HistoryPages};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

struct Desktop {
    engine: Arc<Engine>,
    history: Mutex<HistoryPages>,
    logs: Arc<Mutex<VecDeque<String>>>,
    log_sequence: Arc<std::sync::atomic::AtomicU64>,
    exiting: AtomicBool,
    close_to_tray: AtomicBool,
    ball_enabled: AtomicBool,
    ball_menu: AtomicBool,
    ball_origin: Mutex<Option<ball::Drag>>,
    mock_startup: AtomicBool,
    shortcut_lock: Mutex<()>,
    shell: Mutex<VecDeque<desktop::ShellRequest>>,
    shell_sources: Mutex<std::collections::HashSet<String>>,
    isolated: bool,
    test_root: Option<PathBuf>,
    legacy: Option<PathBuf>,
    dialog_count: std::sync::atomic::AtomicUsize,
    data: PathBuf,
}

async fn restore_winui_accounts(app: &tauri::AppHandle, legacy: &Path) -> Vec<String> {
    let (cloud, tickets) = tokio::join!(
        cloud::restore_legacy_account(app, legacy),
        tickets::restore_legacy_account(app, legacy)
    );
    [("日志平台", cloud), ("工单系统", tickets)]
        .into_iter()
        .filter_map(|(name, result)| result.err().map(|error| format!("{name}：{error}")))
        .collect()
}

#[tauri::command]
async fn winui_recovery(
    app: tauri::AppHandle,
    caller: tauri::WebviewWindow,
    confirm: bool,
) -> Result<Value, String> {
    if caller.label() != "settings" {
        return Err("请从设置页恢复 WinUI 数据。".into());
    }
    let desktop = app.state::<Desktop>();
    let Some(legacy) = desktop.legacy.as_ref().filter(|dir| dir.is_dir()).cloned() else {
        return Ok(json!({"available": false, "accounts": [], "errors": []}));
    };
    let engine = desktop.engine.clone();
    let old = legacy.clone();
    let handle = app.clone();
    let ((serials, downloads, cloud_errors), mut result) =
        tauri::async_runtime::spawn_blocking(move || {
            (
                cloud::recover_history(&handle, &old, confirm),
                engine.legacy_recovery(&old, confirm),
            )
        })
        .await
        .map_err(|_| "无法检查 WinUI 数据。")?;
    let accounts: Vec<_> = [
        (
            "日志平台",
            cloud::legacy_account_available(&desktop.data, &legacy),
        ),
        (
            "工单系统",
            tickets::legacy_account_available(&desktop.data, &legacy),
        ),
    ]
    .into_iter()
    .filter_map(|(label, available)| (!desktop.isolated && available).then_some(label))
    .collect();
    result["available"] =
        json!(result["available"] == true || !accounts.is_empty() || serials > 0 || downloads > 0);
    result["cloud_serials"] = json!(serials);
    result["cloud_downloads"] = json!(downloads);
    if let Some(messages) = result["errors"].as_array_mut() {
        messages.extend(cloud_errors.into_iter().map(Value::String));
    }
    result["accounts"] = json!(accounts);
    if confirm {
        let errors = restore_winui_accounts(&app, &legacy).await;
        if let Some(messages) = result["errors"].as_array_mut() {
            messages.extend(errors.into_iter().map(Value::String));
        }
        cloud::publish_state(&app);
    }
    Ok(result)
}

#[tauri::command]
async fn core_request(
    app: tauri::AppHandle,
    caller: tauri::WebviewWindow,
    method: String,
    args: Value,
) -> Result<Value, String> {
    if method.starts_with("document_") && caller.label() != "main" {
        return Err("请从主窗口管理刷机包链接文档。".into());
    }
    let engine = app.state::<Desktop>().engine.clone();
    if method.starts_with("photos_") {
        if caller.label() != "main" {
            return Err("请从主窗口核对相册备份。".into());
        }
        // 文件路径只取自当前主窗口的原生选择器，任务输入由核心按 ID 解析。
        return tauri::async_runtime::spawn_blocking(move || {
            if method == "photos_cancel" {
                engine.cancel_photo_job(args["job"].as_u64());
                return Ok(Value::Null);
            }
            let key = args["case"].as_str().ok_or("请先核对相册备份。")?;
            if method == "photos_open_phone" {
                let path = engine.photo_phone_directory(key)?;
                app.opener()
                    .open_path(path.to_string_lossy(), None::<&str>)
                    .map_err(|e| format!("无法打开手机日志目录，请检查目录是否存在：{e}"))?;
                return Ok(Value::Null);
            }
            let picked = if method == "photos_export"
                || method == "photos_load" && args["pick"].is_string()
            {
                let state = app.state::<Desktop>();
                let _dialog = update::native_dialog(&state);
                let picker = app.dialog().file().set_parent(&caller);
                let chosen = if method == "photos_export" {
                    picker
                        .set_title("导出相册备份核对")
                        .set_file_name(engine.photo_export_name(key)?)
                        .add_filter("Excel 工作簿", &["xlsx"])
                        .blocking_save_file()
                } else if args["pick"] == "dir" {
                    picker
                        .set_title("选择已解压的日志目录")
                        .blocking_pick_folder()
                } else {
                    picker
                        .set_title("选择相册日志或日志包")
                        .add_filter(
                            "相册日志",
                            &["tgz", "tar", "gz", "zip", "slog", "log", "txt"],
                        )
                        .add_filter("所有分卷", &["*"])
                        .blocking_pick_file()
                };
                let Some(chosen) = chosen else {
                    return Ok(Value::Null);
                };
                Some(chosen.into_path().map_err(|_| "请选择本地文件。")?)
            } else {
                None
            };
            engine.photo_request(&method, args, picked)
        })
        .await
        .map_err(|_| "相册核对任务中断，请重试。".to_owned())?;
    }
    if method == "archive_cancel" {
        engine.cancel_archive();
        return Ok(json!(true));
    }
    tauri::async_runtime::spawn_blocking(move || match method.as_str() {
        "initialize" if args["defer_documents"] == true => {
            let start = Instant::now();
            let snapshot = if caller.label() == "main" && args["paged"] == true {
                app.state::<Desktop>()
                    .history
                    .lock()
                    .unwrap()
                    .start(&engine)
            } else {
                engine.history_snapshot(false)
            };
            engine.log_message(&format!(
                "[启动] 读取任务和文档记录耗时 {} ms",
                start.elapsed().as_millis()
            ));
            Ok(snapshot)
        }
        "history_page" if caller.label() == "main" => app
            .state::<Desktop>()
            .history
            .lock()
            .unwrap()
            .next(args["cursor"].as_u64().unwrap_or_default()),
        "initialize" | "snapshot" => Ok(engine.snapshot()),
        "startup_status" if caller.label() == "main" => {
            let stage = match args["stage"].as_str() {
                Some("first") => "主窗口首批任务已显示",
                Some("ready") => "主窗口列表已显示",
                Some("slow") => "仍在读取历史记录，已结束占位",
                Some("timeout") => "历史记录加载超时，可在主窗口重试",
                Some("failed") => "历史记录加载失败，可在主窗口重试",
                _ => return Err("启动阶段无效。".into()),
            };
            let ms = args["elapsed"].as_u64().ok_or("启动耗时无效。")?;
            engine.log_message(&format!("[启动] {stage}，耗时 {ms} ms"));
            Ok(Value::Null)
        }
        "settings_snapshot" => Ok(engine.settings_snapshot()),
        "ball_snapshot" => Ok(engine.ball_snapshot()),
        "document_hide" => engine
            .hide_document(args["id"].as_str().ok_or("请选择文档。")?)
            .map(|_| json!(true)),
        "document_details" => {
            let file = engine.document_file(args["id"].as_str().ok_or("请选择文档。")?)?;
            Ok(json!({"path":file.path}))
        }
        "document_snapshot" => {
            let start = Instant::now();
            let rows = engine.document_snapshot();
            if args["startup"] == true || start.elapsed() >= Duration::from_secs(3) {
                engine.log_message(&format!(
                    "文档状态核验耗时 {} ms",
                    start.elapsed().as_millis()
                ));
            }
            Ok(json!(rows))
        }
        "document_delete_preview" => {
            let ids: Vec<String> =
                serde_json::from_value(args["document_ids"].clone()).map_err(|_| "请选择文档。")?;
            engine.document_delete_preview(&ids)
        }
        "document_delete_confirm" => {
            engine.document_delete_confirm(args["id"].as_u64().ok_or("请重新确认删除文档。")?)
        }
        "enqueue" => {
            let inputs: Vec<String> = serde_json::from_value(args["paths"].clone())
                .map_err(|_| "请选择有效日志路径。")?;
            cloud::enqueue_inputs(&app, &inputs, false, None, None).map(|ids| json!(ids))
        }
        "retry_input" | "decode_input" => {
            let id = args["id"].as_str().ok_or("请选择源日志包。")?;
            let platform = if method == "decode_input" {
                Some(
                    args["platform"]
                        .as_str()
                        .filter(|value| matches!(*value, "iOS" | "安卓／鸿蒙"))
                        .ok_or("请选择日志平台。")?,
                )
            } else {
                None
            };
            cloud::enqueue_inputs(&app, &[], false, Some(id), platform).map(|ids| json!(ids))
        }
        "prioritize" => engine
            .prioritize(args["id"].as_str().ok_or("请选择排队任务。")?)
            .map(|_| json!(true)),
        "stop_task" => engine
            .stop_task(args["id"].as_str().ok_or("请选择要停止的任务。")?)
            .map(|_| json!(true)),
        "reanalyze" => engine
            .reanalyze(args["id"].as_str().ok_or("请选择要重新分析的任务。")?)
            .map(|queued| json!(queued)),
        "archive_inputs" => {
            let inputs: Vec<String> = serde_json::from_value(args["paths"].clone())
                .map_err(|_| "请选择有效日志路径。")?;
            engine.archive_inputs(&inputs).map(|paths| json!(paths))
        }
        "smart_history" => {
            let ids: Vec<String> =
                serde_json::from_value(args["ids"].clone()).map_err(|_| "请选择有效任务。")?;
            engine.restore_smart(&ids).map(|_| Value::Null)
        }
        "batch_options" if args["include_paths"] == true => {
            let ids: Vec<String> =
                serde_json::from_value(args["task_ids"].clone()).map_err(|_| "请选择有效任务。")?;
            engine.batch_delete_options(&ids)
        }
        "batch_options" | "batch_delete" => {
            let scopes = serde_json::from_value(args["scopes"].clone())
                .map_err(|_| "请选择任务和文件范围。")?;
            let outcome = engine.batch_files(scopes, method == "batch_delete");
            if method == "batch_delete" {
                engine.log_deletion("批量删除任务文件", &outcome);
            }
            outcome
        }
        "batch_remove" => {
            let ids: Vec<String> =
                serde_json::from_value(args["task_ids"].clone()).map_err(|_| "请选择任务。")?;
            let docs: Vec<String> =
                serde_json::from_value(args["document_ids"].clone()).map_err(|_| "请选择文档。")?;
            engine.remove_batch(&ids, &docs)
        }
        "task_delete_options" | "task_delete" => {
            let ids: Vec<String> =
                serde_json::from_value(args["task_ids"].clone()).map_err(|_| "请选择任务。")?;
            if method == "task_delete_options" {
                engine.task_delete_options(&ids)
            } else {
                let outcome =
                    engine.delete_tasks(&ids, args["sources"] == true, args["results"] == true);
                engine.log_deletion("删除任务文件", &outcome);
                outcome
            }
        }
        "file_preview" => {
            let ids: Vec<String> =
                serde_json::from_value(args["task_ids"].clone()).map_err(|_| "请选择任务。")?;
            match args["kind"].as_str() {
                Some("archive") => engine.archive_preview(&ids, args["path"].as_str()),
                Some("delete") => engine.delete_preview(&ids, None),
                Some("cleanup") => engine.cleanup_preview(
                    args["root"].as_str().ok_or("请选择监控目录。")?,
                    args["request"]
                        .as_u64()
                        .filter(|id| *id > 0)
                        .ok_or("清理请求无效。")?,
                ),
                _ => Err("未知文件操作。".into()),
            }
        }
        "cancel_folder_scan" => {
            engine.cancel_folder_scan(
                args["root"].as_str().ok_or("请选择监控目录。")?,
                args["request"].as_u64().ok_or("扫描请求无效。")?,
            );
            Ok(json!(true))
        }
        "file_confirm" | "file_cancel" => {
            let id = args["id"].as_u64().ok_or("清单已失效，请重新确认。")?;
            match method.as_str() {
                "file_cancel" => {
                    engine.cancel_plan(id);
                    Ok(json!(true))
                }
                _ if args["kind"] == "archive" => engine.archive_confirm(id),
                _ => {
                    let outcome = engine.confirm_cleanup(
                        id,
                        args["sources"] == true,
                        args["results"] == true,
                        args["documents"] == true,
                        args["empty"] == true,
                    );
                    engine.log_deletion("手动清理", &outcome);
                    outcome
                }
            }
        }
        "config" => engine.configure(
            serde_json::from_value::<ConfigPatch>(args["config"].clone())
                .map_err(|_| "设置格式无效，请刷新后重试。")?,
        ),
        "monitor" => engine.configure(ConfigPatch {
            monitor_enabled: Some(args["enabled"].as_bool().ok_or("请选择监控启用状态。")?),
            ..Default::default()
        }),
        "source_location" => engine.source_location(args["id"].as_str().ok_or("请选择任务。")?),
        "source_details" => engine.source_details_for(
            args["id"].as_str().ok_or("请选择任务。")?,
            args["check_legacy_zip"].as_bool().unwrap_or(false),
            args["hint"] == true,
        ),
        "scan" => {
            engine.scan_now();
            Ok(json!(true))
        }
        "scan_candidates" => engine.scan_candidates_for(
            args["root"].as_str().ok_or("请选择监控文件夹。")?,
            args["request"].as_u64().ok_or("扫描请求无效。")?,
        ),
        "scan_folder" => {
            if args["mode"] != "selected" {
                return Err("请通过候选清单选择需要分析的包。".into());
            }
            let inputs: Vec<String> =
                serde_json::from_value(args["paths"].clone()).map_err(|_| "请选择日志包。")?;
            engine.enqueue_selected(args["root"].as_str().ok_or("请选择监控文件夹。")?, &inputs)
        }
        "remove" => {
            let ids = serde_json::from_value::<Vec<String>>(args["task_ids"].clone())
                .map_err(|_| "请选择任务。")?;
            engine.remove(&ids).map(|_| json!(true))
        }
        _ => Err("该功能尚未迁移到 Rust，未执行操作。".into()),
    })
    .await
    .map_err(|e| format!("后台任务未能完成：{e}"))?
}

#[tauri::command]
async fn select_inputs(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    kind: String,
) -> Result<Vec<String>, String> {
    let state = app.state::<Desktop>();
    let _dialog = update::native_dialog(&state);
    if kind == "mixed" {
        let window = app
            .get_webview_window("main")
            .ok_or("主窗口已关闭，请重新打开后重试。")?;
        let (send, receive) = std::sync::mpsc::channel();
        let owner = window.clone();
        window
            .run_on_main_thread(move || {
                let result = owner
                    .hwnd()
                    .map_err(|error| error.to_string())
                    .and_then(|handle| {
                        analysis_picker::pick(windows::Win32::Foundation::HWND(handle.0))
                    });
                let _ = send.send(result);
            })
            .map_err(|error| format!("无法打开系统选择器：{error}"))?;
        return tauri::async_runtime::spawn_blocking(move || receive.recv())
            .await
            .map_err(|error| format!("选择窗口任务失败：{error}"))?
            .map_err(|_| "选择窗口已关闭，请重试。")?;
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let picker = app.dialog().file().set_parent(&window);
        let files = if kind == "files" {
            picker
                .set_title("选择日志包")
                .add_filter("日志包", &["tgz", "gz", "temp", "zip", "xlog"])
                .blocking_pick_files()
        } else {
            picker
                .set_title("选择文件夹")
                .blocking_pick_folder()
                .map(|p| vec![p])
        };
        files
            .unwrap_or_default()
            .into_iter()
            .map(|p| {
                p.into_path()
                    .map(|p| p.to_string_lossy().into_owned())
                    .map_err(|e| format!("无法读取所选路径：{e}"))
            })
            .collect()
    })
    .await
    .map_err(|e| format!("打开选择窗口失败：{e}"))?
}

#[tauri::command]
async fn open_task_source(app: tauri::AppHandle, id: String) -> Result<(), String> {
    let engine = app.state::<Desktop>().engine.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let details = engine.source_location(&id)?;
        let destination = details["location"]
            .as_str()
            .ok_or("源位置已不存在或暂不可访问。")?;
        let result = if details["reveal"] == true {
            app.opener().reveal_item_in_dir(destination)
        } else {
            app.opener().open_path(destination, None::<&str>)
        };
        result.map_err(|err| format!("无法打开日志位置：{err}"))
    })
    .await
    .map_err(|err| format!("无法定位日志：{err}"))?
}

#[tauri::command]
async fn open_document(
    app: tauri::AppHandle,
    caller: tauri::WebviewWindow,
    id: String,
    reveal: bool,
) -> Result<(), String> {
    if caller.label() != "main" {
        return Err("请从主窗口打开文档。".into());
    }
    let engine = app.state::<Desktop>().engine.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let file = engine.document_file(&id)?;
        let result = if reveal {
            app.opener().reveal_item_in_dir(&file.path)
        } else {
            app.opener()
                .open_path(file.path.to_string_lossy(), None::<&str>)
        };
        result.map_err(|_| "无法打开文档或定位，请检查系统默认文本应用和资源管理器。".into())
    })
    .await
    .map_err(|_| "打开文档任务未完成。".to_owned())?
}

#[tauri::command]
async fn open_result(
    app: tauri::AppHandle,
    id: String,
    report: bool,
    smart: Option<bool>,
) -> Result<(), String> {
    let engine = app.state::<Desktop>().engine.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path = engine.result_path(&id, report)?;
        let shell = || {
            app.opener()
                .open_path(path.to_string_lossy(), None::<&str>)
                .map_err(|e| format!("打开结果失败，请检查默认应用：{e}"))
        };
        if !report {
            return shell();
        }
        let version = nasdiag_tauri::paths::report_info(&path)?;
        let verify = || {
            let current = engine.result_path(&id, true)?;
            if current != path || nasdiag_tauri::paths::report_info(&current)? != version {
                return Err("报告已变化，请重新打开最新结果。".into());
            }
            Ok(())
        };
        let anchor = (smart == Some(true))
            .then(|| engine.smart_anchor(&id, &version))
            .transpose()?;
        report_open::open(&path, version.clone(), anchor.as_deref(), verify, || {
            let Some(anchor) = anchor.as_deref() else {
                return shell();
            };
            let mut url = tauri::Url::from_file_path(&path).map_err(|_| "无法定位报告文件。")?;
            url.set_fragment(Some(anchor));
            let browser = report_open::html_browser();
            app.opener()
                .open_url(url.to_string(), browser)
                .map_err(|e| format!("无法定位 SMART 信息，请检查默认浏览器：{e}"))
        })
    })
    .await
    .map_err(|e| format!("打开结果任务失败：{e}"))?
}

fn project_url(feedback: bool) -> tauri::Url {
    let mut url = tauri::Url::parse("https://github.com/nas-fae-tools/arclet").unwrap();
    if feedback {
        url.set_path("/nas-fae-tools/arclet/issues/new");
        let body = "### 问题描述或功能建议

请描述遇到的问题或希望增加的功能。

### 复现步骤

1.
2.
3.

### 预期结果


### 实际结果


### 运行环境

- 软件版本：v{version}
- 操作系统：Windows

### 补充信息

可附截图，请注意遮盖设备序列号、账号及其他敏感信息。"
            .replace("{version}", update::build_version());
        url.query_pairs_mut().append_pair("body", &body);
    }
    url
}

#[tauri::command]
async fn open_project(caller: tauri::WebviewWindow, feedback: bool) -> Result<(), String> {
    if caller.label() != "settings" {
        return Err("请从关于与更新打开项目页面。".into());
    }
    // 仅允许固定的项目页面，网页不能传入任意外部地址。
    caller
        .app_handle()
        .opener()
        .open_url(project_url(feedback).to_string(), None::<&str>)
        .map_err(|_| "无法打开 GitHub，请检查默认浏览器设置。".to_string())
}

#[test]
fn project_links_use_fixed_repository_and_current_version() {
    assert_eq!(
        project_url(false).as_str(),
        "https://github.com/nas-fae-tools/arclet"
    );
    let issue = project_url(true);
    assert_eq!(issue.host_str(), Some("github.com"));
    assert_eq!(issue.path(), "/nas-fae-tools/arclet/issues/new");
    let (key, body) = issue.query_pairs().next().unwrap();
    assert_eq!(key, "body");
    assert!(body.contains("### 复现步骤\n\n1."));
    assert!(body.contains(&["软件版本：v", update::build_version(), "\n"].concat()));
}

#[tauri::command]
async fn open_auxiliary(
    app: tauri::AppHandle,
    label: String,
    section: Option<String>,
) -> Result<(), String> {
    let latest_logs = label == "logs" && section.as_deref() == Some("latest");
    if !latest_logs
        && section.as_ref().is_some_and(|tab| {
            label != "settings"
                || ![
                    "general",
                    "folders",
                    "shortcuts",
                    "about",
                    "cloud",
                    "tickets",
                    "appearance",
                ]
                .contains(&tab.as_str())
        })
    {
        return Err("未知设置分类。".into());
    }
    let (title, width, height) = match label.as_str() {
        "settings" => ("设置 · NAS诊断助手", 580.0, 350.0),
        "logs" => ("运行日志 · NAS诊断助手", 600.0, 400.0),
        _ => return Err("未知窗口。".into()),
    };
    if let Some(window) = app.get_webview_window(&label) {
        if latest_logs {
            let _ = window.emit("runtime-logs-latest", ());
        } else if label == "settings"
            && (section.is_some() || !window.is_visible().unwrap_or(false))
        {
            let _ = window.emit("settings-section", section.as_deref().unwrap_or("general"));
        }
        window_appearance::show_themed(&window, false).map_err(|e| format!("显示窗口失败：{e}"))?;
    } else {
        let settings = label == "settings";
        let window = {
            let _sync_guard = ball::defer_sync();
            tauri::WebviewWindowBuilder::new(
                &app,
                &label,
                tauri::WebviewUrl::App(
                    if let Some(section) = section.filter(|_| settings) {
                        format!("{label}.html?tab={section}")
                    } else {
                        format!("{label}.html")
                    }
                    .into(),
                ),
            )
            .title(title)
            .inner_size(width, height)
            .min_inner_size(
                if settings { 480.0 } else { 460.0 },
                if settings { 340.0 } else { 300.0 },
            )
            .max_inner_size(
                if settings { 840.0 } else { 1000.0 },
                if settings { 720.0 } else { 800.0 },
            )
            .decorations(false)
            .transparent(true)
            .visible(false)
            .build()
            .map_err(|e| format!("打开窗口失败：{e}"))?
        };
        if settings {
            let settings_window = window.clone();
            window
                .run_on_main_thread(move || {
                    window_appearance::size_and_center_window(&settings_window, 580, 350);
                    let _ = window_appearance::show_themed(&settings_window, false);
                })
                .map_err(|e| format!("显示设置失败：{e}"))?;
        } else {
            window_appearance::show_themed(&window, true)
                .map_err(|e| format!("显示运行日志失败：{e}"))?;
        }
    }
    Ok(())
}

#[tauri::command]
async fn open_archive_folder(app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let config = app.state::<Desktop>().engine.configuration();
        let path = nasdiag_tauri::paths::local_path(&config.archive_dir)?;
        if !path.is_dir() {
            return Err("归档文件夹无法访问。".into());
        }
        app.opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(|e| format!("无法打开归档文件夹：{e}"))
    })
    .await
    .map_err(|e| format!("打开归档文件夹任务失败：{e}"))?
}

#[tauri::command]
fn log_snapshot(app: tauri::AppHandle) -> Value {
    let state = app.state::<Desktop>();
    let lines = state.logs.lock().unwrap();
    json!({"lines":*lines,"sequence":state.log_sequence.load(Ordering::Relaxed)})
}

#[tauri::command]
fn runtime_logs(app: tauri::AppHandle) -> Vec<String> {
    app.state::<Desktop>()
        .logs
        .lock()
        .unwrap()
        .iter()
        .cloned()
        .collect()
}

fn shutdown(app: &tauri::AppHandle) {
    let state = app.state::<Desktop>();
    if state.exiting.swap(true, Ordering::SeqCst) {
        return;
    }
    let engine = state.engine.clone();
    let app = app.clone();
    app.state::<cloud::Cloud>().stop();
    app.state::<tickets::Tickets>().wake();
    let _ = app.run_on_main_thread(|| {
        ball_drop_target::unregister("main");
        ball::unwatch_foreground();
    });
    let _ = app.emit("closing", "正在取消任务并等待文件写入结束…");
    let started = Instant::now();
    let (send, stages) = std::sync::mpsc::channel();
    let reporter = app.clone();
    // 等待线程可能卡在系统 I/O 或 join 中，进度提示必须独立于它和任务锁。
    std::thread::spawn(move || {
        let mut phase = "正在停止后台任务";
        let mut since = started;
        let mut slow = false;
        let engine = &reporter.state::<Desktop>().engine;
        loop {
            let next = if slow {
                stages.recv().ok()
            } else {
                let left = Duration::from_secs(3).saturating_sub(started.elapsed());
                match stages.recv_timeout(left) {
                    Ok(next) => Some(next),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        slow = true;
                        engine.log_message(&format!("[退出] 等待超过 3 秒，{phase}"));
                        let _ = reporter.emit("closing", format!("{phase}…"));
                        continue;
                    }
                    Err(_) => None,
                }
            };
            engine.log_message(&format!(
                "[退出] {phase}，耗时 {} ms",
                since.elapsed().as_millis()
            ));
            let Some(next) = next else { break };
            phase = next;
            since = Instant::now();
            if slow {
                let _ = reporter.emit("closing", format!("{phase}…"));
            }
        }
    });
    std::thread::spawn(move || {
        engine.shutdown_with_progress(|phase| {
            let _ = send.send(phase);
        });
        let _ = send.send("正在等待云端下载和手机日志解密结束");
        while app.state::<cloud::Cloud>().active() {
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(send);
        app.exit(0);
    });
}

#[tauri::command]
fn shell_requests(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Vec<desktop::ShellRequest> {
    if window.label() != "main" {
        return Vec::new();
    }
    app.state::<Desktop>()
        .shell
        .lock()
        .unwrap()
        .drain(..)
        .collect()
}

#[tauri::command]
fn desktop_build_info() -> serde_json::Value {
    let version = update::build_version();
    let revision = option_env!("NASDIAG_BUILD_REVISION");
    serde_json::json!({"version":version, "channel":update::build_channel(), "revision":revision})
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let command = args.next();
    let verify_beta = command.as_deref() == Some(std::ffi::OsStr::new("--verify-beta-installer"));
    if verify_beta || command.as_deref() == Some(std::ffi::OsStr::new("--verify-release-installer"))
    {
        let result = match (args.next(), args.next(), args.next()) {
            (Some(manifest), Some(package), None) => {
                update::verify_release_files(Path::new(&manifest), Path::new(&package), verify_beta)
            }
            _ => Err("请提供发布清单及安装包路径。".into()),
        };
        if let Err(error) = result {
            eprintln!("{error}");
            std::process::exit(1);
        }
        println!("发布清单签名、包体长度、SHA-256 和 Windows 程序信息校验通过。");
        return;
    }
    if command.as_deref() == Some(std::ffi::OsStr::new("--build-info")) {
        println!("{}", desktop_build_info());
        return;
    }
    if update_apply::route() {
        return;
    }
    if let Some(code) = installer::route() {
        std::process::exit(code);
    }
    if report_open::route_protocol() {
        return;
    }
    let launch = desktop::parse_launch(std::env::args_os().skip(1));
    let isolated = launch.as_ref().is_ok_and(|args| args.data.is_some());
    let mut builder = tauri::Builder::default();
    if !isolated && launch.is_ok() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if let Ok(launch) = desktop::parse_launch(args.into_iter().skip(1).map(Into::into))
                && launch.data.is_none()
                && app.try_state::<Desktop>().is_some()
            {
                desktop::route(app, launch);
            }
        }));
    }
    let app = builder
        .register_uri_scheme_protocol("nasdiag-theme", |context, request| {
            appearance::serve(context.app_handle(), request)
        })
        .plugin(desktop::shortcut_plugin())
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("window-icons")
                .on_window_ready(|window| window_appearance::set_icons(&window))
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(move |app| {
            let launch = launch?;
            if !isolated || launch.test_root.is_some() {
                app.manage(update_apply::runtime_guard(launch.test_root.as_deref())?);
            }
            let legacy = if launch.test_root.is_some() {
                launch.data.clone()
            } else if !isolated {
                Some(installer::legacy_data()?)
            } else {
                None
            };
            let data = match &launch.data {
                Some(data) if launch.test_root.is_some() => data.join("rust-v1"),
                Some(data) => data.clone(),
                None => app.path().app_local_data_dir()?.join("rust-v1"),
            };
            let first_legacy_upgrade = !data.join("rust-session.json").exists();
            let logs = Arc::new(Mutex::new(VecDeque::from(["分析服务已启动。".to_owned()])));
            let buffer = logs.clone();
            let log_sequence = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let sequence = log_sequence.clone();
            let handle = app.handle().clone();
            let engine_start = Instant::now();
            let engine = Engine::start_with_legacy(&data, legacy.as_deref(), move |mut event| {
                if event["event"] == "log"
                    && let Some(text) = event["data"]["text"].as_str()
                {
                    let mut lines = buffer.lock().unwrap();
                    lines.push_back(text.to_owned());
                    event["data"]["sequence"] = json!(sequence.fetch_add(1, Ordering::Relaxed) + 1);
                    while lines.len() > 2000 {
                        lines.pop_front();
                    }
                }
                if event["event"] == "config" {
                    if let Some(tickets) = handle.try_state::<tickets::Tickets>() {
                        tickets.wake();
                    }
                    let config = &event["data"];
                    if let Some(enabled) = config["update_check"].as_bool() {
                        update::configure(&handle, enabled);
                    }
                    if let Some(state) = handle.try_state::<Desktop>() {
                        state
                            .close_to_tray
                            .store(config["close_mode"] == "tray", Ordering::SeqCst);
                        state
                            .ball_enabled
                            .store(config["floating_ball"] == true, Ordering::SeqCst);
                        let app = handle.clone();
                        let _ = handle.run_on_main_thread(move || {
                            ball::configure(&app);
                        });
                    }
                }
                notifications::core_event(&handle, &event);
                let _ = handle.emit("core-event", event);
            })?;
            engine.log_message(&format!(
                "[启动] 读取配置并初始化任务服务耗时 {} ms",
                engine_start.elapsed().as_millis()
            ));
            if let Some(legacy) = &legacy
                && let Err(error) = installer::legacy_preferences(&data, legacy)
            {
                engine.log_message(&error);
            }
            let channel_reset_error =
                if launch.reset_beta_updates && engine.configuration().receive_beta_updates {
                    engine
                        .configure(ConfigPatch {
                            receive_beta_updates: Some(false),
                            ..Default::default()
                        })
                        .err()
                        .map(|error| {
                            let message = format!("已安装正式版，但关闭 Beta 更新失败：{error}");
                            engine.log_message(&message);
                            message
                        })
                } else {
                    None
                };
            let config = engine.configuration();
            if first_legacy_upgrade && let Some(legacy) = &legacy {
                for message in cloud::import_legacy(&data, legacy) {
                    engine.log_message(&message);
                }
            }
            app.manage(cloud::Cloud::new(&data, isolated)?);
            app.manage(mobile::DecodeSession::new(&data, isolated));
            app.manage(tickets::Tickets::new(&data, isolated)?);
            app.manage(Desktop {
                engine: engine.clone(),
                history: Mutex::default(),
                logs,
                log_sequence,
                exiting: AtomicBool::new(false),
                close_to_tray: AtomicBool::new(config.close_mode == "tray"),
                ball_enabled: AtomicBool::new(config.floating_ball),
                ball_menu: AtomicBool::new(false),
                ball_origin: Mutex::new(None),
                mock_startup: AtomicBool::new(false),
                shortcut_lock: Mutex::new(()),
                shell: Mutex::new(VecDeque::new()),
                shell_sources: Mutex::new(Default::default()),
                isolated,
                test_root: launch.test_root.clone(),
                legacy: legacy.clone(),
                dialog_count: std::sync::atomic::AtomicUsize::new(0),
                data,
            });
            app.manage(window_appearance::FirstFrame::default());
            app.manage(appearance::ThemePreview::default());
            let can_check_updates = channel_reset_error.is_none();
            update::init(app.handle(), channel_reset_error);
            desktop::init(app.handle())?;
            tickets::start(app.handle());
            if first_legacy_upgrade
                && !isolated
                && let Some(legacy) = legacy
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    for error in restore_winui_accounts(&handle, &legacy).await {
                        handle.state::<Desktop>().engine.log_message(&error);
                    }
                });
            }
            desktop::restore_shortcut(app.handle());
            if let Some(window) = app.get_webview_window("main") {
                window_appearance::size_and_center_window(&window, 600, 360);
            }
            desktop::route(app.handle(), launch);
            ball::sync(app.handle());
            if can_check_updates {
                update::start(app.handle());
            }
            tauri::async_runtime::spawn(async move {
                loop {
                    let engine = engine.clone();
                    if !tauri::async_runtime::spawn_blocking(move || engine.poll_cleanup())
                        .await
                        .is_ok_and(|running| running)
                    {
                        break;
                    }
                }
            });
            Ok(())
        })
        .invoke_handler({
            let handler: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
                tickets::ticket_request,
                cloud::cloud_request,
                mobile::decode_account,
                cloud::open_cloud,
                core_request,
                task_menu::prepare_task_menu,
                task_menu::display_task_menu,
                open_document,
                select_inputs,
                open_result,
                open_task_source,
                file_drag::drag_task_file,
                open_project,
                open_auxiliary,
                open_archive_folder,
                runtime_logs,
                log_snapshot,
                appearance::appearance_change,
                appearance::appearance_state,
                window_appearance::appearance_ready,
                window_appearance::window_material,
                window_appearance::photo_layout,
                diagnostics::export_diagnostics,
                winui_recovery,
                shell_requests,
                ball::ball_action,
                ball::assistant::assistant_action,
                ball::ball_status,
                ball::ball_ignored_failures,
                ball::cloud_shortcut::ball_cloud_action,
                ball::ball_drop,
                ball::ball_operation_error,
                desktop::startup_state,
                desktop::set_startup,
                desktop::set_shortcut,
                desktop_build_info,
                update::update_status,
                update::save_update_source,
                update::save_beta_preference,
                update::open_update,
                update::defer_update,
                update::update_online,
                update::update_dialog_state,
                update::check_update,
                update::install_update,
                update::cancel_update
            ];
            move |invoke| {
                if matches!(
                    invoke.message.webview_ref().label(),
                    "cloud-auth" | "mobile-auth" | "ticket-auth"
                ) {
                    invoke.resolver.reject("外部授权页面无法调用桌面命令。");
                    return true;
                }
                handler(invoke)
            }
        })
        .on_page_load(|webview, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Finished
                && let Some(window) = webview.app_handle().get_webview_window(webview.label())
            {
                window_appearance::scale_content(&window);
                if window.label() == "main" {
                    let target = window.clone();
                    let _ = window.run_on_main_thread(move || {
                        if !target.state::<Desktop>().exiting.load(Ordering::SeqCst) {
                            ball_drop_target::register(&target, "main-file-drop");
                        }
                    });
                }
            }
        })
        .on_menu_event(|app, event| desktop::menu_event(app, event.id.as_ref()))
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::ScaleFactorChanged { .. }) {
                window_appearance::set_icons(window);
            }
            if matches!(event, tauri::WindowEvent::Destroyed) {
                window_appearance::forget(window.app_handle(), window.label());
            }
            if window.label() == "main"
                && let tauri::WindowEvent::CloseRequested { api, .. } = event
            {
                api.prevent_close();
                let app = window.app_handle();
                if app.state::<Desktop>().close_to_tray.load(Ordering::SeqCst) {
                    desktop::hide_main(app);
                } else {
                    shutdown(app);
                }
            }
            if window.label() == "update"
                && matches!(event, tauri::WindowEvent::CloseRequested { .. })
            {
                update::close_window(window.app_handle());
            }
            if matches!(event, tauri::WindowEvent::Resized(_)) {
                window_appearance::schedule_scale(window);
            } else if matches!(event, tauri::WindowEvent::ScaleFactorChanged { .. })
                && let Some(webview) = window.app_handle().get_webview_window(window.label())
            {
                window_appearance::scale_content(&webview);
            }
            if matches!(event, tauri::WindowEvent::Focused(_)) {
                ball::sync(window.app_handle());
            }
        })
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(error) => {
            // 发布版没有控制台；启动失败也必须让用户看到原因与下一步。
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
            let title: Vec<u16> = "NAS诊断助手启动失败"
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let text = format!(
                "无法启动 Rust 迁移首版：{error}\n\n请检查独立数据目录权限，并确认没有其他实例正在使用该目录。"
            );
            let message: Vec<u16> = std::ffi::OsStr::new(&text)
                .encode_wide()
                .chain(Some(0))
                .collect();
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    message.as_ptr(),
                    title.as_ptr(),
                    MB_OK | MB_ICONERROR,
                );
            }
            return;
        }
    };
    app.run(|app, event| {
        if let tauri::RunEvent::ExitRequested { api, .. } = event
            && !app.state::<Desktop>().exiting.load(Ordering::SeqCst)
        {
            api.prevent_exit();
            shutdown(app);
        }
    });
}
