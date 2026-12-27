use crate::{
    analyzer::{self, Analysis, AnalysisError},
    engine::CleanupKind,
    paths,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{LazyLock, atomic::AtomicBool},
    time::Instant,
};

pub fn is_zip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
}

fn open(path: &Path) -> Result<zip::ZipArchive<File>, AnalysisError> {
    paths::without_links(path)?;
    zip::ZipArchive::new(File::open(path).map_err(analyzer::error)?)
        .map_err(|error| AnalysisError::Incomplete(error.to_string()))
}

const MAX_ZIP_ENTRIES: usize = 100_000;

#[derive(Clone, Copy, Debug, Default)]
pub struct ZipStats {
    bytes: Option<u64>,
    entries: Option<usize>,
    pub has_log: bool,
}

impl std::fmt::Display for ZipStats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let number = |value: Option<u64>| value.map_or_else(|| "未知".into(), |n| n.to_string());
        write!(
            f,
            "{} 字节，ZIP 条目数 {}",
            number(self.bytes),
            number(self.entries.map(|n| n as u64))
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZipIssue {
    Unreadable,
    Invalid,
    Empty,
    TooManyEntries,
}

impl ZipIssue {
    pub fn message(self) -> &'static str {
        match self {
            Self::Unreadable => "无法读取 ZIP 文件",
            Self::Invalid => "ZIP 结构不完整或已损坏",
            Self::Empty => "空 ZIP",
            Self::TooManyEntries => "ZIP 条目数超过 100,000",
        }
    }
}

// 预检目录和本地条目边界。正文的 CRC 与解压安全仍由解压器核验。
pub fn inspect_zip(path: &Path) -> (ZipStats, Result<(), ZipIssue>) {
    let mut stats = ZipStats::default();
    let result = (|| {
        paths::without_links(path).map_err(|_| ZipIssue::Unreadable)?;
        let file = File::open(path).map_err(|_| ZipIssue::Unreadable)?;
        stats.bytes = Some(file.metadata().map_err(|_| ZipIssue::Unreadable)?.len());
        let mut archive = zip::ZipArchive::new(file).map_err(|_| ZipIssue::Invalid)?;
        stats.entries = Some(archive.len());
        if archive.len() > MAX_ZIP_ENTRIES {
            return Err(ZipIssue::TooManyEntries);
        }
        let directory = archive.central_directory_start();
        let mut has_file = false;
        for index in 0..archive.len() {
            let entry = archive.by_index_raw(index).map_err(|_| ZipIssue::Invalid)?;
            if entry
                .data_start()
                .and_then(|start| start.checked_add(entry.compressed_size()))
                .is_none_or(|end| end > directory)
            {
                return Err(ZipIssue::Invalid);
            }
            has_file |= entry.is_file();
            if !stats.has_log && entry.is_file() && entry.size() > 0 {
                stats.has_log = entry.name().is_ok_and(|name| {
                    name.rsplit_once('.').is_some_and(|(_, ext)| {
                        ["txt", "log", "decoded"]
                            .iter()
                            .any(|suffix| ext.eq_ignore_ascii_case(suffix))
                    })
                });
            }
        }
        if !has_file {
            return Err(ZipIssue::Empty);
        }
        Ok(())
    })();
    (stats, result)
}

pub(crate) fn windows_log(path: &Path) -> bool {
    pc_log(path, &["win32"])
}

pub(crate) fn desktop_log(path: &Path) -> bool {
    pc_log(path, &["win32", "darwin", "linux"])
}

