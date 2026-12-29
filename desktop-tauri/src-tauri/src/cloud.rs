use crate::{Desktop, desktop, mobile::ProcessError, session_store};
use nasdiag_tauri::{analyzer, client_zip, engine::Engine, paths};
use reqwest::{Client, Response, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use time::{
    Date, OffsetDateTime,
    macros::{format_description, offset},
};
#[path = "cloud_flashing.rs"]
mod flashing;

const ORIGIN: &str = "https://proadmin.ugnas.com/";
const AUTH_REQUIRED: &str = "尚未登录日志平台，请登录后重试。";
const AUTH_EXPIRED: &str = "日志平台授权已过期，请重新登录。";

#[derive(Clone, Serialize, Deserialize)]
struct Session {
    token: String,
    username: String,
    permissions: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Log {
    id: String,
    serial: String,
    file_path: String,
    name: String,
    kind: String,
    label: String,
    created: String,
}

impl Log {
    fn firmware(&self) -> bool {
        let path = Path::new(&self.name);
        self.kind == "firmware" && analyzer::is_archive(path) && !client_zip::is_zip(path)
    }

    fn mobile(&self) -> bool {
        matches!(self.label.as_str(), "安卓" | "鸿蒙" | "安卓／鸿蒙" | "iOS")
    }

    fn pc(&self) -> bool {
        matches!(self.label.as_str(), "Windows" | "macOS" | "Linux" | "PC")
            && client_zip::is_zip(Path::new(&self.name))
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Transfer {
    log: Log,
    #[serde(default)]
    local: bool,
    #[serde(default)]
    task_id: Option<String>,
    #[serde(default)]
    customer: String,
    root: PathBuf,
    source: PathBuf,
    stage: String,
    error: String,
    #[serde(default)]
    decode_service_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failure_revision: Option<String>,
    received: u64,
    total: Option<u64>,
    core: bool,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    identity: Option<paths::ReportInfo>,
    #[serde(default)]
    checkpoint: crate::mobile::Checkpoint,
    #[serde(default)]
    source_incomplete: bool,
}

impl Transfer {
    fn set_stage(&mut self, stage: &str) {
        // 云端重试会复用日志 ID，每次进入失败都需要区分成一条新的提醒。
        if stage == "失败" && self.stage != stage {
            self.failure_revision =
                Some(OffsetDateTime::now_utc().unix_timestamp_nanos().to_string());
        } else if stage != "失败" {
            self.failure_revision = None;
            self.decode_service_error = false;
        }
        self.stage = stage.into();
        self.received = 0;
        self.total = None;
    }

    fn progress(&mut self, received: u64, total: Option<u64>) {
        // 解密接口接收完原包后才开始处理，响应中的结果编号可能稍后才返回。
        if self.stage == "上传中" && received > 0 && total == Some(received) {
            self.set_stage(if self.checkpoint.apple_tv {
                "尝试 Apple TV 解密"
            } else {
                "解密中"
            });
        } else {
            self.received = received;
            self.total = total;
        }
    }

    fn complete_file(&self) -> bool {
        self.identity.is_some() && paths::report_info(&self.source).ok() == self.identity
    }

    fn reusable_source(&self) -> bool {
        !self.source_incomplete && self.complete_file()
    }
}

#[derive(Default)]
struct State {
    session: Option<Arc<Session>>,
    remember: bool,
    auth_error: String,
    queried: HashMap<String, Log>,
    queried_epoch: Option<u64>,
    expired: bool,
    recent: Vec<String>,
    transfers: HashMap<String, Transfer>,
    canceled: HashSet<String>,
    session_epoch: u64,
    query_epoch: u64,
    query_revision: u64,
    cancel_query: Option<tokio::sync::oneshot::Sender<()>>,
    initial_serial: Option<String>,
}

impl State {
    fn invalidate_query(&mut self) {
        self.query_epoch += 1;
        self.queried_epoch = None;
        self.queried.clear();
        // 丢弃发送端会唤醒正在等待 HTTP 响应的查询。
        self.cancel_query = None;
    }

    fn start_query(
        &mut self,
        revision: u64,
    ) -> Result<(u64, tokio::sync::oneshot::Receiver<()>), String> {
        if revision <= self.query_revision {
            return Err("查询已取消。".into());
        }
        self.query_revision = revision;
        self.invalidate_query();
        let (cancel, receiver) = tokio::sync::oneshot::channel();
        self.cancel_query = Some(cancel);
        Ok((self.query_epoch, receiver))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct LegacyLog {
    id: String,
    sn: String,
    file_path: String,
    log_type: String,
    client_type: String,
    file_type: String,
    created_at: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct LegacyDownload {
    id: String,
    serial: String,
    local_path: String,
    directory: String,
    log: Option<LegacyLog>,
    hidden: bool,
}

fn legacy_file(legacy: &Path, name: &str) -> Result<Option<Vec<u8>>, String> {
    let path = legacy.join(name);
    if !path.exists() {
        return Ok(None);
    }
    paths::without_links(&path)?;
    let bytes = std::fs::read(path).map_err(|error| format!("无法读取旧云端记录：{error}"))?;
    Ok(Some(
        bytes
            .strip_prefix(b"\xef\xbb\xbf")
            .map(<[u8]>::to_vec)
            .unwrap_or(bytes),
    ))
}

fn legacy_serials(legacy: &Path) -> Result<Option<Vec<String>>, String> {
    let Some(bytes) = legacy_file(legacy, "proadmin-recent-serials.json")? else {
        return Ok(None);
    };
    let serials: Vec<String> =
        serde_json::from_slice(&bytes).map_err(|_| "旧序列号历史格式无效。")?;
    let mut keys = HashSet::new();
    let serials: Vec<_> = serials
        .iter()
        .map(|serial| serial.trim())
        .filter(|serial| {
            !serial.is_empty()
                && serial.len() <= 128
                && !serial.chars().any(char::is_control)
                && keys.insert(serial.to_ascii_uppercase())
        })
        .take(10)
        .map(str::to_owned)
        .collect();
    Ok(Some(serials))
}

fn legacy_downloads(legacy: &Path) -> Result<Option<HashMap<String, Transfer>>, String> {
    let Some(bytes) = legacy_file(legacy, "proadmin-downloads.json")? else {
        return Ok(None);
    };
    let old: Vec<LegacyDownload> =
        serde_json::from_slice(&bytes).map_err(|_| "旧云端下载记录格式无效。")?;
    let mut transfers = HashMap::new();
    let mut duplicates = HashSet::new();
    for row in old {
        let Some(entry) = row.log else {
            continue;
        };
        if row.id.is_empty() || row.id != entry.id || !row.serial.eq_ignore_ascii_case(&entry.sn) {
            continue;
        }
        let Ok(source) = paths::local_path(&row.local_path) else {
            continue;
        };
        let (Some(root), Ok(identity)) = (source.parent(), paths::report_info(&source)) else {
            continue;
        };
        if !row.directory.is_empty()
            && paths::local_path(&row.directory).ok().as_deref() != Some(root)
        {
            continue;
        }
        if transfers.remove(&row.id).is_some() {
            duplicates.insert(row.id.clone());
        }
        if duplicates.contains(&row.id) {
            continue;
        }
        let name = entry
            .file_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_owned();
        if name.is_empty() || paths::archive_member(&name).is_err() {
            continue;
        }
        let platform = label(&entry.log_type, &entry.client_type, &entry.file_type);
        let transferred = Transfer {
            local: false,
            task_id: None,
            customer: String::new(),
            log: Log {
                id: row.id.clone(),
                serial: row.serial,
                file_path: entry.file_path,
                name,
                kind: entry.log_type,
                label: platform.into(),
                created: entry.created_at,
            },
            root: root.to_path_buf(),
            source,
            stage: "已下载".into(),
            error: String::new(),
            decode_service_error: false,
            failure_revision: None,
            received: identity.size,
            total: Some(identity.size),
            core: false,
            hidden: row.hidden,
            identity: Some(identity),
            checkpoint: Default::default(),
            source_incomplete: false,
        };
        transfers.insert(row.id, transferred);
    }
    Ok(Some(transfers))
}

const RECENT_FILE: &str = "tauri-proadmin-recent-serials.json";
use nasdiag_tauri::engine::CLOUD_DOWNLOADS_FILE as DOWNLOADS_FILE;

fn import_history<T: Serialize>(
    path: &Path,
    read: impl FnOnce() -> Result<Option<T>, String>,
) -> Result<Option<T>, String> {
    if path.exists() {
        return Ok(None);
    }
    let values = read()?;
    if let Some(values) = &values {
        session_store::write(
            path,
            &serde_json::to_vec(values).map_err(|_| "无法保存迁移的云端记录。")?,
        )?;
    }
    Ok(values)
}

pub fn import_legacy(data: &Path, legacy: &Path) -> Vec<String> {
    let recent = import_history(&data.join(RECENT_FILE), || legacy_serials(legacy));
    let transfers = import_history(&data.join(DOWNLOADS_FILE), || legacy_downloads(legacy));
    let mut messages = Vec::new();
    match recent {
        Ok(Some(rows)) => messages.push(format!("已导入 WinUI 序列号历史 {} 条。", rows.len())),
        Ok(None) => {}
        Err(error) => messages.push(error),
    }
    match transfers {
        Ok(Some(rows)) => messages.push(format!("已导入 WinUI 云端下载记录 {} 条。", rows.len())),
        Ok(None) => {}
        Err(error) => messages.push(error),
    }
    messages
}

pub(super) fn recover_history(
    app: &AppHandle,
    legacy: &Path,
    apply: bool,
) -> (usize, usize, Vec<String>) {
    let cloud = app.state::<Cloud>();
    let recent_path = cloud.data.join(RECENT_FILE);
    let downloads_path = cloud.data.join(DOWNLOADS_FILE);
    let mut errors = Vec::new();
    // 下载历史读文件和复核身份在取得状态锁之前完成。
    let recent = if recent_path.exists() {
        Ok(None)
    } else {
        legacy_serials(legacy)
    };
    let downloads = if downloads_path.exists() {
        Ok(None)
    } else {
        legacy_downloads(legacy)
    };
    let mut state = cloud.state.lock().unwrap();
    let mut recent_count = 0;
    let mut download_count = 0;
    match recent {
        Ok(Some(rows)) if !recent_path.exists() && state.recent.is_empty() => {
            recent_count = rows.len();
            if apply && !rows.is_empty() {
                match import_history(&recent_path, || Ok(Some(rows))) {
                    Ok(Some(rows)) => state.recent = rows,
                    Ok(None) => {}
                    Err(error) => errors.push(error),
                }
            }
        }
        Err(error) => errors.push(error),
        _ => {}
    }
    match downloads {
        Ok(Some(rows))
            if !downloads_path.exists() && state.transfers.is_empty() && !cloud.active() =>
        {
            download_count = rows.values().filter(|row| !row.hidden).count();
            if apply && !rows.is_empty() {
                match import_history(&downloads_path, || Ok(Some(rows))) {
                    Ok(Some(rows)) => state.transfers = rows,
                    Ok(None) => {}
                    Err(error) => errors.push(error),
                }
            }
        }
        Err(error) => errors.push(error),
        _ => {}
    }
    (recent_count, download_count, errors)
}

type AuthorizationLock = tokio::sync::Mutex<()>;

pub struct Cloud {
    history_window: tokio::sync::Mutex<()>,
    state: Mutex<State>,
    api: Client,
    download: Client,
    data: PathBuf,
    isolated: bool,
    active: AtomicBool,
    batch_idle: tokio::sync::Notify,
    authorization: AuthorizationLock,
    flashing: Mutex<flashing::State>,
    flashing_busy: AtomicBool,
    stopping: AtomicBool,
}

pub(super) fn publish_state(app: &AppHandle) {
    app.state::<Cloud>().publish(app);
}

pub(super) fn http_client_builder(seconds: u64) -> reqwest::ClientBuilder {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(seconds))
}

pub fn http_client(seconds: u64) -> Result<Client, String> {
    http_client_builder(seconds)
        .read_timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "无法启动网络客户端。".into())
}

fn build_api_url(endpoint: &str, args: &[(&str, &str)]) -> Result<Url, String> {
    let mut url = Url::parse(&format!("{ORIGIN}{endpoint}")).map_err(|_| "日志平台地址无效。")?;
    if !args.is_empty() {
        url.query_pairs_mut().extend_pairs(args.iter().copied());
        // 网页端用 %20 编码查询参数中的空格，避免部分解析器按字面 '+' 处理时间参数；原值中的 '+' 仍保持 %2B。
        if let Some(query) = url.query().map(|q| q.replace('+', "%20")) {
            url.set_query(Some(&query));
        }
    }
    Ok(url)
}

impl Cloud {
    pub(super) fn failed_count(&self) -> usize {
        self.state
            .lock()
            .unwrap()
            .transfers
            .values()
            .filter(|row| !row.hidden && !row.core && row.stage == "失败")
            .count()
    }

    pub fn new(data: &Path, isolated: bool) -> Result<Self, String> {
        let restored = if isolated {
            Ok((true, None))
        } else {
            session_store::read_account::<Session>(&data.join("proadmin-session.dpapi"))
        };
        let (remember, session, auth_error) = match restored {
            Ok((remember, session)) => (remember, session.map(Arc::new), String::new()),
            Err(error) => (true, None, error),
        };
        let load = |name| {
            let path = data.join(name);
            paths::without_links(&path).ok()?;
            std::fs::read(path).ok()
        };
        let mut transfers: HashMap<String, Transfer> = load(DOWNLOADS_FILE)
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        for row in transfers.values_mut() {
            // 已解密表示已经在核心登记。恢复时由核心任务负责展示，移除后不再从传输历史复活。
            if row.stage == "已解密" {
                row.core = true;
            }
            if !crate::mobile::needs_login(&row.stage)
                && !matches!(
                    row.stage.as_str(),
                    "已下载" | "等待分析" | "已解密" | "已解密 · 待登记" | "失败" | "已取消"
                )
            {
                row.stage = "待继续".into();
            }
        }
        Ok(Self {
            state: Mutex::new(State {
                remember,
                session,
                auth_error,
                transfers,
                recent: load(RECENT_FILE)
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .unwrap_or_default(),
                ..State::default()
            }),
            api: http_client(30)?,
            download: http_client(1800)?,
            data: data.to_path_buf(),
            isolated,
            active: AtomicBool::new(false),
            batch_idle: tokio::sync::Notify::new(),
            history_window: tokio::sync::Mutex::new(()),
            authorization: AuthorizationLock::default(),
            flashing: Mutex::new(flashing::State::default()),
            flashing_busy: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
        })
    }

    fn remember(&self, remember: bool, session: Option<&Session>) -> Result<(), String> {
        if self.isolated {
            return Ok(());
        }
        session_store::save_account(&self.data.join("proadmin-session.dpapi"), remember, session)
    }

    fn save(&self, state: &State) -> Result<(), String> {
        session_store::write(
            &self.data.join(DOWNLOADS_FILE),
            &serde_json::to_vec(&state.transfers).map_err(|_| "下载记录格式无效。")?,
        )
    }

    async fn api(
        &self,
        endpoint: &str,
        args: &[(&str, &str)],
        token: &str,
    ) -> Result<Value, String> {
        let url = build_api_url(endpoint, args)?;
        let response = self
            .api
            .get(url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| "无法连接日志平台，请检查网络。")?;
        if response.status() == 401 {
            return Err(AUTH_REQUIRED.into());
        }
        if !response.status().is_success() {
            return Err(format!(
                "日志平台请求失败（HTTP {}），请核对权限或稍后重试。",
                response.status().as_u16()
            ));
        }
        let body = json_body(response).await?;
        match field(&body, "code").as_str() {
            "200" => Ok(body),
            "401" => Err(AUTH_REQUIRED.into()),
            _ => Err("日志平台返回操作失败，请核对权限或稍后重试。".into()),
        }
    }

    async fn authorized(
        &self,
        endpoint: &str,
        args: &[(&str, &str)],
        session: &Arc<Session>,
    ) -> Result<Value, String> {
        let result = self.api(endpoint, args, &session.token).await;
        let mut state = self.state.lock().unwrap();
        if !state
            .session
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, session))
        {
            return Err(AUTH_REQUIRED.into());
        }
        if result.as_ref().is_err_and(|error| error == AUTH_REQUIRED) {
            state.session = None;
            state.expired = true;
            state.auth_error.clear();
            if let Err(error) = self.remember(state.remember, None) {
                state.auth_error = error;
            }
            return Err(AUTH_EXPIRED.into());
        }
        result
    }

    fn session(&self) -> Result<Arc<Session>, String> {
        self.state
            .lock()
            .unwrap()
            .session
            .clone()
            .ok_or_else(|| AUTH_REQUIRED.into())
    }

    pub fn active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub fn stop(&self) {
        self.stopping.store(true, Ordering::Release);
    }

    fn try_begin_batch(&self) -> Result<bool, String> {
        if self.active.swap(true, Ordering::AcqRel) {
            return Ok(false);
        }
        // 等候中的下载、重试或删除可能在退出通知之后才取得独占权。
        if self.stopping.load(Ordering::Acquire) {
            self.finish_batch();
            return Err("程序正在退出，已取消操作。".into());
        }
        Ok(true)
    }

    fn finish_batch(&self) {
        self.active.store(false, Ordering::Release);
        self.batch_idle.notify_waiters();
    }

    fn snapshot(&self, app: &AppHandle) -> Value {
        let engine = &app.state::<Desktop>().engine;
        let config = engine.configuration();
        let state = self.state.lock().unwrap();
        let transfers: Vec<_> = state
            .transfers
            .values()
            .filter(|row| !row.hidden)
            .cloned()
            .collect();
        let mut snapshot = json!({
            "username": state.session.as_ref().map(|s| &s.username),
            "remember": state.remember, "expired": state.expired, "auth_error": state.auth_error,
            "recent": state.recent.iter().take(config.cloud_serial_history_limit as usize).collect::<Vec<_>>(),
            "identities": state.transfers.values().filter(|row| row.identity.is_some())
                .map(|row| json!({"source":row.source,"serial":row.log.serial,"label":row.log.label})).collect::<Vec<_>>(),
            "directory": config.cloud_download_dir, "watch_dirs": config.watch_dirs,
            "days": config.cloud_query_days, "type": config.cloud_list_type,
            "today": OffsetDateTime::now_utc().to_offset(offset!(+8)).date().to_string()
        });
        // 归档副本的文件核验可能等待磁盘，不能同时占住传输状态锁。
        drop(state);
        snapshot["transfers"] = Value::Array(transfers.iter().map(|row| json!({
                "log":row.log, "customer":row.customer, "root":row.root, "source":row.source, "stage":row.stage, "error":row.error,
                "failure_revision":row.failure_revision,
                "decode_service_error":row.decode_service_error,
                "received":row.received, "total":row.total, "core":row.core, "local":row.local, "task_id":row.task_id,
                "source_incomplete":row.source_incomplete,
                "drag_ready":row.identity.is_some() && !row.source_incomplete && !matches!(row.stage.as_str(), "等待下载" | "下载中"),
                "covered": row.stage == "已下载" && row.identity.as_ref().is_some_and(|identity|
                    engine.has_download_analysis(&row.source, identity))
            })).collect());
        snapshot
    }

    fn publish(&self, app: &AppHandle) {
        let _ = app.emit("cloud-state", self.snapshot(app));
    }
}

pub fn field(value: &Value, key: &str) -> String {
    match &value[key] {
        Value::String(text) => text.to_owned(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

pub async fn json_body(mut response: Response) -> Result<Value, String> {
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "平台响应读取失败。")? {
        if data.len() + chunk.len() > 8 * 1024 * 1024 {
            return Err("返回数据过大，请缩小查询范围。".into());
        }
        data.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&data).map_err(|_| "平台响应格式无效，请重新登录或稍后重试。".into())
}

fn label(kind: &str, client: &str, file: &str) -> &'static str {
    match kind {
        "firmware" => "固件",
        "player" => "播放器",
        "client" => match file.to_ascii_uppercase().as_str() {
            "WINDOW_CLIENT_LOG" => "Windows",
            "MACOS_CLIENT_LOG" => "macOS",
            "LINUX_CLIENT_LOG" => "Linux",
            "ANDROID_CLIENT_LOG" => "安卓",
            "HARMONY_CLIENT_LOG" => "鸿蒙",
            "IOS_CLIENT_LOG" => "iOS",
            _ => match client.trim().to_lowercase().as_str() {
                "android" | "安卓" => "安卓",
                "harmony" | "harmonyos" | "鸿蒙" => "鸿蒙",
                "ios" | "iphone" | "ipad" => "iOS",
                "windows" | "win" | "win32" | "win64" => "Windows",
                "macos" | "mac" | "osx" => "macOS",
                "linux" => "Linux",
                "pc" => "PC",
                "web" => "Web",
                "apple tv" | "appletv" | "tvos" => "Apple TV",
                _ => "",
            },
        },
        _ => "",
    }
}

fn filename(value: &str) -> Result<String, String> {
    let name: String = value
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim().trim_end_matches('.');
    if name.is_empty() || name.encode_utf16().count() > 200 {
        return Err("日志平台返回了无效文件名。".into());
    }
    Ok(if paths::archive_member(name).is_ok() {
        name.into()
    } else {
        format!("_{name}")
    })
}

async fn query(
    app: &AppHandle,
    serial: &str,
    from: &str,
    to: &str,
    kind: &str,
    revision: u64,
) -> Result<(u64, Vec<Log>), String> {
    let serial = serial.trim();
    if serial.is_empty() || serial.len() > 128 || serial.chars().any(char::is_control) {
        return Err("请输入有效的 NAS 序列号。".into());
    }
    let date = format_description!("[year]-[month]-[day]");
    let api_date = format_description!("[year]:[month]:[day]");
    let parse = |text: &str| Date::parse(text, date).map_err(|_| "请输入有效的上传日期。");
    let (from, to) = (parse(from)?, parse(to)?);
    if !(0..=6).contains(&(to - from).whole_days()) {
        return Err("请选择连续 1 至 7 天的上传日期。".into());
    }
    if !matches!(kind, "" | "firmware" | "client" | "player") {
        return Err("请选择有效的日志类型。".into());
    }
    let cloud = app.state::<Cloud>();
    let (epoch, mut cancel) = cloud.state.lock().unwrap().start_query(revision)?;
    let session = cloud.session()?;
    let from = format!("{} 00:00:00", from.format(api_date).unwrap());
    let to = format!("{} 23:59:59", to.format(api_date).unwrap());
    let mut found = HashMap::new();
    let mut seen = HashSet::new();
    for page in 1..=500 {
        if cloud.state.lock().unwrap().query_epoch != epoch {
            return Err("查询已取消。".into());
        }
        let number = page.to_string();
        let mut args = vec![
            ("sn", serial),
            ("pageNum", &number),
            ("pageSize", "30"),
            ("params[createBeginTime]", &from),
            ("params[createEndTime]", &to),
        ];
        if !kind.is_empty() {
            args.push(("logType", kind));
        }
        let body = tokio::select! {
            biased;
            _ = &mut cancel => return Err("查询已取消。".into()),
            result = cloud.authorized("prod-api/oss/log/list", &args, &session) => result?,
        };
        let rows = body["data"]["data"]
            .as_array()
            .ok_or("日志平台未返回有效列表。")?;
        let mut added = false;
        for row in rows {
            let id = field(row, "id");
            if id.is_empty() {
                return Err("日志记录缺少下载编号。".into());
            }
            added |= seen.insert(id.clone());
            if !field(row, "sn").trim().eq_ignore_ascii_case(serial) {
                continue;
            }
            let file_path = field(row, "filePath");
            let name = filename(&file_path)?;
            let kind = field(row, "logType").to_ascii_lowercase();
            let label = label(&kind, &field(row, "clientType"), &field(row, "fileType")).into();
            found.entry(id.clone()).or_insert(Log {
                id,
                serial: serial.into(),
                file_path,
                name,
                kind,
                label,
                created: field(row, "createTime"),
            });
        }
        if rows.len() < 30 {
            break;
        }
        if !added || page == 500 {
            return Err("平台分页未前进或结果过多，请缩小日期范围。".into());
        }
    }
    let mut logs: Vec<_> = found.values().cloned().collect();
    logs.sort_by(|a, b| b.created.cmp(&a.created).then(a.id.cmp(&b.id)));
    let limit = app
        .state::<Desktop>()
        .engine
        .configuration()
        .cloud_serial_history_limit as usize;
    let mut state = cloud.state.lock().unwrap();
    if epoch != state.query_epoch {
        return Err("查询已取消。".into());
    }
    state.queried = found;
    state.queried_epoch = Some(epoch);
    state.recent.retain(|old| !old.eq_ignore_ascii_case(serial));
    state.recent.insert(0, serial.to_owned());
    state.recent.truncate(limit);
    session_store::write(
        &cloud.data.join("tauri-proadmin-recent-serials.json"),
        &serde_json::to_vec(&state.recent).map_err(|_| "无法保存序列号历史。")?,
    )?;
    Ok((epoch, logs))
}

fn https_download(value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| "平台未返回有效下载地址。")?;
    if url.scheme() != "https"
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("平台未返回有效的 HTTPS 下载地址。".into());
    }
    Ok(url)
}

fn download_root(engine: &Engine) -> Result<PathBuf, String> {
    let config = engine.configuration();
    if config.cloud_download_dir.is_empty() {
        return Err("请在日志平台设置下载位置。".into());
    }
    if !config
        .watch_dirs
        .iter()
        .any(|root| root.eq_ignore_ascii_case(&config.cloud_download_dir))
    {
        return Err("下载目录已从监控清单移除，请重新选择。".into());
    }
    let root = paths::local_path(&config.cloud_download_dir)?;
    if !root.is_dir() {
        return Err("下载目录不可用，请重新选择。".into());
    }
    Ok(root)
}

fn canceled(app: &AppHandle, id: &str) -> bool {
    app.state::<Desktop>().exiting.load(Ordering::Acquire)
        || app
            .state::<Cloud>()
            .state
            .lock()
            .unwrap()
            .canceled
            .contains(id)
}

pub(crate) async fn while_active<T>(
    app: &AppHandle,
    id: &str,
    work: impl Future<Output = T>,
) -> Result<T, String> {
    tokio::select! {
        value = work => Ok(value),
        () = async {
            while !canceled(app, id) { tokio::time::sleep(Duration::from_millis(150)).await; }
        } => Err("已取消".into()),
    }
}

async fn stream(app: &AppHandle, log: &Log, root: &Path, mut url: Url) -> Result<PathBuf, String> {
    let cloud = app.state::<Cloud>();
    paths::without_links(root)?;
    let mut attempts = 0;
    let mut response = loop {
        if canceled(app, &log.id) {
            return Err("已取消".into());
        }
        let response = cloud
            .download
            .get(url.clone())
            .send()
            .await
            .map_err(|_| "下载连接中断，请重试。")?;
        if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) && attempts < 5 {
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| url.join(v).ok())
                .ok_or("下载重定向无效。")?;
            url = https_download(location.as_str())?;
            attempts += 1;
            continue;
        }
        if !response.status().is_success() || response.status() == 206 {
            return Err(format!(
                "日志文件下载失败（HTTP {}）。",
                response.status().as_u16()
            ));
        }
        break response;
    };
    if response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|kind| kind.contains("json") || kind.contains("html"))
    {
        return Err("下载地址返回错误页面，请刷新列表后重试。".into());
    }
    let total = response.content_length();
    let mut partial = tempfile::Builder::new()
        .prefix(".nasdiag-")
        .suffix(".part")
        .tempfile_in(root)
        .map_err(|_| "无法创建临时下载文件，请检查目录权限。")?;
    let mut received = 0_u64;
    let mut prefix = Vec::new();
    let mut last = Instant::now();
    transfer_progress(app, &log.id, 0, total);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "日志下载中断，请重试。")?
    {
        if canceled(app, &log.id) {
            return Err("已取消".into());
        }
        if prefix.len() < 256 {
            prefix.extend_from_slice(&chunk[..chunk.len().min(256 - prefix.len())]);
        }
        partial
            .write_all(&chunk)
            .map_err(|_| "写入下载文件失败，请检查磁盘空间。")?;
        received += chunk.len() as u64;
        if last.elapsed() >= Duration::from_millis(150) {
            transfer_progress(app, &log.id, received, total);
            last = Instant::now();
        }
    }
    if received == 0 || total.is_some_and(|size| size != received) {
        return Err("日志下载不完整，请重试。".into());
    }
    transfer_progress(app, &log.id, received, total);
    transfer_stage(app, &log.id, "核验中");
    if String::from_utf8_lossy(&prefix)
        .trim_start_matches(['\u{feff}', ' ', '\r', '\n', '\t'])
        .starts_with(['<', '{'])
    {
        return Err("下载内容为错误页面，请刷新列表后重试。".into());
    }
    partial
        .as_file()
        .sync_all()
        .map_err(|_| "保存下载文件失败。")?;
    if canceled(app, &log.id) {
        return Err("已取消".into());
    }
    paths::without_links(root)?;
    publish_file(partial, root, &log.name)
}

