//! 文件操作只使用核心预览，确认后重新核对身份与保护范围。
use super::{CleanupKind, Config, Engine, State, Task, analyzer, legacy_import, now, paths, watch};
use crate::client_zip;
use flate2::read::MultiGzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::{
    Foundation::{INVALID_HANDLE_VALUE, WAIT_TIMEOUT},
    System::Threading::WaitForSingleObject,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Identity {
    volume: u32,
    number: u64,
    modified: u64,
    size: u64,
    directory: bool,
}

impl Identity {
    pub(super) fn report_info(&self) -> Result<paths::ReportInfo, String> {
        if self.directory {
            return Err("目标不是普通文件。".into());
        }
        Ok(paths::ReportInfo {
            size: self.size,
            write_time: self.modified,
            identity: format!(
                "{:08X}:{:08X}:{:08X}",
                self.volume,
                self.number >> 32,
                self.number as u32
            ),
        })
    }
}

fn filetime_ms(filetime: u64) -> u64 {
    (filetime / 10_000).saturating_sub(11_644_473_600_000)
}

fn key(path: &Path) -> String {
    watch::key(path)
}

fn contains(parent: &Path, child: &Path) -> bool {
    let parent = key(parent);
    let child = key(child);
    child == parent || child.starts_with(&format!("{}\\", parent.trim_end_matches('\\')))
}

pub(super) fn overlaps(a: &Path, b: &Path) -> bool {
    contains(a, b) || contains(b, a)
}

pub(super) fn identity(file: &File) -> Result<Identity, String> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(format!(
            "无法核对文件身份：{}",
            std::io::Error::last_os_error()
        ));
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("路径含符号链接、目录联接或其他重解析点。".into());
    }
    let directory = info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
    if !directory && info.nNumberOfLinks != 1 {
        return Err("文件存在硬链接，已停止操作。".into());
    }
    Ok(Identity {
        volume: info.dwVolumeSerialNumber,
        number: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        modified: (u64::from(info.ftLastWriteTime.dwHighDateTime) << 32)
            | u64::from(info.ftLastWriteTime.dwLowDateTime),
        size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
        directory,
    })
}

pub(super) fn open(path: &Path, remove: bool, shared: u32) -> Result<File, String> {
    OpenOptions::new()
        .access_mode(FILE_GENERIC_READ | if remove { DELETE } else { 0 })
        .share_mode(shared)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .map_err(|e| format!("无法访问 {}：{e}", path.display()))
}

// 从卷根依次打开父目录并拒绝共享删除。即使其它进程修改目录内容，
// 已验证的父目录也不能在打开下一级路径前被改名或换成联接。
pub(super) fn pin_parents(path: &Path) -> Result<Vec<File>, String> {
    let mut parents: Vec<_> = path.ancestors().skip(1).collect();
    parents.reverse();
    parents
        .into_iter()
        .map(|path| {
            let file = open(path, false, FILE_SHARE_READ | FILE_SHARE_WRITE)?;
            if !identity(&file)?.directory {
                return Err("父路径不是普通目录。".into());
            }
            Ok(file)
        })
        .collect()
}

fn inspect(path: &Path) -> Result<Identity, String> {
    let _parents = pin_parents(path)?;
    identity(&open(
        path,
        false,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
    )?)
}

/// 只在原生拖动期间持有读句柄，允许目标应用读取，同时拒绝写入、改名和删除。
pub struct DragFile {
    pub path: PathBuf,
    _file: File,
    _parents: Vec<File>,
}

impl DragFile {
    pub fn checked(path: &Path, expected: &paths::ReportInfo) -> Result<Self, String> {
        Self::pin(path, |actual| actual == expected)
    }

    fn pin(path: &Path, matches: impl FnOnce(&paths::ReportInfo) -> bool) -> Result<Self, String> {
        let path = paths::local_path(&path.to_string_lossy())
            .map_err(|_| "日志包已不存在或不再是普通本地文件，请重新选择原包。")?;
        let parents = pin_parents(&path)?;
        let file = open(&path, false, FILE_SHARE_READ)
            .map_err(|_| "日志包正在写入或暂不可读，请稍后重试。")?;
        let info = identity(&file)?;
        if info.directory {
            return Err("该任务没有可拖出的日志包。".into());
        }
        let actual = paths::ReportInfo {
            size: info.size,
            write_time: info.modified,
            identity: format!(
                "{:08X}:{:08X}:{:08X}",
                info.volume,
                info.number >> 32,
                info.number as u32
            ),
        };
        if !matches(&actual) {
            return Err("日志包已变化或无法核对，请重新选择原包。".into());
        }
        Ok(Self {
            path,
            _file: file,
            _parents: parents,
        })
    }
}

pub(super) fn mark_deleted(file: &File) -> Result<(), String> {
    let mut disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    let mut delays = [1, 4, 16].into_iter();
    loop {
        if unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileDispositionInfo,
                std::ptr::from_mut(&mut disposition).cast(),
                std::mem::size_of_val(&disposition) as u32,
            )
        } != 0
        {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        // 子项标记删除后可能仍在等待最后一个句柄关闭。只重试同一目录句柄，
        // 不重新枚举或删除新增项，目录仍非空时由 Windows 拒绝删除。
        if error.kind() == std::io::ErrorKind::DirectoryNotEmpty
            && let Some(delay) = delays.next()
        {
            std::thread::sleep(Duration::from_millis(delay));
            continue;
        }
        return Err(format!("删除失败，请检查文件占用及权限：{error}"));
    }
}

// 同一批的相邻文件共享已固定的祖先。切换分支时只释放不再使用的句柄。
#[derive(Default)]
struct ParentPins(Vec<(PathBuf, File)>);

impl ParentPins {
    fn through(&mut self, directory: &Path) -> Result<(), String> {
        if self.0.last().is_some_and(|(path, _)| path == directory) {
            return Ok(());
        }
        while self
            .0
            .last()
            .is_some_and(|(path, _)| !directory.starts_with(path))
        {
            self.0.pop();
        }
        let mut missing = Vec::new();
        for path in directory.ancestors() {
            if self.0.last().is_some_and(|(pinned, _)| pinned == path) {
                break;
            }
            missing.push(path);
        }
        for path in missing.into_iter().rev() {
            let file = open(path, false, FILE_SHARE_READ | FILE_SHARE_WRITE)?;
            if !identity(&file)?.directory {
                return Err("父路径不是普通目录。".into());
            }
            self.0.push((path.to_owned(), file));
        }
        Ok(())
    }
}

fn exact_cleanup_path(path: &Path) -> Result<PathBuf, String> {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return Err("清理目标必须位于本地磁盘。".into());
    };
    if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        || components.next() != Some(Component::RootDir)
        || components.any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err("清理目标包含无法确认的路径。".into());
    }

    // 目录枚举会返回真实文件名。先进入扩展路径，再将枚举出来的子项原样传给
    // Windows，避免 Win32 把 log. 当成 log。所有打开仍逐级固定父目录并检查重解析点。
    let exact = if matches!(prefix.kind(), Prefix::Disk(_)) {
        let normalized: PathBuf = path.components().collect();
        let mut exact = OsString::from(r"\\?\");
        exact.push(normalized);
        PathBuf::from(exact)
    } else {
        path.to_path_buf()
    };
    Ok(exact)
}

fn snapshot_tree(
    path: &Path,
    pins: &mut ParentPins,
    check: impl Fn() -> Result<(), String>,
) -> Result<Vec<(PathBuf, Identity)>, String> {
    let mut pending = vec![exact_cleanup_path(path)?];
    let mut entries = Vec::new();
    while let Some(path) = pending.pop() {
        check()?;
        pins.through(path.parent().ok_or("不能操作磁盘根目录。")?)?;
        let file = open(&path, false, FILE_SHARE_READ | FILE_SHARE_WRITE)?;
        let meta = identity(&file)?;
        if meta.directory {
            for entry in fs::read_dir(&path).map_err(|e| format!("无法检查目录内容：{e}"))?
            {
                check()?;
                pending.push(entry.map_err(|e| format!("无法检查目录条目：{e}"))?.path());
            }
            pins.0.push((path.clone(), file));
        }
        entries.push((path, meta));
    }
    entries.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    Ok(entries)
}

struct DeleteCandidate {
    // 解密 ZIP 是普通文件，但在手动任务菜单中与解密目录同属结果。
    result: bool,
    owner: Option<String>,
    path: PathBuf,
    directory: bool,
    expected_source: Option<watch::Signature>,
    expected_report: Option<(PathBuf, paths::ReportInfo)>,
    expected_directory: Option<String>,
}

// 确认框只展示核心实际找到的候选。旧版结果路径可能只存在于 WinUI 登记中。
fn deletion_options(candidates: &[DeleteCandidate]) -> Value {
    let source = candidates.iter().find(|c| !c.result).map(|c| &c.path);
    let results: Vec<_> = candidates
        .iter()
        .filter(|c| c.result)
        .map(|c| &c.path)
        .collect();
    json!({
        "sources": source.is_some(), "results": !results.is_empty(),
        "source_path": source, "result_paths": results
    })
}

// 目录时间不能反映深层新增或替换。预览期间只保留一次性子树变更信号，
// 不读取子文件；信号丢失、不可用或已触发均不得沿用这次确认。
struct ResultWatch(isize);