fn pc_log(path: &Path, platforms: &[&str]) -> bool {
    let Ok(mut archive) = open(path) else {
        return false;
    };
    if archive.len() > 100_000 {
        return false;
    }
    let mut parts = HashSet::new();
    let product = |text: &str| {
        let text = text.to_ascii_lowercase();
        text.contains("ugreennaspro") || text.contains("ugreen nas")
    };
    for index in 0..archive.len() {
        let Ok(mut entry) = archive.by_index(index) else {
            return false;
        };
        if !entry.is_file() {
            continue;
        }
        let Ok(name) = entry.name() else { continue };
        let Ok(member) = paths::archive_member(&name) else {
            continue;
        };
        let Some(name) = member.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let name = name.to_ascii_lowercase();
        let parent = member.parent().unwrap_or(Path::new(""));
        if parent.components().count() > 1 {
            continue;
        }
        for (prefix, main) in [("mainprocess_", true), ("ugreennaspro_", false)] {
            let Some(build) = name.strip_prefix(prefix).and_then(|name| {
                let (platform, build) = name.split_once('_')?;
                platforms
                    .contains(&platform)
                    .then_some((platform, build.strip_suffix(".log")?))
            }) else {
                continue;
            };
            if build.1.is_empty() {
                continue;
            }
            let mut bytes = Vec::new();
            if entry.by_ref().take(65536).read_to_end(&mut bytes).is_ok()
                && product(&String::from_utf8_lossy(&bytes))
            {
                let key = (
                    parent.to_string_lossy().to_ascii_lowercase(),
                    (build.0.to_owned(), build.1.to_owned()),
                    main,
                );
                if parts.contains(&(key.0.clone(), key.1.clone(), !main)) {
                    return true;
                }
                parts.insert(key);
            }
        }
    }
    false
}

// 清理使用日志本身的结构，不能凭 .zip、-decoded 或普通 player 字样删除文件。
pub(crate) fn cleanup_log(path: &Path) -> Option<CleanupKind> {
    if is_xlog(path) {
        return Some(CleanupKind::Mobile);
    }
    if !is_zip(path) {
        return None;
    }
    let mut archive = open(path).ok()?;
    if archive.is_empty() || archive.len() > 100_000 {
        return None;
    }
    static MOBILE_EXPORT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?i)^(?:[a-z0-9]{16}_.+_[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}_",
            r"\d{4}-\d{2}-\d{2}_\d{2}_\d{2}_\d{2}(?:_logs)?",
            r"|\d{4}_\d{2}_\d{2}_\d{2}_\d{2}_\d{2}_alias_.+_sn_[a-z0-9]+_bid_[0-9a-f]{32})",
            r"(?: \(\d+\))?(?:-decoded)?(?: \(\d+\))?\.zip$"
        ))
        .unwrap()
    });
    if path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| MOBILE_EXPORT.is_match(name))
    {
        return Some(CleanupKind::Mobile);
    }
    let mut player = false;
    for index in 0..archive.len() {
        let Ok(entry) = archive.by_index(index) else {
            return None;
        };
        let Ok(name) = entry.name() else { continue };
        let name = name.replace('\\', "/").to_ascii_lowercase();
        if !entry.is_file() || paths::archive_member(&name).is_err() {
            continue;
        }
        if ios_app_log(&name) || name.starts_with("log/uglogs/") && name.ends_with(".xlog") {
            return Some(CleanupKind::Mobile);
        }
        if (name.starts_with("log/ugnplayerlogs/") && name.ends_with(".log"))
            || name.rsplit('/').next() == Some("ugnplayer.log")
        {
            player = true;
        }
    }
    if desktop_log(path) {
        Some(CleanupKind::Pc)
    } else if player {
        Some(CleanupKind::Player)
    } else {
        None
    }
}

pub fn is_xlog(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xlog"))
}

pub fn ios_app_log(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    (name.starts_with("log/uglogs/") || name.starts_with("log/ugwidgetlogs/"))
        && name.ends_with(".txt")
}

pub fn mobile_type(path: &Path) -> Option<&'static str> {
    if is_xlog(path) {
        return Some("安卓／鸿蒙");
    }
    if !is_zip(path) {
        return None;
    }
    static CIPHER: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
        regex::bytes::Regex::new(
            r"^[0-9]{4}-[0-9]{2}-[0-9]{2} [0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{3}[ \t]+([A-Za-z0-9+/]{22,}={0,2})\r?\n?$",
        ).unwrap()
    });
    let mut archive = open(path).ok()?;
    if archive.len() > 100_000 {
        return None;
    }
    // 仅在实际移动端目录中寻找加密记录。总读取量及单行长度有界。
    let mut remaining = 128 * 1024 * 1024;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).ok()?;
        let name = entry.name().ok()?.to_ascii_lowercase();
        if !entry.is_file() {
            continue;
        }
        if name.starts_with("log/uglogs/")
            && name.ends_with(".xlog")
            && paths::archive_member(&name).is_ok()
        {
            return Some("安卓／鸿蒙");
        }
        if ios_app_log(&name) && paths::archive_member(&name).is_ok() {
            let mut reader = BufReader::new(entry.take(remaining));
            let mut line = Vec::new();
            let mut long_line = false;
            loop {
                line.clear();
                let size = reader
                    .by_ref()
                    .take(128 * 1024)
                    .read_until(b'\n', &mut line)
                    .ok()?;
                if size == 0 {
                    break;
                }
                remaining -= size as u64;
                if !long_line
                    && let Some(parts) = CIPHER.captures(&line)
                    && STANDARD
                        .decode(&parts[1])
                        .is_ok_and(|data| data.len() >= 16 && data.len() % 16 == 0)
                {
                    return Some("iOS");
                }
                long_line = line.last() != Some(&b'\n') && size == 128 * 1024;
            }
        }
    }
    None
}

