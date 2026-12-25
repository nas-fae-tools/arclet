pub use crate::rules::{Keyword, Rule};
use crate::{paths, report};
use flate2::read::MultiGzDecoder;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufReader, Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

pub const SCOPE: &str = "未命中规则不代表设备无故障。";
pub(crate) const REPORT_PATH: &str = "report/report.html";
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Evidence {
    pub file: Arc<str>,
    pub line_no: usize,
    pub line: Arc<str>,
    pub context: Vec<String>,
}
pub struct RuleResult {
    pub rule: Rule,
    pub matches: Vec<Evidence>,
    pub count: usize,
    pub grouped: bool,
}
pub fn diagnostic_result(category: &str, keyword: Keyword, matches: Vec<Evidence>) -> RuleResult {
    RuleResult {
        rule: Rule {
            file: String::new(),
            category: category.into(),
            keyword,
        },
        count: matches.len(),
        matches,
        grouped: false,
    }
}
pub struct Scan {
    pub rules: Vec<RuleResult>,
    pub files: usize,
    pub ignored: usize,
}
pub struct Analysis {
    pub(crate) smart: Option<crate::engine::smart::Summary>,
    pub(crate) capture: Option<PathBuf>,
    pub output: PathBuf,
    pub serial: String,
    pub(crate) serial_conflict: bool,
    pub report: PathBuf,
    pub files: usize,
    pub issues: usize,
    pub elapsed_ms: u64,
    pub(crate) replacement: Option<ReportReplacement>,
}

// 在任务记录落盘前保留旧文件身份，回滚后原任务仍可通过身份核验。
pub(crate) struct ReportReplacement {
    backup: Option<tempfile::TempDir>,
    target: PathBuf,
    published: paths::ReportInfo,
}

impl ReportReplacement {
    pub(crate) fn commit(mut self) {
        self.backup.take();
    }

    pub(crate) fn rollback(mut self) -> Result<(), String> {
        self.restore()
    }

    fn restore(&mut self) -> Result<(), String> {
        let Some(backup) = self.backup.take() else {
            return Ok(());
        };
        let original = backup.path().join("report.html");
        if paths::report_info(&self.target).as_ref() == Ok(&self.published)
            && fs::rename(&original, &self.target).is_ok()
        {
            return Ok(());
        }
        Err(format!(
            "旧报告已保留在 {}，请关闭占用文件的程序后恢复。",
            backup.keep().join("report.html").display()
        ))
    }
}

impl Drop for ReportReplacement {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

// 队列按错误类型决定是否重试；损坏包不能靠匹配中文错误文本判定。
#[derive(Debug)]
pub(crate) enum AnalysisError {
    Incomplete(String),
    Failed(String),
}
impl From<String> for AnalysisError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}
impl From<&str> for AnalysisError {
    fn from(message: &str) -> Self {
        Self::Failed(message.into())
    }
}
impl std::fmt::Display for AnalysisError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Incomplete(message) => {
                write!(f, "日志包不完整或已损坏，请重新下载后分析：{message}")
            }
            Self::Failed(message) => f.write_str(message),
        }
    }
}

pub fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::SeqCst) {
        Err("分析已中断，已停止本次文件写入。".into())
    } else {
        Ok(())
    }
}
pub(crate) fn error(error: impl std::fmt::Display) -> String {
    format!("读取或写入日志失败：{error}")
}
pub fn load_rules() -> Result<(Vec<RuleResult>, Vec<Regex>), String> {
    let builtin = crate::rules::builtin()?;
    // 匹配器由规则层共享；每个任务的建议、命中和计数独立可变。
    Ok((
        builtin
            .rules
            .iter()
            .map(|rule| RuleResult {
                rule: rule.clone(),
                matches: Vec::new(),
                count: 0,
                grouped: false,
            })
            .collect(),
        builtin.ignores.clone(),
    ))
}

