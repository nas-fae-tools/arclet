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

mod reminders;
use reminders::{Operation, Schedule, now};

const MAX_INSTALLER: u64 = 200 * 1024 * 1024;
const LIMIT: u64 = 256 * 1024;
const SPKI_PREFIX: &[u8; 26] = b"\x30\x59\x30\x13\x06\x07\x2a\x86\x48\xce\x3d\x02\x01\x06\x08\x2a\x86\x48\xce\x3d\x03\x01\x07\x03\x42\x00";
const KEYS: [&str; 2] = [
    include_str!("../assets/release-legacy.spki.b64").trim_ascii(),
    include_str!("../assets/release-current.spki.b64").trim_ascii(),
];
const ROTATED_KEY: &str = include_str!("../assets/release-rotated.spki.b64").trim_ascii();

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Manifest {
    pub version: Version,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    channel: Option<String>,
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
struct Source(Url, bool);

#[derive(Clone)]
struct Stores {
    primary: Source,
    fallback: Option<Source>,
    external_only: bool,
}

impl Stores {
    fn new(local: &str, external: &str) -> Result<Option<Self>, String> {
        let local = Source::new(local)?;
        let external = Source::new(external)?;
        Ok(match (local, external) {
            (Some(primary), fallback) => Some(Self {
                fallback: fallback.filter(|s| s.0 != primary.0),
                primary,
                external_only: false,
            }),
            (None, Some(primary)) => Some(Self {
                primary,
                fallback: None,
                external_only: true,
            }),
            (None, None) => None,
        })
    }

    fn check(&self, receive_beta: bool) -> Result<(Option<Manifest>, bool), String> {
        let seconds = if self.fallback.is_some() { 2 } else { 5 };
        match (self.primary.check(receive_beta, seconds), &self.fallback) {
            (Err(error), Some(fallback)) if network_failure(&error) => fallback
                .check(receive_beta, 5)
                .map(|candidate| (candidate, true)),
            (result, _) => result.map(|candidate| (candidate, self.external_only)),
        }
    }

    // 已展示的版本绑定本轮验签的商店。下载断线时只允许切换一次，重新核对外网发现信息和签名清单。
    fn download(
        &self,
        external: &mut bool,
        manifest: &Manifest,
        to: &Path,
        cancel: &AtomicBool,
        emit: impl Fn(u64, bool),
    ) -> Result<(), String> {
        let channel = |source: &Source| {
            if manifest.is_beta() {
                source.for_beta()
            } else {
                source.clone()
            }
        };
        let source = if *external {
            self.fallback.as_ref().unwrap_or(&self.primary)
        } else {
            &self.primary
        };
        let can_switch = !*external && self.fallback.is_some();
        let client = Source::client(300, if can_switch { 2 } else { 5 })?;
        let result = channel(source).download_with(&client, manifest, to, cancel, |bytes| {
            emit(bytes, *external)
        });
        let Some(fallback) = self
            .fallback
            .as_ref()
            .filter(|_| can_switch && !cancel.load(Ordering::SeqCst))
        else {
            return result;
        };
        if !result.as_ref().is_err_and(|error| network_failure(error)) {
            return result;
        }
        let fallback = channel(fallback);
        let checked = fallback
            .available(&Source::client(5, 5)?)?
            .ok_or("外网商店暂无此版本，请重新检查更新。")?;
        if checked.version != manifest.version
            || checked.package != manifest.package
            || checked.size != manifest.size
            || !checked.sha256.eq_ignore_ascii_case(&manifest.sha256)
        {
            return Err("外网安装包与已确认的版本不一致，请重新检查更新。".into());
        }
        *external = true;
        emit(0, true);
        fallback.download_with(&Source::client(300, 5)?, manifest, to, cancel, |bytes| {
            emit(bytes, true)
        })
    }
}

pub(super) fn build_version() -> &'static str {
    option_env!("NASDIAG_BETA_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
}

pub(super) fn build_channel() -> &'static str {
    if option_env!("NASDIAG_BETA_VERSION").is_some() {
        "beta"
    } else {
        "stable"
    }
}

pub(super) fn base_version(version: &Version) -> Version {
    Version::new(version.major, version.minor, version.patch)
}

fn beta(version: &Version) -> bool {
    stable(&base_version(version))
        && version.build.is_empty()
        && version
            .pre
            .as_str()
            .strip_prefix("beta.")
            .is_some_and(|number| {
                number.bytes().all(|byte| byte.is_ascii_digit())
                    && number.parse::<u64>().is_ok_and(|value| value > 0)
            })
}

pub(super) fn newer(candidate: &Version, current: &Version, receive_beta: bool) -> bool {
    candidate > current && (stable(candidate) || (receive_beta && beta(candidate)))
}

impl Source {
    fn new(value: &str) -> Result<Option<Self>, String> {
        let value = normalize(value)?;
        if value.is_empty() {
            return Ok(None);
        }
        let root = Url::parse(&format!("{value}/api/updates/v1/nasdiag/"))
            .map_err(|_| "工具商店地址无效。")?;
        Ok(Some(Self(root, false)))
    }

