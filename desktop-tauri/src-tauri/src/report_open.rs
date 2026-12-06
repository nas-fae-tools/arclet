use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use nasdiag_tauri::{engine::Engine, paths};
use std::path::PathBuf;
use windows::{
    Win32::{
        UI::Shell::ShellExecuteW,
        UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW},
    },
    core::{HSTRING, w},
};

const PREFIX: &str = "nasdiag-tauri-report://open-folder/";

fn decode_path(value: &str) -> Result<PathBuf, String> {
    let bytes = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| "旧报告链接无效。")?;
    if URL_SAFE_NO_PAD.encode(&bytes) != value {
        return Err("旧报告链接无效。".into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "旧报告链接无效。")?;
    let path = PathBuf::from(&text);
    if !path.is_absolute() || text.contains('\0') || text.starts_with(r"\\") {
        return Err("旧报告链接无效。".into());
    }
    Ok(path)
}

pub fn route_protocol() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--open-report-folder")) {
        return false;
    }
    let result = (|| {
        let uri = args
            .next()
            .and_then(|arg| arg.into_string().ok())
            .ok_or("缺少报告链接。")?;
        let test = match (
            args.next(),
            args.next(),
            args.next(),
            args.next(),
            args.next(),
        ) {
            (None, None, None, None, None) => None,
            (Some(data_option), Some(data), Some(test_option), Some(root), None)
                if data_option == "--data-dir" && test_option == "--installer-test-root" =>
            {
                let root = PathBuf::from(root);
                crate::update_apply::test_root(&root)?;
                let data = PathBuf::from(data);
                if !crate::update_apply::same(&data, &root.join("data")) {
                    return Err("安装验证数据目录不一致。".into());
                }
                crate::update_apply::installation(
                    &std::env::current_exe().map_err(|e| e.to_string())?,
                    Some(&root),
                )?;
                Some(data)
            }
            _ => return Err("报告链接包含多余参数。".into()),
        };
        let native = uri.strip_prefix(PREFIX).map(|id| (id, false)).or_else(|| {
            uri.strip_prefix("nasdiag-tauri-report://locate-source/")
                .map(|id| (id, true))
        });
        let (path, select) = if let Some((id, select)) = native {
            if !paths::valid_report_task_id(id) {
                return Err("报告链接无效。".into());
            }
            let data = match &test {
                Some(data) => data.join("rust-v1"),
                None => PathBuf::from(
                    std::env::var_os("LOCALAPPDATA").ok_or("无法获取本地应用数据目录。")?,
                )
                .join("com.ugreen.fae.nasdiag.tauri")
                .join("rust-v1"),
            };
            (
                if select {
                    Engine::report_source(&data, id)?
                } else {
                    Engine::report_directory(&data, id)?
                },
                select,
            )
        } else if let Some(encoded) = uri.strip_prefix("ugreen-nasdiag-report://locate-source/") {
            let (output, source) = encoded.split_once('/').ok_or("旧报告链接无效。")?;
            let data = test.map_or_else(crate::installer::legacy_data, Ok)?;
            (
                Engine::legacy_report_source(&data, &decode_path(output)?, &decode_path(source)?)?,
                true,
            )
        } else if let Some(encoded) = uri.strip_prefix("ugreen-nasdiag-report://open-folder/") {
            let requested = decode_path(encoded)?;
            let data = test.map_or_else(crate::installer::legacy_data, Ok)?;
            (Engine::legacy_report(&data, &requested)?, false)
        } else {
            return Err("报告链接无效，请重新分析。".into());
        };
        if select {
            return tauri_plugin_opener::reveal_item_in_dir(&path)
                .map_err(|error| format!("无法在资源管理器定位日志包：{error}"));
        }
        let directory = HSTRING::from(path.as_os_str());
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("explore"),
                &directory,
                None,
                None,
                windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
            )
        };
        if result.0 as isize <= 32 {
            return Err(format!("资源管理器无法打开目录（{}）。", result.0 as isize));
        }
        Ok(())
    })();
    if let Err(error) = result {
        unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(error),
                w!("打开日志目录"),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
    true
}

