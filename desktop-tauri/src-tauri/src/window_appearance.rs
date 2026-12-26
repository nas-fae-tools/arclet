use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager, WebviewWindow};

#[derive(Default)]
pub struct FirstFrame(Mutex<HashMap<String, Frame>>);

#[derive(Default)]
struct Frame {
    photo: Option<PhotoPlacement>,
    ready: bool,
    show: Option<bool>,
    hidden_since: Option<Instant>,
    scale_pending: bool,
    zoom: Option<(u32, f64)>,
}

// 只回收可从当前任务、值班状态重建的悬浮层。延时期间不持有旧窗口引用，
// 避免快速开关后旧定时器销毁同名新窗口。
pub fn retire_hidden(window: &WebviewWindow) {
    let app = window.app_handle().clone();
    let label = window.label().to_owned();
    let since = Instant::now();
    app.state::<FirstFrame>()
        .0
        .lock()
        .unwrap()
        .entry(label.clone())
        .or_default()
        .hidden_since = Some(since);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let ui = app.clone();
        let _ = app.run_on_main_thread(move || {
            let current = ui
                .state::<FirstFrame>()
                .0
                .lock()
                .unwrap()
                .get(&label)
                .and_then(|frame| frame.hidden_since);
            if current == Some(since)
                && let Some(window) = ui.get_webview_window(&label)
                && window.is_visible().is_ok_and(|visible| !visible)
            {
                let _ = window.destroy();
            }
        });
    });
}

// 主窗在托盘中仍需接收文件和任务事件，让 WebView2 回收缓存并继续执行脚本。
pub fn main_memory_target(window: &WebviewWindow, hidden: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        ICoreWebView2_19,
    };
    use webview2_core::Interface;
    let _ = window.with_webview(move |view| unsafe {
        if let Ok(core) = view.controller().CoreWebView2()
            && let Ok(webview) = core.cast::<ICoreWebView2_19>()
        {
            let _ = webview.SetMemoryUsageTargetLevel(if hidden {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            });
        }
    });
}

pub fn ready(window: &WebviewWindow) -> bool {
    window
        .state::<FirstFrame>()
        .0
        .lock()
        .unwrap()
        .get(window.label())
        .is_some_and(|frame| frame.ready)
}

pub fn forget(app: &tauri::AppHandle, label: &str) {
    app.state::<FirstFrame>().0.lock().unwrap().remove(label);
}

fn show(window: &WebviewWindow, centered: bool) -> tauri::Result<()> {
    if window.label() == "main" {
        main_memory_target(window, false);
    }
    window.show()?;
    if !centered {
        window.unminimize()?;
    }
    window.set_focus()
}

pub fn show_themed(window: &WebviewWindow, centered: bool) -> tauri::Result<()> {
    let state = window.state::<FirstFrame>();
    let mut frames = state.0.lock().unwrap();
    let frame = frames.entry(window.label().into()).or_default();
    if !frame.ready {
        frame.show = Some(centered);
        return Ok(());
    }
    drop(frames);
    if centered {
        show_centered(window)
    } else {
        show(window, false)
    }
}

pub fn hide_themed(window: &WebviewWindow) {
    if let Some(frame) = window
        .state::<FirstFrame>()
        .0
        .lock()
        .unwrap()
        .get_mut(window.label())
    {
        frame.show = None;
    }
    let _ = window.hide();
}

use windows_sys::Win32::Graphics::Dwm::{
    DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};

fn backdrop(build: u32, enabled: bool) -> Option<(i32, i32)> {
    match build {
        // Windows 11 21H2 只支持早期的 DWMWA_MICA_EFFECT 布尔属性。
        ..22000 => None,
        22000..22621 => Some((1029, i32::from(enabled))),
        _ => Some((
            DWMWA_SYSTEMBACKDROP_TYPE,
            if enabled {
                DWMSBT_TRANSIENTWINDOW
            } else {
                DWMSBT_NONE
            },
        )),
    }
}

