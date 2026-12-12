use nasdiag_tauri::{
    analyzer,
    engine::{ConfigPatch, Engine},
};
use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

fn string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
fn archive(path: &Path) {
    let file = fs::File::create(path).unwrap();
    let writer = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
    let mut tar = tar::Builder::new(writer);
    for (name, bytes) in [
        ("./sysinfo.json", br#"{"sn":"SYNTHETIC001"}"#.as_slice()),
        (
            "./log/kern.log",
            b"2026-10-05 10:00:00 kernel: BUG: kernel NULL pointer dereference\n".as_slice(),
        ),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, name, bytes).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap();
}
fn confirm_id(plan: &serde_json::Value) -> u64 {
    plan["id"].as_u64().unwrap()
}

#[test]
fn archive_preserves_report_and_rejects_occupied_destination() {
    let dir = tempfile::tempdir().unwrap();
    let stash = dir.path().join("archive");
    fs::create_dir(&stash).unwrap();
    let data = dir.path().join("data");
    let engine = Engine::start(&data, |_| {}).unwrap();
    engine
        .configure(ConfigPatch {
            archive_dir: Some(string(&stash)),
            ..Default::default()
        })
        .unwrap();
    let input = dir.path().join("diag_input.tgz");
    archive(&input);
    let ids = engine.enqueue(&[string(&input)]).unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    let output = loop {
        if engine.snapshot()["tasks"][0]["state"] == "succeeded" {
            break engine.result_path(&ids[0], true).unwrap();
        }
        assert!(Instant::now() < until, "{:?}", engine.snapshot()["tasks"]);
        thread::sleep(Duration::from_millis(25));
    };
    let plan = engine.archive_preview(&ids, None).unwrap();
    assert_eq!(plan["items"][0]["serial"], "SYNTHETIC001", "{plan}");
    let target = std::path::PathBuf::from(plan["items"][0]["target"].as_str().unwrap());
    fs::create_dir(target.parent().unwrap()).unwrap();
    let occupied = engine.archive_confirm(confirm_id(&plan)).unwrap();
    assert_eq!(occupied["completed"], 0);
    assert!(input.exists());
    assert!(!target.exists());
    let plan = engine.archive_preview(&ids, None).unwrap();
    let actual = std::path::PathBuf::from(plan["items"][0]["target"].as_str().unwrap());
    let source_bytes = fs::read(&input).unwrap();
    let archived = engine.archive_confirm(confirm_id(&plan)).unwrap();
    assert_eq!(archived["completed"], 1, "{archived}");
    assert!(!input.exists());
    assert_ne!(target, actual);
    assert_eq!(fs::read(&actual).unwrap(), source_bytes);
    assert!(output.is_file());
    assert_eq!(engine.result_path(&ids[0], true).unwrap(), output);
    assert_eq!(engine.snapshot()["tasks"][0]["source"], string(&actual));
    assert_eq!(engine.drag_file(&ids[0]).unwrap().path, actual);
    engine.shutdown();
    let restart = Engine::start(&data, |_| {}).unwrap();
    assert_eq!(restart.result_path(&ids[0], true).unwrap(), output);
    assert_eq!(restart.snapshot()["tasks"][0]["source"], string(&actual));
    assert_eq!(restart.drag_file(&ids[0]).unwrap().path, actual);
    restart.shutdown();
}

#[test]
fn cleanup_executes_only_selected_preview_categories_and_rejects_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let watch = dir.path().join("watch");
    fs::create_dir(&watch).unwrap();
    let engine = Engine::start(&dir.path().join("data"), |_| {}).unwrap();
    engine
        .configure(ConfigPatch {
            watch_dirs: Some(vec![string(&watch)]),
            monitor_enabled: Some(false),
            ..Default::default()
        })
        .unwrap();
    let source = watch.join("diag_first.tgz");
    archive(&source);
    let ids = engine.enqueue(&[string(&source)]).unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    while engine.snapshot()["tasks"][0]["state"] != "succeeded" {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(25));
    }
    let output = analyzer::archive_output(&source);
    let plan = engine.delete_preview(&[], Some(&string(&watch))).unwrap();
    let later = watch.join("diag_later.tgz");
    archive(&later);
    assert_eq!(plan["items"].as_array().unwrap().len(), 2);
    let cleaned = engine
        .delete_confirm(confirm_id(&plan), false, true)
        .unwrap();
    assert_eq!(cleaned["completed"], 1, "{cleaned}");
    assert!(!output.exists());
    assert!(source.exists() && later.exists());
    assert!(engine.result_path(&ids[0], true).is_err());
    let plan = engine.delete_preview(&[], Some(&string(&watch))).unwrap();
    let saved = watch.join("discarded.tgz");
    fs::rename(&source, &saved).unwrap();
    fs::copy(&saved, &source).unwrap();
    fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        .unwrap();
    assert!(
        engine
            .delete_confirm(confirm_id(&plan), true, false)
            .is_err()
    );
    assert!(source.exists() && later.exists());
    let plan = engine.delete_preview(&[], Some(&string(&watch))).unwrap();
    engine.cancel_plan(confirm_id(&plan));
    assert!(
        engine
            .delete_confirm(confirm_id(&plan), true, false)
            .is_err()
    );
    assert!(source.exists() && later.exists());
    let plan = engine.delete_preview(&[], Some(&string(&watch))).unwrap();
    let cleaned = engine
        .delete_confirm(confirm_id(&plan), true, false)
        .unwrap();
    // 重新预览后按当前可见文件确认，覆盖未分析包及替换后重新确认的包。
    assert_eq!(cleaned["completed"], 2, "{cleaned}");
    assert!(!source.exists() && !later.exists() && saved.exists());
    engine.shutdown();
}

