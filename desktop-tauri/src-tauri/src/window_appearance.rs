use tauri::WebviewWindow;
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            GetClientRect, GetWindowRect, IsIconic, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
            SWP_NOZORDER, SetWindowPos,
        },
    },
};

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

pub fn scale_content(window: &WebviewWindow) {
    let (width, height) = match window.label() {
        "main" => (600.0, 360.0),
        "settings" => (580.0, 350.0),
        "update" => (480.0, 420.0),
        "cloud" => (480.0, 120.0),
        _ => return,
    };
    let Ok(handle) = window.hwnd() else { return };
    let hwnd = handle.0 as HWND;
    let cloud = window.label() == "cloud";
    let mut rect = RECT::default();
    // 以原生像素读取一次窗口尺寸，系统 DPI 与正文缩放分别处理。
    let factor = unsafe {
        if IsIconic(hwnd) != 0 {
            return;
        }
        let scale = f64::from(GetDpiForWindow(hwnd)) / 96.0;
        let valid = if cloud {
            GetClientRect(hwnd, &mut rect)
        } else {
            GetWindowRect(hwnd, &mut rect)
        };
        if valid == 0 || scale <= 0.0 {
            return;
        }
        let horizontal = f64::from(rect.right - rect.left) / (scale * width);
        if cloud {
            horizontal.max(1.0)
        } else {
            horizontal.min(f64::from(rect.bottom - rect.top) / (scale * height))
        }
    };
    if !(0.5..=3.0).contains(&factor) {
        return;
    }
    let _ = window.set_zoom(factor);
    if matches!(window.label(), "main" | "settings") {
        // 自绘标题栏模拟系统固定大小，缩放只应用于正文。
        let _ = window.eval(format!(
            "document.querySelector('.titlebar')?.style.setProperty('zoom', '{}')",
            1.0 / factor
        ));
    }
}