fn decoded_member(name: &str, ios: bool, file: bool) -> Result<PathBuf, String> {
    static TIME: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^([^:]+,)([0-9]{2}):([0-9]{2}):([0-9]{2})(\.[0-9]{3}\.(?i:txt|log))$")
            .unwrap()
    });
    if ios && file && name.contains(':') {
        let path = name.replace('\\', "/");
        if let Some((parent, leaf)) = path.rsplit_once('/') {
            if let Some(parts) = TIME.captures(leaf) {
                let leaf = format!(
                    "{}{}_{}_{}{}",
                    &parts[1], &parts[2], &parts[3], &parts[4], &parts[5]
                );
                return paths::archive_member(&format!("{parent}/{leaf}"));
            }
        } else if let Some(parts) = TIME.captures(&path) {
            let leaf = format!(
                "{}{}_{}_{}{}",
                &parts[1], &parts[2], &parts[3], &parts[4], &parts[5]
            );
            return paths::archive_member(&leaf);
        }
    }
    paths::archive_member(name)
}

pub(crate) fn extract(
    path: &Path,
    cancel: &AtomicBool,
    stage: &dyn Fn(&str),
) -> Result<Analysis, AnalysisError> {
    extract_zip(path, cancel, stage, false, None)
}

fn extract_zip(
    path: &Path,
    cancel: &AtomicBool,
    stage: &dyn Fn(&str),
    ios: bool,
    local_source: Option<&Path>,
) -> Result<Analysis, AnalysisError> {
    let started = Instant::now();
    let parent = path.parent().ok_or("客户端包路径无效。")?;
    let name = path
        .file_stem()
        .ok_or("客户端包没有有效文件名。")?
        .to_string_lossy();
    let staging = tempfile::Builder::new()
        .prefix(".nasdiag-rust-")
        .tempdir_in(parent)
        .map_err(analyzer::error)?;
    let mut names = HashSet::new();
    let mut returned_originals = HashSet::new();
    let mut total = 0_u64;
    let mut buffer = [0; 64 * 1024];
    stage("正在解压客户端日志");
    // 两个包共用路径集合、展开上限和暂存目录，任一失败都不发布半成品。
    for (input, local) in [(path, false)]
        .into_iter()
        .chain(local_source.map(|source| (source, true)))
    {
        let mut archive = open(input)?;
        if archive.is_empty() || archive.len() > MAX_ZIP_ENTRIES {
            return Err(AnalysisError::Incomplete("ZIP 条目数量超出范围。".into()));
        }
        for index in 0..archive.len() {
            analyzer::check_cancel(cancel)?;
            let mut entry = archive
                .by_index(index)
                .map_err(|error| AnalysisError::Incomplete(error.to_string()))?;
            // 部分 iOS 导出器使用 UTF-8 中文文件名，但未写 ZIP 的 UTF-8 标志。
            let name = match std::str::from_utf8(entry.name_raw()) {
                Ok(raw) if local => std::borrow::Cow::Borrowed(raw),
                _ => entry
                    .name()
                    .map_err(|error| AnalysisError::Incomplete(error.to_string()))?,
            };
            let mut member =
                decoded_member(&name, ios, entry.is_file()).map_err(AnalysisError::Incomplete)?;
            if local {
                if entry.is_dir() {
                    continue;
                }
                // 平台将上传内容放在 UGLogs/Log 下，其他日志还原为同级目录。
                member = Path::new("UGLogs").join(member);
            }
            // 解密服务通常会带回上传的原文件。缺少原文件时从本地补齐。
            if local_source.is_some() && entry.is_file() {
                let original = (member.clone(), entry.size(), entry.crc32());
                if local && ios_app_log(&name) && returned_originals.remove(&original) {
                    continue;
                }
                if !local && name.strip_prefix("UGLogs/").is_some_and(ios_app_log) {
                    returned_originals.insert(original);
                }
            }
            if names.len() >= MAX_ZIP_ENTRIES {
                return Err(AnalysisError::Incomplete("ZIP 条目数量超出范围。".into()));
            }
            let destination = staging.path().join(&member);
            let key = member
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
                .to_lowercase();
            if key.is_empty()
                || !names.insert(key)
                || !(entry.is_dir() || entry.is_file())
                || entry
                    .unix_mode()
                    .is_some_and(|mode| !matches!(mode & 0o170000, 0 | 0o040000 | 0o100000))
            {
                return Err(AnalysisError::Incomplete(
                    "ZIP 含重复路径、链接或不支持的条目。".into(),
                ));
            }
            if entry.is_dir() {
                fs::create_dir_all(destination).map_err(analyzer::error)?;
                continue;
            }
            total = total.saturating_add(entry.size());
            if total > 8 * 1024 * 1024 * 1024
                || entry.size() > 64 * 1024 * 1024
                    && entry.size() > entry.compressed_size().saturating_mul(1000)
            {
                return Err(AnalysisError::Incomplete("ZIP 展开大小超出限制。".into()));
            }
            fs::create_dir_all(destination.parent().ok_or("ZIP 文件路径无效。")?)
                .map_err(analyzer::error)?;
            let mut file = File::options()
                .write(true)
                .create_new(true)
                .open(destination)
                .map_err(analyzer::error)?;
            let mut written = 0_u64;
            loop {
                analyzer::check_cancel(cancel)?;
                let size = entry
                    .read(&mut buffer)
                    .map_err(|error| AnalysisError::Incomplete(error.to_string()))?;
                if size == 0 {
                    break;
                }
                written += size as u64;
                if written > entry.size() {
                    return Err(AnalysisError::Incomplete("ZIP 文件长度与清单不符。".into()));
                }
                file.write_all(&buffer[..size]).map_err(analyzer::error)?;
            }
            if written != entry.size() {
                return Err(AnalysisError::Incomplete("ZIP 文件不完整。".into()));
            }
        }
    }
    analyzer::check_cancel(cancel)?;
    paths::without_links(parent)?;
    // Windows rename 到已存在目录会失败，保留源包和其它任务的产物。
    for index in 1..=10000 {
        let output = if index == 1 {
            parent.join(name.as_ref())
        } else {
            parent.join(format!("{name} ({index})"))
        };
        if output.try_exists().map_err(analyzer::error)? {
            continue;
        }
        fs::rename(staging.path(), &output).map_err(analyzer::error)?;
        return Ok(Analysis {
            capture: None,
            smart: None,
            serial_conflict: false,
            replacement: None,
            output,
            serial: String::new(),
            report: PathBuf::new(),
            files: names.len(),
            issues: 0,
            elapsed_ms: started.elapsed().as_millis() as u64,
        });
    }
    Err("同名目录过多，请移动已有结果后重试。".into())
}

