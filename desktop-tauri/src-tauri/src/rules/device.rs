//! 现版结构化采集的 Rust 实现。所有来源只属于一次任务；缺少采集不能当作正常。
use crate::analyzer::{self, Evidence, Scan};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

pub fn re(pattern: &str) -> Regex {
    crate::rules::re2_regex(pattern, false).expect("已测试的内置解析表达式")
}
pub fn model_key(s: &str) -> String {
    s.trim()
        .to_uppercase()
        .replace([' ', '-'], "")
        .trim_start_matches("UGREEN")
        .replace("PLUS", "+")
}
pub fn normalize_model(s: &str) -> String {
    let s = s.trim();
    let upper = s.to_uppercase();
    if upper.contains("TO BE FILLED")
        || upper.contains("DEFAULT STRING")
        || upper.contains("SYSTEM PRODUCT")
        || upper == "NONE"
    {
        return String::new();
    }
    const MODELS: &[&str] = &[
        "DXP4800",
        "DXP2800",
        "DXP480T Plus",
        "DXP4800 Plus",
        "DXP6800 Plus",
        "DXP6800 Pro",
        "DXP8800",
        "DXP8800 Plus",
        "DXP8800 Pro",
        "DXP6800",
        "DXP4800S",
        "DXP4800 Pro",
        "DXP6800 Ultra",
        "DXP8800 Ultra",
        "DXP4800 GT",
        "DXP2800 GT",
        "DH2600",
        "DH2300",
        "DH4300 Plus",
        "iDX6011 Pro",
        "DX4700",
        "DX4700+",
        "DX4600 Pro",
        "DX4600+",
        "DX4600",
    ];
    MODELS
        .iter()
        .find(|m| model_key(m) == model_key(s))
        .copied()
        .unwrap_or(s)
        .to_owned()
}
// 只走两种时间规则都接受的行首格式，紧凑时区、嵌入时间及其它格式交回各自解析器。
pub(super) fn leading_iso(line: &str) -> Option<(&str, time::OffsetDateTime)> {
    let bytes = line.as_bytes();
    if !bytes.starts_with(b"20") || bytes.get(10) != Some(&b'T') {
        return None;
    }
    let stamp = line.split_once(' ').map_or(line, |(stamp, _)| stamp);
    if stamp.len() < 25 || !matches!(stamp.as_bytes()[stamp.len() - 6], b'+' | b'-') {
        return None;
    }
    let at =
        time::OffsetDateTime::parse(stamp, &time::format_description::well_known::Rfc3339).ok()?;
    Some((stamp, at))
}
pub(super) fn timestamp_text(line: &str) -> Option<&str> {
    static STAMP: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        re(r"20\d\d[-/]\d\d[-/]\d\d[T ]\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|[+-]\d\d:?\d\d)?")
    });
    STAMP.find(line).map(|stamp| stamp.as_str())
}
pub fn timestamp(line: &str) -> String {
    timestamp_text(line).map_or(String::new(), |stamp| stamp.replace('/', "-"))
}
// ISO 带偏移按实际时刻比较；无偏移快照按本机时区，与现版保持一致。
pub fn time_key(s: &str) -> i128 {
    let mut iso = s.replacen(' ', "T", 1);
    if iso.len() >= 24
        && matches!(iso.as_bytes()[iso.len() - 5], b'+' | b'-')
        && !iso[iso.len() - 5..].contains(':')
    {
        iso.insert(iso.len() - 2, ':');
    }
    if let Ok(t) = time::OffsetDateTime::parse(&iso, &time::format_description::well_known::Rfc3339)
    {
        return t.unix_timestamp_nanos();
    }
    let naive = s.replace('T', " ");
    // 应用中心事件与服务横幅常落在同一秒；丢弃小数秒会让旧版本错误地胜出。
    for format in [
        time::macros::format_description!(
            "[year]-[month]-[day] [hour]:[minute]:[second].[subsecond]"
        ),
        time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
    ] {
        if let Ok(t) = time::PrimitiveDateTime::parse(&naive, format) {
            let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
            return t.assume_offset(offset).unix_timestamp_nanos();
        }
    }
    0
}
pub fn compact_time(s: &str) -> String {
    if s.len() != 14 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return String::new();
    }
    let result = format!(
        "{}-{}-{}T{}:{}:{}",
        &s[..4],
        &s[4..6],
        &s[6..8],
        &s[8..10],
        &s[10..12],
        &s[12..14]
    );
    if time_key(&result) == 0 {
        String::new()
    } else {
        result
    }
}

