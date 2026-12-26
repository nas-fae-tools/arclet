use super::*;
use rust_xlsxwriter::{Format, Workbook, Worksheet, XlsxError};

#[derive(Default)]
pub(super) struct ExportNames {
    second: i64,
    counts: HashMap<String, usize>,
}
impl ExportNames {
    pub(super) fn next(&mut self, model: Option<&str>, now: time::OffsetDateTime) -> String {
        if self.second != now.unix_timestamp() {
            self.counts.clear();
            self.second = now.unix_timestamp();
        }
        let model: String = model
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c))
            .take(64)
            .collect();
        let mut name = String::from("相册备份核对");
        let model = model.trim_matches([' ', '.']);
        if !model.is_empty() {
            name.push('_');
            name.push_str(model);
        }
        let number = self.counts.entry(name.clone()).or_default();
        *number += 1;
        name.push_str(&format!(
            "_{:04}{:02}{:02}_{:02}{:02}{:02}",
            now.year(),
            now.month() as u8,
            now.day(),
            now.hour(),
            now.minute(),
            now.second()
        ));
        if *number > 1 {
            name.push_str(&format!("_{number}"));
        }
        format!("{name}.xlsx")
    }
}

fn xerr(e: XlsxError) -> String {
    format!("生成 Excel 失败，请检查磁盘空间和数据范围：{e}")
}
struct Sheet<'a> {
    sheet: &'a mut Worksheet,
    row: u32,
    columns: u16,
    cancel: &'a AtomicBool,
    numeric: Vec<bool>,
    success: Format,
    warning: Format,
    failure: Format,
}
impl<'a> Sheet<'a> {
    fn new(
        book: &'a mut Workbook,
        name: &str,
        headers: &[&str],
        cancel: &'a AtomicBool,
    ) -> Result<Self, String> {
        let sheet = book.add_worksheet_with_streaming().map_err(xerr)?;
        sheet.set_name(name).map_err(xerr)?;
        // 流式写入首行时就固定了工作表布局，列宽和冻结窗格必须先全部设置完。
        sheet.set_freeze_panes(1, 1).map_err(xerr)?;
        let header = Format::new()
            .set_bold()
            .set_background_color(0x285784)
            .set_font_color(0xFFFFFF);
        for (i, &label) in headers.iter().enumerate() {
            let col = i as u16;
            let width = if label.contains("路径")
                || label.contains("目录")
                || label.contains("证据")
                || label.contains("来源")
                || label == "内容"
            {
                52
            } else if i == 0 || label.contains("时间") || label.contains("说明") {
                32
            } else {
                18
            };
            sheet.set_column_width(col, width).map_err(xerr)?;
        }
        for (i, &label) in headers.iter().enumerate() {
            sheet
                .write_string_with_format(0, i as u16, label, &header)
                .map_err(xerr)?;
        }
        Ok(Self {
            sheet,
            row: 1,
            columns: headers.len() as u16,
            cancel,
            numeric: headers
                .iter()
                .map(|h| {
                    matches!(
                        *h,
                        "项目数"
                            | "已上传"
                            | "仅跳过"
                            | "未确认"
                            | "需核查"
                            | "目标外跳过"
                            | "曾被跳过"
                            | "后续移除"
                            | "图片"
                            | "视频"
                            | "动态照片"
                            | "根内跨目录跳过"
                            | "不同主路径数"
                            | "行数"
                            | "批次"
                            | "大小（字节）"
                    )
                })
                .collect(),
            success: Format::new().set_background_color(0xD9F3EA),
            warning: Format::new().set_background_color(0xFFEAB6),
            failure: Format::new().set_background_color(0xFDE2DE),
        })
    }
    fn write(&mut self, cells: &[String]) -> Result<(), String> {
        check_cancel(self.cancel)?;
        if self.row >= 1048576 {
            return Err("超出 Excel 行数限制，请按日期分段导出。".into());
        }
        for (i, value) in cells.iter().enumerate() {
            let col = i as u16;
            if self.numeric[i]
                && let Ok(n) = value.parse::<u64>()
            {
                self.sheet
                    .write_number(self.row, col, n as f64)
                    .map_err(xerr)?;
                continue;
            }
            // 路径、文件名和长 ID 一律作为文本，禁用自动公式和超链接识别。
            let shortened;
            let value = if value.len() > 32760 && value.chars().count() > 32760 {
                shortened = value.chars().take(32750).collect::<String>() + "…（已截断）";
                &shortened
            } else {
                value
            };
            let color = match value.as_str() {
                "已上传" | "重试成功" | "先跳过后上传" | "上传后又命中" => {
                    Some(&self.success)
                }
                "已备份跳过" | "其他目录" | "根内不同子目录" | "异名" => {
                    Some(&self.warning)
                }
                "上传后移除" | "补传失败" | "上传或查重失败" | "未见最终结果" => {
                    Some(&self.failure)
                }
                _ => None,
            };
            if let Some(format) = color {
                self.sheet
                    .write_string_with_format(self.row, col, value, format)
                    .map_err(xerr)?;
            } else {
                self.sheet
                    .write_string(self.row, col, value)
                    .map_err(xerr)?;
            }
        }
        self.row += 1;
        Ok(())
    }
    fn finish(self) -> Result<(), String> {
        if self.row > 1 {
            self.sheet
                .autofilter(0, 0, self.row - 1, self.columns - 1)
                .map_err(xerr)?;
        }
        Ok(())
    }
}
pub(super) fn export(
    a: &Audit,
    r: &Report,
    path: &Path,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("xlsx"))
    {
        return Err("请使用 .xlsx 扩展名。".into());
    }
    let _pins = file_operations::pin_parents(path)?;
    if path.exists() {
        return Err("文件已存在，请使用新文件名导出。".into());
    }
    check_cancel(cancel)?;
    let temp =
        tempfile::NamedTempFile::new_in(path.parent().ok_or("请选择导出目录。")?).map_err(error)?;
    let mut book = Workbook::new();
    // 只写目标目录内这一份临时文件。所有工作表和 ZIP 尾部写完后才允许发布。
    book.save_to_writer_start(temp.as_file().try_clone().map_err(error)?)
        .map_err(xerr)?;
    let mut sheet = Sheet::new(&mut book, "核对汇总", &["项目", "内容"], cancel)?;
    sheet.write(&["设备".into(), r.label.clone()])?;
    sheet.write(&["日志覆盖".into(), r.coverage.clone()])?;
    for (label, n) in [
        "处理项目",
        "已上传",
        "仅跳过",
        "未确认",
        "需核查",
        "目标外跳过",
        "曾被跳过",
        "后续移除",
    ]
    .iter()
    .zip(r.counts)
    {
        sheet.write(&[label.to_string(), n.to_string()])?
    }
    for note in &r.notes {
        sheet.write(&["判定依据".into(), note.clone()])?
    }
    sheet.finish()?;
    for table in &r.tables {
        if table.rows.is_empty() {
            continue;
        }
        let mut sheet = Sheet::new(&mut book, table.name, &table.headers, cancel)?;
        for row in &table.rows {
            sheet.write(row)?
        }
        sheet.finish()?;
    }
    if !r.rows.is_empty() {
        for (name, tab) in [
            ("文件清单", 0),
            ("已备份跳过", 2),
            ("已上传", 1),
            ("需核查", 4),
        ] {
            let mut sheet = Sheet::new(
                &mut book,
                name,
                &[
                    "手机文件名",
                    "结论",
                    "类型",
                    "曾被跳过",
                    "目标范围",
                    "手机目录",
                    "NAS 所在目录",
                    "目录对照",
                    "手机来源路径或资源标识",
                    "NAS 实际路径",
                    "本次目标根目录",
                    "核查说明",
                    "处理时间",
                    "NAS 文件名",
                    "名称对照",
                    "跳过时命中路径",
                    "首次命中时间",
                    "最后上传时间",
                    "移除记录",
                    "手机配套视频",
                    "NAS 配套视频路径",
                    "图片 ID",
                    "大小（字节）",
                    "内容哈希",
                    "上传证据",
                    "跳过证据",
                    "失败或未完成证据",
                    "移除证据",
                    "NAS 路径月份",
                    "已上传",
                    "仅跳过",
                    "未确认",
                    "需核查",
                    "处理月份",
                ],
                cancel,
            )?;
            for row in &r.rows {
                check_cancel(cancel)?;
                if !row.matches(tab) {
                    continue;
                }
                let mut up = vec![];
                let mut skip = vec![];
                let mut other = vec![];
                let mut first = String::new();
                let mut last = String::new();
                for &i in &row.events {
                    let e = &a.devices[&r.device][i];
                    let reference = a.reference(&e.at);
                    match e.outcome {
                        Outcome::Uploaded => {
                            up.push(reference);
                            last = e.at.time.clone()
                        }
                        Outcome::Skipped => {
                            if skip.is_empty() {
                                first = e.at.time.clone()
                            }
                            skip.push(reference)
                        }
                        _ => other.push(reference),
                    }
                }
                let cmp = if row.dst.is_empty() {
                    ""
                } else if leaf(&row.dst) == row.name {
                    "同名"
                } else {
                    "异名"
                };
                let mut cells = vec![
                    row.name.clone(),
                    row.status.into(),
                    row.kind.into(),
                    if row.skipped { "是" } else { "否" }.into(),
                    row.scope.into(),
                    row.source_dir().into(),
                    parent(&row.dst).into(),
                    row.compare.into(),
                    row.src.clone(),
                    row.dst.clone(),
                    row.root.clone(),
                    row.flags.join("；"),
                    row.time.clone(),
                    leaf(&row.dst).into(),
                    cmp.into(),
                    row.history.join("\n"),
                    first,
                    last,
                    row.removed
                        .as_ref()
                        .map(|v| v.time.clone())
                        .unwrap_or_default(),
                    row.pair.clone(),
                    row.video.clone(),
                    row.id.clone(),
                    row.size.to_string(),
                    row.digest.clone(),
                    up.join("\n"),
                    skip.join("\n"),
                    other.join("\n"),
                    row.removed
                        .as_ref()
                        .map(|v| a.reference(v))
                        .unwrap_or_default(),
                    row.archive_month.clone(),
                ];
                cells.extend((1..=4).map(|i| usize::from(row.matches(i)).to_string()));
                cells.push(row.time.get(..7).unwrap_or_default().into());
                sheet.write(&cells)?
            }
            sheet.finish()?;
        }
        let mut sheet = Sheet::new(
            &mut book,
            "路径明细",
            &[
                "手机文件名",
                "路径类型",
                "结论",
                "手机来源",
                "NAS 目录",
                "NAS 完整路径",
                "目标目录",
            ],
            cancel,
        )?;
        for row in &r.rows {
            for (tag, dst) in [("主文件", &row.dst), ("配套视频", &row.video)]
                .into_iter()
                .chain(
                    row.history
                        .iter()
                        .filter(|p| *p != &row.dst)
                        .map(|p| ("历史命中", p)),
                )
            {
                if !dst.is_empty() {
                    sheet.write(&[
                        row.name.clone(),
                        tag.into(),
                        row.status.into(),
                        row.src.clone(),
                        parent(dst).into(),
                        dst.clone(),
                        row.root.clone(),
                    ])?
                }
            }
        }
        sheet.finish()?;
    }
    check_cancel(cancel)?;
    book.save_to_writer_finish().map_err(xerr)?;
    drop(book);
    check_cancel(cancel)?;
    temp.persist_noclobber(path)
        .map_err(|e| format!("无法保存报表，请换用可写目录或新文件名：{}", e.error))?;
    Ok(())
}
