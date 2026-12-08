use crate::{
    Desktop,
    update::{self, Manifest},
};
use nasdiag_tauri::paths;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    ffi::{OsStr, c_void},
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0},
    Storage::FileSystem::{
        FILE_SHARE_READ, GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO,
        VerQueryValueW,
    },
    System::Threading::{
        CREATE_NO_WINDOW, CreateMutexW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject,
    },
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

const APP_ID: &str = "{92F5D547-7D7E-40D1-A724-3FC2D11A97B0}";
const RUNTIME: &str = "UGREEN-NAS-Diag-Tools";
const MAIN: &str = "UGREEN-NasDiag.exe";

pub(super) fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

pub(super) fn same(a: &Path, b: &Path) -> bool {
    a.components()
        .collect::<PathBuf>()
        .to_string_lossy()
        .eq_ignore_ascii_case(&b.components().collect::<PathBuf>().to_string_lossy())
}

pub(super) fn test_root(root: &Path) -> Result<&str, String> {
    let name = root
        .file_name()
        .and_then(OsStr::to_str)
        .and_then(|name| name.strip_prefix("ugreen-installer-"))
        .filter(|name| name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("安装验证标识无效。")?;
    if !root
        .parent()
        .is_some_and(|parent| same(parent, &std::env::temp_dir()))
    {
        return Err("安装验证目录必须位于 Windows 临时目录。".into());
    }
    paths::without_links(root)?;
    Ok(name)
}

pub(super) fn installation(exe: &Path, root: Option<&Path>) -> Result<PathBuf, String> {
    let directory = exe.parent().ok_or("无法定位安装目录。")?;
    let id = if let Some(root) = root {
        let id = test_root(root)?;
        if !same(directory, &root.join("安装 程序")) {
            return Err("当前程序不在隔离安装目录。".into());
        }
        format!("UGREENTest-{id}")
    } else {
        APP_ID.to_owned()
    };
    if !exe
        .file_name()
        .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(MAIN))
    {
        return Err("当前程序没有工具商店安装登记。".into());
    }
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(format!(
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{id}_is1"
        ))
        .map_err(|error| format!("无法读取当前用户安装登记，请重新运行安装向导：{error}"))?;
    let location: String = key
        .get_value("InstallLocation")
        .map_err(|error| format!("无法读取安装位置：{error}"))?;
    let command: String = key
        .get_value("UninstallString")
        .map_err(|error| format!("无法读取卸载程序登记：{error}"))?;
    let registered = paths::local_path(&location)?;
    let current = paths::local_path(&directory.to_string_lossy())?;
    let uninstaller = crate::installer::command_exe(&command)
        .ok_or("卸载程序登记格式无效，请重新运行安装向导。")?;
    let uninstaller = paths::local_path(&uninstaller.to_string_lossy())?;
    let valid_uninstaller = uninstaller.file_name().is_some_and(|name| {
        let name = name.to_string_lossy().to_ascii_lowercase();
        name.strip_prefix("unins")
            .and_then(|suffix| suffix.strip_suffix(".exe"))
            .is_some_and(|index| {
                index.len() == 3 && index.bytes().all(|digit| digit.is_ascii_digit())
            })
    });
    if !same(&registered, &current)
        || !uninstaller
            .parent()
            .is_some_and(|parent| same(parent, &current))
        || !valid_uninstaller
        || !uninstaller.is_file()
    {
        return Err("登记的安装目录或卸载程序与当前程序不一致，请重新运行安装向导。".into());
    }
    paths::without_links(exe)?;
    Ok(directory.to_owned())
}

fn mutex(name: &str) -> Result<OwnedHandle, String> {
    let raw = unsafe { CreateMutexW(ptr::null(), 0, wide(name).as_ptr()) };
    if raw.is_null() {
        return Err(format!(
            "无法建立安装保护：{}",
            std::io::Error::last_os_error()
        ));
    }
    let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    if existed {
        return Err("NAS诊断助手或安装程序正在运行，请稍后重试。".into());
    }
    Ok(handle)
}

fn mutex_name(root: Option<&Path>) -> Result<String, String> {
    Ok(match root {
        Some(root) => format!("{RUNTIME}-Test-{}", test_root(root)?),
        None => RUNTIME.to_owned(),
    })
}

pub(super) fn runtime_guard(root: Option<&Path>) -> Result<OwnedHandle, String> {
    let name = mutex_name(root)?;
    // 先占有运行标记，再检查安装标记，安装器写文件前也会重查运行标记。
    let guard = mutex(&name)?;
    mutex(&format!("{name}-Updating"))?;
    Ok(guard)
}

