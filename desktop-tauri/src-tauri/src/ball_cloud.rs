use super::{
    Bounds, Desktop, DutyOverlay, handle, place_overlay, set_visible_no_activate, window_bounds,
};
use crate::window_appearance;
use serde_json::json;
use std::{
    sync::{Mutex, atomic::Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows_sys::Win32::{
    Foundation::POINT,
    UI::WindowsAndMessaging::{
        GetCursorPos, HWND_TOPMOST, IsWindowVisible, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW, SetWindowPos,
    },
};

const BUTTON: &str = "ball-cloud";
const EFFECT: &str = "ball-cloud-effect";
const BUTTON_WIDTH: f64 = 44.;
const BUTTON_HEIGHT: f64 = 36.;
const DUTY: [&str; 2] = ["ticket-badge", "ticket-roster"];

#[derive(Default)]
struct Shortcut {
    prepared: bool,
    requested: bool,
    leave_revision: u64,
}

pub(super) fn init(app: &AppHandle) {
    app.manage(Mutex::new(Shortcut::default()));
}

pub(super) fn prepare(app: &AppHandle) {
    let state = app.state::<Mutex<Shortcut>>();
    let mut state = state.lock().unwrap();
    if state.prepared {
        return;
    }
    state.prepared = true;
    drop(state);
    let ui = app.clone();
    // 球体首次显示后再准备 WebView，避免主窗口冷启动等待快捷层。
    let _ = app.run_on_main_thread(move || {
        let build = |label: &str| {
            WebviewWindowBuilder::new(&ui, label, WebviewUrl::App(format!("{label}.html").into()))
                .title(if label == BUTTON {
                    "云端日志"
                } else {
                    "云端日志悬停动效"
                })
                .inner_size(BUTTON_WIDTH, BUTTON_HEIGHT)
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .skip_taskbar(true)
                .always_on_top(true)
                .resizable(false)
                .focusable(false)
                .focused(false)
                .visible(false)
                .disable_drag_drop_handler()
                .build()
        };
        if let Err(error) =
            build(BUTTON).and_then(|_| build(EFFECT)?.set_ignore_cursor_events(true))
        {
            ui.state::<Desktop>().engine.log_message(&format!(
                "悬浮球云端快捷入口无法初始化，可从右键菜单打开云端日志：{error}"
            ));
        }
    });
}

fn visible_bounds(app: &AppHandle, label: &str) -> Option<Bounds> {
    let window = app.get_webview_window(label)?;
    (unsafe { IsWindowVisible(handle(&window)) } != 0)
        .then(|| window_bounds(&window))
        .flatten()
}

fn cursor_inside(bounds: Bounds, round: bool) -> bool {
    let mut cursor = POINT::default();
    if unsafe { GetCursorPos(&mut cursor) } == 0 {
        return false;
    }
    let x = cursor.x - bounds.x;
    let y = cursor.y - bounds.y;
    if round {
        let x = f64::from(x) / f64::from(bounds.width) - 0.5;
        let y = f64::from(y) / f64::from(bounds.height) - 0.5;
        x * x + y * y <= 0.25
    } else {
        (0..bounds.width).contains(&x) && (0..bounds.height).contains(&y)
    }
}

fn overlaps(a: Bounds, b: Bounds) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

fn position(ball: Bounds, work: Bounds, scale: f64, occupied: &[Bounds]) -> Option<Bounds> {
    let width = (BUTTON_WIDTH * scale).round() as i32;
    let height = (BUTTON_HEIGHT * scale).round() as i32;
    let gap = (4. * scale).round() as i32;
    let center_x = ball.x + (ball.width - width) / 2;
    let center_y = ball.y + (ball.height - height) / 2;
    let left = (ball.x - gap - width, center_y);
    let right = (ball.x + ball.width + gap, center_y);
    let sides = if ball.x - work.x >= work.x + work.width - ball.x - ball.width {
        [left, right]
    } else {
        [right, left]
    };
    [
        (center_x, ball.y - gap - height),
        (center_x, ball.y + ball.height + gap),
        sides[0],
        sides[1],
    ]
    .into_iter()
    .map(|(x, y)| Bounds {
        x,
        y,
        width,
        height,
    })
    .find(|&bounds| {
        bounds.x >= work.x
            && bounds.y >= work.y
            && bounds.x + width <= work.x + work.width
            && bounds.y + height <= work.y + work.height
            && !occupied.iter().any(|&other| overlaps(bounds, other))
    })
}

fn show(app: &AppHandle) {
    if show_button(app)
        && app
            .get_webview_window(EFFECT)
            .is_some_and(|window| window_appearance::ready(&window))
        && let Some(ball) = app.get_webview_window("ball")
    {
        let _ = ball.emit("ball-cloud-motion", json!({"kind": "request"}));
    }
}

fn show_button(app: &AppHandle) -> bool {
    let (Some(ball), Some(button), Some(bounds)) = (
        app.get_webview_window("ball"),
        app.get_webview_window(BUTTON),
        visible_bounds(app, "ball"),
    ) else {
        return false;
    };
    let state = app.state::<Desktop>();
    if !window_appearance::ready(&button)
        || !cursor_inside(bounds, true)
        || state.exiting.load(Ordering::SeqCst)
        || state.ball_menu.load(Ordering::SeqCst)
        || state.ball_origin.lock().unwrap().is_some()
        || app
            .state::<Mutex<DutyOverlay>>()
            .lock()
            .unwrap()
            .drop_inside
    {
        return false;
    }
    if visible_bounds(app, BUTTON).is_some() {
        return true;
    }
    let Ok(Some(monitor)) = ball.current_monitor() else {
        return false;
    };
    let area = monitor.work_area();
    let work = Bounds {
        x: area.position.x,
        y: area.position.y,
        width: area.size.width as i32,
        height: area.size.height as i32,
    };
    let occupied: Vec<_> = DUTY
        .iter()
        .filter_map(|label| visible_bounds(app, label))
        .collect();
    if let Some(bounds) = position(bounds, work, monitor.scale_factor(), &occupied) {
        place_overlay(&button, bounds);
        set_visible_no_activate(&button, true);
        return true;
    }
    false
}

pub(crate) fn ready(app: &AppHandle) {
    if app.state::<Mutex<Shortcut>>().lock().unwrap().requested {
        show(app);
    }
}

pub(super) fn avoid_duty(app: &AppHandle) {
    if let Some(bounds) = visible_bounds(app, BUTTON)
        && DUTY
            .iter()
            .filter_map(|label| visible_bounds(app, label))
            .any(|other| overlaps(bounds, other))
    {
        hide(app);
        show(app);
    }
}

pub(super) fn hide(app: &AppHandle) {
    let state = app.state::<Mutex<Shortcut>>();
    let mut state = state.lock().unwrap();
    state.requested = false;
    state.leave_revision += 1;
    drop(state);
    clear_motion(app, true);
    for label in [EFFECT, BUTTON] {
        if let Some(window) = app.get_webview_window(label)
            && unsafe { IsWindowVisible(handle(&window)) } != 0
        {
            set_visible_no_activate(&window, false);
        }
    }
}

fn leave(app: &AppHandle) {
    let state = app.state::<Mutex<Shortcut>>();
    let revision = {
        let mut state = state.lock().unwrap();
        state.requested = false;
        state.leave_revision += 1;
        state.leave_revision
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // 指针从球体移往云朵时会短暂穿过两个窗口的透明间隙。
        tokio::time::sleep(Duration::from_millis(350)).await;
        let ui = app.clone();
        let _ = app.run_on_main_thread(move || {
            if ui.state::<Mutex<Shortcut>>().lock().unwrap().leave_revision == revision
                && !["ball", BUTTON]
                    .iter()
                    .filter_map(|label| visible_bounds(&ui, label))
                    .any(|bounds| cursor_inside(bounds, true))
            {
                hide(&ui);
            }
        });
    });
}

fn clock_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
        * 1000.
}

