use crate::{Desktop, cloud, session_store};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use time::{
    Date, OffsetDateTime, Time,
    macros::{format_description, offset},
};

#[path = "tickets_smart.rs"]
mod smart;

const ORIGIN: &str = "https://go.axname.top:3001/";
const EXPIRED: &str = "工单登录已过期，请重新登录。";
const HANDOVER: time::Duration = time::Duration::minutes(30);

#[derive(Serialize, Deserialize)]
struct Session {
    token: String,
    user: Identity,
}

#[derive(Serialize, Deserialize)]
struct Identity {
    id: String,
    username: String,
}

#[derive(Clone, Deserialize)]
struct User {
    id: String,
    username: String,
    role: String,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Engineer {
    name: String,
    real_name: Option<String>,
    recep: u32,
    online: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Realtime {
    success: bool,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
    engineers: EngineerRows,
}

#[derive(Deserialize)]
struct EngineerRows {
    rows: Vec<Engineer>,
}

#[derive(Clone, Deserialize)]
struct Schedule {
    engineer_id: String,
    #[serde(with = "time::serde::rfc3339")]
    schedule_date: OffsetDateTime,
    shift_code: String,
}

#[derive(Clone, Deserialize)]
struct Definition {
    shift_code: String,
    start_time: String,
    end_time: String,
    break_start: Option<String>,
    break_end: Option<String>,
}

#[derive(Default)]
struct State {
    session: Option<Arc<Session>>,
    remember: bool,
    epoch: u64,
    auth_error: String,
    expired: bool,
    stats_error: String,
    roster_error: String,
    stats: Option<Realtime>,
    roster: Option<(Vec<User>, Vec<Schedule>, Vec<Definition>)>,
    roster_retry: Option<OffsetDateTime>,
    schedule_date: Option<Date>,
    reminders: Reminders,
    smart: smart::Tracker,
}

#[derive(Default)]
struct Reminders {
    previous: &'static str,
    resume_notified: bool,
    last_end: Option<OffsetDateTime>,
}

impl Reminders {
    fn observe(&mut self, view: &View, now: OffsetDateTime) -> Option<String> {
        if view.self_online == Some(true) {
            self.resume_notified = false;
        }
        let mut output = None;
        if view.available && (view.shift_end.is_some() || !view.shift.is_empty()) {
            let reason = if view.shift_end.is_some() {
                view.reason
            } else {
                ""
            };
            let resume = reason == "resume" && !self.resume_notified;
            if resume || (matches!(reason, "alone" | "gap") && self.previous != reason) {
                output = Some(if reason == "alone" || view.badge_detail.is_empty() {
                    view.fact.clone()
                } else {
                    format!("{}，{}。", view.badge_detail.join(" · "), view.fact)
                });
                self.resume_notified |= resume;
            }
            if view.comparison || reason == "alone" {
                self.previous = reason;
            }
        }
        if self.last_end.is_some_and(|end| now >= end) && view.shift_end != self.last_end {
            output = Some("今日班次已结束，记得下班打卡。辛苦了。".into());
        }
        if view.shift_end.is_some() || self.last_end.is_some_and(|end| now >= end) {
            self.last_end = view.shift_end;
        }
        output
    }
}

pub struct Tickets {
    changed: tokio::sync::Notify,
    client: Client,
    path: PathBuf,
    state: Mutex<State>,
    published: Mutex<Option<Value>>,
    isolated: bool,
    authorization: tokio::sync::Mutex<()>,
}

impl Tickets {
    pub fn new(data: &Path, isolated: bool) -> Result<Self, String> {
        let path = data.join("ticket-session.dpapi");
        let mut state = State {
            remember: true,
            ..State::default()
        };
        if !isolated {
            match session_store::read_account::<Session>(&path) {
                Ok((remember, session)) => {
                    state.remember = remember;
                    state.session = session.map(Arc::new);
                }
                Err(error) => state.auth_error = error,
            }
        }
        Ok(Self {
            changed: tokio::sync::Notify::new(),
            client: cloud::http_client(15)?,
            path,
            state: Mutex::new(state),
            published: Mutex::new(None),
            isolated,
            authorization: tokio::sync::Mutex::new(()),
        })
    }

    pub fn panel_available(&self) -> bool {
        let state = self.state.lock().unwrap();
        state
            .session
            .as_ref()
            .zip(state.roster.as_ref())
            .is_some_and(|(session, (_, schedules, definitions))| {
                panel_shift(
                    &session.user.id,
                    OffsetDateTime::now_utc(),
                    schedules,
                    definitions,
                )
                .is_some()
            })
    }

    fn save(&self, remember: bool, session: Option<&Session>) -> Result<(), String> {
        if self.isolated {
            return Ok(());
        }
        session_store::save_account(&self.path, remember, session)
    }

    async fn get<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        session: &Session,
    ) -> Result<T, String> {
        let base = Url::parse(ORIGIN).unwrap();
        let url = base.join(path).map_err(|_| "工单接口无效。")?;
        let response = self
            .client
            .get(url)
            .bearer_auth(&session.token)
            .send()
            .await
            .map_err(|_| "无法连接工单系统，请检查网络后重试。")?;
        if response.status() == 401 {
            return Err(EXPIRED.into());
        }
        if !response.status().is_success() {
            return Err(format!(
                "工单数据暂不可用（HTTP {}）。",
                response.status().as_u16()
            ));
        }
        serde_json::from_value(cloud::json_body(response).await?)
            .map_err(|_| "工单数据格式异常。".into())
    }

    fn snapshot(&self, app: &AppHandle) -> Value {
        let config = app.state::<Desktop>().engine.configuration();
        let state = self.state.lock().unwrap();
        let view = calculate(&state, &config, OffsetDateTime::now_utc());
        Self::payload(&state, &view)
    }

    fn payload(state: &State, view: &View) -> Value {
        let error = [&state.auth_error, &state.stats_error, &state.roster_error]
            .into_iter()
            .find(|s| !s.is_empty())
            .map_or("", String::as_str);
        json!({
            "username": state.session.as_ref().map(|session| &session.user.username),
            "remember": state.remember, "expired": state.expired, "error": error,
            "view":view,
            "shifts":state.roster.as_ref().map_or_else(Vec::new, |(_, _, definitions)| definitions.iter().map(|definition| &definition.shift_code).collect::<Vec<_>>())
        })
    }

    fn publish(&self, app: &AppHandle) {
        self.wake();
        self.publish_changed(app, self.snapshot(app));
    }

    pub fn wake(&self) {
        // 只有一个调度任务。即使变化发生在计算和等待之间，notify_one 也会保留一次唤醒。
        self.changed.notify_one();
    }

    fn publish_changed(&self, app: &AppHandle, payload: Value) {
        let mut published = self.published.lock().unwrap();
        if published.as_ref() == Some(&payload) {
            return;
        }
        if app.emit("ticket-state", &payload).is_err() {
            return;
        }
        *published = Some(payload);
        drop(published);
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || crate::ball::sync(&handle));
    }