pub fn publish_file(
    mut partial: tempfile::NamedTempFile,
    root: &Path,
    name: &str,
) -> Result<PathBuf, String> {
    let extension = if name.to_ascii_lowercase().ends_with(".tar.gz") {
        ".tar.gz"
    } else {
        name.rfind('.').map_or("", |index| &name[index..])
    };
    for index in 0..10000 {
        let destination = root.join(if index == 0 {
            name.to_owned()
        } else {
            format!(
                "{} ({index}){extension}",
                &name[..name.len() - extension.len()]
            )
        });
        match partial.persist_noclobber(&destination) {
            Ok(_) => return Ok(destination),
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                partial = error.file
            }
            Err(_) => return Err("无法发布完整下载文件，请检查目标目录。".into()),
        }
    }
    Err("下载目录中同名文件过多，请先整理该目录。".into())
}

async fn download(
    app: &AppHandle,
    row: Transfer,
    suppress: bool,
) -> Result<Option<Transfer>, String> {
    let cloud = app.state::<Cloud>();
    let id = &row.log.id;
    if canceled(app, id) {
        return Err("已取消".into());
    }
    let source = if row.reusable_source() {
        row.source.clone()
    } else if row.local {
        return Err("本地原包已移除或被替换，请重新选择原包。".into());
    } else {
        let session = cloud.session()?;
        if !session
            .permissions
            .iter()
            .any(|permission| permission == "oss:log:url" || permission == "*:*:*")
        {
            return Err("此账号没有日志下载权限，请联系平台管理员。".into());
        }
        let body = while_active(
            app,
            id,
            cloud.authorized(
                "prod-api/oss/log/url",
                &[("id", id), ("filePath", &row.log.file_path)],
                &session,
            ),
        )
        .await??;
        let url = https_download(&field(&body, "data"))?;
        // 只取消网络等待。stream 持有临时文件，写入和最终发布均为同步操作。
        let source = while_active(app, id, stream(app, &row.log, &row.root, url)).await??;
        if row.source_incomplete {
            // 重新下载失败时仍保留旧原包的任务绑定，只有新包通过预检才切换。
            crate::mobile::check_source(app, id, &source).await?;
        }
        source
    };
    if canceled(app, id) {
        return Err("已取消".into());
    }
    let mobile = row.log.mobile();
    {
        let mut state = cloud.state.lock().unwrap();
        let stored = state.transfers.get_mut(id).unwrap();
        stored.identity = Some(paths::report_info(&source)?);
        if stored.source_incomplete {
            stored.checkpoint = Default::default();
            stored.source_incomplete = false;
        }
        stored.source = source.clone();
        stored.set_stage(if mobile { "等待解密" } else { "已下载" });
        if mobile {
            let pending = stored.clone();
            cloud.save(&state)?;
            return Ok(Some(pending));
        }
        cloud.save(&state)?;
    }
    if row.log.firmware() || row.log.pc() {
        let engine = app.state::<Desktop>().engine.clone();
        let source = source.to_string_lossy().into_owned();
        let customer = row.customer.clone();
        tauri::async_runtime::spawn_blocking(move || {
            engine.enqueue_download(&source, suppress, &customer)
        })
        .await
        .map_err(|_| "日志已下载，分析队列暂不可用。")??;
        let mut state = cloud.state.lock().unwrap();
        let stored = state.transfers.get_mut(id).unwrap();
        stored.core = true;
        stored.stage = "等待分析".into();
        cloud.save(&state)?;
    }
    Ok(None)
}

