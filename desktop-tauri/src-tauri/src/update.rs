use super::{Desktop, shutdown};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::{Url, blocking::Client, redirect::Policy};
use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

const MAX_INSTALLER: u64 = 200 * 1024 * 1024;
const LIMIT: u64 = 256 * 1024;
const SPKI_PREFIX: &[u8; 26] = b"\x30\x59\x30\x13\x06\x07\x2a\x86\x48\xce\x3d\x02\x01\x06\x08\x2a\x86\x48\xce\x3d\x03\x01\x07\x03\x42\x00";
const KEYS: [&str; 2] = [env!("ManifestPublicKey"), env!("ManifestPublicKeyV2")];

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Manifest {
    pub version: Version,
    package: String,
    pub size: u64,
    sha256: String,
    notes: String,
    sig: Option<String>,
    sig_v2: Option<String>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    url: String,
}

#[derive(Deserialize)]
struct Installer {
    #[serde(flatten)]
    asset: Asset,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
struct Verification {
    #[serde(rename = "type")]
    protocol: String,
    files: Vec<Asset>,
}

#[derive(Deserialize)]
struct Discovery {
    app_id: String,
    platform: String,
    arch: String,
    version: Version,
    installer: Installer,
    verification: Verification,
}

pub(super) fn normalize(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(String::new());
    }
    let root = Url::parse(value).map_err(|_| "请输入有效的工具商店地址。")?;
    if !matches!(root.scheme(), "http" | "https")
        || root.host_str().is_none()
        || !root.username().is_empty()
        || root.password().is_some()
        || root.query().is_some()
        || root.fragment().is_some()
        || !value
            .split_once("://")
            .is_some_and(|(_, rest)| !rest.split('/').next().unwrap_or("").contains('@'))
    {
        return Err("更新地址须为无凭据、查询参数或片段的 HTTP 或 HTTPS 地址。".into());
    }
    Ok(root.as_str().trim_end_matches('/').to_owned())
}

#[derive(Clone)]
struct Source(Url);

impl Source {
    fn new(value: &str) -> Result<Option<Self>, String> {
        let value = normalize(value)?;
        if value.is_empty() {
            return Ok(None);
        }
        let root = Url::parse(&format!("{value}/api/updates/v1/nasdiag/"))
            .map_err(|_| "工具商店地址无效。")?;
        Ok(Some(Self(root)))
    }

    fn url(&self, path: &str) -> Url {
        self.0.join(path).expect("固定版本地址")
    }

    fn client(timeout: u64) -> Result<Client, String> {
        Client::builder()
            .redirect(Policy::none())
            .user_agent(concat!("UGREEN-NasDiag/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(timeout))
            .build()
            .map_err(|_| "无法建立更新连接。".into())
    }

    fn check(&self) -> Result<Option<Manifest>, String> {
        let manifest = self.read_manifest(&Self::client(5)?, &KEYS)?;
        let current = Version::parse(env!("CARGO_PKG_VERSION")).expect("构建版本");
        Ok((manifest.version > current).then_some(manifest))
    }

    fn read_manifest(&self, client: &Client, keys: &[&str; 2]) -> Result<Manifest, String> {
        let body = read_small(client, self.url("latest?platform=windows&arch=x64"), LIMIT)?;
        let metadata: Discovery =
            serde_json::from_slice(&body).map_err(|_| "工具商店发现响应格式无效。")?;
        if metadata.app_id != "nasdiag"
            || metadata.platform != "windows"
            || metadata.arch != "x64"
            || metadata.verification.protocol != "ecdsa-p256-sha256"
            || !stable(&metadata.version)
        {
            return Err("工具商店返回的软件、平台、版本或签名协议不匹配。".into());
        }
        let original = self.url(&format!("{}/latest.json", metadata.version));
        let mut files = metadata
            .verification
            .files
            .iter()
            .filter(|file| file.name == "latest.json");
        if !files
            .next()
            .is_some_and(|asset| self.matches(&asset.url, &original))
            || files.next().is_some()
        {
            return Err("工具商店未提供固定版本的原始签名清单。".into());
        }
        let manifest: Manifest = serde_json::from_slice(&read_small(client, original, LIMIT)?)
            .map_err(|_| "原始更新清单格式无效。")?;
        authenticate(&manifest, keys)?;
        let installer = metadata.installer;
        if manifest.version != metadata.version
            || installer.asset.name != manifest.filename()
            || installer.size != manifest.size
            || !installer.sha256.eq_ignore_ascii_case(&manifest.sha256)
            || !self.matches(&installer.asset.url, &self.url(&manifest.package))
        {
            return Err("工具商店安装包与原始签名清单不一致。".into());
        }
        Ok(manifest)
    }

    fn matches(&self, provided: &str, expected: &Url) -> bool {
        self.0.join(provided).is_ok_and(|url| url == *expected)
    }

    fn download(
        &self,
        manifest: &Manifest,
        to: &Path,
        cancel: &AtomicBool,
        emit: impl Fn(u64),
    ) -> Result<(), String> {
        self.download_with(&Self::client(300)?, manifest, to, cancel, emit)
    }

    fn download_with(
        &self,
        client: &Client,
        manifest: &Manifest,
        to: &Path,
        cancel: &AtomicBool,
        emit: impl Fn(u64),
    ) -> Result<(), String> {
        if cancel.load(Ordering::SeqCst) {
            return Err("已取消更新下载。".into());
        }
        let mut response = request(client, self.url(&manifest.package))?;
        if response
            .content_length()
            .is_some_and(|size| size != manifest.size)
        {
            return Err("安装包大小与签名清单不一致。".into());
        }
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(to)
            .map_err(|e| format!("无法创建安装包临时文件：{e}"))?;
        let mut written = 0;
        let mut buffer = vec![0; 128 * 1024];
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err("已取消更新下载。".into());
            }
            let count = response
                .read(&mut buffer)
                .map_err(|_| "读取更新安装包失败，请重试。")?;
            if count == 0 {
                break;
            }
            written += count as u64;
            if written > manifest.size {
                return Err("下载内容超过签名清单规定大小。".into());
            }
            file.write_all(&buffer[..count])
                .map_err(|e| format!("无法写入安装包：{e}"))?;
            emit(written);
        }
        if cancel.load(Ordering::SeqCst) {
            return Err("已取消更新下载。".into());
        }
        file.sync_all().map_err(|e| format!("安装包未能落盘：{e}"))
    }
}

