package analyzer

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"golang.org/x/net/html"
)

func overviewGroup(node *html.Node) *html.Node {
	for node = node.Parent; node != nil; node = node.Parent {
		if strings.Contains(" "+reportAttr(node, "class")+" ", " overview-group ") {
			return node
		}
	}
	return nil
}

func TestDiskSmartDirectoryAlertsAndOverview(t *testing.T) {
	for _, tc := range []struct {
		name     string
		id       int
		raw      string
		wantFlag bool
	}{
		{"smart5", 5, "1", true}, {"smart197", 197, `"2"`, true},
		{"smart198", 198, "3", true}, {"smart199", 199, "154", true},
		{"zero", 199, "0", false}, {"missing", 199, "null", false}, {"invalid", 199, `"unknown"`, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			disk := DiskRow{Slot: "ata3", Name: "sdb", Serial: "DISK-A"}
			cell := smartCell([]SmartAttr{{ID: tc.id, Raw: json.RawMessage(tc.raw)}}, tc.id)
			switch tc.id {
			case 5:
				disk.Smart5 = cell
			case 197:
				disk.Smart197 = cell
			case 198:
				disk.Smart198 = cell
			case 199:
				disk.Smart199 = cell
			}
			path := filepath.Join(t.TempDir(), "report.html")
			if err := generateReport(path, reportHTMLInput{ReportLayout: "sidebar", Disks: []DiskRow{disk}}); err != nil {
				t.Fatal(err)
			}
			data, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			doc, err := html.Parse(strings.NewReader(string(data)))
			if err != nil {
				t.Fatal(err)
			}
			for _, target := range []struct{ class, title string }{{"nav-parent", "硬盘诊断"}, {"nav-child", "磁盘概况"}} {
				found := false
				for _, node := range reportElements(doc, "button", target.class) {
					if strings.HasPrefix(reportNodeText(node), target.title) {
						found = true
						if got := len(reportElements(node, "span", "nav-alert")) > 0; got != tc.wantFlag {
							t.Errorf("%s 红点 = %v, want %v", target.title, got, tc.wantFlag)
						}
					}
				}
				if !found {
					t.Errorf("缺少目录 %s", target.title)
				}
			}
			var panelID string
			for _, panel := range reportElements(doc, "section", "report-panel") {
				if reportAttr(panel, "data-title") == "磁盘概况" {
					panelID = reportAttr(panel, "id")
				}
			}
			var entries []*html.Node
			for _, entry := range reportElements(doc, "button", "overview-entry") {
				if strings.HasPrefix(reportAttr(entry, "data-target-anchor"), "report-disk-row-") {
					entries = append(entries, entry)
				}
			}
			if (len(entries) > 0) != tc.wantFlag || len(entries) > 1 {
				t.Fatalf("概览指标提示数量 = %d", len(entries))
			}
			if tc.wantFlag {
				group := overviewGroup(entries[0])
				if group == nil || !strings.Contains(" "+reportAttr(group, "class")+" ", " overview-group-major ") {
					t.Error("SMART 指标提示应放在重点关注")
				}
				text := reportNodeText(entries[0])
				for _, part := range []string{"ata3", "sdb", "DISK-A", "SMART " + strconv.Itoa(tc.id) + "：" + cell.Text} {
					if !strings.Contains(text, part) {
						t.Errorf("概览缺少 %q：%s", part, text)
					}
				}
				if panelID == "" || reportAttr(entries[0], "data-target-panel") != panelID {
					t.Fatal("概览未指向磁盘概况")
				}
				if reportAttr(entries[0], "data-target-anchor") != "report-disk-row-0" {
					t.Fatal("概览未关联对应的磁盘行")
				}
				foundRow := false
				for _, row := range reportElements(doc, "tr", "") {
					foundRow = foundRow || reportAttr(row, "id") == "report-disk-row-0" && strings.Contains(reportNodeText(row), "DISK-A")
				}
				if !foundRow {
					t.Fatal("磁盘概况缺少对应的行定位目标")
				}
			}
		})
	}
}

