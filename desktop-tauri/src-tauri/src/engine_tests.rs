use super::*;
use flate2::{Compression, write::GzEncoder};
use std::{os::windows::fs::OpenOptionsExt, sync::atomic::AtomicUsize, time::Duration};

fn sample(path: &Path, body: &str) {
    let writer = GzEncoder::new(fs::File::create(path).unwrap(), Compression::default());
    let mut archive = tar::Builder::new(writer);
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o644);
    header.set_size(body.len() as u64);
    header.set_cksum();
    archive
        .append_data(&mut header, "diag_synthetic/log/kern.log", body.as_bytes())
        .unwrap();
    archive.into_inner().unwrap().finish().unwrap();
}
fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
// 缩短的测试时钟只存在于私有构造入口，产品的 2/6/60 秒及 30 分钟不开放为配置。
fn timing() -> Timings {
    Timings {
        stable: Duration::from_millis(80),
        temporary: Duration::from_millis(200),
        readable_retry: Duration::from_millis(20),
        retry: Duration::from_millis(30),
        maintenance: Duration::from_millis(10),
        reconcile: Duration::from_millis(200),
        fallback: Duration::from_millis(30),
        timeout: Duration::from_secs(10),
        native: true,
    }
}
fn engine(data: &Path) -> Arc<Engine> {
    Engine::start_with(data, |_| {}, timing(), analyzer::analyze_job).unwrap()
}
struct Running(Arc<Engine>);
impl Drop for Running {
    fn drop(&mut self) {
        self.0.shutdown();
    }
}
fn wait(engine: &Engine, condition: impl Fn(&Value) -> bool) -> Value {
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        let state = engine.snapshot();
        if condition(&state) {
            return state;
        }
        assert!(Instant::now() < until, "等待真实引擎状态超时：{state}");
        thread::sleep(Duration::from_millis(5));
    }
}
fn ready(engine: &Engine) {
    wait(engine, |s| {
        s["monitor"]["folders"]
            .as_array()
            .is_some_and(|f| !f.is_empty() && f.iter().all(|f| f["state"] == "ready"))
    });
}
fn finish(engine: &Engine, count: usize) -> Value {
    wait(engine, |s| {
        s["tasks"].as_array().is_some_and(|tasks| {
            tasks.len() == count
                && tasks.iter().all(|t| {
                    t["waiting_retry"] == false
                        && !["waiting", "running", "deferred"]
                            .contains(&t["state"].as_str().unwrap())
                })
        })
    })
}
fn monitor(engine: &Engine, root: &Path, enabled: bool) {
    engine
        .configure(ConfigPatch {
            watch_dirs: Some(vec![text(root)]),
            monitor_enabled: Some(enabled),
            open_mode: Some("none".into()),
            ..Default::default()
        })
        .unwrap();
    ready(engine);
}

#[test]
fn locating_log_directory_uses_the_same_capture_boundary_as_storage() {
    let output = tempfile::tempdir().unwrap();
    let capture = output.path().join("capture");
    for name in ["log/syslog.2.gz", "log_serv/storage_serv.slog"] {
        let path = capture.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "synthetic evidence").unwrap();
    }
    let stop = AtomicBool::new(false);
    assert_eq!(
        capture_directory(output.path(), &stop).unwrap(),
        Some(capture)
    );
    fs::create_dir_all(output.path().join("another/log")).unwrap();
    fs::write(
        output.path().join("another/log/kern.log"),
        "separate capture",
    )
    .unwrap();
    assert_eq!(capture_directory(output.path(), &stop).unwrap(), None);
}

#[test]
fn client_zip_details_return_only_the_registered_result_directory() {
    use std::io::Write;

    let fixture = tempfile::tempdir().unwrap();
    let engine = Running(engine(&fixture.path().join("state")));
    let root = fixture.path();
    let windows = root.join("windows.zip");
    let generic = root.join("generic.zip");
    for (path, names) in [
        (
            &windows,
            &[
                "logs/mainprocess_win32_1.log",
                "logs/ugreennaspro_win32_1.log",
            ][..],
        ),
        (&generic, &["logs/unknown.log"][..]),
    ] {
        let mut archive = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for name in names {
            archive
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(b"UGREEN NAS synthetic log").unwrap();
        }
        archive.finish().unwrap();
    }
    let firmware = root.join("diag_synthetic.tgz");
    sample(&firmware, "synthetic test");
    let ids = engine
        .0
        .enqueue(&[text(&windows), text(&generic), text(&firmware)])
        .unwrap();
    let snapshot = finish(&engine.0, 3);
    let tasks = snapshot["tasks"].as_array().unwrap();
    for (id, log_type) in ids.iter().zip(["PC", "", "固件"]) {
        let task = tasks
            .iter()
            .find(|task| task["id"].as_str() == Some(id))
            .unwrap();
        assert_eq!(task["state"], "succeeded");
        assert_eq!(task["log_type"], log_type);
        let output = engine.0.result_path(id, false).unwrap();
        let expected = if log_type == "固件" {
            output.join("diag_synthetic")
        } else {
            output
        };
        assert_eq!(
            engine.0.source_details(id, false).unwrap()["directory"],
            json!(expected)
        );
    }

    {
        let mut state = engine.0.lock_state();
        for task in &mut state.tasks {
            if ids[..2].contains(&task.id) {
                task.historical = true;
                task.log_type = "PC".into();
            }
        }
    }
    for (id, can_decode) in ids.iter().zip([false, true]) {
        assert_eq!(
            engine.0.source_details(id, true).unwrap()["legacy_zip_can_decode"],
            can_decode
        );
    }

    let output = engine.0.result_path(&ids[0], false).unwrap();
    fs::remove_file(&windows).unwrap();
    assert_eq!(
        engine.0.source_details(&ids[0], false).unwrap()["directory"],
        json!(output)
    );
    fs::rename(&output, root.join("old-result")).unwrap();
    fs::create_dir(&output).unwrap();
    assert!(engine.0.source_details(&ids[0], false).unwrap()["directory"].is_null());
}

