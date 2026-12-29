//! Windows 原生托盘由主窗口线程持有，通知、闪烁与右键菜单共享同一个图标。
use crate::{Desktop, ball, desktop};
use serde_json::Value;
use std::{cell::RefCell, path::Path, ptr::null_mut, time::Duration};
use tauri::{AppHandle, Emitter, Manager};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::{
        Power::{
            HPOWERNOTIFY, RegisterPowerSettingNotification, UnregisterPowerSettingNotification,
        },
        SystemServices::GUID_POWER_SAVING_STATUS,
    },
    UI::{
        Shell::{
            DefSubclassProc, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING,
            NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
            QUNS_ACCEPTS_NOTIFICATIONS, RemoveWindowSubclass, SHQueryUserNotificationState,
            SetWindowSubclass, Shell_NotifyIconW,
        },
        WindowsAndMessaging::*,
    },
};

const CALLBACK: u32 = WM_APP + 41;
const TRAY_ID: usize = 1;
const NORMAL: &[u8] = include_bytes!("../icons/icon.ico");
const ALERT: &[u8] = include_bytes!("../icons/alert.ico");

struct Tray {
    normal: HICON,
    alert: HICON,
    shell_ready: u32,
    power_notifications: HPOWERNOTIFY,
    alert_generation: u64,
    alerting: bool,
    menu_open: bool,
    update_notice: Option<String>,
}
thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

fn copy_wide(buffer: &mut [u16], text: &str) {
    let bytes = text.encode_utf16();
    let limit = buffer.len() - 1;
    for (slot, unit) in buffer.iter_mut().take(limit).zip(bytes) {
        *slot = unit;
    }
}

fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ID as u32,
        ..Default::default()
    }
}

fn apply_icon(hwnd: HWND, tray: &Tray, operation: u32) -> bool {
    let mut data = tray_data(hwnd);
    data.uFlags = NIF_TIP | NIF_ICON | NIF_MESSAGE;
    data.uCallbackMessage = CALLBACK;
    data.hIcon = if tray.alerting {
        tray.alert
    } else {
        tray.normal
    };
    copy_wide(&mut data.szTip, "NAS诊断助手");
    unsafe { Shell_NotifyIconW(operation, &data) != 0 }
}

fn load_icon(ico: &[u8]) -> HICON {
    let length = u32::from_le_bytes(ico[14..18].try_into().unwrap());
    let offset = u32::from_le_bytes(ico[18..22].try_into().unwrap()) as usize;
    let image = &ico[offset..offset + length as usize];
    unsafe { CreateIconFromResourceEx(image.as_ptr(), length, 1, 0x00030000, 16, 16, 0) }
}

fn main_hwnd(app: &AppHandle) -> HWND {
    app.get_webview_window("main")
        .and_then(|window| window.hwnd().ok())
        .map_or(null_mut(), |hwnd| hwnd.0 as HWND)
}

pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let hwnd = main_hwnd(app);
    let reference = Box::into_raw(Box::new(app.clone()));
    unsafe {
        if SetWindowSubclass(hwnd, Some(window_proc), TRAY_ID, reference as usize) == 0 {
            drop(Box::from_raw(reference));
            return Err(tauri::Error::Io(std::io::Error::last_os_error()));
        }
    }
    let tray = Tray {
        normal: load_icon(NORMAL),
        alert: load_icon(ALERT),
        shell_ready: unsafe { RegisterWindowMessageW(windows_sys::core::w!("TaskbarCreated")) },
        power_notifications: unsafe {
            RegisterPowerSettingNotification(
                hwnd,
                &GUID_POWER_SAVING_STATUS,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            )
        },
        alert_generation: 0,
        alerting: false,
        menu_open: false,
        update_notice: None,
    };
    if !apply_icon(hwnd, &tray, NIM_ADD) {
        app.state::<Desktop>()
            .engine
            .log_message("未能创建托盘图标，将在资源管理器重启后重试。");
    }
    TRAY.with(|state| *state.borrow_mut() = Some(tray));
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    reference: usize,
) -> LRESULT {
    if message == WM_NCDESTROY {
        TRAY.with(|state| {
            if let Some(tray) = state.borrow_mut().take() {
                unsafe {
                    Shell_NotifyIconW(NIM_DELETE, &tray_data(hwnd));
                    if tray.power_notifications != 0 {
                        UnregisterPowerSettingNotification(tray.power_notifications);
                    }
                    DestroyIcon(tray.alert);
                    DestroyIcon(tray.normal);
                }
            }
        });
        unsafe {
            RemoveWindowSubclass(hwnd, Some(window_proc), id);
            drop(Box::from_raw(reference as *mut AppHandle));
        }
    } else if matches!(
        message,
        WM_SETTINGCHANGE
            | WM_THEMECHANGED
            | WM_DWMCOMPOSITIONCHANGED
            | WM_POWERBROADCAST
            | WM_TIMECHANGE
    ) {
        let app = unsafe { &*(reference as *const AppHandle) };
        if message == WM_TIMECHANGE
            || (message == WM_POWERBROADCAST && w as u32 == PBT_APMRESUMEAUTOMATIC)
        {
            app.state::<crate::tickets::Tickets>().wake();
            crate::update::resume(app);
        }
        if message != WM_TIMECHANGE {
            let _ = app.emit("system-material-changed", ());
        }
    } else if message == CALLBACK {
        let app = unsafe { (&*(reference as *const AppHandle)).clone() };
        match l as u32 {
            WM_LBUTTONUP => desktop::show_main(&app),
            WM_RBUTTONUP => tray_menu(hwnd, &app),
            NIN_BALLOONUSERCLICK => {
                let sent = TRAY.with(|state| state.borrow_mut().as_mut()?.update_notice.take());
                if sent.is_some() && sent == crate::update::menu_version(&app) {
                    desktop::menu_event(&app, "ball-update");
                }
            }
            _ => {}
        }
        return 0;
    } else {
        TRAY.with(|state| {
            if let Some(tray) = state.borrow().as_ref()
                && message == tray.shell_ready
            {
                apply_icon(hwnd, tray, NIM_ADD);
            }
        });
    }
    unsafe { DefSubclassProc(hwnd, message, w, l) }
}

fn tray_menu(hwnd: HWND, app: &AppHandle) {
    if !TRAY.with(|state| {
        state.borrow_mut().as_mut().is_some_and(|tray| {
            let was_open = tray.menu_open;
            tray.menu_open = true;
            !was_open
        })
    }) {
        return;
    }
    let config = app.state::<Desktop>().engine.configuration();
    let toggle = if config.monitor_enabled {
        windows_sys::core::w!("暂停监控")
    } else {
        windows_sys::core::w!("恢复监控")
    };
    let flags = if config.watch_dirs.is_empty() {
        MF_STRING | MF_GRAYED
    } else {
        MF_STRING
    };
    let command = unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, 1, windows_sys::core::w!("打开主窗口"));
        AppendMenuW(menu, MF_STRING, 2, windows_sys::core::w!("设置…"));
        AppendMenuW(menu, flags, 3, toggle);
        if let Some(version) = crate::update::menu_version(app) {
            let label: Vec<u16> = format!("查看更新 v{version}")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            AppendMenuW(menu, MF_STRING, 5, label.as_ptr());
        }
        AppendMenuW(menu, MF_STRING, 4, windows_sys::core::w!("退出程序"));
        let mut point = POINT::default();
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        selected
    };
    TRAY.with(|state| {
        if let Some(tray) = state.borrow_mut().as_mut() {
            tray.menu_open = false;
        }
    });
    let action = match command {
        1 => "show-main",
        2 => "show-settings",
        3 => "toggle-monitor",
        4 => "exit",
        5 => "ball-update",
        _ => return,
    };
    desktop::menu_event(app, action);
}

pub fn clear_alert(app: &AppHandle) {
    let hwnd = main_hwnd(app);
    TRAY.with(|state| {
        if let Some(tray) = state.borrow_mut().as_mut()
            && tray.alerting
        {
            tray.alerting = false;
            let flash = FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd,
                ..Default::default()
            };
            unsafe {
                FlashWindowEx(&flash);
            }
            apply_icon(hwnd, tray, NIM_MODIFY);
        }
    });
}