pub(crate) fn drag_file(
    app: &AppHandle,
    id: &str,
) -> Result<nasdiag_tauri::engine::DragFile, String> {
    let cloud = app.state::<Cloud>();
    let state = cloud.state.lock().unwrap();
    let row = state
        .transfers
        .get(id)
        .filter(|row| !row.hidden)
        .ok_or("日志任务已移除，请从列表重新选择。")?;
    if row.source_incomplete {
        return Err("日志包不完整，请重新下载原包。".into());
    }
    let identity = row
        .identity
        .as_ref()
        .filter(|_| !matches!(row.stage.as_str(), "等待下载" | "下载中"))
        .ok_or("本机原包尚未就绪，请等待下载完成或重新下载。")?;
    nasdiag_tauri::engine::DragFile::checked(&row.source, identity)
}

pub(crate) fn transfer_stage(app: &AppHandle, id: &str, stage: &str) {
    let cloud = app.state::<Cloud>();
    if let Some(row) = cloud.state.lock().unwrap().transfers.get_mut(id) {
        row.set_stage(stage);
        if stage == "已解密" {
            row.core = true;
        }
    }
    cloud.publish(app);
}

pub(crate) fn transfer_progress(app: &AppHandle, id: &str, received: u64, total: Option<u64>) {
    let cloud = app.state::<Cloud>();
    let stage = {
        let mut state = cloud.state.lock().unwrap();
        let Some(row) = state.transfers.get_mut(id) else {
            return;
        };
        // 取消或响应先到时，忽略 HTTP 请求体迟到的字节通知。
        if !matches!(row.stage.as_str(), "下载中" | "上传中" | "下载结果") {
            return;
        }
        row.progress(received, total);
        row.stage.clone()
    };
    if matches!(stage.as_str(), "解密中" | "尝试 Apple TV 解密") {
        cloud.publish(app);
        return;
    }
    // 高频字节更新不再重新核验整个下载历史。阶段切换仍由完整快照重置。
    let _ = app.emit(
        "cloud-progress",
        json!({"id":id,"stage":stage,"received":received,"total":total}),
    );
}

