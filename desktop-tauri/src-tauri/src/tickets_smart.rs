use super::*;
use nasdiag_tauri::engine::Config;

const MIN_DUTY_SECONDS: u64 = 180;

pub(super) struct Display {
    at: OffsetDateTime,
    own: u32,
    own_seconds: u64,
    peer_units: u64,
    peer_seconds: u64,
    pub(super) highlight: bool,
}

fn number(value: f64) -> String {
    if value > 0.0 && value < 0.05 {
        "<0.1".into()
    } else {
        format!("{value:.1}").trim_end_matches(".0").to_owned()
    }
}

impl Display {
    fn difference_numerator(&self) -> i128 {
        i128::from(self.own) * i128::from(self.peer_seconds)
            - i128::from(self.peer_units) * i128::from(self.own_seconds)
    }

    fn difference(&self, positive: &str, negative: &str, equal: &str) -> String {
        let diff = self.difference_numerator();
        let sign = match diff.cmp(&0) {
            std::cmp::Ordering::Greater => positive,
            std::cmp::Ordering::Less => negative,
            std::cmp::Ordering::Equal => return equal.into(),
        };
        format!(
            "{sign}{}",
            number(diff.abs() as f64 / self.peer_seconds as f64)
        )
    }

    pub(super) fn signed(&self) -> String {
        self.difference("+", "−", "0")
    }

    pub(super) fn detail(&self) -> Vec<String> {
        let expected = self.peer_units as f64 * self.own_seconds as f64 / self.peer_seconds as f64;
        vec![
            format!("接待 {}", self.own),
            format!("均值 {}", number(expected)),
            self.difference("多 ", "少 ", "持平"),
        ]
    }

    pub(super) fn caught_up(&self) -> bool {
        self.difference_numerator() <= 0
    }
}

/// 今日接待量与北京时间今日的排班时长对齐，扣除排定休息。
/// 短暂离线不追回已分配的接待量，也不会缩短应承担的排班时长。
fn duty_seconds(shift: &Shift<'_>, at: OffsetDateTime) -> Option<u64> {
    let midnight = beijing_date(at).midnight().assume_offset(offset!(+8));
    let start = shift.start.max(midnight);
    let rest = shift.rest().map_or(time::Duration::ZERO, |(from, until)| {
        (at.min(until) - start.max(from)).max(time::Duration::ZERO)
    });
    let seconds = ((at - start) - rest).whole_seconds();
    let seconds = u64::try_from(seconds).ok()?;
    (seconds >= MIN_DUTY_SECONDS).then_some(seconds)
}

/// 每份有效统计只处理一次；首次达标即提醒，真实差值回落后再允许下一轮。
#[derive(Default)]
pub(super) struct Tracker {
    gap: Option<u32>,
    exclusions: Vec<String>,
    shift: Option<OffsetDateTime>,
    at: Option<OffsetDateTime>,
    notified: bool,
    display: Option<Display>,
}

impl Tracker {
    fn matches(&self, config: &Config) -> bool {
        self.gap == Some(config.ticket_gap)
            && self.exclusions == config.ticket_smart_excluded_shifts
    }

    pub(super) fn display(&self, config: &Config, at: OffsetDateTime) -> Option<&Display> {
        self.display
            .as_ref()
            .filter(|display| self.matches(config) && display.at == at)
    }
}

