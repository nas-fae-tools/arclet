use crate::Desktop;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use nasdiag_tauri::paths;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tauri::{
    AppHandle, Emitter, Manager, WebviewWindow,
    http::{Request, Response},
};
use tauri_plugin_dialog::DialogExt;
use zip::ZipArchive;

#[path = "theme_kit.rs"]
mod kit;

const MB: u64 = 1024 * 1024;
const BUILTINS: [&str; 8] = [
    "system",
    "warm-paper",
    "bamboo-shade",
    "iris-mist",
    "mist-blue",
    "midnight",
    "pine-ink",
    "obsidian-gold",
];
const BALLS: [&str; 2] = ["follow", "default"];
fn default_ball() -> String {
    "follow".into()
}
fn renamed_theme(theme: &str) -> &str {
    match theme {
        "softlight" => "warm-paper",
        "starry" => "mist-blue",
        "obsidian" => "midnight",
        _ => theme,
    }
}

const ICONS: [&str; 20] = [
    "window-logo",
    "settings",
    "analyze",
    "select",
    "archive",
    "archived",
    "open-report",
    "retry",
    "delete",
    "remove",
    "folder",
    "open-folder",
    "add-folder",
    "change-folder",
    "scan-folder",
    "info",
    "close",
    "search",
    "cloud",
    "more",
];
const LATEST_THEME_SCHEMA: u32 = 2;
// 旧包的 22 帧维持原约定。新版的接待、离线、提醒和更新与基础帧共用同一角色。
const EXTRA_BALL: [&str; 13] = [
    "offline-01",
    "offline-02",
    "offline-03",
    "offline-04",
    "reception-01",
    "reception-02",
    "reception-03",
    "reception-04",
    "information-01",
    "information-02",
    "information-03",
    "information-04",
    "update-ready",
];
const BALL: [&str; 22] = [
    "idle",
    "blink",
    "wink",
    "working-01",
    "working-02",
    "working-03",
    "working-04",
    "working-05",
    "working-06",
    "working-07",
    "sleeping-01",
    "sleeping-02",
    "sleeping-03",
    "sleeping-04",
    "warning-01",
    "warning-02",
    "warning-03",
    "warning-04",
    "warning-05",
    "receiving-01",
    "receiving-02",
    "receiving-03",
];
static OPERATIONS: Mutex<()> = Mutex::new(());

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct Preferences {
    theme: String,
    ball: String,
    opacity: u8,
    frost: u8,
    custom: Option<String>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            ball: default_ball(),
            opacity: 100,
            frost: 72,
            custom: None,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: u32,
    id: String,
    name: String,
    mode: String,
    colors: Colors,
    background: Option<String>,
    settings_background: Option<String>,
    #[serde(default)]
    illustrations: BTreeMap<String, String>,
    #[serde(default)]
    icons: BTreeMap<String, String>,
    floating_ball: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Colors {
    accent: String,
    background: String,
    text: Option<String>,
    muted: Option<String>,
    surface: Option<String>,
    hover: Option<String>,
    selection: Option<String>,
    group: Option<String>,
    control: Option<String>,
    border: Option<String>,
    focus: Option<String>,
    on_accent: Option<String>,
    badge: Option<String>,
    badge_text: Option<String>,
    bubble: Option<String>,
    bubble_text: Option<String>,
}

impl Manifest {
    fn ball_upgrade(&self) -> Option<Value> {
        let directory = self.floating_ball.as_deref()?;
        if self.schema_version == LATEST_THEME_SCHEMA {
            return None;
        }
        // 使用导入校验的帧名单，复制说明可直接指出旧包目录下需要补的文件。
        let files: Vec<_> = EXTRA_BALL
            .iter()
            .map(|name| format!("{directory}/{name}.png"))
            .collect();
        Some(
            json!({"schema_version":LATEST_THEME_SCHEMA, "old_frames":BALL.len(), "new_frames":BALL.len() + files.len(), "files":files}),
        )
    }

    fn members(&self) -> Result<BTreeMap<String, String>, String> {
        let color = |value: &str| {
            value.len() == 7
                && value.starts_with('#')
                && value[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
        };
        let name = |value: &str| !value.trim().is_empty() && value.chars().count() <= 128;
        if !matches!(self.schema_version, 1 | LATEST_THEME_SCHEMA)
            || !name(&self.id)
            || !name(&self.name)
            || !matches!(self.mode.as_str(), "light" | "dark")
        {
            return Err("请检查 theme.json：版本应为 1 或 2，名称和 ID 应为 1–128 个字符，mode 为 light 或 dark。".into());
        }
        let palette = json!(self.colors);
        for (field, value) in palette.as_object().unwrap() {
            if value.as_str().is_some_and(|value| !color(value)) {
                return Err(format!(
                    "colors.{field} 必须是 #RRGGBB 格式，例如 #167D74。"
                ));
            }
        }
        let mut assets = BTreeMap::new();
        if let Some(background) = &self.background {
            assets.insert("background".into(), background.clone());
        }
        if let Some(path) = &self.settings_background {
            assets.insert("settings-background".into(), path.clone());
        }
        for (key, value) in &self.icons {
            if !ICONS.contains(&key.as_str()) {
                return Err(format!("未知主题图标：{key}"));
            }
            assets.insert(format!("icon-{key}"), value.clone());
        }
        for (key, value) in &self.illustrations {
            if !matches!(key.as_str(), "empty-analysis" | "empty-monitor") {
                return Err(format!("未知主题插画：{key}"));
            }
            assets.insert(key.clone(), value.clone());
        }
        if let Some(ball) = &self.floating_ball {
            let extra = if self.schema_version == LATEST_THEME_SCHEMA {
                EXTRA_BALL.as_slice()
            } else {
                &[]
            };
            for frame in BALL.iter().chain(extra) {
                assets.insert(format!("ball-{frame}"), format!("{ball}/{frame}.png"));
            }
        }
        for member in assets.values() {
            safe_member(member)?;
        }
        Ok(assets)
    }
}

fn safe_member(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.contains('\\')
        || name.split('/').any(|part| part.is_empty() || part == ".")
    {
        return Err(format!("主题包中的路径无效：{name}"));
    }
    paths::archive_member(name).map(|_| ())
}
fn image_bytes(bytes: &[u8], png_only: bool, ball: bool) -> Result<image::DynamicImage, String> {
    use image::{ImageFormat, ImageReader};
    let format = image::guess_format(bytes).map_err(|_| "无法识别主题图片。")?;
    match format {
        ImageFormat::Png => (),
        ImageFormat::Jpeg if !png_only => (),
        _ => return Err("图片必须为允许的 PNG 或 JPEG 格式。".into()),
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = reader
        .into_dimensions()
        .map_err(|err| format!("无法读取图片尺寸：{err}"))?;
    if u64::from(width) * u64::from(height) > 64_000_000 || (ball && (width, height) != (256, 256))
    {
        return Err("图片尺寸超限，悬浮球素材须为 256×256。".into());
    }
    reader = ImageReader::with_format(Cursor::new(bytes), format);
    let decoded = reader
        .decode()
        .map_err(|err| format!("图片无法解码：{err}"))?;
    if ball {
        use image::GenericImageView;
        if [(0, 0), (255, 0), (0, 255), (255, 255)]
            .iter()
            .any(|&(x, y)| decoded.get_pixel(x, y)[3] != 0)
            || decoded.get_pixel(128, 128)[3] < 250
        {
            return Err("悬浮球素材需要透明四角和实色中心。".into());
        }
    }
    Ok(decoded)
}

fn background_key(key: &str) -> bool {
    matches!(key, "background" | "settings-background")
}

fn checked_root(app: &AppHandle) -> Result<PathBuf, String> {
    let data = &app.state::<Desktop>().data;
    paths::without_links(data)?;
    let root = data.join("themes");
    match fs::create_dir(&root) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err.to_string()),
    }
    paths::without_links(&root)?;
    Ok(root)
}

pub(super) fn import_legacy(data: &Path, legacy: &Path, config: &Value) -> Result<(), String> {
    let root = data.join("themes");
    if root.join("appearance.json").exists() {
        return Ok(());
    }
    let old_root = legacy.join("themes");
    let old_background = config["ui_background"].as_str().unwrap_or_default();
    let old_theme = renamed_theme(config["ui_theme"].as_str().unwrap_or("system"));
    let mut preference = Preferences {
        opacity: 100
            - config["ui_background_transparency"]
                .as_u64()
                .unwrap_or(80)
                .min(100) as u8,
        ..Preferences::default()
    };
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    paths::without_links(&root)?;
    let mut known = catalog(&root)?;
    let mut failures = Vec::new();
    let mut selected = None;
    if old_root.exists() {
        paths::without_links(&old_root)?;
        for entry in fs::read_dir(&old_root).map_err(|err| err.to_string())? {
            let entry = entry.map_err(|err| err.to_string())?;
            let id = entry.file_name().to_string_lossy().into_owned();
            if id.len() != 32
                || !id
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            {
                continue;
            }
            let result = (|| {
                let source = entry.path();
                let bytes = read_small(&source.join("theme.json"), 64 * 1024)?;
                let manifest: Manifest =
                    serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
                if let Some((key, _)) = known.iter().find(|(_, theme)| theme.id == manifest.id) {
                    return Ok::<_, String>(key.clone());
                }
                let staging = tempfile::tempdir_in(&root).map_err(|err| err.to_string())?;
                let mut size = bytes.len() as u64;
                fs::write(staging.path().join("theme.json"), &bytes)
                    .map_err(|err| err.to_string())?;
                for (key, member) in manifest.members()? {
                    let bytes = read_small(&source.join(&member), 128 * MB)?;
                    size += bytes.len() as u64;
                    if size > 128 * MB {
                        return Err("旧主题素材超过大小限制。".into());
                    }
                    image_bytes(&bytes, !background_key(&key), key.starts_with("ball-"))?;
                    let target = staging.path().join(member);
                    fs::create_dir_all(target.parent().unwrap()).map_err(|err| err.to_string())?;
                    fs::write(target, &bytes).map_err(|err| err.to_string())?;
                }
                let key = format!("theme-{id}");
                fs::rename(staging.path(), root.join(&key)).map_err(|err| err.to_string())?;
                known.insert(key.clone(), manifest);
                Ok(key)
            })();
            match result {
                Ok(key) if old_theme.strip_prefix("package:") == Some(&id) => selected = Some(key),
                Ok(_) => {}
                Err(error) => failures.push(error),
            }
        }
    }
    if let Some(theme) = selected {
        preference.theme = theme;
    } else if BUILTINS.contains(&old_theme) {
        preference.theme = old_theme.into();
    }
    if let Some(name) = old_background.strip_prefix("backgrounds/")
        && !name.is_empty()
        && !name.contains(['/', '\\', ':'])
        && matches!(
            Path::new(name)
                .extension()
                .and_then(|ext| ext.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("png" | "jpg" | "jpeg")
        )
    {
        let result = (|| {
            let bytes = read_small(&legacy.join(old_background), 128 * MB)?;
            image_bytes(&bytes, false, false)?;
            let mut image = tempfile::Builder::new()
                .prefix("custom-")
                .tempfile_in(&root)
                .map_err(|err| err.to_string())?;
            image.write_all(&bytes).map_err(|err| err.to_string())?;
            let (_, path) = image.keep().map_err(|err| err.to_string())?;
            preference.custom = Some(path.file_name().unwrap().to_string_lossy().into_owned());
            Ok::<_, String>(())
        })();
        if let Err(error) = result {
            failures.push(error);
        }
    }
    store(&root, &preference)?;
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!("部分旧主题或背景无法导入：{}", failures.join("；")))
    }
}

