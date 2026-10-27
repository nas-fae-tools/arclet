package analyzer

import (
	"context"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"golang.org/x/net/html"
)

func reportElements(n *html.Node, tag, class string) []*html.Node {
	var nodes []*html.Node
	var walk func(*html.Node)
	walk = func(n *html.Node) {
		if n.Type == html.ElementNode && (tag == "" || n.Data == tag) && (class == "" || strings.Contains(" "+reportAttr(n, "class")+" ", " "+class+" ")) {
			nodes = append(nodes, n)
		}
		for child := n.FirstChild; child != nil; child = child.NextSibling {
			walk(child)
		}
	}
	walk(n)
	return nodes
}

func reportAttr(n *html.Node, key string) string {
	for _, attr := range n.Attr {
		if attr.Key == key {
			return attr.Val
		}
	}
	return ""
}

func reportNodeText(n *html.Node) string {
	if n.Type == html.TextNode {
		return n.Data
	}
	var b strings.Builder
	for child := n.FirstChild; child != nil; child = child.NextSibling {
		b.WriteString(reportNodeText(child))
	}
	return b.String()
}

func TestReportSidebarKeepsIndependentContent(t *testing.T) {
	input := reportHTMLInput{
		Input: "sample.tgz", DeviceInfo: deviceInfo{SN: "NAS-TEST"},
		Disks:     []DiskRow{{Name: "sda", Serial: "DISK-TEST"}, {Name: "nvme0n1", Nvme: true, Serial: "NVME-TEST"}},
		RAIDs:     []RAIDArray{{Name: "md-test", Level: "RAID1", Total: 2, Status: "UU"}},
		BasicInfo: "工单<&>\n</textarea>", AfterSalesInfo: "售后测试",
		MemoryInfo: `<details class="fold-disk" id="memory-info"><summary>内存<span class="memory-warn">待核对</span></summary><table><tr><td>MEMORY-TEST</td></tr></table><details class="memory-raw"><summary>原始 DMI</summary><pre>DMI-TEST</pre></details></details>`,
		AppVerRows: `<table><tr><td>APP-TEST</td></tr></table>`,
		DiskDiag: []ReportKeyword{
			{Name: "数据库分析", RichHTML: `<p>HISTORY-TEST</p>`},
			{Name: "完整SMART记录", RichHTML: `<p>ATTR-TEST</p>`},
			{Name: "故障时间线", RichHTML: `<p>TIMELINE-TEST</p>`},
		},
		Boots: []BootEvent{{Time: "2026-10-18", Kind: "开机", Abnormal: true}},
		Cats: []*CategoryResult{
			{Category: "lsblk", Total: 1, Rules: []*RuleResult{{Term: "NAME", Result: "块设备信息", Total: 1}}},
			{Category: "控制面板", Total: 2, Rules: []*RuleResult{
				{Term: "dns", Result: "网络不可达，请检查网络和DNS设置", Total: 1},
				{Term: "other", Result: "自定义<规则>", Total: 1, Major: true},
			}},
		},
	}
	var docs []*html.Node
	for _, layout := range []string{"single", "sidebar"} {
		input.ReportLayout = layout
		path := filepath.Join(t.TempDir(), "report.html")
		if err := generateReport(path, input); err != nil {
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
		docs = append(docs, doc)
		searchInputs := 0
		for _, element := range reportElements(doc, "input", "") {
			if reportAttr(element, "id") == "q" {
				searchInputs++
			}
		}
		if layout == "sidebar" && searchInputs != 0 || layout == "single" && searchInputs != 1 {
			t.Fatalf("布局 %s 的搜索框数量错误：%d", layout, searchInputs)
		}
		if reportTemplateText(t, string(data), "sysinfoText") != input.BasicInfo {
			t.Fatal("模板转义后内容丢失")
		}
	}
	for _, tag := range []string{"table", "textarea"} {
		a, b := reportElements(docs[0], tag, ""), reportElements(docs[1], tag, "")
		if len(a) != len(b) {
			t.Fatalf("%s 数量变化：%d -> %d", tag, len(a), len(b))
		}
		var aText, bText []string
		for i := range a {
			aText = append(aText, reportNodeText(a[i]))
			bText = append(bText, reportNodeText(b[i]))
		}
		sort.Strings(aText)
		sort.Strings(bText)
		for i := range aText {
			if aText[i] != bText[i] {
				t.Fatalf("%s 内容变化", tag)
			}
		}
	}
	panels := map[string]*html.Node{}
	parents := reportElements(docs[1], "button", "nav-parent")
	if len(parents) != 4 {
		t.Fatal("报告目录分组缺失")
	}
	var diskGroupID, systemGroupID string
	for _, parent := range parents {
		if reportAttr(parent, "aria-expanded") != "true" {
			t.Fatal("一级目录没有默认展开")
		}
		if strings.HasPrefix(reportNodeText(parent), "硬盘诊断") {
			diskGroupID = reportAttr(parent, "aria-controls")
		}
		if strings.HasPrefix(reportNodeText(parent), "系统信息") {
			systemGroupID = reportAttr(parent, "aria-controls")
		}
		if strings.HasPrefix(reportNodeText(parent), "lsblk") {
			t.Fatal("lsblk 不应单独作为一级目录")
		}
		if strings.HasPrefix(reportNodeText(parent), "工单售后") {
			t.Fatal("工单售后不应单独作为一级目录")
		}
	}
	var diskGroup, systemGroup *html.Node
	for _, group := range reportElements(docs[1], "div", "nav-children") {
		if reportAttr(group, "id") == diskGroupID {
			diskGroup = group
		}
		if reportAttr(group, "id") == systemGroupID {
			systemGroup = group
		}
	}
	if diskGroup == nil {
		t.Fatal("缺少硬盘诊断目录")
	}
	for _, title := range []string{"磁盘概况", "块设备信息"} {
		found := false
		for _, leaf := range reportElements(diskGroup, "button", "nav-child") {
			found = found || strings.HasPrefix(reportNodeText(leaf), title)
		}
		if !found {
			t.Errorf("硬盘诊断下缺少独立入口：%s", title)
		}
	}
	if systemGroup == nil {
		t.Fatal("缺少系统信息目录")
	}
	for _, title := range []string{"工单模板", "售后模板"} {
		found := false
		for _, leaf := range reportElements(systemGroup, "button", "nav-child") {
			found = found || strings.HasPrefix(reportNodeText(leaf), title)
		}
		if !found {
			t.Errorf("系统信息下缺少独立入口：%s", title)
		}
	}
	for _, panel := range reportElements(docs[1], "section", "report-panel") {
		title := reportAttr(panel, "data-title")
		if panels[title] != nil {
			t.Fatalf("重复面板：%s", title)
		}
		panels[title] = panel
	}
	for title, marker := range map[string]string{
		"基本信息": "NAS-TEST", "应用版本": "APP-TEST",
		"磁盘概况": "DISK-TEST", "RAID 状态": "md-test", "块设备信息": "NAME",
		"SMART 检测历史": "HISTORY-TEST", "完整 SMART 属性": "ATTR-TEST", "故障时间线": "TIMELINE-TEST",
		"工单模板": "工单<&>", "售后模板": "售后测试", "开关机记录": "2026-10-18",
		"网络不可达，请检查网络和DNS设置": "dns", "自定义<规则>": "other",
	} {
		panel := panels[title]
		if panel == nil || !strings.Contains(reportNodeText(panel), marker) {
			t.Fatalf("独立面板 %s 缺少 %s", title, marker)
		}
		if len(reportElements(panel, "section", "report-panel")) != 1 {
			t.Fatalf("面板意外嵌套：%s", title)
		}
	}
	if reportAttr(panels["块设备信息"], "data-source") != "lsblk" {
		t.Fatal("块设备信息未保留原始分类")
	}
	if panels["内存信息"] != nil {
		t.Fatal("内存信息不应生成独立面板")
	}
	for _, marker := range []string{"MEMORY-TEST", "DMI-TEST", "待核对"} {
		if !strings.Contains(reportNodeText(panels["基本信息"]), marker) {
			t.Fatalf("基本信息缺少内存内容：%s", marker)
		}
	}
	memoryLeaves := 0
	for _, leaf := range reportElements(docs[1], "button", "nav-child") {
		if reportNodeText(leaf) == "内存信息" {
			memoryLeaves++
			if reportAttr(leaf, "aria-controls") != reportAttr(panels["基本信息"], "id") || reportAttr(leaf, "data-scroll-target") != "memory-info" {
				t.Fatal("内存目录应定位到基本信息面板的内存区域")
			}
		}
	}
	if memoryLeaves != 1 {
		t.Fatal("有内存信息时应有唯一的内存目录入口")
	}
	if strings.Contains(reportNodeText(panels["SMART 检测历史"]), "ATTR-TEST") {
		t.Fatal("检测历史与完整属性被合并")
	}
	for _, leaf := range reportElements(docs[1], "button", "nav-child") {
		found := false
		target := reportAttr(leaf, "data-panel")
		if target == "" {
			target = reportAttr(leaf, "aria-controls")
		}
		for _, panel := range panels {
			found = found || reportAttr(panel, "id") == target
		}
		if !found {
			t.Fatal("目录指向不存在的内容")
		}
	}
}

func TestReportSidebarEmptyGroupsAndOptions(t *testing.T) {
	path := filepath.Join(t.TempDir(), "report.html")
	if err := generateReport(path, reportHTMLInput{ReportLayout: "sidebar"}); err != nil {
		t.Fatal(err)
	}
	data, _ := os.ReadFile(path)
	doc, _ := html.Parse(strings.NewReader(string(data)))
	if len(reportElements(doc, "button", "nav-parent")) != 1 || len(reportElements(doc, "section", "report-panel")) != 2 {
		t.Fatal("无数据仍生成了空目录")
	}
	if !strings.Contains(reportNodeText(doc), "未发现可汇总的诊断结果") {
		t.Fatal("无诊断结果时缺少概览空状态")
	}
	if len(reportElements(doc, "details", "fold-disk")) != 0 {
		t.Fatal("无内存数据时生成了空区域")
	}
	for _, leaf := range reportElements(doc, "button", "nav-child") {
		if reportNodeText(leaf) == "内存信息" {
			t.Fatal("无内存数据时不应生成内存目录")
		}
	}
	if !strings.Contains(string(data), "未命中规则，不代表设备无故障。") {
		t.Fatal("无命中提示丢失")
	}
	if _, err := Analyze(context.Background(), Options{Target: t.TempDir(), ReportLayout: "invalid"}); err == nil {
		t.Fatal("无效布局未拒绝")
	}
}

func TestReportSidebarDoesNotMergeEqualRuleTitles(t *testing.T) {
	path := filepath.Join(t.TempDir(), "report.html")
	input := reportHTMLInput{ReportLayout: "sidebar", Cats: []*CategoryResult{{
		Category: `自定义 "<分类>`, Total: 2,
		Rules: []*RuleResult{{Term: "FIRST-TERM", Result: "相同标题", Total: 1}, {Term: "SECOND-TERM", Result: "相同标题", Total: 1}},
	}}}
	if err := generateReport(path, input); err != nil {
		t.Fatal(err)
	}
	data, _ := os.ReadFile(path)
	doc, _ := html.Parse(strings.NewReader(string(data)))
	var rules []*html.Node
	for _, panel := range reportElements(doc, "section", "report-panel") {
		if reportAttr(panel, "data-title") == "相同标题" {
			rules = append(rules, panel)
		}
	}
	if len(rules) != 2 || reportAttr(rules[0], "id") == reportAttr(rules[1], "id") {
		t.Fatal("同名规则被合并或共用面板 ID")
	}
	if !strings.Contains(reportNodeText(rules[0]), "FIRST-TERM") || strings.Contains(reportNodeText(rules[0]), "SECOND-TERM") {
		t.Fatal("不同规则混入同一面板")
	}
	if reportAttr(rules[0], "data-source") != input.Cats[0].Category {
		t.Fatal("自定义分类转义后丢失来源")
	}
}

func TestReportFileLabelUsesShortestDistinctSuffix(t *testing.T) {
	files := []reportFileLink{{Name: "root/a/kern.log"}, {Name: "root/b/kern.log"}, {Name: "root/log/syslog"}}
	for _, tc := range []struct{ name, want string }{
		{"root/a/kern.log", "a/kern.log"}, {"root/b/kern.log", "b/kern.log"}, {"root/log/syslog", "syslog"},
	} {
		if got := reportFileLabel(tc.name, files); got != tc.want {
			t.Errorf("%s: got %q, want %q", tc.name, got, tc.want)
		}
	}
}

func TestDiagEvidenceReportsPartialAndFullyOmittedFiles(t *testing.T) {
	var findings []diagFinding
	for _, file := range []struct {
		name  string
		count int
	}{{"a.log", 299}, {"b.log", 3}, {"c.log", 4}} {
		for i := 1; i <= file.count; i++ {
			findings = append(findings, diagFinding{File: file.name, Source: file.name, Line: i, Pattern: "error", Text: "evidence"})
		}
	}
	result := buildDiagEvidence("内核异常", findings)
	if result.Count != 306 || len(result.SidebarFiles) != 3 || strings.Contains(result.SidebarHTML, "明细仅展示最新") || !strings.Contains(result.SidebarHTML, "最多展示 300 条明细，其余 6 条省略") {
		t.Fatal("来源计数或总截断提示错误")
	}
	if strings.Contains(result.RichHTML, "evidence-omitted") || !strings.Contains(result.RichHTML, "明细仅展示最新 300 条") {
		t.Fatal("单页布局内容不应改变")
	}
	doc, err := html.Parse(strings.NewReader(result.SidebarHTML))
	if err != nil {
		t.Fatal(err)
	}
	for _, detail := range reportElements(doc, "details", "fold-disk") {
		text := reportNodeText(detail)
		switch reportAttr(detail, "data-report-file") {
		case "a.log":
			if strings.Contains(text, "已省略") {
				t.Error("完整显示的文件不应提示省略")
			}
		case "b.log":
			if !strings.Contains(text, "本文件展示 1 条，另 2 条已省略") {
				t.Error("部分展示的文件缺少准确省略数")
			}
		case "c.log":
			if !strings.Contains(text, "该文件明细已省略，请查阅原日志") {
				t.Error("全部省略的文件缺少提示")
			}
		}
	}
}

func TestDiagEvidenceKeepsSameNamedSourcesSeparateInSidebar(t *testing.T) {
	findings := []diagFinding{
		{File: "kern.log", Source: "kern.log", Line: 1, Pattern: "error", Text: "first"},
		{File: "kern.log", Source: "log/kern.log", Line: 2, Pattern: "error", Text: "second"},
		{File: "kern.log", Source: "kern.log", Line: 3, Pattern: "error", Text: "third"},
	}
	result := buildDiagEvidence("内核异常", findings)
	if len(result.Files) != 1 || result.Files[0].Name != "kern.log" || result.Files[0].Count != 3 || result.Count != 3 {
		t.Fatalf("单页来源或计数改变：%+v", result.Files)
	}
	if len(result.SidebarFiles) != 2 || result.SidebarFiles[0].Name != "kern.log" || result.SidebarFiles[0].Count != 2 || result.SidebarFiles[1].Name != "log/kern.log" || result.SidebarFiles[1].Count != 1 {
		t.Fatalf("左右布局来源或计数错误：%+v", result.SidebarFiles)
	}
	doc, err := html.Parse(strings.NewReader(result.SidebarHTML))
	if err != nil {
		t.Fatal(err)
	}
	for _, file := range result.SidebarFiles {
		found := false
		for _, detail := range reportElements(doc, "details", "fold-disk") {
			found = found || reportAttr(detail, "data-report-file") == file.Name
		}
		if !found {
			t.Errorf("缺少日志文件定位目标：%s", file.Name)
		}
	}
}

func TestReportSidebarFileHierarchyUsesExactSources(t *testing.T) {
	diag := buildDiagEvidence("内核异常", []diagFinding{{File: "disk/one.log", Line: 3, Text: "disk evidence"}})
	in := reportHTMLInput{ReportLayout: "sidebar", DiskDiag: []ReportKeyword{diag}, Cats: []*CategoryResult{{Category: "原始分类", Total: 3, Rules: []*RuleResult{{
		Term: "error", Result: "原始规则", Total: 3, Major: true, Groups: map[string]*MatchGroup{"g": {
			Count: 3, First: Match{File: "a/same.log", LineNo: 1, Line: "first"}, Last: Match{File: "c/same.log", LineNo: 9, Line: "last"},
			Sources: map[string]int{"a/same.log": 1, "b/same.log": 5, "c/same.log": 9},
		}},
	}}}}}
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
	panels := map[string]*html.Node{}
	for _, panel := range reportElements(doc, "section", "report-panel") {
		panels[reportAttr(panel, "id")] = panel
	}
	files := reportElements(doc, "button", "nav-file")
	if len(files) != 4 {
		t.Fatalf("文件目录数量错误：%d", len(files))
	}
	for _, leaf := range files {
		name := reportAttr(leaf, "data-report-file")
		panel := panels[reportAttr(leaf, "aria-controls")]
		if panel == nil {
			t.Fatalf("文件目录目标面板缺失：%s", name)
		}
		found := false
		for _, node := range reportElements(panel, "", "") {
			if reportAttr(node, "data-report-file") == name {
				found = true
			}
		}
		if !found {
			t.Fatalf("文件目录缺少同名来源定位：%s", name)
		}
	}
	if !strings.Contains(reportNodeText(doc), "b/same.log : 5") {
		t.Fatal("中间来源位置丢失")
	}
	if !strings.Contains(string(data), `data-group="原始分类"`) {
		t.Fatal("原始规则分类丢失")
	}
}