fn request(client: &Client, url: Url) -> Result<reqwest::blocking::Response, String> {
    let response = client
        .get(url)
        .send()
        .map_err(|_| "无法访问工具商店，请检查网络、地址及 HTTPS 证书。")?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(format!(
            "更新源返回 HTTP {}，已停止。",
            response.status().as_u16()
        ));
    }
    Ok(response)
}

fn read_small(client: &Client, url: Url, limit: u64) -> Result<Vec<u8>, String> {
    let response = request(client, url)?;
    let mut body = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut body)
        .map_err(|_| "无法完整读取更新清单或签名。")?;
    if body.len() as u64 > limit {
        return Err("更新清单或签名超过大小限制。".into());
    }
    Ok(body)
}

fn stable(version: &Version) -> bool {
    version.pre.is_empty()
        && version.build.is_empty()
        && [version.major, version.minor, version.patch]
            .iter()
            .all(|part| *part <= u16::MAX.into())
}

impl Manifest {
    pub(super) fn filename(&self) -> String {
        format!("UGREEN-NasDiag-{}-Setup.exe", self.version)
    }

    fn payload(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}\n{}",
            self.version, self.package, self.size, self.sha256, self.notes
        )
    }
}

pub(super) fn authenticate_release(manifest: &Manifest) -> Result<(), String> {
    authenticate(manifest, &KEYS)
}

fn authenticate(manifest: &Manifest, keys: &[&str; 2]) -> Result<(), String> {
    if !stable(&manifest.version)
        || manifest.package != format!("{}/{}", manifest.version, manifest.filename())
        || !(1..=MAX_INSTALLER).contains(&manifest.size)
        || manifest.sha256.len() != 64
        || !manifest.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("更新清单的版本、路径、长度或校验值无效。".into());
    }
    let mut signed = false;
    for (encoded, key) in [manifest.sig.as_deref(), manifest.sig_v2.as_deref()]
        .into_iter()
        .zip(keys)
    {
        let Some(encoded) = encoded.filter(|value| !value.trim().is_empty()) else {
            continue;
        };
        let signature = STANDARD
            .decode(encoded.split_whitespace().collect::<String>())
            .map_err(|_| "更新清单签名格式无效。")?;
        let key = STANDARD.decode(key).map_err(|_| "内置更新公钥无效。")?;
        // DER SubjectPublicKeyInfo 的曲线标识必须为 P-256，ring 接收末尾的 SEC1 点。

        let public = key
            .strip_prefix(SPKI_PREFIX.as_slice())
            .ok_or("内置更新公钥无效。")?;
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public)
            .verify(manifest.payload().as_bytes(), &signature)
            .map_err(|_| "更新清单签名校验失败。")?;
        signed = true;
    }
    if !signed {
        return Err("工具商店更新清单缺少发布者签名。".into());
    }
    Ok(())
}

