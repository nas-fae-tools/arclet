//! 离线 storage_db 规则。SQLite 随程序编译，只读源文件，不依赖 Go 或系统 SQLite。
use crate::{analyzer, structured::Logs};
use flate2::read::MultiGzDecoder;
use rusqlite::{Connection, OpenFlags, Row};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default, Debug)]
pub struct Database {
    pub source: String,
    pub disks: Vec<DiskHistory>,
    pub plans: Vec<Plan>,
    pub pools: Vec<Pool>,
    pub pool_table_empty: bool,
    pub caches: Vec<Cache>,
    pub volumes: Vec<Volume>,
    pub failures: usize,
}
#[derive(Default, Debug)]
pub struct DiskHistory {
    pub id: i64,
    pub model: String,
    pub serial: String,
    pub kind: String,
    pub size: i64,
    pub created: String,
    pub last_registered: String,
    pub records: Vec<Record>,
}
#[derive(Default, Debug)]
pub struct Record {
    pub created: String,
    pub run_type: i64,
    pub status: i64,
    pub values: BTreeMap<&'static str, Option<i64>>,
    pub temperature: String,
    pub attrs: Vec<Attribute>,
}
#[derive(Debug)]
pub struct Attribute {
    pub id: i64,
    pub name: String,
    pub value: i64,
    pub worst: i64,
    pub threshold: i64,
    pub raw: String,
    pub warning: bool,
}
#[derive(Default, Debug)]
pub struct Plan {
    pub id: i64,
    pub name: String,
    pub default: bool,
    pub types: Vec<i64>,
    pub schedule: String,
    pub enabled: bool,
}
#[derive(Default, Debug)]
pub struct Pool {
    pub id: i64,
    pub created_at: i128,
    pub name: String,
    pub vg: String,
    pub level: String,
    pub devices: i64,
    pub size: i64,
    pub disk_ids: Vec<i64>,
    pub ambiguous_members: bool,
}
#[derive(Default, Debug)]
pub struct Cache {
    pub array: Pool,
    pub pool_id: Option<i64>,
    pub version: String,
    pub volumes: Vec<CacheVolume>,
}
#[derive(Default, Debug, PartialEq, Eq)]
pub struct CacheVolume {
    pub volume_id: Option<i64>,
    pub version: String,
    pub lv: String,
    pub mode: String,
}
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    pub id: Option<i64>,
    pub created_at: i128,
    pub pool_id: i64,
    pub name: String,
    pub mount: String,
    pub lv: String,
    pub fs: String,
    pub uuid: String,
    pub size: i64,
}
pub fn attr_key(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "reallocated_sector_ct" => Some("realloc"),
        "current_pending_sector" => Some("pending"),
        "offline_uncorrectable" => Some("offline"),
        "udma_crc_error_count" => Some("crc"),
        "raw_read_error_rate" => Some("rawread"),
        "power_on_hours" => Some("poh"),
        "temperature_celsius" | "temperature" => Some("temp"),
        _ => None,
    }
}
pub const WARN_KEYS: [(&str, &str); 4] = [
    ("realloc", "重映射"),
    ("pending", "待映射"),
    ("offline", "离线"),
    ("crc", "CRC"),
];
pub fn status_text(status: i64) -> String {
    match status {
        1 => "成功".into(),
        6 => "失败".into(),
        0 => "未确认成功（状态0）".into(),
        n => format!("未知状态（原值{n}）"),
    }
}
pub fn run_type(kind: i64) -> String {
    match kind {
        1 => "短检".into(),
        2 => "长检".into(),
        3 => "出厂".into(),
        n => format!("类型{n}"),
    }
}
pub fn warnings(values: &BTreeMap<&str, Option<i64>>) -> Vec<String> {
    WARN_KEYS
        .iter()
        .filter_map(|(key, label)| {
            values
                .get(key)
                .copied()
                .flatten()
                .filter(|v| *v > 0)
                .map(|v| format!("{label}{v}"))
        })
        .collect()
}
impl Record {
    pub fn nvme_metrics(&self) -> (Vec<crate::structured::Cell>, String) {
        crate::structured::nvme_metrics(|key| {
            self.values.get(key).copied().flatten().map(|v| v as f64)
        })
    }
    fn measured(&self, nvme: bool) -> bool {
        let keys = if nvme {
            [
                "percentage_used",
                "available_spare",
                "unsafe_shutdowns",
                "data_units_written",
            ]
        } else {
            ["realloc", "pending", "offline", "crc"]
        };
        keys.iter()
            .any(|k| self.values.get(k).is_some_and(Option::is_some))
            || nvme && self.values.contains_key("media_errors")
            || self.values.get("poh").is_some_and(Option::is_some)
            || !self.temperature.is_empty()
    }

