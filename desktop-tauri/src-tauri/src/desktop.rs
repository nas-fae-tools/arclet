use super::{Desktop, open_auxiliary, shutdown};
use nasdiag_tauri::{engine::ConfigPatch, paths};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};
use tauri::{AppHandle, Emitter, Manager, menu::MenuItem};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

#[derive(Clone, Serialize)]
pub struct ShellRequest {
    pub method: &'static str,
    pub path: String,
}

#[derive(Default)]
pub struct Launch {
    pub data: Option<PathBuf>,
    pub silent: bool,
    pub after_update: bool,
    pub reset_beta_updates: bool,
    pub test_root: Option<PathBuf>,
    pub shell: Option<ShellRequest>,
}

pub fn parse_launch(args: impl IntoIterator<Item = std::ffi::OsString>) -> Result<Launch, String> {
    let mut args = args.into_iter();
    let mut launch = Launch::default();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--data-dir") if launch.data.is_none() => {
                launch.data = Some(
                    std::path::absolute(PathBuf::from(args.next().ok_or("缺少独立数据目录。")?))
                        .map_err(|e| format!("独立数据目录无效：{e}"))?,
                );
            }
            Some("--after-update") if !launch.after_update => {
                let version = args.next().ok_or("缺少更新版本。")?;
                if version != crate::update::build_version() {
                    return Err("更新交接版本与当前程序不一致。".into());
                }
                launch.after_update = true;
            }
            Some("--reset-beta-updates") if !launch.reset_beta_updates => {
                launch.reset_beta_updates = true;
            }
            Some("--installer-test-root") if launch.test_root.is_none() => {
                launch.test_root = Some(PathBuf::from(args.next().ok_or("缺少安装验证目录。")?));
            }
            Some("--silent" | "-silent" | "-s") if !launch.silent => launch.silent = true,
            Some("--shell-analyze" | "--shell-archive") if launch.shell.is_none() => {
                let path = args
                    .next()
                    .ok_or("缺少资源管理器选中的日志路径。")?
                    .into_string()
                    .map_err(|_| "所选路径的编码无法识别。")?;
                let path = paths::local_path(&path)?;
                launch.shell = Some(ShellRequest {
                    method: if arg == "--shell-archive" {
                        "archive"
                    } else {
                        "analyze"
                    },
                    path: path.to_string_lossy().into_owned(),
                });
            }
            _ => return Err("启动参数无效，请通过主窗口选择日志。".into()),
        }
    }
    if launch.reset_beta_updates
        && (!launch.after_update || crate::update::build_channel() != "stable")
    {
        return Err("只有转正更新交接可以重置 Beta 通道。".into());
    }
    if launch.test_root.is_none()
        && launch.after_update
        && let Some(root) = launch.data.as_deref().and_then(Path::parent)
        && crate::update_apply::test_root(root).is_ok()
    {
        launch.test_root = Some(root.to_owned());
    }
    if let Some(root) = &launch.test_root {
        crate::update_apply::test_root(root)?;
        if !launch
            .data
            .as_deref()
            .is_some_and(|data| crate::update_apply::same(data, &root.join("data")))
        {
            return Err("安装验证必须使用隔离数据目录。".into());
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        crate::update_apply::installation(&exe, Some(root))?;
    }
    Ok(launch)
}

