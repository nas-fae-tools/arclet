package analyzer

import (
	"context"
	"database/sql"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"
)

// 复现旧版 ARM 包：EXT4 挂载不含 UUID，USB 先注册导致 ATA 口与 SCSI host
// 不再相差一；sdb 随换位、插拔被另一块盘复用，不能拿当前快照标注历史错误。
func storageContextFixture(t *testing.T) string {
	t.Helper()
	root := t.TempDir()
	for _, dir := range []string{"log", "cmd", "appLog"} {
		if err := os.MkdirAll(filepath.Join(root, dir), 0755); err != nil {
			t.Fatal(err)
		}
	}
	files := map[string]string{
		"cmd/lsblk.log": "NAME MAJ:MIN RM SIZE RO TYPE MOUNTPOINTS\n" +
			"sdb 8:16 0 3.6T 0 disk\n└─sdb2 8:18 0 3.6T 0 part\n" +
			"  └─md1 9:1 0 3.6T 0 raid1\n    └─ug_TEST_pool1-volume1 253:0 0 3.6T 0 lvm /home\n /volume1\n" +
			"    └─ug_TEST_pool2-volume1 253:1 0 3.6T 0 lvm /volume2\n" +
			"    └─ug_OTHER_pool1-volume1 253:9 0 3.6T 0 lvm /volume9\n",
		"appLog/storage_serv_ugvolume.slog": "INFO 2026-07-20 10:00:00 slot[ata1]#011disk[HDD]sdb#011sn[WW67MZNJ]\n" +
			"INFO 2026-07-20 21:30:00 slot[ata4]#011disk[HDD]sdb#011sn[WW67P23G]\n" +
			"INFO 2026-07-20 21:34:00 slot[ata2]#011disk[HDD]sdb#011sn[WW67MZNJ]\n",
		"log/kern.log": "2026-07-20T10:00:00+08:00 kernel: scsi host0: usb-storage 4-1:1.0\n" +
			"2026-07-20T10:00:01+08:00 kernel: scsi host2: ahci-dwc\n" +
			"2026-07-20T10:00:01+08:00 kernel: ata2: SATA max UDMA/133\n" +
			"2026-07-20T10:00:02+08:00 kernel: sd 2:0:0:0: [sdb] Attached SCSI disk\n" +
			"2026-07-20T10:00:03+08:00 kernel: EXT4-fs (dm-0): mounted filesystem with ordered data mode.\n" +
			"2026-07-20T12:00:00+08:00 kernel: ata2: hard resetting link\n" +
			"2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb, sector 320000008 op 0x1:(WRITE)\n" +
			"2026-07-20T12:00:02+08:00 kernel: EXT4-fs error (device dm-0): unable to read itable block\n" +
			"2026-07-20T21:30:01+08:00 kernel: I/O error, dev sdb, sector 320000009 op 0x1:(WRITE)\n" +
			"2026-07-20T21:34:01+08:00 kernel: I/O error, dev sdb, sector 320000010 op 0x1:(WRITE)\n",
	}
	// 默认 I/O 规则属于 syslog 文件分组，与真实诊断包一致。
	files["log/syslog"] = files["log/kern.log"]
	for name, body := range files {
		if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(name)), []byte(body), 0644); err != nil {
			t.Fatal(err)
		}
	}
	db, err := sql.Open("sqlite", filepath.Join(root, "storage_db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	for _, query := range []string{
		`CREATE TABLE pool (id INTEGER PRIMARY KEY, name TEXT, vg_name TEXT, members TEXT)`,
		`CREATE TABLE volume (pool_id INTEGER, name TEXT, mnt_point TEXT, lv_name TEXT, extra TEXT)`,
		`CREATE TABLE disk (id INTEGER PRIMARY KEY, serial TEXT)`,
		`INSERT INTO disk VALUES (7, 'WW67MZNJ'), (6, 'WW67P23G')`,
		`INSERT INTO pool VALUES (2, 'pool1', 'ug_TEST_pool1', '[{"disk_id":7,"dev_ext":"2"}]'), (3, 'pool2', 'ug_TEST_pool2', '[{"disk_id":6,"dev_ext":"2"}]')`,
		`INSERT INTO volume VALUES (2, 'volume1', '/volume1', 'volume1', '{"filesystem":"ext4"}'), (3, 'volume2', '/volume2', 'volume1', '{"filesystem":"ext4"}')`,
	} {
		if _, err := db.Exec(query); err != nil {
			t.Fatal(err)
		}
	}
	return root
}

