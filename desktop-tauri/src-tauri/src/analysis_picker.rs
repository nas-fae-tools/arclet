use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};

use nasdiag_tauri::analyzer::is_archive;
use windows::Win32::System::Ole::IOleWindow;
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, ERROR_NOT_FOUND, HWND, LPARAM, LRESULT, WPARAM},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IServiceProvider},
        UI::{
            Input::KeyboardAndMouse::GetFocus,
            Shell::{
                Common::COMDLG_FILTERSPEC, DefSubclassProc, FDE_OVERWRITE_RESPONSE,
                FDE_SHAREVIOLATION_RESPONSE, FDEOR_DEFAULT, FDESVR_DEFAULT, FOS_ALLOWMULTISELECT,
                FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS,
                FileOpenDialog, IFileDialog, IFileDialogEvents, IFileDialogEvents_Impl,
                IFileOpenDialog, IFolderView, IShellItem, IShellItemArray, RemoveWindowSubclass,
                SIGDN_FILESYSPATH, SVGIO_SELECTION, SetWindowSubclass,
            },
            WindowsAndMessaging::{
                GetDlgItem, IDCANCEL, IDOK, IsChild, MB_ICONWARNING, MessageBoxW, PostMessageW,
                WM_COMMAND, WM_NCDESTROY,
            },
        },
    },
    core::{HSTRING, Interface, Ref, implement, w},
};

#[derive(Default)]
struct Selection {
    window: Cell<HWND>,
    paths: RefCell<Vec<String>>,
    setup_error: RefCell<Option<windows::core::Error>>,
}

#[implement(IFileDialogEvents)]
struct DialogEvents {
    dialog: IFileOpenDialog,
    selection: Rc<Selection>,
}

impl IFileDialogEvents_Impl for DialogEvents_Impl {
    fn OnFolderChange(&self, _: Ref<IFileDialog>) -> windows::core::Result<()> {
        if self.selection.window.get() != HWND::default() {
            return Ok(());
        }
        unsafe {
            let window = self.dialog.cast::<IOleWindow>()?.GetWindow()?;
            if SetWindowSubclass(
                window,
                Some(confirm_selection),
                1,
                self as *const Self as usize,
            )
            .as_bool()
            {
                self.selection.window.set(window);
            } else {
                let error = windows::core::Error::from_thread();
                self.selection.setup_error.replace(Some(error.clone()));
                self.dialog.Close(error.code())?;
            }
        }
        Ok(())
    }

