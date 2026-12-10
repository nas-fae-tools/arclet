use super::*;
use nasdiag_tauri::engine::Config;
use std::collections::VecDeque;

const SHORT: i64 = 600;
const LONG: i64 = 3600;
const WARM: i64 = 180;
const CAPACITY: usize = 65;

#[derive(Clone, Copy)]
struct Sample {
    count: u32,
    online: bool,
}

struct Frame {
    at: OffsetDateTime,
    samples: Vec<Option<Sample>>,
}

#[derive(Clone)]
pub(super) struct Display {
    start: OffsetDateTime,
    end: OffsetDateTime,
    own: u32,
    mean: f64,
    peers: usize,
    offline: bool,
    pub(super) highlight: bool,
}

fn number(value: f64) -> String {
    if value == 0.0 {
        "0".into()
    } else if value.abs() < 0.05 {
        "<0.1".into()
    } else {
        format!("{value:.1}").trim_end_matches(".0").to_owned()
    }
}

impl Display {
    pub(super) fn signed(&self) -> String {
        let diff = self.own as f64 - self.mean;
        let sign = if diff > 0. {
            "+"
        } else if diff < 0. {
            "−"
        } else {
            ""
        };
        format!("{sign}{}", number(diff.abs()))
    }

    pub(super) fn summary(&self) -> String {
        let span = (self.end - self.start).whole_minutes();
        if self.peers == 1 {
            let diff = f64::from(self.own) - self.mean;
            let detail = if diff > 0. {
                format!("比同期同事多 {} 单", number(diff))
            } else if diff < 0. {
                format!("比同期同事少 {} 单", number(-diff))
            } else {
                "与同期同事持平".into()
            };
            format!("近 {span} 分钟{detail}")
        } else {
            format!(
                "近 {span} 分钟接待 {} 单 · {} 人均值 {} 单",
                self.own,
                self.peers,
                number(self.mean)
            )
        }
    }

    pub(super) fn detail(&self) -> String {
        let clock = format_description!("[hour]:[minute]");
        let start = self.start.to_offset(offset!(+8)).format(clock).unwrap();
        let end = self.end.to_offset(offset!(+8)).format(clock).unwrap();
        let peers = if self.peers == 1 {
            "同期同事".into()
        } else {
            format!("{} 位同期同事均值", self.peers)
        };
        let offline = if self.offline {
            "（沿用离线前参照）"
        } else {
            ""
        };
        format!(
            "{start}–{end}{offline}：本人 {} 单，{peers} {} 单",
            self.own,
            number(self.mean)
        )
    }
}

struct Comparison {
    display: Display,
    slots: Vec<usize>,
    above: bool,
}

/// 比较基线独立于滚动历史。只记参照和最后一份计数，离线期间无需保留旧帧。
struct Anchor {
    start: OffsetDateTime,
    counts: Vec<(usize, u32, u32)>,
}

impl Anchor {
    fn new(frames: &VecDeque<Frame>, comparison: &Comparison, own: usize) -> Self {
        let first = frames
            .iter()
            .find(|frame| frame.at == comparison.display.start)
            .unwrap();
        let last = frames.back().unwrap();
        let counts = std::iter::once(&own)
            .chain(&comparison.slots)
            .map(|&slot| {
                (
                    slot,
                    first.samples[slot].unwrap().count,
                    last.samples[slot].unwrap().count,
                )
            })
            .collect();
        Self {
            start: first.at,
            counts,
        }
    }

