//! 使用现版回归场景的合成日志，验证业务边界；不读取真实设备或账号数据。
use nasdiag_tauri::{
    analyzer,
    structured::{self, DiskInfo, SmartAttr},
};
use std::{fs, path::Path, sync::atomic::AtomicBool};
fn write(root: &Path, name: &str, body: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}
fn collect(root: &Path) -> (structured::Structured, analyzer::Scan) {
    let cancel = AtomicBool::new(false);
    let mut scan = analyzer::scan(root, &cancel).unwrap();
    let data = structured::collect(root, &mut scan, &cancel).unwrap();
    (data, scan)
}
#[test]
fn device_model_priority_top_level_sn_conflict_and_escaped_id() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "log/kern.log",
        "2026-10-07T15:12:57+08:00 kernel: DMI: UGREEN DXP4800PLUS/Default string, BIOS 5.27\n",
    );
    write(
        root,
        "appLog/discovery_serv.slog",
        r#"{"type":"DH4300 Plus"}"#,
    );
    write(root, "appLog/hwmon.log", "devmode:DXP6800 Pro\n");
    write(
        root,
        "sysinfo.json",
        r#"{"sn":"SYNTHETIC-NAS","systemVersion":"1.0\u4e2d","disk":{"serial":"NOT-NAS"}}"#,
    );
    write(
        root,
        "appLog/ctl_serv.slog",
        "2026-10-06 09:00:00 {\"uglink\":\"old\"}\n2026-10-07 09:00:00 {\"uglink\":\"new\\u4e2d\"}\n",
    );
    let (data, _) = collect(root);
    assert_eq!(data.device.model, "DXP4800 Plus");
    assert_eq!(data.device.sn, "SYNTHETIC-NAS");
    assert_eq!(data.device.system_version, "1.0中");
    assert_eq!(data.device.uglink_id, "new中");
    write(root, "other/sysinfo.json", r#"{"sn":"DIFFERENT-NAS"}"#);
    let ambiguous = collect(root).0.device;
    assert!(ambiguous.sn.is_empty() && ambiguous.sn_conflict);
}
#[test]
fn disk_report_localizes_external_storage_pool_usage() {
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "sysinfo.json",
        r#"{"disk":{"devices":[
            {"disk_info":{"name":"sda","slot":"ata1","label":"Hard Drive 1","used_for":"Storage Pool 1"}},
            {"disk_info":{"name":"sdb","slot":"ata2","label":"Hard Drive 2","used_for":"External storage pool 1"}},
            {"disk_info":{"name":"sdc","slot":"ata3","label":"Hard Drive 3","used_for":"  EXTERNAL STORAGE POOL   2  "}}
        ]}}"#,
    );

    let result = analyzer::analyze(root.path(), &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(result.report).unwrap();
    for (group, name, slot) in [
        ("存储池1", "硬盘1", "ata1"),
        ("外部存储池1", "硬盘2", "ata2"),
        ("外部存储池2", "硬盘3", "ata3"),
    ] {
        let table = html
            .split_once(&format!("<strong>{group}</strong>"))
            .unwrap()
            .1
            .split_once("</table>")
            .unwrap()
            .0;
        assert!(table.contains(&format!("<b>{name}</b><small>{slot}</small>")));
        assert!(!table.contains("<th>用途</th>") && !table.contains("<th>硬盘名</th>"));
    }
    let (_, disk) = html.split_once("onclick=\"copyText('dkH1')\"").unwrap();
    let (_, copy) = disk.split_once(r#"<span hidden id="dkH1">"#).unwrap();
    assert_eq!(
        copy.split_once("</span>").unwrap().0,
        concat!(
            "&quot;model&quot;: &quot;&quot;,\n",
            "&quot;serial&quot;: &quot;&quot;,\n",
            "&quot;size&quot;: 0,\n",
            "&quot;name&quot;: &quot;sdb&quot;,\n",
            "&quot;dev_name&quot;: &quot;&quot;,\n",
            "&quot;slot&quot;: &quot;ata2&quot;,"
        )
    );
    assert_eq!(
        structured::disk_usage("External storage pool 01"),
        "外部存储池01"
    );
    assert_eq!(
        structured::disk_usage("External storage pool 1 backup"),
        "External storage pool 1 backup"
    );
}

#[test]
fn smart_raw_priority_nvme_array_and_thresholds_match_existing_core() {
    let attrs: Vec<SmartAttr> = serde_json::from_str(
        r#"[{"id":5,"raw":393216,"raw_string":"0 (0 6)"},{"id":197,"raw":null,"raw_string":"12"}]"#,
    )
    .unwrap();
    let cell = structured::smart_cell(&attrs, 5);
    assert_eq!(cell.text, "393216");
    assert!(cell.bad);
    assert!(structured::smart_cell(&attrs, 197).bad);
    let attrs:Vec<SmartAttr>=serde_json::from_str(r#"[{"name":"percentage_used","value":80},{"name":"available_spare","value":9},{"name":"available_spare_threshold","value":10},{"name":"unsafe_shutdowns","value":2},{"name":"data_units_written","value":174467228},{"name":"temperature_sensors","value":[55,74]}]"#).unwrap();
    let disk = structured::disk_row(
        DiskInfo {
            name: "nvme0n1".into(),
            ..DiskInfo::default()
        },
        &attrs,
    );
    assert!(disk.nvme);
    assert!(disk.smart.iter().all(|c| c.bad));
    assert_eq!(disk.written, "89.3 TB");
    assert_eq!(disk.smart[0].text, "80%");
    assert_eq!(structured::disk_label("Hard Drive 2"), "硬盘2");
    assert_eq!(structured::disk_usage("Storage Pool 1"), "存储池1");
    assert_eq!(structured::disk_usage(" external storage "), "外部存储");
    assert_eq!(structured::disk_label("My Hard Drive 2"), "My Hard Drive 2");
    let attrs: Vec<SmartAttr> = serde_json::from_str(r#"[{"id":null,"name":"percentage_used","raw":null,"raw_string":null,"status":null,"value":12},{"name":"temperature_sensors","value":[55,74]}]"#).unwrap();
    let info: DiskInfo =
        serde_json::from_str(r#"{"name":"nvme0n1","temperature":null,"size":null,"slot":null}"#)
            .unwrap();
    let row = structured::disk_row(info, &attrs);
    assert_eq!(row.smart[0].text, "12%");
}

#[test]
fn cached_rules_never_share_mutable_mcu_advice_or_matches_between_tasks() {
    let dir = tempfile::tempdir().unwrap();
    for (name, model, version) in [
        ("low", "DH4300 Plus", 1),
        ("normal", "DH4300 Plus", 15),
        ("unknown", "DXP4800 Plus", 1),
    ] {
        write(
            dir.path(),
            &format!("{name}/kern.log"),
            &format!("DMI: UGREEN {model}/Default\n"),
        );
        write(
            dir.path(),
            &format!("{name}/syslog"),
            &format!("2026-10-05T10:00:00+08:00 kernel: mcu_ver:{version}\n"),
        );
    }
    std::thread::scope(|scope| {
        for _ in 0..3 {
            for (name, warn) in [("low", true), ("normal", false), ("unknown", false)] {
                let path = dir.path().join(name);
                scope.spawn(move || {
                    let (_, scan) = collect(&path);
                    let r = scan
                        .rules
                        .iter()
                        .find(|r| r.rule.keyword.term.contains("mcu_ver"))
                        .unwrap();
                    assert_eq!(r.rule.keyword.major, warn);
                    assert_eq!(r.count, 1);
                    if name == "unknown" {
                        assert!(r.rule.keyword.advice.is_empty());
                    }
                });
            }
        }
    });
}
#[test]
fn raid_retains_failed_member_slot_and_numeric_array_order() {
    let raids = structured::parse_mdstat(
        "md10 : active raid1 sda2[1] sdb2[0](F)\n 123 blocks [2/1] [_U]\nmd2 : active raid5 sdc2[0] sdd2[1]\n 222 blocks [3/2] [UU_]\n",
    );
    assert_eq!(raids[0].name, "md2");
    assert_eq!(raids[1].total, 2);
    assert_eq!(raids[1].online, 1);
    assert_eq!(raids[1].members[1], ("sdb2".into(), 0, true));
}
fn sata(ts: &str, devices: &str) -> String {
    format!(
        "===SYS INFO START:{ts}===\n-------------------lspci:\n{devices}\n-------------------lsusb:\n"
    )
}
#[test]
fn sata_latest_complete_snapshot_and_recovery_preserve_all_existing_cases() {
    const HOST: &str = "00:00.0 Host bridge [0600]: Intel Corporation [8086:4619]";
    const SATA: &str =
        "04:00.0 SATA controller [0106]: ASMedia Technology Inc. ASM1164 [1b21:1164]";
    let old = sata("20261005151347", HOST);
    let missing = sata("20261007151353", HOST);
    let normal = sata("20261007151353", &format!("{HOST}\n{SATA}"));
    for (model, text, want) in [
        ("DXP4800", missing.clone(), true),
        ("DXP4800 Plus", missing.clone(), true),
        ("DXP4800 Plus", format!("{old}{normal}"), false),
        ("DXP4800 Plus", format!("{normal}{old}"), false),
        (
            "DXP4800 Plus",
            format!(
                "{old}{}",
                missing.trim_end_matches("-------------------lsusb:\n")
            ),
            false,
        ),
        (
            "DXP4800 Plus",
            format!("{old}{}", sata("20261007151353", "")),
            false,
        ),
        (
            "DXP4800 Plus",
            format!("{old}===SYS INFO START:20261007151353===\n---lsusb:\nSYS INFO END\n"),
            false,
        ),
        (
            "DXP4800 Plus",
            sata(
                "20261007151353",
                &format!("{HOST}\nlspci: permission denied"),
            ),
            false,
        ),
        (
            "DXP4800 Plus",
            sata(
                "20261007151353",
                &format!("{HOST}\n05:00.0 Device [1B21:1164]"),
            ),
            false,
        ),
        ("DXP4800 Pro", missing.clone(), true),
        ("DXP4800", normal.clone(), false),
        ("DXP4800 Pro", normal.clone(), false),
        (
            "DXP4800",
            [sata("20261005151347", SATA), missing.clone()].concat(),
            true,
        ),
        ("DXP4800S", missing.clone(), false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "kern.log",
            &format!("DMI: UGREEN {model}/Default string\n"),
        );
        write(dir.path(), "syslog", &text);
        let (_, scan) = collect(dir.path());
        let result = scan
            .rules
            .iter()
            .find(|r| r.rule.keyword.term.starts_with("lspci /"));
        assert_eq!(result.is_some(), want, "{model} / {text}");
        if let Some(r) = result {
            assert_eq!(r.count, 1);
            assert!(r.rule.keyword.major);
            assert_eq!(r.rule.keyword.result, format!("{model} SATA 控制器未识别"));
            assert_eq!(r.matches[0].line_no, text.lines().count() - 2);
            assert!(r.matches[0].context.iter().any(|l| l == HOST));
        }
    }
}
#[test]
fn mcu_uses_real_timestamp_instead_of_highest_version_or_file_order() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "kern.log", "DMI: UGREEN DH4300 Plus/Default\n");
    write(
        dir.path(),
        "log/syslog",
        "2026-10-07T15:14:00+08:00 kernel: mcu_ver:99\n",
    );
    write(
        dir.path(),
        "log/syslog.1",
        "2026-10-07T07:15:00+00:00 kernel: mcu_ver:1\n",
    );
    let (_, scan) = collect(dir.path());
    let mcu = scan
        .rules
        .iter()
        .find(|r| r.rule.keyword.term.contains("mcu_ver"))
        .unwrap();
    assert_eq!(mcu.count, 1);
    assert!(mcu.matches[0].line.contains("mcu_ver:1"));
    assert!(mcu.rule.keyword.major);
}

#[test]
fn app_versions_read_compressed_rotation_when_current_log_has_no_banner() {
    use std::io::Write;
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "appLog/video_serv.slog",
        "2026-10-02T10:00:00+08:00 ordinary event\n",
    );
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(b"2026-10-01T10:00:00+08:00 Build version = [1.2.3]\n")
        .unwrap();
    fs::write(
        root.path().join("appLog/video_serv.slog.2.gz"),
        encoder.finish().unwrap(),
    )
    .unwrap();
    let (data, _) = collect(root.path());
    let build = data.apps.apps[0].build.as_ref().unwrap();
    assert_eq!(build.value, "1.2.3");
    assert!(build.source.file.ends_with("video_serv.slog.2.gz"));
}

#[test]
fn application_versions_keep_both_sources_in_the_same_second() {
    let root = tempfile::tempdir().unwrap();
    write(
        root.path(),
        "appLog/cloud_serv.slog",
        "2026-10-01T10:00:00.973519+08:00 Build version = [1.2.3]\n",
    );
    write(
        root.path(),
        "appLog/app_serv.slog",
        "2026-10-01T10:00:00.974519+08:00 System_appcenter_enable_success map[app_name:com.ugreen.netdisk app_version:9.9.9]\n",
    );
    let (data, _) = collect(root.path());
    let app = &data.apps.apps[0];
    assert_eq!(app.build.as_ref().unwrap().value, "1.2.3");
    assert_eq!(app.package_version.as_ref().unwrap().value, "9.9.9");
}
fn factory_df(time: &str, avail: &str) -> String {
    format!(
        "===SYS INFO START:{time}===\n---df -lh:\nFilesystem Size Used Avail Use% Mounted on\n/dev/sda1 256M 256M {avail} 100% /mnt/factory\n---lsusb:\nSYS INFO END\n"
    )
}
#[test]
fn factory_latest_valid_snapshot_no_cross_device_inference_and_error_counts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "one/log/syslog", &factory_df("20261007151353", "0"));
    assert!(
        collect(root)
            .1
            .rules
            .iter()
            .any(|r| r.rule.keyword.term == "/mnt/factory / ota_success")
    );
    write(
        root,
        "one/log/syslog.1",
        &factory_df("20261008151353", "10M"),
    );
    assert!(
        !collect(root)
            .1
            .rules
            .iter()
            .any(|r| r.rule.keyword.term == "/mnt/factory / ota_success")
    );
    write(
        root,
        "two/log/ugpt.log",
        "2026-10-09 15:00:00.123 ERROR [Errno 28] No space left on device: '/mnt/factory/ota_success'\nOSError: No space left on device: '/mnt/factory/ota_success'\n2026-10-09 15:01:00 ERROR [Errno 28] No space left on device: '/mnt/factory/ota_success'\n",
    );
    let (_, scan) = collect(root);
    let rule = scan
        .rules
        .iter()
        .find(|r| r.rule.keyword.term == "/mnt/factory / ota_success")
        .unwrap();
    assert_eq!(rule.count, 2);
    assert!(
        !rule.matches[0]
            .context
            .iter()
            .any(|l| l.contains("/dev/sda1"))
    );
    write(
        root,
        "one/log/syslog.2",
        "===SYS INFO START:20261009151353===\n---df -lh:\nFilesystem Size Used Avail Use% Mounted on\n",
    );
    assert_eq!(
        collect(root)
            .1
            .rules
            .iter()
            .filter(|r| r.rule.keyword.term == "/mnt/factory / ota_success")
            .count(),
        1
    );
}
#[test]
fn application_version_ignores_versionlog_and_keeps_evidence_independent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "bundle/appLog/cloud_serv.slog",
        "2026-10-05 10:00:00 Build version = [1.0.0]\n",
    );
    write(
        root,
        "bundle/appLog/cloud_serv_version.log",
        "2026-10-09 10:00:00 Build version = [99.0.0]\n",
    );
    write(
        root,
        "bundle/appLog/app_serv.slog",
        "2026-10-07 10:00:00 System_appcenter_install_success map[app_name:com.ugreen.netdisk app_version:2.0.0 date:x]\n",
    );
    let (data, _) = collect(root);
    assert_eq!(data.apps.apps.len(), 1);
    let app = &data.apps.apps[0];
    let package = app.package_version.as_ref().unwrap();
    assert_eq!(package.value, "2.0.0");
    assert!(package.source.file.ends_with("app_serv.slog"));
    assert_eq!(app.build.as_ref().unwrap().value, "1.0.0");
    write(
        root,
        "bundle/appLog/cloud_serv.slog",
        "2026-10-08 10:00:00 starting version: 3.0.0\n",
    );
    assert_eq!(
        collect(root).0.apps.apps[0].build.as_ref().unwrap().value,
        "3.0.0"
    );
}

