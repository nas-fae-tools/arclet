#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use nasdiag_tauri::engine::{ConfigPatch, Engine};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

struct Desktop {
    engine: Arc<Engine>,
    logs: Arc<Mutex<VecDeque<String>>>,
    exiting: AtomicBool,
}

#[tauri::command]
async fn core_request(app: tauri::AppHandle, method: String, args: Value) -> Result<Value, String> {
    let engine = app.state::<Desktop>().engine.clone();
    tauri::async_runtime::spawn_blocking(move || match method.as_str() {
        "initialize" | "snapshot" => Ok(engine.snapshot()),
        "enqueue" => {
            let inputs: Vec<String> = serde_json::from_value(args["paths"].clone())
                .map_err(|_| "请选择有效日志路径。")?;
            engine.enqueue(&inputs).map(|ids| json!(ids))
        }
        "archive_inputs" => {
            let inputs: Vec<String> = serde_json::from_value(args["paths"].clone())
                .map_err(|_| "请选择有效日志路径。")?;
            engine.archive_inputs(&inputs).map(|paths| json!(paths))
        }
        "config" => engine.configure(
            serde_json::from_value::<ConfigPatch>(args["config"].clone())
                .map_err(|_| "设置格式无效，请刷新后重试。")?,
        ),
        "monitor" => engine.configure(ConfigPatch {
            monitor_enabled: Some(args["enabled"].as_bool().ok_or("请选择监控启用状态。")?),
            ..Default::default()
        }),
        "scan" => {
            engine.scan_now();
            Ok(json!(true))
        }
        "scan_candidates" => {
            engine.scan_candidates(args["root"].as_str().ok_or("请选择监控文件夹。")?)
        }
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
async fn select_inputs(app: tauri::AppHandle, kind: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let picker = app.dialog().file();
        let files = if kind == "files" {
            picker
                .set_title("选择日志包")
                .add_filter("NAS 日志包", &["tgz", "gz", "temp"])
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
async fn open_result(app: tauri::AppHandle, id: String, report: bool) -> Result<(), String> {
    let engine = app.state::<Desktop>().engine.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path = engine.result_path(&id, report)?;
        app.opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(|e| format!("打开结果失败，请检查默认应用：{e}"))
    })
    .await
    .map_err(|e| format!("打开结果任务失败：{e}"))?
}

#[tauri::command]
async fn open_auxiliary(
    app: tauri::AppHandle,
    label: String,
    section: Option<String>,
) -> Result<(), String> {
    if section.as_ref().is_some_and(|tab| {
        label != "settings" || !["general", "folders", "about"].contains(&tab.as_str())
    }) {
        return Err("未知设置分类。".into());
    }
    let (title, width, height) = match label.as_str() {
        "settings" => ("设置 · NAS诊断助手", 620.0, 420.0),
        "logs" => ("运行日志 · NAS诊断助手", 600.0, 400.0),
        _ => return Err("未知窗口。".into()),
    };
    if let Some(window) = app.get_webview_window(&label) {
        if let Some(section) = &section {
            let _ = window.emit("settings-section", section);
        }
        window
            .show()
            .and_then(|_| window.set_focus())
            .map_err(|e| format!("显示窗口失败：{e}"))?;
    } else {
        tauri::WebviewWindowBuilder::new(
            &app,
            &label,
            tauri::WebviewUrl::App(
                if let Some(section) = section {
                    format!("{label}.html?tab={section}")
                } else {
                    format!("{label}.html")
                }
                .into(),
            ),
        )
        .title(title)
        .inner_size(width, height)
        .min_inner_size(460.0, 300.0)
        .max_inner_size(1000.0, 800.0)
        .decorations(false)
        .build()
        .map_err(|e| format!("打开窗口失败：{e}"))?;
    }
    Ok(())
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
    let _ = app.emit("closing", ());
    std::thread::spawn(move || {
        engine.shutdown();
        app.exit(0);
    });
}

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let mut arguments = std::env::args_os().skip(1);
            let data = if let Some(flag) = arguments.next() {
                if flag != "--data-dir" {
                    return Err("仅支持 --data-dir 参数；请在主窗口选择日志。".into());
                }
                let path = arguments.next().ok_or("--data-dir 需要独立目录")?;
                if arguments.next().is_some() {
                    return Err("启动参数过多".into());
                }
                std::path::absolute(PathBuf::from(path))?
            } else {
                app.path().app_local_data_dir()?.join("rust-v1")
            };
            let logs = Arc::new(Mutex::new(VecDeque::from([
                "Rust 分析引擎已启动，无 Go 进程。".to_owned(),
            ])));
            let buffer = logs.clone();
            let handle = app.handle().clone();
            let engine = Engine::start(&data, move |event| {
                if event["event"] == "log"
                    && let Some(text) = event["data"]["text"].as_str()
                {
                    let mut lines = buffer.lock().unwrap();
                    lines.push_back(text.to_owned());
                    while lines.len() > 2000 {
                        lines.pop_front();
                    }
                }
                let _ = handle.emit("core-event", event);
            })?;
            app.manage(Desktop {
                engine,
                logs,
                exiting: AtomicBool::new(false),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            core_request,
            select_inputs,
            open_result,
            open_auxiliary,
            runtime_logs
        ])
        .on_window_event(|window, event| {
            if window.label() == "main"
                && let tauri::WindowEvent::CloseRequested { api, .. } = event
            {
                api.prevent_close();
                shutdown(window.app_handle());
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