pub(super) fn update(state: &mut State, config: &Config, now: OffsetDateTime) -> Option<String> {
    let tracker = &mut state.smart;
    let Some((session, (users, schedules, definitions))) = state
        .session
        .as_ref()
        .zip(state.roster.as_ref())
        .filter(|_| config.ticket_mode == "smart")
    else {
        *tracker = Tracker::default();
        return None;
    };
    let shift = active_shift(&session.user.id, now, schedules, definitions);
    let shift_start = shift.as_ref().map(|shift| shift.start);
    if !tracker.matches(config)
        || tracker.shift != shift_start
        || tracker
            .at
            .is_some_and(|at| beijing_date(at) != beijing_date(now))
    {
        *tracker = Tracker {
            gap: Some(config.ticket_gap),
            exclusions: config.ticket_smart_excluded_shifts.clone(),
            shift: shift_start,
            ..Tracker::default()
        };
    }

    let Some(rows) = statistic_rows(state.stats.as_ref(), now) else {
        tracker.display = None;
        return None;
    };
    let at = state.stats.as_ref()?.updated_at;
    if at > now
        || beijing_date(at) != beijing_date(now)
        || tracker.at.is_some_and(|last| at <= last)
    {
        return None;
    }
    tracker.at = Some(at);
    tracker.display = None;

    let rows = normalized_names(rows, users);
    // 仅使用能和排班唯一对应的统计，避免把缺失或重名的同事当成零单。
    let mut eligible = users
        .iter()
        .filter(|user| user.role != "assistant_engineer" && unique_user(user, users))
        .filter_map(|user| {
            let row = rows.iter().find(|row| row.name == user.username)?;
            let shift = active_shift(&user.id, at, schedules, definitions)?;
            let elapsed = duty_seconds(&shift, at)?;
            Some((user, row, shift, elapsed))
        })
        .collect::<Vec<_>>();
    let (_, own, shift, own_seconds) = eligible
        .iter()
        .position(|(user, ..)| user.id == session.user.id)
        .map(|index| eligible.swap_remove(index))
        .filter(|(_, _, shift, _)| Some(shift.start) == shift_start)?;

    eligible.retain(|(_, _, shift, _)| !tracker.exclusions.contains(&shift.schedule.shift_code));
    if eligible.is_empty() {
        return None;
    }
    // 以同事总接待量除以总排班时长，避免刚上班几分钟的人主导平均速度。
    let mut display = Display {
        at,
        own: own.recep,
        own_seconds,
        peer_units: eligible
            .iter()
            .map(|(_, row, _, _)| u64::from(row.recep))
            .sum(),
        peer_seconds: eligible.iter().map(|(_, _, _, seconds)| *seconds).sum(),
        highlight: false,
    };
    let ahead = config.ticket_gap > 0
        && display.difference_numerator()
            >= i128::from(config.ticket_gap) * i128::from(display.peer_seconds);
    // 离线也提示领先；本人独自在线时优先保留「仅你在线」提示。
    let alone = own.online && !rows.iter().any(|row| row.online && row.name != own.name);
    display.highlight = ahead && !alone && shift.covers(at, now);
    let notice = (display.highlight && !tracker.notified).then(|| {
        let action = if own.online { "，建议挂起" } else { "" };
        format!("{}{action}。", display.detail().join(" · "))
    });
    tracker.notified = ahead && (tracker.notified || notice.is_some());
    tracker.display = Some(display);
    notice
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    const NOON: OffsetDateTime = datetime!(2026-12-10 12:00 +8);

    fn scenario(own_start: &str, peer_start: &str) -> (State, Config) {
        let (users, schedules) = (0..3)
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
                        schedule_date: NOON,
                        shift_code: if i == 0 { "B1" } else { "A" }.into(),
                    },
                )
            })
            .unzip();
        let definitions = [("B1", own_start), ("A", peer_start)]
            .map(|(code, start)| Definition {
                shift_code: code.into(),
                start_time: start.into(),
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
        let config = Config {
            ticket_mode: "smart".into(),
            ..Config::default()
        };
        (state, config)
    }

    fn feed(
        state: &mut State,
        config: &Config,
        minute: i64,
        counts: [u32; 3],
        online: [bool; 3],
    ) -> Option<String> {
        let at = NOON + time::Duration::minutes(minute);
        state.stats = Some(Realtime {
            success: true,
            updated_at: at,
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
        update(state, config, at)
    }

    #[test]
    fn smart_ticket_compares_equal_work_time_not_raw_totals() {
        let (mut state, config) = scenario("11:00", "08:00");
        let online = [true, true, true];
        let notice = feed(&mut state, &config, 0, [6, 14, 14], online).unwrap();
        assert_eq!(notice, "接待 6 · 均值 3.5 · 多 2.5，建议挂起。");
        assert!(update(&mut state, &config, NOON).is_none());
        assert!(feed(&mut state, &config, 1, [7, 14, 14], online).is_none());

        let (mut state, config) = scenario("11:00", "09:00");
        assert!(feed(&mut state, &config, -1, [6, 14, 14], online).is_none());
        assert!(feed(&mut state, &config, 0, [6, 14, 14], online).is_none());
        assert_eq!(state.smart.display(&config, NOON).unwrap().signed(), "+1.3");

        let (mut state, config) = scenario("11:00", "11:00");
        assert!(feed(&mut state, &config, -1, [6, 14, 10], online).is_none());
        assert!(feed(&mut state, &config, 0, [6, 14, 10], online).is_none());
        assert_eq!(state.smart.display(&config, NOON).unwrap().signed(), "−6");
    }

    #[test]
    fn smart_ticket_offline_counts_are_compared_and_reminders_rearm_after_catch_up() {
        let (mut state, config) = scenario("11:00", "11:00");
        let offline = [false, true, false];
        let notice = feed(&mut state, &config, -1, [6, 4, 4], offline).unwrap();
        assert_eq!(notice, "接待 6 · 均值 4 · 多 2。");
        assert!(feed(&mut state, &config, 0, [6, 4, 4], offline).is_none());
        let display = state.smart.display(&config, NOON).unwrap();
        assert_eq!(display.signed(), "+2");
        assert!(display.highlight);
        let online = [true, true, false];
        assert!(feed(&mut state, &config, 1, [6, 4, 4], online).is_none());
        assert!(feed(&mut state, &config, 2, [6, 5, 5], online).is_none());
        assert!(
            feed(&mut state, &config, 3, [8, 5, 5], online)
                .unwrap()
                .contains("建议挂起")
        );
        assert!(feed(&mut state, &config, 4, [8, 5, 5], online).is_none());
    }

    #[test]
    fn offline_warning_and_resume_share_the_weighted_difference() {
        let (mut state, mut config) = scenario("11:00", "10:00");
        config.ticket_resume = true;
        let offline = [false, true, true];
        let at = NOON + time::Duration::minutes(3);
        assert!(
            feed(&mut state, &config, 3, [7, 8, 8], offline)
                .unwrap()
                .contains("多 2.9")
        );
        let view = calculate(&state, &config, at);
        assert_eq!(view.reason, "smart_gap");
        assert_eq!(view.badge_detail, ["接待 7", "均值 4.1", "多 2.9"]);
        assert!(view.fact.is_empty());
        feed(&mut state, &config, 4, [7, 12, 12], offline);
        assert_ne!(
            calculate(&state, &config, at + time::Duration::MINUTE).reason,
            "resume"
        );
        feed(&mut state, &config, 5, [7, 14, 14], offline);
        let now = NOON + time::Duration::minutes(5);
        let view = calculate(&state, &config, now);
        assert_eq!(view.reason, "resume");
        assert!(!view.resume_tied);
        assert!(view.fact.contains("建议上线"));
        assert!(state.reminders.observe(&view, now).is_some());
        assert!(state.reminders.observe(&view, now).is_none());
        config.ticket_resume = false;
        assert_ne!(calculate(&state, &config, now).reason, "resume");
        let (mut state, mut config) = scenario("11:00", "11:00");
        config.ticket_resume = true;
        config.ticket_gap = 0;
        feed(&mut state, &config, 0, [7, 6, 8], offline);
        let view = calculate(&state, &config, NOON);
        assert_eq!(view.badge_detail, ["接待 7", "均值 7", "持平"]);
        assert!(view.resume_tied);
        assert_eq!(view.fact, "建议上线");
        assert_eq!(
            state.reminders.observe(&view, NOON).unwrap(),
            "接待 7 · 均值 7 · 持平，建议上线。"
        );
        feed(&mut state, &config, 1, [7, 8, 8], [true; 3]);
        let view = calculate(&state, &config, NOON + time::Duration::MINUTE);
        assert_eq!(view.badge_detail, ["接待 7", "均值 8", "少 1"]);
        assert!(view.fact.is_empty());
    }

    #[test]
    fn smart_ticket_deducts_scheduled_breaks_and_aligns_overnight_counts_to_today() {
        let (mut state, config) = scenario("09:00", "11:00");
        let (_, _, definitions) = state.roster.as_mut().unwrap();
        definitions[0].break_start = Some("10:00".into());
        definitions[0].break_end = Some("12:00".into());
        let online = [true; 3];
        assert!(feed(&mut state, &config, -2, [6, 3, 3], online).is_none());
        assert!(feed(&mut state, &config, -1, [6, 3, 3], online).is_none());
        assert!(feed(&mut state, &config, 0, [6, 3, 3], online).is_some());
        let display = state.smart.display(&config, NOON).unwrap();
        assert_eq!(display.own_seconds, 3600);
        assert_eq!(display.signed(), "+3");
        assert!(feed(&mut state, &config, 1, [6, 3, 3], online).is_none());

        let (mut state, _) = scenario("20:00", "11:00");
        let (_, schedules, definitions) = state.roster.as_mut().unwrap();
        definitions[0].end_time = "04:00".into();
        let shift = interval(&schedules[0], definitions).unwrap();
        let next_day = datetime!(2026-12-11 01:00 +8);
        assert_eq!(duty_seconds(&shift, next_day), Some(3600));
    }

    #[test]
    fn smart_ticket_excluded_shifts_and_zero_threshold_still_work() {
        let (mut state, mut config) = scenario("11:00", "11:00");
        config.ticket_gap = 0;
        let online = [true; 3];
        assert!(feed(&mut state, &config, -1, [6, 0, 0], online).is_none());
        assert!(feed(&mut state, &config, 0, [6, 0, 0], online).is_none());
        assert_eq!(state.smart.display(&config, NOON).unwrap().signed(), "+6");
        config.ticket_smart_excluded_shifts.push("A".into());
        assert!(feed(&mut state, &config, 1, [6, 0, 0], online).is_none());
        assert!(
            state
                .smart
                .display(&config, NOON + time::Duration::MINUTE)
                .is_none()
        );
    }

    #[test]
    fn smart_ticket_does_not_suggest_hanging_up_when_only_self_is_online() {
        let (mut state, config) = scenario("11:00", "11:00");
        for minute in -1..=0 {
            assert!(feed(&mut state, &config, minute, [6, 3, 3], [true, false, false]).is_none());
        }
        assert_eq!(state.smart.display(&config, NOON).unwrap().signed(), "+3");
    }
}