// Windows 锁屏、全屏演示和切换用户时暂缓主动提醒。
pub fn can_notify() -> bool {
    let mut state = 0;
    unsafe { SHQueryUserNotificationState(&mut state) == 0 && state == QUNS_ACCEPTS_NOTIFICATIONS }
}

pub fn update_available(app: &AppHandle, version: &str) {
    notify(
        app,
        "NAS诊断助手".into(),
        format!("发现新版本 v{version}，点击查看更新内容。"),
        false,
        Some(version.into()),
    );
}

fn notify(app: &AppHandle, title: String, text: String, alert: bool, version: Option<String>) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let hwnd = main_hwnd(&handle);
        if alert && ball::foreground(&handle) {
            return;
        }
        if version.is_some() && (version != crate::update::menu_version(&handle) || !can_notify()) {
            return;
        }
        let generation = TRAY.with(|state| {
            let mut state = state.borrow_mut();
            let tray = state.as_mut()?;
            if alert {
                tray.alerting = true;
                tray.alert_generation = tray.alert_generation.wrapping_add(1);
                apply_icon(hwnd, tray, NIM_MODIFY);
                let flash = FLASHWINFO {
                    cbSize: size_of::<FLASHWINFO>() as u32,
                    hwnd,
                    dwFlags: FLASHW_TRAY,
                    uCount: 6,
                    dwTimeout: 600,
                };
                unsafe {
                    FlashWindowEx(&flash);
                }
            }
            let mut data = tray_data(hwnd);
            data.uFlags = NIF_INFO;
            data.dwInfoFlags = if alert { NIIF_WARNING } else { NIIF_INFO };
            copy_wide(&mut data.szInfoTitle, &title);
            copy_wide(&mut data.szInfo, &text);
            if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } == 0 {
                handle
                    .state::<Desktop>()
                    .engine
                    .log_message("Windows 通知未能发送，请检查系统通知设置。");
            } else {
                // 共用托盘图标，后续任务通知覆盖气泡时同时清除更新点击目标。
                tray.update_notice = version;
                if let Some(v) = tray.update_notice.clone() {
                    // 记录下次提醒需要写文件，不能占用托盘所在的窗口线程。
                    let app = handle.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        crate::update::mark_shown(&app, &v)
                    });
                }
            }
            alert.then_some(tray.alert_generation)
        });
        if let Some(generation) = generation {
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(120)).await;
                let app = handle.clone();
                let _ = handle.run_on_main_thread(move || {
                    if TRAY.with(|state| {
                        state
                            .borrow()
                            .as_ref()
                            .is_some_and(|tray| tray.alert_generation == generation)
                    }) {
                        clear_alert(&app);
                    }
                });
            });
        }
    });
}

pub fn info(app: &AppHandle, title: &str, text: &str) {
    notify(app, title.into(), text.into(), false, None);
}

pub fn core_event(app: &AppHandle, event: &Value) {
    let Some(state) = app.try_state::<Desktop>() else {
        return;
    };
    let task = &event["data"];
    let Some(source) = task["source"].as_str() else {
        return;
    };
    let key = source.to_lowercase();
    match event["event"].as_str() {
        Some("task") if task["state"] == "succeeded" => {
            state.shell_sources.lock().unwrap().remove(&key);
        }
        Some("task") if task["state"] == "failed" && task["waiting_retry"] != true => {
            if state.shell_sources.lock().unwrap().remove(&key) && !ball::foreground(app) {
                let message = task["error"].as_str().unwrap_or("请检查所选日志包。");
                info(app, "日志包分析失败", message);
            }
        }
        Some("bad_archive")
            if !ball::foreground(app) && !state.shell_sources.lock().unwrap().contains(&key) =>
        {
            let name = Path::new(source)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            let error = task["error"].as_str().unwrap_or("请检查日志包。");
            notify(
                app,
                "日志包处理异常".into(),
                format!("{name}\n{error}"),
                true,
                None,
            );
        }
        _ => {}
    }
}
