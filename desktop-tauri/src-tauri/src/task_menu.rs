use tauri::{
    Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};
use windows_sys::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, DeleteObject, RGN_OR, SetWindowRgn,
};

const LABEL: &str = "task-menu";

// WebView2 创建窗口需要回到 UI 线程，不能在同步 IPC 中等待它。
#[tauri::command]
pub async fn prepare_task_menu(
    window: WebviewWindow,
    x: f64,
    y: f64,
    scale: f64,
) -> Result<[f64; 2], String> {
    if window.label() != "main" || scale <= 0.0 {
        return Err("任务菜单只能从主窗口打开。".into());
    }
    prepare(&window, x, y, scale).map_err(|error| format!("无法打开任务菜单，请重试。{error}"))
}

fn prepare(main: &WebviewWindow, x: f64, y: f64, scale: f64) -> tauri::Result<[f64; 2]> {
    let origin = main.inner_position()?;
    let x = origin.x + (x * scale).round() as i32;
    let y = origin.y + (y * scale).round() as i32;
    let monitor = main
        .monitor_from_point(x.into(), y.into())?
        .or(main.current_monitor()?)
        .ok_or_else(|| std::io::Error::other("无法获取显示器工作区"))?;
    let work = monitor.work_area();
    // 按锚点两侧各两个 248px 面板及阴影留出绘制空间，避免为菜单分配整屏纹理。
    let extent = (1024. * scale).ceil() as u32;
    let width = work.size.width.min(extent);
    let height = work.size.height.min(extent);
    let left = (x - width as i32 / 2).clamp(
        work.position.x,
        work.position.x + (work.size.width - width) as i32,
    );
    let top = (y - height as i32 / 2).clamp(
        work.position.y,
        work.position.y + (work.size.height - height) as i32,
    );
    let popup = match main.get_webview_window(LABEL) {
        Some(popup) => popup,
        None => WebviewWindowBuilder::new(
            main.app_handle(),
            LABEL,
            WebviewUrl::App("task-menu.html".into()),
        )
        .title("任务操作")
        .owner(main)?
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        .visible(false)
        .focused(false)
        .disable_drag_drop_handler()
        .build()?,
    };
    popup.set_position(PhysicalPosition::new(left, top))?;
    popup.set_size(PhysicalSize::new(width, height))?;
    popup.set_zoom(scale / monitor.scale_factor())?;
    Ok([f64::from(x - left) / scale, f64::from(y - top) / scale])
}

#[tauri::command]
pub fn display_task_menu(
    window: WebviewWindow,
    rects: Vec<[i32; 4]>,
    restore: bool,
) -> Result<(), String> {
    if window.label() != "main" || rects.len() > 3 {
        return Err("无效的任务菜单请求。".into());
    }
    let Some(popup) = window.get_webview_window(LABEL) else {
        return Ok(());
    };
    let display = || -> tauri::Result<()> {
        if rects.is_empty() {
            let focused = popup.is_focused()?;
            popup.hide()?;
            if restore && focused {
                window.set_focus()?;
            }
            return Ok(());
        }
        let hwnd = popup.hwnd()?.0;
        // 只让菜单、子菜单及提示参与命中测试。SetWindowRgn 成功后区域归系统管理。
        unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            if region.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            for [left, top, right, bottom] in rects {
                let part = CreateRectRgn(left, top, right, bottom);
                let ok = !part.is_null() && CombineRgn(region, region, part, RGN_OR) != 0;
                DeleteObject(part);
                if !ok {
                    DeleteObject(region);
                    return Err(std::io::Error::other("无法合并菜单区域").into());
                }
            }
            if SetWindowRgn(hwnd, region, 1) == 0 {
                DeleteObject(region);
                return Err(std::io::Error::last_os_error().into());
            }
        }
        if !popup.is_visible()? {
            popup.show()?;
            popup.set_focus()?;
        }
        Ok(())
    };
    display().map_err(|error| format!("无法更新任务菜单，请重试。{error}"))
}