pub fn extract_decoded(path: &Path, cancel: &AtomicBool, ios: bool) -> Result<Analysis, String> {
    extract_zip(path, cancel, &|_| {}, ios, None).map_err(|error| error.to_string())
}

pub fn merge_ios_logs(path: &Path, source: &Path, cancel: &AtomicBool) -> Result<Analysis, String> {
    extract_zip(path, cancel, &|_| {}, true, Some(source)).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::{ZipWriter, write::SimpleFileOptions};

    #[test]
    fn ios_merge_publishes_both_sources_together_or_neither() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("source.zip");
        let result = root.path().join("decoded.zip");
        let write_zip = |path: &Path, members: &[(&str, &[u8])]| {
            let mut zip = ZipWriter::new(File::create(path).unwrap());
            for &(name, bytes) in members {
                zip.start_file(name, SimpleFileOptions::default()).unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
        };
        write_zip(
            &original,
            &[
                ("Log/UgLogs/a.txt", b"cipher"),
                ("Log/UgWidgetLogs/UGWidgetIntent/widget.txt", b"widget"),
                ("Log/PlayerLogs/播放.log", b"player\xff"),
                ("Log/WLChannel/a,12:00:01.002.txt", b"channel"),
            ],
        );
        let cancel = AtomicBool::new(false);
        write_zip(&result, &[("UGLogs/Log/playerlogs/播放.log", b"collision")]);
        assert!(merge_ios_logs(&result, &original, &cancel).is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
        write_zip(
            &result,
            &[
                ("UGLogs/Log/UgLogs/a.txt", b"cipher"),
                ("UGLogs/Log/UgLogs/a.decoded", b"plain"),
            ],
        );
        assert!(merge_ios_logs(&result, &original, &AtomicBool::new(true)).is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
        let merged = merge_ios_logs(&result, &original, &cancel).unwrap();
        let logs = merged.output.join("UGLogs/Log");
        assert_eq!(merged.files, 5);
        assert_eq!(
            fs::read(logs.join("UgWidgetLogs/UGWidgetIntent/widget.txt")).unwrap(),
            b"widget"
        );
        assert_eq!(fs::read(logs.join("UgLogs/a.decoded")).unwrap(), b"plain");
        assert_eq!(
            fs::read(logs.join("PlayerLogs/播放.log")).unwrap(),
            b"player\xff"
        );
        assert_eq!(
            fs::read(logs.join("WLChannel/a,12_00_01.002.txt")).unwrap(),
            b"channel"
        );
    }

    #[test]
    fn mobile_zip_preflight_checks_local_headers_and_central_directory() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("mobile.zip");
        let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("Log/sample.txt", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"synthetic log").unwrap();
        let mut data = zip.finish().unwrap().into_inner();
        fs::write(&source, &data).unwrap();
        let (stats, status) = inspect_zip(&source);
        assert_eq!(status, Ok(()));
        assert_eq!(stats.entries, Some(1));

        fs::write(&source, &data[..data.len() - 22]).unwrap();
        let (stats, status) = inspect_zip(&source);
        assert_eq!(status, Err(ZipIssue::Invalid));
        assert_eq!(stats.entries, None);

        data[0] = 0;
        fs::write(&source, &data).unwrap();
        let (stats, status) = inspect_zip(&source);
        assert_eq!(status, Err(ZipIssue::Invalid));
        assert_eq!(stats.entries, Some(1));
    }

    #[test]
    fn windows_sample_publishes_separate_directory_and_keeps_source() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("测试客户端.zip");
        let mut zip = ZipWriter::new(File::create(&source).unwrap());
        for name in [
            "logs/mainprocess_win32_1.log",
            "logs/ugreennaspro_win32_1.log",
        ] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(b"UGREEN NAS synthetic Windows log").unwrap();
        }
        zip.finish().unwrap();
        fs::create_dir(root.path().join("测试客户端")).unwrap();
        assert!(windows_log(&source));
        let output = extract(&source, &AtomicBool::new(false), &|_| {}).unwrap();
        assert_eq!(output.output.file_name().unwrap(), "测试客户端 (2)");
        assert!(source.exists() && output.output.join("logs/mainprocess_win32_1.log").exists());
        assert!(output.report.as_os_str().is_empty());
    }

    #[test]
    fn unsafe_zip_entries_leave_no_result_or_staging_directory() {
        for names in [
            vec!["../outside.log"],
            vec!["Dir/sample.log", "dir/SAMPLE.log"],
            vec!["NUL.txt"],
        ] {
            let root = tempfile::tempdir().unwrap();
            let source = root.path().join("client.zip");
            let mut zip = ZipWriter::new(File::create(&source).unwrap());
            for name in names {
                zip.start_file(name, SimpleFileOptions::default()).unwrap();
                zip.write_all(b"synthetic").unwrap();
            }
            zip.finish().unwrap();
            assert!(extract(&source, &AtomicBool::new(false), &|_| {}).is_err());
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
        }
    }
}