#[test]
fn application_log_groups_link_the_report_and_keep_source_specific_rules() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let disk_full = "2026-12-20 09:00:00 ERROR no space left on device\n";
    write(root, "bundle/appLog/sync.log", disk_full);
    write(root, "bundle/appLog/syncbackup_serv.slog.1", disk_full);
    write(root, "bundle/appLog/syncbackup_serv_other.slog", disk_full);
    write(root, "bundle/appLog/syncbackup_serv.state", disk_full);
    write(
        root,
        "bundle/appLog/xunlei_serv.slog",
        "2026-12-20 09:00:00 ERROR dial tcp: lookup api.example: i/o timeout\n\
         2026-12-20 09:00:01 ERROR read tcp: i/o timeout\n",
    );
    write(
        root,
        "bundle/xunlei/etm.xlog",
        "2026-12-20 09:01:00 i/o timeout\n",
    );
    let (data, scan) = collect(root);
    let sync = scan
        .rules
        .iter()
        .find(|r| r.rule.category == "同步与备份服务")
        .unwrap();
    assert_eq!(sync.count, 2);
    assert!(
        sync.matches
            .iter()
            .any(|hit| hit.file.ends_with("syncbackup_serv.slog.1"))
    );
    let xunlei: Vec<_> = scan
        .rules
        .iter()
        .filter(|r| r.rule.category == "迅雷下载")
        .collect();
    assert_eq!(xunlei.len(), 2);
    for (selector, source) in [
        ("xunlei_serv.", "xunlei_serv.slog"),
        ("xunlei/etm", "etm.xlog"),
    ] {
        let rule = xunlei.iter().find(|r| r.rule.file == selector).unwrap();
        assert_eq!(rule.count, 1);
        assert!(rule.matches[0].file.ends_with(source));
    }
    assert_eq!(
        data.apps
            .apps
            .iter()
            .find(|app| app.service == "xunlei_serv")
            .unwrap()
            .category,
        "迅雷下载"
    );
    assert_eq!(
        data.apps
            .apps
            .iter()
            .find(|app| app.service == "syncbackup_serv")
            .unwrap()
            .category,
        "同步与备份服务"
    );

    let result = analyzer::analyze(root, &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(result.report).unwrap();
    for category in ["同步与备份服务", "迅雷下载"] {
        let (before, _) = html.split_once(&format!(">{category}</h2>")).unwrap();
        let id = before
            .rsplit_once("<h2 id=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        assert!(html.contains(&format!(
            r##"<td><a class="app-category-link" href="#{id}">{category}</a></td>"##
        )));
    }
}