pub(super) fn verify_installer(
    file: &mut File,
    path: &Path,
    manifest: &Manifest,
) -> Result<(), String> {
    if file.metadata().map_err(|_| "无法读取安装包长度。")?.len() != manifest.size {
        return Err("安装包长度与签名清单不一致。".into());
    }
    let mut header = [0; 2];
    file.read_exact(&mut header).map_err(|_| "安装包不完整。")?;
    if header != *b"MZ" {
        return Err("安装包不是 Windows 可执行文件。".into());
    }
    let mut hash = Sha256::new();
    hash.update(header);
    let bytes = std::io::copy(&mut (&mut *file).take(manifest.size), &mut hash)
        .map_err(|_| "无法读取安装包以校验完整性。")?;
    if bytes + 2 != manifest.size
        || !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(&manifest.sha256)
    {
        return Err("安装包 SHA-256 或长度校验失败，未启动安装。".into());
    }
    crate::update_apply::verify_pe(path, &manifest.version, Some("NAS诊断助手安装包"))
}

#[derive(Clone, Serialize)]
struct Status {
    state: &'static str,
    message: String,
    candidate: Option<Manifest>,
    bytes: u64,
}

pub struct Updates {
    source: Mutex<Option<Source>>,
    prompted: Mutex<std::collections::HashSet<Version>>,
    generation: std::sync::atomic::AtomicU64,
    dialogs: Mutex<std::collections::HashSet<String>>,
    status: Mutex<Status>,
    busy: AtomicBool,
    cancel: AtomicBool,
}

impl Updates {
    fn publish(&self, app: &AppHandle, status: Status) {
        *self.status.lock().unwrap() = status.clone();
        let _ = app.emit("tauri-update", status);
    }
}

pub fn init(app: &AppHandle, automatic: bool) {
    let isolated = app.state::<Desktop>().isolated;
    let source = if isolated && app.state::<Desktop>().test_root.is_none() {
        None
    } else {
        Source::new(&app.state::<Desktop>().engine.configuration().tool_store_url).unwrap_or(None)
    };
    let configured = source.is_some();
    app.manage(Updates {
        source: Mutex::new(source),
        prompted: Mutex::new(Default::default()),
        generation: std::sync::atomic::AtomicU64::new(0),
        dialogs: Mutex::new(Default::default()),
        status: Mutex::new(Status {
            state: if configured { "ready" } else { "unconfigured" },
            message: if configured {
                String::new()
            } else {
                "尚未配置工具商店。".into()
            },
            candidate: None,
            bytes: 0,
        }),
        busy: AtomicBool::new(false),
        cancel: AtomicBool::new(false),
    });
    if configured && automatic {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let _ = check_update(app, Some(true)).await;
        });
    }
}

pub(crate) fn waiting_for_install(app: &AppHandle) -> bool {
    app.try_state::<Updates>()
        .is_some_and(|updates| updates.status.lock().unwrap().state == "waiting")
}

#[tauri::command]
pub fn update_status(app: AppHandle) -> impl Serialize {
    app.state::<Updates>().status.lock().unwrap().clone()
}

fn can_show(app: &AppHandle) -> bool {
    let state = app.state::<Desktop>();
    !state.exiting.load(Ordering::SeqCst)
        && state.engine.idle()
        && state.dialog_count.load(Ordering::SeqCst) == 0
        && !app.state::<crate::cloud::Cloud>().active()
        && app
            .state::<Updates>()
            .dialogs
            .lock()
            .unwrap()
            .iter()
            .all(|label| app.get_webview_window(label).is_none())
        && [
            "cloud",
            "cloud-auth",
            "mobile-auth",
            "ticket-auth",
            "ticket-roster",
        ]
        .iter()
        .all(|label| {
            !app.get_webview_window(label)
                .is_some_and(|window| window.is_visible().unwrap_or(false))
        })
}

pub(super) struct DialogGuard<'a>(&'a std::sync::atomic::AtomicUsize);
impl Drop for DialogGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
pub(super) fn native_dialog(state: &Desktop) -> DialogGuard<'_> {
    state.dialog_count.fetch_add(1, Ordering::SeqCst);
    DialogGuard(&state.dialog_count)
}

