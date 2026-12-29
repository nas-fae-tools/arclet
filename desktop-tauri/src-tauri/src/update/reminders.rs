//! 常驻进程按本地绝对时间安排检查和提醒。只持久化时间和偏好，安装依据始终来自验签后的清单。
use super::{Desktop, Manifest, Source, Version, build_version};
use serde::{Deserialize, Serialize};
use std::path::Path;

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
const INTERVAL: i64 = 6 * HOUR;
const FILE: &str = "update-reminders.json";

// 仅在提醒到期时每两秒观察一次。休眠、锁屏或调时造成的长间隔不能计入连续空闲。
#[derive(Default)]
pub(super) struct IdleWindow {
    since: i64,
    last: i64,
}

impl IdleWindow {
    pub fn ready(&mut self, at: i64, idle: bool) -> bool {
        if !idle || !(0..=5).contains(&(at - self.last)) {
            self.since = at;
        }
        self.last = if idle { at } else { 0 };
        idle && at - self.since >= 30
    }
}

pub(super) fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct History {
    source: String,
    last_check: i64,
    last_success: i64,
    failures: usize,
    retry_at: i64,
    network_failed: bool,
    // 关闭 Beta 再重新订阅时，也要尊重之前对该版本的选择。
    stable: Option<Reminder>,
    beta: Option<Reminder>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Reminder {
    version: String,
    shown: usize,
    next: i64,
    skipped: bool,
    deferred: bool,
}

#[derive(Clone, Serialize)]
pub(super) struct Info {
    last_check: i64,
    retry_at: i64,
    remind_at: i64,
    network_failed: bool,
    return_to_stable: bool,
    pub skipped: bool,
    pub automatic: bool,
}

#[derive(Default, PartialEq)]
pub(super) enum Operation {
    #[default]
    Idle,
    Checking {
        manual: bool,
    },
    Installing,
}

#[derive(Default)]
pub(super) struct Schedule {
    history: History,
    pub enabled: bool,
    pub check_at: i64,
    pub operation: Operation,
}

impl History {
    fn load(path: &Path) -> Result<Self, String> {
        match std::fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Ok(meta) if meta.is_file() && meta.len() <= 64 * 1024 => (),
            _ => return Err("无法读取更新提醒记录，请检查数据目录。".into()),
        }
        nasdiag_tauri::paths::without_links(path)?;
        let bytes = std::fs::read(path).map_err(|_| "无法读取更新提醒记录，请检查文件权限。")?;
        serde_json::from_slice(&bytes)
            .map_err(|_| "更新提醒记录格式无效，已恢复默认提醒周期。".into())
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(self).map_err(|_| "无法生成更新提醒记录。")?;
        crate::session_store::write(path, &bytes)
    }

    fn slot(&mut self, version: &Version) -> &mut Option<Reminder> {
        if super::beta(version) {
            &mut self.beta
        } else {
            &mut self.stable
        }
    }

    fn find(&self, version: &Version) -> Option<&Reminder> {
        let slot = if super::beta(version) {
            &self.beta
        } else {
            &self.stable
        };
        slot.as_ref().filter(|r| r.version == version.to_string())
    }

    fn remove_installed(&mut self, current: &Version) -> bool {
        let mut removed = false;
        for slot in [&mut self.stable, &mut self.beta] {
            if slot
                .as_ref()
                .is_some_and(|r| !Version::parse(&r.version).is_ok_and(|v| v > *current))
            {
                *slot = None;
                removed = true;
            }
        }
        removed
    }
}

impl Schedule {
    pub fn load(state: &Desktop, source: Option<&Source>) -> Self {
        let config = state.engine.configuration();
        let mut plan = Self {
            enabled: config.update_check,
            check_at: now() + 15,
            ..Self::default()
        };
        if let Some(source) = source {
            match History::load(&state.data.join(FILE)) {
                Ok(mut history) if history.source == source.0.as_str() => {
                    let current = Version::parse(build_version()).expect("构建版本");
                    let removed = history.remove_installed(&current);
                    plan.history = history;
                    if removed {
                        plan.save(state);
                    }
                    if plan.history.failures > 0 {
                        plan.history.retry_at = plan.check_at;
                    }
                }
                Err(error) => state.engine.log_message(&error),
                _ => (),
            }
            plan.history.source = source.0.to_string();
        }
        plan
    }

    pub fn save(&self, state: &Desktop) {
        if let Err(error) = self.history.save(&state.data.join(FILE)) {
            state.engine.log_message(&error);
        }
    }

