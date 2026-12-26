//! 只使用明确的 UPS 探测结果、NUT 快照和有时间的供电事件。普通 USB 枚举不代表 UPS 连接。
use crate::structured::{self, Logs};
use std::{collections::BTreeMap, path::Path};

#[derive(Default)]
pub(crate) struct Ups {
    pub fields: Vec<(&'static str, String)>,
    pub status: Vec<&'static str>,
    pub source: String,
    pub usb: Option<Event>,
    pub events: BTreeMap<(i128, &'static str, String), Event>,
}
pub(crate) struct Event {
    pub time: String,
    pub label: &'static str,
    pub source: String,
}
impl Ups {
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, v)| v.as_str())
    }
    pub fn warning(&self) -> bool {
        self.usb
            .as_ref()
            .is_some_and(|e| e.label == "USB UPS 已断开")
            || self.status.iter().any(|s| {
                matches!(
                    *s,
                    "电池供电"
                        | "电量低"
                        | "需更换电池"
                        | "过载"
                        | "离线"
                        | "强制关机"
                        | "通信中断"
                )
            })
            || self
                .events
                .values()
                .any(|e| !matches!(e.label, "恢复市电" | "通信恢复"))
    }
    pub(super) fn event(&mut self, line: &str, source: impl FnOnce() -> String) {
        let label = if line.contains("Executing automatic power-fail shutdown") {
            "UPS 保护关机"
        } else if line.contains("ups/ups.go") && line.contains("unexpected end of JSON input") {
            "UPS 配置加载失败"
        } else if line.contains("upsmon") {
            let lower = line.to_ascii_lowercase();
            if lower.contains("battery is low") {
                "电量低"
            } else if lower.contains("on battery") {
                "电池供电"
            } else if lower.contains("on line power") {
                "恢复市电"
            } else if lower.contains("communications with ups") && lower.contains("lost") {
                "通信中断"
            } else if lower.contains("communications with ups") && lower.contains("established") {
                "通信恢复"
            } else {
                return;
            }
        } else {
            return;
        };
        let time = structured::timestamp(line);
        let at = structured::time_key(&time);
        if at <= 0 {
            return;
        }
        let message = line
            .split_once("upsmon")
            .map_or(label, |(_, message)| message);
        self.events
            .entry((at, label, message.to_owned()))
            .or_insert_with(|| Event {
                time,
                label,
                source: source(),
            });
    }
    fn observe_usb(&mut self, line: &str, source: impl FnOnce() -> String) {
        if line.contains("not usb ups") {
            return;
        }
        let label = if line.contains("no usb ups insert") {
            "未检测到 USB UPS"
        } else if line.contains("usb ups inserted") || line.contains("USB UPS connected") {
            "已检测到 USB UPS"
        } else if line.contains("USB UPS disconnected") {
            "USB UPS 已断开"
        } else {
            return;
        };
        let time = structured::timestamp(line);
        let at = structured::time_key(&time);
        if at > 0
            && self
                .usb
                .as_ref()
                .is_none_or(|old| structured::time_key(&old.time) < at)
        {
            self.usb = Some(Event {
                time,
                label,
                source: source(),
            });
        }
    }
    fn snapshot(&mut self, text: &str, source: String) {
        let mut fields = BTreeMap::new();
        for (key, value) in text.lines().filter_map(|s| s.split_once(':')) {
            let value = value.trim();
            if !value.is_empty()
                && fields
                    .insert(key.trim(), value)
                    .is_some_and(|old| old != value)
            {
                return;
            }
        }
        if let Some(status) = fields.get("ups.status") {
            for code in status.split_ascii_whitespace() {
                let label = match code {
                    "NOCOMM" => "通信中断",
                    "OL" => "市电供电",
                    "OB" => "电池供电",
                    "LB" => "电量低",
                    "CHRG" => "充电中",
                    "DISCHRG" => "放电中",
                    "RB" => "需更换电池",
                    "OVER" => "过载",
                    "OFF" => "离线",
                    "FSD" => "强制关机",
                    "BYPASS" => "旁路供电",
                    _ => continue,
                };
                self.status.push(label);
            }
        }
        // 严格按白名单展示解析结果，禁止直接输出配置文本或网络凭据。
        match fields.get("driver.name").copied() {
            Some("usbhid-ups" | "blazer_usb" | "bcmxcp_usb" | "richcomm_usb") => {
                self.fields.push(("连接方式", "USB".into()))
            }
            Some("snmp-ups" | "netxml-ups") => self.fields.push(("连接方式", "网络".into())),
            _ => {}
        }
        for (key, alias, label) in [
            ("device.mfr", "ups.mfr", "品牌"),
            ("device.model", "ups.model", "型号"),
            ("device.serial", "ups.serial", "序列号"),
        ] {
            if let Some(value) = fields.get(key).or_else(|| fields.get(alias)) {
                self.fields.push((label, value.to_string()));
            }
        }
        for (key, label, unit) in [
            ("battery.charge", "电池电量", "%"),
            ("ups.load", "负载率", "%"),
            ("battery.runtime", "预计续航", "秒"),
            ("input.voltage", "输入电压", " V"),
            ("output.voltage", "输出电压", " V"),
            ("battery.voltage", "电池电压", " V"),
            ("ups.delay.shutdown", "关机延时", "秒"),
            ("battery.charge.low", "低电量阈值", "%"),
        ] {
            let Some(value) = fields
                .get(key)
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v >= 0.)
            else {
                continue;
            };
            if key.starts_with("battery.charge") && value > 100. {
                continue;
            }
            let value = if unit == "秒" && value >= 60. && value % 60. == 0. {
                format!("{} 分钟", (value / 60.).floor())
            } else {
                format!("{value}{unit}")
            };
            self.fields.push((label, value));
        }
        if !self.fields.is_empty() || !self.status.is_empty() {
            self.source = source;
        }
    }
    pub(super) fn collect(
        &mut self,
        logs: &Logs<'_>,
        root: &Path,
        warnings: &mut Vec<String>,
    ) -> Result<(), String> {
        for path in logs.primary_paths() {
            let Some(parent) = path.parent() else {
                continue;
            };
            if parent != root
                && !(parent.parent() == Some(root)
                    && parent.file_name().is_some_and(|name| {
                        ["ups", "cmd", "appLog"]
                            .iter()
                            .any(|dir| name.eq_ignore_ascii_case(dir))
                    }))
            {
                continue;
            }
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            if matches!(
                name.trim_end_matches(".gz"),
                "upsc.log" | "upsc.txt" | "ups_status.log"
            ) && self.source.is_empty()
            {
                match logs.text(path) {
                    Ok(text) => self.snapshot(&text, logs.evidence_path(path)),
                    Err(e) => warnings.push(e),
                }
            } else if (name.starts_with("ctl_serv.slog") || name.starts_with("ups_tool.log"))
                && let Err(e) = logs.lines(path, |n, line| {
                    if !line.contains("ups") && !line.contains("UPS") {
                        return;
                    }
                    let source = || format!("{}:{n}", logs.evidence_path(path));
                    self.observe_usb(line, source);
                    self.event(line, source);
                })
            {
                warnings.push(e);
            }
            crate::analyzer::check_cancel(logs.cancel)?;
        }
        Ok(())
    }
}
