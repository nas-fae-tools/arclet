use serde::{Deserialize, Serialize};
use std::{
    fs,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GENERIC_READ},
    Storage::FileSystem::*,
};

// 不沿符号链接、目录联接或其它重解析点读取日志及打开结果。
pub fn without_links(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("请使用完整的本地文件路径。".into());
    }
    for item in path.ancestors() {
        let metadata =
            fs::symlink_metadata(item).map_err(|e| format!("无法访问 {}：{e}", item.display()))?;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(format!(
                "路径涉及链接，请选择实际文件夹：{}",
                item.display()
            ));
        }
    }
    Ok(())
}

pub fn archive_member(name: &str) -> Result<PathBuf, String> {
    let name = name.replace('\\', "/");
    // Windows 会规范化尾部点/空格并解释冒号和设备名，不能仅用 starts_with 检查越界。
    for part in name.split('/').filter(|s| !s.is_empty()) {
        if part == "." {
            continue;
        }
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        if part == ".."
            || part.contains([':', '\0', '<', '>', '"', '|', '?', '*'])
            || part.ends_with(['.', ' '])
            || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        {
            return Err(format!("日志包包含不安全的路径：{name}"));
        }
    }
    let path = PathBuf::from(&name);
    if name.is_empty()
        || name.starts_with('/')
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!("日志包包含越界路径：{name}"));
    }
    Ok(path)
}

// 真实 UGOS 包可能包含 samba/log.。Win32 沿用现版会将普通文件尾点折叠，
// 仅兼容文件叶子，不允许目录别名、空叶子或设备名；调用方另核对归一化碰撞。
pub(crate) fn archive_file_member(name: &str) -> Result<PathBuf, String> {
    let name = name.replace('\\', "/");
    let (parent, leaf) = name
        .rsplit_once('/')
        .map_or(("", name.as_str()), |(p, n)| (p, n));
    let leaf = leaf.trim_end_matches('.');
    if leaf.is_empty() {
        return Err(format!("日志包包含不安全的文件名：{name}"));
    }
    let normalized = if parent.is_empty() {
        leaf.into()
    } else {
        format!("{parent}/{leaf}")
    };
    archive_member(&normalized)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ReportInfo {
    pub size: u64,
    pub write_time: u64,
    pub identity: String,
}

// 沿用现版报告的卷序列号/文件 ID、大小、FILETIME，原子替换也不能冒用旧报告。
pub fn report_info(path: &Path) -> Result<ReportInfo, String> {
    item_info(path, false)
}

pub fn directory_identity(path: &Path) -> Result<String, String> {
    item_info(path, true).map(|info| info.identity)
}

fn item_info(path: &Path, directory: bool) -> Result<ReportInfo, String> {
    without_links(path)?;
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let handle = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT
                | if directory {
                    FILE_FLAG_BACKUP_SEMANTICS
                } else {
                    0
                },
            std::ptr::null_mut(),
        );
        if handle == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return Err(format!("无法读取报告：{}", std::io::Error::last_os_error()));
        }
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        let ok = GetFileInformationByHandle(handle, &mut info);
        CloseHandle(handle);
        if ok == 0
            || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != directory
        {
            return Err("报告不是可确认的普通文件，请重新分析。".into());
        }
        Ok(ReportInfo {
            size: ((info.nFileSizeHigh as u64) << 32) | info.nFileSizeLow as u64,
            write_time: ((info.ftLastWriteTime.dwHighDateTime as u64) << 32)
                | info.ftLastWriteTime.dwLowDateTime as u64,
            identity: format!(
                "{:08X}:{:08X}:{:08X}",
                info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
            ),
        })
    }
}

pub fn local_path(value: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(value);
    // 首版只做本地文件分析，不隐式访问 UNC 网络共享或设备命名空间。
    if value.starts_with("\\\\") {
        return Err("首版暂不支持网络共享路径，请先复制日志到本机。".into());
    }
    without_links(&path)?;
    let canonical = fs::canonicalize(path).map_err(|e| format!("无法定位文件：{e}"))?;
    let text = canonical.to_string_lossy();
    Ok(PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)))
}

/// 与任务 ID 格式一致，只解析引用，不接受路径、转义或查询参数。
pub fn valid_report_task_id(id: &str) -> bool {
    id.strip_prefix("rust-")
        .and_then(|id| id.split_once('-'))
        .is_some_and(|(time, sequence)| {
            [time, sequence].iter().all(|part| {
                !part.is_empty()
                    && part.len() <= 20
                    && part.bytes().all(|byte| byte.is_ascii_digit())
            })
        })
}
