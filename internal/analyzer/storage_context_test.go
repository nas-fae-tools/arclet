package analyzer

import (
	"context"
	"database/sql"
	"fmt"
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
		"appLog/storage_serv_ugvolume.slog": "INFO 2026-07-20 10:00:01 slot[ata1]#011disk[HDD]sdb#011sn[WW67MZNJ]\n" +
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

// 合成证据覆盖同名 SATA 重枚举空窗、延迟映射及轮转首条普通错误。
func TestStorageIdentityLifecycleRegression(t *testing.T) {
	root := t.TempDir()
	kern := "2026-07-20T10:00:00+08:00 kernel: scsi host0: ahci-dwc\n" +
		"2026-07-20T10:00:02+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n" +
		"2026-07-20T20:00:00+08:00 kernel: scsi host0: ahci-dwc\n" +
		"2026-07-20T20:00:02+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n"
	ug := "INFO 2026-07-20 10:00:01 slot[ata2]#011disk[HDD]sda#011sn[SYNTH-OLD]\n" +
		"INFO 2026-07-20 20:01:02 slot[ata4]#011disk[HDD]sda#011sn[SYNTH-NEW]\n"
	for name, body := range map[string]string{"kern.log": kern, "ugvolume.log": ug,
		"kern.log.1": "2026-07-20T12:00:00+08:00 kernel: sd 0:0:0:0: [sda] FAILED Result\n"} {
		if err := os.WriteFile(filepath.Join(root, name), []byte(body), 0644); err != nil {
			t.Fatal(err)
		}
	}
	dm := buildDevMap(root, []DiskRow{{DevName: "/dev/sda", Slot: "ata4", Serial: "SYNTH-CURRENT"}})
	dm.poolBySerial = map[string][]string{"SYNTH-OLD": {"pool1"}}
	for _, stamp := range []string{"2026-07-20T20:00:01+08:00", "2026-07-20T20:00:03+08:00", "2026-07-20T20:01:01+08:00"} {
		ts := lineTsNano(stamp)
		if slot, sn, ok := dm.ugSlotAt("sda", ts); ok || slot != "" || sn != "" {
			t.Errorf("新注册/重枚举空窗继承旧盘：%s: %s/%s/%v", stamp, slot, sn, ok)
		}
		if sn := dm.serialAt("sda", ts); sn != "" || dm.diskPoolLabel("sda", ts) != "" || dm.blockDevAt("bayata2", ts) != "" {
			t.Errorf("空窗倒填身份/池/盘位反查：%s SN=%s", stamp, sn)
		}
	}
	for _, tc := range []struct{ stamp, want string }{
		{"2026-07-20T12:00:01+08:00", "SYNTH-OLD"},
		{"2026-07-20T20:01:03+08:00", "SYNTH-NEW"},
	} {
		if sn := dm.serialAt("sda", lineTsNano(tc.stamp)); sn != tc.want {
			t.Errorf("普通错误不是生命周期，延迟映射也不应被秒窗口拒绝：%s=%s", tc.stamp, sn)
		}
	}
}

// 四种实机拓扑参数化，设备名刻意不按 host 排列，SN 均为合成值。
func TestStorageIdentityRealHostTopologies(t *testing.T) {
	for _, tc := range []struct {
		model, arch  string
		bays         int
		hosts, slots []int
	}{
		{"ARM4300", "arm", 4, []int{0}, []int{2}},
		{"DXP8800", "x86", 8, []int{1, 2, 5, 6}, []int{2, 3, 6, 7}},
		{"DXP6800Plus", "x86", 6, []int{0, 1, 2, 3}, []int{5, 6, 1, 2}},
		{"4800Plus", "x86", 4, []int{0, 1, 3}, []int{1, 2, 4}},
	} {
		t.Run(tc.model, func(t *testing.T) {
			root := t.TempDir()
			var kern, ug strings.Builder
			for i, host := range tc.hosts {
				dev := "sd" + string(rune('z'-i))
				fmt.Fprintf(&kern, "2026-07-20T10:00:00+08:00 kernel: scsi host%d: ahci-dwc\n", host)
				fmt.Fprintf(&kern, "2026-07-20T10:00:01+08:00 kernel: ata%d: SATA max UDMA/133\n", i+1)
				fmt.Fprintf(&kern, "2026-07-20T10:00:05+08:00 kernel: sd %d:0:0:0: [%s] Attached SCSI disk\n", host, dev)
				fmt.Fprintf(&ug, "INFO 2026-07-20 10:00:03 slot[ata%d]#011disk[HDD]%s#011sn[SYNTH-%d]\n", tc.slots[i], dev, i)
			}
			for name, body := range map[string]string{"kern.log": kern.String(), "ugvolume.log": ug.String()} {
				if err := os.WriteFile(filepath.Join(root, name), []byte(body), 0644); err != nil {
					t.Fatal(err)
				}
			}
			dm := buildDevMap(root, nil)
			for i, host := range tc.hosts {
				dev := "sd" + string(rune('z'-i))
				for _, token := range []string{dev, fmt.Sprintf("sdh%d", host), fmt.Sprintf("ata%d", i+1)} {
					line := fmt.Sprintf("2026-07-20T12:00:00+08:00 kernel: sd %d:0:0:0: [%s] FAILED", host, dev)
					got := devIdentityLabel(token, line, "", tc.arch, tc.bays, dm)
					if !strings.Contains(got, fmt.Sprintf("盘位 ata%d（", tc.slots[i])) || !strings.Contains(got, fmt.Sprintf("SN SYNTH-%d", i)) || strings.Contains(got, "USB") {
						t.Errorf("%s host%d→UGOSata%d: %s", token, host, tc.slots[i], got)
					}
				}
			}
		})
	}
}

func TestStorageIdentityLifecycleBoundaries(t *testing.T) {
	base := lineTsNano("2026-07-20T10:00:00+08:00")
	sec := int64(time.Second)
	for _, tc := range []struct {
		name  string
		kern  string
		ug    string
		query int64
		want  string
	}{
		{"长时间无边界", "", "", base + int64(200*24*time.Hour), "SYNTH-OLD"},
		{"普通错误首次观察", "2026-07-20T12:00:00+08:00 kernel: sd 0:0:0:0: [sda] FAILED\n", "", base + 7201*sec, "SYNTH-OLD"},
		{"首次host注册也不能继承旧UGOS", "2026-07-20T12:00:00+08:00 kernel: scsi host0: ahci\n2026-07-20T12:00:01+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n", "", base + 7202*sec, ""},
		{"无关host不能豁免新注册", "2026-07-20T09:00:00+08:00 kernel: scsi host9: ahci\n2026-07-20T12:00:00+08:00 kernel: scsi host0: ahci\n2026-07-20T12:00:01+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n", "", base + 7202*sec, ""},
		{"重复Attached保留精确边界", "2026-07-20T09:00:00+08:00 kernel: scsi host0: ahci\n2026-07-20T09:00:01+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n2026-07-20T12:00:05+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n2026-07-20T12:00:05.234567+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n", "INFO 2026-07-20 12:00:05.100000 slot[ata3]#011disk[HDD]sda#011sn[SYNTH-BEFORE-ATTACH]\n", base + 7206*sec, ""},
		{"秒精度重复Attached非新代", "2026-07-20T12:00:00+08:00 kernel: scsi host0: ahci\n2026-07-20T12:00:05.000000+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n2026-07-20T12:00:05.234567+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n", "INFO 2026-07-20 12:00:02 slot[ata3]#011disk[HDD]sda#011sn[SYNTH-NEW]\n", base + 7206*sec, "SYNTH-NEW"},
		{"单独Attached重枚举空窗", "2026-07-20T12:00:00+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n", "", base + 7201*sec, ""},
		{"新注册后仅普通错误绑定", "2026-07-20T12:00:00+08:00 kernel: scsi host0: ahci\n2026-07-20T12:00:01+08:00 kernel: sd 0:0:0:0: [sda] FAILED\n", "", base + 7202*sec, ""},
		{"启动空窗", "2026-07-20T12:00:00+08:00 kernel: Linux version 6.1\n", "", base + 7201*sec, ""},
		{"Attached后30秒UGOS", "2026-07-20T12:00:00+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n", "INFO 2026-07-20 12:00:30 slot[ata3]#011disk[HDD]sda#011sn[SYNTH-NEW]\n", base + 7231*sec, "SYNTH-NEW"},
		{"同注册内UGOS先于Attached", "2026-07-20T12:00:00+08:00 kernel: scsi host0: ahci\n2026-07-20T12:00:05+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n", "INFO 2026-07-20 12:00:02 slot[ata3]#011disk[HDD]sda#011sn[SYNTH-NEW]\n", base + 7206*sec, "SYNTH-NEW"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			root := t.TempDir()
			for name, body := range map[string]string{"kern.log": tc.kern, "ugvolume.log": "INFO 2026-07-20 10:00:00 slot[ata2]#011disk[HDD]sda#011sn[SYNTH-OLD]\n" + tc.ug} {
				if err := os.WriteFile(filepath.Join(root, name), []byte(body), 0644); err != nil {
					t.Fatal(err)
				}
			}
			dm := buildDevMap(root, nil)
			if sn := dm.serialAt("sda", tc.query); sn != tc.want {
				t.Errorf("生命周期SN=%s，期望%s", sn, tc.want)
			}
		})
	}
}

