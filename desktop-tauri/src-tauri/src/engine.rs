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

#[derive(Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub source: String,
    pub output: String,
    pub report: String,
    pub state: String,
    pub stage: String,
    pub error: String,
    pub summary: String,
    pub time: u64,
    pub elapsed_ms: u64,
    pub historical: bool,
    pub report_info: Option<ReportInfo>,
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
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
impl Task {
    pub fn active(&self) -> bool {
        self.waiting_retry || ["waiting", "running", "deferred"].contains(&self.state.as_str())
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub open_mode: String,
    pub monitor_enabled: bool,
    pub watch_dirs: Vec<String>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            open_mode: "report".into(),
            monitor_enabled: true,
            watch_dirs: Vec::new(),
        }
    }
}
#[derive(Default, Deserialize)]
pub struct ConfigPatch {
    pub open_mode: Option<String>,
    pub monitor_enabled: Option<bool>,
    pub watch_dirs: Option<Vec<String>>,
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
#[derive(Serialize, Deserialize, Default)]
struct State {
    config: Config,
    tasks: Vec<Task>,
    #[serde(skip)]
    queue: VecDeque<String>,
    // 成功签名独立于可见任务；移除行或结果缺失不会导致旧包被监控重新分析。
    #[serde(default)]
    processed: HashMap<String, Signature>,
    #[serde(skip)]
    pending: HashMap<String, Deadline>,
    #[serde(skip)]
    monitor: MonitorStatus,
}
type Analyze =
    fn(&Path, &AtomicBool, &dyn Fn(&str)) -> Result<analyzer::Analysis, analyzer::AnalysisError>;
struct ReadJob<'a>(&'a Engine);
impl Drop for ReadJob<'_> {
    fn drop(&mut self) {
        *self.0.read_jobs.lock().unwrap() -= 1;
        self.0.reads_done.notify_all();
    }
}