fn transparency_allowed() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};

    let mut power = SYSTEM_POWER_STATUS::default();
    (unsafe { GetSystemPowerStatus(&mut power) != 0 })
        && power.SystemStatusFlag == 0
        && RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
            .and_then(|key| key.get_value::<u32, _>("EnableTransparency"))
            .is_ok_and(|value| value != 0)
}

// 系统临时窗口材质在失焦时会变实色，无法用于不抢焦点的气泡和名单。
// 仅在已支持系统亚克力的版本尝试按窗口合成，接口不可用时仍走标准 DWM。
fn set_acrylic(hwnd: HWND, enabled: bool) -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::core::{BOOL, s, w};

    #[repr(C)]
    struct AccentPolicy {
        state: u32,
        flags: u32,
        color: u32,
        animation: u32,
    }
    #[repr(C)]
    struct Attribute {
        key: u32,
        data: *mut AccentPolicy,
        size: usize,
    }
    type SetAttribute = unsafe extern "system" fn(HWND, *mut Attribute) -> BOOL;
    const WCA_ACCENT_POLICY: u32 = 19;
    const ACRYLIC_BLUR_BEHIND: u32 = 4;

    // 借用进程已加载的 user32，调用期间两块数据都在当前窗口线程的栈上。
    unsafe {
        let module = GetModuleHandleW(w!("user32.dll"));
        if module.is_null() {
            return false;
        }
        let Some(address) = GetProcAddress(module, s!("SetWindowCompositionAttribute")) else {
            return false;
        };
        let set =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, SetAttribute>(address);
        let mut policy = AccentPolicy {
            state: if enabled { ACRYLIC_BLUR_BEHIND } else { 0 },
            flags: 0,
            // 原生颜色按 ABGR 排列。最通透时也为深色桌面保留浅色衬底。
            color: 0x80ff_fbf8,
            animation: 0,
        };
        let mut attribute = Attribute {
            key: WCA_ACCENT_POLICY,
            data: &raw mut policy,
            size: size_of::<AccentPolicy>(),
        };
        set(hwnd, &raw mut attribute) != 0
    }
}

// 同步命令在窗口线程执行。只有原生合成和 WebView2 都成功后，页面才移除实色底板。
#[tauri::command]
pub fn window_material(window: WebviewWindow, enabled: bool) -> bool {
    if !matches!(
        window.label(),
        "main"
            | "settings"
            | "logs"
            | "update"
            | "cloud"
            | "cloud-history"
            | "ball-status"
            | "ticket-badge"
            | "ticket-roster"
    ) {
        return false;
    }
    let build = windows_version::OsVersion::current().build;
    let Ok(hwnd) = window.hwnd() else {
        return false;
    };
    let hwnd = hwnd.0 as HWND;
    let enabled = enabled
        && build >= 22000
        && transparency_allowed()
        && window
            .set_background_color(Some(tauri::webview::Color(0, 0, 0, 0)))
            .is_ok();
    let Some((attribute, value)) = backdrop(build, enabled) else {
        return false;
    };
    let set = |key: i32, value: i32| unsafe {
        DwmSetWindowAttribute(
            hwnd,
            key as u32,
            (&raw const value).cast(),
            size_of::<i32>() as u32,
        ) >= 0
    };
    if enabled {
        set(DWMWA_USE_IMMERSIVE_DARK_MODE, 0);
        set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
    }
    if attribute == DWMWA_SYSTEMBACKDROP_TYPE {
        // 两种背景不能叠加。关闭、切换主题或进入节电模式时也要清掉窗口合成策略。
        if enabled && set(attribute, DWMSBT_NONE) && set_acrylic(hwnd, true) {
            return true;
        }
        set_acrylic(hwnd, false);
    }
    set(attribute, value) && enabled
}

