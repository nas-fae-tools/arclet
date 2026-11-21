package analyzer

import (
	"os"
	"path/filepath"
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

// 宽表格必须在卡片内独立滚动，避免被折叠区裁切；同一表格不能套多层滚动容器。
func assertReportTableScrollContainers(t *testing.T, tables []*html.Node) {
	t.Helper()
	if len(tables) == 0 {
		t.Fatal("验收数据没有生成表格")
	}
	for _, table := range tables {
		if table.Parent == nil || reportAttr(table.Parent, "class") != "table-scroll" {
			t.Errorf("表格缺少独立滚动容器：%s", reportNodeText(table))
			continue
		}
		for parent := table.Parent.Parent; parent != nil; parent = parent.Parent {
			if strings.Contains(" "+reportAttr(parent, "class")+" ", " table-scroll ") {
				t.Error("表格出现嵌套滚动容器")
			}
		}
	}
}

func TestSinglePageReportRetainsContentAndNavigation(t *testing.T) {
	input := reportHTMLInput{
		Input: "sample.tgz", DeviceInfo: deviceInfo{SN: "NAS-TEST"},
		Disks: []DiskRow{
			{Name: "sda", Serial: "DISK-TEST<&>", Smart199: SmartCell{Text: "9999", Bad: true}},
			{Name: "nvme0n1", Nvme: true, Serial: "NVME-TEST<&>"},
		},
		RAIDs:     []RAIDArray{{Name: "md-test", Level: "RAID1", Total: 2, Status: "UU"}},
		BasicInfo: "工单<&>\n</textarea>", AfterSalesInfo: "售后测试",
		MemoryInfo: `<details class="fold-disk" id="memory-info"><summary>内存</summary><p>MEMORY-TEST</p></details>`,
		AppVerRows: `<table><tr><td>APP-TEST</td></tr></table>`,
		DiskDiag: []ReportKeyword{
			{Name: "数据库分析", RichHTML: `<p>HISTORY-TEST</p>`},
			{Name: "完整SMART记录", RichHTML: `<p>ATTR-TEST</p>`},
		},
		Boots: []BootEvent{{Time: "2026-10-18", Kind: "开机", Abnormal: true}},
		Cats:  []*CategoryResult{{Category: "系统日志", Total: 1, Rules: []*RuleResult{{Term: "error", Result: "读取错误", Total: 1, Major: true}}}},
	}
	path := filepath.Join(t.TempDir(), "report.html")
	if err := generateReport(path, input); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	report := string(data)
	for _, want := range []string{"NAS-TEST", "DISK-TEST&lt;&amp;&gt;", "NVME-TEST&lt;&amp;&gt;", `<span class="bad">9999</span>`, "md-test", "MEMORY-TEST", "APP-TEST", "HISTORY-TEST", "ATTR-TEST", "2026-10-18", "读取错误", "工单&lt;&amp;&gt;", "售后测试", `<input id="q" type="search"`} {
		if !strings.Contains(report, want) {
			t.Errorf("单页报告丢失内容或搜索入口：%s", want)
		}
	}
	for _, removed := range []string{`class="report-sidebar"`, `class="report-panel"`, `id="report-overview"`} {
		if strings.Contains(report, removed) {
			t.Errorf("单页报告残留已移除布局：%s", removed)
		}
	}
	doc, err := html.Parse(strings.NewReader(report))
	if err != nil {
		t.Fatal(err)
	}
	tables := reportElements(doc, "table", "disktbl")
	if len(tables) != 3 {
		t.Fatalf("HDD、NVMe 和 RAID 表格数量错误：%d", len(tables))
	}
	notes := reportElements(doc, "p", "metric-note")
	if len(notes) != 3 {
		t.Fatalf("HDD、NVMe 和 RAID 应各保留一条标题提示，实际 %d", len(notes))
	}
	raidHeadings := reportElements(notes[2].Parent, "h2", "")
	if len(raidHeadings) != 1 || reportAttr(raidHeadings[0], "id") != "raidsec" || !strings.Contains(reportNodeText(notes[2]), "mdstat.log") {
		t.Error("RAID 来源与降级说明应紧邻 RAID 标题")
	}
	assertReportTableScrollContainers(t, tables)
	assertReportTableScrollContainers(t, reportElements(doc, "table", "smart-table"))
	ids := map[string]bool{}
	for _, element := range reportElements(doc, "", "") {
		if id := reportAttr(element, "id"); id != "" {
			ids[id] = true
		}
	}
	toc := reportElements(doc, "nav", "toc")
	if len(toc) != 1 {
		t.Fatal("单页报告应包含唯一的语义化章节导航")
	}
	if reportAttr(toc[0], "aria-label") != "报告章节" {
		t.Error("章节导航缺少可访问名称")
	}
	tools := reportElements(doc, "div", "report-tools")
	if len(tools) != 1 {
		t.Fatal("章节导航和搜索应位于同一个吸顶工具区")
	}
	previous := tools[0].PrevSibling
	for previous != nil && previous.Type == html.TextNode {
		previous = previous.PrevSibling
	}
	if previous == nil || previous.Data != "header" {
		t.Error("章节导航应紧接设备抬头，位于正文之前")
	}
	for _, link := range reportElements(toc[0], "a", "") {
		if target := strings.TrimPrefix(reportAttr(link, "href"), "#"); !ids[target] {
			t.Errorf("目录目标不存在：%s", target)
		}
		if reportAttr(link, "href") == "#cat0" && (reportAttr(link, "class") != "fault" || reportNodeText(link) != "系统日志（1）") {
			t.Error("章节导航丢失故障标记或分类命中计数")
		}
	}
}

func TestDiskSmartTablesStayInsideScrollContainers(t *testing.T) {
	root := diagnosticFixture(t, "DXP4800 Plus", map[string]string{
		"sysinfo.json": `{"disk":{"devices":[{"disk_info":{"name":"sda","model":"LONG-MODEL-01234567890123456789","serial":"LONG-SERIAL-01234567890123456789","slot":"ata1"},"smart_info":{"report":[{"name":"UDMA_CRC_Error_Count","raw":9999}]}}]}}`,
	})
	sections := buildDiskDiag(root)
	for _, name := range []string{"诊断结论", "硬盘CRC与介质属性", "sysinfo SMART"} {
		t.Run(name, func(t *testing.T) {
			markup := extractDiskSmart(root)
			if name != "sysinfo SMART" {
				section := diskDiagSection(sections, name)
				if section == nil {
					t.Fatal("未生成诊断章节")
				}
				markup = section.RichHTML
			}
			doc, err := html.Parse(strings.NewReader(markup))
			if err != nil {
				t.Fatal(err)
			}
			assertReportTableScrollContainers(t, reportElements(doc, "table", "smart-table"))
			if !strings.Contains(reportNodeText(doc), "LONG-MODEL-01234567890123456789") {
				t.Error("滚动容器中的型号丢失或被截断")
			}
		})
	}
}

// 目录与正文需使用相同的出现条件和顺序，应用版本兜底也不能链接到已省略的空分类。
func TestReportNavigationMatchesRenderedSections(t *testing.T) {
	for _, tc := range []struct {
		name    string
		input   reportHTMLInput
		targets []string
	}{
		{name: "无可选章节", targets: []string{"device-info"}},
		{
			name: "磁盘阵列和系统信息",
			input: reportHTMLInput{
				Disks: []DiskRow{{Name: "nvme0n1", Nvme: true}}, RAIDs: []RAIDArray{{Name: "md0"}},
				DiskDiag:  []ReportKeyword{{Name: "完整SMART记录", RichHTML: "<p>原始记录</p>"}},
				BasicInfo: "工单",
			},
			targets: []string{"device-info", "disksec", "raidsec", "diskdiag", "sysinfo"},
		},
		{
			name: "应用中心保留正文位置",
			input: reportHTMLInput{
				AppVerRows: "<table><tr><td>应用版本</td></tr></table>",
				Cats: []*CategoryResult{
					{Category: "系统<&>日志", Total: 2, Rules: []*RuleResult{{Term: "error", Total: 2}}},
					{Category: "空分类"},
					{Category: "应用中心", Total: 1, Rules: []*RuleResult{{Term: "app", Total: 1}}},
				},
			},
			targets: []string{"device-info", "cat0", "cat2"},
		},
		{
			name: "无应用分类时版本位于末尾",
			input: reportHTMLInput{
				AppVerRows: "<table><tr><td>应用版本</td></tr></table>",
				Cats:       []*CategoryResult{{Category: "系统日志", Total: 1, Rules: []*RuleResult{{Term: "error", Total: 1}}}},
			},
			targets: []string{"device-info", "cat0", "appcenter"},
		},
		{
			name: "空应用分类仍保留版本兜底",
			input: reportHTMLInput{
				AppVerRows: "<table><tr><td>应用版本</td></tr></table>",
				Cats:       []*CategoryResult{{Category: "应用中心"}},
			},
			targets: []string{"device-info", "appcenter"},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "report.html")
			if err := generateReport(path, tc.input); err != nil {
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
			tocs := reportElements(doc, "nav", "toc")
			if len(tocs) != 1 {
				t.Fatal("报告缺少唯一章节导航")
			}
			links := reportElements(tocs[0], "a", "")
			var targets []string
			for _, link := range links {
				targets = append(targets, strings.TrimPrefix(reportAttr(link, "href"), "#"))
			}
			if strings.Join(targets, ",") != strings.Join(tc.targets, ",") {
				t.Fatalf("目录内容或顺序错误：got %v, want %v", targets, tc.targets)
			}
			positions := map[string]int{}
			for index, element := range reportElements(doc, "", "") {
				if id := reportAttr(element, "id"); id != "" {
					if _, exists := positions[id]; exists {
						t.Fatalf("报告出现重复锚点：%s", id)
					}
					positions[id] = index
				}
			}
			last := -1
			for _, target := range targets {
				position, exists := positions[target]
				if !exists || position <= last {
					t.Fatalf("目录目标缺失或与正文顺序不符：%s", target)
				}
				last = position
			}
			if len(tc.input.Cats) > 0 && tc.input.Cats[0].Category == "系统<&>日志" && reportNodeText(links[1]) != "系统<&>日志（2）" {
				t.Error("目录分类文字转义后丢失原文")
			}
		})
	}
}
