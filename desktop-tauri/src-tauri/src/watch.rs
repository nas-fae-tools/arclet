use crate::{
    analyzer,
    engine::Engine,
    paths,
    watch_windows::{self, Listener},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, UNIX_EPOCH},
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Signature {
    pub size: u64,
    pub mtime_ns: i64,
}
impl Signature {
    pub(crate) fn read(path: &Path) -> std::io::Result<Self> {
        Self::from_metadata(&fs::symlink_metadata(path)?)
    }
    pub(crate) fn matches_filetime(self, size: u64, write_time: u64) -> bool {
        let modified = write_time
            .checked_sub(116444736000000000)
            .and_then(|ticks| ticks.checked_mul(100))
            .and_then(|ns| i64::try_from(ns).ok());
        self.size == size && modified == Some(self.mtime_ns)
    }

    fn from_metadata(metadata: &fs::Metadata) -> std::io::Result<Self> {
        Ok(Self {
            size: metadata.len(),
            mtime_ns: metadata
                .modified()?
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as i64)
                .unwrap_or(0),
        })
    }
}
pub(crate) fn key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}
fn within(root: &Path, path: &Path) -> bool {
    let root = key(root);
    let path = key(path);
    path == root
        || path
            .strip_prefix(&root)
            .is_some_and(|rest| rest.starts_with('\\'))
}

// 监控根为第 0 层。局部补扫也以原根计数，不能把移入的子目录重新当作根。
pub(crate) const MAX_DEPTH: usize = 2;

pub(crate) fn directory_in_scope(root: &Path, directory: &Path) -> bool {
    let root = key(root);
    let path = key(directory);
    if path == root {
        return true;
    }
    let Some(relative) = path.strip_prefix(&root).and_then(|s| s.strip_prefix('\\')) else {
        return false;
    };
    relative.split('\\').enumerate().all(|(depth, part)| {
        depth < MAX_DEPTH
            && !(depth == 0 && part == "temp")
            && !matches!(part, "" | "." | ".." | "report")
            && !part.starts_with(".nasdiag-rust-")
    })
}

pub(crate) fn file_in_scope(root: &Path, path: &Path) -> bool {
    path.parent()
        .is_some_and(|dir| directory_in_scope(root, dir))
}
pub(crate) enum Probe {
    Ready(Signature),
    Blocked,
    Invalid(String),
}
pub(crate) fn probe(path: &Path) -> Probe {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if !metadata.is_file() {
                return Probe::Invalid("源日志包已变为文件夹或特殊文件，请重新选择输入。".into());
            }
            if let Err(error) = paths::without_links(path) {
                return Probe::Invalid(error);
            }
            match Signature::from_metadata(&metadata) {
                Ok(sig) => Probe::Ready(sig),
                Err(_) => Probe::Blocked,
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Probe::Invalid("源日志包已不存在，请重新选择或下载。".into())
        }
        Err(_) => Probe::Blocked,
    }
}
#[derive(Clone, Copy)]
pub(crate) struct Timings {
    pub stable: Duration,
    pub temporary: Duration,
    pub readable_retry: Duration,
    pub retry: Duration,
    pub timeout: Duration,
    pub maintenance: Duration,
    pub reconcile: Duration,
    pub fallback: Duration,
    pub native: bool,
}
impl Default for Timings {
    fn default() -> Self {
        Self {
            stable: Duration::from_secs(2),
            temporary: Duration::from_secs(6),
            readable_retry: Duration::from_secs(1),
            retry: Duration::from_secs(60),
            timeout: Duration::from_secs(30 * 60),
            maintenance: Duration::from_secs(2),
            reconcile: Duration::from_secs(60),
            fallback: Duration::from_secs(10),
            native: true,
        }
    }
}
impl Timings {
    pub(crate) fn stability(&self, path: &Path) -> Duration {
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("temp"))
        {
            self.temporary
        } else {
            self.stable
        }
    }
}
#[derive(Clone, Default, Serialize, PartialEq, Eq)]
pub(crate) struct FolderStatus {
    pub path: String,
    pub state: String,
    pub mode: String,
    pub error: String,
}
#[derive(Clone, Default, Serialize, PartialEq, Eq)]
pub(crate) struct MonitorStatus {
    pub enabled: bool,
    pub folders: Vec<FolderStatus>,
}