// host 号可被后来的 USB 注册复用：只能终止该 host 当前有效设备，不能误伤已迁走的 sda。
func TestHostRegistrationOnlyInvalidatesCurrentBinding(t *testing.T) {
	for _, tc := range []struct {
		name, boundary, replacement, want string
	}{
		{"跨启动旧绑定", "2026-09-30T19:04:43+08:00 kernel: Linux version 6.18.15\n", "sdg", "SYNTH-PAUU"},
		{"同启动设备已迁到其他host", "", "sdg", "SYNTH-PAUU"},
		{"同host实际新设备复用sda", "", "sda", ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			root := t.TempDir()
			kern := "2026-09-30T18:00:00+08:00 kernel: scsi host6: usb-storage 4-1:1.0\n" +
				"2026-09-30T18:00:01+08:00 kernel: sd 6:0:0:0: [sda] Attached SCSI disk\n" + tc.boundary +
				"2026-09-30T19:04:44+08:00 kernel: scsi host0: ahci\n" +
				"2026-09-30T19:04:45+08:00 kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n" +
				"2026-09-30T23:15:32+08:00 kernel: scsi host6: usb-storage 4-1:1.0\n" +
				"2026-09-30T23:15:33+08:00 kernel: sd 6:0:0:0: [" + tc.replacement + "] Attached SCSI disk\n"
			ug := "INFO 2026-09-30 19:04:52 slot[ata5]#011disk[HDD]sda#011sn[SYNTH-PAUU]\n"
			for name, body := range map[string]string{"kern.log": kern, "ugvolume.log": ug} {
				if err := os.WriteFile(filepath.Join(root, name), []byte(body), 0644); err != nil {
					t.Fatal(err)
				}
			}
			dm := buildDevMap(root, nil)
			for _, stamp := range []string{"2026-09-30T23:15:32.500000+08:00", "2026-10-01T00:54:58+08:00"} {
				ts := lineTsNano(stamp)
				want := tc.want
				if stamp == "2026-09-30T23:15:32.500000+08:00" {
					want = "SYNTH-PAUU" // 新host尚未绑定新设备，不能提前猜其将复用sda。
				}
				if got := dm.serialAt("sda", ts); got != want {
					t.Errorf("%s 当前盘SN=%q，期望%q", stamp, got, want)
				}
				if tc.want != "" {
					if got := devIdentityLabel("sda", stamp+" kernel: sd 0:0:0:0: [sda] FAILED", "", "x86", 6, dm); got != "盘位 ata5（sda，SN SYNTH-PAUU）" {
						t.Errorf("无关USB注册误伤当前ATA5：%s", got)
					}
				}
			}
		})
	}
	// 仍绑定该host的当前盘，在新注册尚未Attached的空窗必须失效。
	base := lineTsNano("2026-09-30T19:00:00+08:00")
	dm := &devMap{
		hostKinds: map[int][]hostKindEvent{0: {{ts: base, kind: "sata"}, {ts: base + 100, kind: "sata"}}},
		sdHistory: map[int][]sdHostEvent{0: {{ts: base + 1, dev: "sda"}}},
		ugSlot:    map[string][]ugSlotEvent{"sda": {{ts: base + 2, slot: "ata5", sn: "SYNTH-OLD"}}},
	}
	if _, _, ok := dm.ugSlotAt("sda", base+101); ok {
		t.Fatal("真正的当前host重新注册必须保留换盘空窗保护")
	}
	// 其它host的较新同名绑定已被重新注册终止，不得反过来豁免当前host的真实注册。
	dm.hostKinds[6] = []hostKindEvent{{ts: base + 3, kind: "usb"}, {ts: base + 10, kind: "usb"}}
	dm.sdHistory[6] = []sdHostEvent{{ts: base + 4, dev: "sda"}}
	dm.ugSlot["sda"][0].ts = base + 11
	if _, _, ok := dm.ugSlotAt("sda", base+101); ok {
		t.Fatal("已经终止的其它host绑定不能取消当前host的换盘保护")
	}
}

