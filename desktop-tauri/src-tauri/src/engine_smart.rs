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
    let (table, _) = section.split_once("</table>")?;
    let mut summary = Summary::default();
    for (index, row) in table.split(r#"<tr id="disk-hdd-"#).skip(1).enumerate() {
        let (_, row) = row.split_once("</b><span hidden id=\"dkH")?;
        let (_, row) = row.split_once('>')?;
        let (raw, cells) = row.split_once("</span>")?;
        let info =
            serde_json::from_str(&format!("{{{}}}", unescape(raw).trim_end_matches(','))).ok()?;
        let mut info: DiskInfo = info;
        let cols: Vec<_> = cells.split("<td>").collect();
        info.label = unescape(cols.get(5)?.split_once("</td>")?.0);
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
    // 磁盘表在报告前部，读到表尾就停，避免加载后面的整份日志证据。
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
                .windows(8)
                .any(|w| w == b"</table>")
        {
            return historical_table(&String::from_utf8_lossy(&bytes[from..]));
        }
    }
}
impl Engine {
    pub fn restore_smart(&self, ids: &[String]) -> Result<(), String> {
        let _job = self.read_job()?;
        let pending: Vec<_> = self
            .state
            .lock()
            .unwrap()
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
        let mut state = self.state.lock().unwrap();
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
        self.persist(&state)
    }
    pub fn smart_anchor(
        &self,
        id: &str,
        info: &crate::paths::ReportInfo,
    ) -> Result<String, String> {
        let state = self.state.lock().unwrap();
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
