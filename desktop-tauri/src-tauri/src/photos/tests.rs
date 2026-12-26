use super::*;
use flate2::{Compression, write::GzEncoder};
use std::{
    fs,
    io::{Read, Write},
};
static RUN: AtomicBool = AtomicBool::new(false);
fn rpc(id: &str, dev: &str, src: &str, dst: &str, action: &str, t: u32) -> String {
    let q = json!({"device_id":dev,"uuid":format!("b{t}"),"backup_root_path":"/nas","file_infos":[{"path":src,"name":leaf(src)}]});
    let v = json!({"installation_id":"one","is_backed_up":true,"records":[{"picture_id":"1234567890123456789","picture_path":dst,"path":src}]});
    let prefix = format!("2026-01-02 00:00:{t:02} [request_id={id}] [{action}]");
    format!("{prefix}Request: {q}\n{prefix}Response: success,{v}\n")
}
fn source(dir: &Path, name: &str, body: &str, phone: bool) -> Input {
    let path = dir.join(name);
    fs::write(&path, body).unwrap();
    Input::new(path, phone, None).unwrap()
}
#[test]
fn reused_request_ids_and_ambiguous_replies() {
    let dir = tempfile::tempdir().unwrap();
    let a = rpc("1", "A", "/a", "/nas/a", "Diff", 1);
    let b = rpc("1", "B", "/b", "/nas/b", "Diff", 2);
    let file = source(dir.path(), "photo_serv.slog", &format!("{a}{b}"), false);
    let audit = input::load(&[file], &RUN).unwrap();
    assert_eq!(audit.devices["A"][0].dst, "/nas/a");
    assert_eq!(audit.devices["B"][0].dst, "/nas/b");
    let interleaved = format!(
        "{}\n{}\n{}\n{}",
        a.lines().next().unwrap(),
        b.lines().next().unwrap(),
        a.lines().last().unwrap().replace("00:00:01", "00:00:03"),
        b.lines().last().unwrap().replace("00:00:02", "00:00:04")
    );
    let file = source(dir.path(), "photo_serv.slog", &interleaved, false);
    let audit = input::load(&[file], &RUN).unwrap();
    assert!(audit.devices.values().flatten().all(|e| e.dst.is_empty()));
    assert!(!audit.warnings.is_empty());
}
#[test]
fn rotations_outcomes_checks_and_workbook() {
    let dir = tempfile::tempdir().unwrap();
    let mut body = rpc("1", "A", "/DCIM/=1+1.jpg", "/other/f.jpg", "Diff", 1);
    body += &rpc("2", "A", "/DCIM/=1+1.jpg", "/nas/f.jpg", "BackupUpload", 2);
    body += &rpc("3", "A", "/DCIM/two.jpg", "/nas2/same.jpg", "Diff", 3);
    body += &rpc("4", "A", "/DCIM/three.jpg", "/nas/three.jpg", "Diff", 4);
    let failure = rpc("5", "A", "/DCIM/three.jpg", "", "BackupUpload", 5);
    body += failure.split_once("success,").unwrap().0;
    body += "failed\n";
    body += r#"2026-01-03 00:00:00 Operation:"REMOVE" FilePath:"/nas/f.jpg"
2026-01-03 00:01:00 [request_id=1] [FileCheck]Response: success,{"exist_picture_ids":[12345,67890,11
2026-01-03 00:02:00 [request_id=2] [UpdateBackupConfig]Response: success,{"device_id":"A","device_name":"手机","backup_config":{"backup_root_path":"/nas"}}
"#;
    let path = dir.path().join("sample.zip");
    let mut z = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    let mut gz = GzEncoder::new(vec![], Compression::fast());
    gz.write_all(body.as_bytes()).unwrap();
    for (suffix, data) in [(".gz", gz.finish().unwrap()), ("", body.into_bytes())] {
        z.start_file(
            format!("a/photo_serv.slog.2{suffix}"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        z.write_all(&data).unwrap();
    }
    drop(z.finish().unwrap());
    let inputs = [Input::new(path, false, None).unwrap()];
    let a = input::load(&inputs, &RUN).unwrap();
    assert_eq!(a.files.len(), 1);
    assert_eq!(a.checks.len(), 2);
    let r = a.report(Filter::default(), &RUN).unwrap();
    assert_eq!(r.counts, [3, 1, 1, 1, 3, 1, 3, 1]);
    assert_eq!(r.rows[0].status, "补传失败");
    assert_eq!(r.rows[2].status, "上传后移除");
    assert!(
        input::read_line(&inputs, &a.files, &json!({"file":0,"line":2}), &RUN)
            .unwrap()
            .contains("Diff]Response")
    );
    let path = dir.path().join("book.xlsx");
    excel::export(&a, &r, &path, &RUN).unwrap();
    assert!(excel::export(&a, &r, &path, &RUN).is_err());
    let mut workbook = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    let mut found = false;
    for id in 1..=13 {
        let mut text = String::new();
        workbook
            .by_name(&format!("xl/worksheets/sheet{id}.xml"))
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert!(!text.contains("<f>"));
        assert!(text.contains(r#"state="frozen""#));
        assert!(text.contains("<cols>"));
        if text.contains("=1+1.jpg") {
            assert!(text.contains("<autoFilter "));
            assert!(text.contains(r#"width="52."#));
        }
        found |= text.contains("=1+1.jpg") && text.contains("1234567890123456789");
    }
    assert!(found);
    let cancelled = AtomicBool::new(true);
    let output = dir.path().join("cancel.xlsx");
    assert!(excel::export(&a, &r, &output, &cancelled).is_err());
    assert!(!output.exists());
}
#[test]
fn mobile_joins_only_with_evidence_and_rejects_other_installations() {
    let dir = tempfile::tempdir().unwrap();
    let nas = source(
        dir.path(),
        "photo_serv.slog",
        &rpc("1", "A", "/DCIM/a.jpg", "/nas/a.jpg", "BackupUpload", 1),
        false,
    );
    let ios = source(
        dir.path(),
        "20260102-1.log",
        r#"2026-01-02 00:00:00 [AlbumBackup] Item=a.jpg(b1) assetInfo：Id=asset1，
2026-01-02 00:00:03 [AlbumBackup] Item=a.jpg(b1) -> .completed(bySuccess)"#,
        true,
    );
    let a = input::load(&[nas.clone(), ios], &RUN).unwrap();
    let r = a.report(Filter::default(), &RUN).unwrap();
    assert_eq!(r.rows.len(), 1);
    assert_eq!(r.rows[0].events.len(), 2);
    let phone_body = r#"2026-01-02 00:00:01 [backup_v2] 上传结果 Item=a.jpg(b9) Generation=1 Result={"installation_id":"one","records":[{"path":"/DCIM/a.jpg","picture_path":"/nas/a.jpg"}]}"#;
    let phone = source(dir.path(), "phone.xlog.log", phone_body, true);
    let a = input::load(&[nas.clone(), phone], &RUN).unwrap();
    assert_eq!(a.devices.len(), 2);
    let mismatch = source(
        dir.path(),
        "day.txt",
        &phone_body.replace("one", "two"),
        true,
    );
    assert!(
        input::load(&[nas, mismatch], &RUN)
            .err()
            .unwrap()
            .contains("安装标识")
    );
}
#[test]
fn legacy_nas_and_truncated_filecheck_only() {
    let d = tempfile::tempdir().unwrap();
    let old = source(
        d.path(),
        "syncbackup_serv.slog",
        r#"2026-01-02 00:00:01 /photo v2 check photo req: PhoneBackupPath:/nas IsDefaultBackupPath:true PhoneName:phone PhoneVersion:V PhoneId:abc PicName:a.jpg PicKind:0 PicMd5:ff PicRealPath:/a.jpg PicModTime:1 PicSize:1234
2026-01-02 00:00:02 /photo upload photo: /nas/a.jpg, md5: ff success"#,
        false,
    );
    let a = input::load(&[old], &RUN).unwrap();
    assert_eq!(a.report(Filter::default(), &RUN).unwrap().counts[1], 1);
    let check = source(
        d.path(),
        "photo_serv.slog",
        r#"2026-02-02 01:01:01 [request_id=1] [FileCheck]Response: success,{"exist_picture_ids":[12345,67890,11"#,
        false,
    );
    let a = input::load(&[check], &RUN).unwrap();
    assert_eq!(a.checks.len(), 2);
    assert!(a.report(Filter::default(), &RUN).unwrap().rows.is_empty());
}

#[test]
fn filtered_pages_and_evidence_revalidate_sources() {
    let dir = tempfile::tempdir().unwrap();
    let mut logs = String::from("2026-01-02 00:00:00 [request_id=x] [Diff]Request: []\n");
    for i in 0..65 {
        logs += &rpc(
            &i.to_string(),
            "A",
            &format!("/DCIM/{i}.jpg"),
            &format!("/nas/DCIM/{i}.jpg"),
            "Diff",
            1,
        );
    }
    let file = source(dir.path(), "photo_serv.slog", &logs, false);
    let inputs = [Input::new(dir.path().to_owned(), false, None).unwrap()];
    let audit = input::load(&inputs, &RUN).unwrap();
    let mut report = audit.report(Filter::default(), &RUN).unwrap();
    assert_eq!(report.counts, [65, 0, 65, 0, 0, 0, 65, 0]);
    assert_eq!(
        report.page(&json!({"offset":60}), &RUN).unwrap()["rows"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    let query = json!({"query":"DCIM/", "tab":6});
    assert_eq!(report.page(&query, &RUN).unwrap()["total"], 65);
    let tail = report
        .page(&json!({"query":"dcim/", "tab":6,"offset":60}), &RUN)
        .unwrap();
    assert_eq!(tail["rows"].as_array().unwrap().len(), 5);
    assert_eq!(
        report
            .page(&json!({"query":"dcim/", "tab":1}), &RUN)
            .unwrap()["total"],
        0
    );
    assert_eq!(
        report.page(&json!({"query":"/DCIM/1.jpg"}), &RUN).unwrap()["total"],
        1
    );
    assert!(report.page(&query, &AtomicBool::new(true)).is_err());
    let scope = serde_json::from_value(
        json!({"start":"2026-01-02","end":"2026-01-02","keyword":"/DCIM/1.jpg","target":"/other"}),
    )
    .unwrap();
    assert_eq!(audit.report(scope, &RUN).unwrap().counts[5], 1);
    let invalid = serde_json::from_value(json!({"start":"2026-02-30"})).unwrap();
    assert!(audit.report(invalid, &RUN).is_err());
    fs::write(file.path, "new").unwrap();
    assert!(input::read_line(&inputs, &audit.files, &json!({"file":0,"line":1}), &RUN).is_err());
    assert!(input::load(&inputs, &AtomicBool::new(true)).is_err());
}

#[test]
fn harmony_multiline_and_live_photo() {
    let dir = tempfile::tempdir().unwrap();
    let nas = source(
        dir.path(),
        "photo_serv.slog",
        r#"2026-01-02 00:00:01 [request_id=1] [BackupUpload]Request: {"DeviceID":"A","UUID":"b1","Folder":"/nas","MetaData":"[{\"name\":\"a.jpg\",\"path\":\"/DCIM/a.jpg\"},{\"name\":\"a.mov\"}]"}
2026-01-02 00:00:02 [request_id=1] uploadWithBody path: lpMovPath:"/nas/a.mov"
2026-01-02 00:00:03 [request_id=1] [BackupUpload]Response: success,{"records":[{"picture_path":"/nas/a.jpg"}]}
"#,
        false,
    );
    let phone = source(
        dir.path(),
        "backup.xlog.log",
        r#"[2026-01-02 00:00:01] /photo/backup/diff body={
  "uuid": "b1",
  "device_id": "A",
  "path": "/DCIM/a.jpg"
}
[2026-01-02 00:00:04] [backup_v2] 上传结果 Item=a.jpg(b1) Generation=1 Result={"records":[{"path":"/old.jpg","picture_path":"/nas/a.jpg"}]}"#,
        true,
    );
    let a = input::load(&[nas, phone], &RUN).unwrap();
    let report = a.report(Filter::default(), &RUN).unwrap();
    assert_eq!(report.rows.len(), 1);
    assert_eq!(report.rows[0].kind, "动态照片");
    assert_eq!(report.rows[0].video, "/nas/a.mov");
    assert!(report.rows[0].flags.is_empty());
}

#[test]
fn export_name_uses_local_second_and_safe_optional_model() {
    let now = time::macros::datetime!(2026-12-25 20:45:30 +08:00);
    let mut names = excel::ExportNames::default();
    assert_eq!(
        names.next(Some(r#" iPhone /Air*?:. "#), now),
        "相册备份核对_iPhone Air_20261225_204530.xlsx"
    );
    assert_eq!(names.next(None, now), "相册备份核对_20261225_204530.xlsx");
    assert_eq!(
        names.next(Some("iPhone Air"), now),
        "相册备份核对_iPhone Air_20261225_204530_2.xlsx"
    );
    assert_eq!(
        names.next(None, now + time::Duration::SECOND),
        "相册备份核对_20261225_204531.xlsx"
    );
}

#[test]
fn switching_cases_checks_sources_and_preserves_filters_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::start(dir.path(), |_| {}).unwrap();
    let a = source(
        dir.path(),
        "photo_serv.slog",
        &rpc("1", "A", "/a", "/nas/a", "Diff", 1),
        false,
    );
    let b = source(
        dir.path(),
        "photo_serv.slog.1",
        &rpc("2", "B", "/b", "/nas/b", "Diff", 2),
        false,
    );
    let load = |key, input: &Input| {
        engine
            .photo_request(
                "photos_load",
                json!({"case":key,"ids":[]}),
                Some(input.path.clone()),
            )
            .unwrap()
    };
    let resume = |key| engine.photo_request("photos_resume", json!({"case":key}), None);
    load("a", &a);
    engine
        .photo_request(
            "photos_filter",
            json!({"case":"a","filter":{"expected":5}}),
            None,
        )
        .unwrap();
    load("b", &b);
    assert!(
        engine
            .photo_request("photos_page", json!({"case":"a"}), None)
            .is_err()
    );
    assert_eq!(resume("a").unwrap()["filter"]["expected"], 5);
    assert!(
        engine
            .photo_request(
                "photos_load",
                json!({"case":"a", "ids":[], "keep_phone":false, "phone":true}),
                Some(b.path.clone())
            )
            .is_err()
    );
    assert_eq!(resume("a").unwrap()["label"], "A");
    assert!(engine.photo_phone_directory("a").is_err());
    let phone = source(
        dir.path(),
        "mobile.log",
        r#"[2026-01-02 00:00:04] [backup_v2] 上传结果 Item=a.jpg(b1) Generation=1 Result={"records":[{"path":"/a.jpg","picture_path":"/nas/a.jpg"}]}"#,
        true,
    );
    engine
        .photo_request(
            "photos_load",
            json!({"case":"a", "ids":[], "keep_phone":false, "phone":true}),
            Some(phone.path.clone()),
        )
        .unwrap();
    assert_eq!(engine.photo_phone_directory("a").unwrap(), dir.path());
    fs::rename(&phone.path, dir.path().join("moved.log")).unwrap();
    assert!(engine.photo_phone_directory("a").is_err());
    fs::write(
        &b.path,
        rpc("3", "B", "/new.jpg", "/nas/new.jpg", "Diff", 3),
    )
    .unwrap();
    assert!(resume("b").unwrap_err().contains("变化"));
    assert_eq!(resume("a").unwrap()["filter"]["expected"], 5);
    engine
        .photo_request("photos_close", json!({"case":"a"}), None)
        .unwrap();
    assert!(resume("a").is_err());
    engine.shutdown();
}
