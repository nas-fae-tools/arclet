package analyzer

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func writeCandidateFixture(t *testing.T, root, name, body string) {
	t.Helper()
	path := filepath.Join(root, name)
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(body), 0644); err != nil {
		t.Fatal(err)
	}
}

func TestIdentityCandidatesAmbiguousSnapshotConflict(t *testing.T) {
	root := t.TempDir()
	writeCandidateFixture(t, root, "kern.log", "2026-09-30T10:00:00+00:00 NAS kernel: Linux version synthetic\n2026-09-30T19:00:00+08:00 NAS kernel: I/O error, dev sda, sector 1\n")
	writeCandidateFixture(t, root, "ugvolume.log", "INFO 2026-09-30 18:00:00 slot[ata2]\tdisk[HDD]sda\tmodel[SYNTH-OLD]\tsn[SYNTH-A]\n")
	writeCandidateFixture(t, root, "sysinfo.json", `{"disk":{"devices":[{"disk_info":{"dev_name":"/dev/sda","slot":"ata4","model":"SYNTH-NEW","serial":"SYNTH-B"}}]}}`)
	dm := buildDevMap(root, nil)
	line := "2026-09-30T19:00:00+08:00 NAS kernel: I/O error, dev sda, sector 1"
	before := dm.locationKey("sda", line)
	got := dm.identityCandidateHTML("sda", line)
	for _, want := range []string{"采集时参考/候选，非故障时已确认", "（待确认）", "SYNTH-A", "SYNTH-B", "SYNTH-OLD", "SYNTH-NEW", "ATA2", "ATA4", "ugvolume.log:1", "sysinfo.json", "池卷 未确认"} {
		if !strings.Contains(got, want) {
			t.Errorf("缺少 %s：%s", want, got)
		}
	}
	if len(dm.ugSlot["sda"]) != 0 || dm.serialAt("sda", dm.eventNano(line)) != "" || before != dm.locationKey("sda", line) {
		t.Fatal("候选污染了历史身份或分组")
	}
}

func TestIdentityCandidatesSwapAndRebootBoundaries(t *testing.T) {
	for name, boundary := range map[string]string{
		"重启":    "2026-09-30T12:00:00+08:00 NAS kernel: Linux version reboot\n",
		"换盘重枚举": "2026-09-30T12:00:00+08:00 NAS kernel: sd 0:0:0:0: [sda] Attached SCSI disk\n",
	} {
		t.Run(name, func(t *testing.T) {
			root := t.TempDir()
			writeCandidateFixture(t, root, "kern.log", "2026-09-30T10:00:00+08:00 NAS kernel: Linux version first\n"+boundary)
			writeCandidateFixture(t, root, "ugvolume.log", "INFO 2026-09-30 10:01:00 slot[ata1]\tdisk[HDD]sda\tmodel[SYNTH-M]\tsn[SYNTH-OLD]\nINFO 2026-09-30 14:00:00 slot[ata2]\tdisk[HDD]sda\tmodel[SYNTH-M]\tsn[SYNTH-NEW]\n")
			dm := buildDevMap(root, nil)
			old := "2026-09-30T11:00:00+08:00 NAS kernel: I/O error, dev sda, sector 1"
			gap := "2026-09-30T13:00:00+08:00 NAS kernel: I/O error, dev sda, sector 2"
			newLine := "2026-09-30T15:00:00+08:00 NAS kernel: I/O error, dev sda, sector 3"
			if dm.serialAt("sda", dm.eventNano(old)) != "SYNTH-OLD" || dm.serialAt("sda", dm.eventNano(gap)) != "" || dm.serialAt("sda", dm.eventNano(newLine)) != "SYNTH-NEW" {
				t.Fatal("真实生命周期边界改变")
			}
			before := dm.locationKey("sda", gap)
			if got := dm.identityCandidateHTML("sda", gap); !strings.Contains(got, "（待确认）") {
				t.Fatal(got)
			}
			if dm.identityCandidateHTML("sda", old) != "" || before != dm.locationKey("sda", gap) || dm.locationKey("sda", old) == dm.locationKey("sda", newLine) {
				t.Fatal("候选改变确认身份或换盘分组")
			}
		})
	}
}

func TestIdentityCandidatesSourceIsolation(t *testing.T) {
	root := t.TempDir()
	writeCandidateFixture(t, root, "other/sysinfo.json", `{"disk":{"devices":[{"disk_info":{"dev_name":"/dev/sda","slot":"ata1","serial":"FOREIGN"}}]}}`)
	writeCandidateFixture(t, root, "other/appLog/storage_serv_ugvolume.slog", "slot[ata1]\tdisk[HDD]sda\tsn[FOREIGN]\n")
	dm := buildDevMap(root, []DiskRow{{DevName: "/dev/sda", Slot: "ata1", Serial: "FOREIGN"}})
	got := dm.identityCandidateHTML("sda", "2026-09-30T19:00:00+08:00 NAS kernel: I/O error, dev sda")
	if strings.Contains(got, "FOREIGN") || !strings.Contains(got, "无可用同源候选") {
		t.Fatal(got)
	}
}