struct Notice {
    root: String,
    generation: u64,
    path: PathBuf,
    action: u32,
    during_init: bool,
}
struct Scan {
    root: String,
    generation: u64,
    scope: PathBuf,
    initial: bool,
    force: bool,
    files: Vec<(PathBuf, Signature)>,
    blocked: BTreeMap<String, String>,
    error: Option<String>,
}
#[derive(Default)]
struct Inbox {
    revision: u64,
    notices: HashMap<(String, String), Notice>,
    scans: Vec<Scan>,
    overflow: HashMap<(String, u64), bool>,
    failures: HashMap<(String, u64), String>,
    force: bool,
}
// 原生通知按路径合并并限制在 1024 项；慢扫描每根最多一个，不向无限事件队列倾倒。
// revision 和等待共用互斥锁，解决检查截止时间与进入睡眠之间的丢唤醒问题。
#[derive(Default)]
pub(crate) struct Wake {
    inbox: Mutex<Inbox>,
    ready: Condvar,
}
impl Wake {
    fn change(&self, update: impl FnOnce(&mut Inbox)) {
        let mut inbox = self.inbox.lock().unwrap();
        update(&mut inbox);
        inbox.revision = inbox.revision.wrapping_add(1);
        self.ready.notify_one();
    }
    pub(crate) fn signal(&self) {
        self.change(|_| {});
    }
    pub(crate) fn reconcile(&self) {
        self.change(|i| i.force = true);
    }
    fn notice(&self, mut notice: Notice) {
        self.change(|inbox| {
            let key = (notice.root.clone(), key(&notice.path));
            if let Some(previous) = inbox.notices.get(&key) {
                notice.during_init |= previous.during_init;
                if notice.action == 3 && [1, 5].contains(&previous.action) {
                    notice.action = previous.action;
                }
            } else if inbox.notices.len() >= 1024 {
                *inbox
                    .overflow
                    .entry((notice.root, notice.generation))
                    .or_default() |= notice.during_init;
                return;
            }
            inbox.notices.insert(key, notice);
        });
    }
    fn drain(&self) -> Inbox {
        let mut inbox = self.inbox.lock().unwrap();
        let revision = inbox.revision;
        let result = std::mem::take(&mut *inbox);
        inbox.revision = revision;
        result
    }
    fn wait(&self, revision: u64, delay: Option<Duration>) {
        let inbox = self.inbox.lock().unwrap();
        if inbox.revision != revision {
            return;
        }
        if let Some(delay) = delay {
            drop(self.ready.wait_timeout(inbox, delay).unwrap());
        } else {
            drop(self.ready.wait(inbox).unwrap());
        }
    }
}
struct Root {
    path: PathBuf,
    generation: u64,
    initialized: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    listener: Option<Listener>,
    scanning: Option<JoinHandle<()>>,
    dirty: bool,
    scopes: BTreeMap<String, PathBuf>,
    touched: HashMap<String, Notice>,
    init_overflow: bool,
    resume_pending: bool,
    blocked: BTreeMap<String, String>,
    last_scan: Instant,
    last_listen: Instant,
    status: FolderStatus,
}
impl Drop for Root {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(thread) = &self.scanning {
            watch_windows::cancel_read(thread);
        }
        self.listener.take();
        if let Some(scanning) = self.scanning.take() {
            let _ = scanning.join();
        }
    }
}
struct Observation {
    signature: Signature,
    at: Instant,
    handled: bool,
    present: bool,
    path: PathBuf,
}
struct Watcher {
    engine: Arc<Engine>,
    wake: Arc<Wake>,
    roots: BTreeMap<String, Root>,
    observed: HashMap<String, Observation>,
    // 稳定等待只遍历未处理项，已登记的历史包不参与每次唤醒的截止时间计算。
    pending: HashSet<String>,
    outputs: ScanOutputs,
    generation: u64,
    enabled: bool,
}
pub(crate) fn start(engine: Arc<Engine>, wake: Arc<Wake>) -> JoinHandle<()> {
    thread::spawn(move || {
        Watcher {
            engine,
            wake,
            roots: BTreeMap::new(),
            observed: HashMap::new(),
            pending: HashSet::new(),
            outputs: ScanOutputs::default(),
            generation: 0,
            enabled: true,
        }
        .run()
    })
}

// 仅供发现/扫描资格使用，不授予删除权限。监控根自己即使含 diag_ 也不是输出目录。
pub(crate) fn allowed(root: &Path, path: &Path) -> bool {
    allowed_with(root, path, analyzer::output_for_scan)
}

// 仅用于同一批发现通知或扫描选择，不在不同轮次间缓存，也不替代删除时的复核。
#[derive(Default)]
pub(crate) struct ScanOutputs {
    registered: HashSet<String>,
    parents: HashSet<PathBuf>,
    packages: HashMap<String, Vec<PathBuf>>,
}