fn read_small(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    paths::without_links(path)?;
    let file = fs::File::open(path).map_err(|err| err.to_string())?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| err.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("主题文件超过大小限制。".into());
    }
    Ok(bytes)
}
fn catalog(root: &Path) -> Result<BTreeMap<String, Manifest>, String> {
    Ok(fs::read_dir(root)
        .map_err(|err| err.to_string())?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let key = entry.file_name().into_string().ok()?;
            if !key.starts_with("theme-")
                || !key
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            {
                return None;
            }
            let bytes = read_small(&entry.path().join("theme.json"), 64 * 1024).ok()?;
            let manifest: Manifest = serde_json::from_slice(&bytes).ok()?;
            manifest.members().ok()?;
            Some((key, manifest))
        })
        .collect())
}
fn prefs(root: &Path) -> Result<Preferences, String> {
    let path = root.join("appearance.json");
    match path.symlink_metadata() {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Preferences::default()),
        _ => {
            let mut preferences: Preferences =
                serde_json::from_slice(&read_small(&path, 64 * 1024)?)
                    .map_err(|err| format!("外观设置无法读取：{err}"))?;
            preferences.frost = preferences.frost.min(100);
            preferences.theme = renamed_theme(&preferences.theme).into();
            if !BALLS.contains(&preferences.ball.as_str()) {
                preferences.ball = match preferences.ball.as_str() {
                    "bamboo-shade" | "iris-mist" | "pine-ink" | "obsidian-gold" => "default".into(),
                    _ => default_ball(),
                };
            }
            Ok(preferences)
        }
    }
}
fn store(root: &Path, prefs: &Preferences) -> Result<(), String> {
    let path = root.join("appearance.json");
    if path.symlink_metadata().is_ok() {
        paths::without_links(&path)?;
    }
    let mut temp = tempfile::NamedTempFile::new_in(root).map_err(|err| err.to_string())?;
    serde_json::to_writer(temp.as_file_mut(), prefs).map_err(|err| err.to_string())?;
    temp.persist(path).map_err(|err| err.to_string())?;
    Ok(())
}