    fn for_beta(&self) -> Self {
        Self(self.url("../nasdiag-beta/"), true)
    }

    fn url(&self, path: &str) -> Url {
        self.0.join(path).expect("固定版本地址")
    }

    fn client(timeout: u64, connect_timeout: u64) -> Result<Client, String> {
        Client::builder()
            .redirect(Policy::none())
            .user_agent(format!("NasDiag/{}", build_version()))
            .connect_timeout(Duration::from_secs(connect_timeout))
            .timeout(Duration::from_secs(timeout))
            .build()
            .map_err(|_| "无法建立更新连接。".into())
    }

    fn check(&self, receive_beta: bool, seconds: u64) -> Result<Option<Manifest>, String> {
        let current = Version::parse(build_version()).expect("构建版本");
        let client = Self::client(5, seconds)?;
        select_update(&current, receive_beta, self.available(&client), || {
            self.for_beta().available(&client)
        })
    }

    fn available(&self, client: &Client) -> Result<Option<Manifest>, String> {
        let mut url = self.url("latest?platform=windows&arch=x64");
        url.query_pairs_mut()
            .append_pair("client_version", build_version());
        let response = send(client, url)?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        self.read_discovery(
            client,
            authenticate_release,
            read_response(ok(response)?, LIMIT)?,
        )
        .map(Some)
    }

    #[cfg(test)]
    fn read_manifest(&self, client: &Client, keys: &[&str; 2]) -> Result<Manifest, String> {
        let body = read_small(client, self.url("latest?platform=windows&arch=x64"), LIMIT)?;
        self.read_discovery(client, |manifest| authenticate(manifest, keys), body)
    }

    fn read_discovery(
        &self,
        client: &Client,
        verify: impl FnOnce(&Manifest) -> Result<(), String>,
        body: Vec<u8>,
    ) -> Result<Manifest, String> {
        let metadata: Discovery =
            serde_json::from_slice(&body).map_err(|_| "工具商店发现响应格式无效。")?;
        let app_id = if self.1 { "nasdiag-beta" } else { "nasdiag" };
        if metadata.app_id != app_id
            || metadata.platform != "windows"
            || metadata.arch != "x64"
            || metadata.verification.protocol != "ecdsa-p256-sha256"
            || !(if self.1 {
                beta(&metadata.version)
            } else {
                stable(&metadata.version)
            })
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
        if manifest.is_beta() != self.1 {
            return Err("更新清单与请求渠道不一致。".into());
        }
        verify(&manifest)?;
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
        // 写完前只持有本次下载的临时文件。中断、取消或换源时由 RAII 清除半包。
        let mut file = tempfile::NamedTempFile::new_in(to.parent().ok_or("更新目录无效。")?)
            .map_err(|e| format!("无法创建安装包临时文件：{e}"))?;
        let mut written = 0;
        let mut buffer = vec![0; 128 * 1024];
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err("已取消更新下载。".into());
            }
            let count = response
                .read(&mut buffer)
                .map_err(|_| PACKAGE_INTERRUPTED)?;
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
        file.as_file()
            .sync_all()
            .map_err(|e| format!("安装包未能落盘：{e}"))?;
        file.persist_noclobber(to)
            .map_err(|e| format!("无法保存安装包：{}", e.error))?;
        Ok(())
    }
}

fn select_update(
    current: &Version,
    receive_beta: bool,
    official: Result<Option<Manifest>, String>,
    preview: impl FnOnce() -> Result<Option<Manifest>, String>,
) -> Result<Option<Manifest>, String> {
    let official = official.map(|manifest| manifest.filter(|m| newer(&m.version, current, false)));
    if !receive_beta || (beta(current) && matches!(&official, Ok(Some(_)))) {
        return official;
    }
    let preview = preview().map(|manifest| manifest.filter(|m| newer(&m.version, current, true)));
    match (official, preview) {
        (Ok(Some(official)), Ok(Some(preview))) if preview.version > official.version => {
            Ok(Some(preview))
        }
        (Ok(Some(official)), _) => Ok(Some(official)),
        (_, Ok(Some(preview))) => Ok(Some(preview)),
        (Err(error), Err(other)) if network_failure(&error) => Err(other),
        (official, preview) => official.and(preview),
    }
}

fn request(client: &Client, url: Url) -> Result<reqwest::blocking::Response, String> {
    ok(send(client, url)?)
}

const NETWORK_ERROR: &str = "无法访问工具商店，请检查网络、地址及 HTTPS 证书。";
const INTERRUPTED: &str = "无法完整读取更新清单或签名。";

const PACKAGE_INTERRUPTED: &str = "读取更新安装包失败，请重试。";

fn network_failure(message: &str) -> bool {
    matches!(message, NETWORK_ERROR | INTERRUPTED | PACKAGE_INTERRUPTED)
}

fn send(client: &Client, url: Url) -> Result<reqwest::blocking::Response, String> {
    client.get(url).send().map_err(|error| {
        // 证书、协议等校验失败不能被当作局域网不可达。
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            if let Some(io) = cause.downcast_ref::<std::io::Error>()
                && io.kind() == std::io::ErrorKind::InvalidData
            {
                return "工具商店连接校验失败，请检查 HTTPS 证书和协议。".into();
            }
            source = cause.source();
        }
        NETWORK_ERROR.into()
    })
}

