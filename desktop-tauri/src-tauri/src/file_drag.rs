use crate::{Desktop, cloud, update};
use std::{
    cell::Cell, os::windows::ffi::OsStrExt, path::Path, ptr::null_mut, sync::atomic::Ordering,
};
use tauri::{Manager, WebviewWindow};
use windows::{
    Win32::{
        Foundation::{
            DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, HWND, S_OK,
        },
        System::{
            Com::{CoTaskMemFree, IDataObject},
            Ole::{
                DROPEFFECT, DROPEFFECT_COPY, DoDragDrop, IDropSource, IDropSource_Impl,
                OleInitialize, OleUninitialize,
            },
            SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS},
        },
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON},
            Shell::{IShellFolder, SHBindToParent, SHParseDisplayName},
            WindowsAndMessaging::{CreateCursor, DestroyCursor, GetCursor, HCURSOR, SetCursor},
        },
    },
    core::{BOOL, HRESULT, PCWSTR, implement},
};

thread_local! {
    // DoDragDrop 在界面 STA 上泵送消息；禁止重入，并避免把原包投回自己的分析区。
    static DRAGGING: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn in_progress() -> bool {
    DRAGGING.get()
}

#[implement(IDropSource)]
struct LogDrag {
    copy_cursor: Option<HCURSOR>,
    blocked_cursor: Option<HCURSOR>,
}

#[allow(non_snake_case)]
impl IDropSource_Impl for LogDrag_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if !keys.contains(MK_LBUTTON) {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, effect: DROPEFFECT) -> HRESULT {
        let cursor = if effect.contains(DROPEFFECT_COPY) {
            self.copy_cursor
        } else {
            self.blocked_cursor
        };
        if let Some(cursor) = cursor {
            unsafe { SetCursor(Some(cursor)) };
            S_OK
        } else {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }
}

fn grab_cursor(blocked: bool) -> windows::core::Result<HCURSOR> {
    // 白色握拳扣住有折角的日志页。用黑白轮廓保证深浅背景下都可见。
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
    // 禁放标记与手势使用同一热点，跨过附件区边界时图标不会跳动。
    let no_drop = [
        "  #####",
        " ##+++##",
        "##+#+++##",
        "#+#+#+++#",
        "#++#+#++#",
        "#+++# +#+",
        "##+++# #",
        " ##+++##",
        "  #####",
    ];
    let mut and_mask = [0xffu8; 128];
    let mut xor_mask = [0u8; 128];
    let mut paint = |rows: &[&str], left: usize, top: usize| {
        for (y, row) in rows.iter().enumerate() {
            for (x, pixel) in row.bytes().enumerate().filter(|&(_, pixel)| pixel != b' ') {
                let x = x + left;
                let index = (y + top) * 4 + x / 8;
                let bit = 0x80u8 >> (x % 8);
                and_mask[index] &= !bit;
                if pixel == b'+' {
                    xor_mask[index] |= bit;
                } else {
                    xor_mask[index] &= !bit;
                }
            }
        }
    };
    paint(&art, 0, 0);
    if blocked {
        paint(&no_drop, 22, 20);
    }
    unsafe {
        CreateCursor(
            None,
            10,
            11,
            32,
            32,
            and_mask.as_ptr().cast(),
            xor_mask.as_ptr().cast(),
        )
    }
}

fn shell_file(hwnd: HWND, path: &Path) -> windows::core::Result<IDataObject> {
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut item = null_mut();
    unsafe {
        SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut item, 0, None)?;
        let mut child = null_mut();
        // 由 Shell 提供 CF_HDROP 和 Shell 项，附件区能以本地文件读取内容。
        let data = SHBindToParent::<IShellFolder>(item, Some(&mut child))
            .and_then(|parent| parent.GetUIObjectOf(hwnd, &[child], None));
        CoTaskMemFree(Some(item.cast()));
        data
    }
}

fn drag(hwnd: HWND, path: &Path) -> windows::core::Result<()> {
    unsafe { OleInitialize(None)? };
    let result = (|| {
        let data = shell_file(hwnd, path)?;
        // IPC 返回前鼠标可能已经松开，不能再启动一次拖放。
        if unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } >= 0 {
            return Ok(());
        }
        let copy_cursor = grab_cursor(false).ok();
        let blocked_cursor = grab_cursor(true).ok();
        let previous = unsafe { GetCursor() };
        let source: IDropSource = LogDrag {
            copy_cursor,
            blocked_cursor,
        }
        .into();
        let mut effect = DROPEFFECT::default();
        DRAGGING.set(true);
        let result = unsafe { DoDragDrop(&data, &source, DROPEFFECT_COPY, &mut effect) };
        DRAGGING.set(false);
        for cursor in [copy_cursor, blocked_cursor].into_iter().flatten() {
            unsafe {
                if GetCursor() == cursor {
                    SetCursor(Some(previous));
                }
                let _ = DestroyCursor(cursor);
            }
        }
        result.ok()
    })();
    unsafe { OleUninitialize() };
    result
}

#[tauri::command]
pub(crate) async fn drag_task_file(
    window: WebviewWindow,
    id: String,
    cloud: bool,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("请从主窗口拖出日志文件。".into());
    }
    let ui = window.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    window
        .run_on_main_thread(move || {
            let app = ui.app_handle();
            let desktop = app.state::<Desktop>();
            let result = (|| {
                if in_progress() || unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } >= 0 {
                    return Ok(());
                }
                if desktop.exiting.load(Ordering::SeqCst) || update::waiting_for_install(app) {
                    return Err("程序正在退出或准备更新。".into());
                }
                let source = if cloud {
                    cloud::task_drag_file(app, &id)?
                } else {
                    desktop.engine.task_drag_file(&id)?
                };
                let hwnd = ui
                    .hwnd()
                    .map_err(|error| format!("无法获取主窗口：{error}"))?;
                drag(hwnd, &source).map_err(|error| format!("无法拖出日志文件：{error}"))
            })();
            let _ = tx.send(result);
        })
        .map_err(|error| error.to_string())?;
    rx.await.map_err(|_| "拖放已结束。".to_owned())?
}