fn status(root: &Path) -> Result<Value, String> {
    let catalog = catalog(root)?;
    let mut state = prefs(root)?;
    let manifest = catalog.get(&state.theme);
    if manifest.is_none() && !BUILTINS.contains(&state.theme.as_str()) {
        state.theme = "system".into();
    }
    let assets: Vec<String> = manifest
        .map(Manifest::members)
        .transpose()?
        .unwrap_or_default()
        .into_keys()
        .collect();
    let ball_upgrade = manifest.and_then(Manifest::ball_upgrade);
    Ok(
        json!({"preferences":state, "catalog":catalog, "manifest":manifest, "assets":assets, "ball_upgrade":ball_upgrade}),
    )
}

// 导入确认只接受最近一次检查的内容。外部 ZIP 在预览后变化不会改变实际导入的文件。
struct CheckedTheme {
    manifest: Manifest,
    files: BTreeMap<String, Vec<u8>>,
    previews: BTreeMap<String, String>,
    warnings: Vec<String>,
}

impl CheckedTheme {
    fn write_to(&self, destination: &Path) -> Result<(), String> {
        for (relative, bytes) in &self.files {
            let target = destination.join(relative);
            fs::create_dir_all(target.parent().unwrap()).map_err(|err| err.to_string())?;
            fs::File::create_new(target)
                .and_then(|mut file| file.write_all(bytes))
                .map_err(|err| format!("保存主题素材 {relative} 失败：{err}"))?;
        }
        Ok(())
    }
}

