package analyzer

import (
	"context"
	"fmt"
	"html"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"

	htmlparser "golang.org/x/net/html"
)

// 两份模板必须共用设备身份；整份 sysinfo 解析失败也不能丢掉工单已提取的 SN。
func TestReportTemplatesInitialContent(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	for _, test := range []struct {
		name, model, sn, wantModel string
		invalidDisk                bool
	}{
		{name: "完整信息", model: "UGREEN DXP4800PLUS", sn: "NAS-SN-123", wantModel: "DXP4800 Plus"},
		{name: "仅型号", model: "UGREEN DXP4800", wantModel: "DXP4800"},
		{name: "仅SN", sn: "NAS-SN-456"},
		{name: "缺少设备身份"},
		{name: "特殊字符", model: "UGREEN DXP4800", sn: "NAS<&SN", wantModel: "DXP4800"},
		{name: "磁盘结构异常", model: "UGREEN DXP4800", sn: "NAS-SN-789", wantModel: "DXP4800", invalidDisk: true},
	} {
		t.Run(test.name, func(t *testing.T) {
			root := t.TempDir()
			kern := "kernel: no hardware model\n"
			if test.model != "" {
				kern = "kernel: DMI: " + test.model + "\n"
			}
			disk := `{"devices":[{"disk_info":{"serial":"DISK-SN-OTHER"}}]}`
			if test.invalidDisk {
				disk = `{"devices":"invalid"}`
			}
			sysinfo := fmt.Sprintf(`{"sn":"%s","deviceName":"用户自定义设备名","systemVersion":"1.11.0","disk":%s}`, test.sn, disk)
			for name, content := range map[string]string{"kern.log": kern, "sysinfo.json": sysinfo} {
				if err := os.WriteFile(filepath.Join(root, name), []byte(content), 0o600); err != nil {
					t.Fatal(err)
				}
			}
			result, err := Analyze(context.Background(), Options{Target: root})
			if err != nil {
				t.Fatal(err)
			}
			data, err := os.ReadFile(result.ReportPath)
			if err != nil {
				t.Fatal(err)
			}
			ticket := reportTemplateText(t, string(data), "sysinfoText")
			for _, want := range []string{"固件版本：1.11.0", "NAS型号：" + test.wantModel + "\n", "设备SN: " + test.sn + "\n", "【操作步骤】", "【实际结果】", "【预期结果】", "详见附件信息或日志"} {
				if !strings.Contains(ticket, want) {
					t.Errorf("工单模板缺少原有内容 %q", want)
				}
			}
			want := fmt.Sprintf("麻烦您提供以下信息，这边创建诊断单，请您联系购买平台客服发送诊断单号审核\n\n购买平台/店铺名称：\n订单号：\n收件人：\n联系方式：\n寄回地址：\n设备型号：%s\n设备SN号：%s", test.wantModel, test.sn)
			if got := reportTemplateText(t, string(data), "afterSalesText"); got != want {
				t.Errorf("售后模板内容错误\ngot:  %q\nwant: %q", got, want)
			}
		})
	}
}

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
