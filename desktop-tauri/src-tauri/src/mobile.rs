use crate::{Desktop, cloud, session_store};
use futures_util::TryStreamExt;
use nasdiag_tauri::{
    client_zip::{self, ZipIssue, ZipStats},
    paths,
};
use reqwest::{Client, Url, multipart};
use serde::{Deserialize, Serialize};
use std::{
    io::{Seek, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use webview2_com::{
    ExecuteScriptCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    PermissionRequestedEventHandler,
};

const ORIGIN: &str = "http://192.168.74.30:8900";
const LIMIT: u64 = 4 * 1024 * 1024 * 1024;
const TRANSFER_TIMEOUT_SECS: u64 = 1800;
const SLOW_DECODE: Duration = Duration::from_secs(30);
const DECODE_RESPONSE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Checkpoint {
    identity: Option<paths::ReportInfo>,
    result_id: String,
    // 跟随结果编号持久化，重试下载或解压时仍能区分旧版整包结果。
    #[serde(default)]
    merge_ios: bool,
    // 授权恢复和结果续传必须沿用提交时的通道。旧记录默认走原通道。
    #[serde(default)]
    pub(super) apple_tv: bool,
    pub(crate) archive: PathBuf,
    pub(crate) archive_identity: Option<paths::ReportInfo>,
    pub(crate) output: PathBuf,
    pub(crate) output_identity: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct SavedSession {
    remember: bool,
    token: String,
}

pub(crate) const LOGIN_REQUIRED: &str = "未登录";
pub(crate) const LOGIN_EXPIRED: &str = "授权已过期";

pub(crate) fn needs_login(stage: &str) -> bool {
    matches!(stage, LOGIN_REQUIRED | LOGIN_EXPIRED)
}

struct DecodeState {
    revision: u64,
    session: SavedSession,
    restored: bool,
    expired: bool,
    error: String,
}

pub struct DecodeSession {
    path: PathBuf,
    current: std::sync::Mutex<DecodeState>,
    login: tokio::sync::Mutex<()>,
}

impl DecodeSession {
    pub fn new(data: &Path, isolated: bool) -> Self {
        let path = data.join("decode-session.dpapi");
        let restored = session_store::read(&path).and_then(|bytes| {
            bytes
                .map(|bytes| {
                    serde_json::from_slice::<SavedSession>(&bytes)
                        .map_err(|_| "解密会话无法恢复，请重新登录。".to_owned())
                })
                .transpose()
        });
        let mut current = DecodeState {
            revision: 0,
            session: SavedSession {
                remember: true,
                token: String::new(),
            },
            restored: false,
            expired: false,
            error: String::new(),
        };
        match restored {
            Ok(Some(saved)) => {
                current.session.remember = saved.remember;
                if saved.remember && !isolated && valid_session_token(&saved.token) {
                    current.session.token = saved.token;
                    current.restored = true;
                }
            }
            Err(error) => current.error = error,
            Ok(None) => {}
        }
        Self {
            path,
            current: std::sync::Mutex::new(current),
            login: tokio::sync::Mutex::new(()),
        }
    }

    fn snapshot(&self) -> (u64, String, bool) {
        let state = self.current.lock().unwrap();
        (state.revision, state.session.token.clone(), state.expired)
    }

    fn view(&self) -> serde_json::Value {
        let state = self.current.lock().unwrap();
        serde_json::json!({"signed_in": !state.session.token.is_empty(), "remember": state.session.remember,
            "restored": state.restored, "expired": state.expired, "error": state.error})
    }

    fn save(&self, remember: bool, token: &str) -> Result<(), String> {
        if remember && token.is_empty() {
            return session_store::save(&self.path, None);
        }
        let bytes = serde_json::to_vec(&SavedSession {
            remember,
            token: if remember {
                token.to_owned()
            } else {
                String::new()
            },
        })
        .map_err(|_| "解密会话格式无效。")?;
        session_store::save(&self.path, Some(&bytes))
    }

    fn publish(&self, app: &AppHandle) {
        let _ = app.emit("mobile-session", self.view());
    }

    // 授权结果携带版本号，退出或新授权后旧结果不能写回本地会话。
    fn replace(
        &self,
        app: &AppHandle,
        expected: u64,
        token: String,
        expired: bool,
    ) -> Result<bool, String> {
        let mut state = self.current.lock().unwrap();
        if state.revision != expected {
            return Ok(false);
        }
        let saved = self.save(state.session.remember, &token);
        if saved.is_ok() || token.is_empty() {
            state.revision = expected.wrapping_add(1);
            state.session.token = token;
            state.restored = false;
            state.expired = expired;
        }
        state.error = saved.as_ref().err().cloned().unwrap_or_default();
        drop(state);
        self.publish(app);
        saved.map(|()| true)
    }

    fn verified(&self, app: &AppHandle, revision: u64) {
        let mut state = self.current.lock().unwrap();
        if state.revision == revision && state.restored {
            state.restored = false;
            drop(state);
            self.publish(app);
        }
    }
}

pub(crate) fn valid_session_token(token: &str) -> bool {
    !token.is_empty() && token.len() <= 16384 && token.bytes().all(|b| b.is_ascii_graphic())
}

#[tauri::command]
pub async fn decode_account(
    app: AppHandle,
    action: String,
    enabled: Option<bool>,
) -> Result<serde_json::Value, String> {
    let session = app.state::<DecodeSession>();
    match action.as_str() {
        "state" => {}
        "login" => {
            sign_in(&app).await?;
        }
        "logout" => {
            let revision = session.snapshot().0;
            let saved = session.replace(&app, revision, String::new(), false);
            if let Some(window) = app.get_webview_window("mobile-auth") {
                let _ = window.close();
            }
            saved?;
        }
        "remember" => {
            let remember = enabled.ok_or("缺少记住解密登录选项。")?;
            let mut state = session.current.lock().unwrap();
            session.save(remember, &state.session.token)?;
            state.session.remember = remember;
            state.error.clear();
            drop(state);
            session.publish(&app);
        }
        _ => return Err("未知的解密账号操作。".into()),
    }
    Ok(session.view())
}

// 账号页和任务行共用授权窗口。关闭后，已在等待同一窗口的调用不会再次弹窗。
pub(crate) async fn sign_in(app: &AppHandle) -> Result<(), String> {
    let session = app.state::<DecodeSession>();
    let guard = if let Ok(guard) = session.login.try_lock() {
        guard
    } else {
        if let Some(window) = app.get_webview_window("mobile-auth") {
            window.set_focus().map_err(|_| "无法聚焦解密授权窗口。")?;
        }
        let _guard = session.login.lock().await;
        return if session.snapshot().1.is_empty() {
            Err("已取消".into())
        } else {
            Ok(())
        };
    };
    let (revision, token, _) = session.snapshot();
    if token.is_empty() {
        let token = official_window(app).await?;
        if !session.replace(app, revision, token, false)? {
            return Err("已取消".into());
        }
    }
    drop(guard);
    Ok(())
}

// 授权窗口在独立 InPrivate WebView2 中运行，只读取官方页面写入当前源的会话。
pub fn restrict(window: &WebviewWindow) {
    let _ = window.with_webview(|view| unsafe {
        let Ok(webview) = view.controller().CoreWebView2() else {
            return;
        };
        if let Ok(settings) = webview.Settings()
            && let Ok(settings) =
                webview2_core::Interface::cast::<ICoreWebView2Settings4>(&settings)
        {
            let _ = settings.SetIsPasswordAutosaveEnabled(false);
            let _ = settings.SetIsGeneralAutofillEnabled(false);
        }
        let mut registration = 0;
        let _ = webview.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                }
                Ok(())
            })),
            &mut registration,
        );
    });
}