    async fn roster(
        &self,
        session: &Session,
        today: Date,
    ) -> Result<(Vec<User>, Vec<Schedule>, Vec<Definition>), String> {
        let users = self.get("api/users", session).await?;
        let definitions = self.get("api/shifts/definitions", session).await?;
        let days = [today.previous_day(), Some(today), today.next_day()];
        let mut months = HashSet::new();
        let mut schedules = Vec::new();
        for date in days.into_iter().flatten() {
            if !months.insert((date.year(), date.month())) {
                continue;
            }
            let path = format!(
                "api/shifts/schedules?year={}&month={}",
                date.year(),
                u8::from(date.month())
            );
            schedules.extend(self.get::<Vec<Schedule>>(&path, session).await?);
        }
        schedules.retain(|row| days.contains(&Some(beijing_date(row.schedule_date))));
        Ok((users, schedules, definitions))
    }
}

fn beijing_date(timestamp: OffsetDateTime) -> Date {
    timestamp.to_offset(offset!(+8)).date()
}

fn statistic_rows(stats: Option<&Realtime>, now: OffsetDateTime) -> Option<&[Engineer]> {
    let stats = stats?;
    let age = (now - stats.updated_at).whole_seconds();
    if !stats.success || !(-60..=180).contains(&age) {
        return None;
    }
    let mut names = HashSet::new();
    stats
        .engineers
        .rows
        .iter()
        .all(|row| !row.name.trim().is_empty() && names.insert(row.name.as_str()))
        .then_some(stats.engineers.rows.as_slice())
}

fn normalized_names(rows: &[Engineer], users: &[User]) -> Vec<Engineer> {
    rows.iter()
        .cloned()
        .map(|mut row| {
            if users.iter().any(|user| user.username == row.name) {
                return row;
            }
            let Some(real_name) = row
                .real_name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
            else {
                return row;
            };
            if rows
                .iter()
                .filter(|row| row.real_name.as_deref() == Some(real_name))
                .count()
                != 1
            {
                return row;
            }
            let mut matches = users
                .iter()
                .filter(|user| user.name.as_deref() == Some(real_name));
            if let Some(user) = matches.next()
                && matches.next().is_none()
                && unique_user(user, users)
                && !rows.iter().any(|row| row.name == user.username)
            {
                row.name.clone_from(&user.username);
            }
            row
        })
        .collect()
}

fn unique_user(user: &User, users: &[User]) -> bool {
    !user.id.trim().is_empty()
        && !user.username.trim().is_empty()
        && users
            .iter()
            .filter(|other| other.username == user.username)
            .count()
            == 1
        && users.iter().filter(|other| other.id == user.id).count() == 1
}

fn minutes(input: &str) -> Option<i64> {
    if input == "24:00" {
        return Some(1440);
    }
    let time = Time::parse(input, format_description!("[hour]:[minute]")).ok()?;
    Some(i64::from(time.hour()) * 60 + i64::from(time.minute()))
}

