//! 复用现版存储回归边界的合成材料，覆盖历史/来源隔离和数据库只读；不连接设备。
use nasdiag_tauri::{analyzer, structured};
use rusqlite::{Connection, params};
use std::{fs, path::Path, sync::atomic::AtomicBool};

fn write(root: &Path, name: &str, text: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}
fn collect(root: &Path) -> (structured::Structured, analyzer::Scan) {
    let cancel = AtomicBool::new(false);
    let mut scan = analyzer::scan(root, &cancel).unwrap();
    let data = structured::collect(root, &mut scan, &cancel).unwrap();
    (data, scan)
}
const SCHEMA: &str = "
CREATE TABLE disk(id INTEGER,model TEXT,serial TEXT,type TEXT,size INTEGER,created_at TEXT,last_register_at TEXT);
CREATE TABLE disk_detection_result(id INTEGER,disk_id INTEGER,created_at TEXT,run_type INTEGER,status INTEGER,extra TEXT);
CREATE TABLE disk_detection_plan(id INTEGER,name TEXT,is_default INTEGER,disk_detection_types TEXT,schedule TEXT,status INTEGER);
CREATE TABLE pool(id INTEGER,name TEXT,vg_name TEXT,level TEXT,raid_devices INTEGER,members TEXT);
CREATE TABLE volume(pool_id INTEGER,name TEXT,mnt_point TEXT,lv_name TEXT,extra TEXT,lv_size INTEGER);
";
#[test]
fn database_preserves_missing_zero_original_status_nvme_names_and_complete_history() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("storage_db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute("INSERT INTO disk VALUES(1,'SYNTHETIC-HDD','TEST-SN','hdd',4000000000000,'1700000000','1700001000')", []).unwrap();
    for (id, status, extra) in [
        (
            1,
            0,
            r#"{"ata_smart_attributes":{"table":[{"id":5,"name":"Reallocated_Sector_Ct","raw":null}]}}"#,
        ),
        (
            2,
            6,
            r#"{"error_count_total":0,"ata_smart_attributes":{"table":[{"id":197,"name":"Current_Pending_Sector","raw":{"value":12,"string":"12"}},{"id":199,"name":"UDMA_CRC_Error_Count","raw":0}]}}"#,
        ),
        (
            3,
            9,
            r#"{"ata_smart_attributes":{"table":[{"id":5,"name":"data_units_read","raw":{"value":9999999,"string":"9999999"}}]}}"#,
        ),
    ] {
        db.execute(
            "INSERT INTO disk_detection_result VALUES(?1,1,?2,1,?3,?4)",
            params![id, format!("2026-10-0{id} 10:00:00"), status, extra],
        )
        .unwrap();
    }
    drop(db);
    let before = fs::read(&path).unwrap();
    let (data, _) = collect(root.path());
    let disk = &data.storage.database.disks[0];
    assert_eq!(disk.records.len(), 3);
    assert_eq!(disk.records[0].number("realloc"), "-");
    assert_eq!(disk.records[1].number("errors"), "0");
    assert!(disk.records[1].warning("pending"));
    assert_eq!(disk.records[2].number("realloc"), "-");
    assert!(!disk.records[2].attrs[0].warning);
    assert_eq!(data.storage.database.failures, 1);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(
        fs::read_dir(root.path()).unwrap().count(),
        1,
        "读取不能生成 journal/shm/明文副本"
    );
    let report = analyzer::analyze(root.path(), &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    assert!(html.contains("未确认成功（状态0）") && html.contains("未知状态（原值9）"));
    assert!(html.contains("完整SMART记录") && html.contains("data_units_read"));
}
#[test]
fn database_result_rows_survive_missing_disk_table() {
    let root = tempfile::tempdir().unwrap();
    let db = Connection::open(root.path().join("STORAGE_DB.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE disk_detection_result(id INTEGER,disk_id INTEGER,created_at TEXT,run_type INTEGER,status INTEGER,extra TEXT); INSERT INTO disk_detection_result VALUES(1,23,'2026-10-01',2,6,NULL);").unwrap();
    drop(db);
    let (data, _) = collect(root.path());
    assert_eq!(data.storage.database.disks[0].id, 23);
    assert_eq!(data.storage.database.failures, 1);
    assert!(data.warnings.iter().any(|w| w.contains("disk 表读取失败")));
}
#[test]
fn long_windows_capture_path_reads_database_without_changing_source() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("storage_db");
    let db = Connection::open(&source).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch("INSERT INTO disk VALUES(1,'LONG-PATH','SYNTHETIC-LONG','hdd',1,'','');")
        .unwrap();
    drop(db);
    let mut capture = fixture.path().join("采集目录 # % &");
    while capture.as_os_str().len() < 300 {
        capture.push("nested-capture-directory-1234567890");
    }
    fs::create_dir_all(&capture).unwrap();
    let target = capture.join("storage_db");
    fs::copy(&source, &target).unwrap();
    let before = fs::read(&target).unwrap();
    let (data, _) = collect(&capture);
    assert_eq!(data.storage.database.disks.len(), 1, "{:?}", data.warnings);
    assert_eq!(fs::read(&target).unwrap(), before);
    assert_eq!(fs::read_dir(&capture).unwrap().count(), 1);
}
#[test]
fn wal_snapshot_reads_pending_records_without_creating_shm_or_changing_source() {
    let fixture = tempfile::tempdir().unwrap();
    let original = fixture.path().join("origin");
    fs::create_dir(&original).unwrap();
    let source = original.join("storage_db");
    let db = Connection::open(&source).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); INSERT INTO disk VALUES(1,'WAL-ONLY','SYNTHETIC-WAL','hdd',1,'','');").unwrap();
    let capture = fixture.path().join("capture");
    fs::create_dir(&capture).unwrap();
    fs::copy(&source, capture.join("storage_db")).unwrap();
    fs::copy(
        original.join("storage_db-wal"),
        capture.join("storage_db-wal"),
    )
    .unwrap();
    let before = fs::read(capture.join("storage_db-wal")).unwrap();
    let (data, _) = collect(&capture);
    assert_eq!(data.storage.database.disks.len(), 1);
    assert_eq!(data.storage.database.disks[0].model, "WAL-ONLY");
    assert!(!capture.join("storage_db-shm").exists());
    assert_eq!(fs::read(capture.join("storage_db-wal")).unwrap(), before);
    drop(db);
}

