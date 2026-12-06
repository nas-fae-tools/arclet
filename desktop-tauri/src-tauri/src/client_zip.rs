use crate::{
    analyzer::{self, Analysis, AnalysisError},
    paths,
};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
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

pub(crate) fn windows_log(path: &Path) -> bool {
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
        for (prefix, main) in [("mainprocess_win32_", true), ("ugreennaspro_win32_", false)] {
            let Some(build) = name
                .strip_prefix(prefix)
                .and_then(|name| name.strip_suffix(".log"))
            else {
                continue;
            };
            if build.is_empty() {
                continue;
            }
            let mut bytes = Vec::new();
            if entry.by_ref().take(65536).read_to_end(&mut bytes).is_ok()
                && product(&String::from_utf8_lossy(&bytes))
            {
                let key = (
                    parent.to_string_lossy().to_ascii_lowercase(),
                    build.to_owned(),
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

pub(crate) fn extract(
    path: &Path,
    cancel: &AtomicBool,
    stage: &dyn Fn(&str),
) -> Result<Analysis, AnalysisError> {
    let started = Instant::now();
    let mut archive = open(path)?;
    if archive.is_empty() || archive.len() > 100_000 {
        return Err(AnalysisError::Incomplete("ZIP 条目数量超出范围。".into()));
    }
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
    let mut total = 0_u64;
    let mut buffer = [0; 64 * 1024];
    stage("正在解压客户端日志");
    for index in 0..archive.len() {
        analyzer::check_cancel(cancel)?;
        let mut entry = archive
            .by_index(index)
            .map_err(|error| AnalysisError::Incomplete(error.to_string()))?;
        let name = entry
            .name()
            .map_err(|error| AnalysisError::Incomplete(error.to_string()))?;
        let member = paths::archive_member(&name).map_err(AnalysisError::Incomplete)?;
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
    drop(archive);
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

pub fn extract_decoded(path: &Path, cancel: &AtomicBool) -> Result<Analysis, String> {
    extract(path, cancel, &|_| {}).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::{ZipWriter, write::SimpleFileOptions};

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
