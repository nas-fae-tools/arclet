//! 每个任务保留输入身份和筛选范围。完整明细只驻留最近一份，切换时重新核验日志。
mod excel;
mod input;
mod parse;
mod report;
#[cfg(test)]
mod tests;

use super::{Engine, file_operations};
use crate::{
    analyzer::{check_cancel, error},
    parser_regex, paths,
};
use report::{Filter, Report};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default)]
pub(super) struct Session {
    data: Mutex<Cases>,
    active: Mutex<Option<(u64, Arc<AtomicBool>)>>,
}
#[derive(Default)]
struct Cases {
    saved: HashMap<String, Saved>,
    current: Option<Case>,
    export_names: excel::ExportNames,
}
struct Saved {
    inputs: Vec<Input>,
    sources: Vec<(usize, String, paths::ReportInfo)>,
    filter: Filter,
}
struct Case {
    key: String,
    audit: Audit,
    report: Report,
}
#[derive(Clone)]
struct Input {
    path: PathBuf,
    phone: bool,
    task: Option<String>,
    identity: String,
}
#[derive(Default)]
struct Audit {
    devices: BTreeMap<String, Vec<Event>>,
    models: HashMap<String, String>,
    configs: BTreeMap<String, Vec<Config>>,
    files: Vec<Source>,
    checks: BTreeMap<String, Vec<Evidence>>,
    paths: HashMap<String, (String, String, Evidence)>,
    removed: HashMap<String, Evidence>,
    warnings: Vec<String>,
    stats: BTreeMap<String, (String, Evidence)>,
    phone: String,
    preferred: String,
}
#[derive(Serialize)]
struct Source {
    name: String,
    lines: usize,
    start: String,
    end: String,
    #[serde(skip)]
    input: usize,
    #[serde(skip)]
    info: paths::ReportInfo,
}
#[derive(Clone, Default, Serialize)]
struct Evidence {
    file: usize,
    line: usize,
    time: String,
}
#[derive(Serialize)]
struct Config {
    root: String,
    dedup: String,
    sources: String,
    at: Evidence,
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Uploaded,
    Skipped,
    Failed,
    #[default]
    Pending,
}
#[derive(Default)]
struct Event {
    device: String,
    src: String,
    name: String,
    task: String,
    digest: String,
    size: u64,
    root: String,
    dst: String,
    id: String,
    pair: String,
    video: String,
    phone: bool,
    outcome: Outcome,
    detail: String,
    at: Evidence,
    request: Option<Evidence>,
}
impl Event {
    fn key(&self) -> String {
        if !self.src.is_empty() {
            return format!("src:{}", self.src);
        }
        if !self.task.is_empty() {
            return format!("task:{}", self.task);
        }
        format!("line:{}:{}", self.at.file, self.at.line)
    }
}
fn leaf(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or_default()
}
fn parent(s: &str) -> &str {
    s.rsplit_once('/').map_or("", |v| v.0)
}
fn under(path: &str, root: &str) -> bool {
    !root.is_empty()
        && (path == root
            || path
                .strip_prefix(root.trim_end_matches('/'))
                .is_some_and(|s| s.starts_with('/')))
}
const PHONE: &str = "手机端（独立）";
const CHECKS: &str = "NAS 文件检查（未分设备）";
const UNKNOWN: &str = "未识别设备";