pub(crate) fn mark_incomplete_source(app: &AppHandle, id: &str) -> Result<bool, String> {
    let cloud = app.state::<Cloud>();
    let mut state = cloud.state.lock().unwrap();
    let row = state.transfers.get_mut(id).ok_or("下载任务已不存在。")?;
    if row.local {
        return Ok(false);
    }
    row.source_incomplete = true;
    cloud.save(&state)?;
    Ok(true)
}

pub(crate) fn transfer_canceled(app: &AppHandle, id: &str) -> bool {
    canceled(app, id)
}

async fn download_batch(
    app: &AppHandle,
    batch: Vec<Transfer>,
    decode: tokio::sync::mpsc::UnboundedSender<Transfer>,
) {
    let suppress = batch.len() > 1;
    for item in batch {
        let id = item.log.id.clone();
        if !item.local {
            transfer_stage(app, &id, "下载中");
        }
        let result = match download(app, item, suppress).await {
            Ok(Some(row)) => {
                app.state::<Cloud>().publish(app);
                if decode.send(row).is_ok() {
                    continue;
                }
                Err("解密队列已关闭，原包已保留，请重试。".into())
            }
            Ok(None) => Ok(()),
            Err(error) => Err(error),
        };
        finish_transfer(app, &id, result.map_err(ProcessError::from));
    }
}

fn finish_transfer(app: &AppHandle, id: &str, result: Result<(), ProcessError>) {
    let cloud = app.state::<Cloud>();
    let mut state = cloud.state.lock().unwrap();
    let row = state.transfers.get_mut(id).unwrap();
    if let Err(error) = result {
        let (decode_service_error, error) = error.into_feedback();
        if row.stage != "已解密 · 待登记" && !crate::mobile::needs_login(&row.stage) {
            row.set_stage(if error == "已取消" {
                "已取消"
            } else {
                "失败"
            });
        }
        row.decode_service_error = decode_service_error;
        row.error = error;
    }
    if let Err(error) = cloud.save(&state) {
        state.transfers.get_mut(id).unwrap().error = error;
    }
    state.canceled.remove(id);
    drop(state);
    cloud.publish(app);
}

async fn transfer_batch(app: AppHandle, batch: Vec<Transfer>, pins: Vec<std::fs::File>) {
    let cloud = app.state::<Cloud>();
    let engine = app.state::<Desktop>().engine.clone();
    let roots: Vec<_> = batch.iter().map(|row| row.root.clone()).collect();
    // 一个批次内下载和解密各自串行。只传递原包记录，两边都结束后才释放目录和原包保护。
    let (send, mut pending) = tokio::sync::mpsc::unbounded_channel();
    tokio::join!(download_batch(&app, batch, send), async {
        let mut service_unavailable = false;
        while let Some(row) = pending.recv().await {
            let id = &row.log.id;
            let result = if canceled(&app, id) {
                Err("已取消".into())
            } else if !row.reusable_source() {
                Err("排队期间原包已移除或被替换，请重新选择原包。".into())
            } else {
                crate::mobile::process(
                    &app,
                    id,
                    &row.source,
                    row.log.label == "iOS",
                    row.local,
                    service_unavailable,
                )
                .await
            };
            // 明确的 5xx 才跳过本批次后续网络解密。单个慢任务不会阻止其他原包尝试。
            service_unavailable |= matches!(
                result,
                Err(ProcessError::Service(crate::mobile::ServiceFailure::Http(
                    _
                )))
            );
            finish_transfer(&app, id, result);
        }
    });
    drop(pins);
    engine.release_transfers(&roots);
    cloud.finish_batch();
}

fn existing_download(engine: &Engine, row: &Transfer) -> Option<PathBuf> {
    if row.source_incomplete {
        return None;
    }
    if row.complete_file() {
        Some(row.source.clone())
    } else {
        engine.archived_download(&row.source, row.identity.as_ref()?)
    }
}

fn plan_batch(
    state: &State,
    engine: &Engine,
    ids: &[String],
    retry: bool,
    customer: &str,
) -> Result<(Vec<Transfer>, Vec<Value>), String> {
    let customer = Engine::download_customer(customer)?;
    let mut batch = Vec::new();
    let mut unique = HashSet::new();
    let mut existing = Vec::new();
    let mut destination = None;
    for id in ids.iter().filter(|id| unique.insert(id.as_str())) {
        let old = state.transfers.get(id);
        let log = if retry {
            old.map(|row| &row.log)
        } else {
            state.queried.get(id)
        }
        .ok_or("下载清单已变化，请刷新后重试。")?
        .clone();
        if !retry && let Some(path) = old.and_then(|row| existing_download(engine, row)) {
            existing.push(json!({"id": id, "name": log.name, "path": path}));
            continue;
        }
        let retained = old.filter(|_| retry);
        let binding = retained.filter(|row| row.source_incomplete || row.complete_file());
        let valid_source = binding.filter(|row| !row.source_incomplete);
        if retained.is_some_and(|row| row.local) && valid_source.is_none() {
            return Err("本地原包已移除或被替换，请重新选择原包。".into());
        }
        if valid_source.is_none() && state.session.is_none() {
            return Err(AUTH_REQUIRED.into());
        }
        let root = if let Some(row) = retained {
            row.root.clone()
        } else {
            if destination.is_none() {
                let root = download_root(engine)?;
                destination = Some(if customer.is_empty() {
                    root
                } else {
                    root.join(customer)
                });
            }
            destination.clone().unwrap()
        };
        batch.push(Transfer {
            local: retained.is_some_and(|row| row.local),
            task_id: retained.and_then(|row| row.task_id.clone()),
            log,
            root,
            customer: retained
                .map_or(customer, |row| row.customer.as_str())
                .into(),
            source: binding.map(|row| row.source.clone()).unwrap_or_default(),
            stage: if retained.is_some_and(|row| row.local) {
                "等待解密"
            } else {
                "等待下载"
            }
            .into(),
            error: String::new(),
            decode_service_error: false,
            failure_revision: None,
            received: 0,
            total: None,
            core: false,
            hidden: false,
            identity: binding.and_then(|row| row.identity.clone()),
            checkpoint: binding
                .map(|row| row.checkpoint.clone())
                .unwrap_or_default(),
            source_incomplete: retained.is_some_and(|row| row.source_incomplete),
        });
    }
    Ok((batch, existing))
}