func TestStorageContextARMAndLegacyExt4(t *testing.T) {
	root := storageContextFixture(t)
	dm := buildDevMap(root, []DiskRow{{Name: "sdb", DevName: "/dev/sdb", Slot: "ata2", Serial: "WW67MZNJ"}})
	cases := []struct {
		dev, line string
		want      []string
		absent    string
	}{
		{"ata2", "2026-07-20T12:00:00+08:00 kernel: ata2: hard resetting link", []string{"盘位 ata1", "SN WW67MZNJ", "内核 ata2"}, "WW67P23G"},
		{"sdb", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb, sector 1", []string{"盘位 ata1", "SN WW67MZNJ", "pool1", "/volume1"}, "pool2"},
		{"sdb", "2026-07-20T21:30:01+08:00 kernel: I/O error, dev sdb, sector 1", []string{"盘位 ata4", "SN WW67P23G", "pool2", "/volume2"}, "WW67MZNJ"},
		{"sdb", "2026-07-20T21:34:01+08:00 kernel: I/O error, dev sdb, sector 1", []string{"盘位 ata2", "SN WW67MZNJ", "pool1", "/volume1"}, "WW67P23G"},
		{"dm-0", "2026-07-20T12:00:02+08:00 kernel: EXT4-fs error (device dm-0)", []string{"pool1", "存储空间1", "/volume1", "ext4", "dm-0"}, "pool2"},
	}
	for _, tc := range cases {
		got := devGroupLabel(tc.dev, tc.line, "", "arm", 4, dm)
		for _, want := range tc.want {
			if !strings.Contains(got, want) {
				t.Errorf("%s 标签 %q 缺少 %q", tc.line, got, want)
			}
		}
		if strings.Contains(got, tc.absent) {
			t.Errorf("历史错误关联到另一块盘/卷组：%q", got)
		}
	}
	if got := dm.poolLabel("dm-9"); strings.Contains(got, "卷组 pool1") {
		t.Fatalf("不同 VG 的 lsblk 行不能关联到当前 pool1：%q", got)
	}
	if got := devGroupLabel("sdd", "kernel: I/O error, dev sdd, sector 1", "", "arm", 4, dm); strings.Contains(got, "SN ") || strings.Contains(got, "pool") {
		t.Fatalf("无证据设备不能猜填 SN 或卷组：%q", got)
	}
	if got := devKeys("kernel: I/O error, dev sdb2, sector 1"); got != "sdb" {
		t.Fatalf("SATA 分区错误不能丢失物理盘关联：%q", got)
	}
	if got := devGroupLabel("sdb", "Jul 20 12:00:01 host kernel: I/O error, dev sdb, sector 1", "", "arm", 4, dm); !strings.Contains(got, "盘位 ata1") || strings.HasPrefix(got, "采集时 ") {
		t.Fatalf("journal 应根据包内时间回查历史盘位：%q", got)
	}
}

// 分析电脑与 NAS 时区不同，且根目录盘位日志先于内核文件被发现时，
// 仍须按包内时区回查换盘、换位记录；不能依赖本机恰好使用北京时间。
func TestStorageContextUsesPackageTimezone(t *testing.T) {
	previous := time.Local
	time.Local = time.UTC
	t.Cleanup(func() { time.Local = previous })
	root := storageContextFixture(t)
	if err := os.Rename(filepath.Join(root, "appLog", "storage_serv_ugvolume.slog"), filepath.Join(root, "ugvolume.log")); err != nil {
		t.Fatal(err)
	}
	dm := buildDevMap(root, nil)
	for _, tc := range []struct{ stamp, slot, serial string }{
		{"2026-07-20T12:00:01+08:00", "ata1", "WW67MZNJ"},
		{"2026-07-20T21:30:01+08:00", "ata4", "WW67P23G"},
		{"2026-07-20T21:34:01+08:00", "ata2", "WW67MZNJ"},
	} {
		slot, serial, ok := dm.ugSlotAt("sdb", lineTsNano(tc.stamp+" kernel: I/O error, dev sdb"))
		if !ok || slot != tc.slot || serial != tc.serial {
			t.Errorf("%s 的历史定位 = %s / %s / %v，期望 %s / %s", tc.stamp, slot, serial, ok, tc.slot, tc.serial)
		}
	}
	journal := devGroupLabel("sdb", "Jul 20 21:30:01 kernel: I/O error, dev sdb", "", "arm", 4, dm)
	if !strings.Contains(journal, "SN WW67P23G") || !strings.Contains(journal, "pool2") {
		t.Errorf("journal 未使用包内时区关联历史盘位：%q", journal)
	}
}

// 真实问题的最小证据：旧 sdd 是 ATA2，新启动改为 USB host5；同名不代表同一块盘。
func TestStorageContextUSBReusesInternalDevice(t *testing.T) {
	root := t.TempDir()
	for _, dir := range []string{"log", "appLog"} {
		if err := os.MkdirAll(filepath.Join(root, dir), 0755); err != nil {
			t.Fatal(err)
		}
	}
	kern := "2025-11-20T08:32:40+08:00 kernel: scsi host3: ahci-dwc\n" +
		"2025-11-20T08:32:45+08:00 kernel: sd 3:0:0:0: [sdd] Attached SCSI disk\n" +
		"2026-08-31T21:51:20+08:00 kernel: Linux version 6.1.84\n" +
		"2026-09-01T20:59:43+08:00 kernel: scsi host5: usb-storage 8-1:1.0\n" +
		"2026-09-01T20:59:50+08:00 kernel: sd 5:0:0:0: [sdd] Attached SCSI disk\n" +
		"2026-09-12T22:00:00+08:00 kernel: scsi host0: uas\n" +
		"2026-09-12T22:00:01+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n" +
		"2026-09-13T10:00:00+08:00 kernel: scsi host5: ahci-dwc\n" +
		"2026-09-13T10:00:01+08:00 kernel: sd 5:0:0:0: [sdd] Attached SCSI disk\n" +
		"2026-09-14T10:00:00+08:00 kernel: Linux version 6.1.84\n" +
		"2026-09-14T10:00:01+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n"
	ug := "INFO 2025-11-20 08:32:51 slot[ata2]#011disk[HDD]sdd#011sn[OLD-SN]\n" +
		"INFO 2026-09-13 10:00:02 slot[ata1]#011disk[HDD]sdd#011sn[NEW-SN]\n"
	for name, body := range map[string]string{"log/kern.log": kern, "appLog/storage_serv_ugvolume.slog": ug} {
		if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(name)), []byte(body), 0644); err != nil {
			t.Fatal(err)
		}
	}
	dm := buildDevMap(root, []DiskRow{{DevName: "/dev/sda", Slot: "ata2", Serial: "SNAPSHOT-SN"}})
	dm.poolBySerial = map[string][]string{"OLD-SN": {"pool1"}, "SNAPSHOT-SN": {"pool1"}}
	for _, tc := range []struct{ dev, stamp, want string }{
		{"sdd", "2025-11-20T09:00:00+08:00", "盘位 ata2（sdd，SN OLD-SN）"},
		{"sdd", "2026-09-02T02:22:56+08:00", "外接 USB 存储（sdd）"},
		{"sda", "2026-09-12T22:00:10+08:00", "外接 USB 存储（sda）"},
		{"sdd", "2026-09-13T10:00:03+08:00", "盘位 ata1（sdd，SN NEW-SN）"},
	} {
		line := tc.stamp + " kernel: I/O error, dev " + tc.dev + ", sector 1"
		if got := devIdentityLabel(tc.dev, line, "", "arm", 4, dm); got != tc.want {
			t.Errorf("%s = %q，期望 %q", line, got, tc.want)
		}
		if strings.HasPrefix(tc.want, "外接") {
			ts := dm.eventNano(line)
			if slot, sn, ok := dm.ugSlotAt(tc.dev, ts); ok || slot != "" || sn != "" {
				t.Errorf("USB 不应继承内部槽位：%s / %s / %v", slot, sn, ok)
			}
			if sn := dm.serialAt(tc.dev, ts); sn != "" {
				t.Errorf("USB 不应继承旧 SN：%s", sn)
			}
			if pool := dm.diskPoolLabel(tc.dev, ts); pool != "" {
				t.Errorf("USB 不应继承旧池关联：%s", pool)
			}
		}
	}
	// USB 转回 SATA 但新 UGOS 记录尚未到达时，不能复活 USB 复用前的旧 SN。
	if slot, sn, ok := dm.ugSlotAt("sdd", lineTsNano("2026-09-13T10:00:01.500+08:00")); ok || slot != "" || sn != "" {
		t.Errorf("重新绑定空窗误继承旧内部盘：%s / %s / %v", slot, sn, ok)
	}
	// USB 判定不依赖槽位表，也覆盖只有 host 的合成 token。
	bare := buildDevMap(root, nil)
	bare.ugSlot = nil
	for _, dev := range []string{"sda", "sdh0"} {
		line := "2026-09-12T22:00:10+08:00 kernel: sd 0:0:0:0: FAILED Result"
		if got := devIdentityLabel(dev, line, "", "arm", 4, bare); got != "外接 USB 存储（sda）" {
			t.Errorf("缺少槽位表的 USB host0 = %s", got)
		}
	}
	if bare.usbDevAt("sdd", 0) {
		t.Fatal("无时间戳不能拿最新身份猜历史 USB")
	}
	// 有 host 的故障同样使用 USB 证据；无时间戳不沿用上一次启动的 USB 注册。
	line := "2026-09-02T02:22:56+08:00 kernel: sd 5:0:0:0: [sdd] FAILED Result"
	if got := devIdentityLabel("sdd", line, "", "arm", 4, dm); got != "外接 USB 存储（sdd）" {
		t.Errorf("带 host 的 USB 故障误识别：%s", got)
	}
	if dm.usbDevAt("sda", lineTsNano("2026-09-14T10:00:02+08:00")) || dm.usbDevAt("sda", 0) {
		t.Fatal("新启动不能沿用旧 USB host 类型")
	}
}