// 设置窗口只有一个待确认包。编号只负责区分重开、取消及迟到的确认，不作为文件路径。
#[derive(Default)]
pub struct ThemePreview {
    pending: Mutex<Option<(String, CheckedTheme)>>,
    sequence: AtomicU64,
}

fn inspect_theme(source: &Path) -> Result<CheckedTheme, String> {
    let file = fs::File::open(source).map_err(|err| err.to_string())?;
    if file.metadata().map_err(|err| err.to_string())?.len() > 128 * MB {
        return Err("主题压缩包最多 128 MiB。".into());
    }
    let mut zip = ZipArchive::new(file).map_err(|err| format!("主题包不是有效的 ZIP：{err}"))?;
    if zip.len() > 256 {
        return Err("主题包最多包含 256 个条目。".into());
    }
    let mut count = 0u64;
    let mut entries = HashMap::new();
    for index in 0..zip.len() {
        let item = zip.by_index(index).map_err(|err| err.to_string())?;
        let file = !item.is_dir();
        let item_name = item.name().map_err(|err| err.to_string())?;
        let name = item_name.trim_end_matches('/');
        safe_member(name)?;
        let mode = item.unix_mode().unwrap_or(0) & 0o170000;
        if item.is_symlink()
            || !matches!(mode, 0 | 0o100000 | 0o040000)
            || entries
                .insert(name.to_ascii_lowercase(), (file, name.to_owned()))
                .is_some()
        {
            return Err("主题包包含链接、特殊文件或重名路径。".into());
        }
        count = count.checked_add(item.size()).ok_or("主题包体积超限。")?;
        if count > 256 * MB {
            return Err("主题包展开后最多 256 MiB。".into());
        }
    }
    for (_, name) in entries.values() {
        for parent in Path::new(name).ancestors().skip(1) {
            let key = parent
                .to_string_lossy()
                .replace('\\', "/")
                .to_ascii_lowercase();
            if entries.get(&key).is_some_and(|(file, _)| *file) {
                return Err("主题文件与文件夹重名。".into());
            }
        }
    }
    let mut bytes = Vec::new();
    zip.by_name("theme.json")
        .map_err(|_| "主题包根目录缺少 theme.json。请直接压缩 theme.json 和 assets，不要压缩外层文件夹或导入整个制作包。")?
        .take(64 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| err.to_string())?;
    if bytes.len() > 64 * 1024 {
        return Err("主题清单最多 64 KiB。".into());
    }
    let manifest: Manifest =
        serde_json::from_slice(&bytes).map_err(|err| format!("主题清单无效：{err}"))?;
    let mut files = BTreeMap::from([("theme.json".to_owned(), bytes)]);
    let mut previews = BTreeMap::new();
    let mut warnings = Vec::new();
    let mut errors = Vec::new();
    for (key, relative) in manifest.members()? {
        if !files.contains_key(&relative) {
            let Ok(mut item) = zip.by_name(&relative) else {
                errors.push(format!("缺少素材：{relative}"));
                continue;
            };
            let size = item.size();
            if item.is_dir() || size > 128 * MB {
                errors.push(format!("素材应为不超过 128 MiB 的文件：{relative}"));
                continue;
            }
            let mut data = Vec::new();
            (&mut item)
                .take(size + 1)
                .read_to_end(&mut data)
                .map_err(|err| format!("读取 {relative} 失败：{err}"))?;
            if data.len() as u64 != size {
                return Err(format!("素材大小无效：{relative}"));
            }
            files.insert(relative.clone(), data);
        }
        let ball = key.starts_with("ball-");
        let background = background_key(&key);
        let decoded = match image_bytes(&files[&relative], !background, ball) {
            Ok(image) => image,
            Err(error) => {
                errors.push(format!("{relative}：{error}"));
                continue;
            }
        };
        if !background && !ball && !decoded.color().has_alpha() {
            warnings.push(format!("{relative} 没有透明通道，建议导出透明 PNG。"));
        }
        if !ball
            || matches!(
                key.as_str(),
                "ball-idle"
                    | "ball-working-07"
                    | "ball-reception-04"
                    | "ball-offline-04"
                    | "ball-warning-05"
                    | "ball-information-04"
                    | "ball-update-ready"
            )
        {
            let mut preview = Cursor::new(Vec::new());
            let size = if background { 400 } else { 72 };
            decoded
                .thumbnail(size, size)
                .write_to(&mut preview, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            previews.insert(
                key,
                format!(
                    "data:image/png;base64,{}",
                    STANDARD.encode(preview.into_inner())
                ),
            );
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    Ok(CheckedTheme {
        manifest,
        files,
        previews,
        warnings,
    })
}

fn asset(root: &Path, key: &str) -> Result<(Vec<u8>, &'static str), String> {
    let file = if let Some(theme_key) = key.strip_prefix("preview-ball-") {
        if !theme_key.starts_with("theme-")
            || !theme_key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err("主题不存在。".into());
        }
        let catalog = catalog(root)?;
        let manifest = catalog.get(theme_key).ok_or("主题不存在。")?;
        let members = manifest.members()?;
        let member = members.get("ball-idle").ok_or("素材未登记。")?;
        root.join(theme_key).join(member)
    } else if key == "custom" {
        let state = prefs(root)?;
        let name = state
            .custom
            .filter(|name| {
                name.starts_with("custom-")
                    && name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
            .ok_or("未选择背景图片。")?;
        root.join(name)
    } else {
        let state = prefs(root)?;
        let catalog = catalog(root)?;
        let manifest = catalog.get(&state.theme).ok_or("主题不存在。")?;
        let members = manifest.members()?;
        let member = members.get(key).ok_or("素材未登记。")?;
        root.join(&state.theme).join(member)
    };
    let bytes = read_small(&file, 128 * MB)?;
    let mime = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::Jpeg) if key == "custom" || background_key(key) => "image/jpeg",
        _ => return Err("图片无效。".into()),
    };
    Ok((bytes, mime))
}
pub fn serve(app: &AppHandle, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let key = request.uri().path().trim_start_matches('/');
    let result = (|| {
        if request.method() != tauri::http::Method::GET
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err("无效请求。".into());
        }
        let _guard = OPERATIONS.lock().unwrap();
        asset(&checked_root(app)?, key)
    })();
    match result {
        Ok((bytes, mime)) => Response::builder()
            .header("Content-Type", mime)
            .header("Cache-Control", "no-store")
            .body(bytes)
            .unwrap(),
        Err(_) => Response::builder().status(404).body(Vec::new()).unwrap(),
    }
}

#[tauri::command]
pub async fn appearance_state(app: AppHandle) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = OPERATIONS.lock().unwrap();
        let result = checked_root(&app).and_then(|root| status(&root));
        result.unwrap_or_else(|error| {
            app.state::<super::Desktop>().engine.log_message(&format!("外观加载失败，已使用默认主题：{error}"));
            json!({"preferences":Preferences::default(), "catalog":{}, "manifest":null, "assets":[]})
        })
    })
    .await
    .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn appearance_change(
    window: WebviewWindow,
    action: String,
    value: Option<String>,
    opacity: Option<u8>,
    frost: Option<u8>,
    replace: Option<bool>,
) -> Result<Value, String> {
    if window.label() != "settings" {
        return Err("请从设置修改外观。".into());
    }
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let input = match action.as_str() {
            "pick-theme" | "pick-background" => {
                let picker = app.dialog().file().set_parent(&window);
                let chosen = if action == "pick-theme" {
                    picker
                        .set_title("导入主题")
                        .add_filter("主题包", &["ugtheme", "zip"])
                } else {
                    picker
                        .set_title("选择背景图片")
                        .add_filter("图片", &["png", "jpg", "jpeg"])
                };
                return Ok(json!(
                    chosen
                        .blocking_pick_file()
                        .and_then(|file| file.into_path().ok())
                ));
            }
            "preview" | "background" => {
                Some(paths::local_path(value.as_deref().ok_or("请选择文件。")?)?)
            }
            "prompt" => return Ok(json!(kit::PROMPT)),
            "kit" | "example" | "template" => return kit::export(&window, &action),
            "discard" => {
                let preview = app.state::<ThemePreview>();
                let mut pending = preview.pending.lock().unwrap();
                if pending.as_ref().is_some_and(|(token,_)| Some(token) == value.as_ref()) { pending.take(); }
                return Ok(Value::Null);
            }
            _ => None,
        };
        // 解码不占用全局外观锁，其他窗口可继续加载当前主题。
        if action == "preview" {
            let preview = app.state::<ThemePreview>();
            let mut pending = preview.pending.lock().unwrap();
            pending.take();
            let theme = inspect_theme(&input.unwrap())?;
            let token = preview.sequence.fetch_add(1, Ordering::Relaxed).to_string();
            let _guard = OPERATIONS.lock().unwrap();
            let themes = catalog(&checked_root(&app)?)?;
            let duplicate = themes.values().find(|old| old.id == theme.manifest.id).map(|old| &old.name);
            let ball_upgrade = theme.manifest.ball_upgrade();
            let result = json!({"token":token,"manifest":theme.manifest,"images":theme.previews,"warnings":theme.warnings,"duplicate":duplicate,"ball_upgrade":ball_upgrade});
            *pending = Some((token, theme));
            return Ok(result);
        }
        let checked = if action == "import" {
            let preview = app.state::<ThemePreview>();
            let mut pending = preview.pending.lock().unwrap();
            if pending.as_ref().is_none_or(|(token,_)| Some(token) != value.as_ref()) {
                return Err("预览已失效，请重新选择主题包。".into());
            }
            pending.take().map(|(_, theme)| theme)
        } else { None };
        let _guard = OPERATIONS.lock().unwrap();
        let root = checked_root(&app)?;
        let mut preference = prefs(&root)?;
        let themes = catalog(&root)?;
        match action.as_str() {
            "select" => {
                let selected = value.ok_or("请选择主题。")?;
                if !BUILTINS.contains(&selected.as_str()) && !themes.contains_key(&selected) {
                    return Err("主题已不存在。".into());
                }
                preference.theme = selected;
                store(&root, &preference)?;
            }
            "ball" => {
                let selected = value.ok_or("请选择悬浮球形象。")?;
                if !BALLS.contains(&selected.as_str()) {
                    return Err("未知悬浮球形象。".into());
                }
                preference.ball = selected;
                store(&root, &preference)?;
            }
            "frost" => {
                preference.frost = frost.filter(|n| *n <= 100).ok_or("磨砂强度超出范围。")?;
                store(&root, &preference)?;
            }
            "opacity" => {
                preference.opacity = opacity.filter(|n| *n <= 100).ok_or("透明度超出范围。")?;
                store(&root, &preference)?;
            }
            "background" => {
                let bytes = read_small(&input.unwrap(), 128 * MB)?;
                image_bytes(&bytes, false, false)?;
                let mut pending = tempfile::Builder::new()
                    .prefix("custom-")
                    .tempfile_in(&root)
                    .map_err(|err| err.to_string())?;
                pending.write_all(&bytes).map_err(|err| err.to_string())?;
                let name = pending
                    .path()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                let previous = preference.custom.replace(name);
                store(&root, &preference)?;
                pending.keep().map_err(|err| err.to_string())?;
                remove_background(&root, previous);
            }
            "restore-background" => {
                let previous = preference.custom.take();
                store(&root, &preference)?;
                remove_background(&root, previous);
            }
            "import" => {
                let checked = checked.ok_or("请重新预览主题包。")?;
                let staging = tempfile::Builder::new()
                    .prefix(".import-")
                    .tempdir_in(&root)
                    .map_err(|err| err.to_string())?;
                checked.write_to(staging.path())?;
                let existing = themes.iter().find(|(_, old)| old.id == checked.manifest.id);
                if let Some((key, old)) = existing {
                    if !replace.unwrap_or(false) {
                        return Err(format!("已有同 ID 的主题“{}”，请重新预览并确认替换。", old.name));
                    }
                    let backup = tempfile::Builder::new()
                        .prefix(".previous-")
                        .tempdir_in(&root)
                        .map_err(|err| err.to_string())?;
                    let target = root.join(key);
                    let original = backup.path().join("theme");
                    verify_tree(&target)?;
                    fs::rename(&target, &original).map_err(|err| err.to_string())?;
                    if let Err(err) = fs::rename(staging.path(), &target) {
                        if let Err(restore) = fs::rename(&original, &target) {
                            let saved = backup.keep();
                            return Err(format!(
                                "替换及恢复主题失败：{err}；{restore}。旧主题保存在 {}。",
                                saved.display()
                            ));
                        }
                        return Err(format!("无法替换主题，旧主题已恢复：{err}"));
                    }
                } else {
                    let key = staging
                        .path()
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .replace(".import-", "theme-");
                    fs::rename(staging.path(), root.join(key)).map_err(|err| err.to_string())?;
                }
            }
            "delete" => {
                let key = value
                    .filter(|key| themes.contains_key(key))
                    .ok_or("主题未登记。")?;
                let backup = tempfile::Builder::new()
                    .prefix(".previous-")
                    .tempdir_in(&root)
                    .map_err(|err| err.to_string())?;
                let target = root.join(&key);
                let original = backup.path().join("theme");
                // 删除前验证整个受管目录，避免把用户链接交给递归清理。
                verify_tree(&target)?;
                if preference.theme == key {
                    preference.theme = "system".into();
                    store(&root, &preference)?;
                }
                fs::rename(&target, &original).map_err(|err| err.to_string())?;
                backup
                    .close()
                    .map_err(|err| format!("已移除主题，部分文件未能清理：{err}"))?;
            }
            _ => return Err("未知外观操作。".into()),
        }
        let state = status(&root)?;
        let _ = app.emit("appearance-changed", &state);
        Ok(state)
    })
    .await
    .map_err(|err| err.to_string())?
}