#[test]
fn cleanup_schedule_follows_the_worker_and_retention_changes_keep_its_deadline() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("watch");
    fs::create_dir(&root).unwrap();
    let (send, events) = std::sync::mpsc::channel();
    let engine = Engine::start_with(
        &fixture.path().join("state"),
        move |event| {
            if event["event"] == "cleanup_schedule" {
                let _ = send.send(event["data"].clone());
            }
        },
        timing(),
        analyzer::analyze_job,
    )
    .unwrap();
    let owner = Running(engine.clone());
    engine
        .configure(ConfigPatch {
            watch_dirs: Some(vec![text(&root)]),
            cleanup_enabled: Some(true),
            ..Default::default()
        })
        .unwrap();
    let earliest = now() + 900_000;
    let worker = thread::spawn(move || engine.poll_cleanup());
    let checking = events.recv_timeout(Duration::from_secs(5)).unwrap();
    let scheduled = events.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(checking, json!({"checking":true,"next_check":null}));
    assert_eq!(scheduled["checking"], false);
    let next = scheduled["next_check"].as_u64().unwrap();
    assert!((earliest..=now() + 900_000).contains(&next));
    owner
        .0
        .configure(ConfigPatch {
            retention_days: Some(7),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(owner.0.snapshot()["cleanup_schedule"], scheduled);
    drop(owner);
    assert!(!worker.join().unwrap());
}

#[test]
fn startup_pages_prioritize_distinct_devices_and_reject_stale_cursors() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("diag_history.tgz");
    sample(&file, "synthetic log");
    let owner = Running(engine(&dir.path().join("state")));
    owner.0.enqueue(&[text(&file)]).unwrap();
    finish(&owner.0, 1);
    {
        let mut state = owner.0.lock_state();
        let template = state.tasks[0].clone();
        state.tasks = (0..505)
            .map(|i| {
                let mut task = template.clone();
                task.id = i.to_string();
                task.serial = (i / 5).to_string();
                task.extracted_at = Some(i);
                task
            })
            .collect();
    }
    let mut pages = HistoryPages::default();
    let old = pages.start(&owner.0);
    let first = pages.start(&owner.0);
    assert!(pages.next(old["cursor"].as_u64().unwrap()).is_err());
    let rows = first["tasks"].as_array().unwrap();
    assert_eq!(rows.len(), 50);
    assert_eq!(rows[0]["id"], "504");
    assert_eq!(rows[1]["id"], "499");
    assert!(rows[0]["report_info"].is_null());
    assert_eq!(rows[0]["dragReady"], true);
    let second = pages.next(first["cursor"].as_u64().unwrap()).unwrap();
    let last = pages.next(second["cursor"].as_u64().unwrap()).unwrap();
    assert!(last["cursor"].is_null());
    let ids: std::collections::HashSet<_> = [&first, &second, &last]
        .into_iter()
        .flat_map(|page| page["tasks"].as_array().unwrap())
        .map(|task| task["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 505);
    assert!(owner.0.snapshot()["tasks"][0]["report_info"].is_object());
    {
        let mut state = owner.0.lock_state();
        state.config.task_order = "oldest".into();
        state.tasks[504].state = "waiting".into();
    }
    let oldest = pages.start(&owner.0);
    let rows = oldest["tasks"].as_array().unwrap();
    assert_eq!(rows.len(), 51);
    assert_eq!(rows[0]["id"], "504");
    assert_eq!(rows[1]["id"], "4");
    assert_eq!(rows[50]["id"], "249");
}

#[test]
fn cloud_customer_attaches_to_monitor_task_and_survives_reanalysis_and_restart() {
    let fixture = tempfile::tempdir().unwrap();
    let state = fixture.path().join("state");
    let source = fixture.path().join("diag_synthetic.tgz");
    sample(&source, "synthetic log");
    let owner = Running(engine(&state));
    owner
        .0
        .observed(&source, Signature::read(&source).unwrap())
        .unwrap();
    assert!(
        owner
            .0
            .enqueue_download(&text(&source), false, "客户A")
            .unwrap()
            .is_empty()
    );
    let first = finish(&owner.0, 1);
    assert_eq!(first["tasks"][0]["customer"], "客户A");
    let id = first["tasks"][0]["id"].as_str().unwrap();
    assert!(owner.0.reanalyze(id).unwrap());
    let updated = finish(&owner.0, 1);
    assert_eq!(updated["tasks"][0]["report"], first["tasks"][0]["report"]);
    assert_ne!(
        updated["tasks"][0]["report_info"],
        first["tasks"][0]["report_info"]
    );
    assert_eq!(updated["tasks"][0]["customer"], "客户A");
    drop(owner);
    let reopened = Running(engine(&state));
    let restored = finish(&reopened.0, 1);
    assert_eq!(restored["tasks"][0]["id"], id);
    assert_eq!(restored["tasks"][0]["customer"], "客户A");
}

#[test]
fn reanalysis_updates_one_task_and_preserves_report_when_input_is_replaced() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("diag_original.tgz");
    sample(&source, "synthetic log");
    let owner = Running(engine(&fixture.path().join("state")));
    let id = owner.0.enqueue(&[text(&source)]).unwrap().pop().unwrap();
    let first = finish(&owner.0, 1);
    let first = &first["tasks"][0];
    assert_eq!(first["state"], "succeeded");
    assert!(owner.0.reanalyze(&id).unwrap());
    let second = finish(&owner.0, 1);
    let second = &second["tasks"][0];
    assert_eq!(second["state"], "succeeded");
    assert_eq!(second["id"], id);
    assert_eq!(second["output"], first["output"]);
    assert_eq!(second["report"], first["report"]);
    assert_ne!(second["report_info"], first["report_info"]);
    for task in [first, second] {
        assert!(Path::new(task["report"].as_str().unwrap()).is_file());
    }

    fs::rename(&source, fixture.path().join("previous.tgz")).unwrap();
    sample(&source, "replacement log");
    assert!(owner.0.reanalyze(&id).is_err());
    let restored = finish(&owner.0, 1);
    assert_eq!(restored["tasks"][0]["report"], second["report"]);
    assert!(!restored["tasks"][0]["error"].as_str().unwrap().is_empty());
}

#[test]
fn reanalysis_publishes_plaintext_missing_from_legacy_result() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("diag_rotations.tgz");
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    std::io::Write::write_all(&mut gzip, b"synthetic log\n").unwrap();
    let compressed = gzip.finish().unwrap();
    let writer = GzEncoder::new(fs::File::create(&source).unwrap(), Compression::default());
    let mut archive = tar::Builder::new(writer);
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o644);
    header.set_size(compressed.len() as u64);
    header.set_cksum();
    archive
        .append_data(
            &mut header,
            "capture/log/syslog.2.gz",
            compressed.as_slice(),
        )
        .unwrap();
    archive.into_inner().unwrap().finish().unwrap();

    let owner = Running(engine(&fixture.path().join("state")));
    let id = owner.0.enqueue(&[text(&source)]).unwrap().pop().unwrap();
    let first = finish(&owner.0, 1);
    let old_output = PathBuf::from(first["tasks"][0]["output"].as_str().unwrap());
    let relative = "capture/log/syslog.2";
    assert!(owner.0.reanalyze(&id).unwrap());
    let reused = finish(&owner.0, 1);
    assert_eq!(reused["tasks"][0]["output"], text(&old_output));
    fs::write(old_output.join(relative), b"different log\n").unwrap();
    assert!(owner.0.reanalyze(&id).unwrap());
    let refreshed = finish(&owner.0, 1);
    let changed = PathBuf::from(refreshed["tasks"][0]["output"].as_str().unwrap());
    assert_ne!(changed, old_output);
    assert_eq!(
        fs::read(old_output.join(relative)).unwrap(),
        b"different log\n"
    );
    fs::remove_file(changed.join(relative)).unwrap();
    assert!(owner.0.reanalyze(&id).unwrap());
    let updated = finish(&owner.0, 1);
    let task = &updated["tasks"][0];
    assert_eq!(task["id"], id);
    assert_eq!(task["state"], "succeeded");
    let new_output = Path::new(task["output"].as_str().unwrap());
    assert_ne!(new_output, changed);
    assert_ne!(new_output, old_output);
    assert_eq!(
        fs::read(new_output.join(relative)).unwrap(),
        b"synthetic log\n"
    );
    assert!(old_output.join("capture/log/syslog.2.gz").is_file());

    assert_eq!(
        owner
            .0
            .delete_tasks(std::slice::from_ref(&id), false, true)
            .unwrap()["completed"],
        1
    );
    assert!(!new_output.exists());
    assert!(source.is_file());
    let snapshot = owner.0.snapshot();
    assert_eq!(snapshot["tasks"][0]["id"], id);
    assert_eq!(snapshot["tasks"][0]["output"], "");
    assert_eq!(snapshot["tasks"][0]["report"], "");
    drop(owner);
    let owner = Running(engine(&fixture.path().join("state")));
    assert_eq!(owner.0.snapshot()["tasks"][0]["id"], id);
    assert!(owner.0.reanalyze(&id).unwrap());
    let rebuilt = finish(&owner.0, 1);
    let task = &rebuilt["tasks"][0];
    assert_eq!(task["id"], id);
    assert_eq!(task["state"], "succeeded");
    assert!(
        Path::new(task["output"].as_str().unwrap())
            .join(relative)
            .is_file()
    );
}

#[test]
fn report_replacement_can_restore_original_identity_and_rejects_locked_destination() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path();
    let original = analyzer::analyze(source, &AtomicBool::new(false), |_| {}).unwrap();
    let original_info = paths::report_info(&original.report).unwrap();
    let original_bytes = fs::read(&original.report).unwrap();
    let locked = fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&original.report)
        .unwrap();
    assert!(analyzer::analyze_job(source, &AtomicBool::new(false), &|_| {}, None).is_err());
    drop(locked);
    let replaced = analyzer::analyze_job(source, &AtomicBool::new(false), &|_| {}, None).unwrap();
    assert_ne!(paths::report_info(&original.report).unwrap(), original_info);
    replaced.replacement.unwrap().rollback().unwrap();
    assert_eq!(paths::report_info(&original.report).unwrap(), original_info);
    assert_eq!(fs::read(&original.report).unwrap(), original_bytes);
}

#[test]
fn reanalysis_restores_report_when_new_task_state_cannot_be_saved() {
    let fixture = tempfile::tempdir().unwrap();
    let data = fixture.path().join("state");
    let session = data.join("rust-session.json");
    let lock_on_report = Arc::new(AtomicBool::new(false));
    let locked_session = Arc::new(Mutex::new(None));
    let trigger = lock_on_report.clone();
    let lock = locked_session.clone();
    let owner = Running(
        Engine::start_with(
            &data,
            move |event| {
                if event["event"] == "log"
                    && event["data"]["text"] == "正在生成诊断报告"
                    && trigger.swap(false, Ordering::SeqCst)
                {
                    *lock.lock().unwrap() = Some(
                        fs::File::options()
                            .read(true)
                            .share_mode(FILE_SHARE_READ)
                            .open(&session)
                            .unwrap(),
                    );
                }
            },
            timing(),
            analyzer::analyze_job,
        )
        .unwrap(),
    );
    let source = fixture.path().join("diag_save_failure.tgz");
    sample(&source, "synthetic log");
    let id = owner.0.enqueue(&[text(&source)]).unwrap().pop().unwrap();
    let first = finish(&owner.0, 1);
    let report = PathBuf::from(first["tasks"][0]["report"].as_str().unwrap());
    let identity = paths::report_info(&report).unwrap();
    let content = fs::read(&report).unwrap();
    lock_on_report.store(true, Ordering::SeqCst);
    assert!(owner.0.reanalyze(&id).unwrap());
    let restored = finish(&owner.0, 1);
    assert!(
        restored["tasks"][0]["error"]
            .as_str()
            .unwrap()
            .contains("重新分析结果未保存")
    );
    assert_eq!(paths::report_info(&report).unwrap(), identity);
    assert_eq!(fs::read(&report).unwrap(), content);
    assert_eq!(owner.0.result_path(&id, true).unwrap(), report);
    locked_session.lock().unwrap().take();
    // 独立新分析没有旧报告可回滚。模拟会话被占用，恢复写权限后退出应接回结果。
    let other = fixture.path().join("diag_new.tgz");
    sample(&other, "another synthetic log");
    lock_on_report.store(true, Ordering::SeqCst);
    let other_id = owner.0.enqueue(&[text(&other)]).unwrap().pop().unwrap();
    let completed = finish(&owner.0, 2);
    assert_eq!(completed["tasks"][1]["save_pending"], true);
    assert!(
        completed["tasks"][1]["error"]
            .as_str()
            .unwrap()
            .contains("结果记录未保存")
    );
    let retained = owner.0.result_path(&other_id, true).unwrap();
    locked_session.lock().unwrap().take();
    drop(owner);
    let reopened = Running(engine(&data));
    assert_eq!(reopened.0.result_path(&other_id, true).unwrap(), retained);
    assert_eq!(reopened.0.snapshot()["tasks"][1]["error"], "");
    assert_eq!(reopened.0.latest_report_id(), Some(other_id));
    fs::remove_file(retained).unwrap();
    assert_eq!(reopened.0.latest_report_id(), Some(id));
}

#[test]
fn reanalysis_rebuilds_cleaned_results_for_same_task() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("diag_cleaned.tgz");
    sample(&source, "synthetic log");
    let owner = Running(engine(&fixture.path().join("state")));
    let id = owner.0.enqueue(&[text(&source)]).unwrap().pop().unwrap();
    let first = finish(&owner.0, 1);
    assert_eq!(first["tasks"][0]["state"], "succeeded");
    fs::rename(
        first["tasks"][0]["output"].as_str().unwrap(),
        fixture.path().join("cleaned"),
    )
    .unwrap();
    assert!(owner.0.reanalyze(&id).unwrap());
    let second = finish(&owner.0, 1);
    let second = &second["tasks"][0];
    assert_eq!(second["id"], id);
    assert_eq!(second["state"], "succeeded");
    assert!(Path::new(second["report"].as_str().unwrap()).is_file());
}

