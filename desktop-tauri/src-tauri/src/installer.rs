use crate::{session_store, update_apply};
use nasdiag_tauri::paths;
use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Write},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows::core::{Interface, PCWSTR};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

pub(super) const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub(super) const RUN_NAME: &str = "ugreen-TGZ-Monitor";
const CLASSES: &str = r"Software\Classes";
const FILTER: &str = r#"System.FileName:~>".tgz" OR System.FileName:~>".tar.gz" OR (System.FileName:~=".tgz" AND System.FileName:~>".temp")"#;

pub(super) fn legacy_data() -> Result<PathBuf, String> {
    std::env::var_os("APPDATA")
        .map(|data| PathBuf::from(data).join("ugreen-tgz-monitor"))
        .ok_or("无法定位旧版应用数据目录。".into())
}

pub(super) fn run_entry(root: Option<&Path>) -> (String, &'static str) {
    match root {
        Some(root) => (
            format!(
                r"Software\UGREEN-Diagnostic-Installer-Tests\{}",
                root.file_name().unwrap().to_string_lossy()
            ),
            "test",
        ),
        None => (RUN.into(), RUN_NAME),
    }
}

pub(super) fn startup_command(exe: &Path, root: Option<&Path>) -> String {
    let mut command = format!("\"{}\" --silent", exe.display());
    if let Some(root) = root {
        command.push_str(&format!(
            " --data-dir \"{}\" --installer-test-root \"{}\"",
            root.join("data").display(),
            root.display()
        ));
    }
    command
}

pub(super) fn command_exe(command: &str) -> Option<&Path> {
    let command = command.trim();
    let path = if let Some(rest) = command.strip_prefix('"') {
        rest.split_once('"')?.0
    } else {
        let end = command.to_ascii_lowercase().find(".exe")? + 4;
        command.get(..end)?
    };
    Some(Path::new(path))
}

pub(super) fn set_startup(exe: &Path, root: Option<&Path>, enabled: bool) -> Result<(), String> {
    let (path, name) = run_entry(root);
    let hive = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hive
        .create_subkey(path)
        .map_err(|e| format!("无法访问当前用户自启项：{e}"))?;
    match key.get_value::<String, _>(name) {
        Ok(value) if !command_exe(&value).is_some_and(|item| update_apply::same(item, exe)) => {
            // 同名入口指向其它程序，禁用或卸载时保留。开启时明确报告冲突。
            if enabled {
                return Err("自启项指向另一安装，请通过该安装修改。".into());
            }
            return Ok(());
        }
        Ok(_) if !enabled => {
            key.delete_value(name)
                .map_err(|e| format!("无法移除自启项：{e}"))?;
        }
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("无法核对自启项归属：{error}"));
        }
        _ => {}
    }
    if enabled {
        key.set_value(name, &startup_command(exe, root))
            .map_err(|e| format!("无法保存自启项：{e}"))?;
    }
    Ok(())
}

fn startup_link(root: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(root) = root {
        return Ok(root.join("startup.lnk"));
    }
    use windows_sys::Win32::UI::Shell::{CSIDL_STARTUP, SHGetFolderPathW};
    let mut folder = [0u16; 260];
    let result = unsafe {
        SHGetFolderPathW(
            std::ptr::null_mut(),
            CSIDL_STARTUP as i32,
            std::ptr::null_mut(),
            0,
            folder.as_mut_ptr(),
        )
    };
    if result < 0 {
        return Err(format!(
            "无法读取当前用户的启动文件夹（HRESULT 0x{result:08X}）。"
        ));
    }
    let length = folder
        .iter()
        .position(|&ch| ch == 0)
        .unwrap_or(folder.len());
    Ok(PathBuf::from(OsString::from_wide(&folder[..length])).join(format!("{RUN_NAME}.lnk")))
}

fn shortcut_target(path: &Path) -> Result<Option<PathBuf>, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => paths::without_links(path)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("无法读取旧启动快捷方式：{error}")),
    }
    use windows::Win32::{
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize, IPersistFile, STGM_READ,
        },
        UI::Shell::{IShellLinkW, SLGP_RAWPATH, ShellLink},
    };
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|error| format!("无法初始化快捷方式读取：{error}"))?;
        let result = (|| {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.cast::<IPersistFile>()?
                .Load(PCWSTR(update_apply::wide(path).as_ptr()), STGM_READ)?;
            let mut target = [0u16; 32768];
            link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
            let length = target
                .iter()
                .position(|&ch| ch == 0)
                .unwrap_or(target.len());
            Ok((length != 0).then(|| PathBuf::from(OsString::from_wide(&target[..length]))))
        })();
        CoUninitialize();
        result.map_err(|error: windows::core::Error| format!("无法核对旧启动快捷方式：{error}"))
    }
}

