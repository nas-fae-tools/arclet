//! 独立文档不是分析任务。文件互斥在 state 锁之前取得，且不跨网络等待。
use super::{DragFile, Engine, State, file_operations as files, now, paths, watch};
use crate::flashing::normalize_serial;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::Storage::FileSystem::*;

#[derive(Clone, Serialize, Deserialize)]
pub struct Document {
    pub id: String,
    pub serial: String,
    pub customer: String,
    pub path: PathBuf,
    pub generated_at: u64,
    pub identity: paths::ReportInfo,
    #[serde(default)]
    pub hidden: bool,
}

/// 只由核心创建；覆盖确认绑定这个对象，前端不能传入自己的可信身份。
pub struct DocumentSave {
    serial: String,
    customer: String,
    path: PathBuf,
    expected: Option<files::Identity>,
    directory_identity: String,
    _parents: Vec<File>,
}

#[derive(Clone)]
pub(super) struct DocumentDeletion {
    document: Document,
    parent_identity: String,
}

fn deletion(document: &Document) -> Result<DocumentDeletion, String> {
    let _file = checked(&document.path, &document.identity)?;
    Ok(DocumentDeletion {
        document: document.clone(),
        parent_identity: paths::directory_identity(
            document.path.parent().ok_or("文档父目录无效。")?,
        )?,
    })
}

impl DocumentSave {
    pub fn same_target(&self, other: &Self) -> bool {
        self.serial == other.serial
            && self.customer == other.customer
            && watch::key(&self.path) == watch::key(&other.path)
            && self.expected == other.expected
            && self.directory_identity == other.directory_identity
    }
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn needs_overwrite(&self) -> bool {
        self.expected.is_some()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Publication {
    document: Document,
    directory_identity: String,
    temporary: PathBuf,
    backup: PathBuf,
    previous: Option<files::Identity>,
}

pub(super) fn publication_overlaps(publication: &Publication, path: &Path) -> bool {
    [
        &publication.document.path,
        &publication.temporary,
        &publication.backup,
    ]
    .iter()
    .any(|candidate| files::overlaps(candidate, path))
}

fn metadata(path: &Path) -> Result<Option<files::Identity>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.is_file() {
                return Err("文档目标不是普通文件，请更换保存位置。".into());
            }
            files::identity(&files::open(path, false, FILE_SHARE_READ)?).map(Some)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("无法核对文档目标，请检查目录权限或文件占用。".into()),
    }
}

fn checked(path: &Path, expected: &paths::ReportInfo) -> Result<DragFile, String> {
    DragFile::checked(path, expected)
        .map_err(|_| "文档已丢失、被编辑或替换，或正在使用；请核对文件后重试。".into())
}

pub(super) fn visible(documents: &[Document], verify: bool, stopping: &AtomicBool) -> Vec<Value> {
    documents
        .iter()
        .filter(|document| !document.hidden)
        .take_while(|_| !stopping.load(Ordering::Relaxed))
        .map(|document| {
            let mut row = serde_json::to_value(document).expect("文档元数据可序列化");
            row["kind"] = json!("flashing_link");
            if verify {
                row["unavailable"] = json!(checked(&document.path, &document.identity).err());
            }
            row
        })
        .collect()
}