#[test]
fn native_notifications_keep_startup_baseline_and_discover_new_renamed_subtree_and_temp() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("watch");
    fs::create_dir(&root).unwrap();
    sample(&root.join("diag_existing.tgz"), "baseline");
    let trace = Arc::new(Mutex::new(Vec::new()));
    let record = trace.clone();
    let owner = Running(
        Engine::start_with(
            &fixture.path().join("data"),
            move |event| {
                if event["event"] == "task"
                    && event["data"]["error"]
                        .as_str()
                        .is_some_and(|e| !e.is_empty())
                {
                    record.lock().unwrap().push(event);
                }
            },
            timing(),
            analyzer::analyze_job,
        )
        .unwrap(),
    );
    let engine = &owner.0;
    monitor(engine, &root, true);
    assert_eq!(engine.snapshot()["monitor"]["folders"][0]["mode"], "events");
    assert!(engine.snapshot()["tasks"].as_array().unwrap().is_empty());
    fs::create_dir(root.join("Temp")).unwrap();
    sample(&root.join("Temp/diag_skip.tgz"), "skip");
    fs::create_dir(root.join("diag_old_output")).unwrap();
    sample(&root.join("diag_old_output/diag_inner.tgz"), "skip");
    fs::write(root.join("firmware.tar.gz"), "not a diagnosis").unwrap();
    let incoming = fixture.path().join("incoming");
    fs::create_dir(&incoming).unwrap();
    sample(&incoming.join("diag_moved.tar.gz"), "moved");
    let moved = root.join("incoming");
    assert!(incoming.starts_with(fixture.path()) && moved.starts_with(fixture.path()));
    fs::rename(&incoming, &moved).unwrap();
    let pending = root.join("download.part");
    sample(&pending, "renamed");
    fs::rename(&pending, root.join("hash.tgz")).unwrap();
    sample(
        &root.join("diag_new.TGZ"),
        "2026-10-05 kernel: BUG: kernel NULL pointer dereference\n",
    );
    sample(&root.join("diag_download.tgz（1）.TEMP"), "temporary");
    let snapshot = finish(engine, 4);
    assert!(
        snapshot["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["state"] == "succeeded" && (1..=4).contains(&t["runs"].as_u64().unwrap())),
        "实际任务：{snapshot}；错误事件：{:?}",
        trace.lock().unwrap()
    );
    let sources: std::collections::HashSet<_> = snapshot["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["source"].as_str().unwrap())
        .collect();
    assert_eq!(
        sources.len(),
        4,
        "同一来源只允许一个任务，普通 I/O 重试保留同一 ID"
    );
    if !trace.lock().unwrap().is_empty() {
        eprintln!("本次已恢复的 I/O 重试：{:?}", trace.lock().unwrap());
    }
    assert!(
        snapshot["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["source"].as_str().unwrap().ends_with("hash.tgz"))
    );
    engine.scan_now();
    thread::sleep(Duration::from_millis(250));
    assert_eq!(engine.snapshot()["tasks"].as_array().unwrap().len(), 4);
}

#[test]
fn write_handle_waiting_continues_while_paused_and_root_removed() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("watch");
    fs::create_dir(&root).unwrap();
    let owner = Running(engine(&fixture.path().join("data")));
    let engine = &owner.0;
    monitor(engine, &root, false);
    let file = root.join("diag_locked.tgz");
    sample(&file, "locked");
    let writer = fs::OpenOptions::new()
        .write(true)
        .share_mode(7)
        .open(&file)
        .unwrap();
    assert!(!watch_windows::readable(&file));
    thread::sleep(Duration::from_millis(100));
    assert!(engine.snapshot()["tasks"].as_array().unwrap().is_empty());
    let id = engine.enqueue(&[text(&file)]).unwrap()[0].clone();
    wait(engine, |s| s["tasks"][0]["state"] == "deferred");
    assert!(engine.drag_file(&id).is_err());
    assert!(
        engine.enqueue(&[text(&file)]).unwrap().is_empty(),
        "等待写入仍是活动任务"
    );
    engine
        .configure(ConfigPatch {
            watch_dirs: Some(Vec::new()),
            ..Default::default()
        })
        .unwrap();
    wait(engine, |s| {
        s["monitor"]["folders"].as_array().unwrap().is_empty()
    });
    drop(writer);
    let snapshot = finish(engine, 1);
    assert_eq!(snapshot["tasks"][0]["id"], id);
    assert_eq!(snapshot["tasks"][0]["state"], "succeeded");
    assert_eq!(snapshot["tasks"][0]["runs"], 1);
    assert!(file.exists());
}

#[test]
fn parallel_slots_skip_conflicts_prioritize_and_drain_on_limit_change() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let owner = Running(
        Engine::start_with(
            &root.join("data"),
            |_| {},
            timing(),
            |_, cancel, stage, _| {
                stage("正在等待测试取消");
                while !cancel.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(2));
                }
                Err(analyzer::AnalysisError::Incomplete("测试取消".into()))
            },
        )
        .unwrap(),
    );
    let engine = &owner.0;
    let set_limit = |limit| {
        engine.configure(ConfigPatch {
            analysis_limit: Some(limit),
            ..Default::default()
        })
    };
    assert_eq!(engine.configuration().analysis_limit, 2);
    assert!(set_limit(0).is_err() && set_limit(5).is_err());
    let inputs = ["a.tgz", "a.tar.gz", "b.tgz", "c.tgz", "d.tgz", "e.tgz"].map(|name| {
        let path = root.join(name);
        fs::write(&path, b"sample").unwrap();
        text(&path)
    });
    let ids = engine.enqueue(&inputs).unwrap();
    let running = |index: usize| {
        wait(engine, |s| s["tasks"][index]["stage"] == "正在等待测试取消");
    };
    running(0);
    running(2);
    assert!(engine.prioritize(&ids[0]).is_err());
    engine.prioritize(&ids[5]).unwrap();
    set_limit(3).unwrap();
    running(5);
    set_limit(4).unwrap();
    running(3);
    set_limit(1).unwrap();
    for index in [0, 3, 2] {
        engine.stop_task(&ids[index]).unwrap();
    }
    let snapshot = engine.snapshot();
    assert_eq!(snapshot["tasks"][5]["state"], "running");
    assert_eq!(snapshot["tasks"][0]["state"], "interrupted");
    assert_eq!(snapshot["tasks"][0]["waiting_retry"], false);
    assert!(Path::new(&inputs[0]).is_file());
    assert_eq!(snapshot["tasks"][1]["runs"], 0);
    assert_eq!(snapshot["tasks"][4]["runs"], 0);
    engine.stop_task(&ids[5]).unwrap();
    running(1);
    set_limit(2).unwrap();
    running(4);
    engine.shutdown();
    assert!(engine.lock_state().running.is_empty());
}

#[test]
fn retry_budget_is_three_same_id_and_serial_queue_keeps_working() {
    static FAILS: AtomicUsize = AtomicUsize::new(0);
    fn failing(
        path: &Path,
        cancel: &AtomicBool,
        stage: &dyn Fn(&str),
        task_id: Option<&str>,
    ) -> Result<analyzer::Analysis, analyzer::AnalysisError> {
        if path.file_name().unwrap() == "diag_failure.tgz" {
            FAILS.fetch_add(1, Ordering::SeqCst);
            Err(analyzer::AnalysisError::Failed(
                "测试用临时 I/O 异常".into(),
            ))
        } else {
            analyzer::analyze_job(path, cancel, stage, task_id)
        }
    }
    let fixture = tempfile::tempdir().unwrap();
    let failure = fixture.path().join("diag_failure.tgz");
    let good = fixture.path().join("diag_good.tgz");
    sample(&failure, "failure");
    sample(&good, "good");
    let owner = Running(
        Engine::start_with(&fixture.path().join("data"), |_| {}, timing(), failing).unwrap(),
    );
    let engine = &owner.0;
    engine
        .configure(ConfigPatch {
            analysis_limit: Some(1),
            ..Default::default()
        })
        .unwrap();
    let ids = engine.enqueue(&[text(&failure), text(&good)]).unwrap();
    wait(engine, |s| s["tasks"][0]["waiting_retry"] == true);
    assert!(engine.enqueue(&[text(&failure)]).unwrap().is_empty());
    let snapshot = finish(engine, 2);
    assert_eq!(FAILS.load(Ordering::SeqCst), 4);
    assert_eq!(snapshot["tasks"][0]["id"], ids[0]);
    assert_eq!(snapshot["tasks"][0]["attempt"], 3);
    assert_eq!(snapshot["tasks"][0]["runs"], 4);
    assert_eq!(
        engine.drag_file(&ids[0]).unwrap().path,
        paths::local_path(&text(&failure)).unwrap()
    );
    assert_eq!(snapshot["tasks"][1]["state"], "succeeded");
}

#[test]
fn changed_source_keeps_id_and_resets_budget_before_real_reanalysis() {
    static RUNS: AtomicUsize = AtomicUsize::new(0);
    fn changing(
        path: &Path,
        cancel: &AtomicBool,
        stage: &dyn Fn(&str),
        task_id: Option<&str>,
    ) -> Result<analyzer::Analysis, analyzer::AnalysisError> {
        if RUNS.fetch_add(1, Ordering::SeqCst) == 0 {
            sample(path, "changed source with a different signature");
            Err(analyzer::AnalysisError::Failed("正在写入".into()))
        } else {
            analyzer::analyze_job(path, cancel, stage, task_id)
        }
    }
    let fixture = tempfile::tempdir().unwrap();
    let file = fixture.path().join("diag_change.tgz");
    sample(&file, "old");
    let owner = Running(
        Engine::start_with(&fixture.path().join("data"), |_| {}, timing(), changing).unwrap(),
    );
    let id = owner.0.enqueue(&[text(&file)]).unwrap()[0].clone();
    let snapshot = finish(&owner.0, 1);
    assert_eq!(snapshot["tasks"][0]["id"], id);
    assert_eq!(snapshot["tasks"][0]["state"], "succeeded");
    assert_eq!(snapshot["tasks"][0]["runs"], 2);
    assert_eq!(snapshot["tasks"][0]["attempt"], 0);
}