pub fn is_archive(path: &Path) -> bool {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    name.ends_with(".tgz")
        || name.ends_with(".zip")
        || name.ends_with(".tar.gz")
        || (name.ends_with(".temp") && name.contains(".tgz"))
}
pub fn archive_output(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    for suffix in [".temp", ".tgz", ".tar.gz", ".zip"] {
        if name.to_lowercase().ends_with(suffix) {
            name.truncate(name.len() - suffix.len());
        }
    }
    path.with_file_name(name)
}

// 暂存目录归本次分析独占，失败或取消时自动回收；报告完整生成后才发布。
// 不复用用户已有的解压目录，避免重试覆盖现版结果或清理源数据。
struct Extracted {
    staging: tempfile::TempDir,
    output: PathBuf,
}
// 大成员直接解码到可复用的输出块，减少写调用。压缩输入和 tar 小成员仍按 64 KiB 缓冲。
pub(crate) const EXTRACT_BLOCK: usize = 256 * 1024;

fn extract(path: &Path, cancel: &AtomicBool) -> Result<Extracted, AnalysisError> {
    let desired = archive_output(path);
    let parent = path.parent().ok_or("日志包路径无效")?;
    paths::without_links(parent)?;
    let staging = tempfile::Builder::new()
        .prefix(".nasdiag-rust-")
        .tempdir_in(parent)
        .map_err(|e| format!("创建解压暂存目录失败 {}：{e}", parent.display()))?;
    let result = (|| {
        let file =
            File::open(path).map_err(|e| format!("打开源日志包失败 {}：{e}", path.display()))?;
        let decoder = gzip_reader(file);
        // 合并 tar 头和小成员的短读，让解码器按块产出数据。
        let mut archive = tar::Archive::new(BufReader::with_capacity(64 * 1024, decoder));
        let mut names = BTreeMap::new();
        let mut buffer = vec![0; EXTRACT_BLOCK];
        let mut last_dir = staging.path().to_owned();
        for entry in archive
            .entries()
            .map_err(|e| AnalysisError::Incomplete(e.to_string()))?
        {
            check_cancel(cancel)?;
            let mut entry = entry.map_err(|e| AnalysisError::Incomplete(e.to_string()))?;
            let name = entry
                .path()
                .map_err(|e| AnalysisError::Incomplete(e.to_string()))?
                .to_string_lossy()
                .into_owned();
            let kind = entry.header().entry_type();
            if !kind.is_dir() && !kind.is_file() {
                continue;
            }
            let relative = if kind.is_file() {
                paths::archive_file_member(&name)?
            } else {
                paths::archive_member(&name)?
            };
            let key = relative.to_string_lossy().to_lowercase();
            let source_name = name.replace('\\', "/");
            if names
                .get(&key)
                .is_some_and(|previous| *previous != source_name)
            {
                return Err(
                    format!("日志包包含 Windows 名称冲突，未覆盖任何已有文件：{name}").into(),
                );
            }
            names.insert(key, source_name);
            let destination = staging.path().join(relative);
            // 只在独占暂存目录中复用上一次建目录的结果，成员路径和冲突仍逐个校验。
            let directory = if kind.is_dir() {
                destination.as_path()
            } else {
                destination.parent().ok_or("包内文件路径无效")?
            };
            if directory != last_dir {
                fs::create_dir_all(directory)
                    .map_err(|e| format!("创建包内目录失败 {}：{e}", directory.display()))?;
                directory.clone_into(&mut last_dir);
            }
            if kind.is_file() {
                // 暂存目录由本次任务新建且从不创建链接；重复成员沿用现版最后一份覆盖语义。
                let mut output = File::create(&destination)
                    .map_err(|e| format!("无法写入 {}：{e}", destination.display()))?;
                copy_cancel(&mut entry, &mut output, &mut buffer, cancel)?;
            }
        }
        // tar 的结束标志不代表 gzip CRC 正确；必须将解码器读到真正 EOF。
        let mut decoder = archive.into_inner();
        copy_cancel(&mut decoder, &mut std::io::sink(), &mut buffer, cancel)?;
        check_cancel(cancel)?;
        let mut output = desired.clone();
        let name = desired.file_name().ok_or("结果路径无效")?.to_string_lossy();
        let mut suffix = 2;
        while output.exists() {
            output = parent.join(format!("{name}_rust{suffix}"));
            suffix += 1;
        }
        Ok(output)
    })();
    result.map(|output| Extracted { staging, output })
}
pub(crate) fn gzip_reader(file: File) -> impl Read {
    // 大块读取压缩输入，减少解包时的文件系统调用。
    flate2::bufread::MultiGzDecoder::new(BufReader::with_capacity(64 * 1024, file))
}
fn copy_cancel(
    input: &mut impl Read,
    output: &mut impl Write,
    buffer: &mut [u8],
    cancel: &AtomicBool,
) -> Result<(), AnalysisError> {
    loop {
        check_cancel(cancel)?;
        let n = input
            .read(buffer)
            .map_err(|e| AnalysisError::Incomplete(e.to_string()))?;
        if n == 0 {
            return Ok(());
        }
        output.write_all(&buffer[..n]).map_err(error)?;
    }
}