pub struct Logs<'a> {
    pub root: &'a Path,
    // 解包暂存路径不能改变依赖目录片段的规则匹配语义。
    pub(crate) match_root: &'a Path,
    pub paths: Vec<PathBuf>,
    primary: Vec<usize>,
    pub(super) file_times: BTreeMap<PathBuf, super::storage::time::FileTimes>,
    pub(super) absent_markers: BTreeMap<PathBuf, &'static str>,
    pub(crate) warnings: Vec<String>,
    pub cancel: &'a AtomicBool,
}
impl<'a> Logs<'a> {
    pub fn new(root: &'a Path, cancel: &'a AtomicBool) -> Result<Self, String> {
        Self::load(root, cancel, false)
    }

    pub(crate) fn load(
        root: &'a Path,
        cancel: &'a AtomicBool,
        extract_gzip: bool,
    ) -> Result<Self, String> {
        let mut paths = Vec::new();
        let mut warnings = Vec::new();
        let mut buffer = vec![
            0;
            if extract_gzip {
                analyzer::EXTRACT_BLOCK
            } else {
                64 * 1024
            }
        ];
        // 外层包损坏仍使任务失败；内层轮转日志沿用现版的整文件跳过语义。
        // 在任何规则读取前流式校验一次，避免 CRC 尾部失败后留下部分命中，
        // 也避免设备、开关机等多次采集各自贡献不同的损坏前缀。源文件不改写。
        for path in analyzer::files(root, cancel)? {
            analyzer::check_cancel(cancel)?;
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("gz"))
            {
                let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy();
                let plaintext = if extract_gzip {
                    // 解包暂存目录由本任务独占。若包内已经提供同名明文，就保留并使用它。
                    let target = path
                        .file_stem()
                        .and_then(|name| name.to_str())
                        .and_then(|name| crate::paths::archive_member(name).ok())
                        .filter(|path| {
                            path.file_name()
                                .is_some_and(|name| !name.eq_ignore_ascii_case("report"))
                                && !path
                                    .extension()
                                    .is_some_and(|ext| ext.eq_ignore_ascii_case("gz"))
                        })
                        .map(|name| path.with_file_name(name));
                    let Some(target) = target else {
                        warnings.push(format!(
                            "已跳过无法安全生成明文的压缩日志 {relative}。请检查包内文件名。"
                        ));
                        continue;
                    };
                    match target.symlink_metadata() {
                        Ok(existing) => {
                            if !existing.is_file() {
                                warnings.push(format!(
                                    "已跳过压缩日志 {relative}：解压文件名与已有目录冲突。"
                                ));
                            }
                            continue;
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(target),
                        Err(e) => return Err(format!("检查 {relative} 的解压目标失败：{e}")),
                    }
                } else {
                    None
                };
                let file = File::open(&path).map_err(|e| format!("读取 {relative} 失败：{e}"))?;
                let mut decoder = analyzer::gzip_reader(file);
                let write_error = |e: std::io::Error| {
                    format!("生成 {relative} 的明文副本失败：{e}。请检查磁盘空间和权限。")
                };
                let mut plaintext = plaintext
                    .map(|target| {
                        tempfile::NamedTempFile::new_in(root).map(|output| (output, target))
                    })
                    .transpose()
                    .map_err(write_error)?;
                let damaged = loop {
                    analyzer::check_cancel(cancel)?;
                    match decoder.read(&mut buffer) {
                        Ok(0) => break None,
                        Ok(n) => {
                            if let Some((output, _)) = &mut plaintext {
                                output.write_all(&buffer[..n]).map_err(write_error)?;
                            }
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::InvalidInput
                                    | std::io::ErrorKind::InvalidData
                                    | std::io::ErrorKind::UnexpectedEof
                            ) =>
                        {
                            break Some(e);
                        }
                        Err(e) => return Err(format!("读取 {relative} 失败：{e}")),
                    }
                };
                if let Some(error) = damaged {
                    warnings.push(format!("已跳过损坏的压缩日志 {relative}：{error}。其余日志继续分析；如需补全该文件证据，请重新导出日志包。"));
                    continue;
                }
                if let Some((output, target)) = plaintext {
                    analyzer::check_cancel(cancel)?;
                    output
                        .persist_noclobber(&target)
                        .map_err(|e| write_error(e.error))?;
                    // 本次生成且已校验的明文直接供各规则读取，原件只保留在结果目录。
                    paths.push(target);
                    continue;
                }
            }
            paths.push(path);
        }
        paths.sort();
        // 多个采集器复用相同的轮转选择。只有直接分析目录时清单里才会保留 gzip。
        let primary = if extract_gzip {
            (0..paths.len()).collect()
        } else {
            let path_set: HashSet<_> = paths
                .iter()
                .map(|p| p.to_string_lossy().to_lowercase())
                .collect();
            (0..paths.len())
                .filter(|&i| {
                    !path_set.contains(&format!("{}.gz", paths[i].to_string_lossy().to_lowercase()))
                })
                .collect()
        };
        Ok(Self {
            root,
            match_root: root,
            paths,
            primary,
            file_times: BTreeMap::new(),
            absent_markers: BTreeMap::new(),
            warnings,
            cancel,
        })
    }
    pub fn relative(&self, path: &Path) -> String {
        path.strip_prefix(self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }
    // 只有本次完整读过、且确实缺少该规则必要标记的文件才能跳过复读。
    pub(super) fn may_contain(&self, path: &Path, marker: &str) -> bool {
        self.absent_markers.get(path).copied() != Some(marker)
    }
    pub(crate) fn evidence_path(&self, path: &Path) -> String {
        self.relative(path)
    }

    // 已核验报告不能证明其它文件未被改写。复用前逐块核对每份扫描输入，
    // 包括包内自带的同名明文；无法核验时保留旧目录，改为发布完整新结果。
    pub(crate) fn matches_output(&self, output: &Path) -> Result<bool, String> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        let mut a = vec![0; 128 * 1024];
        let mut b = vec![0; a.len()];
        for source in &self.paths {
            analyzer::check_cancel(self.cancel)?;
            let target = output.join(source.strip_prefix(self.root).map_err(analyzer::error)?);
            if crate::paths::without_links(&target).is_err() {
                return Ok(false);
            }
            let Ok(mut old) = File::options()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&target)
            else {
                return Ok(false);
            };
            let mut new = File::open(source).map_err(analyzer::error)?;
            let mut left = new.metadata().map_err(analyzer::error)?.len();
            if !old.metadata().is_ok_and(|m| m.is_file() && m.len() == left) {
                return Ok(false);
            }
            while left > 0 {
                analyzer::check_cancel(self.cancel)?;
                let count = left.min(a.len() as u64) as usize;
                new.read_exact(&mut a[..count]).map_err(analyzer::error)?;
                if old.read_exact(&mut b[..count]).is_err() || a[..count] != b[..count] {
                    return Ok(false);
                }
                left -= count as u64;
            }
        }
        Ok(true)
    }
    pub fn lines(&self, path: &Path, mut action: impl FnMut(usize, &str)) -> Result<(), String> {
        let file =
            File::open(path).map_err(|e| format!("读取 {} 失败：{e}", self.relative(path)))?;
        let reader: Box<dyn Read> = if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("gz"))
        {
            Box::new(analyzer::gzip_reader(file))
        } else {
            Box::new(file)
        };
        let mut reader = BufReader::with_capacity(64 * 1024, reader);
        let mut bytes = Vec::new();
        let mut n = 0;
        loop {
            analyzer::check_cancel(self.cancel)?;
            bytes.clear();
            let read = reader
                .by_ref()
                .take(10 * 1024 * 1024 + 1)
                .read_until(b'\n', &mut bytes)
                .map_err(|e| format!("读取 {} 失败：{e}", self.relative(path)))?;
            if read == 0 {
                break;
            }
            if read > 10 * 1024 * 1024 {
                return Err(format!("日志单行超过 10 MiB：{}", self.relative(path)));
            }
            n += 1;
            let text = String::from_utf8_lossy(&bytes);
            action(n, text.trim_end_matches(['\r', '\n']));
        }
        Ok(())
    }
    pub fn text(&self, path: &Path) -> Result<String, String> {
        let mut text = String::new();
        self.lines(path, |_, line| {
            text.push_str(line);
            text.push('\n');
        })?;
        Ok(text)
    }
    pub fn evidence(&self, path: &Path, line_no: usize, line: &str) -> Evidence {
        Evidence {
            file: self.evidence_path(path).into(),
            line_no,
            line: line.into(),
            context: Vec::new(),
        }
    }
    pub fn primary_paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.primary.iter().map(|&index| &self.paths[index])
    }
}