// 一个 worker 持有所有分析工作；退出置取消位后 join，返回前不再有文件写入。
pub struct Engine {
    state: Mutex<State>,
    ready: Condvar,
    worker: Mutex<Option<JoinHandle<()>>>,
    monitor: Mutex<Option<JoinHandle<()>>>,
    wake: Arc<watch::Wake>,
    active_cancel: Mutex<Option<Arc<AtomicBool>>>,
    read_jobs: Mutex<usize>,
    reads_done: Condvar,
    session_lock: Mutex<Option<fs::File>>,
    pub(crate) stopping: AtomicBool,
    pub(crate) timings: Timings,
    analyze: Analyze,
    sequence: AtomicU64,
    data: PathBuf,
    event: Box<dyn Fn(Value) + Send + Sync>,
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
        let mut state: State = if history.exists() {
            paths::without_links(&history)?;
            serde_json::from_slice(&fs::read(&history).map_err(|e| format!("读取历史失败：{e}"))?)
                .map_err(|e| format!("Rust 历史记录损坏，已保留原文件，请先备份后处理：{e}"))?
        } else {
            State::default()
        };
        for task in &mut state.tasks {
            task.historical = true;
            if task.active() {
                task.state = "interrupted".into();
                task.waiting_retry = false;
                task.stage.clear();
                task.error = "上次退出时任务未完成，请手动重试。".into();
            }
        }
        let engine = Arc::new(Self {
            state: Mutex::new(state),
            ready: Condvar::new(),
            worker: Mutex::new(None),
            monitor: Mutex::new(None),
            wake: Arc::new(watch::Wake::default()),
            active_cancel: Mutex::new(None),
            read_jobs: Mutex::new(0),
            reads_done: Condvar::new(),
            session_lock: Mutex::new(Some(session_lock)),
            stopping: AtomicBool::new(false),
            timings,
            analyze,
            sequence: AtomicU64::new(0),
            data: data.to_path_buf(),
            event: Box::new(event),
        });
        let owner = engine.clone();
        *engine.worker.lock().unwrap() = Some(thread::spawn(move || owner.run()));
        *engine.monitor.lock().unwrap() = Some(watch::start(engine.clone(), engine.wake.clone()));
        Ok(engine)
    }
    fn persist(&self, state: &State) -> Result<(), String> {
        let next = self.data.join(format!(
            "rust-session-{}.next.json",
            self.sequence.fetch_add(1, Ordering::SeqCst)
        ));
        let final_path = self.data.join("rust-session.json");
        if final_path.exists() {
            paths::without_links(&final_path)?;
        }
        let bytes = serde_json::to_vec_pretty(state).map_err(|e| e.to_string())?;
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
    pub fn snapshot(&self) -> Value {
        let state = self.state.lock().unwrap();
        json!({"config":state.config,"tasks":state.tasks,"monitor":state.monitor,"scope":analyzer::SCOPE})
    }
    pub fn config(&self, open_mode: &str) -> Result<Value, String> {
        self.configure(ConfigPatch {
            open_mode: Some(open_mode.into()),
            ..Default::default()
        })
    }
    pub fn configure(&self, mut patch: ConfigPatch) -> Result<Value, String> {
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
        let mut state = self.state.lock().unwrap();
        if self.stopping.load(Ordering::SeqCst) {
            return Err("程序正在退出，未保存设置。".into());
        }
        let previous = state.config.clone();
        if let Some(mode) = patch.open_mode {
            state.config.open_mode = mode;
        }
        if let Some(enabled) = patch.monitor_enabled {
            state.config.monitor_enabled = enabled;
        }
        if let Some(dirs) = patch.watch_dirs {
            state.config.watch_dirs = dirs;
        }
        if let Err(error) = self.persist(&state) {
            state.config = previous;
            return Err(error);
        }
        let config = json!(state.config);
        (self.event)(json!({"event":"config","data":config}));
        drop(state);
        self.wake.signal();
        Ok(config)
    }
    pub(crate) fn watch_config(&self) -> Config {
        self.state.lock().unwrap().config.clone()
    }
    pub(crate) fn publish_monitor(&self, next: MonitorStatus) {
        let mut state = self.state.lock().unwrap();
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
        *count += 1;
        Ok(ReadJob(self))
    }
    pub fn archive_inputs(&self, inputs: &[String]) -> Result<Vec<String>, String> {
        let _job = self.read_job()?;
        analyzer::discover_archives(
            inputs,
            &self.stopping,
            Some(Instant::now() + std::time::Duration::from_secs(25)),
        )
    }
    pub fn enqueue(&self, inputs: &[String]) -> Result<Vec<String>, String> {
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
                return Err("格式尚未支持，请选择 TGZ、TAR.GZ 或日志目录。".into());
            }
        }
        self.enqueue_paths(paths, false, false, inputs.len() > 1)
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
        self.accept_checked(inputs, new_only, stable, suppress, None)
    }
    fn accept_checked(
        &self,
        inputs: Vec<(PathBuf, Option<Signature>)>,
        new_only: bool,
        stable: bool,
        suppress: bool,
        root: Option<&str>,
    ) -> Result<Vec<String>, String> {
        let mut state = self.state.lock().unwrap();
        if self.stopping.load(Ordering::SeqCst) {
            return Err("程序正在退出，未接收任务。".into());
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
        let mut added = Vec::new();
        for (path, signature) in inputs {
            let source = path.to_string_lossy().into_owned();
            if state
                .tasks
                .iter()
                .any(|t| t.source.eq_ignore_ascii_case(&source) && t.active())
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
                id: id.clone(),
                source,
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
                suppress_auto_open: suppress,
                directory: signature.is_none(),
                signature,
                attempt: 0,
                runs: 0,
                waiting_retry: false,
            };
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
        if let Err(error) = self.persist(&state) {
            state.tasks.truncate(original_len);
            state.queue.truncate(queue_len);
            for task in &added {
                state.pending.remove(&task.id);
            }
            return Err(error);
        }
        for task in &added {
            self.emit_task(task);
        }
        drop(state);
        self.ready.notify_one();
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
        let mut state = self.state.lock().unwrap();
        let Some(index) = state.tasks.iter().position(|t| {
            t.source.eq_ignore_ascii_case(&path.to_string_lossy()) && t.state == "deferred"
        }) else {
            return false;
        };
        let task = &mut state.tasks[index];
        if task.signature != Some(signature) {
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
    pub fn scan_candidates(&self, root: &str) -> Result<Value, String> {
        let _job = self.read_job()?;
        let root = self.scan_root(root)?;
        let deadline = Instant::now() + std::time::Duration::from_secs(25);
        let paths = analyzer::discover_archives(
            &[root.to_string_lossy().into_owned()],
            &self.stopping,
            Some(deadline),
        )?;
        let mut files = Vec::new();
        for path in paths {
            if self.stopping.load(Ordering::SeqCst) || Instant::now() >= deadline {
                return Err("扫描已取消或超过 25 秒，请缩小目录后重试。".into());
            }
            let path = paths::local_path(&path)?;
            let sig = Signature::read(&path).map_err(|e| format!("文件已变化，请重新扫描：{e}"))?;
            files.push((path.to_string_lossy().into_owned(), sig));
        }
        let found = files.len();
        let state = self.state.lock().unwrap();
        files.retain(|(path, sig)| {
            !Self::successful(&state, path, *sig)
                && !state
                    .tasks
                    .iter()
                    .any(|t| t.source.eq_ignore_ascii_case(path) && t.active())
        });
        files.sort_by(|a, b| b.1.mtime_ns.cmp(&a.1.mtime_ns).then_with(|| a.0.cmp(&b.0)));
        Ok(
            json!({"found":found,"skipped":found-files.len(),"candidates":files.into_iter().map(|(path,sig)| json!({"path":path,"size":sig.size,"mtime_ns":sig.mtime_ns})).collect::<Vec<_>>()}),
        )
    }
    fn scan_root(&self, root: &str) -> Result<PathBuf, String> {
        if self.stopping.load(Ordering::SeqCst) {
            return Err("程序正在退出，扫描已取消。".into());
        }
        if !self
            .state
            .lock()
            .unwrap()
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
        let mut paths = Vec::new();
        for input in inputs {
            if self.stopping.load(Ordering::SeqCst) {
                return Err("程序正在退出，未提交所选日志包。".into());
            }
            let path = paths::local_path(input)?;
            if !path.is_file() || !watch::allowed(&root, &path) || !analyzer::log_archive(&path) {
                return Err("所选日志包不在可扫描范围内，请重新扫描。".into());
            }
            if !paths.contains(&path) {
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
        let ids = self.accept_checked(inputs, true, true, found > 1, Some(&normalized))?;
        Ok(json!({"found":found,"queued":ids.len(),"skipped":found-ids.len()}))
    }
    fn update(&self, id: &str, action: impl FnOnce(&mut Task), persist: bool) {
        let mut state = self.state.lock().unwrap();
        let Some(task) = state.tasks.iter_mut().find(|t| t.id == id) else {
            return;
        };
        action(task);
        let task = task.clone();
        if persist && let Err(e) = self.persist(&state) {
            self.log(&e);
        }
        self.emit_task(&task);
        drop(state);
    }
    fn run(&self) {
        loop {
            let mut state = self.state.lock().unwrap();
            while state.queue.is_empty() && !self.stopping.load(Ordering::SeqCst) {
                state = self.ready.wait(state).unwrap();
            }
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }
            let id = state.queue.pop_front().unwrap();
            let task = state.tasks.iter().find(|t| t.id == id).unwrap().clone();
            drop(state);
            if !task.directory && !self.check_source(&task) {
                continue;
            }
            // 必须先保存运行态再开始写输出；保存失败不能产生无法追踪的工作。
            let mut state = self.state.lock().unwrap();
            let index = state.tasks.iter().position(|t| t.id == id).unwrap();
            let current = &mut state.tasks[index];
            current.state = "running".into();
            current.stage = "正在分析".into();
            current.error.clear();
            current.waiting_retry = false;
            current.runs += 1;
            state.processed.remove(&watch::key(Path::new(&task.source)));
            if let Err(error) = self.persist(&state) {
                drop(state);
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
            self.log("开始本地 Rust 日志扫描与结构化诊断。");
            let cancel = Arc::new(AtomicBool::new(false));
            *self.active_cancel.lock().unwrap() = Some(cancel.clone());
            if self.stopping.load(Ordering::SeqCst) {
                cancel.store(true, Ordering::SeqCst);
            }
            let timed_out = AtomicBool::new(false);
            // 超时只置取消位；分析仍在当前 worker 同步退出，绝不遗留后台写入。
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
                let result = (self.analyze)(Path::new(&task.source), &cancel, &|stage| {
                    self.update(
                        &id,
                        |t| {
                            t.stage = stage.into();
                            t.elapsed_ms = task.elapsed_ms + started.elapsed().as_millis() as u64;
                        },
                        false,
                    );
                    self.log(stage);
                });
                let _ = done.send(());
                result
            });
            self.active_cancel.lock().unwrap().take();
            self.update(
                &id,
                |t| t.elapsed_ms = task.elapsed_ms + started.elapsed().as_millis() as u64,
                false,
            );
            if !self.stopping.load(Ordering::SeqCst) && !task.directory && !self.check_source(&task)
            {
                continue;
            }
            let result = if timed_out.load(Ordering::SeqCst) {
                Err(analyzer::AnalysisError::Failed(
                    "分析超过 30 分钟，已取消并等待文件写入结束，请检查日志包或磁盘状态。".into(),
                ))
            } else {
                result
            };
            self.complete(&id, result);
            self.log("本次任务已结束。");
        }
        let mut state = self.state.lock().unwrap();
        for task in &mut state.tasks {
            if task.active() {
                task.state = "interrupted".into();
                task.waiting_retry = false;
                task.stage.clear();
                task.error = "退出时取消了等待任务，请手动重试。".into();
            }
        }
        state.queue.clear();
        state.pending.clear();
        if let Err(e) = self.persist(&state) {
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
        let mut state = self.state.lock().unwrap();
        let Some(task) = state.tasks.iter_mut().find(|t| t.id == id) else {
            return;
        };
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
        if let Err(error) = self.persist(&state) {
            self.log(&error);
        }
        self.emit_task(&task);
        drop(state);
        self.wake.signal();
    }
    fn complete(&self, id: &str, result: Result<analyzer::Analysis, analyzer::AnalysisError>) {
        let result = result.and_then(|result| {
            paths::report_info(&result.report)
                .map(|info| (result, info))
                .map_err(Into::into)
        });
        let mut state = self.state.lock().unwrap();
        let task = state.tasks.iter_mut().find(|t| t.id == id).unwrap();
        task.stage.clear();
        task.waiting_retry = false;
        if self.stopping.load(Ordering::SeqCst) {
            task.state = "interrupted".into();
            task.error = "分析已停止；本次内部工作已结束，可在重新打开后手动重试。".into();
        } else {
            match result {
                Ok((result, info)) => {
                    task.output = result.output.to_string_lossy().into_owned();
                    task.report = result.report.to_string_lossy().into_owned();
                    task.report_info = Some(info);
                    task.state = "succeeded".into();
                    task.error.clear();
                    task.summary = format!(
                        "扫描 {} 个规则来源文件，命中 {} 条记录；诊断覆盖范围及采集缺失见报告。",
                        result.files, result.issues
                    );
                }
                Err(error) => {
                    task.state = "failed".into();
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
        let task = task.clone();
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
        if let Err(error) = self.persist(&state) {
            self.log(&error);
        }
        self.emit_task(&task);
        drop(state);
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
        self.state
            .lock()
            .unwrap()
            .pending
            .values()
            .map(|d| d.at)
            .min()
    }
    pub(crate) fn check_pending(&self) {
        let due: Vec<_> = {
            let state = self.state.lock().unwrap();
            state
                .tasks
                .iter()
                .filter_map(|t| {
                    state
                        .pending
                        .get(&t.id)
                        .filter(|d| d.at <= Instant::now())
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
                        self.state.lock().unwrap().pending.remove(&task.id);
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
                            let mut state = self.state.lock().unwrap();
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
            let mut state = self.state.lock().unwrap();
            if state.pending.get(&task.id) != Some(&deadline) {
                continue;
            }
            state.pending.remove(&task.id);
            let current = state.tasks.iter_mut().find(|t| t.id == task.id).unwrap();
            current.state = "waiting".into();
            current.stage = "等待分析".into();
            current.waiting_retry = false;
            let current = current.clone();
            state.queue.push_back(task.id);
            self.emit_task(&current);
            drop(state);
            self.ready.notify_one();
        }
    }
    pub fn result_path(&self, id: &str, report: bool) -> Result<PathBuf, String> {
        let state = self.state.lock().unwrap();
        let task = state
            .tasks
            .iter()
            .find(|t| t.id == id)
            .ok_or("任务不存在，请刷新列表。")?;
        if task.state != "succeeded" {
            return Err("任务尚未成功完成，请先查看失败原因。".into());
        }
        let path = PathBuf::from(if report { &task.report } else { &task.output });
        let output = PathBuf::from(&task.output);
        if !output.is_dir() {
            return Err("结果文件夹已不存在或无法访问。".into());
        }
        if report
            && (path.parent() != Some(output.join("report").as_path())
                || path.extension().is_none_or(|e| e != "html")
                || !path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .starts_with("report-rust"))
        {
            return Err("报告路径与任务结果不符，请重新分析。".into());
        }
        paths::without_links(&path)?;
        if report && task.report_info.as_ref() != Some(&paths::report_info(&path)?) {
            return Err("报告已变化，请重新分析后再打开。".into());
        }
        Ok(path)
    }
    pub fn remove(&self, ids: &[String]) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        if state.tasks.iter().any(|t| {
            ids.contains(&t.id)
                && (t.active() || !["succeeded", "interrupted"].contains(&t.state.as_str()))
        }) {
            return Err(
                "沿用现版操作范围：只有成功或中断任务可从列表移除；失败项的删除功能尚未迁移。"
                    .into(),
            );
        }
        let original = state.tasks.clone();
        state.tasks.retain(|t| !ids.contains(&t.id));
        if let Err(e) = self.persist(&state) {
            state.tasks = original;
            return Err(e);
        }
        for id in ids {
            (self.event)(json!({"event":"removed","data":id}));
        }
        drop(state);
        Ok(())
    }
    pub fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(cancel) = &*self.active_cancel.lock().unwrap() {
            cancel.store(true, Ordering::SeqCst);
        }
        self.ready.notify_all();
        self.wake.signal();
        if let Some(monitor) = self.monitor.lock().unwrap().take() {
            let _ = monitor.join();
        }
        if let Some(worker) = self.worker.lock().unwrap().take() {
            let _ = worker.join();
        }
        // 用户发起的只读扫描也归核心所有；退出等待它观察取消并返回，避免遗留读任务。
        let mut reads = self.read_jobs.lock().unwrap();
        while *reads != 0 {
            reads = self.reads_done.wait(reads).unwrap();
        }
        drop(reads);
        self.session_lock.lock().unwrap().take();
    }
}