#[test]
fn journal_exact_message_and_boot_anchor_merge_without_time_tolerance() {
    let root = tempfile::tempdir().unwrap();
    let boot = "Linux version SYNTHETIC";
    let fault = "BTRFS error (device sda): I/O error sector 23";
    write(
        root.path(),
        "log/kern.log",
        &format!(
            "2026-10-01T11:00:00.100+08:00 NAS kernel: {boot}\n2026-10-01T11:00:01+08:00 NAS kernel: scsi host0: ahci\n2026-10-01T11:00:02+08:00 NAS kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n2026-10-01T12:00:39.837+08:00 NAS kernel: {fault}\n"
        ),
    );
    write(
        root.path(),
        "log/journal-5days.log",
        &format!("Oct  1 11:00:00 NAS kernel: {boot}\nOct  1 12:00:37 NAS kernel: {fault}\n"),
    );
    write(
        root.path(),
        "ugvolume.log",
        "INFO 2026-10-01 11:01:00 slot[ata3]#011disk[HDD]sda#011sn[SYNTHETIC-HISTORY]\n",
    );
    let (data, _) = collect(root.path());
    let groups: Vec<_> = data
        .storage
        .groups
        .iter()
        .filter(|g| g.title == "BTRFS文件系统错误")
        .collect();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].count, 1);
    assert_eq!(groups[0].sources.len(), 2);
    assert_eq!(groups[0].identities[0].serial, "SYNTHETIC-HISTORY");
}
#[test]
fn ambiguous_date_offsets_do_not_assign_naive_identity_even_when_candidate_agrees() {
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "log/kern.log",
        "2026-10-01T11:00:00+08:00 NAS kernel: observation\n2026-10-01T11:01:00Z NAS kernel: observation\n2026-10-01T12:00:00+08:00 NAS kernel: BTRFS error (device sda): fault\n",
    );
    write(
        root.path(),
        "ugvolume.log",
        "INFO 2026-10-01 10:00:00 slot[ata2]#011disk[HDD]sda#011sn[AMBIGUOUS]\n",
    );
    let (data, _) = collect(root.path());
    assert!(data.storage.groups[0].identities[0].serial.is_empty());
    assert_eq!(data.storage.groups[0].candidates[0].serial, "AMBIGUOUS");
}
#[test]
fn smart_health_thresholds_use_named_attributes_and_missing_is_not_healthy_zero() {
    for (raw, label) in [(1, "轻微预警"), (100, "警告"), (1000, "严重")] {
        let attrs = serde_json::from_value::<Vec<structured::SmartAttr>>(
            serde_json::json!([{"id":5,"name":"Reallocated_Sector_Ct","raw":raw}]),
        )
        .unwrap();
        let disk = structured::disk_row(structured::DiskInfo::default(), &attrs);
        assert_eq!(disk.health.label, label);
    }
    let disk = structured::disk_row(structured::DiskInfo::default(), &[]);
    assert_eq!(disk.health.label, "未确认");
    let attrs = serde_json::from_value::<Vec<structured::SmartAttr>>(
        serde_json::json!([{"id":5,"name":"data_units_read","raw":999999}]),
    )
    .unwrap();
    let disk = structured::disk_row(
        structured::DiskInfo {
            name: "nvme0n1".into(),
            ..structured::DiskInfo::default()
        },
        &attrs,
    );
    assert_eq!(disk.health.label, "不适用");
    assert!(disk.health.realloc.is_none());
}
#[test]
fn duplicate_sources_preserve_same_source_repeats_and_unique_sector_events() {
    let root = tempfile::tempdir().unwrap();
    let event =
        "2026-10-01T12:00:00.123+08:00 NAS kernel: BTRFS error (device sda): I/O error sector 1\n";
    write(root.path(), "log/kern.log", &format!("{event}{event}"));
    write(
        root.path(),
        "log/syslog",
        &format!(
            "{event}2026-10-01T12:00:00.456+08:00 NAS kernel: BTRFS error (device sda): I/O error sector 2\n"
        ),
    );
    write(
        root.path(),
        "ugvolume.log",
        "INFO 2026-10-01 11:00:00 slot[ata2]#011disk[HDD]sda#011sn[ORIGINAL]\n",
    );
    let (data, _) = collect(root.path());
    let groups: Vec<_> = data
        .storage
        .groups
        .iter()
        .filter(|g| g.title == "BTRFS文件系统错误")
        .collect();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].count, 3);
    assert_eq!(groups[0].identities[0].serial, "ORIGINAL");
    assert_eq!(groups[0].sources.len(), 2);
    assert!(groups[0].last.line.contains("sector 2"));
}