#[test]
fn damaged_log_warning_never_replaces_scan_progress() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("capture");
    fs::create_dir_all(source.join("log")).unwrap();
    fs::write(source.join("log/kern.log"), "synthetic log").unwrap();
    fs::write(source.join("log/kern.log.1.gz"), b"bad gzip").unwrap();
    let (send, events) = std::sync::mpsc::channel();
    let owner = Running(
        Engine::start_with(
            &fixture.path().join("data"),
            move |event| send.send(event).unwrap(),
            timing(),
            analyzer::analyze_job,
        )
        .unwrap(),
    );
    owner.0.enqueue(&[text(&source)]).unwrap();
    assert_eq!(finish(&owner.0, 1)["tasks"][0]["state"], "succeeded");
    let mut scanned = false;
    let mut warned = false;
    for event in events.try_iter() {
        let data = &event["data"];
        if let Some(stage) = data["stage"].as_str() {
            scanned |= stage == "正在扫描日志";
            assert!(!stage.contains("已跳过损坏"), "警告覆盖了任务阶段：{stage}");
        }
        if let Some(message) = data["text"].as_str() {
            warned |= message.contains("已跳过损坏");
        }
    }
    assert!(scanned && warned);
}

#[test]
fn corrupt_archive_is_terminal_without_automatic_retry() {
    let fixture = tempfile::tempdir().unwrap();
    let file = fixture.path().join("diag_crc.tgz");
    sample(&file, "CRC fixture");
    let mut bytes = fs::read(&file).unwrap();
    let index = bytes.len() - 8;
    bytes[index] ^= 0xff;
    fs::write(&file, bytes).unwrap();
    let owner = Running(engine(&fixture.path().join("data")));
    owner.0.enqueue(&[text(&file)]).unwrap();
    let snapshot = finish(&owner.0, 1);
    assert_eq!(snapshot["tasks"][0]["state"], "failed");
    assert_eq!(snapshot["tasks"][0]["attempt"], 0);
    assert_eq!(snapshot["tasks"][0]["runs"], 1);
    assert!(
        owner
            .0
            .drag_file(snapshot["tasks"][0]["id"].as_str().unwrap())
            .is_err()
    );
    assert!(
        snapshot["tasks"][0]["error"]
            .as_str()
            .unwrap()
            .contains("重新下载")
    );
    thread::sleep(Duration::from_millis(150));
    assert_eq!(owner.0.snapshot()["tasks"][0]["runs"], 1);
}

#[test]
fn drag_source_is_pinned_and_replacement_is_rejected() {
    let fixture = tempfile::tempdir().unwrap();
    let file = fixture.path().join("diag_拖动 测试.tgz");
    sample(&file, "original log fixture");
    let owner = Running(engine(&fixture.path().join("data")));
    let id = owner.0.enqueue(&[text(&file)]).unwrap().remove(0);
    assert_eq!(finish(&owner.0, 1)["tasks"][0]["state"], "succeeded");
    let drag = owner.0.drag_file(&id).unwrap();
    assert_eq!(drag.path, paths::local_path(&text(&file)).unwrap());
    assert!(fs::File::open(&file).is_ok());
    assert!(fs::rename(&file, file.with_extension("old")).is_err());
    drop(drag);
    fs::rename(&file, file.with_extension("old")).unwrap();
    assert!(owner.0.drag_file(&id).is_err());
    // 同路径另一个文件不能冒用过往任务的源包身份。
    fs::copy(file.with_extension("old"), &file).unwrap();
    assert!(owner.0.drag_file(&id).is_err());
}

#[test]
fn drag_source_does_not_fall_back_to_the_decrypted_zip() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("mobile.xlog");
    let archive = fixture.path().join("mobile-decoded.zip");
    let output = fixture.path().join("mobile-decoded");
    fs::write(&source, b"synthetic original").unwrap();
    fs::write(&archive, b"synthetic decoded archive").unwrap();
    fs::create_dir(&output).unwrap();
    let engine = Running(engine(&fixture.path().join("data")));
    engine
        .0
        .lock_state()
        .transfer_roots
        .push(fixture.path().into());
    engine
        .0
        .register_mobile_result(MobileResult {
            task_id: None,
            source: source.clone(),
            archive: archive.clone(),
            output: output.clone(),
            output_identity: paths::directory_identity(&output).unwrap(),
            serial: String::new(),
            log_type: "安卓".into(),
            customer: String::new(),
        })
        .unwrap();
    let snapshot = engine.0.snapshot();
    let id = snapshot["tasks"][0]["id"].as_str().unwrap();
    assert_eq!(engine.0.drag_file(id).unwrap().path, source);
    fs::remove_file(&source).unwrap();
    assert!(engine.0.drag_file(id).is_err());
    assert!(archive.is_file());
}

#[test]
fn real_analysis_retries_report_failure_without_publishing_extraction_directories() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("input");
    fs::create_dir(&root).unwrap();
    let file = root.join("diag_report.tgz.temp");
    let writer = GzEncoder::new(fs::File::create(&file).unwrap(), Compression::default());
    let mut archive = tar::Builder::new(writer);
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o644);
    header.set_size(8);
    header.set_cksum();
    archive
        .append_data(&mut header, "report", &b"occupied"[..])
        .unwrap();
    archive.into_inner().unwrap().finish().unwrap();
    let owner = Running(engine(&fixture.path().join("data")));
    let ids = owner.0.enqueue(&[text(&file)]).unwrap();
    let snapshot = finish(&owner.0, 1);
    assert_eq!(snapshot["tasks"][0]["id"], ids[0]);
    assert_eq!(snapshot["tasks"][0]["state"], "failed");
    assert_eq!(snapshot["tasks"][0]["attempt"], 3);
    assert_eq!(snapshot["tasks"][0]["runs"], 4);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    assert!(file.is_file());
}

#[test]
fn timeout_and_shutdown_wait_until_cooperative_work_has_finished() {
    static FINISHED: AtomicUsize = AtomicUsize::new(0);
    fn slow(
        _: &Path,
        cancel: &AtomicBool,
        _: &dyn Fn(&str),
        _: Option<&str>,
    ) -> Result<analyzer::Analysis, analyzer::AnalysisError> {
        while !cancel.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(1));
        }
        thread::sleep(Duration::from_millis(25));
        FINISHED.fetch_add(1, Ordering::SeqCst);
        Err("测试内部工作已结束".into())
    }
    let fixture = tempfile::tempdir().unwrap();
    let file = fixture.path().join("diag_timeout.tgz");
    sample(&file, "timeout");
    let mut timings = timing();
    timings.timeout = Duration::from_millis(30);
    let owner =
        Running(Engine::start_with(&fixture.path().join("data"), |_| {}, timings, slow).unwrap());
    owner.0.enqueue(&[text(&file)]).unwrap();
    let snapshot = finish(&owner.0, 1);
    assert_eq!(FINISHED.load(Ordering::SeqCst), 4);
    assert_eq!(snapshot["tasks"][0]["runs"], 4);
    assert!(
        snapshot["tasks"][0]["error"]
            .as_str()
            .unwrap()
            .contains("30 分钟")
    );
    let active_id = owner.0.enqueue(&[text(&file)]).unwrap().remove(0);
    wait(&owner.0, |s| s["tasks"][1]["state"] == "running");
    assert_eq!(
        owner.0.drag_file(&active_id).unwrap().path,
        paths::local_path(&text(&file)).unwrap()
    );
    owner.0.shutdown();
    assert_eq!(FINISHED.load(Ordering::SeqCst), 5);
    assert_eq!(owner.0.snapshot()["tasks"][1]["state"], "interrupted");
    thread::sleep(Duration::from_millis(50));
    assert_eq!(FINISHED.load(Ordering::SeqCst), 5);
}

#[test]
fn task_menu_removes_only_its_empty_customer_folder_after_last_file() {
    let fixture = tempfile::tempdir().unwrap();
    let watch = fixture.path().join("downloads");
    let customer = watch.join("客户甲");
    fs::create_dir_all(&customer).unwrap();
    let owner = Running(engine(&fixture.path().join("state")));
    monitor(&owner.0, &watch, false);
    let source = customer.join("diag_synthetic.tgz");
    sample(&source, "synthetic");
    let ids = owner
        .0
        .enqueue_download(&text(&source), false, "客户甲")
        .unwrap();
    finish(&owner.0, 1);
    owner.0.delete_tasks(&ids, false, true).unwrap();
    assert!(source.is_file());
    let result = owner.0.delete_tasks(&ids, true, false).unwrap();
    assert!(!customer.exists(), "{result}");
    assert!(watch.is_dir());
}

#[test]
fn folder_scan_cancellation_is_per_root_and_old_requests_cannot_publish() {
    let fixture = tempfile::tempdir().unwrap();
    let a = fixture.path().join("a");
    let b = fixture.path().join("b");
    for root in [&a, &b] {
        fs::create_dir(root).unwrap();
        sample(&root.join("diag_original.tgz"), "synthetic");
    }
    let owner = Running(engine(&fixture.path().join("state")));
    let engine = &owner.0;
    let (a, b) = (text(&a), text(&b));
    engine
        .configure(ConfigPatch {
            watch_dirs: Some(vec![a.clone(), b.clone()]),
            monitor_enabled: Some(false),
            ..Default::default()
        })
        .unwrap();
    let old = engine.folder_scan(&a, 10, false).unwrap();
    let other = engine.folder_scan(&b, 11, false).unwrap();
    engine.cancel_folder_scan(&a, 10);
    assert!(old.check().is_err());
    assert!(engine.cleanup_preview(&a, 10).is_err());
    assert_eq!(engine.scan_candidates_for(&a, 12).unwrap()["found"], 1);
    engine.cancel_folder_scan(&a, 10);
    other.check().unwrap();
    let preview = engine.cleanup_preview(&b, 11).unwrap();
    assert_eq!(preview["counts"]["sources"], 1);
    engine.cancel_plan(preview["id"].as_u64().unwrap());
    engine
        .configure(ConfigPatch {
            watch_dirs: Some(vec![a]),
            ..Default::default()
        })
        .unwrap();
    assert!(other.check().is_err());
    assert!(Path::new(&b).join("diag_original.tgz").is_file());
}