    fn follow(
        &mut self,
        frame: &Frame,
        shifts: &[Option<Shift<'_>>],
        previous: OffsetDateTime,
    ) -> Option<Display> {
        let mut amounts = Vec::with_capacity(self.counts.len());
        for (index, (slot, base, last)) in self.counts.iter_mut().enumerate() {
            let sample = frame.samples[*slot]?;
            if (index != 0 && !sample.online)
                || sample.count < *last
                || !shifts[*slot]
                    .as_ref()
                    .is_some_and(|shift| shift.covers(previous, frame.at))
            {
                return None;
            }
            *last = sample.count;
            amounts.push(sample.count - *base);
        }
        let peers = amounts.len() - 1;
        let mean = amounts[1..]
            .iter()
            .map(|&amount| f64::from(amount))
            .sum::<f64>()
            / peers as f64;
        Some(Display {
            start: self.start,
            end: frame.at,
            own: amounts[0],
            mean,
            peers,
            offline: true,
            highlight: false,
        })
    }
}

#[derive(Default)]
struct Streak {
    high: u8,
    low: u8,
    fired: bool,
    pair: Option<usize>,
}

impl Streak {
    fn observe(&mut self, comparison: Option<&Comparison>) -> bool {
        let Some(comparison) = comparison else {
            self.high = 0;
            self.low = 0;
            return false;
        };
        let pair = (comparison.slots.len() == 1).then(|| comparison.slots[0]);
        if pair != self.pair {
            self.high = 0;
            self.low = 0;
            self.pair = pair;
        }
        if comparison.above {
            self.low = 0;
            self.high = self.high.saturating_add(1);
            if self.high >= 2 && !self.fired {
                self.fired = true;
                return true;
            }
        } else {
            self.high = 0;
            self.low = self.low.saturating_add(1);
            if self.low >= 2 {
                self.fired = false;
            }
        }
        false
    }
}

/// 每个有效来源时间戳只处理一次。展示状态与通知状态分离，避免 UI 刷新推动确认次数。
#[derive(Default)]
pub(super) struct Tracker {
    ids: Vec<String>,
    frames: VecDeque<Frame>,
    exclusions: Vec<String>,
    gap: Option<u32>,
    shift: Option<OffsetDateTime>,
    short: Streak,
    long: Streak,
    followup: Streak,
    first_notice: Option<(OffsetDateTime, OffsetDateTime)>,
    notified: VecDeque<OffsetDateTime>,
    last_short: Option<Display>,
    last_long: Option<Display>,
    offline_display: Option<Display>,
    anchor: Option<Anchor>,
}

impl Tracker {
    fn matches(&self, config: &Config) -> bool {
        self.gap == Some(config.ticket_gap)
            && self.exclusions == config.ticket_smart_excluded_shifts
    }

    pub(super) fn compared(&self, config: &Config) -> bool {
        self.matches(config)
            && self
                .frames
                .front()
                .zip(self.frames.back())
                .is_some_and(|(first, last)| seconds(first.at, last.at) >= WARM)
    }

    pub(super) fn display(
        &self,
        config: &Config,
        at: OffsetDateTime,
        online: bool,
    ) -> Option<&Display> {
        if !self.matches(config) {
            return None;
        }
        let result = if online {
            &self.last_short
        } else {
            &self.offline_display
        };
        result.as_ref().filter(|result| result.end == at)
    }

    pub(super) fn highlighted(&self, config: &Config, at: OffsetDateTime) -> Option<&Display> {
        if !self.matches(config) {
            return None;
        }
        [&self.last_short, &self.last_long]
            .into_iter()
            .flatten()
            .find(|result| result.highlight && result.end == at)
    }
}

fn seconds(start: OffsetDateTime, end: OffsetDateTime) -> i64 {
    (end - start).whole_seconds()
}

struct Window<'a, 'b> {
    frames: &'a VecDeque<Frame>,
    shifts: &'a [Option<Shift<'b>>],
    own: usize,
    gap: u32,
    exclusions: &'a [String],
}

impl Window<'_, '_> {
    fn compare(&self, start: usize, allow_pair: bool) -> Option<Comparison> {
        let first = &self.frames[start];
        let last = self.frames.back()?;
        let count = |slot: usize| {
            let shift = self.shifts[slot].as_ref()?;
            if !shift.covers(first.at, last.at) {
                return None;
            }
            let mut previous = first.samples[slot]?.count;
            for frame in self.frames.iter().skip(start) {
                let sample = frame.samples[slot]?;
                if !sample.online || sample.count < previous {
                    return None;
                }
                previous = sample.count;
            }
            Some(previous - first.samples[slot]?.count)
        };
        let own = count(self.own)?;
        let mut current = 0;
        let mut unknown = false;
        let mut slots = Vec::new();
        let mut values = Vec::new();
        for (slot, shift) in self.shifts.iter().enumerate() {
            if slot == self.own
                || !shift
                    .as_ref()
                    .is_some_and(|shift| shift.covers(last.at, last.at))
            {
                continue;
            }
            let shift = shift.as_ref().unwrap();
            match last.samples[slot] {
                Some(Sample { online: true, .. }) => current += 1,
                None => unknown = true,
                _ => {}
            }
            if !self.exclusions.contains(&shift.schedule.shift_code)
                && let Some(value) = count(slot)
            {
                slots.push(slot);
                values.push(f64::from(value));
            }
        }
        let peers = slots.len();
        if peers < 2 && !(allow_pair && peers == 1 && current == 1 && !unknown) {
            return None;
        }
        let mean = values.iter().sum::<f64>() / peers as f64;
        let deviation = (values
            .iter()
            .map(|value| (value - mean).powi(2))
            .sum::<f64>()
            / peers as f64)
            .sqrt();
        let above = self.gap > 0 && f64::from(own) - mean >= f64::from(self.gap).max(deviation);
        Some(Comparison {
            display: Display {
                start: first.at,
                end: last.at,
                own,
                mean,
                peers,
                offline: false,
                highlight: false,
            },
            slots,
            above,
        })
    }