// 同一池有多个 LV 时，文件系统错误只展示对应 LV；物理盘 I/O 错误则列出
// 该盘所在池的全部卷，不能把第二个 LV 覆盖到第一个 dm 设备上。
func TestStorageContextMultipleVolumes(t *testing.T) {
	root := storageContextFixture(t)
	db, err := sql.Open("sqlite", filepath.Join(root, "storage_db"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO volume VALUES (2, 'volume3', '/volume3', 'volume2', '{"filesystem":"btrfs"}')`); err != nil {
		t.Fatal(err)
	}
	db.Close()
	dm := buildDevMap(root, nil)
	got := dm.poolLabel("dm-0")
	if !strings.Contains(got, "/volume1") || strings.Contains(got, "/volume3") || strings.Contains(got, "btrfs") {
		t.Fatalf("dm-0 必须对应其具体 LV：%q", got)
	}
	got = devGroupLabel("sdb", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb, sector 1", "", "arm", 4, dm)
	for _, want := range []string{"/volume1", "/volume3"} {
		if !strings.Contains(got, want) {
			t.Fatalf("同池多卷信息被覆盖：%q", got)
		}
	}
}

// x86 多端口 AHCI 的 host 注册集中在 ATA 描述之前；重启后 host 编号改变，
// 同一 ATA 口要使用该次开机的对应关系，不能只记最后一个 host 或按全包多数票。
func TestStorageContextSATAHostTimeline(t *testing.T) {
	root := t.TempDir()
	logDir := filepath.Join(root, "log")
	if err := os.MkdirAll(logDir, 0755); err != nil {
		t.Fatal(err)
	}
	kern := "2026-07-20T10:00:00+08:00 kernel: scsi host2: ahci\n" +
		"2026-07-20T10:00:00+08:00 kernel: scsi host3: ahci\n" +
		"2026-07-20T10:00:01+08:00 kernel: ata1: SATA max UDMA/133\n" +
		"2026-07-20T10:00:01+08:00 kernel: ata2: SATA max UDMA/133\n" +
		"2026-07-20T10:00:02+08:00 kernel: sd 2:0:0:0: [sdb] Attached SCSI disk\n" +
		"2026-07-20T10:00:02+08:00 kernel: sd 3:0:0:0: [sdc] Attached SCSI disk\n" +
		"2026-07-20T20:00:00+08:00 kernel: scsi host0: ahci\n" +
		"2026-07-20T20:00:01+08:00 kernel: ata1: SATA max UDMA/133\n" +
		"2026-07-20T20:00:02+08:00 kernel: sd 0:0:0:0: [sdd] Attached SCSI disk\n" +
		"2026-07-20T20:00:03+08:00 kernel: sd 3:0:0:0: [sde] Attached SCSI disk\n"
	if err := os.WriteFile(filepath.Join(logDir, "kern.log"), []byte(kern), 0644); err != nil {
		t.Fatal(err)
	}
	dm := buildDevMap(root, nil)
	before := lineTsNano("2026-07-20T12:00:00+08:00 kernel: ata1: hard resetting link")
	after := lineTsNano("2026-07-20T21:00:00+08:00 kernel: ata1: hard resetting link")
	if dm.sataDevAt(1, before) != "sdb" || dm.sataDevAt(2, before) != "sdc" || dm.sataDevAt(1, after) != "sdd" || dm.sdDevAt(3, after) != "sde" {
		t.Fatalf("ATA/host 历史关系错误：%v / %v", dm.ataHosts, dm.sdHistory)
	}
}

// 标签保持简洁；同 SN 换位、同设备名换盘必须分别显示，不能再用箭头合并。
func TestCompactStorageContext(t *testing.T) {
	root := storageContextFixture(t)
	dm := buildDevMap(root, nil)
	first := "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb, sector 1"
	last := "2026-07-20T21:34:01+08:00 kernel: I/O error, dev sdb, sector 2"
	for _, tc := range []struct{ dev, first, last, want string }{
		{"sdb", first, "", "pool1 /volume1 ATA1 EXT4"},
		{"ata2", first, "", "pool1 /volume1 ATA1 EXT4"},
		{"dm-0", first, "", "pool1 /volume1 EXT4"},
		{"sdb", last, "", "pool1 /volume1 ATA2 EXT4"},
		{"sdd", first, "", "sdd"},
	} {
		if got := compactDevGroupLabel(tc.dev, tc.first, tc.last, "arm", 4, dm, labelStyleDefault); got != tc.want {
			t.Errorf("精简标签 = %q，期望 %q", got, tc.want)
		}
	}
	mk := func(dev, line string) *MatchGroup {
		return &MatchGroup{Dev: dev, Date: "2026-07-20", First: Match{Line: line}, Last: Match{Line: line}, Count: 2}
	}
	groups := []*MatchGroup{mk("sdb", first), mk("ata2", first), mk("sdb", last), mk("sdb", "2026-07-20T21:30:01+08:00 kernel: I/O error, dev sdb, sector 3")}
	clusters := clusterGroups(groups, dm)
	if len(clusters) != 3 || len(clusters[0]) != 2 || len(clusters[1]) != 1 || len(clusters[2]) != 1 {
		t.Fatalf("同 SN 换位、sdb 被另一块盘复用都要分开：%v", clusters)
	}
}

func TestStorageContextReport(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := storageContextFixture(t)
	if err := os.WriteFile(filepath.Join(root, "sysinfo.json"), []byte(`{"disk":{"devices":[{"disk_info":{"name":"sdb","dev_name":"/dev/sdb","slot":"ata2","serial":"WW67MZNJ","model":"ST4000VN006"}}]}}`), 0644); err != nil {
		t.Fatal(err)
	}
	result, err := Analyze(context.Background(), Options{Target: root})
	if err != nil {
		t.Fatal(err)
	}
	body, err := os.ReadFile(result.ReportPath)
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"SN WW67MZNJ", "pool1 /volume1 EXT4", "pool1 /volume1 ATA1 EXT4", "pool1 /volume1 ATA2 EXT4", "pool2 /volume2 ATA4 EXT4"} {
		if !strings.Contains(string(body), want) {
			t.Errorf("报告缺少 %q", want)
		}
	}
	if strings.Contains(string(body), "ATA1→ATA2") {
		t.Fatal("报告仍把换位错误合并成箭头标签")
	}
	// v2.3.84：SN 按规则样式展示（I/O 错误与文件系统错误需要），卷组/挂载点等详细
	// 措辞与首次/末次并列仍只能出现在悬停信息里。
	for _, match := range regexp.MustCompile(`<span title="[^"]*" style="background:#fef3c7[^>]*>([^<]*)</span>`).FindAllStringSubmatch(string(body), -1) {
		for _, verbose := range []string{"卷组", "挂载点", "首次", "末次"} {
			if strings.Contains(match[1], verbose) {
				t.Fatalf("主标签仍展示冗余信息：%q", match[1])
			}
		}
	}
}

