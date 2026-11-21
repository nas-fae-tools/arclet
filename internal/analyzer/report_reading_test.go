package analyzer

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"golang.org/x/net/html"
)

func TestBlockDeviceReportShowsCompleteOriginalFirst(t *testing.T) {
	root := t.TempDir()
	raw := "\n采集原文\nNAME MAJ:MIN RM SIZE RO TYPE MOUNTPOINTS\n" +
		strings.Repeat("└─sda1  8:1  0  1T  0 part /data\n", 610) + "<script>完整尾部 & end</script>\n"
	sources := map[string]string{
		"capture&copy/cmd/lsblk.log": raw,
		"capture-2/lsblk.log":        "NAME SIZE TYPE\nnvme0n1 2T disk\n",
	}
	for path, text := range sources {
		writeDiskDiagFixture(t, root, path, text)
	}
	writeDiskDiagFixture(t, root, "report/lsblk.log", "NAME 不应读取旧报告目录\n")
	result, err := Analyze(context.Background(), Options{Target: root})
	if err != nil {
		t.Fatal(err)
	}
	if result.Issues != len(sources) {
		t.Fatalf("移动展示不能改变扫描命中统计：%+v", result)
	}
	data, err := os.ReadFile(result.ReportPath)
	if err != nil {
		t.Fatal(err)
	}
	doc, err := html.Parse(strings.NewReader(string(data)))
	if err != nil {
		t.Fatal(err)
	}
	var section *html.Node
	for _, h := range reportElements(doc, "h2", "") {
		if reportAttr(h, "id") == "diskdiag" {
			section = h.Parent
		}
	}
	if section == nil {
		t.Fatal("只有 lsblk 文件时也应生成硬盘诊断章节")
	}
	folds := reportElements(section, "details", "fold-disk")
	if len(folds) == 0 || reportNodeText(reportElements(folds[0], "summary", "")[0]) != "块设备信息" {
		t.Fatal("块设备信息应为硬盘诊断第一项，标题不再附带 NAME")
	}
	block := folds[0]
	for _, attr := range block.Attr {
		if attr.Key == "open" {
			t.Error("块设备信息应默认收起")
		}
	}
	if len(reportElements(block, "details", "")) != 1 || len(reportElements(block, "div", "match")) != 0 || len(reportElements(block, "script", "")) != 0 {
		t.Error("完整原文不应再次折叠、截断或执行日志中的 HTML")
	}
	panels := reportElements(block, "div", "block-device-source")
	if len(panels) != len(sources) {
		t.Fatalf("每份采集应独立显示来源和完整原文：%d", len(panels))
	}
	for _, panel := range panels {
		path := reportNodeText(reportElements(panel, "div", "loc")[0])
		pre := reportElements(panel, "pre", "block-device-raw")
		if len(pre) != 1 || reportNodeText(pre[0]) != sources[path] {
			t.Errorf("%s 原文缺失或发生变化", path)
		}
	}
	for _, link := range reportElements(doc, "nav", "toc") {
		text := reportNodeText(link)
		if strings.Contains(text, "lsblk") || !strings.Contains(text, "硬盘诊断") {
			t.Errorf("导航应保留硬盘诊断并移除重复分类：%s", text)
		}
	}
	if strings.Contains(string(data), `<h2 id="cat`) {
		t.Error("旧 lsblk 分类不应重复渲染")
	}
}