#[test]
fn app_center_shows_compact_versions_and_only_unresolved_application_failures() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let video = "2026-12-17T09:00:08.498+08:00 System_appcenter_update_success map[app_name:com.ugreen.videomgr app_version:1.22.1.0064]\n";
    write(
        root,
        "appLog/video_serv.slog",
        "2026-12-17 09:00:06 Build version = [1.22.1.0063]\n",
    );
    write(
        root,
        "appLog/photo_serv.slog",
        "2026-12-18 12:00:00 Build version = [2.7.0]\n",
    );
    write(root, "appLog/app_serv.slog.1", video);
    write(
        root,
        "appLog/app_serv.slog",
        &format!(
            "{video}2026-12-17T09:00:08.563+08:00 System_appcenter_update_time map[app_name:com.ugreen.videomgr app_version:1.22.1.0064 operation_time:40947]\n\
         2026-12-20T17:19:53+08:00 System_appcenter_install_success map[app_name:com.ugreen.community app_version:1.0.0.0032]\n\
         2026-12-16T10:00:00+08:00 System_appcenter_enable_fail map[app_name:com.ugreen.docker.openclaw app_version:1.5.0.0030]\n\
         2026-12-20T10:00:00+08:00 System_appcenter_uninstall_success map[app_name:com.ugreen.docker.openclaw app_version:1.5.0.0030]\n\
         2026-12-03T15:20:40+08:00 boot_startup_begin boot_id=fake candidates=2\n\
         2026-12-03T15:23:03+08:00 boot_startup_item app_id=com.ugreen.docker.siyuan state=failed error=wait docker app manager: context deadline exceeded\n\
         2026-12-03T15:23:03+08:00 boot_startup_ready boot_id=fake success=1 failed=1 blocked=0 skipped=0\n\
         2026-12-20T10:05:00+08:00 boot_startup_begin boot_id=latest candidates=2\n\
         2026-12-20T10:05:01+08:00 boot_startup_item app_id=com.ugreen.docker.halo state=failed error=wait docker app manager: context deadline exceeded\n\
         2026-12-20T10:05:02+08:00 boot_startup_ready boot_id=latest success=1 failed=1 blocked=0 skipped=0\n\
         2026-12-20T10:06:00+08:00 System_appcenter_update_fail map[app_name:com.ugreen.videomgr]\n\
         2026-12-20T10:07:00+08:00 System_appcenter_enable_success map[app_name:com.ugreen.videomgr app_version:1.22.1.0064]\n\
         2026-12-20T10:08:00+08:00 System_appcenter_enable_fail map[app_name:com.ugreen.office]\n\
         2026-12-20T10:09:00+08:00 System_appcenter_enable_success map[app_name:com.ugreen.office]\n"
        ),
    );
    let (data, _) = collect(root);
    assert_eq!(data.apps.apps.len(), 3);
    assert_eq!(data.apps.failures.len(), 2);
    let video = data
        .apps
        .apps
        .iter()
        .find(|app| app.service == "video_serv")
        .unwrap();
    assert_eq!(video.package_version.as_ref().unwrap().value, "1.22.1.0064");

    let result = analyzer::analyze(root, &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(result.report).unwrap();
    for text in [
        "服务 / 应用</th><th>应用中文名</th><th>分类(config)</th><th>Build 版本(最新)</th><th>记录时间</th><th>来源日志</th>",
        "共 3 个应用服务，点击展开",
        "<td>社区</td>",
        "查看版本来源\">1.22.1.0063</summary>",
        "</details></td><td>2026-12-17 09:00:06</td><td>video_serv.slog</td>",
        "1.22.1.0064",
        "查看版本来源\">2.7.0</summary>",
        "<td>相册</td><td>相册</td>",
        "</details></td><td>2026-12-20 17:19:53</td><td>app_serv.slog（应用中心事件）</td>",
        "应用失败",
        "影视中心 · 更新失败",
        "Halo · 启动失败",
        "等待 Docker 应用管理器超时",
    ] {
        assert!(html.contains(text), "缺少报告内容：{text}");
    }
    for text in [
        "应用操作记录",
        "开机启动",
        "Docker 应用历史",
        "OpenClaw",
        "思源 · 启动失败",
        "在线文档 · 启动失败",
    ] {
        assert!(!html.contains(text), "页面意外显示：{text}");
    }
}
#[test]
fn memory_source_ambiguity_is_reported_and_exact_source_wins() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let dimm =
        "Handle 0x01, DMI type 17, 92 bytes\nMemory Device\n Size: 16 GB\n Part Number: TEST\n";
    write(root, "one/cmd/dmidecode.log", dimm);
    write(root, "two/cmd/dmidecode.log", dimm);
    let (data, _) = collect(root);
    assert!(data.memory.is_none());
    assert!(data.warnings.iter().any(|w| w.contains("多个")));
    write(root, "cmd/dmidecode.log", dimm);
    let (data, _) = collect(root);
    assert_eq!(
        data.memory.unwrap().evidence[0].file.as_ref(),
        "cmd/dmidecode.log"
    );
}
#[test]
fn report_renders_real_device_and_original_editable_templates_and_raw_block_file() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "sysinfo.json",
        r#"{"sn":"TEST-SN","systemVersion":"TEST-FIRMWARE","disk":{"devices":[]}}"#,
    );
    write(
        dir.path(),
        "cmd/lsblk.log",
        "NAME FULL TABLE\n sda1 data <script>\n",
    );
    let result = analyzer::analyze(dir.path(), &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(result.report).unwrap();
    for expected in [
        ">TEST-SN</button></dd>",
        "固件版本：TEST-FIRMWARE",
        "设备SN: TEST-SN",
        "id=\"infoTemplateTabs\"",
        "id=\"afterSalesText\"",
        "sda1 data &lt;script&gt;",
        "工单号：        （必填）",
    ] {
        assert!(html.contains(expected), "{expected}");
    }
    assert!(!html.contains("sda1 data <script>"));
}