pub fn enqueue_inputs(
    app: &AppHandle,
    inputs: &[String],
    background: bool,
    retry_id: Option<&str>,
    platform: Option<&str>,
) -> Result<Vec<String>, String> {
    let engine = &app.state::<Desktop>().engine;
    let cloud = app.state::<Cloud>();
    let paths = if let Some(id) = retry_id {
        vec![engine.mobile_input(id)?]
    } else {
        inputs
            .iter()
            .map(|input| paths::local_path(input))
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut ordinary = Vec::new();
    let mut mobile = Vec::new();
    let mut seen = HashSet::new();
    for source in paths {
        if source.is_dir() || !source.is_file() {
            if platform.is_some() || !source.is_dir() {
                return Err("请选择可读取的移动端日志包。".into());
            }
            ordinary.push(source.to_string_lossy().into_owned());
            continue;
        }
        let recognized = if let Some(choice) = platform {
            if !(client_zip::is_zip(&source)
                || choice == "安卓／鸿蒙" && client_zip::is_xlog(&source))
            {
                return Err("iOS 支持 ZIP，安卓和鸿蒙支持 ZIP 或 XLOG。".into());
            }
            Some(choice)
        } else {
            client_zip::mobile_type(&source)
        };
        if let Some(label) = recognized {
            let identity = paths::report_info(&source)?;
            if seen.insert((source.clone(), identity.identity.clone())) {
                mobile.push((source, identity, label.to_owned()));
            }
        } else if analyzer::is_archive(&source) {
            ordinary.push(source.to_string_lossy().into_owned());
        } else {
            return Err("请选择 TGZ、TAR.GZ、ZIP、XLOG 或日志目录。".into());
        }
    }
    let enqueue_ordinary = || {
        if ordinary.is_empty() {
            Ok(Vec::new())
        } else if background {
            engine.enqueue_background(&ordinary)
        } else {
            engine.enqueue(&ordinary)
        }
    };
    if mobile.is_empty() {
        return enqueue_ordinary();
    }
    if !cloud.try_begin_batch()? {
        return Err("已有云端日志或解密批次正在处理，请稍后再试。".into());
    }
    let result = (|| {
        let mut state = cloud.state.lock().unwrap();
        let mut batch = Vec::new();
        for (source, identity, label) in mobile {
            let old = state.transfers.values().find(|row| {
                row.source == source && row.identity.as_ref() == Some(&identity) && row.log.mobile()
            });
            if let Some(old) = old {
                let decoded = &old.checkpoint;
                if old.stage == "已解密"
                    && decoded.output_identity.as_ref().is_some_and(|expected| {
                        paths::directory_identity(&decoded.output).as_ref() == Ok(expected)
                    })
                    || crate::mobile::needs_login(&old.stage) && !old.hidden
                {
                    continue;
                }
                let mut row = old.clone();
                // 已删除解密结果后重新发起解密，不沿用上一次的下载编号。
                if old.stage == "已解密" && !decoded.archive.exists() && !decoded.output.exists()
                {
                    row.checkpoint = Default::default();
                }
                row.core = false;
                if let Some(id) = retry_id {
                    row.task_id = Some(id.to_owned());
                }
                row.set_stage("等待解密");
                row.error.clear();
                row.hidden = false;
                batch.push(row);
                continue;
            }
            let id = format!("local-{}-{}", identity.identity, identity.write_time);
            let root = source.parent().ok_or("原包目录无效。")?.to_path_buf();
            let name = source
                .file_name()
                .ok_or("原包文件名无效。")?
                .to_string_lossy()
                .into_owned();
            batch.push(Transfer {
                local: true,
                customer: String::new(),
                task_id: retry_id.map(str::to_owned),
                log: Log {
                    id,
                    serial: String::new(),
                    file_path: String::new(),
                    name,
                    kind: "client".into(),
                    label,
                    created: OffsetDateTime::now_utc()
                        .format(&time::format_description::well_known::Rfc3339)
                        .unwrap_or_default(),
                },
                root,
                source,
                stage: "等待解密".into(),
                error: String::new(),
                decode_service_error: false,
                failure_revision: None,
                received: 0,
                total: None,
                core: false,
                hidden: false,
                identity: Some(identity),
                checkpoint: Default::default(),
                source_incomplete: false,
            });
        }
        if batch.is_empty() {
            return Ok((enqueue_ordinary()?, batch, Vec::new()));
        }
        let inputs: Vec<_> = batch
            .iter()
            .filter_map(|row| Some((row.source.clone(), row.identity.clone()?)))
            .collect();
        let roots: Vec<_> = batch.iter().map(|row| row.root.clone()).collect();
        let pins = engine.reserve_local_transfers(&inputs)?;
        let previous = state.transfers.clone();
        for row in &batch {
            state.transfers.insert(row.log.id.clone(), row.clone());
        }
        let save = cloud.save(&state).and_then(|()| enqueue_ordinary());
        match save {
            Ok(mut ids) => {
                ids.extend(batch.iter().map(|row| row.log.id.clone()));
                Ok((ids, batch, pins))
            }
            Err(error) => {
                state.transfers = previous;
                let restore = cloud.save(&state);
                engine.release_transfers(&roots);
                restore?;
                Err(error)
            }
        }
    })();
    match result {
        Ok((ids, batch, pins)) if !batch.is_empty() => {
            cloud.publish(app);
            tauri::async_runtime::spawn(transfer_batch(app.clone(), batch, pins));
            Ok(ids)
        }
        result => {
            cloud.finish_batch();
            result.map(|(ids, _, _)| ids)
        }
    }
}

async fn begin_batch(
    app: &AppHandle,
    ids: &[String],
    query_epoch: Option<u64>,
    latest: bool,
    retry: bool,
    customer: &str,
    resume_decode: bool,
) -> Result<Value, String> {
    let cloud = app.state::<Cloud>();
    if flashing::pending(&cloud) || cloud.flashing_busy.load(Ordering::Acquire) {
        return Err("请先保存或明确放弃刷机包链接，再下载日志。".into());
    }
    if ids.is_empty() && !latest {
        return Err("请勾选要下载的日志。".into());
    }
    loop {
        let idle = cloud.batch_idle.notified();
        if cloud.try_begin_batch()? {
            break;
        }
        if !resume_decode {
            return Err("已有下载批次正在处理。".into());
        }
        idle.await;
    }
    let prepare = async {
        let engine = &app.state::<Desktop>().engine;
        let (batch, existing, session) = {
            let state = cloud.state.lock().unwrap();
            if resume_decode
                && !state
                    .transfers
                    .get(&ids[0])
                    .is_some_and(|row| !row.hidden && crate::mobile::needs_login(&row.stage))
            {
                return Err("任务已经继续或已移除。".into());
            }
            if query_epoch.is_some_and(|epoch| {
                state.queried_epoch != Some(epoch) || state.query_epoch != epoch
            }) {
                return Err("查询条件已变化，请重新查询。".into());
            }
            let latest_id;
            let ids = if latest {
                if state.queried.is_empty() {
                    return Err("下载失败：当前条件下没有日志。".into());
                }
                let log = state
                    .queried
                    .values()
                    .filter(|log| log.firmware())
                    .min_by(|a, b| b.created.cmp(&a.created).then(a.id.cmp(&b.id)))
                    .ok_or("当前条件下没有可下载的固件日志。")?;
                latest_id = [log.id.clone()];
                &latest_id
            } else {
                ids
            };
            let (batch, existing) = plan_batch(&state, engine, ids, retry, customer)?;
            let session = batch
                .iter()
                .any(|row| !row.reusable_source())
                .then(|| state.session.clone().ok_or(AUTH_REQUIRED))
                .transpose()?;
            (batch, existing, session)
        };
        if let Some(session) = &session {
            let verified = while_active(
                app,
                &batch[0].log.id,
                cloud.authorized("prod-api/getInfo", &[], session),
            )
            .await?;
            cloud.publish(app);
            verified?;
        }
        let mut state = cloud.state.lock().unwrap();
        if session.as_ref().is_some_and(|session| {
            state
                .session
                .as_ref()
                .is_none_or(|current| !Arc::ptr_eq(current, session))
        }) {
            return Err(AUTH_REQUIRED.into());
        }
        if query_epoch.is_some_and(|epoch| state.query_epoch != epoch) {
            return Err("查询条件已变化，请重新查询。".into());
        }
        let Some(first) = batch.first() else {
            return Ok((batch, Vec::new(), existing));
        };
        let root = first.root.clone();
        let pins = if first.local {
            let identity = first.identity.clone().ok_or("原包身份不可用。")?;
            engine.reserve_local_transfers(&[(first.source.clone(), identity)])?
        } else {
            engine.reserve_transfers(&root)?
        };
        let previous = state.transfers.clone();
        for row in &batch {
            state.transfers.insert(row.log.id.clone(), row.clone());
        }
        if let Err(error) = cloud.save(&state) {
            state.transfers = previous;
            engine.release_transfers(&[root]);
            return Err(error);
        }
        Ok((batch, pins, existing))
    }
    .await;
    match prepare {
        Ok((batch, pins, existing)) => {
            let queued = batch.len();
            if queued == 0 {
                cloud.finish_batch();
                return Ok(json!({"queued": queued, "existing": existing}));
            }
            cloud.publish(app);
            tauri::async_runtime::spawn(transfer_batch(app.clone(), batch, pins));
            if !retry && existing.is_empty() {
                if let Some(window) = app.get_webview_window("cloud") {
                    let _ = window.hide();
                }
                desktop::hide_main(app);
            }
            Ok(json!({"queued": queued, "existing": existing}))
        }
        Err(error) => {
            cloud.finish_batch();
            Err(error)
        }
    }
}

#[tauri::command]
pub async fn open_cloud(app: AppHandle, serial: Option<String>) -> Result<(), String> {
    let cloud = app.state::<Cloud>();
    if serial.as_ref().is_some_and(|serial| !serial.is_empty()) {
        if cloud.flashing_busy.load(Ordering::Acquire) {
            return Err("正在生成或保存刷机包链接，暂不能切换设备，请等待结束。".into());
        }
        if flashing::pending(&cloud) {
            if !flashing::confirm_discard(&app).await? {
                return Ok(());
            }
            flashing::discard(&cloud)?;
            if let Some(window) = app.get_webview_window("cloud") {
                let _ = window.emit("cloud-flashing-discarded", ());
            }
        }
    }
    show_cloud(&app, serial)
}

fn show_cloud(app: &AppHandle, serial: Option<String>) -> Result<(), String> {
    let cloud = app.state::<Cloud>();
    // 先按登录区是否显示确定初始尺寸，让原生居中以实际内容高度为准。
    let initial_height = if cloud.state.lock().unwrap().session.is_some() {
        120.
    } else {
        152.
    };
    if let Some(window) = app.get_webview_window("cloud") {
        let was_hidden = !window.is_visible().unwrap_or(false);
        if was_hidden {
            crate::window_appearance::fit_cloud_height(&window, initial_height);
        }
        let serial = serial.filter(|s| !s.is_empty());
        let has_serial = serial.is_some();
        // 复用已隐藏窗口或切换设备时先下发最新状态，避免跨天或改设置后仍沿用旧默认范围。
        if was_hidden || has_serial {
            let _ = window.emit("cloud-state", cloud.snapshot(app));
        }
        if let Some(serial) = serial {
            let _ = window.emit("cloud-device", serial);
        }
        let _ = window.emit(
            "cloud-opened",
            json!({ "reset": was_hidden && !has_serial }),
        );
        return crate::window_appearance::show_themed(&window, true)
            .map_err(|e| format!("打开云端日志失败：{e}"));
    }
    cloud.state.lock().unwrap().initial_serial = serial.filter(|s| !s.is_empty());
    let window = {
        let _sync_guard = crate::ball::defer_sync();
        WebviewWindowBuilder::new(app, "cloud", WebviewUrl::App("cloud.html".into()))
            .title("云端日志 · NAS诊断助手")
            .inner_size(480., initial_height)
            .min_inner_size(480., 120.)
            .max_inner_size(560., 600.)
            .decorations(false)
            .transparent(true)
            .visible(false)
            .build()
            .map_err(|e| format!("打开云端日志失败：{e}"))?
    };
    let other = window.clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let app = other.app_handle();
            if app.state::<Desktop>().exiting.load(Ordering::SeqCst) {
                return;
            }
            if app.state::<Cloud>().flashing_busy.load(Ordering::Acquire) {
                let _ = other.emit(
                    "cloud-flashing-blocked",
                    "正在生成或保存刷机包链接，请等待结束后再关闭。",
                );
                return;
            }
            if flashing::pending(&app.state::<Cloud>()) {
                let app = app.clone();
                let other = other.clone();
                tauri::async_runtime::spawn(async move {
                    if flashing::confirm_discard(&app).await.unwrap_or(false)
                        && flashing::discard(&app.state::<Cloud>()).is_ok()
                    {
                        let _ = other.emit("cloud-flashing-discarded", ());
                        let _ = other.close();
                    }
                });
                return;
            }
            if let Some(history) = app.get_webview_window("cloud-history") {
                let _ = crate::window_appearance::hide_cloud_history(&history);
            }
            other
                .app_handle()
                .state::<Cloud>()
                .state
                .lock()
                .unwrap()
                .invalidate_query();
            let _ = other.emit("cloud-closed", ());
            let _ = other.hide();
        }
    });
    crate::window_appearance::show_themed(&window, true)
        .map_err(|e| format!("显示云端日志失败：{e}"))
}

pub(crate) fn decode_cookie(value: &str) -> String {
    let mut result = Vec::new();
    let mut bytes = value.as_bytes().iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        if byte == b'%' && bytes.peek().is_some_and(u8::is_ascii_hexdigit) {
            let a = bytes.next().unwrap();
            if let Some(b) = bytes.next_if(u8::is_ascii_hexdigit) {
                result.push(
                    ((a as char).to_digit(16).unwrap() * 16 + (b as char).to_digit(16).unwrap())
                        as u8,
                );
            } else {
                result.extend_from_slice(&[byte, a]);
            }
        } else {
            result.push(byte);
        }
    }
    String::from_utf8_lossy(&result).into_owned()
}