    pub fn number(&self, key: &str) -> String {
        self.values
            .get(key)
            .copied()
            .flatten()
            .map_or("-".into(), |v| v.to_string())
    }
    pub fn warning(&self, key: &str) -> bool {
        self.values
            .get(key)
            .copied()
            .flatten()
            .is_some_and(|v| v > 0)
    }
}
pub fn human_time(value: &str) -> String {
    let value = value.trim();
    if value.len() <= 13
        && let Ok(number) = value.parse::<i64>()
    {
        let seconds = if value.len() <= 10 {
            number
        } else {
            number / 1000
        };
        if let Ok(at) = time::OffsetDateTime::from_unix_timestamp(seconds) {
            let local = at
                .to_offset(time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC));
            return format!(
                "{} {:02}:{:02}:{:02}",
                local.date(),
                local.hour(),
                local.minute(),
                local.second()
            );
        }
    }
    if value.len() >= 19 && value.is_char_boundary(19) && value.as_bytes()[4] == b'-' {
        return value[..19].replace('T', " ");
    }
    value.to_string()
}
impl DiskHistory {
    // 一行只使用一次检测。最近的失败记录可能只有状态，不能拿旧读数配上新时间。
    pub fn last_sample(&self) -> Option<(usize, &Record)> {
        let nvme = self.kind.eq_ignore_ascii_case("nvme");
        self.records
            .iter()
            .enumerate()
            .rev()
            .find(|(_, record)| record.measured(nvme) && record_time(&record.created) > 0)
    }