#[test]
fn monitored_depth_is_relative_to_each_root_even_for_moved_subtrees() {
    for native in [true, false] {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().join("watch");
        let incoming = fixture.path().join("incoming");
        fs::create_dir(&root).unwrap();
        fs::create_dir_all(incoming.join("设备/三级")).unwrap();
        sample(&incoming.join("设备/renamed.tgz"), "second");
        sample(&incoming.join("设备/三级/diag_hidden.tgz"), "third");
        let owner = Running(
            Engine::start_with(
                &fixture.path().join("state"),
                |_| {},
                Timings { native, ..timing() },
                analyzer::analyze_job,
            )
            .unwrap(),
        );
        let engine = &owner.0;
        monitor(engine, &root, true);
        fs::rename(&incoming, root.join("客户")).unwrap();
        let second = root.join(r"客户\设备\renamed.tgz");
        let third = root.join(r"客户\设备\三级\diag_hidden.tgz");
        assert_eq!(finish(engine, 1)["tasks"][0]["source"], text(&second));
        sample(&third, "modified after move");
        engine.scan_now();
        sample(&root.join("diag_visible.tgz"), "root");
        finish(engine, 2);
        let found = engine.scan_candidates(&text(&root)).unwrap();
        assert_eq!(found["found"], 2, "{found}");
        assert!(
            engine
                .enqueue_selected(&text(&root), &[text(&third)])
                .is_err()
        );
        assert!(
            engine
                .archive_inputs(&[text(&root)])
                .unwrap()
                .contains(&text(&third))
        );
        monitor(engine, &root.join("客户"), false);
        assert_eq!(
            engine.scan_candidates(&text(&root.join("客户"))).unwrap()["found"],
            2
        );
    }
}

#[test]
fn candidate_scan_is_read_only_and_submission_rechecks_scope_and_history() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("watch");
    fs::create_dir(&root).unwrap();
    let first = root.join("diag_first.tgz");
    let second = root.join("diag_second.tgz");
    sample(&first, "first");
    sample(&second, "second");
    fs::create_dir(root.join("Temp")).unwrap();
    let excluded = root.join("Temp/diag_skip.tgz");
    sample(&excluded, "skip");
    let owner = Running(engine(&fixture.path().join("data")));
    let engine = &owner.0;
    monitor(engine, &root, false);
    let before: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let result = engine.scan_candidates(&text(&root)).unwrap();
    assert_eq!(result["found"], 2);
    assert_eq!(result["candidates"].as_array().unwrap().len(), 2);
    assert!(engine.snapshot()["tasks"].as_array().unwrap().is_empty());
    assert_eq!(before.len(), fs::read_dir(&root).unwrap().count());
    assert!(engine.enqueue_selected(&text(&root), &[]).is_err());
    assert!(
        engine
            .enqueue_selected(&text(&root), &[text(&first), text(&excluded)])
            .is_err()
    );
    assert!(engine.snapshot()["tasks"].as_array().unwrap().is_empty());
    let result = engine
        .enqueue_selected(&text(&root), &[text(&first), text(&second)])
        .unwrap();
    assert_eq!(result["queued"], 2);
    let snapshot = finish(engine, 2);
    assert!(
        snapshot["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["suppress_auto_open"] == true)
    );
    assert_eq!(engine.scan_candidates(&text(&root)).unwrap()["skipped"], 2);
    engine
        .configure(ConfigPatch {
            watch_dirs: Some(vec![]),
            ..Default::default()
        })
        .unwrap();
    assert!(
        engine
            .enqueue_selected(&text(&root), &[text(&first)])
            .is_err()
    );
}

#[test]
fn processed_signatures_outlive_rows_outputs_and_restart_but_manual_reanalysis_is_allowed() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("watch");
    fs::create_dir(&root).unwrap();
    let file = root.join("diag_done.tgz");
    sample(&file, "success");
    let data = fixture.path().join("data");
    let owner = Running(engine(&data));
    let engine = &owner.0;
    monitor(engine, &root, false);
    let id = engine.enqueue(&[text(&file)]).unwrap()[0].clone();
    let snapshot = finish(engine, 1);
    let output = PathBuf::from(snapshot["tasks"][0]["output"].as_str().unwrap());
    assert!(output.starts_with(&root));
    // 只删除此测试自身生成的叶子文件和空目录，不递归清理根或源包。
    fs::remove_file(snapshot["tasks"][0]["report"].as_str().unwrap()).unwrap();
    fs::remove_dir(output.join("report")).unwrap();
    fs::remove_file(output.join("diag_synthetic/log/kern.log")).unwrap();
    fs::remove_dir(output.join("diag_synthetic/log")).unwrap();
    fs::remove_dir(output.join("diag_synthetic")).unwrap();
    fs::remove_dir(&output).unwrap();
    engine.remove(&[id]).unwrap();
    assert_eq!(engine.scan_candidates(&text(&root)).unwrap()["skipped"], 1);
    engine.shutdown();
    let stopped = root.join("diag_added_while_stopped.tgz");
    sample(&stopped, "stopped");
    let restored =
        Running(super::Engine::start_with(&data, |_| {}, timing(), analyzer::analyze_job).unwrap());
    ready(&restored.0);
    assert!(
        restored.0.snapshot()["tasks"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let candidates = restored.0.scan_candidates(&text(&root)).unwrap();
    assert_eq!(candidates["skipped"], 1);
    assert_eq!(candidates["candidates"].as_array().unwrap().len(), 1);
    assert_eq!(restored.0.enqueue(&[text(&file)]).unwrap().len(), 1);
    assert_eq!(finish(&restored.0, 1)["tasks"][0]["state"], "succeeded");
}

#[test]
fn polling_fallback_and_unavailable_root_recovery_keep_the_baseline() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("watch");
    fs::create_dir(&root).unwrap();
    sample(&root.join("diag_old.tgz"), "old");
    let mut timings = timing();
    timings.native = false;
    let owner = Running(
        Engine::start_with(
            &fixture.path().join("data"),
            |_| {},
            timings,
            analyzer::analyze_job,
        )
        .unwrap(),
    );
    let engine = &owner.0;
    monitor(engine, &root, true);
    assert_eq!(
        engine.snapshot()["monitor"]["folders"][0]["mode"],
        "polling"
    );
    let parked = fixture.path().join("parked");
    assert!(root.starts_with(fixture.path()) && parked.starts_with(fixture.path()));
    fs::rename(&root, &parked).unwrap();
    engine.scan_now();
    wait(engine, |s| {
        s["monitor"]["folders"][0]["state"] == "unavailable"
    });
    fs::rename(&parked, &root).unwrap();
    engine.scan_now();
    ready(engine);
    assert!(engine.snapshot()["tasks"].as_array().unwrap().is_empty());
    sample(&root.join("diag_new.tgz"), "new");
    assert_eq!(finish(engine, 1)["tasks"][0]["state"], "succeeded");
}

#[test]
fn real_directory_junction_is_neither_a_watch_root_nor_a_scan_subtree() {
    use std::{os::windows::process::CommandExt, process::Command};
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("watch");
    let target = fixture.path().join("target");
    let link = root.join("junction");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&target).unwrap();
    assert!(link.starts_with(fixture.path()) && target.starts_with(fixture.path()));
    let created = Command::new("cmd.exe")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(&target)
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    assert!(
        created.status.success(),
        "无法创建测试自身的目录联接：{}",
        String::from_utf8_lossy(&created.stderr)
    );
    struct Junction(PathBuf);
    impl Drop for Junction {
        fn drop(&mut self) {
            let _ = fs::remove_dir(&self.0);
        }
    }
    let _junction = Junction(link.clone());
    let owner = Running(engine(&fixture.path().join("data")));
    monitor(&owner.0, &root, true);
    assert!(
        owner
            .0
            .configure(ConfigPatch {
                watch_dirs: Some(vec![text(&link)]),
                ..Default::default()
            })
            .is_err()
    );
    sample(&target.join("diag_outside.tgz"), "junction target");
    owner.0.scan_now();
    thread::sleep(Duration::from_millis(300));
    assert!(owner.0.snapshot()["tasks"].as_array().unwrap().is_empty());
    assert_eq!(owner.0.scan_candidates(&text(&root)).unwrap()["found"], 0);
    assert!(
        owner
            .0
            .enqueue_selected(&text(&root), &[text(&link.join("diag_outside.tgz"))])
            .is_err()
    );
    assert!(target.join("diag_outside.tgz").exists());
}

