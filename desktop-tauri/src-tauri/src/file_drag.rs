//! 主窗口只把已核验的单个本地文件交给 Windows，发送或上传由接收程序决定。
use crate::{Desktop, cloud, update};
use nasdiag_tauri::engine::DragFile;
use std::{cell::Cell, os::windows::ffi::OsStrExt, sync::atomic::Ordering, time::Instant};
use tauri::{Manager, WebviewWindow};
use windows::{
    Win32::{
        Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS},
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
                CreateCursor, DestroyCursor, GetCursor, GetForegroundWindow, GetSystemMetrics,
                HCURSOR, SM_SWAPBUTTON, SetCursor,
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

#[implement(IDropSource)]
struct FileDropSource {
    copy: Option<HCURSOR>,
    blocked: Option<HCURSOR>,
    previous: HCURSOR,
}

impl Drop for FileDropSource {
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

fn log_cursor(blocked: bool) -> Option<HCURSOR> {
    // 黑白握拳扣住折角日志页；两个光标使用相同的热点。
    let art = [
        "            #########",
        "            #++++++##",
        "            #++++++#+#",
        "            #++++++####",
        "            #+++++++++#",
        "            #+######++#",
        "    ####    #+++++++++#",
        "   #++++#   #+######++#",
        "   #++++########++++++#",
        "   #++#++++#++++####++#",
        "   #++#++++#++++#+++#+#",
        "   #++#++#+#++#+#+++++#",
        "   #++#++#####++#+++++#",
        " ###++####++++++++++#+#",
        "#++#++++++++++++++++####",
        "#+++#++++++++++++++#",
        " #+++#+++++++++++++#",
        "  #++++++++++++++++#",
        "   #++++++++++++++#",
        "    #+++++++++++++#",
        "     #+++++++++++#",
        "      #++++++++++#",
        "      ############",
    ];
    let mut and = [0xffu8; 128];
    let mut xor = [0u8; 128];
    let mut paint = |rows: &[&str], left: usize, top: usize| {
        for (y, row) in rows.iter().enumerate() {
            for (x, pixel) in row.bytes().enumerate().filter(|&(_, pixel)| pixel != b' ') {
                let x = x + left;
                let index = (y + top) * 4 + x / 8;
                let bit = 0x80u8 >> (x % 8);
                and[index] &= !bit;
                if pixel == b'+' {
                    xor[index] |= bit;
                } else {
                    xor[index] &= !bit;
                }
            }
        }
    };
    paint(&art, 0, 0);
    if blocked {
        paint(
            &[
                "  #####",
                " ##+++##",
                "##+#+++##",
                "#+#++#++#",
                "#+++#+++#",
                "#++++#++#",
                "##++++###",
                " ##+++##",
                "  #####",
            ],
            22,
            20,
        );
    }
    unsafe {
        CreateCursor(
            None,
            10,
            11,
            32,
            32,
            and.as_ptr().cast(),
            xor.as_ptr().cast(),
        )
    }
    .ok()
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
        let cursor = if effect.contains(DROPEFFECT_COPY) {
            self.copy
        } else {
            self.blocked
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
        GetForegroundWindow() == hwnd
            && GetAsyncKeyState(i32::from(button.0)) < 0
            && GetAsyncKeyState(i32::from(VK_ESCAPE.0)) >= 0
    }
}

fn start(window: &WebviewWindow, file: DragFile, started: Instant) -> Result<(), String> {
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
    let source: IDropSource = FileDropSource {
        copy: log_cursor(false),
        blocked: log_cursor(true),
        previous: unsafe { GetCursor() },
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
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("请从主窗口任务列表拖出日志包。".into());
    }
    let app = window.app_handle().clone();
    let started = Instant::now();
    let file = tauri::async_runtime::spawn_blocking(move || {
        let desktop = app.state::<Desktop>();
        if desktop.exiting.load(Ordering::SeqCst) || update::waiting_for_install(&app) {
            return Err("程序正在退出或更新，请稍后重试。".into());
        }
        match cloud_id {
            Some(cloud_id) => cloud::drag_file(&app, &cloud_id),
            None if id.starts_with("document-") => desktop.engine.document_file(&id),
            None => desktop.engine.drag_file(&id),
        }
    })
    .await
    .map_err(|_| "无法核对日志包，请重试。")??;
    let target = window.clone();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    window
        .run_on_main_thread(move || {
            let _ = sender.send(start(&target, file, started));
        })
        .map_err(|_| "窗口已关闭，未拖出日志包。")?;
    receiver.await.map_err(|_| "窗口已关闭，未拖出日志包。")?
}