    pub fn size_text(&self) -> String {
        let size = if self.size >= 1 << 40 {
            format!("{:.1}TB", self.size as f64 / (1_u64 << 40) as f64)
        } else {
            format!("{:.0}GB", self.size as f64 / (1_u64 << 30) as f64)
        };
        format!("{} {size}", self.kind)
    }
    pub fn warnings(&self) -> Vec<String> {
        let mut values = BTreeMap::new();
        for record in &self.records {
            for (key, value) in &record.values {
                if let Some(value) = value {
                    values
                        .entry(*key)
                        .and_modify(|v: &mut Option<i64>| *v = Some(v.unwrap_or(0).max(*value)))
                        .or_insert(Some(*value));
                }
            }
        }
        warnings(&values)
    }
}
impl Plan {
    pub fn schedule_text(&self) -> String {
        if self.schedule.is_empty() {
            return "-".into();
        }
        let value: Value = serde_json::from_str(&self.schedule).unwrap_or_default();
        let mut result = format!(
            "间隔 {}×unit({})",
            value["interval"].as_i64().unwrap_or(0),
            value["interval_unit"].as_i64().unwrap_or(0)
        );
        let first = human_time(value["first_run_datetime"].as_str().unwrap_or(""));
        if !first.is_empty() {
            result.push_str(&format!(" · 首次 {first}"));
        }
        result
    }
}
// RAW 的展示文本和是否提供数值分开保存；"0"、缺失、null 不能互相替代。
pub(super) fn parse_extra(text: &str, record: &mut Record) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    let extra: Value = serde_json::from_str(text)
        .map_err(|_| "SMART 历史属性无法解析，已保留检测时间与状态。".to_string())?;
    if let Some(log) = extra["nvme_smart_health_information_log"].as_object() {
        for key in [
            "percentage_used",
            "available_spare",
            "available_spare_threshold",
            "unsafe_shutdowns",
            "data_units_written",
            "media_errors",
            "power_on_hours",
            "temperature",
        ] {
            if let Some(n) = log.get(key).and_then(Value::as_i64).filter(|n| *n >= 0) {
                if key == "temperature" {
                    record.temperature = n.to_string();
                }
                record
                    .values
                    .insert(if key == "power_on_hours" { "poh" } else { key }, Some(n));
            }
        }
    }
    record
        .values
        .insert("errors", extra["error_count_total"].as_i64());
    for a in extra["ata_smart_attributes"]["table"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let name = a["name"].as_str().unwrap_or("").to_string();
        let raw = &a["raw"];
        let number = raw.as_i64().or_else(|| raw["value"].as_i64());
        let raw_text = raw["string"]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .or_else(|| number.map(|n| n.to_string()))
            .unwrap_or_else(|| "-".into());
        let key = attr_key(&name);
        if let Some(key) = key {
            record.values.insert(key, number);
            if key == "temp" {
                record.temperature = crate::parser_regex!(r"^\s*(\d+)")
                    .captures(&raw_text)
                    .map(|m| m[1].to_string())
                    .or_else(|| number.map(|n| n.to_string()))
                    .unwrap_or_default();
            }
        }
        let warning = key.is_some_and(|k| WARN_KEYS.iter().any(|(w, _)| *w == k))
            && crate::parser_regex!(r"^\s*([0-9]+)")
                .captures(&raw_text)
                .is_some_and(|m| m[1].parse::<u64>().is_ok_and(|n| n > 0));
        record.attrs.push(Attribute {
            id: a["id"].as_i64().unwrap_or(0),
            name,
            value: a["value"].as_i64().unwrap_or(0),
            worst: a["worst"].as_i64().unwrap_or(0),
            threshold: a["thresh"].as_i64().unwrap_or(0),
            raw: raw_text,
            warning,
        });
    }
    Ok(())
}
pub(super) fn record_time(value: &str) -> i128 {
    if let Ok(stamp) = value.parse::<i64>() {
        return i128::from(stamp)
            * if value.len() <= 10 {
                1_000_000_000
            } else {
                1_000_000
            };
    }
    crate::structured::time_key(value)
}
fn text(row: &Row<'_>, column: &str) -> rusqlite::Result<String> {
    row.get::<_, Option<String>>(column)
        .map(Option::unwrap_or_default)
}
fn number(row: &Row<'_>, column: &str) -> rusqlite::Result<i64> {
    row.get::<_, Option<i64>>(column)
        .map(Option::unwrap_or_default)
}
fn query<T>(
    db: &Connection,
    table: &str,
    cancel: &AtomicBool,
    warnings: &mut Vec<String>,
    mut read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> Vec<T> {
    let result = (|| -> rusqlite::Result<Vec<T>> {
        let sql = format!("SELECT * FROM {table}"); // table 仅来自下方静态调用，不接收包内内容。
        let mut statement = db.prepare(&sql)?;
        let mut rows = statement.query([])?;
        let mut result = Vec::new();
        while !cancel.load(Ordering::SeqCst) {
            let Some(row) = rows.next()? else {
                break;
            };
            result.push(read(row)?);
        }
        Ok(result)
    })();
    match result {
        Ok(rows) => rows,
        Err(e) => {
            warnings.push(format!(
                "storage_db 的 {table} 表读取失败，相关结果未生成：{e}。请重新导出完整日志包。"
            ));
            Vec::new()
        }
    }
}

// 回调只在当前连接的同步查询中调用；借用的取消位比连接活得更久。
// 连接始终先于 cancel 借用结束释放，不暴露 handle，不派生后台 SQLite 工作。
unsafe extern "C" fn cancelled(context: *mut std::ffi::c_void) -> std::ffi::c_int {
    let cancel = unsafe { &*context.cast::<AtomicBool>() };
    i32::from(cancel.load(Ordering::SeqCst))
}
fn with_snapshot<T: Default>(
    logs: &Logs<'_>,
    path: &Path,
    warnings: &mut Vec<String>,
    read: impl FnOnce(&Connection, &mut Vec<String>) -> Result<T, String>,
) -> Result<T, String> {
    analyzer::check_cancel(logs.cancel)?;
    crate::paths::without_links(path)?;
    // immutable 会跳过 WAL，不能用于有未检查点事务的采集库。此时复制 DB+WAL，
    // 让 SQLite 在临时目录重建 shm。打包程序的 Windows VFS 还受 MAX_PATH 限制，
    // 深层解包路径同样只读暂存；避免源文件可读却静默缺少整段 SMART 历史。
    // 源文件始终只读，临时连接和文件均在任务返回前释放。
    let compressed = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gz"));
    let plain = if compressed {
        path.with_extension("")
    } else {
        path.to_path_buf()
    };
    let plain_wal = plain.with_file_name(format!(
        "{}-wal",
        plain.file_name().unwrap_or_default().to_string_lossy()
    ));
    let compressed_wal = format!(
        "{}.gz",
        plain_wal.file_name().unwrap_or_default().to_string_lossy()
    );
    // WAL 可能独立压缩。只用已通过 gzip 校验、与数据库同目录的配套文件。
    let wal = logs
        .paths
        .iter()
        .find(|candidate| {
            candidate.parent() == path.parent()
                && candidate
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case(&compressed_wal))
        })
        .map(|candidate| (candidate.as_path(), true))
        .or_else(|| plain_wal.is_file().then_some((plain_wal.as_path(), false)));
    let snapshot = if compressed || wal.is_some() || path.as_os_str().encode_wide().count() >= 260 {
        let directory = tempfile::tempdir().map_err(|e| format!("创建数据库临时目录失败：{e}"))?;
        copy_snapshot(
            path,
            &directory.path().join("storage_db"),
            logs.cancel,
            compressed,
        )?;
        if let Some((wal, compressed)) = wal {
            crate::paths::without_links(wal)?;
            copy_snapshot(
                wal,
                &directory.path().join("storage_db-wal"),
                logs.cancel,
                compressed,
            )?;
        }
        Some(directory)
    } else {
        None
    };
    let database_path = snapshot
        .as_ref()
        .map_or_else(|| path.to_path_buf(), |d| d.path().join("storage_db"));
    // URI 由文件 URL 编码，路径中的 ?/# 不能注入参数。
    let mut uri =
        tauri::Url::from_file_path(&database_path).map_err(|_| "数据库路径无效".to_string())?;
    uri.set_query(Some(if snapshot.is_some() {
        "mode=ro"
    } else {
        "mode=ro&immutable=1"
    }));
    let db = match Connection::open_with_flags(
        uri.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_URI,
    ) {
        Ok(db) => db,
        Err(e) => {
            warnings.push(format!(
                "{} 无法只读打开，数据库诊断未生成：{e}。请重新导出日志包。",
                logs.evidence_path(path)
            ));
            return Ok(T::default());
        }
    };
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")
        .map_err(|e| format!("无法启用数据库只读保护：{e}"))?;
    unsafe {
        rusqlite::ffi::sqlite3_progress_handler(
            db.handle(),
            1000,
            Some(cancelled),
            std::ptr::from_ref(logs.cancel).cast_mut().cast(),
        );
    }
    let result = read(&db, warnings);
    analyzer::check_cancel(logs.cancel)?;
    result
}

