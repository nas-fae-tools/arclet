use super::{
    Bounds, DutyOverlay, handle, hide_status, overlay, place_overlay, set_visible_no_activate,
    sync, window_bounds,
};
use crate::{Desktop, window_appearance};
use serde_json::json;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

pub(crate) const LABEL: &str = "ball-assistant";

struct Panel {
    page: Option<&'static str>,
    pinned: bool,
    height: f64,
}

pub(super) fn init(app: &AppHandle) {
    app.manage(Mutex::new(Panel {
        page: None,
        pinned: false,
        height: 190.,
    }));
}

pub(super) fn is_open(app: &AppHandle) -> bool {
    app.state::<Mutex<Panel>>().lock().unwrap().page.is_some()
}

pub(super) fn is_duty(app: &AppHandle) -> bool {
    app.state::<Mutex<Panel>>().lock().unwrap().page == Some("duty")
}

fn tell_ball(app: &AppHandle, open: bool) {
    let _ = app.emit_to("ball", "assistant-visibility", open);
}

pub(super) fn close(app: &AppHandle) {
    let state = app.state::<Mutex<Panel>>();
    let changed = {
        let mut state = state.lock().unwrap();
        state.pinned = false;
        state.page.take().is_some()
    };
    if changed && let Some(panel) = app.get_webview_window(LABEL) {
        set_visible_no_activate(&panel, false);
        let _ = panel.emit("assistant-page", serde_json::Value::Null);
    }
    if changed {
        tell_ball(app, false);
    }
}

pub(super) fn toggle_on_ui(app: &AppHandle) -> Result<(), String> {
    let ui = app.clone();
    app.run_on_main_thread(move || {
        if !ui
            .get_webview_window("ball")
            .is_some_and(|ball| ball.is_visible().unwrap_or(false))
        {
            return;
        }
        let state = ui.state::<Mutex<Panel>>();
        let same = {
            let mut state = state.lock().unwrap();
            if state.page.is_some() {
                true
            } else {
                state.page = Some("duty");
                false
            }
        };
        if same {
            close(&ui);
        } else if overlay(&ui, LABEL).is_some() {
            hide_status(&ui);
            super::cloud_shortcut::hide(&ui);
            tell_ball(&ui, true);
            ready(&ui, true);
        } else {
            close(&ui);
        }
        sync(&ui);
    })
    .map_err(|error| format!("无法打开小弧助手：{error}"))
}

pub(crate) fn ready(app: &AppHandle, focus: bool) {
    let (page, pinned, height) = {
        let state = app.state::<Mutex<Panel>>();
        let state = state.lock().unwrap();
        (state.page, state.pinned, state.height)
    };
    let Some(page) = page else { return };
    let (Some(ball), Some(panel)) = (
        app.get_webview_window("ball"),
        app.get_webview_window(LABEL),
    ) else {
        return;
    };
    if !window_appearance::ready(&panel) {
        return;
    }
    let desktop = app.state::<Desktop>();
    if desktop.ball_origin.lock().unwrap().is_some()
        || app
            .state::<Mutex<DutyOverlay>>()
            .lock()
            .unwrap()
            .drop_inside
        || desktop.ball_menu.load(std::sync::atomic::Ordering::SeqCst)
    {
        set_visible_no_activate(&panel, false);
        return;
    }
    let (Some(anchor), Ok(Some(monitor))) = (window_bounds(&ball), ball.current_monitor()) else {
        return;
    };
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let gap = (6. * scale).ceil() as i32;
    let work = Bounds {
        x: area.position.x,
        y: area.position.y,
        width: area.size.width as i32,
        height: area.size.height as i32,
    };
    let width = ((324. * scale).round() as i32).min((work.width - 2 * gap).max(1));
    let height = ((height * scale).ceil() as i32).min((work.height - 2 * gap).max(1));
    let right = work.x + work.width - gap;
    let bottom = work.y + work.height - gap;
    let x = (anchor.x + anchor.width - width)
        .clamp(work.x + gap, right.max(work.x + gap + width) - width);
    let y = if anchor.y - gap - height >= work.y + gap {
        anchor.y - gap - height
    } else {
        (anchor.y + anchor.height + gap)
            .clamp(work.y + gap, bottom.max(work.y + gap + height) - height)
    };
    place_overlay(
        &panel,
        Bounds {
            x,
            y,
            width,
            height,
        },
    );
    if focus || !panel.is_visible().unwrap_or(false) {
        let _ = panel.emit("assistant-page", json!({"page": page, "pinned": pinned}));
    }
    set_visible_no_activate(&panel, true);
    if focus {
        let _ = panel.set_focus();
    }
}

pub(super) fn interrupt(app: &AppHandle) {
    if !app.state::<Mutex<Panel>>().lock().unwrap().pinned {
        close(app);
    } else if let Some(panel) = app.get_webview_window(LABEL) {
        set_visible_no_activate(&panel, false);
    }
}

#[tauri::command]
pub async fn assistant_action(
    window: WebviewWindow,
    action: String,
    height: Option<f64>,
) -> Result<(), String> {
    if window.label() != LABEL {
        return Err("请在小弧助手面板中操作。".into());
    }
    let app = window.app_handle().clone();
    window
        .run_on_main_thread(move || {
            match action.as_str() {
                "ready" => ready(&app, true),
                "close" => close(&app),
                "blur" => {
                    let pinned = app.state::<Mutex<Panel>>().lock().unwrap().pinned;
                    let focused = app
                        .get_webview_window(LABEL)
                        .is_some_and(|panel| handle(&panel) == unsafe { GetForegroundWindow() });
                    if !pinned && !focused {
                        close(&app);
                    }
                }
                "measure" => {
                    if let Some(height) = height.filter(|value| value.is_finite()) {
                        app.state::<Mutex<Panel>>().lock().unwrap().height =
                            height.clamp(90., 342.);
                        ready(&app, false);
                    }
                }
                "pin" => {
                    let state = app.state::<Mutex<Panel>>();
                    {
                        let mut state = state.lock().unwrap();
                        if state.page.is_none() {
                            return;
                        }
                        state.pinned = !state.pinned;
                    }
                    ready(&app, true);
                }
                _ => return,
            }
            if action != "measure" && action != "ready" {
                sync(&app);
            }
        })
        .map_err(|error| format!("小弧助手操作失败：{error}"))
}