// 文件操作锁只覆盖登记阶段。扫描期间删除、归档和清理按相交路径避让。
struct Reading<'a>(&'a Engine);
impl Drop for Reading<'_> {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().photo_inputs.clear();
        self.0.ready.notify_all();
    }
}
impl Engine {
    fn photo_inputs(
        &self,
        ids: &[String],
        mut inputs: Vec<Input>,
    ) -> Result<(Vec<Input>, Reading<'_>), String> {
        let _operations = self
            .file_operations
            .try_lock()
            .map_err(|_| "正在操作文件，请稍后再核对。")?;
        let mut state = self.state.lock().unwrap();
        // 重开摘要和更换关联也按当前任务登记复核，不能只相信旧目录仍存在。
        let task_input = |id: &String| -> Result<Input, String> {
            let task = state
                .tasks
                .iter()
                .find(|t| &t.id == id)
                .ok_or("任务已移除，请重新选择。")?;
            let phone = task.client_output_id.is_some();
            if phone {
                if !matches!(
                    task.log_type.as_str(),
                    "安卓" | "鸿蒙" | "安卓／鸿蒙" | "iOS"
                ) {
                    return Err("请选择已解密的手机日志。".into());
                }
            } else {
                Self::checked_result_with_info(
                    task,
                    true,
                    task.report_info
                        .as_ref()
                        .or(task.legacy_report_info.as_ref()),
                )?;
            }
            let path = Self::checked_result(task, false)?;
            Input::new(path, phone, Some(id.clone()))
        };
        for input in &inputs {
            if let Some(id) = &input.task
                && task_input(id)?.path != input.path
            {
                return Err("日志目录已变化，请重新核对。".into());
            }
        }
        for id in ids {
            inputs.push(task_input(id)?);
        }
        if inputs.is_empty()
            || inputs.len() > 2
            || inputs.len() == 2 && inputs[0].phone == inputs[1].phone
        {
            return Err("一次请选择一台 NAS 和一台手机的日志，也可单独分析。".into());
        }
        for input in &inputs {
            input.verify()?;
            if state.running.values().any(|active| {
                active
                    .paths
                    .iter()
                    .any(|path| file_operations::overlaps(path, &input.path))
            }) || state
                .transfer_roots
                .iter()
                .any(|p| file_operations::overlaps(p, &input.path))
                || file_operations::pending_archive(&state, &input.path)
            {
                return Err("所选日志正在处理，请等待任务完成。".into());
            }
        }
        state.photo_inputs = inputs.iter().map(|i| i.path.clone()).collect();
        Ok((inputs, Reading(self)))
    }
    pub fn cancel_photos(&self) {
        self.cancel_photo_job(None);
    }
    pub(super) fn signal_photo_shutdown(&self) {
        // 退出先通知所有任务，最后由 read_jobs 统一等待文件操作结束。
        if let Some((_, cancel)) = self.photos.active.lock().unwrap().as_ref() {
            cancel.store(true, Ordering::SeqCst);
        }
    }
    pub fn cancel_photo_job(&self, job: Option<u64>) {
        let Some((active, cancel)) = self.photos.active.lock().unwrap().clone() else {
            return;
        };
        if job.is_some_and(|id| id != active) {
            return;
        }
        cancel.store(true, Ordering::SeqCst);
        // 后台线程退出临时文件和路径保护作用域后才释放案例锁。不能持有取消锁等待。
        drop(self.photos.data.lock().unwrap());
    }
    pub fn photo_request(
        &self,
        method: &str,
        args: Value,
        picked: Option<PathBuf>,
    ) -> Result<Value, String> {
        let _read = self.read_job()?;
        let mut state = self.photos.data.lock().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let job = args["job"].as_u64().unwrap_or_default();
        *self.photos.active.lock().unwrap() = Some((job, cancel.clone()));
        let result = if self.stopping.load(Ordering::SeqCst) {
            Err("程序正在退出。".into())
        } else {
            self.photo_operation(&mut state, method, args, picked, &cancel)
        };
        *self.photos.active.lock().unwrap() = None;
        result
    }
    pub fn photo_export_name(&self, key: &str) -> Result<String, String> {
        let mut state = self.photos.data.lock().unwrap();
        let Cases {
            current,
            export_names,
            ..
        } = &mut *state;
        let case = current
            .as_ref()
            .filter(|c| c.key == key)
            .ok_or("请重新打开核对结果。")?;
        let device = &case.report.device;
        let model = case.audit.models.get(device).filter(|s| *s != device);
        let now =
            time::OffsetDateTime::now_local().map_err(|_| "无法获取本地时间，请检查系统时区。")?;
        Ok(export_names.next(model.map(String::as_str), now))
    }
    pub fn photo_phone_directory(&self, key: &str) -> Result<PathBuf, String> {
        let state = self.photos.data.lock().unwrap();
        let phone = state
            .saved
            .get(key)
            .and_then(|s| s.inputs.iter().find(|i| i.phone))
            .ok_or("请先关联手机日志。")?;
        let _guard = self.photo_inputs(&[], vec![phone.clone()])?;
        let path = if phone.path.is_dir() {
            &phone.path
        } else {
            phone.path.parent().ok_or("无法定位日志目录。")?
        };
        paths::without_links(path)?;
        Ok(path.to_owned())
    }
    fn photo_operation(
        &self,
        state: &mut Cases,
        method: &str,
        args: Value,
        picked: Option<PathBuf>,
        cancel: &AtomicBool,
    ) -> Result<Value, String> {
        let key = args["case"].as_str().ok_or("请先核对相册备份。")?;
        let current = state.current.as_ref().is_some_and(|c| c.key == key);
        if method == "photos_close" {
            state.saved.remove(key);
            if current {
                state.current = None;
            }
            return Ok(Value::Null);
        }
        let resume = method == "photos_resume";
        if method == "photos_load" || resume && !current {
            let mut ids = vec![];
            let mut extra = vec![];
            let mut filter = Filter::default();
            let previous = state.saved.get(key);
            if resume {
                let saved = previous.ok_or("请重新核对相册备份。")?;
                extra = saved.inputs.clone();
                filter = saved.filter.clone();
            } else {
                ids = serde_json::from_value(args["ids"].clone()).map_err(|_| "请选择日志。")?;
                if let Some(keep_phone) = args["keep_phone"].as_bool() {
                    let saved = previous.ok_or("请重新选择要关联的日志。")?;
                    let retained = saved
                        .inputs
                        .iter()
                        .find(|i| i.phone == keep_phone)
                        .ok_or("请重新选择要关联的日志。")?;
                    extra.push(retained.clone());
                    filter = saved.filter.clone();
                }
                if let Some(path) = picked.clone() {
                    extra.push(Input::new(path, args["phone"] == true, None)?);
                }
            }
            let (mut inputs, _guard) = self.photo_inputs(&ids, extra)?;
            inputs.sort_by_key(|i| i.phone);
            let progress = |stage: &str| {
                (self.event)(
                    json!({"event":"photos_progress","data":{"job":args["job"],"stage":stage}}),
                )
            };
            let audit = input::load_with_progress(&inputs, cancel, progress)?;
            let sources = audit
                .files
                .iter()
                .map(|f| (f.input, f.name.clone(), f.info.clone()))
                .collect();
            if resume && previous.is_some_and(|s| s.sources != sources) {
                return Err("相册日志已变化，请右键重新核对。".into());
            }
            if !audit.devices.contains_key(&filter.device) {
                filter.device.clear();
            }
            progress("统计核对结果");
            let report = audit.report(filter, cancel)?;
            check_cancel(cancel)?;
            // 成功后再替换，取消或新输入不匹配时仍能查看原结果。
            state.saved.insert(
                key.to_owned(),
                Saved {
                    inputs,
                    sources,
                    filter: report.filter.clone(),
                },
            );
            state.current = Some(Case {
                key: key.to_owned(),
                audit,
                report,
            });
        }
        let case = state
            .current
            .as_mut()
            .filter(|c| c.key == key)
            .ok_or("请重新打开核对结果。")?;
        let saved = state.saved.get_mut(key).ok_or("请先核对相册备份。")?;
        if method == "photos_filter" {
            let filter =
                serde_json::from_value(args["filter"].clone()).map_err(|_| "请检查筛选条件。")?;
            case.report = case.audit.report(filter, cancel)?;
            saved.filter = case.report.filter.clone();
        }
        match method {
            "photos_filter" | "photos_load" | "photos_resume" => {
                Ok(case.report.summary(&case.audit, &saved.inputs))
            }
            "photos_page" => case.report.page(&args, cancel),
            "photos_detail" => case.report.detail(&case.audit, &args),
            "photos_line" => {
                let (inputs, _guard) = self.photo_inputs(&[], saved.inputs.clone())?;
                input::read_line(&inputs, &case.audit.files, &args, cancel).map(Value::String)
            }
            "photos_export" => {
                let path = picked.ok_or("请指定导出位置。")?;
                excel::export(&case.audit, &case.report, &path, cancel)?;
                Ok(json!(true))
            }
            _ => Err("不支持的相册操作。".into()),
        }
    }
}