// 使用源句柄改名且绝不覆盖目标。旧目标先以已核验句柄移到随机备份名，
// 此后目标若被其它进程占用，新文档发布失败，不能覆盖这个新对象。
fn rename_handle(file: &File, target: &Path) -> Result<(), String> {
    let name: Vec<_> = target.as_os_str().encode_wide().collect();
    // Windows 要求结构体的完整长度，不能只计算 FileName 的字段偏移；短备份名
    // 否则可能落在结构体尾部对齐空间内并返回 ERROR_INVALID_NAME。
    let length = std::mem::size_of::<FILE_RENAME_INFO>() + name.len() * 2;
    let mut buffer = vec![0u64; length.div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).Anonymous.ReplaceIfExists = 0;
        (*info).RootDirectory = std::ptr::null_mut();
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(name.as_ptr(), (*info).FileName.as_mut_ptr(), name.len());
        if SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            length as u32,
        ) == 0
        {
            return Err(format!(
                "文档发布未完成，请检查文件占用或重新确认同名文件：{}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

fn remove_identity(path: &Path, expected: &files::Identity) -> Result<(), String> {
    let _parents = files::pin_parents(path)?;
    let file = files::open(path, true, FILE_SHARE_READ)?;
    if &files::identity(&file)? != expected {
        return Err("文档临时文件已变化，已保留供人工核对。".into());
    }
    files::mark_deleted(&file)
}

impl Engine {
    fn document_admission(&self, state: &State, path: &Path) -> Result<(), String> {
        self.document_protection(state, path)?;
        let parent = path.parent().ok_or("文档位置无效。")?;
        let valid = state.config.watch_dirs.iter().any(|root| {
            watch::key(Path::new(root)) == watch::key(parent)
                || parent.parent().is_some_and(|outer| {
                    watch::key(Path::new(root)) == watch::key(outer)
                        && watch::allowed(outer, parent)
                        && !crate::analyzer::output_for_scan(parent)
                })
        });
        if !valid {
            return Err("文档下载目录已移除，请重新选择监控目录。".into());
        }
        Ok(())
    }

    fn document_protection(&self, state: &State, path: &Path) -> Result<(), String> {
        if self.stopping.load(Ordering::SeqCst) || self.updating.load(Ordering::SeqCst) {
            return Err("程序正在退出或准备更新，请稍后重试保存文档。".into());
        }
        // 此处只豁免本路径的旧文档登记，不能豁免日志输入、活动传输或未完成发布。
        let mut protections = state.clone();
        protections
            .documents
            .retain(|document| watch::key(&document.path) != watch::key(path));
        if files::protected(&protections, &self.data, path) || files::pending_archive(state, path) {
            return Err("文档位置与活动任务或受保护目录冲突，请更换位置。".into());
        }
        Ok(())
    }

    pub fn prepare_document(
        &self,
        root: &str,
        customer: &str,
        serial: &str,
    ) -> Result<DocumentSave, String> {
        let _job = self.read_job()?;
        let serial = normalize_serial(serial)?;
        let customer = Self::download_customer(customer)?.to_owned();
        let root = paths::local_path(root)?;
        let _operation = self
            .file_operations
            .try_lock()
            .map_err(|_| "请等待文件操作结束后再保存文档。")?;
        let state = self.state.lock().unwrap();
        if !state
            .config
            .watch_dirs
            .iter()
            .any(|dir| watch::key(Path::new(dir)) == watch::key(&root))
        {
            return Err("文档下载目录已移除，请重新选择。".into());
        }
        if state.document_publication.is_some() {
            return Err("上次文档保存/登记尚未完成，请先重试登记或核对恢复提示。".into());
        }
        let directory = if customer.is_empty() {
            root
        } else {
            root.join(&customer)
        };
        let path = directory.join(format!("{serial}.txt"));
        self.document_admission(&state, &path)?;
        let _parents = files::pin_parents(&directory)?;
        if !directory.exists() {
            fs::create_dir(&directory).map_err(|_| "无法创建企微子目录，请检查下载位置权限。")?;
        }
        let parents = files::pin_parents(&path)?;
        let expected = metadata(&path)?;
        // 生成前先验证可写，不等远程副作用成功后才发现本地权限错误。
        tempfile::NamedTempFile::new_in(&directory)
            .map_err(|_| "文档目录无法写入，请检查权限。")?;
        Ok(DocumentSave {
            serial,
            customer,
            path,
            expected,
            directory_identity: paths::directory_identity(&directory)?,
            _parents: parents,
        })
    }

    /// link 必须由云端流程校验；核心也核对官方范围，不能由 IPC 路径绕开。
    pub fn save_document(
        &self,
        prepared: &DocumentSave,
        overwrite_confirmed: bool,
        link: &str,
    ) -> Result<Document, String> {
        let _job = self.read_job()?;
        crate::flashing::validate_official_link(link, &prepared.serial)?;
        if link.is_empty() || link.chars().any(char::is_control) || link.trim() != link {
            return Err("刷机链接内容无效，未保存文档。".into());
        }
        let _operation = self
            .file_operations
            .try_lock()
            .map_err(|_| "请等待文件操作结束后再保存文档。")?;
        let mut state = self.state.lock().unwrap();
        self.document_admission(&state, &prepared.path)?;
        if state.document_publication.is_some() {
            return Err("文档保存/登记尚未完成，请先重试登记，不要再次生成。".into());
        }
        if prepared.expected.is_some() && !overwrite_confirmed {
            return Err("同名文档需要确认覆盖；尚未保存。".into());
        }
        let _parents = files::pin_parents(&prepared.path)?;
        if paths::directory_identity(prepared.path.parent().ok_or("文档位置无效。")?)?
            != prepared.directory_identity
        {
            return Err("保存目录已变化，请重新选择目录并确认同名文件后重试保存。".into());
        }
        if metadata(&prepared.path)? != prepared.expected {
            return Err("同名文件已变化，请重新确认覆盖后重试保存；不要再次生成。".into());
        }
        let directory = prepared.path.parent().ok_or("文档位置无效。")?;
        let temporary = tempfile::Builder::new()
            .prefix(".nasdiag-document-")
            .tempfile_in(directory)
            .map_err(|_| "无法创建文档临时文件，请检查权限。")?;
        let temporary = temporary.into_temp_path();
        let mut writer = OpenOptions::new()
            .write(true)
            .share_mode(0)
            .open(&temporary)
            .map_err(|_| "无法写入文档临时文件。")?;
        writer
            .write_all(link.as_bytes())
            .and_then(|_| writer.sync_all())
            .map_err(|_| "文档写入失败，请检查磁盘空间并重试保存。")?;
        drop(writer);
        let identity = paths::report_info(&temporary)?;
        let id = state
            .documents
            .iter()
            .find(|document| watch::key(&document.path) == watch::key(&prepared.path))
            .map(|document| document.id.clone())
            .unwrap_or_else(|| {
                format!(
                    "document-{}-{}",
                    now(),
                    self.sequence.fetch_add(1, Ordering::SeqCst)
                )
            });
        let document = Document {
            id,
            serial: prepared.serial.clone(),
            customer: prepared.customer.clone(),
            path: prepared.path.clone(),
            generated_at: now(),
            identity,
            hidden: false,
        };
        let publication = Publication {
            document: document.clone(),
            directory_identity: prepared.directory_identity.clone(),
            temporary: temporary.to_path_buf(),
            backup: temporary.with_extension("previous"),
            previous: prepared.expected.clone(),
        };
        let old = prepared
            .expected
            .as_ref()
            .map(|expected| {
                let file = files::open(&prepared.path, true, FILE_SHARE_READ)?;
                if files::identity(&file)? != *expected {
                    return Err("同名文件已变化，请重新确认覆盖后重试保存。".into());
                }
                Ok::<_, String>(file)
            })
            .transpose()?;
        let source = files::open(&temporary, true, FILE_SHARE_READ)?;
        if files::identity(&source)?.report_info()? != document.identity {
            return Err("文档临时文件已变化，已停止保存，请重试保存。".into());
        }
        state.document_publication = Some(publication.clone());
        if let Err(error) = self.persist(&state) {
            state.document_publication = None;
            return Err(error);
        }
        // 准备记录落盘后才让临时文件脱离 RAII；登记失败时保留可恢复的文件身份。
        let _temporary = temporary
            .keep()
            .map_err(|_| "文档准备记录已保存，临时文件需启动恢复核对。")?;
        let published = (|| {
            if let Some(old) = &old {
                rename_handle(old, &publication.backup)?;
            }
            rename_handle(&source, &prepared.path)
        })();
        drop(source);
        drop(old);
        if let Err(error) = published {
            drop(state);
            drop(_operation);
            // 可恢复的发布失败立即恢复旧文件，而不是等用户重启才让旧文件回到原位。
            return match self.recover_document_publication() {
                Ok(()) => Err(format!("{error}；旧文件已保留，请重试保存，不要再次生成。")),
                Err(_) => Err(format!(
                    "{error}；恢复尚未完成，旧文件备份已保留，请核对保存目录。"
                )),
            };
        }
        self.finish_document_publication(&mut state, &publication)?;
        drop(state);
        (self.event)(json!({"event":"documents","data":self.document_snapshot()}));
        Ok(document)
    }

    fn finish_document_publication(
        &self,
        state: &mut State,
        publication: &Publication,
    ) -> Result<(), String> {
        let _file = checked(&publication.document.path, &publication.document.identity)?;
        let mut next = state.clone();
        next.documents
            .retain(|document| document.id != publication.document.id);
        next.documents.push(publication.document.clone());
        // 先确保登记耐久，再删除旧文件备份；若登记失败，prepare 记录仍可恢复。
        self.persist(&next)
            .map_err(|_| "TXT 已保存，但文档登记未完成；请重试登记，不要再次生成。")?;
        *state = next;
        if let Some(expected) = &publication.previous
            && publication.backup.exists()
        {
            remove_identity(&publication.backup, expected)?;
        }
        let mut next = state.clone();
        next.document_publication = None;
        self.persist(&next)?;
        *state = next;
        Ok(())
    }

    pub fn retry_document_registration(&self) -> Result<Option<Document>, String> {
        let _job = self.read_job()?;
        let published = self
            .state
            .lock()
            .unwrap()
            .document_publication
            .as_ref()
            .map(|publication| publication.document.clone());
        self.recover_document_publication()?;
        (self.event)(json!({"event":"documents","data":self.document_snapshot()}));
        Ok(published.filter(|document| {
            self.state
                .lock()
                .unwrap()
                .documents
                .iter()
                .any(|current| current.id == document.id && current.identity == document.identity)
        }))
    }

    pub(super) fn recover_document_publication(&self) -> Result<(), String> {
        let _operation = self
            .file_operations
            .try_lock()
            .map_err(|_| "请等待文件操作结束后再登记文档。")?;
        let mut state = self.state.lock().unwrap();
        let Some(publication) = state.document_publication.clone() else {
            return Ok(());
        };
        validate_publication(&publication)?;
        let _parents = files::pin_parents(&publication.document.path)?;
        if paths::directory_identity(
            publication
                .document
                .path
                .parent()
                .ok_or("文档恢复位置无效。")?,
        )? != publication.directory_identity
        {
            return Err("文档保存目录已被替换，已停止恢复，请人工核对。".into());
        }
        if checked(&publication.document.path, &publication.document.identity).is_ok() {
            self.finish_document_publication(&mut state, &publication)?;
        } else {
            // 未发布或发布失败：仅按准备记录身份回收临时文件、恢复旧目标。
            // 绝不接管同路径的外部文件，也不覆盖恢复期间新出现的目标。
            if let Some(expected) = &publication.previous
                && metadata(&publication.document.path)?.is_none()
                && metadata(&publication.backup)?.as_ref() == Some(expected)
            {
                let file = files::open(&publication.backup, true, FILE_SHARE_READ)?;
                if &files::identity(&file)? != expected {
                    return Err("文档恢复备份已变化，请人工核对。".into());
                }
                rename_handle(&file, &publication.document.path)?;
            }
            if publication.temporary.exists() {
                let file = files::open(&publication.temporary, true, FILE_SHARE_READ)?;
                if files::identity(&file)?.report_info()? != publication.document.identity {
                    return Err("文档临时文件已变化，已保留供人工核对。".into());
                }
                files::mark_deleted(&file)?;
            }
            if publication.backup.exists() {
                return Err(
                    "文档发布被其它文件阻止，旧文件备份已保留；请人工核对保存目录后重试。".into(),
                );
            }
            let mut next = state.clone();
            next.document_publication = None;
            self.persist(&next)?;
            *state = next;
        }
        Ok(())
    }

    pub fn document_snapshot(&self) -> Vec<Value> {
        let documents = self.state.lock().unwrap().documents.clone();
        if documents.is_empty() {
            return Vec::new();
        }
        self.history_read("文档状态核验", move |stopping| {
            visible(&documents, true, stopping)
        })
    }

    pub fn document_file(&self, id: &str) -> Result<DragFile, String> {
        if self.stopping.load(Ordering::SeqCst) || self.updating.load(Ordering::SeqCst) {
            return Err("程序正在退出或准备更新，请稍后再打开文档。".into());
        }
        let _operation = self
            .file_operations
            .try_lock()
            .map_err(|_| "请等待文档文件操作结束后重试。")?;
        let state = self.state.lock().unwrap();
        let document = state
            .documents
            .iter()
            .find(|document| document.id == id && !document.hidden)
            .ok_or("文档记录已移除，请重新选择。")?
            .clone();
        drop(state);
        checked(&document.path, &document.identity)
    }

    pub fn hide_document(&self, id: &str) -> Result<(), String> {
        let _job = self.read_job()?;
        let _operation = self
            .file_operations
            .try_lock()
            .map_err(|_| "请等待文档文件操作结束后重试。")?;
        let mut state = self.state.lock().unwrap();
        if state.document_publication.is_some() {
            return Err("文档保存/登记尚未完成，请先重试登记。".into());
        }
        let mut next = state.clone();
        next.documents
            .iter_mut()
            .find(|document| document.id == id)
            .ok_or("文档记录不存在。")?
            .hidden = true;
        self.persist(&next)?;
        *state = next;
        drop(state);
        (self.event)(json!({"event":"documents","data":self.document_snapshot()}));
        Ok(())
    }

    pub fn document_delete_preview(&self, ids: &[String]) -> Result<Value, String> {
        let _job = self.read_job()?;
        let mut operations = self
            .file_operations
            .try_lock()
            .map_err(|_| "请等待文件操作结束后再删除文档。")?;
        let state = self.state.lock().unwrap();
        if ids.is_empty() {
            return Err("请选择刷机包链接文档。".into());
        }
        let mut documents = Vec::new();
        for id in ids {
            let document = state
                .documents
                .iter()
                .find(|document| &document.id == id && !document.hidden)
                .ok_or("文档记录已移除，请重新选择。")?;
            self.document_protection(&state, &document.path)?;
            let _file = checked(&document.path, &document.identity)?;
            if !documents
                .iter()
                .any(|old: &DocumentDeletion| old.document.id == document.id)
            {
                documents.push(deletion(document)?);
            }
        }
        let id = self.sequence.fetch_add(1, Ordering::SeqCst);
        let response = json!({"id":id,"documents":documents.iter().map(|item| json!({"id":item.document.id,"path":item.document.path})).collect::<Vec<_>>()});
        operations.insert_documents(id, documents);
        Ok(response)
    }

    pub fn document_delete_confirm(&self, id: u64) -> Result<Value, String> {
        let _job = self.read_job()?;
        let mut operations = self
            .file_operations
            .try_lock()
            .map_err(|_| "请等待文件操作结束后再删除文档。")?;
        let documents = operations.take_documents(id)?;
        self.execute_document_deletions(documents, None, None, |_, _| {})
    }

    pub(super) fn cleanup_documents(
        &self,
        root: &str,
        config: Option<&super::Config>,
        check: &impl Fn() -> Result<(), String>,
    ) -> Result<Vec<DocumentDeletion>, String> {
        let root = paths::local_path(root)?;
        // 预览不持锁访问磁盘，执行删除仍在锁内逐个复核登记和句柄。
        let state = self.state.lock().unwrap();
        if !state
            .config
            .watch_dirs
            .iter()
            .any(|current| watch::key(Path::new(current)) == watch::key(&root))
        {
            return Err("监控目录已移除，未清理文档。".into());
        }
        if state.documents.is_empty() {
            return Ok(Vec::new());
        }
        let preview = state.clone();
        drop(state);
        let before = config.map(|config| {
            now().saturating_sub(u64::from(config.retention_days.clamp(1, 90)) * 86_400_000)
        });
        let mut documents = Vec::new();
        for document in &preview.documents {
            check()?;
            // 隐藏记录也管理，但从不扫描扩展名接管用户 TXT。
            if watch::allowed(&root, &document.path)
                && before.is_none_or(|before| document.generated_at < before)
                && self.document_admission(&preview, &document.path).is_ok()
                && checked(&document.path, &document.identity).is_ok()
                && let Ok(snapshot) = deletion(document)
            {
                documents.push(snapshot);
            }
        }
        Ok(documents)
    }

    // 调用方已经持有 file_operations，不能再次拿同一把锁。
    pub(super) fn execute_document_deletions(
        &self,
        documents: Vec<DocumentDeletion>,
        root: Option<&str>,
        automatic: Option<&super::Config>,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<Value, String> {
        let mut state = self.state.lock().unwrap();
        if root.is_some_and(|root| {
            !state
                .config
                .watch_dirs
                .iter()
                .any(|current| watch::key(Path::new(current)) == watch::key(Path::new(root)))
        }) {
            return Err("监控目录已移除，文档清理未执行。".into());
        }
        if let Some(config) = automatic
            && (!state.config.cleanup_enabled
                || state.config.cleanup_kinds != config.cleanup_kinds
                || state.config.retention_days != config.retention_days)
        {
            return Ok(json!({"completed":0,"failures":[]}));
        }
        // 整批先核对登记版本与句柄；覆盖后即便路径相同也不能沿用旧删除确认。
        let mut targets = Vec::new();
        for snapshot in &documents {
            let expected = &snapshot.document;
            let current = state
                .documents
                .iter()
                .find(|document| document.id == expected.id)
                .ok_or("文档登记已变化，本批未删除，请重新确认。")?;
            if current.path != expected.path
                || current.identity != expected.identity
                || current.generated_at != expected.generated_at
                || current.hidden != expected.hidden
            {
                return Err("文档登记已变化，本批未删除，请重新确认。".into());
            }
            if root.is_some() {
                self.document_admission(&state, &current.path)?;
            } else {
                self.document_protection(&state, &current.path)?;
            }
            if root.is_some_and(|root| !watch::allowed(Path::new(root), &current.path)) {
                return Err("文档已不在本次清理范围，本批未删除。".into());
            }
            let parents = files::pin_parents(&current.path)?;
            if paths::directory_identity(current.path.parent().ok_or("文档父目录无效。")?)?
                != snapshot.parent_identity
            {
                return Err("文档父目录已变化，本批未删除，请重新确认。".into());
            }
            let file = files::open(&current.path, true, FILE_SHARE_READ)?;
            if files::identity(&file)?.report_info()? != current.identity {
                return Err("文档已被编辑或替换，本批未删除，请重新确认。".into());
            }
            let cleanup_root = root.map(Path::new).or_else(|| {
                state.config.watch_dirs.iter().map(Path::new).find(|root| {
                    current
                        .path
                        .parent()
                        .and_then(Path::parent)
                        .is_some_and(|parent| watch::key(parent) == watch::key(root))
                })
            });
            let cleanup_parent = if cleanup_root.is_some_and(|root| {
                current
                    .path
                    .parent()
                    .and_then(Path::parent)
                    .is_some_and(|parent| watch::key(parent) == watch::key(root))
            }) {
                let parent = current.path.parent().ok_or("文档父目录无效。")?;
                Some((
                    parent.to_owned(),
                    files::identity(&files::open(
                        parent,
                        false,
                        FILE_SHARE_READ | FILE_SHARE_WRITE,
                    )?)?,
                ))
            } else {
                None
            };
            targets.push((expected, file, parents, cleanup_parent));
        }
        let mut completed = 0;
        let mut failures = Vec::new();
        let mut empty_children = std::collections::BTreeMap::new();
        for (index, (document, file, _parents, cleanup_parent)) in targets.into_iter().enumerate() {
            if self.stopping.load(Ordering::SeqCst) {
                failures.push("程序正在退出，剩余文档未删除。".to_owned());
                break;
            }
            match files::mark_deleted(&file) {
                Ok(()) => {
                    completed += 1;
                    state.documents.retain(|current| current.id != document.id);
                    if let Some((parent, identity)) = cleanup_parent {
                        empty_children.insert(parent, identity);
                    }
                }
                Err(error) => failures.push(format!("{}：{error}", document.path.display())),
            }
            progress(index + 1, completed);
        }
        for (parent, identity) in empty_children {
            if !files::protected(&state, &self.data, &parent)
                && let Err(error) = files::remove_empty_cleanup_child(&parent, &identity)
            {
                // 有保留文件时 Windows 拒绝删除目录；只报告真实失败，不递归清空。
                if fs::read_dir(&parent).is_ok_and(|mut entries| entries.next().is_none()) {
                    failures.push(format!("文档已删除，但空客户目录未能移除：{error}"));
                }
            }
        }
        if let Err(error) = self.persist(&state) {
            failures.push(format!(
                "已删除 {completed} 份文档，但记录保存未完成：{error}"
            ));
        }
        drop(state);
        (self.event)(json!({"event":"documents","data":self.document_snapshot()}));
        Ok(json!({"completed":completed,"failures":failures}))
    }
}

fn validate_publication(publication: &Publication) -> Result<(), String> {
    let document = &publication.document;
    let serial = normalize_serial(&document.serial)?;
    let directory = document.path.parent().ok_or("文档恢复位置无效。")?;
    let expected_name = format!("{serial}.txt");
    if document.path.file_name().and_then(|name| name.to_str()) != Some(&expected_name)
        || publication.temporary.parent() != Some(directory)
        || publication.backup != publication.temporary.with_extension("previous")
        || !publication
            .temporary
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(".nasdiag-document-"))
    {
        return Err("文档恢复记录路径无效，已停止文件操作，请备份数据目录后人工核对。".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::ConfigPatch;
    use std::sync::Arc;

    const SN: &str = "SYNTHETIC0000001";
    const LINK: &str = "https://api-zh.ugnas.com/api/system/v1/ua/temp/flashing/downloadUrl?sn=SYNTHETIC0000001&tokenId=synthetic-only";
    struct Running(Arc<Engine>);
    impl Drop for Running {
        fn drop(&mut self) {
            self.0.shutdown();
        }
    }

    fn fixture() -> (tempfile::TempDir, Running, PathBuf) {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().join("downloads");
        fs::create_dir(&root).unwrap();
        let engine = Running(Engine::start(&fixture.path().join("data"), |_| {}).unwrap());
        engine
            .0
            .configure(ConfigPatch {
                watch_dirs: Some(vec![root.to_string_lossy().into_owned()]),
                monitor_enabled: Some(false),
                ..Default::default()
            })
            .unwrap();
        (fixture, engine, root)
    }

    fn prepare(engine: &Engine, root: &Path) -> DocumentSave {
        engine
            .prepare_document(&root.to_string_lossy(), "客户", SN)
            .unwrap()
    }

    #[test]
    fn documents_save_hide_overwrite_and_restart_without_analysis_or_token_metadata() {
        let (fixture, engine, root) = fixture();
        let prepared = prepare(&engine.0, &root);
        assert!(!prepared.needs_overwrite());
        let first = engine.0.save_document(&prepared, false, LINK).unwrap();
        assert_eq!(fs::read(&first.path).unwrap(), LINK.as_bytes());
        assert_eq!(
            first.path.file_name().unwrap(),
            format!("{SN}.txt").as_str()
        );
        assert_eq!(engine.0.snapshot()["tasks"], json!([]));
        engine.0.hide_document(&first.id).unwrap();
        assert!(engine.0.document_snapshot().is_empty());
        assert!(first.path.is_file());
        let prepared = prepare(&engine.0, &root);
        assert!(prepared.needs_overwrite());
        assert!(engine.0.save_document(&prepared, false, LINK).is_err());
        let second = engine.0.save_document(&prepared, true, LINK).unwrap();
        assert_eq!(first.id, second.id);
        assert_ne!(first.identity.identity, second.identity.identity);
        assert_eq!(engine.0.document_snapshot().len(), 1);
        let persisted = fs::read_to_string(fixture.path().join("data/rust-session.json")).unwrap();
        assert!(!persisted.contains("tokenId"));
        assert!(!persisted.contains("api-zh.ugnas.com"));
        assert!(!persisted.contains("document_publication"));
        drop(prepared);
        drop(engine);
        let restarted = Running(Engine::start(&fixture.path().join("data"), |_| {}).unwrap());
        assert_eq!(restarted.0.document_snapshot().len(), 1);
        assert!(restarted.0.document_file(&second.id).is_ok());
    }

    #[test]
    fn documents_confirmation_is_invalidated_by_file_change_and_drag_pins_file() {
        let (_fixture, engine, root) = fixture();
        let prepared = prepare(&engine.0, &root);
        fs::write(prepared.path(), b"ordinary text").unwrap();
        assert!(engine.0.save_document(&prepared, false, LINK).is_err());
        assert_eq!(fs::read(prepared.path()).unwrap(), b"ordinary text");
        let prepared = prepare(&engine.0, &root);
        fs::write(prepared.path(), b"changed external text").unwrap();
        assert!(engine.0.save_document(&prepared, true, LINK).is_err());
        let prepared = prepare(&engine.0, &root);
        let document = engine.0.save_document(&prepared, true, LINK).unwrap();
        let drag = engine.0.document_file(&document.id).unwrap();
        assert!(fs::write(&document.path, b"edit").is_err());
        assert!(fs::remove_file(&document.path).is_err());
        assert!(prepare(&engine.0, &root).needs_overwrite());
        assert!(
            engine
                .0
                .save_document(&prepare(&engine.0, &root), true, LINK)
                .is_err()
        );
        drop(drag);
        fs::write(&document.path, b"external edit").unwrap();
        assert!(engine.0.document_file(&document.id).is_err());
        let initial = engine.0.history_snapshot(false);
        assert_eq!(initial["documents"][0]["id"], document.id);
        assert!(initial["documents"][0].get("unavailable").is_none());
        assert!(engine.0.snapshot()["documents"][0]["unavailable"].is_string());
        assert!(engine.0.document_snapshot()[0]["unavailable"].is_string());
        engine.0.hide_document(&document.id).unwrap();
    }

    #[test]
    fn documents_reject_hardlinks_directories_and_removed_monitor_root() {
        let (_fixture, engine, root) = fixture();
        let prepared = prepare(&engine.0, &root);
        fs::create_dir(prepared.path()).unwrap();
        assert!(
            engine
                .0
                .prepare_document(&root.to_string_lossy(), "客户", SN)
                .is_err()
        );
        fs::remove_dir(prepared.path()).unwrap();
        fs::write(prepared.path(), b"ordinary text").unwrap();
        fs::hard_link(prepared.path(), root.join("other.txt")).unwrap();
        assert!(
            engine
                .0
                .prepare_document(&root.to_string_lossy(), "客户", SN)
                .is_err()
        );
        fs::remove_file(root.join("other.txt")).unwrap();
        let prepared = prepare(&engine.0, &root);
        engine
            .0
            .configure(ConfigPatch {
                watch_dirs: Some(vec![]),
                ..Default::default()
            })
            .unwrap();
        assert!(engine.0.save_document(&prepared, true, LINK).is_err());
        assert_eq!(fs::read(prepared.path()).unwrap(), b"ordinary text");
    }

    fn interrupted(engine: &Arc<Engine>, prepared: &DocumentSave, published: bool) -> Publication {
        let temporary = prepared
            .path
            .parent()
            .unwrap()
            .join(".nasdiag-document-synthetic");
        fs::write(&temporary, LINK).unwrap();
        let publication = Publication {
            directory_identity: prepared.directory_identity.clone(),
            document: Document {
                id: "document-synthetic".into(),
                serial: SN.into(),
                customer: "客户".into(),
                path: prepared.path.clone(),
                generated_at: now(),
                identity: paths::report_info(&temporary).unwrap(),
                hidden: false,
            },
            backup: temporary.with_extension("previous"),
            temporary,
            previous: prepared.expected.clone(),
        };
        let mut state = engine.state.lock().unwrap();
        state.document_publication = Some(publication.clone());
        engine.persist(&state).unwrap();
        drop(state);
        if prepared.expected.is_some() {
            let old = files::open(&prepared.path, true, FILE_SHARE_READ).unwrap();
            rename_handle(&old, &publication.backup).unwrap();
        }
        if published {
            let source = files::open(&publication.temporary, true, FILE_SHARE_READ).unwrap();
            rename_handle(&source, &publication.document.path).unwrap();
        }
        publication
    }

    #[test]
    fn documents_recover_published_identity_and_rollback_unpublished_without_adopting_external_file()
     {
        for published in [false, true] {
            let (fixture, engine, root) = fixture();
            let prepared = prepare(&engine.0, &root);
            fs::write(prepared.path(), b"previous text").unwrap();
            let prepared = prepare(&engine.0, &root);
            let publication = interrupted(&engine.0, &prepared, published);
            drop(prepared);
            drop(engine);
            let restarted = Running(Engine::start(&fixture.path().join("data"), |_| {}).unwrap());
            if published {
                assert_eq!(restarted.0.document_snapshot().len(), 1);
                assert_eq!(
                    fs::read(&publication.document.path).unwrap(),
                    LINK.as_bytes()
                );
            } else {
                assert!(restarted.0.document_snapshot().is_empty());
                assert_eq!(
                    fs::read(&publication.document.path).unwrap(),
                    b"previous text"
                );
            }
            assert!(!publication.temporary.exists());
            assert!(!publication.backup.exists());
        }
    }

    #[test]
    fn documents_registration_failure_keeps_identity_for_retry_and_never_rewrites_txt() {
        let (fixture, engine, root) = fixture();
        let prepared = prepare(&engine.0, &root);
        let publication = interrupted(&engine.0, &prepared, true);
        let history = fixture.path().join("data/rust-session.json");
        fs::remove_file(&history).unwrap();
        fs::create_dir(&history).unwrap();
        assert!(engine.0.retry_document_registration().is_err());
        assert!(engine.0.document_snapshot().is_empty());
        assert_eq!(
            paths::report_info(&publication.document.path).unwrap(),
            publication.document.identity
        );
        fs::remove_dir(history).unwrap();
        engine.0.retry_document_registration().unwrap();
        assert_eq!(engine.0.document_snapshot().len(), 1);
        assert_eq!(
            paths::report_info(&publication.document.path).unwrap(),
            publication.document.identity
        );
    }

    #[test]
    fn documents_recovery_does_not_adopt_replaced_published_file_or_delete_replaced_temporary() {
        for published in [false, true] {
            let (_fixture, engine, root) = fixture();
            let prepared = prepare(&engine.0, &root);
            let publication = interrupted(&engine.0, &prepared, published);
            let replaced = if published {
                &publication.document.path
            } else {
                &publication.temporary
            };
            fs::remove_file(replaced).unwrap();
            fs::write(replaced, b"external file").unwrap();
            let result = engine.0.retry_document_registration();
            assert!(engine.0.document_snapshot().is_empty());
            assert_eq!(fs::read(replaced).unwrap(), b"external file");
            if !published {
                assert!(result.is_err());
            }
        }
    }

    #[test]
    fn documents_same_serial_in_different_roots_is_independent() {
        let (_fixture, engine, root) = fixture();
        let other = root.parent().unwrap().join("other");
        fs::create_dir(&other).unwrap();
        engine
            .0
            .configure(ConfigPatch {
                watch_dirs: Some(vec![
                    root.to_string_lossy().into_owned(),
                    other.to_string_lossy().into_owned(),
                ]),
                ..Default::default()
            })
            .unwrap();
        let first = engine
            .0
            .save_document(&prepare(&engine.0, &root), false, LINK)
            .unwrap();
        let second = engine
            .0
            .save_document(&prepare(&engine.0, &other), false, LINK)
            .unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(engine.0.document_snapshot().len(), 2);
        assert_eq!(engine.0.snapshot()["tasks"], json!([]));
    }

    #[test]
    fn documents_removed_root_never_cleans_but_explicit_document_delete_remains_available() {
        let (_fixture, engine, root) = fixture();
        let document = engine
            .0
            .save_document(&prepare(&engine.0, &root), false, LINK)
            .unwrap();
        let preview = engine
            .0
            .cleanup_preview(&root.to_string_lossy(), 20)
            .unwrap();
        engine
            .0
            .configure(ConfigPatch {
                watch_dirs: Some(vec![]),
                ..Default::default()
            })
            .unwrap();
        assert!(
            engine
                .0
                .delete_confirm_with_documents(preview["id"].as_u64().unwrap(), false, false, true)
                .is_err()
        );
        assert!(document.path.exists());
        let preview = engine.0.document_delete_preview(&[document.id]).unwrap();
        assert_eq!(
            engine
                .0
                .document_delete_confirm(preview["id"].as_u64().unwrap())
                .unwrap()["completed"],
            1
        );
    }

    #[test]
    fn documents_legacy_state_defaults_to_no_documents() {
        let mut old = serde_json::to_value(State::default()).unwrap();
        old.as_object_mut().unwrap().remove("documents");
        old.as_object_mut().unwrap().remove("document_publication");
        let loaded: State = serde_json::from_value(old).unwrap();
        assert!(loaded.documents.is_empty());
        assert!(loaded.document_publication.is_none());
        assert_eq!(
            loaded.config.cleanup_kinds,
            vec![super::super::CleanupKind::Results]
        );
    }

    #[test]
    fn documents_directory_cleanup_is_independent_includes_hidden_and_does_not_adopt_txt() {
        let (_fixture, engine, root) = fixture();
        let document = engine
            .0
            .save_document(&prepare(&engine.0, &root), false, LINK)
            .unwrap();
        engine.0.hide_document(&document.id).unwrap();
        let ordinary = document.path.parent().unwrap().join("ordinary.txt");
        fs::write(&ordinary, b"user text").unwrap();
        let preview = engine
            .0
            .cleanup_preview(&root.to_string_lossy(), 10)
            .unwrap();
        assert_eq!(preview["counts"]["documents"], 1);
        let result = engine
            .0
            .delete_confirm(preview["id"].as_u64().unwrap(), true, true)
            .unwrap();
        assert_eq!(result["completed"], 0);
        assert!(document.path.exists());
        let preview = engine
            .0
            .cleanup_preview(&root.to_string_lossy(), 11)
            .unwrap();
        let result = engine
            .0
            .delete_confirm_with_documents(preview["id"].as_u64().unwrap(), false, false, true)
            .unwrap();
        assert_eq!(result["completed"], 1);
        assert!(!document.path.exists());
        assert_eq!(fs::read(&ordinary).unwrap(), b"user text");
        assert!(ordinary.parent().unwrap().is_dir());
    }

    #[test]
    fn documents_automatic_cleanup_uses_generation_time_and_is_opt_in() {
        let (_fixture, engine, root) = fixture();
        let document = engine
            .0
            .save_document(&prepare(&engine.0, &root), false, LINK)
            .unwrap();
        engine.0.state.lock().unwrap().documents[0].generated_at = 1;
        engine
            .0
            .configure(ConfigPatch {
                cleanup_enabled: Some(true),
                ..Default::default()
            })
            .unwrap();
        engine.0.cleanup_expired().unwrap();
        assert!(document.path.exists());
        engine
            .0
            .configure(ConfigPatch {
                cleanup_kinds: Some(vec![super::super::CleanupKind::FlashingLink]),
                ..Default::default()
            })
            .unwrap();
        engine.0.cleanup_expired().unwrap();
        assert!(!document.path.exists());
        assert!(engine.0.document_snapshot().is_empty());
        assert!(!root.join("客户").exists());
        assert!(root.is_dir());
    }

    #[test]
    fn documents_repeated_short_backup_names_are_valid_windows_rename_buffers() {
        let (_fixture, engine, root) = fixture();
        for index in 0..12 {
            let prepared = prepare(&engine.0, &root);
            let document = engine.0.save_document(&prepared, index != 0, LINK).unwrap();
            assert_eq!(fs::read(document.path).unwrap(), LINK.as_bytes());
        }
        assert_eq!(engine.0.document_snapshot().len(), 1);
    }

    #[test]
    fn documents_delete_confirmation_rechecks_generation_and_keeps_unselected_files() {
        let (_fixture, engine, root) = fixture();
        let first = engine
            .0
            .save_document(&prepare(&engine.0, &root), false, LINK)
            .unwrap();
        let ordinary = root.join("ordinary.txt");
        fs::write(&ordinary, b"user text").unwrap();
        let ids = vec![first.id.clone()];
        let preview = engine.0.document_delete_preview(&ids).unwrap();
        engine
            .0
            .save_document(&prepare(&engine.0, &root), true, LINK)
            .unwrap();
        assert!(
            engine
                .0
                .document_delete_confirm(preview["id"].as_u64().unwrap())
                .is_err()
        );
        assert!(first.path.exists());
        let preview = engine.0.document_delete_preview(&ids).unwrap();
        let drag = engine.0.document_file(&first.id).unwrap();
        assert!(
            engine
                .0
                .document_delete_confirm(preview["id"].as_u64().unwrap())
                .is_err()
        );
        drop(drag);
        let preview = engine.0.document_delete_preview(&ids).unwrap();
        let result = engine
            .0
            .document_delete_confirm(preview["id"].as_u64().unwrap())
            .unwrap();
        assert_eq!(result["completed"], 1);
        assert!(!first.path.exists());
        assert_eq!(fs::read(ordinary).unwrap(), b"user text");
        assert!(engine.0.document_snapshot().is_empty());
    }
}
