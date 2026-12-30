use super::{
    Desktop,
    desktop::{item, show_main},
    update,
};
use nasdiag_tauri::{analyzer, paths};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    io::Write,
    ptr::null_mut,
    sync::{Mutex, atomic::Ordering},
    time::Duration,
};
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, Monitor, PhysicalPosition, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, menu::Menu,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::{
            EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART,
            GA_ROOTOWNER, GWL_STYLE, GetAncestor, GetCursorPos, GetForegroundWindow,
            GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
            STYLESTRUCT, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
            SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowLongW, SetWindowPos, WINEVENT_OUTOFCONTEXT,
            WM_STYLECHANGING, WS_OVERLAPPEDWINDOW,
        },
    },
};

#[path = "ball_assistant.rs"]
pub(super) mod assistant;
#[path = "ball_cloud.rs"]
pub(super) mod cloud_shortcut;

const SIZE: f64 = 64.0;

#[derive(Default)]
struct DutyOverlay {
    hovered: bool,
    pinned: bool,
    drop_inside: bool,
    width: f64,
    people: usize,
}

impl DutyOverlay {
    fn toggle_pin(&mut self) {
        // 取消固定时鼠标仍在标记上，也要立即收起。
        self.pinned = !self.pinned;
        self.hovered = false;
    }

    fn expanded(&mut self, visible: bool) -> bool {
        // 拖动、菜单和窗口切换只结束预览，固定状态保留到本次运行结束。
        if !visible || self.drop_inside {
            self.hovered = false;
            return false;
        }
        self.hovered || self.pinned
    }
}

#[derive(Default)]
struct SyncGateState {
    depth: usize,
    pending: Option<AppHandle>,
}

impl SyncGateState {
    fn begin_defer(&mut self) {
        self.depth += 1;
    }

    fn try_enter<T>(&mut self, pending: impl FnOnce() -> T) -> Result<(), T> {
        if self.depth > 0 {
            Err(pending())
        } else {
            self.depth = 1;
            Ok(())
        }
    }

    fn end_scope<T>(depth: &mut usize, pending: &mut Option<T>) -> Option<T> {
        *depth = depth.saturating_sub(1);
        if *depth == 0 { pending.take() } else { None }
    }
}

// WebView2 创建窗口时会通过 GetMessageA 泵消息并同步派发 WinEvent/run_on_main_thread；
// 此时 tauri-runtime-wry 仍持有 web_context 互斥锁，重入 build() 会在同线程死锁。
// 仅在更新计数与待补跑句柄的瞬间持锁，严禁跨越任何窗口或 Tauri API。
static SYNC_GATE: Mutex<SyncGateState> = Mutex::new(SyncGateState {
    depth: 0,
    pending: None,
});

// 仅在同步建窗或 sync() 作用域内持有，通过 PhantomData<*const ()> 禁止跨 .await 持有以免长期冻结悬浮球同步。
pub(crate) struct SyncGuard(std::marker::PhantomData<*const ()>);

pub(crate) fn defer_sync() -> SyncGuard {
    SYNC_GATE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .begin_defer();
    SyncGuard(std::marker::PhantomData)
}

impl Drop for SyncGuard {
    fn drop(&mut self) {
        let pending = {
            let mut gate = SYNC_GATE.lock().unwrap_or_else(|error| error.into_inner());
            let gate = &mut *gate;
            SyncGateState::end_scope(&mut gate.depth, &mut gate.pending)
        };
        if let Some(app) = pending {
            // 在最外层建窗/同步完全退出后再通过主线程队列补跑，避免持有外层锁时重入。
            let _ = app.clone().run_on_main_thread(move || sync(&app));
        }
    }
}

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
    app.manage(Mutex::new(DutyOverlay::default()));
    assistant::init(app);
    cloud_shortcut::init(app);
    watch_foreground(app);
    if app.state::<Desktop>().ball_enabled.load(Ordering::SeqCst) {
        create_ball(app)?;
    }
    Ok(())
}

