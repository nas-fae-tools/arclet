use super::{
    Desktop,
    desktop::{item, show_main},
    update,
};
use nasdiag_tauri::{analyzer, paths};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, io::Write, ptr::null_mut, sync::atomic::Ordering, time::Duration};
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, menu::Menu,
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::{
            EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART,
            GA_ROOTOWNER, GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
            IsWindowVisible, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
            SWP_SHOWWINDOW, SetWindowPos, WINEVENT_OUTOFCONTEXT,
        },
    },
};

const SIZE: f64 = 64.0;

thread_local! {
    // WinEvent 回调和注册／注销都在 Windows UI 线程。回调调用窗口 API 前先释放借用。
    static FOREGROUND: RefCell<Option<(AppHandle, Vec<HWINEVENTHOOK>)>> = const { RefCell::new(None) };
}

unsafe extern "system" fn foreground_changed(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if let Some(app) = FOREGROUND.with(|state| state.borrow().as_ref().map(|(app, _)| app.clone()))
    {
        sync(&app);
    }
}

fn watch_foreground(app: &AppHandle) {
    let hooks = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0),
        (
            EVENT_SYSTEM_MINIMIZESTART,
            EVENT_SYSTEM_MINIMIZEEND,
            std::process::id(),
        ),
    ]
    .map(|(first, last, pid)| unsafe {
        SetWinEventHook(
            first,
            last,
            null_mut(),
            Some(foreground_changed),
            pid,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    });
    let failed = hooks.iter().any(|hook| hook.is_null());
    FOREGROUND.with(|state| {
        *state.borrow_mut() = Some((
            app.clone(),
            hooks.into_iter().filter(|hook| !hook.is_null()).collect(),
        ))
    });
    if failed {
        let app = app.clone();
        app.state::<Desktop>()
            .engine
            .log_message("悬浮球无法监听部分系统窗口事件，将定期复核前台窗口。");
        std::thread::spawn(move || {
            while !app.state::<Desktop>().exiting.load(Ordering::SeqCst) {
                let handle = app.clone();
                if app.run_on_main_thread(move || sync(&handle)).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(350));
            }
        });
    }
}

pub fn unwatch_foreground() {
    super::ball_drop_target::unregister("ball");
    if let Some((_, hooks)) = FOREGROUND.with(|state| state.borrow_mut().take()) {
        for hook in hooks {
            unsafe { UnhookWinEvent(hook) };
        }
    }
}

pub fn init(app: &AppHandle) -> tauri::Result<()> {
    WebviewWindowBuilder::new(
        app,
        "ticket-badge",
        WebviewUrl::App("ticket-badge.html".into()),
    )
    .title("工单值班")
    .inner_size(142., 28.)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .focusable(false)
    .visible(false)
    .build()?;
    let bubble = WebviewWindowBuilder::new(
        app,
        "ball-status",
        WebviewUrl::App("ball-status.html".into()),
    )
    .title("NAS诊断助手悬浮球状态")
    .inner_size(288., 64.)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .skip_taskbar(true)
    .always_on_top(true)
    .resizable(false)
    .visible(false)
    .focused(false)
    .focusable(false)
    .disable_drag_drop_handler()
    .build()?;
    bubble.set_ignore_cursor_events(true)?;
    let ball = WebviewWindowBuilder::new(app, "ball", WebviewUrl::App("ball.html".into()))
        .title("NAS诊断助手悬浮球")
        .inner_size(SIZE, SIZE)
        .min_inner_size(SIZE, SIZE)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .resizable(false)
        .visible(false)
        .focused(false)
        .focusable(false)
        .build()?;
    // Win32 在窗口创建时仍可能套用系统最小宽度，等 Tauri 的尺寸约束生效后再校正。
    ball.set_size(LogicalSize::new(SIZE, SIZE))?;
    restore_position(app, &ball)?;
    super::ball_drop_target::register(&ball, "ball-file-drop");
    watch_foreground(app);
    Ok(())
}

fn handle(window: &WebviewWindow) -> HWND {
    window.hwnd().map_or(null_mut(), |hwnd| hwnd.0 as HWND)
}

pub(crate) fn foreground(app: &AppHandle) -> bool {
    let Some(main) = app.get_webview_window("main") else {
        return false;
    };
    let main = handle(&main);
    unsafe {
        if IsWindowVisible(main) == 0 || IsIconic(main) != 0 {
            return false;
        }
        let front = GetForegroundWindow();
        let root = GetAncestor(front, GA_ROOTOWNER);
        [front, root].into_iter().any(|hwnd| {
            let mut pid = 0;
            !hwnd.is_null() && {
                GetWindowThreadProcessId(hwnd, &mut pid);
                pid == std::process::id()
            }
        })
    }
}