#[test]
fn cleanup_rejects_hard_links_and_junctions_inside_verified_output() {
    let dir = tempfile::tempdir().unwrap();
    let watch = dir.path().join("watch");
    fs::create_dir(&watch).unwrap();
    let engine = Engine::start(&dir.path().join("data"), |_| {}).unwrap();
    engine
        .configure(ConfigPatch {
            watch_dirs: Some(vec![string(&watch)]),
            monitor_enabled: Some(false),
            ..Default::default()
        })
        .unwrap();
    let source = watch.join("diag_sample.tgz");
    archive(&source);
    let ids = engine.enqueue(&[string(&source)]).unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    while engine.snapshot()["tasks"][0]["state"] != "succeeded" {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(25));
    }
    let report = engine.result_path(&ids[0], true).unwrap();
    let other = dir.path().join("unrelated");
    fs::write(&other, b"protected").unwrap();
    let inside = analyzer::archive_output(&source).join("hard-link");
    fs::hard_link(&other, &inside).unwrap();
    assert!(engine.delete_preview(&ids, None).is_err());
    assert!(source.is_file() && report.is_file());
    assert_eq!(fs::read(&other).unwrap(), b"protected");
    fs::remove_file(inside).unwrap();

    let protected_dir = dir.path().join("protected");
    fs::create_dir(&protected_dir).unwrap();
    let protected_file = protected_dir.join("outside.txt");
    fs::write(&protected_file, b"outside").unwrap();
    let junction = analyzer::archive_output(&source).join("junction");
    let output = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&junction)
        .arg(&protected_dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(engine.delete_preview(&ids, None).is_err());
    assert!(source.is_file() && report.is_file());
    assert_eq!(fs::read(protected_file).unwrap(), b"outside");
    fs::remove_dir(junction).unwrap();
    engine.shutdown();
}

