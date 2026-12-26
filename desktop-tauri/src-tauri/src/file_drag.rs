//! 主窗口只把已核验的单个本地文件交给 Windows，发送或上传由接收程序决定。
use crate::{Desktop, cloud, update};
use fragile::Sticky;
use image::{
    RgbaImage,
    imageops::{self, FilterType},
};
use nasdiag_tauri::engine::DragFile;
use std::{
    cell::Cell,
    os::windows::ffi::OsStrExt,
    rc::{Rc, Weak},
    sync::atomic::Ordering,
    time::Instant,
};
use tauri::{Manager, WebviewWindow};
use windows::{
    Win32::{
        Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS},
        Graphics::Gdi::{
            BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
            DeleteObject,
        },
        System::{
            Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL},
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, DoDragDrop, IDropSource,
                IDropSource_Impl, OleInitialize, OleUninitialize,
            },
            SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS},
        },
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON},
            Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName},
            WindowsAndMessaging::{
                CreateIconIndirect, DestroyCursor, GetCursor, GetForegroundWindow,
                GetSystemMetrics, HCURSOR, ICONINFO, SM_SWAPBUTTON, SetCursor,
            },
        },
    },
    core::{BOOL, HRESULT, PCWSTR, implement},
};

thread_local! {
    // 两个本应用接收端与 OLE 源都在窗口线程；系统一次只有一个拖动。
    static OUTBOUND: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn outbound() -> bool {
    OUTBOUND.get()
}

struct DragSession;

impl Drop for DragSession {
    fn drop(&mut self) {
        OUTBOUND.set(false);
        // 只释放本次初始化引用，不影响窗口已注册的文件拖入。
        unsafe { OleUninitialize() };
    }
}

#[implement(IDropSource, Agile = false)]
struct FileDropSource {
    cursors: Sticky<Weak<DragCursors>>,
}

struct DragCursors {
    copy: Option<HCURSOR>,
    blocked: Option<HCURSOR>,
    previous: HCURSOR,
}

impl Drop for DragCursors {
    fn drop(&mut self) {
        for cursor in [self.copy, self.blocked].into_iter().flatten() {
            unsafe {
                if GetCursor() == cursor {
                    SetCursor(Some(self.previous));
                }
                let _ = DestroyCursor(cursor);
            }
        }
    }
}

// WebView 只提供展示类型，不能指定路径或像素。列表与原生 OLE 光标共用同一份 PNG。
fn kind_png(kind: &str) -> &'static [u8] {
    macro_rules! icons {
        ($($name:literal),*) => {
            match kind {
                $($name => include_bytes!(concat!("../../frontend/assets/file-types/", $name, ".png")),)*
                _ => include_bytes!("../../frontend/assets/file-types/archive.png"),
            }
        };
    }
    icons!(
        "firmware", "windows", "macos", "linux", "android", "ios", "harmony", "mobile", "player",
        "web", "txt"
    )
}

fn cursor_images(kind: &str, scale: f64) -> Option<(RgbaImage, RgbaImage)> {
    let px = |n: u32| (f64::from(n) * scale.clamp(1., 4.)).round() as u32;
    let layer = |bytes: &[u8], width| {
        let img = image::load_from_memory(bytes).ok()?;
        Some(
            img.resize_exact(px(width), px(width), FilterType::CatmullRom)
                .into_rgba8(),
        )
    };
    let mut normal = RgbaImage::new(px(42), px(42));
    imageops::overlay(&mut normal, &layer(kind_png(kind), 32)?, px(9).into(), 0);
    imageops::overlay(
        &mut normal,
        &layer(
            include_bytes!("../../frontend/assets/file-types/grip.png"),
            21,
        )?,
        0,
        px(20).into(),
    );
    let mut blocked = normal.clone();
    imageops::overlay(
        &mut blocked,
        &layer(
            include_bytes!("../../frontend/assets/file-types/blocked.png"),
            15,
        )?,
        px(27).into(),
        px(27).into(),
    );
    Some((normal, blocked))
}

fn color_cursor(mut image: RgbaImage) -> Option<HCURSOR> {
    let side = image.width() as i32;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side,
            biHeight: -side,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    // 自顶向下的 32 位 DIB 使用预乘 BGRA。复制和禁放两种光标的热点均在手心。
    for pixel in image.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        let premultiply = |v| ((u16::from(v) * u16::from(a) + 127) / 255) as u8;
        pixel.0 = [premultiply(b), premultiply(g), premultiply(r), a];
    }
    let mut bits = std::ptr::null_mut();
    // CreateIconIndirect 复制两个位图，调用结束即释放 GDI 对象；光标由 FileDropSource 释放。
    unsafe {
        let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        std::ptr::copy_nonoverlapping(image.as_raw().as_ptr(), bits.cast(), image.as_raw().len());
        let mask = CreateBitmap(side, side, 1, 1, None);
        let cursor = if mask.is_invalid() {
            None
        } else {
            let cursor = CreateIconIndirect(&ICONINFO {
                fIcon: false.into(),
                xHotspot: image.width() / 4,
                yHotspot: image.height() * 2 / 3,
                hbmMask: mask,
                hbmColor: color,
            })
            .ok()
            .map(|icon| HCURSOR(icon.0));
            let _ = DeleteObject(mask.into());
            cursor
        };
        let _ = DeleteObject(color.into());
        cursor
    }
}

impl IDropSource_Impl for FileDropSource_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if !keys.contains(MK_LBUTTON) {
            DRAGDROP_S_DROP
        } else {
            HRESULT(0)
        }
    }

    fn GiveFeedback(&self, effect: DROPEFFECT) -> HRESULT {
        let Ok(Some(cursors)) = self.cursors.try_with(Weak::upgrade) else {
            return DRAGDROP_S_USEDEFAULTCURSORS;
        };
        let cursor = if effect.contains(DROPEFFECT_COPY) {
            cursors.copy
        } else {
            cursors.blocked
        };
        if let Some(cursor) = cursor {
            unsafe { SetCursor(Some(cursor)) };
            HRESULT(0)
        } else {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }
}

