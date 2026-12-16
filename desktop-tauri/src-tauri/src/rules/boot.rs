//! 根据日志、启动边界及关机证据重建时间线。
//! 时间线按采集根隔离；pstore unknown、NUL 和日志缺口均不能单独证明掉电原因。
use crate::{
    analyzer::{self, Evidence, Keyword, RuleResult},
    structured::{Logs, re, time_key},
};
use regex::Regex;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::LazyLock,
};

const SECOND: i128 = 1_000_000_000;
const MINUTE: i128 = 60 * SECOND;
const QUIET: i128 = 10 * MINUTE;
const FLUSH: i128 = MINUTE;
const NOTICE: &str = "系统报告异常关机（通知时间，不是故障发生时间）";
struct Patterns {
    stamp: Regex,
    on: Regex,
    off: Regex,
    start: Regex,
    complete: Regex,
    tail: Regex,
    contradict: Regex,
    crash: Regex,
    user: Regex,
    recovery: Regex,
    collected: Regex,
    reason: Regex,
    send: Regex,
    message: Regex,
}
static P: LazyLock<Patterns> = LazyLock::new(|| Patterns {
    stamp: re(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:[+-]\d{2}:?\d{2})?"),
    on: re(r"Booting Linux on physical CPU|kernel: \[\s*0\.000000\] Linux version "),
    off: re(
        r"do reboot proc info|do poweroff proc info|do shutdown proc info|do /sbin/shutdown proc info|reboot: Power down|reboot: Restarting system|System halted|systemd\[1\]: Powering off|powerkey: stage1 signal PID1 for systemd poweroff|btn_monitor,btn:0,val:1|storageStop: blkdeactivate complete|Executing automatic power-fail shutdown|mainloop: Interrupted system call.*upsd|acpid: exiting",
    ),
    start: re(
        r"do (?:reboot|poweroff|shutdown|/sbin/shutdown) proc info|powerkey: stage1 signal PID1 for systemd poweroff|btn_monitor,btn:0,val:1|Executing automatic power-fail shutdown",
    ),
    complete: re(r"reboot: Power down|reboot: Restarting system|System halted"),
    tail: re(
        r"shutdown:|acpid: exiting|Got SIGTERM, quitting|Leaving mDNS|stopping restart-manager|Processing signal 'terminated'|mainloop: Interrupted system call|port_close_start|exiting\.|blkdeactivate|System halted|Power down|Unmounting |power-fail shutdown|upsmon|upsd",
    ),
    contradict: re(
        r"starting up|Server startup complete|Joining mDNS multicast group|Registering new address record|Successfully activated service|Starting |Started |Reached target (?:Multi-User|Basic System|Local File Systems)",
    ),
    crash: re(
        r"(?i)kernel panic|oops|bug:|soft lockup|hard lockup|lockup detected|rcu_sched self-detected stall",
    ),
    user: re(r"^\S+\s+([[:alnum:]_.@/-]+)(?:\[[0-9]+\])?:\s"),
    recovery: re(
        r"kernel: \[\s*([0-9]+(?:\.[0-9]+)?)\] EXT4-fs \((mmcblk0p[367])\): recovery complete(?:\s|$)",
    ),
    collected: re(r"#\s*collected_at:\s*(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2})"),
    reason: re(r"^\s*Reason\s+(\S+)"),
    send: re(r"\bSendMessage(?:,)?\s+req\b"),
    message: re(r#"\bbody\s*:\s*"abnormal_shutdown"[^\r\n{}<>]*?\btime\s*:\s*([0-9]+)\b"#),
});
pub fn iso(line: &str) -> Option<(&str, i128)> {
    iso_with_offset(line).map(|(stamp, at, _)| (stamp, at))
}
fn iso_with_offset(line: &str) -> Option<(&str, i128, i32)> {
    if let Some((stamp, time)) = super::device::leading_iso(line) {
        return Some((
            stamp,
            time.unix_timestamp_nanos(),
            time.offset().whole_seconds(),
        ));
    }
    for m in P.stamp.find_iter(line).take(8) {
        if line.as_bytes().get(m.end()).is_some_and(|b| *b != b' ') {
            continue;
        }
        let stamp = m.as_str();
        // 开关机横幅要求显式时区；不能把主机本地时区猜成设备时区。
        if stamp.len() < 24 {
            continue;
        }
        if let Some((time, offset)) = explicit_iso(stamp) {
            return Some((stamp, time, offset));
        }
    }
    None
}
#[derive(Default, Clone, Debug, Serialize)]
pub struct BootEvent {
    pub time: String,
    pub kind: String,
    pub detail: String,
    pub abnormal: bool,
    pub risk: bool,
    pub abnormal_evidence: String,
    pub source: String,
    #[serde(skip)]
    at: i128,
    #[serde(skip)]
    last_marker: i128,
    #[serde(skip)]
    last_activity: i128,
    #[serde(skip)]
    tail: bool,
    #[serde(skip)]
    crash: bool,
    #[serde(skip)]
    session_max: i128,
    #[serde(skip)]
    interrupted: String,
    #[serde(skip)]
    user_at: i128,
    #[serde(skip)]
    user_ref: String,
    #[serde(skip)]
    complete: bool,
    #[serde(skip)]
    recovery: String,
    #[serde(skip)]
    reset: String,
    #[serde(skip)]
    reset_ref: String,
}
// 会话只查询边界之前的最后一次活动。常用日期用 64 位纳秒，超出范围的原值单独保留。
#[derive(Default)]
struct ActivityTimes {
    normal: Vec<i64>,
    extended: Vec<i128>,
}
impl ActivityTimes {
    fn push(&mut self, at: i128) {
        if let Ok(at) = i64::try_from(at) {
            if self.normal.last() != Some(&at) {
                self.normal.push(at);
            }
        } else {
            self.extended.push(at);
        }
    }
    fn sort(&mut self) {
        self.normal.sort_unstable();
        self.extended.sort_unstable();
    }
    fn last_before(&self, end: Option<i128>) -> Option<i128> {
        let end = end.unwrap_or(i128::MAX);
        let normal = self.normal.partition_point(|&t| i128::from(t) < end);
        let extended = self.extended.partition_point(|&t| t < end);
        self.normal[..normal]
            .last()
            .copied()
            .map(i128::from)
            .max(self.extended[..extended].last().copied())
    }
}
#[derive(Default)]
struct SourceState {
    marker: i128,
    lines_since: usize,
    recent: VecDeque<i128>,
    text: VecDeque<String>,
    users: VecDeque<(i128, String)>,
    unts_age: Option<usize>,
    tail_age: usize,
    shutdown_start: i128,
    nul_at: i128,
    nul_next: i128,
    last_at: i128,
    observed_boot: i128,
    start_ref: String,
    nul_ref: String,
    last_ref: String,
    complete: bool,
}
fn snapshot(
    state: &mut SourceState,
    stamp: &str,
    at: i128,
    kind: &str,
    detail: &str,
    source: &str,
) -> BootEvent {
    let mut event = BootEvent {
        time: stamp.into(),
        at,
        kind: kind.into(),
        detail: detail.into(),
        source: source.into(),
        last_marker: state.marker,
        tail: state.lines_since <= 48 || state.tail_age > 0,
        crash: state.text.iter().any(|l| P.crash.is_match(l)),
        ..BootEvent::default()
    };
    if kind == "开机" {
        event.complete = state.complete;
        if state.observed_boot == 0
            || at - state.observed_boot >= 5 * SECOND
            || (state.shutdown_start != 0
                && state.shutdown_start >= state.observed_boot
                && state.shutdown_start < at)
        {
            if state.shutdown_start != 0
                && state.nul_at >= state.shutdown_start
                && state.nul_at - state.shutdown_start <= QUIET
                && state.nul_at < at
                && state.nul_next != 0
                && (state.nul_next - at).abs() <= FLUSH
                && state.shutdown_start < at
                && (state.observed_boot == 0 || state.shutdown_start >= state.observed_boot)
                && !state.complete
            {
                event.interrupted = format!(
                    "关机流程中断（已发起，未见整机关机完成终态）；发起：{}；尾部 NUL 截断：{}",
                    state.start_ref, state.nul_ref
                );
            }
            state.shutdown_start = 0;
            state.nul_at = 0;
            state.nul_next = 0;
            state.start_ref.clear();
            state.nul_ref.clear();
            state.complete = false;
            state.observed_boot = at;
        }
    }
    state.tail_age = 0;
    if state.unts_age.is_some() {
        state.unts_age = Some(0);
    }
    if let Some((time, evidence)) = state
        .users
        .iter()
        .rev()
        .find(|(time, _)| *time <= at - FLUSH)
    {
        event.user_at = *time;
        event.user_ref = evidence.clone();
    }
    event.last_activity = state
        .recent
        .iter()
        .rev()
        .copied()
        .find(|time| *time <= at - FLUSH)
        .unwrap_or(0);
    event
}
fn scope(path: &Path, container: &str) -> PathBuf {
    let parent = path.parent().unwrap_or(path);
    if parent
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(container))
    {
        parent.parent().unwrap_or(parent).into()
    } else {
        parent.into()
    }
}
fn off_detail(line: &str) -> &'static str {
    if line.contains("power-fail shutdown") {
        "已发起关机流程（UPS 断电，nut）"
    } else if line.contains("powerkey:") || line.contains("btn_monitor,") {
        "已发起关机流程（电源键）"
    } else if [
        "do poweroff proc info",
        "do shutdown proc info",
        "do /sbin/shutdown proc info",
        "Powering off",
    ]
    .iter()
    .any(|s| line.contains(s))
    {
        "已发起关机流程（未确认完成）"
    } else if line.contains("blkdeactivate complete") {
        "关机流程推进（存储卸载完成，非整机关机完成）"
    } else if line.contains("acpid: exiting") || line.contains("Interrupted system call") {
        "关机流程推进（服务退出）"
    } else if P.complete.is_match(line) {
        "整机关机·重启终态"
    } else {
        "已发起系统重启"
    }
}
fn push_rule(rules: &mut Vec<RuleResult>, term: &str, title: &str, hits: Vec<Evidence>) {
    if !hits.is_empty() {
        rules.push(analyzer::diagnostic_result(
            "系统日志",
            Keyword {
                term: term.into(),
                result: title.into(),
                regex: false,
                context_lines: 0,
                context_direction: String::new(),
                major: true,
                advice: String::new(),
                ..Keyword::default()
            },
            hits,
        ));
    }
}
#[derive(Clone)]
struct Notification {
    at: i128,
    row_at: i128,
    source: String,
    hit: Evidence,
}
type DayOffsets = BTreeMap<String, BTreeSet<i32>>;