struct Shift<'a> {
    schedule: &'a Schedule,
    definition: &'a Definition,
    start: OffsetDateTime,
    end: OffsetDateTime,
}

impl Shift<'_> {
    fn rest(&self) -> Option<(OffsetDateTime, OffsetDateTime)> {
        let start = minutes(self.definition.break_start.as_deref()?)?;
        let end = minutes(self.definition.break_end.as_deref()?)?;
        if start == end {
            return None;
        }
        let day = self.start.date().midnight().assume_offset(offset!(+8));
        let mut start = day + time::Duration::minutes(start);
        let mut end = day + time::Duration::minutes(end);
        if start < self.start {
            start += time::Duration::DAY;
        }
        while end < start {
            end += time::Duration::DAY;
        }
        (self.start <= start && start < end && end <= self.end).then_some((start, end))
    }

    fn covers(&self, start: OffsetDateTime, end: OffsetDateTime) -> bool {
        self.start <= start
            && end < self.end
            && self
                .rest()
                .is_none_or(|(from, until)| end < from || start >= until)
    }
}

fn interval<'a>(schedule: &'a Schedule, definitions: &'a [Definition]) -> Option<Shift<'a>> {
    let mut relevant = definitions
        .iter()
        .filter(|definition| definition.shift_code == schedule.shift_code);
    let definition = relevant.next()?;
    if relevant.next().is_some() {
        return None;
    }
    let start = minutes(&definition.start_time)?;
    let mut end = minutes(&definition.end_time)?;
    if start == end {
        return None;
    }
    if end < start {
        end += 1440;
    }
    let day = beijing_date(schedule.schedule_date)
        .midnight()
        .assume_offset(offset!(+8));
    Some(Shift {
        schedule,
        definition,
        start: day + time::Duration::minutes(start),
        end: day + time::Duration::minutes(end),
    })
}

fn active_shift<'a>(
    id: &str,
    now: OffsetDateTime,
    schedules: &'a [Schedule],
    definitions: &'a [Definition],
) -> Option<Shift<'a>> {
    unique_shift(id, now, schedules, definitions, |shift| {
        shift.start <= now && now < shift.end
    })
}

fn panel_shift<'a>(
    id: &str,
    now: OffsetDateTime,
    schedules: &'a [Schedule],
    definitions: &'a [Definition],
) -> Option<Shift<'a>> {
    active_shift(id, now, schedules, definitions).or_else(|| {
        // 相邻班次显示期可能重叠；先取即将开始的班次。
        upcoming_shift(id, now, schedules, definitions).or_else(|| {
            unique_shift(id, now, schedules, definitions, |shift| {
                shift.end <= now && now < shift.end + HANDOVER
            })
        })
    })
}

fn upcoming_shift<'a>(
    id: &str,
    now: OffsetDateTime,
    schedules: &'a [Schedule],
    definitions: &'a [Definition],
) -> Option<Shift<'a>> {
    unique_shift(id, now, schedules, definitions, |shift| {
        now < shift.start && shift.start <= now + HANDOVER
    })
}

fn unique_shift<'a>(
    id: &str,
    now: OffsetDateTime,
    schedules: &'a [Schedule],
    definitions: &'a [Definition],
    includes: impl Fn(&Shift<'_>) -> bool,
) -> Option<Shift<'a>> {
    let mut dates = HashSet::new();
    let mut found = None;
    let today = beijing_date(now);
    for row in schedules.iter().filter(|row| row.engineer_id == id) {
        let date = beijing_date(row.schedule_date);
        if date != today && Some(date) != today.previous_day() && Some(date) != today.next_day() {
            continue;
        }
        if !dates.insert(date) {
            return None;
        }
        if matches!(row.shift_code.as_str(), "休" | "假") {
            continue;
        }
        if let Some(shift) = interval(row, definitions)
            && includes(&shift)
        {
            if found.is_some() {
                return None;
            }
            found = Some(shift);
        }
    }
    found
}

#[derive(Default, Serialize)]
struct View {
    available: bool,
    resume_tied: bool,
    badge_detail: Vec<String>,
    badge: String,
    shift: String,
    countdown: String,
    fact: String,
    self_online: Option<bool>,
    #[serde(skip)]
    shift_end: Option<OffsetDateTime>,
    reason: &'static str,
    #[serde(skip)]
    comparison: bool,
    people: Vec<Person>,
    upcoming: Vec<Upcoming>,
}

#[derive(Serialize)]
struct Person {
    name: String,
    count: Option<u32>,
    online: Option<bool>,
    own: bool,
    shift: String,
}

#[derive(Serialize)]
struct Upcoming {
    name: String,
    shift: String,
    starts: String,
}