// v2.3.84（用户定规则，2026-10-10）：主标签按规则样式展示字段。
// SATA 链路/连接类只给盘位、块设备、SN；I/O 与文件系统错误给卷组、挂载点、
// 盘位、文件系统再加 SN；默认样式保持原有精简标签不变。
func TestCompactStorageLabelStyles(t *testing.T) {
	root := storageContextFixture(t)
	dm := buildDevMap(root, nil)
	first := "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb, sector 1"
	for _, tc := range []struct{ dev, style, want string }{
		{"sdb", labelStyleDefault, "pool1 /volume1 ATA1 EXT4"},
		{"sdb", labelStylePool, "pool1 /volume1 ATA1 EXT4 SN WW67MZNJ"},
		{"sdb", labelStyleSATA, "ATA1 sdb SN WW67MZNJ"},
		{"ata2", labelStyleSATA, "ATA1 sdb SN WW67MZNJ"},
		{"dm-0", labelStylePool, "pool1 /volume1 EXT4"},
		{"sdd", labelStyleDefault, "sdd"},
		{"sdd", labelStyleSATA, "sdd"},
		{"sdd", labelStylePool, "sdd"},
	} {
		if got := compactDevGroupLabel(tc.dev, first, "", "arm", 4, dm, tc.style); got != tc.want {
			t.Errorf("样式 %q 的 %s 标签 = %q，期望 %q", tc.style, tc.dev, got, tc.want)
		}
	}
}