pub(super) fn legacy_account_available(data: &Path, legacy: &Path) -> bool {
    session_store::legacy_account_available(
        &data.join("proadmin-session.dpapi"),
        &legacy.join("proadmin-session.dat"),
    )
}

fn session_from_profile(token: String, body: &Value) -> Result<Session, String> {
    let username = field(&body["user"], "userName");
    if username.is_empty() {
        return Err("日志平台未返回账号信息。".into());
    }
    let permissions = body["permissions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    Ok(Session {
        token,
        username,
        permissions,
    })
}

pub(super) async fn restore_legacy_account(app: &AppHandle, legacy: &Path) -> Result<(), String> {
    let cloud = app.state::<Cloud>();
    if cloud.isolated || !legacy_account_available(&cloud.data, legacy) {
        return Ok(());
    }
    let _authorization = cloud.authorization.lock().await;
    let epoch = {
        let state = cloud.state.lock().unwrap();
        if state.session.is_some() || !state.remember {
            return Ok(());
        }
        state.session_epoch
    };
    let old = legacy.join("proadmin-session.dat");
    let Some(bytes) = session_store::read(&old)? else {
        return Ok(());
    };
    let token = String::from_utf8(bytes).map_err(|_| "WinUI 日志平台会话格式无效。")?;
    if token.is_empty() || token.len() > 16384 || token.chars().any(char::is_control) {
        return Err("WinUI 日志平台会话格式无效。".into());
    }
    let verified = cloud
        .api("prod-api/getInfo", &[], &token)
        .await
        .and_then(|profile| session_from_profile(token, &profile));
    let mut state = cloud.state.lock().unwrap();
    if state.session_epoch != epoch
        || state.session.is_some()
        || !state.remember
        || !legacy_account_available(&cloud.data, legacy)
    {
        return Ok(());
    }
    let result = match verified {
        Ok(session) => {
            cloud.remember(true, Some(&session))?;
            state.session = Some(Arc::new(session));
            state.expired = false;
            state.auth_error.clear();
            Ok(())
        }
        Err(error) if error == AUTH_REQUIRED => {
            cloud.remember(true, None)?;
            state.expired = true;
            state.auth_error.clear();
            Ok(())
        }
        Err(error) => {
            state.auth_error.clone_from(&error);
            Err(error)
        }
    };
    drop(state);
    cloud.publish(app);
    result
}

async fn authorization(app: AppHandle) -> Result<(), String> {
    let cloud = app.state::<Cloud>();
    if cloud.isolated {
        return Err("隔离预览禁用生产平台登录。".into());
    }
    let _guard = cloud.authorization.lock().await;
    if let Some(window) = app.get_webview_window("cloud-auth") {
        return window.set_focus().map_err(|_| "无法聚焦授权窗口。".into());
    }
    if cloud.session().is_ok() {
        return Ok(());
    }
    let origin = Url::parse(ORIGIN).unwrap();
    let owner = app.clone();
    let window = {
        let _sync_guard = crate::ball::defer_sync();
        WebviewWindowBuilder::new(&app, "cloud-auth", WebviewUrl::External(origin.clone()))
            .title("登录日志平台 · NAS诊断助手")
            .visible(false)
            .inner_size(900., 680.)
            .min_inner_size(720., 520.)
            .max_inner_size(1280., 900.)
            .data_directory(cloud.data.join("proadmin-webview"))
            .incognito(true)
            .devtools(false)
            .on_navigation(|url| {
                url.scheme() == "https" && url.username().is_empty() && url.password().is_none()
            })
            .on_new_window(move |url, _| {
                if url.scheme() == "https"
                    && let Some(window) = owner.get_webview_window("cloud-auth")
                {
                    let _ = window.navigate(url);
                }
                tauri::webview::NewWindowResponse::Deny
            })
            .on_download(|_, _| false)
            .build()
            .map_err(|_| "无法打开平台授权窗口，请检查 WebView2 Runtime。")?
    };
    crate::mobile::restrict(&window);
    crate::window_appearance::show_centered(&window)
        .map_err(|e| format!("显示日志平台授权失败：{e}"))?;
    let epoch = {
        let mut state = cloud.state.lock().unwrap();
        state.session_epoch += 1;
        state.session_epoch
    };
    let closed = Arc::new(AtomicBool::new(false));
    let life = closed.clone();
    window.on_window_event(move |event| {
        if matches!(
            event,
            tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed
        ) {
            life.store(true, Ordering::Release);
        }
    });
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let cloud = app.state::<Cloud>();
        let mut previous = String::new();
        while !closed.load(Ordering::Acquire)
            && !app.state::<Desktop>().exiting.load(Ordering::Acquire)
        {
            tokio::time::sleep(Duration::from_millis(400)).await;
            if window
                .url()
                .is_ok_and(|url| url.origin() == origin.origin())
                && let Ok(cookies) = window.cookies_for_url(origin.clone())
                && let Some(cookie) = cookies.iter().find(|cookie| cookie.name() == "Admin-Token")
                && !cookie.value().is_empty()
                && previous != cookie.value()
            {
                previous = cookie.value().to_owned();
                let token = decode_cookie(&previous);
                let checked = cloud
                    .api("prod-api/getInfo", &[], &token)
                    .await
                    .and_then(|body| session_from_profile(token, &body));
                let success = {
                    let mut state = cloud.state.lock().unwrap();
                    if closed.load(Ordering::Acquire) || state.session_epoch != epoch {
                        break;
                    }
                    match checked.and_then(|session| {
                        cloud.remember(state.remember, Some(&session))?;
                        Ok(session)
                    }) {
                        Ok(session) => {
                            state.session = Some(Arc::new(session));
                            state.auth_error.clear();
                            state.expired = false;
                            true
                        }
                        Err(error) => {
                            state.auth_error = error;
                            false
                        }
                    }
                };
                cloud.publish(&app);
                if success {
                    let _ = window.close();
                    break;
                }
            }
        }
        let _ = app.emit("cloud-auth-closed", ());
    });
    Ok(())
}

// 未登记的解密任务保存在传输历史，原包和解密产物均按登记身份交给核心复核。
async fn transfer_files(
    app: &AppHandle,
    action: &str,
    id: String,
    args: &Value,
) -> Result<Value, String> {
    let cloud = app.state::<Cloud>();
    let row = cloud
        .state
        .lock()
        .unwrap()
        .transfers
        .get(&id)
        .filter(|row| !row.hidden)
        .cloned()
        .ok_or("该任务已移除。")?;
    let mobile = row.log.mobile();
    if mobile
        && (row.core
            || !matches!(
                row.stage.as_str(),
                "失败"
                    | "已取消"
                    | "已下载"
                    | "待继续"
                    | "已解密 · 待登记"
                    | "未登录"
                    | "授权已过期"
            ))
    {
        if action == "delete_options" {
            return Ok(
                json!({"sources":false,"results":false,"reason":"任务状态已变化，请等待处理结束后重新选择。"}),
            );
        }
        return Err("任务状态已变化，请等待处理结束后重新选择。".into());
    }
    let source = row
        .identity
        .clone()
        .filter(|_| row.complete_file())
        .map(|info| (row.source.clone(), info));
    let archive = row
        .checkpoint
        .archive_identity
        .clone()
        .filter(|expected| paths::report_info(&row.checkpoint.archive).as_ref() == Ok(expected))
        .map(|info| (row.checkpoint.archive.clone(), info));
    let output = row
        .checkpoint
        .output_identity
        .clone()
        .filter(|expected| {
            paths::directory_identity(&row.checkpoint.output).as_ref() == Ok(expected)
        })
        .map(|info| (row.checkpoint.output.clone(), info));
    if action == "delete_options" {
        if mobile {
            return Ok(app.state::<Desktop>().engine.mobile_delete_options(
                (&row.source, source.is_some()),
                (&row.checkpoint.archive, archive.is_some()),
                (&row.checkpoint.output, output.is_some()),
            ));
        }
        let paths = [archive.map(|v| v.0), output.map(|v| v.0)];
        return Ok(json!({
            "sources": source.is_some(), "results": paths.iter().any(Option::is_some),
            "source_path": source.map(|(path, _)| path),
            "result_paths": paths.into_iter().flatten().collect::<Vec<_>>()
        }));
    }
    let sources = args["sources"] == true;
    let results = args["results"] == true;
    if action == "delete"
        && (sources && source.is_none() || results && archive.is_none() && output.is_none())
    {
        return Err("所选文件已经移除或变化，请重新选择。".into());
    }
    // 等待正在写入的批次释放目录句柄，再执行已有的文件身份复核。
    loop {
        let idle = cloud.batch_idle.notified();
        tokio::pin!(idle);
        idle.as_mut().enable();
        if cloud.try_begin_batch()? {
            break;
        }
        if mobile {
            return Err("正在处理移动端日志，请在批次结束后重试。".into());
        }
        cloud.state.lock().unwrap().canceled.insert(id.clone());
        idle.await;
    }
    let result = async {
        // 获取批次独占权前，旧任务可能已完成重试或被移除。
        if mobile
            && !cloud
                .state
                .lock()
                .unwrap()
                .transfers
                .get(&id)
                .is_some_and(|current| {
                    !current.hidden
                        && !current.core
                        && current.stage == row.stage
                        && current.task_id == row.task_id
                        && current.identity == row.identity
                        && current.checkpoint.archive_identity == row.checkpoint.archive_identity
                        && current.checkpoint.output_identity == row.checkpoint.output_identity
                })
        {
            return Err("移动端任务已更新，请重新选择。".into());
        }
        if action == "remove_task" {
            if let Some(task) = row.task_id {
                let engine = app.state::<Desktop>().engine.clone();
                tauri::async_runtime::spawn_blocking(move || engine.remove(&[task]))
                    .await
                    .map_err(|e| e.to_string())??;
            }
            let mut state = cloud.state.lock().unwrap();
            let target = state.transfers.get_mut(&id).ok_or("该任务已移除。")?;
            target.hidden = true;
            if let Err(error) = cloud.save(&state) {
                state.transfers.get_mut(&id).unwrap().hidden = false;
                return Err(error);
            }
            return Ok(json!({"completed": 0, "failures": [], "removed": true}));
        }
        let mut files = Vec::new();
        if sources {
            files.extend(source);
        }
        let output = if results {
            files.extend(archive);
            output
        } else {
            None
        };
        let engine = app.state::<Desktop>().engine.clone();
        let outcome = tauri::async_runtime::spawn_blocking(move || {
            engine.delete_transfer_files(files, output)
        })
        .await
        .map_err(|e| e.to_string())??;
        let mut state = cloud.state.lock().unwrap();
        let target = state.transfers.get_mut(&id).unwrap();
        if mobile {
            if sources && !target.complete_file() {
                target.identity = None;
            }
            if !target.checkpoint.archive.exists() && !target.checkpoint.output.exists() {
                if results {
                    target.checkpoint = Default::default();
                    target.set_stage("待继续");
                    target.error.clear();
                }
                target.hidden = !target.complete_file();
            }
        } else if sources && paths::report_info(&row.source).is_err() {
            target.hidden = true;
        }
        cloud.save(&state)?;
        Ok(outcome)
    }
    .await;
    cloud.state.lock().unwrap().canceled.remove(&id);
    cloud.finish_batch();
    cloud.publish(app);
    result
}

