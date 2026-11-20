package analyzer

import (
	"html"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"

	htmlparser "golang.org/x/net/html"
)

// 模板是可编辑的纯文本；日志中的 HTML 不能闭合编辑框或变成可执行脚本。
func TestReportTemplateEscapingAndAvailability(t *testing.T) {
	text := "中文<&>\n</textarea><script>window.templateInjected = true</script>"
	for _, test := range []struct {
		name               string
		ticket, afterSales string
	}{
		{name: "两份模板", ticket: text, afterSales: text},
		{name: "仅工单", ticket: text},
		{name: "仅售后", afterSales: text},
		{name: "无模板"},
	} {
		t.Run(test.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "report.html")
			if err := generateReport(path, reportHTMLInput{BasicInfo: test.ticket, AfterSalesInfo: test.afterSales}); err != nil {
				t.Fatal(err)
			}
			data, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			report := string(data)
			if test.ticket == "" && test.afterSales == "" {
				if strings.Contains(report, `id="infoTemplateTabs"`) || strings.Contains(report, `id="templateCopyButton"`) {
					t.Fatal("无模板时不应显示页签或复制入口")
				}
				return
			}
			if strings.Contains(report, text) {
				t.Fatal("模板内容未经转义，可闭合编辑框并注入脚本")
			}
			for id, want := range map[string]string{"sysinfoText": test.ticket, "afterSalesText": test.afterSales} {
				if want != "" && reportTemplateText(t, report, id) != want {
					t.Errorf("模板 %s 转义后丢失原文", id)
				}
			}
			if !strings.Contains(report, `<h2 id="sysinfo">`) || !strings.Contains(report, `<a href="#sysinfo">系统信息</a>`) {
				t.Fatal("可用模板未显示系统信息或目录入口")
			}
			doc, err := htmlparser.Parse(strings.NewReader(report))
			if err != nil {
				t.Fatal(err)
			}
			activeID := "sysinfo"
			if test.ticket == "" {
				activeID = "afterSales"
			}
			selected, panels := 0, 0
			for _, element := range reportElements(doc, "", "") {
				switch reportAttr(element, "role") {
				case "tab":
					if reportAttr(element, "aria-selected") == "true" {
						selected++
						if reportAttr(element, "id") != activeID+"Tab" || reportAttr(element, "tabindex") != "0" {
							t.Error("默认模板或键盘焦点入口错误")
						}
					}
				case "tabpanel":
					if reportAttr(element, "id") == activeID+"Panel" {
						panels++
						for _, attr := range element.Attr {
							if attr.Key == "hidden" {
								t.Error("默认模板正文被隐藏")
							}
						}
					}
				}
				if reportAttr(element, "id") == "templateCopyButton" && reportAttr(element, "data-text-id") != activeID+"Text" {
					t.Error("复制入口未指向默认模板")
				}
			}
			if selected != 1 || panels != 1 {
				t.Fatal("模板页签应只有一个默认选中项及其正文")
			}
		})
	}
}

func reportTemplateText(t *testing.T, report, id string) string {
	t.Helper()
	pattern := regexp.MustCompile(`<textarea\b[^>]*\bid="` + regexp.QuoteMeta(id) + `"[^>]*>([\s\S]*?)</textarea>`)
	match := pattern.FindStringSubmatch(report)
	if len(match) != 2 {
		t.Fatalf("报告缺少可编辑模板 %q", id)
	}
	return html.UnescapeString(match[1])
}