func TestNVMeWarningRemainsInOverviewWithoutSmartDirectoryAlert(t *testing.T) {
	path := filepath.Join(t.TempDir(), "report.html")
	disk := DiskRow{Nvme: true, Slot: "nvme0", Name: "nvme0n1", UnsafeSD: SmartCell{Text: "15", Bad: true}}
	if err := generateReport(path, reportHTMLInput{ReportLayout: "sidebar", Disks: []DiskRow{disk}}); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	doc, err := html.Parse(strings.NewReader(string(data)))
	if err != nil {
		t.Fatal(err)
	}
	for _, node := range reportElements(doc, "button", "nav-child") {
		if strings.HasPrefix(reportNodeText(node), "磁盘概况") && len(reportElements(node, "span", "nav-alert")) != 0 {
			t.Fatal("NVMe 不安全关机不应触发四项 SMART 的目录红点")
		}
	}
	var nvmeEntry *html.Node
	for _, entry := range reportElements(doc, "button", "overview-entry") {
		if strings.Contains(reportNodeText(entry), "不安全关机次数") && strings.Contains(reportNodeText(entry), "nvme0n1") && strings.Contains(reportNodeText(entry), "15") {
			nvmeEntry = entry
		}
	}
	if nvmeEntry == nil || overviewGroup(nvmeEntry) == nil || !strings.Contains(" "+reportAttr(overviewGroup(nvmeEntry), "class")+" ", " overview-group-major ") {
		t.Fatal("NVMe 概览提示应放在重点关注")
	}
}

func TestOverviewGroupsKeepCountsAndIndependentHiddenEntries(t *testing.T) {
	var items []overviewItem
	for _, group := range []struct {
		name  string
		count int
	}{{"重点关注", 3}, {"待核对", 4}, {"其他规则命中", 2}} {
		for i := 0; i < group.count; i++ {
			items = append(items, overviewItem{Group: group.name, Title: "item"})
		}
	}
	var out strings.Builder
	writeOverviewPanel(&out, reportHTMLInput{}, 0, 0, items)
	doc, err := html.Parse(strings.NewReader(out.String()))
	if err != nil {
		t.Fatal(err)
	}
	groups := reportElements(doc, "div", "overview-group")
	if len(groups) != 3 {
		t.Fatalf("所有非空分类均应显示标题，实际 %d 个", len(groups))
	}
	for i, want := range []struct {
		name, count string
		hidden      int
	}{{"重点关注", "3 项", 0}, {"待核对", "4 项", 1}, {"其他规则命中", "2 项", 2}} {
		group := groups[i]
		text := reportNodeText(group)
		if !strings.Contains(text, want.name) || !strings.Contains(text, want.count) {
			t.Errorf("分类标题或条目数缺失：%s", text)
		}
		hidden := 0
		for _, entry := range reportElements(group, "button", "overview-entry") {
			for _, attr := range entry.Attr {
				if attr.Key == "hidden" {
					hidden++
				}
			}
		}
		if hidden != want.hidden {
			t.Errorf("%s 隐藏条目数 = %d, want %d", want.name, hidden, want.hidden)
		}
		toggles := reportElements(group, "button", "overview-toggle")
		if want.hidden == 0 && len(toggles) != 0 || want.hidden > 0 && (len(toggles) != 1 || !strings.Contains(reportNodeText(toggles[0]), fmt.Sprintf("还有 %d 项%s", want.hidden, want.name))) {
			t.Errorf("%s 展开提示错误", want.name)
		}
	}
}

func TestOverviewShowsOtherGroupHeadersWhenMajorExceedsSix(t *testing.T) {
	var items []overviewItem
	for i := 0; i < 7; i++ {
		items = append(items, overviewItem{Group: "重点关注", Title: "major"})
	}
	items = append(items, overviewItem{Group: "待核对", Title: "check"}, overviewItem{Group: "其他规则命中", Title: "other"})
	var out strings.Builder
	writeOverviewPanel(&out, reportHTMLInput{}, 0, 0, items)
	doc, err := html.Parse(strings.NewReader(out.String()))
	if err != nil {
		t.Fatal(err)
	}
	groups := reportElements(doc, "div", "overview-group")
	if len(groups) != 3 {
		t.Fatal("重点关注超过六项时其他分类标题仍应显示")
	}
	for _, group := range groups {
		if len(reportElements(group, "button", "overview-toggle")) != 1 {
			t.Error("隐藏条目的每个分类都应有自己的展开入口")
		}
		for _, attr := range group.Attr {
			if attr.Key == "hidden" {
				t.Fatal("分类标题不应因前面的分类占满配额而隐藏")
			}
		}
	}
}