    fn baseline(&self, span: i64) -> Option<usize> {
        let end = self.frames.back()?.at;
        self.frames
            .iter()
            .rposition(|frame| (span..=span + 90).contains(&seconds(frame.at, end)))
    }

    fn short(&self) -> Option<Comparison> {
        let end = self.frames.back()?.at;
        let start = self.baseline(SHORT).unwrap_or_else(|| {
            self.frames
                .iter()
                .position(|frame| seconds(frame.at, end) < SHORT)
                .unwrap()
        });
        let own_shift = self.shifts[self.own].as_ref()?;
        let first = self
            .frames
            .iter()
            .take(end_index(self.frames))
            .rposition(|frame| {
                !own_shift.covers(frame.at, end)
                    || !frame.samples[self.own].is_some_and(|sample| sample.online)
            })
            .map_or(start, |bad| start.max(bad + 1));
        if seconds(self.frames[first].at, end) < WARM {
            return None;
        }
        if let Some(result) = self.compare(first, true) {
            return Some(result);
        }
        // 仅已观察到的离线→在线才可缩短共同区间，不能用缺失数据触发补算。
        for index in first + 1..self.frames.len() {
            if seconds(self.frames[index].at, end) < WARM {
                break;
            }
            let before = &self.frames[index - 1];
            let now = &self.frames[index];
            if let Some(result) = self.compare(index, false)
                && result.slots.iter().any(|&slot| {
                    before.samples[slot].is_some_and(|sample| !sample.online)
                        && now.samples[slot].is_some_and(|sample| sample.online)
                })
            {
                return Some(result);
            }
        }
        None
    }
}

fn end_index(frames: &VecDeque<Frame>) -> usize {
    frames.len() - 1
}