#[test]
fn prior_rust_session_without_monitor_fields_still_restores_without_replaying_work() {
    let fixture = tempfile::tempdir().unwrap();
    let data = fixture.path().join("data");
    let owner = Running(engine(&data));
    owner.0.config("none").unwrap();
    owner.0.shutdown();
    let session = data.join("rust-session.json");
    let mut old: Value = serde_json::from_slice(&fs::read(&session).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("processed");
    old["config"].as_object_mut().unwrap().remove("watch_dirs");
    old["config"]
        .as_object_mut()
        .unwrap()
        .remove("monitor_enabled");
    fs::write(&session, serde_json::to_vec(&old).unwrap()).unwrap();
    let restored = Running(engine(&data));
    let snapshot = restored.0.snapshot();
    assert_eq!(snapshot["config"]["open_mode"], "none");
    assert_eq!(snapshot["config"]["monitor_enabled"], true);
    assert!(snapshot["tasks"].as_array().unwrap().is_empty());
}

#[test]
fn shutdown_wakes_waiter_between_empty_queue_check_and_sleep() {
    let fixture = tempfile::tempdir().unwrap();
    let engine = engine(fixture.path());
    // 模拟 worker 已检查空队列，但尚未原子释放状态锁并进入等待。
    let state = engine.lock_state();
    assert!(state.queue.is_empty() && !engine.stopping.load(Ordering::SeqCst));
    let shutdown = engine.clone();
    let thread = thread::spawn(move || shutdown.shutdown());
    while !engine.stopping.load(Ordering::SeqCst) {
        thread::yield_now();
    }
    // 让退出线程有机会先发出通知。限时等待避免回归时挂住整个测试套件。
    thread::sleep(Duration::from_millis(50));
    let (state, result) = engine
        .ready
        .wait_timeout(state.into_order(), Duration::from_secs(2))
        .unwrap();
    drop(state);
    engine.ready.notify_all();
    thread.join().unwrap();
    assert!(!result.timed_out(), "退出通知在进入等待前丢失");
}

#[test]
fn shutdown_waits_for_registered_read_jobs_and_rejects_new_ones() {
    let fixture = tempfile::tempdir().unwrap();
    let owner = Running(engine(&fixture.path().join("data")));
    let read = owner.0.read_job().unwrap();
    let finished = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            owner.0.shutdown();
            finished.store(true, Ordering::SeqCst);
        });
        while !owner.0.stopping.load(Ordering::SeqCst) {
            thread::yield_now();
        }
        assert!(owner.0.read_job().is_err());
        assert!(!finished.load(Ordering::SeqCst));
        drop(read);
    });
    assert!(finished.load(Ordering::SeqCst));
}

#[test]
fn report_protocol_uses_persisted_identity_and_rejects_replaced_report() {
    let fixture = tempfile::tempdir().unwrap();
    let data = fixture.path().join("data");
    let file = fixture.path().join("diag_report_protocol.tgz");
    sample(&file, "report protocol");
    let engine =
        Running(super::Engine::start_with(&data, |_| {}, timing(), analyzer::analyze_job).unwrap());
    let id = engine.0.enqueue(&[text(&file)]).unwrap().remove(0);
    let complete = wait(&engine.0, |state| state["tasks"][0]["state"] == "succeeded");
    let report = PathBuf::from(complete["tasks"][0]["report"].as_str().unwrap());
    let output = engine.0.result_path(&id, false).unwrap();
    assert_eq!(Engine::report_directory(&data, &id).unwrap(), output);
    assert!(
        fs::read_to_string(&report)
            .unwrap()
            .contains(&format!("nasdiag-tauri-report://open-folder/{id}"))
    );
    assert!(
        fs::read_to_string(&report)
            .unwrap()
            .contains(&format!("nasdiag-tauri-report://locate-source/{id}"))
    );
    assert_eq!(Engine::report_source(&data, &id).unwrap(), file);
    let replacement = data.join("replacement.tgz");
    fs::copy(&file, &replacement).unwrap();
    fs::rename(&replacement, &file).unwrap();
    assert!(Engine::report_source(&data, &id).is_err());
    assert!(Engine::report_directory(&data, "rust-1-2%2F").is_err());
    fs::write(&report, b"replaced").unwrap();
    assert!(Engine::report_directory(&data, &id).is_err());
}

#[test]
fn imports_legacy_session_once_and_rechecks_old_report_identity() {
    let fixture = tempfile::tempdir().unwrap();
    let old = fixture.path().join("winui");
    let new = fixture.path().join("rust");
    let output = fixture.path().join("diag_sample");
    let source = fixture.path().join("diag_sample.tgz");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::create_dir_all(output.join("report")).unwrap();
    let report = output.join("report/report.html");
    std::fs::write(&report, "old report").unwrap();
    std::fs::write(&source, b"old archive").unwrap();
    let signature = super::watch::Signature::read(&source).unwrap();
    std::fs::write(
        old.join("config.json"),
        r#"{"monitor_enabled":false,"tool_store_url":"","lan_update_source":"http://ignored.invalid"}"#,
    ).unwrap();
    let records = serde_json::json!({source.to_string_lossy(): {
        "status":"ok", "time":1700000000.0, "size":signature.size, "mtime_ns":signature.mtime_ns,
        "output_dir":output, "report_info":super::paths::report_info(&report).unwrap()
    }});
    let history = serde_json::to_vec(&records).unwrap();
    std::fs::write(old.join("processed.json"), &history).unwrap();
    let engine = super::Engine::start_with_legacy(&new, Some(&old), |_| {}).unwrap();
    assert_eq!(engine.configuration().tool_store_url, "");
    assert_eq!(engine.configuration().ticket_mode, "same_shift");
    let id = "rust-1700000000000-1";
    assert_eq!(engine.result_path(id, true).unwrap(), report);
    assert_eq!(super::Engine::legacy_report(&old, &output).unwrap(), output);
    std::fs::write(&report, "replaced old report").unwrap();
    assert!(engine.result_path(id, true).is_err());
    assert!(super::Engine::legacy_report(&old, &output).is_err());
    engine.shutdown();
    assert_eq!(std::fs::read(old.join("processed.json")).unwrap(), history);
    std::fs::write(old.join("config.json"), "{}").unwrap();
    let restarted = super::Engine::start_with_legacy(&new, Some(&old), |_| {}).unwrap();
    assert_eq!(restarted.configuration().tool_store_url, "");
    assert!(restarted.result_path(id, false).is_ok());
    restarted.shutdown();
}

#[test]
fn ticket_smart_default_and_independent_exclusions() {
    let fresh = tempfile::tempdir().unwrap();
    let engine = super::Engine::start(fresh.path(), |_| {}).unwrap();
    assert_eq!(engine.configuration().ticket_mode, "smart");
    engine
        .configure(super::ConfigPatch {
            ticket_mode: Some("exclude_shifts".into()),
            ticket_excluded_shifts: Some(vec!["A1".into()]),
            ticket_smart_excluded_shifts: Some(vec!["B".into()]),
            ..Default::default()
        })
        .unwrap();
    assert!(
        engine
            .configure(super::ConfigPatch {
                ticket_mode: Some("smart".into()),
                ticket_smart_excluded_shifts: Some(vec!["B\n".into()]),
                ..Default::default()
            })
            .is_err()
    );
    assert_eq!(engine.configuration().ticket_mode, "exclude_shifts");
    engine.shutdown();
    let engine = super::Engine::start(fresh.path(), |_| {}).unwrap();
    assert_eq!(engine.configuration().ticket_excluded_shifts, ["A1"]);
    assert_eq!(engine.configuration().ticket_smart_excluded_shifts, ["B"]);
    engine.shutdown();

    let old = tempfile::tempdir().unwrap();
    std::fs::write(
        old.path().join("rust-session.json"),
        r#"{"config":{"monitor_enabled":false},"tasks":[]}"#,
    )
    .unwrap();
    let engine = super::Engine::start(old.path(), |_| {}).unwrap();
    assert_eq!(engine.configuration().ticket_mode, "same_shift");
    engine.shutdown();
}

#[test]
fn settings_reads_use_committed_values_during_save_and_writers_stay_ordered() {
    let fixture = tempfile::tempdir().unwrap();
    let owner = Running(engine(fixture.path()));
    owner.0.config("none").unwrap();
    let mut state = owner.0.lock_state();
    state.saving_previous = Some(state.config.clone());
    state.config.open_mode = "folder".into();
    // 固定在写盘的共享读阶段，验证界面可读而下一笔修改不能越过回滚点。
    let shared = std::sync::RwLockWriteGuard::downgrade(state.data.take().unwrap());
    let reader = owner.0.clone();
    let (send, receive) = mpsc::channel();
    let read = thread::spawn(move || {
        send.send((
            reader.settings_snapshot(),
            reader.ball_snapshot(),
            reader.configuration(),
        ))
        .unwrap();
    });
    let writer = owner.0.clone();
    let write = thread::spawn(move || {
        writer.configure(ConfigPatch {
            ticket_gap: Some(7),
            ..Default::default()
        })
    });
    let observed = receive.recv_timeout(Duration::from_secs(2));
    assert!(!write.is_finished());
    drop(shared);
    state.data = Some(owner.0.state.write().unwrap());
    state.config = state.saving_previous.take().unwrap();
    drop(state);
    read.join().unwrap();
    write.join().unwrap().unwrap();
    let (settings, ball, config) = observed.unwrap();
    assert_eq!(settings["config"]["open_mode"], "none");
    assert_eq!(ball["config"]["open_mode"], "none");
    assert_eq!(config.open_mode, "none");
    drop(owner);
    let restored = Running(engine(fixture.path()));
    assert_eq!(restored.0.configuration().open_mode, "none");
    assert_eq!(restored.0.configuration().ticket_gap, 7);
}

#[test]
fn beta_preference_defaults_off_and_rolls_back_failed_save() {
    let fixture = tempfile::tempdir().unwrap();
    let session = fixture.path().join("rust-session.json");
    std::fs::write(
        &session,
        r#"{"config":{"update_check":false,"monitor_enabled":false},"tasks":[]}"#,
    )
    .unwrap();
    let engine = super::Engine::start(fixture.path(), |_| {}).unwrap();
    assert!(!engine.configuration().receive_beta_updates);
    assert!(engine.configuration().tool_store_external_url.is_empty());
    let patch: super::ConfigPatch = serde_json::from_str(
        r#"{"receive_beta_updates":true,"tool_store_url":"","tool_store_external_url":"https://ignored.invalid"}"#,
    ).unwrap();
    assert!(patch.receive_beta_updates.is_none());
    assert!(patch.tool_store_url.is_none() && patch.tool_store_external_url.is_none());
    let enable = |enabled| super::ConfigPatch {
        tool_store_external_url: Some(if enabled {
            "https://store.invalid/updates".into()
        } else {
            String::new()
        }),
        receive_beta_updates: Some(enabled),
        ..Default::default()
    };
    engine.configure(enable(true)).unwrap();
    assert!(!engine.configuration().update_check);
    engine.shutdown();

    let restarted = super::Engine::start(fixture.path(), |_| {}).unwrap();
    assert!(restarted.configuration().receive_beta_updates);
    assert_eq!(
        restarted.configuration().tool_store_external_url,
        "https://store.invalid/updates"
    );
    let pending = fixture.path().join("rust-session-0.next.json");
    std::fs::create_dir(&pending).unwrap();
    assert!(restarted.configure(enable(false)).is_err());
    assert!(restarted.configuration().receive_beta_updates);
    assert_eq!(
        restarted.configuration().tool_store_external_url,
        "https://store.invalid/updates"
    );
    std::fs::remove_dir(&pending).unwrap();
    restarted.configure(enable(false)).unwrap();
    restarted.shutdown();
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(session).unwrap()).unwrap();
    assert_eq!(saved["config"]["receive_beta_updates"], false);
    assert_eq!(saved["config"]["tool_store_external_url"], "");
}