func TestOverviewDiskTargetsDistinguishSameIdentity(t *testing.T) {
	in := reportHTMLInput{ReportLayout: "sidebar", Disks: []DiskRow{
		{Nvme: true, Slot: "same", Name: "same", Serial: "same", UnsafeSD: SmartCell{Text: "15", Bad: true}},
		{Slot: "same", Name: "same", Serial: "same", Smart199: SmartCell{Text: "154", Bad: true}, Smart197: SmartCell{Text: "3", Bad: true}},
	}}
	path := filepath.Join(t.TempDir(), "report.html")
	if err := generateReport(path, in); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	doc, err := html.Parse(strings.NewReader(string(data)))
	if err != nil {
		t.Fatal(err)
	}
	entries := reportElements(doc, "button", "overview-entry")
	if len(entries) != 2 || !strings.Contains(reportNodeText(entries[1]), "多项 SMART 指标提示") || !strings.Contains(reportNodeText(entries[1]), "SMART 197：3") || !strings.Contains(reportNodeText(entries[1]), "SMART 199：154") {
		t.Fatal("同盘多个指标不应丢失，且不同盘不能合并")
	}
	for i, want := range []string{"15", "154"} {
		anchor := reportAttr(entries[i], "data-target-anchor")
		if anchor != fmt.Sprintf("report-disk-row-%d", i) {
			t.Fatalf("第 %d 块盘定位目标错误：%s", i, anchor)
		}
		found := false
		for _, row := range reportElements(doc, "tr", "") {
			found = found || reportAttr(row, "id") == anchor && strings.Contains(reportNodeText(row), want)
		}
		if !found {
			t.Fatalf("第 %d 块盘未定位到自己的行", i)
		}
	}
}