pub(super) fn verify_pe(
    path: &Path,
    expected: &Version,
    description: Option<&str>,
) -> Result<(), String> {
    let path = wide(path);
    let size = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), ptr::null_mut()) };
    if size == 0 || size > 1024 * 1024 {
        return Err("无法读取 Windows 程序版本资源。".into());
    }
    let mut data = vec![0u8; size as usize];
    if unsafe { GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) } == 0 {
        return Err("无法读取 Windows 程序版本资源。".into());
    }
    let query = |key: &str| -> Option<(*mut c_void, usize)> {
        let mut value = ptr::null_mut();
        let mut len = 0;
        let ok = unsafe {
            VerQueryValueW(
                data.as_ptr().cast(),
                wide(key).as_ptr(),
                &mut value,
                &mut len,
            )
        };
        (ok != 0 && !value.is_null()).then_some((value, len as usize))
    };
    let (fixed, _) = query(r"\")
        .filter(|(_, len)| *len >= std::mem::size_of::<VS_FIXEDFILEINFO>())
        .ok_or("Windows 程序版本资源无效。")?;
    let fixed = unsafe { fixed.cast::<VS_FIXEDFILEINFO>().read_unaligned() };
    let actual = Version::new(
        (fixed.dwFileVersionMS >> 16).into(),
        (fixed.dwFileVersionMS & 65535).into(),
        (fixed.dwFileVersionLS >> 16).into(),
    );
    if fixed.dwSignature != 0xfeef04bd || actual != *expected || fixed.dwFileVersionLS & 65535 != 0
    {
        return Err(format!("程序版本 {actual} 与更新版本 {expected} 不一致。"));
    }
    if let Some(expected) = description {
        let translations = query(r"\VarFileInfo\Translation").ok_or("安装包缺少产品描述。")?;
        let entries =
            unsafe { std::slice::from_raw_parts(translations.0.cast::<u8>(), translations.1) };
        let matches = entries.as_chunks::<4>().0.iter().any(|entry| {
            let lang = u16::from_le_bytes([entry[0], entry[1]]);
            let code = u16::from_le_bytes([entry[2], entry[3]]);
            query(&format!(
                r"\StringFileInfo\{lang:04x}{code:04x}\FileDescription"
            ))
            .is_some_and(|(p, len)| {
                let value = unsafe { std::slice::from_raw_parts(p.cast::<u16>(), len) };
                String::from_utf16_lossy(value)
                    .trim_end_matches('\0')
                    .trim()
                    == expected
            })
        });
        if !matches {
            return Err("安装包产品描述与 NAS诊断助手安装包不一致。".into());
        }
    }
    Ok(())
}

#[derive(Deserialize, Serialize)]
struct Request {
    parent: u32,
    exe: PathBuf,
    test_root: Option<PathBuf>,
    data: PathBuf,
    package: PathBuf,
    manifest: Manifest,
    receive_beta_updates: bool,
}