func TestStorageIdentityCollectionOnly(t *testing.T) {
	dm := &devMap{
		slotByDev:   map[string]string{"sda": "ata2"},
		serialByDev: map[string]string{"sda": "SYNTH-ARM"},
	}
	if got := devIdentityLabel("sda", "kernel: I/O error, dev sda", "", "arm", 4, dm); got != "采集时 盘位 ata2（sda，SN SYNTH-ARM）" {
		t.Errorf("ARM采集slot不能二次反转：%s", got)
	}
	if got := compactDevGroupLabel("sda", "kernel: I/O error, dev sda", "", "arm", 4, dm, labelStyleSATA); !strings.HasPrefix(got, "采集时 ") {
		t.Errorf("精简标签不能抹去采集时限定：%s", got)
	}
	line := "2026-07-20T12:00:00+08:00 kernel: I/O error, dev sda"
	if got := devIdentityLabel("sda", line, "", "arm", 4, dm); strings.Contains(got, "盘位") || strings.Contains(got, "SN ") {
		t.Errorf("采集slot/SN不能倒填历史：%s", got)
	}
	dm.ugSlot = map[string][]ugSlotEvent{"sda": {{slot: "ata2", sn: "SYNTH-UNTIMED"}}}
	if _, _, ok := dm.ugSlotAt("sda", lineTsNano(line)); ok {
		t.Fatal("无时刻UGOS记录不能倒填历史")
	}
}