#[test]
fn cleanup_preserves_trailing_dot_in_verified_windows_paths() {
    let dir = tempfile::tempdir().unwrap();
    let watch = dir.path().join("watch");
    let output = watch.join("diag_legacy");
    let samba = output.join("samba");
    fs::create_dir_all(&samba).unwrap();
    let exact_samba = fs::canonicalize(&samba).unwrap();
    let trailing = exact_samba.join("log.");
    fs::write(&trailing, b"trailing dot").unwrap();
    let retained = dir.path().join("log");
    fs::write(&retained, b"outside").unwrap();

    let engine = Engine::start(&dir.path().join("data"), |_| {}).unwrap();
    engine
        .configure(ConfigPatch {
            watch_dirs: Some(vec![string(&watch)]),
            monitor_enabled: Some(false),
            ..Default::default()
        })
        .unwrap();
    let preview = engine.delete_preview(&[], Some(&string(&watch)));
    if preview.is_err() {
        fs::remove_file(&trailing).unwrap();
    }
    let preview = preview.unwrap();
    assert_eq!(preview["items"].as_array().unwrap().len(), 1);
    assert_eq!(fs::read(&trailing).unwrap(), b"trailing dot");

    let ordinary = exact_samba.join("log");
    fs::write(&ordinary, b"ordinary name").unwrap();
    assert!(
        engine
            .delete_confirm(confirm_id(&preview), false, true)
            .is_err()
    );
    assert_eq!(fs::read(&trailing).unwrap(), b"trailing dot");
    assert_eq!(fs::read(&ordinary).unwrap(), b"ordinary name");

    let preview = engine.delete_preview(&[], Some(&string(&watch))).unwrap();
    let result = engine
        .delete_confirm(confirm_id(&preview), false, true)
        .unwrap();
    assert_eq!(result["completed"], 1, "{result}");
    assert!(!output.exists());
    assert_eq!(fs::read(&retained).unwrap(), b"outside");
    engine.shutdown();
}