impl ScanOutputs {
    // 原包移走后，客户端解压目录可能没有报告或 diag_ 标记。登记只用于排除，不能授权删除。
    pub(crate) fn from_tasks(tasks: &[crate::engine::Task]) -> Self {
        Self {
            registered: tasks
                .iter()
                .filter(|t| !t.directory && !t.output.is_empty())
                .map(|t| key(Path::new(&t.output)))
                .collect(),
            ..Self::default()
        }
    }

    pub(crate) fn can_enter(&self, root: &Path, dir: &Path) -> bool {
        directory_in_scope(root, dir) && (dir == root || !self.registered.contains(&key(dir)))
    }

    pub(crate) fn allowed(&mut self, root: &Path, path: &Path) -> bool {
        allowed_with(root, path, |dir| self.is_output(dir))
    }

    // 清理已在枚举该目录，直接复用这一轮的同级包名。不因自动清理分页而漏掉改名包。
    pub(crate) fn record_package(&mut self, source: &Path) {
        self.packages
            .entry(key(&analyzer::archive_output(source)))
            .or_default()
            .push(source.to_owned());
    }

    pub(crate) fn finish_directory(&mut self, directory: &Path) {
        self.parents.insert(directory.to_owned());
    }

    pub(crate) fn is_output(&mut self, dir: &Path) -> bool {
        if self.registered.contains(&key(dir)) || analyzer::output_marker(dir) {
            return true;
        }
        let Some(parent) = dir.parent() else {
            return true;
        };
        if self.parents.insert(parent.to_owned()) {
            for entry in fs::read_dir(parent).into_iter().flatten().flatten() {
                let source = entry.path();
                if entry.file_type().is_ok_and(|kind| kind.is_file())
                    && analyzer::is_archive(&source)
                {
                    self.record_package(&source);
                }
            }
        }
        self.packages
            .get(&key(dir))
            .is_some_and(|files| files.iter().any(|p| analyzer::log_archive(p)))
    }
}