pub(super) fn source_name_is(path: &Path, expected: &str) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let stem = if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gz"))
    {
        path.file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(name)
    } else {
        name
    };
    stem.eq_ignore_ascii_case(expected)
}

#[derive(Default, Debug, Clone, Serialize)]
pub struct Device {
    pub model: String,
    pub sn: String,
    #[serde(skip)]
    pub sn_conflict: bool,
    pub system_version: String,
    pub uglink_id: String,
}
fn device(logs: &Logs<'_>, warnings: &mut Vec<String>) -> Result<Device, String> {
    let mut result = Device::default();
    let (mut dmi, mut discovery, mut hwmon) = (String::new(), String::new(), String::new());
    let (mut conflict, mut ugtime) = (false, String::new());
    let dmi_re = crate::parser_regex!(r"\bDMI:[ \t]*([^\n,/]+)");
    let disc_re = crate::parser_regex!(r#""type"\s*:\s*"((?:iDX|DXP|DH|DX)[^"]*)""#);
    let hw_re = crate::parser_regex!(r"devmode:([^\r\n]+)");
    let version_re = crate::parser_regex!(r#""systemVersion"\s*:\s*("(?:[^"\\]|\\.)+")"#);
    let ug_re = crate::parser_regex!(r#""uglink":("(?:[^"\\]|\\.)+")"#);
    for path in logs.primary_paths() {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with("sysinfo") {
            match logs.text(path) {
                Ok(text) => {
                    if let Ok(value) = serde_json::from_str::<Value>(&text)
                        && let Some(sn) = value["sn"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    {
                        conflict |= !result.sn.is_empty() && !result.sn.eq_ignore_ascii_case(sn);
                        result.sn = sn.into();
                    }
                    if let Some(m) = version_re.captures(&text) {
                        result.system_version = serde_json::from_str(&m[1]).unwrap_or_default();
                    }
                }
                Err(e) => warnings.push(e),
            }
        } else if name.starts_with("discovery_serv")
            || name.starts_with("hwmon")
            || (name.starts_with("kern") && logs.may_contain(path, "DMI:"))
            || (name.starts_with("ctl_serv") && logs.may_contain(path, r#""uglink":"#))
        {
            let mut first_dmi = false;
            if let Err(e) = logs.lines(path, |_, line| {
                if name.starts_with("kern")
                    && !first_dmi
                    && let Some(m) = dmi_re.captures(line)
                {
                    dmi = m[1].trim().into();
                    first_dmi = true;
                }
                if name.starts_with("discovery_serv")
                    && let Some(m) = disc_re.captures(line)
                {
                    discovery = m[1].into();
                }
                if name.starts_with("hwmon")
                    && let Some(m) = hw_re.captures(line)
                {
                    hwmon = m[1].into();
                }
                if name.starts_with("ctl_serv")
                    && let Some(m) = ug_re.captures(line)
                {
                    let ts = timestamp(line).chars().take(19).collect::<String>();
                    if ts >= ugtime
                        && let Ok(value) = serde_json::from_str::<String>(&m[1])
                    {
                        ugtime = ts;
                        result.uglink_id = value;
                    }
                }
            }) {
                warnings.push(e);
            }
        }
        analyzer::check_cancel(logs.cancel)?;
    }
    result.model = [dmi, discovery, hwmon]
        .iter()
        .map(|s| normalize_model(s))
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    if conflict {
        result.sn.clear();
        result.sn_conflict = true;
        warnings.push(
            "采集目录包含不同 NAS 的设备 SN，已省略设备 SN，不能将这些来源视作同一设备。".into(),
        );
    }
    Ok(result)
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DiskInfo {
    #[serde(deserialize_with = "null_default")]
    pub model: String,
    #[serde(deserialize_with = "null_default")]
    pub serial: String,
    #[serde(deserialize_with = "null_default")]
    pub size: u64,
    #[serde(deserialize_with = "null_default")]
    pub name: String,
    #[serde(deserialize_with = "null_default")]
    pub dev_name: String,
    #[serde(deserialize_with = "null_default")]
    pub slot: String,
    #[serde(deserialize_with = "null_default")]
    pub label: String,
    #[serde(deserialize_with = "null_default")]
    pub used_for: String,
    #[serde(deserialize_with = "null_default")]
    pub temperature: i64,
    #[serde(deserialize_with = "null_default")]
    pub power_on_hours: i64,
    #[serde(deserialize_with = "null_default")]
    pub status: i64,
}
// Go 的标量字段把 JSON null 保留为零值；Rust 明确保留这个兼容语义，不能丢掉整块盘。
fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct SmartAttr {
    #[serde(deserialize_with = "null_default")]
    pub id: i64,
    #[serde(deserialize_with = "null_default")]
    pub name: String,
    pub raw: Value,
    #[serde(deserialize_with = "null_default")]
    pub raw_string: String,
    pub value: Value,
    #[serde(deserialize_with = "null_default")]
    pub status: i64,
}
#[derive(Debug, Default, Clone, Serialize)]
pub struct Cell {
    pub text: String,
    pub bad: bool,
}
impl Cell {
    fn missing() -> Self {
        Self {
            text: "-".into(),
            bad: false,
        }
    }
}
pub fn smart_cell(attrs: &[SmartAttr], id: i64) -> Cell {
    let Some(a) = attrs.iter().find(|a| a.id == id) else {
        return Cell::missing();
    };
    let text = if a.raw.is_number() {
        a.raw.to_string()
    } else if !a.raw_string.trim().is_empty() {
        a.raw_string.trim().into()
    } else {
        a.raw.as_str().unwrap_or("-").trim().to_owned()
    };
    let bad = a
        .raw
        .as_f64()
        .or_else(|| {
            text.split_whitespace()
                .next()
                .and_then(|s| s.parse::<f64>().ok())
        })
        .is_some_and(|v| v != 0.0);
    Cell {
        text: if text.is_empty() { "-".into() } else { text },
        bad,
    }
}
#[derive(Debug, Default, Serialize)]
pub struct Disk {
    pub info: DiskInfo,
    pub size: String,
    pub nvme: bool,
    pub smart: Vec<Cell>,
    pub written: String,
    pub media_errors: Option<u64>,
    pub wear: Option<String>,
    pub raw_json: String,
    pub health: super::storage::health::Snapshot,
}
// 当前和历史快照共用 NVMe 阈值与写入量单位，历史记录不构造当前 Disk。
pub(crate) fn nvme_metrics(val: impl Fn(&str) -> Option<f64>) -> (Vec<Cell>, String) {
    let mut smart = Vec::new();
    let pct = val("percentage_used");
    let spare = val("available_spare");
    let unsafe_sd = val("unsafe_shutdowns");
    smart.push(pct.map_or_else(Cell::missing, |v| Cell {
        text: format!("{}%", v as i64),
        bad: v >= 80.0,
    }));
    smart.push(spare.map_or_else(Cell::missing, |v| Cell {
        text: format!("{}%", v as i64),
        bad: v < val("available_spare_threshold").unwrap_or(10.0),
    }));
    smart.push(unsafe_sd.map_or_else(Cell::missing, |v| Cell {
        text: format!("{}", (v + 0.5) as i64),
        bad: v > 0.0,
    }));
    let written = val("data_units_written").map_or("-".into(), |v| {
        let bytes = v * 512000.0;
        if bytes >= 1e12 {
            format!("{:.1} TB", bytes / 1e12)
        } else if bytes >= 1e9 {
            format!("{:.0} GB", bytes / 1e9)
        } else {
            format!("{:.0} MB", bytes / 1e6)
        }
    });
    (smart, written)
}
pub fn disk_row(info: DiskInfo, attrs: &[SmartAttr]) -> Disk {
    let nvme = [&info.name, &info.dev_name]
        .iter()
        .any(|name| name.trim_start_matches("/dev/").starts_with("nvme"));
    let size = if info.size >= 1 << 40 {
        format!("{:.2} TB", info.size as f64 / (1_u64 << 40) as f64)
    } else if info.size >= 1 << 30 {
        format!("{:.1} GB", info.size as f64 / (1_u64 << 30) as f64)
    } else {
        format!("{} B", info.size)
    };
    let val = |name: &str| {
        attrs
            .iter()
            .find(|a| a.name == name)
            .and_then(|a| a.value.as_f64())
    };
    let (smart, written) = if nvme {
        nvme_metrics(val)
    } else {
        let smart = [5, 197, 198, 199]
            .iter()
            .map(|id| smart_cell(attrs, *id))
            .collect();
        (smart, String::new())
    };
    let quote = |s: &str| serde_json::to_string(s).unwrap();
    let raw_json = format!(
        "\"model\": {},\n\"serial\": {},\n\"size\": {},\n\"name\": {},\n\"dev_name\": {},\n\"slot\": {},",
        quote(&info.model),
        quote(&info.serial),
        info.size,
        quote(&info.name),
        quote(&info.dev_name),
        quote(&info.slot)
    );
    Disk {
        media_errors: val("media_errors")
            .or_else(|| val("media_and_data_integrity_errors"))
            .filter(|v| *v >= 0.0)
            .map(|v| v as u64),
        // SATA 的厂商属性编号并不统一，仅展示语义明确的寿命百分比。
        wear: attrs.iter().find_map(|a| {
            let label = match a.name.to_ascii_lowercase().as_str() {
                "percent_lifetime_remain" | "ssd_life_left" | "remaining_lifetime_perc" => {
                    "剩余寿命"
                }
                "percent_lifetime_used" | "percentage_used" => "已用寿命",
                _ => return None,
            };
            let value = a.value.as_u64().filter(|n| *n <= 100)?;
            Some(format!("{label} {value}%"))
        }),
        health: super::storage::health::snapshot(attrs, nvme),
        info,
        size,
        nvme,
        smart,
        written,
        raw_json,
    }
}

#[derive(Default, Debug, Serialize)]
pub struct Raid {
    pub name: String,
    pub level: String,
    pub members: Vec<(String, usize, bool)>,
    pub special_members: BTreeMap<String, &'static str>,
    pub total: usize,
    pub online: usize,
    pub status: String,
    pub operation: String,
}
impl Raid {
    pub fn up(&self) -> usize {
        if self.status.is_empty() {
            self.online
        } else {
            self.status.matches('U').count()
        }
    }
    pub fn degraded(&self) -> bool {
        self.status.contains('_')
            || self.members.iter().any(|m| m.2)
            || (self.online > 0 && self.online < self.total)
    }
    // 状态位、在线数、成员清单三者应相符，重建和替换期间不能通过数量反推缺盘。
    pub(crate) fn matches_members(&self, missing: usize) -> bool {
        self.online > 0
            && self.total.checked_sub(self.online) == Some(missing)
            && self.members.len() == self.online
            && self.operation.is_empty()
            && self.special_members.is_empty()
            && !self.members.iter().any(|m| m.2)
            && (self.status.is_empty()
                || (self.status.len() == self.total && self.up() == self.online))
    }
}
pub fn parse_mdstat(text: &str) -> Vec<Raid> {
    let (head, member, progress, status) = (
        crate::parser_regex!(r"^(md\d+)\s*:\s*active\s+(\S+)\s+(.+)$"),
        crate::parser_regex!(r"(\S+?)\[(\d+)\]((?:\([A-Z]\))*)"),
        crate::parser_regex!(r"\[\s*(\d+)/(\d+)\]"),
        crate::parser_regex!(r"\[([U_]+)\]"),
    );
    let mut out = Vec::<Raid>::new();
    for line in text.lines() {
        if let Some(m) = head.captures(line) {
            let mut special_members = BTreeMap::new();
            let members = member
                .captures_iter(&m[3])
                .map(|p| {
                    if p[3].contains("(R)") {
                        special_members.insert(p[1].into(), "替换中");
                    } else if p[3].contains("(S)") {
                        special_members.insert(p[1].into(), "热备");
                    }
                    (p[1].into(), p[2].parse().unwrap_or(0), p[3].contains("(F)"))
                })
                .collect();
            out.push(Raid {
                name: m[1].into(),
                level: m[2].to_uppercase(),
                members,
                special_members,
                ..Raid::default()
            });
        } else if let Some(arr) = out.last_mut() {
            if let Some(m) = progress.captures(line) {
                arr.total = m[1].parse().unwrap_or(0);
                arr.online = m[2].parse().unwrap_or(0);
            }
            if let Some(m) = status.captures(line) {
                arr.status = m[1].into();
            }
            if let Some(m) = crate::parser_regex!(
                r"(recovery|resync|reshape|check|repair)\s*=\s*(\d+(?:\.\d+)?%|PENDING|DELAYED)"
            )
            .captures(line)
            {
                let action = match &m[1] {
                    "recovery" => "重建",
                    "resync" => "同步",
                    "reshape" => "重组",
                    "check" => "校验",
                    _ => "修复",
                };
                arr.operation = format!("{action} {}", &m[2]);
            }
        }
    }
    for arr in &mut out {
        if arr.total == 0 {
            arr.total = if arr.status.is_empty() {
                arr.members.len()
            } else {
                arr.status.len()
            };
            if arr.online == 0 {
                arr.online = arr.status.matches('U').count();
            }
        }
    }
    out.sort_by_key(|a| {
        a.name
            .trim_start_matches("md")
            .parse::<usize>()
            .unwrap_or(0)
    });
    out
}

pub struct Structured {
    pub(crate) mdstat_read: bool,
    pub device: Device,
    pub disks: Vec<Disk>,
    pub(crate) skipped_disks: bool,
    pub raids: Vec<Raid>,
    pub memory: Option<crate::memory::Memory>,
    pub apps: crate::apps::Applications,
    pub boots: Vec<crate::boot::BootEvent>,
    pub blocks: Vec<(String, String)>,
    pub warnings: Vec<String>,
    pub storage: super::storage::Storage,
    pub(crate) layout: Vec<super::storage::layout::Group>,
}
pub fn collect(root: &Path, scan: &mut Scan, cancel: &AtomicBool) -> Result<Structured, String> {
    let logs = Logs::new(root, cancel)?;
    collect_logs(&logs, scan)
}
pub(crate) fn collect_logs(logs: &Logs<'_>, scan: &mut Scan) -> Result<Structured, String> {
    crate::rules::evaluate(logs, scan)
}
pub(super) fn collect_snapshot(logs: &Logs<'_>, scan: &mut Scan) -> Result<Structured, String> {
    let cancel = logs.cancel;
    let mut warnings = logs.warnings.clone();
    let device = device(logs, &mut warnings)?;
    let mut disks = Vec::new();
    // 清单缺失、格式错误与有效空数组含义不同，只有完整清单能证明本次未识别硬盘。
    let mut skipped_disks = true;
    if let Some(path) = logs
        .primary_paths()
        .find(|p| source_name_is(p, "sysinfo.json"))
    {
        match logs.text(path).and_then(|text| {
            serde_json::from_str::<Value>(&text).map_err(|e| {
                format!("sysinfo.json 无法解析，已省略磁盘信息；请重新导出日志包：{e}")
            })
        }) {
            Ok(v) => {
                if let Some(devices) = v["disk"]["devices"].as_array() {
                    skipped_disks = false;
                    for d in devices {
                        match (
                            serde_json::from_value::<DiskInfo>(d["disk_info"].clone()),
                            serde_json::from_value::<Vec<SmartAttr>>(
                                d["smart_info"]["report"].clone(),
                            ),
                        ) {
                            (Ok(info), Ok(attrs)) => disks.push(disk_row(info, &attrs)),
                            (Ok(info), Err(_)) if d["smart_info"]["report"].is_null() => {
                                disks.push(disk_row(info, &[]))
                            }
                            _ => {
                                skipped_disks = true;
                                warnings.push(
                                    "磁盘快照中存在字段类型错误，已省略该设备，其他设备继续展示。"
                                        .into(),
                                );
                            }
                        }
                    }
                }
            }
            Err(e) => warnings.push(e),
        }
    }
    let mut mdstat_read = false;
    let raids = if let Some(path) = logs
        .primary_paths()
        .find(|p| source_name_is(p, "mdstat.log"))
    {
        let text = logs.text(path)?;
        let raids = parse_mdstat(&text);
        mdstat_read = !raids.is_empty() || text.contains("unused devices:");
        raids
    } else {
        Vec::new()
    };
    let mut blocks = Vec::new();
    for path in logs.primary_paths() {
        if source_name_is(path, "lsblk.log") {
            blocks.push((logs.evidence_path(path), logs.text(path)?));
        }
    }
    if !blocks.is_empty() {
        for rule in &mut scan.rules {
            if rule.rule.category == "lsblk"
                && rule.rule.keyword.term == "NAME"
                && rule.rule.keyword.result == "块设备信息"
            {
                // 移入硬盘诊断只改变展示位置，不能从本次实际命中总数中扣掉它。
                rule.grouped = true;
            }
        }
    }
    analyzer::check_cancel(cancel)?;
    Ok(Structured {
        mdstat_read,
        device,
        disks,
        skipped_disks,
        raids,
        memory: None,
        apps: crate::apps::Applications::default(),
        boots: Vec::new(),
        blocks,
        warnings,
        storage: super::storage::Storage::default(),
        layout: Vec::new(),
    })
}

pub fn disk_label(label: &str) -> String {
    let label = label.trim();
    if let Some(m) = crate::parser_regex!(r"(?i)^(Hard Drive|M\.2 SSD)\s+([0-9]+)$").captures(label)
    {
        return format!(
            "{}{}",
            if m[1].eq_ignore_ascii_case("Hard Drive") {
                "硬盘"
            } else {
                "M.2硬盘"
            },
            &m[2]
        );
    }
    dash(label)
}
pub fn disk_usage(value: &str) -> String {
    let value = value.trim();
    if value.eq_ignore_ascii_case("Unused") {
        return "未使用".into();
    }
    if value.eq_ignore_ascii_case("External Storage") {
        return "外部存储".into();
    }
    if let Some(m) =
        crate::parser_regex!(r"(?i)^(External Storage Pool|Storage Pool|SSD Cache)\s+([0-9]+)$")
            .captures(value)
    {
        return format!(
            "{}{}",
            if m[1].eq_ignore_ascii_case("External Storage Pool") {
                "外部存储池"
            } else if m[1].eq_ignore_ascii_case("Storage Pool") {
                "存储池"
            } else {
                "SSD缓存"
            },
            &m[2]
        );
    }
    dash(value)
}
pub fn dash(s: &str) -> String {
    if s.trim().is_empty() {
        "-".into()
    } else {
        s.into()
    }
}
pub fn fields(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| {
            l.trim()
                .split_once(':')
                .map(|(k, v)| (k.into(), v.trim().into()))
        })
        .collect()
}