fn notifications(
    logs: &Logs<'_>,
    rules: &mut Vec<RuleResult>,
    warnings: &mut Vec<String>,
    scanned: &BTreeMap<&Path, Option<DayOffsets>>,
) -> Result<Vec<Notification>, String> {
    static ENTRY: LazyLock<Regex> =
        LazyLock::new(|| re(r"^entry_serv\.(?:slog|log)(?:\.[0-9]+)?$"));
    let mut notices = BTreeMap::<(String, i128), Notification>::new();
    let mut panics = Vec::<Evidence>::new();
    let mut offsets = BTreeMap::<PathBuf, BTreeMap<String, BTreeSet<i32>>>::new();
    for path in logs.primary_paths() {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let logical_name = name.strip_suffix(".gz").unwrap_or(&name);
        let panic = path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n.eq_ignore_ascii_case("pstore"))
            && logical_name.starts_with("klog")
            && logical_name.ends_with(".log");
        if !panic && (!ENTRY.is_match(logical_name) || !logs.may_contain(path, "abnormal_shutdown"))
        {
            continue;
        }
        let root = scope(path, "appLog");
        if !panic && !offsets.contains_key(&root) {
            let dir = if root.join("log").is_dir() {
                root.join("log")
            } else {
                root.clone()
            };
            let mut days = BTreeMap::<String, BTreeSet<i32>>::new();
            let mut failed = false;
            for p in logs.primary_paths().filter(|p| {
                p.parent() == Some(dir.as_path())
                    && p.file_name().is_some_and(|n| {
                        [
                            "syslog", "syslog.0", "syslog.1", "syslog.2", "syslog.3", "syslog.4",
                        ]
                        .contains(&n.to_string_lossy().trim_end_matches(".gz"))
                    })
            }) {
                // 只复用本次时间线已读的同一文件。syslog.0 和其它采集根仍独立核对。
                if let Some(observed) = scanned.get(p.as_path()) {
                    if let Some(observed) = observed {
                        for (day, offsets) in observed {
                            days.entry(day.clone()).or_default().extend(offsets);
                        }
                    } else {
                        failed = true;
                    }
                } else if logs
                    .lines(p, |_, line| {
                        if let Some((stamp, _, offset)) = iso_with_offset(line) {
                            days.entry(stamp[..10].into()).or_default().insert(offset);
                        }
                    })
                    .is_err()
                {
                    failed = true;
                }
            }
            if failed {
                days.clear();
            }
            offsets.insert(root.clone(), days);
        }
        let mut pending = None::<usize>;
        if let Err(e)=logs.lines(path,|n,line| {
            if panic {
                if line.contains("Kernel panic - not syncing:"){panics.push(logs.evidence(path,n,line));pending=Some(panics.len()-1);}
                else if let Some(i)=pending && panics[i].context.len()<6 {panics[i].context.push(line.into());}return;
            }
            let Some(send)=P.send.find(line)else{return;};
            for m in P.message.captures_iter(&line[send.end()..]) {
                let Ok(seconds)=m[1].parse::<i64>()else{continue;};let at=i128::from(seconds)*SECOND;
                let stamp=crate::structured::timestamp(&line[..send.start()]);
                let row_at=if let Some((time,_))=explicit_iso(&stamp){time}else if stamp.len()>=19 && offsets[&root].get(&stamp[..10]).is_some_and(|o|o.len()==1 && o.contains(&(8*3600))){
                    let wall=format!("{}+08:00",stamp.replace(' ',"T"));let row=time_key(&wall);if row/SECOND==at/SECOND{row}else{0}
                }else{0};
                let source=logs.relative(&root);let mut hit=logs.evidence(path,n,line);
                if row_at==0 || row_at/SECOND!=at/SECOND {hit.context.push("日志行时间与消息生成时间未同秒，或缺少同源当日唯一 +08:00 时区证据；保留通知证据，不关联开机。".into());}
                let key=(source.clone(),at);let next=Notification{at,row_at,source,hit};
                if notices.get(&key).is_none_or(|old|old.row_at/SECOND!=seconds as i128 && next.row_at/SECOND==seconds as i128){notices.insert(key,next);}
            }
        }){warnings.push(e);}
        analyzer::check_cancel(logs.cancel)?;
    }
    let notices: Vec<_> = notices.into_values().collect();
    push_rule(
        rules,
        "abnormal_shutdown",
        NOTICE,
        notices.iter().map(|n| n.hit.clone()).collect(),
    );
    push_rule(
        rules,
        "Kernel panic",
        "内核崩溃（故障发生时间未确定，不自动关联开机）",
        panics,
    );
    Ok(notices)
}
fn explicit_iso(stamp: &str) -> Option<(i128, i32)> {
    if stamp.len() < 20 {
        return None;
    }
    let mut stamp = stamp.replacen(' ', "T", 1);
    if stamp.len() >= 24
        && matches!(stamp.as_bytes()[stamp.len() - 5], b'+' | b'-')
        && !stamp[stamp.len() - 5..].contains(':')
    {
        stamp.insert(stamp.len() - 2, ':');
    }
    let time =
        time::OffsetDateTime::parse(&stamp, &time::format_description::well_known::Rfc3339).ok()?;
    Some((time.unix_timestamp_nanos(), time.offset().whole_seconds()))
}
fn align_pstore(
    logs: &Logs<'_>,
    events: &mut [BootEvent],
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let sources: BTreeSet<_> = events.iter().map(|e| e.source.clone()).collect();
    for source in sources {
        let path = logs.root.join(&source).join("pstore/ug_reset_reason.log");
        if !logs.paths.contains(&path) {
            continue;
        }
        let mut records = Vec::<(i128, String, usize)>::new();
        if let Err(e) = logs.lines(&path, |n, line| {
            if let Some(m) = P.collected.captures(line) {
                let at = time_key(&format!("{}+08:00", m[1].replace(' ', "T")));
                if at != 0 {
                    records.push((at, String::new(), 0));
                }
            } else if let Some(m) = P.reason.captures(line)
                && let Some(record) = records.last_mut()
            {
                record.1 = m[1].into();
                record.2 = n;
            }
        }) {
            warnings.push(e);
        }
        let mut matches = BTreeMap::<usize, Vec<(i128, String, usize)>>::new();
        for record in records {
            let mut candidates: Vec<_> = events
                .iter()
                .enumerate()
                .filter(|(_, e)| e.source == source && e.kind == "开机")
                .map(|(i, e)| ((e.at - record.0).abs(), i))
                .collect();
            candidates.sort();
            let Some(&(distance, index)) = candidates.first() else {
                continue;
            };
            if distance > 5 * MINUTE
                || candidates.get(1).is_some_and(|(d, _)| *d == distance)
                || events[index].at / SECOND > record.0 / SECOND
            {
                continue;
            }
            if events.iter().enumerate().any(|(i, e)| {
                i != index
                    && e.source == source
                    && e.kind == "开机"
                    && e.at > events[index].at
                    && e.at <= record.0
            }) {
                continue;
            }
            matches.entry(index).or_default().push(record);
        }
        for (index, records) in matches {
            if records.len() == 1 {
                let (at, reason, n) = &records[0];
                events[index].reset = reason.clone();
                events[index].reset_ref = format!(
                    "{}:{n}（collected_at {}，Reason {reason}）",
                    logs.relative(&path),
                    at / SECOND
                );
            }
        }
        analyzer::check_cancel(logs.cancel)?;
    }
    Ok(())
}
fn normal(reason: &str) -> bool {
    matches!(reason, "poweroff" | "normal_reboot")
}
fn classify(events: &mut [BootEvent]) {
    events.sort_by(|a, b| a.source.cmp(&b.source).then(a.at.cmp(&b.at)));
    let mut chain = 0;
    for i in 0..events.len() {
        if i > 0 && events[i].source != events[i - 1].source {
            chain = 0;
        }
        if events[i].kind != "开机" {
            chain = 0;
            continue;
        }
        chain += 1;
        if !events[i].interrupted.is_empty() && events[i].reset == "unknown" {
            events[i].abnormal = true;
            events[i].abnormal_evidence = format!(
                "{}；对应启动复位原因：{}",
                events[i].interrupted, events[i].reset_ref
            );
            for j in (0..i).rev() {
                if events[j].source != events[i].source || events[j].kind == "开机" {
                    break;
                }
                events[j]
                    .detail
                    .push_str("（后续启动存在关机中断联合证据，异常计于开机条目）");
            }
            continue;
        }
        if events[i].tail
            && (events[i].last_marker == 0 || events[i].at - events[i].last_marker <= QUIET)
        {
            continue;
        }
        if i > 0 && events[i - 1].source == events[i].source && events[i - 1].kind == "开机" {
            let run = if events[i - 1].session_max > 0 {
                events[i - 1].session_max - events[i - 1].at
            } else {
                0
            };
            let earlier_boot =
                i >= 2 && events[i - 2].source == events[i].source && events[i - 2].kind == "开机";
            if events[i].at - events[i - 1].at <= QUIET
                && ((chain == 2 && (run <= 0 || earlier_boot)) || events[i].crash)
            {
                continue;
            }
            let prev_marker = i >= 2
                && events[i - 2].source == events[i].source
                && events[i - 2].kind == "关机·重启";
            let short_after_marker =
                prev_marker && (0..=QUIET).contains(&(events[i - 1].at - events[i - 2].at));
            if chain == 2
                && run > 0
                && run <= QUIET
                && short_after_marker
                && (events[i].reset.is_empty() || normal(&events[i].reset))
            {
                continue;
            }
            if prev_marker && events[i].at - events[i - 2].at <= QUIET {
                continue;
            }
            events[i].abnormal = true;
            continue;
        }
        let e = &mut events[i];
        if e.last_activity == 0 {
            continue;
        }
        if e.last_marker != 0 {
            e.abnormal = e.last_activity - e.last_marker > QUIET;
            continue;
        }
        if !e.recovery.is_empty()
            && e.user_at != 0
            && !e.complete
            && e.user_at <= e.at - FLUSH
            && !normal(&e.reset)
        {
            e.abnormal = true;
            e.abnormal_evidence = format!(
                "疑似异常关机（原因未定）；同源前次用户态运行：{}；本次启动系统分区日志恢复：{}；未见正常关机链，日志间隔不等同故障发生时刻",
                e.user_ref, e.recovery
            );
            continue;
        }
        e.abnormal = (0..=2 * 60 * MINUTE).contains(&(e.at - e.last_activity));
    }
}
pub fn collect(
    logs: &Logs<'_>,
    rules: &mut Vec<RuleResult>,
    warnings: &mut Vec<String>,
) -> Result<Vec<BootEvent>, String> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^syslog(?:\.[1-4])?(?:\.gz)?$"));
    let mut scanned = BTreeMap::new();
    let mut timeline_warnings = Vec::new();
    // 沿用现版最浅 log 目录优先；平铺输入无 log 时才全根扫描。
    let log_dir = logs
        .paths
        .iter()
        .flat_map(|p| p.ancestors())
        .filter(|p| {
            p.starts_with(logs.root) && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("log"))
        })
        .min_by_key(|p| (p.components().count(), p.to_path_buf()));
    let mut files: Vec<_> = logs
        .primary_paths()
        .filter(|p| {
            log_dir.is_none_or(|d| p.starts_with(d))
                && p.file_name()
                    .is_some_and(|n| NAME.is_match(&n.to_string_lossy()))
        })
        .collect();
    files.sort_by_key(|p| {
        (
            p.parent(),
            std::cmp::Reverse(
                p.file_name()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase)
                    .as_deref()
                    .map(|name| name.trim_end_matches(".gz"))
                    .and_then(|name| name.rsplit_once('.'))
                    .and_then(|(_, number)| number.parse::<usize>().ok())
                    .unwrap_or(0),
            ),
        )
    });
    let mut events = Vec::new();
    let mut seen = BTreeSet::new();
    let mut states = BTreeMap::<String, SourceState>::new();
    let mut all_times = BTreeMap::<String, ActivityTimes>::new();
    let mut recoveries = BTreeMap::<String, Vec<(i128, String)>>::new();
    for path in files {
        let source = logs.relative(&scope(path, "log"));
        let state = states.entry(source.clone()).or_insert_with(|| SourceState {
            lines_since: 1 << 30,
            ..SourceState::default()
        });
        let relative = logs.evidence_path(path);
        let times = all_times.entry(source.clone()).or_default();
        let mut last_prefix = String::new();
        let mut last_time = 0;
        let mut days = DayOffsets::new();
        let mut last_day = String::new();
        let mut last_offset = 0;
        if let Err(e) = logs.lines(path, |n, line| {
            if line.starts_with('\0') && state.shutdown_start != 0 {
                state.nul_at = state.last_at;
                state.nul_next = 0;
                state.nul_ref = format!("{relative}:{n}（截断前末条：{}）", state.last_ref);
            }
            // 同一秒常有多条 syslog。只有行首时间戳和边界相同才复用解析。
            let timestamp = if !last_prefix.is_empty()
                && line.starts_with(&last_prefix)
                && line.as_bytes().get(last_prefix.len()) == Some(&b' ')
            {
                Some((&line[..last_prefix.len()], last_time))
            } else {
                iso_with_offset(line).map(|(stamp, at, offset)| {
                    if last_day != stamp[..10] || last_offset != offset {
                        last_day.clear();
                        last_day.push_str(&stamp[..10]);
                        last_offset = offset;
                        days.entry(last_day.clone()).or_default().insert(offset);
                    }
                    if line.starts_with(stamp) {
                        last_prefix.clear();
                        last_prefix.push_str(stamp);
                        last_time = at;
                    }
                    (stamp, at)
                })
            };
            let Some((stamp, at)) = timestamp else {
                if P.complete.is_match(line) {
                    state.complete = true;
                }
                if line.contains("blkdeactivate complete") {
                    state.unts_age = Some(0);
                }
                return;
            };
            if state.nul_at != 0 && state.nul_next == 0 {
                state.nul_next = at;
            }
            state.last_at = at;
            state.last_ref.clear();
            use std::fmt::Write as _;
            let _ = write!(state.last_ref, "{relative}:{n}");
            let off = P.off.is_match(line);
            let contradiction = P.contradict.is_match(line);
            let tail = P.tail.is_match(line);
            if off && P.start.is_match(line) && state.shutdown_start == 0 {
                state.shutdown_start = at;
                state.start_ref.clone_from(&state.last_ref);
            }
            if off && P.complete.is_match(line) {
                state.complete = true;
            }
            if state.nul_at == 0 && contradiction {
                state.shutdown_start = 0;
                state.start_ref.clear();
                state.complete = false;
            }
            if let Some(age) = state.unts_age.as_mut() {
                *age += 1;
                if *age > 48 {
                    state.unts_age = None;
                }
            }
            if tail {
                state.tail_age += 1;
            }
            if contradiction {
                state.tail_age = 0;
            }
            if P.on.is_match(line) {
                if state.unts_age.take().is_some() {
                    state.lines_since = 0;
                    state.marker = at;
                }
                if seen.insert((source.clone(), "开机", stamp.to_owned())) {
                    events.push(snapshot(state, stamp, at, "开机", "内核启动", &source));
                }
            } else if off {
                state.lines_since = 0;
                state.tail_age = 0;
                if !(state.marker != 0
                    && at - state.marker < 30 * SECOND
                    && (state.observed_boot == 0 || state.marker >= state.observed_boot))
                    && seen.insert((source.clone(), "关机·重启", stamp.to_owned()))
                {
                    events.push(snapshot(
                        state,
                        stamp,
                        at,
                        "关机·重启",
                        off_detail(line),
                        &source,
                    ));
                }
                state.marker = at;
            } else if line.contains("systemd[1]: Started shutdown.service - Auto Shutdown") {
                if let Some(e) = events
                    .iter_mut()
                    .rev()
                    .find(|e| e.source == source && e.kind == "开机")
                {
                    e.risk = true;
                }
                state.lines_since = 0;
                state.marker = at;
            }
            if let Some(m) = P.recovery.captures(line)
                && m[1].parse::<f64>().is_ok_and(|v| (0.0..=60.0).contains(&v))
            {
                recoveries
                    .entry(source.clone())
                    .or_default()
                    .push((at, format!("{}（{}）", state.last_ref, &m[0])));
            }
            if let Some(m) = P.user.captures(line.trim_start_matches(stamp).trim())
                && !["kernel", "shutdown", "poweroff", "reboot", "systemctl"]
                    .iter()
                    .any(|s| m[1].contains(s))
                && !off
                && !tail
            {
                let mut evidence = if state.users.len() == 512 {
                    state.users.pop_front().unwrap().1
                } else {
                    String::new()
                };
                evidence.clear();
                let _ = write!(evidence, "{}（{stamp} {}）", state.last_ref, &m[1]);
                state.users.push_back((at, evidence));
            }
            state.recent.push_back(at);
            if state.recent.len() > 512 {
                state.recent.pop_front();
            }
            let mut recent = if state.text.len() == 64 {
                state.text.pop_front().unwrap_or_default()
            } else {
                String::new()
            };
            recent.clear();
            recent.push_str(line);
            state.text.push_back(recent);
            times.push(at);
            state.lines_since += 1;
        }) {
            timeline_warnings.push(e);
            scanned.insert(path.as_path(), None);
        } else {
            scanned.insert(path.as_path(), Some(days));
        }
        analyzer::check_cancel(logs.cancel)?;
    }
    let notices = notifications(logs, rules, warnings, &scanned)?;
    warnings.extend(timeline_warnings);
    events.sort_by_key(|e| e.at);
    let mut last = BTreeMap::<String, i128>::new();
    events.retain(|e| {
        if e.kind == "开机" {
            if last.get(&e.source).is_some_and(|t| e.at - *t < 5 * SECOND) {
                return false;
            }
            last.insert(e.source.clone(), e.at);
        } else {
            last.remove(&e.source);
        }
        true
    });
    for times in all_times.values_mut() {
        times.sort();
    }
    // 先构建每次启动的右边界，再用二分查询会话活动；不能对每次启动重扫整份日志。
    let mut following = BTreeMap::new();
    let mut next_times = vec![None; events.len()];
    for (i, event) in events.iter().enumerate().rev() {
        if event.kind == "开机" {
            next_times[i] = following.insert(event.source.clone(), event.at);
        }
    }
    for i in 0..events.len() {
        if events[i].kind != "开机" {
            continue;
        }
        let next = next_times[i];
        let end = next.map_or(events[i].at + FLUSH, |n| n.min(events[i].at + FLUSH));
        events[i].recovery = recoveries
            .get(&events[i].source)
            .map_or(String::new(), |rs| {
                rs.iter()
                    .filter(|(at, _)| *at >= events[i].at && *at < end)
                    .take(3)
                    .map(|(_, r)| r.as_str())
                    .collect::<Vec<_>>()
                    .join("；")
            });
        if let Some(times) = all_times.get(&events[i].source) {
            events[i].session_max = times
                .last_before(next.map(|n| n - FLUSH))
                .filter(|t| *t >= events[i].at)
                .unwrap_or(0);
        }
    }
    align_pstore(logs, &mut events, warnings)?;
    classify(&mut events);
    for notice in notices {
        if notice.row_at == 0 || notice.row_at / SECOND != notice.at / SECOND {
            continue;
        }
        let candidates: Vec<_> = events
            .iter()
            .enumerate()
            .filter(|(_, e)| e.source == notice.source && e.kind == "开机" && e.at <= notice.at)
            .collect();
        let Some((index, event)) = candidates.iter().max_by_key(|(_, e)| e.at).copied() else {
            continue;
        };
        let at = event.at;
        if events.iter().enumerate().any(|(i, e)| {
            i != index
                && e.source == notice.source
                && e.kind == "开机"
                && (e.at == at || (e.at > notice.at && e.at <= notice.row_at))
        }) {
            continue;
        }
        events[index].abnormal = true;
        if events[index].abnormal_evidence.is_empty() {
            events[index].abnormal_evidence = format!(
                "{NOTICE}；通知时间：{}；来源：{}:{}",
                notice.at / SECOND,
                notice.hit.file,
                notice.hit.line_no
            );
        }
    }
    events.sort_by_key(|e| std::cmp::Reverse(e.at));
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_keeps_strict_boundaries_across_rotations_and_wide_dates() {
        let mut times = ActivityTimes::default();
        let future = i128::from(i64::MAX) + 1;
        for at in [future, 14, 14, 11, 12, -future - 1] {
            times.push(at);
        }
        times.sort();
        assert_eq!(times.last_before(Some(11)), Some(-future - 1));
        assert_eq!(times.last_before(Some(14)), Some(12));
        assert_eq!(times.last_before(Some(future)), Some(14));
        assert_eq!(times.last_before(None), Some(future));
    }
}