fn ok(response: reqwest::blocking::Response) -> Result<reqwest::blocking::Response, String> {
    if response.status() != reqwest::StatusCode::OK {
        return Err(format!(
            "更新源返回 HTTP {}，已停止。",
            response.status().as_u16()
        ));
    }
    Ok(response)
}

fn read_small(client: &Client, url: Url, limit: u64) -> Result<Vec<u8>, String> {
    read_response(request(client, url)?, limit)
}

fn read_response(response: reqwest::blocking::Response, limit: u64) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut body)
        .map_err(|_| INTERRUPTED)?;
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
    // 在验签及固定版本路径核对后使用；两个包名都必须与签名中的路径完全一致。
    pub(super) fn filename(&self) -> &str {
        self.package.rsplit('/').next().unwrap_or_default()
    }

    pub(super) fn is_beta(&self) -> bool {
        self.channel.as_deref() == Some("beta")
    }

    fn payload(&self) -> String {
        let prefix = if self.is_beta() { "nasdiag-beta\n" } else { "" };
        format!(
            "{prefix}{}\n{}\n{}\n{}\n{}",
            self.version, self.package, self.size, self.sha256, self.notes
        )
    }
}

pub(super) fn authenticate_release(manifest: &Manifest) -> Result<(), String> {
    if manifest.is_beta() {
        // 两种构建必须信任同一个 Beta 发布者，构建环境不能改写客户端信任的公钥。
        const BETA_KEY: &str = include_str!("../assets/release-beta.spki.b64").trim_ascii();
        return authenticate(manifest, &["", BETA_KEY]);
    }
    // 过渡版及更早的正式清单沿用既有公钥。后续正式版本必须由新身份签名。
    if manifest.version >= Version::new(1, 1, 4) {
        if manifest
            .sig_v2
            .as_deref()
            .is_none_or(|sig| sig.trim().is_empty())
        {
            return Err("更新清单缺少新发布者签名。".into());
        }
        return authenticate(manifest, &[KEYS[0], ROTATED_KEY]);
    }
    authenticate(manifest, &KEYS)
}

// 发布脚本与客户端共用校验，验收只读文件且不启动安装器。
pub(super) fn verify_release_files(
    manifest_path: &Path,
    package: &Path,
    expect_beta: bool,
) -> Result<(), String> {
    let mut bytes = Vec::new();
    File::open(manifest_path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("无法读取发布清单：{error}"))?;
    if bytes.len() as u64 > LIMIT {
        return Err("发布清单超过长度限制。".into());
    }
    let manifest: Manifest =
        serde_json::from_slice(&bytes).map_err(|error| format!("发布清单格式错误：{error}"))?;
    authenticate_release(&manifest)?;
    if manifest.is_beta() != expect_beta
        || package.file_name() != Some(std::ffi::OsStr::new(manifest.filename()))
    {
        return Err("安装包文件名或更新通道不匹配。".into());
    }
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(package)
        .map_err(|error| format!("无法读取安装包：{error}"))?;
    verify_installer(&mut file, package, &manifest)
}

fn authenticate(manifest: &Manifest, keys: &[&str; 2]) -> Result<(), String> {
    let valid_channel = match manifest.channel.as_deref() {
        None => stable(&manifest.version),
        Some("beta") => {
            beta(&manifest.version) && manifest.sig.is_none() && !manifest.notes.trim().is_empty()
        }
        _ => false,
    };
    let valid_package = ["NasDiag", "UGREEN-NasDiag"]
        .iter()
        .any(|prefix| manifest.package == format!("{0}/{prefix}-{0}-Setup.exe", manifest.version));
    if !valid_channel
        || !valid_package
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
    let mut writer = digest_io::IoWrapper(hash);
    let bytes = std::io::copy(&mut (&mut *file).take(manifest.size), &mut writer)
        .map_err(|_| "无法读取安装包以校验完整性。")?;
    if bytes + 2 != manifest.size
        || !hex::encode(writer.0.finalize()).eq_ignore_ascii_case(&manifest.sha256)
    {
        return Err("安装包 SHA-256 或长度校验失败，未启动安装。".into());
    }
    crate::update_apply::verify_pe(
        path,
        &base_version(&manifest.version),
        Some("NAS诊断助手安装包"),
    )
}

#[derive(Clone, Serialize)]
pub struct Status {
    external: bool,
    state: &'static str,
    message: String,
    candidate: Option<Manifest>,
    bytes: u64,
}

#[derive(Clone, Serialize)]
pub struct UpdateView {
    #[serde(flatten)]
    status: Status,
    #[serde(flatten)]
    info: reminders::Info,
}

pub struct Updates {
    source: Mutex<Option<Stores>>,
    schedule: Mutex<Schedule>,
    changed: tokio::sync::Notify,
    generation: std::sync::atomic::AtomicU64,
    dialogs: Mutex<std::collections::HashSet<String>>,
    status: Mutex<Status>,
    cancel: AtomicBool,
}

