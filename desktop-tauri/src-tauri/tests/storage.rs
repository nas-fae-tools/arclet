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
fn storage_overview_groups_current_mounts_members_and_unfolded_smart() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch(r#"
        ALTER TABLE pool ADD COLUMN vg_size INTEGER;
        INSERT INTO pool VALUES(3,'pool3','ug_TEST_pool3','raid1',1,'[]',107374182400);
        INSERT INTO volume VALUES(3,'volume7','/volume7','volume1','{"filesystem":"btrfs"}',53687091200);
        INSERT INTO volume VALUES(3,'volume8','/volume8','volume2','{}',10737418240);
    "#).unwrap();
    drop(db);
    write(
        root,
        "sysinfo.json",
        r#"{"disk":{"devices":[
        {"disk_info":{"name":"sda","slot":"ata1","used_for":"Unused"}},
        {"disk_info":{"name":"sdb","slot":"ata2","used_for":"Storage Pool 3"},"smart_info":{"report":[{"id":197,"raw":4}]}},
        {"disk_info":{"name":"nvme1n1","slot":"nvme1","used_for":"SSD Cache 2"},"smart_info":{"report":[{"name":"percentage_used","value":82},{"name":"unsafe_shutdowns","value":46}]}}
    ]}}"#,
    );
    write(
        root,
        "cmd/lsblk.log",
        "mmcblk0 179:0 0 29.1G 0 disk\n├─mmcblk0p4 179:4 0 2G 0 part /rootfs\n└─mmcblk0p7 179:7 0 18.7G 0 part /overlay\nmd9 9:9 0 97G 0 raid1\n└─ug_TEST_pool3-volume1 253:0 0 49G 0 lvm /volume7\n└─ug_OTHER_pool4-volume2 253:1 0 11G 0 lvm /volume8\n",
    );
    write(
        root,
        "cmd/df.log",
        "Filesystem Type Size Used Avail Use% Mounted on\n/dev/mmcblk0p7 ext4 18G 16G 1G 95% /overlay\n/dev/mapper/ug_TEST_pool3-volume1\n btrfs 50G 40G 10G 80% /volume7\n/dev/mapper/ug_OTHER_pool4-volume2 10G 9G 1G 90% /volume8\n",
    );
    write(
        root,
        "cmd/ext_csd.log",
        "[EXT_CSD_DEVICE_LIFE_TIME_EST_TYP_A]: 0x03\n[EXT_CSD_DEVICE_LIFE_TIME_EST_TYP_B]: 0x00\n[PRE_EOL_INFO]: 0x02\n",
    );
    write(
        root,
        "mdstat.log",
        "md9 : active raid1 sdb2[0]\n 100 blocks [1/1] [U]\n resync = 43.2%\n",
    );
    let report = analyzer::analyze(root, &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    let section = html
        .split_once(r#"id="disksec""#)
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0;
    let groups: Vec<_> = section.split(r#"class="storage-group""#).skip(1).collect();
    assert_eq!(groups.len(), 4);
    assert!(groups[..3].iter().all(|g| !g.contains("<details")));
    let summary = groups[3].split_once("</summary>").unwrap().0;
    for key in ["0x03</button>", "0x00</button>", "0x02</button>"] {
        assert!(summary.contains(key), "{key}");
    }
    assert!(groups[3].contains("系统盘 /dev/mmcblk0") && groups[3].contains("整盘 29.1 GB"));
    assert!(
        groups[3].contains("20–30%") && groups[3].contains("未知") && groups[3].contains("预警")
    );
    assert!(groups[3].contains("/overlay") && groups[3].contains("18.7 GB"));
    assert!(!groups[3].contains("<progress") && !groups[3].contains("占用未采集"));
    for key in [
        "存储池3",
        "池容量 97 GB",
        "Basic",
        "md9",
        "<b>ata2</b>",
        "同步 43.2%",
        "存储空间7",
        "存储空间8",
        "容量 49 GB",
        "disk-hdd-1",
        r#"class="bad">4"#,
    ] {
        assert!(groups[0].contains(key), "{key}");
    }
    for stale in [
        "<progress",
        "100 GB",
        "50 GB",
        "10 GB",
        "11 GB",
        "占用未采集",
    ] {
        assert!(!groups[0].contains(stale), "{stale}");
    }
    assert!(!groups[0].contains("已识别") && !section.contains("raid-members"));
    assert!(groups[2].contains("已识别 1 块硬盘"));
    assert!(
        groups[1].contains("SSD缓存2")
            && groups[1].contains("82%")
            && groups[1].contains("storage-note")
    );
    assert!(groups[2].contains("未使用") && groups[2].contains("disk-hdd-0"));
}

fn render_report(root: &Path) -> String {
    let result = analyzer::analyze(root, &AtomicBool::new(false), |_| {}).unwrap();
    fs::read_to_string(result.report).unwrap()
}

#[test]
fn system_summary_matches_controller_and_latest_life_sample_without_df_usage() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "cmd/lsblk.log",
        "mmcblk2 179:0 0 29.1G 0 disk\nmmcblk2p6 179:6 0 4G 0 part /ugreen\nmmcblk2p7 179:7 0 19G 0 part /overlay\n",
    );
    write(
        root,
        "cmd/df.log",
        "/dev/mmcblk2p7 19G 1G 17G 7% /overlay\n/dev/mmcblk2p6 4G 3.6G 400M 90% /ugreen\n",
    );
    write(
        root,
        "appLog/storage_serv.slog",
        concat!(
            "INFO 2026-12-26 17:35:49 [EMMCRemainingLifeTask] report info: {EventId:remaining_life_of_emmc Attr:map[chip_b:0x0a chip_a:0x03 emmc_sn:0x0861370e production_time:09/2025]}\n",
            "INFO 2026-12-26 17:35:50 [EMMCRemainingLifeTask] report info: {EventId:remaining_life_of_emmc Attr:map[chip_a:bad]}\n",
            "INFO 2026-12-22 17:35:49 [EMMCRemainingLifeTask] report info: {EventId:remaining_life_of_emmc Attr:map[chip_a:0x01 chip_b:0x01 emmc_sn:0x0861370e]}\n"
        ),
    );
    let log = concat!(
        "2026-12-26T17:00:00+08:00 TEST kernel: mmcblk2: mmc0:0001 SCA32G 29.1 GiB\n",
        "2026-12-26T17:00:01+08:00 TEST kernel: mmc0: running CQE recovery\n",
        "2026-12-26T17:00:02+08:00 TEST kernel: mmc2: running CQE recovery\n",
        "2026-12-26T17:00:03+08:00 TEST kernel: EXT4-fs (mmcblk2p2): recovery complete\n",
        "2026-12-26T17:00:04+08:00 TEST kernel: Linux version test\n",
        "2026-12-26T17:00:05+08:00 TEST kernel: mmc0: running CQE recovery\n"
    );
    write(root, "log/kern.log", log);
    write(root, "log/syslog", log);
    let html = render_report(root);
    let system = html.split_once(r#"class="system-disk""#).unwrap().1;
    let (summary, details) = system.split_once("</summary>").unwrap();
    for key in [
        "SCA32G",
        "0x03</button>",
        "0x0a</button>",
        "90–100%",
        "CQE 恢复 1 条",
        "文件系统恢复 1 条",
        "未采集",
    ] {
        assert!(summary.contains(key), "{key}");
    }
    assert!(!summary.contains("/overlay") && !summary.contains("0x01"));
    assert!(!summary.contains("/ugreen") && !summary.contains("<progress"));
    assert!(details.contains("/ugreen") && details.contains("/overlay"));
    assert_eq!(summary.matches("寿命范围").count(), 1);
    let (disk_area, diagnostics) = system.split_once("</section>").unwrap();
    assert!(
        !disk_area.contains("running CQE recovery") && !disk_area.contains("recovery complete")
    );
    assert!(disk_area.contains("PRE_EOL") && disk_area.contains("超过预计寿命"));
    for (label, expected) in [
        ("CQE 恢复 1 条", "eMMC存储控制器触发CQE恢复"),
        ("文件系统恢复 1 条", "系统分区文件系统恢复"),
    ] {
        let (before, _) = summary.split_once(label).unwrap();
        let target = before
            .rsplit_once(r##"href="#"##)
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        assert!(target.starts_with("rule-"));
        let item = diagnostics
            .split_once(&format!(r#"id="{target}""#))
            .unwrap()
            .1
            .split_once("</summary>")
            .unwrap()
            .0;
        assert!(item.contains(expected), "{item}");
    }
    assert_eq!(
        diagnostics
            .matches("EXT4-fs (mmcblk2p2): recovery complete")
            .count(),
        1
    );
    assert!(!diagnostics.contains("⚠</span> 系统分区文件系统恢复"));
    assert!(
        details.contains("0x0861370e")
            && details.contains("09/2025")
            && details.contains("寿命历史 · 2 条采样")
    );
    write(
        root,
        "cmd/ext_csd.log",
        "DEVICE_LIFE_TIME_EST_TYP_A: 0x04\nPRE_EOL_INFO: 0x01\n",
    );
    let html = render_report(root);
    let summary = html
        .split_once(r#"class="system-disk""#)
        .unwrap()
        .1
        .split_once("</summary>")
        .unwrap()
        .0;
    assert!(
        summary.contains("0x04</button>")
            && !summary.contains("0x03</button>")
            && summary.contains("0x0a</button>")
    );
}

#[test]
fn system_alerts_link_to_the_matching_disk_evidence_or_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "cmd/lsblk.log",
        "mmcblk0 179:0 0 29.1G 0 disk\nmmcblk0p7 179:7 0 19G 0 part /overlay\n",
    );
    write(
        root,
        "log/kern.log",
        concat!(
            "2026-12-26T17:00:00+08:00 TEST kernel: mmcblk0: mmc1:0001 SCA32G 29.1 GiB\n",
            "2026-12-26T17:00:01+08:00 TEST kernel: Buffer I/O error on dev mmcblk0p7, logical block 11\n",
            "2026-12-26T17:00:02+08:00 TEST kernel: Buffer I/O error on dev mmcblk2p7, logical block 12\n",
            "2026-12-26T17:00:03+08:00 TEST kernel: mmc1: CRC error\n",
        ),
    );
    let html = render_report(root);
    let summary = html
        .split_once(r#"class="system-alerts""#)
        .unwrap()
        .1
        .split_once("</summary>")
        .unwrap()
        .0;
    for (label, prefix, evidence) in [
        (
            "I/O 错误 1 条",
            "disk-finding-",
            "mmcblk0p7, logical block 11",
        ),
        ("CRC 错误 1 条", "rule-", "mmc1: CRC error"),
    ] {
        let before = summary.split_once(label).unwrap().0;
        let target = before
            .rsplit_once(r##"href="#"##)
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        assert!(target.starts_with(prefix), "{summary}");
        let item = html.split_once(&format!(r#"id="{target}""#)).unwrap().1;
        let end = if prefix == "rule-" {
            "</details>"
        } else {
            "</div>"
        };
        assert!(
            item.split_once(end).unwrap().0.contains(evidence),
            "{target}"
        );
    }
}

#[test]
fn system_tracking_fallback_is_read_only_and_does_not_cross_disks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let lsblk = "mmcblk0 179:0 0 29.1G 0 disk\nmmcblk0p7 179:7 0 19G 0 part /overlay\n";
    write(root, "cmd/lsblk.log", lsblk);
    fs::create_dir(root.join("log_serv")).unwrap();
    let path = root.join("log_serv/tracking.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(r#"CREATE TABLE report_dbs(id INTEGER,ts TEXT,event_id TEXT,cusp TEXT);
    INSERT INTO report_dbs VALUES(1,'1798275600474','remaining_life_of_emmc','{"chip_a":"0x0B","chip_b":"0x00"}');"#).unwrap();
    drop(db);
    let original = fs::read(&path).unwrap();
    let html = render_report(root);
    assert!(html.contains("已超过预计寿命") && html.contains("tracking.db · report_dbs #1"));
    assert_eq!(fs::read(&path).unwrap(), original);
    write(
        root,
        "cmd/lsblk.log",
        &[lsblk, "mmcblk1 179:9 0 32G 0 disk\n"].concat(),
    );
    assert!(!render_report(root).contains("已超过预计寿命"));
}

#[test]
fn ups_uses_explicit_scans_and_only_displays_decoded_values() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "ups/ups_tool.log",
        "2026-12-26 17:25:35 not usb ups, product: bda/423/2\n",
    );
    write(
        root,
        "appLog/ctl_serv.slog",
        "2026-12-26 17:25:35 GET /ugreen/v1/hardware/ups/config\n",
    );
    assert!(!render_report(root).contains(r#"id="ups-info""#));
    write(
        root,
        "appLog/ctl_serv.slog",
        "ERROR 2026-12-26 17:33:50.973583 ups/ups.go:173 no usb ups insert, scan result:\nERROR 2026-12-26 17:25:35.211000 ups/ups.go:173 no usb ups insert, scan result:\n",
    );
    let html = render_report(root);
    assert!(html.contains("未检测到 USB UPS") && html.contains("USB 检测 2026-12-26 17:33:50"));
    assert!(!html.contains("UPS 需关注"));
    assert!(!html.contains(r#"id="ups-info" open"#));
    write(
        root,
        "ups/upsc.log",
        "device.model: UPS <test>\ndriver.name: snmp-ups\nups.status: OB LB\nbattery.runtime: 2520\nbattery.charge: 25\nups.load: 23\ninput.voltage: NaN\nother.field: ignored\n",
    );
    write(
        root,
        "log/syslog",
        "2026-12-26T17:33:01+08:00 TEST upsmon[1]: UPS test on battery\n2026-12-26T17:34:01+08:00 TEST upsmon[1]: Executing automatic power-fail shutdown\n",
    );
    let html = render_report(root);
    let ups = html
        .split_once(r#"id="ups-info""#)
        .unwrap()
        .1
        .split_once("</details>")
        .unwrap()
        .0;
    assert!(ups.starts_with(" open>"));
    for text in [
        "电池供电",
        "电量低",
        "42 分钟",
        "25%",
        "23%",
        "UPS &lt;test&gt;",
        "UPS 保护关机 1 条",
        "ups-device",
        "ups-metrics",
        "ups-records",
        "space-usage critical",
        "网络",
        r#"<progress aria-label="电池电量""#,
    ] {
        assert!(ups.contains(text), "{text}");
    }
    for text in [
        "NaN",
        "ups.status",
        "OB LB",
        "ignored",
        "battery.runtime",
        "no usb ups insert",
    ] {
        assert!(!ups.contains(text), "{text}");
    }
}

#[test]
fn storage_separates_former_members_only_for_a_complete_array() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch(r#"
        INSERT INTO pool VALUES(1,'pool1','vg','raid5',4,'[{"disk_id":1},{"disk_id":2},{"disk_id":3},{"disk_id":4},{"disk_id":7}]');
        INSERT INTO disk VALUES(1,'A','SN-A','hdd',100,'2024-09-23 16:36:13','');
        INSERT INTO disk VALUES(2,'B','SN-B','hdd',100,'2024-09-23 16:36:13','');
        INSERT INTO disk VALUES(3,'Old <C>','OLD&C','hdd',4000000000000,'2024-09-23 16:36:13','2025-05-08 09:01:03.613317535+08:00');
        INSERT INTO disk VALUES(4,'D','SN-D','hdd',100,'2024-09-23 16:36:13','');
        INSERT INTO disk VALUES(7,'C','SN-C','hdd',100,'2025-05-08 22:04:44.195396361+08:00','');
        INSERT INTO disk_detection_result VALUES(1,3,'2025-05-07 09:54:29.091067262+08:00',1,1,'{}');
    "#).unwrap();
    drop(db);
    write(
        root,
        "sysinfo.json",
        r#"{"disk":{"devices":[
        {"disk_info":{"name":"sda","slot":"ata1","serial":"SN-A"}},
        {"disk_info":{"name":"sdb","slot":"ata2","serial":"SN-B"}},
        {"disk_info":{"name":"sdc","slot":"ata3","label":"Hard Drive 3","serial":"SN-C"}},
        {"disk_info":{"name":"sdd","slot":"ata4","serial":"SN-D"}}
    ]}}"#,
    );
    let render = |members: &str, status: &str| {
        write(
            root,
            "mdstat.log",
            &format!("md1 : active raid5 {members}\n 100 blocks {status}\n"),
        );
        let html = render_report(root);
        html.split_once(r#"id="disksec""#)
            .unwrap()
            .1
            .split_once("</section>")
            .unwrap()
            .0
            .to_owned()
    };
    let full = "sda2[0] sdb2[1] sdc2[4] sdd2[3]";
    let online = "[4/4] [UUUU]";
    let html = render(full, online);
    let (table, history) = html
        .split_once(r#"<details class="disk-history">"#)
        .unwrap();
    assert_eq!(table.matches(r#"<tr id="disk-hdd-"#).count(), 4);
    assert!(
        !table.contains("OLD&amp;C")
            && !html.contains("身份待确认")
            && !html.contains("缺盘判断依据")
    );
    for text in [
        "历史登记盘（1）",
        "OLD&amp;C</button>",
        "Old &lt;C&gt;</button>",
        "3.64 TB",
        "疑似已替换",
        "2025-05-07 09:54",
        "SMART 检测成功",
        "2025-05-08 09:01",
        "2025-05-08 22:04",
        "SN-C",
        "硬盘3",
    ] {
        assert!(history.contains(text), "{text}: {history}");
    }
    assert!(!history.contains("历史盘位 ata3"));
    for (members, status) in [
        (full, "[4/4] [UUUU]\n recovery = 20%"),
        ("sda2[0] sdb2[1] sdc2[4](R) sdd2[3]", online),
        ("sda2[0] sdb2[1] sdc2[4](S) sdd2[3]", online),
        ("sda2[0] sdb2[1] sdc2[4](F) sdd2[3]", online),
        ("sda2[0] sdb2[1] sdd2[3]", "[4/3] [UU_U]"),
        (full, "[4/4] [UU_U]"),
    ] {
        let html = render(members, status);
        assert!(html.contains("身份待确认") && !html.contains("历史登记盘"));
    }
    write(
        root,
        "ugvolume.log",
        concat!(
            "2025-05-08T09:01:00+08:00 NAS slot[ata3] disk[HDD]sdc sn[OLD&C]\n",
            "2025-05-08T22:05:00+08:00 NAS slot[ata3] disk[HDD]sdc sn[SN-C]\n"
        ),
    );
    let html = render(full, online);
    assert!(
        html.contains("历史盘位 ata3") && html.contains("已替换") && !html.contains("疑似已替换")
    );
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch(
        r#"
        INSERT INTO disk VALUES(8,'Earlier','EARLIER','hdd',100,'','2024-12-09 14:00:00');
        UPDATE pool SET members=json_insert(members,'$[#]',json_object('disk_id',8));
    "#,
    )
    .unwrap();
    drop(db);
    let html = render(full, online);
    assert!(html.contains("历史登记盘（2）"));
    assert!(html.find("OLD&amp;C</button>").unwrap() < html.find("EARLIER</button>").unwrap());
    assert_eq!(html.matches("已替换").count(), 1);
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch("UPDATE disk SET last_register_at='2025-05-08 10:00:00+08:00' WHERE id=8;")
        .unwrap();
    drop(db);
    let html = render(full, online);
    assert!(html.contains("历史登记盘（2）") && !html.contains("已替换"));
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch("CREATE TABLE hot_spare(pool_id INTEGER,disk_id INTEGER); INSERT INTO hot_spare VALUES(1,8);").unwrap();
    drop(db);
    let html = render(full, online);
    assert!(html.contains("身份待确认") && !html.contains("历史登记盘"));
}

#[test]
fn storage_uses_only_unambiguous_lsblk_capacity() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch(r#"
        ALTER TABLE pool ADD COLUMN vg_size INTEGER;
        INSERT INTO pool VALUES(1,'pool1','ug_X_pool1','raid5',4,'[]',23955125567488);
        INSERT INTO volume VALUES(1,'volume1','/volume1','volume1','{"filesystem":"ext4"}',23955125567488);
    "#).unwrap();
    drop(db);
    write(
        root,
        "cmd/df.log",
        "/dev/mapper/ug_X_pool1-volume1 22T 20T 2.7T 88% /volume1\n",
    );
    let html = render_report(root);
    let section = storage_section(&html);
    assert!(section.contains("存储空间1") && section.contains("ext4"));
    assert!(!section.contains("容量") && !section.contains("88%"));

    let tree = "md1 9:1 0 21.8T 0 raid5\n└─ug_X_pool1-volume1 253:0 0 16.2T 0 lvm /home\n    /volume1\n└─ug_X_pool1-volume2 253:1 0 5.6T 0 lvm /volume2\n";
    write(root, "cmd/lsblk.log", &tree.repeat(4));
    let html = render_report(root);
    let section = storage_section(&html);
    assert_eq!(section.matches("池容量 21.8 TB").count(), 1);
    assert_eq!(section.matches("容量 16.2 TB").count(), 1);
    assert!(section.contains("容量 5.6 TB"));
    assert!(!section.contains("21.79 TB") && !section.contains("22 TB"));

    for conflict in [
        tree.replace("md1", "md2"),
        tree.replace("21.8T", "19T"),
        tree.replace("ug_X", "ug_OTHER"),
    ] {
        write(root, "cmd/lsblk.log", &[tree, &conflict].concat());
        let html = render_report(root);
        assert!(!storage_section(&html).contains("池容量"));
    }
    write(
        root,
        "cmd/lsblk.log",
        &[tree, &tree.replace("16.2T", "18T")].concat(),
    );
    let html = render_report(root);
    let section = storage_section(&html);
    assert!(!section.contains("16.2 TB") && !section.contains("18 TB"));
    assert!(section.contains("容量 5.6 TB"));
}

#[test]
fn storage_matches_only_unambiguous_registered_members() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch(r#"
        INSERT INTO pool VALUES(5,'pool5','ug_TEST_pool5','raid5',3,'[{"disk_id":7},{"disk_id":1},{"disk_id":4}]');
        INSERT INTO disk VALUES(1,'Model <B>','SN&B','hdd',107374182400,'','');
        INSERT INTO disk VALUES(4,'C','SN-C','hdd',107374182400,'','');
        INSERT INTO disk VALUES(7,'A','SN-A','hdd',107374182400,'','');
        INSERT INTO disk_detection_result VALUES(1,1,'2026-10-01 09:30:00',0,6,'{}');
    "#).unwrap();
    drop(db);
    write(
        root,
        "ugvolume.log",
        "2026-10-01T11:01:00+08:00 NAS slot[ata8] disk[HDD]sdb sn[SN&B]\n",
    );
    let render = |members: &str, status: &str, extra: &str| {
        write(
            root,
            "sysinfo.json",
            &format!(
                r#"{{"disk":{{"devices":[
            {{"disk_info":{{"name":"sda","slot":"ata1","serial":"SN-A"}}}},
            {{"disk_info":{{"name":"sdc","slot":"ata3","serial":"SN-C"}}}}{extra}]}}}}"#
            ),
        );
        write(
            root,
            "mdstat.log",
            &format!("md8 : active raid5 {members}\n 100 blocks {status}\n"),
        );
        let report = analyzer::analyze(root, &AtomicBool::new(false), |_| {}).unwrap();
        let html = fs::read_to_string(report.report).unwrap();
        html.split_once(r#"id="disksec""#)
            .unwrap()
            .1
            .split_once("</section>")
            .unwrap()
            .0
            .to_owned()
    };
    let online = "sda2[0] sdc2[2]";
    let degraded = "[3/2] [U_U]";
    let html = render(online, degraded, "");
    for value in [
        "存储池5",
        "<td>缺失</td>",
        r#"历史 ATA8</td><td class="not-detected">未识别</td>"#,
        "本次识别到 2 块内置数据盘",
        "阵列缺少 1 块成员盘",
        "Model &lt;B&gt;</button>",
        "SN&amp;B</button>",
        "<td>—</td>".repeat(6).as_str(),
        "最近一次历史 SMART 检测 2026-10-01 09:30:00 失败",
        r#"class="registered bad""#,
    ] {
        assert!(html.contains(value), "{value}");
    }
    assert_eq!(html.matches(r#"<tr id="disk-hdd-"#).count(), 2);
    assert!(!html.contains("data-historical"));
    assert!(!html.contains("Model <B>"));
    assert_eq!(
        html.split_once("</table>")
            .unwrap()
            .0
            .matches("SN&amp;B</button>")
            .count(),
        1
    );
    let missing_two = render("sda2[0]", "[3/1] [U__]", "");
    assert!(missing_two.contains("身份待确认"));
    let present = r#",{"disk_info":{"name":"sdb","slot":"ata6","serial":"SN&B"}}"#;
    for (members, status, extra, expected) in [
        (online, degraded, present, "未在阵列"),
        ("sda2[0] sdb2[1](F) sdc2[2]", degraded, present, "故障(F)"),
        ("sda2[0] sdb2[3](S) sdc2[2]", degraded, present, "热备"),
        ("sda2[0] sdc2[2](R)", degraded, "", "替换中"),
        (
            online,
            degraded,
            r#",{"disk_info":{"name":"sdb","serial":"SN&B","used_for":"Unused"}}"#,
            "登记盘 · 当前未使用",
        ),
        (
            online,
            degraded,
            r#",{"disk_info":{"serial":true}}"#,
            "待确认",
        ),
        (online, "[3/2] [U_U]\n recovery = 13.5%", "", "待确认"),
        (online, "[3/3] [UUU]", "", "待确认"),
        (
            online,
            degraded,
            r#",{"disk_info":{"name":"sdb","serial":"NEW","used_for":"Storage Pool 5"}}"#,
            "待确认",
        ),
    ] {
        let html = render(members, status, extra);
        assert!(
            !html.contains("<td>缺失</td>") && html.contains(expected),
            "{expected}: {status}"
        );
    }
    // 两个缺口且仅剩一块在线盘，能够确定缺失集合，但不能推断两块盘分别对应哪个逻辑位置。
    write(
        root,
        "sysinfo.json",
        r#"{"disk":{"devices":[{"disk_info":{"name":"sda","slot":"ata1","serial":"SN-A"}}]}}"#,
    );
    write(
        root,
        "mdstat.log",
        "md8 : active raid5 sda2[0]\n 100 blocks [3/1] [U__]\n",
    );
    let html = render_report(root);
    assert_eq!(html.matches("<td>缺失</td>").count(), 2);
    assert!(html.contains("SN-C</button>") && html.contains("SN&amp;B</button>"));
}

#[test]
fn embedded_df_cannot_replace_lsblk_sizes_or_supply_usage() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(
        root,
        "cmd/lsblk.log",
        "nvme1n1 259:0 0 119.2G 0 disk\n├─nvme1n1p4 259:1 0 2G 0 part /rootfs\n└─nvme1n1p7 259:2 0 109G 0 part /overlay\n└─ug_TEST_pool2-volume1 253:0 0 916G 0 lvm /home\n    /volume7\n",
    );
    write(
        root,
        "log/kern.log",
        concat!(
            "2026-10-08T10:00:00+08:00 TEST kernel: previous\ndf -lh\nFilesystem Size Used Avail Use% Mounted on\n",
            "/dev/nvme1n1p4 2G 1G 1G 50% /rootfs\n",
            "2026-10-09T10:00:00+08:00 TEST kernel: next\ndf -lh\nFilesystem Size Used Avail Use% Mounted on\n",
            "/dev/nvme0n1p4 2G 1.4G 0.6G 70% /rootfs\nefivarfs 128K 64K 64K 50% /sys/firmware/efi/efivars\n",
            "/dev/nvme1n1p7 107G 5.2G 97G 6% /overlay\n/dev/mapper/ug_TEST_pool2-volume1 901G 116G 786G 13% /volume7\n"
        ),
    );
    let report = analyzer::analyze(root, &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    let section = html
        .split_once(r#"id="disksec""#)
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0;
    for expected in ["寿命未采集", "/overlay", "109 GB", "/volume7", "916 GB"] {
        assert!(section.contains(expected), "{expected}");
    }
    for stale in ["用量快照", "<progress", "107 GB", "901 GB", "占用未采集"] {
        assert!(!section.contains(stale), "{stale}");
    }
}

fn storage_section(html: &str) -> &str {
    html.split_once(r#"id="disksec""#)
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0
}

#[test]
fn diskless_boot_restores_dated_samples_without_creating_live_alerts() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch(r#"
        INSERT INTO pool VALUES(7,'pool2','ug_X_pool2','raid1',1,'[{"disk_id":5}]');
        ALTER TABLE volume ADD COLUMN id INTEGER;
        INSERT INTO volume VALUES(7,'volume9','/volume9','volume1','{"filesystem":"btrfs"}',107374182400,42);
        INSERT INTO disk VALUES(5,'TEST <HDD>','SYN-A','hdd',107374182400,'','');
        INSERT INTO disk VALUES(6,'TEST SSD','SYN-B','NVMe',53687091200,'','');
        CREATE TABLE cache_pool(id INTEGER,name TEXT,pool_id INTEGER,members TEXT);
        CREATE TABLE cache_volume(cache_pool_id INTEGER,volume_id INTEGER,mode TEXT);
        INSERT INTO cache_pool VALUES(10,'cachePool3',7,'[{"disk_id":6}]');
        INSERT INTO cache_volume VALUES(10,42,'writeback');
        INSERT INTO disk_detection_result VALUES(1,5,'2026-12-20 01:30:00',1,1,'{"ata_smart_attributes":{"table":[{"id":197,"name":"Current_Pending_Sector","raw":{"value":8}},{"id":9,"name":"Power_On_Hours","raw":{"value":1234}}]}}');
        INSERT INTO disk_detection_result VALUES(2,5,'2026-12-21 04:00:00',1,6,'{}');
        INSERT INTO disk_detection_result VALUES(3,5,'2026-12-10 05:00:00',1,1,'{"ata_smart_attributes":{"table":[{"id":5,"name":"Reallocated_Sector_Ct","raw":{"value":781}}]}}');
        INSERT INTO disk_detection_result VALUES(4,6,'2026-12-20 02:00:00',1,1,'{"nvme_smart_health_information_log":{"percentage_used":83,"available_spare":95,"unsafe_shutdowns":5,"data_units_written":10000000,"temperature":42}}');
    "#).unwrap();
    drop(db);
    write(root, "sysinfo.json", r#"{"disk":{"devices":[]}}"#);
    let system = "mmcblk0 179:0 0 30G 0 disk\n└─mmcblk0p7 179:7 0 19G 0 part /overlay\n";
    write(root, "cmd/lsblk.log", system);
    write(
        root,
        "mdstat.log",
        "Personalities : [raid1]\nunused devices: <none>\n",
    );
    write(
        root,
        "cmd/df.log",
        "/dev/mmcblk0p7 ext4 19G 8G 11G 42% /overlay\n",
    );
    write(
        root,
        "log/kern.log",
        "2026-12-22T10:00:00+08:00 NAS kernel: Linux version first
2026-12-22T10:00:01+08:00 NAS slot[ata3] disk[HDD]sdb sn[SYN-A]
2026-12-22T10:00:02+08:00 NAS slot[nvme1] disk[SSD]nvme0n1 sn[SYN-B]
2026-12-22T10:30:00+08:00 NAS snapshot
md2 : active raid1 sdb2[0]
 100 blocks [1/1] [U]
NAME MAJ:MIN RM SIZE RO TYPE MOUNTPOINTS
ug_X_pool2-volume1_corig 253:2 0 100G 0 lvm
└─ug_X_pool2-volume1 253:3 0 100G 0 lvm /volume9
Filesystem Type Size Used Avail Use% Mounted on
/dev/mapper/ug_X_pool2-volume1 btrfs 100G 63G 37G 63% /volume9
2026-12-22T11:00:02+08:00 NAS kernel: I/O error, dev sdb, sector 11
2026-12-22T11:00:03+08:00 NAS kernel: I/O error, dev sdb, sector 12
2026-12-22T11:00:04+08:00 NAS kernel: nvme nvme0: I/O 32 QID 1 timeout, reset controller
2026-12-22T12:00:00+08:00 NAS kernel: Linux version second
2026-12-22T12:00:03+08:00 NAS kernel: I/O error, dev sdb, sector 13
2026-12-22T12:00:04+08:00 NAS kernel: ata3: SATA link down\n",
    );
    write(
        root,
        "syslog",
        "2026-12-22T11:00:03+08:00 NAS kernel: I/O error, dev sdb, sector 12\n",
    );
    let html = render_report(root);
    let section = storage_section(&html);
    for item in [
        "本次仅识别到系统盘",
        "所有存储池均未识别",
        "1 个存储池 · 1 块硬盘",
        "当时阵列成员 1/1",
        "本次未见阵列",
        "存储空间9",
        "<th>历史盘位</th><th>本次状态</th><th>型号</th><th>序列号</th><th>容量</th><th>历史检测</th>",
        r#"<td>ATA3</td><td class="not-detected">未识别</td>"#,
        "TEST &lt;HDD&gt;",
        "ATA3",
        "12-20 01:30",
        "1234 h",
        "最近一次检测失败",
        "历史介质异常",
        "块层 I/O 错误 · 2 次",
        "启动前",
        "83%",
        "95%",
        "5.1 TB",
        "NVMe 响应超时",
        "lvmcache",
        "运行状态待确认",
    ] {
        assert!(section.contains(item), "{item}");
    }
    assert!(
        !section.contains("63%")
            && !section.contains("历史使用率")
            && !section.contains("781")
            && !section.contains("SATA link down")
            && !section.contains("12:00:03")
    );
    assert!(!html.contains("SMART 指标提醒</span>") && !html.contains("阵列降级</span>"));
    // 只有 raw.value 的 ATA 记录和 NVMe 的原始数值也应能在完整记录中复核。
    let full = html.split_once("完整 SMART 记录（").unwrap().1;
    let pending = full.split_once("Current_Pending_Sector").unwrap().1;
    assert!(pending.split_once("</tr>").unwrap().0.contains(">8</td>"));
    assert!(full.contains("data_units_written</td><td>10000000</td>"));
    assert!(!section.contains(r#"id="disk-hdd-"#) && !section.contains(r#"id="disk-nvme-"#));
    assert_eq!(section.matches("class=\"past-disk\"").count(), 2);
    assert_eq!(section.matches("data-historical").count(), 2);
    assert_eq!(section.matches("仅历史记录").count(), 2);
    assert_eq!(
        section
            .matches(r#"<details class="storage-history">"#)
            .count(),
        1
    );
    assert!(!section.contains("1/1 在线"));
    for id in section
        .split("href=\"#")
        .skip(1)
        .map(|s| s.split('"').next().unwrap())
    {
        assert_eq!(html.matches(&format!("id=\"{id}\"")).count(), 1, "{id}");
    }
    write(
        root,
        "sysinfo.json",
        r#"{"disk":{"devices":[{"disk_info":{"name":"nvme0n1","serial":"SYN-B","used_for":"SSD Cache 3"}}]}}"#,
    );
    write(
        root,
        "cmd/lsblk.log",
        &format!("{system}nvme0n1 259:0 0 50G 0 disk\n"),
    );
    let html = render_report(root);
    let section = storage_section(&html);
    assert!(section.contains("缓存 SSD 1 块") && section.contains("所有存储池均未识别"));
    assert!(section.contains(
        r#"</details><div class="storage-group"><div class="storage-title" id="cache-3""#
    ));
    assert_eq!(section.matches("data-historical").count(), 1);
    assert!(!section.contains("本次仅识别到系统盘"));
    assert!(section.contains("disk-nvme-0") && !section.contains("83%"));
    write(root, "sysinfo.json", r#"{"disk":{"devices":[]}}"#);
    let html = render_report(root);
    assert!(storage_section(&html).contains("存储池识别情况待确认"));
    write(root, "cmd/lsblk.log", system);
    write(root, "sysinfo.json", "{}");
    let html = render_report(root);
    assert!(
        storage_section(&html).contains("存储池识别情况待确认")
            && !html.contains("所有存储池均未识别")
            && !html.contains("本次仅识别到系统盘")
            && storage_section(&html).contains("<td>ATA3</td><td>待确认</td>")
            && storage_section(&html).matches("data-historical").count() == 2
    );

    write(root, "sysinfo.json", r#"{"disk":{"devices":[]}}"#);
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch(
        r#"
        INSERT INTO disk VALUES(9,'OLD','OLD-SN','hdd',107374182400,'1700000000','1700001000');
        UPDATE pool SET members='[{"disk_id":9},{"disk_id":5}]';
    "#,
    )
    .unwrap();
    drop(db);
    write(
        root,
        "log/storage_serv.slog.1",
        "2026-12-22T11:02:00+08:00 NAS pool2 RaidAssemble error empty disk list\n2026-12-22T11:03:00+08:00 NAS failed to mount /volume9\n",
    );
    let html = render_report(root);
    let section = storage_section(&html);
    let (members, history) = section.split_once("历史登记盘（1）").unwrap();
    assert!(!members.contains("OLD-SN") && history.contains("OLD-SN"));
    let pool = members
        .split_once("存储池排查记录")
        .unwrap()
        .1
        .split_once("</details>")
        .unwrap()
        .0;
    assert!(pool.contains("RAID 无法组装") && pool.contains("文件系统挂载失败"));
    assert_eq!(pool.matches("#disk-finding-").count(), 2);

    // 使用相同成员、VG 和挂载点重建后，不能把创建前的池快照和错误算给新池。
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch(r#"ALTER TABLE pool ADD COLUMN created_at TEXT;
        UPDATE pool SET members='[{"disk_id":5}]',created_at='2026-12-22 03:10:00.123456789+00:00';"#).unwrap();
    drop(db);
    let html = render_report(root);
    let section = storage_section(&html);
    for stale in ["当时阵列成员", "63%", "存储池排查记录", "lvmcache"] {
        assert!(!section.contains(stale), "{stale}");
    }
    assert!(section.contains("存储池2") && html.contains("RaidAssemble error"));

    // 清单仍为空，但本次设备树已见挂载，只有离线缓存可以整卡置灰。
    write(
        root,
        "cmd/lsblk.log",
        &[system, "ug_X_pool2-volume1 253:0 0 99G 0 lvm /volume9\n"].concat(),
    );
    write(
        root,
        "cmd/df.log",
        "/dev/mapper/ug_X_pool2-volume1 btrfs 100G 66G 34G 66% /volume9\n",
    );
    let html = render_report(root);
    let section = storage_section(&html);
    assert!(section.contains("容量 99 GB") && !section.contains("66%") && !section.contains("63%"));
    assert!(section.contains("历史硬盘记录") && section.contains("采集信息不完整"));
    assert!(!section.contains("所有存储池均未识别"));
    assert_eq!(section.matches("data-historical").count(), 1);
}

#[test]
fn storage_folds_all_missing_pools_together_and_individual_offline_pools_separately() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch(
        r#"
        INSERT INTO pool VALUES(1,'pool1','vg_pool1','raid1',1,'[{"disk_id":1}]');
        INSERT INTO pool VALUES(2,'pool2','vg_pool2','raid1',2,'[{"disk_id":2},{"disk_id":3}]');
        INSERT INTO pool VALUES(3,'pool3','vg_pool3','raid1',1,'[{"disk_id":4}]');
        INSERT INTO disk VALUES(1,'HDD-A','SN-A','hdd',1000000000,'','');
        INSERT INTO disk VALUES(2,'M.2 SSD','SN-B','NVMe',1000000000,'','');
        INSERT INTO disk VALUES(3,'M.2 SSD','SN-C','NVMe',1000000000,'','');
        INSERT INTO disk VALUES(4,'HDD-D','SN-D','hdd',1000000000,'','');
    "#,
    )
    .unwrap();
    drop(db);
    write(root, "sysinfo.json", r#"{"disk":{"devices":[]}}"#);
    write(
        root,
        "cmd/lsblk.log",
        "mmcblk0 179:0 0 30G 0 disk\n└─mmcblk0p7 179:7 0 19G 0 part /overlay\n",
    );
    let fold = r#"<details class="storage-history">"#;
    let html = render_report(root);
    let section = storage_section(&html);
    assert_eq!(section.matches(fold).count(), 1);
    assert!(section.contains("3 个存储池 · 4 块硬盘"));
    let (history, current) = section.split_once("</details>").unwrap();
    assert_eq!(history.matches("data-historical").count(), 3);
    assert!(!history.contains("system-disk") && current.contains("system-disk"));
    // 本次有未能归属的阵列，所有登记池仍共用入口，避免将不完整清单判成空盘。
    write(
        root,
        "mdstat.log",
        "md9 : active raid1 sde2[0] sdf2[1]\n 100 blocks [2/2] [UU]\n",
    );
    let html = render_report(root);
    let section = storage_section(&html);
    assert_eq!(section.matches(fold).count(), 1);
    assert!(section.contains("存储池识别情况待确认") && section.contains("归属待确认"));
    write(root, "mdstat.log", "unused devices: <none>\n");
    write(
        root,
        "sysinfo.json",
        r#"{"disk":{"devices":[{"disk_info":{"name":"sda","serial":"SN-A","slot":"ata1"}}]}}"#,
    );
    let html = render_report(root);
    let section = storage_section(&html);
    let cards: Vec<_> = section.split(fold).collect();
    assert_eq!(cards.len(), 3);
    assert!(!section.contains("所有存储池均未识别"));
    assert!(cards[0].contains("SN-A"));
    assert!(cards[1].contains("2 块 M.2 硬盘未识别") && cards[1].contains("SN-C"));
    assert!(cards[2].contains("1 块机械硬盘未识别") && cards[2].contains("SN-D"));
}

#[test]
fn moved_disks_keep_errors_at_the_observed_slot_even_after_an_empty_boot() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch(
        r#"
        INSERT INTO pool VALUES(1,'pool1','ug_X_pool1','raid1',2,'[{"disk_id":1},{"disk_id":2}]');
        INSERT INTO disk VALUES(1,'Same model','SN-A','hdd',107374182400,'','');
        INSERT INTO disk VALUES(2,'Same model','SN-B','hdd',107374182400,'','');
    "#,
    )
    .unwrap();
    drop(db);
    write(
        root,
        "sysinfo.json",
        r#"{"disk":{"devices":[
        {"disk_info":{"name":"sdb","slot":"ata2","serial":"SN-B"}},
        {"disk_info":{"name":"sdc","slot":"ata3","serial":"SN-A"}}
    ]}}"#,
    );
    write(
        root,
        "mdstat.log",
        "md2 : active raid1 sdb2[0] sdc2[1]\n 100 blocks [2/2] [UU]\n",
    );
    let log = "2026-12-22T09:00:00+08:00 NAS kernel: Linux version initial
2026-12-22T09:01:00+08:00 NAS slot[ata2] disk[HDD]sdb sn[SN-A]
2026-12-22T09:01:01+08:00 NAS slot[ata3] disk[HDD]sdc sn[SN-B]
2026-12-22T09:02:01+08:00 NAS kernel: I/O error, dev sdb, sector 11
2026-12-22T09:02:02+08:00 NAS kernel: I/O error, dev sdb, sector 12
2026-12-22T09:03:01+08:00 NAS slot[ata2] disk[HDD]sdb sn[SN-B]
2026-12-22T09:03:02+08:00 NAS slot[ata3] disk[HDD]sdc sn[SN-A]
2026-12-22T09:04:01+08:00 NAS kernel: I/O error, dev sdc, sector 13
2026-12-22T09:04:02+08:00 NAS kernel: I/O error, dev sdb, sector 14\n";
    // 新启动只有采集清单能定位盘位。过去的报错仍在原槽，不能作为新槽的证据。
    let before = log.split_once("2026-12-22T09:03").unwrap().0;
    write(
        root,
        "log/kern.log",
        &format!(
            "{before}2026-12-22T09:05:00+08:00 NAS kernel: Linux version moved\n2026-12-22T09:05:05+08:00 NAS kernel: I/O error, dev sdc, sector 15\n"
        ),
    );
    let html = render_report(root);
    let section = storage_section(&html);
    assert!(section.contains("本次采集 · ATA3") && section.contains("ATA2 · I/O 错误 2 次"));
    assert_eq!(section.matches("#disk-finding-").count(), 1);
    write(root, "log/kern.log", log);
    let html = render_report(root);
    let section = storage_section(&html);
    assert!(section.contains("2/2 在线") && !section.contains("已替换"));
    assert!(section.contains("历史 ATA2 → 本次 ATA3") && section.contains("历史 ATA3 → 本次 ATA2"));
    let check = |section: &str| {
        let clues = section
            .split_once("<b>SN SN-A</b>")
            .unwrap()
            .1
            .split_once("</details>")
            .unwrap()
            .0;
        assert!(clues.contains("ATA2 · I/O 错误 2 次") && clues.contains("ATA3 · I/O 错误 1 次"));
        assert_eq!(clues.matches("#disk-finding-").count(), 2);
        assert!(!clues.contains("3 次") && !clues.contains("SN-B"));
    };
    check(section);
    write(root, "sysinfo.json", r#"{"disk":{"devices":[]}}"#);
    write(
        root,
        "cmd/lsblk.log",
        "mmcblk0 179:0 0 30G 0 disk\n└─mmcblk0p7 179:7 0 19G 0 part /overlay\n",
    );
    write(root, "mdstat.log", "unused devices: <none>\n");
    write(
        root,
        "log/kern.log",
        &format!("{log}2026-12-22T10:00:00+08:00 NAS kernel: Linux version rescue\n"),
    );
    let html = render_report(root);
    let section = storage_section(&html);
    assert!(section.contains("历史盘位 ATA2 → ATA3") && section.contains("本次仅识别到系统盘"));
    check(section);
}

#[test]
fn slot_reuse_and_conflicting_serial_do_not_transfer_old_device_errors() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "sysinfo.json", r#"{"disk":{"devices":[]}}"#);
    write(
        root,
        "cmd/lsblk.log",
        "mmcblk0 179:0 0 30G 0 disk\n└─mmcblk0p7 179:7 0 19G 0 part /overlay\n",
    );
    write(
        root,
        "log/kern.log",
        "2026-12-22T09:00:00+08:00 NAS kernel: Linux version initial
2026-12-22T09:01:00+08:00 NAS slot[ata2] disk[HDD]sdb sn[SN-A]
2026-12-22T09:01:01+08:00 NAS kernel: I/O error, dev sdb, sector 11
2026-12-22T09:02:00+08:00 NAS slot[ata3] disk[HDD]sdc sn[SN-A]
2026-12-22T09:02:01+08:00 NAS kernel: I/O error, dev sdb, sector 12
2026-12-22T09:03:00+08:00 NAS slot[ata3] disk[HDD]sdd sn[SN-B]
2026-12-22T09:03:01+08:00 NAS kernel: I/O error, dev sdc, sector 13
2026-12-22T09:04:00+08:00 NAS slot[ata1] disk[HDD]sda sn[SN-C]
2026-12-22T09:04:00+08:00 NAS slot[ata4] disk[HDD]sde sn[SN-C]
2026-12-22T09:04:01+08:00 NAS kernel: I/O error, dev sda, sector 14\n",
    );
    let html = render_report(root);
    let section = storage_section(&html);
    assert!(section.contains("当时 ATA2") && section.contains("块层 I/O 错误 · 1 次"));
    assert!(!section.contains("SN-C") && !section.contains("2 次"));
    assert_eq!(section.matches("#disk-finding-").count(), 1);
    assert!(html.contains("sector 14"));
}

#[test]
fn diskless_history_keeps_disk_identity_without_recovering_volumes_from_df() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(root, "sysinfo.json", r#"{"disk":{"devices":[]}}"#);
    write(
        root,
        "cmd/lsblk.log",
        "mmcblk0 179:0 0 30G 0 disk\n└─mmcblk0p7 179:7 0 19G 0 part /overlay\n",
    );
    let fresh = render_report(root);
    assert!(!fresh.contains("本次未检测到内置数据盘") && !fresh.contains("本次仅识别到系统盘"));
    write(
        root,
        "syslog",
        "2026-12-22T10:00:00+08:00 NAS slot[ata3] disk[HDD]sda sn[HISTORY-X]
2026-12-22T10:30:00+08:00 NAS snapshot
Filesystem Type Size Used Avail Use% Mounted on
/dev/mapper/ug_OLD_pool2-volume1 btrfs 100G 73G 27G 73% /volume9\n",
    );
    let html = render_report(root);
    let section = storage_section(&html);
    assert!(
        !section.contains("历史存储空间")
            && !section.contains("存储池2")
            && !section.contains("所有存储池均未识别")
            && !section.contains("73%")
            && section.contains(r#"<td>ATA3</td><td class="not-detected">未识别</td>"#)
            && section.contains("HISTORY-X")
    );
    assert!(!section.contains("历史阵列") && !section.contains("历史介质异常"));
    assert_eq!(section.matches("data-historical").count(), 1);
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    // 有效空表表示本次没有登记池，不能从旧 df 恢复已删除的池。
    let html = render_report(root);
    let section = storage_section(&html);
    assert!(
        !section.contains("storage-history")
            && !section.contains("73%")
            && !section.contains("HISTORY-X")
    );
    db.execute_batch(
        r#"INSERT INTO pool VALUES(7,'pool2','ug_NEW_pool2','raid1',1,'[{"disk_id":5}]');
        INSERT INTO volume VALUES(7,'volume9','/volume9','volume1','{}',107374182400);
        INSERT INTO disk VALUES(5,'Model','NEW-SN','hdd',107374182400,'','');"#,
    )
    .unwrap();
    drop(db);
    let html = render_report(root);
    let section = storage_section(&html);
    assert!(
        section.contains("NEW-SN") && !section.contains("73%") && !section.contains("HISTORY-X")
    );
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch("ALTER TABLE pool ADD COLUMN created_at TEXT; UPDATE pool SET vg_name='ug_OLD_pool2',created_at='2026-12-22 02:31:00.000000000+00:00';").unwrap();
    drop(db);
    let html = render_report(root);
    let section = storage_section(&html);
    assert!(section.contains("NEW-SN") && !section.contains("73%"));
}

#[test]
fn lsblk_alone_identifies_cache_layers_on_their_own_mounts() {
    let temp = tempfile::tempdir().unwrap();
    write(
        temp.path(),
        "cmd/lsblk.log",
        "NAME MAJ:MIN RM SIZE RO TYPE MOUNTPOINTS
sda 8:0 0 8T 0 disk
├─ug_X_pool3-volume1_corig 253:1 0 1T 0 lvm
│ └─ug_X_pool3-volume1 253:2 0 1T 0 lvm /volume7
├─ug_X_pool3-volume2 253:3 0 1T 0 lvm
│ └─ug_X_pool3-volume2_dmcache 253:4 0 1T 0 dm /volume8
├─ug_X_pool3-volume3_bcache_data 253:5 0 1T 0 dm
│ └─bcache0 252:0 0 1T 0 disk /home
│                              /volume9
└─ug_X_pool3-volume4 253:6 0 1T 0 lvm /volume10
dm-7 253:7 0 1T 0 dm /volume11
nvme0n1 259:0 0 1T 0 disk
└─ug_X_pool3_bcache-volume3_bdata 253:8 0 1T 0 lvm
  └─bcache0 252:0 0 1T 0 disk /volume9
",
    );
    let report = analyzer::analyze(temp.path(), &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    let spaces: Vec<_> = html
        .split(r#"class="space-row""#)
        .skip(1)
        .map(|s| s.split_once("</div>").unwrap().0)
        .collect();
    assert_eq!(spaces.len(), 5);
    for (mount, kind) in [
        ("/volume7", Some("lvmcache")),
        ("/volume8", Some("dmcache")),
        ("/volume9", Some("bcache")),
        ("/volume10", None),
        ("/volume11", None),
    ] {
        let space = spaces.iter().find(|s| s.contains(mount)).unwrap();
        let actual = space
            .split_once("<code>")
            .and_then(|(_, text)| text.split_once("</code>"));
        assert_eq!(actual.map(|(name, _)| name), kind, "{mount}");
    }
}

#[test]
fn shared_cache_preserves_volume_modes_and_exposes_type_conflicts() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch("
        ALTER TABLE volume ADD COLUMN id INTEGER;
        INSERT INTO pool VALUES(3,'pool3','ug_X_pool3','raid1',2,'[]'),(5,'pool5','ug_X_pool5','raid1',2,'[]');
        INSERT INTO volume VALUES(3,'volume7','/volume7','volume1','{}',0,77),(3,'volume8','/volume8','volume2','{}',0,88),(5,'volume9','/volume9','volume3','{}',0,99);
        CREATE TABLE cache_pool(id INTEGER,name TEXT,pool_id INTEGER,cache_version TEXT,array_size INTEGER,vg_size INTEGER);
        INSERT INTO cache_pool VALUES(4,'cachePool2',3,'lvm-v1',1073741824,8589934592);
        CREATE TABLE cache_volume(cache_pool_id INTEGER,volume_id INTEGER,mode TEXT);
        INSERT INTO cache_volume VALUES(4,77,'writethrough'),(4,88,'writeback'),(4,99,'writearound');
    ").unwrap();
    drop(db);
    write(
        root,
        "cmd/lsblk.log",
        "ug_X_pool3-volume1_bcache_data 253:2 0 1T 0 dm
└─bcache0 252:0 0 1T 0 disk /volume7
ug_X_pool3-volume6_bcache_data 253:3 0 1T 0 dm /volume8
",
    );
    let report = analyzer::analyze(root, &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    let rows: Vec<_> = html
        .split(r#"class="space-row""#)
        .skip(1)
        .map(|s| s.split_once("</div>").unwrap().0)
        .collect();
    assert_eq!(rows.len(), 3);
    assert!(
        rows[0].contains("类型待确认")
            && rows[0].contains("直写")
            && rows[0].contains("storage_db：lvmcache lsblk.log：bcache")
    );
    assert!(rows[1].contains("lvmcache") && rows[1].contains("回写"));
    assert!(!rows[2].contains("SSD缓存"));
    assert_eq!(html.matches(r#"id="cache-2""#).count(), 1);
    assert!(html.contains("缓存容量 1 GB") && html.contains("存储池3 · 绕写 · 存储空间待确认"));
}

#[test]
fn system_sata_wear_and_cache_use_explicit_attributes_and_pool_ids() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch(
        "INSERT INTO pool VALUES(9,'pool4','vg','raid5',3,'[]');
        CREATE TABLE cache_pool(id INTEGER,name TEXT,pool_id INTEGER);
        CREATE TABLE cache_volume(cache_pool_id INTEGER,mode TEXT);
        INSERT INTO cache_pool VALUES(8,'cachePool2',9);
        INSERT INTO cache_volume VALUES(8,'writethrough');",
    )
    .unwrap();
    drop(db);
    write(
        root,
        "cmd/lsblk.log",
        "sda4 8:4 0 2G 0 part /rootfs\nsdc1 8:33 0 31G 0 part /mnt/usb\n",
    );
    write(
        root,
        "cmd/df.log",
        "/dev/sda4 2G 1G 1G 50% /rootfs\n/dev/sdc1 ext4 32G 12G 20G 38% /mnt/usb\n",
    );
    write(
        root,
        "sysinfo.json",
        r#"{"disk":{"devices":[
        {"disk_info":{"dev_name":"/dev/sda","size":68719476736},"smart_info":{"report":[{"name":"SSD_Life_Left","value":87}]}},
        {"disk_info":{"name":"nvme0n1","used_for":"SSD Cache 2"}},
        {"disk_info":{"name":"sdc","used_for":"External Storage"}}
    ]}}"#,
    );
    let report = analyzer::analyze(root, &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    let groups: Vec<_> = html.split(r#"class="storage-group""#).skip(1).collect();
    assert!(!groups[3].contains("64.0 GB") && groups[3].contains("剩余寿命 87%"));
    assert!(groups[1].contains("SSD缓存2") && groups[1].contains("存储池4 · 直写"));
    assert!(
        groups[2].contains("外部存储")
            && groups[2].contains("容量 31 GB")
            && !groups[2].contains("可用 20 GB")
    );
}

#[test]
fn system_nvme_and_ambiguous_raid_keep_separate_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write(
        root,
        "cmd/lsblk.log",
        "nvme1n1 259:0 0 119.2G 0 disk\n└─nvme1n1p4 259:1 0 2G 0 part /rootfs\nug_X_pool9-volume2 253:0 0 9G 0 lvm /volume7\n",
    );
    write(
        root,
        "cmd/df.log",
        "/dev/nvme1n1p4 2097152 1048576 1048576 50% /rootfs\n/dev/mapper/ug_X_pool9-volume2 10G 50K 10G 1% /volume7\n",
    );
    write(
        root,
        "sysinfo.json",
        r#"{"disk":{"devices":[
        {"disk_info":{"name":"nvme1n1"},"smart_info":{"report":[{"name":"percentage_used","value":15},{"name":"media_errors","value":2}]}},
        {"disk_info":{"name":"sda","used_for":"Storage Pool 1"}},
        {"disk_info":{"name":"sdb","used_for":"Storage Pool 2"}}
    ]}}"#,
    );
    write(
        root,
        "mdstat.log",
        "md1 : active raid5 sda2[0] sdb2[1]\n 100 blocks [3/2] [UU_]\n recovery = 12.3%\n",
    );
    let report = analyzer::analyze(root, &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    let groups: Vec<_> = html.split(r#"class="storage-group""#).skip(1).collect();
    assert!(
        groups[4].contains("整盘 119.2 GB")
            && groups[4].contains("15%")
            && groups[4].contains("介质错误")
            && groups[4].contains("容量 2 GB")
            && !groups[4].contains("可用 1 GB")
    );
    assert!(groups[2].contains("存储池9") && groups[2].contains("存储空间7"));
    assert!(
        groups[3].contains("归属待确认")
            && groups[3].contains("重建 12.3%")
            && groups[3].contains("#2 缺失")
    );
}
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
    assert!(html.contains(
        r#"<span class="dbad">失败</span> · 2 项属性 <span class="dbad">⚠ 待映射12</span></summary>"#
    ));
    assert!(html.contains(r#"<span>未知状态（原值9）</span> · 1 项属性</summary>"#));
}

#[test]
fn smart_pages_keep_original_sample_ids_and_escaped_attributes() {
    let root = tempfile::tempdir().unwrap();
    let db = Connection::open(root.path().join("storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch(r#"
        INSERT INTO disk VALUES(1,'TEST','A','hdd',1000000000000,'',''),(2,'EMPTY','B','hdd',1000000000000,'','');
        WITH RECURSIVE samples(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM samples WHERE i<100)
        INSERT INTO disk_detection_result SELECT i+1,1,1700000000+i,1,1,
        '{"ata_smart_attributes":{"table":[{"id":1,"name":"</noscript><!--smart-attrs-->","raw":0}]}}' FROM samples;
    "#).unwrap();
    drop(db);
    let html = render_report(root.path());
    let groups: Vec<_> = html
        .split(r#"class="record-pages" data-records="101""#)
        .skip(1)
        .map(|group| group.split_once("</noscript></div>").unwrap().0)
        .collect();
    assert_eq!(groups.len(), 2);
    assert!(!html.contains(r#"data-records="0""#));
    for (group, marker) in groups
        .iter()
        .zip([r#"<tr id="smart-record-"#, r#"<details class="rec""#])
    {
        let sizes: Vec<_> = group
            .split("<noscript>")
            .skip(1)
            .map(|page| page.matches(marker).count())
            .collect();
        assert_eq!(sizes, [50, 50, 1]);
    }
    let ids: Vec<_> = groups[0]
        .split(r#"id="smart-record-0-"#)
        .skip(1)
        .map(|row| row.split_once('"').unwrap().0.parse::<usize>().unwrap())
        .collect();
    assert_eq!(ids, (0..101).rev().collect::<Vec<_>>());
    assert_eq!(groups[1].matches("<!--smart-attrs-->").count(), 202);
    assert_eq!(
        groups[1]
            .matches("&lt;/noscript&gt;&lt;!--smart-attrs--&gt;")
            .count(),
        101
    );
}

#[test]
fn database_summary_warns_when_a_disk_reports_far_fewer_detections() {
    let root = tempfile::tempdir().unwrap();
    let db = Connection::open(root.path().join("storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    // 7 / 2 = 3（整数）：2 次提示，3 次和无记录均不提示。
    for (id, count) in [(1, 7), (2, 2), (3, 3), (4, 0)] {
        db.execute(
            "INSERT INTO disk VALUES(?1,'SYNTHETIC-HDD',?2,'hdd',1000000000000,'','')",
            params![id, format!("TEST-SN-{id}")],
        )
        .unwrap();
        for index in 0..count {
            db.execute(
                "INSERT INTO disk_detection_result VALUES(?1,?2,?3,1,1,NULL)",
                params![
                    id * 10 + index,
                    id,
                    format!("2026-10-0{} 10:00:00", index + 1)
                ],
            )
            .unwrap();
        }
    }
    drop(db);
    let report = analyzer::analyze(root.path(), &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    assert_eq!(html.matches("检测次数远低于其他盘").count(), 1);
    let summary = html
        .split_once("硬盘#2：")
        .unwrap()
        .1
        .split_once("</summary>")
        .unwrap()
        .0;
    assert!(summary.contains("SYNTHETIC-HDD</button>"));
    assert!(summary.contains(r#"class="dbad">⚠ 检测次数远低于其他盘（最多 7 次）"#));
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
    for name in ["storage_db", "storage_db-wal"] {
        let path = capture.join(name);
        let mut encoder = flate2::write::GzEncoder::new(
            fs::File::create(capture.join(format!("{name}.GZ"))).unwrap(),
            flate2::Compression::default(),
        );
        std::io::copy(&mut fs::File::open(&path).unwrap(), &mut encoder).unwrap();
        encoder.finish().unwrap();
        fs::remove_file(path).unwrap();
    }
    let (compressed, _) = collect(&capture);
    assert_eq!(compressed.storage.database.disks[0].model, "WAL-ONLY");
    assert_eq!(fs::read_dir(&capture).unwrap().count(), 2);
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
fn standard_capture_subfolders_do_not_hide_database_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let line =
        "2026-10-01T12:00:00+08:00 NAS kernel: BTRFS error (device sda): I/O error sector 1\n";
    write(root, "capture/log/kern.log", line);
    write(root, "capture/cmd/dmesg.log", line);
    write(
        root,
        "capture/pstore/normal/20261001_120000/dmesg-ramoops-0",
        "synthetic previous session snapshot\n",
    );
    write(
        root,
        "capture/log_serv/storage_serv.slog",
        "synthetic storage log\n",
    );
    let db = Connection::open(root.join("capture/storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch("INSERT INTO disk VALUES(1,'SYNTHETIC-HDD','TEST-SN','hdd',4000000000000,'1700000000','1700001000'); INSERT INTO disk_detection_result VALUES(1,1,'2026-10-01 10:00:00',1,1,'{}');").unwrap();
    drop(db);
    let (data, _) = collect(root);
    assert!(data.storage.notice.is_empty());
    assert_eq!(data.storage.database.disks[0].records.len(), 1);
    let result = analyzer::analyze(root, &AtomicBool::new(false), |_| {}).unwrap();
    let output = fs::read_to_string(result.report).unwrap();
    assert!(output.contains("数据库分析") && output.contains("完整SMART记录"));
}

#[test]
fn compressed_storage_database_is_read_without_writing_into_capture() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let db_path = root.join("storage_db");
    let db = Connection::open(&db_path).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch("INSERT INTO disk VALUES(1,'SYNTHETIC-HDD','GZIP-DB-SN','hdd',4000000000000,'1700000000','1700001000');").unwrap();
    drop(db);
    let compressed = root.join("storage_db.gz");
    let mut encoder = flate2::write::GzEncoder::new(
        fs::File::create(&compressed).unwrap(),
        flate2::Compression::default(),
    );
    std::io::copy(&mut fs::File::open(&db_path).unwrap(), &mut encoder).unwrap();
    encoder.finish().unwrap();
    fs::remove_file(&db_path).unwrap();
    let before = fs::read(&compressed).unwrap();
    let (data, _) = collect(root);
    assert_eq!(data.storage.database.source, "storage_db.gz");
    assert_eq!(data.storage.database.disks[0].serial, "GZIP-DB-SN");
    assert_eq!(fs::read(&compressed).unwrap(), before);
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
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

fn dated(second: u8, message: &str) -> String {
    format!("2026-10-01T12:00:{second:02}+08:00 NAS-TEST kernel: {message}\n")
}

#[test]
fn usb_descriptor_chain_from_rotation_reaches_report_without_using_disk_snapshot() {
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "log/kern.log.1",
        &[
            dated(1, "usb 2-1.2: new SuperSpeed USB device number 3"),
            dated(2, "usb 2-1.2: Product: SYNTHETIC <USB>"),
            dated(3, "usb 2-1.2: SerialNumber: USB-DESC-1"),
        ]
        .concat(),
    );
    write(
        root.path(),
        "log/kern.log",
        &[
            dated(4, "scsi host4: uas 2-1.2:1.0"),
            dated(5, "sd 4:0:0:0: [sde] Attached SCSI disk"),
            dated(6, "BTRFS error (device sde): sector 42"),
        ]
        .concat(),
    );
    write(
        root.path(),
        "sysinfo.json",
        r#"{"disk":{"devices":[{"disk_info":{"name":"sde","dev_name":"/dev/sde","slot":"ata9","serial":"SNAPSHOT"}}]}}"#,
    );
    let (data, _) = collect(root.path());
    let group = data
        .storage
        .groups
        .iter()
        .find(|g| g.first.line.contains("sector 42"))
        .unwrap();
    assert_eq!(group.identities[0].transport, "usb");
    assert!(group.identities[0].serial.is_empty() && group.candidates.is_empty());
    let report = analyzer::analyze(root.path(), &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    assert!(html.contains(
        "外接 USB 存储（sde，USB 2-1.2，型号 SYNTHETIC &lt;USB&gt;，USB设备序列号 USB-DESC-1）"
    ));
}

#[test]
fn bcache_backend_resolves_inline_tree_and_unique_historical_member() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "log/kern.log", &[
        dated(1, "storage_manager captured lsblk"),
        "NAME MAJ:MIN RM SIZE RO TYPE MOUNTPOINTS\nsda 8:0 0 1T 0 disk\n└─sda2 8:2 0 1T 0 part\n  └─md1 9:1 0 1T 0 raid1\n    └─ug_TEST_pool1-volume1_bcache_data 253:2 0 1T 0 lvm /volume1\n".into(),
        dated(3, "bcache: bch_cached_dev_attach() Caching dm-2 as bcache0"),
        dated(4, "/dev/mapper/ug_TEST_pool1-volume1 on /volume1 type ext4 (rw)"),
        dated(5, "BTRFS error (device bcache0): synthetic fault"),
    ].concat());
    write(
        root.path(),
        "ugvolume.log",
        "INFO 2026-10-01 12:00:02+08:00 slot[ata2]#011disk[HDD]sda#011sn[SYNTHETIC-MEMBER]\n",
    );
    let (data, _) = collect(root.path());
    let group = data
        .storage
        .groups
        .iter()
        .find(|g| g.first.line.contains("synthetic fault"))
        .unwrap();
    assert_eq!(group.identities[0].block, "bcache0");
    assert!(
        group.identities[0]
            .pools
            .iter()
            .any(|p| p.contains("pool1") && p.contains("/volume1") && p.contains("ext4"))
    );
    let report = analyzer::analyze(root.path(), &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    assert!(html.contains("SYNTHETIC-MEMBER") && html.contains("bcache0"));
}

#[test]
fn historical_grouping_merges_renumbered_namespace_and_renders_both_endpoints() {
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "ugvolume.log",
        &[
            dated(1, "slot[nvme1]#011disk[SSD]nvme0n1#011sn[SAME-SYNTHETIC]"),
            dated(3, "slot[nvme1]#011disk[SSD]nvme1n1#011sn[SAME-SYNTHETIC]"),
            dated(3, "slot[nvme1]#011disk[SSD]nvme1n2#011sn[SAME-SYNTHETIC]"),
        ]
        .concat(),
    );
    write(
        root.path(),
        "log/kern.log",
        &[
            dated(2, "BTRFS error (device nvme0n1): sector 1"),
            dated(4, "BTRFS error (device nvme1n1): sector 2"),
            dated(5, "BTRFS error (device nvme1n2): sector 3"),
        ]
        .concat(),
    );
    let (data, _) = collect(root.path());
    let groups: Vec<_> = data
        .storage
        .groups
        .iter()
        .filter(|g| g.first.line.contains("BTRFS error"))
        .collect();
    assert_eq!(groups.len(), 2);
    let merged = groups.iter().find(|g| g.count == 2).unwrap();
    assert!(merged.first.line.contains("nvme0n1") && merged.last.line.contains("nvme1n1"));
    let report = analyzer::analyze(root.path(), &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    assert!(html.contains("首次") && html.contains("末次") && html.contains("SAME-SYNTHETIC"));
}

#[test]
fn unknown_time_isolates_counts_but_folds_same_source_problem_in_html() {
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "log/kern.log",
        "BTRFS error (device sda): sector 1 op 0x0:(READ)\nBTRFS error (device sda): sector 2 op 0x0:(READ)\nBTRFS error (device sda): sector 3 op 0x1:(WRITE)\n",
    );
    write(
        root.path(),
        "log/syslog",
        "BTRFS error (device sda): sector 4 op 0x0:(READ)\n",
    );
    let (data, _) = collect(root.path());
    assert_eq!(
        data.storage
            .groups
            .iter()
            .filter(|g| g.first.line.contains("BTRFS error"))
            .count(),
        4
    );
    let report = analyzer::analyze(root.path(), &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    assert!(html.contains("<b>×2</b>") && html.contains("sector 1") && html.contains("sector 2"));
}

#[test]
fn usb_history_keeps_host_only_binding_and_closes_on_another_sources_hub_disconnect() {
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "log/kern.log",
        &[
            dated(1, "usb 2-1.2: Product: ORPHAN"),
            dated(2, "usb 2-1.2: new SuperSpeed USB device number 3"),
            dated(3, "scsi host4: usb-storage2-1.2:1.0"),
            dated(4, "sd 4:0:0:0: [sde] Attached SCSI disk"),
            dated(5, "BTRFS error sd 4:0:0:0: sector 51"),
            dated(6, "usb 2-1.2: SerialNumber: OWN-DESCRIPTOR"),
            dated(7, "BTRFS error (device sde): sector 52"),
            dated(9, "sd 4:0:0:0: [sde] ordinary observation"),
            dated(10, "BTRFS error (device sde): sector 53"),
        ]
        .concat(),
    );
    write(
        root.path(),
        "log/messages",
        &[
            dated(4, "usb 2-1.2: Product: FOREIGN"),
            dated(8, "usb 2-1: USB disconnect, device number 2"),
            dated(12, "scsi host4: ahci-dwc"),
            dated(13, "sd 4:0:0:0: [sde] Attached SCSI disk"),
            dated(14, "usb 2-1.2: USB disconnect, device number 3"),
        ]
        .concat(),
    );
    write(
        root.path(),
        "log/kern.log.1",
        &[
            dated(3, "scsi host4: usb-storage2-1.2:1.0"),
            dated(15, "BTRFS error (device sde): sector 54"),
        ]
        .concat(),
    );
    let (data, _) = collect(root.path());
    let identity = |sector| {
        data.storage
            .groups
            .iter()
            .find(|g| g.first.line.contains(sector))
            .map(|g| &g.identities[0])
            .unwrap()
    };
    assert_eq!(identity("sector 51").usb_label, "外接 USB 存储（sde）");
    assert_eq!(
        identity("sector 52").usb_label,
        "外接 USB 存储（sde，USB 2-1.2，USB设备序列号 OWN-DESCRIPTOR）"
    );
    assert!(identity("sector 53").usb_label.is_empty());
    assert_eq!(identity("sector 54").transport, "sata");
}

#[test]
fn usb_conflicting_descriptors_fall_back_and_same_path_reregistration_does_not_inherit() {
    let root = tempfile::tempdir().unwrap();
    for (path, product) in [("log/kern.log", "SYNTH-A"), ("log/syslog", "SYNTH-B")] {
        write(
            root.path(),
            path,
            &[
                dated(1, "usb 2-1.2: new SuperSpeed USB device number 3"),
                dated(2, &format!("usb 2-1.2: Product: {product}")),
                dated(3, "scsi host4: uas 2-1.2:1.0"),
                dated(4, "sd 4:0:0:0: [sde] Attached SCSI disk"),
            ]
            .concat(),
        );
    }
    write(
        root.path(),
        "log/kern.log.1",
        &[
            dated(5, "BTRFS error (device sde): sector 51"),
            dated(6, "scsi host5: usb-storage 2-1.2:1.0"),
            dated(7, "sd 5:0:0:0: [sde] Attached SCSI disk"),
            dated(8, "BTRFS error (device sde): sector 52"),
        ]
        .concat(),
    );
    let (data, _) = collect(root.path());
    let groups: Vec<_> = data
        .storage
        .groups
        .iter()
        .filter(|g| g.first.line.contains("BTRFS error"))
        .collect();
    assert_eq!(groups.len(), 2);
    assert!(
        groups
            .iter()
            .all(|g| g.identities[0].usb_label == "外接 USB 存储（sde）")
    );
}

#[test]
fn bcache_blkid_pairs_without_file_order_and_does_not_carry_across_boot() {
    let root = tempfile::tempdir().unwrap();
    let uuid = "11111111-1111-1111-1111-111111111111";
    write(
        root.path(),
        "cmd/blkid.log",
        &format!(r#"/dev/mapper/ug_TEST_pool4-volume7: LABEL="pool4" UUID="{uuid}" TYPE="ext4""#),
    );
    write(
        root.path(),
        "cmd/df.log",
        "/dev/mapper/ug_TEST_pool4-volume7 10G 1G 9G 10% /volume7\n",
    );
    write(
        root.path(),
        "log/kern.log",
        &[
            dated(1, "Linux version first"),
            dated(
                2,
                &format!("EXT4-fs (bcache0): mounted filesystem {uuid} r/w"),
            ),
            dated(3, "EXT4-fs error (device bcache0): synthetic fault"),
            dated(4, "Linux version second"),
            dated(5, "EXT4-fs error (device bcache0): synthetic fault"),
        ]
        .concat(),
    );
    let (data, _) = collect(root.path());
    let mut groups: Vec<_> = data
        .storage
        .groups
        .iter()
        .filter(|g| g.first.line.contains("synthetic fault"))
        .collect();
    groups.sort_by_key(|g| g.first.line_no);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].identities[0].pools, ["pool4 /volume7 ext4"]);
    assert!(groups[1].identities[0].pools.is_empty());
    write(
        root.path(),
        "log/syslog",
        &format!(r#"LABEL="pool9" UUID="{uuid}" TYPE="ext4""#),
    );
    let (conflict, _) = collect(root.path());
    assert!(
        conflict
            .storage
            .groups
            .iter()
            .filter(|g| g.first.line.contains("synthetic fault"))
            .all(|g| g.identities[0].pools.is_empty())
    );
}

#[test]
fn bcache_member_requires_unique_historical_disk_and_reuse_keeps_pool_boundaries() {
    let root = tempfile::tempdir().unwrap();
    write(root.path(), "log/kern.log", &[
        dated(1, "Linux version synthetic"),
        dated(2, "lsblk first"),
        "sda 8:0 0 1T 0 disk\n└─ug_TEST_pool1-volume1 253:1 0 1T 0 lvm /home\n  /volume1\n".into(),
        dated(3, "bcache: bch_cached_dev_attach() Caching dm-1 as bcache0"),
        dated(4, "EXT4-fs error (device bcache0): synthetic fault"),
        dated(5, "lsblk rebuilt"),
        "sdb 8:16 0 1T 0 disk\n└─ug_TEST_pool2-volume2 253:2 0 1T 0 lvm /volume2\nsdc 8:32 0 1T 0 disk\n└─ug_TEST_pool2-volume2 253:2 0 1T 0 lvm /volume2\n".into(),
        dated(6, "bcache: bch_cached_dev_attach() Caching dm-2 as bcache0"),
        dated(7, "EXT4-fs error (device bcache0): synthetic fault"),
        dated(8, "bcache: bch_cached_dev_attach() Caching dm-3 as bcache0"),
        dated(9, "EXT4-fs error (device bcache0): synthetic fault"),
    ].concat());
    write(
        root.path(),
        "ugvolume.log",
        &[
            dated(2, "slot[ata2]#011disk[HDD]sda#011sn[SYNTH-A]"),
            dated(2, "slot[ata3]#011disk[HDD]sdb#011sn[SYNTH-B]"),
            dated(2, "slot[ata4]#011disk[HDD]sdc#011sn[SYNTH-C]"),
        ]
        .concat(),
    );
    write(
        root.path(),
        "log/syslog",
        &dated(8, "bcache: bch_cached_dev_attach() Caching dm-2 as bcache0"),
    );
    let (data, _) = collect(root.path());
    let mut groups: Vec<_> = data
        .storage
        .groups
        .iter()
        .filter(|g| g.first.line.contains("synthetic fault"))
        .collect();
    groups.sort_by_key(|g| g.first.line_no);
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].identities[0].pools, ["pool1 /volume1"]);
    assert_eq!(
        groups[0].identities[0].member.as_ref().unwrap().serial,
        "SYNTH-A"
    );
    assert_eq!(groups[1].identities[0].pools, ["pool2 /volume2"]);
    assert!(groups[1].identities[0].member.is_none());
    assert!(groups[2].identities[0].pools.is_empty());
    let report = analyzer::analyze(root.path(), &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    assert!(html.contains("bcache0 · dm-2 · pool2 /volume2 · EXT4"));
}

#[test]
fn old_lsblk_snapshot_requires_exact_vg_lv_and_dm_close_can_identify_bcache_backend() {
    let root = tempfile::tempdir().unwrap();
    let db = Connection::open(root.path().join("storage_db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch(
        r#"INSERT INTO pool VALUES (1,'pool1','ug_TEST_pool1','',1,'[]');
        INSERT INTO volume VALUES (1,'volume3','/volume3','volume3','{"filesystem":"ext4"}',0);
        INSERT INTO volume VALUES (1,'volume4','/volume4','volume4','{"filesystem":"ext4"}',0);"#,
    )
    .unwrap();
    drop(db);
    write(
        root.path(),
        "cmd/lsblk.log",
        "â””â”€ug_TEST_pool1-volume3 253:8 0 1T 0 lvm\n├─ug_OTHER_pool1-volume4 253:9 0 1T 0 lvm\n",
    );
    write(
        root.path(),
        "log/kern.log",
        &[
            dated(1, "Linux version synthetic"),
            dated(2, "bcache: bch_cached_dev_attach() Caching dm-8 as bcache0"),
            dated(3, "EXT4-fs error (device bcache0): synthetic snapshot"),
            dated(4, "EXT4-fs error (device dm-9): synthetic bad-vg"),
            dated(
                5,
                "bcache: bch_cached_dev_attach() Caching dm-10 as bcache1",
            ),
            dated(6, "EXT4-fs error (device bcache1): synthetic dm-close"),
            dated(
                7,
                "[DM]: deactivating dm device ug_TEST_pool2-volume5_bcache_data (dm-10)... done",
            ),
        ]
        .concat(),
    );
    write(
        root.path(),
        "cmd/mount.log",
        "/dev/mapper/ug_TEST_pool2-volume5 on /volume5 type ext4 (rw)\n",
    );
    let (data, _) = collect(root.path());
    let pools = |marker| {
        &data
            .storage
            .groups
            .iter()
            .find(|g| g.first.line.contains(marker))
            .unwrap()
            .identities[0]
            .pools
    };
    assert_eq!(
        pools("synthetic snapshot"),
        &["pool1 volume3 /volume3 ext4"]
    );
    assert!(pools("synthetic bad-vg").is_empty());
    assert_eq!(
        pools("synthetic dm-close"),
        &["pool2 volume5_bcache_data /volume5 ext4"]
    );
}

#[test]
fn candidate_display_groups_whole_identities_and_keeps_application_bays_distinct() {
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "log/kern.log",
        &[
            dated(1, "BTRFS error Hard Drive 1: synthetic app notification"),
            dated(2, "BTRFS error Hard Drive 2: synthetic app notification"),
            "BTRFS error (device sda): synthetic unknown\n".into(),
        ]
        .concat(),
    );
    write(
        root.path(),
        "ugvolume.log",
        "slot[ata1]#011disk[HDD]sda#011sn[SYNTH-A]\nslot[ata1]#011disk[HDD]sda#011sn[SYNTH-A]\nslot[ata1]#011disk[HDD]sda#011model[MODEL-B]#011sn[SYNTH-B]\n",
    );
    let (data, _) = collect(root.path());
    assert_eq!(
        data.storage
            .groups
            .iter()
            .filter(|g| g.first.line.contains("app notification"))
            .count(),
        2
    );
    let report = analyzer::analyze(root.path(), &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    assert_eq!(
        html.matches("ATA1 SN SYNTH-A / SYNTH-B（待确认）").count(),
        1
    );
    assert!(
        html.contains("SN SYNTH-A ｜ 型号 未提供/不确定")
            && html.contains("SN SYNTH-B ｜ 型号 MODEL-B")
    );
    assert!(html.contains("ugvolume.log:1（日志候选）；ugvolume.log:2（日志候选）"));
}