    fn OnFileOk(&self, _: Ref<IFileDialog>) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnFolderChanging(
        &self,
        _: Ref<IFileDialog>,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnSelectionChange(&self, _: Ref<IFileDialog>) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnTypeChange(&self, _: Ref<IFileDialog>) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnShareViolation(
        &self,
        _: Ref<IFileDialog>,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
    fn OnOverwrite(
        &self,
        _: Ref<IFileDialog>,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<FDE_OVERWRITE_RESPONSE> {
        Ok(FDEOR_DEFAULT)
    }
}

fn paths(items: &IShellItemArray) -> windows::core::Result<Vec<String>> {
    unsafe {
        (0..items.GetCount()?)
            .map(|index| {
                let name = items.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                let path = name.to_string();
                CoTaskMemFree(Some(name.0.cast()));
                Ok(path?)
            })
            .collect()
    }
}

fn view_selection(dialog: &IFileOpenDialog) -> windows::core::Result<Vec<String>> {
    unsafe {
        let view = dialog
            .cast::<IServiceProvider>()?
            .QueryService::<IFolderView>(&IFolderView::IID)?;
        match view.Items::<IShellItemArray>(SVGIO_SELECTION) {
            Ok(items) => paths(&items),
            Err(error) if error.code() == ERROR_NOT_FOUND.to_hresult() => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }
}

fn validate(paths: &[String]) -> Result<(), &'static str> {
    if paths.iter().any(|path| {
        let path = Path::new(path);
        !path.is_dir() && !is_archive(path) && !nasdiag_tauri::client_zip::is_xlog(path)
    }) {
        return Err("请选择 TGZ、TGZ.TEMP、TAR.GZ 日志包或存放日志包的文件夹。");
    }
    Ok(())
}

// 文件对话框默认会进入所选目录或过滤掉混选中的目录。只接管原生「打开」
// 按钮的列表选择，文件名输入框提交与双击目录导航继续由 Shell 处理。
unsafe extern "system" fn confirm_selection(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        // Show 同步持有事件订阅。WM_NCDESTROY 或 Show 返回后会解除子类化。
        let events = &*(data as *const DialogEvents_Impl);
        if message == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(window, Some(confirm_selection), id);
            events.selection.window.set(HWND::default());
        }
        if message == WM_COMMAND && wparam.0 == IDOK.0 as usize {
            let focus = GetFocus();
            let typing = GetDlgItem(Some(window), 1148)
                .is_ok_and(|edit| focus == edit || IsChild(edit, focus).as_bool());
            if !typing {
                let selection = view_selection(&events.dialog);
                let error = match selection {
                    Ok(paths) if !paths.is_empty() => {
                        let result = validate(&paths).and_then(|()| {
                            let cancel = GetDlgItem(Some(window), IDCANCEL.0)
                                .map_err(|_| "无法确认系统选择，请重新打开后重试。")?;
                            PostMessageW(
                                Some(window),
                                WM_COMMAND,
                                WPARAM(IDCANCEL.0 as usize),
                                LPARAM(cancel.0 as isize),
                            )
                            .map_err(|_| "无法确认系统选择，请重新打开后重试。")?;
                            events.selection.paths.replace(paths);
                            Ok(())
                        });
                        match result {
                            Ok(()) => return LRESULT(0),
                            Err(error) => Some(HSTRING::from(error)),
                        }
                    }
                    Ok(_) => None,
                    Err(error) => Some(HSTRING::from(format!(
                        "无法读取所选路径，请重新选择：{error}"
                    ))),
                };
                if let Some(error) = error {
                    MessageBoxW(Some(window), &error, w!("NAS诊断助手"), MB_ICONWARNING);
                    return LRESULT(0);
                }
            }
        }
        DefSubclassProc(window, message, wparam, lparam)
    }
}

pub fn pick(owner: HWND) -> Result<Vec<String>, String> {
    let results = unsafe { show(owner) }
        .map_err(|error| format!("无法打开系统选择器或读取所选路径：{error}"))?;
    validate(&results)?;
    Ok(results)
}

unsafe fn show(owner: HWND) -> windows::core::Result<Vec<String>> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_ALLOWMULTISELECT
                | FOS_FORCEFILESYSTEM
                | FOS_NOCHANGEDIR
                | FOS_NODEREFERENCELINKS
                | FOS_DONTADDTORECENT,
        )?;
        dialog.SetTitle(w!("选择日志包或存放日志包的文件夹"))?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("日志包"),
            pszSpec: w!("*.tgz;*.tgz*.temp;*.tar.gz;*.zip;*.xlog"),
        }])?;
        let selection = Rc::new(Selection::default());
        let events: IFileDialogEvents = DialogEvents {
            dialog: dialog.clone(),
            selection: selection.clone(),
        }
        .into();
        let cookie = dialog.Advise(&events)?;
        let result = dialog.Show(Some(owner));
        let window = selection.window.get();
        if window != HWND::default() {
            let _ = RemoveWindowSubclass(window, Some(confirm_selection), 1);
        }
        dialog.Unadvise(cookie)?;
        if let Some(error) = selection.setup_error.take() {
            return Err(error);
        }
        match result {
            Ok(()) => paths(&dialog.GetResults()?),
            Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => {
                Ok(selection.paths.take())
            }
            Err(error) => Err(error),
        }
    }
}