func TestStorageIdentityMixedTokensAndTransport(t *testing.T) {
	base := lineTsNano("2026-07-20T10:00:00+08:00")
	dm := &devMap{
		hostKinds: map[int][]hostKindEvent{0: {{ts: base, kind: "usb"}}, 6: {{ts: base, kind: "sata"}}},
		sdHistory: map[int][]sdHostEvent{0: {{ts: base + 1, dev: "sda"}}, 6: {{ts: base + 1, dev: "sdg"}}},
		ugSlot:    map[string][]ugSlotEvent{"sdg": {{ts: base + 2, slot: "ata5", sn: "SYNTH-SATA"}}},
	}
	line := "2026-07-20T12:00:00+08:00 kernel: I/O error, dev sda and sdg"
	for _, got := range []string{devIdentityLabel("sda+sdg", line, "", "x86", 6, dm), compactDevGroupLabel("sda+sdg", line, "", "x86", 6, dm, labelStyleSATA)} {
		if !strings.Contains(got, "外接 USB 存储（sda）") || !strings.Contains(got, "sdg") || !strings.Contains(got, "SYNTH-SATA") {
			t.Errorf("USB覆盖其它token：%s", got)
		}
	}
	if dm.transportAt("sdg", base+100) != "sata" {
		t.Fatal("SATA应对称参与传输证据")
	}
	dm.ugSlot = nil
	got := devIdentityLabel("sdg", line, "", "x86", 6, dm)
	if !strings.Contains(got, "SATA/AHCI") || strings.Contains(got, "盘位 ") || strings.Contains(got, "USB") {
		t.Errorf("SATA没有slot时仍应保守：%s", got)
	}
	unknown := &devMap{sdHistory: map[int][]sdHostEvent{6: {{ts: base, dev: "sdg"}}}}
	if got := devIdentityLabel("sdg", line, "", "x86", 6, unknown); strings.Contains(got, "USB") {
		t.Errorf("unknown host6不是USB：%s", got)
	}
	if got := unknown.sataDevAt(7, base+100); got != "" {
		t.Errorf("不能默认ata-1：%s", got)
	}
}

