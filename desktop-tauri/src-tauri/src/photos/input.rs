use super::*;
use flate2::read::MultiGzDecoder;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read},
};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

impl Input {
    pub(super) fn new(path: PathBuf, phone: bool, task: Option<String>) -> Result<Self, String> {
        let identity = if path.is_dir() {
            paths::directory_identity(&path)?
        } else {
            paths::report_info(&path)?.identity
        };
        Ok(Self {
            path,
            phone,
            task,
            identity,
        })
    }
    pub(super) fn verify(&self) -> Result<(), String> {
        let now = Self::new(self.path.clone(), self.phone, None)?;
        if self.identity != now.identity {
            return Err("日志已被替换，请重新选择。".into());
        }
        Ok(())
    }
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    New,
    Old,
    Phone,
}
fn kind(name: &str, phone: bool) -> Option<Kind> {
    let name = name.to_ascii_lowercase();
    let base = leaf(&name);
    if phone {
        return (base.ends_with(".txt") || base.ends_with(".log")).then_some(Kind::Phone);
    }
    if !parser_regex!(r"^(photo|syncbackup)_serv\.slog(?:\.\d+)?(?:\.gz)?$").is_match(base) {
        return None;
    }
    Some(if base.starts_with("syncbackup") {
        Kind::Old
    } else {
        Kind::New
    })
}
fn open(path: &Path) -> Result<(File, paths::ReportInfo), String> {
    let _pins = file_operations::pin_parents(path)?;
    let file = file_operations::open(path, false, FILE_SHARE_READ)?;
    let info = file_operations::identity(&file)?.report_info()?;
    if info != paths::report_info(path)? {
        return Err("日志已变化，请重新选择。".into());
    }
    Ok((file, info))
}
// 只把受支持的普通成员交给逐行读取器，压缩包成员名始终只作证据标签。
fn visit(
    input: &Input,
    wanted: Option<&str>,
    cancel: &AtomicBool,
    mut consume: impl FnMut(&str, Kind, &paths::ReportInfo, &mut dyn Read) -> Result<(), String>,
) -> Result<(), String> {
    let path = &input.path;
    let _pins = file_operations::pin_parents(path)?;
    input.verify()?;
    let accepts = |s: &str| wanted.is_none_or(|w| w == s) && kind(s, input.phone).is_some();
    let mut read = |name: &str, info: &paths::ReportInfo, stream: &mut dyn Read| {
        let Some(k) = kind(name, input.phone) else {
            return Ok(());
        };
        if name.to_ascii_lowercase().ends_with(".gz") {
            consume(name, k, info, &mut MultiGzDecoder::new(stream))
        } else {
            consume(name, k, info, stream)
        }
    };
    if path.is_dir() {
        let _root = file_operations::pin_parents(&path.join("log"))?;
        input.verify()?;
        for member in crate::analyzer::files(path, cancel)? {
            let name = member
                .strip_prefix(path)
                .map_err(error)?
                .to_string_lossy()
                .replace('\\', "/");
            if !accepts(&name) {
                continue;
            }
            let (mut file, info) = open(&member)?;
            read(&name, &info, &mut file)?;
        }
    } else {
        let (mut file, info) = open(path)?;
        if input.identity != info.identity {
            return Err("日志已变化，请重新选择。".into());
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".zip") {
            let mut archive = zip::ZipArchive::new(file).map_err(error)?;
            for i in 0..archive.len() {
                check_cancel(cancel)?;
                let name = archive
                    .name_for_index(i)
                    .ok_or("无法读取 ZIP 分卷名。")?
                    .map_err(error)?
                    .replace('\\', "/");
                if !accepts(&name) {
                    continue;
                }
                let mut entry = archive.by_index(i).map_err(error)?;
                if entry.is_file() && !entry.is_symlink() {
                    read(&name, &info, &mut entry)?;
                }
            }
        } else if lower.ends_with(".tar") || lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
            let stream: Box<dyn Read> = if lower.ends_with(".tar") {
                Box::new(file)
            } else {
                Box::new(MultiGzDecoder::new(file))
            };
            let mut archive = tar::Archive::new(BufReader::new(stream));
            for entry in archive.entries().map_err(error)? {
                check_cancel(cancel)?;
                let mut entry = entry.map_err(error)?;
                let name = entry
                    .path()
                    .map_err(error)?
                    .to_string_lossy()
                    .replace('\\', "/");
                if entry.header().entry_type().is_file() && accepts(&name) {
                    read(&name, &info, &mut entry)?;
                }
            }
        } else if accepts(&name) {
            read(&name, &info, &mut file)?
        }
    }
    Ok(())
}
fn lines(
    reader: &mut dyn Read,
    cancel: &AtomicBool,
    mut line: impl FnMut(usize, &[u8]) -> bool,
) -> Result<usize, String> {
    let mut input = BufReader::with_capacity(64 * 1024, reader);
    let mut buf = Vec::new();
    let mut n = 0;
    let mut size = 0u64;
    loop {
        check_cancel(cancel)?;
        buf.clear();
        let read = input
            .by_ref()
            .take(10 * 1024 * 1024 + 1)
            .read_until(b'\n', &mut buf)
            .map_err(error)?;
        if read == 0 {
            break;
        }
        size += read as u64;
        if read > 10 * 1024 * 1024 || size > 2u64.pow(31) {
            return Err("相册日志超过 2 GB 或单行超过 10 MiB，请拆分后重试。".into());
        }
        n += 1;
        if !line(n, &buf) {
            break;
        }
    }
    Ok(n)
}
#[cfg(test)]
pub(super) fn load(inputs: &[Input], cancel: &AtomicBool) -> Result<Audit, String> {
    load_with_progress(inputs, cancel, |_| {})
}
pub(super) fn load_with_progress(
    inputs: &[Input],
    cancel: &AtomicBool,
    progress: impl Fn(&str),
) -> Result<Audit, String> {
    let mut parser = parse::Parser::default();
    let mut seen = BTreeSet::new();
    for (index, input) in inputs.iter().enumerate() {
        progress(if input.phone {
            "核对手机日志"
        } else {
            "读取相册日志"
        });
        let mut names = BTreeSet::new();
        let mut nas_folder = None;
        let before = parser.audit.files.len();
        visit(input, None, cancel, |name, k, info, stream| {
            if !names.insert(name.to_owned()) {
                return Err(format!("日志包存在重名分卷 {name}，请分别核对。"));
            }
            // 沿用原工具按解压内容识别完全重复的分卷，不能仅按文件名忽略不同内容的 .gz 副本。
            let mut hash = Sha256::new();
            let mut part = parse::Parser::default();
            let file = parser.audit.files.len();
            let mut start = String::new();
            let mut end = String::new();
            let count = lines(stream, cancel, |n, bytes| {
                hash.update(bytes);
                let line = String::from_utf8_lossy(bytes);
                let line = line.trim_end();
                if !part.interested(k, line) {
                    return true;
                }
                let time = parse::stamp(line);
                if !time.is_empty() {
                    if start.is_empty() {
                        start = time.clone()
                    }
                    end = time.clone()
                }
                part.push(
                    k,
                    line,
                    Evidence {
                        file,
                        line: n,
                        time,
                    },
                );
                true
            })?;
            if !seen.insert((input.phone, hash.finalize())) {
                return Ok(());
            }
            if k == Kind::Phone && part.empty() {
                return Ok(());
            }
            if k != Kind::Phone && !part.empty() {
                let folder = parent(name).trim_start_matches("./");
                if nas_folder.get_or_insert_with(|| folder.to_owned()) != folder {
                    return Err("发现多个 NAS 相册日志目录，请分别选择单台设备的采集目录。".into());
                }
            }
            parser.audit.files.push(Source {
                name: name.to_owned(),
                input: index,
                info: info.clone(),
                lines: count,
                start,
                end,
            });
            parser.merge(part);
            Ok(())
        })?;
        if parser.audit.files.len() == before {
            return Err(if input.phone {
                "未找到手机备份日志，请先解密 XLOG 或选择含相册记录的明文日志。"
            } else {
                "未找到 photo_serv.slog 或 syncbackup_serv.slog，请核对 NAS 日志。"
            }
            .into());
        }
    }
    progress("关联备份记录");
    let mut audit = parser.finish(cancel)?;
    if inputs.iter().any(|i| i.phone) && audit.phone.is_empty() {
        audit
            .warnings
            .push("手机日志缺少可识别的文件处理结果，请检查时间范围和解密状态。".into());
    }
    Ok(audit)
}
pub(super) fn read_line(
    inputs: &[Input],
    sources: &[Source],
    args: &Value,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let source = args["file"]
        .as_u64()
        .and_then(|i| sources.get(i as usize))
        .ok_or("请选择有效的证据。")?;
    let line = args["line"].as_u64().ok_or("请选择有效的行号。")? as usize;
    let mut result = String::new();
    visit(
        &inputs[source.input],
        Some(&source.name),
        cancel,
        |_, _, info, stream| {
            if source.info != *info {
                return Err("日志已变化，请重新核对。".into());
            }
            lines(stream, cancel, |n, bytes| {
                if n.abs_diff(line) <= 2 {
                    result.push_str(&format!(
                        "{} {n}  {}\n",
                        if n == line { "›" } else { " " },
                        String::from_utf8_lossy(bytes).trim_end()
                    ))
                }
                n < line.saturating_add(2)
            })?;
            Ok(())
        },
    )?;
    if result.is_empty() {
        return Err("未找到对应日志行，请重新核对。".into());
    }
    Ok(result)
}