fn migrate_startup(exe: &Path, root: Option<&Path>) -> Result<(), String> {
    let config = root
        .map(|path| path.join("data"))
        .map_or_else(legacy_data, Ok)?
        .join("config.json");
    let configured = match fs::symlink_metadata(&config) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("无法读取旧自启偏好：{error}")),
        Ok(_) => {
            paths::without_links(&config)?;
            let bytes = fs::read(config).map_err(|error| format!("无法读取旧自启偏好：{error}"))?;
            #[derive(serde::Deserialize)]
            struct StartupPreference {
                autostart: Option<bool>,
            }
            serde_json::from_slice::<StartupPreference>(
                bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
            )
            .map_err(|error| format!("旧配置中的自启偏好无效，请检查 config.json：{error}"))?
            .autostart
        }
    };

    let owns = |target: &Path| {
        target
            .parent()
            .zip(exe.parent())
            .is_some_and(|(parent, expected)| update_apply::same(parent, expected))
            && target.file_name().is_some_and(|name| {
                [
                    "UGREEN-NasDiag.exe",
                    "NasDiag.exe",
                    "ugreen-NAS-Diag-Tools.exe",
                ]
                .iter()
                .any(|old| name.to_string_lossy().eq_ignore_ascii_case(old))
            })
    };
    let link = startup_link(root)?;
    let linked = shortcut_target(&link)?.is_some_and(|target| owns(&target));
    let (path, name) = run_entry(root);
    let hive = RegKey::predef(HKEY_CURRENT_USER);
    let key = match hive.open_subkey(&path) {
        Ok(key) => Some(key),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("无法读取当前用户自启项：{error}")),
    };
    let entry = match key.as_ref().map(|key| key.get_value::<String, _>(name)) {
        Some(Ok(value)) => Some(value),
        Some(Err(error)) if error.kind() != io::ErrorKind::NotFound => {
            return Err(format!("无法读取当前用户自启命令：{error}"));
        }
        _ => None,
    };
    let owned = entry.as_deref().and_then(command_exe).is_some_and(owns);
    let enabled = configured.unwrap_or(owned || linked);
    if enabled && entry.is_some() && !owned {
        return Err("现有自启项由另一安装使用，请通过该安装修改。".into());
    }
    if !enabled && !owned && !linked {
        return Ok(());
    }

    // 成功写入 Run 后才移除同一安装的旧快捷方式。快捷方式移除失败时恢复旧命令。
    let key = if enabled || owned {
        Some(
            hive.create_subkey(&path)
                .map_err(|error| format!("无法写入当前用户自启项：{error}"))?
                .0,
        )
    } else {
        None
    };
    if let Some(key) = &key {
        if enabled {
            key.set_value(name, &startup_command(exe, root))
        } else {
            key.delete_value(name)
        }
        .map_err(|error| format!("无法保存当前用户自启项：{error}"))?;
    }
    if linked && let Err(error) = fs::remove_file(&link) {
        if let Some(key) = &key {
            let restored = match entry {
                Some(value) => key.set_value(name, &value),
                None => key.delete_value(name),
            };
            restored.map_err(|restore| {
                format!("无法移除旧启动快捷方式：{error}，恢复原自启项失败：{restore}")
            })?;
        }
        return Err(format!("无法移除旧启动快捷方式：{error}"));
    }
    Ok(())
}

fn owned_registration(
    path: &str,
    subkey: &str,
    command: &str,
    enabled: bool,
    values: &[(&str, &str)],
) -> std::io::Result<()> {
    let hive = RegKey::predef(HKEY_CURRENT_USER);
    let action_path = format!(r"{path}\{subkey}");
    if enabled {
        let (key, _) = hive.create_subkey(path)?;
        for (name, value) in values {
            key.set_value(*name, value)?;
        }
        let (action, _) = hive.create_subkey(action_path)?;
        action.set_value("", &command)?;
    } else if hive
        .open_subkey(action_path)
        .ok()
        .and_then(|key| key.get_value::<String, _>("").ok())
        .is_some_and(|actual| actual.eq_ignore_ascii_case(command))
    {
        hive.delete_subkey_all(path)?;
    }
    Ok(())
}

