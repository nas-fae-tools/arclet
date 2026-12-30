#[path = "engine_files.rs"]
mod file_operations;
pub use file_operations::{CLOUD_DOWNLOADS_FILE, DragFile};
#[path = "engine_documents.rs"]
mod documents;
#[path = "photos/mod.rs"]
mod photos;
#[path = "engine_smart.rs"]
pub(crate) mod smart;
pub use documents::{Document, DocumentSave};
#[path = "legacy_import.rs"]
mod legacy_import;

use crate::{
    analyzer,
    paths::{self, ReportInfo},
    watch::{self, MonitorStatus, Signature, Timings},
    watch_windows,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    io::Write,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

#[derive(Clone, Serialize, Deserialize)]
pub struct Task {
    // 当前会话的写入失败提示。若重启后能读到这条记录，说明后续落盘已经成功。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    save_pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capture: Option<PathBuf>,
    pub id: String,
    pub source: String,
    #[serde(default)]
    pub serial: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    serial_conflict: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    smart: Option<Arc<smart::Summary>>,
    #[serde(default)]
    pub log_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub customer: String,
    pub output: String,
    pub report: String,
    pub state: String,
    pub stage: String,
    pub error: String,
    pub summary: String,
    pub time: u64,
    #[serde(default)]
    pub extracted_at: Option<u64>,
    pub elapsed_ms: u64,
    pub historical: bool,
    pub report_info: Option<ReportInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacy_report_info: Option<ReportInfo>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    report_unavailable: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_info: Option<ReportInfo>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    source_incomplete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_directory_id: Option<String>,
    #[serde(default)]
    pub client_output_id: Option<String>,
    #[serde(default)]
    pub client_archive: Option<(PathBuf, paths::ReportInfo)>,
    pub suppress_auto_open: bool,
    #[serde(default)]
    pub signature: Option<Signature>,
    #[serde(default)]
    pub directory: bool,
    #[serde(default)]
    pub attempt: u32,
    #[serde(default)]
    pub runs: u32,
    #[serde(default)]
    pub waiting_retry: bool,
    // 完成回执只属于本次进程中实际提交的任务，加载历史时舍弃旗标。
    #[serde(
        skip_deserializing,
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub completion_feedback: bool,
}

// 主窗口只保留一次启动快照。按游标取走后释放，重试不能消费新快照的下一页。
#[derive(Default)]
pub struct HistoryPages {
    cursor: u64,
    pending: VecDeque<Task>,
}

impl HistoryPages {
    pub fn start(&mut self, engine: &Engine) -> Value {
        let (mut header, mut tasks) = engine.history_parts(false);
        let oldest = header["config"]["task_order"] == "oldest";
        // 两种排序都按组内最新时间排组；先挑各组最新的记录，再按用户偏好取首批。
        tasks.sort_unstable_by(|a, b| {
            b.extracted_at
                .unwrap_or(b.time)
                .cmp(&a.extracted_at.unwrap_or(a.time))
                .then_with(|| b.id.cmp(&a.id))
        });
        let mut groups = std::collections::HashSet::new();
        let mut first = Vec::new();
        let mut representatives = Vec::new();
        self.pending.clear();
        for task in tasks {
            if task.active() {
                first.push(Self::display(task));
                continue;
            }
            let distinct = task.serial_conflict
                || if !task.serial.trim().is_empty() {
                    groups.insert((true, task.serial.trim().to_lowercase()))
                } else {
                    task.customer.trim().is_empty()
                        || groups.insert((false, task.customer.trim().to_lowercase()))
                };
            if distinct {
                representatives.push(task);
            } else {
                self.pending.push_back(task);
            }
        }
        if oldest {
            representatives.reverse();
        }
        let mut representatives = representatives.into_iter();
        first.extend(representatives.by_ref().take(50).map(Self::display));
        self.pending.extend(representatives);
        header["tasks"] = Value::Array(first);
        header["cursor"] = self.next_cursor();
        header
    }

    fn next_cursor(&mut self) -> Value {
        self.cursor += 1;
        if self.pending.is_empty() {
            self.pending = VecDeque::new();
            Value::Null
        } else {
            json!(self.cursor)
        }
    }

    pub fn next(&mut self, cursor: u64) -> Result<Value, String> {
        if self.cursor != cursor || self.pending.is_empty() {
            return Err("历史记录已刷新，请重新读取。".into());
        }
        let count = self.pending.len().min(400);
        let tasks = self.pending.drain(..count).map(Self::display).collect();
        let mut page = json!({"cursor":self.next_cursor()});
        page["tasks"] = Value::Array(tasks);
        Ok(page)
    }

    fn display(mut task: Task) -> Value {
        // 页面只需知道能否尝试拖动，所有实际文件操作仍从引擎读取并重新校验身份。
        let can_drag = task.source_info.is_some() || task.signature.is_some();
        task.capture = None;
        task.report_info = None;
        task.legacy_report_info = None;
        task.source_info = None;
        task.source_directory_id = None;
        task.signature = None;
        let archive = task.client_archive.take();
        let mut value = json!(task);
        value["dragReady"] = json!(can_drag);
        if let Some((path, _)) = archive {
            value["client_archive"] = json!([path]);
        }
        value
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
impl Task {
    // 旧版失败任务可能只有原始 XLOG，或仅登记了解密目录。
    fn mobile_log(&self) -> bool {
        self.client_archive.is_some()
            || crate::client_zip::is_xlog(Path::new(&self.source))
            || self.client_output_id.is_some()
                && matches!(
                    self.log_type.as_str(),
                    "安卓" | "鸿蒙" | "安卓／鸿蒙" | "iOS"
                )
    }

    fn needs_legacy_report(&self) -> bool {
        self.historical
            && self.state == "succeeded"
            && self.report_info.is_none()
            && self.legacy_report_info.is_none()
            && (self.summary == "原报告不可用"
                || !self.report.is_empty()
                    && watch::key(Path::new(&self.report))
                        == watch::key(&Path::new(&self.output).join(analyzer::REPORT_PATH)))
    }

    pub fn active(&self) -> bool {
        self.waiting_retry || ["waiting", "running", "deferred"].contains(&self.state.as_str())
    }
}
pub struct MobileResult {
    pub task_id: Option<String>,
    pub source: PathBuf,
    pub archive: PathBuf,
    pub output: PathBuf,
    pub output_identity: String,
    pub serial: String,
    pub log_type: String,
    pub customer: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupKind {
    Firmware,
    Mobile,
    Pc,
    Player,
    Results,
    FlashingLink,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub analysis_limit: usize,
    pub open_mode: String,
    pub task_order: String,
    pub monitor_enabled: bool,
    pub watch_dirs: Vec<String>,
    pub archive_dir: String,
    pub cleanup_enabled: bool,
    pub cleanup_kinds: Vec<CleanupKind>,
    pub retention_days: u32,
    pub floating_ball: bool,
    pub close_mode: String,
    pub update_check: bool,
    pub tool_store_url: String,
    pub tool_store_external_url: String,
    pub receive_beta_updates: bool,
    pub hotkey: String,
    pub hotkey_action: String,
    pub cloud_download_dir: String,
    pub cloud_query_days: u32,
    pub cloud_list_type: String,
    pub cloud_serial_history_limit: u32,
    pub cloud_auto_clipboard: bool,
    pub ticket_gap: u32,
    pub ticket_mode: String,
    pub ticket_resume: bool,
    pub ticket_excluded_shifts: Vec<String>,
    pub ticket_smart_excluded_shifts: Vec<String>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            analysis_limit: 2,
            open_mode: "report".into(),
            task_order: "newest".into(),
            monitor_enabled: true,
            watch_dirs: Vec::new(),
            archive_dir: String::new(),
            cleanup_enabled: false,
            cleanup_kinds: vec![CleanupKind::Results],
            retention_days: 3,
            floating_ball: true,
            close_mode: "tray".into(),
            update_check: true,
            tool_store_url: "http://192.168.101.104:9863".into(),
            tool_store_external_url: String::new(),
            receive_beta_updates: false,
            hotkey: String::new(),
            hotkey_action: "open".into(),
            cloud_download_dir: String::new(),
            cloud_query_days: 1,
            cloud_list_type: String::new(),
            cloud_serial_history_limit: 5,
            cloud_auto_clipboard: true,
            ticket_gap: 2,
            ticket_mode: "same_shift".into(),
            ticket_resume: false,
            ticket_excluded_shifts: Vec::new(),
            ticket_smart_excluded_shifts: Vec::new(),
        }
    }
}
#[derive(Default, Deserialize)]
pub struct ConfigPatch {
    pub analysis_limit: Option<usize>,
    pub open_mode: Option<String>,
    pub task_order: Option<String>,
    pub monitor_enabled: Option<bool>,
    pub watch_dirs: Option<Vec<String>>,
    pub archive_dir: Option<String>,
    pub cleanup_enabled: Option<bool>,
    pub cleanup_kinds: Option<Vec<CleanupKind>>,
    pub retention_days: Option<u32>,
    pub floating_ball: Option<bool>,
    pub close_mode: Option<String>,
    pub update_check: Option<bool>,
    #[serde(skip_deserializing)]
    pub tool_store_url: Option<String>,
    #[serde(skip_deserializing)]
    pub tool_store_external_url: Option<String>,
    #[serde(skip_deserializing)]
    pub receive_beta_updates: Option<bool>,
    pub hotkey: Option<String>,
    pub hotkey_action: Option<String>,
    pub cloud_download_dir: Option<String>,
    pub cloud_query_days: Option<u32>,
    pub cloud_list_type: Option<String>,
    pub cloud_serial_history_limit: Option<u32>,
    pub cloud_auto_clipboard: Option<bool>,
    pub ticket_gap: Option<u32>,
    pub ticket_mode: Option<String>,
    pub ticket_resume: Option<bool>,
    pub ticket_excluded_shifts: Option<Vec<String>>,
    pub ticket_smart_excluded_shifts: Option<Vec<String>>,
}
#[derive(Clone, Copy, PartialEq)]
enum WaitKind {
    Stable,
    Retry,
}
#[derive(Clone, Copy, PartialEq)]
struct Deadline {
    at: Instant,
    kind: WaitKind,
}
#[derive(Clone, Serialize, Deserialize, Default)]
struct State {
    config: Config,
    // 设置写入中的值尚可回滚，轻量读取只返回上一份已提交配置。
    #[serde(skip)]
    saving_previous: Option<Config>,
    tasks: Vec<Task>,
    // 重做期间保留已落盘的旧任务，退出或进程中断后可以恢复原报告入口。
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    reanalysis: HashMap<String, Task>,
    #[serde(skip)]
    queue: VecDeque<String>,
    #[serde(skip)]
    running: HashMap<String, ActiveAnalysis>,
    // 成功签名独立于可见任务；移除行或结果缺失不会导致旧包被监控重新分析。
    #[serde(default)]
    processed: HashMap<String, Signature>,
    #[serde(default)]
    archives: HashMap<String, file_operations::ArchiveRecord>,
    #[serde(default)]
    documents: Vec<Document>,
    // 发布前只记文件身份和路径，不持久化带令牌链接；中断后只接回本次文件。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    document_publication: Option<documents::Publication>,
    #[serde(default)]
    legacy_archives_imported: bool,
    #[serde(default)]
    legacy_config_restored: bool,
    #[serde(default)]
    legacy_history_restored: bool,
    #[serde(default)]
    directory_inputs: std::collections::BTreeSet<String>,
    #[serde(skip)]
    pending: HashMap<String, Deadline>,
    #[serde(skip)]
    transfer_roots: Vec<PathBuf>,
    #[serde(skip)]
    photo_inputs: Vec<PathBuf>,
    // 文件操作互斥只约束磁盘操作。删除期间还需冻结新任务准入和保护范围，
    // 不持有任务锁遍历大目录，已接收的任务仍可更新进度。
    #[serde(skip)]
    deleting: bool,
    #[serde(skip)]
    monitor: MonitorStatus,
    #[serde(skip)]
    cleanup_schedule: CleanupSchedule,
}

impl State {
    fn committed_config(&self) -> &Config {
        self.saving_previous.as_ref().unwrap_or(&self.config)
    }
}

#[derive(Clone, Default, Serialize)]
struct CleanupSchedule {
    checking: bool,
    next_check: Option<u64>,
}
type Analyze = fn(
    &Path,
    &AtomicBool,
    &dyn Fn(&str),
    Option<&str>,
) -> Result<analyzer::Analysis, analyzer::AnalysisError>;
struct ReadJob<'a>(&'a Engine);
impl Drop for ReadJob<'_> {
    fn drop(&mut self) {
        *self.0.read_jobs.lock().unwrap() -= 1;
        self.0.reads_done.notify_all();
    }
}

// 每个监控目录只接受最近一次手动扫描。偶数表示运行，奇数表示该请求已取消，
// 即使取消先于后台线程执行，也不会误启动旧请求或中断另一目录的工作。
struct FolderScan<'a> {
    engine: &'a Engine,
    request: u64,
    generation: Arc<AtomicU64>,
}

impl FolderScan<'_> {
    fn check(&self) -> Result<(), String> {
        if self.engine.stopping.load(Ordering::Relaxed)
            || self.generation.load(Ordering::Relaxed) != self.request * 2
        {
            return Err("扫描已取消。".into());
        }
        Ok(())
    }

    fn verifying(&self) -> Result<(), String> {
        self.check()?;
        // 枚举、取消检查和任务记录数都不是可操作项数。只在进入核对阶段时通知一次。
        (self.engine.event)(json!({"event":"folder_progress", "data":{
            "request": self.request, "phase": "verify"
        }}));
        Ok(())
    }
}

const MAX_ANALYSES: usize = 4;

// 占用范围从领取任务一直保留到发布、回滚和最后一次写入全部结束。
#[derive(Clone)]
struct ActiveAnalysis {
    cancel: Arc<AtomicBool>,
    paths: Vec<PathBuf>,
    identity: Option<String>,
}