func TestStorageIdentityConservativeHostRegression(t *testing.T) {
	for _, tc := range []struct{ dev, line string }{
		{"sda", "kernel: sd 0:0:0:0: [sda] FAILED"},
		{"sdg", "kernel: sd 6:0:0:0: [sdg] FAILED"},
		{"ata1", "kernel: ata1: hard resetting link"},
	} {
		got := devIdentityLabel(tc.dev, tc.line, "", "arm", 4, nil)
		if strings.Contains(got, "盘位") || strings.Contains(got, "USB") {
			t.Errorf("无证据不能按host或内核ATA猜盘位/USB：%s", got)
		}
	}
}

func TestStorageIdentityNvmeHistoryRegression(t *testing.T) {
	old, next := lineTsNano("2026-07-20T10:00:00+08:00"), lineTsNano("2026-07-20T20:00:00+08:00")
	dm := &devMap{
		boots:       []int64{old, next},
		nvmePci:     map[int][]nvmePciEvent{0: {{ts: old + 1, pci: "0000:56:00.0"}, {ts: next + 1, pci: "0000:57:00.0"}}},
		slotByDev:   map[string]string{"nvme0n1": "nvme2"},
		serialByDev: map[string]string{"nvme0n1": "SYNTH-CURRENT"},
		slotByPci:   map[string]string{"0000:56:00.0": "nvme1", "0000:57:00.0": "nvme2"},
		snByPci:     map[string]string{"0000:56:00.0": "SYNTH-REPLACEMENT"},
	}
	line := "2026-07-20T12:00:00+08:00 kernel: I/O error, dev nvme0n1"
	got := devIdentityLabel("nvme0n1", line, "", "x86", 8, dm)
	if !strings.Contains(got, "盘位 nvme1") || !strings.Contains(got, "PCI 56:00.0") || strings.Contains(got, "SN ") {
		t.Errorf("历史PCI应优先于当前同名槽位且不借当前SN：%s", got)
	}
	if sn := dm.serialAt("nvme0n1", old+100); sn != "" {
		t.Errorf("同PCI换盘也不能倒填快照SN：%s", sn)
	}
	if pci, ok := dm.nvmePciAt(0, next); ok || pci != "" {
		t.Errorf("观察到boot后不能沿用上轮PCI：%s/%v", pci, ok)
	}
	// 同 PCI 新探测且换盘：旧 UGOS SN 不能串到新代次，槽位可继续由 PCI 锚定位。
	dm.ugSlot = map[string][]ugSlotEvent{"nvme0n1": {{ts: old + 2, slot: "nvme1", sn: "SYNTH-OLD"}}}
	dm.nvmePci[0][1].pci = "0000:56:00.0"
	if sn := dm.serialAt("nvme0n1", next+100); sn != "" {
		t.Errorf("同PCI重探测串旧UGOS SN：%s", sn)
	}
	got = devIdentityLabel("nvme0n1", "2026-07-20T21:00:00+08:00 kernel: nvme0n1 I/O error", "", "x86", 8, dm)
	if !strings.Contains(got, "盘位 nvme1") || strings.Contains(got, "SN ") {
		t.Errorf("同PCI换盘只可沿用位置：%s", got)
	}
	// 无boot的遗留日志仍可用PCI位置，但不能由当前SN推定旧盘。
	dm.boots = nil
	if pci, ok := dm.nvmePciAt(0, old+100); !ok || pci != "0000:56:00.0" {
		t.Errorf("无boot的遗留PCI位置不应被TTL拒绝：%s/%v", pci, ok)
	}
}