// 仅在 UI 线程注册和撤销 OLE 拖放，销毁窗口前先释放对应的原生句柄。
pub fn configure(app: &AppHandle) {
    let state = app.state::<Desktop>();
    if state.exiting.load(Ordering::SeqCst) {
        return;
    }
    if state.ball_enabled.load(Ordering::SeqCst) {
        if app.get_webview_window("ball").is_none()
            && let Err(error) = create_ball(app)
        {
            state
                .engine
                .log_message(&format!("无法创建悬浮球，请重新开启或重启程序：{error}"));
        }
    } else if app.get_webview_window("ball").is_some() && !state.ball_menu.load(Ordering::SeqCst) {
        super::ball_drop_target::unregister("ball");
        state.ball_origin.lock().unwrap().take();
        *app.state::<Mutex<DutyOverlay>>().lock().unwrap() = DutyOverlay::default();
        assistant::close(app);
        cloud_shortcut::hide(app);
        for label in [
            "ball-status",
            "ball-cloud-effect",
            "ball-cloud",
            "ticket-roster",
            "ticket-badge",
            assistant::LABEL,
            "ball",
        ] {
            if let Some(window) = app.get_webview_window(label) {
                set_visible_no_activate(&window, false);
                if let Err(error) = window.destroy() {
                    state
                        .engine
                        .log_message(&format!("释放悬浮球窗口 {label} 失败，请重启程序：{error}"));
                }
            }
        }
        return;
    }
    sync(app);
}

fn create_ball(app: &AppHandle) -> tauri::Result<()> {
    let _sync_guard = defer_sync();
    let ball = WebviewWindowBuilder::new(app, "ball", WebviewUrl::App("ball.html".into()))
        .title("小弧 · NAS诊断助手悬浮球")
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
    Ok(())
}

