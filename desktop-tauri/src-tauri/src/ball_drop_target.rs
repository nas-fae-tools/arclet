use crate::{Desktop, update};
use nasdiag_tauri::analyzer;
use std::{
    cell::RefCell,
    collections::HashMap,
    path::Path,
    ptr::null_mut,
    sync::atomic::{AtomicBool, Ordering},
};
use tauri::{Emitter, Manager, WebviewWindow};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINTL},
        System::{
            Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL},
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget,
                IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
                ReleaseStgMedium, RevokeDragDrop,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::{
            Shell::{
                DragQueryFileW, HDROP, IShellItemArray, SHCreateShellItemArrayFromDataObject,
                SIGDN_FILESYSPATH,
            },
            WindowsAndMessaging::{EnumChildWindows, IsChild},
        },
    },
    core::{BOOL, Ref, implement},
};

thread_local! {
    static TARGETS: RefCell<HashMap<String, (HWND, Vec<HWND>)>> = RefCell::new(HashMap::new());
}

#[implement(IDropTarget, Agile = false)]
struct FileDropTarget {
    window: WebviewWindow,
    event: &'static str,
    accepted: AtomicBool,
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for FileDropTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if crate::file_drag::outbound() {
            self.accepted.store(false, Ordering::Relaxed);
            unsafe { *effect = DROPEFFECT_NONE };
            return Ok(());
        }
        let paths = read_paths(data);
        let accepted = unsafe { (*effect).contains(DROPEFFECT_COPY) } && self.accepts(&paths);
        self.accepted.store(accepted, Ordering::Relaxed);
        unsafe {
            *effect = if accepted {
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE
            };
        }
        self.emit("enter", paths);
        Ok(())
    }

    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        unsafe {
            *effect =
                if self.accepted.load(Ordering::Relaxed) && (*effect).contains(DROPEFFECT_COPY) {
                    DROPEFFECT_COPY
                } else {
                    DROPEFFECT_NONE
                };
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.accepted.store(false, Ordering::Relaxed);
        if crate::file_drag::outbound() {
            return Ok(());
        }
        self.emit("leave", Vec::new());
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if crate::file_drag::outbound() {
            self.accepted.store(false, Ordering::Relaxed);
            unsafe { *effect = DROPEFFECT_NONE };
            return Ok(());
        }
        let paths = read_paths(data);
        let accepted = unsafe { (*effect).contains(DROPEFFECT_COPY) } && self.accepts(&paths);
        self.accepted.store(false, Ordering::Relaxed);
        unsafe {
            *effect = if accepted {
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE
            };
        }
        // 文件实际松开后才提交；JS 负责恢复形态和转交校验提示。
        self.emit("drop", paths);
        Ok(())
    }
}

impl FileDropTarget {
    fn accepts(&self, paths: &[String]) -> bool {
        if self.window.label() == "main" {
            // 主窗将整批输入交给核心校验，保留错误和更新提示。
            return !paths.is_empty();
        }
        let app = self.window.app_handle();
        !app.state::<Desktop>().exiting.load(Ordering::SeqCst)
            && !update::waiting_for_install(app)
            && !paths.is_empty()
            && paths.iter().all(|value| {
                let path = Path::new(value);
                analyzer::is_archive(path)
                    || nasdiag_tauri::client_zip::is_xlog(path)
                    || path.is_dir()
            })
    }

    fn emit(&self, kind: &str, paths: Vec<String>) {
        if self.window.label() == "ball" {
            super::ball::drop_presence(self.window.app_handle(), kind == "enter");
        }
        let _ = self.window.emit_to(
            self.window.label(),
            self.event,
            serde_json::json!({ "type": kind, "paths": paths }),
        );
    }
}

fn read_paths(data: Ref<IDataObject>) -> Vec<String> {
    let Some(data) = data.as_ref() else {
        return Vec::new();
    };
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    unsafe {
        if let Ok(mut medium) = data.GetData(&format) {
            let handle = HDROP(medium.u.hGlobal.0);
            let paths = (0..DragQueryFileW(handle, u32::MAX, None))
                .map(|i| {
                    let len = DragQueryFileW(handle, i, None);
                    let mut buf = vec![0; len as usize + 1];
                    let written = DragQueryFileW(handle, i, Some(&mut buf));
                    (written != 0).then(|| String::from_utf16_lossy(&buf[..written as usize]))
                })
                .collect::<Option<Vec<_>>>();
            ReleaseStgMedium(&mut medium);
            if let Some(paths) = paths.filter(|paths| !paths.is_empty()) {
                return paths;
            }
        }
        // Explorer 可能无法为长路径生成 CF_HDROP，继续尝试原生 Shell 项。
        let Ok(items) = SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(data) else {
            return Vec::new();
        };
        let count = items.GetCount().unwrap_or(0);
        (0..count)
            .map(|i| {
                let item = items.GetItemAt(i).ok()?;
                let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
                let value = name.to_string().ok();
                windows::Win32::System::Com::CoTaskMemFree(Some(name.0.cast()));
                value
            })
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default()
    }
}

pub fn register(window: &WebviewWindow, event: &'static str) {
    if TARGETS.with(|state| state.borrow().contains_key(window.label())) {
        return;
    }
    let Ok(root) = window.hwnd() else { return };
    let root = HWND(root.0);
    // OLE 需要独立的初始化引用，WebView 的 COM 初始化不足以管理拖放生命周期。
    if let Err(error) = unsafe { OleInitialize(None) } {
        window.state::<Desktop>().engine.log_message(&format!(
            "无法初始化窗口文件拖放（{}）：{error}",
            window.label()
        ));
        return;
    }
    // OLE 按命中的 HWND 查找接收目标。WebView2 的呈现窗口可能由浏览器进程持有，
    // 只枚举当前目标窗的后代，并在注销时再次检查归属。
    let mut windows = vec![root];
    unsafe extern "system" fn collect(hwnd: HWND, param: LPARAM) -> BOOL {
        unsafe { &mut *(param.0 as *mut Vec<HWND>) }.push(hwnd);
        BOOL(1)
    }
    unsafe {
        let _ = EnumChildWindows(
            Some(root),
            Some(collect),
            LPARAM((&mut windows as *mut Vec<HWND>) as isize),
        );
    }
    let target: IDropTarget = FileDropTarget {
        window: window.clone(),
        event,
        accepted: AtomicBool::new(false),
    }
    .into();
    let mut registered = Vec::new();
    for hwnd in windows {
        unsafe {
            let _ = RevokeDragDrop(hwnd);
            if RegisterDragDrop(hwnd, &target).is_ok() {
                registered.push(hwnd);
            }
        }
    }
    if registered.is_empty() {
        window.state::<Desktop>().engine.log_message(&format!(
            "无法注册窗口文件拖放（{}），请使用系统文件选择器。",
            window.label()
        ));
        unsafe { OleUninitialize() };
        return;
    }
    TARGETS.with(|state| {
        state
            .borrow_mut()
            .insert(window.label().to_owned(), (root, registered))
    });
}

pub fn unregister(label: &str) {
    TARGETS.with(|state| {
        if let Some((root, targets)) = state.borrow_mut().remove(label) {
            for hwnd in targets {
                if hwnd == root || unsafe { IsChild(root, hwnd).as_bool() } {
                    unsafe {
                        let _ = RevokeDragDrop(hwnd);
                    }
                }
            }
            unsafe {
                OleUninitialize();
            }
        }
    });
}