pub(super) fn read_tracking(
    logs: &Logs<'_>,
    path: &Path,
    warnings: &mut Vec<String>,
) -> Result<Vec<(i64, String, String)>, String> {
    with_snapshot(logs, path, warnings, |db, warnings| {
        let read = || -> rusqlite::Result<Vec<_>> {
            let mut statement = db.prepare(
                "SELECT id,CAST(ts AS TEXT),cusp FROM report_dbs WHERE event_id='remaining_life_of_emmc' AND ts IS NOT NULL AND typeof(cusp)='text'",
            )?;
            let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.take_while(|_| !logs.cancel.load(Ordering::Relaxed))
                .collect()
        };
        Ok(read().unwrap_or_else(|e| {
            warnings.push(format!(
                "tracking.db 无法读取 eMMC 寿命记录：{e}。请核对采集数据库。"
            ));
            Vec::new()
        }))
    })
}

pub(super) fn read(
    logs: &Logs<'_>,
    path: &Path,
    warnings: &mut Vec<String>,
) -> Result<Database, String> {
    let mut data = with_snapshot(logs, path, warnings, |db, warnings| {
        read_storage(db, logs, warnings)
    })?;
    data.source = logs.evidence_path(path);
    Ok(data)
}
fn created_at(row: &Row<'_>) -> i128 {
    let value =
        text(row, "created_at").or_else(|_| number(row, "created_at").map(|n| n.to_string()));
    value.map_or(0, |stamp| record_time(&stamp))
}
fn read_pool(row: &Row<'_>, size_column: &str) -> rusqlite::Result<Pool> {
    let members: Value =
        serde_json::from_str(&text(row, "members").unwrap_or_default()).unwrap_or_default();
    let members = members.as_array().map_or(&[][..], Vec::as_slice);
    let disk_ids: Vec<_> = members
        .iter()
        .filter_map(|v| v["disk_id"].as_i64())
        .collect();
    Ok(Pool {
        id: row.get("id")?,
        created_at: created_at(row),
        name: text(row, "name")?,
        vg: text(row, "vg_name").unwrap_or_default(),
        level: text(row, "level").unwrap_or_default(),
        devices: number(row, "raid_devices").unwrap_or_default(),
        size: number(row, size_column).unwrap_or_default(),
        ambiguous_members: members.len() != disk_ids.len(),
        disk_ids,
    })
}