async fn official_window(app: &AppHandle) -> Result<String, String> {
    let origin = Url::parse(ORIGIN).unwrap();
    let page = origin.join("decode/index.html").unwrap();
    let allowed = origin.origin();
    let state = app.state::<Desktop>();
    if state.isolated {
        return Err("隔离预览禁用正式解密授权。".into());
    }
    let window = {
        let _sync_guard = crate::ball::defer_sync();
        WebviewWindowBuilder::new(app, "mobile-auth", WebviewUrl::External(page))
            .title("移动端日志解密授权 · NAS诊断助手")
            .visible(false)
            .inner_size(900., 680.)
            .min_inner_size(720., 520.)
            .max_inner_size(1280., 900.)
            .incognito(true)
            .data_directory(state.data.join("mobile-webview"))
            .devtools(false)
            .on_navigation(move |url| {
                url.origin() == allowed && url.username().is_empty() && url.password().is_none()
            })
            .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
            .on_download(|_, _| false)
            .build()
            .map_err(|_| "无法打开官方解密授权窗口，请检查 WebView2。")?
    };
    restrict(&window);
    crate::window_appearance::show_centered(&window)
        .map_err(|e| format!("显示解密授权失败：{e}"))?;
    let closed = Arc::new(AtomicBool::new(false));
    let finished = closed.clone();
    window.on_window_event(move |event| {
        if matches!(
            event,
            tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed
        ) {
            finished.store(true, Ordering::Release);
        }
    });
    while !closed.load(Ordering::Acquire) && !state.exiting.load(Ordering::Acquire) {
        tokio::time::sleep(Duration::from_millis(600)).await;
        if !window
            .url()
            .is_ok_and(|url| url.origin() == origin.origin())
        {
            continue;
        }
        if let Some(token) = web_session::<String>(&window,
            "(() => { if (location.origin !== 'http://192.168.74.30:8900') return null; try { return JSON.parse(localStorage.getItem('userInfo') || '{}').userToken || null; } catch { return null; } })()").await
            && valid_session_token(&token)
            && !closed.load(Ordering::Acquire)
            && !state.exiting.load(Ordering::Acquire)
        {
            let _ = window.close();
            return Ok(token);
        }
    }
    if !closed.load(Ordering::Acquire) {
        let _ = window.close();
    }
    Err("已取消".into())
}