#[tauri::command]
pub fn update_dialog_state(app: AppHandle, window: tauri::WebviewWindow, active: bool) {
    let updates = app.state::<Updates>();
    let mut dialogs = updates.dialogs.lock().unwrap();
    if active {
        dialogs.insert(window.label().to_owned());
    } else {
        dialogs.remove(window.label());
    }
}

fn schedule_prompt(app: &AppHandle, version: Version, automatic: bool) {
    let updates = app.state::<Updates>();
    let generation = updates.generation.load(Ordering::SeqCst);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let pending = || {
            let updates = app.state::<Updates>();
            let status = updates.status.lock().unwrap();
            updates.generation.load(Ordering::SeqCst) == generation
                && !app.state::<Desktop>().exiting.load(Ordering::SeqCst)
                && !updates.busy.load(Ordering::SeqCst)
                && status.state == "available"
                && status
                    .candidate
                    .as_ref()
                    .is_some_and(|candidate| candidate.version == version)
                && (!automatic || !updates.prompted.lock().unwrap().contains(&version))
        };
        while pending() {
            if !automatic || can_show(&app) {
                match show_window(&app) {
                    Ok(()) => {
                        app.state::<Updates>()
                            .prompted
                            .lock()
                            .unwrap()
                            .insert(version);
                    }
                    Err(error) => app.state::<Desktop>().engine.log_message(&error),
                }
                return;
            }
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
    });
}

fn show_window(app: &AppHandle) -> Result<(), String> {
    let window = if let Some(window) = app.get_webview_window("update") {
        window
    } else {
        tauri::WebviewWindowBuilder::new(
            app,
            "update",
            tauri::WebviewUrl::App("update.html".into()),
        )
        .title("NAS诊断助手更新")
        .inner_size(480.0, 420.0)
        .min_inner_size(400.0, 300.0)
        .max_inner_size(720.0, 640.0)
        .visible(false)
        .build()
        .map_err(|e| format!("无法打开更新窗口：{e}"))?
    };
    crate::window_appearance::show_centered(&window).map_err(|e| format!("显示更新窗口失败：{e}"))
}

#[tauri::command]
pub async fn open_update(app: AppHandle) -> Result<(), String> {
    let updates = app.state::<Updates>();
    if updates.status.lock().unwrap().candidate.is_none() {
        return Err("请先检查可用更新。".into());
    }
    show_window(&app)
}

fn run_check(app: &AppHandle, source: Option<Source>, automatic: bool) {
    let updates = app.state::<Updates>();
    updates.generation.fetch_add(1, Ordering::SeqCst);
    let status = if let Some(source) = source {
        updates.publish(
            app,
            Status {
                state: "checking",
                message: "正在检查更新…".into(),
                candidate: None,
                bytes: 0,
            },
        );
        match source.check() {
            Ok(Some(candidate)) => Status {
                state: "available",
                message: format!("发现新版本 {} · 工具商店", candidate.version),
                candidate: Some(candidate),
                bytes: 0,
            },
            Ok(None) => Status {
                state: "current",
                message: "当前已是最新版本。".into(),
                candidate: None,
                bytes: 0,
            },
            Err(error) => {
                app.state::<Desktop>().engine.log_message(&error);
                Status {
                    state: "error",
                    message: error,
                    candidate: None,
                    bytes: 0,
                }
            }
        }
    } else {
        Status {
            state: "unconfigured",
            message: "尚未配置工具商店。".into(),
            candidate: None,
            bytes: 0,
        }
    };
    let version = status
        .candidate
        .as_ref()
        .map(|candidate| candidate.version.clone());
    updates.publish(app, status);
    updates.busy.store(false, Ordering::SeqCst);
    if let Some(version) = version {
        schedule_prompt(app, version, automatic);
    }
}

#[tauri::command]
pub async fn check_update(app: AppHandle, automatic: Option<bool>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let updates = app.state::<Updates>();
        if updates.busy.swap(true, Ordering::SeqCst) {
            return Err("更新操作正在运行。".into());
        }
        let source = updates.source.lock().unwrap().clone();
        run_check(&app, source, automatic.unwrap_or(false));
        Ok(())
    })
    .await
    .map_err(|e| format!("更新检查任务失败：{e}"))?
}

