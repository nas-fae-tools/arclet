package analyzer

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"golang.org/x/net/html"
)

func writeDiskDiagFixture(t *testing.T, root, name, content string) {
	t.Helper()
	path := filepath.Join(root, filepath.FromSlash(name))
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(content), 0600); err != nil {
		t.Fatal(err)
	}
}

func diskDiagSection(sections []ReportKeyword, name string) *ReportKeyword {
	for i := range sections {
		if sections[i].Name == name {
			return &sections[i]
		}
	}
	return nil
}

func TestDiskDiagReadsUniqueNestedCapture(t *testing.T) {
	root := t.TempDir()
	writeDiskDiagFixture(t, root, "capture/log/kern.log", strings.Join([]string{
		"2026-09-28T13:23:42+08:00 kernel: I/O error, dev sde, sector 0",
		"2026-09-28T13:23:43+08:00 kernel: I/O error, dev nvme0n1, sector 1",
		"2026-09-28T13:23:44+08:00 kernel: I/O error, dev loop5, sector 2",
		"2026-09-28T13:23:45+08:00 kernel: Buffer I/O error on dev sde1, logical block 3",
		"2026-09-28T13:23:46+08:00 kernel: sde: unable to read partition table",
		"2026-09-28T13:23:47+08:00 kernel: [    1.975] ata5: SATA link down",
	}, "\n")+"\n")
	writeDiskDiagFixture(t, root, "capture/log/syslog", "2026-09-28T13:23:48+08:00 SMART Prefailure Attribute\n")
	writeDiskDiagFixture(t, root, "capture/appLog/storage_serv.slog", strings.Join([]string{
		"2026-09-28T13:23:49+08:00 CRITICAL I/O error",
		"2026-09-28T13:23:50+08:00 external disk removed",
	}, "\n")+"\n")

	sections := buildDiskDiag(root)
	for _, tc := range []struct {
		name   string
		count  int
		source string
	}{
		{"内核异常", 6, "capture/log/kern.log"},
		{"SATA 链路状态", 1, "capture/log/kern.log"},
		{"存储服务异常", 1, "capture/appLog/storage_serv.slog"},
		{"存储服务状态", 1, "capture/appLog/storage_serv.slog"},
	} {
		kw := diskDiagSection(sections, tc.name)
		if kw == nil || kw.Count != tc.count {
			t.Errorf("%s: got %+v, want %d records", tc.name, kw, tc.count)
			continue
		}
		found := false
		for _, f := range kw.Files {
			found = found || f.Name == filepath.Base(tc.source)
		}
		if !found {
			t.Errorf("%s 缺少采集目录内的日志文件 %s", tc.name, tc.source)
		}
	}
	for _, kw := range sections {
		if strings.Contains(kw.RichHTML, "盘物理掉线") || strings.Contains(kw.RichHTML, "分区表不可读（致命）") || strings.Contains(kw.RichHTML, "阵列剔除 removed") {
			t.Errorf("%s 将无法确认的状态当成故障", kw.Name)
		}
	}
	timeline := diskDiagSection(sections, "诊断事件时间线")
	if timeline == nil || !strings.Contains(timeline.RichHTML, "不代表均为故障") {
		t.Error("时间线应区分待核对状态与已确认故障")
	}
}

func TestDiskDiagStorageStatusWordsAndCacheError(t *testing.T) {
	root := t.TempDir()
	writeDiskDiagFixture(t, root, "appLog/storage_serv.slog", strings.Join([]string{
		"INFO external disk removed",
		"INFO external disk REMOVED",
		"INFO unrelated removeDevice callback",
		"INFO unmarked entry",
		"INFO faultyDevice callback",
		"ERROR extDiskStatCache.DeleteExtDiskByDevName(/dev/sdh) error: disk /dev/sdh not exist#012 ExtStorageController.removeDevice",
	}, "\n")+"\n")
	findings := scanDiagLogs(root, "storage_serv", diagSlogPatterns)
	if len(findings) != 3 {
		t.Fatalf("只应保留两条完整移除状态和一条缓存错误，实际：%+v", findings)
	}
	for _, finding := range findings[:2] {
		if !finding.Informational || !strings.HasPrefix(finding.Pattern, "removed") {
			t.Errorf("移除状态未正确识别：%+v", finding)
		}
	}
	cache := findings[2]
	if cache.Informational || !strings.Contains(cache.Pattern, "缓存删除失败") || cache.Line != 6 {
		t.Errorf("外接设备缓存错误不能误判为移除状态：%+v", cache)
	}
}

func TestDiskDiagStorageStatusRequiresWholeWords(t *testing.T) {
	root := t.TempDir()
	writeDiskDiagFixture(t, root, "appLog/storage_serv.slog", strings.Join([]string{
		"disk kicked", "disk faulty", "disk marked", "disk removed",
		"kickedOff callback", "faultyDevice callback", "unmarked entry", "removeDevice callback",
	}, "\n")+"\n")
	findings := scanDiagLogs(root, "storage_serv", diagSlogPatterns)
	if len(findings) != 4 {
		t.Fatalf("状态词需匹配完整单词，实际：%+v", findings)
	}
	for i, finding := range findings {
		if finding.Line != i+1 || !finding.Informational {
			t.Errorf("状态词匹配错误：%+v", finding)
		}
	}
}