pub(super) fn update(state: &mut State, config: &Config, now: OffsetDateTime) -> Option<String> {
    let tracker = &mut state.smart;
    if config.ticket_mode != "smart" {
        if tracker.gap.is_some() {
            *tracker = Tracker::default();
        }
        return None;
    }
    let Some((session, (users, schedules, definitions))) =
        state.session.as_ref().zip(state.roster.as_ref())
    else {
        *tracker = Tracker::default();
        return None;
    };
    let shift = active_shift(&session.user.id, now, schedules, definitions);
    let shift_start = shift.as_ref().map(|shift| shift.start);
    if !tracker.matches(config) || tracker.shift != shift_start {
        // 排班/排除规则变化后，旧基线和通知不能用于新口径。
        *tracker = Tracker {
            gap: Some(config.ticket_gap),
            exclusions: config.ticket_smart_excluded_shifts.clone(),
            shift: shift_start,
            ..Tracker::default()
        };
    }
    let shift = shift.filter(|shift| shift.covers(now, now)).or_else(|| {
        tracker.anchor = None;
        tracker.short.observe(None);
        tracker.long.observe(None);
        tracker.followup.observe(None);
        None
    })?;
    let Some(rows) = statistic_rows(state.stats.as_ref(), now) else {
        tracker.short.observe(None);
        tracker.long.observe(None);
        tracker.followup.observe(None);
        tracker.anchor = None;
        tracker.offline_display = None;
        return None;
    };
    let at = state.stats.as_ref()?.updated_at;
    if at > now || !shift.covers(at, now) || tracker.frames.back().is_some_and(|last| last.at >= at)
    {
        return None;
    }
    let normalized = normalized_names(rows, users);
    let mut users: Vec<_> = users
        .iter()
        .filter(|user| user.role != "assistant_engineer" && unique_user(user, users))
        .collect();
    // 只为可能覆盖历史或当前区间的排班人员分配样本列。
    users.retain(|user| {
        active_shift(&user.id, now, schedules, definitions).is_some()
            || user.id == session.user.id
            || tracker.ids.iter().any(|id| id == &user.id)
    });
    users.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    let ids_changed = !tracker
        .ids
        .iter()
        .map(String::as_str)
        .eq(users.iter().map(|user| user.id.as_str()));
    let discontinuity = tracker.frames.back().is_some_and(|last| {
        seconds(last.at, at) > WARM || beijing_date(last.at) != beijing_date(at)
    });
    if ids_changed || discontinuity {
        let old_at = tracker.frames.back().map(|frame| frame.at);
        if discontinuity
            || tracker
                .ids
                .iter()
                .any(|id| !users.iter().any(|user| &user.id == id))
        {
            tracker.frames.clear();
            tracker.anchor = None;
            if old_at.is_some_and(|previous| beijing_date(previous) != beijing_date(at)) {
                tracker.short = Streak::default();
                tracker.long = Streak::default();
                tracker.followup = Streak::default();
                tracker.first_notice = None;
                tracker.notified.clear();
            } else {
                tracker.short.observe(None);
                tracker.long.observe(None);
                tracker.followup.observe(None);
            }
            for streak in [&mut tracker.short, &mut tracker.followup] {
                streak.pair = None;
            }
        } else if old_at.is_some() {
            // 新班次加入时给旧帧补空位，保留其他人的连续观察。
            let mapping: Vec<_> = users
                .iter()
                .map(|user| tracker.ids.binary_search(&user.id).ok())
                .collect();
            for frame in &mut tracker.frames {
                frame.samples = mapping
                    .iter()
                    .map(|entry| entry.and_then(|slot| frame.samples[slot]))
                    .collect();
            }
            if let Some(anchor) = &mut tracker.anchor {
                for (slot, _, _) in &mut anchor.counts {
                    *slot = users
                        .binary_search_by(|user| user.id.cmp(&tracker.ids[*slot]))
                        .unwrap();
                }
            }
            for streak in [&mut tracker.short, &mut tracker.followup] {
                if let Some(slot) = &mut streak.pair {
                    *slot = users
                        .binary_search_by(|user| user.id.cmp(&tracker.ids[*slot]))
                        .unwrap();
                }
            }
        }
        tracker.ids = users.iter().map(|user| user.id.clone()).collect();
    }
    let own = tracker.ids.binary_search(&session.user.id).ok()?;
    let samples: Vec<_> = users
        .iter()
        .map(|user| {
            normalized
                .iter()
                .find(|row| row.name == user.username)
                .map(|row| Sample {
                    count: row.recep,
                    online: row.online,
                })
        })
        .collect();
    let current = samples[own];
    let previous = tracker.frames.back().map(|frame| frame.at);
    let shifts: Vec<_> = users
        .iter()
        .map(|user| active_shift(&user.id, now, schedules, definitions))
        .collect();
    tracker.frames.push_back(Frame { at, samples });
    while tracker.frames.len() > CAPACITY
        || tracker
            .frames
            .front()
            .is_some_and(|frame| seconds(frame.at, at) > 3900)
    {
        tracker.frames.pop_front();
    }
    tracker
        .notified
        .retain(|time| seconds(*time, at) <= LONG + 90);
    let window = Window {
        frames: &tracker.frames,
        shifts: &shifts,
        own,
        gap: config.ticket_gap,
        exclusions: &tracker.exclusions,
    };
    if !current.is_some_and(|sample| sample.online) {
        tracker.offline_display = previous.and_then(|previous| {
            tracker
                .anchor
                .as_mut()?
                .follow(window.frames.back()?, &shifts, previous)
        });
        if tracker.offline_display.is_none() {
            tracker.anchor = None;
        }
        tracker.last_short = None;
        tracker.last_long = None;
        tracker.short.observe(None);
        tracker.long.observe(None);
        tracker.followup.observe(None);
        return None;
    }
    tracker.offline_display = None;
    let short = window.short();
    let long = window
        .baseline(LONG)
        .and_then(|start| window.compare(start, false));
    let fire_short = tracker.short.observe(short.as_ref());
    let fire_long = tracker.long.observe(long.as_ref());
    if !tracker.short.fired {
        tracker.first_notice = None;
        tracker.followup = Streak::default();
    }
    let mut notice = None;
    tracker.anchor = short
        .as_ref()
        .map(|short| Anchor::new(window.frames, short, own));
    tracker.last_short = short.as_ref().map(|result| Display {
        highlight: result.above && tracker.short.fired,
        ..result.display.clone()
    });
    tracker.last_long = long.as_ref().map(|result| Display {
        highlight: result.above && tracker.long.fired,
        ..result.display.clone()
    });
    if fire_short {
        tracker.first_notice = Some((at, now));
        tracker.notified.push_back(at);
        notice = Some(short.as_ref()?.display.summary());
    } else if let Some((first, sent_at)) = tracker.first_notice
        && !tracker.followup.fired
    {
        let extra = short
            .as_ref()
            .filter(|short| short.above)
            .and_then(|short| {
                let start = window
                    .frames
                    .iter()
                    .position(|frame| frame.at == first.max(short.display.start))?;
                (window.frames[start].at < at)
                    .then(|| window.compare(start, true))
                    .flatten()
            });
        // 冷却期间可以积累确认，真正发送前仍须当前数据达标。
        tracker.followup.observe(extra.as_ref());
        if let Some(extra) = extra
            && tracker.followup.high >= 2
            && seconds(sent_at, now) >= 300
        {
            tracker.followup.fired = true;
            tracker.notified.push_back(at);
            notice = Some(format!("上次提醒后：{}", extra.display.summary()));
        } else {
            tracker.followup.fired = false;
        }
    }
    if fire_long
        && notice.is_none()
        && let Some(long) = long
        && !tracker
            .notified
            .iter()
            .any(|time| *time >= long.display.start)
    {
        notice = Some(long.display.summary());
    }
    notice
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    const START: OffsetDateTime = datetime!(2026-12-10 12:00 +8);

    fn scenario() -> (State, Config) {
        let (users, schedules) = (0..4)
            .map(|i| {
                let id = i.to_string();
                (
                    User {
                        id: id.clone(),
                        username: id.clone(),
                        role: "engineer".into(),
                        name: None,
                    },
                    Schedule {
                        engineer_id: id,
                        schedule_date: START,
                        shift_code: if i == 0 { "B1" } else { "B" }.into(),
                    },
                )
            })
            .unzip();
        let definitions = ["B1", "B"]
            .map(|code| Definition {
                shift_code: code.into(),
                start_time: "10:00".into(),
                end_time: "22:00".into(),
                break_start: None,
                break_end: None,
            })
            .to_vec();
        let state = State {
            session: Some(Arc::new(Session {
                token: String::new(),
                user: Identity {
                    id: "0".into(),
                    username: "0".into(),
                },
            })),
            roster: Some((users, schedules, definitions)),
            ..State::default()
        };
        (
            state,
            Config {
                ticket_mode: "smart".into(),
                ..Config::default()
            },
        )
    }

    fn feed(
        state: &mut State,
        config: &Config,
        minute: i64,
        counts: [u32; 4],
        online: [bool; 4],
    ) -> Option<String> {
        let now = START + time::Duration::minutes(minute);
        state.stats = Some(Realtime {
            success: true,
            updated_at: now,
            engineers: EngineerRows {
                rows: counts
                    .into_iter()
                    .zip(online)
                    .enumerate()
                    .map(|(i, (recep, online))| Engineer {
                        name: i.to_string(),
                        real_name: None,
                        recep,
                        online,
                    })
                    .collect(),
            },
        });
        update(state, config, now)
    }

    #[test]
    fn smart_ticket_warmup_followup_and_offline_display() {
        let (mut state, config) = scenario();
        let online = [true, true, true, false];
        for minute in 0..=3 {
            assert!(
                feed(
                    &mut state,
                    &config,
                    minute,
                    [24 + 3 * u32::from(minute >= 2), 62, 71, 0],
                    online
                )
                .is_none()
            );
        }
        assert!(update(&mut state, &config, START + time::Duration::minutes(3)).is_none());
        assert!(
            feed(&mut state, &config, 4, [27, 62, 71, 0], online)
                .unwrap()
                .contains("近 4 分钟")
        );
        for minute in 5..=8 {
            assert!(
                feed(
                    &mut state,
                    &config,
                    minute,
                    [27 + 3 * u32::from(minute >= 8), 62, 71, 0],
                    online
                )
                .is_none()
            );
        }
        assert!(
            feed(&mut state, &config, 9, [30, 62, 71, 0], online)
                .unwrap()
                .contains("上次提醒后")
        );
        assert!(feed(&mut state, &config, 10, [34, 62, 71, 0], online).is_none());
        for minute in 11..=90 {
            assert!(
                feed(
                    &mut state,
                    &config,
                    minute,
                    [34, 65, 74, 0],
                    [false, true, true, false]
                )
                .is_none()
            );
        }
        assert_eq!(state.smart.frames.len(), CAPACITY);
        let at = START + time::Duration::minutes(90);
        assert_eq!(
            state.smart.display(&config, at, false).unwrap().signed(),
            "+7"
        );
        assert!(
            feed(
                &mut state,
                &config,
                91,
                [34, 65, 74, 0],
                [false, false, true, false]
            )
            .is_none()
        );
        assert!(state.smart.offline_display.is_none());
    }

    #[test]
    fn smart_ticket_meal_pair_and_shift_handover() {
        let (mut state, config) = scenario();
        for minute in 0..=16 {
            let counts = match minute {
                0..=7 => [0, 0, 0, 0],
                8..=12 => [4, 3, 0, 0],
                _ => [10, 6, 0, 0],
            };
            let notice = feed(
                &mut state,
                &config,
                minute,
                counts,
                [true, true, minute >= 12, false],
            );
            if minute == 16 {
                assert!(
                    notice
                        .unwrap()
                        .contains("近 4 分钟接待 6 单 · 2 人均值 1.5 单")
                );
            } else {
                assert_eq!(notice, None);
            }
        }
        let (mut state, config) = scenario();
        for minute in 0..=12 {
            let notice = feed(
                &mut state,
                &config,
                minute,
                if minute >= 11 { [6, 3, 0, 0] } else { [0; 4] },
                [true, true, false, false],
            );
            if minute == 12 {
                assert_eq!(notice.as_deref(), Some("近 10 分钟比同期同事多 3 单"));
            } else {
                assert_eq!(notice, None);
            }
        }
    }

    #[test]
    fn smart_ticket_long_window_and_burst_notify_independently() {
        let (mut state, config) = scenario();
        let mut totals = [0; 4];
        let mut notices = Vec::new();
        for minute in 0..=67 {
            if minute > 0 && minute % 4 == 0 {
                for count in &mut totals[..3] {
                    *count += 1;
                }
            }
            if [6, 18, 30, 42, 54].contains(&minute) {
                totals[0] += 2;
                totals[1] += 1;
                totals[2] += 1;
            }
            if minute == 65 {
                totals[0] += 3;
            }
            if let Some(notice) = feed(
                &mut state,
                &config,
                minute,
                totals,
                [true, true, true, false],
            ) {
                notices.push((minute, notice));
            }
        }
        assert_eq!(
            notices,
            vec![
                (61, "近 60 分钟接待 25 单 · 2 人均值 20 单".into()),
                (66, "近 10 分钟接待 5 单 · 2 人均值 2 单".into())
            ]
        );
    }

    #[test]
    fn smart_ticket_fixed_lunch_and_same_burst_cross_window() {
        let (mut state, config) = scenario();
        let (_, schedules, definitions) = state.roster.as_mut().unwrap();
        schedules[0].shift_code = "C".into();
        let mut c = definitions[0].clone();
        c.shift_code = "C".into();
        c.break_start = Some("12:00".into());
        c.break_end = Some("13:30".into());
        definitions.push(c);
        for minute in [0, 89, 90, 91, 92, 93, 94] {
            let counts = [4 * u32::from(minute >= 91), 0, 0, 0];
            let notice = feed(
                &mut state,
                &config,
                minute,
                counts,
                [true, true, true, false],
            );
            assert_eq!(notice.is_some(), minute == 94);
        }

        let (mut state, config) = scenario();
        let mut alerts = Vec::new();
        for minute in 0..=63 {
            let counts = [4 * u32::from(minute >= 54), 0, 0, 0];
            if feed(
                &mut state,
                &config,
                minute,
                counts,
                [true, true, true, false],
            )
            .is_some()
            {
                alerts.push(minute);
            }
        }
        assert_eq!(alerts, [55]);
    }
}