impl ResultWatch {
    fn start(path: &Path) -> Result<Self, String> {
        let name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let flags = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_ATTRIBUTES
            | FILE_NOTIFY_CHANGE_CREATION;
        let handle = unsafe { FindFirstChangeNotificationW(name.as_ptr(), 1, flags) };
        if handle == INVALID_HANDLE_VALUE {
            return Err(format!(
                "无法监测解压目录变化：{}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(Self(handle as isize))
    }

    fn unchanged(&self) -> bool {
        unsafe { WaitForSingleObject(self.0 as _, 0) == WAIT_TIMEOUT }
    }
}

impl Drop for ResultWatch {
    fn drop(&mut self) {
        unsafe {
            FindCloseChangeNotification(self.0 as _);
        }
    }
}

struct Deletion {
    path: PathBuf,
    tree: Vec<(PathBuf, Identity)>,
    directory: bool,
    parent_identity: Option<Identity>,
    empty_customer: bool,
    result_watch: Option<ResultWatch>,
}

// 混合批次按每一行实际授权的类别更新记录，不能用整批是否包含原包来决定。
enum RowPolicy<'a> {
    Remove,
    Keep,
    Batch(&'a BTreeMap<String, [bool; 2]>),
}

impl RowPolicy<'_> {
    fn for_task(results_only: bool) -> Self {
        if results_only {
            Self::Keep
        } else {
            Self::Remove
        }
    }
}

impl Deletion {
    fn with_pins(
        path: PathBuf,
        directory: bool,
        pins: &mut ParentPins,
        defer_tree: bool,
        check: impl Fn() -> Result<(), String>,
    ) -> Result<Self, String> {
        let mut result_watch = None;
        let tree = if directory && defer_tree {
            check()?;
            let exact = exact_cleanup_path(&path)?;
            pins.through(&exact)?;
            result_watch = Some(ResultWatch::start(&exact)?);
            vec![(exact, identity(&pins.0.last().unwrap().1)?)]
        } else {
            snapshot_tree(&path, pins, check)?
        };
        if tree
            .first()
            .is_none_or(|(_, info)| info.directory != directory)
        {
            return Err("目标类型已变化，请重新确认。".into());
        }
        let parent = tree[0].0.parent();
        let parent_identity = pins
            .0
            .iter()
            .find(|(path, _)| Some(path.as_path()) == parent)
            .map(|(_, file)| identity(file))
            .transpose()?;
        Ok(Self {
            path,
            tree,
            directory,
            parent_identity,
            empty_customer: false,
            result_watch,
        })
    }

    fn verify_preview(
        &mut self,
        pins: &mut ParentPins,
        check: impl Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        let changed = "文件内容、身份或任务状态已变化，本批未执行，请重新确认。";
        if self
            .result_watch
            .as_ref()
            .is_some_and(|watch| !watch.unchanged())
        {
            return Err(changed.into());
        }
        let current = snapshot_tree(&self.path, pins, check)?;
        if let Some(watch) = self.result_watch.take() {
            if !watch.unchanged() || current.first() != self.tree.first() {
                return Err(changed.into());
            }
            self.tree = current;
        } else if current != self.tree {
            return Err(changed.into());
        }
        Ok(())
    }

    fn delete_with_pins(&self, pins: &mut ParentPins) -> Result<(), String> {
        if self.result_watch.is_some() {
            return Err("解压目录尚未完成核对，请重新确认。".into());
        }
        // 从叶子到目录。目录在自身条目被删后会变更时间，只允许删除原目录
        // 的同一文件 ID。后来新增的条目会令 Windows 拒绝删除非空目录。
        for (path, expected) in self.tree.iter().rev() {
            pins.through(path.parent().ok_or("不能操作磁盘根目录。")?)?;
            let file = open(path, true, FILE_SHARE_READ)?;
            let actual = identity(&file)?;
            if (!expected.directory && actual != *expected)
                || (expected.directory
                    && (!actual.directory
                        || actual.number != expected.number
                        || actual.volume != expected.volume))
            {
                return Err("目标已被替换，已停止删除，请重新确认。".into());
            }
            mark_deleted(&file)?;
        }
        Ok(())
    }
}

pub(super) fn remove_empty_cleanup_child(path: &Path, expected: &Identity) -> Result<(), String> {
    let _parents = pin_parents(path)?;
    let file = open(path, true, FILE_SHARE_READ | FILE_SHARE_WRITE)?;
    let actual = identity(&file)?;
    if !actual.directory || actual.number != expected.number || actual.volume != expected.volume {
        return Ok(());
    }
    let mut entries = fs::read_dir(path).map_err(|error| format!("无法检查二级目录：{error}"))?;
    if entries
        .next()
        .transpose()
        .map_err(|error| format!("无法检查二级目录：{error}"))?
        .is_none()
    {
        drop(entries);
        mark_deleted(&file)?;
    }
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct ArchiveRecord {
    original: PathBuf,
    destination: PathBuf,
    original_id: Identity,
    copy_id: Identity,
    complete: bool,
}

impl ArchiveRecord {
    pub(super) fn from_legacy(
        original: &Path,
        destination: &Path,
        original_info: &paths::ReportInfo,
        copy_info: &paths::ReportInfo,
        complete: bool,
    ) -> Result<Self, String> {
        let parse = |info: &paths::ReportInfo| {
            let mut parts = info
                .identity
                .split(':')
                .map(|part| u32::from_str_radix(part, 16).ok());
            let volume = parts.next()??;
            let number = (u64::from(parts.next()??) << 32) | u64::from(parts.next()??);
            parts.next().is_none().then_some(Identity {
                volume,
                number,
                modified: info.write_time,
                size: info.size,
                directory: false,
            })
        };
        let original_id = parse(original_info).ok_or("旧归档原包身份无效。")?;
        let copy_id = parse(copy_info).ok_or("旧归档副本身份无效。")?;
        if original_id.size != copy_id.size {
            return Err("旧归档副本大小不符。".into());
        }
        let record = Self {
            original: original.into(),
            destination: destination.into(),
            original_id,
            copy_id,
            complete,
        };
        record.checked_destination()?;
        if !complete && original.exists() {
            let _parents = pin_parents(original)?;
            if identity(&open(original, false, FILE_SHARE_READ)?)? != record.original_id {
                return Err("旧归档原包已改变。".into());
            }
        }
        Ok(record)
    }

    pub(super) fn matches_original(&self, path: &Path, info: &paths::ReportInfo) -> bool {
        let original = &self.original_id;
        self.complete
            && key(path) == key(&self.original)
            && original.size == info.size
            && original.modified == info.write_time
            && format!(
                "{:08X}:{:08X}:{:08X}",
                original.volume,
                original.number >> 32,
                original.number as u32
            ) == info.identity
    }

    pub(super) fn matches_destination(&self, path: &Path) -> bool {
        key(&self.destination) == key(path)
    }

    pub(super) fn checked_destination(&self) -> Result<PathBuf, String> {
        paths::local_path(&self.destination.to_string_lossy())?;
        let _parents = pin_parents(&self.destination)?;
        let file = open(&self.destination, false, FILE_SHARE_READ)?;
        if identity(&file)? != self.copy_id {
            return Err("已登记的归档包发生变化。".into());
        }
        Ok(self.destination.clone())
    }
}

#[derive(Clone)]
struct ArchiveItem {
    source: PathBuf,
    target: PathBuf,
    serial: String,
    original_id: Identity,
    resume: Option<ArchiveRecord>,
}

enum Plan {
    Documents(Vec<super::documents::DocumentDeletion>),
    Delete {
        root: Option<String>,
        targets: Vec<Deletion>,
        documents: Vec<super::documents::DocumentDeletion>,
    },
    Archive {
        directory: String,
        location: Identity,
        targets: Vec<ArchiveItem>,
    },
}

#[derive(Default)]
pub(super) struct Operations {
    plans: BTreeMap<u64, Plan>,
    cleanup: BTreeMap<String, CleanupCursor>,
}

// 跨轮只保留待枚举路径和上次检查位置，绝不复用文件身份、快照或删除授权。
#[derive(Default)]
struct CleanupCursor {
    pending: Vec<PathBuf>,
    after_file: Option<OsString>,
    after_task: Option<String>,
}

impl Operations {
    pub(super) fn insert_documents(
        &mut self,
        id: u64,
        documents: Vec<super::documents::DocumentDeletion>,
    ) {
        self.insert(id, Plan::Documents(documents));
    }

    pub(super) fn take_documents(
        &mut self,
        id: u64,
    ) -> Result<Vec<super::documents::DocumentDeletion>, String> {
        match self.plans.remove(&id) {
            Some(Plan::Documents(documents)) => Ok(documents),
            _ => Err("文档删除清单已失效，请重新确认。".into()),
        }
    }

    fn insert(&mut self, id: u64, plan: Plan) {
        if self.plans.len() >= 12 {
            self.plans.pop_first();
        }
        self.plans.insert(id, plan);
    }
}

pub(super) fn pending_archive(state: &State, path: &Path) -> bool {
    state.archives.values().any(|record| {
        !record.complete
            && (overlaps(path, &record.original) || overlaps(path, &record.destination))
    })
}

pub(super) fn protected(state: &State, data: &Path, path: &Path) -> bool {
    protected_except(state, data, path, None)
}

fn protected_except(state: &State, data: &Path, path: &Path, stopping_task: Option<&str>) -> bool {
    let input_overlaps = |source: &Path| overlaps(path, source);
    path.parent().is_none()
        || overlaps(path, data)
        // 文档独立清理，任何日志原包/结果操作都不能连带删除文档或发布备份。
        || state.documents.iter().any(|document| contains(path, &document.path))
        || state.document_publication.as_ref().is_some_and(|publication| {
            super::documents::publication_overlaps(publication, path)
        })
        || state
            .config
            .watch_dirs
            .iter()
            .any(|root| contains(path, Path::new(root)))
        || !state.config.archive_dir.is_empty()
            && contains(path, Path::new(&state.config.archive_dir))
        || state.transfer_roots.iter().any(|root| overlaps(path, root))
        || state.photo_inputs.iter().any(|root| overlaps(path, root))
        || state
            .directory_inputs
            .iter()
            .any(|source| input_overlaps(Path::new(source)))
        || state.tasks.iter().any(|task| {
            let source = Path::new(&task.source);
            (task.active()
                && stopping_task != Some(&task.id)
                && (overlaps(path, source)
                    || !task.output.is_empty() && overlaps(path, Path::new(&task.output))
                    || !task.directory && overlaps(path, &analyzer::archive_output(source))))
                || (task.directory && input_overlaps(source))
        })
}

// 只在本轮状态快照内复用索引。不缓存文件资格，预览和执行分别读取实际身份。
struct ResultIndex<'a>(BTreeMap<String, Vec<&'a Task>>);

impl<'a> ResultIndex<'a> {
    fn new(state: &'a State) -> Self {
        let mut index = BTreeMap::<String, Vec<&Task>>::new();
        for task in &state.tasks {
            if task.state == "succeeded" && !task.directory && !task.output.is_empty() {
                index
                    .entry(key(Path::new(&task.output)))
                    .or_default()
                    .push(task);
            }
        }
        Self(index)
    }

    fn replaced(&self, directory: &Path) -> bool {
        self.0
            .get(&key(directory))
            .is_some_and(|entries| entries.iter().all(|task| registered_result(task).is_none()))
    }
}

// 云端播放器等包可能没有通用目录结构。只采用既有下载记录中的本地文件身份。
pub const CLOUD_DOWNLOADS_FILE: &str = "tauri-proadmin-downloads.json";

#[derive(Deserialize)]
struct ClientDownload {
    log: ClientDownloadLog,
    #[serde(default)]
    root: PathBuf,
    #[serde(default)]
    customer: String,
    #[serde(default)]
    local: bool,
    source: PathBuf,
    identity: Option<paths::ReportInfo>,
    #[serde(default)]
    checkpoint: ClientDownloadCheckpoint,
}

#[derive(Default, Deserialize)]
struct ClientDownloadCheckpoint {
    archive: PathBuf,
    archive_identity: Option<paths::ReportInfo>,
}

#[derive(Deserialize)]
struct ClientDownloadLog {
    kind: String,
    #[serde(default)]
    label: String,
}

type ClientFiles = BTreeMap<String, (Option<CleanupKind>, paths::ReportInfo)>;

// 只承认登记位置与企微名称一致的客户目录。不能把下载目录下的任意空文件夹当成客户。
fn remember_customer(customers: &mut HashSet<String>, directory: &Path, name: &str) {
    if !name.is_empty()
        && directory.is_absolute()
        && Engine::download_customer(name).is_ok_and(|valid| valid == name)
        && directory.file_name().is_some_and(|leaf| leaf == name)
    {
        customers.insert(key(directory));
    }
}

fn client_downloads(data: &Path, customers: &mut HashSet<String>) -> ClientFiles {
    let path = data.join(CLOUD_DOWNLOADS_FILE);
    let records: BTreeMap<String, ClientDownload> = paths::without_links(&path)
        .ok()
        .and_then(|()| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut files = ClientFiles::new();
    for record in records.into_values() {
        if !record.local {
            remember_customer(customers, &record.root, &record.customer);
        }
        let kind = match (record.log.kind.as_str(), record.log.label.as_str()) {
            ("player", _) => CleanupKind::Player,
            ("client", "iOS" | "安卓" | "鸿蒙" | "安卓／鸿蒙") => CleanupKind::Mobile,
            ("client", "PC" | "Windows" | "macOS" | "Linux") => CleanupKind::Pc,
            _ => continue,
        };
        if let Some(identity) = record.identity
            && record.source.is_absolute()
        {
            files.insert(key(&record.source), (Some(kind), identity));
        }
        let checkpoint = record.checkpoint;
        if kind == CleanupKind::Mobile
            && let Some(identity) = checkpoint.archive_identity
            && checkpoint.archive.is_absolute()
            && checkpoint.archive.parent() == record.source.parent()
            && client_zip::is_zip(&checkpoint.archive)
        {
            files.insert(key(&checkpoint.archive), (Some(kind), identity));
        }
    }
    files
}

// 监控的文件名快路径不能直接作为清理证据。只在限量解包中识别诊断目录
// 或设备元数据，并将读取时的文件身份绑定到随后生成的快照。
fn firmware_cleanup_info(path: &Path) -> Option<paths::ReportInfo> {
    let file = open(path, false, FILE_SHARE_READ).ok()?;
    let info = identity(&file).ok()?.report_info().ok()?;
    let mut archive = tar::Archive::new(analyzer::gzip_reader(file).take(2 * 1024 * 1024));
    for item in archive.entries().ok()?.take(64) {
        let item = item.ok()?;
        let name = item.path().ok()?.to_string_lossy().replace('\\', "/");
        let name = name.trim_start_matches("./");
        if name
            .split_once('/')
            .is_some_and(|(root, _)| root.to_ascii_lowercase().starts_with("diag_"))
        {
            return Some(info);
        }
        if item.header().entry_type().is_file()
            && item.size() <= 1024 * 1024
            && name
                .rsplit('/')
                .next()?
                .eq_ignore_ascii_case("sysinfo.json")
            && serde_json::from_reader::<_, Value>(item).ok()?["sn"]
                .as_str()
                .is_some_and(|sn| !sn.trim().is_empty())
        {
            return Some(info);
        }
    }
    None
}

// 清理沿用监控的目录边界；自动清理先按类型和保留期过滤，再读取候选包。
fn cleanup_candidates(
    root: &Path,
    client_files: &ClientFiles,
    mut outputs: watch::ScanOutputs,
    automatic: Option<(&[CleanupKind], u64)>,
    cursor: &mut CleanupCursor,
    check: &impl Fn() -> Result<(), String>,
    empty_child: &mut impl FnMut(&Path, &File) -> Result<(), String>,
) -> Result<Vec<DeleteCandidate>, String> {
    let scope = automatic.map(|(kinds, _)| kinds);
    let selected = |kind| scope.is_none_or(|scope| scope.contains(&kind));
    let scan_clients = [CleanupKind::Mobile, CleanupKind::Pc, CleanupKind::Player]
        .into_iter()
        .any(selected);
    if !scan_clients && !selected(CleanupKind::Firmware) {
        return Ok(Vec::new());
    }
    if cursor.pending.is_empty() {
        cursor.pending.push(root.to_path_buf());
    }
    let mut pins = ParentPins::default();
    let mut sources = Vec::new();
    let mut visited = 0;
    let mut examined = 0;
    while let Some(directory) = cursor.pending.last().cloned() {
        check()?;
        if scope.is_some() && (visited >= 256 || examined >= 128) {
            break;
        }
        visited += 1;
        if !outputs.can_enter(root, &directory)
            || scope.is_some()
                && directory != root
                && (!directory.is_dir()
                    || !outputs.allowed(root, &directory)
                    || outputs.is_output(&directory))
        {
            cursor.pending.pop();
            cursor.after_file = None;
            continue;
        }
        pins.through(&directory)?;
        let mut children = Vec::new();
        let mut empty = true;
        let mut entries = fs::read_dir(&directory).map_err(|error| error.to_string())?;
        let mut ordered = Vec::new();
        if scope.is_some() {
            for item in entries.by_ref() {
                check()?;
                ordered.push(item.map_err(|error| error.to_string())?);
            }
            ordered.sort_by_cached_key(|entry| entry.file_name());
        }
        for entry in entries.chain(ordered.into_iter().map(Ok)) {
            // 隐藏项、重解析点和未选中的文件也算内容，不能根据候选数量判断空目录。
            empty = false;
            check()?;
            let entry = entry.map_err(|error| error.to_string())?;
            let kind = entry.file_type().map_err(|error| error.to_string())?;
            let path = entry.path();
            if !kind.is_file() && !kind.is_dir() {
                continue;
            }
            if kind.is_dir() && !outputs.can_enter(root, &path) {
                continue;
            }
            let recorded = if kind.is_file() && !client_files.is_empty() {
                client_files.get(&key(&path))
            } else {
                None
            };
            let archive = kind.is_file() && analyzer::is_archive(&path);
            if kind.is_file() && recorded.is_none() && !archive && !client_zip::is_xlog(&path) {
                continue;
            }
            let metadata = entry.metadata().map_err(|error| error.to_string())?;
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                continue;
            }
            if kind.is_dir() {
                children.push(path);
                continue;
            }
            if archive {
                outputs.record_package(&path);
            }
            if let Some((_, before)) = automatic {
                let name = entry.file_name();
                if cursor.after_file.as_ref().is_some_and(|last| name <= *last) {
                    continue;
                }
                if examined >= 128 {
                    return Ok(sources);
                }
                cursor.after_file = Some(name);
                examined += 1;
                if filetime_ms(metadata.last_write_time()) >= before {
                    continue;
                }
            }
            if let Some((kind, expected)) = recorded {
                if kind
                    .or_else(|| {
                        scan_clients
                            .then(|| client_zip::cleanup_log(&path))
                            .flatten()
                    })
                    .is_some_and(selected)
                {
                    sources.push(DeleteCandidate::client_file(path, expected.clone()));
                }
            } else if client_zip::is_zip(&path) || client_zip::is_xlog(&path) {
                if scan_clients
                    && let Ok(identity) = paths::report_info(&path)
                    && let Some(kind) = client_zip::cleanup_log(&path)
                    && selected(kind)
                {
                    sources.push(DeleteCandidate::client_file(path, identity));
                }
            } else if selected(CleanupKind::Firmware)
                && analyzer::log_archive(&path)
                && let Some(info) = firmware_cleanup_info(&path)
            {
                sources.push(DeleteCandidate::client_file(path, info));
            }
        }
        if empty
            && directory.parent() == Some(root)
            && let Some((pinned, handle)) = pins.0.last()
            && pinned == &directory
        {
            empty_child(&directory, handle)?;
        }
        cursor.pending.pop();
        cursor.after_file = None;
        outputs.finish_directory(&directory);
        for child in children {
            check()?;
            // 与监控共用结果识别，不能因为未选某类原包或跨页就进入其解压目录。
            if !outputs.is_output(&child) {
                cursor.pending.push(child);
            }
        }
    }
    Ok(sources)
}

impl DeleteCandidate {
    fn client_file(path: PathBuf, identity: paths::ReportInfo) -> Self {
        Self {
            owner: None,
            result: false,
            expected_report: Some((path.clone(), identity)),
            path,
            directory: false,
            expected_source: None,
            expected_directory: None,
        }
    }
}

fn registered_result(task: &Task) -> Option<PathBuf> {
    let output = PathBuf::from(&task.output);
    if !task.directory && task.state == "succeeded" && task.client_output_id.is_some() {
        return Engine::checked_result(task, false).ok();
    }
    (task.state == "succeeded" && verified_result_report(task).is_some()).then_some(output)
}

fn verified_result_report(task: &Task) -> Option<(PathBuf, paths::ReportInfo)> {
    let report = Path::new(&task.report);
    let expected = task.report_info.as_ref()?;
    (!task.directory
        && !task.output.is_empty()
        && report.parent() == Some(Path::new(&task.output).join("report").as_path())
        && paths::report_info(report).as_ref() == Ok(expected))
    .then(|| (report.to_path_buf(), expected.clone()))
}

fn inactive_archive(task: &Task) -> bool {
    !task.active()
        && !task.directory
        && matches!(task.state.as_str(), "failed" | "interrupted")
        && analyzer::is_archive(Path::new(&task.source))
}

fn normalize_targets(mut targets: Vec<Deletion>) -> Vec<Deletion> {
    targets.sort_by_cached_key(|target| (target.path.components().count(), key(&target.path)));
    // 父目录排在子项之前，只查这条路径的祖先，避免大量同级目标两两比较。
    let mut seen = HashSet::new();
    targets.retain(|target| {
        !target
            .path
            .ancestors()
            .skip(1)
            .any(|p| seen.contains(&key(p)))
            && seen.insert(key(&target.path))
    });
    targets
}

impl Engine {
    pub fn drag_file(&self, id: &str) -> Result<DragFile, String> {
        let state = self.lock_state();
        let task = state
            .tasks
            .iter()
            .find(|task| task.id == id)
            .ok_or("任务已移除，请从列表重新选择。")?;
        if task.directory {
            return Err("该任务使用的是目录，没有可拖出的日志包。".into());
        }
        if task.state == "deferred" {
            return Err("日志包尚未写入完成，请稍后重试。".into());
        }
        if task.source_incomplete {
            return Err("日志包不完整或已损坏，请重新下载原包。".into());
        }
        let source = Path::new(&task.source);
        if pending_archive(&state, source) {
            return Err("日志包正在归档，请完成归档后重试。".into());
        }
        // 归档会主动更新行的源路径；此时要核对副本身份，而不是旧原包的身份。
        if let Some(record) = state
            .archives
            .values()
            .find(|record| record.matches_destination(source))
        {
            let copy = &record.copy_id;
            return DragFile::pin(source, |actual| {
                actual.size == copy.size
                    && actual.write_time == copy.modified
                    && actual.identity
                        == format!(
                            "{:08X}:{:08X}:{:08X}",
                            copy.volume,
                            copy.number >> 32,
                            copy.number as u32
                        )
            });
        }
        DragFile::pin(source, |actual| {
            task.source_info.as_ref().map_or_else(
                || {
                    task.signature.is_some_and(|signature| {
                        signature.matches_filetime(actual.size, actual.write_time)
                    })
                },
                |expected| expected == actual,
            )
        })
    }
    pub fn delete_preview(&self, ids: &[String], root: Option<&str>) -> Result<Value, String> {
        self.preview_delete(ids, root, None)
    }

    pub fn cleanup_preview(&self, root: &str, request: u64) -> Result<Value, String> {
        self.preview_delete(&[], Some(root), Some(request))
    }

    fn preview_delete(
        &self,
        ids: &[String],
        root: Option<&str>,
        request: Option<u64>,
    ) -> Result<Value, String> {
        let _job = self.read_job()?;
        let scan = root
            .zip(request)
            .map(|(root, id)| self.folder_scan(root, id, false))
            .transpose()?;
        let check = || {
            if self.stopping.load(Ordering::Relaxed) {
                return Err("清理预览已取消。".into());
            }
            scan.as_ref().map_or(Ok(()), |scan| scan.check())
        };
        check()?;
        // 扫描目录在状态锁外完成，随后在同一份核心记录上核对候选。
        let mut customers = HashSet::new();
        let mut empty_customers = Vec::new();
        let sources = if let Some(root) = root {
            let path = self.scan_root(root)?;
            let files = self.cleanup_client_files(&mut customers);
            cleanup_candidates(
                &path,
                &files,
                self.scan_outputs(),
                None,
                &mut CleanupCursor::default(),
                &check,
                &mut |directory, handle| {
                    if request.is_some() && customers.contains(&key(directory)) {
                        // 空目录只记录自身，绝不把预览时出现的新内容加入删除范围。
                        empty_customers.push(Deletion {
                            path: directory.to_owned(),
                            tree: vec![(exact_cleanup_path(directory)?, identity(handle)?)],
                            directory: true,
                            parent_identity: None,
                            empty_customer: true,
                            result_watch: None,
                        });
                    }
                    Ok(())
                },
            )?
        } else {
            Vec::new()
        };
        if let Some(scan) = &scan {
            scan.verifying()?;
        }
        let candidates = self.delete_candidates(ids, root, sources, [true, true], false, &check)?;
        let mut targets = self.snapshot_deletions(candidates, &check, root.is_some())?;
        if !empty_customers.is_empty() {
            let existing: HashSet<_> = targets.iter().map(|target| key(&target.path)).collect();
            let state = self.lock_state().clone();
            let results = ResultIndex::new(&state);
            empty_customers.retain(|entry| {
                !protected(&state, &self.data, &entry.path)
                    && !pending_archive(&state, &entry.path)
                    && !results.replaced(&entry.path)
                    && !existing.contains(&key(&entry.path))
            });
        }
        check()?;
        let mut operations = self.file_operations.lock().unwrap();
        check()?;
        let documents = if let Some(root) = root {
            self.cleanup_documents(root, None, &check)?
        } else {
            Vec::new()
        };
        check()?;
        let id = self.sequence.fetch_add(1, Ordering::SeqCst);
        let response = if request.is_some() {
            let results = targets.iter().filter(|target| target.directory).count();
            let mut counts = json!({"sources":targets.len() - results, "results": results, "documents":documents.len()});
            if !empty_customers.is_empty() {
                counts["empty"] = json!(empty_customers.len());
                targets.extend(empty_customers);
            }
            json!({"id":id,"counts":counts})
        } else {
            let items: Vec<_> = targets
                .iter()
                .map(|target| json!({"path":target.path,"directory":target.directory}))
                .collect();
            json!({"id":id,"items":items})
        };
        operations.insert(
            id,
            Plan::Delete {
                root: root.map(str::to_owned),
                targets,
                documents,
            },
        );
        Ok(response)
    }

    // 菜单只预检当前任务已核验的路径，不复用上一个任务的状态。实际删除仍重新建立快照并核对句柄。
    pub fn mobile_delete_options(
        &self,
        source: (&Path, bool),
        archive: (&Path, bool),
        output: (&Path, bool),
    ) -> Value {
        let available = |(path, verified): (&Path, bool)| {
            if path.as_os_str().is_empty() || matches!(path.try_exists(), Ok(false)) {
                return Ok(false);
            }
            {
                let state = self.lock_state();
                if protected(&state, &self.data, path) || pending_archive(&state, path) {
                    return Err("文件正在使用或位于受保护的目录，请检查相关任务。");
                }
            }
            // 与删除操作使用相同的共享方式，只探测访问权限，不设置删除标记。
            let _parents =
                pin_parents(path).map_err(|_| "无法核验文件所在目录，请检查目录权限或链接。")?;
            let file = open(path, true, FILE_SHARE_READ)
                .map_err(|_| "文件被占用或没有删除权限，请关闭占用程序后重试。")?;
            if !verified || identity(&file).is_err() {
                return Err("文件身份与登记记录不符，请重新选择原包。");
            }
            Ok(true)
        };
        let sources = available(source);
        // 允许只剩一个结果，但仍存在的 ZIP 和目录必须全部可用，避免部分删除。
        let results = available(archive).and_then(|zip| available(output).map(|dir| (zip, dir)));
        let (zip, dir) = results.as_ref().copied().unwrap_or_default();
        if sources == Ok(true) || zip || dir {
            let paths = [zip.then_some(archive.0), dir.then_some(output.0)];
            json!({
                "sources": sources == Ok(true), "results": zip || dir,
                "source_path": (sources == Ok(true)).then_some(source.0),
                "result_paths": paths.into_iter().flatten().collect::<Vec<_>>()
            })
        } else {
            let reason = sources
                .err()
                .or(results.err())
                .unwrap_or("文件已不存在，可从列表移除。");
            json!({"sources": false, "results": false, "reason": reason})
        }
    }

    pub fn task_delete_options(&self, ids: &[String]) -> Result<Value, String> {
        let _job = self.read_job()?;
        let candidates =
            self.delete_candidates(ids, None, Vec::new(), [true, true], ids.len() == 1, &|| {
                Ok(())
            })?;
        let sources = candidates.iter().any(|candidate| !candidate.result);
        if let [id] = ids {
            let mobile = self
                .lock_state()
                .tasks
                .iter()
                .find(|task| task.id == *id && task.mobile_log())
                .cloned();
            if let Some(task) = mobile {
                let archive = task
                    .client_archive
                    .as_ref()
                    .map_or(Path::new(""), |(path, _)| path.as_path());
                return Ok(self.mobile_delete_options(
                    (Path::new(&task.source), sources),
                    (archive, candidates.iter().any(|c| c.result && !c.directory)),
                    (
                        Path::new(&task.output),
                        candidates.iter().any(|c| c.directory),
                    ),
                ));
            }
        }
        Ok(deletion_options(&candidates))
    }

    pub fn batch_delete_options(&self, ids: &[String]) -> Result<Value, String> {
        let _job = self.read_job()?;
        let candidates =
            self.delete_candidates(ids, None, Vec::new(), [true, true], false, &|| Ok(()))?;
        let mut groups = BTreeMap::<String, Vec<DeleteCandidate>>::new();
        for mut candidate in candidates {
            if let Some(owner) = candidate.owner.take() {
                groups.entry(owner).or_default().push(candidate);
            }
        }
        Ok(groups
            .into_iter()
            .map(|(id, files)| (id, deletion_options(&files)))
            .collect())
    }

    /// 删除命令可能在身份校验、停止任务或实际删除时失败，返回前统一记录结果。
    pub fn log_deletion(&self, operation: &str, outcome: &Result<Value, String>) {
        match outcome {
            Ok(result) => {
                let completed = result["completed"].as_u64().unwrap_or(0);
                let failures = result["failures"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                self.log(&format!(
                    "{operation}：已删除 {completed} 项，失败 {} 项。",
                    failures.len()
                ));
                for failure in failures.iter().filter_map(Value::as_str) {
                    self.log(&format!("{operation}失败：{failure}"));
                }
            }
            Err(error) => self.log(&format!("{operation}失败：{error}")),
        }
    }

    // 批量入口即使只剩一行也不授予停止权限。按任务绑定各自的范围，
    // 不能让一行的原包选择扩大另一行的结果删除范围。
    pub fn batch_files(
        &self,
        scopes: BTreeMap<String, [bool; 2]>,
        execute: bool,
    ) -> Result<Value, String> {
        let _job = self.read_job()?;
        let ids: Vec<_> = scopes.keys().cloned().collect();
        let candidates =
            self.delete_candidates(&ids, None, Vec::new(), [true, true], false, &|| Ok(()))?;
        let mut options: BTreeMap<_, _> = ids.iter().map(|id| (id.clone(), [false; 2])).collect();
        let mut requested = Vec::new();
        for candidate in candidates {
            let Some(owner) = &candidate.owner else {
                continue;
            };
            let slot = usize::from(candidate.result);
            if let Some(allowed) = options.get_mut(owner) {
                allowed[slot] = true;
                if scopes[owner][slot] {
                    requested.push(candidate);
                }
            }
        }
        if !execute {
            return Ok(json!(options));
        }
        let _operations = self.file_operations.lock().unwrap();
        let mut failures = Vec::new();
        for (id, scope) in &scopes {
            if (0..2).any(|i| scope[i] && !options[id][i]) {
                failures.push(format!(
                    "所选文件已移除、改变或正在使用，请重新选择删除范围。任务：{id}"
                ));
            }
        }
        let mut targets = Vec::new();
        let mut seen = HashSet::new();
        for candidate in requested {
            if !seen.insert(key(&candidate.path)) {
                continue;
            }
            let path = candidate.path.clone();
            let check = || analyzer::check_cancel(&self.stopping);
            check()?;
            match self.snapshot_deletions(vec![candidate], &check, false) {
                Ok(valid) if !valid.is_empty() => {
                    targets.extend(valid);
                }
                Ok(_) => failures.push(format!("{}：文件身份已变化。", path.display())),
                Err(error) => failures.push(format!("{}：{error}", path.display())),
            }
        }
        let mut result =
            self.execute_delete(0, None, targets, false, None, RowPolicy::Batch(&scopes))?;
        result["failures"]
            .as_array_mut()
            .unwrap()
            .extend(failures.into_iter().map(Value::String));
        Ok(result)
    }

    pub fn delete_tasks(
        &self,
        ids: &[String],
        sources: bool,
        results: bool,
    ) -> Result<Value, String> {
        let _job = self.read_job()?;
        if ids.is_empty() || (!sources && !results) {
            return Err("请选择要删除的文件。".into());
        }

        // 先固定文件身份，再停止任务，避免等待写入结束期间冒用替换后的路径。
        let candidates = self.delete_candidates(
            ids,
            None,
            Vec::new(),
            [sources, results],
            ids.len() == 1,
            &|| Ok(()),
        )?;
        if let [id] = ids {
            self.stop_task(id)?;
        }
        let check = || {
            if self.stopping.load(Ordering::Relaxed) {
                return Err("程序正在退出。".into());
            }
            Ok(())
        };
        let missing = sources && !candidates.iter().any(|item| !item.result)
            || results && !candidates.iter().any(|item| item.result);
        let count = candidates.len();
        let targets = self.snapshot_deletions(candidates, &check, false)?;
        if missing || targets.len() != count {
            return Err("所选文件已移除、改变或正在使用，请重新选择删除范围。".into());
        }
        let _operations = self.file_operations.lock().unwrap();
        self.execute_delete(
            0,
            None,
            targets,
            false,
            None,
            RowPolicy::for_task(results && !sources),
        )
    }

    pub fn delete_transfer_files(
        &self,
        files: Vec<(PathBuf, paths::ReportInfo)>,
        output: Option<(PathBuf, String)>,
    ) -> Result<Value, String> {
        let _job = self.read_job()?;
        let mut candidates: Vec<_> = files
            .into_iter()
            .map(|(path, info)| DeleteCandidate {
                result: false,
                owner: None,
                path: path.clone(),
                directory: false,
                expected_source: None,
                expected_report: Some((path, info)),
                expected_directory: None,
            })
            .collect();
        if let Some((path, identity)) = output {
            candidates.push(DeleteCandidate {
                result: true,
                owner: None,
                path,
                directory: true,
                expected_source: None,
                expected_report: None,
                expected_directory: Some(identity),
            });
        }
        let _operations = self.file_operations.lock().unwrap();
        let targets = self.snapshot_deletions(
            candidates,
            &|| {
                if self.stopping.load(Ordering::Relaxed) {
                    return Err("程序正在退出。".into());
                }
                Ok(())
            },
            false,
        )?;
        if targets.is_empty() {
            return Err("所选文件已移除或被替换。".into());
        }
        self.execute_delete(0, None, targets, false, None, RowPolicy::Remove)
    }

    fn delete_candidates(
        &self,
        ids: &[String],
        root: Option<&str>,
        sources: Vec<DeleteCandidate>,
        [include_sources, include_results]: [bool; 2],
        stop_selected: bool,
        check: &impl Fn() -> Result<(), String>,
    ) -> Result<Vec<DeleteCandidate>, String> {
        // WinUI 已完成的结果可能与升级后同路径的失败行分开保存。仅核对本次选择的来源，
        // 且只有旧报告身份仍匹配时才加入手动删除范围。
        let selected: HashSet<_> = ids.iter().collect();
        let mut legacy_results = BTreeMap::new();
        if let Some(legacy) = self
            .legacy_data
            .as_ref()
            .filter(|_| root.is_none() && include_results)
        {
            let sources: HashSet<_> = self
                .lock_state()
                .tasks
                .iter()
                .filter(|task| {
                    selected.contains(&task.id) && task.historical && inactive_archive(task)
                })
                .map(|task| key(Path::new(&task.source)))
                .collect();
            if !sources.is_empty() {
                match legacy_import::read_history_matching(legacy, |path| {
                    sources.contains(&key(path))
                }) {
                    Ok(Some(history)) => {
                        legacy_results.extend(
                            history
                                .tasks
                                .into_iter()
                                .filter(|task| {
                                    task.state == "succeeded" && task.report_info.is_some()
                                })
                                .map(|task| (key(Path::new(&task.source)), task)),
                        );
                    }
                    Ok(None) => {}
                    Err(error) => self.log(&format!("无法核对 WinUI 解压结果：{error}")),
                }
            }
        }
        // 旧记录与磁盘身份的核验不占用任务锁，执行前用实时状态再次核对保护范围。
        let state = self.lock_state().clone();
        if let Some(root) = root
            && !state
                .config
                .watch_dirs
                .iter()
                .any(|p| p.eq_ignore_ascii_case(root))
        {
            return Err("监控目录已移除，请重新打开目录管理。".into());
        }
        let mut targets = Vec::new();
        let mut seen = HashSet::new();
        let results = ResultIndex::new(&state);
        let mut scan_outputs = watch::ScanOutputs::from_tasks(&state.tasks);
        let mut add = |path: PathBuf,
                       directory: bool,
                       expected_source: Option<watch::Signature>,
                       expected_report: Option<(PathBuf, paths::ReportInfo)>,
                       expected_directory: Option<String>,
                       task: Option<&Task>| {
            let owner = task.map(|t| t.id.as_str());
            if root.is_some_and(|root| {
                !scan_outputs.allowed(Path::new(root), &path)
                    || directory && !watch::directory_in_scope(Path::new(root), &path)
            }) || protected_except(&state, &self.data, &path, owner.filter(|_| stop_selected))
                || pending_archive(&state, &path)
                || directory && results.replaced(&path)
                || !seen.insert((
                    key(&path),
                    owner.filter(|_| root.is_none()).map(str::to_owned),
                ))
            {
                return;
            }
            targets.push(DeleteCandidate {
                result: directory
                    || root.is_none()
                        && task
                            .and_then(|t| t.client_archive.as_ref())
                            .is_some_and(|(archive, _)| *archive == path),
                owner: owner.map(str::to_owned),
                path,
                directory,
                expected_source,
                expected_report,
                expected_directory,
            });
        };
        for source in sources {
            check()?;
            add(source.path, false, None, source.expected_report, None, None);
        }
        for task in &state.tasks {
            check()?;
            if (root.is_none() || !ids.is_empty()) && !selected.contains(&task.id)
                || !stop_selected && task.active()
            {
                continue;
            }
            let stopping_task = Some(task);
            let result_task = if stop_selected {
                state.reanalysis.get(&task.id).unwrap_or(task)
            } else {
                task
            };
            if include_results
                && root.is_none_or(|root| {
                    watch::directory_in_scope(Path::new(root), Path::new(&result_task.output))
                })
                && let Some(output) = registered_result(result_task)
            {
                let evidence = verified_result_report(result_task);
                if result_task.client_output_id.is_none() && evidence.is_none() {
                    continue;
                }
                add(
                    output,
                    true,
                    None,
                    evidence,
                    result_task.client_output_id.clone(),
                    stopping_task,
                );
            } else if include_results && root.is_none() && inactive_archive(task) {
                let source = key(Path::new(&task.source));
                let related = legacy_results.get(&source).filter(|old| {
                    task.signature
                        .or_else(|| state.processed.get(&source).copied())
                        .is_none_or(|expected| old.signature == Some(expected))
                });
                if let Some((result, evidence)) = std::iter::once(task)
                    .chain(related)
                    .find_map(|result| verified_result_report(result).map(|proof| (result, proof)))
                {
                    let output = PathBuf::from(&result.output);
                    if !overlaps(&output, Path::new(&task.source)) {
                        add(output, true, None, Some(evidence), None, stopping_task);
                    }
                }
            }
            if (if root.is_some() {
                include_sources
            } else {
                include_results
            }) && (stop_selected || !task.active())
                && let Some((archive, identity)) = &task.client_archive
                && key(archive) != key(Path::new(&task.source))
                && root.is_none_or(|root| watch::file_in_scope(Path::new(root), archive))
                && paths::report_info(archive).ok().as_ref() == Some(identity)
            {
                add(
                    archive.clone(),
                    false,
                    None,
                    Some((archive.clone(), identity.clone())),
                    None,
                    stopping_task,
                );
            }
            if include_sources
                && (root.is_none()
                    || task.client_output_id.is_some()
                    || task.client_archive.is_some())
                && !task.directory
                && (stop_selected || !task.active())
                && root.is_none_or(|root| {
                    watch::file_in_scope(Path::new(root), Path::new(&task.source))
                })
                && let Ok(source) = paths::local_path(&task.source)
                && (analyzer::is_archive(&source) || task.mobile_log())
            {
                // 旧失败行可能缺少自己的签名，只在用户手动删除时使用同路径的成功记录。
                let expected = task.signature.or_else(|| {
                    if root.is_none()
                        && task.historical
                        && matches!(task.state.as_str(), "failed" | "interrupted")
                    {
                        state.processed.get(&key(&source)).copied()
                    } else {
                        None
                    }
                });
                // Beta.9 旧记录可能仍存着原路径的文件 ID。归档映射优先，
                // 不能在副本被替换后回退到大小、时间或原件身份。
                if let Some(record) = state
                    .archives
                    .values()
                    .find(|r| r.matches_destination(&source))
                {
                    if record.complete && record.checked_destination().is_ok() {
                        add(
                            source.clone(),
                            false,
                            None,
                            Some((source, record.copy_id.report_info()?)),
                            None,
                            stopping_task,
                        );
                    }
                    continue;
                }
                let info = paths::report_info(&source).ok();
                let trusted = info.filter(|info| {
                    task.source_info
                        .as_ref()
                        .is_none_or(|recorded| recorded == info)
                        && (task.source_info.is_some() || expected.is_some())
                        && expected.is_none_or(|signature| {
                            signature.matches_filetime(info.size, info.write_time)
                        })
                });
                if let Some(info) = trusted {
                    add(
                        source.clone(),
                        false,
                        expected,
                        Some((source, info)),
                        None,
                        stopping_task,
                    );
                }
            }
        }
        drop(state);
        Ok(targets)
    }

    fn snapshot_deletions(
        &self,
        mut targets: Vec<DeleteCandidate>,
        check: &impl Fn() -> Result<(), String>,
        cleanup: bool,
    ) -> Result<Vec<Deletion>, String> {
        // 子树可能很大。预览仅记录快照，确认时再用当前任务状态核对可删除范围。
        targets.sort_by(|left, right| left.path.cmp(&right.path));
        let mut pins = ParentPins::default();
        let targets = targets
            .into_iter()
            .map(
                |DeleteCandidate {
                     owner: _,
                     result: _,
                     path,
                     directory,
                     expected_source,
                     expected_report,
                     expected_directory,
                 }| {
                    let target = Deletion::with_pins(path, directory, &mut pins, cleanup, check)?;
                    // 将原包签名及旧报告身份绑定到实际预览快照，避免检查后、快照前被替换。
                    let (root, identity) = &target.tree[0];
                    let directory_matches = expected_directory.is_none_or(|expected| {
                        identity.directory
                            && format!(
                                "{:08X}:{:08X}:{:08X}",
                                identity.volume,
                                identity.number >> 32,
                                identity.number as u32
                            ) == expected
                    });
                    let source_matches = directory_matches
                        && expected_source.is_none_or(|signature| {
                            signature.matches_filetime(identity.size, identity.modified)
                        });
                    let report_matches = expected_report.is_none_or(|(report, expected)| {
                        let Ok(relative) = report.strip_prefix(&target.path) else {
                            return false;
                        };
                        if target.result_watch.is_some() {
                            return paths::report_info(&report).as_ref() == Ok(&expected);
                        }
                        let report_key = key(&root.join(relative));
                        target.tree.iter().any(|(path, info)| {
                            info.size == expected.size
                                && info.modified == expected.write_time
                                && key(path) == report_key
                                && !info.directory
                                && format!(
                                    "{:08X}:{:08X}:{:08X}",
                                    info.volume,
                                    info.number >> 32,
                                    info.number as u32
                                ) == expected.identity
                        })
                    });
                    Ok((source_matches && report_matches).then_some(target))
                },
            )
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| {
                if check().is_err() {
                    error
                } else if cleanup {
                    self.log(&format!("无法生成清理清单：{error}"));
                    "无法核对清理内容，请检查文件状态或查看运行日志后重试。".to_owned()
                } else {
                    error
                }
            })?;
        drop(pins);
        let targets: Vec<_> = targets.into_iter().flatten().collect();
        Ok(targets)
    }

    pub fn delete_confirm(&self, id: u64, sources: bool, results: bool) -> Result<Value, String> {
        self.delete_confirm_with_documents(id, sources, results, false)
    }

    pub fn delete_confirm_with_documents(
        &self,
        id: u64,
        sources: bool,
        results: bool,
        include_documents: bool,
    ) -> Result<Value, String> {
        self.confirm_cleanup(id, sources, results, include_documents, false)
    }

    pub fn confirm_cleanup(
        &self,
        id: u64,
        sources: bool,
        results: bool,
        include_documents: bool,
        empty: bool,
    ) -> Result<Value, String> {
        let _job = self.read_job()?;
        let mut operations = self.file_operations.lock().unwrap();
        let Some(Plan::Delete {
            root,
            targets,
            documents,
        }) = operations.plans.remove(&id)
        else {
            return Err("删除清单已失效，请重新确认。".into());
        };
        let mut targets = targets
            .into_iter()
            .filter(|target| {
                if target.empty_customer {
                    empty
                } else if target.directory {
                    results
                } else {
                    sources
                }
            })
            .collect::<Vec<_>>();
        // 混合目录清理在任何删除前先核对日志快照，不能先删文档再发现日志清单过期。
        if include_documents && !documents.is_empty() {
            let mut pins = ParentPins::default();
            for target in &mut targets {
                target.verify_preview(&mut pins, || analyzer::check_cancel(&self.stopping))?;
            }
        }
        let document_result = if include_documents {
            // 文档整批先复核；日志删除不能隐式包含文档。
            let total = documents.len();
            let mut last = Instant::now();
            Some(self.execute_document_deletions(documents, root.as_deref(), None, |finished,completed| {
                if finished == total || last.elapsed() >= Duration::from_millis(100) {
                    last = Instant::now();
                    (self.event)(json!({"event":"cleanup_progress","data":{"id":id,"stage":"documents","total":total,"finished":finished,"completed":completed}}));
                }
            })?)
        } else {
            None
        };
        let policy = RowPolicy::for_task(root.is_none() && results && !sources);
        match self.execute_delete(id, root, targets, true, None, policy) {
            Ok(mut result) => {
                if let Some(documents) = document_result {
                    result["completed"] = json!(
                        result["completed"].as_u64().unwrap_or(0)
                            + documents["completed"].as_u64().unwrap_or(0)
                    );
                    if let Some(failures) = result["failures"].as_array_mut() {
                        failures.extend(
                            documents["failures"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .cloned(),
                        );
                    }
                }
                Ok(result)
            }
            Err(error) => {
                if let Some(mut documents) = document_result {
                    documents["failures"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!(format!("日志清理未完成：{error}")));
                    Ok(documents)
                } else {
                    Err(error)
                }
            }
        }
    }

    fn execute_delete(
        &self,
        id: u64,
        root: Option<String>,
        targets: Vec<Deletion>,
        verify_preview: bool,
        cleanup_config: Option<&Config>,
        policy: RowPolicy<'_>,
    ) -> Result<Value, String> {
        let automatic = cleanup_config.is_some();
        let mut targets = targets;
        if targets.is_empty() && automatic {
            return Ok(json!({"completed": 0, "failures": []}));
        }
        let changed = "文件内容、身份或任务状态已变化，本批未执行，请重新确认。";
        let total = targets.len();
        let verify_started = Instant::now();
        let mut last_verify = verify_started;
        let mut pins = ParentPins::default();
        // 菜单删除在授权后建立快照。仅独立预览需要再次遍历，删除本身始终核对句柄身份。
        for (index, target) in targets.iter_mut().filter(|_| verify_preview).enumerate() {
            if root.is_some() && (index == 0 || last_verify.elapsed() >= Duration::from_millis(100))
            {
                (self.event)(
                    json!({"event":"cleanup_progress","data":{"id":id,"stage":"verify","total":total,"finished":index}}),
                );
                last_verify = Instant::now();
            }
            if let Err(error) =
                target.verify_preview(&mut pins, || analyzer::check_cancel(&self.stopping))
            {
                self.log(&format!(
                    "无法复核清理清单 {}：{error}",
                    target.path.display()
                ));
                return Err(changed.into());
            }
        }
        drop(pins);
        // 主窗口删除没有显式监控根。在移除记录前先核对目标所属的客户目录，
        // 不把用户手动选入的任意日志所在目录当作可删除的客户目录。
        let mut customers = HashSet::new();
        if root.is_none() {
            client_downloads(&self.data, &mut customers);
        }
        let mut live = self.lock_state();
        live.deleting = true;
        let state = live.clone();
        drop(live);
        let _admission = DeletionGuard(self);
        if root.is_none() {
            for task in &state.tasks {
                if !task.directory
                    && let Some(directory) = Path::new(&task.source).parent()
                {
                    remember_customer(&mut customers, directory, &task.customer);
                }
            }
        }
        if root.as_ref().is_some_and(|root| {
            !state
                .config
                .watch_dirs
                .iter()
                .any(|p| p.eq_ignore_ascii_case(root))
        }) {
            return Err("监控目录已移除，未执行清理。".into());
        }
        let results = ResultIndex::new(&state);
        let mut scan_outputs = watch::ScanOutputs::from_tasks(&state.tasks);
        let mut blocked = |target: &Deletion| {
            protected(&state, &self.data, &target.path)
                || root.as_ref().is_some_and(|root| {
                    !scan_outputs.allowed(Path::new(root), &target.path)
                        || target.directory
                            && !watch::directory_in_scope(Path::new(root), &target.path)
                })
                || pending_archive(&state, &target.path)
                || target.directory && results.replaced(&target.path)
        };
        if let Some(config) = cleanup_config {
            if !state.config.cleanup_enabled
                || state.config.cleanup_kinds != config.cleanup_kinds
                || state.config.retention_days != config.retention_days
            {
                return Ok(json!({"completed": 0, "failures": []}));
            }
            let before = now()
                .saturating_sub(u64::from(state.config.retention_days.clamp(1, 90)) * 86_400_000);
            targets.retain(|target| {
                (filetime_ms(target.tree[0].1.modified) < before
                    || target.directory
                        && state.tasks.iter().any(|task| {
                            task.time < before
                                && task.state == "succeeded"
                                && !task.directory
                                && key(Path::new(&task.output)) == key(&target.path)
                        }))
                    && !blocked(target)
                    && !state.tasks.iter().any(|task| {
                        task.time >= before
                            && [
                                Some(Path::new(&task.source)),
                                Some(Path::new(&task.output)),
                                task.client_archive.as_ref().map(|(path, _)| path.as_path()),
                            ]
                            .into_iter()
                            .flatten()
                            .any(|path| {
                                !path.as_os_str().is_empty() && contains(&target.path, path)
                            })
                    })
            });
        }
        let targets = normalize_targets(targets);
        for target in &targets {
            if blocked(target) {
                self.log(&format!("清理资格已变化：{}", target.path.display()));
                return Err(changed.into());
            }
        }
        let mut deleted_files = HashSet::new();
        let mut deleted_outputs = HashSet::new();
        let mut failures = Vec::new();
        let verify_ms = verify_started.elapsed().as_secs_f64() * 1000.;
        let delete_started = Instant::now();
        let progress = |finished, completed| {
            if root.is_none() && total > 1 {
                (self.event)(
                    json!({"event":"batch_progress","data":{"finished":finished,"total":total}}),
                );
            }
            if root.is_some() && !automatic {
                (self.event)(
                    json!({"event":"cleanup_progress","data":{"id":id,"stage":"delete","total":total,"finished":finished,"completed":completed}}),
                );
            }
        };
        let mut last_progress = delete_started;
        let mut pins = ParentPins::default();
        let mut empty_children = BTreeMap::new();
        let mut deleted = 0;
        progress(0, 0);
        for (index, target) in targets.into_iter().enumerate() {
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }
            match target.delete_with_pins(&mut pins) {
                Ok(()) => {
                    deleted += 1;
                    if let (Some(parent), Some(identity)) =
                        (target.path.parent(), target.parent_identity)
                        && let Some(directory) = parent.parent()
                        && root.as_ref().map_or_else(
                            || {
                                customers.contains(&key(parent))
                                    && state
                                        .config
                                        .watch_dirs
                                        .iter()
                                        .any(|p| key(Path::new(p)) == key(directory))
                            },
                            |root| key(directory) == key(Path::new(root)),
                        )
                        && watch::allowed(directory, parent)
                        && let Some(exact) = target.tree[0].0.parent()
                    {
                        empty_children
                            .entry(parent.to_owned())
                            .or_insert((exact.to_owned(), identity));
                    }
                    if !target.directory {
                        deleted_files.insert(key(&target.path));
                    } else if !target.empty_customer {
                        deleted_outputs.insert(key(&target.path));
                    }
                }
                Err(error) => failures.push(format!("{}：{error}", target.path.display())),
            }
            if index + 1 == total || last_progress.elapsed() >= Duration::from_millis(100) {
                progress(index + 1, deleted);
                last_progress = Instant::now();
            }
        }
        drop(pins);
        for (path, (exact, expected)) in empty_children {
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }
            if protected(&state, &self.data, &path) || pending_archive(&state, &path) {
                continue;
            }
            // 按预览时固定的父目录身份收尾。只请求删除空目录，Windows 会拒绝
            // 删除这一刻仍含预留文件或并发新增文件的目录。
            if let Err(error) = remove_empty_cleanup_child(&exact, &expected) {
                failures.push(format!("{}：{error}", path.display()));
            }
        }
        let delete_ms = delete_started.elapsed().as_secs_f64() * 1000.;
        // 只把已成功删除的目标合入最新状态，不能覆盖并发完成的其它分析。
        let mut state = self.lock_state();
        let mut removed = Vec::new();
        let mut changed_rows = false;
        state.tasks.retain_mut(|task| {
            let result_deleted = !deleted_outputs.is_empty()
                && !task.output.is_empty()
                && Path::new(&task.output)
                    .ancestors()
                    .any(|p| deleted_outputs.contains(&key(p)));
            let keep = match policy {
                RowPolicy::Remove => false,
                RowPolicy::Keep => true,
                RowPolicy::Batch(scopes) => {
                    scopes.get(&task.id) != Some(&[true, true])
                        || !deleted_files.contains(&key(Path::new(&task.source)))
                }
            };
            let source_deleted = deleted_files.contains(&key(Path::new(&task.source)));
            let mobile = task.mobile_log();
            let archive_deleted = task
                .client_archive
                .as_ref()
                .is_some_and(|(p, _)| deleted_files.contains(&key(p)));
            if !result_deleted && !source_deleted && !archive_deleted {
                return true;
            }
            let archive_left = !archive_deleted
                && task
                    .client_archive
                    .as_ref()
                    .is_some_and(|(p, info)| paths::report_info(p).as_ref() == Ok(info));
            if mobile
                && !archive_left
                && (result_deleted || registered_result(task).is_none())
                && (source_deleted || !Path::new(&task.source).exists())
            {
                removed.push(task.id.clone());
                return false;
            }
            if result_deleted && (keep || mobile && (!source_deleted || archive_left)) {
                task.output.clear();
                task.capture = None;
                task.report.clear();
                task.smart = None;
                task.report_info = None;
                task.legacy_report_info = None;
                if mobile {
                    task.stage = "解密结果已删除".into();
                    task.summary.clone_from(&task.stage);
                } else {
                    task.report_unavailable = "解压结果已删除，请重新分析。".into();
                }
                changed_rows = true;
                self.emit_task(task);
            } else if result_deleted || task.output.is_empty() && source_deleted && !archive_left {
                removed.push(task.id.clone());
                return false;
            }
            true
        });
        let save = if !changed_rows && removed.is_empty() {
            Ok(())
        } else {
            self.persist(&mut state)
        };
        for id in removed {
            (self.event)(json!({"event":"removed","data":id}));
        }
        save?;
        Ok(
            json!({"completed":deleted,"failures":failures,"verify_ms":verify_ms,"delete_ms":delete_ms,
                "deleted_sources":deleted_files.len(),"deleted_results":deleted_outputs.len()}),
        )
    }

    fn cleanup_client_files(&self, customers: &mut HashSet<String>) -> ClientFiles {
        let mut files = client_downloads(&self.data, customers);
        let state = self.lock_state();
        for task in &state.tasks {
            if !task.directory
                && let Some(directory) = Path::new(&task.source).parent()
            {
                remember_customer(customers, directory, &task.customer);
            }
            if task.client_output_id.is_some()
                && let Some(identity) = &task.source_info
            {
                // 普通 ZIP 也能手动解压。仅凭成功任务不足以判定为 PC 原包。
                let kind = task.client_archive.as_ref().map(|_| CleanupKind::Mobile);
                files
                    .entry(key(Path::new(&task.source)))
                    .or_insert_with(|| (kind, identity.clone()));
            }
            if let Some((archive, identity)) = &task.client_archive {
                files.insert(key(archive), (Some(CleanupKind::Mobile), identity.clone()));
            }
        }
        files
    }

    pub fn cleanup_expired(&self) -> Result<(), String> {
        let _job = self.read_job()?;
        let Ok(mut operations) = self.file_operations.try_lock() else {
            return Ok(());
        };
        let config = self.configuration();
        operations
            .cleanup
            .retain(|root, _| config.watch_dirs.contains(root));
        if !config.cleanup_enabled || config.cleanup_kinds.is_empty() {
            operations.cleanup.clear();
            return Ok(());
        }
        let client_files = self.cleanup_client_files(&mut HashSet::new());
        for root in &config.watch_dirs {
            let cursor = operations.cleanup.entry(root.clone()).or_default();
            let deadline = Instant::now() + Duration::from_secs(25);
            let check = || {
                if self.stopping.load(Ordering::Relaxed) || Instant::now() >= deadline {
                    return Err("自动清理扫描超时或已取消。".into());
                }
                Ok(())
            };
            let result = (|| {
                // 结果直接从可核验的登记分页，默认范围不再为找到结果遍历整个磁盘。
                let mut ids = Vec::new();
                if config.cleanup_kinds.contains(&CleanupKind::Results) {
                    let state = self.lock_state();
                    ids = state
                        .tasks
                        .iter()
                        .filter(|task| {
                            !task.directory
                                && !task.output.is_empty()
                                && task.state == "succeeded"
                                && watch::directory_in_scope(
                                    Path::new(root),
                                    Path::new(&task.output),
                                )
                                && cursor
                                    .after_task
                                    .as_ref()
                                    .is_none_or(|last| task.id > *last)
                        })
                        .map(|task| task.id.clone())
                        .collect();
                    ids.sort_unstable();
                    let more = ids.len() > 64;
                    ids.truncate(64);
                    cursor.after_task = if more { ids.last().cloned() } else { None };
                }
                let before = now()
                    .saturating_sub(u64::from(config.retention_days.clamp(1, 90)) * 86_400_000);
                let sources = cleanup_candidates(
                    Path::new(root),
                    &client_files,
                    self.scan_outputs(),
                    Some((&config.cleanup_kinds, before)),
                    cursor,
                    &check,
                    &mut |_, _| Ok(()),
                )?;
                let candidates = self.delete_candidates(
                    &ids,
                    Some(root),
                    sources,
                    [false, !ids.is_empty()],
                    false,
                    &check,
                )?;
                // 登记结果还需结合任务时间核对，实际删除前重新检查保留期。
                let expired_outputs: HashSet<_> = self
                    .lock_state()
                    .tasks
                    .iter()
                    .filter(|task| {
                        task.time < before && task.state == "succeeded" && !task.directory
                    })
                    .map(|task| key(Path::new(&task.output)))
                    .collect();
                let mut targets = Vec::new();
                for candidate in candidates {
                    if check().is_err() {
                        break;
                    }
                    if !(candidate.directory && expired_outputs.contains(&key(&candidate.path))
                        || fs::symlink_metadata(&candidate.path)
                            .is_ok_and(|metadata| filetime_ms(metadata.last_write_time()) < before))
                    {
                        continue;
                    }
                    // 一个受保护或无法读取的目标不影响其他独立日志的按期清理。
                    match self.snapshot_deletions(vec![candidate], &check, false) {
                        Ok(valid) => targets.extend(valid),
                        Err(error) => self.log(&format!("无法核对自动清理目标：{error}")),
                    }
                }
                self.execute_delete(
                    0,
                    Some(root.clone()),
                    targets,
                    false,
                    Some(&config),
                    RowPolicy::Remove,
                )
            })();
            match result {
                Ok(result) => {
                    for reason in result["failures"].as_array().into_iter().flatten() {
                        self.log(&format!(
                            "自动清理未完成：{}",
                            reason.as_str().unwrap_or_default()
                        ));
                    }
                }
                Err(error) => self.log(&format!("自动清理未完成：{error}")),
            }
            if config.cleanup_kinds.contains(&CleanupKind::FlashingLink) {
                let outcome = self
                    .cleanup_documents(root, Some(&config), &check)
                    .and_then(|documents| {
                        self.execute_document_deletions(
                            documents,
                            Some(root),
                            Some(&config),
                            |_, _| {},
                        )
                    });
                self.log_deletion("自动清理刷机包链接文档", &outcome);
            }
        }
        Ok(())
    }

    pub fn cancel_plan(&self, id: u64) {
        self.file_operations.lock().unwrap().plans.remove(&id);
    }

    pub fn cancel_archive(&self) {
        self.archive_cancel.store(true, Ordering::SeqCst);
    }

    pub fn archive_preview(&self, ids: &[String], path: Option<&str>) -> Result<Value, String> {
        let _job = self.read_job()?;
        let mut operations = self.file_operations.lock().unwrap();
        let state = self.lock_state().clone();
        let directory = paths::local_path(&state.config.archive_dir)
            .map_err(|_| "请先在目录管理中设置可访问的归档文件夹。")?;
        if !directory.is_dir() {
            return Err("归档位置不是文件夹。".into());
        }
        let mut inputs = Vec::new();
        if let Some(path) = path {
            let input = paths::local_path(path)?;
            if input.is_dir() {
                let mut sources = BTreeMap::new();
                for task in &state.tasks {
                    if Path::new(&task.output) == input
                        && registered_result(task).as_deref() == Some(&input)
                    {
                        sources.insert(key(Path::new(&task.source)), task.source.clone());
                    }
                }
                if sources.len() != 1 {
                    return Err("无法从此结果目录唯一定位原包。".into());
                }
                inputs.extend(sources.into_values().map(PathBuf::from));
            } else {
                inputs.push(input);
            }
        }
        inputs.extend(
            state
                .tasks
                .iter()
                .filter(|t| ids.contains(&t.id))
                .map(|t| PathBuf::from(&t.source)),
        );
        inputs.sort_by_key(|p| key(p));
        inputs.dedup_by(|a, b| key(a) == key(b));
        let timestamp = time::OffsetDateTime::now_local()
            .unwrap_or_else(|_| time::OffsetDateTime::now_utc())
            .format(&time::macros::format_description!(
                "[year][month][day]_[hour][minute][second]"
            ))
            .map_err(|e| format!("无法获取归档时间：{e}"))?;
        let mut targets = Vec::<ArchiveItem>::new();
        let mut items = Vec::new();
        for source in inputs {
            let plan = (|| {
                if let Some(record) = state.archives.values().find(|r| {
                    !r.complete
                        && [r.original.as_path(), r.destination.as_path()]
                            .iter()
                            .any(|p| key(p) == key(&source))
                }) {
                    return Ok(ArchiveItem {
                        source: record.original.clone(),
                        target: record.destination.clone(),
                        serial: String::new(),
                        original_id: record.original_id.clone(),
                        resume: Some(record.clone()),
                    });
                }
                check_archive(&state, &self.data, &source, &directory)?;
                let original_id = inspect(&source)?;
                let original_info = original_id.report_info()?;
                if state.tasks.iter().any(|task| {
                    key(Path::new(&task.source)) == key(&source)
                        && (task
                            .source_info
                            .as_ref()
                            .is_some_and(|info| info != &original_info)
                            || task.signature.is_some_and(|sig| {
                                !sig.matches_filetime(original_info.size, original_info.write_time)
                            }))
                }) {
                    return Err("原包与登记身份不符，请重新选择日志。".into());
                }
                let serial = archive_serial(&source, &self.stopping)?;
                let folder = format!("{serial}_{timestamp}");
                let mut dest = directory.join(&folder);
                for index in 2.. {
                    if !dest
                        .try_exists()
                        .map_err(|e| format!("无法核对归档目标：{e}"))?
                        && !targets
                            .iter()
                            .any(|item| item.target.parent() == Some(&dest))
                    {
                        break;
                    }
                    dest = directory.join(format!("{folder}_{index}"));
                }
                let target = dest.join(source.file_name().ok_or("无法识别原包文件名。")?);
                Ok::<_, String>(ArchiveItem {
                    source: source.clone(),
                    target,
                    serial,
                    original_id,
                    resume: None,
                })
            })();
            match plan {
                Ok(item) => {
                    items.push(json!({"path":item.source,"target":item.target,"serial":item.serial,"resume":item.resume.is_some()}));
                    targets.push(item);
                }
                Err(error) => items.push(json!({"path":source,"error":error})),
            }
        }
        let id = self.sequence.fetch_add(1, Ordering::SeqCst);
        operations.insert(
            id,
            Plan::Archive {
                directory: state.config.archive_dir.clone(),
                location: inspect(&directory)?,
                targets,
            },
        );
        Ok(json!({"id":id,"items":items}))
    }

    pub fn archive_confirm(&self, id: u64) -> Result<Value, String> {
        let _job = self.read_job()?;
        let mut operations = self.file_operations.lock().unwrap();
        let Some(Plan::Archive {
            directory,
            location,
            targets,
        }) = operations.plans.remove(&id)
        else {
            return Err("归档清单已失效，请重新确认。".into());
        };
        let path = Path::new(&directory);
        let _parents = pin_parents(path)?;
        let directory_handle = open(path, false, FILE_SHARE_READ | FILE_SHARE_WRITE)?;
        let actual = identity(&directory_handle)?;
        if !actual.directory || actual.volume != location.volume || actual.number != location.number
        {
            return Err("归档目录在确认前已被替换，未移动任何原包。".into());
        }
        self.archive_cancel.store(false, Ordering::SeqCst);
        let mut failures = Vec::new();
        let mut completed = 0;
        for item in targets {
            if self.archive_cancel.load(Ordering::SeqCst) || self.stopping.load(Ordering::SeqCst) {
                failures.push("已取消归档。".into());
                break;
            }
            if self.lock_state().config.archive_dir != directory {
                return Err("归档设置已变化，请重新确认。".into());
            }
            match self.archive_one(&item, Path::new(&directory)) {
                Ok(()) => completed += 1,
                Err(error) => failures.push(format!("{}：{error}", item.source.display())),
            }
        }
        Ok(json!({"completed":completed,"failures":failures}))
    }

    fn archive_one(&self, item: &ArchiveItem, directory: &Path) -> Result<(), String> {
        let source = &item.source;
        let dest = &item.target;
        let record_key = key(source);
        let _source_parents = pin_parents(source)?;
        let mut original =
            if item.resume.is_some() && !source.try_exists().map_err(|e| e.to_string())? {
                None
            } else {
                let file = open(source, true, FILE_SHARE_READ)?;
                if identity(&file)? != item.original_id {
                    return Err("原包已变化，请重新确认。".into());
                }
                Some(file)
            };
        if let Some(prior) = &item.resume {
            let state = self.lock_state();
            if !state
                .archives
                .get(&record_key)
                .is_some_and(|r| !r.complete && r.copy_id == prior.copy_id)
                || inspect(dest)? != prior.copy_id
                || protected(&state, &self.data, source)
            {
                return Err("无法核对待完成归档，已保留文件。".into());
            }
        } else {
            check_archive(&self.lock_state(), &self.data, source, directory)?;
            let target_parent = dest.parent().ok_or("无效的归档位置。")?;
            let _directory = pin_parents(target_parent)?;
            fs::create_dir(target_parent)
                .map_err(|e| format!("归档目标已被占用或无法创建，请重新确认：{e}"))?;
            let _target = pin_parents(dest)?;
            let mut copy = OpenOptions::new()
                .write(true)
                .read(true)
                .create_new(true)
                .access_mode(FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE)
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(dest)
                .map_err(|e| format!("无法创建归档副本：{e}"))?;
            let mut buffer = vec![0; 1024 * 1024];
            let mut bytes = 0;
            let copied = (|| {
                let original = original.as_mut().ok_or("原包不存在。")?;
                loop {
                    if self.archive_cancel.load(Ordering::SeqCst)
                        || self.stopping.load(Ordering::SeqCst)
                    {
                        return Err("已取消复制，原包已保留。".into());
                    }
                    let n = original
                        .read(&mut buffer)
                        .map_err(|e| format!("读取原包失败：{e}"))?;
                    if n == 0 {
                        break;
                    }
                    copy.write_all(&buffer[..n])
                        .map_err(|e| format!("写入归档副本失败：{e}"))?;
                    bytes += n as u64;
                    (self.event)(
                        json!({"event":"archive_progress","data":{"path":source,"bytes":bytes,"total":item.original_id.size}}),
                    );
                }
                copy.sync_all().map_err(|e| format!("归档未能落盘：{e}"))?;
                let copy_id = identity(&copy)?;
                if copy_id.size != item.original_id.size {
                    return Err("归档副本大小与原包不符。".into());
                }
                Ok::<_, String>(copy_id)
            })();
            let copy_id = match copied {
                Ok(value) => value,
                Err(error) => {
                    let _ = mark_deleted(&copy);
                    return Err(error);
                }
            };
            // 复制及磁盘刷新仅持文件操作互斥和父链/文件句柄，发布映射前复核并发变化。
            let mut state = self.lock_state();
            if state.config.archive_dir != directory.to_string_lossy()
                || check_archive(&state, &self.data, source, directory).is_err()
                || self.archive_cancel.load(Ordering::SeqCst)
                || self.stopping.load(Ordering::SeqCst)
            {
                let _ = mark_deleted(&copy);
                return Err("已取消或归档条件已变化，原包已保留。".into());
            }
            let copy_info = copy_id.report_info()?;
            let old_tasks = state.tasks.clone();
            state.archives.insert(
                record_key.clone(),
                ArchiveRecord {
                    original: source.clone(),
                    destination: dest.clone(),
                    original_id: item.original_id.clone(),
                    copy_id,
                    complete: false,
                },
            );
            for task in &mut state.tasks {
                if key(Path::new(&task.source)) == record_key {
                    task.source = dest.to_string_lossy().into_owned();
                    task.source_info = Some(copy_info.clone());
                    task.signature = watch::Signature::read(dest).ok();
                    task.suppress_auto_open = true;
                }
            }
            if let Err(error) = self.persist(&mut state) {
                state.tasks = old_tasks;
                state.archives.remove(&record_key);
                let _ = mark_deleted(&copy);
                return Err(error);
            }
            for task in state
                .tasks
                .iter()
                .filter(|t| key(Path::new(&t.source)) == key(dest))
            {
                self.emit_task(task);
            }
        }
        // 先持有已登记副本读句柄，再按原包句柄删除，避免按可被替换的路径操作。
        let _target = pin_parents(dest)?;
        let copy = open(dest, false, FILE_SHARE_READ)?;
        let mut state = self.lock_state();
        if state.config.archive_dir != directory.to_string_lossy()
            || protected(&state, &self.data, source)
            || identity(&copy)?
                != state
                    .archives
                    .get(&record_key)
                    .ok_or("归档记录已变化。")?
                    .copy_id
        {
            return Err("已登记的副本发生变化，原包已保留。".into());
        }
        if self.archive_cancel.load(Ordering::SeqCst) || self.stopping.load(Ordering::SeqCst) {
            return Err("已保留完整副本和原包，可继续归档。".into());
        }
        if let Some(file) = original {
            mark_deleted(&file)?;
            drop(file);
        }
        state.archives.get_mut(&record_key).unwrap().complete = true;
        if let Err(error) = self.persist(&mut state) {
            state.archives.get_mut(&record_key).unwrap().complete = false;
            return Err(error);
        }
        Ok(())
    }
}

// 只在 file_operations 互斥内使用。所有提前返回也必须恢复队列准入。
struct DeletionGuard<'a>(&'a Engine);
impl Drop for DeletionGuard<'_> {
    fn drop(&mut self) {
        self.0.lock_state().deleting = false;
        self.0.ready.notify_all();
    }
}