#[test]
fn windows_backdrop_versions_and_solid_fallback() {
    assert_eq!(backdrop(19045, true), None);
    assert_eq!(backdrop(22000, true), Some((1029, 1)));
    assert_eq!(backdrop(22620, false), Some((1029, 0)));
    assert_eq!(
        backdrop(22621, true),
        Some((DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW))
    );
    assert_eq!(
        backdrop(26100, false),
        Some((DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE))
    );
}

#[tauri::command]
pub async fn appearance_ready(window: WebviewWindow, color: Option<[u8; 3]>) -> Result<(), String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let target = window.clone();
    window
        .run_on_main_thread(move || {
            let result: tauri::Result<()> = (|| {
                // 尺寸换算与页面配色都在隐藏时完成，避免展示默认底板。
                if !ready(&target) {
                    scale_content(&target);
                }
                if let Some([r, g, b]) = color.filter(|_| {
                    matches!(
                        target.label(),
                        "main"
                            | "settings"
                            | "logs"
                            | "update"
                            | "cloud"
                            | "cloud-history"
                            | "ball-assistant"
                    )
                }) {
                    target.set_background_color(Some(tauri::webview::Color(r, g, b, 255)))?;
                }
                let frames = target.state::<FirstFrame>();
                let mut frames = frames.0.lock().unwrap();
                let frame = frames.entry(target.label().into()).or_default();
                let first = !frame.ready;
                frame.ready = true;
                let pending = frame.show.take();
                drop(frames);
                if first && target.label() == "main" && pending.is_none() && !target.is_visible()? {
                    main_memory_target(&target, true);
                }
                if let Some(centered) = pending {
                    if centered {
                        show_centered(&target)?;
                    } else {
                        show(&target, false)?;
                    }
                }
                if first && matches!(target.label(), "ball" | "ticket-badge" | "ticket-roster") {
                    crate::ball::sync(target.app_handle());
                }
                if first && target.label() == crate::ball::assistant::LABEL {
                    crate::ball::assistant::ready(target.app_handle(), true);
                }
                if first && matches!(target.label(), "ball-cloud" | "ball-cloud-effect") {
                    crate::ball::cloud_shortcut::ready(target.app_handle());
                }
                if first
                    && target.label() == "ball-status"
                    && let Some(ball) = target.app_handle().get_webview_window("ball")
                {
                    let _ = ball.emit("ball-status-ready", ());
                }
                Ok(())
            })();
            let _ = tx.send(result);
        })
        .map_err(|error| error.to_string())?;
    rx.await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    UI::{
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        WindowsAndMessaging::{
            GetClientRect, GetForegroundWindow, GetWindowRect, IsIconic, SWP_HIDEWINDOW,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos,
        },
    },
};

pub fn set_icons(window: &tauri::Window) {
    use std::cell::RefCell;
    use windows::Win32::UI::WindowsAndMessaging::HICON;
    use windows_core::Owned;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWLP_HINSTANCE, GetWindowLongPtrW, ICON_BIG, ICON_SMALL, IMAGE_ICON, LoadImageW, SM_CXICON,
        SM_CXSMICON, SendMessageW, WM_SETICON,
    };

    // WM_SETICON 只借用句柄。窗口创建和 DPI 变化都在主线程处理，同尺寸图标共享到线程退出。
    thread_local! {
        static ICONS: RefCell<HashMap<i32, Owned<HICON>>> = RefCell::default();
    }
    let Ok(handle) = window.hwnd() else { return };
    let hwnd = handle.0 as HWND;
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
        let size = unsafe { GetSystemMetricsForDpi(metric, dpi) };
        let icon = ICONS.with_borrow_mut(|icons| {
            if let Some(icon) = icons.get(&size) {
                return icon.0;
            }
            // 直接加载内嵌 ICO，保留 Windows 的单色透明掩码，避免任务管理器显示黑色条纹。
            let resource = tauri::utils::platform::WINDOWS_APP_ICON_RESOURCE_ID;
            let icon = unsafe {
                let module = GetWindowLongPtrW(hwnd, GWLP_HINSTANCE);
                LoadImageW(module as _, resource as _, IMAGE_ICON, size, size, 0)
            };
            if !icon.is_null() {
                icons.insert(size, unsafe { Owned::new(HICON(icon)) });
            }
            icon
        });
        if !icon.is_null() {
            unsafe { SendMessageW(hwnd, WM_SETICON, kind as usize, icon as isize) };
        }
    }
}