impl ActiveAnalysis {
    fn for_task(task: &Task) -> Self {
        let source = Path::new(&task.source);
        let mut paths = vec![source.to_owned()];
        if !task.directory {
            let output = analyzer::archive_output(source);
            // 解压遇到重名会追加 _rustN 或 (N)，同一组候选名必须串行分配。
            if let Some(name) = output.file_name().and_then(|name| name.to_str()) {
                let lower = name.to_lowercase();
                let suffix = lower
                    .rsplit_once("_rust")
                    .or_else(|| lower.strip_suffix(')')?.rsplit_once(" ("));
                if let Some((base, number)) = suffix
                    && number.parse::<usize>().is_ok()
                {
                    paths.push(output.with_file_name(base));
                }
            }
            paths.push(output);
        }
        if !task.output.is_empty() {
            paths.push(PathBuf::from(&task.output));
        }
        Self {
            cancel: Arc::default(),
            paths,
            identity: task
                .source_info
                .as_ref()
                .map(|info| info.identity.clone())
                .or_else(|| task.source_directory_id.clone()),
        }
    }

    fn conflicts(&self, other: &Self) -> bool {
        self.identity.is_some() && self.identity == other.identity
            || self
                .paths
                .iter()
                .any(|a| other.paths.iter().any(|b| file_operations::overlaps(a, b)))
    }
}

// 所有修改和依赖事务结果的操作先取得写入顺序，再取得状态锁。会话写盘期间只保留
// 写入顺序和共享读锁，轻量查询可以读取稳定字段，其他事务必须等到提交或回滚结束。
struct StateGuard<'a> {
    data: Option<std::sync::RwLockWriteGuard<'a, State>>,
    order: std::sync::MutexGuard<'a, ()>,
}

impl std::ops::Deref for StateGuard<'_> {
    type Target = State;
    fn deref(&self) -> &State {
        self.data.as_deref().unwrap()
    }
}
impl std::ops::DerefMut for StateGuard<'_> {
    fn deref_mut(&mut self) -> &mut State {
        self.data.as_deref_mut().unwrap()
    }
}
impl<'a> StateGuard<'a> {
    fn into_order(self) -> std::sync::MutexGuard<'a, ()> {
        drop(self.data);
        self.order
    }
}