#[test]
fn legacy_reports_without_identity_are_recovered_once_for_opening() {
    let fixture = tempfile::tempdir().unwrap();
    let old = fixture.path().join("winui");
    let data = fixture.path().join("rust");
    let output = fixture.path().join("diag_output");
    let report = output.join("report/report.html");
    let source = fixture.path().join("diag_input.tgz");
    let other = fixture.path().join("other.tgz");
    std::fs::create_dir_all(&old).unwrap();
    let records = serde_json::json!({
        source.to_str().unwrap(): { "status":"ok", "time":1700000000, "output_dir":output },
        other.to_str().unwrap(): { "status":"failed", "time":1699999999, "output_dir":output },
    });
    let history_file = old.join("processed.json");
    std::fs::write(&history_file, records.to_string()).unwrap();
    let engine = super::Engine::start_with_legacy(&data, Some(&old), |_| {}).unwrap();
    let id = "rust-1700000000000-1";
    assert!(engine.result_path(id, true).is_err());
    assert_eq!(engine.legacy_recovery(&old, false)["reports"], 0);

    // 磁盘重新可用后，较新的失败记录仍禁止接管其目录中的报告。
    std::fs::create_dir_all(report.parent().unwrap()).unwrap();
    std::fs::write(&report, "original WinUI report").unwrap();
    let mut failed = records.clone();
    failed[other.to_str().unwrap()]["time"] = 1700000001.into();
    std::fs::write(&history_file, failed.to_string()).unwrap();
    assert_eq!(engine.legacy_recovery(&old, false)["reports"], 0);

    std::fs::write(&history_file, records.to_string()).unwrap();
    assert_eq!(engine.legacy_recovery(&old, false)["reports"], 1);
    assert!(engine.result_path(id, true).is_err());
    assert_eq!(engine.legacy_recovery(&old, true)["reports"], 1);
    assert_eq!(engine.snapshot()["tasks"].as_array().unwrap().len(), 2);
    assert_eq!(engine.result_path(id, true).unwrap(), report);
    assert!(super::Engine::report_directory(&data, id).is_err());
    engine.shutdown();

    // 更早的 1.1.0 曾保存报告路径，但没有登记文件身份。
    let early_data = fixture.path().join("early");
    std::fs::create_dir_all(&early_data).unwrap();
    let session = std::fs::read(data.join("rust-session.json")).unwrap();
    let mut early: serde_json::Value = serde_json::from_slice(&session).unwrap();
    let task = early["tasks"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|task| task["id"] == id)
        .unwrap();
    task["legacy_report_info"] = serde_json::Value::Null;
    std::fs::write(early_data.join("rust-session.json"), early.to_string()).unwrap();
    let upgraded = super::Engine::start_with_legacy(&early_data, Some(&old), |_| {}).unwrap();
    assert_eq!(upgraded.result_path(id, true).unwrap(), report);
    upgraded.shutdown();

    let fresh_data = fixture.path().join("fresh");
    let first = super::Engine::start_with_legacy(&fresh_data, Some(&old), |_| {}).unwrap();
    assert_eq!(first.result_path(id, true).unwrap(), report);
    first.shutdown();

    std::fs::write(&report, "replaced WinUI report with different bytes").unwrap();
    let restarted = super::Engine::start_with_legacy(&data, Some(&old), |_| {}).unwrap();
    assert!(restarted.result_path(id, true).is_err());
    assert_eq!(restarted.legacy_recovery(&old, true)["reports"], 0);
    assert_eq!(
        std::fs::read_to_string(&history_file).unwrap(),
        records.to_string()
    );
    restarted.shutdown();
}

#[test]
fn legacy_recovery_is_confirmed_and_idempotent_after_partial_upgrade() {
    let fixture = tempfile::tempdir().unwrap();
    let old = fixture.path().join("winui");
    let new = fixture.path().join("rust");
    std::fs::create_dir_all(&old).unwrap();
    let missing_root = fixture.path().join("offline drive");
    let root = format!(r"\\?\{}", missing_root.display());
    let package = fixture.path().join("already-downloaded.tgz");
    std::fs::write(&package, "synthetic").unwrap();
    let signature = super::watch::Signature::read(&package).unwrap();
    let report_identity = super::paths::report_info(&package).unwrap();
    let stored_config = serde_json::json!({"watch_dirs":[root], "monitor_enabled":false});
    let stored_history = serde_json::json!({package.to_string_lossy(): {
        "time":1700000000, "status":"ok", "size":signature.size, "mtime_ns":signature.mtime_ns
    }});
    // 模拟 1.1.0 在发现 WinUI 核心文件之前已经写入 Rust 状态。
    let baseline = super::Engine::start_with_legacy(&new, Some(&old), |_| {}).unwrap();
    baseline.config("none").unwrap();
    baseline.shutdown();

    std::fs::write(old.join("config.json"), stored_config.to_string()).unwrap();
    std::fs::write(old.join("processed.json"), stored_history.to_string()).unwrap();
    let engine = super::Engine::start_with_legacy(&new, Some(&old), |_| {}).unwrap();
    assert!(engine.configuration().watch_dirs.is_empty());
    assert_eq!(engine.snapshot()["tasks"].as_array().unwrap().len(), 0);
    assert_eq!(engine.legacy_recovery(&old, false)["history"], 1);
    assert!(engine.configuration().watch_dirs.is_empty());

    assert_eq!(engine.legacy_recovery(&old, true)["applied"], true);
    assert_eq!(
        engine.configuration().watch_dirs,
        [missing_root.to_str().unwrap()]
    );
    assert!(!engine.configuration().monitor_enabled);
    assert_eq!(engine.configuration().open_mode, "none");
    assert_eq!(engine.snapshot()["tasks"][0]["state"], "succeeded");
    assert_eq!(engine.snapshot()["tasks"][0]["report"], "");
    assert_eq!(engine.snapshot()["tasks"][0]["summary"], "原报告不可用");
    assert!(engine.has_download_analysis(&package, &report_identity));
    assert!(!engine.has_download_analysis(
        &fixture.path().join("elsewhere/already-downloaded.tgz"),
        &report_identity
    ));
    engine
        .configure(super::ConfigPatch {
            watch_dirs: Some(vec![]),
            ..Default::default()
        })
        .unwrap();
    engine.shutdown();
    let restarted = super::Engine::start_with_legacy(&new, Some(&old), |_| {}).unwrap();
    assert!(restarted.configuration().watch_dirs.is_empty());
    assert_eq!(restarted.snapshot()["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(restarted.legacy_recovery(&old, false)["available"], false);
    restarted.shutdown();
}

#[test]
fn damaged_legacy_config_does_not_prevent_first_import_of_analysis_history() {
    let fixture = tempfile::tempdir().unwrap();
    let old = fixture.path().join("winui");
    let new = fixture.path().join("fresh");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("config.json"), "{not json").unwrap();
    let source = fixture.path().join("old.tgz");
    let record = serde_json::json!({source.to_string_lossy(): {"time":1700000000, "status":"ok"}});
    std::fs::write(old.join("processed.json"), record.to_string()).unwrap();
    let engine = super::Engine::start_with_legacy(&new, Some(&old), |_| {}).unwrap();
    assert_eq!(engine.snapshot()["tasks"][0]["state"], "succeeded");
    assert!(engine.configuration().watch_dirs.is_empty());
    assert_eq!(
        engine.legacy_recovery(&old, false)["errors"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        std::fs::read_to_string(old.join("config.json")).unwrap(),
        "{not json"
    );
    engine.shutdown();
}

#[test]
fn historical_failed_task_can_delete_original_with_matching_processed_signature() {
    let fixture = tempfile::tempdir().unwrap();
    let data = fixture.path().join("data");
    let original = fixture.path().join("diag_original.tgz");
    let replaced = fixture.path().join("diag_replaced.tgz");
    let unverified = fixture.path().join("diag_unverified.tgz");
    let running = Running(engine(&data));
    for path in [&original, &replaced, &unverified] {
        fs::write(path, "synthetic bad archive").unwrap();
    }
    let ids = running
        .0
        .enqueue(&[text(&original), text(&replaced), text(&unverified)])
        .unwrap();
    wait(&running.0, |s| {
        s["tasks"]
            .as_array()
            .is_some_and(|tasks| tasks.len() == 3 && tasks.iter().all(|t| t["state"] == "failed"))
    });
    running.0.shutdown();
    let session = data.join("rust-session.json");
    let mut saved: State = serde_json::from_slice(&fs::read(&session).unwrap()).unwrap();
    // 旧失败记录只保留了同路径此前成功处理的签名。
    for task in &mut saved.tasks {
        task.signature = None;
        task.source_info = None;
    }
    for path in [&original, &replaced] {
        saved
            .processed
            .insert(watch::key(path), Signature::read(path).unwrap());
    }
    fs::write(&session, serde_json::to_vec(&saved).unwrap()).unwrap();
    fs::write(&replaced, "another file at the same path").unwrap();

    let restored = Running(engine(&data));
    let plan = restored.0.delete_preview(&ids, None).unwrap();
    assert_eq!(
        plan["items"],
        json!([{"path": original, "directory": false}])
    );
    let id = plan["id"].as_u64().unwrap();
    assert_eq!(
        restored.0.delete_confirm(id, true, false).unwrap()["completed"],
        1
    );
    assert!(!original.exists());
    assert!(replaced.is_file() && unverified.is_file());
}

#[test]
fn historical_failed_task_can_delete_verified_winui_output_independently() {
    let fixture = tempfile::tempdir().unwrap();
    let old = fixture.path().join("winui");
    let data = fixture.path().join("rust");
    fs::create_dir(&old).unwrap();
    let source = fixture.path().join("diag_legacy.tgz");
    let output = analyzer::archive_output(&source);
    fs::create_dir_all(output.join("report")).unwrap();
    let report = output.join("report/report.html");
    fs::write(&report, "old report").unwrap();
    fs::write(&source, "synthetic invalid archive").unwrap();
    let signature = Signature::read(&source).unwrap();
    let running = Running(engine(&data));
    let ids = running.0.enqueue(&[text(&source)]).unwrap();
    assert_eq!(finish(&running.0, 1)["tasks"][0]["state"], "failed");
    running.0.shutdown();

    let records = json!({watch::key(&source): {
        "status": "ok", "time": 1700000000.0, "output_dir": output,
        "size": signature.size, "mtime_ns": signature.mtime_ns,
        "report_info": paths::report_info(&report).unwrap()
    }});
    let history = old.join("processed.json");
    fs::write(&history, records.to_string()).unwrap();
    let restored = Running(Engine::start_with_legacy(&data, Some(&old), |_| {}).unwrap());
    let plan = restored.0.delete_preview(&ids, None).unwrap();
    assert!(
        plan["items"]
            .as_array()
            .unwrap()
            .contains(&json!({"path": output, "directory": true}))
    );
    let id = plan["id"].as_u64().unwrap();
    fs::write(&report, "changed report").unwrap();
    assert!(restored.0.delete_confirm(id, false, true).is_err());
    let plan = restored.0.delete_preview(&ids, None).unwrap();
    assert_eq!(plan["items"], json!([{"path": source, "directory": false}]));
    restored.0.cancel_plan(plan["id"].as_u64().unwrap());

    let mut records = records;
    records[watch::key(&source)]["report_info"] = json!(paths::report_info(&report).unwrap());
    fs::write(&history, records.to_string()).unwrap();
    let plan = restored.0.delete_preview(&ids, None).unwrap();
    assert_eq!(
        restored
            .0
            .delete_confirm(plan["id"].as_u64().unwrap(), false, true)
            .unwrap()["completed"],
        1
    );
    assert!(!output.exists());
    assert!(source.is_file());
    assert_eq!(restored.0.snapshot()["tasks"][0]["id"], ids[0]);
    let plan = restored.0.delete_preview(&ids, None).unwrap();
    assert_eq!(plan["items"], json!([{"path": source, "directory": false}]));
    restored.0.cancel_plan(plan["id"].as_u64().unwrap());
}

#[test]
fn delete_stops_running_and_queued_tasks_before_removing_verified_sources() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let first = root.join("running.tgz");
    let queued = root.join("waiting.tgz");
    fs::write(&first, b"source").unwrap();
    fs::write(&queued, b"source").unwrap();
    let owner = Running(
        Engine::start_with(
            &root.join("state"),
            |_| {},
            timing(),
            |path, cancel, stage, _| {
                stage("正在写入");
                while !cancel.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(1));
                }
                assert!(path.is_file(), "源文件应在后台写入结束后删除");
                fs::write(path.with_extension("stopped"), b"worker released").unwrap();
                Err(analyzer::AnalysisError::Incomplete("已取消".into()))
            },
        )
        .unwrap(),
    );
    let ids = owner.0.enqueue(&[text(&first), text(&queued)]).unwrap();
    wait(&owner.0, |state| state["tasks"][0]["stage"] == "正在写入");
    for id in &ids {
        let outcome = owner
            .0
            .batch_files([(id.clone(), [true, false])].into(), true)
            .unwrap();
        assert_eq!(outcome["completed"], 0);
        assert_eq!(outcome["failures"].as_array().unwrap().len(), 1);
        assert_eq!(
            owner.0.remove_batch(std::slice::from_ref(id), &[]).unwrap()["completed"],
            0
        );
    }
    assert!(first.exists() && queued.exists() && !first.with_extension("stopped").exists());
    for id in [&ids[1], &ids[0]] {
        assert_eq!(
            owner
                .0
                .task_delete_options(std::slice::from_ref(id))
                .unwrap()["sources"],
            true
        );
        assert_eq!(
            owner
                .0
                .delete_tasks(std::slice::from_ref(id), true, false)
                .unwrap()["completed"],
            1
        );
    }
    assert!(first.with_extension("stopped").is_file());
    assert!(!first.exists() && !queued.exists());
    assert_eq!(owner.0.snapshot()["tasks"], json!([]));
}