fn calculate(state: &State, config: &nasdiag_tauri::engine::Config, now: OffsetDateTime) -> View {
    let Some(session) = state.session.as_ref() else {
        return View::default();
    };
    let stats = statistic_rows(state.stats.as_ref(), now);
    let mut view = View::default();
    let users = state
        .roster
        .as_ref()
        .map_or(&[][..], |(users, _, _)| users.as_slice());
    let rows = normalized_names(stats.unwrap_or_default(), users);
    let own = rows.iter().find(|row| row.name == session.user.username);
    let online = rows.iter().filter(|row| row.online).count();
    view.self_online = own.map(|row| row.online);
    let Some((users, schedules, definitions)) = &state.roster else {
        return view;
    };
    let shift = active_shift(&session.user.id, now, schedules, definitions);
    if panel_shift(&session.user.id, now, schedules, definitions).is_some() {
        view.available = true;
        let online = stats.map_or("—".into(), |_| online.to_string());
        let count = own.map_or("—".into(), |row| row.recep.to_string());
        view.badge = format!("在线 {online} · 接待 {count}");
    }
    if let Some(shift) = &shift {
        let clock = format_description!("[hour]:[minute]");
        let next_day = if shift.start.date() != shift.end.date() {
            "次日"
        } else {
            ""
        };
        view.shift = format!(
            "{} · {}–{next_day}{}",
            shift.schedule.shift_code,
            shift.start.format(clock).unwrap(),
            shift.end.format(clock).unwrap()
        );
        let left = (shift.end - now).whole_minutes();
        view.countdown = if let Some((from, until)) = shift.rest()
            && from <= now
            && now < until
        {
            format!("休息中 · {} 恢复", until.format(clock).unwrap())
        } else if left < 1 {
            "距下班不足 1 分钟".into()
        } else if left % 60 == 0 {
            format!("距下班 {} 小时", left / 60)
        } else if left >= 60 {
            format!("距下班 {} 小时 {} 分钟", left / 60, left % 60)
        } else {
            format!("距下班 {left} 分钟")
        };
        view.shift_end = Some(shift.end);
    } else {
        let mut today = schedules.iter().filter(|item| {
            item.engineer_id == session.user.id
                && beijing_date(item.schedule_date) == beijing_date(now)
        });
        view.shift = match (today.next(), today.next()) {
            (None, _) => "今日未排班".into(),
            (Some(_), Some(_)) => String::new(),
            (Some(row), None) => match row.shift_code.as_str() {
                "休" => "今日休息".into(),
                "假" => "今日请假".into(),
                _ => interval(row, definitions).map_or_else(String::new, |shift| {
                    if now >= shift.end {
                        format!("{} 已下班", shift.definition.end_time)
                    } else {
                        format!(
                            "今日 {} · {} 开始",
                            row.shift_code, shift.definition.start_time
                        )
                    }
                }),
            },
        };
        if let Some(panel) = panel_shift(&session.user.id, now, schedules, definitions) {
            let clock = format_description!("[hour]:[minute]");
            view.shift = if panel.start > now {
                let left = (panel.start - now).whole_minutes();
                view.countdown = if left == 0 {
                    "距上班不足 1 分钟".into()
                } else {
                    format!("距上班 {left} 分钟")
                };
                format!(
                    "{} · {} 开始",
                    panel.schedule.shift_code,
                    panel.start.format(clock).unwrap()
                )
            } else {
                format!("{} 已下班", panel.end.format(clock).unwrap())
            };
        }
    }
    let mut comparison = Vec::new();
    let mut upcoming = Vec::new();
    for user in users
        .iter()
        .filter(|user| user.role != "assistant_engineer" && unique_user(user, users))
    {
        let Some(active) = active_shift(&user.id, now, schedules, definitions) else {
            if view.available
                && let Some(next) = upcoming_shift(&user.id, now, schedules, definitions)
            {
                upcoming.push((
                    next.start,
                    Upcoming {
                        name: user.username.clone(),
                        shift: next.schedule.shift_code.clone(),
                        starts: next
                            .start
                            .format(format_description!("[hour]:[minute]"))
                            .unwrap(),
                    },
                ));
            }
            continue;
        };
        let statistic = rows.iter().find(|row| row.name == user.username);
        view.people.push(Person {
            name: user.username.clone(),
            count: statistic.map(|row| row.recep),
            online: statistic.map(|row| row.online),
            own: user.id == session.user.id,
            shift: active.schedule.shift_code.clone(),
        });
        if user.id != session.user.id
            && let Some(own_shift) = &shift
        {
            let same = active.schedule.shift_code == own_shift.schedule.shift_code
                && beijing_date(active.schedule.schedule_date)
                    == beijing_date(own_shift.schedule.schedule_date);
            let include = match config.ticket_mode.as_str() {
                "all_online" => true,
                "exclude_shifts" => !config
                    .ticket_excluded_shifts
                    .contains(&active.schedule.shift_code),
                _ => same,
            };
            if include && let Some(statistic) = statistic {
                comparison.push(statistic);
            }
        }
    }
    upcoming.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.name.cmp(&b.1.name)));
    view.upcoming = upcoming.into_iter().map(|(_, row)| row).collect();
    view.people
        .sort_by(|a, b| b.count.cmp(&a.count).then(a.name.cmp(&b.name)));
    view.comparison = shift.is_some() && stats.is_some();
    if view.comparison
        && let Some(own) = own
    {
        let minimum = comparison
            .iter()
            .filter(|row| row.online)
            .map(|row| row.recep)
            .min();
        if own.online && online == 1 {
            view.reason = "alone";
            view.fact = "仅你在线".into();
        } else if config.ticket_mode != "smart"
            && own.online
            && config.ticket_gap > 0
            && let Some(minimum) = minimum
            && own.recep.saturating_sub(minimum) >= config.ticket_gap
        {
            view.reason = "gap";
            view.badge_detail = vec![
                format!("接待 {}", own.recep),
                format!("比最低接待量多 {}", own.recep - minimum),
            ];
            view.fact = "建议挂起".into();
        } else if config.ticket_mode != "smart"
            && !own.online
            && config.ticket_resume
            && minimum.is_some()
            && let Some(lowest) = comparison.iter().map(|row| row.recep).min()
            && own.recep <= lowest
        {
            view.reason = "resume";
            view.resume_tied = own.recep == lowest;
            view.fact = "建议上线".into();
        }
    }
    if config.ticket_mode == "smart" && view.available {
        let display = shift.as_ref().and_then(|_| {
            stats.and_then(|_| {
                state
                    .smart
                    .display(config, state.stats.as_ref()?.updated_at)
            })
        });
        if let Some(display) = display {
            let value = display.signed();
            let tied = value == "0";
            if tied {
                view.badge.push_str(" · 持平");
            } else {
                view.badge.push_str(&format!(" · 差 {value}"));
            }
            view.badge_detail = display.detail();
            if view.reason.is_empty()
                && let Some(own) = own
                && shift.as_ref().is_some_and(|shift| shift.covers(now, now))
            {
                // 挂起和上线均使用未舍入的折算差值；上线开关独立于差值通知阈值。
                let resume = !own.online && config.ticket_resume && display.caught_up();
                if display.highlight {
                    view.reason = "smart_gap";
                    if own.online {
                        view.fact = "建议挂起".into();
                    }
                } else if resume {
                    view.reason = "resume";
                    view.resume_tied = tied;
                    view.fact = "建议上线".into();
                }
            }
        } else if shift.as_ref().is_some_and(|shift| shift.covers(now, now)) && view.fact.is_empty()
        {
            let count = own.map_or("—".into(), |row| row.recep.to_string());
            view.badge_detail = vec![format!("接待 {count}"), "暂无比较数据".into()];
        }
    }
    view
}