// 只允许完整裸控制器查实际 namespace；冲突不选 map 中偶然遇到的设备。
func TestNvmeControllerNamespaceFallbackBoundaries(t *testing.T) {
	base := lineTsNano("2026-07-20T10:00:00+08:00")
	event := ugSlotEvent{ts: base + 2, slot: "nvme2", sn: "SYNTH-A"}
	for _, tc := range []struct {
		name, token, block, slot, sn string
		extra                        map[string][]ugSlotEvent
	}{
		{"唯一非n1", "nvme0", "nvme0n7", "nvme2", "SYNTH-A", nil},
		{"多namespace一致", "nvme0", "nvme0", "nvme2", "SYNTH-A", map[string][]ugSlotEvent{"nvme0n2": {event}}},
		{"槽位冲突", "nvme0", "nvme0", "", "", map[string][]ugSlotEvent{"nvme0n2": {{ts: base + 3, slot: "nvme3", sn: "SYNTH-A"}}}},
		{"SN冲突", "nvme0", "nvme0", "", "", map[string][]ugSlotEvent{"nvme0n2": {{ts: base + 3, slot: "nvme2", sn: "SYNTH-B"}}}},
		{"SN缺失冲突", "nvme0", "nvme0", "", "", map[string][]ugSlotEvent{"nvme0n2": {{ts: base + 3, slot: "nvme2"}}}},
		{"未来namespace不参与", "nvme0", "nvme0n7", "nvme2", "SYNTH-A", map[string][]ugSlotEvent{"nvme0n2": {{ts: base + 200, slot: "nvme3", sn: "SYNTH-FUTURE"}}}},
		{"无时刻namespace不参与", "nvme0", "nvme0n7", "nvme2", "SYNTH-A", map[string][]ugSlotEvent{"nvme0n2": {{slot: "nvme3", sn: "SYNTH-UNTIMED"}}}},
		{"别的控制器不参与", "nvme0", "nvme0n7", "nvme2", "SYNTH-A", map[string][]ugSlotEvent{"nvme01n2": {{ts: base + 3, slot: "nvme3", sn: "SYNTH-B"}}, "nvme1n2": {event}}},
		{"分区及后缀不参与", "nvme0", "nvme0n7", "nvme2", "SYNTH-A", map[string][]ugSlotEvent{"nvme0n2p1": {{ts: base + 3, slot: "nvme3", sn: "SYNTH-B"}}, "nvme0n2bad": {event}}},
		{"精确键优先", "nvme0", "nvme0", "nvme4", "SYNTH-EXACT", map[string][]ugSlotEvent{"nvme0": {{ts: base + 3, slot: "nvme4", sn: "SYNTH-EXACT"}}}},
		{"精确键未来不回退", "nvme0", "nvme0", "", "", map[string][]ugSlotEvent{"nvme0": {{ts: base + 200, slot: "nvme4", sn: "SYNTH-FUTURE"}}}},
		{"精确键空也不回退", "nvme0", "nvme0", "", "", map[string][]ugSlotEvent{"nvme0": nil}},
		{"namespace不借兄弟", "nvme0n1", "nvme0n1", "", "", nil},
		{"分区不借namespace", "nvme0n7p1", "nvme0n7p1", "", "", nil},
		{"非完整token", "nvme0bad", "nvme0bad", "", "", nil},
		{"SATA不回退", "sda", "sda", "", "", nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			dm := &devMap{
				ugSlot:       map[string][]ugSlotEvent{"nvme0n7": {event}},
				nvmePci:      map[int][]nvmePciEvent{0: {{ts: base + 1, pci: "0000:56:00.0"}}},
				poolBySerial: map[string][]string{"SYNTH-A": {"pool1"}, "SYNTH-B": {"pool2"}},
			}
			for key, evs := range tc.extra {
				dm.ugSlot[key] = evs
			}
			for range 30 {
				slot, sn, ok := dm.ugSlotAt(tc.token, base+100)
				if slot != tc.slot || sn != tc.sn || ok != (tc.slot != "") {
					t.Fatalf("历史映射=%s/%s/%v，期望%s/%s", slot, sn, ok, tc.slot, tc.sn)
				}
				if got := dm.blockDevAt(tc.token, base+100); got != tc.block {
					t.Fatalf("块设备=%s，期望%s", got, tc.block)
				}
			}
			if tc.sn == "" && dm.diskPoolLabel(tc.token, base+100) != "" {
				t.Fatal("冲突或无历史SN不能猜池")
			}
			if tc.name == "多namespace一致" {
				label := devIdentityLabel(tc.token, "2026-07-20T10:01:00+08:00 kernel: nvme nvme0: I/O error", "", "x86", 4, dm)
				if strings.Contains(label, "nvme0n7") || strings.Contains(label, "nvme0n2") || !strings.Contains(label, "SN SYNTH-A") {
					t.Errorf("多namespace应保留一致身份但不能假装唯一块设备：%s", label)
				}
			}
			if tc.name == "唯一非n1" {
				dm.nvmePci = nil
				label := devIdentityLabel(tc.token, "2026-07-20T10:01:00+08:00 kernel: nvme nvme0: I/O error", "", "x86", 4, dm)
				if !strings.Contains(label, "nvme0n7") || !strings.Contains(label, "SN SYNTH-A") {
					t.Errorf("无PCI也应显示真实namespace历史：%s", label)
				}
			}
		})
	}
	// 无时间戳仍沿用精确键的最新记录语义，而有时间戳不得借无时刻记录。
	dm := &devMap{ugSlot: map[string][]ugSlotEvent{"nvme0n7": {{slot: "nvme2", sn: "SYNTH-UNTIMED"}}}}
	if slot, sn, ok := dm.ugSlotAt("nvme0", 0); !ok || slot != "nvme2" || sn != "SYNTH-UNTIMED" {
		t.Errorf("无时间戳回查语义不一致：%s/%s/%v", slot, sn, ok)
	}
	if _, _, ok := dm.ugSlotAt("nvme0", base+100); ok {
		t.Error("有错误时刻不能借无时刻namespace记录")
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
	dm := &devMap{arch: "x86", bayCount: 4,
		ugSlot: map[string][]ugSlotEvent{"sdb": {{ts: lineTsNano("2026-07-18T10:00:00+08:00"), slot: "ATA3"}}},
	}
	if got := devGroupLabel("sdb", line, "", "x86", 4, dm); got != "盘位 ATA3（sdb）" {
		t.Fatalf("详细标签 = %q，测试前提不成立", got)
	}
	// 盘位来自明确 UGOS 记录；大写槽位前缀同样保留块设备。
	if got := compactDevGroupLabel("sdb", line, "", "x86", 4, dm, labelStyleSATA); got != "ATA3 sdb" {
		t.Errorf("大写盘位前缀的主标签 = %q，期望 ATA3 sdb", got)
	}
}