#[test]
fn ordinary_rules_deduplicate_cross_group_sources_without_losing_same_source_repeats() {
    let root = tempfile::tempdir().unwrap();
    let event =
        "2026-10-01T12:00:00.123+08:00 NAS kernel: segfault at 20 ip 0x1234 sp 0x1235 error 4\n";
    write(root.path(), "log/kern.log", &format!("{event}{event}"));
    write(root.path(), "log/kern.log.1", event);
    write(
        root.path(),
        "log/syslog",
        &format!(
            "{event}2026-10-01T12:00:01.456+08:00 NAS kernel: segfault at 21 ip 0x1235 sp 0x1236 error 4\n"
        ),
    );
    let (data, scan) = collect(root.path());
    let rules: Vec<_> = scan
        .rules
        .iter()
        .filter(|r| r.rule.keyword.term == "segfault at.*sp.*error")
        .collect();
    assert_eq!(rules.len(), 1, "同规则应保留首个分类，不能重复计数");
    assert_eq!(
        rules[0].count, 4,
        "同组轮转的三次原始记录加另一来源独有事件"
    );
    let groups: Vec<_> = data
        .storage
        .groups
        .iter()
        .filter(|g| g.term == "segfault at.*sp.*error")
        .collect();
    assert_eq!(groups.iter().map(|g| g.count).sum::<usize>(), 4);
}