fn read_storage(
    db: &Connection,
    logs: &Logs<'_>,
    warnings: &mut Vec<String>,
) -> Result<Database, String> {
    let disks = query(db, "disk", logs.cancel, warnings, |row| {
        Ok(DiskHistory {
            id: number(row, "id")?,
            model: text(row, "model")?,
            serial: text(row, "serial")?,
            kind: text(row, "type")?,
            size: number(row, "size")?,
            created: text(row, "created_at")?,
            last_registered: text(row, "last_register_at")?,
            records: Vec::new(),
        })
    });
    let records = query(db, "disk_detection_result", logs.cancel, warnings, |row| {
        Ok((
            number(row, "disk_id")?,
            Record {
                created: text(row, "created_at")?,
                run_type: number(row, "run_type")?,
                status: number(row, "status")?,
                ..Record::default()
            },
            text(row, "extra")?,
        ))
    });
    let mut data = Database::default();
    let mut by_id: BTreeMap<_, _> = disks.into_iter().map(|d| (d.id, d)).collect();
    for (id, mut record, extra) in records {
        analyzer::check_cancel(logs.cancel)?;
        if let Err(e) = parse_extra(&extra, &mut record) {
            warnings.push(format!("disk#{id}：{e}"));
        }
        data.failures += usize::from(record.status == 6);
        by_id
            .entry(id)
            .or_insert_with(|| DiskHistory {
                id,
                model: format!("未知型号（disk_id={id}）"),
                serial: "-".into(),
                ..DiskHistory::default()
            })
            .records
            .push(record);
    }
    data.disks = by_id.into_values().collect();
    for disk in &mut data.disks {
        disk.records.sort_by_cached_key(|r| record_time(&r.created));
    }
    data.plans = query(db, "disk_detection_plan", logs.cancel, warnings, |row| {
        Ok(Plan {
            id: number(row, "id")?,
            name: text(row, "name")?,
            default: number(row, "is_default")? == 1,
            types: serde_json::from_str(&text(row, "disk_detection_types")?).unwrap_or_default(),
            schedule: text(row, "schedule")?,
            enabled: number(row, "status")? == 1,
        })
    });
    data.plans.sort_by_key(|p| p.id);
    // 一些版本把热备单独登记。离线热备也不能当作已经退出阵列的旧盘。
    let spares = if db.table_exists(None, "hot_spare").unwrap_or(false) {
        query(db, "hot_spare", logs.cancel, warnings, |row| {
            Ok((number(row, "pool_id")?, number(row, "disk_id")?))
        })
    } else {
        Vec::new()
    };
    data.pools = query(db, "pool", logs.cancel, warnings, |row| {
        let mut pool = read_pool(row, "vg_size")?;
        pool.ambiguous_members |= spares
            .iter()
            .any(|&(id, disk)| id == pool.id || pool.disk_ids.contains(&disk));
        Ok(pool)
    });
    // query 失败与空表都会返回空向量。只有确认表可读且没有登记行，才能排除已删除的旧池。
    data.pool_table_empty = data.pools.is_empty()
        && db
            .query_row(
                "SELECT NOT EXISTS (SELECT id, name, members FROM pool)",
                [],
                |row| row.get(0),
            )
            .unwrap_or(false);
    if db.table_exists(None, "cache_pool").unwrap_or(false) {
        data.caches = query(db, "cache_pool", logs.cancel, warnings, |row| {
            // 缓存的 VG 可能覆盖整个数据池，只有阵列容量能用于展示缓存大小。
            Ok(Cache {
                array: read_pool(row, "array_size")?,
                pool_id: row.get("pool_id").ok(),
                version: text(row, "cache_version").unwrap_or_default(),
                volumes: Vec::new(),
            })
        });
    }
    if db.table_exists(None, "cache_volume").unwrap_or(false) {
        let volumes = query(db, "cache_volume", logs.cancel, warnings, |row| {
            Ok((
                row.get::<_, i64>("cache_pool_id")?,
                CacheVolume {
                    volume_id: row.get("volume_id").ok(),
                    version: text(row, "cache_version").unwrap_or_default(),
                    lv: text(row, "lv_name").unwrap_or_default(),
                    mode: text(row, "mode").unwrap_or_default(),
                },
            ))
        });
        for (id, volume) in volumes {
            let mut matches = data.caches.iter_mut().filter(|c| c.array.id == id);
            if let Some(cache) = matches.next()
                && matches.next().is_none()
                && !cache.volumes.contains(&volume)
            {
                cache.volumes.push(volume);
            }
        }
    }
    data.volumes = query(db, "volume", logs.cancel, warnings, |row| {
        let extra: Value =
            serde_json::from_str(&text(row, "extra").unwrap_or_default()).unwrap_or_default();
        Ok(Volume {
            id: row.get("id").ok(),
            created_at: created_at(row),
            pool_id: number(row, "pool_id")?,
            name: text(row, "name")?,
            mount: text(row, "mnt_point")?,
            lv: text(row, "lv_name").unwrap_or_default(),
            fs: extra["filesystem"].as_str().unwrap_or("").into(),
            uuid: extra["fsuuid"].as_str().unwrap_or("").to_ascii_lowercase(),
            size: number(row, "lv_size").unwrap_or_default(),
        })
    });
    analyzer::check_cancel(logs.cancel)?;
    Ok(data)
}

fn copy_snapshot(
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    compressed: bool,
) -> Result<(), String> {
    let file = File::open(source).map_err(|e| format!("无法读取数据库快照：{e}"))?;
    let mut input: Box<dyn Read> = if compressed {
        Box::new(MultiGzDecoder::new(file))
    } else {
        Box::new(file)
    };
    let mut output = File::create(destination).map_err(|e| format!("无法暂存数据库快照：{e}"))?;
    let mut buffer = [0; 64 * 1024];
    loop {
        analyzer::check_cancel(cancel)?;
        let n = input
            .read(&mut buffer)
            .map_err(|e| format!("数据库快照读取失败：{e}"))?;
        if n == 0 {
            break;
        }
        output
            .write_all(&buffer[..n])
            .map_err(|e| format!("数据库快照暂存失败：{e}"))?;
    }
    Ok(())
}