// 排班、交接、跨日和倒计时按整分钟变化。统计按 whole_seconds 向零截断，
// 未来 61 秒处仍无效，直到跨过该时刻；超过 180 整秒才过期。
fn next_view_change(now: OffsetDateTime, stamp: Option<OffsetDateTime>) -> OffsetDateTime {
    let minute = now
        .replace_second(0)
        .unwrap()
        .replace_nanosecond(0)
        .unwrap()
        + time::Duration::MINUTE;
    let Some(at) = stamp else { return minute };
    [
        at.saturating_sub(time::Duration::seconds(61))
            .saturating_add(time::Duration::NANOSECOND),
        at,
        at.saturating_add(time::Duration::seconds(181)),
    ]
    .into_iter()
    .filter(|&t| t > now)
    .fold(minute, OffsetDateTime::min)
}

pub fn start(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let desktop = app.state::<Desktop>();
        let tickets = app.state::<Tickets>();
        let mut next_stats = tokio::time::Instant::now();
        let mut epoch = 0;
        'worker: while !desktop.exiting.load(Ordering::Acquire) {
            let now = OffsetDateTime::now_utc();
            let today = beijing_date(now);
            let (session, current_epoch, update_roster) = {
                let state = tickets.state.lock().unwrap();
                (
                    state.session.clone(),
                    state.epoch,
                    state.schedule_date != Some(today)
                        || state.roster_retry.is_some_and(|retry| now >= retry),
                )
            };
            let Some(session) = session else {
                tickets.changed.notified().await;
                continue;
            };
            let update_stats = current_epoch != epoch || tokio::time::Instant::now() >= next_stats;
            if update_stats || update_roster {
                let stats = async {
                    if update_stats {
                        Some(
                            tickets
                                .get::<Realtime>("api/statistics/engineer-realtime", &session)
                                .await,
                        )
                    } else {
                        None
                    }
                };
                let roster = async {
                    if update_roster {
                        Some(tickets.roster(&session, today).await)
                    } else {
                        None
                    }
                };
                // 配置变化复用在途请求；退出或切换账号时立即放弃旧请求。
                let fetch = async { tokio::join!(stats, roster) };
                tokio::pin!(fetch);
                let (stats, roster) = loop {
                    tokio::select! {
                        result = &mut fetch => break result,
                        _ = tickets.changed.notified() => {
                            if desktop.exiting.load(Ordering::Acquire)
                                || tickets.state.lock().unwrap().epoch != current_epoch {
                                continue 'worker;
                            }
                        }
                    }
                };
                let mut state = tickets.state.lock().unwrap();
                if state.epoch != current_epoch || desktop.exiting.load(Ordering::Acquire) {
                    continue;
                }
                epoch = current_epoch;
                let expired = stats
                    .as_ref()
                    .is_some_and(|result| result.as_ref().is_err_and(|error| error == EXPIRED))
                    || roster
                        .as_ref()
                        .is_some_and(|result| result.as_ref().is_err_and(|error| error == EXPIRED));
                if expired {
                    let error = tickets
                        .save(state.remember, None)
                        .err()
                        .map_or(EXPIRED.into(), |error| format!("{EXPIRED} {error}"));
                    *state = State {
                        epoch: epoch + 1,
                        auth_error: error,
                        expired: true,
                        remember: state.remember,
                        ..State::default()
                    };
                    crate::notifications::info(&app, "工单登录已过期", EXPIRED);
                } else {
                    if let Some(stats) = stats {
                        next_stats = tokio::time::Instant::now() + Duration::from_secs(60);
                        state.stats_error = stats.as_ref().err().cloned().unwrap_or_default();
                        state.stats = stats.ok();
                    }
                    if let Some(roster) = roster {
                        state.schedule_date = Some(today);
                        state.roster_retry =
                            roster.is_err().then_some(now + time::Duration::minutes(30));
                        state.roster_error = roster.as_ref().err().cloned().unwrap_or_default();
                        state.roster = roster.ok();
                    }
                }
            }
            // 网络等待可能跨过班次边界；使用处理统计时的实际时间判断。
            let now = OffsetDateTime::now_utc();
            let config = desktop.engine.configuration();
            let (notice, payload, wake_at) = {
                let mut state = tickets.state.lock().unwrap();
                let mut wake_at = next_view_change(now, state.stats.as_ref().map(|s| s.updated_at));
                if let Some(retry) = state.roster_retry {
                    wake_at = wake_at.min(retry);
                }
                let smart_notice = smart::update(&mut state, &config, now);
                let view = calculate(&state, &config, now);
                let notice = state.reminders.observe(&view, now).or(smart_notice);
                (notice, Tickets::payload(&state, &view), wake_at)
            };
            if let Some(notice) = notice {
                crate::notifications::info(&app, "工单值班提醒", &notice);
            }
            tickets.publish_changed(&app, payload);
            if today != beijing_date(now) || tickets.state.lock().unwrap().session.is_none() {
                continue;
            }
            let delay = (wake_at - OffsetDateTime::now_utc())
                .try_into()
                .unwrap_or_default();
            let deadline = next_stats.min(tokio::time::Instant::now() + delay);
            tokio::select! {
                _ = tickets.changed.notified() => (),
                _ = tokio::time::sleep_until(deadline) => (),
            }
        }
    });
}