func TestOverviewPreservesSourceIdentityAndTargets(t *testing.T) {
	in := reportHTMLInput{ReportLayout: "sidebar", DeviceInfo: deviceInfo{Model: "NAS<&>"},
		MemoryInfo:    `<details class="fold-disk" id="memory-info"><summary>内存</summary></details>`,
		MemoryNotices: []memoryOverviewNotice{{Model: "RAM-A", Serial: "R1", Status: "未列入"}},
		Disks:         []DiskRow{{Name: "sda", Serial: "DISK-A", Smart197: SmartCell{Text: "1", Bad: true}}, {Name: "sdb", Serial: "DISK-B", Smart199: SmartCell{Text: "2", Bad: true}}},
		RAIDs:         []RAIDArray{{Name: "md0", Status: "U_", Total: 2}, {Name: "md1", Status: "U_", Total: 2}},
		Boots:         []BootEvent{{Time: "TIME-A", Abnormal: true, Risk: true}},
		DiskDiag:      []ReportKeyword{{Name: "数据库分析", Overview: []diskOverviewNotice{{Title: "SMART 检测失败", Detail: "DISK-A · 历史"}, {Title: "历史 SMART 关键属性提示", Detail: "DISK-B · 历史"}}}},
		Cats: []*CategoryResult{{Category: "lsblk", Total: 1, Rules: []*RuleResult{{Term: "NAME", Total: 1}}},
			{Category: "采集", Total: 1, Rules: []*RuleResult{{Term: "INFO-ONLY", Total: 1, Informational: true}}},
			{Category: "故障", Total: 3, Rules: []*RuleResult{{Term: "ERR-A", Result: "同名规则", Major: true, Total: 2, Groups: map[string]*MatchGroup{
				"a": {Dev: "ata1", Count: 1, First: Match{File: "first.log"}}, "b": {Dev: "ata2", Count: 1, First: Match{File: "second.log"}},
			}}, {Term: "ERR-B", Result: "同名规则", Total: 1}}}},
	}
	path := filepath.Join(t.TempDir(), "report.html")
	if err := generateReport(path, in); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	doc, err := html.Parse(strings.NewReader(string(data)))
	if err != nil {
		t.Fatal(err)
	}
	var home *html.Node
	for _, panel := range reportElements(doc, "section", "report-panel") {
		if reportAttr(panel, "id") == "report-overview" {
			home = panel
		}
	}
	if home == nil || strings.Contains(reportNodeText(home), "NAS<&>") {
		t.Fatal("概览不应显示设备型号")
	}
	text := reportNodeText(home)
	for _, value := range []string{"DISK-A", "DISK-B", "md0", "md1", "TIME-A", "RAM-A", "历史 SMART", "未列入"} {
		if !strings.Contains(text, value) {
			t.Fatalf("概览缺少原始身份或提示：%s", value)
		}
	}
	if strings.Contains(text, "INFO-ONLY") || strings.Contains(text, "块设备结构") {
		t.Fatal("信息采集被作为问题展示")
	}
	if strings.Contains(text, "疑似恶意关机服务") {
		t.Fatal("概览应沿用原开关机页面对同一事件的显示优先级")
	}
	entries := reportElements(home, "button", "overview-entry")
	if len(entries) != 10 || strings.Contains(text, "展开来源与定位") {
		t.Fatalf("概览应按规则显示入口且不显示来源展开项：%d", len(entries))
	}
	if len(reportElements(home, "div", "overview-group-major")) != 1 {
		t.Fatal("重点关注缺少严重程度样式")
	}
	if len(reportElements(home, "div", "report-statistics")) != 1 || len(reportElements(home, "div", "report-source")) != 1 {
		t.Fatal("概览缺少分析对象或统计")
	}
	for _, entry := range entries {
		id := reportAttr(entry, "data-target-panel")
		found := false
		for _, panel := range reportElements(doc, "section", "report-panel") {
			found = found || reportAttr(panel, "id") == id
		}
		if !found {
			t.Fatalf("概览目标不存在：%s", id)
		}
	}
	if len(reportElements(home, "button", "overview-toggle")) != 2 {
		t.Fatal("有隐藏项目的分类应各有独立展开入口")
	}
	for _, panel := range reportElements(doc, "section", "report-panel") {
		if reportAttr(panel, "data-title") == "同名规则" && (!strings.Contains(reportNodeText(panel), "first.log") || !strings.Contains(reportNodeText(panel), "second.log")) {
			// 同名规则有独立面板；仅多组规则需要保留两处来源。
			if strings.Contains(reportNodeText(panel), "ERR-A") {
				t.Fatal("规则面板缺少原始来源")
			}
		}
		if reportAttr(panel, "data-title") == "基本信息" {
			if len(reportElements(panel, "div", "report-source")) != 0 || len(reportElements(panel, "div", "report-statistics")) != 0 {
				t.Fatal("分析对象和统计不应在基本信息中重复")
			}
			if !strings.Contains(reportNodeText(panel), "NAS<&>") {
				t.Fatal("基本信息应保留设备型号")
			}
		}
	}
}

func TestOverviewInformationOnlyAndSingleLayout(t *testing.T) {
	in := reportHTMLInput{Cats: []*CategoryResult{{Category: "采集", Total: 1, Rules: []*RuleResult{{Term: "INFO-ONLY", Total: 1, Informational: true}}}}}
	for _, layout := range []string{"single", "sidebar"} {
		in.ReportLayout = layout
		path := filepath.Join(t.TempDir(), "report.html")
		if err := generateReport(path, in); err != nil {
			t.Fatal(err)
		}
		data, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		doc, err := html.Parse(strings.NewReader(string(data)))
		if err != nil {
			t.Fatal(err)
		}
		entries := reportElements(doc, "button", "overview-entry")
		if len(entries) != 0 {
			t.Fatal("信息采集不应生成概览项目")
		}
		if layout == "sidebar" && !strings.Contains(string(data), "未发现可汇总的诊断结果") {
			t.Fatal("缺少概览空状态")
		}
		if layout == "single" && (len(reportElements(doc, "button", "nav-overview")) != 0 || len(reportElements(doc, "div", "report-source")) != 1 || len(reportElements(doc, "div", "report-statistics")) != 1) {
			t.Fatal("单页布局发生变化")
		}
	}
}