func TestDiskDiagDoesNotCombineNestedCaptures(t *testing.T) {
	for _, names := range [][]string{
		{"capture-a/log/kern.log", "capture-b/log/kern.log"},
		{"log/kern.log", "capture-b/log/kern.log"},
		{"capture-a/sysinfo.json", "capture-b/sysinfo.json"},
		{"capture-a/log/kern.log", "capture-b/sysinfo.json"},
	} {
		t.Run(names[0], func(t *testing.T) {
			root := t.TempDir()
			for _, name := range names {
				writeDiskDiagFixture(t, root, name, "2026-09-28T13:23:42+08:00 kernel: I/O error, dev sde, sector 0\n")
			}
			task := taskSession(nil)
			var warnings []string
			task.onWarning = func(s string) { warnings = append(warnings, s) }
			sections := buildDiskDiag(root, task)
			if len(sections) != 1 || diskDiagSection(sections, "硬盘诊断未生成") == nil {
				t.Error("不同采集根的磁盘诊断不应混合")
			}
			if notice := diskDiagSection(sections, "硬盘诊断未生成"); notice == nil || !strings.Contains(notice.RichHTML, "单独分析") {
				t.Error("报告需要持续提示硬盘诊断未生成及处理办法")
			}
			if len(warnings) != 1 || !strings.Contains(warnings[0], "多个") || !strings.Contains(warnings[0], "单独") {
				t.Fatalf("多采集根应提示单独分析，实际提示：%v", warnings)
			}
		})
	}
}

func TestDiskDiagPrefersDirectCapture(t *testing.T) {
	root := t.TempDir()
	writeDiskDiagFixture(t, root, "log/kern.log", "2026-09-28T13:23:42+08:00 kernel: I/O error, dev sda, sector 0\n")
	kw := diskDiagSection(buildDiskDiag(root), "内核异常")
	if kw == nil || kw.Count != 1 || len(kw.Files) != 1 || kw.Files[0].Name != "kern.log" {
		t.Fatalf("直接采集根应优先且不能混入嵌套来源：%+v", kw)
	}
}

func TestDiskDiagTimelineEscapesLogText(t *testing.T) {
	root := t.TempDir()
	writeDiskDiagFixture(t, root, "log/kern.log", "2026-09-28T13:23:42+08:00 kernel: I/O error, dev sda, sector 0 <script>alert(1)</script>\n")
	for _, kw := range buildDiskDiag(root) {
		if strings.Contains(kw.RichHTML, "<script>alert(1)</script>") {
			t.Fatalf("%s 未转义不可信日志内容", kw.Name)
		}
	}
}

func TestDiskDiagEvidenceFoldersRemainInsidePanel(t *testing.T) {
	for _, count := range []int{1, 301} {
		findings := make([]diagFinding, count)
		for i := range findings {
			findings[i] = diagFinding{File: "kern.log", Line: i + 1, Pattern: "error", Text: "evidence"}
		}
		kw := buildDiagEvidence("内核异常", findings)
		doc, err := html.Parse(strings.NewReader(kw.RichHTML))
		if err != nil {
			t.Fatal(err)
		}
		panels := reportElements(doc, "div", "disk-item")
		if len(panels) != 1 || len(reportElements(panels[0], "details", "fold-disk")) != 1 {
			t.Errorf("%d 条证据的日志折叠区不在磁盘诊断区域内", count)
		}
	}
}

func TestDiagEvidenceKeepsCountsAfterAddingFiles(t *testing.T) {
	kw := buildDiagEvidence("内核异常", []diagFinding{
		{File: "kern.log", Line: 1, Text: "first"},
		{File: "kern.log.1", Line: 2, Text: "second"},
		{File: "kern.log.2", Line: 3, Text: "third"},
		{File: "kern.log", Line: 4, Text: "fourth"},
	})
	if kw.Count != 4 || len(kw.Files) != 3 || kw.Files[0].Count != 2 || len(kw.Files[0].Issues) != 2 {
		t.Fatalf("新增文件引起切片扩容后丢失原文件的计数或证据：%+v", kw)
	}
	for _, want := range []string{"first", "second", "third", "fourth"} {
		if !strings.Contains(kw.RichHTML, want) {
			t.Errorf("报告丢失原文：%s", want)
		}
	}
}

func TestBootReportCountsShutdownMarkersNotShutdowns(t *testing.T) {
	path := filepath.Join(t.TempDir(), "report.html")
	input := reportHTMLInput{Boots: []BootEvent{
		{Time: "2026-10-09T00:16:58+08:00", Kind: "关机·重启", Detail: "已发起系统重启"},
		{Time: "2026-10-09T00:18:02+08:00", Kind: "关机·重启", Detail: "关机流程推进"},
		{Time: "2026-10-09T00:19:25+08:00", Kind: "开机", Detail: "内核启动"},
	}}
	if err := generateReport(path, input); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	report := string(data)
	if strings.Contains(report, "2 次关机·重启") || !strings.Contains(report, "2 条关机·重启标记") || !strings.Contains(report, "标记数不代表关机或重启次数") {
		t.Error("同一关机流程的多条标记不能计为多次关机")
	}
}
