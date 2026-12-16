//! 移植现版 boot_system_recovery、boot_event、shutdown_evidence 的输入与判定边界。
use nasdiag_tauri::{
    analyzer::RuleResult,
    boot::{self, BootEvent},
    structured::Logs,
};
use std::{fs, path::Path, sync::atomic::AtomicBool};
fn write(root: &Path, name: &str, body: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}
fn events(root: &Path) -> (Vec<BootEvent>, Vec<RuleResult>) {
    let cancel = AtomicBool::new(false);
    let logs = Logs::new(root, &cancel).unwrap();
    let mut rules = Vec::new();
    let mut warnings = Vec::new();
    let events = boot::collect(&logs, &mut rules, &mut warnings).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    (events, rules)
}
const ACT: &str = "2026-09-01T12:01:25.350000+08:00 NAS-TEST dhclient[100]: bound to 192.0.2.10 -- renewal in 36000 seconds.\n";
const BOOT: &str = "2026-09-01T20:33:40.720000+08:00 NAS-TEST kernel: [    0.000000] Linux version 6.18.15 #1 SMP\n";
const RECOVERY: &str = "2026-09-01T20:33:40.735000+08:00 NAS-TEST kernel: [    3.735263] EXT4-fs (mmcblk0p3): recovery complete\n";