pub fn size_and_center_window(window: &WebviewWindow, width: i32, height: i32) {
    let Ok(handle) = window.hwnd() else { return };
    let hwnd = handle.0 as HWND;
    // Tauri 按客户区定尺寸，WinUI 的设计尺寸按外框计，避免重复加上系统边框。
    let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
    if dpi == 0 {
        return;
    }
    let width = (width * dpi + 48) / 96;
    let height = (height * dpi + 48) / 96;
    place_window(window, hwnd, width, height, 0);
}

pub fn show_centered(window: &WebviewWindow) -> tauri::Result<()> {
    if !window.is_visible()?
        && let Ok(handle) = window.hwnd()
    {
        let hwnd = handle.0 as HWND;
        let mut rect = RECT::default();
        // 保留 WebView 客户区和系统标题栏的实际尺寸，只移动整个外框。
        if unsafe { GetWindowRect(hwnd, &mut rect) } != 0 {
            place_window(
                window,
                hwnd,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOSIZE,
            );
        }
    }
    window.show()?;
    window.set_focus()
}

fn place_window(window: &WebviewWindow, hwnd: HWND, width: i32, height: i32, flags: u32) {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten());
    // 在首次显示前同时调整外框和位置，以工作区为准避开任务栏。
    let (x, y, placement) = monitor.as_ref().map_or((0, 0, SWP_NOMOVE), |monitor| {
        let work = monitor.work_area();
        (
            work.position.x + ((work.size.width as i32 - width) / 2).max(0),
            work.position.y + ((work.size.height as i32 - height) / 2).max(0),
            0,
        )
    });
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER | placement | flags,
        );
    }
}