fn remove_background(root: &Path, name: Option<String>) {
    if let Some(name) = name.filter(|name| {
        name.starts_with("custom-")
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    }) {
        let old = root.join(name);
        if paths::without_links(&old).is_ok() {
            let _ = fs::remove_file(old);
        }
    }
}

fn verify_tree(path: &Path) -> Result<(), String> {
    paths::without_links(path)?;
    if path.is_dir() {
        for entry in fs::read_dir(path).map_err(|err| err.to_string())? {
            verify_tree(&entry.map_err(|err| err.to_string())?.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::{ZipWriter, write::SimpleFileOptions};

    #[test]
    fn preview_reports_missing_frames_bad_colors_and_unsafe_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.zip");
        let check = |manifest: &Value| {
            let mut zip = ZipWriter::new(fs::File::create(&path).unwrap());
            zip.start_file("theme.json", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(manifest.to_string().as_bytes()).unwrap();
            zip.finish().unwrap();
            inspect_theme(&path)
        };
        let mut manifest = json!({"schema_version":2,"id":"sample","name":"云杉","mode":"dark","colors":{"background":"#112233","accent":"#7FEFAA"}});
        assert!(check(&manifest).unwrap().manifest.ball_upgrade().is_none());
        manifest["schema_version"] = json!(1);
        assert!(check(&manifest).unwrap().manifest.ball_upgrade().is_none());
        manifest["schema_version"] = json!(LATEST_THEME_SCHEMA);
        manifest["colors"]["text"] = json!("url(remote)");
        assert!(check(&manifest).err().unwrap().contains("colors.text"));
        manifest["colors"]["text"] = json!("#FFFFFF");
        manifest["settings_background"] = json!("../outside.png");
        assert!(check(&manifest).is_err());
        manifest["settings_background"] = json!("assets/settings.png");
        manifest["floating_ball"] = json!("assets/ball");
        let errors = check(&manifest).err().unwrap();
        for item in [
            "settings.png",
            "working-03.png",
            "reception-04.png",
            "update-ready.png",
        ] {
            assert!(errors.contains(item));
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn imports_winui_example_and_refuses_archive_path_escape() {
        let temp = tempfile::tempdir().unwrap();
        let example =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/theme-kit/full-example.ugtheme");
        let out = temp.path().join("example");
        fs::create_dir(&out).unwrap();
        let theme = inspect_theme(&example).unwrap();
        theme.write_to(&out).unwrap();
        assert!(theme.manifest.members().unwrap().contains_key("ball-idle"));
        let upgrade = theme.manifest.ball_upgrade().unwrap();
        assert_eq!(upgrade["schema_version"], 2);
        assert_eq!(upgrade["old_frames"], 22);
        assert_eq!(upgrade["new_frames"], 35);
        let files = upgrade["files"].as_array().unwrap();
        let directory = theme.manifest.floating_ball.as_deref().unwrap();
        assert_eq!(files.len(), 13);
        assert_eq!(files[0], format!("{directory}/offline-01.png"));
        assert_eq!(files[12], format!("{directory}/update-ready.png"));
        let invalid = temp.path().join("invalid.zip");
        let mut zip = ZipWriter::new(fs::File::create(&invalid).unwrap());
        zip.start_file("../theme.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"{}").unwrap();
        zip.finish().unwrap();
        assert!(inspect_theme(&invalid).is_err());
        assert!(!temp.path().join("theme.json").exists());
    }

    #[test]
    fn frost_defaults_for_old_preferences_and_round_trips() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::write(root.join("appearance.json"), br#"{"opacity":41}"#).unwrap();
        let mut saved = prefs(root).unwrap();
        assert_eq!(saved.frost, 72);
        for level in [0, 35, 100] {
            saved.frost = level;
            store(root, &saved).unwrap();
            let restored = prefs(root).unwrap();
            assert_eq!(restored.frost, level);
            assert_eq!(restored.opacity, 41);
        }
    }

    #[test]
    fn supports_all_eight_builtins_and_inactive_preview_ball() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for id in BUILTINS {
            store(
                root,
                &Preferences {
                    theme: id.into(),
                    ball: default_ball(),
                    ..Preferences::default()
                },
            )
            .unwrap();
            let current = status(root).unwrap();
            assert_eq!(current["preferences"]["theme"], id);
            assert_eq!(current["preferences"]["ball"], "follow");
        }
        for ball in BALLS {
            store(
                root,
                &Preferences {
                    theme: "system".into(),
                    ball: ball.into(),
                    ..Preferences::default()
                },
            )
            .unwrap();
            assert_eq!(status(root).unwrap()["preferences"]["ball"], ball);
        }
        for ball in ["bamboo-shade", "iris-mist", "pine-ink", "obsidian-gold"] {
            store(
                root,
                &Preferences {
                    theme: ball.into(),
                    ball: ball.into(),
                    ..Preferences::default()
                },
            )
            .unwrap();
            let restored = status(root).unwrap();
            assert_eq!(restored["preferences"]["theme"], ball);
            assert_eq!(restored["preferences"]["ball"], "default");
        }
        store(
            root,
            &Preferences {
                theme: "unknown-theme".into(),
                ball: "unknown-ball".into(),
                ..Preferences::default()
            },
        )
        .unwrap();
        let fallback = status(root).unwrap();
        assert_eq!(fallback["preferences"]["theme"], "system");
        assert_eq!(fallback["preferences"]["ball"], "follow");

        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/theme-kit/tide.ugtheme");
        let checked = inspect_theme(&example).unwrap();
        let installed = root.join("theme-previewtest");
        fs::create_dir(&installed).unwrap();
        checked.write_to(&installed).unwrap();
        let (bytes, mime) = asset(root, "preview-ball-theme-previewtest").unwrap();
        assert_eq!(mime, "image/png");
        assert!(image_bytes(&bytes, true, true).is_ok());
        assert!(asset(root, "preview-ball-invalid").is_err());
        assert!(asset(root, "preview-ball-theme-missing").is_err());
    }
}