    pub fn change_source(&mut self, source: Option<&Source>) {
        let url = source.map_or("", |s| s.0.as_str());
        if self.history.source != url {
            self.history = History {
                source: url.to_owned(),
                ..History::default()
            };
        }
    }

    pub fn info(&self, candidate: Option<&Manifest>) -> Info {
        let reminder = candidate.and_then(|m| self.history.find(&m.version));
        Info {
            last_check: self.history.last_check,
            retry_at: if self.enabled {
                self.history.retry_at
            } else {
                0
            },
            remind_at: reminder.filter(|r| r.deferred).map_or(0, |r| r.next),
            network_failed: self.history.network_failed,
            return_to_stable: super::build_channel() == "beta"
                && candidate.is_some_and(|m| !m.is_beta()),
            skipped: reminder.is_some_and(|r| r.skipped),
            automatic: self.enabled,
        }
    }

    // 自动检查进行中收到手动请求，复用结果并改为主动展示，避免第二次联网。
    pub fn begin_check(&mut self, manual: bool) -> Result<bool, String> {
        match &mut self.operation {
            Operation::Idle => {
                self.operation = Operation::Checking { manual };
                Ok(true)
            }
            Operation::Checking { manual: pending } => {
                *pending |= manual;
                Ok(false)
            }
            Operation::Installing => Err("正在更新，请等待操作完成。".into()),
        }
    }

    pub fn succeeded(&mut self, version: Option<&Version>, beta_enabled: bool, at: i64) {
        let h = &mut self.history;
        h.last_check = at;
        h.last_success = at;
        h.failures = 0;
        h.retry_at = 0;
        h.network_failed = false;
        // 进程独立偏移，避免同一批办公电脑每六小时同时访问商店。
        self.check_at = at + INTERVAL - i64::from(std::process::id() % 181);
        if let Some(version) = version {
            if h.find(version).is_none() {
                *h.slot(version) = Some(Reminder {
                    version: version.to_string(),
                    ..Reminder::default()
                });
            }
        } else {
            h.stable = None;
            if beta_enabled {
                h.beta = None;
            }
        }
    }

    pub fn failed(&mut self, network: bool, at: i64) {
        let h = &mut self.history;
        h.last_check = at;
        h.network_failed = network;
        let delay = [900, HOUR, 3 * HOUR, INTERVAL][h.failures.min(3)];
        h.failures = h.failures.saturating_add(1);
        h.retry_at = at + delay;
        self.check_at = h.retry_at;
    }

    pub fn resume(&mut self, at: i64) {
        if self.history.last_success > 0 && self.history.last_success <= at - INTERVAL
            || self.check_at <= at
        {
            self.check_at = at + 30;
            if self.history.failures > 0 {
                self.history.retry_at = self.check_at;
            }
        }
    }

    pub fn online(&mut self, at: i64) {
        if self.history.network_failed {
            self.check_at = self.check_at.min(at + 60);
            self.history.retry_at = self.check_at;
        }
    }

    pub fn due(&self, version: &Version, at: i64) -> bool {
        self.enabled
            && self.operation == Operation::Idle
            && self.history.failures == 0
            && self
                .history
                .find(version)
                .is_some_and(|r| !r.skipped && r.next <= at)
    }

    pub fn shown(&mut self, version: &Version, at: i64) {
        if let Some(r) = self.history.slot(version).as_mut() {
            // 首次提醒后的第 1、3、7 天，之后每周一次。休眠错过的多次提醒只补一次。
            let days = [1, 2, 4, 7][r.shown.min(3)];
            r.shown = r.shown.saturating_add(1);
            r.next = at + days * DAY;
            r.deferred = false;
        }
    }

    pub fn defer(
        &mut self,
        version: &Version,
        days: u8,
        at: i64,
        path: &Path,
    ) -> Result<(), String> {
        if !matches!(days, 0 | 1 | 3 | 7) {
            return Err("请选择有效的提醒时间。".into());
        }
        let mut history = self.history.clone();
        let reminder = history
            .slot(version)
            .as_mut()
            .filter(|r| r.version == version.to_string())
            .ok_or("可用版本已变化，请重新查看更新。")?;
        reminder.skipped = days == 0;
        reminder.deferred = days != 0;
        reminder.next = at + i64::from(days) * DAY;
        history.save(path)?;
        self.history = history;
        Ok(())
    }