#[tauri::command]
pub async fn save_update_source(app: AppHandle, url: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let normalized = normalize(&url)?;
        let state = app.state::<Desktop>();
        let updates = app.state::<Updates>();
        let source = if state.isolated && state.test_root.is_none() {
            None
        } else {
            Source::new(&normalized)?
        };
        if updates.busy.swap(true, Ordering::SeqCst) {
            return Err("请等待当前更新操作结束后再更改地址。".into());
        }
        if let Err(error) = state.engine.configure(nasdiag_tauri::engine::ConfigPatch {
            tool_store_url: Some(normalized.clone()),
            ..Default::default()
        }) {
            updates.busy.store(false, Ordering::SeqCst);
            return Err(error);
        }
        *updates.source.lock().unwrap() = source.clone();
        run_check(&app, source, false);
        Ok(normalized)
    })
    .await
    .map_err(|e| format!("保存更新地址失败：{e}"))?
}

#[tauri::command]
pub fn cancel_update(app: AppHandle) {
    app.state::<Updates>().cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Desktop>();
        let updates = app.state::<Updates>();
        let executable = std::env::current_exe().map_err(|_| "无法定位当前安装。")?;
        crate::update_apply::installation(&executable, state.test_root.as_deref())?;
        if state.isolated && state.test_root.is_none() {
            return Err("独立预览不执行安装。".into());
        }
        if updates.busy.swap(true, Ordering::SeqCst) {
            return Err("更新操作正在运行。".into());
        }
        updates.cancel.store(false, Ordering::SeqCst);
        let candidate = updates.status.lock().unwrap().candidate.clone();
        let result = (|| {
            let source = updates
                .source
                .lock()
                .unwrap()
                .clone()
                .ok_or("尚未配置工具商店。")?;
            let candidate = candidate.as_ref().ok_or("请先检查可用的 Tauri 更新。")?;
            let directory = tempfile::Builder::new()
                .prefix("nasdiag-update-")
                .tempdir_in(&state.data)
                .map_err(|e| format!("无法准备更新目录：{e}"))?;
            let package: PathBuf = directory.path().join(candidate.filename());
            updates.publish(
                &app,
                Status {
                    state: "downloading",
                    message: "正在下载安装包…".into(),
                    candidate: Some(candidate.clone()),
                    bytes: 0,
                },
            );
            source.download(candidate, &package, &updates.cancel, |bytes| {
                updates.status.lock().unwrap().bytes = bytes;
                let _ = app.emit("tauri-update-progress", bytes);
            })?;
            let mut handle = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&package)
                .map_err(|_| "无法锁定已下载的安装包。")?;
            verify_installer(&mut handle, &package, candidate)?;
            updates.publish(
                &app,
                Status {
                    state: "waiting",
                    message: "安装包已验证，正在等待分析和文件操作结束…".into(),
                    candidate: Some(candidate.clone()),
                    bytes: candidate.size,
                },
            );
            loop {
                if updates.cancel.load(Ordering::SeqCst) || state.exiting.load(Ordering::SeqCst) {
                    return Err("已取消更新。".into());
                }
                if !app.state::<crate::cloud::Cloud>().active()
                    && state.engine.idle()
                    && state.engine.reserve_update().is_ok()
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            if let Err(error) =
                crate::update_apply::handoff(&state, &executable, &package, candidate)
            {
                state.engine.release_update();
                return Err(error);
            }
            let _ = directory.keep();
            shutdown(&app);
            Ok(())
        })();
        if let Err(error) = &result {
            state.engine.log_message(error);
            updates.publish(
                &app,
                Status {
                    state: "error",
                    message: error.clone(),
                    candidate,
                    bytes: 0,
                },
            );
        }
        updates.busy.store(false, Ordering::SeqCst);
        result
    })
    .await
    .map_err(|e| format!("更新操作任务失败：{e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{
        rand::SystemRandom,
        signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair},
    };
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
    };

    fn test_key() -> (EcdsaKeyPair, String) {
        let rng = SystemRandom::new();
        let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let key =
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, key.as_ref(), &rng).unwrap();
        let encoded = STANDARD.encode([SPKI_PREFIX.as_slice(), key.public_key().as_ref()].concat());
        (key, encoded)
    }

    fn signed(legacy: &EcdsaKeyPair, current: &EcdsaKeyPair, bytes: &[u8]) -> Manifest {
        let mut candidate = Manifest {
            version: Version::new(1, 1, 1),
            package: "1.1.1/UGREEN-NasDiag-1.1.1-Setup.exe".into(),
            size: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(bytes)),
            notes: "隔离更新\n说明".into(),
            sig: None,
            sig_v2: None,
        };
        let rng = SystemRandom::new();
        let payload = candidate.payload();
        candidate.sig = Some(STANDARD.encode(legacy.sign(&rng, payload.as_bytes()).unwrap()));
        candidate.sig_v2 = Some(STANDARD.encode(current.sign(&rng, payload.as_bytes()).unwrap()));
        candidate
    }

    #[test]
    fn verifies_each_present_signature_and_the_fixed_package_path() {
        let (legacy, first) = test_key();
        let (current, second) = test_key();
        let trusted = [first.as_str(), second.as_str()];
        let original = signed(&legacy, &current, b"MZ");
        authenticate(&original, &trusted).unwrap();
        let mut changed = original.clone();
        changed.notes.push('。');
        assert!(authenticate(&changed, &trusted).is_err());
        changed = original.clone();
        changed.sig = Some("bad".into());
        assert!(authenticate(&changed, &trusted).is_err());
        changed.sig = None;
        authenticate(&changed, &trusted).unwrap();
        changed.sig_v2 = None;
        assert!(authenticate(&changed, &trusted).is_err());
        changed = original;
        changed.package = changed.filename();
        assert!(authenticate(&changed, &trusted).is_err());
        assert!(
            KEYS.iter()
                .all(|key| STANDARD.decode(key).unwrap().starts_with(SPKI_PREFIX))
        );
    }

    #[test]
    fn preserves_blank_and_proxy_subpath_and_rejects_credentials() {
        assert!(Source::new(" ").unwrap().is_none());
        let source = Source::new("http://127.0.0.1:8181/proxy/")
            .unwrap()
            .unwrap();
        assert_eq!(
            source.url("latest").path(),
            "/proxy/api/updates/v1/nasdiag/latest"
        );
        for invalid in [
            "https://user@localhost/store",
            "https://localhost/?x=1",
            "https://localhost/#x",
            "file:///C:/store",
        ] {
            assert!(Source::new(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn isolated_store_fixed_urls_cancellation_and_pe_rejection() {
        let (legacy, first) = test_key();
        let (current, second) = test_key();
        let bytes = b"MZ non-PE test package";
        let candidate = signed(&legacy, &current, bytes);
        let installer = candidate.filename();
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}/proxy", socket.local_addr().unwrap());
        let source = Source::new(&root).unwrap().unwrap();
        let original = serde_json::to_vec(&candidate).unwrap();
        let discovery = |url: &str| {
            json!({
            "app_id":"nasdiag", "platform":"windows", "arch":"x64", "version":candidate.version,
            "installer":{"name":installer, "url":url, "size":candidate.size, "sha256":candidate.sha256},
            "verification":{"type":"ecdsa-p256-sha256","files":[{"name":"latest.json", "url":"1.1.1/latest.json"}]}
        }).to_string().into_bytes()
        };
        let good = discovery(&candidate.package);
        let bad = discovery("http://example.invalid/UGREEN-NasDiag-1.1.1-Setup.exe");
        let server = std::thread::spawn(move || {
            for (path, payload) in [
                ("latest?platform=windows&arch=x64", good.as_slice()),
                ("1.1.1/latest.json", &original),
                ("1.1.1/UGREEN-NasDiag-1.1.1-Setup.exe", bytes.as_slice()),
                ("latest?platform=windows&arch=x64", &bad),
                ("1.1.1/latest.json", &original),
            ] {
                let (mut stream, _) = socket.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(
                    line.split_whitespace().nth(1),
                    Some(format!("/proxy/api/updates/v1/nasdiag/{path}").as_str())
                );
                while {
                    line.clear();
                    reader.read_line(&mut line).unwrap() > 0 && line != "\r\n"
                } {}
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                )
                .unwrap();
                stream.write_all(payload).unwrap();
            }
        });
        let client = Client::builder()
            .timeout(Duration::from_secs(5))
            .no_proxy()
            .build()
            .unwrap();
        let trusted = [first.as_str(), second.as_str()];
        let checked = source.read_manifest(&client, &trusted).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("fixture.exe");
        assert!(
            source
                .download_with(&client, &checked, &target, &AtomicBool::new(true), |_| {})
                .unwrap_err()
                .contains("取消")
        );
        source
            .download_with(&client, &checked, &target, &AtomicBool::new(false), |_| {})
            .unwrap();
        assert!(
            verify_installer(&mut File::open(&target).unwrap(), &target, &checked)
                .unwrap_err()
                .contains("版本资源")
        );
        assert!(
            source
                .read_manifest(&client, &trusted)
                .unwrap_err()
                .contains("不一致")
        );
        server.join().unwrap();
    }
}
