//! 制作包仅由随程序编译的公开示例和合成参考图组成，不读取本地任务、账号或主题。
use super::*;
use zip::{ZipWriter, write::SimpleFileOptions};

pub(super) const PROMPT: &str = include_str!("../assets/theme-kit/prompt.txt");
const EXAMPLE: &[u8] = include_bytes!("../assets/theme-kit/tide.ugtheme");
const TEMPLATE: &[u8] = include_bytes!("../assets/theme-kit/template.zip");
const BALL_GUIDE_NAME: &str = "08-悬浮球全状态制作表.md";
const BALL_GUIDE: &[u8] = include_bytes!("../assets/theme-kit/ball-states.md");

fn write_kit(file: &mut fs::File) -> Result<(), Box<dyn std::error::Error>> {
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default();
    let docs: [(&str, &[u8]); 10] = [
        (
            "00-使用说明.html",
            include_bytes!("../assets/theme-kit/guide.html"),
        ),
        ("01-发给AI的提示词.txt", PROMPT.as_bytes()),
        (
            "02-主题制作规范.md",
            include_bytes!("../assets/theme-kit/spec.md"),
        ),
        (
            "03-素材生成提示词.txt",
            include_bytes!("../assets/theme-kit/asset-prompts.txt"),
        ),
        (
            "04-主题配置说明.md",
            include_bytes!("../assets/theme-kit/colors.md"),
        ),
        (
            "05-主窗口参考图.png",
            include_bytes!("../assets/theme-kit/main.png"),
        ),
        (
            "06-设置窗口参考图.png",
            include_bytes!("../assets/theme-kit/settings.png"),
        ),
        (
            "07-悬浮球状态参考图.png",
            include_bytes!("../assets/theme-kit/ball.png"),
        ),
        (BALL_GUIDE_NAME, BALL_GUIDE),
        ("潮汐微光.ugtheme", EXAMPLE),
    ];
    for (name, bytes) in docs {
        zip.start_file(name, options)?;
        zip.write_all(bytes)?;
    }
    for (directory, bytes) in [("基础主题模板", TEMPLATE), ("完整主题示例", EXAMPLE)] {
        let mut source = ZipArchive::new(Cursor::new(bytes))?;
        for index in 0..source.len() {
            let mut entry = source.by_index(index)?;
            if entry.is_dir() {
                continue;
            }
            zip.start_file(format!("{directory}/{}", entry.name()?), options)?;
            std::io::copy(&mut entry, &mut zip)?;
        }
    }
    zip.start_file(format!("基础主题模板/{BALL_GUIDE_NAME}"), options)?;
    zip.write_all(BALL_GUIDE)?;
    zip.finish()?;
    Ok(())
}

fn save(target: &Path, action: &str) -> Result<(), String> {
    let parent = target.parent().ok_or("请选择本地目录。")?;
    paths::local_path(&parent.to_string_lossy())?;
    if target.symlink_metadata().is_ok() {
        paths::without_links(target)?;
    }
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    match action {
        "kit" => write_kit(temp.as_file_mut()).map_err(|e| format!("主题制作包生成失败：{e}"))?,
        "example" => temp.write_all(EXAMPLE).map_err(|e| e.to_string())?,
        "template" => {
            temp.write_all(TEMPLATE).map_err(|e| e.to_string())?;
            let mut zip = ZipWriter::new_append(temp.as_file_mut()).map_err(|e| e.to_string())?;
            zip.start_file(BALL_GUIDE_NAME, SimpleFileOptions::default())
                .map_err(|e| e.to_string())?;
            zip.write_all(BALL_GUIDE).map_err(|e| e.to_string())?;
            zip.finish().map_err(|e| e.to_string())?;
        }
        _ => return Err("未知主题资料。".into()),
    }
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(target)
        .map_err(|e| format!("主题资料保存失败，请检查目录权限：{e}"))?;
    Ok(())
}

pub(super) fn export(window: &WebviewWindow, action: &str) -> Result<Value, String> {
    let (title, name, ext) = match action {
        "kit" => ("保存 AI 主题制作包", "NAS诊断助手-AI主题制作包.zip", "zip"),
        "example" => ("保存完整示例主题", "潮汐微光.ugtheme", "ugtheme"),
        _ => ("保存基础主题模板", "NASDiag-主题模板.zip", "zip"),
    };
    let Some(file) = window
        .app_handle()
        .dialog()
        .file()
        .set_parent(window)
        .set_title(title)
        .set_file_name(name)
        .add_filter(title, &[ext])
        .blocking_save_file()
    else {
        return Ok(json!(false));
    };
    save(&file.into_path().map_err(|e| e.to_string())?, action)?;
    Ok(json!(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exported_kit_contains_installable_example_and_references() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("kit.zip");
        save(&output, "kit").unwrap();
        assert!(inspect_theme(&output).is_err());
        let mut kit = ZipArchive::new(fs::File::open(output).unwrap()).unwrap();
        for name in [
            "05-主窗口参考图.png",
            "06-设置窗口参考图.png",
            "07-悬浮球状态参考图.png",
        ] {
            let mut data = Vec::new();
            kit.by_name(name).unwrap().read_to_end(&mut data).unwrap();
            image_bytes(&data, true, false).unwrap();
        }
        let source = dir.path().join("theme.ugtheme");
        save(&source, "example").unwrap();
        let theme = inspect_theme(&source).unwrap();
        assert_eq!(theme.manifest.icons.len(), ICONS.len());
        assert_eq!(
            theme
                .manifest
                .members()
                .unwrap()
                .keys()
                .filter(|k| k.starts_with("ball-"))
                .count(),
            35
        );
        assert!(theme.warnings.is_empty());
        assert!(theme.manifest.ball_upgrade().is_none());
        for (name, bytes) in &theme.files {
            let mut actual = Vec::new();
            kit.by_name(&format!("完整主题示例/{name}"))
                .unwrap()
                .read_to_end(&mut actual)
                .unwrap();
            assert_eq!(&actual, bytes);
        }
        // 确认导入使用检查过的快照，不再读被替换的文件。
        fs::write(&source, b"changed").unwrap();
        theme
            .write_to(dir.path().join("theme-checked").as_path())
            .unwrap();
        assert!(catalog(dir.path()).unwrap().contains_key("theme-checked"));
        assert!(kit.by_name("基础主题模板/theme.json").is_ok());
        for name in [
            BALL_GUIDE_NAME.to_owned(),
            format!("基础主题模板/{BALL_GUIDE_NAME}"),
        ] {
            let mut contents = Vec::new();
            kit.by_name(&name)
                .unwrap()
                .read_to_end(&mut contents)
                .unwrap();
            assert_eq!(contents, BALL_GUIDE);
        }
        save(&source, "template").unwrap();
        assert_eq!(inspect_theme(&source).unwrap().manifest.schema_version, 2);
        let mut template = ZipArchive::new(fs::File::open(&source).unwrap()).unwrap();
        let mut contents = Vec::new();
        template
            .by_name(BALL_GUIDE_NAME)
            .unwrap()
            .read_to_end(&mut contents)
            .unwrap();
        assert_eq!(contents, BALL_GUIDE);
    }
}