#[test]
fn re2_word_boundary_preserves_mcu_diagnosis_next_to_chinese() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "kern.log", "DMI: UGREEN DH4300 Plus/Default\n");
    for (version, major) in [(13, true), (15, false)] {
        write(
            dir.path(),
            "syslog",
            &format!("2026-10-05T10:00:00+08:00 前mcu_ver:{version}後\n"),
        );
        let (_, scan) = collect(dir.path());
        let mcu = scan
            .rules
            .iter()
            .find(|r| r.rule.keyword.term.contains("mcu_ver"))
            .expect("Go 相同输入命中 MCU 规则，Rust 不能因默认 Unicode 边界漏报");
        assert_eq!(mcu.count, 1);
        assert_eq!(mcu.rule.keyword.major, major);
        if major {
            assert!(mcu.rule.keyword.result.contains("当前 13"));
        }
        let report = analyzer::analyze(dir.path(), &AtomicBool::new(false), |_| {}).unwrap();
        let html = fs::read_to_string(report.report).unwrap();
        let (_, body) = html.split_once(r#" mcu-version" id="rule-"#).unwrap();
        assert_eq!(
            html.contains(r#"class="fold-disk fault mcu-version""#),
            major
        );
        assert_eq!(
            body.split_once("</summary>").unwrap().0.contains('⚠'),
            major
        );
    }
}

#[test]
fn smbd_conf_tool_exec_format_matches_and_dedups_with_mcu_low_note() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "kern.log", "DMI: UGREEN DH4300 Plus/Default\n");
    write(
        dir.path(),
        "log/syslog",
        concat!(
            "2026-12-18T19:00:00.100000+08:00 DH4300PLUS-A772 kernel: [    3.412690] mcu_dhx300plus 4-0015: mcu_ver:13\n",
            "2026-12-18T19:24:24.504408+08:00 DH4300PLUS-A772 kernel: [    4.635732] rk3x-i2c feac0000.i2c: timeout, ipd: 0x00, state: 3\n",
            "2026-12-18T19:24:24.504408+08:00 DH4300PLUS-A772 systemd[1]: rockchip.service: Failed with result 'exit-code'.\n",
            "2026-12-18T19:24:24.504409+08:00 DH4300PLUS-A772 kernel: [    4.635757] mcu_dhx300plus 4-0015: mcu_ver:92\n",
            "2026-12-18T19:39:33.462461+08:00 DH4300PLUS-A772 (onf_tool)[2019]: smbd.service: Failed to execute /usr/sbin/conf_tool: Exec format error\n",
            "2026-12-18T19:39:33.462679+08:00 DH4300PLUS-A772 (onf_tool)[2019]: smbd.service: Failed at step EXEC spawning /usr/sbin/conf_tool: Exec format error\n",
        ),
    );
    write(
        dir.path(),
        "log/journal-5days.log",
        concat!(
            "Dec 18 19:39:33 DH4300PLUS-A772 (onf_tool)[2019]: smbd.service: Failed to execute /usr/sbin/conf_tool: Exec format error\n",
            "Dec 18 19:39:33 DH4300PLUS-A772 (onf_tool)[2019]: smbd.service: Failed at step EXEC spawning /usr/sbin/conf_tool: Exec format error\n",
        ),
    );
    let (_, scan) = collect(dir.path());
    let mcu = scan
        .rules
        .iter()
        .find(|r| r.rule.keyword.term.contains("mcu_ver"))
        .unwrap();
    assert!(mcu.rule.keyword.major);
    assert!(mcu.matches[0].line.contains("mcu_ver:13"));
    assert!(mcu.rule.keyword.result.contains("当前 13，建议升级至 15"));
    assert!(
        mcu.rule
            .keyword
            .advice
            .contains("已忽略 1 条紧邻 rk3x-i2c 超时的无效 MCU 版本读取记录")
    );

    let smbd_rules: Vec<_> = scan
        .rules
        .iter()
        .filter(|r| r.rule.keyword.term.contains(r"smbd\.service"))
        .collect();
    assert_eq!(smbd_rules.len(), 1);
    assert_eq!(smbd_rules[0].count, 2);
    for rule in smbd_rules {
        assert!(rule.rule.keyword.major);
        assert!(
            rule.rule
                .keyword
                .advice
                .contains("cp /ugreen/@appstore/com.ugreen.ctlmgr/sbin/conf_tool /sbin")
        );
        assert!(rule.rule.keyword.advice.contains("控制面板 - 文件服务"));
        assert!(
            rule.rule
                .keyword
                .advice
                .contains("不要直接执行 systemctl restart smbd.service")
        );
        assert!(rule.rule.keyword.advice.contains("当前 13，建议升级至 15"));
    }

    let report = analyzer::analyze(dir.path(), &AtomicBool::new(false), |_| {}).unwrap();
    let html = fs::read_to_string(report.report).unwrap();
    let (_, section) = html
        .split_once("SMB 服务异常：smbd.service 调用 /usr/sbin/conf_tool 失败（Exec format error）")
        .unwrap();
    let summary = section.split_once("</summary>").unwrap().0;
    assert!(
        summary.contains("2 条"),
        "跨 syslog 与 journal-5days 应去重为 2 条：{summary}"
    );
}