#[test]
fn cleanup_discovers_client_logs_and_automatic_scope_preserves_other_files() {
    use nasdiag_tauri::{
        engine::{CLOUD_DOWNLOADS_FILE, CleanupKind},
        paths,
    };
    use std::{io::Write, time::SystemTime};

    let dir = tempfile::tempdir().unwrap();
    let watch = dir.path().join("watch");
    let data = dir.path().join("data");
    fs::create_dir(&watch).unwrap();
    let engine = Engine::start(&data, |_| {}).unwrap();
    engine
        .configure(ConfigPatch {
            watch_dirs: Some(vec![string(&watch)]),
            monitor_enabled: Some(false),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        engine.configuration().cleanup_kinds,
        vec![CleanupKind::Results]
    );

    let zip = |name: &str, entries: &[(&str, &str)]| {
        let path = watch.join(name);
        let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        for (name, content) in entries {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(content.as_bytes()).unwrap();
        }
        writer.finish().unwrap();
        path
    };
    let ios = zip(
        "TEST000000000000_user_iPhone Pro_01234567-abcd-1234-9876-0123456789ab_2026-12-05_17_37_14_Logs (1).zip",
        &[("Log/UgLogs/day.txt", "log")],
    );
    let harmony = zip(
        "TEST000000000000_user_HUAWEI_01234567-abcd-1234-9876-0123456789ab_2026-12-05_09_59_20.zip",
        &[("device.txt", "log")],
    );
    let decoded = zip(
        "TEST000000000000_user_iPhone Pro_01234567-abcd-1234-9876-0123456789ab_2026-12-05_17_37_14_Logs (1)-decoded.zip",
        &[("decoded.txt", "log")],
    );
    let pc = zip(
        "pc.zip",
        &[
            ("MainProcess_win32_101.log", "UGREEN NAS"),
            ("UgreenNasPro_win32_101.log", "UGREEN NAS"),
        ],
    );
    let player = zip("output.zip", &[("UGNPlayer.log", "player log")]);
    let cloud_player = zip("download.zip", &[("opaque.bin", "provider data")]);
    let replaced = zip("replaced.zip", &[("UGNPlayer.log", "previous file")]);
    let ordinary = zip(
        "ordinary-player-decoded.zip",
        &[("README.txt", "unrelated")],
    );
    let fresh = zip("fresh.zip", &[("Log/UgLogs/day.xlog", "log")]);
    let firmware = watch.join("diag_firmware.tgz");
    archive(&firmware);
    let result_dir = watch.join("diag_prior");
    fs::create_dir(&result_dir).unwrap();
    let xlog = watch.join("android.xlog");
    fs::write(&xlog, b"mobile log").unwrap();
    let old = SystemTime::now() - Duration::from_secs(5 * 86_400);
    let age = |file: &Path| {
        fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(old)
            .unwrap()
    };
    for path in [
        &ios,
        &harmony,
        &decoded,
        &xlog,
        &pc,
        &player,
        &cloud_player,
        &replaced,
        &ordinary,
        &firmware,
    ] {
        age(path);
    }
    fs::write(data.join(CLOUD_DOWNLOADS_FILE), serde_json::to_vec(&serde_json::json!({
        "player": {"log":{"kind":"player"}, "source":cloud_player, "identity": paths::report_info(&cloud_player).unwrap()},
        "replaced": {"log":{"kind":"player"}, "source":replaced, "identity": paths::report_info(&replaced).unwrap()},
    })).unwrap()).unwrap();
    let original = watch.join("moved.original");
    fs::rename(&replaced, &original).unwrap();
    fs::copy(&original, &replaced).unwrap();
    age(&replaced);

    let preview = engine.cleanup_preview(&string(&watch), 1).unwrap();
    assert_eq!(
        preview["counts"],
        serde_json::json!({"sources": 9, "results": 1, "documents": 0})
    );
    engine.cancel_plan(confirm_id(&preview));
    engine
        .configure(ConfigPatch {
            cleanup_enabled: Some(true),
            cleanup_kinds: Some(vec![CleanupKind::Mobile, CleanupKind::Player]),
            ..Default::default()
        })
        .unwrap();
    engine.cleanup_expired().unwrap();
    for path in [&ios, &harmony, &decoded, &xlog, &player, &cloud_player] {
        assert!(!path.exists(), "not cleaned: {path:?}");
    }
    for path in [
        &pc,
        &ordinary,
        &fresh,
        &firmware,
        &result_dir,
        &replaced,
        &original,
    ] {
        assert!(path.exists(), "unexpected deletion: {path:?}");
    }
    let preview = engine.cleanup_preview(&string(&watch), 2).unwrap();
    assert_eq!(
        preview["counts"],
        serde_json::json!({"sources": 3, "results": 1, "documents": 0})
    );
    let manual = engine
        .delete_confirm(confirm_id(&preview), true, false)
        .unwrap();
    assert_eq!(manual["completed"], 3);
    assert!(!pc.exists() && !fresh.exists() && !firmware.exists());
    assert!(ordinary.exists() && replaced.exists() && result_dir.exists());
    engine.shutdown();
    let restored = Engine::start(&data, |_| {}).unwrap();
    assert_eq!(
        restored.configuration().cleanup_kinds,
        vec![CleanupKind::Mobile, CleanupKind::Player]
    );
    restored.shutdown();
}

#[test]
fn manual_cleanup_only_removes_registered_empty_customer_folders_after_rechecking() {
    use nasdiag_tauri::engine::CLOUD_DOWNLOADS_FILE;
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let root = dir.path().join("watch");
    let customer = root.join("客户甲");
    let unrelated = root.join("保留空目录");
    let local = root.join("本地用户");
    for folder in [&customer, &unrelated, &local] {
        fs::create_dir_all(folder).unwrap();
    }
    let engine = Engine::start(&data, |_| {}).unwrap();
    engine
        .configure(ConfigPatch {
            watch_dirs: Some(vec![string(&root)]),
            monitor_enabled: Some(false),
            ..Default::default()
        })
        .unwrap();
    let downloads = serde_json::json!({
        "cloud": {"log":{"kind":"firmware"}, "source":customer.join("diag_old.tgz"), "root":customer, "customer":"客户甲"},
        "local": {"log":{"kind":"client"}, "source":local.join("old.zip"), "root":local, "customer":"本地用户", "local":true}
    });
    fs::write(
        data.join(CLOUD_DOWNLOADS_FILE),
        serde_json::to_vec(&downloads).unwrap(),
    )
    .unwrap();
    let preview = |id| engine.cleanup_preview(&string(&root), id).unwrap();
    let plan = preview(1);
    assert_eq!(plan["counts"]["empty"], 1);
    assert_eq!(
        engine
            .confirm_cleanup(confirm_id(&plan), false, true, false, false)
            .unwrap()["completed"],
        0
    );
    assert!(customer.exists());
    let plan = preview(2);
    let late = customer.join("keep.txt");
    fs::write(&late, "synthetic").unwrap();
    assert!(
        engine
            .confirm_cleanup(confirm_id(&plan), false, false, false, true)
            .is_err()
    );
    assert_eq!(fs::read_to_string(&late).unwrap(), "synthetic");
    fs::remove_file(&late).unwrap();
    let plan = preview(3);
    fs::rename(&customer, dir.path().join("previous")).unwrap();
    fs::create_dir(&customer).unwrap();
    assert!(
        engine
            .confirm_cleanup(confirm_id(&plan), false, false, false, true)
            .is_err()
    );
    assert!(customer.is_dir());
    let result = engine
        .confirm_cleanup(confirm_id(&preview(4)), false, false, false, true)
        .unwrap();
    assert_eq!(result["completed"], 1, "{result}");
    assert!(!customer.exists());
    assert!(unrelated.is_dir() && local.is_dir() && root.is_dir());
    engine.shutdown();
}

#[test]
fn folder_cleanup_removes_empty_second_level_directories_in_both_modes() {
    use nasdiag_tauri::engine::CleanupKind;
    use std::time::SystemTime;

    let dir = tempfile::tempdir().unwrap();
    let watch = dir.path().join("watch");
    let manual = watch.join("手动客户");
    let automatic = watch.join("自动客户");
    let mixed = watch.join("保留其它文件");
    let untouched = watch.join("原有空目录");
    for parent in [&manual, &automatic, &mixed, &untouched] {
        fs::create_dir_all(parent).unwrap();
    }
    let engine = Engine::start(&dir.path().join("data"), |_| {}).unwrap();
    engine
        .configure(ConfigPatch {
            watch_dirs: Some(vec![string(&watch)]),
            monitor_enabled: Some(false),
            ..Default::default()
        })
        .unwrap();

    let original = manual.join("diag_manual.tgz");
    let result = manual.join("diag_manual");
    archive(&original);
    fs::create_dir(&result).unwrap();

    let plan = engine.cleanup_preview(&string(&watch), 1).unwrap();
    assert_eq!(
        plan["counts"],
        serde_json::json!({"sources":1,"results":1,"documents":0})
    );
    let completed = engine
        .delete_confirm(confirm_id(&plan), false, true)
        .unwrap();
    assert_eq!(completed["completed"], 1);
    assert!(original.is_file() && !result.exists());

    let plan = engine.cleanup_preview(&string(&watch), 2).unwrap();
    let completed = engine
        .delete_confirm(confirm_id(&plan), true, false)
        .unwrap();
    assert_eq!(completed["completed"], 1);
    assert!(!manual.exists(), "{completed}");

    let marker = mixed.join("notes.txt");
    fs::write(&marker, "用户文件").unwrap();
    for parent in [&automatic, &mixed] {
        let package = parent.join("diag_expired.tgz");
        archive(&package);
        fs::File::options()
            .write(true)
            .open(&package)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(5 * 86_400))
            .unwrap();
    }
    engine
        .configure(ConfigPatch {
            cleanup_enabled: Some(true),
            cleanup_kinds: Some(vec![CleanupKind::Firmware]),
            ..Default::default()
        })
        .unwrap();
    engine.cleanup_expired().unwrap();
    assert!(!automatic.exists());
    assert!(!mixed.join("diag_expired.tgz").exists());
    assert_eq!(fs::read_to_string(marker).unwrap(), "用户文件");
    assert!(watch.is_dir() && untouched.is_dir());
    engine.shutdown();
}