fn check_archive(
    state: &State,
    data: &Path,
    source: &Path,
    destination: &Path,
) -> Result<(), String> {
    let local = paths::local_path(&source.to_string_lossy())?;
    if key(&local) != key(source)
        || !addable_file(&local)
        || contains(destination, source)
        || state
            .archives
            .values()
            .any(|record| record.matches_destination(source))
        || protected(state, data, source)
        || pending_archive(state, source)
        || state.tasks.iter().any(|task| {
            key(Path::new(&task.source)) == key(source) && (task.state == "failed" || task.active())
        })
    {
        return Err("该对象无法归档：需为可访问的原包，且未失败、未归档、未参与活动任务。".into());
    }
    Ok(())
}

fn addable_file(path: &Path) -> bool {
    path.is_file() && analyzer::is_archive(path) && !crate::client_zip::is_zip(path)
}

fn archive_serial(path: &Path, cancel: &std::sync::atomic::AtomicBool) -> Result<String, String> {
    let file = File::open(path).map_err(|e| format!("无法读取源包：{e}"))?;
    let mut archive = tar::Archive::new(MultiGzDecoder::new(file).take(8 * 1024 * 1024 * 1024));
    let mut serial = None;
    if let Ok(entries) = archive.entries() {
        for entry in entries.take(100_000) {
            analyzer::check_cancel(cancel)?;
            let Ok(entry) = entry else {
                break;
            };
            if !entry.header().entry_type().is_file() || entry.size() > 1024 * 1024 {
                continue;
            }
            if entry
                .path()
                .ok()
                .and_then(|p| paths::archive_member(&p.to_string_lossy()).ok())
                .and_then(|p| {
                    p.file_name()
                        .map(|n| n.eq_ignore_ascii_case("sysinfo.json"))
                })
                != Some(true)
            {
                continue;
            }
            if let Ok(data) = serde_json::from_reader::<_, Value>(entry.take(1024 * 1024))
                && let Some(sn) = data["sn"].as_str().map(str::trim).filter(|s| !s.is_empty())
            {
                if serial.as_ref().is_some_and(|old| old != sn) {
                    return Err("源包包含冲突的设备序列号。".into());
                }
                serial = Some(sn.to_owned());
            }
        }
    }
    let serial = serial
        .or_else(|| {
            let name = path.file_name()?.to_str()?;
            let captures =
                crate::parser_regex!(r"(?i)^diag_([^_]+)_\d{10}(?:[_\-.]|$)").captures(name)?;
            Some(captures[1].to_owned())
        })
        .ok_or("无法识别设备序列号。")?;
    if !serial
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        || serial.len() > 128
        || paths::archive_member(&serial).is_err()
    {
        return Err("设备序列号不能安全用作目录名。".into());
    }
    Ok(serial)
}