// 球体和气泡都由 Win32 无激活显隐。Tao 的可见标志不会随原生调用同步。
fn set_visible_no_activate(window: &WebviewWindow, visible: bool) {
    let visibility = if visible {
        SWP_SHOWWINDOW
    } else {
        SWP_HIDEWINDOW
    };
    unsafe {
        SetWindowPos(
            handle(window),
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | visibility,
        );
    }
}

fn hide_status(app: &AppHandle) {
    if let Some(bubble) = app.get_webview_window("ball-status") {
        set_visible_no_activate(&bubble, false);
    }
}

pub fn sync(app: &AppHandle) {
    let Some(state) = app.try_state::<Desktop>() else {
        return;
    };
    let Some(ball) = app.get_webview_window("ball") else {
        return;
    };
    if state.ball_menu.load(Ordering::SeqCst) {
        return;
    }
    let duty = app.state::<crate::tickets::Tickets>().available();
    let front = foreground(app);
    if front {
        super::notifications::clear_alert(app);
    }
    let show = state.ball_enabled.load(Ordering::SeqCst)
        && !state.exiting.load(Ordering::SeqCst)
        && (!front || duty);
    sync_badge(
        app,
        &ball,
        show && duty && state.ball_origin.lock().unwrap().is_none(),
    );
    if show == ball.is_visible().unwrap_or(false) {
        return;
    }
    if show {
        set_visible_no_activate(&ball, true);
    } else {
        hide_status(app);
        set_visible_no_activate(&ball, false);
    }
    let _ = ball.emit("ball-visibility", show);
}

fn sync_badge(app: &AppHandle, ball: &WebviewWindow, show: bool) {
    let Some(badge) = app.get_webview_window("ticket-badge") else {
        return;
    };
    if show
        && let (Ok(position), Ok(Some(monitor))) = (ball.outer_position(), ball.current_monitor())
    {
        let scale = monitor.scale_factor();
        let work = monitor.work_area();
        let ball_size = (SIZE * scale).round() as i32;
        let badge_width = (142. * scale).round() as i32;
        let badge_height = (28. * scale).round() as i32;
        let left = work.position.x;
        let top = work.position.y;
        let right = left + work.size.width as i32;
        let bottom = top + work.size.height as i32;
        let x = (position.x + (ball_size - badge_width) / 2)
            .clamp(left, (right - badge_width).max(left));
        let below = position.y + ball_size + 2;
        let y = if below + badge_height <= bottom {
            below
        } else {
            (position.y - badge_height - 2).max(top)
        };
        let _ = badge.set_position(PhysicalPosition::new(x, y));
    }
    if badge.is_visible().unwrap_or(false) != show {
        set_visible_no_activate(&badge, show);
    }
}