#[test]
fn nvme_snapshot_pci_uses_latest_enumeration_without_filling_unknown_historical_identity() {
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "log/kern.log",
        "2026-10-01T12:00:00+08:00 NAS kernel: nvme nvme0: pci function 0000:01:00.0\n2026-10-02T12:00:00+08:00 NAS kernel: nvme nvme0: pci function 0000:02:00.0\n",
    );
    write(
        root.path(),
        "sysinfo.json",
        r#"{"disk":{"devices":[{"disk_info":{"name":"nvme0n1","dev_name":"/dev/nvme0n1","serial":"SYNTHETIC"}}]}}"#,
    );
    let (data, _) = collect(root.path());
    assert_eq!(data.storage.snapshot_pci["nvme0n1"], "02:00.0");
}
#[test]
fn historical_identity_does_not_cross_boot_host_reregistration_or_usb_reuse() {
    for boundary in [
        "Linux version new",
        "scsi host0: usb-storage 1-2",
        "scsi host0: ahci\n2026-10-01T12:00:01+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk",
    ] {
        let root = tempfile::tempdir().unwrap();
        write(
            root.path(),
            "log/kern.log",
            &format!(
                "2026-10-01T11:00:00+08:00 kernel: scsi host0: ahci\n2026-10-01T11:00:01+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n2026-10-01T12:00:00+08:00 kernel: {boundary}\n2026-10-01T12:00:02+08:00 kernel: sd 0:0:0:0: [sda] observation\n2026-10-01T12:00:03+08:00 kernel: BTRFS error (device sda): problem\n"
            ),
        );
        write(
            root.path(),
            "ugvolume.log",
            "INFO 2026-10-01 11:01:00 slot[ata2]#011disk[HDD]sda#011sn[OLD]\n",
        );
        let (data, _) = collect(root.path());
        let group = &data.storage.groups[0];
        assert!(group.identities[0].serial.is_empty(), "{boundary}");
    }
}
#[test]
fn missing_time_keeps_snapshot_as_candidate_and_never_uses_it_for_historical_identity() {
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "log/kern.log",
        "BTRFS error (device sda): old fault\nBTRFS error (device sda): old fault\n",
    );
    write(
        root.path(),
        "sysinfo.json",
        r#"{"disk":{"devices":[{"disk_info":{"name":"sda","dev_name":"/dev/sda","slot":"ata9","serial":"NEW-SNAPSHOT","model":"SYNTHETIC"}}]}}"#,
    );
    let (data, _) = collect(root.path());
    assert_eq!(data.storage.groups.len(), 2);
    for g in &data.storage.groups {
        assert!(g.identities[0].serial.is_empty());
        assert_eq!(g.candidates[0].serial, "NEW-SNAPSHOT");
    }
}
#[test]
fn multiple_capture_roots_are_not_combined() {
    let root = tempfile::tempdir().unwrap();
    for capture in ["a", "b"] {
        write(
            root.path(),
            &format!("{capture}/log/kern.log"),
            "2026-10-01T12:00:00+08:00 kernel: BTRFS error (device sda): fault\n",
        );
    }
    let (data, _) = collect(root.path());
    assert!(data.storage.groups.is_empty());
    assert!(data.storage.notice.contains("单独分析"));
}

#[test]
fn partitions_remain_separate_and_report_keeps_original_diagnostic_folds() {
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "log/kern.log",
        "2026-10-01T12:00:00+08:00 NAS kernel: BTRFS error (device sda1): I/O error sector 1\n2026-10-01T12:00:01+08:00 NAS kernel: BTRFS error (device sda2): I/O error sector 2\n2026-10-01T12:00:02+08:00 NAS kernel: ata2: SATA link down\n",
    );
    let (data, _) = collect(root.path());
    assert_eq!(
        data.storage
            .groups
            .iter()
            .filter(|g| g.title == "BTRFS文件系统错误")
            .count(),
        2
    );
    assert_eq!(data.storage.timeline.len(), 1);
    let report = analyzer::analyze(root.path(), &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    assert!(
        html.contains("诊断事件时间线")
            && html.contains("SATA 链路状态（按文件折叠，证据行最新在前）")
    );
    assert!(
        !html.contains("<span>诊断结论</span>") && !html.contains("<span>硬盘CRC与介质属性</span>")
    );
}
#[test]
fn scsi_cause_requires_same_hctl_device_tag_and_adjacent_command() {
    let root = tempfile::tempdir().unwrap();
    let mut text = String::new();
    for (index, tag, sense, additional) in [
        (1, "7", "Data Protect", "Access denied"),
        (2, "8", "Medium Error", "Unrecovered read error"),
        (3, "9", "Data Protect", "Access denied"),
    ] {
        text.push_str(&format!("2026-10-01T12:00:0{index}+08:00 kernel: sd 0:0:0:0: [sda] tag#{tag} FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK\n"));
        let next_tag = if index == 3 { "10" } else { tag };
        text.push_str(&format!("2026-10-01T12:00:0{index}+08:00 kernel: sd 0:0:0:0: [sda] tag#{next_tag} Sense Key : {sense}\n2026-10-01T12:00:0{index}+08:00 kernel: sd 0:0:0:0: [sda] tag#{next_tag} Add. Sense: {additional}\n"));
    }
    write(root.path(), "log/kern.log", &text);
    let scan = analyzer::scan(root.path(), &AtomicBool::new(false)).unwrap();
    for title in [
        "访问保护/访问拒绝（可能锁定）",
        "介质读取错误",
        "I/O 命令失败（原因未明确）",
    ] {
        assert_eq!(
            scan.rules
                .iter()
                .filter(|r| r.rule.keyword.result == title)
                .map(|r| r.count)
                .sum::<usize>(),
            1,
            "{title}"
        );
    }
}