impl Updates {
    fn view(&self) -> UpdateView {
        let status = self.status.lock().unwrap().clone();
        let info = self
            .schedule
            .lock()
            .unwrap()
            .info(status.candidate.as_ref());
        UpdateView { status, info }
    }

    fn refresh(&self, app: &AppHandle) {
        let _ = app.emit("tauri-update", self.view());
        self.changed.notify_one();
    }

    fn publish(&self, app: &AppHandle, status: Status) {
        *self.status.lock().unwrap() = status;
        self.refresh(app);
    }
}

pub fn init(app: &AppHandle, channel_reset_error: Option<String>) {
    let isolated = app.state::<Desktop>().isolated;
    let source = if isolated && app.state::<Desktop>().test_root.is_none() {
        None
    } else {
        let config = app.state::<Desktop>().engine.configuration();
        Stores::new(&config.tool_store_url, &config.tool_store_external_url).unwrap_or(None)
    };
    let configured = source.is_some();
    app.manage(Updates {
        schedule: Mutex::new(Schedule::load(
            &app.state::<Desktop>(),
            source.as_ref().map(|s| &s.primary),
        )),
        changed: tokio::sync::Notify::new(),
        source: Mutex::new(source),
        generation: std::sync::atomic::AtomicU64::new(0),
        dialogs: Mutex::new(Default::default()),
        status: Mutex::new(Status {
            external: false,
            state: if channel_reset_error.is_some() {
                "error"
            } else if configured {
                "ready"
            } else {
                "unconfigured"
            },
            message: channel_reset_error.unwrap_or_else(|| {
                if configured {
                    String::new()
                } else {
                    "尚未配置工具商店。".into()
                }
            }),
            candidate: None,
            bytes: 0,
        }),
        cancel: AtomicBool::new(false),
    });
}

// 主窗口可能长期隐藏，计时和检查均由进程承载。恢复、配置变化和手动检查可提前唤醒。
pub fn start(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let desktop = app.state::<Desktop>();
        let updates = app.state::<Updates>();
        let mut idle_window = reminders::IdleWindow::default();
        while !desktop.exiting.load(Ordering::SeqCst) {
            let at = now();
            let (enabled, check_at, idle) = {
                let plan = updates.schedule.lock().unwrap();
                (
                    plan.enabled,
                    plan.check_at,
                    plan.operation == Operation::Idle,
                )
            };
            let active = enabled && idle && updates.source.lock().unwrap().is_some();
            if active && check_at <= at {
                idle_window = reminders::IdleWindow::default();
                if let Err(error) = check_update(app.clone(), Some(true)).await {
                    desktop.engine.log_message(&error);
                }
                continue;
            }
            let version = active.then(|| pending(&updates, at)).flatten();
            let mut wait = if active {
                (check_at - at).clamp(1, 60) as u64
            } else {
                60
            };
            if let Some(version) = version {
                wait = wait.min(2);
                if idle_window.ready(at, can_show(&app)) {
                    idle_window = reminders::IdleWindow::default();
                    if let Err(error) = remind(&app, &version) {
                        desktop.engine.log_message(&error);
                    }
                }
            } else {
                idle_window = reminders::IdleWindow::default();
            }
            let _ =
                tokio::time::timeout(Duration::from_secs(wait), updates.changed.notified()).await;
        }
    });
}

pub fn configure(app: &AppHandle, enabled: bool) {
    let Some(updates) = app.try_state::<Updates>() else {
        return;
    };
    let mut plan = updates.schedule.lock().unwrap();
    if plan.enabled == enabled {
        return;
    }
    plan.enabled = enabled;
    if enabled {
        plan.check_at = now() + 15;
    }
    drop(plan);
    updates.refresh(app);
}

pub fn resume(app: &AppHandle) {
    if let Some(updates) = app.try_state::<Updates>() {
        updates.schedule.lock().unwrap().resume(now());
        updates.refresh(app);
    }
}

#[tauri::command]
pub fn update_online(app: AppHandle) {
    let updates = app.state::<Updates>();
    updates.schedule.lock().unwrap().online(now());
    updates.refresh(&app);
}

pub(crate) fn waiting_for_install(app: &AppHandle) -> bool {
    app.try_state::<Updates>()
        .is_some_and(|updates| updates.status.lock().unwrap().state == "waiting")
}

pub(crate) fn menu_version(app: &AppHandle) -> Option<String> {
    let view = app.try_state::<Updates>()?.view();
    if view.info.skipped || !view.info.automatic {
        return None;
    }
    view.status.candidate.map(|m| m.version.to_string())
}

#[tauri::command]
pub fn update_status(app: AppHandle) -> Result<UpdateView, String> {
    Ok(app
        .try_state::<Updates>()
        .ok_or("更新服务正在启动。")?
        .view())
}