pub fn route(app: &AppHandle, launch: Launch) {
    if let Some(request) = launch.shell {
        if request.method == "analyze" {
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let state = app.state::<Desktop>();
                let result = (|| {
                    if crate::update::waiting_for_install(&app) {
                        return Err("正在准备更新，请取消更新后再添加任务。".into());
                    }
                    let paths = state.engine.archive_inputs(&[request.path])?;
                    if paths.is_empty() {
                        return Err("所选目录中没有可分析的日志包。".into());
                    }
                    // 核心事件可能先于入队结果返回，先记录右键分析来源。
                    let added: Vec<_> = {
                        let mut sources = state.shell_sources.lock().unwrap();
                        paths
                            .iter()
                            .map(|path| path.to_lowercase())
                            .filter(|key| sources.insert(key.clone()))
                            .collect()
                    };
                    match crate::cloud::enqueue_inputs(&app, &paths, true, None, None) {
                        Ok(ids) if !ids.is_empty() => Ok(ids.len()),
                        result => {
                            let mut sources = state.shell_sources.lock().unwrap();
                            for key in added {
                                sources.remove(&key);
                            }
                            result.map(|_| 0)
                        }
                    }
                })();
                let message = match result {
                    Ok(0) => "没有新增任务，所选日志可能已在队列中。".into(),
                    Ok(count) => format!("已加入 {count} 个右键分析任务。"),
                    Err(error) => {
                        if !super::ball::foreground(&app) {
                            super::notifications::info(&app, "右键分析未执行", &error);
                        }
                        error
                    }
                };
                state.engine.log_message(&message);
                let _ = app.emit_to("main", "shell-feedback", message);
            });
            return;
        }
        let state = app.state::<Desktop>();
        let mut pending = state.shell.lock().unwrap();
        if pending.len() < 32 {
            pending.push_back(request);
        }
        drop(pending);
        show_main(app);
        let _ = app.emit_to("main", "shell-request", ());
    } else if !launch.silent {
        show_main(app);
    }
}

pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = super::window_appearance::show_themed(&window, false);
    }
}

pub fn hide_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main")
        && window.hide().is_ok()
    {
        super::window_appearance::main_memory_target(&window, true);
    }
    let ui = app.clone();
    let _ = app.run_on_main_thread(move || super::ball::sync(&ui));
}

pub(crate) fn item(app: &AppHandle, id: &str, text: &str) -> tauri::Result<MenuItem<tauri::Wry>> {
    MenuItem::with_id(app, id, text, true, None::<&str>)
}

pub fn init(app: &AppHandle) -> tauri::Result<()> {
    super::notifications::init(app)?;
    super::ball::init(app)
}

pub fn menu_event(app: &AppHandle, id: &str) {
    if let Some(id) = id.strip_prefix("ball-report-") {
        let app = app.clone();
        let id = id.to_owned();
        tauri::async_runtime::spawn(async move {
            if let Err(error) = super::open_result(app.clone(), id, true, None).await {
                super::ball::ball_operation_error(app, error);
            }
        });
        return;
    }
    match id {
        "ball-failures" => {
            show_main(app);
            let _ = app.emit_to("main", "ball-show-failures", ());
        }
        "cloud-open" => {
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = crate::cloud::open_cloud(handle.clone(), None).await {
                    handle.state::<Desktop>().engine.log_message(&error);
                }
            });
        }
        "ball-update" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = super::update::open_update(app.clone()).await {
                    super::ball::ball_operation_error(app, error);
                }
            });
        }
        "show-main" => show_main(app),
        "show-settings" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let _ = open_auxiliary(app, "settings".into(), None).await;
            });
        }
        "toggle-monitor" | "ball-disable" => {
            let engine = app.state::<Desktop>().engine.clone();
            let toggle = id == "toggle-monitor";
            tauri::async_runtime::spawn_blocking(move || {
                let patch = if toggle {
                    ConfigPatch {
                        monitor_enabled: Some(!engine.configuration().monitor_enabled),
                        ..Default::default()
                    }
                } else {
                    ConfigPatch {
                        floating_ball: Some(false),
                        ..Default::default()
                    }
                };
                if let Err(error) = engine.configure(patch) {
                    engine.log_message(&error);
                }
            });
        }
        "exit" => shutdown(app),
        _ => {}
    }
}

