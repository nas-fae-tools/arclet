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

func TestSinglePageReportRetainsContentAndNavigation(t *testing.T) {
	input := reportHTMLInput{
		Input: "sample.tgz", DeviceInfo: deviceInfo{SN: "NAS-TEST"},
		Disks:     []DiskRow{{Name: "sda", Serial: "DISK-TEST"}, {Name: "nvme0n1", Nvme: true, Serial: "NVME-TEST"}},
		RAIDs:     []RAIDArray{{Name: "md-test", Level: "RAID1", Total: 2, Status: "UU"}},
		BasicInfo: "工单<&>\n</textarea>", AfterSalesInfo: "售后测试",
		MemoryInfo: `<details class="fold-disk" id="memory-info"><summary>内存</summary><p>MEMORY-TEST</p></details>`,
		AppVerRows: `<table><tr><td>APP-TEST</td></tr></table>`,
		DiskDiag: []ReportKeyword{
			{Name: "数据库分析", RichHTML: `<p>HISTORY-TEST</p>`},
			{Name: "完整SMART记录", RichHTML: `<p>ATTR-TEST</p>`},
		},
		Boots: []BootEvent{{Time: "2026-10-18", Kind: "开机", Abnormal: true}},
		Cats:  []*CategoryResult{{Category: "系统日志", Total: 1, Rules: []*RuleResult{{Term: "error", Result: "读取错误", Total: 1}}}},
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
	for _, want := range []string{"NAS-TEST", "DISK-TEST", "NVME-TEST", "md-test", "MEMORY-TEST", "APP-TEST", "HISTORY-TEST", "ATTR-TEST", "2026-10-18", "读取错误", "工单&lt;&amp;&gt;", "售后测试", `<input id="q" type="search"`} {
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
	ids := map[string]bool{}
	for _, element := range reportElements(doc, "", "") {
		if id := reportAttr(element, "id"); id != "" {
			ids[id] = true
		}
	}
	toc := reportElements(doc, "div", "toc")
	if len(toc) != 1 {
		t.Fatal("单页报告应保留目录")
	}
	for _, link := range reportElements(toc[0], "a", "") {
		if target := strings.TrimPrefix(reportAttr(link, "href"), "#"); !ids[target] {
			t.Errorf("目录目标不存在：%s", target)
		}
	}
}