// Tao 切换鼠标穿透时会重新写入顶层窗口的标题栏和系统菜单样式。
// 在窗口所属线程拦截写入，避免操作气泡切为可点击时短暂绘制系统按钮。
unsafe extern "system" fn bubble_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if message == WM_STYLECHANGING && wparam as i32 == GWL_STYLE {
            (*(lparam as *mut STYLESTRUCT)).styleNew &= !WS_OVERLAPPEDWINDOW;
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

// 首次需要时创建，页面主题就绪后再按最新状态定位并显示。
fn overlay(app: &AppHandle, label: &str) -> Option<WebviewWindow> {
    if let Some(window) = app.get_webview_window(label) {
        return Some(window);
    }
    let state = app.state::<Desktop>();
    if !state.ball_enabled.load(Ordering::SeqCst) || state.exiting.load(Ordering::SeqCst) {
        return None;
    }
    let (title, width, height) = match label {
        "ball-status" => ("小弧状态", 288., 64.),
        assistant::LABEL => ("小弧助手", 324., 190.),
        "ticket-badge" => ("工单值班", 132., 23.),
        "ticket-roster" => ("当前值班 · NAS诊断助手", 192., 38.),
        "ball-cloud" => ("云端日志", 44., 36.),
        "ball-cloud-effect" => ("云端日志悬停动效", 44., 36.),
        _ => return None,
    };
    let mut builder =
        WebviewWindowBuilder::new(app, label, WebviewUrl::App(format!("{label}.html").into()))
            .title(title)
            .inner_size(width, height)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .focusable(label == assistant::LABEL)
            .focused(false)
            .visible(false);
    if label != "ticket-badge" {
        builder = builder.disable_drag_drop_handler();
    }
    let _sync_guard = defer_sync();
    let result = builder.build().and_then(|window| {
        if label == "ball-status" {
            let hwnd = handle(&window);
            unsafe {
                if SetWindowSubclass(hwnd, Some(bubble_proc), 1, 0) == 0 {
                    let error = std::io::Error::last_os_error();
                    let _ = window.destroy();
                    return Err(tauri::Error::Io(error));
                }
                let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                SetWindowLongW(hwnd, GWL_STYLE, (style & !WS_OVERLAPPEDWINDOW) as i32);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        if matches!(label, "ball-status" | "ball-cloud-effect")
            && let Err(error) = window.set_ignore_cursor_events(true)
        {
            let _ = window.destroy();
            return Err(error);
        }
        super::window_appearance::retire_hidden(&window);
        Ok(window)
    });
    match result {
        Ok(window) => Some(window),
        Err(error) => {
            state
                .engine
                .log_message(&format!("无法创建{title}窗口，请重试或重启程序：{error}"));
            None
        }
    }
}

fn handle(window: &WebviewWindow) -> HWND {
    window.hwnd().map_or(null_mut(), |hwnd| hwnd.0 as HWND)
}

pub(crate) fn update_visible(app: &AppHandle) -> bool {
    app.get_webview_window("ball")
        .is_some_and(|window| unsafe { IsWindowVisible(handle(&window)) != 0 })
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
        if app
            .get_webview_window(assistant::LABEL)
            .is_some_and(|window| handle(&window) == front)
        {
            return false;
        }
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
    if visible && !super::window_appearance::ready(window) {
        return;
    }
    if window.label() != "ball" && unsafe { IsWindowVisible(handle(window)) } != 0 && !visible {
        super::window_appearance::retire_hidden(window);
    }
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
    let entered = {
        let mut gate = SYNC_GATE.lock().unwrap_or_else(|error| error.into_inner());
        match gate.try_enter(|| app.clone()) {
            Ok(()) => true,
            Err(handle) => {
                gate.pending.get_or_insert(handle);
                false
            }
        }
    };
    if !entered {
        return;
    }
    let _sync_guard = SyncGuard(std::marker::PhantomData);
    let Some(state) = app.try_state::<Desktop>() else {
        return;
    };
    let front = foreground(app);
    if front {
        super::notifications::clear_alert(app);
    }
    let Some(ball) = app.get_webview_window("ball") else {
        return;
    };
    if state.ball_menu.load(Ordering::SeqCst) {
        return;
    }
    let duty = app.state::<crate::tickets::Tickets>().panel_available();
    let show = state.ball_enabled.load(Ordering::SeqCst)
        && !state.exiting.load(Ordering::SeqCst)
        && (!front || duty || assistant::is_open(app));
    // 创建 WebView 时可能重入窗口事件，避免在此期间持有拖动锁。
    let show_duty = show && duty && state.ball_origin.lock().unwrap().is_none();
    sync_badge(app, &ball, show_duty);
    if !show {
        assistant::close(app);
    }
    if !show {
        hide_status(app);
        cloud_shortcut::hide(app);
    }
    if show != ball.is_visible().unwrap_or(false) {
        set_visible_no_activate(&ball, show);
    }
    if show && super::window_appearance::ready(&ball) {
        cloud_shortcut::avoid_duty(app);
        assistant::ready(app, false);
    }
    let _ = ball.emit("ball-visibility", serde_json::json!({ "visible": show }));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bounds {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

fn status_layout(
    ball: Bounds,
    work: Bounds,
    scale: f64,
    width: i32,
    height: i32,
    occupied: &[Bounds],
) -> Option<(Bounds, bool)> {
    let margin = (8. * scale).ceil() as i32;
    let gap = (3. * scale).ceil() as i32;
    let ball_gap = scale.ceil() as i32;
    let top = work.y + margin;
    let bottom = work.y + work.height - margin;
    if height > bottom - top {
        return None;
    }
    let center = (ball.y + (ball.height - height) / 2).clamp(top, bottom - height);
    let mut best = None;
    // 气泡只擦到人数标记或云端入口时，优先小幅上下错开，而不是横向让出整块浮层。
    let rows = std::iter::once(center).chain(
        occupied
            .iter()
            .flat_map(|r| [r.y - height - gap, r.y + r.height + gap]),
    );
    for y in rows.filter(|y| *y >= top && *y <= bottom - height) {
        for on_left in [true, false] {
            let ball_edge = if on_left {
                ball.x - ball_gap
            } else {
                ball.x + ball.width + ball_gap
            };
            let mut edge = ball_edge;
            for r in occupied {
                if r.y < y + height + gap && r.y + r.height + gap > y {
                    edge = if on_left {
                        edge.min(r.x - gap)
                    } else {
                        edge.max(r.x + r.width + gap)
                    };
                }
            }
            let room = if on_left {
                edge - work.x - margin
            } else {
                work.x + work.width - margin - edge
            };
            let actual_width = width.min(room);
            if actual_width < ball.width {
                continue;
            }
            let shift = (y - center).abs();
            let distance = (edge - ball_edge).abs();
            let score = (width - actual_width, shift + distance, distance, -room);
            if best
                .as_ref()
                .is_none_or(|(previous, _, _)| score < *previous)
            {
                let x = if on_left { edge - actual_width } else { edge };
                best = Some((
                    score,
                    Bounds {
                        x,
                        y,
                        width: actual_width,
                        height,
                    },
                    on_left,
                ));
            }
        }
    }
    best.map(|(_, bounds, on_left)| (bounds, on_left))
}

fn duty_layout(
    ball: Bounds,
    work: Bounds,
    scale: f64,
    header_width: f64,
    people: usize,
) -> (Bounds, Option<Bounds>, bool) {
    let dip = |value: f64| (value * scale).ceil() as i32;
    let gap = dip(4.);
    let left = work.x + gap;
    let top = work.y + gap;
    let right = work.x + work.width - gap;
    let bottom = work.y + work.height - gap;
    let width = dip(header_width).min((right - left).max(1));
    let height = dip(23.).min((bottom - top).max(1));
    let row = dip(26.);
    let padding = dip(12.);
    let below = bottom - ball.y - ball.height;
    let above_space = ball.y - top;
    let above = below < height + gap + padding + 6 * row && above_space > below;
    let center =
        |width: i32| (ball.x + (ball.width - width) / 2).clamp(left, (right - width).max(left));
    let y = if above {
        ball.y - height
    } else {
        ball.y + ball.height
    };
    let badge = Bounds {
        x: center(width),
        y: y.clamp(top, (bottom - height).max(top)),
        width,
        height,
    };
    let room = if above { above_space } else { below };
    let rows = ((room - height - gap - padding) / row).max(0) as usize;
    let rows = rows.min(people.clamp(1, 6));
    let panel = (rows > 0).then(|| {
        let width = dip(192.).min((right - left).max(1));
        let height = padding + rows as i32 * row;
        let y = if above {
            badge.y - gap - height
        } else {
            badge.y + badge.height + gap
        };
        Bounds {
            x: center(width),
            y,
            width,
            height,
        }
    });
    (badge, panel, above)
}

fn window_bounds(window: &WebviewWindow) -> Option<Bounds> {
    let mut rect = RECT::default();
    (unsafe { GetWindowRect(handle(window), &mut rect) } != 0).then(|| Bounds {
        x: rect.left,
        y: rect.top,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
    })
}

fn place_overlay(window: &WebviewWindow, bounds: Bounds) {
    if window_bounds(window) != Some(bounds) {
        unsafe {
            SetWindowPos(
                handle(window),
                null_mut(),
                bounds.x,
                bounds.y,
                bounds.width,
                bounds.height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }
}

fn sync_badge(app: &AppHandle, ball: &WebviewWindow, show: bool) {
    let (expanded, pinned, drop_inside, width, people) = {
        let overlay = app.state::<Mutex<DutyOverlay>>();
        let mut overlay = overlay.lock().unwrap();
        (
            overlay.expanded(show && !assistant::is_open(app)),
            overlay.pinned,
            overlay.drop_inside,
            overlay.width,
            overlay.people,
        )
    };
    let badge = if show && !drop_inside {
        overlay(app, "ticket-badge")
    } else {
        app.get_webview_window("ticket-badge")
    };
    let mut roster = app.get_webview_window("ticket-roster");
    let mut show_panel = false;
    let mut show_badge = false;
    if let Some(badge) = &badge
        && show
        && !drop_inside
        && let (Some(ball_bounds), Ok(Some(monitor))) =
            (window_bounds(ball), ball.current_monitor())
    {
        let area = monitor.work_area();
        let work = Bounds {
            x: area.position.x,
            y: area.position.y,
            width: area.size.width as i32,
            height: area.size.height as i32,
        };
        let (header, panel, _) = duty_layout(
            ball_bounds,
            work,
            monitor.scale_factor(),
            width.max(72.),
            people,
        );
        place_overlay(badge, header);
        show_badge = true;
        let _ = badge.emit("ticket-roster-pinned", pinned);
        if let Some(panel) = panel.filter(|_| expanded) {
            roster = overlay(app, "ticket-roster");
            if let Some(window) = &roster {
                place_overlay(window, panel);
                show_panel = true;
            }
        }
    }
    for (window, show) in [(badge, show_badge), (roster, show_panel)] {
        if let Some(window) = window
            && window.is_visible().unwrap_or(false) != show
        {
            set_visible_no_activate(&window, show);
        }
    }
}

pub(super) fn roster_action(
    app: &AppHandle,
    caller: &WebviewWindow,
    action: &str,
    args: &serde_json::Value,
) -> Result<(), String> {
    let badge = caller.label() == "ticket-badge";
    if !badge && !(action == "roster_leave" && caller.label() == "ticket-roster") {
        return Err("请从悬浮球的工单标记查看名单。".into());
    }
    let handle = app.clone();
    if action == "roster_leave" {
        tauri::async_runtime::spawn(async move {
            // 标记和名单是两个无激活窗口，中间的空隙要允许鼠标自然经过。
            tokio::time::sleep(Duration::from_millis(220)).await;
            let ui = handle.clone();
            let _ = handle.run_on_main_thread(move || {
                let mut cursor = POINT::default();
                let inside = unsafe { GetCursorPos(&mut cursor) } != 0
                    && ["ticket-badge", "ticket-roster"].iter().any(|label| {
                        ui.get_webview_window(label).is_some_and(|window| {
                            window.is_visible().unwrap_or(false)
                                && window_bounds(&window).is_some_and(|bounds| {
                                    (bounds.x..bounds.x + bounds.width).contains(&cursor.x)
                                        && (bounds.y..bounds.y + bounds.height).contains(&cursor.y)
                                })
                        })
                    });
                if !inside {
                    ui.state::<Mutex<DutyOverlay>>().lock().unwrap().hovered = false;
                    sync(&ui);
                }
            });
        });
        return Ok(());
    }
    {
        let state = app.state::<Mutex<DutyOverlay>>();
        let mut overlay = state.lock().unwrap();
        match action {
            "roster_measure" => {
                overlay.width = args["width"].as_f64().unwrap_or(72.).clamp(72., 210.);
                overlay.people = args["people"].as_u64().unwrap_or(0).min(6) as usize;
            }
            "roster" => overlay.toggle_pin(),
            "roster_hover" => {
                overlay.hovered = true;
            }
            _ => return Err("未知的工单名单操作。".into()),
        }
    }
    app.run_on_main_thread(move || sync(&handle))
        .map_err(|error| error.to_string())
}

pub(super) fn drop_presence(app: &AppHandle, inside: bool) {
    let Some(overlay) = app.try_state::<Mutex<DutyOverlay>>() else {
        return;
    };
    overlay.lock().unwrap().drop_inside = inside;
    if inside {
        assistant::interrupt(app);
        hide_status(app);
        cloud_shortcut::hide(app);
    }
    sync(app);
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

#[derive(Clone)]
pub(super) struct Drag {
    origin: PhysicalPosition<i32>,
    monitor: Option<Monitor>,
}

impl Drag {
    fn move_to(&mut self, ball: &WebviewWindow, delta: (i32, i32)) -> tauri::Result<()> {
        let x = self.origin.x.saturating_add(delta.0);
        let y = self.origin.y.saturating_add(delta.1);
        // 缓存只在一次拖动内有效。中心点离开当前屏幕时重新查询工作区和 DPI。
        let scale = match &self.monitor {
            Some(monitor) => monitor.scale_factor(),
            None => ball.scale_factor()?,
        };
        let half = SIZE * scale / 2.;
        let (cx, cy) = (f64::from(x) + half, f64::from(y) + half);
        if !self.monitor.as_ref().is_some_and(|monitor| {
            let left = f64::from(monitor.position().x);
            let top = f64::from(monitor.position().y);
            (left..left + f64::from(monitor.size().width)).contains(&cx)
                && (top..top + f64::from(monitor.size().height)).contains(&cy)
        }) {
            self.monitor = match ball.monitor_from_point(cx, cy)? {
                Some(monitor) => Some(monitor),
                None => ball.current_monitor()?,
            };
        }
        if let Some(monitor) = &self.monitor {
            let anchor = monitor.work_area().position;
            let (width, height) = span(monitor);
            ball.set_position(PhysicalPosition::new(
                x.clamp(anchor.x, anchor.x + width),
                y.clamp(anchor.y, anchor.y + height),
            ))?;
        }
        Ok(())
    }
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
        "sync-status" => {
            let handle = app.clone();
            app.run_on_main_thread(move || sync(&handle))
                .map_err(|e| e.to_string())?;
        }
        "show" => {
            cloud_shortcut::hide(&app);
            if let Some(main) = app.get_webview_window("main") {
                let _ = main.emit("ball-restore-main", ());
            }
            show_main(&app);
        }
        "drag-start" => {
            assistant::interrupt(&app);
            cloud_shortcut::hide(&app);
            sync_badge(&app, &window, false);
            hide_status(&app);
            let drag = Drag {
                origin: window.outer_position().map_err(|e| e.to_string())?,
                monitor: window.current_monitor().ok().flatten(),
            };
            *state.ball_origin.lock().unwrap() = Some(drag);
        }
        "drag-move" => {
            // 设置位置可能触发窗口事件，不能跨 WebView 调用持有拖动锁。
            let drag = state.ball_origin.lock().unwrap().clone();
            if let (Some(mut drag), Some(delta)) = (drag, delta) {
                drag.move_to(&window, delta)
                    .map_err(|e| format!("无法移动悬浮球：{e}"))?;
                if let Some(active) = state.ball_origin.lock().unwrap().as_mut()
                    && active.origin == drag.origin
                {
                    active.monitor = drag.monitor;
                }
            }
        }
        "drag-end" | "drag-cancel" => {
            let drag = state.ball_origin.lock().unwrap().take();
            if let Some(drag) = drag {
                if action == "drag-end" {
                    save_position(&app, &window).map_err(|e| format!("无法保存悬浮球位置：{e}"))?;
                } else {
                    window
                        .set_position(drag.origin)
                        .map_err(|e| format!("无法恢复悬浮球位置：{e}"))?;
                }
            }
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || sync(&handle));
        }
        "menu" => {
            if state.ball_menu.swap(true, Ordering::SeqCst) {
                return Ok(());
            }
            hide_status(&app);
            assistant::interrupt(&app);
            cloud_shortcut::hide(&app);
            sync_badge(&app, &window, false);
            let result = (|| {
                let cloud = item(&app, "cloud-open", "云端日志")?;
                let main = item(&app, "show-main", "打开主窗口")?;
                let disable = item(&app, "ball-disable", "关闭悬浮球「小弧」")?;
                let menu = Menu::with_items(&app, &[&cloud])?;
                if let Some(id) = state.engine.latest_report_id() {
                    menu.append(&item(&app, &format!("ball-report-{id}"), "打开最近的报告")?)?;
                }
                menu.append(&main)?;
                let failures =
                    state.engine.failed_count() + app.state::<crate::cloud::Cloud>().failed_count();
                if failures > 0 {
                    menu.append(&item(
                        &app,
                        "ball-failures",
                        &format!("查看失败任务（{failures}）"),
                    )?)?;
                }
                menu.append(&tauri::menu::PredefinedMenuItem::separator(&app)?)?;
                let config = state.engine.configuration();
                let label = if config.monitor_enabled {
                    "暂停监控"
                } else {
                    "恢复监控"
                };
                let toggle = item(&app, "toggle-monitor", label)?;
                toggle.set_enabled(!config.watch_dirs.is_empty())?;
                menu.append(&toggle)?;
                menu.append(&item(&app, "show-settings", "设置")?)?;
                menu.append(&tauri::menu::PredefinedMenuItem::separator(&app)?)?;
                if let Some(version) = update::menu_version(&app) {
                    menu.append(&item(&app, "ball-update", &format!("查看更新 v{version}"))?)?;
                }
                menu.append(&disable)?;
                window.popup_menu(&menu)
            })();
            state.ball_menu.store(false, Ordering::SeqCst);
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || configure(&handle));
            result.map_err(|e| format!("无法打开悬浮球菜单：{e}"))?;
        }
        _ => return Err("未知悬浮球操作。".into()),
    }
    Ok(())
}

#[derive(Clone, Deserialize, Serialize)]
struct StatusLine {
    kind: String,
    parts: Vec<String>,
    dismiss: Option<StatusDismiss>,
    progress: Option<i32>,
}

#[derive(Clone, Deserialize, Serialize)]
struct StatusDismiss {
    label: String,
    keys: Vec<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    lines: Vec<StatusLine>,
    text_width: f64,
    reminder: String,
    action: Option<StatusAction>,
}

#[derive(Clone, Deserialize, Serialize)]
struct StatusAction {
    kind: String,
    id: String,
    title: String,
    detail: String,
    label: String,
    key: String,
    dismiss: Option<StatusDismiss>,
}

#[tauri::command]
pub async fn ball_ignored_failures(
    app: AppHandle,
    window: WebviewWindow,
    keys: Option<Vec<String>>,
) -> Result<Vec<String>, String> {
    if window.label() != "ball" {
        return Err("仅悬浮球可管理异常提醒。".into());
    }
    // 提醒偏好属于当前数据目录，独立启动的实例各自保存。
    let path = app
        .state::<Desktop>()
        .data
        .join("ball-ignored-failures.json");
    if let Some(keys) = keys {
        let bytes = serde_json::to_vec(&keys).map_err(|e| format!("无法保存忽略记录：{e}"))?;
        super::session_store::write(&path, &bytes)?;
        return Ok(keys);
    }
    match std::fs::symlink_metadata(&path) {
        Ok(_) => {
            paths::without_links(&path)?;
            let bytes = std::fs::read(&path).map_err(|e| format!("无法读取忽略记录：{e}"))?;
            serde_json::from_slice(&bytes).map_err(|e| format!("忽略记录格式无效：{e}"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("无法读取忽略记录：{e}")),
    }
}

#[tauri::command]
pub async fn ball_status(
    app: AppHandle,
    window: WebviewWindow,
    status: Option<Status>,
) -> Result<(), String> {
    if window.label() != "ball" {
        return Err("仅悬浮球可使用此操作。".into());
    }
    let Some(window) = app.get_webview_window("ball") else {
        return Ok(());
    };
    let state = app.state::<Desktop>();
    let Some(status) = status.filter(|_| {
        !state.ball_menu.load(Ordering::SeqCst)
            && !assistant::is_open(&app)
            && state.ball_origin.lock().unwrap().is_none()
            && !app
                .state::<Mutex<DutyOverlay>>()
                .lock()
                .unwrap()
                .drop_inside
            && window.is_visible().unwrap_or(false)
    }) else {
        hide_status(&app);
        return Ok(());
    };
    let Some(bubble) = app.get_webview_window("ball-status") else {
        let ui = app.clone();
        app.run_on_main_thread(move || {
            overlay(&ui, "ball-status");
        })
        .map_err(|e| e.to_string())?;
        return Ok(());
    };
    let Some(monitor) = window.current_monitor().map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let pos = window.outer_position().map_err(|e| e.to_string())?;
    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    let size = (SIZE * scale).round() as i32;
    // 与 ball.css 同步：上下各 4 DIP 外缘、9 DIP 内边距，正文每行 20 DIP。
    let height_dip = if status.action.is_some() {
        62.
    } else {
        let bar = if status.lines.iter().any(|line| line.progress.is_some()) {
            8.
        } else {
            0.
        };
        26. + bar + 20. * status.lines.len().clamp(1, 4) as f64
    };
    let height = (height_dip * scale).ceil() as i32;
    let occupied: Vec<_> = ["ticket-badge", "ticket-roster", "ball-cloud"]
        .into_iter()
        .filter_map(|label| app.get_webview_window(label))
        .filter(|window| window.is_visible().unwrap_or(false))
        .filter_map(|window| window_bounds(&window))
        .collect();
    let width = ((status.text_width + 42.).clamp(160., 320.) * scale).ceil() as i32;
    let Some((bounds, on_left)) = status_layout(
        Bounds {
            x: pos.x,
            y: pos.y,
            width: size,
            height: size,
        },
        Bounds {
            x: work.position.x,
            y: work.position.y,
            width: work.size.width as i32,
            height: work.size.height as i32,
        },
        scale,
        width,
        height,
        &occupied,
    ) else {
        hide_status(&app);
        return Ok(());
    };
    let tail_y = (f64::from(pos.y - bounds.y) / scale + SIZE / 2.)
        .clamp(22., f64::from(height) / scale - 22.);
    place_overlay(&bubble, bounds);
    // 普通状态和进度保持鼠标穿透，有按钮的气泡接收点击。
    let interactive =
        status.action.is_some() || status.lines.iter().any(|line| line.dismiss.is_some());
    bubble
        .set_ignore_cursor_events(!interactive)
        .map_err(|error| format!("无法切换小弧气泡的点击状态：{error}"))?;
    bubble
        .emit(
            "ball-status",
            serde_json::json!({ "status": status, "tailOnRight": on_left, "tailY": tail_y }),
        )
        .map_err(|e| e.to_string())?;
    set_visible_no_activate(&bubble, true);
    if let Some(action) = status.action.filter(|a| a.kind == "update") {
        update::mark_shown(&app, &action.id);
    }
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
            return crate::cloud::enqueue_inputs(&app, &inputs, true, None, None);
        }
        for input in inputs {
            let path = paths::local_path(&input)?;
            if !(path.is_dir()
                || path.is_file()
                    && (analyzer::is_archive(&path) || nasdiag_tauri::client_zip::is_xlog(&path)))
            {
                return Err("请选择 TGZ、TGZ.TEMP、TAR.GZ 或已解压日志目录。".into());
            }
        }
        Ok(Vec::new())
    })
    .await
    .map_err(|e| format!("悬浮球无法检查拖入内容：{e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_stays_close_when_it_brushes_the_duty_badge() {
        for scale in [1., 1.25, 1.5] {
            let px = |value: f64| (value * scale).ceil() as i32;
            let ball = Bounds {
                x: px(760.),
                y: px(64.),
                width: px(64.),
                height: px(64.),
            };
            let work = Bounds {
                x: 0,
                y: 0,
                width: px(850.),
                height: px(560.),
            };
            let badge = Bounds {
                x: px(710.),
                y: ball.y + ball.height,
                width: px(152.),
                height: px(23.),
            };
            let (bubble, on_left) =
                status_layout(ball, work, scale, px(288.), px(72.), &[badge]).unwrap();
            assert!(on_left);
            assert_eq!(bubble.width, px(288.));
            assert_eq!(ball.x - (bubble.x + bubble.width), px(1.));
            assert_eq!(badge.y - (bubble.y + bubble.height), px(3.));
        }
    }

    #[test]
    fn roster_pin_survives_temporary_hiding_and_unpins_under_pointer() {
        let mut overlay = DutyOverlay::default();
        assert!(!overlay.expanded(true));
        overlay.hovered = true;
        assert!(overlay.expanded(true));
        overlay.toggle_pin();
        assert!(overlay.expanded(true));
        assert!(!overlay.expanded(false));
        overlay.drop_inside = true;
        assert!(!overlay.expanded(true));
        overlay.drop_inside = false;
        assert!(overlay.expanded(true));
        overlay.hovered = true;
        overlay.toggle_pin();
        assert!(!overlay.expanded(true));
        overlay.hovered = true;
        assert!(overlay.expanded(true));
        assert!(!overlay.expanded(false));
        assert!(!overlay.expanded(true));
    }

    #[test]
    fn roster_opens_inward_without_shifting_header() {
        for scale in [1., 1.25] {
            let work = Bounds {
                x: -800,
                y: -40,
                width: 800,
                height: 560,
            };
            let size = (SIZE * scale) as i32;
            for (y, expected_above) in [(0, false), (415, true)] {
                let ball = Bounds {
                    x: -size - 2,
                    y,
                    width: size,
                    height: size,
                };
                let (badge, panel, above) = duty_layout(ball, work, scale, 90., 13);
                assert_eq!(above, expected_above);
                assert_eq!(badge, duty_layout(ball, work, scale, 90., 0).0);
                let panel = panel.unwrap();
                assert!(panel.x >= work.x && panel.x + panel.width <= work.x + work.width);
                assert!(panel.y >= work.y && panel.y + panel.height <= work.y + work.height);
                assert_eq!(
                    panel.height,
                    (12. * scale).ceil() as i32 + 6 * (26. * scale).ceil() as i32
                );
                assert!(if above {
                    panel.y + panel.height < badge.y
                } else {
                    panel.y > badge.y + badge.height
                });
            }
        }
    }

    #[test]
    fn sync_gate_defers_reentrant_calls_until_outermost_scope_ends() {
        let mut gate = SyncGateState::default();
        assert_eq!(gate.try_enter(|| "first"), Ok(()));
        assert_eq!(gate.depth, 1);

        // 模拟建窗期间 WinEvent 重入 ball::sync。
        gate.begin_defer();
        assert_eq!(gate.depth, 2);
        assert_eq!(gate.try_enter(|| "nested"), Err("nested"));

        let mut pending = Some("nested");
        assert_eq!(
            SyncGateState::end_scope(&mut gate.depth, &mut pending),
            None
        );
        assert_eq!(gate.depth, 1);
        assert_eq!(pending, Some("nested"));

        assert_eq!(
            SyncGateState::end_scope(&mut gate.depth, &mut pending),
            Some("nested")
        );
        assert_eq!(gate.depth, 0);
        assert_eq!(pending, None);
    }

    #[test]
    fn defer_sync_guard_resets_depth_on_drop_and_panic() {
        let _ = std::panic::catch_unwind(|| {
            let _outer = defer_sync();
            let _inner = defer_sync();
            panic!("simulated panic inside webview creation");
        });
        assert_eq!(
            SYNC_GATE
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .depth,
            0
        );
    }
}