#[tauri::command]
pub async fn cloud_request(
    app: AppHandle,
    caller: tauri::WebviewWindow,
    action: String,
    args: Value,
) -> Result<Value, String> {
    let cloud = app.state::<Cloud>();
    let text = |key: &str| args[key].as_str().unwrap_or_default();
    if action.starts_with("flashing_") {
        if caller.label() != "cloud" {
            return Err("请从云端日志窗口生成刷机包链接。".into());
        }
        let result = flashing::request(&app, &action, &args).await;
        cloud.publish(&app);
        return result;
    }
    if cloud.flashing_busy.load(Ordering::Acquire)
        && matches!(action.as_str(), "latest" | "start" | "logout")
    {
        return Err("正在生成或保存刷机包链接，请等待结束后重试。".into());
    }
    match action.as_str() {
        "state" => {
            // 主窗口首次读取传输状态会核对本地原包，不能占用异步运行时的工作线程。
            let handle = app.clone();
            let mut result = tauri::async_runtime::spawn_blocking(move || {
                handle.state::<Cloud>().snapshot(&handle)
            })
            .await
            .map_err(|_| "云端任务读取失败，请重新打开窗口。")?;
            if caller.label() == "cloud" {
                result["serial"] = json!(cloud.state.lock().unwrap().initial_serial.take());
            }
            Ok(result)
        }
        "clipboard_serials" if caller.label() == "cloud" => {
            if args["automatic"] == true
                && !app
                    .state::<Desktop>()
                    .engine
                    .configuration()
                    .cloud_auto_clipboard
            {
                return Ok(json!([]));
            }
            // 其他应用可能延迟提供剪贴板数据，避免阻塞窗口和异步执行器。
            let serials = tauri::async_runtime::spawn_blocking(crate::cloud_clipboard::read)
                .await
                .map_err(|_| "读取剪贴板失败，请手动粘贴序列号。")??;
            Ok(json!(serials))
        }
        "history_prepare" if caller.label() == "cloud" => {
            // 首次展开才创建 WebView；连续点击共用同一个原生下拉窗口。
            let _guard = cloud.history_window.lock().await;
            if app.get_webview_window("cloud-history").is_none() {
                let _sync_guard = crate::ball::defer_sync();
                WebviewWindowBuilder::new(
                    &app,
                    "cloud-history",
                    WebviewUrl::App("cloud-history.html".into()),
                )
                .title("最近查询 · 云端日志")
                .owner(&caller)
                .map_err(|e| format!("无法设置历史下拉窗口：{e}"))?
                .decorations(false)
                .transparent(true)
                .resizable(false)
                .shadow(false)
                .focusable(false)
                .focused(false)
                .skip_taskbar(true)
                .visible(false)
                .build()
                .map_err(|e| format!("无法打开历史下拉窗口：{e}"))?;
            }
            Ok(json!(true))
        }
        "history_layout" if caller.label() == "cloud" => {
            let popup = app
                .get_webview_window("cloud-history")
                .ok_or("历史下拉窗口不可用。")?;
            if args["visible"] == true {
                let bounds: [i32; 4] = serde_json::from_value(args["anchor"].clone())
                    .map_err(|_| "无法定位序列号输入框。")?;
                let rows = args["rows"].as_u64().unwrap_or(1).clamp(1, 5) as i32;
                let rtl = caller.clone();
                let (tx, rx) = tokio::sync::oneshot::channel();
                caller
                    .run_on_main_thread(move || {
                        let _ = tx.send(crate::window_appearance::place_cloud_history(
                            &rtl, &popup, bounds, rows,
                        ));
                    })
                    .map_err(|e| e.to_string())?;
                rx.await.map_err(|e| e.to_string())??;
            } else {
                let owner = caller.clone();
                let restore_focus = args["restore_focus"] == true;
                let (tx, rx) = tokio::sync::oneshot::channel();
                caller
                    .run_on_main_thread(move || {
                        let result = crate::window_appearance::hide_cloud_history(&popup);
                        if restore_focus
                            && crate::window_appearance::cloud_history_has_foreground(
                                &owner, &popup,
                            )
                        {
                            let _ = owner.set_focus();
                        }
                        let _ = tx.send(result);
                    })
                    .map_err(|e| e.to_string())?;
                rx.await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
            }
            Ok(json!(true))
        }
        "history_foreground" if caller.label() == "cloud" => {
            Ok(json!(app.get_webview_window("cloud-history").is_some_and(
                |popup| crate::window_appearance::cloud_history_has_foreground(&caller, &popup)
            )))
        }
        "window_layout" if caller.label() == "cloud" => {
            let height = args["height"].as_u64().unwrap_or(76).clamp(76, 600);
            crate::window_appearance::fit_cloud_height(&caller, height as f64);
            Ok(json!(true))
        }
        "login" => authorization(app).await.map(|()| json!(true)),
        "remember" | "logout" => {
            {
                let mut state = cloud.state.lock().unwrap();
                let remember = if action == "remember" {
                    args["enabled"] == true
                } else {
                    state.remember
                };
                let session = if action == "logout" {
                    None
                } else {
                    state.session.as_deref()
                };
                cloud.remember(remember, session)?;
                state.remember = remember;
                if action == "logout" {
                    state.session_epoch += 1;
                    state.session = None;
                    state.invalidate_query();
                    state.expired = false;
                    state.auth_error.clear();
                }
            }
            if action == "logout"
                && let Some(window) = app.get_webview_window("cloud-auth")
            {
                let _ = window.close();
            }
            cloud.publish(&app);
            Ok(cloud.snapshot(&app))
        }
        "cancel_query" if caller.label() == "cloud" => {
            let revision = args["revision"].as_u64().ok_or("查询编号无效。")?;
            let mut state = cloud.state.lock().unwrap();
            if revision > state.query_revision {
                state.query_revision = revision;
                state.invalidate_query();
            }
            Ok(json!(true))
        }
        "query" if caller.label() == "cloud" => {
            if cloud.isolated {
                return Err("隔离预览禁用生产平台查询。".into());
            }
            let revision = args["revision"].as_u64().ok_or("查询编号无效。")?;
            let result = query(
                &app,
                text("serial"),
                text("from"),
                text("to"),
                text("type"),
                revision,
            )
            .await;
            if !result.as_ref().is_err_and(|error| error == "查询已取消。") {
                cloud.publish(&app);
            }
            let (epoch, logs) = result?;
            let state = cloud.state.lock().unwrap();
            Ok(json!({
                "epoch": epoch,
                "rows": logs.into_iter()
                    .map(|log| {
                        let downloaded = state.transfers.get(&log.id).and_then(|row| {
                            existing_download(&app.state::<Desktop>().engine, row)
                        });
                        json!({"firmware":log.firmware(),"log":log,"downloaded":downloaded})
                    })
                    .collect::<Vec<_>>()
            }))
        }
        "latest" => {
            begin_batch(
                &app,
                &[],
                Some(args["epoch"].as_u64().ok_or("请先查询当前设备的日志。")?),
                true,
                false,
                text("customer"),
                false,
            )
            .await
        }
        "start" => {
            let ids: Vec<String> =
                serde_json::from_value(args["ids"].clone()).map_err(|_| "请选择日志。")?;
            let epoch = args["epoch"].as_u64().ok_or("请先查询当前设备的日志。")?;
            begin_batch(
                &app,
                &ids,
                Some(epoch),
                false,
                false,
                text("customer"),
                false,
            )
            .await
        }
        "retry" => begin_batch(&app, &[text("id").into()], None, false, true, "", false).await,
        "decode-login" => {
            let id = text("id");
            if !cloud
                .state
                .lock()
                .unwrap()
                .transfers
                .get(id)
                .is_some_and(|row| !row.hidden && crate::mobile::needs_login(&row.stage))
            {
                return Err("任务当前无需解密登录。".into());
            }
            crate::mobile::sign_in(&app).await?;
            begin_batch(&app, &[id.into()], None, false, true, "", true).await
        }
        "delete_options" | "delete" | "remove_task" => {
            let outcome = transfer_files(&app, &action, text("id").to_owned(), &args).await;
            if action == "delete" {
                app.state::<Desktop>()
                    .engine
                    .log_deletion("删除云端下载文件", &outcome);
            }
            outcome
        }
        "cancel" | "remove" => {
            let mut state = cloud.state.lock().unwrap();
            let id = text("id");
            let row = state.transfers.get_mut(id).ok_or("下载任务已不存在。")?;
            if action == "cancel" {
                if !cloud.active()
                    || !matches!(
                        row.stage.as_str(),
                        "等待下载"
                            | "等待解密"
                            | "下载中"
                            | "上传中"
                            | "解密中"
                            | "尝试 Apple TV 解密"
                            | "解密响应较慢"
                            | "获取结果"
                            | "下载结果"
                            | "核验中"
                            | "解压中"
                    )
                {
                    return Err("任务已经结束。".into());
                }
                state.canceled.insert(id.into());
            } else {
                if cloud.active() {
                    return Err("下载批次尚未结束。".into());
                }
                row.hidden = true;
                if let Err(error) = cloud.save(&state) {
                    state.transfers.get_mut(id).unwrap().hidden = false;
                    return Err(error);
                }
            }
            drop(state);
            cloud.publish(&app);
            Ok(json!(true))
        }
        "locate_mobile" => {
            let file = drag_file(&app, text("id"))?;
            app.opener()
                .reveal_item_in_dir(&file.path)
                .map_err(|e| format!("无法定位日志包：{e}"))?;
            Ok(Value::Null)
        }
        "open_existing" => {
            let state = cloud.state.lock().unwrap();
            let path = state
                .transfers
                .get(text("id"))
                .and_then(|row| existing_download(&app.state::<Desktop>().engine, row))
                .ok_or("原保存文件已不可用，请刷新后重新下载。")?;
            drop(state);
            let directory = path.parent().ok_or("原保存目录无效。")?;
            app.opener()
                .open_path(directory.to_string_lossy(), None::<&str>)
                .map_err(|_| "无法打开原保存目录。")?;
            Ok(json!(true))
        }
        "open_directory" => {
            let root = download_root(&app.state::<Desktop>().engine)?;
            let customer = Engine::download_customer(text("customer"))?;
            let root = if customer.is_empty() {
                root
            } else {
                let directory = root.join(customer);
                if !directory.is_dir() {
                    return Err("此目录会在下载新日志时创建。".into());
                }
                paths::local_path(&directory.to_string_lossy())?
            };
            app.opener()
                .open_path(root.to_string_lossy(), None::<&str>)
                .map_err(|_| "无法打开下载目录。")?;
            Ok(json!(true))
        }
        "choose_directory" => {
            let owner = app.clone();
            let dir = tauri::async_runtime::spawn_blocking(move || {
                owner
                    .dialog()
                    .file()
                    .set_parent(&caller)
                    .set_title("添加下载与监控目录")
                    .blocking_pick_folder()
            })
            .await
            .map_err(|_| "打开目录选择失败。")?;
            Ok(json!(dir.and_then(|path| path.into_path().ok())))
        }
        _ => Err("未知日志平台操作。".into()),
    }
}