fn allowed_with(root: &Path, path: &Path, mut output: impl FnMut(&Path) -> bool) -> bool {
    if !file_in_scope(root, path) {
        return false;
    }
    let mut current = path.to_path_buf();
    while key(&current) != key(root) {
        if current.parent().is_some_and(|p| key(p) == key(root))
            && current
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("Temp"))
        {
            return false;
        }
        if current != path && output(&current) {
            return false;
        }
        if fs::symlink_metadata(&current)
            .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
        {
            return false;
        }
        let Some(parent) = current.parent() else {
            return false;
        };
        current = parent.to_path_buf();
    }
    paths::without_links(root).is_ok()
}
fn under_blocked(blocked: &BTreeMap<String, String>, path: &Path) -> bool {
    blocked.keys().any(|p| within(Path::new(p), path))
}
impl Watcher {
    fn run(mut self) {
        loop {
            let inbox = self.wake.drain();
            if self.engine.stopping.load(Ordering::SeqCst) {
                break;
            }
            self.refresh();
            self.outputs = if inbox.notices.is_empty() && inbox.scans.is_empty() {
                ScanOutputs::default()
            } else {
                self.engine.scan_outputs()
            };
            for ((key, generation), error) in inbox.failures {
                if let Some(root) = self.roots.get_mut(&key)
                    && root.generation == generation
                {
                    self.engine.log(&format!(
                        "原生监听中断，使用兼容轮询：{}；{error}",
                        root.path.display()
                    ));
                    root.listener.take();
                    root.status.mode = "polling".into();
                    root.dirty = true;
                }
            }
            for ((key, generation), during_init) in inbox.overflow {
                if let Some(root) = self.roots.get_mut(&key)
                    && root.generation == generation
                {
                    root.dirty = true;
                    if during_init || !root.initialized.load(Ordering::SeqCst) {
                        root.init_overflow = true;
                        root.initialized.store(false, Ordering::SeqCst);
                        root.status.state = "initializing".into();
                    }
                }
            }
            for (_, notice) in inbox.notices {
                if self.engine.stopping.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(mut root) = self.roots.remove(&notice.root) {
                    if root.generation == notice.generation {
                        self.notice(&mut root, notice, false);
                    }
                    self.roots.insert(key(&root.path), root);
                }
            }
            for scan in inbox.scans {
                self.apply_scan(scan);
            }
            let keys: Vec<_> = self.roots.keys().cloned().collect();
            for name in keys {
                if self.engine.stopping.load(Ordering::Relaxed) {
                    return;
                }
                let mut root = self.roots.remove(&name).unwrap();
                if root.listener.is_none()
                    && root.last_listen.elapsed() >= self.engine.timings.reconcile
                {
                    self.listen(&mut root);
                }
                let interval = if root.listener.is_some() {
                    self.engine.timings.reconcile
                } else {
                    self.engine.timings.fallback
                };
                if inbox.force || root.scanning.is_none() && root.last_scan.elapsed() >= interval {
                    root.dirty = true;
                }
                self.schedule(&mut root);
                self.roots.insert(name, root);
            }
            self.candidates();
            self.engine.check_pending();
            self.engine.publish_monitor(MonitorStatus {
                enabled: self.enabled,
                folders: self.roots.values().map(|r| r.status.clone()).collect(),
            });
            let mut delay = if self.roots.is_empty() {
                None
            } else {
                Some(self.engine.timings.maintenance)
            };
            let mut include = |at: Instant| {
                let duration = at.saturating_duration_since(Instant::now());
                delay = Some(delay.map_or(duration, |d| d.min(duration)));
            };
            if let Some(at) = self.engine.next_deadline() {
                include(at);
            }
            if self.enabled {
                for item in self.pending.iter().filter_map(|key| self.observed.get(key)) {
                    if item.present && !item.handled && !self.blocked(&item.path) {
                        include(item.at);
                    }
                }
            }
            self.wake.wait(inbox.revision, delay);
        }
        // Root::drop 取消原生读取及扫描，join 完才允许 Engine::shutdown 返回。
        self.roots.clear();
    }
    fn refresh(&mut self) {
        let config = self.engine.watch_config();
        if config.monitor_enabled && !self.enabled {
            for root in self.roots.values_mut() {
                root.resume_pending = true;
                root.dirty = true;
            }
        }
        self.enabled = config.monitor_enabled;
        let keep: HashSet<_> = config
            .watch_dirs
            .iter()
            .map(|p| key(Path::new(p)))
            .collect();
        let old_count = self.roots.len();
        self.roots.retain(|name, root| {
            if keep.contains(name) {
                true
            } else {
                self.engine
                    .log(&format!("已停止监控：{}；文件保留。", root.path.display()));
                false
            }
        });
        if old_count != self.roots.len() {
            self.observed.retain(|_, item| {
                self.roots
                    .values()
                    .any(|r| file_in_scope(&r.path, &item.path))
            });
            self.pending.retain(|name| self.observed.contains_key(name));
        }
        for path in config.watch_dirs {
            if self.engine.stopping.load(Ordering::Relaxed) {
                return;
            }
            let name = key(Path::new(&path));
            if self.roots.contains_key(&name) {
                continue;
            }
            self.generation += 1;
            let mut root = Root {
                path: PathBuf::from(&path),
                generation: self.generation,
                initialized: Arc::new(AtomicBool::new(false)),
                cancelled: Arc::new(AtomicBool::new(false)),
                listener: None,
                scanning: None,
                dirty: true,
                scopes: BTreeMap::new(),
                touched: HashMap::new(),
                init_overflow: false,
                resume_pending: false,
                blocked: BTreeMap::new(),
                last_scan: Instant::now(),
                last_listen: Instant::now(),
                status: FolderStatus {
                    path,
                    state: "initializing".into(),
                    mode: "polling".into(),
                    error: String::new(),
                },
            };
            self.listen(&mut root);
            self.schedule(&mut root);
            self.roots.insert(name, root);
        }
    }
    fn listen(&self, root: &mut Root) {
        root.last_listen = Instant::now();
        if !self.engine.timings.native {
            return;
        }
        let name = key(&root.path);
        let generation = root.generation;
        let (notices, lost, failed) = (self.wake.clone(), self.wake.clone(), self.wake.clone());
        let initialized = root.initialized.clone();
        let lost_initial = root.initialized.clone();
        let (root_name, lost_name) = (name.clone(), name.clone());
        match Listener::start(
            &root.path,
            &self.engine.stopping,
            move |path, action| {
                notices.notice(Notice {
                    root: root_name.clone(),
                    generation,
                    path,
                    action,
                    during_init: !initialized.load(Ordering::SeqCst),
                })
            },
            move || {
                lost.change(|inbox| {
                    *inbox
                        .overflow
                        .entry((lost_name.clone(), generation))
                        .or_default() |= !lost_initial.load(Ordering::SeqCst);
                })
            },
            move |error| {
                failed.change(|inbox| {
                    inbox.failures.insert((name.clone(), generation), error);
                })
            },
        ) {
            Ok(listener) => {
                root.listener = Some(listener);
                root.status.mode = "events".into();
                root.dirty = true;
            }
            Err(error) => {
                self.engine.log(&format!(
                    "原生监听不可用，使用兼容轮询：{}；{error}",
                    root.path.display()
                ));
            }
        }
    }
    fn schedule(&self, root: &mut Root) {
        if root.scanning.is_some()
            || root.cancelled.load(Ordering::SeqCst)
            || self.engine.stopping.load(Ordering::Relaxed)
        {
            return;
        }
        let (scope, force) = if root.dirty {
            root.dirty = false;
            (root.path.clone(), false)
        } else if root.initialized.load(Ordering::SeqCst)
            && let Some((_, scope)) = root.scopes.pop_first()
        {
            (scope, true)
        } else {
            return;
        };
        let initial = !root.initialized.load(Ordering::SeqCst);
        let name = key(&root.path);
        let generation = root.generation;
        let path = root.path.clone();
        let cancel = root.cancelled.clone();
        let wake = self.wake.clone();
        let outputs = self.engine.scan_outputs();
        root.scanning = Some(thread::spawn(move || {
            let mut scan = Scan {
                root: name,
                generation,
                scope: scope.clone(),
                initial,
                force,
                files: Vec::new(),
                blocked: BTreeMap::new(),
                error: None,
            };
            if let Err(error) = paths::without_links(&path) {
                scan.error = Some(error);
            } else if !path.is_dir() {
                scan.error = Some("路径已变为文件，请重新选择监控文件夹。".into());
            } else {
                read_tree(&path, &scope, &cancel, &mut scan, &outputs);
            }
            if !cancel.load(Ordering::SeqCst) {
                wake.change(|inbox| inbox.scans.push(scan));
            }
        }));
    }
    fn observe(&mut self, path: PathBuf, signature: Signature, force: bool) {
        let name = key(&path);
        let item = self
            .observed
            .entry(name.clone())
            .or_insert_with(|| Observation {
                signature,
                at: Instant::now() + self.engine.timings.stability(&path),
                handled: false,
                present: true,
                path: path.clone(),
            });
        if item.signature != signature || !item.present || force && item.handled {
            item.signature = signature;
            item.at = Instant::now() + self.engine.timings.stability(&path);
            item.handled = false;
        }
        item.present = true;
        if self.engine.refresh_deferred(&path, signature) {
            item.handled = true;
        }
        if item.handled {
            self.pending.remove(&name);
        } else {
            self.pending.insert(name);
        }
    }
    fn apply_scan(&mut self, scan: Scan) {
        let Some(mut root) = self.roots.remove(&scan.root) else {
            return;
        };
        if root.generation != scan.generation {
            self.roots.insert(scan.root, root);
            return;
        }
        if let Some(thread) = root.scanning.take() {
            let _ = thread.join();
        }
        if key(&scan.scope) == key(&root.path) {
            root.last_scan = Instant::now();
        }
        if let Some(error) = scan.error {
            root.status.state = "unavailable".into();
            root.status.error = format!(
                "监控目录无法读取，请检查路径和权限：{}；{error}",
                root.path.display()
            );
        } else if scan.initial && root.init_overflow {
            root.init_overflow = false;
            root.touched.clear();
            root.dirty = true;
            root.status.error =
                "初始化通知过多，正在重新登记；期间的日志包可通过“扫描…”手动加入。".into();
        } else {
            let previous = root.blocked.clone();
            root.blocked
                .retain(|p, _| !within(&scan.scope, Path::new(p)));
            root.blocked.extend(scan.blocked);
            let mut seen = HashSet::new();
            for (path, sig) in scan.files {
                if self.engine.stopping.load(Ordering::Relaxed) {
                    return;
                }
                let name = key(&path);
                seen.insert(name.clone());
                if !self.observed.contains_key(&name)
                    && (scan.initial || under_blocked(&previous, &path))
                    && !scan.force
                {
                    self.observed.insert(
                        name,
                        Observation {
                            signature: sig,
                            at: Instant::now(),
                            handled: true,
                            present: true,
                            path,
                        },
                    );
                } else {
                    self.observe(path, sig, scan.force);
                }
            }
            self.observed.retain(|name, item| {
                if file_in_scope(&root.path, &item.path)
                    && within(&scan.scope, &item.path)
                    && !seen.contains(name)
                    && !under_blocked(&root.blocked, &item.path)
                {
                    self.pending.remove(name);
                    return false;
                }
                true
            });
            root.initialized.store(true, Ordering::SeqCst);
            if key(&scan.scope) == key(&root.path) && !root.dirty {
                root.resume_pending = false;
            }
            root.status.state = if root.blocked.is_empty() {
                "ready"
            } else {
                "partial"
            }
            .into();
            root.status.error = root
                .blocked
                .first_key_value()
                .map(|(p, e)| format!("部分监控路径无法读取，请检查权限：{p}；{e}"))
                .unwrap_or_default();
            if scan.initial {
                let notices = std::mem::take(&mut root.touched);
                for (_, notice) in notices {
                    self.notice(&mut root, notice, true);
                }
            }
        }
        self.roots.insert(scan.root, root);
    }
    fn notice(&mut self, root: &mut Root, mut notice: Notice, initial: bool) {
        if notice.action == 3 && !analyzer::is_archive(&notice.path) {
            return;
        }
        if !self.outputs.allowed(&root.path, &notice.path)
            || under_blocked(&root.blocked, &notice.path)
        {
            return;
        }
        if !root.initialized.load(Ordering::SeqCst) && !initial {
            let name = key(&notice.path);
            if root.touched.len() >= 1024 {
                root.init_overflow = true;
                root.dirty = true;
            } else {
                if let Some(previous) = root.touched.get(&name) {
                    notice.during_init |= previous.during_init;
                    if notice.action == 3 && [1, 5].contains(&previous.action) {
                        notice.action = previous.action;
                    }
                }
                root.touched.insert(name, notice);
            }
            return;
        }
        if [2, 4].contains(&notice.action) {
            root.scopes.retain(|_, p| !within(&notice.path, p));
            for (name, item) in &mut self.observed {
                if within(&notice.path, &item.path) {
                    item.present = false;
                    self.pending.remove(name);
                }
            }
            return;
        }
        let Ok(metadata) = fs::symlink_metadata(&notice.path) else {
            return;
        };
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return;
        }
        if metadata.is_dir() {
            if [1, 5].contains(&notice.action)
                && directory_in_scope(&root.path, &notice.path)
                && !self.outputs.is_output(&notice.path)
            {
                if root.scopes.values().any(|p| within(p, &notice.path)) {
                    return;
                }
                root.scopes.retain(|_, p| !within(&notice.path, p));
                root.scopes.insert(key(&notice.path), notice.path);
            }
        } else if metadata.is_file()
            && analyzer::log_archive(&notice.path)
            && let Ok(sig) = Signature::from_metadata(&metadata)
        {
            self.observe(notice.path, sig, initial || notice.during_init);
        }
    }
    fn blocked(&self, path: &Path) -> bool {
        self.roots.values().any(|r| {
            file_in_scope(&r.path, path)
                && (!r.initialized.load(Ordering::SeqCst)
                    || r.resume_pending
                    || r.status.state == "unavailable"
                    || under_blocked(&r.blocked, path))
        })
    }
    fn candidates(&mut self) {
        if !self.enabled {
            return;
        }
        let due: Vec<_> = self
            .pending
            .iter()
            .filter_map(|key| self.observed.get(key).map(|item| (key, item)))
            .filter(|(_, item)| {
                item.present
                    && !item.handled
                    && item.at <= Instant::now()
                    && !self.blocked(&item.path)
            })
            .map(|(k, _)| k.clone())
            .collect();
        if !due.is_empty() {
            self.outputs = self.engine.scan_outputs();
        }
        for name in due {
            if self.engine.stopping.load(Ordering::Relaxed) {
                return;
            }
            let item = self.observed.get_mut(&name).unwrap();
            // 稳定等待期间根目录可能被移除，父目录也可能已经成为解压结果。
            if !self
                .roots
                .values()
                .any(|root| self.outputs.allowed(&root.path, &item.path))
            {
                self.pending.remove(&name);
                item.present = false;
                continue;
            }
            match probe(&item.path) {
                Probe::Invalid(_) => item.present = false,
                Probe::Blocked => item.at = Instant::now() + self.engine.timings.readable_retry,
                Probe::Ready(sig) if sig != item.signature => {
                    item.signature = sig;
                    item.at = Instant::now() + self.engine.timings.stability(&item.path);
                }
                Probe::Ready(sig) => {
                    if watch_windows::readable(&item.path) {
                        match self.engine.observed(&item.path, sig) {
                            Ok(()) => {
                                item.handled = true;
                            }
                            Err(error) => {
                                self.engine.log(&error);
                                item.at = Instant::now() + self.engine.timings.readable_retry;
                            }
                        }
                    } else {
                        item.at = Instant::now() + self.engine.timings.readable_retry;
                    }
                }
            }
            if !item.present || item.handled {
                self.pending.remove(&name);
            }
        }
    }
}
fn read_tree(root: &Path, scope: &Path, cancel: &AtomicBool, scan: &mut Scan, known: &ScanOutputs) {
    if !known.can_enter(root, scope) {
        return;
    }
    let mut queue = vec![scope.to_path_buf()];
    while let Some(directory) = queue.pop() {
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        if let Err(error) = paths::without_links(&directory) {
            if key(&directory) == key(root) {
                scan.error = Some(error);
            } else {
                scan.blocked.insert(key(&directory), error);
            }
            continue;
        }
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                if key(&directory) == key(root) {
                    scan.error = Some(error.to_string());
                    return;
                }
                if error.kind() != std::io::ErrorKind::NotFound {
                    scan.blocked.insert(key(&directory), error.to_string());
                }
                continue;
            }
        };
        let mut children = Vec::new();
        let mut outputs = HashSet::new();
        for entry in entries {
            if cancel.load(Ordering::SeqCst) {
                return;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    scan.blocked.insert(key(&directory), error.to_string());
                    continue;
                }
            };
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_file()) && !analyzer::is_archive(&path) {
                continue;
            }
            let metadata = match entry.metadata() {
                Ok(m) => m,
                Err(error) => {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        scan.blocked.insert(key(&path), error.to_string());
                    }
                    continue;
                }
            };
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                continue;
            }
            if metadata.is_dir() {
                if known.can_enter(root, &path) {
                    children.push(path);
                }
            } else if metadata.is_file() && analyzer::log_archive(&path) {
                outputs.insert(key(&analyzer::archive_output(&path)));
                if let Ok(sig) = Signature::from_metadata(&metadata) {
                    scan.files.push((path, sig));
                }
            }
        }
        // 同级包和候选子目录来自同一轮枚举；保留局部通知的独立核验。
        for child in children {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if !outputs.contains(&key(&child)) && !analyzer::output_marker(&child) {
                queue.push(child);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Owner(Arc<Engine>);
    impl Drop for Owner {
        fn drop(&mut self) {
            self.0.shutdown();
        }
    }
    fn root(path: &Path) -> Root {
        Root {
            path: path.to_path_buf(),
            generation: 1,
            initialized: Arc::new(AtomicBool::new(false)),
            cancelled: Arc::new(AtomicBool::new(false)),
            listener: None,
            scanning: None,
            dirty: false,
            scopes: BTreeMap::new(),
            touched: HashMap::new(),
            init_overflow: false,
            resume_pending: false,
            blocked: BTreeMap::new(),
            last_scan: Instant::now(),
            last_listen: Instant::now(),
            status: FolderStatus {
                path: path.to_string_lossy().into_owned(),
                state: "initializing".into(),
                mode: "polling".into(),
                error: String::new(),
            },
        }
    }
    fn watcher(owner: &Owner) -> Watcher {
        Watcher {
            engine: owner.0.clone(),
            wake: Arc::new(Wake::default()),
            roots: BTreeMap::new(),
            observed: HashMap::new(),
            pending: HashSet::new(),
            outputs: ScanOutputs::default(),
            generation: 1,
            enabled: true,
        }
    }
    fn scan(root: &Path, file: &Path, initial: bool) -> Scan {
        Scan {
            root: key(root),
            generation: 1,
            scope: root.to_path_buf(),
            initial,
            force: false,
            files: vec![(file.to_path_buf(), Signature::read(file).unwrap())],
            blocked: BTreeMap::new(),
            error: None,
        }
    }
    #[test]
    fn notice_batch_recognizes_renamed_outputs_and_discards_stale_observations() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path();
        let child = parent.join("nested");
        fs::create_dir(&child).unwrap();
        let file = child.join("diag_child.tgz");
        fs::write(&file, b"sample").unwrap();
        let writer = flate2::write::GzEncoder::new(
            fs::File::create(parent.join("NESTED.tgz")).unwrap(),
            flate2::Compression::fast(),
        );
        let mut archive = tar::Builder::new(writer);
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o644);
        header.set_size(0);
        header.set_cksum();
        archive
            .append_data(&mut header, "diag_test/log/syslog", std::io::empty())
            .unwrap();
        archive.into_inner().unwrap().finish().unwrap();
        assert!(!ScanOutputs::default().allowed(parent, &file));
        let owner = Owner(Engine::start(&parent.join("data"), |_| {}).unwrap());
        let mut watcher = watcher(&owner);
        watcher.roots.insert(key(parent), root(parent));
        watcher.apply_scan(scan(parent, &file, false));
        assert!(watcher.pending.contains(&key(&file)));
        let mut next = scan(parent, &file, false);
        next.files.clear();
        fs::remove_file(&file).unwrap();
        watcher.apply_scan(next);
        assert!(watcher.observed.is_empty() && watcher.pending.is_empty());
    }

    #[test]
    fn notification_captured_during_initial_scan_is_not_swallowed_by_baseline() {
        let fixture = tempfile::tempdir().unwrap();
        let file = fixture.path().join("diag_new.tgz");
        fs::write(&file, "fixture").unwrap();
        let owner = Owner(Engine::start(&fixture.path().join("data"), |_| {}).unwrap());
        let mut watcher = watcher(&owner);
        let mut root = root(fixture.path());
        watcher.notice(
            &mut root,
            Notice {
                root: key(fixture.path()),
                generation: 1,
                path: file.clone(),
                action: 1,
                during_init: true,
            },
            false,
        );
        watcher.roots.insert(key(fixture.path()), root);
        watcher.apply_scan(scan(fixture.path(), &file, true));
        let item = watcher.observed.get(&key(&file)).unwrap();
        assert!(!item.handled && item.present);
        assert!(
            owner.0.snapshot()["tasks"].as_array().unwrap().is_empty(),
            "发现不等于已经稳定入队"
        );
        let deadline = item.at;
        watcher.observe(file.clone(), Signature::read(&file).unwrap(), false);
        assert_eq!(
            watcher.observed[&key(&file)].at,
            deadline,
            "重复签名不延长稳定窗口"
        );
        let mut root = watcher.roots.remove(&key(fixture.path())).unwrap();
        watcher.notice(
            &mut root,
            Notice {
                root: key(fixture.path()),
                generation: 1,
                path: file.clone(),
                action: 2,
                during_init: false,
            },
            false,
        );
        assert!(!watcher.observed[&key(&file)].present);
    }
    #[test]
    fn late_initialization_notice_keeps_its_origin_after_ready() {
        let fixture = tempfile::tempdir().unwrap();
        let file = fixture.path().join("diag_new.tgz");
        fs::write(&file, "fixture").unwrap();
        let owner = Owner(Engine::start(&fixture.path().join("data"), |_| {}).unwrap());
        let mut watcher = watcher(&owner);
        watcher
            .roots
            .insert(key(fixture.path()), root(fixture.path()));
        watcher.apply_scan(scan(fixture.path(), &file, true));
        assert!(watcher.observed[&key(&file)].handled);
        let mut root = watcher.roots.remove(&key(fixture.path())).unwrap();
        watcher.notice(
            &mut root,
            Notice {
                root: key(fixture.path()),
                generation: 1,
                path: file.clone(),
                action: 1,
                during_init: true,
            },
            false,
        );
        assert!(!watcher.observed[&key(&file)].handled);
    }
    #[test]
    fn unreadable_subtree_recovers_as_baseline_and_overflow_rebuilds_initial_state() {
        let fixture = tempfile::tempdir().unwrap();
        let scope = fixture.path().join("subtree");
        fs::create_dir(&scope).unwrap();
        let file = scope.join("diag_old.tgz");
        fs::write(&file, "fixture").unwrap();
        let owner = Owner(Engine::start(&fixture.path().join("data"), |_| {}).unwrap());
        let mut watcher = watcher(&owner);
        let mut root = root(fixture.path());
        root.initialized.store(true, Ordering::SeqCst);
        root.blocked.insert(key(&scope), "测试不可读区域".into());
        watcher.roots.insert(key(fixture.path()), root);
        watcher.apply_scan(scan(fixture.path(), &file, false));
        assert!(watcher.observed[&key(&file)].handled);
        let root = watcher.roots.get_mut(&key(fixture.path())).unwrap();
        root.initialized.store(false, Ordering::SeqCst);
        root.init_overflow = true;
        watcher.apply_scan(scan(fixture.path(), &file, true));
        let root = &watcher.roots[&key(fixture.path())];
        assert!(!root.initialized.load(Ordering::SeqCst) && root.dirty);
        assert!(root.status.error.contains("初始化通知过多"));
    }
    #[test]
    fn notice_coalescing_keeps_initial_origin_and_is_bounded() {
        let wake = Wake::default();
        let make = |path, action, during_init| Notice {
            root: "root".into(),
            generation: 1,
            path,
            action,
            during_init,
        };
        wake.notice(make(PathBuf::from("C:/test/diag_x.tgz"), 1, true));
        wake.notice(make(PathBuf::from("C:/test/diag_x.tgz"), 3, false));
        for i in 0..1200 {
            wake.notice(make(
                PathBuf::from(format!("C:/test/diag_{i}.tgz")),
                1,
                false,
            ));
        }
        let inbox = wake.drain();
        assert_eq!(inbox.notices.len(), 1024);
        assert!(inbox.overflow.contains_key(&("root".into(), 1)));
        let first = &inbox.notices[&("root".into(), key(Path::new("C:/test/diag_x.tgz")))];
        assert!(first.during_init);
        assert_eq!(first.action, 1);
    }
}