pub(super) fn handoff(
    state: &Desktop,
    exe: &Path,
    package: &Path,
    manifest: &Manifest,
    receive_beta_updates: bool,
) -> Result<(), String> {
    let request = Request {
        parent: std::process::id(),
        exe: exe.to_owned(),
        test_root: state.test_root.clone(),
        data: state.data.clone(),
        package: package.to_owned(),
        manifest: manifest.clone(),
        receive_beta_updates,
    };
    let helper = package.with_file_name("nasdiag-update-helper.exe");
    fs::copy(exe, &helper).map_err(|e| format!("无法准备更新助手：{e}"))?;
    let mut child = Command::new(&helper)
        .arg("--apply-update")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法启动更新助手：{e}"))?;
    let result = (|| {
        serde_json::to_writer(child.stdin.take().ok_or("更新助手缺少输入。")?, &request)
            .map_err(|e| format!("无法传递更新交接：{e}"))?;
        let mut answer = String::new();
        BufReader::new(child.stdout.take().ok_or("更新助手缺少响应。")?)
            .read_line(&mut answer)
            .map_err(|e| format!("无法读取更新助手响应：{e}"))?;
        if answer.trim() != "ready" {
            return Err(if answer.trim().is_empty() {
                "更新助手未能接管，请查看更新日志。".into()
            } else {
                answer.trim().into()
            });
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = child.wait();
    }
    result
}

fn open_package(request: &Request) -> Result<fs::File, String> {
    paths::without_links(&request.package)?;
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&request.package)
        .map_err(|e| format!("无法锁定已下载安装包：{e}"))?;
    update::verify_installer(&mut file, &request.package, &request.manifest)?;
    Ok(file)
}

fn apply(request: &Request, ready: &mut bool) -> Result<(), String> {
    update::authenticate_release(&request.manifest)?;
    let directory = installation(&request.exe, request.test_root.as_deref())?;
    let helper = std::env::current_exe().map_err(|e| e.to_string())?;
    let cache = request.package.parent().ok_or("更新缓存目录无效。")?;
    if helper.parent() != Some(cache)
        || !cache
            .parent()
            .is_some_and(|parent| same(parent, &request.data))
        || !cache
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("nasdiag-update-"))
        || cache.starts_with(&directory)
        || request.package.file_name() != Some(OsStr::new(&request.manifest.filename()))
    {
        return Err("更新助手或安装包不在当前数据目录的更新缓存中。".into());
    }
    if let Some(root) = &request.test_root
        && !same(&request.data, &root.join("data").join("rust-v1"))
    {
        return Err("隔离升级的数据目录不匹配。".into());
    }
    let current = Version::parse(update::build_version()).expect("构建版本");
    verify_pe(&request.exe, &update::base_version(&current), None)?;
    if !update::newer(
        &request.manifest.version,
        &current,
        request.receive_beta_updates,
    ) {
        return Err("当前更新通道或版本不允许安装该更新。".into());
    }
    let parent = unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            request.parent,
        )
    };
    if parent.is_null() {
        return Err("无法等待当前 NAS诊断助手退出。".into());
    }
    let parent = unsafe { OwnedHandle::from_raw_handle(parent) };
    let mut path = vec![0u16; 32768];
    let mut length = path.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(parent.as_raw_handle(), 0, path.as_mut_ptr(), &mut length)
    };
    if ok == 0
        || !same(
            Path::new(&String::from_utf16_lossy(&path[..length as usize])),
            &request.exe,
        )
    {
        return Err("更新父进程身份与安装登记不一致。".into());
    }
    let guard = mutex(&format!(
        "{}-Updating",
        mutex_name(request.test_root.as_deref())?
    ))?;
    let file = open_package(request)?;
    std::io::stdout()
        .write_all(b"ready\n")
        .and_then(|()| std::io::stdout().flush())
        .map_err(|_| "无法确认更新交接。")?;
    *ready = true;
    if unsafe { WaitForSingleObject(parent.as_raw_handle(), 120_000) } != WAIT_OBJECT_0 {
        return Err("程序未在两分钟内正常退出，请从托盘退出后重试。".into());
    }
    // 持有第一个只读锁直至安装结束，复核和 Inno 执行期间都不能替换缓存文件。
    let rechecked = open_package(request)?;
    let status = Command::new(&request.package)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"])
        .arg(format!("/DIR={}", directory.display()))
        .arg(format!("/LOG={}", cache.join("installer.log").display()))
        .status()
        .map_err(|e| format!("无法启动 Inno 安装程序：{e}"))?;
    drop((file, rechecked));
    if !status.success() {
        return Err(format!("安装程序退出码为 {status}，请查看安装日志。"));
    }
    let base = update::base_version(&request.manifest.version);
    verify_pe(&request.exe, &base, None)?;
    verify_pe(&directory.join("ugreen-diag-core.exe"), &base, None)?;
    // PE 版本为纯数字，需再核对主程序实际内嵌的渠道及完整版本。
    let output = Command::new(&request.exe)
        .creation_flags(CREATE_NO_WINDOW)
        .arg("--build-info")
        .output()
        .map_err(|e| format!("无法读取安装后的程序版本：{e}"))?;
    let identity: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|_| "安装后的程序未提供有效的构建身份。")?;
    let channel = if request.manifest.is_beta() {
        "beta"
    } else {
        "stable"
    };
    if !output.status.success()
        || identity["version"] != request.manifest.version.to_string()
        || identity["channel"] != channel
    {
        return Err("安装后的程序版本或渠道不符，请核对安装包。".into());
    }
    drop(guard);
    let mut launch = Command::new(&request.exe);
    launch
        .current_dir(&directory)
        .arg("--after-update")
        .arg(request.manifest.version.to_string());
    if update::build_channel() == "beta" && !request.manifest.is_beta() {
        launch.arg("--reset-beta-updates");
    }
    if let Some(root) = &request.test_root {
        launch
            .arg("--data-dir")
            .arg(root.join("data"))
            .arg("--installer-test-root")
            .arg(root);
    }
    launch
        .spawn()
        .map_err(|e| format!("更新完成，但无法重新启动：{e}"))?;
    Ok(())
}

pub(super) fn route() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(OsStr::new("--apply-update")) {
        return false;
    }
    let input = serde_json::from_reader(std::io::stdin().take(512 * 1024));
    let Ok(request) = input else { return true };
    let mut ready = false;
    let result = apply(&request, &mut ready);
    if let Err(error) = result {
        let message = format!("更新安装失败：{error}");
        if paths::without_links(&request.data).is_ok() {
            let path = request.data.join("update.log");
            if (!path.exists() || paths::without_links(&path).is_ok())
                && let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path)
            {
                let _ = writeln!(file, "{:?} {message}", std::time::SystemTime::now());
            }
        }
        if ready {
            use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
            unsafe {
                MessageBoxW(
                    ptr::null_mut(),
                    wide(&message).as_ptr(),
                    wide("NAS诊断助手").as_ptr(),
                    MB_ICONERROR,
                )
            };
        } else {
            println!("{message}");
        }
    }
    true
}
