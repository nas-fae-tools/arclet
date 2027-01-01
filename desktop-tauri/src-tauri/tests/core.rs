use flate2::{Compression, write::GzEncoder};
use nasdiag_tauri::{analyzer, engine::Engine, paths};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

const SAMPLE: &str = "2026-10-05 10:00:00 kernel: BUG: kernel NULL pointer dereference\n";

fn write_archive(path: &Path, members: &[(&str, &[u8])]) {
    let writer = GzEncoder::new(fs::File::create(path).unwrap(), Compression::default());
    let mut archive = tar::Builder::new(writer);
    for (name, bytes) in members {
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o644);
        header.set_size(bytes.len() as u64);
        header.set_cksum();
        archive.append_data(&mut header, name, *bytes).unwrap();
    }
    archive.into_inner().unwrap().finish().unwrap();
}
fn analyze(path: &Path) -> Result<analyzer::Analysis, String> {
    analyzer::analyze(path, &AtomicBool::new(false), |_| {})
}
fn finish(engine: &Engine, count: usize) -> serde_json::Value {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let snapshot = engine.snapshot();
        let tasks = snapshot["tasks"].as_array().unwrap();
        if tasks.len() == count
            && tasks
                .iter()
                .all(|t| !["running", "waiting"].contains(&t["state"].as_str().unwrap()))
        {
            return snapshot;
        }
        assert!(Instant::now() < until, "真实 Rust 队列超时");
        thread::sleep(Duration::from_millis(10));
    }
}
fn string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn real_tgz_scan_uses_embedded_rules_and_original_report_assets() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("diag_中文.TAR.GZ");
    write_archive(&archive, &[("./log/kern.log", SAMPLE.as_bytes())]);
    let result = analyze(&archive).unwrap();
    assert_eq!(result.files, 1);
    assert!(result.issues > 0);
    assert_eq!(result.output, dir.path().join("diag_中文"));
    let report = fs::read_to_string(result.report).unwrap();
    assert!(report.contains("空指针引用，内存或者程序bug"));
    assert!(report.contains(SAMPLE.trim()));
    assert!(report.contains("第 1 行"));
    assert!(!report.contains(analyzer::SCOPE));
    assert!(report.contains(concat!(
        "</header>\n",
        r#"<div class="report-tools"><div class="chapter-bar"><nav class="toc""#
    )));
    assert!(report.contains(include_str!("../assets/report.css")));
    assert!(report.contains(include_str!("../assets/report.js")));
}