fn file_data(file: &DragFile) -> windows::core::Result<IDataObject> {
    // Shell 创建标准文件数据对象，保留 Unicode 文件名以及接收方需要的 Shell 格式。
    let name: Vec<_> = file.path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None)?;
        let data: IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
        data.QueryGetData(&FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        })
        .ok()?;
        Ok(data)
    }
}

fn gesture_held(window: &WebviewWindow, started: Instant) -> bool {
    if started.elapsed().as_millis() > 500 {
        return false;
    }
    let Ok(hwnd) = window.hwnd() else {
        return false;
    };
    unsafe {
        let button = if GetSystemMetrics(SM_SWAPBUTTON) == 0 {
            VK_LBUTTON
        } else {
            VK_RBUTTON
        };
        GetForegroundWindow().0 == hwnd.0
            && GetAsyncKeyState(i32::from(button.0)) < 0
            && GetAsyncKeyState(i32::from(VK_ESCAPE.0)) >= 0
    }
}

fn start(
    window: &WebviewWindow,
    file: DragFile,
    started: Instant,
    images: Option<(RgbaImage, RgbaImage)>,
) -> Result<(), String> {
    if outbound() || !gesture_held(window, started) {
        return Ok(());
    }
    // OLE 的嵌套消息循环在窗口线程运行；只持有文件句柄，不占用核心状态锁。
    unsafe { OleInitialize(None) }
        .map_err(|error| format!("无法启动 Windows 文件拖放：{error}"))?;
    OUTBOUND.set(true);
    let _session = DragSession;
    let data = file_data(&file)
        .map_err(|error| format!("Windows 无法拖出此文件，请用「定位文件」后再拖动：{error}"))?;
    // 生成 Shell 数据对象期间，用户也可能已松开鼠标或切换窗口。
    if !gesture_held(window, started) {
        return Ok(());
    }
    let (copy, blocked) = images
        .map(|(normal, blocked)| (color_cursor(normal), color_cursor(blocked)))
        .unwrap_or_default();
    let previous = unsafe { GetCursor() };
    // 鼠标越过阈值后可能停住，OLE 的首次 GiveFeedback 有时要等下一次移动。
    // 此时仍在源窗口内，先显示禁放手形，后续由目标的实际投放效果接管。
    if let Some(cursor) = blocked {
        unsafe { SetCursor(Some(cursor)) };
    }
    // 系统可能保留 COM 引用，光标仍应在 DoDragDrop 返回时由窗口线程恢复并释放。
    let cursors = Rc::new(DragCursors {
        copy,
        blocked,
        previous,
    });
    let source: IDropSource = FileDropSource {
        cursors: Sticky::new(Rc::downgrade(&cursors)),
    }
    .into();
    let mut effect = DROPEFFECT_NONE;
    unsafe { DoDragDrop(&data, &source, DROPEFFECT_COPY, &mut effect) }
        .ok()
        .map_err(|error| format!("Windows 文件拖放失败，请重试：{error}"))
}

#[tauri::command]
pub(super) async fn drag_task_file(
    window: WebviewWindow,
    id: String,
    cloud_id: Option<String>,
    kind: String,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("请从主窗口任务列表拖出日志包。".into());
    }
    let app = window.app_handle().clone();
    let started = Instant::now();
    let scale = window.scale_factor().unwrap_or(1.);
    let (file, images) = tauri::async_runtime::spawn_blocking(move || {
        let desktop = app.state::<Desktop>();
        if desktop.exiting.load(Ordering::SeqCst) || update::waiting_for_install(&app) {
            return Err("程序正在退出或更新，请稍后重试。".into());
        }
        let file = match cloud_id {
            Some(cloud_id) => cloud::drag_file(&app, &cloud_id),
            None if id.starts_with("document-") => desktop.engine.document_file(&id),
            None => desktop.engine.drag_file(&id),
        }?;
        Ok::<_, String>((file, cursor_images(&kind, scale)))
    })
    .await
    .map_err(|_| "无法核对日志包，请重试。")??;
    let target = window.clone();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    window
        .run_on_main_thread(move || {
            let _ = sender.send(start(&target, file, started, images));
        })
        .map_err(|_| "窗口已关闭，未拖出日志包。")?;
    receiver.await.map_err(|_| "窗口已关闭，未拖出日志包。")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, HICON};

    #[test]
    fn drag_cursors_preserve_type_transparency_and_hotspot() {
        for scale in [1., 1.25, 1.5, 2.] {
            let (nas, blocked) = cursor_images("firmware", scale).unwrap();
            let (txt, _) = cursor_images("txt", scale).unwrap();
            assert_ne!(nas, txt);
            assert_ne!(nas, blocked);
            let mut hotspots = Vec::new();
            for img in [nas, blocked, txt] {
                assert_eq!(img.get_pixel(0, 0)[3], 0);
                let cursor = color_cursor(img).unwrap();
                let mut info = ICONINFO::default();
                unsafe {
                    GetIconInfo(HICON(cursor.0), &mut info).unwrap();
                    assert!(!info.fIcon.as_bool());
                    hotspots.push((info.xHotspot, info.yHotspot));
                    assert!(DeleteObject(info.hbmMask.into()).as_bool());
                    assert!(DeleteObject(info.hbmColor.into()).as_bool());
                    DestroyCursor(cursor).unwrap();
                }
            }
            assert!(hotspots.iter().all(|point| *point == hotspots[0]));
        }
    }
}