// NVMe 命中无论哪种样式都要带 PCI 稳定锚与 SN（用户提报：报告里看不到 NVMe 的 PCI 和 SN）。
func TestCompactStorageLabelNvmePCIAndSN(t *testing.T) {
	ts := func(s string) int64 { return lineTsNano(s) }
	line := "2026-07-20T12:00:01+08:00 kernel: nvme nvme2: I/O 6 QID 0 timeout, reset controller"
	dm := &devMap{
		ugSlot: map[string][]ugSlotEvent{
			"nvme2": {{ts: ts("2026-07-20T10:00:00+08:00"), slot: "nvme2", sn: "A0059T"}},
		},
		nvmePci: map[int][]nvmePciEvent{
			2: {{ts: ts("2026-07-20T10:00:00+08:00"), pci: "0000:05:00.0"}},
		},
	}
	if got := devGroupLabel("nvme2", line, "", "x86", 4, dm); got != "盘位 nvme2（PCI 05:00.0，SN A0059T）" {
		t.Fatalf("NVMe 详细标签 = %q，测试前提不成立", got)
	}
	for _, style := range []string{labelStyleDefault, labelStylePool, labelStyleSATA} {
		if got := compactDevGroupLabel("nvme2", line, "", "x86", 4, dm, style); got != "NVME2 PCI 05:00.0 SN A0059T" {
			t.Errorf("样式 %q 的 NVMe 标签 = %q，期望 NVME2 PCI 05:00.0 SN A0059T", style, got)
		}
	}
	// 只拿到 PCI 链兜底（无法换算 UGOS 槽位，详细标签为「M.2（PCI …）」）时，
	// 设备名与 PCI 都要保留，不能只剩一个裸设备名。
	bare := &devMap{
		slotByDev: map[string]string{"nvme0n1": "nvme1"},
		nvmePci: map[int][]nvmePciEvent{
			2: {{ts: ts("2026-07-20T10:00:00+08:00"), pci: "0000:57:00.0"}},
		},
	}
	if got := devGroupLabel("nvme2", line, "", "x86", 4, bare); got != "M.2（PCI 57:00.0）" {
		t.Fatalf("PCI 兜底详细标签 = %q，测试前提不成立", got)
	}
	if got := compactDevGroupLabel("nvme2", line, "", "x86", 4, bare, labelStyleDefault); got != "nvme2 PCI 57:00.0" {
		t.Errorf("PCI 兜底标签 = %q，期望 nvme2 PCI 57:00.0", got)
	}
}

