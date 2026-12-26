//! 任务只存报告中标红的四项原始值。空列表和缺少快照分开记录，避免误报历史设备已恢复。
use super::{Engine, Task, file_operations};
use crate::{
    parser_regex,
    structured::{Cell, Disk, DiskInfo, disk_label},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Read,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

#[derive(Default, Clone, Serialize, Deserialize)]
pub(crate) struct Summary {
    complete: bool,
    disks: Vec<Alert>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Alert {
    index: usize,
    slot: String,
    label: String,
    device: String,
    model: String,
    serial: String,
    values: BTreeMap<u16, String>,
}
impl Summary {
    pub(crate) fn from_disks(disks: &[Disk]) -> Self {
        let mut summary = Self::default();
        for (index, disk) in disks.iter().filter(|d| !d.nvme).enumerate() {
            summary.add(index, &disk.info, &disk.smart);
        }
        summary
    }
    fn add(&mut self, index: usize, info: &DiskInfo, cells: &[Cell]) {
        let complete = cells.len() == 4
            && cells.iter().all(|cell| {
                cell.text
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<f64>().ok())
                    .is_some_and(f64::is_finite)
            });
        self.complete = complete && (index == 0 || self.complete);
        let values: BTreeMap<_, _> = [5, 197, 198, 199]
            .into_iter()
            .zip(cells)
            .filter(|(_, cell)| cell.bad)
            .map(|(id, cell)| (id, cell.text.clone()))
            .collect();
        if !values.is_empty() {
            self.disks.push(Alert {
                index,
                slot: info.slot.clone(),
                label: disk_label(&info.label),
                device: info.dev_name.clone(),
                model: info.model.clone(),
                serial: info.serial.clone(),
                values,
            });
        }
    }
}
fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}
// 历史任务仅识别本程序的磁盘表，使用当时的标红结果，不拿当前目录里可能已更新的 sysinfo 替代。
fn historical_table(html: &str) -> Option<Summary> {
    let (_, section) = html.split_once(r#"id="disksec""#)?;
    let (table, _) = section.split_once("</section>").or_else(|| {
        // 旧版单表可在表尾结束。新版章节不完整时不能恢复部分硬盘。
        if section.contains(r#"class="storage-group""#) {
            None
        } else {
            section.split_once("</table>")
        }
    })?;
    let mut summary = Summary::default();
    // 新版按存储池分表，页面顺序可能不同于 sysinfo。定位沿用行 ID 中的原始序号。
    let mut rows = Vec::new();
    for row in table.split(r#"<tr id="disk-hdd-"#).skip(1) {
        let (index, row) = row.split_once('"')?;
        rows.push((index.parse::<usize>().ok()?, row.split_once("</tr>")?.0));
    }
    rows.sort_by_key(|(index, _)| *index);
    for (index, row) in rows {
        let (slot, row) = row.split_once(r#"<span hidden id="dkH"#)?;
        let (_, row) = row.split_once('>')?;
        let (raw, cells) = row.split_once("</span>")?;
        let info =
            serde_json::from_str(&format!("{{{}}}", unescape(raw).trim_end_matches(','))).ok()?;
        let mut info: DiskInfo = info;
        // 合并盘位列后，显示文本可能是硬盘名或槽位。按独立属性恢复硬盘名，旧报告沿用原列。
        info.label = if let Some((_, label)) = slot.split_once(r#"data-label=""#) {
            unescape(label.split_once('"')?.0)
        } else {
            unescape(cells.split("<td>").nth(5)?.split_once("</td>")?.0)
        };
        let metrics: Vec<_> = parser_regex!(r#"<span class="(bad|okraw)">([^<]*)</span>"#)
            .captures_iter(cells)
            .map(|c| Cell {
                bad: &c[1] == "bad",
                text: unescape(&c[2]),
            })
            .collect();
        if metrics.len() != 4 {
            return None;
        }
        summary.add(index, &info, &metrics);
    }
    Some(summary)
}
#[test]
fn historical_table_reads_legacy_disk_label_column() {
    let html = r#"<section id="disksec"><table><tr id="disk-hdd-0"><td><b>ata2</b><span hidden id="dkH0">&quot;slot&quot;:&quot;ata2&quot;,</span></td>
        <td>/dev/sdb</td><td>model</td><td>sn</td><td>1 TB</td><td>硬盘2</td><td>存储池1</td>
        <td><span class="bad">5</span></td><td><span class="okraw">0</span></td>
        <td><span class="okraw">0</span></td><td><span class="okraw">0</span></td></tr></table></section>"#;
    let summary = historical_table(html).unwrap();
    assert_eq!(summary.disks[0].label, "硬盘2");
    assert_eq!(summary.disks[0].values[&5], "5");
}
fn historical(task: &Task, stopping: &AtomicBool) -> Option<Summary> {
    let expected = task
        .report_info
        .as_ref()
        .or(task.legacy_report_info.as_ref())?;
    let path = Engine::checked_result_with_info(task, true, Some(expected)).ok()?;
    let _pins = file_operations::pin_parents(&path).ok()?;
    let file = file_operations::open(&path, false, FILE_SHARE_READ).ok()?;
    if file_operations::identity(&file).ok()?.report_info().ok()? != *expected {
        return None;
    }
    // 新版一个章节有多张表，读到章节末尾再恢复，避免把第一张表误判成完整快照。
    let mut bytes = Vec::new();
    let mut reader = file.take(8 * 1024 * 1024);
    let mut chunk = [0; 32768];
    let mut start = None;
    loop {
        if stopping.load(Ordering::Relaxed) {
            return None;
        }
        let n = reader.read(&mut chunk).ok()?;
        if n == 0 {
            if let Some(from) = start {
                return historical_table(&String::from_utf8_lossy(&bytes[from..]));
            }
            return Some(Summary::default());
        }
        let offset = bytes.len().saturating_sub(32);
        bytes.extend_from_slice(&chunk[..n]);
        if start.is_none() {
            start = bytes[offset..]
                .windows(12)
                .position(|w| w == b"id=\"disksec\"")
                .map(|i| offset + i);
        }
        if let Some(from) = start
            && bytes[from.max(offset)..]
                .windows(10)
                .any(|w| w == b"</section>")
        {
            return historical_table(&String::from_utf8_lossy(&bytes[from..]));
        }
    }
}
impl Engine {
    pub fn restore_smart(&self, ids: &[String]) -> Result<(), String> {
        let _job = self.read_job()?;
        let pending: Vec<_> = self
            .lock_state()
            .tasks
            .iter()
            .filter(|t| {
                t.smart.is_none()
                    && !t.report.is_empty()
                    && t.state == "succeeded"
                    && ids.contains(&t.id)
            })
            .cloned()
            .collect();
        if pending.is_empty() {
            return Ok(());
        }
        let found = self.history_read("历史硬盘信息核验", move |stopping| {
            let mut found = Vec::new();
            for task in pending {
                if stopping.load(Ordering::Relaxed) {
                    break;
                }
                if let Some(summary) = historical(&task, stopping) {
                    found.push((task, Arc::new(summary)));
                }
            }
            found
        });
        if found.is_empty() || self.stopping.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut state = self.lock_state();
        for (old, summary) in found {
            if let Some(task) = state.tasks.iter_mut().find(|t| {
                t.id == old.id
                    && t.smart.is_none()
                    && t.state == "succeeded"
                    && t.report == old.report
                    && t.report_info == old.report_info
                    && t.legacy_report_info == old.legacy_report_info
            }) {
                task.smart = Some(summary);
                self.emit_task(task);
            }
        }
        self.persist(&mut state)
    }
    pub fn smart_anchor(
        &self,
        id: &str,
        info: &crate::paths::ReportInfo,
    ) -> Result<String, String> {
        let state = self.lock_state();
        let disk = state
            .tasks
            .iter()
            .find(|t| {
                t.id == id && t.report_info.as_ref().or(t.legacy_report_info.as_ref()) == Some(info)
            })
            .and_then(|t| t.smart.as_ref())
            .and_then(|s| s.disks.first())
            .ok_or("报告已更新，请重新查看 SMART 提醒。")?;
        Ok(format!("disk-hdd-{}", disk.index))
    }
}
