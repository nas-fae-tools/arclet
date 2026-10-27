package analyzer

import (
	"database/sql"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func storageRuleConfig(names ...string) *Config {
	cfg := &Config{}
	for _, name := range names {
		cfg.Files = append(cfg.Files, FileGroup{Name: name, Category: name, Keywords: []Keyword{{Term: "I/O error", Result: "硬盘 I/O 错误"}}})
	}
	return cfg
}

// 同一天出现 A→B→A 的设备名复用，且 A 换了盘位：三段必须都保留。
// 跨文件重复报错可累计，小展示上限也不能吞掉中间盘和不同问题。
func TestStorageGroupingAcrossFilesAndLimit(t *testing.T) {
	root := storageContextFixture(t)
	more := "2026-07-20T12:01:01+08:00 kernel: I/O error, dev sdb, sector 9 op 0x1:(WRITE)\n" +
		"2026-07-20T21:30:02+08:00 kernel: I/O error, dev sdb, sector 10 op 0x1:(WRITE)\n" +
		"2026-07-20T21:34:02+08:00 kernel: I/O error, dev sdb, sector 11 op 0x0:(READ)\n"
	if err := os.WriteFile(filepath.Join(root, "log", "kern.log.1"), []byte(more), 0644); err != nil {
		t.Fatal(err)
	}
	cats, _, err := scan(root, storageRuleConfig("kern.log"), 1)
	if err != nil {
		t.Fatal(err)
	}
	rr := cats[0].Rules[0]
	if rr.Total != 6 || len(rr.Groups) != 4 || !rr.Exceeded {
		t.Fatalf("定位或问题被合并/截断：total=%d groups=%d exceeded=%v", rr.Total, len(rr.Groups), rr.Exceeded)
	}
	dm := buildDevMap(root, nil)
	wants := map[string]int{"pool1 /volume1 ATA1 EXT4": 2, "pool2 /volume2 ATA4 EXT4": 2, "pool1 /volume1 ATA2 EXT4": 2}
	for _, g := range rr.Groups {
		label := compactDevGroupLabel(g.Dev, g.First.Line, "", "arm", 4, dm, labelStyleDefault)
		wants[label] -= g.Count
		if dm.locationKey(g.Dev, g.First.Line) != dm.locationKey(g.Dev, g.Last.Line) {
			t.Fatalf("组内仍跨硬盘/盘位/卷组：%+v", g)
		}
	}
	for label, remaining := range wants {
		if remaining != 0 {
			t.Errorf("%s 的计数不完整：差 %d 条", label, remaining)
		}
	}
	groups := make([]*MatchGroup, 0, len(rr.Groups))
	for _, g := range rr.Groups {
		groups = append(groups, g)
	}
	if clusters := clusterGroups(groups, dm); len(clusters) != 4 {
		t.Fatalf("渲染层把不同问题或定位重新折叠：%v", clusters)
	}
}

// 较少的 syslog 含独有换盘事件，不能整批舍弃；同时间同原消息仅去重一份，
// 同一来源真实出现两次仍计两次，同一模式不同 sector 的事件也不能去重。
func TestStorageGroupingAcrossCategories(t *testing.T) {
	root := storageContextFixture(t)
	first := "2026-07-20T12:00:01+08:00 host kernel: I/O error, dev sdb, sector 1\n"
	second := "2026-07-20T12:00:01+08:00 host kernel: I/O error, dev sdb, sector 2\n"
	last := "2026-07-20T21:34:01+08:00 host kernel: I/O error, dev sdb, sector 3\n"
	unique := "2026-07-20T21:30:01+08:00 host kernel: I/O error, dev sdb, sector 4\n"
	journal := "Jul 20 12:00:01 host kernel: I/O error, dev sdb, sector 1\n" +
		"Jul 20 12:00:01 host kernel: I/O error, dev sdb, sector 1\n" +
		"Jul 20 21:30:02 host kernel: I/O error, dev sdb, sector 5\n"
	for name, body := range map[string]string{"kern.log": first + first + second + last, "syslog": first + unique, "journal-5days.log": journal} {
		if err := os.WriteFile(filepath.Join(root, "log", name), []byte(body), 0644); err != nil {
			t.Fatal(err)
		}
	}
	cats, _, err := scan(root, storageRuleConfig("kern.log", "syslog", "journal-5days.log"), 500)
	if err != nil {
		t.Fatal(err)
	}
	rr := cats[0].Rules[0]
	if rr.Total != 6 || len(rr.Groups) != 3 || cats[0].Total != 6 || cats[1].Total != 0 || len(cats[1].Rules) != 0 || cats[2].Total != 0 {
		t.Fatalf("跨来源丢失独有事件或重复计数：%+v / %+v", cats[0], rr)
	}
	counts := map[int]bool{}
	sources := map[string]bool{}
	for _, g := range rr.Groups {
		counts[g.Count] = true
		for file := range g.Sources {
			sources[filepath.Base(file)] = true
		}
	}
	if !counts[3] || !counts[1] || !counts[2] {
		t.Fatalf("重复次数未按实际事件保留：%+v", rr.Groups)
	}
	for _, name := range []string{"kern.log", "syslog", "journal-5days.log"} {
		if !sources[name] {
			t.Fatalf("跨分类去重后丢失来源：%s", name)
		}
	}
}

func TestSourceNavigationDistinguishesSameNamedFiles(t *testing.T) {
	root := t.TempDir()
	for _, dir := range []string{"a", "b"} {
		if err := os.Mkdir(filepath.Join(root, dir), 0755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(root, dir, "same.log"), []byte("2026-10-27T12:00:00+08:00 example error\n"), 0644); err != nil {
			t.Fatal(err)
		}
	}
	cfg := &Config{Files: []FileGroup{{Name: "same.log", Category: "日志", Keywords: []Keyword{{Term: "example error"}}}}}
	cats, _, err := scan(root, cfg, 500)
	if err != nil {
		t.Fatal(err)
	}
	if len(cats) != 1 || len(cats[0].Rules) != 1 {
		t.Fatal("规则结果缺失")
	}
	rule := cats[0].Rules[0]
	if rule.Total != 2 || len(rule.Groups) != 1 {
		t.Fatalf("原始计数或分组改变：%+v", rule)
	}
	for _, group := range rule.Groups {
		if group.Sources["a/same.log"] != 1 || group.Sources["b/same.log"] != 1 {
			t.Fatalf("同名来源未保留独立路径：%v", group.Sources)
		}
	}
}

func TestStorageGroupingContextAndSense(t *testing.T) {
	root := storageContextFixture(t)
	first := "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb, sector 1\n"
	for name, body := range map[string]string{"kern.log": first + "内核上下文\n", "syslog": first + "系统上下文\n"} {
		if err := os.WriteFile(filepath.Join(root, "log", name), []byte(body), 0644); err != nil {
			t.Fatal(err)
		}
	}
	cfg := storageRuleConfig("kern.log", "syslog")
	for i := range cfg.Files {
		cfg.Files[i].Keywords[0].ContextLines = 1
	}
	cats, _, err := scan(root, cfg, 500)
	if err != nil {
		t.Fatal(err)
	}
	if rr := cats[0].Rules[0]; rr.Total != 1 {
		t.Fatalf("同一报错因附近上下文不同被重复计数：%d", rr.Total)
	}
	body := ""
	for i, sense := range []string{"Medium Error", "Illegal Request", "Medium Error"} {
		stamp := []string{"12:00:01", "12:00:02", "12:00:03"}[i]
		body += "2026-07-20T" + stamp + "+08:00 kernel: sd 2:0:0:0: [sdb] tag#1 FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK\n"
		body += "2026-07-20T" + stamp + "+08:00 kernel: sd 2:0:0:0: [sdb] tag#1 Sense Key : " + sense + "\n"
	}
	if err := os.WriteFile(filepath.Join(root, "log", "kern.log"), []byte(body), 0644); err != nil {
		t.Fatal(err)
	}
	cfg = &Config{Files: []FileGroup{{Name: "kern.log", Category: "内核", Keywords: []Keyword{{Term: "FAILED Result:", ContextLines: 1}}}}}
	cats, _, err = scan(root, cfg, 500)
	if err != nil {
		t.Fatal(err)
	}
	if rr := cats[0].Rules[0]; rr.Total != 3 || len(rr.Groups) != 2 {
		t.Fatalf("不同 Sense 错误原因被折叠：%+v", rr)
	}
	rules, _ := compileRules(cfg)
	streamed := scanFile(filepath.Join(root, "log", "kern.log"), "kern.log", "", rules, 500, true, nil, buildDevMap(root, nil))
	rr := streamed[rules[0].groupKey]
	if rr.Total != 3 || len(rr.Groups) != 2 {
		t.Fatalf("流式扫描仍混合不同 Sense 错误：%+v", rr)
	}
	for _, g := range rr.Groups {
		if len(g.First.Context) != 1 || g.First.LineNo < 1 {
			t.Fatalf("流式扫描丢失上下文或行号：%+v", g.First)
		}
	}
}

func TestStorageGroupingIdentityAndProblem(t *testing.T) {
	root := storageContextFixture(t)
	dm := buildDevMap(root, nil)
	ts := func(s string) int64 { return lineTsNano(s) }
	// 同盘位换盘、NVMe 重编号、同盘不同盘位，以及缺 SN 的重新枚举。
	dm.ugSlot["sdc"] = []ugSlotEvent{{ts: ts("2026-07-20T10:00:00+08:00"), slot: "ata1", sn: "OTHER"}}
	dm.ugSlot["nvme0n1"] = []ugSlotEvent{{ts: ts("2026-07-20T10:00:00+08:00"), slot: "nvme1", sn: "NVME-SN"}}
	dm.ugSlot["nvme1n1"] = []ugSlotEvent{{ts: ts("2026-07-20T10:00:00+08:00"), slot: "nvme1", sn: "NVME-SN"}}
	dm.ugSlot["nvme2n1"] = []ugSlotEvent{{ts: ts("2026-07-20T10:00:00+08:00"), slot: "nvme2", sn: "NVME-SN"}}
	dm.ugSlot["nvme0n2"] = []ugSlotEvent{{ts: ts("2026-07-20T10:00:00+08:00"), slot: "nvme1", sn: "NVME-SN"}}
	dm.sdHistory[3] = []sdHostEvent{{ts: ts("2026-07-20T10:00:00+08:00"), dev: "sdd"}, {ts: ts("2026-07-20T20:00:00+08:00"), dev: "sdd"}}
	// 重新枚举必须有真正 Attached 证据，普通绑定观察不能开启新代次。
	dm.deviceLife["sdd"] = []deviceLifeEvent{{ts: ts("2026-07-20T10:00:00+08:00"), host: 3}, {ts: ts("2026-07-20T20:00:00+08:00"), host: 3}}
	cases := []struct {
		name, a, b string
		same       bool
	}{
		{"重复请求", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb, sector 1 op 0x1:(WRITE)", "2026-07-20T12:00:02+08:00 kernel: I/O error, dev sdb, sector 2 op 0x1:(WRITE)", true},
		{"请求号和耗时", "2026-07-20T12:00:01+08:00 kernel: I/O error, sd 2:0:0:0: [sdb] tag#1 FAILED cmd_age=2s", "2026-07-20T12:00:02+08:00 kernel: I/O error, sd 2:0:0:0: [sdb] tag#8 FAILED cmd_age=26s", true},
		{"同 SN 换位", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb", "2026-07-20T21:34:01+08:00 kernel: I/O error, dev sdb", false},
		{"同位换盘", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb", "2026-07-20T12:00:02+08:00 kernel: I/O error, dev sdc", false},
		{"不同卷组", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb pool1 /volume1", "2026-07-20T12:00:02+08:00 kernel: I/O error, dev sdb pool2 /volume2", false},
		{"不同卷", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb pool1 /volume1", "2026-07-20T12:00:02+08:00 kernel: I/O error, dev sdb pool1 /volume3", false},
		{"不同操作", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb op 0x0:(READ)", "2026-07-20T12:00:02+08:00 kernel: I/O error, dev sdb op 0x1:(WRITE)", false},
		{"不同错误码", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb errno 5", "2026-07-20T12:00:02+08:00 kernel: I/O error, dev sdb errno 28", false},
		{"不同分区", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb1", "2026-07-20T12:00:02+08:00 kernel: I/O error, dev sdb2", false},
		{"NVMe 重编号", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev nvme0n1", "2026-07-20T12:00:02+08:00 kernel: I/O error, dev nvme1n1", true},
		{"NVMe 换位", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev nvme0n1", "2026-07-20T12:00:02+08:00 kernel: I/O error, dev nvme2n1", false},
		{"NVMe 不同命名空间", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev nvme0n1", "2026-07-20T12:00:02+08:00 kernel: I/O error, dev nvme0n2", false},
		{"应用通知不同盘位", "2026-07-20T12:00:01+08:00 app: I/O error, dev Hard Drive 1, sector 1", "2026-07-20T21:34:02+08:00 app: I/O error, dev Hard Drive 2, sector 2", false},
		{"重复应用通知", "Jul 20 12:00:01 host log_serv[1]: INFO 2026-07-20 12:00:01.100 log.go:56 insertLog storage_manager I/O error, dev Hard Drive 1, sector 1", "Jul 20 12:00:02 host log_serv[2]: INFO 2026-07-20 12:00:02.200 log.go:56 insertLog storage_manager I/O error, dev Hard Drive 1, sector 2", true},
		{"缺 SN 重新枚举", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdd", "2026-07-20T21:00:02+08:00 kernel: I/O error, dev sdd", false},
		{"多设备", "2026-07-20T12:00:01+08:00 kernel: I/O error, dev sdb sdc", "2026-07-20T12:00:02+08:00 kernel: I/O error, dev sdb sdd", false},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if err := os.WriteFile(filepath.Join(root, "log", "case.log"), []byte(tc.a+"\n"+tc.b+"\n"), 0644); err != nil {
				t.Fatal(err)
			}
			cats, _, err := scanWithDevMap(root, storageRuleConfig("case.log"), 1, dm)
			if err != nil {
				t.Fatal(err)
			}
			want := 2
			if tc.same {
				want = 1
			}
			rr := cats[0].Rules[0]
			if len(rr.Groups) != want || rr.Total != 2 {
				t.Fatalf("期望 %d 组/2 条，实际 %d 组/%d 条", want, len(rr.Groups), rr.Total)
			}
			groups := make([]*MatchGroup, 0, len(rr.Groups))
			for _, g := range rr.Groups {
				groups = append(groups, g)
			}
			if len(clusterGroups(groups, dm)) != want {
				t.Fatal("展示折叠重新混合不同定位或问题")
			}
		})
	}
}

// 秒级来源可能少一条或多一条，精确来源也可能在同秒重复同一原消息。
// 只取同秒同消息的最大次数，独有扇区事件必须额外保留。
func TestStorageEventPrecisionCounts(t *testing.T) {
	dm := &devMap{}
	dm.logTime, _ = time.Parse(time.RFC3339, "2026-07-20T21:51:00+08:00")
	events := map[string]int{}
	for _, line := range []string{
		"2026-07-20T12:00:01.100+08:00 host kernel: I/O error, dev sdb, sector 1",
		"2026-07-20T12:00:01.200+08:00 host kernel: I/O error, dev sdb, sector 1",
		"Jul 20 12:00:01 host kernel: I/O error, dev sdb, sector 1",
		"Jul 20 12:00:01 host kernel: I/O error, dev sdb, sector 2",
	} {
		events[dm.eventKey(line, "test", 1, nil)]++
	}
	if got := mergedEventCount(events); got != 3 {
		t.Fatalf("同秒多个精确事件或独有扇区被丢失：%d", got)
	}
	short := dm.eventKey("Jul 20 12:00:01 host kernel: I/O error, dev sdb, sector 1", "test", 1, nil)
	events[short] = 3
	if got := mergedEventCount(events); got != 4 {
		t.Fatalf("秒级来源独有次数被丢失：%d", got)
	}
}

// 同盘同位重编号仍可计数合并，但报告末次标签要回查末次设备名。
func TestStorageGroupingRenumberedDeviceLabel(t *testing.T) {
	ts := func(s string) int64 { return lineTsNano(s) }
	dm := &devMap{ugSlot: map[string][]ugSlotEvent{
		"nvme0n1": {{ts: ts("2026-07-20T10:00:00+08:00"), slot: "nvme1", sn: "SAME"}, {ts: ts("2026-07-20T20:00:00+08:00"), slot: "nvme2", sn: "OTHER"}},
		"nvme1n1": {{ts: ts("2026-07-20T20:00:00+08:00"), slot: "nvme1", sn: "SAME"}},
	}}
	first := "2026-07-20T12:00:01+08:00 kernel: I/O error, dev nvme0n1, sector 1"
	last := "2026-07-20T21:00:01+08:00 kernel: I/O error, dev nvme1n1, sector 2"
	label := devGroupLabel("nvme0n1", first, last, "x86", 4, dm)
	if strings.Contains(label, "OTHER") || strings.Contains(label, "盘位 nvme2") || !strings.Contains(label, "SN SAME") {
		t.Fatalf("末次错用了首次设备名，串到另一块盘：%s", label)
	}
	if dm.locationKey(devKeys(first), first) != dm.locationKey(devKeys(last), last) {
		t.Fatal("同 SN 同盘位重编号应保持同一定位")
	}
}

func TestFilesystemGroupingDMReuse(t *testing.T) {
	root := storageContextFixture(t)
	db, err := sql.Open("sqlite", filepath.Join(root, "storage_db"))
	if err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{
		`UPDATE volume SET extra='{"filesystem":"ext4","fsuuid":"11111111-1111-1111-1111-111111111111"}' WHERE pool_id=2`,
		`UPDATE volume SET extra='{"filesystem":"ext4","fsuuid":"22222222-2222-2222-2222-222222222222"}' WHERE pool_id=3`,
		`INSERT INTO volume VALUES (2, 'volume3', '/volume3', 'volume3', '{"filesystem":"ext4","fsuuid":"33333333-3333-3333-3333-333333333333"}')`,
	} {
		if _, err := db.Exec(q); err != nil {
			t.Fatal(err)
		}
	}
	db.Close()
	log := "2026-07-20T10:00:00+08:00 kernel: EXT4-fs (dm-0): mounted filesystem 11111111-1111-1111-1111-111111111111 r/w\n" +
		"2026-07-20T12:00:00+08:00 kernel: EXT4-fs error (device dm-0): unable to read itable block\n" +
		"2026-07-20T13:00:00+08:00 kernel: EXT4-fs (dm-0): mounted filesystem 33333333-3333-3333-3333-333333333333 r/w\n" +
		"2026-07-20T14:00:00+08:00 kernel: EXT4-fs error (device dm-0): unable to read itable block\n" +
		"2026-07-20T15:00:00+08:00 kernel: EXT4-fs (dm-0): mounted filesystem 22222222-2222-2222-2222-222222222222 r/w\n" +
		"2026-07-20T16:00:00+08:00 kernel: EXT4-fs error (device dm-0): unable to read itable block\n"
	if err := os.WriteFile(filepath.Join(root, "log", "kern.log"), []byte(log), 0644); err != nil {
		t.Fatal(err)
	}
	dm := buildDevMap(root, nil)
	cfg := &Config{Files: []FileGroup{{Name: "kern.log", Category: "内核", Keywords: []Keyword{{Term: "EXT4-fs error"}}}}}
	cats, _, err := scanWithDevMap(root, cfg, 1, dm)
	if err != nil {
		t.Fatal(err)
	}
	rr := cats[0].Rules[0]
	if rr.Total != 3 || len(rr.Groups) != 3 {
		t.Fatalf("复用 dm 号后不同池/卷被合并：%+v", rr)
	}
	labels := map[string]bool{}
	for _, g := range rr.Groups {
		labels[compactDevGroupLabel(g.Dev, g.First.Line, "", "arm", 4, dm, labelStyleDefault)] = true
	}
	for _, want := range []string{"pool1 /volume1 EXT4", "pool1 /volume3 EXT4", "pool2 /volume2 EXT4"} {
		if !labels[want] {
			t.Errorf("历史卷标签丢失：%s / %v", want, labels)
		}
	}
}

func TestStorageGroupingUnknownTimeAndJournal(t *testing.T) {
	root := storageContextFixture(t)
	unknown := "kernel: I/O error, dev sdb, sector 1\n"
	if err := os.WriteFile(filepath.Join(root, "log", "unknown.log"), []byte(unknown+unknown), 0644); err != nil {
		t.Fatal(err)
	}
	cats, _, err := scan(root, storageRuleConfig("unknown.log"), 1)
	if err != nil {
		t.Fatal(err)
	}
	if rr := cats[0].Rules[0]; len(rr.Groups) != 2 || rr.Total != 2 {
		t.Fatalf("未知时刻仍按最新盘位合并：%+v", rr)
	}
	dm := buildDevMap(root, nil)
	iso := "2026-07-20T12:00:01+08:00 host kernel: I/O error, dev sdb, sector 1"
	journal := "Jul 20 12:00:01 host kernel: I/O error, dev sdb, sector 1"
	if dm.locationKey("sdb", iso) != dm.locationKey("sdb", journal) {
		t.Fatal("journal 未回查到同一历史身份")
	}
	if dm.eventKey(iso, "kern", 1, nil) == dm.eventKey(journal, "journal", 1, nil) {
		t.Fatal("必须保留原时间精度，随后按秒和次数核对重复")
	}
	dm.logTime, _ = time.Parse(time.RFC3339, "2027-01-02T00:00:00+08:00")
	if stamp := dm.eventTime("Dec 31 12:00:00 host kernel: I/O error, dev sdb"); stamp.Year() != 2026 {
		t.Fatalf("跨年 journal 推断错误：%s", stamp)
	}
	if label := devGroupLabel("sdb", journal, "", "arm", 4, &devMap{}); strings.Contains(label, "SN ") {
		t.Fatalf("无映射不能猜填硬盘：%s", label)
	}
}