#[tauri::command]
pub fn startup_state(app: AppHandle) -> (bool, bool) {
    let state = app.state::<Desktop>();
    if state.isolated && state.test_root.is_none() {
        return (true, state.mock_startup.load(Ordering::SeqCst));
    }
    let Ok(exe) = std::env::current_exe() else {
        return (false, false);
    };
    let root = state.test_root.as_deref();
    let (path, name) = crate::installer::run_entry(root);
    let enabled = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(path)
        .ok()
        .and_then(|key| key.get_value::<String, _>(name).ok())
        .is_some_and(|value| {
            value.eq_ignore_ascii_case(&crate::installer::startup_command(&exe, root))
        });
    (
        crate::update_apply::installation(&exe, root).is_ok(),
        enabled,
    )
}

#[tauri::command]
pub fn set_startup(app: AppHandle, enabled: bool) -> Result<(), String> {
    let state = app.state::<Desktop>();
    if state.isolated && state.test_root.is_none() {
        state.mock_startup.store(enabled, Ordering::SeqCst);
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| format!("无法定位当前程序：{e}"))?;
    let root = state.test_root.as_deref();
    crate::update_apply::installation(&exe, root)?;
    crate::installer::set_startup(&exe, root, enabled)
}

#[tauri::command]
pub async fn set_shortcut(app: AppHandle, combo: String, action: String) -> Result<(), String> {
    let engine = app.state::<Desktop>().engine.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Desktop>();
        let _guard = state.shortcut_lock.lock().unwrap();
        let previous = engine.configuration().hotkey;
        let registration = app.global_shortcut();
        let next = if combo.is_empty() {
            None
        } else {
            Some(
                combo
                    .parse::<Shortcut>()
                    .map_err(|_| "快捷键格式无效，请使用修饰键和字母或数字。")?,
            )
        };
        if let Some(shortcut) = next
            && (shortcut.mods.is_empty()
                || shortcut.mods == tauri_plugin_global_shortcut::Modifiers::SHIFT)
        {
            return Err("请选择 Ctrl、Alt 或 Win 修饰键。".into());
        }
        let old = previous.parse::<Shortcut>().ok();
        let changed = old != next && !state.isolated;
        if changed && let Some(shortcut) = next {
            registration
                .register(shortcut)
                .map_err(|e| format!("快捷键无法注册，请换一个组合：{e}"))?;
        }
        if let Err(error) = engine.configure(ConfigPatch {
            hotkey: Some(combo),
            hotkey_action: Some(action),
            ..Default::default()
        }) {
            if changed && let Some(shortcut) = next {
                let _ = registration.unregister(shortcut);
            }
            return Err(error);
        }
        if changed && let Some(shortcut) = old {
            registration
                .unregister(shortcut)
                .map_err(|e| format!("新快捷键已保存，旧快捷键释放失败：{e}"))?;
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("快捷键设置任务失败：{e}"))?
}

pub fn shortcut_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, _, event| {
            if event.state == ShortcutState::Pressed {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let engine = handle.state::<Desktop>().engine.clone();
                    let action = tauri::async_runtime::spawn_blocking(move || {
                        engine.configuration().hotkey_action
                    })
                    .await;
                    if action.is_ok_and(|action| action == "open") {
                        let engine = handle.state::<Desktop>().engine.clone();
                        let result = tauri::async_runtime::spawn_blocking(move || {
                            engine.latest_result_path()
                        })
                        .await;
                        if let Ok(Some(path)) = result {
                            use tauri_plugin_opener::OpenerExt;
                            if handle
                                .opener()
                                .open_path(path.to_string_lossy(), None::<&str>)
                                .is_ok()
                            {
                                return;
                            }
                        }
                    }
                    show_main(&handle);
                });
            }
        })
        .build()
}

pub fn restore_shortcut(app: &AppHandle) {
    let state = app.state::<Desktop>();
    let shortcut = state.engine.configuration().hotkey;
    if !state.isolated
        && !shortcut.is_empty()
        && let Err(error) = app.global_shortcut().register(shortcut.as_str())
    {
        state
            .engine
            .log_message(&format!("无法恢复快捷键，请更换组合：{error}"));
    }
}