#[test]
fn gzip_rotations_are_read_in_order_and_plain_copies_are_not_double_counted() {
    use std::io::Write;
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "log/syslog", BOOT);
    let old = BOOT.replace("2026-09-01", "2026-08-31");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(old.as_bytes()).unwrap();
    fs::write(
        root.path().join("log/syslog.2.GZ"),
        encoder.finish().unwrap(),
    )
    .unwrap();
    write(root.path(), "log/syslog.2", &old);
    let (events, _) = events(root.path());
    assert_eq!(events.iter().filter(|e| e.kind == "开机").count(), 2);
    assert!(events.last().unwrap().time.starts_with("2026-08-31"));
}
fn recovery_case(before: &str, after: &str, reason: &str) -> BootEvent {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "log/syslog", &format!("{before}{BOOT}{after}"));
    if !reason.is_empty() {
        write(
            dir.path(),
            "pstore/ug_reset_reason.log",
            &format!("# collected_at: 2026-09-01 20:33:41 CST\n Reason {reason}\n"),
        );
    }
    events(dir.path())
        .0
        .into_iter()
        .find(|e| e.kind == "开机")
        .unwrap()
}
#[test]
fn system_recovery_requires_joint_same_source_evidence_not_unknown_or_nul_alone() {
    for (before, after, reason, want) in [
        (ACT.into(), RECOVERY.into(), "unknown", true),
        (ACT.into(), RECOVERY.into(), "", true),
        (
            format!("{ACT}{}", "\0".repeat(1223)),
            RECOVERY.into(),
            "unknown",
            true,
        ),
        (
            ACT.into(),
            RECOVERY.replace("mmcblk0p3", "mmcblk0p6"),
            "unknown",
            true,
        ),
        (
            ACT.into(),
            RECOVERY.replace("mmcblk0p3", "mmcblk0p7"),
            "unknown",
            true,
        ),
        (
            format!("{ACT}{}", "\0".repeat(1223)),
            String::new(),
            "unknown",
            false,
        ),
        (ACT.into(), String::new(), "unknown", false),
        (ACT.into(), String::new(), "", false),
        (format!("{ACT}{RECOVERY}"), String::new(), "unknown", true),
        (String::new(), RECOVERY.into(), "unknown", false),
        (
            ACT.replace("dhclient[100]:", "kernel:"),
            RECOVERY.into(),
            "unknown",
            false,
        ),
        (
            ACT.replace(
                "dhclient[100]: bound to 192.0.2.10 -- renewal in 36000 seconds.",
                "avahi-daemon[100]: Got SIGTERM, quitting",
            ),
            RECOVERY.into(),
            "unknown",
            false,
        ),
        (
            ACT.into(),
            RECOVERY.replace("mmcblk0p3", "dm-0"),
            "unknown",
            false,
        ),
        (
            ACT.into(),
            RECOVERY.replace("mmcblk0p3", "mmcblk0p8"),
            "unknown",
            false,
        ),
        (
            ACT.into(),
            RECOVERY.replace("3.735263", "3600.735263"),
            "unknown",
            false,
        ),
        (
            ACT.into(),
            RECOVERY.replace("20:33:40.735000", "21:33:40.735000"),
            "unknown",
            false,
        ),
        (
            format!(
                "{}{ACT}",
                RECOVERY.replace("20:33:40.735000", "10:33:40.735000")
            ),
            String::new(),
            "unknown",
            false,
        ),
        (
            format!(
                "{ACT}2026-09-01T12:02:00.000000+08:00 NAS-TEST shutdown: -----do poweroff proc info-----\n"
            ),
            RECOVERY.into(),
            "unknown",
            false,
        ),
        (
            format!("{ACT}2026-09-01T12:02:05.000000+08:00 NAS-TEST kernel: reboot: Power down\n"),
            RECOVERY.into(),
            "unknown",
            false,
        ),
        (
            format!("{ACT}reboot: Power down\n"),
            RECOVERY.into(),
            "unknown",
            false,
        ),
        (ACT.into(), RECOVERY.into(), "poweroff", false),
        (ACT.into(), RECOVERY.into(), "normal_reboot", false),
    ] {
        let event = recovery_case(&before, &after, reason);
        assert_eq!(
            event.abnormal, want,
            "{before}\n{after}\n{reason}\n{event:?}"
        );
        if want {
            for part in [
                "疑似异常关机（原因未定）",
                "前次用户态运行：log/syslog:",
                "本次启动系统分区日志恢复：log/syslog:",
                "日志间隔不等同故障发生时刻",
            ] {
                assert!(event.abnormal_evidence.contains(part), "{event:?}");
            }
        } else {
            assert!(event.abnormal_evidence.is_empty());
        }
    }
}
#[test]
fn rotated_sources_merge_only_within_the_same_capture_root() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "log/syslog.1", ACT);
    write(dir.path(), "log/syslog", &format!("{BOOT}{RECOVERY}"));
    let result = events(dir.path()).0;
    assert_eq!(result.len(), 1);
    assert!(result[0].abnormal_evidence.contains("log/syslog.1:1"));
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a/syslog", &format!("{ACT}{BOOT}"));
    write(dir.path(), "b/syslog", &format!("{BOOT}{RECOVERY}"));
    let result = events(dir.path()).0;
    assert_eq!(result.len(), 2);
    assert!(result.iter().all(|e| !e.abnormal));
}
#[test]
fn next_boot_recovery_does_not_flow_back_and_arm_banners_merge() {
    let dir = tempfile::tempdir().unwrap();
    let next = BOOT.replace("20:33:40.720000", "20:34:00.720000");
    let recovery = RECOVERY.replace("20:33:40.735000", "20:34:00.735000");
    write(
        dir.path(),
        "log/syslog",
        &format!("{ACT}{BOOT}{next}{recovery}"),
    );
    let result = events(dir.path()).0;
    assert_eq!(result.len(), 2);
    assert!(result.iter().all(|e| !e.abnormal));
    write(
        dir.path(),
        "log/syslog",
        &format!(
            "{BOOT}2026-09-01T20:33:40.730000+08:00 NAS-TEST kernel: Booting Linux on physical CPU 0x0\n"
        ),
    );
    assert_eq!(events(dir.path()).0.len(), 1);
}
#[test]
fn shutdown_markers_ups_tails_and_contradicting_service_restart_are_distinct() {
    for marker in [
        "-----do /sbin/shutdown proc info-----",
        "Executing automatic power-fail shutdown",
        "powerkey: stage1 signal PID1 for systemd poweroff",
        "storageStop: blkdeactivate complete",
        "reboot: Power down",
        "btn_monitor,btn:0,val:1",
    ] {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "log/syslog",
            &format!("2026-09-01T20:30:00+08:00 NAS-TEST shutdown: {marker}\n{BOOT}"),
        );
        let result = events(dir.path()).0;
        assert!(!result[0].abnormal, "{marker}");
    }
    let dir = tempfile::tempdir().unwrap();
    let mut tail =
        "2026-09-01T20:30:00+08:00 NAS-TEST nut-monitor: Executing automatic power-fail shutdown\n"
            .to_owned();
    for _ in 0..211 {
        tail.push_str("2026-09-01T20:30:05+08:00 NAS-TEST avahi-daemon: Leaving mDNS\n");
    }
    write(dir.path(), "log/syslog", &format!("{tail}{BOOT}"));
    assert!(!events(dir.path()).0[0].abnormal);
    let first = BOOT.replace("20:33:40.720000", "19:33:40.720000");
    write(
        dir.path(),
        "log/syslog",
        &format!(
            "{first}2026-09-01T20:00:00+08:00 NAS-TEST avahi-daemon: Got SIGTERM, quitting\n2026-09-01T20:00:05+08:00 NAS-TEST avahi-daemon: starting up\n{BOOT}"
        ),
    );
    assert!(events(dir.path()).0[0].abnormal);
}
#[test]
fn notification_generation_time_is_deduplicated_and_stale_replay_not_bound() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "log/syslog", BOOT);
    let seconds = nasdiag_tauri::structured::time_key("2026-09-01T20:34:00+08:00") / 1_000_000_000;
    let body = format!(
        "2026-09-01T20:34:00+08:00 SendMessage req body:\"abnormal_shutdown\" time:{seconds}\n2026-09-01T20:35:00+08:00 SendMessage req body:\"abnormal_shutdown\" time:{seconds}\n"
    );
    write(dir.path(), "appLog/entry_serv.slog", &body);
    let (result, rules) = events(dir.path());
    assert!(result[0].abnormal);
    let rule = rules
        .iter()
        .find(|r| r.rule.keyword.term == "abnormal_shutdown")
        .unwrap();
    assert_eq!(rule.count, 1);
    assert_eq!(rule.matches[0].line_no, 1);
    write(
        dir.path(),
        "appLog/entry_serv.slog",
        &format!(
            "2026-09-01T20:35:00+08:00 SendMessage req body:\"abnormal_shutdown\" time:{seconds}\n"
        ),
    );
    let (result, rules) = events(dir.path());
    assert!(!result[0].abnormal);
    assert_eq!(rules[0].count, 1);
}
#[test]
fn naive_notification_requires_same_day_unique_source_offset() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "log/syslog", BOOT);
    let seconds = nasdiag_tauri::structured::time_key("2026-09-01T20:34:00+08:00") / 1_000_000_000;
    write(
        dir.path(),
        "appLog/entry_serv.slog",
        &format!("2026-09-01 20:34:00 SendMessage req body:\"abnormal_shutdown\" time:{seconds}\n"),
    );
    assert!(events(dir.path()).0[0].abnormal);
    write(
        dir.path(),
        "log/syslog.1",
        "2026-09-01T10:00:00+07:00 NAS-TEST kernel: other time zone\n",
    );
    assert!(!events(dir.path()).0[0].abnormal);
    // .0 只参与通知时区核对，常规时间线不扫描它。
    std::fs::rename(
        dir.path().join("log/syslog.1"),
        dir.path().join("log/syslog.0"),
    )
    .unwrap();
    assert!(!events(dir.path()).0[0].abnormal);
}
#[test]
fn pstore_panic_keeps_raw_evidence_and_does_not_guess_boot_time() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "log/syslog", BOOT);
    write(
        dir.path(),
        "pstore/klog_1.log",
        "Kernel panic - not syncing: synthetic test\ntrace line <script>\n",
    );
    let (result, rules) = events(dir.path());
    assert!(!result[0].abnormal);
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].matches[0].context, ["trace line <script>"]);
    assert!(boot::iso("2026-09-01T20:33:40.720000+0800 NAS-TEST kernel: ok").is_some());
    assert!(boot::iso("2026-09-01T20:33:40 kernel: missing offset").is_none());
    assert_eq!(
        boot::iso("bad 2026-08-18T23:00:30.126438+0202invalid 2026-08-18T23:00:30.126438+02:00 kernel: next")
            .unwrap()
            .0,
        "2026-08-18T23:00:30.126438+02:00"
    );
    assert!(boot::iso("2026-09-01T20:33:40+25:00 NAS-TEST kernel: invalid offset").is_none());
}