fn can_show(app: &AppHandle) -> bool {
    let state = app.state::<Desktop>();
    !state.exiting.load(Ordering::SeqCst)
        && crate::notifications::can_notify()
        && !state.ball_menu.load(Ordering::SeqCst)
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
            "update",
            "ball-assistant",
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

fn pending(updates: &Updates, at: i64) -> Option<Version> {
    let status = updates.status.lock().unwrap();
    if status.state != "available" {
        return None;
    }
    let version = &status.candidate.as_ref()?.version;
    updates
        .schedule
        .lock()
        .unwrap()
        .due(version, at)
        .then(|| version.clone())
}

// 小弧有更高优先级的任务时可能拒绝气泡，等原生气泡真正显示后才推进提醒周期。
pub fn mark_shown(app: &AppHandle, version: &str) {
    let updates = app.state::<Updates>();
    let Some(current) = pending(&updates, now()).filter(|v| v.to_string() == version) else {
        return;
    };
    let mut plan = updates.schedule.lock().unwrap();
    if plan.due(&current, now()) {
        plan.shown(&current, now());
        plan.save(&app.state::<Desktop>());
        drop(plan);
        updates.refresh(app);
    }
}

fn remind(app: &AppHandle, version: &Version) -> Result<(), String> {
    let updates = app.state::<Updates>();
    let generation = updates.generation.load(Ordering::SeqCst);
    if pending(&updates, now()).as_ref() != Some(version) {
        return Ok(());
    }
    if app
        .get_webview_window("main")
        .is_some_and(|w| w.is_focused().unwrap_or(false))
    {
        show_window(app, generation)?;
        mark_shown(app, &version.to_string());
    } else if crate::ball::update_visible(app) {
        app.emit_to("ball", "update-reminder", version.to_string())
            .map_err(|e| e.to_string())?;
    } else if !crate::ball::foreground(app) {
        crate::notifications::update_available(app, &version.to_string());
    }
    Ok(())
}

#[tauri::command]
pub async fn defer_update(
    app: AppHandle,
    window: tauri::WebviewWindow,
    version: String,
    days: u8,
) -> Result<(), String> {
    if window.label() != "update" {
        return Err("请在更新窗口选择提醒时间。".into());
    }
    let updates = app.state::<Updates>();
    let current = updates
        .status
        .lock()
        .unwrap()
        .candidate
        .clone()
        .ok_or("当前没有可用更新。")?;
    if current.version.to_string() != version {
        return Err("版本已变化，请重新查看更新。".into());
    }
    let mut plan = updates.schedule.lock().unwrap();
    if plan.operation == Operation::Installing {
        return Err("正在更新，请先取消下载。".into());
    }
    plan.defer_in(&app.state::<Desktop>(), &current.version, days)?;
    drop(plan);
    updates.refresh(&app);
    window
        .destroy()
        .map_err(|_| "无法关闭更新窗口，请重试。".to_string())
}

pub fn close_window(app: &AppHandle) {
    let updates = app.state::<Updates>();
    let view = updates.view();
    if matches!(view.status.state, "downloading" | "verifying" | "waiting") {
        cancel_update(app.clone());
    } else if !view.info.skipped
        && let Some(candidate) = view.status.candidate
    {
        let state = app.state::<Desktop>();
        let result = updates
            .schedule
            .lock()
            .unwrap()
            .defer_in(&state, &candidate.version, 1);
        if let Err(error) = result {
            state.engine.log_message(&error);
        }
        updates.refresh(app);
    }
}

fn show_window(app: &AppHandle, generation: u64) -> Result<(), String> {
    let window = if let Some(window) = app.get_webview_window("update") {
        window
    } else {
        let _sync_guard = crate::ball::defer_sync();
        tauri::WebviewWindowBuilder::new(
            app,
            "update",
            tauri::WebviewUrl::App("update.html".into()),
        )
        .title("NAS诊断助手更新")
        .decorations(false)
        .transparent(true)
        // 标题栏移入客户区，为原有更新说明和操作区保留相同高度。
        .inner_size(480.0, 450.0)
        .min_inner_size(400.0, 330.0)
        .max_inner_size(720.0, 670.0)
        .visible(false)
        .build()
        .map_err(|e| format!("无法打开更新窗口：{e}"))?
    };
    let updates = app.state::<Updates>();
    if updates.generation.load(Ordering::SeqCst) != generation
        || updates.status.lock().unwrap().candidate.is_none()
    {
        return Ok(());
    }
    crate::window_appearance::show_themed(&window, true)
        .map_err(|e| format!("显示更新窗口失败：{e}"))
}

#[tauri::command]
pub async fn open_update(app: AppHandle) -> Result<(), String> {
    let updates = app.state::<Updates>();
    if updates.status.lock().unwrap().candidate.is_none() {
        return Err("请先检查可用更新。".into());
    }
    show_window(&app, updates.generation.load(Ordering::SeqCst))
}

fn run_check(app: &AppHandle, source: Option<Stores>, keep_candidate: bool) {
    let updates = app.state::<Updates>();
    let state = app.state::<Desktop>();
    let generation = updates.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let mut status = Status {
        external: false,
        state: "unconfigured",
        message: "尚未配置工具商店。".into(),
        candidate: None,
        bytes: 0,
    };
    if let Some(source) = source {
        let receive_beta = state.engine.configuration().receive_beta_updates;
        // 后台复查和临时断网不能令已验签的入口闪烁；切换来源或通道时不复用旧清单。
        if keep_candidate {
            let previous = updates.status.lock().unwrap();
            status.candidate = previous.candidate.clone();
            status.external = previous.external;
        }
        status.state = "checking";
        status.message = "正在检查更新…".into();
        updates.publish(app, status.clone());
        let result = source.check(receive_beta);
        let mut plan = updates.schedule.lock().unwrap();
        match result {
            Ok((Some(candidate), external)) => {
                status.external = external;
                plan.succeeded(Some(&candidate.version), receive_beta, now());
                status.state = "available";
                status.message = if build_channel() == "beta" && !candidate.is_beta() {
                    format!("发现正式版 {}，安装后将接收正式版更新。", candidate.version)
                } else {
                    let channel = if candidate.is_beta() {
                        "Beta"
                    } else {
                        "正式版"
                    };
                    format!("发现{channel} {} · 工具商店", candidate.version)
                };
                status.candidate = Some(candidate);
            }
            Ok((None, external)) => {
                status.external = external;
                plan.succeeded(None, receive_beta, now());
                status.state = "current";
                status.message = "当前已是最新版本。".into();
                status.candidate = None;
            }
            Err(error) => {
                let network = network_failure(&error);
                plan.failed(network, now());
                state.engine.log_message(&error);
                if !network {
                    status.candidate = None;
                }
                status.state = "error";
                status.message = error;
            }
        }
        plan.save(&state);
    }
    let available = status.state == "available";
    let clear_window = status.candidate.is_none();
    updates.publish(app, status);
    let operation = std::mem::take(&mut updates.schedule.lock().unwrap().operation);
    updates.changed.notify_one();
    if clear_window && let Some(window) = app.get_webview_window("update") {
        crate::window_appearance::hide_themed(&window);
    } else if available
        && matches!(operation, Operation::Checking { manual: true })
        && let Err(error) = show_window(app, generation)
    {
        state.engine.log_message(&error);
    }
}

#[tauri::command]
pub async fn check_update(app: AppHandle, automatic: Option<bool>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let updates = app.try_state::<Updates>().ok_or("更新服务正在启动。")?;
        let automatic = automatic.unwrap_or(false);
        {
            let mut plan = updates.schedule.lock().unwrap();
            if automatic && (!plan.enabled || now() < plan.check_at) {
                return Ok(());
            }
            if !plan.begin_check(!automatic)? {
                return Ok(());
            }
        }
        let source = updates.source.lock().unwrap().clone();
        run_check(&app, source, true);
        Ok(())
    })
    .await
    .map_err(|e| format!("更新检查任务失败：{e}"))?
}