fn integration(action: &str, exe: &Path, root: Option<&Path>) -> Result<(), String> {
    let classes = root.map_or_else(
        || CLASSES.into(),
        |root| format!(r"{}\Classes", run_entry(Some(root)).0),
    );
    let shell_command = |flag: &str| {
        let isolation = root.map_or_else(String::new, |root| {
            format!(
                " --data-dir \"{}\" --installer-test-root \"{}\"",
                root.join("data").display(),
                root.display()
            )
        });
        format!("\"{}\" {flag} \"%1\"{isolation}", exe.display())
    };
    match action {
        "--installer-migrate" => migrate_startup(exe, root)?,
        "--installer-remove-startup" => set_startup(exe, root, false)?,
        "--installer-add-report-protocol" | "--installer-remove-report-protocol" => {
            let enabled = action == "--installer-add-report-protocol";
            for scheme in ["ugreen-nasdiag-report", "nasdiag-tauri-report"] {
                let old_command = format!("\"{}\" --open-report-folder \"%1\"", exe.display());
                let path = format!(r"{classes}\{scheme}");
                if root.is_some() && !enabled {
                    owned_registration(&path, r"shell\open\command", &old_command, false, &[])
                        .map_err(|e| format!("无法移除报告入口：{e}"))?;
                }
                owned_registration(
                    &path,
                    r"shell\open\command",
                    &shell_command("--open-report-folder"),
                    enabled,
                    &[("", "URL:NAS诊断助手日志目录"), ("URL Protocol", "")],
                )
                .map_err(|e| format!("无法更新报告入口：{e}"))?;
            }
        }
        "--installer-add-context-menu" | "--installer-remove-context-menu" => {
            let enabled = action == "--installer-add-context-menu";
            let icon = format!("\"{}\",0", exe.display());
            for (verb, label, flag) in [
                ("NasDiag.Analyze", "用 NAS诊断助手分析", "--shell-analyze"),
                ("NasDiag.Archive", "用 NAS诊断助手归档", "--shell-archive"),
            ] {
                for (class, filter) in [("AllFilesystemObjects", Some(FILTER)), ("Directory", None)]
                {
                    let mut values = vec![
                        ("", label),
                        ("Icon", icon.as_str()),
                        ("MultiSelectModel", "Single"),
                    ];
                    if let Some(filter) = filter {
                        values.push(("AppliesTo", filter));
                    }
                    let path = format!(r"{classes}\{class}\shell\{verb}");
                    if root.is_some() && !enabled {
                        let old_command = format!("\"{}\" {flag} \"%1\"", exe.display());
                        owned_registration(&path, "command", &old_command, false, &[])
                            .map_err(|e| format!("无法移除右键菜单：{e}"))?;
                    }
                    owned_registration(&path, "command", &shell_command(flag), enabled, &values)
                        .map_err(|e| format!("无法更新右键菜单：{e}"))?;
                }
            }
            if root.is_none() {
                unsafe {
                    windows_sys::Win32::UI::Shell::SHChangeNotify(
                        0x08000000,
                        0,
                        std::ptr::null(),
                        std::ptr::null(),
                    )
                };
            }
        }
        _ => return Err("安装操作无效。".into()),
    }
    Ok(())
}

pub(super) fn route() -> Option<i32> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let action = args.first()?.to_str()?.strip_prefix("--installer-")?;
    if action == "test-root" {
        return None;
    }
    let root = match args.as_slice() {
        [_] => None,
        [_, option, root] if option == OsStr::new("--installer-test-root") => {
            let root = PathBuf::from(root);
            if update_apply::test_root(&root).is_err() {
                return Some(1);
            }
            Some(root)
        }
        _ => return Some(1),
    };
    let Ok(exe) = std::env::current_exe() else {
        return Some(1);
    };
    let (code, message) = match update_apply::installation(&exe, root.as_deref()) {
        Err(error) => (2, format!("安装归属核验失败：{error}")),
        Ok(_) => match integration(args[0].to_str().unwrap(), &exe, root.as_deref()) {
            Ok(()) => (0, "系统入口已处理。".into()),
            Err(error) => (3, format!("系统入口写入或迁移失败：{error}")),
        },
    };
    let logs = root
        .map(|root| root.join("data"))
        .or_else(|| legacy_data().ok());
    if let Some(data) = logs
        && fs::create_dir_all(&data).is_ok()
        && paths::without_links(&data).is_ok()
    {
        let log = data.join("installer.log");
        if (!log.exists() || paths::without_links(&log).is_ok())
            && let Ok(mut file) = fs::OpenOptions::new().append(true).create(true).open(log)
        {
            let _ = writeln!(file, "{} [{code}] {message}", args[0].to_string_lossy());
        }
    }
    Some(code)
}

pub(super) fn legacy_preferences(data: &Path, legacy: &Path) -> Result<(), String> {
    let old = legacy.join("config.json");
    if !old.exists() {
        return Ok(());
    }
    paths::without_links(&old)?;
    let bytes = fs::read(old).map_err(|e| format!("无法读取旧版设置：{e}"))?;
    let config: serde_json::Value =
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
            .map_err(|e| format!("无法读取旧版设置：{e}"))?;
    let position = data.join("floating-position.json");
    if !position.exists()
        && let Some(value) = config.get("floating_ball_position")
        && let (Some(monitor), Some(x), Some(y)) = (
            value["monitor"].as_str(),
            value["x"].as_f64(),
            value["y"].as_f64(),
        )
        && !monitor.is_empty()
        && (0.0..=1.0).contains(&x)
        && (0.0..=1.0).contains(&y)
    {
        session_store::write(&position, value.to_string().as_bytes())?;
    }
    super::appearance::import_legacy(data, legacy, &config)
}