#[derive(Deserialize, Serialize)]
struct WorkPosition {
    monitor: String,
    x: f64,
    y: f64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SavedPosition {
    Work(WorkPosition),
    Legacy((i32, i32)),
}

fn span(monitor: &Monitor) -> (i32, i32) {
    let work = monitor.work_area();
    let size = (SIZE * monitor.scale_factor()).round() as i32;
    (
        (work.size.width as i32 - size).max(0),
        (work.size.height as i32 - size).max(0),
    )
}

fn restore_position(app: &AppHandle, ball: &WebviewWindow) -> tauri::Result<()> {
    let path = app.state::<Desktop>().data.join("floating-position.json");
    let saved: Option<SavedPosition> = paths::without_links(&path)
        .ok()
        .and_then(|()| std::fs::read(&path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    if let Some(SavedPosition::Legacy((x, y))) = saved
        && ball.available_monitors()?.iter().any(|monitor| {
            let anchor = monitor.work_area().position;
            let (width, height) = span(monitor);
            x >= anchor.x && x <= anchor.x + width && y >= anchor.y && y <= anchor.y + height
        })
    {
        return ball.set_position(PhysicalPosition::new(x, y));
    }
    if let Some(SavedPosition::Work(saved)) = saved
        && let Some(monitor) = ball
            .available_monitors()?
            .into_iter()
            .find(|monitor| monitor.name() == Some(&saved.monitor))
    {
        let origin = monitor.work_area().position;
        let (width, height) = span(&monitor);
        return ball.set_position(PhysicalPosition::new(
            origin.x + (f64::from(width) * saved.x.clamp(0., 1.)).round() as i32,
            origin.y + (f64::from(height) * saved.y.clamp(0., 1.)).round() as i32,
        ));
    }
    if let Some(monitor) = ball.primary_monitor()? {
        let origin = monitor.work_area().position;
        let (width, height) = span(&monitor);
        let margin = (16. * monitor.scale_factor()).round() as i32;
        ball.set_position(PhysicalPosition::new(
            origin.x + (width - margin).max(0),
            origin.y + height / 2,
        ))?;
    }
    Ok(())
}

fn move_ball(
    ball: &WebviewWindow,
    origin: PhysicalPosition<i32>,
    delta: (i32, i32),
) -> tauri::Result<()> {
    let x = origin.x.saturating_add(delta.0);
    let y = origin.y.saturating_add(delta.1);
    let half = SIZE * ball.scale_factor()? / 2.;
    if let Some(monitor) = ball
        .monitor_from_point(f64::from(x) + half, f64::from(y) + half)?
        .or(ball.current_monitor()?)
    {
        let anchor = monitor.work_area().position;
        let (width, height) = span(&monitor);
        return ball.set_position(PhysicalPosition::new(
            x.clamp(anchor.x, anchor.x + width),
            y.clamp(anchor.y, anchor.y + height),
        ));
    }
    Ok(())
}

fn save_position(app: &AppHandle, ball: &WebviewWindow) -> Result<(), String> {
    let pos = ball.outer_position().map_err(|e| e.to_string())?;
    let Some(monitor) = ball.current_monitor().map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let anchor = monitor.work_area().position;
    let (width, height) = span(&monitor);
    let position = WorkPosition {
        monitor: monitor.name().cloned().unwrap_or_default(),
        x: (f64::from(pos.x - anchor.x) / f64::from(width.max(1))).clamp(0., 1.),
        y: (f64::from(pos.y - anchor.y) / f64::from(height.max(1))).clamp(0., 1.),
    };
    let data = &app.state::<Desktop>().data;
    let path = data.join("floating-position.json");
    paths::without_links(data)?;
    match std::fs::symlink_metadata(&path) {
        Ok(_) => paths::without_links(&path)?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("无法读取悬浮球位置文件：{err}")),
    }
    let mut pending = tempfile::NamedTempFile::new_in(data).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut pending, &position).map_err(|e| e.to_string())?;
    pending.flush().map_err(|e| e.to_string())?;
    pending.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn ball_action(
    app: AppHandle,
    window: WebviewWindow,
    action: String,
    delta: Option<(i32, i32)>,
) -> Result<(), String> {
    if window.label() != "ball" {
        return Err("仅悬浮球可使用此操作。".into());
    }
    let state = app.state::<Desktop>();
    match action.as_str() {
        "show" => {
            hide_status(&app);
            show_main(&app);
        }
        "drag-start" => {
            sync_badge(&app, &window, false);
            hide_status(&app);
            *state.ball_origin.lock().unwrap() =
                Some(window.outer_position().map_err(|e| e.to_string())?);
        }
        "drag-move" => {
            let origin = *state.ball_origin.lock().unwrap();
            if let (Some(origin), Some(delta)) = (origin, delta) {
                move_ball(&window, origin, delta).map_err(|e| format!("无法移动悬浮球：{e}"))?;
            }
        }
        "drag-end" | "drag-cancel" => {
            let origin = state.ball_origin.lock().unwrap().take();
            if let Some(origin) = origin {
                if action == "drag-end" {
                    save_position(&app, &window).map_err(|e| format!("无法保存悬浮球位置：{e}"))?;
                } else {
                    window
                        .set_position(origin)
                        .map_err(|e| format!("无法恢复悬浮球位置：{e}"))?;
                }
            }
        }
        "menu" => {
            if state.ball_menu.swap(true, Ordering::SeqCst) {
                return Ok(());
            }
            hide_status(&app);
            sync_badge(&app, &window, false);
            let result = (|| {
                let menu = Menu::with_items(
                    &app,
                    &[
                        &item(&app, "cloud-open", "云端日志")?,
                        &item(&app, "show-main", "打开主窗口")?,
                        &item(&app, "ball-disable", "关闭悬浮球")?,
                    ],
                )?;
                window.popup_menu(&menu)
            })();
            state.ball_menu.store(false, Ordering::SeqCst);
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || sync(&handle));
            result.map_err(|e| format!("无法打开悬浮球菜单：{e}"))?;
        }
        _ => return Err("未知悬浮球操作。".into()),
    }
    Ok(())
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    lines: Vec<String>,
    text_width: f64,
    warning: bool,
    filename: Option<String>,
}

#[tauri::command]
pub async fn ball_status(
    app: AppHandle,
    window: WebviewWindow,
    status: Option<Status>,
) -> Result<(), String> {
    if !matches!(window.label(), "ball" | "ticket-badge") {
        return Err("仅悬浮球或工单标记可使用此操作。".into());
    }
    let Some(window) = app.get_webview_window("ball") else {
        return Ok(());
    };
    let state = app.state::<Desktop>();
    let Some(bubble) = app.get_webview_window("ball-status") else {
        return Ok(());
    };
    let Some(status) = status.filter(|_| {
        !state.ball_menu.load(Ordering::SeqCst)
            && state.ball_origin.lock().unwrap().is_none()
            && window.is_visible().unwrap_or(false)
    }) else {
        hide_status(&app);
        return Ok(());
    };
    let Some(monitor) = window.current_monitor().map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let pos = window.outer_position().map_err(|e| e.to_string())?;
    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    let (left, top) = (work.position.x, work.position.y);
    let (right, bottom) = (left + work.size.width as i32, top + work.size.height as i32);
    let size = (SIZE * scale).round() as i32;
    // 以 WinUI 的气泡外框计量，38 DIP 包含箭头、外缘和正文内边距。
    let gap = (8. * scale).ceil() as i32;
    let left_space = (pos.x - left - 2 * gap).max(0);
    let right_space = (right - pos.x - size - 2 * gap).max(0);
    let on_left = left_space >= right_space;
    let logical_width = (status.text_width + 38.).clamp(160., 288.);
    let width = ((logical_width * scale).ceil() as i32).min(left_space.max(right_space));
    let height = ((32. + 20. * status.lines.len().clamp(1, 4) as f64) * scale).ceil() as i32;
    if width < (64. * scale) as i32 || height > bottom - top - 2 * gap {
        hide_status(&app);
        return Ok(());
    }
    let x = if on_left {
        pos.x - width - gap
    } else {
        pos.x + size + gap
    };
    let y = (pos.y + (size - height) / 2).clamp(top + gap, bottom - gap - height);
    let tail_y =
        (f64::from(pos.y - y) / scale + SIZE / 2.).clamp(22., f64::from(height) / scale - 22.);
    bubble
        .set_size(PhysicalSize::new(width as u32, height as u32))
        .map_err(|e| e.to_string())?;
    bubble
        .set_position(PhysicalPosition::new(x, y))
        .map_err(|e| e.to_string())?;
    bubble
        .emit(
            "ball-status",
            serde_json::json!({ "status": status, "tailOnRight": on_left, "tailY": tail_y }),
        )
        .map_err(|e| e.to_string())?;
    set_visible_no_activate(&bubble, true);
    Ok(())
}

#[tauri::command]
pub fn ball_operation_error(app: AppHandle, message: String) {
    app.state::<Desktop>().engine.log_message(&message);
    super::notifications::info(&app, "悬浮球操作未完成", &message);
}

#[tauri::command]
pub async fn ball_drop(
    app: AppHandle,
    window: WebviewWindow,
    inputs: Vec<String>,
    commit: bool,
) -> Result<Vec<String>, String> {
    if window.label() != "ball" {
        return Err("仅悬浮球可使用此操作。".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        if update::waiting_for_install(&app) {
            return Err("正在准备更新，请取消更新后再添加任务。".into());
        }
        if inputs.is_empty() {
            return Err("请拖入日志包或已解压日志目录。".into());
        }
        let state = app.state::<Desktop>();
        if state.exiting.load(Ordering::SeqCst) {
            return Err("正在退出，请重新打开后再试。".into());
        }
        if commit {
            return state.engine.enqueue_background(&inputs);
        }
        for input in inputs {
            let path = paths::local_path(&input)?;
            if !(path.is_dir() || path.is_file() && analyzer::is_archive(&path)) {
                return Err("请选择 TGZ、TGZ.TEMP、TAR.GZ 或已解压日志目录。".into());
            }
        }
        Ok(Vec::new())
    })
    .await
    .map_err(|e| format!("悬浮球无法检查拖入内容：{e}"))?
}