// 关注入口只引用已有证据；零规则命中也不能漏掉 SMART 和异常关机提醒。
func TestReportAttentionUsesExistingFindings(t *testing.T) {
	for _, tc := range []struct {
		name  string
		input reportHTMLInput
		links map[string]string
	}{
		{name: "无提醒"},
		{
			name: "已有重大规则与独立诊断",
			input: reportHTMLInput{
				Cats: []*CategoryResult{{Category: "系统日志", Total: 9, Rules: []*RuleResult{
					{Term: "old", Major: true},
					{Term: "error", Total: 9, Major: true},
				}}},
				Disks: []DiskRow{
					{Nvme: true, Name: "nvme0n1", UnsafeSD: SmartCell{Text: "1", Bad: true}},
					{Name: "sda", Smart199: SmartCell{Text: "23", Bad: true}},
				},
				Boots: []BootEvent{{Abnormal: true}, {Abnormal: true}, {}},
			},
			links: map[string]string{"#rule-0-1": "重大规则命中 1 项", "#disk-nvme-0": "SMART 指标提醒 2 块", "#boot-records": "异常关机证据 2 条"},
		},
		{
			name:  "零规则命中仍保留SMART",
			input: reportHTMLInput{Disks: []DiskRow{{Name: "sda", Smart5: SmartCell{Text: "2", Bad: true}, Smart197: SmartCell{Text: "1", Bad: true}}}},
			links: map[string]string{"#disk-hdd-0": "SMART 指标提醒 1 块"},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			doc := readingReport(t, tc.input)
			attention := reportElements(doc, "div", "report-attention")
			if len(tc.links) == 0 {
				if len(attention) != 0 {
					t.Fatal("无提醒时不应显示关注摘要或推断设备健康")
				}
				return
			}
			if len(attention) != 1 {
				t.Fatal("缺少紧凑关注入口")
			}
			ids := map[string]bool{}
			for _, el := range reportElements(doc, "", "") {
				if id := reportAttr(el, "id"); id != "" {
					if ids[id] {
						t.Errorf("报告锚点重复：%s", id)
					}
					ids[id] = true
				}
			}
			links := reportElements(attention[0], "a", "")
			if len(links) != len(tc.links) {
				t.Fatalf("关注项数量错误：%d", len(links))
			}
			for _, link := range links {
				href := reportAttr(link, "href")
				if reportNodeText(link) != tc.links[href] || !ids[strings.TrimPrefix(href, "#")] {
					t.Errorf("关注项未指向真实证据或统计含义改变：%s %s", href, reportNodeText(link))
				}
			}
		})
	}
}

// 表格和标题必须属于同一搜索章节，模板则始终保留；原文含 HTML 也只能作为文本展示。
func TestReportReadingSearchBoundariesAndEvidence(t *testing.T) {
	input := reportHTMLInput{
		Disks: []DiskRow{{Name: "sda", Serial: "SN<&>"}},
		RAIDs: []RAIDArray{{Name: "md0"}}, BasicInfo: "工单内容",
		Cats: []*CategoryResult{{Category: "系统日志", Total: 1, Rules: []*RuleResult{{Term: "error", Total: 1,
			Groups: map[string]*MatchGroup{"one": {Count: 1, First: Match{File: "logs/a.log", LineNo: 7, Line: "<script>证据</script>", Context: []string{"完整上下文"}}}},
		}}}},
	}
	doc := readingReport(t, input)
	sections := reportElements(doc, "section", "report-section")
	if len(sections) != 4 {
		t.Fatalf("磁盘、RAID、系统与问题分类应各自管理搜索可见性：%d", len(sections))
	}
	for _, section := range sections {
		if len(reportElements(section, "h2", "")) == 0 {
			t.Error("搜索章节缺少正文标题")
		}
	}
	if len(reportElements(doc, "div", "report-tools")) != 1 || len(reportElements(doc, "input", "")) != 1 {
		t.Error("搜索入口应与章节导航一同提前展示")
	}
	for _, el := range reportElements(doc, "", "") {
		if reportAttr(el, "id") == "q" && reportAttr(el, "aria-label") == "" {
			t.Error("搜索入口缺少明确的可访问名称")
		}
	}
	matches := reportElements(doc, "div", "match")
	if len(matches) != 1 || !strings.Contains(reportNodeText(matches[0]), "logs/a.log : 7") || !strings.Contains(reportNodeText(matches[0]), "<script>证据</script>") || !strings.Contains(reportNodeText(matches[0]), "完整上下文") {
		t.Fatal("证据复制入口必须保留完整来源及转义后的原文")
	}
	if len(reportElements(matches[0], "button", "evidence-copy")) != 1 || len(reportElements(matches[0], "script", "")) != 0 {
		t.Error("缺少本条证据复制入口，或原文被当作脚本执行")
	}
}

func readingReport(t *testing.T, input reportHTMLInput) *html.Node {
	t.Helper()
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
	return doc
}