pub fn files(root: &Path, cancel: &AtomicBool) -> Result<Vec<PathBuf>, String> {
    paths::without_links(root)?;
    let mut result = Vec::new();
    let mut queue = vec![root.to_path_buf()];
    while let Some(directory) = queue.pop() {
        check_cancel(cancel)?;
        for item in fs::read_dir(directory).map_err(error)? {
            check_cancel(cancel)?;
            let item = item.map_err(error)?;
            if item
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case("report")
            {
                continue;
            }
            if item.metadata().map_err(error)?.file_attributes()
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                != 0
            {
                continue;
            }
            let kind = item.file_type().map_err(error)?;
            if kind.is_dir() {
                queue.push(item.path());
            } else if kind.is_file() {
                result.push(item.path());
            }
        }
    }
    result.sort();
    Ok(result)
}
pub fn archive_inputs(inputs: &[String], cancel: &AtomicBool) -> Result<Vec<String>, String> {
    discover_archives(inputs, None, &|| check_cancel(cancel))
}
pub(crate) fn discover_archives(
    inputs: &[String],
    monitored: Option<&crate::watch::ScanOutputs>,
    check: &impl Fn() -> Result<(), String>,
) -> Result<Vec<String>, String> {
    let mut result = Vec::new();
    for input in inputs {
        check()?;
        let path = paths::local_path(input)?;
        if path.is_file() {
            if !is_archive(&path) {
                return Err("请选择 TGZ、TGZ.TEMP 或 TAR.GZ 或 ZIP。".into());
            }
            result.push(path.to_string_lossy().into_owned());
        } else {
            discover(&path, &path, monitored, check, &mut result)?;
        }
    }
    let mut seen = std::collections::HashSet::new();
    result.retain(|p| seen.insert(p.to_lowercase()));
    Ok(result)
}

pub(crate) fn log_archive(path: &Path) -> bool {
    if crate::client_zip::is_zip(path) {
        return crate::client_zip::windows_log(path);
    }
    if !is_archive(path) {
        return false;
    }
    if path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
        .contains("diag_")
    {
        return true;
    }
    // 沿用现版对改名日志包的识别：只读第一个 tar 条目的顶层目录。
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut archive = tar::Archive::new(MultiGzDecoder::new(file));
    let Ok(mut entries) = archive.entries() else {
        return false;
    };
    let Some(Ok(entry)) = entries.next() else {
        return false;
    };
    let Ok(name) = entry.path() else {
        return false;
    };
    let name = name.to_string_lossy().replace('\\', "/");
    name.trim_start_matches("./")
        .split('/')
        .next()
        .unwrap_or("")
        .to_lowercase()
        .contains("diag_")
}

pub(crate) fn output_marker(path: &Path) -> bool {
    // 暂存尚未发布，里面的包也不能被本进程监控重新发现。
    if path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with(".nasdiag-rust-"))
    {
        return true;
    }
    if path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
        .contains("diag_")
    {
        return true;
    }
    ["report.html", "report-rust.html"]
        .iter()
        .any(|name| path.join("report").join(name).is_file())
}

