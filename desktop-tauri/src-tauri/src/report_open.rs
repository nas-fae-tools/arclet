use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use nasdiag_tauri::{engine::Engine, paths};
use std::path::{Path, PathBuf};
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
    use windows::Win32::System::Ole::{
        SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElement, SafeArrayGetElemsize,
        SafeArrayGetLBound, SafeArrayGetUBound,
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
                    IUIAutomationInvokePattern, IUIAutomationScrollItemPattern,
                    IUIAutomationSelectionItemPattern, IUIAutomationValuePattern,
                    TreeScope_Descendants, UIA_AutomationIdPropertyId, UIA_ButtonControlTypeId,
                    UIA_CONTROLTYPE_ID, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
                    UIA_InvokePatternId, UIA_ScrollItemPatternId, UIA_SelectionItemPatternId,
                    UIA_TabItemControlTypeId, UIA_ValuePatternId,
                },
                Input::KeyboardAndMouse::VK_F5,
                Shell::{ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW},
                WindowsAndMessaging::{
                    EnumWindows, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
                    IsWindowVisible, PostMessageW, SW_RESTORE, SW_SHOWMINNOACTIVE,
                    SetForegroundWindow, ShowWindowAsync, WM_KEYDOWN, WM_KEYUP,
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
        anchor: Option<String>,
        version: ReportInfo,
        result: OnceLock<Result<(), String>>,
    }

    struct Shown {
        version: ReportInfo,
        title: String,
        tab: TabId,
    }

    struct TabId {
        window: isize,
        pid: u32,
        runtime: Option<Vec<i32>>,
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

    pub(super) fn association() -> Option<String> {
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

    fn window_pid(window: HWND) -> u32 {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut pid));
        }
        pid
    }

    fn process_path(window: HWND) -> Option<String> {
        let pid = window_pid(window);
        unsafe {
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
                // 切换标签时，浏览器会即时销毁旧控件，继续检查其余同级控件。
                let Ok(control) = element.CurrentControlType() else {
                    continue;
                };
                if control == kind {
                    found.push(element.clone());
                    if found.len() >= 300 {
                        break;
                    }
                }
                if control == UIA_DocumentControlTypeId {
                    continue;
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
                    .display()
                    .to_string()
                    .to_lowercase();
                let id = unsafe { edit.CurrentAutomationId() }
                    .unwrap_or_default()
                    .display()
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
                        .is_ok_and(|value| same_address(&value.display().to_string(), path))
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
                    .display()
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
            anchor: Option<&'a str>,
        },
    }

    impl Probe<'_> {
        fn accepts(self, active: bool, name: &str, title: &str) -> bool {
            let previous = match self {
                Self::Confirm if !active => return false,
                Self::Confirm => None,
                Self::Activate { previous, .. } => previous,
            };
            title_matches(name, title)
                || title_matches(name, LEGACY_TITLE)
                || previous.is_some_and(|entry| title_matches(name, &entry.title))
        }
    }

    const SWITCHED: &str = "浏览器标签已切换，请重新打开报告。";
    const SMART_ERROR: &str = "报告已打开，无法自动定位 SMART，请在“存储与磁盘”中查看异常盘。";

    // UIA 返回的 SAFEARRAY 归调用方所有。只跨请求保存整数，COM 元素留在当前线程。
    fn runtime_id(element: &IUIAutomationElement) -> Option<Vec<i32>> {
        unsafe {
            let array = element.GetRuntimeId().ok()?;
            if array.is_null() {
                return None;
            }
            let read = || {
                if SafeArrayGetDim(array) != 1 || SafeArrayGetElemsize(array) != 4 {
                    return None;
                }
                let first = SafeArrayGetLBound(array, 1).ok()?;
                let last = SafeArrayGetUBound(array, 1).ok()?;
                (first..=last)
                    .map(|index| {
                        let mut value = 0i32;
                        SafeArrayGetElement(array, &index, (&raw mut value).cast()).ok()?;
                        Some(value)
                    })
                    .collect()
            };
            let id = read();
            let _ = SafeArrayDestroy(array);
            id
        }
    }

    fn can_inspect_window(hwnd: HWND) -> bool {
        unsafe { IsWindowVisible(hwnd).as_bool() }
    }

    fn restore_window(hwnd: HWND, deadline: Instant) -> Result<(), String> {
        unsafe {
            if !IsIconic(hwnd).as_bool() {
                return Ok(());
            }
            if !ShowWindowAsync(hwnd, SW_RESTORE).as_bool() {
                return Err(ACTIVATE_ERROR.into());
            }
            while IsIconic(hwnd).as_bool() {
                if Instant::now() >= deadline {
                    return Err(ACTIVATE_ERROR.into());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Ok(())
    }

    fn selected(tab: &IUIAutomationSelectionItemPattern) -> bool {
        unsafe { tab.CurrentIsSelected() }.is_ok_and(|value| value.as_bool())
    }

    // 仅在核对过路径的报告文档中查找 SMART 行，不向地址栏输入内容或发送全局按键。
    fn report_document(
        automation: &IUIAutomation,
        root: &IUIAutomationElement,
        path: &Path,
        deadline: Instant,
    ) -> Option<IUIAutomationElement> {
        elements(automation, root, UIA_DocumentControlTypeId, deadline)
            .ok()?
            .into_iter()
            .find(|doc| unsafe {
                doc.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    .and_then(|value| value.CurrentValue())
                    .is_ok_and(|value| same_address(&value.display().to_string(), path))
            })
    }

    fn locate_smart(
        automation: &IUIAutomation,
        root: &IUIAutomationElement,
        path: &Path,
        anchor: &str,
        old_document: Option<Vec<i32>>,
        selection: &IUIAutomationSelectionItemPattern,
        verify: &impl Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(3);
        let condition = unsafe {
            automation.CreatePropertyCondition(UIA_AutomationIdPropertyId, &anchor.into())
        }
        .map_err(|_| SMART_ERROR)?;
        loop {
            if Instant::now() >= deadline {
                return Err(SMART_ERROR.into());
            }
            if !selected(selection) {
                return Err(SWITCHED.into());
            }
            if let Some(doc) = report_document(automation, root, path, deadline)
                && (old_document.is_none() || runtime_id(&doc) != old_document)
                && let Ok(row) = unsafe { doc.FindFirst(TreeScope_Descendants, &condition) }
            {
                verify()?;
                if !selected(selection) {
                    return Err(SWITCHED.into());
                }
                unsafe {
                    row.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(
                        UIA_ScrollItemPatternId,
                    )
                    .and_then(|item| item.ScrollIntoView())
                }
                .map_err(|_| SMART_ERROR)?;
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(60));
        }
    }

    fn probe_window(
        automation: &IUIAutomation,
        hwnd: HWND,
        path: &Path,
        title: &str,
        mode: Probe<'_>,
        deadline: Instant,
        verify: &impl Fn() -> Result<(), String>,
    ) -> Result<Option<TabId>, String> {
        let Ok(root) = (unsafe { automation.ElementFromHandle(hwnd) }) else {
            return Ok(None);
        };
        let previous = match mode {
            Probe::Activate { previous, .. } => previous,
            Probe::Confirm => None,
        };
        let mut original = None;
        let mut candidates = Vec::new();
        for tab in
            elements(automation, &root, UIA_TabItemControlTypeId, deadline).unwrap_or_default()
        {
            if Instant::now() >= deadline {
                break;
            }
            let Ok(selection) = (unsafe {
                tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                    UIA_SelectionItemPatternId,
                )
            }) else {
                continue;
            };
            let active = selected(&selection);
            if active {
                original = Some(selection.clone());
            }
            let Ok(name) = (unsafe { tab.CurrentName() }) else {
                continue;
            };
            let name = name.display().to_string();
            if mode.accepts(active, &name, title) {
                let id = TabId {
                    window: hwnd.0 as isize,
                    pid: window_pid(hwnd),
                    runtime: runtime_id(&tab),
                };
                let known = previous.is_some_and(|entry| {
                    entry.tab.window == id.window
                        && id.runtime.is_some()
                        && id.runtime == entry.tab.runtime
                });
                candidates.push((!known, !active, selection, id));
            }
        }
        let Some(original) = original else {
            return Ok(None);
        };
        candidates.sort_by_key(|(unknown, background, ..)| (*unknown, *background));
        for (_, background, selection, id) in candidates {
            if Instant::now() >= deadline {
                break;
            }
            if background {
                verify()?;
                if !selected(&original) {
                    return Err(SWITCHED.into());
                }
                if unsafe { selection.Select() }.is_err() {
                    continue;
                }
            }
            // 切换后才能读取该标签的地址栏。用户中途切走时，停止探测并保留用户选择。
            if !selected(&selection) {
                return Err(SWITCHED.into());
            }
            if !address_matches(automation, &root, path, deadline) {
                if background {
                    if !selected(&selection) {
                        return Err(SWITCHED.into());
                    }
                    unsafe { original.Select() }.map_err(|_| SWITCHED)?;
                }
                continue;
            }
            verify()?;
            if !selected(&selection) || !can_inspect_window(hwnd) {
                return Err(SWITCHED.into());
            }
            let Probe::Activate {
                refresh, anchor, ..
            } = mode
            else {
                return Ok(Some(id));
            };
            restore_window(hwnd, deadline)?;
            if unsafe { GetForegroundWindow() != hwnd && !SetForegroundWindow(hwnd).as_bool() } {
                return Err(ACTIVATE_ERROR.into());
            }
            let old_document = if refresh && anchor.is_some() {
                report_document(automation, &root, path, deadline).and_then(|doc| runtime_id(&doc))
            } else {
                None
            };
            if refresh {
                verify()?;
                if !address_matches(automation, &root, path, deadline)
                    || !selected(&selection)
                    || !(reload(automation, &root, deadline) || reload_with_key(hwnd))
                {
                    return Err(ACTIVATE_ERROR.into());
                }
            }
            if let Some(anchor) = anchor {
                locate_smart(
                    automation,
                    &root,
                    path,
                    anchor,
                    old_document,
                    &selection,
                    verify,
                )?;
            }
            return Ok(Some(id));
        }
        Ok(None)
    }

    fn find_tab(
        path: &Path,
        title: &str,
        mode: Probe<'_>,
        deadline: Instant,
        verify: &impl Fn() -> Result<(), String>,
    ) -> Result<Option<TabId>, String> {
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
            if can_inspect_window(window) {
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
            windows.sort_by_key(|window| window.0 as isize != entry.tab.window);
        }
        for hwnd in windows {
            if Instant::now() >= deadline {
                break;
            }
            if !process_path(hwnd).is_some_and(|path| path.eq_ignore_ascii_case(&exe)) {
                continue;
            }
            // Edge 最小化后会移除 UIA 标签树。只预先恢复本进程已核实过的窗口。
            let restore = matches!(mode, Probe::Activate { previous: Some(entry), .. }
                if entry.tab.window == hwnd.0 as isize && entry.tab.pid == window_pid(hwnd))
                && unsafe { IsIconic(hwnd).as_bool() };
            if restore {
                verify()?;
                restore_window(hwnd, deadline)?;
            }
            let result = probe_window(&automation, hwnd, path, title, mode, deadline, verify);
            if restore && matches!(result, Ok(None)) {
                unsafe {
                    let _ = ShowWindowAsync(hwnd, SW_SHOWMINNOACTIVE);
                }
            }
            if let Some(tab) = result? {
                return Ok(Some(tab));
            }
        }
        Ok(None)
    }

    pub fn open(
        path: &Path,
        version: ReportInfo,
        anchor: Option<&str>,
        verify: impl Fn() -> Result<(), String>,
        shell: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let key = path.to_string_lossy().to_lowercase();
        let pending = {
            let mut requests = PENDING.lock().unwrap();
            if let Some(request) = requests.iter().find(|request| {
                request.path == key
                    && request.version == version
                    && request.anchor.as_deref() == anchor
            }) {
                let request = request.clone();
                drop(requests);
                return request.result.wait().clone();
            }
            let request = Arc::new(Pending {
                path: key.clone(),
                anchor: anchor.map(str::to_owned),
                version: version.clone(),
                result: OnceLock::new(),
            });
            requests.push(request.clone());
            request
        };
        let result = (|| {
            // 串行激活或交给系统打开，避免多个请求同时改变浏览器前台内容。
            let mut shown = SHOWN.lock().unwrap();
            verify()?;
            let title = read_title(path)?;
            let previous = shown.get(&key);
            let refresh = previous.is_some_and(|entry| entry.version != version);
            let mode = Probe::Activate {
                previous,
                refresh,
                anchor,
            };
            let mut tab = find_tab(
                path,
                &title,
                mode,
                Instant::now() + Duration::from_secs(3),
                &verify,
            )?;
            if tab.is_none() {
                verify()?;
                shell()?;
                // Shell 交接后仅短时间确认当前标签，避免探测影响无关窗口。
                let until = Instant::now() + Duration::from_secs(1);
                while Instant::now() < until {
                    verify()?;
                    tab = find_tab(path, &title, Probe::Confirm, until, &verify)?;
                    if tab.is_some() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(80));
                }
            }
            if let Some(tab) = tab {
                verify()?;
                shown.insert(
                    key,
                    Shown {
                        version,
                        title,
                        tab,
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
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, ShowWindow,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW,
        };

        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                let _ = unsafe { DestroyWindow(self.0) };
            }
        }

        #[test]
        fn inspects_minimized_windows_without_restoring_them() {
            // 工具窗口保持在屏幕外，且不会抢走交互桌面的焦点。
            let window = TestWindow(unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!("报告窗口状态测试"),
                    WS_OVERLAPPEDWINDOW,
                    -20_000,
                    -20_000,
                    320,
                    200,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap()
            });
            assert!(!can_inspect_window(window.0));
            unsafe {
                let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
            }
            assert!(can_inspect_window(window.0));
            unsafe {
                let _ = ShowWindow(window.0, SW_SHOWMINNOACTIVE);
            }
            assert!(unsafe { IsIconic(window.0).as_bool() });
            assert!(can_inspect_window(window.0));
            assert!(unsafe { IsIconic(window.0).as_bool() });
        }

        #[test]
        fn only_explicit_open_can_select_background_reports() {
            let title = "SN123 - Report";
            let name = "SN123 - Report - Browser";
            assert!(!Probe::Confirm.accepts(false, name, title));
            assert!(Probe::Confirm.accepts(true, name, title));
            for anchor in [None, Some("disk-hdd-1")] {
                let mode = Probe::Activate {
                    previous: None,
                    refresh: false,
                    anchor,
                };
                assert!(mode.accepts(false, name, title));
                assert!(!mode.accepts(false, "SN123 - Other", title));
            }
        }

        #[test]
        fn checks_complete_file_address() {
            let path = Path::new(r"C:\Review/report #1.html");
            assert!(same_address(
                "file:///C:/Review/report%20%231.html#disk-hdd-1",
                path
            ));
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

// 让默认 HTML 浏览器直接收到带盘位片段的 URL，避免 Shell 先把它还原成本地文件名。
pub(crate) fn html_browser() -> Option<String> {
    browser::association().filter(|exe| {
        let path = Path::new(exe);
        path.is_absolute()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            && path.is_file()
    })
}