// v1.0.8（用户提报）：详细标签的盘位前缀大小写不固定——sysinfo 映射给 "盘位 ata5（…）"，
// 启发式给 "盘位 ATA2（…）"。提取正则少了大小写标志就会漏掉块设备与 SN，
// 主标签只剩一个盘位（"系统无法与硬盘通讯"分类实测只显示 ATA2，块设备 sdi 丢失）。
func TestCompactStorageLabelUppercaseBayPrefix(t *testing.T) {
	for _, label := range []string{"盘位 ATA4（sdb，SN WW67MZNU）", "盘位 ata4（sdb，SN WW67MZNU）"} {
		if id := chipIdentityOf(label); id.block != "sdb" || id.sn != "WW67MZNU" {
			t.Fatalf("%s 的块设备/SN 未提取：%+v", label, id)
		}
	}
	line := "2026-07-18T10:04:01.785153+08:00 litleguapi kernel: [128356.520455] sd 2:0:0:0: [sdb] Read Capacity(16) failed: Result: hostbyte=DID_BAD_TARGET driverbyte=DRIVER_OK"
	dm := &devMap{arch: "x86", bayCount: 4}
	if got := devGroupLabel("sdb", line, "", "x86", 4, dm); got != "盘位 ATA3（sdb）" {
		t.Fatalf("详细标签 = %q，测试前提不成立", got)
	}
	// x86 按 host+1 换算：host2 → ATA3；块设备必须跟着进主标签。
	if got := compactDevGroupLabel("sdb", line, "", "x86", 4, dm, labelStyleSATA); got != "ATA3 sdb" {
		t.Errorf("大写盘位前缀的主标签 = %q，期望 ATA3 sdb", got)
	}
}