pub(crate) fn output_for_scan(path: &Path) -> bool {
    if output_marker(path) {
        return true;
    }
    if let Some(parent) = path.parent()
        && let Ok(siblings) = fs::read_dir(parent)
    {
        for item in siblings.flatten() {
            if item.file_type().is_ok_and(|t| t.is_file())
                && crate::watch::key(&archive_output(&item.path())) == crate::watch::key(path)
                && log_archive(&item.path())
            {
                return true;
            }
        }
    }
    false
}

fn discover(
    root: &Path,
    directory: &Path,
    monitored: Option<&crate::watch::ScanOutputs>,
    check: &impl Fn() -> Result<(), String>,
    found: &mut Vec<String>,
) -> Result<(), String> {
    paths::without_links(directory)?;
    // 一遍枚举即可识别同级改名包的解压目录，不为每个子目录重读整个父目录。
    let mut children = Vec::new();
    let mut outputs = std::collections::HashSet::new();
    for item in fs::read_dir(directory).map_err(error)? {
        check()?;
        let item = item.map_err(error)?;
        let kind = item.file_type().map_err(error)?;
        let path = item.path();
        if kind.is_file() && !is_archive(&path) {
            continue;
        }
        if item.metadata().map_err(error)?.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            continue;
        }
        if kind.is_dir() {
            if monitored.is_some_and(|outputs| !outputs.can_enter(root, &path))
                || directory == root
                    && item
                        .file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case("temp")
            {
                continue;
            }
            children.push(path);
        } else if kind.is_file() && log_archive(&path) {
            outputs.insert(crate::watch::key(&archive_output(&path)));
            found.push(path.to_string_lossy().into_owned());
        }
    }
    for child in children {
        check()?;
        if !outputs.contains(&crate::watch::key(&child)) && !output_marker(&child) {
            discover(root, &child, monitored, check, found)?;
        }
    }
    Ok(())
}

pub fn scan(root: &Path, cancel: &AtomicBool) -> Result<Scan, String> {
    let mut logs = crate::structured::Logs::new(root, cancel)?;
    crate::rules::scan::scan_logs(&mut logs)
}

pub fn analyze(
    input: &Path,
    cancel: &AtomicBool,
    stage: impl Fn(&str),
) -> Result<Analysis, String> {
    let mut analysis = analyze_job(input, cancel, &stage, None).map_err(|e| e.to_string())?;
    if let Some(replacement) = analysis.replacement.take() {
        replacement.commit();
    }
    Ok(analysis)
}

pub(crate) fn analyze_job(
    input: &Path,
    cancel: &AtomicBool,
    stage: &dyn Fn(&str),
    task_id: Option<&str>,
) -> Result<Analysis, AnalysisError> {
    analyze_output(input, cancel, stage, task_id, None)
}