#[test]
fn smart_alerts_match_report_and_restore_from_verified_history() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("diag");
    fs::create_dir(&root).unwrap();
    let owner = Running(engine(&fixture.path().join("data")));
    let devices = json!([
        {"disk_info":{"name":"nvme0","serial":"n"},"smart_info":{"report":[{"id":5,"raw":9}]}},
        {"disk_info":{"name":"sda","slot":"ata1"},"smart_info":{"report":[{"id":5,"raw":0}]}},
        {"disk_info":{"name":"sdb","serial":"DISK-B","model":"A&B","label":"Hard Drive 2","slot":"ata2","dev_name":"/dev/sdb"},"smart_info":{"report":[{"id":5,"raw":393216,"raw_string":"0 (0 6)"},{"id":197,"raw_string":"2"},{"id":198,"raw":4}]}},
        {"disk_info":{"name":"sdc","slot":"ata3","used_for":"Storage Pool 1"},"smart_info":{"report":[{"id":199,"raw":7}]}}
    ]);
    fs::write(
        root.join("sysinfo.json"),
        json!({"sn":"SYNTHETIC0000001","disk":{"devices":devices}}).to_string(),
    )
    .unwrap();
    let ids = owner.0.enqueue(&[text(&root)]).unwrap();
    let task = &finish(&owner.0, 1)["tasks"][0];
    assert_eq!(task["smart"]["disks"].as_array().unwrap().len(), 2);
    assert_eq!(
        task["smart"]["disks"][0]["values"],
        json!({"5":"393216","197":"2","198":"4"})
    );
    assert_eq!(task["smart"]["disks"][1]["values"], json!({"199":"7"}));
    let path = Path::new(task["report"].as_str().unwrap());
    let info = paths::report_info(path).unwrap();
    assert_eq!(owner.0.smart_anchor(&ids[0], &info).unwrap(), "disk-hdd-1");
    owner.0.lock_state().tasks[0].smart = None;
    owner.0.restore_smart(&ids).unwrap();
    assert_eq!(owner.0.snapshot()["tasks"][0]["smart"], task["smart"]);
    fs::write(
        root.join("sysinfo.json"),
        r#"{"sn":"SYNTHETIC0000001","disk":{"devices":[]}}"#,
    )
    .unwrap();
    assert!(owner.0.reanalyze(&ids[0]).unwrap());
    let refreshed = finish(&owner.0, 1);
    assert_eq!(refreshed["tasks"][0]["smart"]["disks"], json!([]));
    assert!(owner.0.smart_anchor(&ids[0], &info).is_err());
    owner.0.lock_state().tasks[0].smart = None;
    fs::write(path, "replaced").unwrap();
    owner.0.restore_smart(&ids).unwrap();
    assert!(owner.0.snapshot()["tasks"][0]["smart"].is_null());
}

#[test]
fn mobile_delete_scopes_separate_original_and_decoded_zip() {
    for original_first in [true, false] {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("mobile.xlog");
        let archive = fixture.path().join("decoded.zip");
        let output = fixture.path().join("decoded");
        fs::write(&source, "source").unwrap();
        fs::write(&archive, "zip").unwrap();
        fs::create_dir(&output).unwrap();
        let owner = Running(engine(&fixture.path().join("data")));
        owner
            .0
            .lock_state()
            .transfer_roots
            .push(fixture.path().into());
        owner
            .0
            .register_mobile_result(MobileResult {
                task_id: None,
                source: source.clone(),
                archive: archive.clone(),
                output: output.clone(),
                output_identity: paths::directory_identity(&output).unwrap(),
                serial: String::new(),
                log_type: "安卓".into(),
                customer: String::new(),
            })
            .unwrap();
        owner.0.release_transfers(&[fixture.path().to_owned()]);
        let id = owner.0.snapshot()["tasks"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let ids = std::slice::from_ref(&id);
        // ZIP 和目录共用一个删除选项，不能因为目录可用就忽略被占用的 ZIP。
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&archive)
            .unwrap();
        assert_eq!(
            owner.0.task_delete_options(ids).unwrap(),
            json!({"sources":true,"results":false,"source_path":source,"result_paths":[]})
        );
        drop(held);
        assert_eq!(
            owner.0.task_delete_options(ids).unwrap(),
            json!({"sources":true,"results":true,"source_path":source,"result_paths":[archive,output]})
        );
        owner
            .0
            .delete_tasks(ids, original_first, !original_first)
            .unwrap();
        assert_eq!(source.exists(), !original_first);
        assert_eq!(output.exists(), original_first);
        assert_eq!(archive.exists(), original_first);
        assert_eq!(owner.0.snapshot()["tasks"].as_array().unwrap().len(), 1);
        let scopes = std::collections::BTreeMap::from([(id, [!original_first, original_first])]);
        let result = owner.0.batch_files(scopes, true).unwrap();
        assert_eq!(result["failures"], json!([]));
        assert!(!source.exists() && !output.exists() && !archive.exists());
        assert_eq!(owner.0.snapshot()["tasks"], json!([]));
    }
}