pub(super) fn legacy_account_available(data: &Path, legacy: &Path) -> bool {
    session_store::legacy_account_available(
        &data.join("ticket-session.dpapi"),
        &legacy.join("ticket-session.dat"),
    )
}

pub(super) async fn restore_legacy_account(app: &AppHandle, legacy: &Path) -> Result<(), String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct LegacySession {
        token: String,
        user: LegacyIdentity,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct LegacyIdentity {
        id: String,
        username: String,
    }

    let tickets = app.state::<Tickets>();
    let data = &app.state::<Desktop>().data;
    if tickets.isolated || !legacy_account_available(data, legacy) {
        return Ok(());
    }
    let _authorization = tickets.authorization.lock().await;
    let epoch = {
        let state = tickets.state.lock().unwrap();
        if state.session.is_some() || !state.remember {
            return Ok(());
        }
        state.epoch
    };
    let Some(bytes) = session_store::read(&legacy.join("ticket-session.dat"))? else {
        return Ok(());
    };
    let old: LegacySession =
        serde_json::from_slice(&bytes).map_err(|_| "WinUI 工单会话格式无效。")?;
    if old.token.is_empty()
        || old.token.len() > 16384
        || old.token.chars().any(char::is_control)
        || old.user.id.is_empty()
        || old.user.username.is_empty()
    {
        return Err("WinUI 工单会话格式无效。".into());
    }
    let session = Session {
        token: old.token,
        user: Identity {
            id: old.user.id,
            username: old.user.username,
        },
    };
    let verified = tickets
        .get::<Realtime>("api/statistics/engineer-realtime", &session)
        .await;
    let mut state = tickets.state.lock().unwrap();
    if state.epoch != epoch
        || state.session.is_some()
        || !state.remember
        || !legacy_account_available(data, legacy)
    {
        return Ok(());
    }
    let result = match verified {
        Ok(stats) => {
            tickets.save(true, Some(&session))?;
            state.epoch += 1;
            state.session = Some(Arc::new(session));
            state.stats = Some(stats);
            state.expired = false;
            state.auth_error.clear();
            Ok(())
        }
        Err(error) if error == EXPIRED => {
            tickets.save(true, None)?;
            state.expired = true;
            state.auth_error = error;
            Ok(())
        }
        Err(error) => {
            state.auth_error.clone_from(&error);
            Err(error)
        }
    };
    drop(state);
    tickets.publish(app);
    result
}