pub fn fit_cloud_height(window: &WebviewWindow, logical_height: f64) {
    let (Ok(handle), Ok(Some(monitor))) = (window.hwnd(), window.current_monitor()) else {
        return;
    };
    let hwnd = handle.0 as HWND;
    let work = monitor.work_area();
    let mut outer = RECT::default();
    let mut client = RECT::default();
    // 同一次原生调用调整位置和尺寸，列表优先向下增长并避开任务栏。
    unsafe {
        if GetWindowRect(hwnd, &mut outer) == 0
            || GetClientRect(hwnd, &mut client) == 0
            || IsIconic(hwnd) != 0
        {
            return;
        }
        let width = outer.right - outer.left;
        let frame = outer.bottom - outer.top - client.bottom;
        let scale = f64::from(GetDpiForWindow(hwnd)) / 96.;
        let zoom = (f64::from(client.right) / (480. * scale)).max(1.);
        let height =
            ((logical_height * scale * zoom).ceil() as i32 + frame).min(work.size.height as i32);
        if (outer.bottom - outer.top - height).abs() <= 1 {
            return;
        }
        let top = outer.top.clamp(
            work.position.y,
            work.position.y + work.size.height as i32 - height,
        );
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            outer.left,
            top,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

pub fn place_cloud_history(
    owner: &WebviewWindow,
    popup: &WebviewWindow,
    [left, top, width, input_height]: [i32; 4],
    rows: i32,
) -> Result<(), String> {
    let error = || "无法定位历史下拉窗口。".to_owned();
    let origin = owner.inner_position().map_err(|_| error())?;
    let monitor = owner
        .current_monitor()
        .map_err(|_| error())?
        .ok_or_else(error)?;
    let work = monitor.work_area();
    let handle = popup.hwnd().map_err(|_| error())?.0 as HWND;
    let scale = monitor.scale_factor();
    let row_height = (28. * scale).round() as i32;
    let gap = (3. * scale).round() as i32;
    let area_right = work.position.x + work.size.width as i32;
    let area_bottom = work.position.y + work.size.height as i32;
    let input_top = origin.y.saturating_add(top);
    let below = input_top.saturating_add(input_height).saturating_add(gap);
    let above = input_top.saturating_sub(gap);
    let desired = row_height * rows + 2;
    let room_below = (area_bottom - below).max(0);
    let room_above = (above - work.position.y).max(0);
    let opens_up = room_below < desired && room_above > room_below;
    let height = desired
        .min(if opens_up { room_above } else { room_below })
        .max(1);
    let width = width.clamp(1, work.size.width as i32);
    let x = origin
        .x
        .saturating_add(left)
        .clamp(work.position.x, area_right - width);
    let y = (if opens_up { above - height } else { below })
        .clamp(work.position.y, area_bottom - height);
    // 这是拥有窗口，使用当前窗口的层级，显示时保持输入框焦点。
    if unsafe {
        SetWindowPos(
            handle,
            std::ptr::null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
        )
    } == 0
    {
        return Err(error());
    }
    Ok(())
}

pub fn hide_cloud_history(popup: &WebviewWindow) -> tauri::Result<()> {
    let handle = popup.hwnd()?.0 as HWND;
    // 显示直接经过 Win32，隐藏也使用同一入口，避免读取窗口框架缓存的显示状态。
    if unsafe {
        SetWindowPos(
            handle,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

pub fn cloud_history_has_foreground(owner: &WebviewWindow, popup: &WebviewWindow) -> bool {
    let front = unsafe { GetForegroundWindow() };
    [owner, popup].iter().any(|window| {
        window
            .hwnd()
            .is_ok_and(|handle| std::ptr::eq(handle.0, front))
    })
}

struct PhotoPlacement {
    original: [i32; 4],
    expanded: [i32; 4],
}

// 在窗口线程一次性设置位置和外框，缩放只跟随系统 DPI。SetWindowPos 可同步触发尺寸事件，不能跨调用持锁。
#[tauri::command]
pub fn photo_layout(window: WebviewWindow, expanded: bool) -> Result<(), String> {
    if window.label() != "main" {
        return Err("请从主窗口操作相册核对。".into());
    }
    let hwnd = window.hwnd().map_err(|e| e.to_string())?.0 as HWND;
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return Err("无法读取主窗口位置。".into());
    }
    let current = [
        rect.left,
        rect.top,
        rect.right - rect.left,
        rect.bottom - rect.top,
    ];
    let monitor = window
        .current_monitor()
        .map_err(|e| e.to_string())?
        .ok_or("无法读取当前显示器。")?;
    let work = monitor.work_area();
    let max_w = work.size.width as i32;
    let max_h = work.size.height as i32;
    let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
    let frames = window.state::<FirstFrame>();
    let mut lock = frames.0.lock().unwrap();
    let frame = lock.entry("main".into()).or_default();
    let fixed = unsafe {
        IsIconic(hwnd) != 0 || windows_sys::Win32::UI::WindowsAndMessaging::IsZoomed(hwnd) != 0
    };
    let target = if expanded {
        if frame.photo.is_some() {
            return Ok(());
        }
        let w = current[2].max((1040 * dpi + 48) / 96).min(max_w);
        let h = current[3].max((680 * dpi + 48) / 96).min(max_h);
        let x =
            (current[0] + (current[2] - w) / 2).clamp(work.position.x, work.position.x + max_w - w);
        let y =
            (current[1] + (current[3] - h) / 2).clamp(work.position.y, work.position.y + max_h - h);
        let target = if fixed { current } else { [x, y, w, h] };
        frame.photo = Some(PhotoPlacement {
            original: current,
            expanded: target,
        });
        target
    } else if let Some(saved) = frame.photo.take() {
        // 用户主动拖动、缩放或切换显示器后优先保留实际选择。
        if fixed || current != saved.expanded {
            current
        } else {
            saved.original
        }
    } else {
        return Ok(());
    };
    drop(lock);
    let [x, y, w, h] = target;
    if current != target
        && unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        } == 0
    {
        frames
            .0
            .lock()
            .unwrap()
            .entry("main".into())
            .or_default()
            .photo = None;
        scale_content(&window);
        return Err("调整窗口失败，可手动调整主窗口大小。".into());
    }
    scale_content(&window);
    Ok(())
}

// 连续 WM_SIZE 共用一次待处理更新。回到窗口线程后才读取实际尺寸，最后一次拖动也会落地。
pub fn schedule_scale(window: &tauri::Window) {
    if !matches!(window.label(), "main" | "settings" | "cloud" | "update") {
        return;
    }
    let Some(frames) = window.try_state::<FirstFrame>() else {
        return;
    };
    let mut frames = frames.0.lock().unwrap();
    let Some(frame) = frames.get_mut(window.label()) else {
        return;
    };
    if !frame.ready || frame.scale_pending {
        return;
    }
    frame.scale_pending = true;
    drop(frames);
    let app = window.app_handle().clone();
    let label = window.label().to_owned();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(16)).await;
        let ui = app.clone();
        let _ = app.run_on_main_thread(move || {
            let frames = ui.state::<FirstFrame>();
            let mut frames = frames.0.lock().unwrap();
            let Some(frame) = frames.get_mut(&label) else {
                return;
            };
            if !std::mem::take(&mut frame.scale_pending) {
                return;
            }
            drop(frames);
            if let Some(target) = ui.get_webview_window(&label) {
                scale_content(&target);
            }
        });
    });
}

