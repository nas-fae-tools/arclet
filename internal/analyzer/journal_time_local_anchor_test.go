package analyzer

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// 显式时区切换与应用副本都不是独立的绝对时间证据。两个 offset 候选
// 均处于末次启动内时，不能以最新 offset、同 PID 或相近内核操作硬选一个。
func TestLocalSlotAnchorNeedsIndependentAbsoluteEvidence(t *testing.T) {
	for _, staleOffset := range []bool{false, true} {
		name := "切换后应用无精确副本"
		if staleOffset {
			name = "切换后syslog前缀仍为旧offset"
		}
		t.Run(name, func(t *testing.T) {
			root := t.TempDir()
			stamp := "2026-09-30 20:35:52.123456"
			message := "INFO " + stamp + " storage_serv/job/ugvolume/ugvolume.go:193 slot[ata2]\tdisk[HDD]sda\tsn[SYNTH-HISTORY]"
			slog := "storage_serv_ugvolume[6001]: " + strings.ReplaceAll(message, "\t", "#011")
			transition := "2026-09-30T19:37:56.760554+08:00 NAS transcode_serv[100]: |2026-09-30 19:37:56.760|[info]synthetic\n"
			if staleOffset {
				transition = "2026-09-30T11:37:56.760554+00:00 NAS transcode_serv[100]: |2026-09-30 19:37:56.760|[info]synthetic\n"
			}
			files := map[string]string{
				"syslog": "2026-09-30T11:37:24+00:00 NAS kernel: Linux version synthetic-old\n" +
					"2026-09-30T11:34:46+00:00 NAS systemd-timesyncd[101]: Initial clock synchronization to Wed 2026-09-30 11:34:46 UTC.\n" +
					"2026-09-30T11:36:44+00:00 NAS systemd-timedated[102]: Changed time zone to 'Asia/Shanghai' (CST).\n" + transition +
					"2026-09-30T20:35:25+08:00 NAS kernel: Linux version synthetic-final\n" +
					"2026-09-30T20:35:40+08:00 NAS kernel: scsi host0: ahci\n" +
					"2026-09-30T20:35:41+08:00 NAS kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n" +
					"2026-09-30T20:35:52.160000+08:00 NAS kernel: md/raid1:md1: active with 2 out of 2 mirrors\n" +
					"2026-09-30T20:35:55+08:00 NAS systemd-timesyncd[103]: Initial clock synchronization to Wed 2026-09-30 20:35:55 CST.\n" +
					"2026-10-01T12:00:00+08:00 NAS kernel: I/O error, dev sda, sector 1\n",
				"ugvolume.log":                      message + "\n",
				"appLog/storage_serv_ugvolume.slog": "storage_serv_ugvolume[6001]: INFO 2026-09-30 20:35:51.123456 storage_serv/cmd/storage_serv/main.go:349 ugvolume startup\n" + slog + "\n",
			}
			for path, body := range files {
				full := filepath.Join(root, path)
				if err := os.MkdirAll(filepath.Dir(full), 0755); err != nil {
					t.Fatal(err)
				}
				if err := os.WriteFile(full, []byte(body), 0644); err != nil {
					t.Fatal(err)
				}
			}
			dm := buildDevMap(root, []DiskRow{{DevName: "/dev/sda", Slot: "ata4", Serial: "SYNTH-CURRENT"}})
			boot := lineTsNano("2026-09-30T20:35:25+08:00")
			for _, offset := range []string{"+00:00", "+08:00"} {
				candidate := lineTsNano(strings.ReplaceAll(stamp, " ", "T") + offset)
				if candidate <= boot || dm.bootAt(candidate) != boot {
					t.Fatalf("用例须保证两个绝对时间候选均在同一启动内：offset=%s", offset)
				}
			}
			for _, line := range []string{message, slog} {
				if got := dm.eventTime(line); !got.IsZero() {
					t.Errorf("无独立精确锚的副本仍须拒绝：%s", got)
				}
			}
			if len(dm.ugSlot["sda"]) != 0 {
				t.Errorf("歧义盘位记录不得进入历史：%+v", dm.ugSlot["sda"])
			}
			if got := dm.serialAt("sda", lineTsNano("2026-10-01T12:00:00+08:00")); got != "" {
				t.Errorf("不能使用当前快照补历史身份：%s", got)
			}
		})
	}
}

// 仅显式指定隔离副本时运行，真实设备数据及报告不得写入源码树或原包。
func TestLocalSlotAnchorIsolatedPackage(t *testing.T) {
	root := os.Getenv("UGREEN_SLOT_ANCHOR_INPUT")
	output := os.Getenv("UGREEN_SLOT_ANCHOR_OUTPUT")
	if root == "" && output == "" {
		t.Skip("未指定dev-data中的隔离诊断包")
	}
	project, err := filepath.Abs(filepath.Join("..", "..", "dev-data"))
	if err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{root, output} {
		abs, err := filepath.Abs(path)
		if err != nil {
			t.Fatal(err)
		}
		rel, err := filepath.Rel(project, abs)
		if path == "" || err != nil || rel == "." || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) || filepath.IsAbs(rel) {
			t.Fatal("集成检查输入输出必须位于项目dev-data子目录")
		}
	}
	dm := buildDevMap(root, nil)
	t.Logf("日期offset=%v；sda历史盘位数=%d；启动数=%d", dm.dateOffsets, len(dm.ugSlot["sda"]), len(dm.boots))
	for _, event := range dm.ugSlot["sda"] {
		t.Logf("已采纳sda历史盘位：时刻=%s slot=%s SN存在=%t", time.Unix(0, event.ts).Format(time.RFC3339Nano), event.slot, event.sn != "")
	}
	t.Logf("包内末时刻sda历史SN存在=%t", dm.serialAt("sda", dm.logTime.UnixNano()) != "")
	body, err := os.ReadFile(filepath.Join(root, "ugvolume.log"))
	if err != nil {
		t.Fatal(err)
	}
	for _, line := range strings.Split(string(body), "\n") {
		if !reUgSlot.MatchString(line) || !dm.eventTime(line).IsZero() {
			continue
		}
		stamp := reAppTimestamp.FindString(line)
		if stamp == "" {
			continue
		}
		for offset := range dm.dateOffsets[stamp[:10]] {
			candidate, err := time.ParseInLocation("2006-01-02 15:04:05.999999999", stamp, time.FixedZone("", offset))
			if err != nil {
				t.Fatal(err)
			}
			t.Logf("歧义盘位时间候选=%s UTC=%s 启动=%s", candidate.Format(time.RFC3339Nano), candidate.UTC().Format(time.RFC3339Nano), time.Unix(0, dm.bootAt(candidate.UnixNano())).Format(time.RFC3339Nano))
		}
	}
	result, err := Analyze(context.Background(), Options{Target: root, OutputDir: output})
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("隔离分析结果=%+v", result)
}