async fn authorize(app: AppHandle) -> Result<(), String> {
    let tickets = app.state::<Tickets>();
    if tickets.isolated {
        return Err("隔离预览禁用生产工单授权。".into());
    }
    let _guard = tickets.authorization.lock().await;
    if let Some(window) = app.get_webview_window("ticket-auth") {
        return window
            .set_focus()
            .map_err(|_| "无法聚焦工单授权窗口。".into());
    }
    let origin = Url::parse(ORIGIN).unwrap();
    let allowed = origin.origin();
    let current = {
        let mut state = tickets.state.lock().unwrap();
        state.auth_error.clear();
        state.epoch += 1;
        state.epoch
    };
    let window = {
        let _sync_guard = crate::ball::defer_sync();
        WebviewWindowBuilder::new(&app, "ticket-auth", WebviewUrl::External(origin.clone()))
            .title("工单网页授权 · NAS诊断助手")
            .visible(false)
            .inner_size(900., 680.)
            .min_inner_size(720., 520.)
            .data_directory(app.state::<Desktop>().data.join("tickets-webview"))
            .incognito(true)
            .devtools(false)
            .on_navigation(move |url| {
                url.origin() == allowed && url.username().is_empty() && url.password().is_none()
            })
            .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
            .on_download(|_, _| false)
            .build()
            .map_err(|_| "无法打开工单网页授权，请检查 WebView2。")?
    };
    crate::mobile::restrict(&window);
    crate::window_appearance::show_centered(&window)
        .map_err(|e| format!("显示工单网页授权失败：{e}"))?;
    let closed = Arc::new(AtomicBool::new(false));
    let lifecycle = closed.clone();
    window.on_window_event(move |event| {
        if matches!(
            event,
            tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed
        ) {
            lifecycle.store(true, Ordering::Release);
        }
    });
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let tickets = handle.state::<Tickets>();
        let mut previous = String::new();
        while !closed.load(Ordering::Acquire)
            && !handle.state::<Desktop>().exiting.load(Ordering::Acquire)
        {
            tokio::time::sleep(Duration::from_millis(400)).await;
            if !window
                .url()
                .is_ok_and(|url| url.origin() == origin.origin())
            {
                continue;
            }
            // 页面自行登录，只读取本次同源网页写入的会话及必要账号字段。
            let Some(session) = crate::mobile::web_session::<Session>(&window, r#"(() => {
                if (location.origin !== 'https://go.axname.top:3001') return null;
                for (const storage of [sessionStorage, localStorage]) {
                    try {
                        const token = storage.getItem('token');
                        const user = JSON.parse(storage.getItem('user') || 'null');
                        if (token && user?.id && user?.username) return { token, user: { id: String(user.id), username: String(user.username) } };
                    } catch {}
                }
                return null;
            })()"#).await else { continue };
            if !crate::mobile::valid_session_token(&session.token) || session.token == previous {
                continue;
            }
            previous.clone_from(&session.token);
            let checked = tickets
                .get::<Realtime>("api/statistics/engineer-realtime", &session)
                .await;
            let success = {
                let mut state = tickets.state.lock().unwrap();
                if closed.load(Ordering::Acquire)
                    || state.epoch != current
                    || handle.state::<Desktop>().exiting.load(Ordering::Acquire)
                {
                    break;
                }
                match checked.and_then(|_| tickets.save(state.remember, Some(&session))) {
                    Ok(()) => {
                        *state = State {
                            session: Some(Arc::new(session)),
                            remember: state.remember,
                            epoch: current + 1,
                            ..State::default()
                        };
                        true
                    }
                    Err(error) => {
                        state.auth_error = error;
                        false
                    }
                }
            };
            tickets.publish(&handle);
            if success {
                let _ = window.close();
                break;
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn ticket_request(
    app: AppHandle,
    caller: tauri::WebviewWindow,
    action: String,
    args: Value,
) -> Result<Value, String> {
    let tickets = app.state::<Tickets>();
    match action.as_str() {
        "login" => authorize(app.clone()).await?,
        "logout" => {
            let mut state = tickets.state.lock().unwrap();
            tickets.save(state.remember, None)?;
            *state = State {
                epoch: state.epoch + 1,
                remember: state.remember,
                ..State::default()
            };
            drop(state);
            if let Some(window) = app.get_webview_window("ticket-auth") {
                let _ = window.close();
            }
        }
        "remember" => {
            let mut state = tickets.state.lock().unwrap();
            let enabled = args["enabled"] == true;
            tickets.save(enabled, state.session.as_deref())?;
            state.remember = enabled;
        }
        "state" => return Ok(tickets.snapshot(&app)),
        "roster" | "roster_measure" | "roster_hover" | "roster_leave" => {
            crate::ball::roster_action(&app, &caller, &action, &args)?;
            return Ok(json!(true));
        }
        _ => return Err("未知工单操作。".into()),
    }
    tickets.publish(&app);
    Ok(tickets.snapshot(&app))
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn idle_view_changes_at_shift_and_statistics_boundaries() {
        let stamp = datetime!(2026-12-01 09:00:10 +8);
        let next =
            |seconds| next_view_change(stamp + time::Duration::seconds(seconds), Some(stamp));
        assert_eq!(
            next(-62),
            stamp - time::Duration::seconds(61) + time::Duration::NANOSECOND
        );
        assert_eq!(next(-1), stamp);
        assert_eq!(next(0), datetime!(2026-12-01 09:01 +8));
        assert_eq!(next(180), stamp + time::Duration::seconds(181));
        assert_eq!(next(181), datetime!(2026-12-01 09:04 +8));
        assert_eq!(
            next_view_change(datetime!(2026-12-01 23:59:59 +8), None),
            datetime!(2026-12-02 00:00 +8)
        );
    }

    #[test]
    fn ticket_panel_handover_crosses_midnight_without_extending_duty() {
        let schedules = ["mine", "peer"].map(|id| Schedule {
            engineer_id: id.into(),
            schedule_date: datetime!(2026-12-01 00:00 +8),
            shift_code: "夜".into(),
        });
        let definitions = [Definition {
            shift_code: "夜".into(),
            start_time: "00:10".into(),
            end_time: "05:00".into(),
            break_start: None,
            break_end: None,
        }];
        let starts = datetime!(2026-12-01 00:10 +8);
        let before = starts - HANDOVER;
        let end = datetime!(2026-12-01 05:00 +8);
        assert!(
            panel_shift(
                "mine",
                before - time::Duration::SECOND,
                &schedules,
                &definitions
            )
            .is_none()
        );
        assert!(panel_shift("mine", before, &schedules, &definitions).is_some());
        assert!(upcoming_shift("peer", before, &schedules, &definitions).is_some());
        assert!(active_shift("mine", before, &schedules, &definitions).is_none());
        assert!(upcoming_shift("peer", starts, &schedules, &definitions).is_none());
        assert!(active_shift("peer", starts, &schedules, &definitions).is_some());
        assert!(panel_shift("mine", end, &schedules, &definitions).is_some());
        assert!(active_shift("mine", end, &schedules, &definitions).is_none());
        assert!(panel_shift("mine", end + HANDOVER, &schedules, &definitions).is_none());
    }

    #[test]
    fn username_wins_and_real_name_requires_two_unique_identities() {
        let person = |id: &str, username: &str, name: &str| User {
            id: id.into(),
            username: username.into(),
            role: "engineer".into(),
            name: Some(name.into()),
        };
        let engineer = |name: &str, real_name: &str| Engineer {
            name: name.into(),
            real_name: Some(real_name.into()),
            recep: 4,
            online: true,
        };
        let stats = [
            engineer("exact", "另一位"),
            engineer("alias", "唯一"),
            engineer("conflict", "重名"),
        ];
        let users = [
            person("1", "exact", "本人"),
            person("2", "other", "另一位"),
            person("3", "unique", "唯一"),
            person("4", "a", "重名"),
            person("5", "b", "重名"),
        ];
        let rows = normalized_names(&stats, &users);
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            ["exact", "unique", "conflict"]
        );
    }

    #[test]
    fn previous_month_night_shift_and_notifications_use_observed_state() {
        let schedule = Schedule {
            engineer_id: "1".into(),
            schedule_date: datetime!(2026-11-30 00:00 +8),
            shift_code: "夜".into(),
        };
        let definition = Definition {
            shift_code: "夜".into(),
            start_time: "20:00".into(),
            end_time: "05:00".into(),
            break_start: None,
            break_end: None,
        };
        let now = datetime!(2026-12-01 00:45 +8);
        let schedules = [schedule];
        let definitions = [definition];
        let shift = active_shift("1", now, &schedules, &definitions).unwrap();
        assert_eq!(shift.end, datetime!(2026-12-01 05:00 +8));
        let mut tracker = Reminders::default();
        let view = View {
            available: true,
            shift: "夜班".into(),
            shift_end: Some(shift.end),
            self_online: Some(false),
            comparison: true,
            reason: "resume",
            fact: "可上线".into(),
            ..View::default()
        };
        assert_eq!(tracker.observe(&view, now).as_deref(), Some("可上线"));
        assert_eq!(tracker.observe(&View::default(), now), None);
        assert_eq!(tracker.observe(&view, now), None);
        assert!(
            tracker
                .observe(
                    &View {
                        shift: "今日休息".into(),
                        ..View::default()
                    },
                    shift.end
                )
                .is_some()
        );
    }
}