pub(crate) fn analyze_output(
    input: &Path,
    cancel: &AtomicBool,
    stage: &dyn Fn(&str),
    task_id: Option<&str>,
    reuse: Option<&Path>,
) -> Result<Analysis, AnalysisError> {
    if input.is_file() && crate::client_zip::is_zip(input) {
        return crate::client_zip::extract(input, cancel, stage);
    }
    let started = Instant::now();
    paths::without_links(input)?;
    check_cancel(cancel)?;
    let extracted = if input.is_dir() {
        None
    } else {
        if !is_archive(input) {
            return Err("不支持的文件格式，请选择 TGZ、TGZ.TEMP、TAR.GZ、ZIP 或日志目录。".into());
        }
        stage("正在解压日志包");
        Some(extract(input, cancel)?)
    };
    let root = extracted.as_ref().map_or(input, |e| e.staging.path());
    // 整包分析的内层 gzip 与外层解包同属解压阶段，扫描收到的清单只有已解出的文件。
    let mut logs = crate::structured::Logs::load(root, cancel, extracted.is_some())?;
    let reuse = match reuse {
        Some(output) if extracted.is_some() && !logs.matches_output(output)? => None,
        other => other,
    };
    let output = reuse.unwrap_or_else(|| extracted.as_ref().map_or(input, |e| e.output.as_path()));
    // 菜单只使用本次文件清单给出的唯一采集根提示，实际复制时重新枚举核对。
    let capture = {
        let mut roots = logs
            .primary_paths()
            .filter_map(|p| crate::rules::storage::root_for(p, root));
        roots
            .next()
            .filter(|first| roots.all(|other| other == *first))
            .and_then(|p| {
                p.strip_prefix(root)
                    .ok()
                    .map(|relative| output.join(relative))
            })
    };
    stage("正在扫描日志");
    logs.match_root = output;
    for warning in &logs.warnings {
        stage(warning);
    }
    let mut scan = crate::rules::scan::scan_logs(&mut logs)?;
    stage("正在解析设备、磁盘与硬件诊断");
    let structured = crate::structured::collect_logs(&logs, &mut scan)?;
    check_cancel(cancel)?;
    stage("正在生成诊断报告");
    let report_root = reuse.unwrap_or(root);
    let report_dir = report_root.join("report");
    if report_dir.exists() {
        paths::without_links(&report_dir)?;
    } else {
        fs::create_dir(&report_dir).map_err(error)?;
    }
    let report = report_root.join(REPORT_PATH);
    let mut file = tempfile::NamedTempFile::new_in(&report_dir).map_err(error)?;
    report::render(
        input,
        output,
        &scan,
        &structured,
        started.elapsed().as_millis() as u64,
        task_id,
        |chunk| {
            check_cancel(cancel)?;
            file.write_all(chunk).map_err(error)
        },
    )?;
    check_cancel(cancel)?;
    file.as_file().sync_all().map_err(error)?;
    check_cancel(cancel)?;
    let published = paths::report_info(file.path())?;
    let replacement = if fs::symlink_metadata(&report).is_ok() {
        let original = paths::report_info(&report)?;
        if extracted.is_none() || reuse.is_some() {
            let backup = tempfile::Builder::new()
                .prefix(".report-previous-")
                .tempdir_in(&report_dir)
                .map_err(error)?;
            fs::hard_link(&report, backup.path().join("report.html"))
                .map_err(|e| format!("无法保留旧报告：{e}"))?;
            if paths::report_info(&report)? != original
                || paths::report_info(&backup.path().join("report.html"))? != original
            {
                return Err("报告在更新期间发生变化，请重新分析。".into());
            }
            check_cancel(cancel)?;
            file.persist(&report)
                .map_err(|e| format!("无法覆盖报告，请关闭占用报告的程序后重试：{e}"))?;
            Some(ReportReplacement {
                backup: Some(backup),
                target: report.clone(),
                published,
            })
        } else {
            file.persist(&report).map_err(error)?;
            None
        }
    } else {
        file.persist_noclobber(&report).map_err(error)?;
        None
    };
    paths::report_info(&report)?;
    let relative_report = report.strip_prefix(report_root).map_err(error)?;
    let report = output.join(relative_report);
    if let Some(extracted) = &extracted
        && reuse.is_none()
    {
        if output.try_exists().map_err(error)? {
            return Err("结果目录在分析期间已被占用，请重试；未覆盖已有文件。".into());
        }
        paths::without_links(extracted.staging.path())?;
        fs::rename(extracted.staging.path(), output).map_err(|e| {
            format!(
                "保存分析结果失败 {}：{e}；请检查目录权限后重试。",
                output.display()
            )
        })?;
    }
    Ok(Analysis {
        smart: Some(crate::engine::smart::Summary::from_disks(&structured.disks)),
        capture,
        output: output.to_path_buf(),
        serial: structured.device.sn.trim().to_owned(),
        serial_conflict: structured.device.sn_conflict,
        report,
        files: scan.files,
        issues: scan.rules.iter().map(|r| r.count).sum(),
        elapsed_ms: started.elapsed().as_millis() as u64,
        replacement,
    })
}