pub struct Engine {
    write_order: Mutex<()>,
    state: std::sync::RwLock<State>,
    ready: Condvar,
    cleanup_ready: Condvar,
    file_operations: Mutex<file_operations::Operations>,
    archive_cancel: AtomicBool,
    photos: photos::Session,
    folder_scans: Mutex<HashMap<String, Arc<AtomicU64>>>,
    workers: Mutex<Vec<JoinHandle<()>>>,
    monitor: Mutex<Option<JoinHandle<()>>>,
    wake: Arc<watch::Wake>,
    read_jobs: Mutex<usize>,
    reads_done: Condvar,
    session_lock: Mutex<Option<fs::File>>,
    pub(crate) stopping: Arc<AtomicBool>,
    retry_save: AtomicBool,
    updating: AtomicBool,
    pub(crate) timings: Timings,
    analyze: Analyze,
    sequence: AtomicU64,
    data: PathBuf,
    legacy_data: Option<PathBuf>,
    event: Box<dyn Fn(Value) + Send + Sync>,
}
// 删除需等待当前分析结束并释放写入，取消标记始终绑定本次任务。
struct WorkerRun<'a>(&'a Engine, &'a str);
impl Drop for WorkerRun<'_> {
    fn drop(&mut self) {
        self.0.lock_state().running.remove(self.1);
        self.0.ready.notify_all();
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl Engine {
    pub fn start(
        data: &Path,
        event: impl Fn(Value) + Send + Sync + 'static,
    ) -> Result<Arc<Self>, String> {
        Self::start_with(data, event, Timings::default(), analyzer::analyze_job)
    }
    fn start_with(
        data: &Path,
        event: impl Fn(Value) + Send + Sync + 'static,
        timings: Timings,
        analyze: Analyze,
    ) -> Result<Arc<Self>, String> {
        Self::open(data, None, event, timings, analyze)
    }

    pub fn legacy_report_source(
        dir: &Path,
        requested: &Path,
        input: &Path,
    ) -> Result<PathBuf, String> {
        legacy_import::legacy_report(dir, requested, Some(input))
    }

    pub fn legacy_report(dir: &Path, requested: &Path) -> Result<PathBuf, String> {
        legacy_import::legacy_report(dir, requested, None)
    }

    pub fn start_with_legacy(
        data: &Path,
        legacy: Option<&Path>,
        event: impl Fn(Value) + Send + Sync + 'static,
    ) -> Result<Arc<Self>, String> {
        if legacy.is_none() {
            return Self::start(data, event);
        }
        Self::open(
            data,
            legacy,
            event,
            Timings::default(),
            analyzer::analyze_job,
        )
    }

    fn open(
        data: &Path,
        legacy: Option<&Path>,
        event: impl Fn(Value) + Send + Sync + 'static,
        timings: Timings,
        analyze: Analyze,
    ) -> Result<Arc<Self>, String> {
        fs::create_dir_all(data).map_err(|e| format!("创建独立数据目录失败：{e}"))?;
        paths::without_links(data)?;
        // 同一数据目录只允许一个 Rust 实例写入；使用 Windows 文件共享锁，不改系统注册表。
        let lock_path = data.join("rust-session.lock");
        if lock_path.exists() {
            paths::without_links(&lock_path)?;
        }
        let session_lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(lock_path)
            .map_err(|e| format!("数据目录已被使用或无法写入，请关闭同目录实例后重试：{e}"))?;
        let history = data.join("rust-session.json");
        let fresh = !history.exists();
        let mut state: State = if fresh {
            let mut state = State::default();
            // 仅新建状态启用智能；反序列化旧文件时仍使用原默认值。
            state.config.ticket_mode = "smart".into();
            state
        } else {
            paths::without_links(&history)?;
            serde_json::from_slice(&fs::read(&history).map_err(|e| format!("读取历史失败：{e}"))?)
                .map_err(|e| format!("Rust 历史记录损坏，已保留原文件，请先备份后处理：{e}"))?
        };
        let mut migration_messages = Vec::new();
        if let Some(legacy) = legacy.filter(|dir| dir.exists() && fresh) {
            match legacy_import::read_config(legacy) {
                Ok(Some((config, skipped))) => {
                    state.config = config;
                    state.legacy_config_restored = true;
                    migration_messages.push(format!(
                        "已导入 WinUI 设置，监控目录 {} 个，跳过不支持的路径 {skipped} 个。",
                        state.config.watch_dirs.len()
                    ));
                }
                Ok(None) => migration_messages.push("未找到 WinUI 配置文件。".into()),
                Err(error) => migration_messages.push(error),
            }
            match legacy_import::read_history(legacy) {
                Ok(Some(history)) => {
                    state.tasks = history.tasks;
                    state.processed = history.processed;
                    state.archives = history.archives;
                    state.legacy_history_restored = true;
                    state.legacy_archives_imported = true;
                    migration_messages
                        .push(format!("已导入 WinUI 处理记录 {} 条。", state.tasks.len()));
                }
                Ok(None) => migration_messages.push("未找到 WinUI 处理记录。".into()),
                Err(error) => migration_messages.push(error),
            }
        }
        let mut restored_reports = false;
        if let Some(legacy) =
            legacy.filter(|_| !fresh && state.tasks.iter().any(Task::needs_legacy_report))
        {
            match legacy_import::read_history(legacy) {
                Ok(Some(history)) => {
                    let updated = Self::restore_legacy_reports(&mut state, &history.tasks);
                    restored_reports = !updated.is_empty();
                    let reports = updated
                        .iter()
                        .filter(|task| !task.report.is_empty())
                        .count();
                    if reports > 0 {
                        migration_messages.push(format!("已补回 WinUI 报告入口 {reports} 条。"));
                    }
                }
                Ok(None) => {}
                Err(error) => migration_messages.push(error),
            }
        }
        state.config.analysis_limit = state.config.analysis_limit.clamp(1, MAX_ANALYSES);
        let mut imported_archives = false;
        if let Some(legacy) = legacy.filter(|path| !fresh && path.join("processed.json").exists())
            && !state.legacy_archives_imported
            && let Ok(archives) = legacy_import::archives(legacy)
        {
            for (key, archive) in archives {
                state.archives.entry(key).or_insert(archive);
            }
            state.legacy_archives_imported = true;
            imported_archives = true;
        }
        if state.config.cloud_download_dir.is_empty()
            && let Some(root) = state.config.watch_dirs.first()
        {
            state.config.cloud_download_dir = root.clone();
        }
        for task in &mut state.tasks {
            if task.save_pending {
                task.save_pending = false;
                task.error.clear();
            }
            if let Some(previous) = state.reanalysis.remove(&task.id) {
                *task = previous;
                task.save_pending = false;
                task.error = "上次重新分析未完成，已恢复原记录。".into();
            }
            if task.directory {
                state.directory_inputs.insert(task.source.clone());
            }
            task.historical = true;
            if task.active() {
                task.state = "interrupted".into();
                task.waiting_retry = false;
                task.stage.clear();
                task.error = "上次退出时任务未完成，请手动重试。".into();
            }
        }
        let engine = Arc::new(Self {
            write_order: Mutex::new(()),
            state: std::sync::RwLock::new(state),
            ready: Condvar::new(),
            cleanup_ready: Condvar::new(),
            file_operations: Mutex::new(file_operations::Operations::default()),
            archive_cancel: AtomicBool::new(false),
            photos: photos::Session::default(),
            folder_scans: Mutex::default(),
            workers: Mutex::new(Vec::new()),
            monitor: Mutex::new(None),
            wake: Arc::new(watch::Wake::default()),
            read_jobs: Mutex::new(0),
            reads_done: Condvar::new(),
            session_lock: Mutex::new(Some(session_lock)),
            stopping: Arc::new(AtomicBool::new(false)),
            retry_save: AtomicBool::new(false),
            updating: AtomicBool::new(false),
            timings,
            analyze,
            sequence: AtomicU64::new(0),
            data: data.to_path_buf(),
            legacy_data: legacy.map(Path::to_path_buf),
            event: Box::new(event),
        });
        if let Err(error) = engine.recover_document_publication() {
            // 单份文档恢复受阻不能阻止整套日志工具启动；保留准备记录并禁止新发布。
            migration_messages.push(format!("文档保存/登记恢复未完成：{error}"));
        }
        if imported_archives
            || restored_reports
            || fresh && {
                let state = engine.lock_state();
                state.legacy_config_restored || state.legacy_history_restored
            }
        {
            engine.persist(&mut engine.lock_state())?;
        }
        for message in migration_messages {
            engine.log_message(&message);
        }
        for _ in 0..MAX_ANALYSES {
            let owner = engine.clone();
            engine
                .workers
                .lock()
                .unwrap()
                .push(thread::spawn(move || owner.run()));
        }
        *engine.monitor.lock().unwrap() = Some(watch::start(engine.clone(), engine.wake.clone()));
        Ok(engine)
    }
    fn lock_state(&self) -> StateGuard<'_> {
        let order = self.write_order.lock().unwrap();
        StateGuard {
            data: Some(self.state.write().unwrap()),
            order,
        }
    }
    // 偏好设置落盘不会改变任务。其他提交可能撤回任务或回滚归档路径，读取任务前等它结束。
    fn read_tasks(&self) -> std::sync::RwLockReadGuard<'_, State> {
        let state = self.state.read().unwrap();
        if state.saving_previous.is_some() || self.write_order.try_lock().is_ok() {
            return state;
        }
        drop(state);
        let _order = self.write_order.lock().unwrap();
        self.state.read().unwrap()
    }
    fn wait_ready<'a>(&'a self, state: StateGuard<'a>) -> StateGuard<'a> {
        // 在同一把顺序锁上检查队列和进入等待，避免丢失入队或退出通知。
        let order = self.ready.wait(state.into_order()).unwrap();
        StateGuard {
            data: Some(self.state.write().unwrap()),
            order,
        }
    }
    fn persist<'a>(&'a self, state: &mut StateGuard<'a>) -> Result<(), String> {
        self.persist_session(state, None)
    }
    fn persist_session<'a>(
        &'a self,
        state: &mut StateGuard<'a>,
        next: Option<State>,
    ) -> Result<(), String> {
        let shared = std::sync::RwLockWriteGuard::downgrade(state.data.take().unwrap());
        let result = self.write_session(next.as_ref().unwrap_or(&shared));
        drop(shared);
        state.data = Some(self.state.write().unwrap());
        // 有独立候选状态的事务只在落盘成功后发布；原位修改仍由调用方按业务语义回滚。
        if result.is_ok()
            && let Some(next) = next
        {
            **state = next;
        }
        // 失败后可能回滚，也可能已经发布了文件。退出时只重试最新内存状态。
        self.retry_save.store(result.is_err(), Ordering::Relaxed);
        result
    }
    fn write_session(&self, state: &State) -> Result<(), String> {
        let next = self.data.join(format!(
            "rust-session-{}.next.json",
            self.sequence.fetch_add(1, Ordering::SeqCst)
        ));
        let final_path = self.data.join("rust-session.json");
        if final_path.exists() {
            paths::without_links(&final_path)?;
        }
        let bytes = serde_json::to_vec(state).map_err(|e| e.to_string())?;
        let mut file = fs::File::options()
            .write(true)
            .create_new(true)
            .open(&next)
            .map_err(|e| format!("创建处理记录临时文件失败：{e}"))?;
        let result = file.write_all(&bytes).and_then(|_| file.sync_all());
        drop(file);
        let result = result.and_then(|_| fs::rename(&next, final_path));
        if result.is_err() {
            let _ = fs::remove_file(&next);
        }
        result.map_err(|e| format!("保存处理记录失败，请检查数据目录权限：{e}"))
    }
    fn emit_task(&self, task: &Task) {
        (self.event)(json!({"event":"task","data":task}));
    }
    pub(crate) fn log(&self, text: &str) {
        (self.event)(json!({"event":"log","data":{"text":text}}));
    }
    // 文档与历史报告都可能位于响应缓慢的卷上。专用线程只做读取，
    // 退出时可取消它的同步 I/O；写入、登记和共享线程池不受影响。
    fn history_read<T: Send + 'static>(
        &self,
        label: &str,
        read: impl FnOnce(&AtomicBool) -> T + Send + 'static,
    ) -> T {
        let started = Instant::now();
        let stopping = self.stopping.clone();
        let (done, wait) = mpsc::channel();
        let reader = thread::spawn(move || {
            let result = read(&stopping);
            let _ = done.send(());
            result
        });
        let mut warned = false;
        while wait.recv_timeout(std::time::Duration::from_millis(100))
            == Err(mpsc::RecvTimeoutError::Timeout)
        {
            if self.stopping.load(Ordering::Acquire) {
                watch_windows::cancel_read(&reader);
            } else if !warned && started.elapsed().as_secs() >= 3 {
                self.log(&format!(
                    "{label}已超过 3 秒，请检查历史文件所在磁盘是否可访问。"
                ));
                warned = true;
            }
        }
        let result = reader
            .join()
            .unwrap_or_else(|error| std::panic::resume_unwind(error));
        if warned {
            self.log(&format!(
                "{label}结束，耗时 {} ms",
                started.elapsed().as_millis()
            ));
        }
        result
    }

    pub fn snapshot(&self) -> Value {
        self.history_snapshot(true)
    }

    pub fn history_snapshot(&self, verify_documents: bool) -> Value {
        let (mut snapshot, tasks) = self.history_parts(verify_documents);
        snapshot["tasks"] = json!(tasks);
        snapshot
    }

    fn history_parts(&self, verify_documents: bool) -> (Value, Vec<Task>) {
        // 只在锁内复制同一时刻的数据。离线卷上的文档核验不能阻塞监控、任务取消和退出。
        let state = self.read_tasks();
        let config = state.committed_config().clone();
        let tasks = state.tasks.clone();
        let documents = state.documents.clone();
        let monitor = state.monitor.clone();
        let cleanup = state.cleanup_schedule.clone();
        drop(state);
        let rows = documents::visible(&documents, verify_documents, &self.stopping);
        let header = json!({"config":config,"documents":rows,"monitor":monitor,
            "cleanup_schedule":cleanup,"scope":analyzer::SCOPE});
        (header, tasks)
    }
    pub fn config(&self, open_mode: &str) -> Result<Value, String> {
        self.configure(ConfigPatch {
            open_mode: Some(open_mode.into()),
            ..Default::default()
        })
    }

    pub fn settings_snapshot(&self) -> Value {
        let state = self.state.read().unwrap();
        let config = state.committed_config();
        json!({"config":config,"monitor":state.monitor,"cleanup_schedule":state.cleanup_schedule})
    }
    pub fn ball_snapshot(&self) -> Value {
        let state = self.read_tasks();
        let tasks: Vec<_> = state
            .tasks
            .iter()
            .filter(|task| task.active() || !task.historical && task.state == "failed")
            .collect();
        json!({"config":state.committed_config(),"monitor":state.monitor,"tasks":tasks})
    }
    pub fn configure(&self, mut patch: ConfigPatch) -> Result<Value, String> {
        if patch
            .analysis_limit
            .is_some_and(|limit| !(1..=MAX_ANALYSES).contains(&limit))
        {
            return Err("同时分析日志数量请选择 1 到 4 份。".into());
        }
        if self.stopping.load(Ordering::SeqCst) {
            return Err("程序正在退出，未保存设置。".into());
        }
        if patch
            .open_mode
            .as_ref()
            .is_some_and(|mode| !["none", "report", "folder", "both"].contains(&mode.as_str()))
        {
            return Err("完成后选项无效。".into());
        }
        if let Some(dirs) = &mut patch.watch_dirs {
            let existing = self.watch_config().watch_dirs;
            let mut normalized = Vec::new();
            for dir in dirs.iter() {
                // 已配置的离线目录仍可保留，才能移除其它目录；读取资格由监控每次复核。
                let value = if let Some(old) = existing.iter().find(|p| p.eq_ignore_ascii_case(dir))
                {
                    old.clone()
                } else {
                    let path = paths::local_path(dir)?;
                    if !path.is_dir() {
                        return Err("监控路径不是文件夹，请重新选择。".into());
                    }
                    path.to_string_lossy().into_owned()
                };
                if !normalized
                    .iter()
                    .any(|p: &String| p.eq_ignore_ascii_case(&value))
                {
                    normalized.push(value);
                }
            }
            *dirs = normalized;
        }
        if patch
            .task_order
            .as_deref()
            .is_some_and(|order| !matches!(order, "newest" | "oldest"))
        {
            return Err("请选择有效的任务排序方式。".into());
        }
        let mut state = self.lock_state();
        if state.deleting
            && (patch.archive_dir.is_some()
                || patch.watch_dirs.is_some()
                || patch.cleanup_enabled.is_some()
                || patch.cleanup_kinds.is_some()
                || patch.retention_days.is_some())
        {
            return Err("正在清理文件，请稍后再修改目录或清理设置。".into());
        }
        if self.stopping.load(Ordering::SeqCst) {
            return Err("程序正在退出，未保存设置。".into());
        }
        if let Some(dir) = &mut patch.archive_dir
            && !dir.is_empty()
        {
            let path = paths::local_path(dir)?;
            if !path.is_dir() {
                return Err("请选择归档文件夹。".into());
            }
            *dir = path.to_string_lossy().into_owned();
        }
        let archive = patch
            .archive_dir
            .as_ref()
            .unwrap_or(&state.config.archive_dir);
        let roots = patch
            .watch_dirs
            .as_ref()
            .unwrap_or(&state.config.watch_dirs);
        if !archive.is_empty()
            && roots
                .iter()
                .any(|root| file_operations::overlaps(Path::new(archive), Path::new(root)))
        {
            return Err("归档文件夹与监控文件夹不能相同或互相包含。".into());
        }
        if patch
            .retention_days
            .is_some_and(|days| !(1..=90).contains(&days))
        {
            return Err("解压结果保留天数应在 1 到 90 天之间。".into());
        }
        if patch
            .close_mode
            .as_deref()
            .is_some_and(|mode| !["tray", "exit"].contains(&mode))
        {
            return Err("关闭主窗口的操作无效。".into());
        }
        if let Some(dir) = &mut patch.cloud_download_dir {
            let path = paths::local_path(dir)?;
            *dir = path.to_string_lossy().into_owned();
            if !path.is_dir() || !roots.iter().any(|root| root.eq_ignore_ascii_case(dir)) {
                return Err("请选择一个已配置的监控文件夹作为下载位置。".into());
            }
        }
        if patch
            .cloud_query_days
            .is_some_and(|days| !matches!(days, 1 | 3 | 7))
            || patch
                .cloud_list_type
                .as_deref()
                .is_some_and(|kind| !matches!(kind, "" | "firmware" | "client" | "player"))
            || patch.cloud_serial_history_limit.is_some_and(|n| n > 10)
        {
            return Err("请选择有效的云端日志查询设置。".into());
        }
        if patch.ticket_gap.is_some_and(|gap| gap > 100) {
            return Err("接待差值请输入 0 到 100 的整数。".into());
        }
        if patch.ticket_mode.as_deref().is_some_and(|mode| {
            !matches!(
                mode,
                "same_shift" | "all_online" | "exclude_shifts" | "smart"
            )
        }) {
            return Err("请选择有效的工单比较设置。".into());
        }
        if [
            &patch.ticket_excluded_shifts,
            &patch.ticket_smart_excluded_shifts,
        ]
        .into_iter()
        .flatten()
        .any(|shifts| {
            shifts.len() > 30
                || shifts
                    .iter()
                    .any(|shift| shift.len() > 80 || shift.chars().any(char::is_control))
        }) {
            return Err("排除班次列表无效。".into());
        }
        let previous = state.config.clone();
        if let Some(limit) = patch.analysis_limit {
            state.config.analysis_limit = limit;
        }
        if let Some(mode) = patch.open_mode {
            state.config.open_mode = mode;
        }
        if let Some(enabled) = patch.monitor_enabled {
            state.config.monitor_enabled = enabled;
        }
        if let Some(dirs) = patch.watch_dirs {
            state.config.watch_dirs = dirs;
        }
        if let Some(dir) = patch.archive_dir {
            state.config.archive_dir = dir;
        }
        if let Some(enabled) = patch.cleanup_enabled {
            state.config.cleanup_enabled = enabled;
        }
        if let Some(kinds) = patch.cleanup_kinds {
            state.config.cleanup_kinds = [
                CleanupKind::Firmware,
                CleanupKind::Mobile,
                CleanupKind::Pc,
                CleanupKind::Player,
                CleanupKind::Results,
                CleanupKind::FlashingLink,
            ]
            .into_iter()
            .filter(|kind| kinds.contains(kind))
            .collect();
        }
        if let Some(days) = patch.retention_days {
            state.config.retention_days = days;
        }
        if let Some(enabled) = patch.floating_ball {
            state.config.floating_ball = enabled;
        }
        if let Some(mode) = patch.close_mode {
            state.config.close_mode = mode;
        }
        if let Some(order) = patch.task_order {
            state.config.task_order = order;
        }
        if let Some(hotkey) = patch.hotkey {
            state.config.hotkey = hotkey;
        }
        if let Some(action) = patch.hotkey_action {
            if !["open", "list"].contains(&action.as_str()) {
                state.config = previous;
                return Err("快捷键操作无效。".into());
            }
            state.config.hotkey_action = action;
        }
        if let Some(enabled) = patch.update_check {
            state.config.update_check = enabled;
        }
        if let Some(url) = patch.tool_store_url {
            state.config.tool_store_url = url;
        }
        if let Some(url) = patch.tool_store_external_url {
            state.config.tool_store_external_url = url;
        }
        if let Some(enabled) = patch.receive_beta_updates {
            state.config.receive_beta_updates = enabled;
        }
        if let Some(value) = patch.cloud_download_dir {
            state.config.cloud_download_dir = value;
        }
        if let Some(value) = patch.cloud_query_days {
            state.config.cloud_query_days = value;
        }
        if let Some(value) = patch.cloud_list_type {
            state.config.cloud_list_type = value;
        }
        if let Some(value) = patch.cloud_auto_clipboard {
            state.config.cloud_auto_clipboard = value;
        }
        if let Some(value) = patch.cloud_serial_history_limit {
            state.config.cloud_serial_history_limit = value;
        }
        if let Some(value) = patch.ticket_gap {
            state.config.ticket_gap = value;
        }
        if let Some(value) = patch.ticket_mode {
            state.config.ticket_mode = value;
        }
        if let Some(value) = patch.ticket_resume {
            state.config.ticket_resume = value;
        }
        if state.config.cloud_download_dir.is_empty()
            && let Some(root) = state.config.watch_dirs.first()
        {
            state.config.cloud_download_dir = root.clone();
        }
        if let Some(shifts) = patch.ticket_excluded_shifts {
            state.config.ticket_excluded_shifts = shifts;
        }
        if let Some(shifts) = patch.ticket_smart_excluded_shifts {
            state.config.ticket_smart_excluded_shifts = shifts;
        }
        if previous == state.config && !self.retry_save.load(Ordering::Relaxed) {
            return Ok(json!(state.config));
        }
        state.saving_previous = Some(previous);
        let saved = self.persist(&mut state);
        let previous = state.saving_previous.take().unwrap();
        if let Err(error) = saved {
            state.config = previous;
            return Err(error);
        }
        if previous.analysis_limit != state.config.analysis_limit {
            self.ready.notify_all();
        }
        if previous.watch_dirs != state.config.watch_dirs {
            self.folder_scans.lock().unwrap().retain(|root, token| {
                let keep = state
                    .config
                    .watch_dirs
                    .iter()
                    .any(|path| path.eq_ignore_ascii_case(root));
                if !keep {
                    token.store(u64::MAX, Ordering::Release);
                }
                keep
            });
        }
        let config = json!(state.config);
        (self.event)(json!({"event":"config","data":config}));
        drop(state);
        self.wake.signal();
        Ok(config)
    }
    pub fn legacy_recovery(&self, dir: &Path, apply: bool) -> Value {
        let (config_done, history_done, reports_pending) = {
            let state = self.lock_state();
            (
                state.legacy_config_restored,
                state.legacy_history_restored,
                state.tasks.iter().any(Task::needs_legacy_report),
            )
        };
        let config = (!config_done)
            .then(|| legacy_import::read_config(dir))
            .transpose();
        let history = (!history_done || reports_pending)
            .then(|| legacy_import::read_history(dir))
            .transpose();
        let mut errors = Vec::new();
        let legacy_config = config
            .unwrap_or_else(|error| {
                errors.push(error);
                None
            })
            .flatten();
        let legacy_history = history
            .unwrap_or_else(|error| {
                errors.push(error);
                None
            })
            .flatten();

        let mut state = self.lock_state();
        if apply && state.deleting {
            return json!({"errors":["正在清理文件，请稍后再恢复历史记录。"]});
        }
        let mut next = state.clone();
        let mut dirs = Vec::new();
        let mut archive = String::new();
        let mut download = String::new();
        if !state.legacy_config_restored
            && let Some((config, skipped)) = legacy_config
        {
            if skipped > 0 {
                errors.push(format!("WinUI 配置中有 {skipped} 个不支持的监控路径。"));
            }
            if next.config.watch_dirs.is_empty() {
                dirs = config
                    .watch_dirs
                    .into_iter()
                    .filter(|dir| {
                        next.config.archive_dir.is_empty()
                            || !legacy_import::overlap(dir, &next.config.archive_dir)
                    })
                    .collect();
                next.config.watch_dirs.clone_from(&dirs);
                if !dirs.is_empty() {
                    next.config.monitor_enabled = config.monitor_enabled;
                }
            }
            if next.config.archive_dir.is_empty()
                && !config.archive_dir.is_empty()
                && !next
                    .config
                    .watch_dirs
                    .iter()
                    .any(|root| legacy_import::overlap(root, &config.archive_dir))
            {
                archive = config.archive_dir;
                next.config.archive_dir.clone_from(&archive);
            }
            if next.config.cloud_download_dir.is_empty() {
                download = if next.config.watch_dirs.iter().any(|root| {
                    watch::key(Path::new(root)) == watch::key(Path::new(&config.cloud_download_dir))
                }) {
                    config.cloud_download_dir
                } else {
                    next.config.watch_dirs.first().cloned().unwrap_or_default()
                };
                next.config.cloud_download_dir.clone_from(&download);
            }
            next.legacy_config_restored = true;
        }
        let updated = legacy_history.as_ref().map_or_else(Vec::new, |history| {
            Self::restore_legacy_reports(&mut next, &history.tasks)
        });
        let reports = updated
            .iter()
            .filter(|task| !task.report.is_empty())
            .count();
        let mut added = Vec::new();
        if !state.legacy_history_restored
            && let Some(history) = legacy_history
        {
            let mut sources: std::collections::HashSet<_> = state
                .tasks
                .iter()
                .map(|task| watch::key(Path::new(&task.source)))
                .collect();
            let mut ids: std::collections::HashSet<_> =
                state.tasks.iter().map(|task| task.id.clone()).collect();
            for (key, archive) in history.archives {
                next.archives.entry(key).or_insert(archive);
            }
            for mut task in history.tasks {
                let key = watch::key(Path::new(&task.source));
                // 同路径已有任务或已保存成功签名，尊重 Tauri 中已修改或移除的记录。
                if state
                    .processed
                    .get(&key)
                    .is_some_and(|signature| Some(*signature) == task.signature)
                    || !sources.insert(key)
                {
                    continue;
                }
                while !ids.insert(task.id.clone()) {
                    task.id = format!(
                        "rust-{}-{}",
                        task.time,
                        self.sequence.fetch_add(1, Ordering::SeqCst)
                    );
                }
                if task.directory {
                    next.directory_inputs.insert(task.source.clone());
                }
                added.push(task);
            }
            for (key, signature) in history.processed {
                next.processed.entry(key).or_insert(signature);
            }
            next.legacy_history_restored = true;
            next.legacy_archives_imported = true;
        }
        let count = added.len();
        let available = !dirs.is_empty()
            || !archive.is_empty()
            || !download.is_empty()
            || count > 0
            || reports > 0;
        let mut applied = false;
        if apply
            && (next.legacy_history_restored != state.legacy_history_restored
                || next.legacy_config_restored != state.legacy_config_restored
                || !updated.is_empty())
        {
            next.tasks.extend(added.iter().cloned());
            match self.persist_session(&mut state, Some(next)) {
                Ok(()) => {
                    let config = json!(state.config);
                    drop(state);
                    (self.event)(json!({"event":"config","data":config}));
                    for task in added.iter().chain(&updated) {
                        self.emit_task(task);
                    }
                    self.wake.signal();
                    self.log(&format!(
                        "已恢复 WinUI 数据，监控目录 {} 个，处理记录 {count} 条，补回报告 {reports} 条。",
                        dirs.len()
                    ));
                    applied = true;
                }
                Err(error) => errors.push(error),
            }
        }
        json!({"available":available,"applied":applied,"directories":dirs,"archive":archive,"download":download,"history":count,"reports":reports,"errors":errors})
    }

    fn restore_legacy_reports(state: &mut State, imported: &[Task]) -> Vec<Task> {
        let key = |task: &Task| {
            (
                watch::key(Path::new(&task.source)),
                watch::key(Path::new(&task.output)),
                task.time,
            )
        };
        let reports: std::collections::HashMap<_, _> = imported
            .iter()
            .filter(|task| task.state == "succeeded")
            .map(|task| (key(task), task))
            .collect();
        let mut latest = std::collections::HashMap::new();
        for task in state.tasks.iter().filter(|task| !task.output.is_empty()) {
            let output = watch::key(Path::new(&task.output));
            let entry = latest
                .entry(output)
                .or_insert((task.time, Some(task.id.clone())));
            if task.time > entry.0 {
                *entry = (task.time, Some(task.id.clone()));
            } else if task.time == entry.0 && entry.1.as_ref() != Some(&task.id) {
                entry.1 = None;
            }
        }
        let mut updated = Vec::new();
        for task in state
            .tasks
            .iter_mut()
            .filter(|task| task.needs_legacy_report())
        {
            let Some(old) = reports.get(&key(task)) else {
                continue;
            };
            if task.signature != old.signature || task.directory != old.directory {
                continue;
            }
            let is_latest = latest
                .get(&watch::key(Path::new(&task.output)))
                .is_some_and(|(_, id)| id.as_ref() == Some(&task.id));
            if !old.report.is_empty() && (old.legacy_report_info.is_none() || is_latest) {
                task.report.clone_from(&old.report);
                task.report_info.clone_from(&old.report_info);
                task.legacy_report_info.clone_from(&old.legacy_report_info);
                task.report_unavailable.clear();
                task.summary.clear();
            } else {
                let reason = if !is_latest && old.legacy_report_info.is_some() {
                    "同一目录有更新或冲突的处理记录，无法确认原报告。"
                } else {
                    &old.report_unavailable
                };
                if task.report_unavailable == reason && task.report.is_empty() {
                    continue;
                }
                task.report.clear();
                task.smart = None;
                task.summary = "原报告不可用".into();
                task.report_unavailable = reason.into();
            }
            updated.push(task.clone());
        }
        updated
    }

    pub fn has_download_analysis(&self, source: &Path, identity: &ReportInfo) -> bool {
        let state = self.lock_state();
        let key = watch::key(source);
        // FILETIME 与监控签名使用不同纪元，比较同一文件的大小及修改时间。
        if state
            .processed
            .get(&key)
            .is_some_and(|signature| signature.matches_filetime(identity.size, identity.write_time))
        {
            return true;
        }
        let archive = state.archives.get(&key).cloned();
        drop(state);
        archive.is_some_and(|archive| {
            archive.matches_original(source, identity) && archive.checked_destination().is_ok()
        })
    }

    pub fn log_message(&self, message: &str) {
        self.log(message);
    }

    pub fn poll_cleanup(&self) -> bool {
        if self.stopping.load(Ordering::SeqCst) {
            return false;
        }
        {
            let mut state = self.lock_state();
            if state.config.cleanup_enabled && !state.config.watch_dirs.is_empty() {
                state.cleanup_schedule = CleanupSchedule {
                    checking: true,
                    next_check: None,
                };
                (self.event)(json!({"event":"cleanup_schedule","data":state.cleanup_schedule}));
            }
        }
        if let Err(error) = self.cleanup_expired() {
            self.log(&error);
        }
        let mut state = self.lock_state();
        let interval = std::time::Duration::from_secs(900);
        let deadline = Instant::now() + interval;
        // 由清理线程发布其等待截止时间，设置保存无需重排检查。
        state.cleanup_schedule = CleanupSchedule {
            checking: false,
            next_check: Some(now() + interval.as_millis() as u64),
        };
        (self.event)(json!({"event":"cleanup_schedule","data":state.cleanup_schedule}));
        let _guard = self
            .cleanup_ready
            .wait_timeout_while(
                state.into_order(),
                deadline.saturating_duration_since(Instant::now()),
                |_| !self.stopping.load(Ordering::SeqCst),
            )
            .unwrap();
        !self.stopping.load(Ordering::SeqCst)
    }

    pub fn configuration(&self) -> Config {
        self.watch_config()
    }

    pub fn idle(&self) -> bool {
        let Ok(_files) = self.file_operations.try_lock() else {
            return false;
        };
        let Ok(_order) = self.write_order.try_lock() else {
            return false;
        };
        self.state.try_read().is_ok_and(|state| {
            state.transfer_roots.is_empty() && !state.tasks.iter().any(Task::active)
        })
    }

    pub fn release_update(&self) {
        self.updating.store(false, Ordering::SeqCst);
    }

    pub fn download_customer(value: &str) -> Result<&str, String> {
        let name = value.trim();
        if name.is_empty() {
            return Ok(name);
        }
        let stem = name
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        if name.encode_utf16().count() > 48
            || name.contains(['/', '\\', '~'])
            || name.chars().any(char::is_control)
            || matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            || stem
                .strip_prefix("COM")
                .or_else(|| stem.strip_prefix("LPT"))
                .is_some_and(|suffix| {
                    matches!(
                        suffix,
                        "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                })
            || name.eq_ignore_ascii_case("Temp")
            || paths::archive_member(name).is_err()
        {
            return Err("企微名称无法用作文件夹名，请更换名称。".into());
        }
        Ok(name)
    }

    pub fn reserve_transfers(&self, root: &Path) -> Result<Vec<fs::File>, String> {
        let _operation = self
            .file_operations
            .try_lock()
            .map_err(|_| "请等待文件操作结束后再下载。")?;
        let mut state = self.lock_state();
        if self.stopping.load(Ordering::SeqCst) || self.updating.load(Ordering::SeqCst) {
            return Err("程序正在退出或准备更新，请重新打开后重试。".into());
        }
        let monitored = |path: &Path| {
            let key = watch::key(path);
            state
                .config
                .watch_dirs
                .iter()
                .any(|root| watch::key(Path::new(root)) == key)
        };
        // 从监控根固定父目录身份，避免创建子目录或写入时遇到被替换的目录。
        let _parents = file_operations::pin_parents(root)?;
        if !monitored(root) {
            let parent = root
                .parent()
                .filter(|path| monitored(path))
                .ok_or("下载目录已移除，请重新选择。")?;
            let name = root
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("下载子目录无效。")?;
            if Self::download_customer(name)? != name {
                return Err("下载子目录无效。".into());
            }
            if !watch::allowed(parent, root) || analyzer::output_for_scan(root) {
                return Err("企微子目录与监控保留目录冲突，请更换名称。".into());
            }
            match fs::create_dir(root) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(format!("无法创建企微子目录，请检查下载位置：{error}")),
            }
        }
        let pins = file_operations::pin_parents(&root.join("placeholder"))?;
        tempfile::NamedTempFile::new_in(root).map_err(|_| "下载目录无法写入，请检查权限。")?;
        state.transfer_roots.push(root.to_path_buf());
        Ok(pins)
    }

    pub fn reserve_local_transfers(
        &self,
        inputs: &[(PathBuf, ReportInfo)],
    ) -> Result<Vec<fs::File>, String> {
        let _operation = self
            .file_operations
            .try_lock()
            .map_err(|_| "请等待文件操作结束后再解密。")?;
        let mut state = self.lock_state();
        if self.stopping.load(Ordering::SeqCst) || self.updating.load(Ordering::SeqCst) {
            return Err("程序正在退出或准备更新。".into());
        }
        let mut pins = Vec::new();
        let mut roots = Vec::new();
        for (source, expected) in inputs {
            if state.tasks.iter().any(|task| {
                task.active() && file_operations::overlaps(source, Path::new(&task.source))
            }) || state
                .transfer_roots
                .iter()
                .any(|root| file_operations::overlaps(root, source))
                || file_operations::pending_archive(&state, source)
            {
                return Err("原包正在使用，请等待当前任务结束。".into());
            }
            pins.extend(file_operations::pin_parents(source)?);
            let pin = fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(source)
                .map_err(|e| format!("无法打开原日志包：{e}"))?;
            if paths::report_info(source).as_ref() != Ok(expected) {
                return Err("原包已变化，请重新选择。".into());
            }
            pins.push(pin);
            roots.push(source.parent().ok_or("原包目录无效。")?.to_path_buf());
        }
        state.transfer_roots.extend(roots);
        Ok(pins)
    }

    pub fn mobile_input(&self, id: &str) -> Result<PathBuf, String> {
        let state = self.lock_state();
        let task = state
            .tasks
            .iter()
            .find(|task| task.id == id && !task.active() && !task.directory)
            .ok_or("请选择已结束的日志包任务。")?;
        let path = paths::local_path(&task.source)?;
        if task.signature.is_none()
            || Signature::read(&path).ok() != task.signature
            || task
                .source_info
                .as_ref()
                .is_some_and(|expected| paths::report_info(&path).as_ref() != Ok(expected))
        {
            return Err("原包已变化，请重新选择。".into());
        }
        Ok(path)
    }

    pub fn archived_download(&self, source: &Path, identity: &ReportInfo) -> Option<PathBuf> {
        let archive = self.lock_state().archives.get(&watch::key(source)).cloned();
        archive
            .filter(|entry| entry.matches_original(source, identity))
            .and_then(|entry| entry.checked_destination().ok())
    }

    pub fn release_transfers(&self, roots: &[PathBuf]) {
        self.lock_state()
            .transfer_roots
            .retain(|root| !roots.contains(root));
    }

    pub fn reserve_update(&self) -> Result<(), String> {
        let _files = self
            .file_operations
            .try_lock()
            .map_err(|_| "请等待文件操作结束后再安装。")?;
        let state = self.lock_state();
        if self.stopping.load(Ordering::SeqCst)
            || !state.transfer_roots.is_empty()
            || state.tasks.iter().any(Task::active)
        {
            return Err("请等待所有分析任务完成后再安装。".into());
        }
        let reads = self.read_jobs.lock().unwrap();
        if *reads != 0 || self.updating.swap(true, Ordering::SeqCst) {
            return Err("请等待后台文件检查结束后再安装。".into());
        }
        Ok(())
    }

    pub(crate) fn watch_config(&self) -> Config {
        let state = self.state.read().unwrap();
        state.committed_config().clone()
    }
    pub(crate) fn scan_outputs(&self) -> watch::ScanOutputs {
        watch::ScanOutputs::from_tasks(&self.lock_state().tasks)
    }
    pub(crate) fn publish_monitor(&self, next: MonitorStatus) {
        let mut state = self.lock_state();
        if state.monitor == next {
            return;
        }
        let previous = std::mem::replace(&mut state.monitor, next.clone());
        drop(state);
        if previous.enabled != next.enabled {
            self.log(if next.enabled {
                "监控已启用。"
            } else {
                "监控已暂停；已入队、等待写入和待重试任务继续。"
            });
        }
        for folder in &next.folders {
            if previous.folders.iter().find(|p| p.path == folder.path) != Some(folder) {
                if !folder.error.is_empty() {
                    self.log(&folder.error);
                } else if folder.state == "ready" {
                    self.log(&format!(
                        "监控已就绪：{}（{}）",
                        folder.path,
                        if folder.mode == "events" {
                            "原生事件"
                        } else {
                            "兼容轮询"
                        }
                    ));
                }
            }
        }
        (self.event)(json!({"event":"monitor_status","data":next}));
    }
    pub fn scan_now(&self) {
        self.wake.reconcile();
    }
    fn read_job(&self) -> Result<ReadJob<'_>, String> {
        let mut count = self.read_jobs.lock().unwrap();
        if self.stopping.load(Ordering::SeqCst) {
            return Err("程序正在退出，文件扫描已取消。".into());
        }
        if self.updating.load(Ordering::SeqCst) {
            return Err("正在交接更新，文件操作暂不可用。".into());
        }
        *count += 1;
        Ok(ReadJob(self))
    }
    pub fn archive_inputs(&self, inputs: &[String]) -> Result<Vec<String>, String> {
        let _job = self.read_job()?;
        analyzer::archive_inputs(inputs, &self.stopping)
    }
    pub fn enqueue(&self, inputs: &[String]) -> Result<Vec<String>, String> {
        self.enqueue_manual(inputs, inputs.len() > 1)
    }

    fn reanalysis_input(state: &State, task: &Task) -> Result<PathBuf, String> {
        let source = paths::local_path(&task.source)?;
        if task.directory {
            let identity = paths::directory_identity(&source)?;
            let valid = match &task.source_directory_id {
                Some(previous) => *previous == identity,
                // 旧记录没有目录身份，用位于同一目录的原报告佐证归属。
                None => Self::checked_result(task, true).is_ok(),
            };
            if Path::new(&task.output) != source || !valid {
                return Err("原日志目录无法核验，请通过主窗口重新选择。".into());
            }
        } else if let Some(record) = state
            .archives
            .values()
            .find(|entry| entry.matches_destination(&source))
        {
            return record.checked_destination();
        } else {
            if !analyzer::is_archive(&source) || crate::client_zip::is_zip(&source) {
                return Err("原固件日志包不可用，请检查文件。".into());
            }
            let info = paths::report_info(&source)?;
            // 旧记录没有文件 ID 时只接受已登记且一致的成功签名。
            let valid = task.source_info.as_ref().map_or_else(
                || {
                    Signature::read(&source)
                        .ok()
                        .is_some_and(|signature| task.signature == Some(signature))
                },
                |previous| *previous == info,
            );
            if !valid {
                return Err("原日志包已变化，请通过主窗口选择当前文件。".into());
            }
        }
        Ok(source)
    }

    pub fn reanalyze(&self, id: &str) -> Result<bool, String> {
        let mut state = self.lock_state();
        if state.deleting {
            return Err("正在清理文件，请稍后再分析。".into());
        }
        if self.stopping.load(Ordering::SeqCst) || self.updating.load(Ordering::SeqCst) {
            return Err("程序正在退出或更新，请稍后重试。".into());
        }
        let index = state
            .tasks
            .iter()
            .position(|task| task.id == id)
            .ok_or("该任务已移除。")?;
        let original = state.tasks[index].clone();
        if original.active()
            || state
                .tasks
                .iter()
                .any(|task| task.active() && task.source.eq_ignore_ascii_case(&original.source))
        {
            return Ok(false);
        }
        if original.state != "succeeded" || original.client_output_id.is_some() {
            return Err("请选择已经完成的固件日志任务。".into());
        }
        let eligible = Self::reanalysis_input(&state, &original).and_then(|path| {
            if file_operations::pending_archive(&state, &path) {
                Err("原日志正在归档，请归档完成后重试。".into())
            } else {
                Ok(())
            }
        });
        if let Err(error) = eligible {
            state.tasks[index].save_pending = false;
            state.tasks[index].error = error.clone();
            self.emit_task(&state.tasks[index]);
            return Err(error);
        }

        state.reanalysis.insert(id.into(), original.clone());
        let task = &mut state.tasks[index];
        task.state = "waiting".into();
        task.stage = "等待重新分析".into();
        task.save_pending = false;
        task.completion_feedback = true;
        task.error.clear();
        task.elapsed_ms = 0;
        task.attempt = 0;
        task.runs = 0;
        if let Err(error) = self.persist(&mut state) {
            state.reanalysis.remove(id);
            state.tasks[index] = original;
            return Err(error);
        }
        state.queue.push_back(id.into());
        self.emit_task(&state.tasks[index]);
        drop(state);
        self.ready.notify_all();
        Ok(true)
    }

    fn refresh_analysis(
        &self,
        original: &Task,
        cancel: &AtomicBool,
        stage: &dyn Fn(&str),
    ) -> Result<analyzer::Analysis, analyzer::AnalysisError> {
        let source = {
            let state = self.lock_state();
            Self::reanalysis_input(&state, original)?
        };
        let lock_path = if original.directory {
            source.join("report")
        } else {
            source.clone()
        };
        let _input_parents = file_operations::pin_parents(&lock_path)?;
        // 读取原包时拒绝共享写入和删除，避免分析过程中同路径换包。
        let _source_file = if original.directory {
            None
        } else {
            Some(
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(FILE_SHARE_READ)
                    .open(&source)
                    .map_err(|_| "原日志包正在写入或已无法访问，请稍后重试。")?,
            )
        };
        {
            let state = self.lock_state();
            Self::reanalysis_input(&state, original)?;
        }
        let output = Path::new(&original.output);
        let reuse = Self::checked_result(original, true).ok().map(|_| output);
        // 报告发布期间锁住已核验目录的父链，链接与被替换的目标会在入口被拒绝。
        let _output_parents = reuse
            .map(|directory| file_operations::pin_parents(&directory.join(analyzer::REPORT_PATH)))
            .transpose()?;
        if reuse.is_some() {
            Self::checked_result(original, true)?;
        }
        analyzer::analyze_output(&source, cancel, stage, Some(&original.id), reuse)
    }

    fn complete_reanalysis(
        &self,
        id: &str,
        result: Result<analyzer::Analysis, analyzer::AnalysisError>,
        timed_out: bool,
    ) {
        let mut replacement = None;
        let result = result.and_then(|mut analysis| {
            let report = paths::report_info(&analysis.report)?;
            replacement = analysis.replacement.take();
            Ok((analysis, report))
        });
        let mut state = self.lock_state();
        let Some(previous) = state.reanalysis.remove(id) else {
            return;
        };
        let index = state.tasks.iter().position(|task| task.id == id).unwrap();
        let mut saved = previous.clone();
        saved.save_pending = false;
        let mut published = None;
        let stopped = self.stopping.load(Ordering::SeqCst);
        match result {
            result if stopped || timed_out => {
                published = result
                    .ok()
                    .map(|(analysis, report)| (analysis.report, report));
                saved.error = if timed_out {
                    "重新分析超时，已恢复原记录。"
                } else {
                    "重新分析已取消，已恢复原记录。"
                }
                .into();
            }
            Ok((analysis, report)) => {
                saved.report = analysis.report.to_string_lossy().into_owned();
                saved.capture = analysis.capture;
                saved.output = analysis.output.to_string_lossy().into_owned();
                saved.report_info = Some(report.clone());
                saved.legacy_report_info = None;
                saved.report_unavailable.clear();
                saved.serial = analysis.serial;
                saved.serial_conflict = analysis.serial_conflict;
                saved.smart = analysis.smart.map(Arc::new);
                saved.log_type = "固件".into();
                saved.summary = format!(
                    "扫描 {} 个规则来源文件，命中 {} 条记录。",
                    analysis.files, analysis.issues
                );
                saved.elapsed_ms = state.tasks[index].elapsed_ms;
                saved.runs = state.tasks[index].runs;
                saved.time = now();
                saved.extracted_at = (!saved.directory).then_some(saved.time);
                saved.historical = false;
                saved.suppress_auto_open = false;
                saved.completion_feedback = true;
                saved.error.clear();
                saved.source_incomplete = false;
                published = Some((analysis.report, report));
            }
            Err(error) => {
                saved.source_incomplete |= matches!(error, analyzer::AnalysisError::Incomplete(_));
                saved.error = format!("重新分析失败：{error}");
            }
        }
        state.tasks[index] = saved;
        if let Err(error) = self.persist(&mut state) {
            state.tasks[index] = previous;
            state.tasks[index].save_pending = false;
            state.tasks[index].error = format!("重新分析结果未保存：{error}");
        }
        if let Some(replacement) = replacement {
            let task = &mut state.tasks[index];
            if task.error.is_empty() {
                replacement.commit();
            } else if let Err(error) = replacement.rollback() {
                task.error.push_str(&format!(" {error}"));
            }
        } else if let Some((path, info)) = published
            && !state.tasks[index].error.is_empty()
            && let Ok(_parents) = file_operations::pin_parents(&path)
            && paths::report_info(&path).as_ref() == Ok(&info)
        {
            let _ = fs::remove_file(path);
        }
        self.emit_task(&state.tasks[index]);
        drop(state);
        self.wake.signal();
    }

    pub fn register_mobile_result(&self, result: MobileResult) -> Result<(), String> {
        let MobileResult {
            task_id,
            source,
            archive,
            output,
            output_identity,
            serial,
            log_type,
            customer,
        } = result;
        let parent = source.parent().ok_or("原包目录无效。")?;
        let mut state = self.lock_state();
        if !state.transfer_roots.iter().any(|root| root == parent)
            || archive.parent() != Some(parent)
            || output.parent() != Some(parent)
            || !crate::client_zip::is_zip(&archive)
            || paths::directory_identity(&output)? != output_identity
        {
            return Err("解密产物已变化，请核对文件后重试登记。".into());
        }
        let archive_info = paths::report_info(&archive)?;
        let source = source.to_string_lossy().into_owned();
        let signature =
            Signature::read(Path::new(&source)).map_err(|_| "原包已不可用，请检查文件。")?;
        if state.tasks.iter().any(|task| {
            task.source.eq_ignore_ascii_case(&source)
                && task.signature == Some(signature)
                && !task.output.is_empty()
                && task.client_output_id.as_ref() == Some(&output_identity)
        }) {
            return Ok(());
        }
        let time = now();
        let existing = task_id.as_ref().and_then(|id| {
            state.tasks.iter().position(|task| {
                task.id == *id
                    && !task.active()
                    && task.signature == Some(signature)
                    && task.source.eq_ignore_ascii_case(&source)
                    && task.output.is_empty()
            })
        });
        let source_info = paths::report_info(Path::new(&source))?;
        let task = Task {
            save_pending: false,
            capture: None,
            smart: None,
            serial_conflict: false,
            id: existing
                .map(|index| state.tasks[index].id.clone())
                .unwrap_or_else(|| {
                    format!(
                        "rust-{time}-{}",
                        self.sequence.fetch_add(1, Ordering::SeqCst)
                    )
                }),
            source,
            serial,
            log_type,
            customer,
            output: output.to_string_lossy().into_owned(),
            report: String::new(),
            state: "succeeded".into(),
            stage: "已解密".into(),
            error: String::new(),
            summary: "已解密".into(),
            time,
            extracted_at: Some(time),
            elapsed_ms: 0,
            historical: false,
            report_info: None,
            legacy_report_info: None,
            report_unavailable: String::new(),
            source_info: Some(source_info),
            source_incomplete: false,
            source_directory_id: None,
            client_output_id: Some(output_identity),
            client_archive: Some((archive, archive_info)),
            suppress_auto_open: true,
            signature: Some(signature),
            directory: false,
            attempt: 0,
            runs: 0,
            waiting_retry: false,
            completion_feedback: false,
        };
        let previous =
            existing.map(|index| std::mem::replace(&mut state.tasks[index], task.clone()));
        if existing.is_none() {
            state.tasks.push(task.clone());
        }
        if let Err(error) = self.persist(&mut state) {
            if let Some((index, previous)) = existing.zip(previous) {
                state.tasks[index] = previous;
            } else {
                state.tasks.pop();
            }
            return Err(error);
        }
        self.emit_task(&task);
        Ok(())
    }

    pub fn enqueue_download(
        &self,
        input: &str,
        suppress: bool,
        customer: &str,
    ) -> Result<Vec<String>, String> {
        let path = paths::local_path(input)?;
        if !path.is_file() || !analyzer::is_archive(&path) {
            return Err("下载文件不符合队列格式，请检查原包。".into());
        }
        let signature = Signature::read(&path).map_err(|e| format!("无法读取下载文件信息：{e}"))?;
        let identity = paths::report_info(&path)?;
        self.accept_checked(
            vec![(path, Some(signature))],
            true,
            false,
            suppress,
            None,
            Some((customer, &identity)),
        )
    }

    pub fn enqueue_background(&self, inputs: &[String]) -> Result<Vec<String>, String> {
        self.enqueue_manual(inputs, true)
    }

    fn enqueue_manual(&self, inputs: &[String], suppress: bool) -> Result<Vec<String>, String> {
        if self.stopping.load(Ordering::SeqCst) {
            return Err("程序正在退出，请稍后重新打开。".into());
        }
        if inputs.is_empty() {
            return Err("请至少选择一个日志包或日志目录。".into());
        }
        // 整批验证后才入队，无效输入不会悄悄提交部分任务。
        let paths: Vec<PathBuf> = inputs
            .iter()
            .map(|p| paths::local_path(p))
            .collect::<Result<_, _>>()?;
        for path in &paths {
            if !path.is_dir() && !analyzer::is_archive(path) {
                return Err("请选择 TGZ、TAR.GZ、ZIP 或日志目录。".into());
            }
        }
        self.enqueue_paths(paths, false, false, suppress)
    }
    fn enqueue_paths(
        &self,
        paths: Vec<PathBuf>,
        new_only: bool,
        stable: bool,
        suppress: bool,
    ) -> Result<Vec<String>, String> {
        let inputs: Vec<_> = paths
            .into_iter()
            .map(|path| {
                let signature = if path.is_dir() {
                    None
                } else {
                    Some(Signature::read(&path).map_err(|e| format!("无法读取源包信息：{e}"))?)
                };
                Ok((path, signature))
            })
            .collect::<Result<_, String>>()?;
        self.accept(inputs, new_only, stable, suppress)
    }
    fn accept(
        &self,
        inputs: Vec<(PathBuf, Option<Signature>)>,
        new_only: bool,
        stable: bool,
        suppress: bool,
    ) -> Result<Vec<String>, String> {
        self.accept_checked(inputs, new_only, stable, suppress, None, None)
    }
    fn accept_checked(
        &self,
        inputs: Vec<(PathBuf, Option<Signature>)>,
        new_only: bool,
        stable: bool,
        suppress: bool,
        root: Option<&str>,
        download: Option<(&str, &ReportInfo)>,
    ) -> Result<Vec<String>, String> {
        let mut state = self.lock_state();
        while state.deleting && !self.stopping.load(Ordering::SeqCst) {
            state = self.wait_ready(state);
        }
        if self.stopping.load(Ordering::SeqCst) {
            return Err("程序正在退出，未接收任务。".into());
        }
        if self.updating.load(Ordering::SeqCst) {
            return Err("程序正在交接更新，请更新后重试。".into());
        }
        if root.is_some_and(|root| {
            !state
                .config
                .watch_dirs
                .iter()
                .any(|p| p.eq_ignore_ascii_case(root))
        }) {
            return Err("监控目录已移除，请重新扫描。".into());
        }
        let original_len = state.tasks.len();
        let queue_len = state.queue.len();
        let old_directories = state.directory_inputs.clone();
        let mut added = Vec::new();
        let mut attributed = Vec::new();
        for (path, signature) in inputs {
            let source = path.to_string_lossy().into_owned();
            if let Some((customer, identity)) = download
                && let Some((index, task)) =
                    state.tasks.iter_mut().enumerate().rev().find(|(_, task)| {
                        task.source.eq_ignore_ascii_case(&source)
                            && (task.active() || task.state == "succeeded")
                            && task.signature == signature
                            && task
                                .source_info
                                .as_ref()
                                .is_none_or(|previous| previous == identity)
                    })
            {
                // 监控可能先接收同一个下载文件。在队列锁内补齐归属，保留原任务 ID。
                if task.customer.is_empty() && !customer.is_empty() {
                    attributed.push(index);
                    task.customer = customer.into();
                }
                continue;
            }
            if state
                .tasks
                .iter()
                .any(|t| t.source.eq_ignore_ascii_case(&source) && t.active())
                || file_operations::pending_archive(&state, &path)
                || new_only && signature.is_some_and(|sig| Self::successful(&state, &source, sig))
            {
                continue;
            }
            let id = format!(
                "rust-{}-{}",
                now(),
                self.sequence.fetch_add(1, Ordering::SeqCst)
            );
            let task = Task {
                save_pending: false,
                capture: None,
                smart: None,
                serial_conflict: false,
                id: id.clone(),
                source,
                serial: String::new(),
                log_type: String::new(),
                customer: download.map_or("", |(customer, _)| customer).into(),
                output: String::new(),
                report: String::new(),
                state: if stable { "deferred" } else { "waiting" }.into(),
                stage: if stable {
                    "等待文件写入"
                } else {
                    "等待分析"
                }
                .into(),
                error: String::new(),
                summary: String::new(),
                time: now(),
                elapsed_ms: 0,
                historical: false,
                report_info: None,
                legacy_report_info: None,
                report_unavailable: String::new(),
                source_info: download.map(|(_, identity)| identity.clone()).or_else(|| {
                    let signature = signature?;
                    paths::report_info(&path)
                        .ok()
                        .filter(|info| signature.matches_filetime(info.size, info.write_time))
                }),
                source_incomplete: false,
                source_directory_id: None,
                client_output_id: None,
                client_archive: None,
                extracted_at: None,
                suppress_auto_open: suppress,
                directory: signature.is_none(),
                signature,
                attempt: 0,
                runs: 0,
                waiting_retry: false,
                completion_feedback: !new_only || root.is_some() || download.is_some(),
            };
            if task.directory {
                state.directory_inputs.insert(task.source.clone());
            }
            state.tasks.push(task.clone());
            if stable {
                state.pending.insert(
                    id,
                    Deadline {
                        at: Instant::now() + self.timings.stability(&path),
                        kind: WaitKind::Stable,
                    },
                );
            } else {
                state.queue.push_back(id);
            }
            added.push(task);
        }
        if added.is_empty() && attributed.is_empty() {
            return Ok(Vec::new());
        }
        if let Err(error) = self.persist(&mut state) {
            state.tasks.truncate(original_len);
            for index in attributed {
                state.tasks[index].customer.clear();
            }
            state.directory_inputs = old_directories;
            state.queue.truncate(queue_len);
            for task in &added {
                state.pending.remove(&task.id);
            }
            return Err(error);
        }
        for task in &added {
            self.emit_task(task);
        }
        for index in attributed {
            self.emit_task(&state.tasks[index]);
        }
        drop(state);
        self.ready.notify_all();
        self.wake.signal();
        Ok(added.iter().map(|t| t.id.clone()).collect())
    }
    fn successful(state: &State, path: &str, sig: Signature) -> bool {
        state
            .processed
            .get(&watch::key(Path::new(path)))
            .is_some_and(|old| old.size == sig.size && (old.mtime_ns == 0 || *old == sig))
    }
    pub(crate) fn observed(&self, path: &Path, signature: Signature) -> Result<(), String> {
        self.accept(
            vec![(path.to_path_buf(), Some(signature))],
            true,
            false,
            false,
        )
        .map(|_| ())
    }
    pub(crate) fn refresh_deferred(&self, path: &Path, signature: Signature) -> bool {
        let mut state = self.lock_state();
        if state.pending.is_empty() {
            return false;
        }
        let Some(index) = state.tasks.iter().position(|t| {
            t.source.eq_ignore_ascii_case(&path.to_string_lossy()) && t.state == "deferred"
        }) else {
            return false;
        };
        let task = &mut state.tasks[index];
        if task.signature != Some(signature) {
            task.source_info = None;
            task.source_incomplete = false;
            task.signature = Some(signature);
            task.attempt = 0;
            let id = task.id.clone();
            state.pending.insert(
                id,
                Deadline {
                    at: Instant::now() + self.timings.stability(path),
                    kind: WaitKind::Stable,
                },
            );
        }
        true
    }
    fn folder_scan(
        &self,
        root: &str,
        request: u64,
        cancel: bool,
    ) -> Result<FolderScan<'_>, String> {
        if request == 0 || request > (u64::MAX - 1) / 2 {
            return Err("扫描请求无效。".into());
        }
        let state = self.lock_state();
        let root = state
            .config
            .watch_dirs
            .iter()
            .find(|p| p.eq_ignore_ascii_case(root))
            .ok_or("监控目录已移除。")?;
        let generation = self
            .folder_scans
            .lock()
            .unwrap()
            .entry(root.clone())
            .or_default()
            .clone();
        generation.fetch_max(request * 2 + u64::from(cancel), Ordering::AcqRel);
        Ok(FolderScan {
            engine: self,
            request,
            generation,
        })
    }

    pub fn cancel_folder_scan(&self, root: &str, request: u64) {
        // 核对候选可能持有状态锁；正在运行的任务必须能直接取消。
        if let Some(token) = self.folder_scans.lock().unwrap().get(root) {
            token.fetch_max(
                request.saturating_mul(2).saturating_add(1),
                Ordering::Release,
            );
            return;
        }
        let _ = self.folder_scan(root, request, true);
    }

    pub fn scan_candidates(&self, root: &str) -> Result<Value, String> {
        self.scan_candidates_for(root, self.sequence.fetch_add(1, Ordering::SeqCst) + 1)
    }

    pub fn scan_candidates_for(&self, root: &str, request: u64) -> Result<Value, String> {
        let _job = self.read_job()?;
        let scan = self.folder_scan(root, request, false)?;
        let root = self.scan_root(root)?;
        let paths = analyzer::discover_archives(
            &[root.to_string_lossy().into_owned()],
            Some(&self.scan_outputs()),
            &|| scan.check(),
        )?;
        scan.verifying()?;
        let mut files = Vec::new();
        for path in paths {
            scan.check()?;
            let path = paths::local_path(&path)?;
            let sig = Signature::read(&path).map_err(|e| format!("文件已变化，请重新扫描：{e}"))?;
            files.push((path.to_string_lossy().into_owned(), sig));
        }
        let found = files.len();
        let state = self.lock_state();
        let active: std::collections::HashSet<_> = state
            .tasks
            .iter()
            .filter(|t| t.active())
            .map(|t| t.source.to_ascii_lowercase())
            .collect();
        files.retain(|(path, sig)| {
            !Self::successful(&state, path, *sig) && !active.contains(&path.to_ascii_lowercase())
        });
        drop(state);
        scan.check()?;
        files.sort_by(|a, b| b.1.mtime_ns.cmp(&a.1.mtime_ns).then_with(|| a.0.cmp(&b.0)));
        scan.check()?;
        Ok(
            json!({"found":found,"skipped":found-files.len(),"candidates":files.into_iter().map(|(path,sig)| json!({"path":path,"size":sig.size,"mtime_ns":sig.mtime_ns})).collect::<Vec<_>>()}),
        )
    }
    fn scan_root(&self, root: &str) -> Result<PathBuf, String> {
        if self.stopping.load(Ordering::SeqCst) {
            return Err("程序正在退出，扫描已取消。".into());
        }
        if !self
            .lock_state()
            .config
            .watch_dirs
            .iter()
            .any(|p| p.eq_ignore_ascii_case(root))
        {
            return Err("该目录已不在监控清单，请重新打开目录管理。".into());
        }
        let root = paths::local_path(root)?;
        if !root.is_dir() {
            return Err("监控路径已变化，请重新选择文件夹。".into());
        }
        Ok(root)
    }
    pub fn enqueue_selected(&self, root: &str, inputs: &[String]) -> Result<Value, String> {
        let _job = self.read_job()?;
        let root = self.scan_root(root)?;
        if inputs.is_empty() {
            return Err("请先选择需要分析的日志包。".into());
        }
        let mut seen = std::collections::HashSet::new();
        let mut outputs = self.scan_outputs();
        let mut paths = Vec::new();
        for input in inputs {
            if self.stopping.load(Ordering::SeqCst) {
                return Err("程序正在退出，未提交所选日志包。".into());
            }
            if !watch::file_in_scope(&root, Path::new(input)) {
                return Err("所选日志包不在可扫描范围内，请重新扫描。".into());
            }
            let path = paths::local_path(input)?;
            if !outputs.allowed(&root, &path) || !path.is_file() || !analyzer::log_archive(&path) {
                return Err("所选日志包不在可扫描范围内，请重新扫描。".into());
            }
            if seen.insert(path.clone()) {
                paths.push(path);
            }
        }
        // 扫描后可能被移除；准入锁下再次核对目录，不能提交迟到的清单。
        let found = paths.len();
        let normalized = root.to_string_lossy();
        let inputs: Vec<_> = paths
            .into_iter()
            .map(|p| {
                Signature::read(&p)
                    .map(|sig| (p, Some(sig)))
                    .map_err(|e| format!("日志包已变化，请重新扫描：{e}"))
            })
            .collect::<Result<_, _>>()?;
        let ids = self.accept_checked(inputs, true, true, found > 1, Some(&normalized), None)?;
        Ok(json!({"found":found,"queued":ids.len(),"skipped":found-ids.len()}))
    }
    fn update(&self, id: &str, action: impl FnOnce(&mut Task), persist: bool) {
        let mut state = self.lock_state();
        let Some(task) = state.tasks.iter_mut().find(|t| t.id == id) else {
            return;
        };
        action(task);
        let task = task.clone();
        if persist && let Err(e) = self.persist(&mut state) {
            self.log(&e);
        }
        self.emit_task(&task);
        drop(state);
    }
    pub fn prioritize(&self, id: &str) -> Result<(), String> {
        let mut state = self.lock_state();
        let index = state
            .queue
            .iter()
            .position(|entry| entry == id)
            .ok_or("任务已离开等待队列，请查看当前进度。")?;
        let entry = state.queue.remove(index).unwrap();
        state.queue.push_front(entry);
        self.ready.notify_all();
        Ok(())
    }

    // 在同一把锁内检查限额、挑选最早可运行的任务并登记取消位。调低限额只影响下一次领取。
    fn claim(state: &mut State) -> Option<(Task, Arc<AtomicBool>)> {
        if state.running.len() >= state.config.analysis_limit || state.deleting {
            return None;
        }
        for (index, id) in state.queue.iter().enumerate() {
            let task = state.tasks.iter().find(|task| task.id == *id)?;
            let analysis = ActiveAnalysis::for_task(task);
            if state
                .running
                .values()
                .any(|active| active.conflicts(&analysis))
                || state.photo_inputs.iter().any(|input| {
                    analysis
                        .paths
                        .iter()
                        .any(|path| file_operations::overlaps(path, input))
                })
            {
                continue;
            }
            let cancel = analysis.cancel.clone();
            state.running.insert(id.clone(), analysis);
            state.queue.remove(index);
            return Some((task.clone(), cancel));
        }
        None
    }

    fn run(&self) {
        loop {
            let mut state = self.lock_state();
            let (task, cancel) = loop {
                if self.stopping.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(job) = Self::claim(&mut state) {
                    break job;
                }
                state = self.wait_ready(state);
            };
            let id = task.id.clone();
            let _run = WorkerRun(self, &id);
            let reanalysis = state.reanalysis.get(&id).cloned();
            drop(state);
            if reanalysis.is_none() && !task.directory && !self.check_source(&task) {
                continue;
            }
            // 必须先保存运行态再开始写输出；保存失败不能产生无法追踪的工作。
            let mut state = self.lock_state();
            let index = state.tasks.iter().position(|t| t.id == id).unwrap();
            let current = &mut state.tasks[index];
            current.state = "running".into();
            current.stage = "正在分析".into();
            current.error.clear();
            current.waiting_retry = false;
            current.runs += 1;
            if reanalysis.is_none() {
                state.processed.remove(&watch::key(Path::new(&task.source)));
            }
            if let Err(error) = self.persist(&mut state) {
                drop(state);
                if reanalysis.is_some() {
                    self.complete_reanalysis(&id, Err(error.into()), false);
                    continue;
                }
                self.update(
                    &id,
                    |t| {
                        t.state = "failed".into();
                        t.error = error;
                        t.stage.clear();
                    },
                    false,
                );
                continue;
            }
            self.emit_task(&state.tasks[index]);
            drop(state);
            let started = Instant::now();
            self.log(&format!(
                "开始本地 Rust 日志扫描与结构化诊断（第 {} 次处理）。",
                task.runs + 1
            ));
            if self.stopping.load(Ordering::SeqCst) {
                cancel.store(true, Ordering::SeqCst);
            }
            let timed_out = AtomicBool::new(false);
            // 超时只置取消位；分析仍在当前 worker 同步退出，绝不遗留后台写入。
            let source_info = (!task.directory)
                .then(|| paths::report_info(Path::new(&task.source)).ok())
                .flatten();
            let source_directory_id = task
                .directory
                .then(|| paths::directory_identity(Path::new(&task.source)).ok())
                .flatten();
            // 一次处理的阶段耗时独立记录；列表仍累计实际处理时间，不计排队和重试间隔。
            let timings = std::cell::RefCell::new(Vec::new());
            let result = thread::scope(|scope| {
                let (done, wait) = mpsc::channel();
                let timeout_cancel = &cancel;
                let expired = &timed_out;
                scope.spawn(move || {
                    if wait.recv_timeout(self.timings.timeout).is_err() {
                        expired.store(true, Ordering::SeqCst);
                        timeout_cancel.store(true, Ordering::SeqCst);
                    }
                });
                let stage = |stage: &str| {
                    // 轮转日志的警告也走此回调。完整内容写入运行日志，任务和气泡继续显示当前阶段。
                    if !stage.starts_with("正在") {
                        self.log(stage);
                        return;
                    }
                    let elapsed = started.elapsed().as_millis() as u64;
                    timings.borrow_mut().push((stage.to_owned(), elapsed));
                    self.update(
                        &id,
                        |t| {
                            t.stage = stage.into();
                            t.elapsed_ms = task.elapsed_ms + elapsed;
                        },
                        false,
                    );
                    self.log(stage);
                };
                let result = if let Some(original) = &reanalysis {
                    self.refresh_analysis(original, &cancel, &stage)
                } else {
                    (self.analyze)(Path::new(&task.source), &cancel, &stage, Some(&task.id))
                };
                let _ = done.send(());
                result
            });
            let elapsed = started.elapsed().as_millis() as u64;
            let timings = timings.into_inner();
            let stages: Vec<_> = timings
                .iter()
                .zip(
                    timings
                        .iter()
                        .skip(1)
                        .map(|(_, start)| *start)
                        .chain([elapsed]),
                )
                .map(|((stage, start), end)| format!("{stage} {} 毫秒", end - start))
                .collect();
            let details = if stages.is_empty() {
                String::new()
            } else {
                format!("（{}）", stages.join("；"))
            };
            self.log(&format!(
                "第 {} 次处理耗时 {elapsed} 毫秒{details}。",
                task.runs + 1
            ));
            self.update(&id, |t| t.elapsed_ms = task.elapsed_ms + elapsed, false);
            if reanalysis.is_none()
                && !self.stopping.load(Ordering::SeqCst)
                && !task.directory
                && !self.check_source(&task)
            {
                continue;
            }
            let expired = timed_out.load(Ordering::SeqCst);
            let result = if expired && reanalysis.is_none() {
                Err(analyzer::AnalysisError::Failed(
                    "分析超过 30 分钟，已取消并等待文件写入结束，请检查日志包或磁盘状态。".into(),
                ))
            } else {
                result
            };
            let source_info = source_info
                .filter(|info| paths::report_info(Path::new(&task.source)).as_ref() == Ok(info));
            if reanalysis.is_some() {
                self.complete_reanalysis(&id, result, expired);
            } else {
                let directory_id = source_directory_id.filter(|info| {
                    paths::directory_identity(Path::new(&task.source)).as_ref() == Ok(info)
                });
                // 已完成发布的结果仍然登记。用户取消导致的中止不触发坏包提醒或自动重试。
                let cancelled = !expired && cancel.load(Ordering::SeqCst) && result.is_err();
                self.complete(&task, result, source_info, directory_id, cancelled);
            }
            self.log("本次任务已结束。");
        }
    }
    // 所有分析线程都已返回后才能统一恢复未完成记录，避免覆盖仍在发布的报告。
    fn interrupt_remaining(&self) {
        let mut state = self.lock_state();
        let mut reanalysis = std::mem::take(&mut state.reanalysis);
        let mut changed = !reanalysis.is_empty() || self.retry_save.load(Ordering::Relaxed);
        for task in &mut state.tasks {
            if task.save_pending {
                changed = true;
                task.save_pending = false;
                task.error.clear();
            }
            if let Some(previous) = reanalysis.remove(&task.id) {
                *task = previous;
                task.error = "重新分析已取消，已恢复原记录。".into();
            }
            if task.active() {
                changed = true;
                task.state = "interrupted".into();
                task.waiting_retry = false;
                task.stage.clear();
                task.error = "退出时取消了等待任务，请手动重试。".into();
            }
        }
        state.queue.clear();
        state.pending.clear();
        if changed && let Err(e) = self.persist(&mut state) {
            self.log(&e);
        }
    }
    fn check_source(&self, task: &Task) -> bool {
        let path = Path::new(&task.source);
        match watch::probe(path) {
            watch::Probe::Ready(signature) => {
                if task.signature != Some(signature) || !watch_windows::readable(path) {
                    self.defer_file(&task.id, Some(signature));
                    return false;
                }
                true
            }
            watch::Probe::Blocked => {
                self.defer_file(&task.id, task.signature);
                false
            }
            watch::Probe::Invalid(error) => {
                self.log(&error);
                self.update(
                    &task.id,
                    |t| {
                        t.state = "failed".into();
                        t.error = error;
                        t.stage.clear();
                    },
                    true,
                );
                false
            }
        }
    }
    fn defer_file(&self, id: &str, signature: Option<Signature>) {
        let mut state = self.lock_state();
        let Some(task) = state.tasks.iter_mut().find(|t| t.id == id) else {
            return;
        };
        if task.signature != signature {
            task.source_info = None;
            task.source_incomplete = false;
        }
        task.signature = signature;
        task.attempt = 0;
        task.state = "deferred".into();
        task.stage = "等待文件写入".into();
        task.error.clear();
        task.waiting_retry = false;
        let task = task.clone();
        state.pending.insert(
            id.into(),
            Deadline {
                at: Instant::now() + self.timings.stability(Path::new(&task.source)),
                kind: WaitKind::Stable,
            },
        );
        if let Err(error) = self.persist(&mut state) {
            self.log(&error);
        }
        self.emit_task(&task);
        drop(state);
        self.wake.signal();
    }
    fn complete(
        &self,
        original: &Task,
        result: Result<analyzer::Analysis, analyzer::AnalysisError>,
        source_info: Option<ReportInfo>,
        source_directory_id: Option<String>,
        cancelled: bool,
    ) {
        let bad_archive = matches!(result, Err(analyzer::AnalysisError::Incomplete(_)));
        let mut replacement = None;
        let result = result.and_then(|mut result| {
            let (report, client) = if result.report.as_os_str().is_empty() {
                (None, Some(paths::directory_identity(&result.output)?))
            } else {
                (Some(paths::report_info(&result.report)?), None)
            };
            replacement = result.replacement.take();
            Ok((result, report, client))
        });
        // 无报告只表示 ZIP 已解压；只有确认是桌面端日志才标为 PC。
        let pc_log = result.as_ref().is_ok_and(|(_, _, client)| client.is_some())
            && crate::client_zip::desktop_log(Path::new(&original.source));
        let mut state = self.lock_state();
        let id = original.id.as_str();
        let task = state.tasks.iter_mut().find(|t| t.id == id).unwrap();
        task.stage.clear();
        task.waiting_retry = false;
        if self.stopping.load(Ordering::SeqCst) || cancelled {
            task.state = "interrupted".into();
            task.error = "分析已停止，内部工作已结束，可手动重试。".into();
        } else {
            match result {
                Ok((result, info, client)) => {
                    task.capture = result.capture;
                    task.output = result.output.to_string_lossy().into_owned();
                    task.report = result.report.to_string_lossy().into_owned();
                    task.report_info = info;
                    task.legacy_report_info = None;
                    task.report_unavailable.clear();
                    task.source_info = source_info;
                    task.source_incomplete = false;
                    task.source_directory_id = source_directory_id;
                    task.client_output_id = client;
                    task.extracted_at = (!task.directory).then(now);
                    task.serial = result.serial;
                    task.serial_conflict = result.serial_conflict;
                    task.smart = result.smart.map(Arc::new);
                    task.log_type = if pc_log {
                        "PC"
                    } else if task.client_output_id.is_some() {
                        ""
                    } else {
                        "固件"
                    }
                    .into();
                    task.state = "succeeded".into();
                    task.error.clear();
                    task.summary = if task.client_output_id.is_some() {
                        format!("已解压 {} 个条目。", result.files)
                    } else {
                        format!(
                            "扫描 {} 个规则来源文件，命中 {} 条记录；诊断覆盖范围及采集缺失见报告。",
                            result.files, result.issues
                        )
                    };
                }
                Err(error) => {
                    task.state = "failed".into();
                    task.source_incomplete |= bad_archive;
                    task.error = error.to_string();
                    if !matches!(error, analyzer::AnalysisError::Incomplete(_)) && task.attempt < 3
                    {
                        task.attempt += 1;
                        task.waiting_retry = true;
                        task.stage = format!("60 秒后自动重试（{}/3）", task.attempt);
                    }
                }
            }
        }
        let mut task = task.clone();
        if task.waiting_retry {
            state.pending.insert(
                id.into(),
                Deadline {
                    at: Instant::now() + self.timings.retry,
                    kind: WaitKind::Retry,
                },
            );
        }
        if task.state == "succeeded"
            && let Some(signature) = task.signature
        {
            state
                .processed
                .insert(watch::key(Path::new(&task.source)), signature);
        }
        let saved = self.persist(&mut state);
        if let Some(replacement) = replacement {
            if saved.is_ok() && task.state == "succeeded" {
                replacement.commit();
            } else {
                let restored = replacement.rollback();
                task.report.clear();
                task.smart = None;
                task.report_info = None;
                if let Err(error) = &saved {
                    task.state = "failed".into();
                    task.error = error.clone();
                    state.processed.remove(&watch::key(Path::new(&task.source)));
                }
                if let Err(error) = restored {
                    task.error.push_str(&format!(" {error}"));
                }
                *state.tasks.iter_mut().find(|entry| entry.id == id).unwrap() = task.clone();
            }
        }
        if let Err(error) = saved {
            task.completion_feedback = false;
            if task.state == "succeeded" {
                // 独立发布的结果仍归本次任务所有。保留打开入口并在退出时重试保存；
                // 同名覆盖失败则已在上方回滚，不把旧报告登记为本次结果。
                task.save_pending = true;
                task.error = format!(
                    "结果记录未保存，文件已保留。请检查数据目录权限，退出时将重试保存。{error}"
                );
                *state.tasks.iter_mut().find(|entry| entry.id == id).unwrap() = task.clone();
            }
            self.log(&error);
        }
        drop(state);
        if bad_archive && task.state == "failed" {
            (self.event)(json!({"event":"bad_archive","data":task}));
        }
        self.emit_task(&task);
        if !task.error.is_empty() {
            self.log(&format!(
                "{}：{} {}",
                Path::new(&task.source)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy(),
                task.stage,
                task.error
            ));
        }
        self.wake.signal();
    }
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.lock_state().pending.values().map(|d| d.at).min()
    }
    pub(crate) fn check_pending(&self) {
        let due: Vec<_> = {
            let state = self.lock_state();
            let now = Instant::now();
            if !state.pending.values().any(|deadline| deadline.at <= now) {
                return;
            }
            state
                .tasks
                .iter()
                .filter_map(|t| {
                    state
                        .pending
                        .get(&t.id)
                        .filter(|d| d.at <= now)
                        .map(|d| (t.clone(), *d))
                })
                .collect()
        };
        for (task, deadline) in due {
            if self.stopping.load(Ordering::SeqCst) {
                return;
            }
            if deadline.kind == WaitKind::Stable {
                match watch::probe(Path::new(&task.source)) {
                    watch::Probe::Ready(signature) if task.signature != Some(signature) => {
                        self.defer_file(&task.id, Some(signature));
                        continue;
                    }
                    watch::Probe::Invalid(error) => {
                        self.log(&error);
                        self.lock_state().pending.remove(&task.id);
                        self.update(
                            &task.id,
                            |t| {
                                t.state = "failed".into();
                                t.stage.clear();
                                t.error = error;
                            },
                            true,
                        );
                        continue;
                    }
                    probe => {
                        if matches!(probe, watch::Probe::Blocked)
                            || !watch_windows::readable(Path::new(&task.source))
                        {
                            let mut state = self.lock_state();
                            if state.pending.get(&task.id) == Some(&deadline) {
                                state.pending.insert(
                                    task.id.clone(),
                                    Deadline {
                                        at: Instant::now() + self.timings.readable_retry,
                                        ..deadline
                                    },
                                );
                            }
                            continue;
                        }
                    }
                }
            }
            let mut state = self.lock_state();
            if state.pending.get(&task.id) != Some(&deadline) {
                continue;
            }
            state.pending.remove(&task.id);
            let current = state.tasks.iter_mut().find(|t| t.id == task.id).unwrap();
            if deadline.kind == WaitKind::Stable
                && current.source_info.is_none()
                && let Some(signature) = current.signature
            {
                current.source_info = paths::report_info(Path::new(&current.source))
                    .ok()
                    .filter(|info| signature.matches_filetime(info.size, info.write_time));
            }
            current.state = "waiting".into();
            current.stage = "等待分析".into();
            current.waiting_retry = false;
            let current = current.clone();
            state.queue.push_back(task.id);
            self.emit_task(&current);
            drop(state);
            self.ready.notify_all();
        }
    }
    pub fn failed_count(&self) -> usize {
        self.lock_state()
            .tasks
            .iter()
            .filter(|task| task.state == "failed" && !task.waiting_retry)
            .count()
    }

    pub fn latest_report_id(&self) -> Option<String> {
        // 并行任务完成顺序可能与入队顺序相反，按报告的实际写入时间排序。
        let mut candidates = {
            let state = self.lock_state();
            state
                .tasks
                .iter()
                .filter(|task| {
                    task.state == "succeeded"
                        && !task.report.is_empty()
                        && task.report_unavailable.is_empty()
                })
                .map(|task| {
                    let written = task
                        .report_info
                        .as_ref()
                        .or(task.legacy_report_info.as_ref())
                        .map_or(0, |info| info.write_time);
                    (written, task.id.clone())
                })
                .collect::<Vec<_>>()
        };
        candidates.sort_by_key(|(written, _)| std::cmp::Reverse(*written));
        candidates
            .into_iter()
            .find_map(|(_, id)| self.result_path(&id, true).ok().map(|_| id))
    }

    pub fn latest_result_path(&self) -> Option<PathBuf> {
        let candidates = {
            let state = self.lock_state();
            let mut tasks: Vec<_> = state
                .tasks
                .iter()
                .filter(|task| task.state == "succeeded")
                .collect();
            tasks.sort_unstable_by_key(|task| std::cmp::Reverse(task.time));
            tasks
                .into_iter()
                .map(|task| task.id.clone())
                .collect::<Vec<_>>()
        };
        candidates
            .iter()
            .find_map(|id| self.result_path(id, false).ok())
    }

    pub fn result_path(&self, id: &str, report: bool) -> Result<PathBuf, String> {
        let state = self.lock_state();
        let task = state
            .tasks
            .iter()
            .find(|t| t.id == id)
            .ok_or("任务不存在，请刷新列表。")?;
        if report {
            if !task.report_unavailable.is_empty() {
                return Err(task.report_unavailable.clone());
            }
            return Self::checked_result_with_info(
                task,
                true,
                task.report_info
                    .as_ref()
                    .or(task.legacy_report_info.as_ref()),
            );
        }
        Self::checked_result(task, false)
    }

    // 协议短进程仅查已持久化的记录，不启动监控或占用会话锁。
    pub fn report_directory(data: &Path, id: &str) -> Result<PathBuf, String> {
        Self::report_location(data, id, false)
    }

    pub fn report_source(data: &Path, id: &str) -> Result<PathBuf, String> {
        Self::report_location(data, id, true)
    }

    fn report_location(data: &Path, id: &str, source: bool) -> Result<PathBuf, String> {
        if !paths::valid_report_task_id(id) {
            return Err("报告链接无效。".into());
        }
        let state_file = data.join("rust-session.json");
        paths::without_links(&state_file)?;
        let state: State =
            serde_json::from_reader(fs::File::open(&state_file).map_err(|err| err.to_string())?)
                .map_err(|err| format!("无法读取处理记录：{err}"))?;
        let task = state
            .tasks
            .iter()
            .find(|task| task.id == id)
            .ok_or("报告任务已移除，请重新分析。")?;
        Self::checked_result(task, true)?;
        if !source {
            return Self::checked_result(task, false);
        }
        let path = paths::local_path(&task.source)?;
        if task.directory || !analyzer::is_archive(&path) {
            return Err("报告没有对应的原始日志包。".into());
        }
        if let Some(record) = state
            .archives
            .values()
            .find(|entry| entry.matches_destination(&path))
        {
            return record.checked_destination();
        }
        if task.source_info.as_ref() != Some(&paths::report_info(&path)?) {
            return Err("无法核对报告的原始日志包，文件可能已被替换。".into());
        }
        Ok(path)
    }

    pub fn source_location(&self, id: &str) -> Result<Value, String> {
        let task = self
            .read_tasks()
            .tasks
            .iter()
            .find(|task| task.id == id)
            .cloned()
            .ok_or("任务不存在，请刷新列表。")?;
        let source = PathBuf::from(&task.source);
        // 原包消失时允许校验父目录；仍只探测本机绝对路径。
        if task.source.starts_with("\\\\") || !source.is_absolute() {
            return Err("请使用完整的本地日志路径。".into());
        }
        let label = if task.directory {
            "打开源目录"
        } else {
            "定位日志包"
        };
        let mut location = None;
        let mut reveal = false;
        let mut label = label;
        match source.symlink_metadata() {
            Ok(metadata) => {
                if (task.directory && metadata.is_dir() || !task.directory && metadata.is_file())
                    && let Ok(path) = paths::local_path(&task.source)
                {
                    reveal = !task.directory;
                    location = Some(path);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !task.directory => {
                if let Some(parent) = source
                    .parent()
                    .and_then(|parent| paths::local_path(&parent.to_string_lossy()).ok())
                    .filter(|parent| parent.is_dir())
                {
                    label = "打开原包所在目录";
                    location = Some(parent);
                }
            }
            Err(_) => {}
        }
        Ok(json!({"source":task.source,"location":location,"reveal":reveal,"label":label}))
    }

    pub fn source_details(&self, id: &str, check_legacy_zip: bool) -> Result<Value, String> {
        self.source_details_for(id, check_legacy_zip, false)
    }

    pub fn source_details_for(
        &self,
        id: &str,
        check_legacy_zip: bool,
        hint: bool,
    ) -> Result<Value, String> {
        let _job = self.read_job()?;
        let mut details = self.source_location(id)?;
        let (output, client, reanalyze, legacy_zip, capture) = {
            let state = self.lock_state();
            let task = state
                .tasks
                .iter()
                .find(|task| task.id == id)
                .ok_or("任务不存在，请刷新列表。")?;
            let client = task.client_output_id.is_some();
            (
                Self::checked_result(task, false).ok(),
                client,
                task.state == "succeeded"
                    && !client
                    && Self::reanalysis_input(&state, task).is_ok(),
                check_legacy_zip && task.historical && task.log_type == "PC" && client,
                task.capture.clone(),
            )
        };
        // 客户端复制登记的解压结果；固件复制结果内识别出的唯一采集目录。
        let directory = output.and_then(|output| {
            if client {
                Some(output)
            } else if hint && let Some(path) = capture {
                (path.starts_with(&output) && path.is_dir() && paths::without_links(&path).is_ok())
                    .then_some(path)
            } else {
                capture_directory(&output, &self.stopping).ok().flatten()
            }
        });
        details["directory"] = json!(directory);
        details["reanalyze"] = json!(reanalyze);
        // 旧版本也把未识别的普通 ZIP 标成 PC；按仍能核验的原包恢复手动解密入口。
        details["legacy_zip_can_decode"] = json!(
            legacy_zip
                && self.mobile_input(id).is_ok_and(|source| {
                    crate::client_zip::is_zip(&source) && !crate::client_zip::desktop_log(&source)
                })
        );
        Ok(details)
    }

    fn checked_result(task: &Task, report: bool) -> Result<PathBuf, String> {
        Self::checked_result_with_info(task, report, task.report_info.as_ref())
    }

    fn checked_result_with_info(
        task: &Task,
        report: bool,
        expected: Option<&ReportInfo>,
    ) -> Result<PathBuf, String> {
        if task.state != "succeeded" {
            return Err("任务尚未成功完成，请先查看失败原因。".into());
        }
        let path = PathBuf::from(if report { &task.report } else { &task.output });
        let output = PathBuf::from(&task.output);
        if !output.is_dir() {
            return Err("结果文件夹已不存在或无法访问。".into());
        }
        if let Some(identity) = &task.client_output_id
            && (report || paths::directory_identity(&output)? != *identity)
        {
            return Err("客户端结果已变化，请重新解压。".into());
        }
        if report {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            // 旧 Tauri 报告和正式报告均要求已登记的文件身份完全匹配。
            if path.parent() != Some(output.join("report").as_path())
                || path.extension().is_none_or(|ext| ext != "html")
                || !(name.starts_with("report-rust") || name == "report.html")
            {
                return Err("报告路径与任务结果不符，请重新分析。".into());
            }
        }
        paths::without_links(&path)?;
        if report && expected != Some(&paths::report_info(&path)?) {
            return Err("报告已变化，请重新分析后再打开。".into());
        }
        Ok(path)
    }
    pub fn stop_task(&self, id: &str) -> Result<(), String> {
        let mut state = self.lock_state();
        while let Some(active) = state.running.get(id) {
            active.cancel.store(true, Ordering::SeqCst);
            state = self.wait_ready(state);
        }
        let Some(index) = state
            .tasks
            .iter()
            .position(|task| task.id == id && task.active())
        else {
            return Ok(());
        };
        let previous = state.tasks[index].clone();
        let reanalysis = state.reanalysis.remove(id);
        if let Some(original) = &reanalysis {
            state.tasks[index] = original.clone();
        } else {
            let task = &mut state.tasks[index];
            task.state = "interrupted".into();
            task.waiting_retry = false;
            task.stage.clear();
            task.error = "任务已停止。".into();
        }
        if let Err(error) = self.persist(&mut state) {
            state.tasks[index] = previous;
            if let Some(original) = reanalysis {
                state.reanalysis.insert(id.into(), original);
            }
            return Err(error);
        }
        state.pending.remove(id);
        state.queue.retain(|queued| queued != id);
        self.emit_task(&state.tasks[index]);
        Ok(())
    }

    pub fn remove(&self, ids: &[String]) -> Result<(), String> {
        if let [id] = ids {
            self.stop_task(id)?;
        }
        self.remove_batch(ids, &[]).and_then(|result| {
            if let Some(error) = result["failures"][0].as_str() {
                Err(error.to_owned())
            } else {
                Ok(())
            }
        })
    }

    pub fn remove_batch(&self, ids: &[String], documents: &[String]) -> Result<Value, String> {
        let _job = self.read_job()?;
        let _operation = self
            .file_operations
            .try_lock()
            .map_err(|_| "正在操作文件，请稍后再移除。")?;
        let mut state = self.lock_state();
        let mut next = state.clone();
        let mut wanted: std::collections::HashSet<_> = ids.iter().collect();
        let mut hidden: std::collections::HashSet<_> = documents.iter().collect();
        let mut removed = Vec::new();
        let mut failures = Vec::new();
        next.tasks.retain(|task| {
            if !wanted.remove(&task.id) {
                return true;
            }
            if task.active()
                || state
                    .transfer_roots
                    .iter()
                    .any(|root| file_operations::overlaps(root, Path::new(&task.source)))
            {
                failures.push(format!("{}：任务仍在使用。", task.source));
                return true;
            }
            removed.push(task.id.clone());
            false
        });
        let mut hidden_count = 0;
        if state.document_publication.is_none() {
            for doc in &mut next.documents {
                if hidden.remove(&doc.id) {
                    doc.hidden = true;
                    hidden_count += 1;
                }
            }
        }
        failures.extend(
            wanted
                .into_iter()
                .chain(hidden)
                .map(|id| format!("{id}：记录不存在或正在登记。")),
        );
        if !removed.is_empty() || hidden_count > 0 {
            self.persist_session(&mut state, Some(next))?;
        }
        drop(state);
        for id in &removed {
            (self.event)(json!({"event":"removed","data":id}));
        }
        if hidden_count > 0 {
            (self.event)(json!({"event":"documents","data":self.document_snapshot()}));
        }
        Ok(json!({"completed":removed.len()+hidden_count,"failures":failures}))
    }
    pub fn shutdown(&self) {
        self.shutdown_with_progress(|_| {});
    }

    pub fn shutdown_with_progress(&self, phase: impl Fn(&'static str)) {
        self.stopping.store(true, Ordering::SeqCst);
        self.archive_cancel.store(true, Ordering::SeqCst);
        self.signal_photo_shutdown();
        self.wake.signal();
        phase("正在取消分析任务");
        {
            // 先置退出位，再与队列、清理线程共用状态锁，避免在检查退出位和进入等待之间丢失通知。
            // 同时等已出队的任务登记取消标记，释放状态锁后才能 join。
            let state = self.lock_state();
            for active in state.running.values() {
                active.cancel.store(true, Ordering::SeqCst);
            }
            self.ready.notify_all();
            self.cleanup_ready.notify_all();
        }
        phase("正在停止目录监控");
        if let Some(monitor) = self.monitor.lock().unwrap().take() {
            let _ = monitor.join();
        }
        phase("正在等待分析和报告写入结束");
        for worker in self.workers.lock().unwrap().drain(..) {
            let _ = worker.join();
        }
        phase("正在保存任务记录");
        self.interrupt_remaining();
        // 用户发起的只读扫描也归核心所有；退出等待它观察取消并返回，避免遗留读任务。
        phase("正在等待文件操作和后台核验结束");
        let mut reads = self.read_jobs.lock().unwrap();
        while *reads != 0 {
            reads = self.reads_done.wait(reads).unwrap();
        }
        drop(reads);
        self.session_lock.lock().unwrap().take();
    }
}

// 只从登记的本次输出中查找采集证据，报告、链接及多个采集根不参与推断。
fn capture_directory(output: &Path, stop: &AtomicBool) -> Result<Option<PathBuf>, String> {
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    let mut found = None;
    let mut pending = vec![output.to_path_buf()];
    while let Some(directory) = pending.pop() {
        paths::without_links(&directory)?;
        for entry in fs::read_dir(&directory).map_err(|error| error.to_string())? {
            if stop.load(Ordering::Relaxed) || Instant::now() >= deadline {
                return Err("定位采集目录超时或已取消。".into());
            }
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let kind = entry.file_type().map_err(|error| error.to_string())?;
            if kind.is_dir() && name != "report" {
                pending.push(path);
            } else if kind.is_file()
                && let Some(root) = crate::rules::storage::root_for(&path, output)
            {
                paths::without_links(&path)?;
                if found.as_ref().is_some_and(|old| *old != root) {
                    return Ok(None);
                }
                found = Some(root);
            }
        }
    }
    Ok(found)
}