    pub fn defer_in(&mut self, state: &Desktop, version: &Version, days: u8) -> Result<(), String> {
        self.defer(version, days, now(), &state.data.join(FILE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const START: i64 = 1_800_000_000;

    #[test]
    fn active_tasks_and_sleep_interrupt_the_idle_window() {
        let mut idle = IdleWindow::default();
        for second in 0..30 {
            assert!(!idle.ready(START + second, second != 22));
        }
        for second in 0..30 {
            assert!(!idle.ready(START + DAY + second, true));
        }
        assert!(idle.ready(START + DAY + 30, true));
    }

    #[test]
    fn automatic_check_retries_resume_and_manual_coalescing() {
        let mut plan = Schedule::default();
        assert!(plan.begin_check(false).unwrap());
        assert!(!plan.begin_check(true).unwrap());
        assert!(matches!(
            plan.operation,
            Operation::Checking { manual: true }
        ));
        plan.operation = Operation::Installing;
        assert!(plan.begin_check(false).is_err());
        plan.operation = Operation::Idle;
        plan.succeeded(None, false, START);
        let next = plan.check_at;
        assert!((START + INTERVAL - 180..=START + INTERVAL).contains(&next));
        plan.resume(START + HOUR);
        assert_eq!(plan.check_at, next);
        plan.resume(START + DAY);
        assert_eq!(plan.check_at, START + DAY + 30);
        for delay in [900, HOUR, 3 * HOUR, INTERVAL, INTERVAL] {
            let at = plan.check_at;
            plan.failed(true, at);
            assert_eq!(plan.check_at, at + delay);
        }
        let at = plan.check_at - HOUR;
        plan.online(at);
        assert_eq!(plan.check_at, at + 60);
        plan.succeeded(None, false, at + 60);
        plan.failed(false, at + 90);
        plan.online(at + 100);
        assert_eq!(plan.check_at, at + 990);
    }

    #[test]
    fn one_three_seven_days_and_deferred_preferences_survive_restart() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(FILE);
        let mut plan = Schedule {
            enabled: true,
            ..Default::default()
        };
        let version = Version::new(1, 2, 7);
        plan.succeeded(Some(&version), false, START);
        for (day, next) in [(0, 1), (1, 3), (3, 7), (7, 14), (14, 21)] {
            let at = START + DAY * day;
            assert!(plan.due(&version, at));
            plan.shown(&version, at);
            plan.succeeded(Some(&version), false, at + HOUR);
            assert!(!plan.due(&version, START + DAY * next - 1));
        }
        for days in [1, 3, 7] {
            plan.defer(&version, days, START, &path).unwrap();
            plan.history = History::load(&path).unwrap();
            let at = START + DAY * i64::from(days);
            assert!(!plan.due(&version, at - 1));
            assert!(plan.due(&version, at));
        }
        assert!(plan.defer(&version, 2, START, &path).is_err());
        assert!(
            plan.defer(&version, 0, START, &root.path().join("missing/file"))
                .is_err()
        );
        assert!(plan.due(&version, START + 7 * DAY));
        plan.defer(&version, 0, START, &path).unwrap();
        plan.history = History::load(&path).unwrap();
        plan.succeeded(Some(&version), false, START + DAY);
        assert!(!plan.due(&version, START + 365 * DAY));
        let newer = Version::new(1, 2, 8);
        plan.succeeded(Some(&newer), false, START + DAY);
        assert!(plan.due(&newer, START + DAY));
        assert!(plan.defer(&version, 0, START, &path).is_err());
        plan.enabled = false;
        assert!(!plan.due(&newer, START + DAY));
        plan.enabled = true;
        plan.failed(true, START + DAY);
        assert!(!plan.due(&newer, START + DAY));
        plan.succeeded(None, false, START + DAY);
        assert!(plan.history.find(&newer).is_none());
    }

    #[test]
    fn reset_only_obsolete_or_unrelated_preferences() {
        let current = Version::new(1, 2, 7);
        let beta = Version::parse("1.2.8-beta.1").unwrap();
        let mut plan = Schedule::default();
        plan.succeeded(Some(&current), false, START);
        plan.succeeded(Some(&beta), true, START);
        plan.history.remove_installed(&current);
        assert!(plan.history.find(&current).is_none());
        assert!(plan.history.find(&beta).is_some());
        plan.change_source(Source::new("https://store.example.test/").unwrap().as_ref());
        assert!(plan.history.find(&beta).is_none());
        assert_eq!(plan.history.last_check, 0);
    }
}