// v2.3.85（用户提报 DXP6800 Ultra 六盘位机型）：行内带 host 直证的外接盘，
// 详细标签已判为「外接 USB 存储（sdg）」，主标签必须保留这个结论，
// 不能精简成裸设备名 "sdg"。
func TestCompactStorageLabelExternalUSBWithHost(t *testing.T) {
	line := "2026-09-30T23:16:16.749915+08:00 Chengxiao-Nas kernel: [15100.662471] sd 6:0:0:0: [sdg] tag#0 FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK cmd_age=0s"
	// 外接必须有 USB 注册和绑定证据，host6 本身不证明外接。
	ts := lineTsNano("2026-09-30T23:00:00+08:00")
	dm := &devMap{arch: "x86", bayCount: 6,
		hostKinds: map[int][]hostKindEvent{6: {{ts: ts, kind: "usb"}}},
		sdHistory: map[int][]sdHostEvent{6: {{ts: ts + 1, dev: "sdg"}}},
	}
	if got := devGroupLabel("sdg", line, "", "x86", 6, dm); got != "外接 USB 存储（sdg）" {
		t.Fatalf("详细标签 = %q，测试前提不成立", got)
	}
	for _, style := range []string{labelStyleDefault, labelStyleSATA, labelStylePool} {
		if got := compactDevGroupLabel("sdg", line, "", "x86", 6, dm, style); got != "外接 USB 存储（sdg）" {
			t.Errorf("样式 %q 的外接标签 = %q，期望 外接 USB 存储（sdg）", style, got)
		}
	}
	// 合成 host token（sdh6）取不到设备名，仍要保留「外接 USB 存储」而不是退化成空标签。
	if got := devGroupLabel("sdh6", line, "", "x86", 6, dm); got != "外接 USB 存储（sdg）" {
		t.Fatalf("无设备名的详细标签 = %q，测试前提不成立", got)
	}
	if got := compactDevGroupLabel("sdh6", line, "", "x86", 6, dm, labelStyleSATA); got != "外接 USB 存储（sdg）" {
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