#[test]
fn mcu_i2c_timeout_only_and_sata_cmd_failed_and_ok_note() {
    let dir = tempfile::tempdir().unwrap();
    // 仅有 I2C 超时伪值：不可误判为高于最新版本
    write(
        dir.path(),
        "timeout_only/kern.log",
        "DMI: UGREEN DH4300 Plus/Default\n",
    );
    write(
        dir.path(),
        "timeout_only/syslog",
        concat!(
            "2026-12-18T19:24:24.504408+08:00 host kernel: [    4.635732] rk3x-i2c feac0000.i2c: timeout, ipd: 0x00, state: 3\n",
            "2026-12-18T19:24:24.504409+08:00 host kernel: [    4.635757] mcu_dhx300plus 4-0015: mcu_ver:92\n",
            "2026-12-18T19:39:33.462461+08:00 host (onf_tool)[2019]: smbd.service: Failed to execute /usr/sbin/conf_tool: Exec format error\n",
        ),
    );
    let (_, scan) = collect(&dir.path().join("timeout_only"));
    let mcu = scan
        .rules
        .iter()
        .find(|r| r.rule.keyword.term.contains("mcu_ver"))
        .unwrap();
    assert!(!mcu.rule.keyword.major);
    assert!(mcu.rule.keyword.result.contains("读取异常"));
    let smbd = scan
        .rules
        .iter()
        .find(|r| r.rule.keyword.term.contains(r"smbd\.service"))
        .unwrap();
    assert!(smbd.rule.keyword.advice.contains("无法确认真实版本"));

    // 前一命令 i2c read CMD SATA ENABLE failed 不得误过滤正常 mcu_ver:13
    write(
        dir.path(),
        "sata_fail/kern.log",
        "DMI: UGREEN DH4300 Plus/Default\n",
    );
    write(
        dir.path(),
        "sata_fail/syslog",
        concat!(
            "2026-12-03T17:07:59.732834+08:00 host kernel: [    5.538308] mcu_dhx300plus 4-0015: i2c read CMD SATA ENABLE failed\n",
            "2026-12-03T17:07:59.732839+08:00 host kernel: [    5.538797] mcu_dhx300plus 4-0015: mcu_ver:13\n",
        ),
    );
    let (_, scan) = collect(&dir.path().join("sata_fail"));
    let mcu = scan
        .rules
        .iter()
        .find(|r| r.rule.keyword.term.contains("mcu_ver"))
        .unwrap();
    assert!(mcu.rule.keyword.major);
    assert!(mcu.rule.keyword.result.contains("当前 13"));

    // MCU 正常版本时的 smbd 附注
    write(
        dir.path(),
        "ok/kern.log",
        "DMI: UGREEN DH4300 Plus/Default\n",
    );
    write(
        dir.path(),
        "ok/syslog",
        concat!(
            "2026-12-18T19:00:00.000000+08:00 host kernel: [    3.400000] mcu_dhx300plus 4-0015: mcu_ver:15\n",
            "2026-12-18T19:39:33.462461+08:00 host (onf_tool)[2019]: smbd.service: Failed to execute /usr/sbin/conf_tool: Exec format error\n",
        ),
    );
    let (_, scan) = collect(&dir.path().join("ok"));
    let smbd = scan
        .rules
        .iter()
        .find(|r| r.rule.keyword.term.contains(r"smbd\.service"))
        .unwrap();
    assert!(smbd.rule.keyword.advice.contains("不低于当前基准 15"));

    // 缺失 MCU 日志 / 无基准机型时的 smbd 附注
    write(
        dir.path(),
        "no_mcu/kern.log",
        "DMI: UGREEN DXP4800 Plus/Default\n",
    );
    write(
        dir.path(),
        "no_mcu/syslog",
        "2026-12-18T19:39:33.462461+08:00 host (onf_tool)[2019]: smbd.service: Failed to execute /usr/sbin/conf_tool: Exec format error\n",
    );
    let (_, scan) = collect(&dir.path().join("no_mcu"));
    let smbd = scan
        .rules
        .iter()
        .find(|r| r.rule.keyword.term.contains(r"smbd\.service"))
        .unwrap();
    assert!(smbd.rule.keyword.advice.contains("未确认 MCU 版本是否过低"));
}
