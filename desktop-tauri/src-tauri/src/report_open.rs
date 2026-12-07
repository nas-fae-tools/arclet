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
    use nasdiag_tauri::paths::ReportInfo;
    use std::{
        collections::HashMap,
        io::Read,
        path::Path,
        sync::{Arc, LazyLock, Mutex, OnceLock},
        time::{Duration, Instant},
    };
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, WPARAM},
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            UI::{
                Accessibility::{
                    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement,
                    IUIAutomationInvokePattern, IUIAutomationSelectionItemPattern,
                    IUIAutomationValuePattern, UIA_ButtonControlTypeId, UIA_CONTROLTYPE_ID,
                    UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_InvokePatternId,
                    UIA_SelectionItemPatternId, UIA_TabItemControlTypeId, UIA_ValuePatternId,
                },
                Input::KeyboardAndMouse::VK_F5,
                Shell::{ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW},
                WindowsAndMessaging::{
                    EnumWindows, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
                    IsWindowVisible, PostMessageW, SW_RESTORE, SW_SHOWMINNOACTIVE,
                    SW_SHOWNOACTIVATE, SetForegroundWindow, ShowWindowAsync, WM_KEYDOWN, WM_KEYUP,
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

    static SHOWN: LazyLock<Mutex<ShownReports>> = LazyLock::new(|| Mutex::new(HashMap::new()));
    static PENDING: Mutex<Vec<Arc<Pending>>> = Mutex::new(Vec::new());

    struct Pending {
        path: String,
        version: ReportInfo,
        result: OnceLock<Result<(), String>>,
    }

    struct Shown {
        version: ReportInfo,
        title: String,
        window: isize,
    }

    type ShownReports = HashMap<String, Shown>;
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

    // 跳过整个网页子树。只使用浏览器标签、地址栏和刷新按钮，避免误认报告内控件。
    fn elements(
        automation: &IUIAutomation,
        root: &IUIAutomationElement,
        kind: UIA_CONTROLTYPE_ID,
        deadline: Instant,
    ) -> windows::core::Result<Vec<IUIAutomationElement>> {
        unsafe {
            let walker = automation.ControlViewWalker()?;
            let mut pending = vec![root.clone()];
            let mut found = Vec::new();
            while let Some(element) = pending.pop() {
                if Instant::now() >= deadline {
                    break;
                }
                let control = element.CurrentControlType()?;
                if control == UIA_DocumentControlTypeId {
                    continue;
                }
                if control == kind {
                    found.push(element.clone());
                    if found.len() >= 300 {
                        break;
                    }
                }
                let mut child = walker.GetFirstChildElement(&element);
                while let Ok(element) = child {
                    if Instant::now() >= deadline {
                        break;
                    }
                    child = walker.GetNextSiblingElement(&element);
                    pending.push(element);
                }
            }
            Ok(found)
        }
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
                url.scheme() == "file" && url.host_str().is_none() && url.query().is_none()
            })
            .and_then(|url| url.to_file_path().ok())
            .is_some_and(|candidate| {
                candidate
                    .to_string_lossy()
                    .replace('/', "\\")
                    .eq_ignore_ascii_case(&path.to_string_lossy().replace('/', "\\"))
            })
    }

    fn address_matches(
        automation: &IUIAutomation,
        root: &IUIAutomationElement,
        path: &Path,
        deadline: Instant,
    ) -> bool {
        elements(automation, root, UIA_EditControlTypeId, deadline)
            .unwrap_or_default()
            .iter()
            .any(|edit| {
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

    fn reload(automation: &IUIAutomation, root: &IUIAutomationElement, deadline: Instant) -> bool {
        elements(automation, root, UIA_ButtonControlTypeId, deadline)
            .unwrap_or_default()
            .iter()
            .any(|button| unsafe {
                let name = button
                    .CurrentName()
                    .unwrap_or_default()
                    .to_string()
                    .to_lowercase();
                ["刷新", "重新加载", "reload", "refresh"]
                    .iter()
                    .any(|label| name.starts_with(label))
                    && button
                        .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                        .and_then(|pattern| pattern.Invoke())
                        .is_ok()
            })
    }

    fn reload_with_key(hwnd: HWND) -> bool {
        // 某些 Edge 构建的刷新按钮不公开 Invoke。仅向已核对的浏览器窗口投递刷新键。
        let key = WPARAM(VK_F5.0 as usize);
        unsafe {
            GetForegroundWindow() == hwnd
                && PostMessageW(Some(hwnd), WM_KEYDOWN, key, LPARAM(0x003f0001)).is_ok()
                && PostMessageW(
                    Some(hwnd),
                    WM_KEYUP,
                    key,
                    LPARAM(0xc03f0001_u32 as i32 as isize),
                )
                .is_ok()
        }
    }

    const LEGACY_TITLE: &str = "系统日志分析报告";
    const ACTIVATE_ERROR: &str = "报告已在浏览器中打开，但无法激活或刷新，请切换到浏览器查看。";

    fn read_title(path: &Path) -> Result<String, String> {
        let mut head = Vec::new();
        std::fs::File::open(path)
            .and_then(|file| file.take(8192).read_to_end(&mut head))
            .map_err(|err| format!("无法读取报告标题：{err}"))?;
        let head = String::from_utf8_lossy(&head);
        let lower = head.to_ascii_lowercase();
        let Some(start) = lower.find("<title>").map(|start| start + "<title>".len()) else {
            return Ok(LEGACY_TITLE.into());
        };
        let Some(end) = lower[start..].find("</title>").map(|end| start + end) else {
            return Ok(LEGACY_TITLE.into());
        };
        Ok(head[start..end]
            .trim()
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#34;", "\"")
            .replace("&#39;", "'")
            .replace("&apos;", "'")
            .replace("&amp;", "&"))
    }

    fn title_matches(name: &str, title: &str) -> bool {
        name == title
            || name
                .strip_prefix(title)
                .is_some_and(|suffix| suffix.starts_with(" - "))
    }

    #[derive(Clone, Copy)]
    enum Probe<'a> {
        Confirm,
        Activate {
            previous: Option<&'a Shown>,
            refresh: bool,
        },
    }

    fn probe_window(
        automation: &IUIAutomation,
        hwnd: HWND,
        path: &Path,
        title: &str,
        mode: Probe<'_>,
        deadline: Instant,
        verify: &impl Fn() -> Result<(), String>,
    ) -> Result<bool, String> {
        let Ok(mut root) = (unsafe { automation.ElementFromHandle(hwnd) }) else {
            return Ok(false);
        };
        let previous = match mode {
            Probe::Activate { previous, .. } => previous,
            Probe::Confirm => None,
        };
        let matches_title = |name: &str| {
            title_matches(name, title)
                || title_matches(name, LEGACY_TITLE)
                || previous.is_some_and(|entry| title_matches(name, &entry.title))
        };
        let minimized = unsafe { IsIconic(hwnd).as_bool() };
        if minimized {
            // 最小化时标题栏可能是另一页，恢复窗口后才能核对其后台标签。
            unsafe {
                let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
            }
            let until = deadline.min(Instant::now() + Duration::from_millis(500));
            while unsafe { IsIconic(hwnd).as_bool() } && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(40));
            }
            if let Ok(restored) = unsafe { automation.ElementFromHandle(hwnd) } {
                root = restored;
            }
        }

        let mut matched = false;
        let result = (|| {
            let tabs =
                elements(automation, &root, UIA_TabItemControlTypeId, deadline).unwrap_or_default();
            let mut selected = None;
            let mut candidates = Vec::new();
            for tab in tabs {
                let Ok(selection) = (unsafe {
                    tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                        UIA_SelectionItemPatternId,
                    )
                }) else {
                    continue;
                };
                let name_matches =
                    unsafe { tab.CurrentName() }.is_ok_and(|name| matches_title(&name.to_string()));
                if unsafe { selection.CurrentIsSelected() }.is_ok_and(|yes| yes.as_bool()) {
                    selected = Some(selection.clone());
                    if name_matches {
                        candidates.insert(0, (selection, true));
                    }
                } else if name_matches && matches!(mode, Probe::Activate { .. }) {
                    candidates.push((selection, false));
                }
            }
            let Some(selected) = selected else {
                return Ok(false);
            };
            for (tab, active) in candidates {
                if Instant::now() >= deadline {
                    break;
                }
                if !active && unsafe { tab.Select() }.is_err() {
                    continue;
                }
                let until = deadline.min(Instant::now() + Duration::from_millis(500));
                loop {
                    if unsafe { tab.CurrentIsSelected() }.is_ok_and(|yes| yes.as_bool())
                        && address_matches(automation, &root, path, until)
                    {
                        if let Err(error) = verify() {
                            if !active {
                                unsafe {
                                    let _ = selected.Select();
                                }
                            }
                            return Err(error);
                        }
                        matched = true;
                        break;
                    }
                    if active || matches!(mode, Probe::Confirm) || Instant::now() >= until {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(40));
                }
                if matched {
                    break;
                }
                // 仅在候选仍为当前标签时还原，避免覆盖使用者刚做的切换。
                if !active && unsafe { tab.CurrentIsSelected() }.is_ok_and(|yes| yes.as_bool()) {
                    unsafe {
                        let _ = selected.Select();
                    }
                }
            }
            if !matched || matches!(mode, Probe::Confirm) {
                return Ok(matched);
            }
            unsafe {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                }
                if !SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() != hwnd {
                    return Err(ACTIVATE_ERROR.into());
                }
            }
            if matches!(mode, Probe::Activate { refresh: true, .. }) {
                verify()?;
                if !address_matches(automation, &root, path, deadline)
                    || !(reload(automation, &root, deadline) || reload_with_key(hwnd))
                {
                    return Err(ACTIVATE_ERROR.into());
                }
            }
            Ok(true)
        })();
        if minimized && !matched {
            unsafe {
                let _ = ShowWindowAsync(hwnd, SW_SHOWMINNOACTIVE);
            }
        }
        result
    }

    fn find_tab(
        path: &Path,
        title: &str,
        mode: Probe<'_>,
        deadline: Instant,
        verify: &impl Fn() -> Result<(), String>,
    ) -> Result<Option<isize>, String> {
        let Some(exe) = association() else {
            return Ok(None);
        };
        if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
            return Ok(None);
        }
        let _com = Com;
        let Ok(automation) = (unsafe {
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
        }) else {
            return Ok(None);
        };
        let Ok(timeout) = automation.cast::<IUIAutomation2>() else {
            return Ok(None);
        };
        unsafe {
            if timeout
                .SetConnectionTimeout(500)
                .and_then(|()| timeout.SetTransactionTimeout(600))
                .is_err()
            {
                return Ok(None);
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
        if let Probe::Activate {
            previous: Some(entry),
            ..
        } = mode
        {
            windows.sort_by_key(|window| window.0 as isize != entry.window);
        }
        for hwnd in windows {
            if Instant::now() >= deadline {
                break;
            }
            if !process_path(hwnd).is_some_and(|path| path.eq_ignore_ascii_case(&exe))
                || matches!(mode, Probe::Confirm) && unsafe { IsIconic(hwnd).as_bool() }
            {
                continue;
            }
            if probe_window(&automation, hwnd, path, title, mode, deadline, verify)? {
                return Ok(Some(hwnd.0 as isize));
            }
        }
        Ok(None)
    }

    pub fn open(
        path: &Path,
        version: ReportInfo,
        verify: impl Fn() -> Result<(), String>,
        shell: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let key = path.to_string_lossy().to_lowercase();
        let pending = {
            let mut requests = PENDING.lock().unwrap();
            if let Some(request) = requests
                .iter()
                .find(|request| request.path == key && request.version == version)
            {
                let request = request.clone();
                drop(requests);
                return request.result.wait().clone();
            }
            let request = Arc::new(Pending {
                path: key.clone(),
                version: version.clone(),
                result: OnceLock::new(),
            });
            requests.push(request.clone());
            request
        };
        let result = (|| {
            // 不同文件也需串行选标签，避免两个报告请求互相切换浏览器的地址栏。
            let mut shown = SHOWN.lock().unwrap();
            verify()?;
            let title = read_title(path)?;
            let previous = shown.get(&key);
            let refresh = previous.is_some_and(|entry| entry.version != version);
            let mode = Probe::Activate { previous, refresh };
            let mut window = find_tab(
                path,
                &title,
                mode,
                Instant::now() + Duration::from_secs(3),
                &verify,
            )?;
            if window.is_none() {
                verify()?;
                shell()?;
                // Shell 交接后仅短时间确认当前标签，避免探测影响无关窗口。
                let until = Instant::now() + Duration::from_secs(1);
                while Instant::now() < until {
                    verify()?;
                    window = find_tab(path, &title, Probe::Confirm, until, &verify)?;
                    if window.is_some() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(80));
                }
            }
            if let Some(window) = window {
                verify()?;
                shown.insert(
                    key,
                    Shown {
                        version,
                        title,
                        window,
                    },
                );
            }
            Ok(())
        })();
        let mut requests = PENDING.lock().unwrap();
        let _ = pending.result.set(result.clone());
        requests.retain(|request| !Arc::ptr_eq(request, &pending));
        result
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn checks_complete_file_address() {
            let path = Path::new(r"C:\Review/report #1.html");
            assert!(same_address("file:///C:/Review/report%20%231.html", path));
            assert!(same_address("C:/Review/report%20%231.html#disksec", path));
            assert!(!same_address(
                "file:///C:/Review/report%20%231.html?other",
                path
            ));
            assert!(!same_address("file:///C:/Other/report%20%231.html", path));
            assert!(!same_address(
                "https://localhost/Review/report%20%231.html",
                path
            ));
        }
    }
}

pub(crate) use browser::open;