fn begin_change(updates: &Updates) -> Result<(), String> {
    let mut plan = updates.schedule.lock().unwrap();
    if plan.operation != Operation::Idle {
        return Err("请等待当前更新操作结束后再更改设置。".into());
    }
    plan.begin_check(true)?;
    Ok(())
}

#[tauri::command]
pub async fn save_update_source(
    app: AppHandle,
    url: String,
    external_url: String,
) -> Result<(String, String), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let normalized = normalize(&url).map_err(|e| format!("局域网地址：{e}"))?;
        let external = normalize(&external_url).map_err(|e| format!("外网地址：{e}"))?;
        let state = app.state::<Desktop>();
        let updates = app.state::<Updates>();
        let source = if state.isolated && state.test_root.is_none() {
            None
        } else {
            Stores::new(&normalized, &external)?
        };
        begin_change(&updates)?;
        if let Err(error) = state.engine.configure(nasdiag_tauri::engine::ConfigPatch {
            tool_store_url: Some(normalized.clone()),
            tool_store_external_url: Some(external.clone()),
            ..Default::default()
        }) {
            updates.schedule.lock().unwrap().operation = Operation::Idle;
            return Err(error);
        }
        *updates.source.lock().unwrap() = source.clone();
        {
            let mut plan = updates.schedule.lock().unwrap();
            plan.change_source(source.as_ref().map(|s| &s.primary));
            if source.is_none() {
                plan.save(&state);
            }
        }
        run_check(&app, source, false);
        Ok((normalized, external))
    })
    .await
    .map_err(|e| format!("保存更新地址失败：{e}"))?
}

#[tauri::command]
pub async fn save_beta_preference(app: AppHandle, enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Desktop>();
        let updates = app.state::<Updates>();
        begin_change(&updates)?;
        if let Err(error) = state.engine.configure(nasdiag_tauri::engine::ConfigPatch {
            receive_beta_updates: Some(enabled),
            ..Default::default()
        }) {
            updates.schedule.lock().unwrap().operation = Operation::Idle;
            return Err(error);
        }
        if !enabled {
            updates.generation.fetch_add(1, Ordering::SeqCst);
            let had_beta = updates
                .status
                .lock()
                .unwrap()
                .candidate
                .as_ref()
                .is_some_and(Manifest::is_beta);
            if had_beta && let Some(window) = app.get_webview_window("update") {
                crate::window_appearance::hide_themed(&window);
            }
        }
        let source = updates.source.lock().unwrap().clone();
        run_check(&app, source, false);
        Ok(())
    })
    .await
    .map_err(|e| format!("切换更新通道失败：{e}"))?
}