// 固定脚本只用于应用创建的独立授权窗口，会话数据直接返回 Rust。
pub(crate) async fn web_session<T: serde::de::DeserializeOwned + Send + 'static>(
    window: &WebviewWindow,
    script: &'static str,
) -> Option<T> {
    let (send, receive) = tokio::sync::oneshot::channel();
    window
        .with_webview(move |view| unsafe {
            if let Ok(webview) = view.controller().CoreWebView2() {
                let source = webview2_core::HSTRING::from(script);
                let _ = webview.ExecuteScript(
                    webview2_core::PCWSTR(source.as_ptr()),
                    &ExecuteScriptCompletedHandler::create(Box::new(move |_, value| {
                        let _ = send.send(serde_json::from_str::<T>(&value).ok());
                        Ok(())
                    })),
                );
            }
        })
        .ok()?;
    tokio::time::timeout(Duration::from_secs(2), receive)
        .await
        .ok()?
        .ok()?
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Channel {
    Android,
    Ios,
    AppleTv,
}

impl Checkpoint {
    fn channel(&self, ios: bool, local: bool) -> Channel {
        if !ios {
            Channel::Android
        } else if !local && self.apple_tv {
            Channel::AppleTv
        } else {
            Channel::Ios
        }
    }

    // 两个通道都拒绝原包后，下一次手动重试从 iOS 重新开始。
    fn switch_channel(&mut self) {
        self.result_id.clear();
        self.merge_ios = false;
        self.apple_tv = !self.apple_tv;
    }
}

enum DecodeError {
    Rejected,
    NoLogs(ZipStats),
    Authorization,
    Expired,
    Service(ServiceFailure),
    Message(String),
    InvalidZip(ZipStats, ZipIssue),
}

impl DecodeError {
    fn fallback_reason(&self, cloud_ios: bool) -> Option<(ZipStats, &'static str)> {
        if !cloud_ios {
            return None;
        }
        match self {
            Self::Rejected => Some((ZipStats::default(), "服务拒绝该日志格式或解密失败")),
            Self::NoLogs(stats) => Some((*stats, "结果中没有非空日志")),
            Self::InvalidZip(stats, ZipIssue::Empty) => Some((*stats, "空 ZIP")),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ServiceFailure {
    Http(u16),
    NoResponse,
}

pub(super) enum ProcessError {
    Message(String),
    Service(ServiceFailure),
    ServiceDeferred,
}

impl ProcessError {
    pub(super) fn into_feedback(self) -> (bool, String) {
        let message = match self {
            Self::Message(message) => return (false, message),
            Self::Service(ServiceFailure::NoResponse) => "解密服务未响应，原包已保留，可稍后重试。",
            Self::Service(ServiceFailure::Http(_)) => "解密服务暂不可用，原包已保留，可稍后重试。",
            Self::ServiceDeferred => "解密服务暂不可用，本份原包已保留，等待重试。",
        };
        (true, message.into())
    }
}

impl From<String> for ProcessError {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

impl From<&str> for ProcessError {
    fn from(message: &str) -> Self {
        Self::Message(message.into())
    }
}

#[derive(Debug, PartialEq, Eq)]
enum UploadProgress {
    Bytes(u64, u64),
    SlowResponse,
}

async fn wait_for_decode_response<T>(
    response: impl Future<Output = Result<T, DecodeError>>,
    body_sent: tokio::sync::oneshot::Receiver<()>,
    slow_after: Duration,
    timeout: Duration,
    notify_slow: impl FnOnce(),
) -> Result<T, DecodeError> {
    tokio::pin!(response);
    // 阶段时限从客户端读完请求体开始，大文件的上传时间不计入服务等待。
    tokio::select! {
        biased;
        result = &mut response => return result,
        Ok(()) = body_sent => {}
    }
    tokio::select! {
        result = &mut response => result,
        () = tokio::time::sleep(slow_after) => {
            notify_slow();
            tokio::time::timeout(timeout.saturating_sub(slow_after), response)
                .await
                .unwrap_or(Err(DecodeError::Service(ServiceFailure::NoResponse)))
        }
    }
}

fn upload_client() -> Result<Client, String> {
    // 服务端处理完毕才返回响应，上传请求使用总时限容纳这段等待。
    cloud::http_client_builder(TRANSFER_TIMEOUT_SECS)
        .build()
        .map_err(|_| "无法启动解密上传客户端，请重试。".into())
}

// 混合 iOS 包直传可能长时间收不到结果。只复制应用日志的压缩数据，
// 不解压、不改写原包。临时文件随上传句柄关闭自动删除。
fn upload_file(
    source: &Path,
    channel: Channel,
    canceled: impl Fn() -> bool,
) -> std::io::Result<(std::fs::File, bool)> {
    let file = std::fs::File::open(source)?;
    // Apple TV 与官方网页一致，提交完整 ZIP，结果无需再合并本地日志。
    if channel != Channel::Ios || file.metadata()?.len() > LIMIT {
        return Ok((file, false));
    }
    let mut archive = zip::ZipArchive::new(file)?;
    let mut selected = Vec::new();
    for index in 0..archive.len() {
        if canceled() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let entry = archive.by_index_raw(index)?;
        let Ok(name) = entry.name() else { continue };
        if entry.is_file() && client_zip::ios_app_log(&name) {
            paths::archive_member(&name).map_err(|_| std::io::ErrorKind::InvalidData)?;
            selected.push(index);
        }
    }
    // 手动选择的旧格式包仍交由平台识别。
    if selected.is_empty() || selected.len() == archive.len() {
        let mut file = archive.into_inner();
        file.rewind()?;
        return Ok((file, false));
    }
    let mut zip = zip::ZipWriter::new(tempfile::tempfile()?);
    for index in selected {
        if canceled() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        zip.raw_copy_file(archive.by_index_raw(index)?)?;
    }
    let mut file = zip.finish()?;
    file.rewind()?;
    Ok((file, true))
}

async fn upload(
    client: &Client,
    origin: &str,
    source: &Path,
    file: std::fs::File,
    channel: Channel,
    token: &str,
    progress: impl Fn(UploadProgress) + Clone + Send + 'static,
) -> Result<String, DecodeError> {
    let file = tokio::fs::File::from_std(file);
    let size = file
        .metadata()
        .await
        .map_err(|_| DecodeError::Message("无法读取原包。".into()))?
        .len();
    if size == 0 || size > LIMIT {
        return Err(DecodeError::Message(
            "原包大小超出应用处理范围，请使用官方解密页。".into(),
        ));
    }
    let mut sent = 0;
    let mut last = std::time::Instant::now();
    progress(UploadProgress::Bytes(0, size));
    let report_bytes = progress.clone();
    let (signal, body_sent) = tokio::sync::oneshot::channel();
    let mut signal = Some(signal);
    // 统计 HTTP 正文实际读取的字节，避免将整个上传文件载入内存。
    let stream =
        tokio_util::io::ReaderStream::with_capacity(file, 64 * 1024).map_ok(move |chunk| {
            sent += chunk.len() as u64;
            if sent == size || last.elapsed() >= Duration::from_millis(150) {
                report_bytes(UploadProgress::Bytes(sent, size));
                last = std::time::Instant::now();
            }
            if sent == size
                && let Some(signal) = signal.take()
            {
                let _ = signal.send(());
            }
            chunk
        });
    let part = multipart::Part::stream_with_length(reqwest::Body::wrap_stream(stream), size)
        .file_name(
            source
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        );
    let mut request = client.post(format!("{origin}/api/decodeFile")).multipart(
        multipart::Form::new()
            .text(
                "type",
                match channel {
                    Channel::Android => "0",
                    Channel::Ios => "1",
                    Channel::AppleTv => "2",
                },
            )
            .part("file", part),
    );
    request = request.header(
        reqwest::header::REFERER,
        format!("{origin}/decode/index.html"),
    );
    if !token.is_empty() {
        request = request.header("token", token);
    }
    wait_for_decode_response(
        async {
            let response = request.send().await.map_err(|error| {
                DecodeError::Message(if error.is_timeout() && !error.is_connect() {
                    "上传原包或等待解密响应超时，原包已保留，请重试。".into()
                } else {
                    "上传原包失败，请检查解密服务连接。".into()
                })
            })?;
            upload_response(response).await
        },
        body_sent,
        SLOW_DECODE,
        DECODE_RESPONSE_TIMEOUT,
        || progress(UploadProgress::SlowResponse),
    )
    .await
}

fn rejected_log(body: &serde_json::Value) -> bool {
    // 未知业务码也可能是限流或服务故障，只对明确的日志处理错误切换通道。
    ["msg", "message"].iter().any(|key| {
        let message = cloud::field(body, key);
        [
            "解密失败",
            "不支持的日志格式",
            "日志格式不支持",
            "不支持的文件格式",
            "文件格式不支持",
            "不支持该日志格式",
            "不支持此日志格式",
        ]
        .iter()
        .any(|reason| message.contains(reason))
    })
}

async fn upload_response(response: reqwest::Response) -> Result<String, DecodeError> {
    if matches!(response.status().as_u16(), 401 | 403) {
        return Err(DecodeError::Authorization);
    }
    if response.status().is_server_error() {
        return Err(DecodeError::Service(ServiceFailure::Http(
            response.status().as_u16(),
        )));
    }
    let success = response.status().is_success();
    if !success && !matches!(response.status().as_u16(), 400 | 415 | 422) {
        return Err(DecodeError::Message(
            "解密服务返回上传错误，请重试。".into(),
        ));
    }
    let body = cloud::json_body(response)
        .await
        .map_err(|_| DecodeError::Message("无法读取解密服务的响应，请稍后重试。".into()))?;
    match cloud::field(&body, "code").as_str() {
        "1001" | "401" | "403" => Err(DecodeError::Authorization),
        "0" if success => {
            let data = &body["data"];
            let id = if let Some(text) = data.as_str() {
                text.to_owned()
            } else if data.is_number() {
                data.to_string()
            } else {
                let id = cloud::field(data, "id");
                if id.is_empty() {
                    cloud::field(data, "fileId")
                } else {
                    id
                }
            };
            if id.trim().is_empty() && rejected_log(&body) {
                return Err(DecodeError::Rejected);
            }
            if id.trim().is_empty() || id.len() > 256 {
                return Err(DecodeError::Message("解密服务未返回有效结果编号。".into()));
            }
            Ok(id)
        }
        _ if rejected_log(&body) => Err(DecodeError::Rejected),
        _ => Err(DecodeError::Message(
            "解密服务无法处理此日志，请核对包类型或重试。".into(),
        )),
    }
}

async fn result(
    client: &Client,
    origin: &str,
    destination: (&Path, &str),
    cloud_ios: bool,
    id: &str,
    token: &str,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<(PathBuf, ZipStats), DecodeError> {
    let (root, name) = destination;
    let mut url = Url::parse(&format!("{origin}/api/downloadFileById")).unwrap();
    url.query_pairs_mut()
        .append_pair("id", id)
        .append_pair("token", token);
    let mut response = client
        .get(url)
        .header(
            reqwest::header::REFERER,
            format!("{origin}/decode/index.html"),
        )
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() && !error.is_connect() {
                DecodeError::Service(ServiceFailure::NoResponse)
            } else {
                DecodeError::Message("无法获取解密结果，请重试。".into())
            }
        })?;
    match response.status().as_u16() {
        401 | 403 => return Err(DecodeError::Authorization),
        404 | 410 => return Err(DecodeError::Expired),
        200 => (),
        code @ 500..=599 => return Err(DecodeError::Service(ServiceFailure::Http(code))),
        _ => {
            return Err(DecodeError::Message(
                "无法获取解密结果，请稍后重试。".into(),
            ));
        }
    }
    if response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"))
    {
        let body = cloud::json_body(response)
            .await
            .map_err(|_| DecodeError::Message("无法读取解密服务的结果响应，请稍后重试。".into()))?;
        return Err(match cloud::field(&body, "code").as_str() {
            "1001" | "401" | "403" => DecodeError::Authorization,
            "404" | "410" => DecodeError::Expired,
            _ if rejected_log(&body) => DecodeError::Rejected,
            _ => DecodeError::Message("解密服务未返回下载文件，请稍后重试。".into()),
        });
    }
    let expected = response.content_length();
    let too_large = |bytes| {
        DecodeError::Message(format!(
            "解密结果超过 4 GiB（{bytes} 字节），请通过官方网页处理。"
        ))
    };
    if let Some(length) = expected.filter(|&length| length > LIMIT) {
        return Err(too_large(length));
    }
    paths::without_links(root)
        .map_err(|_| DecodeError::Message("解密结果目录无法访问或涉及链接。".into()))?;
    let mut staging = tempfile::Builder::new()
        .prefix(".nasdiag-")
        .suffix(".part")
        .tempfile_in(root)
        .map_err(|_| DecodeError::Message("无法写入解密结果，请检查下载目录。".into()))?;
    let mut received = 0;
    let mut last_progress = std::time::Instant::now();
    progress(0, expected);
    while let Some(chunk) = response.chunk().await.map_err(|_| {
        DecodeError::Message(format!(
            "解密结果传输中断，已接收 {received} 字节，请重试。"
        ))
    })? {
        received += chunk.len() as u64;
        if received > LIMIT {
            return Err(too_large(received));
        }
        staging.write_all(&chunk).map_err(|_| {
            DecodeError::Message(format!("接收 {received} 字节后写入失败，请检查磁盘空间。"))
        })?;
        if last_progress.elapsed() >= Duration::from_millis(150) {
            progress(received, expected);
            last_progress = std::time::Instant::now();
        }
    }
    if expected.is_some_and(|length| length != received) {
        return Err(DecodeError::Message(format!(
            "解密结果传输中断，已接收 {received} 字节，请重试。"
        )));
    }
    progress(received, expected);
    let (stats, checked) = inspect(staging.path())
        .await
        .map_err(|error| DecodeError::Message(format!("{error}（已接收 {received} 字节）")))?;
    if let Err(issue) = checked {
        return Err(DecodeError::InvalidZip(stats, issue));
    }
    if cloud_ios && !stats.has_log {
        return Err(DecodeError::NoLogs(stats));
    }
    staging
        .as_file()
        .sync_all()
        .map_err(|_| DecodeError::Message(format!("保存解密结果失败（{stats}）。")))?;
    let archive = cloud::publish_file(staging, root, name)
        .map_err(|error| DecodeError::Message(format!("{error}（{stats}）")))?;
    Ok((archive, stats))
}

async fn inspect(path: &Path) -> Result<(ZipStats, Result<(), ZipIssue>), String> {
    let path = path.to_path_buf();
    tauri::async_runtime::spawn_blocking(move || client_zip::inspect_zip(&path))
        .await
        .map_err(|_| "ZIP 核验未能完成，请重试。".into())
}

fn log_failure(app: &AppHandle, stage: &str, stats: &ZipStats, reason: &str) {
    // 解压错误可在任务行指出具体文件，诊断包只保留错误类别和统计。
    let reason = if reason.starts_with("无法访问 ") {
        "无法访问解压路径"
    } else {
        reason.split_once('：').map_or(reason, |(kind, _)| kind)
    };
    app.state::<Desktop>()
        .engine
        .log_message(&format!("移动端解密 · {stage}失败（{stats}）：{reason}"));
}

fn service_error(app: &AppHandle, stage: &str, failure: ServiceFailure) -> ProcessError {
    let reason = match failure {
        ServiceFailure::Http(code) => format!("服务端返回 HTTP {code}"),
        ServiceFailure::NoResponse => "等待服务响应超时".into(),
    };
    app.state::<Desktop>()
        .engine
        .log_message(&format!("移动端解密 · {stage}失败：{reason}"));
    ProcessError::Service(failure)
}

pub(crate) async fn check_source(app: &AppHandle, id: &str, source: &Path) -> Result<(), String> {
    if !client_zip::is_zip(source) {
        return Ok(());
    }
    let (stats, checked) = inspect(source).await.inspect_err(|error| {
        log_failure(app, "原包检查", &ZipStats::default(), error);
    })?;
    if let Err(issue) = checked {
        let reason = issue.message();
        log_failure(app, "原包检查", &stats, reason);
        let action = match issue {
            ZipIssue::Invalid | ZipIssue::Empty => {
                if cloud::mark_incomplete_source(app, id)? {
                    "请重新下载原包"
                } else {
                    "请重新选择完整的原包"
                }
            }
            ZipIssue::Unreadable => "请检查原包是否可读后重试",
            ZipIssue::TooManyEntries => "请通过官方解密网页处理",
        };
        return Err(format!("原包检查失败：{reason}，{action}。"));
    }
    Ok(())
}

pub(super) async fn process(
    app: &AppHandle,
    id: &str,
    source: &Path,
    ios: bool,
    local: bool,
    service_unavailable: bool,
) -> Result<(), ProcessError> {
    let cloud_ios = ios && !local;
    if !(client_zip::is_zip(source) || !ios && client_zip::is_xlog(source)) {
        return Err("iOS 支持 ZIP，安卓和鸿蒙支持 ZIP 或 XLOG。".into());
    }
    let info = paths::report_info(source)?;
    let mut checkpoint = cloud::mobile_checkpoint(app, id)?;
    let save =
        |checkpoint: &Checkpoint| cloud::store_mobile_checkpoint(app, id, checkpoint.clone());
    if checkpoint.identity.as_ref() != Some(&info) {
        if checkpoint.archive.exists() || checkpoint.output.exists() {
            return Err("原包已被替换，已有解密产物仍保留，请先核对原包。".into());
        }
        checkpoint = Checkpoint {
            identity: Some(info),
            ..Checkpoint::default()
        };
    }
    if checkpoint.archive.exists()
        && paths::report_info(&checkpoint.archive).ok() != checkpoint.archive_identity
    {
        return Err("已下载的解密 ZIP 已变化，请核对产物后重试。".into());
    }
    let mut archive_stats = if checkpoint.archive.is_file() {
        let (stats, checked) = inspect(&checkpoint.archive).await.inspect_err(|error| {
            log_failure(app, "结果接收", &ZipStats::default(), error);
        })?;
        match checked {
            Ok(()) if cloud_ios && !stats.has_log && !checkpoint.output.is_dir() => None,
            Ok(()) => Some(stats),
            Err(issue) => {
                log_failure(app, "结果接收", &stats, issue.message());
                if issue != ZipIssue::Empty {
                    return Err(format!("已保存的解密结果无法使用：{}。", issue.message()).into());
                }
                // 旧版本曾登记空 ZIP。保留旧文件，沿用结果编号重新下载。
                None
            }
        }
    } else {
        None
    };
    if archive_stats.is_none() {
        if service_unavailable {
            return Err(ProcessError::ServiceDeferred);
        }
        let root = source.parent().ok_or("原包所在目录无效。")?;
        let name = format!(
            "{}-decoded.zip",
            source.file_stem().unwrap_or_default().to_string_lossy()
        );
        let client = cloud::http_client(TRANSFER_TIMEOUT_SECS)?;
        let session = app.state::<DecodeSession>();
        let (revision, token, expired) = session.snapshot();
        let mut reupload = false;
        loop {
            let channel = checkpoint.channel(ios, local);
            let submitting = checkpoint.result_id.is_empty();
            if submitting {
                if Some(paths::report_info(source)?) != checkpoint.identity {
                    return Err("原包已变化，请重新选择原包解密。".into());
                }
                check_source(app, id, source).await?;
            }
            if token.is_empty() {
                // 暂停当前任务，保留检查点，串行批次可以继续处理余下的日志。
                cloud::transfer_stage(
                    app,
                    id,
                    if expired {
                        LOGIN_EXPIRED
                    } else {
                        LOGIN_REQUIRED
                    },
                );
                return Ok(());
            }
            let error = if submitting {
                if cloud::transfer_canceled(app, id) {
                    return Err("已取消".into());
                }
                let path = source.to_owned();
                let handle = app.clone();
                let transfer_id = id.to_owned();
                // 等待阻塞线程结束，确保取消返回时临时文件已停止写入。
                let prepared = tauri::async_runtime::spawn_blocking(move || {
                    upload_file(&path, channel, || {
                        cloud::transfer_canceled(&handle, &transfer_id)
                    })
                })
                .await
                .map_err(|_| "准备上传文件失败，请重试。")?;
                if cloud::transfer_canceled(app, id) {
                    return Err("已取消".into());
                }
                let (file, merge_ios) = prepared.map_err(|error| {
                    format!("准备上传文件失败：{error}。请检查原包和临时目录空间。")
                })?;
                cloud::transfer_stage(app, id, "上传中");
                let handle = app.clone();
                let transfer_id = id.to_owned();
                let upload_http = upload_client()?;
                let upload = upload(
                    &upload_http,
                    ORIGIN,
                    source,
                    file,
                    channel,
                    &token,
                    move |progress| match progress {
                        UploadProgress::Bytes(sent, total) => {
                            cloud::transfer_progress(&handle, &transfer_id, sent, Some(total));
                        }
                        UploadProgress::SlowResponse => {
                            cloud::transfer_stage(&handle, &transfer_id, "解密响应较慢");
                        }
                    },
                );
                match cloud::while_active(app, id, upload).await? {
                    Ok(result) => {
                        session.verified(app, revision);
                        checkpoint.result_id = result;
                        checkpoint.merge_ios = merge_ios;
                        save(&checkpoint)?;
                        continue;
                    }
                    Err(error) => error,
                }
            } else {
                cloud::transfer_stage(app, id, "获取结果");
                let mut started = false;
                match cloud::while_active(
                    app,
                    id,
                    result(
                        &client,
                        ORIGIN,
                        (root, &name),
                        cloud_ios,
                        &checkpoint.result_id,
                        &token,
                        |received, total| {
                            if !started {
                                started = true;
                                cloud::transfer_stage(app, id, "下载结果");
                            }
                            cloud::transfer_progress(app, id, received, total);
                        },
                    ),
                )
                .await?
                {
                    Ok((archive, stats)) => {
                        session.verified(app, revision);
                        checkpoint.archive_identity = Some(paths::report_info(&archive)?);
                        checkpoint.archive = archive;
                        save(&checkpoint)?;
                        archive_stats = Some(stats);
                        break;
                    }
                    Err(error) => error,
                }
            };
            if let Some((stats, reason)) = error.fallback_reason(cloud_ios) {
                let stage = if checkpoint.apple_tv {
                    "Apple TV 解密"
                } else {
                    "iOS 解密"
                };
                log_failure(app, stage, &stats, reason);
                checkpoint.switch_channel();
                save(&checkpoint)?;
                if !checkpoint.apple_tv {
                    return Err("iOS 和 Apple TV 通道均解密失败，请重试。".into());
                }
                cloud::transfer_stage(app, id, "尝试 Apple TV 解密");
                reupload = false;
                continue;
            }
            match error {
                DecodeError::Authorization => {
                    let saved = session.replace(app, revision, String::new(), true);
                    cloud::transfer_stage(app, id, LOGIN_EXPIRED);
                    saved?;
                    return Ok(());
                }
                DecodeError::Expired if !reupload => {
                    log_failure(app, "结果接收", &ZipStats::default(), "结果编号已失效");
                    checkpoint.result_id.clear();
                    save(&checkpoint)?;
                    reupload = true;
                }
                DecodeError::Service(failure) => {
                    let stage = if submitting {
                        "提交解密"
                    } else {
                        "获取结果"
                    };
                    return Err(service_error(app, stage, failure));
                }
                DecodeError::InvalidZip(stats, issue) => {
                    let error = if issue == ZipIssue::Empty {
                        "解密服务返回空 ZIP，请重试。".into()
                    } else {
                        format!("解密结果核验失败：{}，请重试。", issue.message())
                    };
                    log_failure(app, "结果接收", &stats, issue.message());
                    return Err(error.into());
                }
                error => {
                    let message = match error {
                        DecodeError::Message(message) => message,
                        DecodeError::Rejected => {
                            "解密服务无法处理此日志，请核对包类型或重试。".into()
                        }
                        _ => "解密结果已失效或授权不可用，请重试。".into(),
                    };
                    if !submitting {
                        log_failure(app, "结果接收", &ZipStats::default(), &message);
                    }
                    return Err(message.into());
                }
            }
        }
    }
    if !checkpoint.output.is_dir() {
        cloud::transfer_stage(app, id, "解压中");
        let archive = checkpoint.archive.clone();
        let local = (ios && checkpoint.merge_ios).then(|| source.to_owned());
        let identity = checkpoint.identity.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let mut job = tauri::async_runtime::spawn_blocking(move || {
            if let Some(source) = local {
                if Some(paths::report_info(&source)?) != identity {
                    return Err("原包已变化，请重新选择原包解密。".into());
                }
                return client_zip::merge_ios_logs(&archive, &source, &worker_cancel);
            }
            client_zip::extract_decoded(&archive, &worker_cancel, ios)
        });
        let decoded = tokio::select! {
            value = &mut job => value,
            () = async {
                while !cloud::transfer_canceled(app, id) { tokio::time::sleep(Duration::from_millis(150)).await; }
            } => {
                cancel.store(true, Ordering::Release);
                job.await
            }
        }
        .map_err(|_| "解压任务未能完成。".to_owned())
        .and_then(|result| result)
        .inspect_err(|error| {
            if !cancel.load(Ordering::Acquire) {
                log_failure(app, "本地解压", &archive_stats.unwrap_or_default(), error);
            }
        })?;
        checkpoint.output_identity = Some(paths::directory_identity(&decoded.output)?);
        checkpoint.output = decoded.output;
        save(&checkpoint)?;
    }
    let engine = app.state::<Desktop>().engine.clone();
    if let Err(error) = engine.register_mobile_result(crate::cloud::mobile_registration(
        app,
        id,
        source,
        &checkpoint.archive,
        &checkpoint.output,
        checkpoint.output_identity.as_deref().unwrap_or_default(),
    )?) {
        cloud::transfer_stage(app, id, "已解密 · 待登记");
        return Err(error.into());
    }
    cloud::transfer_stage(app, id, "已解密");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Cursor, Read},
        net::TcpListener,
    };

    #[test]
    fn only_cloud_ios_content_failures_switch_once_and_resume_on_the_correct_channel() {
        for error in [
            DecodeError::Rejected,
            DecodeError::NoLogs(ZipStats::default()),
            DecodeError::InvalidZip(ZipStats::default(), ZipIssue::Empty),
        ] {
            assert!(error.fallback_reason(true).is_some());
            assert!(error.fallback_reason(false).is_none());
        }
        for error in [
            DecodeError::Authorization,
            DecodeError::Expired,
            DecodeError::Service(ServiceFailure::NoResponse),
            DecodeError::Service(ServiceFailure::Http(503)),
            DecodeError::InvalidZip(ZipStats::default(), ZipIssue::Invalid),
            DecodeError::Message("下载中断".into()),
        ] {
            assert!(error.fallback_reason(true).is_none());
        }
        assert!(rejected_log(&serde_json::json!({"msg":"日志解密失败"})));
        assert!(rejected_log(
            &serde_json::json!({"message":"不支持的日志格式"})
        ));
        assert!(!rejected_log(&serde_json::json!({"msg":"服务繁忙"})));

        let mut legacy = serde_json::to_value(Checkpoint::default()).unwrap();
        legacy.as_object_mut().unwrap().remove("apple_tv");
        let mut checkpoint: Checkpoint = serde_json::from_value(legacy).unwrap();
        assert_eq!(checkpoint.channel(true, false), Channel::Ios);
        checkpoint.result_id = "ios-result".into();
        checkpoint.merge_ios = true;
        checkpoint.switch_channel();
        assert!(checkpoint.result_id.is_empty() && !checkpoint.merge_ios);
        checkpoint.result_id = "tv-result".into();
        let mut resumed: Checkpoint =
            serde_json::from_value(serde_json::to_value(checkpoint).unwrap()).unwrap();
        assert_eq!(resumed.channel(true, false), Channel::AppleTv);
        assert_eq!(resumed.result_id, "tv-result");
        assert_eq!(resumed.channel(true, true), Channel::Ios);
        assert_eq!(resumed.channel(false, false), Channel::Android);
        resumed.switch_channel();
        assert!(resumed.result_id.is_empty());
        assert_eq!(resumed.channel(true, false), Channel::Ios);
    }

    #[tokio::test]
    async fn explicit_log_rejection_respects_authorization_and_service_errors() {
        let response = |status: u16, code: u32| {
            let body = serde_json::json!({"code": code, "msg":"日志解密失败"});
            tauri::http::Response::builder()
                .status(status)
                .body(body.to_string())
                .unwrap()
                .into()
        };
        for status in [200, 400, 415, 422] {
            assert!(matches!(
                upload_response(response(status, 1)).await,
                Err(DecodeError::Rejected)
            ));
        }
        assert!(matches!(
            upload_response(response(200, 1001)).await,
            Err(DecodeError::Authorization)
        ));
        assert!(matches!(
            upload_response(response(503, 1)).await,
            Err(DecodeError::Service(ServiceFailure::Http(503)))
        ));
    }

    #[tokio::test]
    async fn decode_response_deadline_starts_after_body_and_notifies_before_failure() {
        let (sent, body) = tokio::sync::oneshot::channel();
        let notified = AtomicBool::new(false);
        let wait = wait_for_decode_response(
            std::future::pending::<Result<(), DecodeError>>(),
            body,
            Duration::from_millis(10),
            Duration::from_millis(30),
            || notified.store(true, Ordering::Relaxed),
        );
        tokio::pin!(wait);
        assert!(
            tokio::time::timeout(Duration::from_millis(40), &mut wait)
                .await
                .is_err()
        );
        assert!(!notified.load(Ordering::Relaxed));
        sent.send(()).unwrap();
        assert!(matches!(
            wait.await,
            Err(DecodeError::Service(ServiceFailure::NoResponse))
        ));
        assert!(notified.load(Ordering::Relaxed));
    }

    #[tokio::test]
    async fn decode_service_reports_server_errors_on_submit_and_result() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("original.xlog");
        std::fs::write(&input, b"synthetic log").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for (method, status) in [
                ("POST /api/decodeFile ", "500 Internal Server Error"),
                ("GET /api/downloadFileById?", "503 Service Unavailable"),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(4)))
                    .unwrap();
                let mut request = BufReader::new(&mut stream);
                let mut line = String::new();
                request.read_line(&mut line).unwrap();
                assert!(line.starts_with(method));
                let mut length = 0;
                loop {
                    line.clear();
                    assert_ne!(request.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                request.read_exact(&mut vec![0; length]).unwrap();
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
            }
        });
        let client = cloud::http_client(4).unwrap();
        let submit = upload(
            &client,
            &origin,
            &input,
            std::fs::File::open(&input).unwrap(),
            Channel::Android,
            "test",
            |_| {},
        )
        .await;
        assert!(matches!(
            submit,
            Err(DecodeError::Service(ServiceFailure::Http(500)))
        ));
        let fetch = result(
            &client,
            &origin,
            (dir.path(), "decoded.zip"),
            false,
            "saved-id",
            "test",
            |_, _| {},
        )
        .await;
        assert!(matches!(
            fetch,
            Err(DecodeError::Service(ServiceFailure::Http(503)))
        ));
        assert_eq!(std::fs::read(&input).unwrap(), b"synthetic log");
        assert!(!dir.path().join("decoded.zip").exists());
        server.join().unwrap();
    }

    #[test]
    fn mixed_ios_upload_keeps_only_app_logs_and_preserves_source() {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("ios.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&input).unwrap());
        for name in [
            "Log/UgLogs/a.txt",
            "Log/UGLogs/b.TXT",
            "Log/UgWidgetLogs/UGWidgetExtension/c.txt",
            "Log/PlayerLogs/c.txt",
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(name.as_bytes()).unwrap();
        }
        drop(zip.finish().unwrap());
        let original = std::fs::read(&input).unwrap();
        let (file, merge_ios) = upload_file(&input, Channel::Ios, || false).unwrap();
        assert!(merge_ios);
        let mut filtered = zip::ZipArchive::new(file).unwrap();
        assert_eq!(filtered.len(), 3);
        for name in [
            "Log/UgLogs/a.txt",
            "Log/UGLogs/b.TXT",
            "Log/UgWidgetLogs/UGWidgetExtension/c.txt",
        ] {
            let mut data = String::new();
            filtered
                .by_name(name)
                .unwrap()
                .read_to_string(&mut data)
                .unwrap();
            assert_eq!(data, name);
        }
        assert_eq!(
            upload_file(&input, Channel::Ios, || true)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::Interrupted
        );
        let (mut tv, merge) = upload_file(&input, Channel::AppleTv, || false).unwrap();
        assert!(!merge);
        let mut bytes = Vec::new();
        tv.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, original);
        assert_eq!(std::fs::read(input).unwrap(), original);
    }

    #[tokio::test]
    async fn mobile_service_receives_original_files_and_returns_extractable_zip() {
        let directory = tempfile::tempdir().unwrap();
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(
            "Log/Channel,09:12:35.573.txt",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"synthetic result").unwrap();
        let result_zip = zip.finish().unwrap().into_inner();
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("metadata.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"{}").unwrap();
        zip.start_file("empty.log", zip::write::SimpleFileOptions::default())
            .unwrap();
        let no_logs = zip.finish().unwrap().into_inner();
        let empty_zip = zip::ZipWriter::new(Cursor::new(Vec::new()))
            .finish()
            .unwrap()
            .into_inner();
        for (name, channel) in [
            ("ios.zip", Channel::Ios),
            ("tv.zip", Channel::AppleTv),
            ("android.zip", Channel::Android),
            ("harmony.xlog", Channel::Android),
        ] {
            let ios = channel != Channel::Android;
            let input = directory.path().join(name);
            let original = if name.ends_with(".zip") {
                &result_zip
            } else {
                b"unique synthetic original file bytes\x00\xfe".as_slice()
            };
            std::fs::write(&input, original).unwrap();
            assert!(!client_zip::is_zip(&input) || client_zip::inspect_zip(&input).1.is_ok());
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let uploaded_bytes = original.to_vec();
            let zip = result_zip.clone();
            let empty = empty_zip.clone();
            let metadata = no_logs.clone();
            let server = std::thread::spawn(move || {
                for request in 0..4 {
                    let (mut stream, _) = listener.accept().unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(4)))
                        .unwrap();
                    let mut reader = BufReader::new(&stream);
                    let mut first = String::new();
                    reader.read_line(&mut first).unwrap();
                    let mut length = 0;
                    loop {
                        let mut header = String::new();
                        reader.read_line(&mut header).unwrap();
                        if header == "\r\n" || header.is_empty() {
                            break;
                        }
                        if let Some(value) =
                            header.to_ascii_lowercase().strip_prefix("content-length:")
                        {
                            length = value.trim().parse().unwrap();
                        }
                    }
                    if request == 0 {
                        assert!(first.starts_with("POST /api/decodeFile "));
                        let mut body = vec![0; length];
                        reader.read_exact(&mut body).unwrap();
                        let has = |needle: &[u8]| {
                            body.windows(needle.len()).any(|window| window == needle)
                        };
                        assert!(has(&uploaded_bytes));
                        assert!(has(name.as_bytes()));
                        let kind = match channel {
                            Channel::Android => b"0",
                            Channel::Ios => b"1",
                            Channel::AppleTv => b"2",
                        };
                        assert!(has(
                            &[b"name=\"type\"\r\n\r\n".as_slice(), kind, b"\r\n"].concat()
                        ));
                        if channel == Channel::Ios {
                            std::thread::sleep(Duration::from_secs(16));
                        }
                        let json = br#"{"code":0,"data":"result-1"}"#;
                        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", json.len()).unwrap();
                        stream.write_all(json).unwrap();
                    } else {
                        assert!(
                            first.starts_with("GET /api/downloadFileById?id=result-1&token=test ")
                        );
                        let body = match request {
                            1 => &empty,
                            2 => &metadata,
                            _ => &zip,
                        };
                        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                        stream.write_all(body).unwrap();
                    }
                }
            });
            let client = cloud::http_client(4).unwrap();
            let upload_http = upload_client().unwrap();
            let (progress, uploaded) = std::sync::mpsc::channel();
            let id = upload(
                &upload_http,
                &origin,
                &input,
                upload_file(&input, channel, || false).unwrap().0,
                channel,
                "test",
                move |update| {
                    progress.send(update).unwrap();
                },
            )
            .await
            .ok()
            .unwrap();
            let size = original.len() as u64;
            assert_eq!(
                uploaded.try_iter().collect::<Vec<_>>(),
                [
                    UploadProgress::Bytes(0, size),
                    UploadProgress::Bytes(size, size)
                ]
            );
            let output_name = format!("{name}-decoded.zip");
            let legacy = directory.path().join(&output_name);
            std::fs::write(&legacy, &empty_zip).unwrap();
            assert_eq!(client_zip::inspect_zip(&legacy).1, Err(ZipIssue::Empty));
            let rejected = result(
                &client,
                &origin,
                (directory.path(), &output_name),
                ios,
                &id,
                "test",
                |_, _| {},
            )
            .await;
            assert!(
                matches!(rejected, Err(DecodeError::InvalidZip(stats, ZipIssue::Empty))
                if stats.to_string() == "22 字节，ZIP 条目数 0")
            );
            assert_eq!(std::fs::read(&legacy).unwrap(), empty_zip);
            assert!(
                !directory
                    .path()
                    .join(format!("{name}-decoded (1).zip"))
                    .exists()
            );

            let metadata = result(
                &client,
                &origin,
                (directory.path(), &output_name),
                ios,
                &id,
                "test",
                |_, _| {},
            )
            .await;
            if ios {
                assert!(matches!(metadata, Err(DecodeError::NoLogs(_))));
                assert!(
                    !directory
                        .path()
                        .join(format!("{name}-decoded (1).zip"))
                        .exists()
                );
            } else {
                assert!(metadata.is_ok());
            }
            let mut downloaded = Vec::new();
            let (archive, _) = result(
                &client,
                &origin,
                (directory.path(), &output_name),
                ios,
                &id,
                "test",
                |bytes, total| downloaded.push((bytes, total)),
            )
            .await
            .ok()
            .unwrap();
            let size = result_zip.len() as u64;
            assert_eq!(downloaded.first(), Some(&(0, Some(size))));
            assert_eq!(downloaded.last(), Some(&(size, Some(size))));
            assert_eq!(std::fs::read(&legacy).unwrap(), empty_zip);
            assert_ne!(archive, legacy);
            assert_eq!(std::fs::read(&archive).unwrap(), result_zip);
            if ios {
                let decoded =
                    client_zip::extract_decoded(&archive, &AtomicBool::new(false), true).unwrap();
                assert_eq!(
                    std::fs::read(decoded.output.join("Log/Channel,09_12_35.573.txt")).unwrap(),
                    b"synthetic result"
                );
            }
            assert_eq!(std::fs::read(input).unwrap(), original);
            server.join().unwrap();
        }
    }
}