mod browser {
    use std::{
        path::Path,
        sync::Mutex,
        time::{Duration, Instant},
    };
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM},
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            UI::{
                Accessibility::{
                    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement,
                    IUIAutomationSelectionItemPattern, IUIAutomationValuePattern,
                    TreeScope_Descendants, UIA_CONTROLTYPE_ID, UIA_ControlTypePropertyId,
                    UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_SelectionItemPatternId,
                    UIA_TabItemControlTypeId, UIA_ValuePatternId,
                },
                Shell::{ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW},
                WindowsAndMessaging::{
                    EnumWindows, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
                    IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
                },
            },
        },
        core::{BOOL, Interface, PWSTR, w},
    };
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        },
    };

    pub(crate) static OPEN_GATE: Mutex<()> = Mutex::new(());
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }

    fn association() -> Option<String> {
        let mut buffer = vec![0_u16; 32768];
        let mut len = buffer.len() as u32;
        unsafe {
            AssocQueryStringW(
                ASSOCF_NONE,
                ASSOCSTR_EXECUTABLE,
                w!(".html"),
                None,
                Some(PWSTR(buffer.as_mut_ptr())),
                &mut len,
            )
            .ok()
            .ok()?;
        }
        Some(String::from_utf16_lossy(
            &buffer[..len.saturating_sub(1) as usize],
        ))
    }

    fn process_path(window: HWND) -> Option<String> {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut pid));
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let mut buffer = vec![0; 32768];
            let mut len = buffer.len() as u32;
            let result = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len);
            CloseHandle(handle);
            (result != 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
        }
    }

    fn elements(
        automation: &IUIAutomation,
        root: &IUIAutomationElement,
        kind: UIA_CONTROLTYPE_ID,
    ) -> windows::core::Result<Vec<IUIAutomationElement>> {
        unsafe {
            let condition =
                automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &kind.0.into())?;
            let matches = root.FindAll(TreeScope_Descendants, &condition)?;
            Ok((0..matches.Length()?.min(300))
                .filter_map(|index| matches.GetElement(index).ok())
                .collect())
        }
    }

    // 只读浏览器界面的地址栏。HTML 文档里的输入框即使值相同也不能确认报告。
    fn browser_control(
        automation: &IUIAutomation,
        element: &IUIAutomationElement,
        root: &IUIAutomationElement,
    ) -> bool {
        unsafe {
            let Ok(walker) = automation.ControlViewWalker() else {
                return false;
            };
            let mut element = element.clone();
            for _ in 0..24 {
                if automation
                    .CompareElements(&element, root)
                    .is_ok_and(|same| same.as_bool())
                {
                    return true;
                }
                if element.CurrentControlType().ok() == Some(UIA_DocumentControlTypeId) {
                    return false;
                }
                let Ok(parent) = walker.GetParentElement(&element) else {
                    return false;
                };
                element = parent;
            }
        }
        false
    }

    fn same_address(address: &str, path: &Path) -> bool {
        let with_scheme;
        let address = if address.as_bytes().get(1..3) == Some(b":/") {
            with_scheme = format!("file:///{address}");
            with_scheme.as_str()
        } else {
            address
        };
        tauri::Url::parse(address)
            .ok()
            .filter(|url| {
                url.scheme() == "file"
                    && url.host_str().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
            })
            .and_then(|url| url.to_file_path().ok())
            .is_some_and(|candidate| {
                candidate
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&path.to_string_lossy())
            })
    }

    fn address_matches(
        automation: &IUIAutomation,
        root: &IUIAutomationElement,
        path: &Path,
    ) -> bool {
        elements(automation, root, UIA_EditControlTypeId)
            .unwrap_or_default()
            .iter()
            .any(|edit| {
                if !browser_control(automation, edit, root) {
                    return false;
                }
                let name = unsafe { edit.CurrentName() }
                    .unwrap_or_default()
                    .to_string()
                    .to_lowercase();
                let id = unsafe { edit.CurrentAutomationId() }
                    .unwrap_or_default()
                    .to_string()
                    .to_lowercase();
                if !["address", "urlbar", "地址"]
                    .iter()
                    .any(|key| name.contains(key) || id.contains(key))
                {
                    return false;
                }
                unsafe {
                    edit.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                        .and_then(|value| value.CurrentValue())
                        .is_ok_and(|value| same_address(&value.to_string(), path))
                }
            })
    }

    pub fn reuse(path: &Path, verify: impl Fn() -> Result<(), String>) -> Result<bool, String> {
        let Some(exe) = association() else {
            return Ok(false);
        };
        if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
            return Ok(false);
        }
        let _com = Com;
        let Ok(automation) = (unsafe {
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
        }) else {
            return Ok(false);
        };
        let Ok(timeout) = automation.cast::<IUIAutomation2>() else {
            return Ok(false);
        };
        unsafe {
            if timeout
                .SetConnectionTimeout(500)
                .and_then(|()| timeout.SetTransactionTimeout(600))
                .is_err()
            {
                return Ok(false);
            }
        }
        let mut windows = Vec::<HWND>::new();
        unsafe extern "system" fn visible(window: HWND, param: LPARAM) -> BOOL {
            if unsafe { IsWindowVisible(window).as_bool() } {
                unsafe { &mut *(param.0 as *mut Vec<HWND>) }.push(window);
            }
            BOOL(1)
        }
        unsafe {
            let _ = EnumWindows(
                Some(visible),
                LPARAM((&mut windows as *mut Vec<HWND>) as isize),
            );
        }
        let output = path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .unwrap_or_default();
        let title = format!("系统日志分析报告 · {}", output.to_string_lossy());
        let budget = Instant::now();
        for hwnd in windows {
            if budget.elapsed() > Duration::from_secs(3) {
                break;
            }
            if !process_path(hwnd).is_some_and(|path| path.eq_ignore_ascii_case(&exe)) {
                continue;
            }
            let Ok(root) = (unsafe { automation.ElementFromHandle(hwnd) }) else {
                continue;
            };
            let Ok(tabs) = elements(&automation, &root, UIA_TabItemControlTypeId) else {
                continue;
            };
            let mut previous = None;
            let mut candidates = Vec::new();
            for tab in tabs {
                if !browser_control(&automation, &tab, &root) {
                    continue;
                }
                let Ok(selection) = (unsafe {
                    tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                        UIA_SelectionItemPatternId,
                    )
                }) else {
                    continue;
                };
                let selected =
                    unsafe { selection.CurrentIsSelected() }.is_ok_and(|yes| yes.as_bool());
                if selected {
                    previous = Some(selection.clone());
                }
                let name = unsafe { tab.CurrentName() }.unwrap_or_default().to_string();
                if name == title
                    || name
                        .strip_prefix(&title)
                        .is_some_and(|suffix| suffix.starts_with(" - "))
                {
                    if selected {
                        candidates.insert(0, (selection, true));
                    } else {
                        candidates.push((selection, false));
                    }
                }
            }
            let Some(previous) = previous else { continue };
            for (tab, selected) in candidates {
                if budget.elapsed() > Duration::from_secs(3) {
                    break;
                }
                if !selected && unsafe { tab.Select() }.is_err() {
                    continue;
                }
                let until = Instant::now() + Duration::from_millis(450);
                let matched = loop {
                    if address_matches(&automation, &root, path) {
                        break true;
                    }
                    if Instant::now() >= until {
                        break false;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                };
                if matched {
                    if let Err(err) = verify() {
                        if !selected {
                            unsafe {
                                let _ = previous.Select();
                            }
                        }
                        return Err(err);
                    }
                    unsafe {
                        if IsIconic(hwnd).as_bool() {
                            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                        }
                        if !SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() != hwnd {
                            return Err("已找到报告标签，请在浏览器中切回查看。".into());
                        }
                    }
                    return Ok(true);
                }
                if !selected {
                    unsafe {
                        let _ = previous.Select();
                    }
                }
            }
        }
        Ok(false)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn checks_complete_file_address() {
            let path = Path::new(r"C:\Review\report #1.html");
            assert!(same_address("file:///C:/Review/report%20%231.html", path));
            assert!(!same_address("file:///C:/Other/report%20%231.html", path));
            assert!(!same_address(
                "https://localhost/Review/report%20%231.html",
                path
            ));
        }
    }
}

pub(crate) use browser::{OPEN_GATE, reuse};