#[tauri::command]
pub fn cancel_update(app: AppHandle) {
    app.state::<Updates>().cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub async fn install_update(app: AppHandle, version: String, sha256: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Desktop>();
        let updates = app.state::<Updates>();
        let executable = std::env::current_exe().map_err(|_| "无法定位当前安装。")?;
        crate::update_apply::installation(&executable, state.test_root.as_deref())?;
        if state.isolated && state.test_root.is_none() {
            return Err("独立预览不执行安装。".into());
        }
        {
            let mut plan = updates.schedule.lock().unwrap();
            if plan.operation != Operation::Idle {
                return Err("更新操作正在运行。".into());
            }
            plan.operation = Operation::Installing;
        }
        updates.cancel.store(false, Ordering::SeqCst);
        let status = updates.status.lock().unwrap().clone();
        let candidate = status.candidate;
        let mut external = status.external;
        let result = (|| {
            let source = updates
                .source
                .lock()
                .unwrap()
                .clone()
                .ok_or("尚未配置工具商店。")?;
            let candidate = candidate.as_ref().ok_or("请先检查可用的 Tauri 更新。")?;
            let receive_beta = state.engine.configuration().receive_beta_updates;
            let current = Version::parse(build_version()).expect("构建版本");
            if candidate.version.to_string() != version || candidate.sha256 != sha256 {
                return Err("可用更新已变化，请核对版本后再安装。".into());
            }
            if !newer(&candidate.version, &current, receive_beta) {
                return Err("当前更新通道或版本不允许安装该更新。".into());
            }
            authenticate_release(candidate)?;
            let directory = tempfile::Builder::new()
                .prefix("nasdiag-update-")
                .tempdir_in(&state.data)
                .map_err(|e| format!("无法准备更新目录：{e}"))?;
            let package: PathBuf = directory.path().join(candidate.filename());
            updates.publish(
                &app,
                Status {
                    external,
                    state: "downloading",
                    message: "正在下载安装包…".into(),
                    candidate: Some(candidate.clone()),
                    bytes: 0,
                },
            );
            source.download(
                &mut external,
                candidate,
                &package,
                &updates.cancel,
                |bytes, from_external| {
                    let mut status = updates.status.lock().unwrap();
                    status.bytes = bytes;
                    let changed = status.external != from_external;
                    status.external = from_external;
                    drop(status);
                    if changed {
                        updates.refresh(&app);
                    }
                    let _ = app.emit("tauri-update-progress", bytes);
                },
            )?;
            updates.publish(
                &app,
                Status {
                    external,
                    state: "verifying",
                    message: "正在核验安装包…".into(),
                    candidate: Some(candidate.clone()),
                    bytes: candidate.size,
                },
            );
            let mut handle = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&package)
                .map_err(|_| "无法锁定已下载的安装包。")?;
            verify_installer(&mut handle, &package, candidate)?;
            updates.publish(
                &app,
                Status {
                    external,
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
            if updates.cancel.load(Ordering::SeqCst) {
                state.engine.release_update();
                return Err("已取消更新。".into());
            }
            if let Err(error) =
                crate::update_apply::handoff(&state, &executable, &package, candidate, receive_beta)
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
                    external,
                    state: "error",
                    message: error.clone(),
                    candidate,
                    bytes: 0,
                },
            );
        }
        if result.is_err() {
            updates.schedule.lock().unwrap().operation = Operation::Idle;
            updates.changed.notify_one();
        }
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
            channel: None,
            package: "1.1.1/UGREEN-NasDiag-1.1.1-Setup.exe".into(),
            size: bytes.len() as u64,
            sha256: hex::encode(Sha256::digest(bytes)),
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
        changed.package = changed.filename().to_owned();
        assert!(authenticate(&changed, &trusted).is_err());
        assert!(
            KEYS.iter()
                .all(|key| STANDARD.decode(key).unwrap().starts_with(SPKI_PREFIX))
        );
    }

    #[test]
    fn accepts_signed_neutral_installer_name_without_allowing_aliases_or_other_paths() {
        let (legacy, first) = test_key();
        let (current, second) = test_key();
        let trusted = [first.as_str(), second.as_str()];
        let mut candidate = signed(&legacy, &current, b"MZ");
        candidate.package = "1.1.1/NasDiag-1.1.1-Setup.exe".into();
        assert!(authenticate(&candidate, &trusted).is_err());

        candidate.sig = None;
        for (package, accepted) in [
            ("1.1.1/NasDiag-1.1.1-Setup.exe", true),
            ("1.1.2/NasDiag-1.1.1-Setup.exe", false),
            ("1.1.1/NasDiag-1.1.2-Setup.exe", false),
            ("1.1.1/../1.1.1/NasDiag-1.1.1-Setup.exe", false),
            ("1.1.1/Arclet-1.1.1-Setup.exe", false),
        ] {
            candidate.package = package.into();
            candidate.sig_v2 = Some(
                STANDARD.encode(
                    current
                        .sign(&SystemRandom::new(), candidate.payload().as_bytes())
                        .unwrap(),
                ),
            );
            assert_eq!(
                authenticate(&candidate, &trusted).is_ok(),
                accepted,
                "{package}"
            );
        }
    }

    #[test]
    fn beta_order_and_signed_release_notes() {
        let parse = |value| Version::parse(value).unwrap();
        let installed = parse("1.1.1-beta.2");
        assert!(!newer(&parse("1.1.0"), &installed, true));
        assert!(newer(&parse("1.1.1"), &installed, false));
        assert!(newer(&parse("1.1.1-beta.10"), &installed, true));
        assert!(!newer(&parse("1.1.1-beta.10"), &installed, false));
        assert!(!newer(&parse("1.1.1-beta.1"), &installed, true));
        assert!(!newer(&parse("1.1.1-beta.1"), &parse("1.1.1"), true));
        assert!(!newer(&parse("1.1.2-rc.1"), &parse("1.1.1"), true));
        assert!(newer(&parse("1.1.2-beta.1"), &parse("1.1.1"), true));

        let (official, official_key) = test_key();
        let (preview, preview_key) = test_key();
        let mut manifest = signed(&official, &official, b"MZ");
        manifest.version = parse("1.1.1-beta.10");
        manifest.channel = Some("beta".into());
        manifest.package = format!("{0}/NasDiag-{0}-Setup.exe", manifest.version);
        manifest.sig = None;
        manifest.sig_v2 = Some(
            STANDARD.encode(
                preview
                    .sign(&SystemRandom::new(), manifest.payload().as_bytes())
                    .unwrap(),
            ),
        );
        authenticate(&manifest, &["", &preview_key]).unwrap();
        assert!(authenticate(&manifest, &["", &official_key]).is_err());
        manifest.notes.push('。');
        assert!(authenticate(&manifest, &["", &preview_key]).is_err());
    }

    #[test]
    fn selects_opted_in_updates_and_uses_the_available_channel() {
        let (key, _) = test_key();
        let release = |version: &str| {
            let mut candidate = signed(&key, &key, b"MZ");
            candidate.version = Version::parse(version).unwrap();
            Some(candidate)
        };
        let stable = Version::parse("1.1.0").unwrap();
        let installed_beta = Version::parse("1.1.1-beta.1").unwrap();
        assert!(
            select_update(&stable, false, Ok(None), || panic!("不应请求 Beta"))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            select_update(
                &stable,
                true,
                Err("正式通道暂不可用".into()),
                || { Ok(release("1.1.1-beta.2")) }
            )
            .unwrap()
            .unwrap()
            .version,
            Version::parse("1.1.1-beta.2").unwrap()
        );
        assert_eq!(
            select_update(&stable, true, Ok(release("1.1.1")), || {
                Err("Beta 验签失败".into())
            })
            .unwrap()
            .unwrap()
            .version,
            Version::parse("1.1.1").unwrap()
        );
        assert_eq!(
            select_update(&stable, true, Ok(release("1.1.1")), || {
                Ok(release("1.2.0-beta.1"))
            })
            .unwrap()
            .unwrap()
            .version,
            Version::parse("1.2.0-beta.1").unwrap()
        );
        assert_eq!(
            select_update(&installed_beta, true, Ok(release("1.1.1")), || {
                panic!("此时已找到符合条件的正式版")
            })
            .unwrap()
            .unwrap()
            .version,
            Version::parse("1.1.1").unwrap()
        );
        assert!(
            select_update(&stable, true, Ok(None), || {
                Err("Beta 验签失败".into())
            })
            .is_err()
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

    fn reply_once(response: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/proxy", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            for line in BufReader::new(&stream).lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            stream.write_all(response.as_bytes()).unwrap();
        });
        url
    }

    #[test]
    fn only_transport_errors_switch_stores() {
        const CURRENT: &str = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
        assert!(Stores::new("", "").unwrap().is_none());
        let local = reply_once(CURRENT);
        let external = reply_once(CURRENT);
        let stores = Stores::new(&local, &external).unwrap().unwrap();
        let (candidate, remote) = stores.check(false).unwrap();
        assert!(candidate.is_none() && !remote);
        // 局域网回环服务已关闭，下次检查才能访问备用商店。
        let (candidate, remote) = stores.check(false).unwrap();
        assert!(candidate.is_none() && remote);
        let invalid = reply_once("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        let fallback = reply_once(CURRENT);
        let stores = Stores::new(&invalid, &fallback).unwrap().unwrap();
        assert!(
            stores
                .check(false)
                .unwrap_err()
                .contains("发现响应格式无效")
        );
        let only_external = Stores::new("", &fallback).unwrap().unwrap();
        assert!(only_external.check(false).unwrap().1);
    }

    #[test]
    fn interrupted_package_requires_external_rediscovery() {
        let (key, _) = test_key();
        let manifest = signed(&key, &key, b"MZ12");
        let short = reply_once("HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nMZ");
        let external = reply_once("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        let stores = Stores::new(&short, &external).unwrap().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut remote = false;
        let result = stores.download(
            &mut remote,
            &manifest,
            &dir.path().join(manifest.filename()),
            &AtomicBool::new(false),
            |_, _| {},
        );
        assert!(result.unwrap_err().contains("外网商店暂无此版本"));
        assert!(!remote && dir.path().read_dir().unwrap().next().is_none());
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