func TestIdentityCandidatesRAIDDoesNotBlameOtherMember(t *testing.T) {
	dm := buildDevMap(storageContextFixture(t), nil)
	dm.identityCandidates = map[string][]diskIdentityCandidate{
		"sda": {{slot: "ata2", sn: "SYNTH-BAD", model: "SYNTH-M", evidence: "ugvolume.log:1"}},
		"sdb": {{slot: "ata1", sn: "SYNTH-OTHER", model: "SYNTH-M", evidence: "ugvolume.log:2"}},
	}
	dm.candidatePools = map[string][]string{"SYNTH-BAD": {"pool1 volume1 /volume1"}, "SYNTH-OTHER": {"pool1 volume1 /volume1"}}
	line := "2026-09-30T19:00:00+08:00 NAS kernel: I/O error, dev sda"
	got := dm.identityCandidateHTML("sda", line)
	if !strings.Contains(got, "SYNTH-BAD") || !strings.Contains(got, "pool1 volume1 /volume1") || strings.Contains(got, "SYNTH-OTHER") {
		t.Fatal(got)
	}
	got = dm.identityCandidateHTML("dm-0", strings.ReplaceAll(line, "sda", "dm-0"))
	if strings.Contains(got, "SYNTH-BAD") || strings.Contains(got, "SYNTH-OTHER") || !strings.Contains(got, "不按同池其它成员") {
		t.Fatal(got)
	}
}

func TestIdentityCandidatesMissingPartialAndXSS(t *testing.T) {
	dm := &devMap{identityCandidates: map[string][]diskIdentityCandidate{
		"sda": {{slot: "ata1", sn: `<img src=x onerror=alert(1)>`, model: `<script>alert(1)</script>`, evidence: `<svg onload=alert(1)>`}},
		"sdb": {{slot: "ata2", evidence: "ugvolume.log:2"}},
	}}
	got := dm.identityCandidateHTML("sda+sdb+sdc", "2026-09-30T19:00:00+08:00 NAS kernel: I/O error")
	for _, bad := range []string{"<img", "<script>", "<svg"} {
		if strings.Contains(got, bad) {
			t.Fatal("未转义的外部内容：", got)
		}
	}
	if !strings.Contains(got, "&lt;script&gt;") || !strings.Contains(got, "SN 未提供/不确定") || !strings.Contains(got, "sdc ATA/SN 待确认") {
		t.Fatal(got)
	}
}

func TestIdentityCandidatesVisibleInEveryReportGroup(t *testing.T) {
	root := t.TempDir()
	writeCandidateFixture(t, root, "kern.log", "2026-09-30T10:00:00+08:00 NAS kernel: I/O error, dev sda, sector 1\n2026-10-01T10:00:00+08:00 NAS kernel: I/O error, dev sda, sector 2\n")
	writeCandidateFixture(t, root, "ugvolume.log", "slot[ata2]\tdisk[HDD]sda\tmodel[SYNTH-M]\tsn[SYNTH-A]\n")
	dm := buildDevMap(root, nil)
	cats, _, err := scanWithDevMap(root, storageRuleConfig("kern.log"), 500, dm)
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), "report.html")
	if err := generateReport(path, reportHTMLInput{Root: root, Cats: cats, DevMap: dm}); err != nil {
		t.Fatal(err)
	}
	body, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Count(string(body), `class="identity-candidates"`) != 2 || strings.Count(string(body), "采集时参考/候选，非故障时已确认") != 2 {
		t.Fatal("候选没有在每个故障组正文可见展示")
	}
}

func TestIdentityCandidatesDoNotSpliceSourcesOrUSB(t *testing.T) {
	root := t.TempDir()
	writeCandidateFixture(t, root, "ugvolume.log", "slot[ata1]\tdisk[HDD]sda\tsn[SYNTH-A]\n")
	writeCandidateFixture(t, root, "appLog/storage_serv_ugvolume.slog", "slot[ata1]\tdisk[HDD]sda\tmodel[SYNTH-M]\n")
	dm := buildDevMap(root, nil)
	line := "2026-09-30T19:00:00+08:00 NAS kernel: I/O error, dev sda"
	got := dm.identityCandidateHTML("sda", line)
	if !strings.Contains(got, "SN SYNTH-A ｜ 型号 未提供/不确定") || !strings.Contains(got, "SN 未提供/不确定 ｜ 型号 SYNTH-M") {
		t.Fatal("不得拼接不同来源的缺失字段：", got)
	}
	dm.hostKinds = map[int][]hostKindEvent{0: {{ts: lineTsNano("2026-09-30T18:00:00+08:00"), kind: "usb"}}}
	dm.sdHistory = map[int][]sdHostEvent{0: {{ts: lineTsNano("2026-09-30T18:00:01+08:00"), dev: "sda"}}}
	if got := dm.identityCandidateHTML("sda", line); strings.Contains(got, "SYNTH-A") || !strings.Contains(got, "无可用同源候选") {
		t.Fatal("USB不能继承内部盘候选：", got)
	}
}

func TestIdentityCandidatesSnapshotPoolQuery(t *testing.T) {
	root := storageContextFixture(t)
	writeCandidateFixture(t, root, "sysinfo.json", `{"disk":{"devices":[{"disk_info":{"dev_name":"/dev/sda","slot":"ata2","model":"SYNTH-M","serial":"WW67MZNJ"}}]}}`)
	dm := buildDevMap(root, nil)
	got := dm.identityCandidateHTML("sda", "2026-09-30T19:00:00+08:00 NAS kernel: I/O error, dev sda")
	if !strings.Contains(got, "pool1 volume1 /volume1") || strings.Contains(got, "pool2") {
		t.Fatal("必须按候选SN读取真实数据库成员关系：", got)
	}
}

func TestIdentityCandidatesPoolAndSATALabelKeepBlock(t *testing.T) {
	dm := &devMap{}
	line := "2026-09-30T19:00:00+08:00 NAS kernel: EXT4-fs error (device dm-0): synthetic"
	for _, style := range []string{labelStyleSATA, labelStylePool} {
		if got := compactDevGroupLabel("dm-0", line, "", "arm", 4, dm, style); !strings.Contains(got, "dm-0") {
			t.Fatal(got)
		}
	}
}