fn motion_event(app: &AppHandle, payload: serde_json::Value) {
    for label in ["ball", BUTTON, EFFECT] {
        if let Some(window) = app.get_webview_window(label) {
            let _ = window.emit("ball-cloud-motion", &payload);
        }
    }
}

fn clear_motion(app: &AppHandle, dismiss: bool) {
    if visible_bounds(app, EFFECT).is_some() {
        motion_event(app, json!({"kind": "clear", "dismiss": dismiss}));
    }
}

fn show_effect(app: &AppHandle, animate: bool) {
    let (Some(ball), Some(button), Some(effect), Some(button_window)) = (
        visible_bounds(app, "ball"),
        visible_bounds(app, BUTTON),
        app.get_webview_window(EFFECT),
        app.get_webview_window(BUTTON),
    ) else {
        return;
    };
    let hover_target = if animate { ball } else { button };
    if !window_appearance::ready(&effect) || !cursor_inside(hover_target, true) {
        return;
    }
    let Ok(Some(monitor)) = button_window.current_monitor() else {
        return;
    };
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let label_width = (70. * scale).round() as i32;
    let label_height = (24. * scale).round() as i32;
    let gap = (6. * scale).round() as i32;
    let label_y = button.y + (button.height - label_height) / 2;
    let label_x = button.x + (button.width - label_width) / 2;
    let occupied: Vec<_> = DUTY
        .iter()
        .filter_map(|label| visible_bounds(app, label))
        .collect();
    // 用同一鼠标穿透窗口显示说明文字，并在狭小位置避开球体、值班名单和光路。
    let label = [
        (button.x - gap - label_width, label_y),
        (button.x + button.width + gap, label_y),
        (label_x, button.y - gap - label_height),
        (label_x, button.y + button.height + gap),
    ]
    .into_iter()
    .map(|(x, y)| Bounds {
        x,
        y,
        width: label_width,
        height: label_height,
    })
    .find(|&r| {
        r.x >= area.position.x
            && r.y >= area.position.y
            && r.x + r.width <= area.position.x + area.size.width as i32
            && r.y + r.height <= area.position.y + area.size.height as i32
            && !overlaps(r, ball)
            && !occupied.iter().any(|&other| overlaps(r, other))
    });
    let mut left = ball.x.min(button.x);
    let mut top = ball.y.min(button.y);
    let mut right = (ball.x + ball.width).max(button.x + button.width);
    let mut bottom = (ball.y + ball.height).max(button.y + button.height);
    if let Some(r) = label {
        left = left.min(r.x);
        top = top.min(r.y);
        right = right.max(r.x + r.width);
        bottom = bottom.max(r.y + r.height);
    }
    let (x, y, width, height) = (left, top, right - left, bottom - top);
    let point = |rect: Bounds| {
        [
            f64::from(rect.x - x) + f64::from(rect.width) / 2.,
            f64::from(rect.y - y) + f64::from(rect.height) / 2.,
        ]
    };
    place_overlay(
        &effect,
        Bounds {
            x,
            y,
            width,
            height,
        },
    );
    // 阶梯光片盖在球面上，保持鼠标穿透。两层共用物理坐标与开始时间。
    unsafe {
        SetWindowPos(
            handle(&effect),
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
    }
    let text = json!({"kind": "label", "position": label.filter(|_| !animate).map(|r| [
        f64::from(r.x - x) / f64::from(width), f64::from(r.y - y) / f64::from(height),
    ])});
    let _ = effect.emit("ball-cloud-motion", &text);
    if !animate {
        return;
    }
    let cloud_center = point(button);
    let ball_center = point(ball);
    let dx = ball_center[0] - cloud_center[0];
    let dy = ball_center[1] - cloud_center[1];
    let distance = dx.hypot(dy);
    motion_event(
        app,
        json!({
            "kind": "start",
            "start": clock_ms() + 16.,
            "from": [cloud_center[0] / f64::from(width), cloud_center[1] / f64::from(height)],
            "to": [ball_center[0] / f64::from(width), ball_center[1] / f64::from(height)],
            "direction": [dx / distance, dy / distance],
        }),
    );
}

#[tauri::command]
pub(crate) async fn ball_cloud_action(window: WebviewWindow, action: String) -> Result<(), String> {
    let permitted = match window.label() {
        "ball" => matches!(
            action.as_str(),
            "show" | "leave" | "hide" | "animate" | "clear-motion"
        ),
        BUTTON => matches!(action.as_str(), "enter" | "leave" | "open" | "clear-motion"),
        _ => false,
    };
    if !permitted {
        return Err("请从悬浮球打开云端日志快捷入口。".into());
    }
    let app = window.app_handle().clone();
    let ui = app.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let mut open = false;
        match action.as_str() {
            "show" => {
                ui.state::<Mutex<Shortcut>>().lock().unwrap().requested = true;
                show(&ui);
            }
            "hide" => hide(&ui),
            "leave" => {
                clear_motion(&ui, window.label() == BUTTON);
                leave(&ui);
            }
            "enter" => {
                if visible_bounds(&ui, BUTTON).is_some_and(|bounds| cursor_inside(bounds, true)) {
                    show_effect(&ui, false);
                }
            }
            "animate" => show_effect(&ui, true),
            "clear-motion" => clear_motion(&ui, false),
            "open" => {
                open = visible_bounds(&ui, BUTTON).is_some();
                if open {
                    hide(&ui);
                }
            }
            _ => unreachable!(),
        }
        let _ = tx.send(open);
    })
    .map_err(|error| error.to_string())?;
    if rx.await.map_err(|error| error.to_string())? {
        crate::cloud::open_cloud(app, None).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_flips_at_work_area_and_avoids_duty_overlay() {
        for scale in [1., 1.25] {
            let work = Bounds {
                x: -800,
                y: -40,
                width: 800,
                height: 560,
            };
            let size = (64. * scale) as i32;
            let ball = Bounds {
                x: work.x,
                y: work.y + 100,
                width: size,
                height: size,
            };
            let above = position(ball, work, scale, &[]).unwrap();
            assert_eq!(above.y + above.height + (4. * scale) as i32, ball.y);
            assert_eq!(above.width, (44. * scale).round() as i32);
            assert_eq!(above.height, (36. * scale).round() as i32);
            let top = Bounds { y: work.y, ..ball };
            let below = position(top, work, scale, &[]).unwrap();
            assert_eq!(below.y, top.y + size + (4. * scale) as i32);
            let sideways = position(top, work, scale, &[below]).unwrap();
            assert_eq!(sideways.x, top.x + size + (4. * scale) as i32);
            assert!(position(top, work, scale, &[work]).is_none());
        }
    }
}