#[test]
fn evidence_pages_preserve_escaped_logs_and_split_only_between_groups() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("log")).unwrap();
    for count in [1, 50, 51, 100, 101] {
        // 纯数字后缀会被归一化为同一组，使用不同的进程名区分页边界。
        let mut log = String::new();
        for i in 0..count {
            let name = char::from_u32(0x4e00 + i).unwrap();
            log.push_str(&format!("2026-10-05T10:00:00+08:00 TEST earlyoom: sending SIGKILL to {name} </noscript><img>\n"));
        }
        fs::write(dir.path().join("log/syslog"), log).unwrap();
        let report = fs::read_to_string(analyze(dir.path()).unwrap().report).unwrap();
        let pages = report
            .split_once(&format!(r#"class="evidence-pages" data-groups="{count}">"#))
            .unwrap()
            .1
            .split_once("</noscript></div>")
            .unwrap()
            .0;
        let sizes: Vec<_> = pages
            .split("<noscript>")
            .skip(1)
            .map(|page| page.matches(r#"<div class="match">"#).count())
            .collect();
        assert_eq!(
            sizes,
            (0..count as usize)
                .step_by(50)
                .map(|n| (count as usize - n).min(50))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            pages.matches("&lt;/noscript&gt;&lt;img&gt;").count(),
            count as usize
        );
        assert!(!pages.contains("<img>"));
    }
}

#[test]
fn boot_pages_keep_every_timestamp_at_the_page_boundary() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("log")).unwrap();
    let mut log = String::new();
    for day in 0..51 {
        log.push_str(&format!(
            "2026-{:02}-{:02}T10:00:00+08:00 NAS-TEST kernel: [ 0.000000] Linux version test\n",
            8 + day / 31,
            1 + day % 31
        ));
        if day < 49 {
            continue;
        }
        fs::write(dir.path().join("log/syslog"), &log).unwrap();
        let report = fs::read_to_string(analyze(dir.path()).unwrap().report).unwrap();
        let boots = report.split_once(r#"id="boot-records""#).unwrap().1;
        let pages = boots.split_once("</details>").unwrap().0;
        let sizes: Vec<_> = pages
            .split("<noscript>")
            .skip(1)
            .map(|page| page.matches(r#"class="boot-time-copy""#).count())
            .collect();
        assert_eq!(sizes, if day == 49 { vec![50] } else { vec![50, 1] });
    }
}

#[test]
fn boot_report_warns_in_the_collapsed_summary() {
    const ACTIVITY: &str =
        "2026-10-05T01:00:00+08:00 NAS-TEST dhclient[100]: bound to 192.0.2.10\n";
    const BOOT: &str =
        "2026-10-05T10:00:00+08:00 NAS-TEST kernel: [ 0.000000] Linux version test\n";
    const RECOVERY: &str = "2026-10-05T10:00:01+08:00 NAS-TEST kernel: [ 3.735263] EXT4-fs (mmcblk0p3): recovery complete\n";
    const RISK: &str =
        "2026-10-05T10:00:02+08:00 NAS-TEST systemd[1]: Started shutdown.service - Auto Shutdown\n";

    for (abnormal, risk) in [(false, false), (false, true), (true, false), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("log")).unwrap();
        let mut syslog = String::new();
        if abnormal {
            syslog.push_str(ACTIVITY);
        }
        syslog.push_str(BOOT);
        if abnormal {
            syslog.push_str(RECOVERY);
        }
        if risk {
            syslog.push_str(RISK);
        }
        fs::write(dir.path().join("log/syslog"), syslog).unwrap();

        let report = fs::read_to_string(analyze(dir.path()).unwrap().report).unwrap();
        let (before, after) = report.split_once(r#" id="boot-records""#).unwrap();
        let opening = before.rsplit_once("<details").unwrap().1;
        let summary = after.split_once("</summary>").unwrap().0;
        let expected_class = if abnormal {
            "fold-disk fault"
        } else {
            "fold-disk"
        };
        assert_eq!(opening, format!(r#" class="{expected_class}""#));
        assert!(summary.starts_with("><summary>"));
        assert!(summary.contains(&format!(
            "异常 {} 次 · 风险服务 {} 次",
            usize::from(abnormal),
            usize::from(risk)
        )));
        assert_eq!(summary.contains('⚠'), abnormal || risk);
        assert!(summary.contains(r#"<span class="cnt">1 条</span>"#));
        assert_eq!(summary.contains(r#"class="fic""#), abnormal);
        assert_eq!(summary.contains("color:#b45309"), risk && !abnormal);
    }
}

#[test]
fn raw_evidence_is_escaped_and_distinct_devices_are_retained() {
    let dir = tempfile::tempdir().unwrap();
    let body = format!(
        "{SAMPLE}2026-10-05 10:00:01 kernel: BUG: kernel NULL pointer dereference <script>bad()</script> ata2\n"
    );
    fs::write(dir.path().join("kern.log"), body).unwrap();
    let scan = analyzer::scan(dir.path(), &AtomicBool::new(false)).unwrap();
    let rule = scan
        .rules
        .iter()
        .find(|r| r.rule.keyword.term == "BUG: kernel NULL pointer dereference")
        .unwrap();
    assert_eq!(rule.count, 2);
    assert_eq!(rule.matches.len(), 2);
    let result = analyze(dir.path()).unwrap();
    let report = fs::read_to_string(result.report).unwrap();
    assert!(report.contains("&lt;script&gt;bad()&lt;/script&gt;"));
    assert!(!report.contains("<script>bad()</script>"));
}

#[test]
fn nested_gzip_scans_decompressed_line_numbers_without_writing_copies() {
    let dir = tempfile::tempdir().unwrap();
    let compressed = dir.path().join("kern.log.1.gz");
    let mut writer = GzEncoder::new(
        fs::File::create(&compressed).unwrap(),
        Compression::default(),
    );
    write!(writer, "ordinary\n{SAMPLE}").unwrap();
    writer.finish().unwrap();
    let scan = analyzer::scan(dir.path(), &AtomicBool::new(false)).unwrap();
    assert_eq!(scan.files, 1);
    assert!(
        scan.rules
            .iter()
            .flat_map(|r| &r.matches)
            .all(|m| m.line_no == 2)
    );
    assert!(!dir.path().join("kern.log.1").exists());
}

#[test]
fn crc_corruption_fails_and_does_not_publish_partial_extraction() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("diag_bad.tgz");
    write_archive(&archive, &[("kern.log", SAMPLE.as_bytes())]);
    let mut bytes = fs::read(&archive).unwrap();
    let pos = bytes.len() - 8;
    bytes[pos] ^= 0xff;
    fs::write(&archive, bytes).unwrap();
    assert!(analyze(&archive).is_err());
    assert!(!dir.path().join("diag_bad").exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn corrupt_inner_gzip_is_skipped_with_warning_and_other_sources_are_analyzed() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("diag_inner.tgz.temp");
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(SAMPLE.as_bytes()).unwrap();
    let mut corrupt = gz.finish().unwrap();
    let crc = corrupt.len() - 8;
    corrupt[crc] ^= 0xff;
    write_archive(
        &archive,
        &[
            ("capture/log/kern.log", SAMPLE.as_bytes()),
            ("capture/log/kern.log.1.gz", &corrupt),
            ("capture/appLog/cloud_serv.slog.4.gz", &corrupt),
        ],
    );
    let result = analyze(&archive).unwrap();
    assert_eq!(result.files, 1, "损坏文件不能贡献部分证据");
    let report = fs::read_to_string(&result.report).unwrap();
    assert!(report.contains(SAMPLE.trim()));
    assert!(report.contains("已跳过损坏的压缩日志"));
    assert!(report.contains("cloud_serv.slog.4.gz"));
    assert!(report.contains("kern.log.1.gz"));
    assert!(result.output.join("capture/log/kern.log.1.gz").is_file());
    assert!(!result.output.join("capture/log/kern.log.1").exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn new_extraction_analyzes_generated_gzip_plaintext_and_preserves_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("diag_rotations.tgz");
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(SAMPLE.as_bytes()).unwrap();
    let compressed = gz.finish().unwrap();
    write_archive(
        &archive,
        &[
            ("capture/log/kern.log.2.gz", &compressed),
            ("capture/log/kern.log.3.GZ", &compressed),
            ("capture/log/kern.log.3", b"existing plaintext"),
        ],
    );
    let ready_to_scan = std::cell::Cell::new(false);
    let result = analyzer::analyze(&archive, &AtomicBool::new(false), |stage| {
        if stage == "正在扫描日志" {
            let staging = fs::read_dir(dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|path| {
                    path.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(".nasdiag-rust-")
                })
                .unwrap();
            assert_eq!(
                fs::read(staging.join("capture/log/kern.log.2")).unwrap(),
                SAMPLE.as_bytes()
            );
            ready_to_scan.set(true);
        }
    })
    .unwrap();
    assert!(ready_to_scan.get());
    let log = result.output.join("capture/log");
    assert_eq!(fs::read(log.join("kern.log.2")).unwrap(), SAMPLE.as_bytes());
    assert_eq!(fs::read(log.join("kern.log.2.gz")).unwrap(), compressed);
    assert_eq!(
        fs::read(log.join("kern.log.3")).unwrap(),
        b"existing plaintext"
    );
    assert_eq!(result.files, 2);
    let report = fs::read_to_string(&result.report).unwrap();
    assert!(report.contains("capture/log/kern.log.2 : 第 1 行"));
    assert!(!report.contains("capture/log/kern.log.2.gz"));
    assert!(!report.contains("capture/log/kern.log.3.GZ"));
    assert!(!report.contains("capture/log/kern.log.3 : 第 1 行"));
    assert_eq!(
        analyzer::scan(&result.output, &AtomicBool::new(false))
            .unwrap()
            .files,
        2
    );
}

#[test]
fn failures_and_cancellation_after_extraction_leave_no_retry_directories() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("diag_failure.tgz");
    let existing = dir.path().join("diag_failure");
    fs::create_dir(&existing).unwrap();
    fs::write(existing.join("keep.txt"), "existing result").unwrap();
    // report 被同名普通文件占用，复现解包成功、写报告失败的生命周期。
    write_archive(
        &archive,
        &[("report", b"occupied"), ("kern.log", SAMPLE.as_bytes())],
    );
    for _ in 0..3 {
        assert!(analyze(&archive).is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
    write_archive(&archive, &[("kern.log", SAMPLE.as_bytes())]);
    for stop_at in [
        "正在扫描日志",
        "正在解析设备、磁盘与硬件诊断",
        "正在生成诊断报告",
    ] {
        let cancel = AtomicBool::new(false);
        assert!(
            analyzer::analyze(&archive, &cancel, |stage| {
                if stage == stop_at {
                    cancel.store(true, Ordering::SeqCst);
                }
            })
            .is_err()
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
    let result = analyze(&archive).unwrap();
    assert_eq!(result.output, dir.path().join("diag_failure_rust2"));
    let html = fs::read_to_string(&result.report).unwrap();
    assert!(!html.contains(".nasdiag-rust-"));
    assert!(html.contains(&result.output.to_string_lossy().to_string()));
    assert_eq!(
        fs::read_to_string(existing.join("keep.txt")).unwrap(),
        "existing result"
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
}

#[test]
fn output_created_during_analysis_is_preserved_and_own_staging_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("diag_race.tgz");
    let output = dir.path().join("diag_race");
    write_archive(&archive, &[("kern.log", SAMPLE.as_bytes())]);
    let result = analyzer::analyze(&archive, &AtomicBool::new(false), |stage| {
        if stage == "正在扫描日志" {
            fs::create_dir(&output).unwrap();
            fs::write(output.join("keep"), "other process").unwrap();
        }
    });
    assert!(result.err().unwrap().contains("已被占用"));
    assert_eq!(
        fs::read_to_string(output.join("keep")).unwrap(),
        "other process"
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn malicious_windows_paths_are_rejected_and_archive_links_are_not_created() {
    for path in [
        "../outside",
        "a/../../outside",
        "/absolute",
        r"C:\outside",
        r"a\..\outside",
        "a:stream",
        "a./file",
        "NUL.txt",
        "com1",
        "folder/aux",
        "a/file ",
        r"\\server\share\file",
    ] {
        assert!(paths::archive_member(path).is_err(), "{path}");
    }
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("diag_link.tgz");
    let writer = GzEncoder::new(fs::File::create(&archive).unwrap(), Compression::default());
    let mut tar = tar::Builder::new(writer);
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o777);
    header.set_size(0);
    header.set_entry_type(tar::EntryType::Symlink);
    header.set_link_name("../outside").unwrap();
    header.set_cksum();
    tar.append_data(&mut header, "evil", &[][..]).unwrap();
    tar.into_inner().unwrap().finish().unwrap();
    let result = analyze(&archive).unwrap();
    assert_eq!(result.files, 0);
    assert!(!dir.path().join("diag_link/evil").exists());
}

#[test]
fn ugos_leaf_trailing_dot_follows_windows_name_but_alias_collision_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("diag_dot.tgz");
    write_archive(
        &archive,
        &[
            ("capture/samba/log.", b"ordinary samba log"),
            ("capture/log/kern.log", SAMPLE.as_bytes()),
        ],
    );
    let result = analyze(&archive).unwrap();
    assert_eq!(
        fs::read(result.output.join("capture/samba/log")).unwrap(),
        b"ordinary samba log"
    );
    let collision = dir.path().join("diag_collision.tgz");
    write_archive(
        &collision,
        &[
            ("capture/samba/log.", b"first"),
            ("capture/samba/log", b"second"),
        ],
    );
    assert!(analyze(&collision).err().unwrap().contains("名称冲突"));
    assert!(!dir.path().join("diag_collision").exists());
}

#[test]
fn archives_preserve_unrelated_outputs_and_directory_analysis_replaces_the_report() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("diag_existing.tgz");
    write_archive(&archive, &[("kern.log", SAMPLE.as_bytes())]);
    let old = dir.path().join("diag_existing");
    fs::create_dir_all(old.join("report")).unwrap();
    fs::write(old.join("report/report.html"), "旧版报告原样").unwrap();
    let result = analyze(&archive).unwrap();
    assert_eq!(result.output, dir.path().join("diag_existing_rust2"));
    assert_eq!(
        fs::read_to_string(old.join("report/report.html")).unwrap(),
        "旧版报告原样"
    );
    let updated = analyze(&old).unwrap();
    assert_eq!(updated.report, old.join("report/report.html"));
    assert!(
        fs::read_to_string(&updated.report)
            .unwrap()
            .contains("系统日志分析报告")
    );
}

#[test]
fn queue_continues_after_bad_input_and_history_never_replays_work() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("diag_good.tgz");
    let bad = dir.path().join("diag_bad.tgz");
    write_archive(&good, &[("kern.log", SAMPLE.as_bytes())]);
    fs::write(&bad, "broken").unwrap();
    let data = dir.path().join("data");
    let engine = Engine::start(&data, |_| {}).unwrap();
    assert!(
        Engine::start(&data, |_| {}).is_err(),
        "同一数据目录不能并发写入"
    );
    engine.config("none").unwrap();
    let ids = engine.enqueue(&[string(&bad), string(&good)]).unwrap();
    assert_eq!(ids.len(), 2);
    let snapshot = finish(&engine, 2);
    assert_eq!(snapshot["tasks"][0]["state"], "failed");
    assert_eq!(snapshot["tasks"][1]["state"], "succeeded");
    assert!(engine.result_path(&ids[1], true).is_ok());
    let report = engine.result_path(&ids[1], true).unwrap();
    fs::write(&report, "外部替换报告").unwrap();
    assert!(engine.result_path(&ids[1], true).is_err());
    engine.shutdown();
    let restored = Engine::start(&data, |_| {}).unwrap();
    let snapshot = restored.snapshot();
    assert_eq!(snapshot["tasks"].as_array().unwrap().len(), 2);
    assert!(
        snapshot["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["historical"] == true)
    );
    assert_eq!(snapshot["config"]["open_mode"], "none");
    restored.remove(&[ids[1].clone()]).unwrap();
    assert!(report.exists());
    assert!(good.exists());
    restored.shutdown();
}

#[test]
fn path_fragment_rules_match_when_selecting_the_fragment_directory_itself() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("xunlei");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("etm.xlog"), "2026-10-05 10:00:00 i/o timeout\n").unwrap();
    let scan = analyzer::scan(&root, &AtomicBool::new(false)).unwrap();
    assert!(
        scan.rules
            .iter()
            .any(|r| r.rule.file == "xunlei/etm" && r.count == 1)
    );
    let archive_dir = dir.path().join("archives");
    fs::create_dir(&archive_dir).unwrap();
    let archive = archive_dir.join("xunlei.tgz");
    write_archive(
        &archive,
        &[("etm.xlog", b"2026-10-05 10:00:00 i/o timeout\n")],
    );
    assert!(
        analyze(&archive).unwrap().issues > 0,
        "暂存路径不能改变规则归属"
    );
}

#[test]
fn invalid_batch_is_atomic_and_shutdown_waits_for_actual_worker() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("diag_good.tgz");
    write_archive(&good, &[("kern.log", SAMPLE.as_bytes())]);
    let engine = Engine::start(&dir.path().join("data"), |_| {}).unwrap();
    assert!(
        engine
            .enqueue(&[string(&good), string(&dir.path().join("missing.tgz"))])
            .is_err()
    );
    assert!(engine.snapshot()["tasks"].as_array().unwrap().is_empty());
    engine.enqueue(&[string(&good)]).unwrap();
    engine.shutdown();
    let snapshot = engine.snapshot();
    assert!(
        snapshot["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| !["waiting", "running"].contains(&t["state"].as_str().unwrap()))
    );
    let cancel = AtomicBool::new(true);
    assert!(analyzer::analyze(&good, &cancel, |_| {}).is_err());
    cancel.store(false, Ordering::SeqCst);
}

#[test]
fn explicit_file_and_directory_discovery_keep_different_semantics() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("Temp")).unwrap();
    for name in [
        "renamed.tgz",
        "diag_a.tar.gz",
        "diag_B.tgz",
        "Temp/diag_ignored.tgz",
    ] {
        fs::write(dir.path().join(name), "fixture").unwrap();
    }
    let cancel = AtomicBool::new(false);
    assert_eq!(
        analyzer::archive_inputs(&[string(dir.path())], &cancel)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        analyzer::archive_inputs(&[string(&dir.path().join("renamed.tgz"))], &cancel)
            .unwrap()
            .len(),
        1
    );
    let renamed = dir.path().join("hash.tgz");
    write_archive(&renamed, &[("diag_device/log/kern.log", SAMPLE.as_bytes())]);
    assert_eq!(
        analyzer::archive_inputs(&[string(dir.path())], &cancel)
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        analyzer::archive_output(&PathBuf::from("D:/diag_x.TAR.GZ")),
        PathBuf::from("D:/diag_x")
    );
}

#[test]
fn cancellation_between_stages_stops_before_report_writes() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("kern.log"), SAMPLE).unwrap();
    let cancel = AtomicBool::new(false);
    let result = analyzer::analyze(dir.path(), &cancel, |stage| {
        if stage == "正在扫描日志" {
            cancel.store(true, Ordering::SeqCst);
        }
    });
    assert!(result.is_err());
    assert!(!dir.path().join("report").exists());
    assert_eq!(
        fs::read_to_string(dir.path().join("kern.log")).unwrap(),
        SAMPLE
    );
}