pub(crate) fn mobile_checkpoint(
    app: &AppHandle,
    id: &str,
) -> Result<crate::mobile::Checkpoint, String> {
    let cloud = app.state::<Cloud>();
    let state = cloud.state.lock().unwrap();
    Ok(state
        .transfers
        .get(id)
        .ok_or("下载任务已不存在。")?
        .checkpoint
        .clone())
}

pub(crate) fn store_mobile_checkpoint(
    app: &AppHandle,
    id: &str,
    checkpoint: crate::mobile::Checkpoint,
) -> Result<(), String> {
    let cloud = app.state::<Cloud>();
    let mut state = cloud.state.lock().unwrap();
    state
        .transfers
        .get_mut(id)
        .ok_or("下载任务已不存在。")?
        .checkpoint = checkpoint;
    cloud.save(&state)
}

pub(crate) fn mobile_registration(
    app: &AppHandle,
    id: &str,
    source: &Path,
    archive: &Path,
    output: &Path,
    output_id: &str,
) -> Result<nasdiag_tauri::engine::MobileResult, String> {
    let cloud = app.state::<Cloud>();
    let state = cloud.state.lock().unwrap();
    let row = state.transfers.get(id).ok_or("下载任务已不存在。")?;
    let log = &row.log;
    Ok(nasdiag_tauri::engine::MobileResult {
        task_id: row.task_id.clone(),
        source: source.to_path_buf(),
        archive: archive.to_path_buf(),
        output: output.to_path_buf(),
        output_identity: output_id.to_owned(),
        serial: log.serial.clone(),
        log_type: log.label.clone(),
        customer: row.customer.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Read, net::TcpListener};

    #[test]
    fn api_url_encodes_spaces_as_percent_20_and_keeps_literal_plus() {
        let info = build_api_url("prod-api/getInfo", &[]).unwrap();
        assert_eq!(info.as_str(), "https://proadmin.ugnas.com/prod-api/getInfo");
        let list = build_api_url(
            "prod-api/oss/log/list",
            &[
                ("sn", "SYNTHETIC+01"),
                ("pageNum", "1"),
                ("pageSize", "30"),
                ("params[createBeginTime]", "2026:12:19 00:00:00"),
                ("params[createEndTime]", "2026:12:19 23:59:59"),
            ],
        )
        .unwrap();
        assert_eq!(
            list.query(),
            Some(
                "sn=SYNTHETIC%2B01&pageNum=1&pageSize=30&params%5BcreateBeginTime%5D=2026%3A12%3A19%2000%3A00%3A00&params%5BcreateEndTime%5D=2026%3A12%3A19%2023%3A59%3A59"
            )
        );
    }

    #[test]
    fn upload_completion_waits_for_decode_without_a_stale_percentage() {
        let mut row: Transfer = serde_json::from_value(json!({
            "log": {"id":"ios", "name":"test.zip", "label":"iOS", "kind":"client",
                "file_path":"", "serial":"", "created":""},
            "root":"", "source":"", "stage":"上传中", "error":"", "received":0, "core":false
        }))
        .unwrap();
        row.progress(99, Some(100));
        assert_eq!(row.stage, "上传中");
        assert_eq!(row.received, 99);
        row.progress(100, Some(100));
        assert_eq!(row.stage, "解密中");
        assert_eq!((row.received, row.total), (0, None));
        row.checkpoint.apple_tv = true;
        row.set_stage("上传中");
        row.progress(100, Some(100));
        assert_eq!(row.stage, "尝试 Apple TV 解密");
        assert_eq!((row.received, row.total), (0, None));
        row.set_stage("下载结果");
        row.progress(100, Some(100));
        assert_eq!(row.stage, "下载结果");
        assert_eq!(row.received, 100);
    }

    #[test]
    fn replacing_or_closing_a_cloud_query_cancels_its_pending_request() {
        let mut state = State::default();
        let (first, mut canceled) = state.start_query(1).unwrap();
        let (second, mut closed) = state.start_query(2).unwrap();
        assert!(matches!(
            canceled.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        ));
        assert_ne!(first, second);
        assert!(state.start_query(1).is_err());
        assert!(state.start_query(2).is_err());
        state.queried_epoch = Some(second);
        state.invalidate_query();
        assert!(matches!(
            closed.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        ));
        assert!(state.queried_epoch.is_none());
        assert!(state.start_query(3).is_ok());
    }

    #[test]
    fn customer_batches_freeze_destination_and_deduplicate_verified_files() {
        use nasdiag_tauri::engine::ConfigPatch;
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().join("下载");
        let fallback = fixture.path().join("其他目录");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&fallback).unwrap();
        let engine = Engine::start(&fixture.path().join("state"), |_| {}).unwrap();
        engine
            .configure(ConfigPatch {
                cloud_download_dir: Some(root.to_string_lossy().into_owned()),
                watch_dirs: Some(vec![
                    root.to_string_lossy().into_owned(),
                    fallback.to_string_lossy().into_owned(),
                ]),
                monitor_enabled: Some(false),
                ..Default::default()
            })
            .unwrap();
        let log = |id: &str| Log {
            id: id.into(),
            serial: "SYNTHETIC-NAS".into(),
            file_path: String::new(),
            name: format!("{id}.tgz"),
            kind: "firmware".into(),
            label: "固件".into(),
            created: String::new(),
        };
        let ids = ["first".into(), "second".into()];
        let mut state = State {
            queried: ids
                .iter()
                .map(|id: &String| (id.clone(), log(id)))
                .collect(),
            ..Default::default()
        };
        assert_eq!(
            plan_batch(&state, &engine, &ids[..1], false, "客户A")
                .err()
                .as_deref(),
            Some(AUTH_REQUIRED)
        );
        assert!(!root.join("客户A").exists());
        state.session = Some(Arc::new(Session {
            token: String::new(),
            username: "synthetic".into(),
            permissions: vec![],
        }));
        let (plain, _) = plan_batch(&state, &engine, &ids[..1], false, "").unwrap();
        assert_eq!(plain[0].root, root);
        let (mut named, _) = plan_batch(&state, &engine, &ids[..1], false, " 客户A ").unwrap();
        let mut named = named.pop().unwrap();
        assert_eq!(named.customer, "客户A");
        assert_eq!(named.root, root.join("客户A"));
        let pins = engine.reserve_transfers(&named.root).unwrap();
        let mut temp = tempfile::NamedTempFile::new_in(&named.root).unwrap();
        temp.write_all(b"synthetic").unwrap();
        named.source = publish_file(temp, &named.root, &named.log.name).unwrap();
        named.identity = Some(paths::report_info(&named.source).unwrap());
        drop(pins);
        engine.release_transfers(std::slice::from_ref(&named.root));
        state.transfers.insert(ids[0].clone(), named.clone());

        let (mixed, existing) = plan_batch(&state, &engine, &ids, false, "客户B").unwrap();
        assert_eq!(mixed.len(), 1);
        assert_eq!(mixed[0].root, root.join("客户B"));
        assert_eq!(existing[0]["path"], json!(named.source));
        let (empty, existing) = plan_batch(&state, &engine, &ids[..1], false, "客户B").unwrap();
        assert!(empty.is_empty());
        assert_eq!(existing.len(), 1);
        assert!(!root.join("客户B").exists());

        engine
            .configure(ConfigPatch {
                cloud_download_dir: Some(fallback.to_string_lossy().into_owned()),
                ..Default::default()
            })
            .unwrap();
        let (retry, _) = plan_batch(&state, &engine, &ids[..1], true, "").unwrap();
        assert_eq!(retry[0].root, named.root);
        assert_eq!(retry[0].customer, named.customer);
        let mut incomplete = named.clone();
        incomplete.log.label = "iOS".into();
        incomplete.source_incomplete = true;
        state.transfers.insert(ids[0].clone(), incomplete);
        let (retry, existing) = plan_batch(&state, &engine, &ids[..1], true, "").unwrap();
        assert!(existing.is_empty());
        assert!(retry[0].complete_file());
        assert!(!retry[0].reusable_source());
        assert_eq!(retry[0].source, named.source);
        assert_eq!(retry[0].root, named.root);
        let (query, existing) = plan_batch(&state, &engine, &ids[..1], false, "").unwrap();
        assert!(existing.is_empty());
        assert!(!query[0].reusable_source());
        assert_eq!(query[0].root, fallback);
        state.transfers.insert(ids[0].clone(), named.clone());

        std::fs::remove_file(&named.source).unwrap();
        std::fs::write(&named.source, b"replacement").unwrap();
        let (fresh, existing) = plan_batch(&state, &engine, &ids[..1], false, "客户B").unwrap();
        assert!(existing.is_empty());
        assert_eq!(fresh[0].root, fallback.join("客户B"));
        for invalid in ["..", "a\\b", "a/b", "a.", "NUL.txt", "COM¹", "Temp", "A~1"] {
            assert!(
                plan_batch(&state, &engine, &ids[..1], false, invalid).is_err(),
                "{invalid}"
            );
        }
        assert!(
            engine
                .reserve_transfers(&root.join("diag_reserved"))
                .is_err()
        );
        assert!(
            engine
                .reserve_transfers(&root.join("absent").join("nested"))
                .is_err()
        );
        engine.shutdown();
    }

    #[test]
    fn download_path_and_platform_type_preserve_archive_suffixes() {
        assert!(https_download("http://example.invalid/file").is_err());
        assert!(https_download("https://user@example.invalid/file").is_err());
        assert_eq!(label("client", "PC", "WINDOW_CLIENT_LOG"), "Windows");
        assert_eq!(label("client", "IOS", ""), "iOS");
        assert_eq!(filename("/system/CON.tgz").unwrap(), "_CON.tgz");
        let root = tempfile::tempdir().unwrap();
        let existing = root.path().join("diag_test.tar.gz");
        std::fs::write(&existing, b"keep").unwrap();
        let mut temp = tempfile::NamedTempFile::new_in(root.path()).unwrap();
        temp.write_all(b"synthetic").unwrap();
        let published = publish_file(temp, root.path(), "diag_test.tar.gz").unwrap();
        assert_eq!(published.file_name().unwrap(), "diag_test (1).tar.gz");
        assert_eq!(std::fs::read(existing).unwrap(), b"keep");
    }

    #[tokio::test]
    async fn isolated_api_body_and_http_redirect_are_bounded() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            for response in [
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 12\r\n\r\n{\"code\":200}",
                "HTTP/1.1 302 Found\r\nConnection: close\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\n\r\n",
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut bytes = [0; 1024];
                let _ = stream.read(&mut bytes).unwrap();
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        let client = http_client(5).unwrap();
        let url = format!("http://{address}/");
        let body = json_body(client.get(&url).send().await.unwrap())
            .await
            .unwrap();
        assert_eq!(field(&body, "code"), "200");
        assert_eq!(client.get(url).send().await.unwrap().status(), 302);
        worker.join().unwrap();
    }
}