// v2.3.85（用户提报 DXP6800 Ultra 六盘位机型）：行内带 host 直证的外接盘，
// 详细标签已判为「外接 USB 存储（sdg）」，主标签必须保留这个结论，
// 不能精简成裸设备名 "sdg"。
func TestCompactStorageLabelExternalUSBWithHost(t *testing.T) {
	line := "2026-09-30T23:16:16.749915+08:00 Chengxiao-Nas kernel: [15100.662471] sd 6:0:0:0: [sdg] tag#0 FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK cmd_age=0s"
	// 六盘位：host 6 起为外接；dm 里没有 sdg 的槽位记录。
	dm := &devMap{arch: "x86", bayCount: 6}
	if got := devGroupLabel("sdg", line, "", "x86", 6, dm); got != "外接 USB 存储（sdg）" {
		t.Fatalf("详细标签 = %q，测试前提不成立", got)
	}
	for _, style := range []string{labelStyleDefault, labelStyleSATA, labelStylePool} {
		if got := compactDevGroupLabel("sdg", line, "", "x86", 6, dm, style); got != "外接 USB 存储（sdg）" {
			t.Errorf("样式 %q 的外接标签 = %q，期望 外接 USB 存储（sdg）", style, got)
		}
	}
	// 合成 host token（sdh6）取不到设备名，仍要保留「外接 USB 存储」而不是退化成空标签。
	if got := devGroupLabel("sdh6", line, "", "x86", 6, dm); got != "外接 USB 存储" {
		t.Fatalf("无设备名的详细标签 = %q，测试前提不成立", got)
	}
	if got := compactDevGroupLabel("sdh6", line, "", "x86", 6, dm, labelStyleSATA); got != "外接 USB 存储" {
		t.Errorf("无设备名的外接标签 = %q，期望 外接 USB 存储", got)
	}
}

// 换过盘时首次/末次 SN 都要保留，不能只显示一个。
func TestCompactStorageLabelKeepsBothSerials(t *testing.T) {
	ts := func(s string) int64 { return lineTsNano(s) }
	dm := &devMap{ugSlot: map[string][]ugSlotEvent{
		"sdb": {
			{ts: ts("2026-07-20T10:00:00+08:00"), slot: "ata1", sn: "OLD111"},
			{ts: ts("2026-07-20T20:00:00+08:00"), slot: "ata1", sn: "NEW222"},
		},
	}}
	first := "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb, sector 1"
	last := "2026-07-20T21:00:01+08:00 kernel: I/O error, dev sdb, sector 2"
	// 主标签只按首次定位，末次在悬停信息里；主标签不能把两个 SN 混成一个。
	if got := compactDevGroupLabel("sdb", first, last, "x86", 4, dm, labelStyleSATA); got != "ATA1 sdb SN OLD111" {
		t.Errorf("换盘后主标签 = %q，期望 ATA1 sdb SN OLD111", got)
	}
	detail := devGroupLabel("sdb", first, last, "x86", 4, dm)
	if !strings.Contains(detail, "SN OLD111") || !strings.Contains(detail, "SN NEW222") {
		t.Fatalf("悬停信息丢了换盘证据：%q", detail)
	}
}