pub fn scale_content(window: &WebviewWindow) {
    let (width, height) = match window.label() {
        "main" => (600.0, 360.0),
        "settings" => (580.0, 350.0),
        "update" => (480.0, 450.0),
        "cloud" => (480.0, 120.0),
        _ => return,
    };
    let Ok(handle) = window.hwnd() else { return };
    let hwnd = handle.0 as HWND;
    let cloud = window.label() == "cloud";
    let photo = window.label() == "main"
        && window
            .state::<FirstFrame>()
            .0
            .lock()
            .unwrap()
            .get("main")
            .is_some_and(|f| f.photo.is_some());
    let mut rect = RECT::default();
    // 以原生像素读取一次窗口尺寸，系统 DPI 与正文缩放分别处理。
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let factor = unsafe {
        if IsIconic(hwnd) != 0 {
            return;
        }
        let scale = f64::from(dpi) / 96.0;
        let valid = if cloud {
            GetClientRect(hwnd, &mut rect)
        } else {
            GetWindowRect(hwnd, &mut rect)
        };
        if valid == 0 || scale <= 0.0 {
            return;
        }
        let horizontal = f64::from(rect.right - rect.left) / (scale * width);
        if photo {
            1.0
        } else if cloud {
            horizontal.max(1.0)
        } else {
            horizontal.min(f64::from(rect.bottom - rect.top) / (scale * height))
        }
    };
    if !(0.5..=3.0).contains(&factor) {
        return;
    }
    let frames = window.state::<FirstFrame>();
    let zoom = (dpi, factor);
    if frames
        .0
        .lock()
        .unwrap()
        .get(window.label())
        .is_some_and(|frame| frame.ready && frame.zoom == Some(zoom))
    {
        return;
    }
    // WebView 调用可能重入窗口事件，不能跨调用持有窗口状态锁。
    if window.set_zoom(factor).is_err() {
        return;
    }
    if matches!(window.label(), "main" | "settings" | "update") {
        // 自绘标题栏模拟系统固定大小，缩放只应用于正文。
        if window
            .eval(format!(
                "document.querySelector('.titlebar')?.style.setProperty('zoom', '{}')",
                1.0 / factor
            ))
            .is_err()
        {
            return;
        }
    }
    frames
        .0
        .lock()
        .unwrap()
        .entry(window.label().into())
        .or_default()
        .zoom = Some(zoom);
}
