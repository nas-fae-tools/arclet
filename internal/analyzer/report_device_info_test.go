package analyzer

import (
	"encoding/base64"
	"fmt"
	"html"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"
)

// 顶部身份与模板必须来自同一次采集，不依赖磁盘解析成功，也不能借用磁盘 SN 或设备名称。
func TestReportDeviceOverviewIdentity(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	for _, tc := range []struct {
		name, model, sysinfo, wantModel, wantSN, wantVersion string
		disks                                                bool
	}{
		{name: "complete_without_disks", model: "UGREEN DXP4800PLUS", sysinfo: `{"sn":"NAS-SN-123","systemVersion":"1.11.0","disk":{"devices":[]}}`, wantModel: "DXP4800 Plus", wantSN: "NAS-SN-123", wantVersion: "1.11.0"},
		{name: "with_disk", model: "DXP4800 Plus", sysinfo: `{"sn":"NAS-SN-456","systemVersion":"1.11.0","disk":{"devices":[{"disk_info":{"serial":"DISK-OTHER","name":"/dev/sda","slot":"ata1"}}]}}`, wantModel: "DXP4800 Plus", wantSN: "NAS-SN-456", wantVersion: "1.11.0", disks: true},
		{name: "model_only", model: "DXP4800", wantModel: "DXP4800", wantSN: "未采集", wantVersion: "未采集"},
		{name: "sn_only", sysinfo: `{"sn":"NAS-SN-789","deviceName":"DXP4800 Plus"}`, wantModel: "未识别", wantSN: "NAS-SN-789", wantVersion: "未采集"},
		{name: "nested_disk_sn_first", sysinfo: `{"disk":{"sn":"DISK-WRONG"},"sn":"NAS-TOP-LEVEL"}`, wantModel: "未识别", wantSN: "NAS-TOP-LEVEL", wantVersion: "未采集"},
		{name: "missing_identity", wantModel: "未识别", wantSN: "未采集", wantVersion: "未采集"},
		{name: "invalid_disk_structure", model: "DXP4800", sysinfo: `{"sn":"NAS-SN-INVALID-DISK","systemVersion":"1.11.0","disk":{"devices":"invalid"}}`, wantModel: "DXP4800", wantSN: "NAS-SN-INVALID-DISK", wantVersion: "1.11.0"},
		{name: "html_characters", model: "DXP4800", sysinfo: `{"sn":"NAS<&></section><script>bad()</script>","systemVersion":"1.11<&>"}`, wantModel: "DXP4800", wantSN: "NAS<&></section><script>bad()</script>", wantVersion: "1.11<&>"},
		{name: "json_escapes", model: "DXP4800", sysinfo: `{"sn":"NAS\"\u003c&\u003e","systemVersion":"1.11\u002e0"}`, wantModel: "DXP4800", wantSN: `NAS"<&>`, wantVersion: "1.11.0"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			files := map[string]string{
				"ctl_serv.log":   `2026-10-26 12:00:00 {"uglink":"NEW\u003c&\u003e-ID"}`,
				"ctl_serv.log.1": `2026-10-25 12:00:00 {"uglink":"OLD-ID"}`,
			}
			if tc.sysinfo != "" {
				files["sysinfo.json"] = tc.sysinfo
			}
			if tc.model != "" {
				files["kern.log"] = "kernel: DMI: " + tc.model + "\n"
			}
			report := diagnosticReport(t, diagnosticFixture(t, tc.model, files), Options{})
			overview := reportDeviceOverview(t, report)
			for label, want := range map[string]string{
				"NAS 型号": tc.wantModel, "设备 SN": tc.wantSN, "系统版本": tc.wantVersion, "UGlink ID": "NEW<&>-ID",
			} {
				if got := reportDeviceField(t, overview, label); got != want {
					t.Errorf("%s: got %q, want %q", label, got, want)
				}
			}
			if strings.Contains(overview, "<script>") || strings.Contains(overview, "DISK-OTHER") || strings.Contains(overview, "OLD-ID") {
				t.Fatal("顶部身份包含未转义内容、磁盘 SN 或过期 UGlink")
			}
			position := strings.Index(report, `id="device-info"`)
			if position < strings.Index(report, "<h1>") || position > strings.Index(report, `<div class="report-actions">`) || position > strings.Index(report, `<div class="summary">`) {
				t.Fatal("设备概览未位于标题之后、报告操作和问题统计之前")
			}
			if got := strings.Contains(report, `id="disksec"`); got != tc.disks {
				t.Fatalf("磁盘章节显示错误：got %v, want %v", got, tc.disks)
			}
			if regexp.MustCompile(`<p\b[^>]*>NAS型号：`).MatchString(report) || strings.Contains(overview, `id="memory-info"`) {
				t.Fatal("整机摘要仍重复展示，或无 DMI 时生成了内存项")
			}
			// 复用本次完整分析核对两份模板，不再为相同身份边界另跑一组报告。
			model, sn, version := tc.wantModel, tc.wantSN, tc.wantVersion
			if model == "未识别" {
				model = ""
			}
			if sn == "未采集" {
				sn = ""
			}
			if version == "未采集" {
				version = ""
			}
			ticket := reportTemplateText(t, report, "sysinfoText")
			for _, want := range []string{"固件版本：" + version + "\n", "NAS型号：" + model + "\n", "设备SN: " + sn + "\n", "UGlinkID：NEW<&>-ID\n", "【操作步骤】", "【实际结果】", "【预期结果】", "详见附件信息或日志"} {
				if !strings.Contains(ticket, want) {
					t.Errorf("工单模板缺少内容或与顶部身份不一致：%q", want)
				}
			}
			wantAfterSales := fmt.Sprintf("麻烦您提供以下信息，这边创建诊断单，请您联系购买平台客服发送诊断单号审核\n\n购买平台/店铺名称：\n订单号：\n收件人：\n联系方式：\n寄回地址：\n设备型号：%s\n设备SN号：%s", model, sn)
			if got := reportTemplateText(t, report, "afterSalesText"); got != wantAfterSales {
				t.Errorf("售后模板内容错误\ngot:  %q\nwant: %q", got, wantAfterSales)
			}
		})
	}
}

func TestDeviceIdentityConflictDoesNotChooseLastFile(t *testing.T) {
	root := diagnosticFixture(t, "", map[string]string{
		"sysinfo.json":     `{"sn":"NAS-A"}`,
		"sysinfo-old.json": `{"sn":"NAS-B"}`,
	})
	if device := extractDeviceInfo(root, ""); device.SN != "" {
		t.Fatal("冲突设备身份不能自动用于云端查询", device.SN)
	}
}

func TestReportDeviceOverviewMissingUGlinkAndRetainsMCU(t *testing.T) {
	root := diagnosticFixture(t, "DH4300 Plus", map[string]string{
		"syslog": "2026-10-26T12:00:00+08:00 kernel: mcu_ver:13\n",
	})
	report := diagnosticReport(t, root, Options{})
	// 浏览器多报告标签依靠来源名区分，复用本次完整分析检查标题传递。
	if want := "<title>系统日志分析报告 · " + html.EscapeString(filepath.Base(root)) + "</title>"; !strings.Contains(report, want) {
		t.Fatalf("报告标题未带上来源目录名：%q", want)
	}
	overview := reportDeviceOverview(t, report)
	if got := reportDeviceField(t, overview, "UGlink ID"); got != "未采集" {
		t.Fatalf("未采集的 UGlink 显示错误：%q", got)
	}
	if strings.Contains(strings.ToLower(overview), "mcu") || !strings.Contains(report, "MCU 版本过低（当前 13，建议升级至 15）") || !strings.Contains(report, "内核空指针") || !strings.Contains(report, "系统日志（1）") {
		t.Fatal("顶部加入 MCU，或原有 MCU 证据、建议和统计被修改")
	}
}

func TestReportMastheadDetailsAndStatistics(t *testing.T) {
	in := reportHTMLInput{
		Version: "v1.0.18", BuildDate: "2026-10-26",
		Input: filepath.Join("D:\\日志 & 副本", "diag_<NAS>.tgz"), Root: "D:\\日志 & 副本\\diag_<NAS>",
		Files: 123, Elapsed: 2 * time.Second, Ignored: 456,
		Cats: []*CategoryResult{{Category: "系统日志", Total: 3, Rules: []*RuleResult{{Term: "error", Total: 3}}}},
	}
	path := filepath.Join(t.TempDir(), "report.html")
	if err := generateReport(path, in); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	report := string(data)
	if want := "<title>系统日志分析报告 · " + html.EscapeString(filepath.Base(in.Root)) + "</title>"; !strings.Contains(report, want) {
		t.Fatal("标题未采用日志根目录名或未转义")
	}
	parts := regexp.MustCompile(`(?s)<header class="report-header">(.*?)</header>`).FindStringSubmatch(report)
	if len(parts) != 2 {
		t.Fatal("顶部未整合为报告抬头")
	}
	header := parts[1]
	for _, want := range []string{
		"v1.0.18", `aria-controls="report-details" aria-expanded="false"`,
		`<div id="report-details" class="report-details" hidden>`,
		`<dd id="folderPath">` + html.EscapeString(in.Root) + `</dd>`,
		html.EscapeString(in.Input), "构建日期", in.BuildDate, "456 行", "123", "2s",
		`<strong class="num">1</strong><span>命中分类</span>`, `<strong class="num">1</strong><span>命中规则</span>`, `<strong class="num">3</strong><span>规则命中记录</span>`,
		`onclick="copyText('folderPath')"`, `href="../"`, "打开日志目录",
	} {
		if !strings.Contains(header, want) {
			t.Errorf("报告抬头缺少元信息、统计或操作：%s", want)
		}
	}
	source := regexp.MustCompile(`(?s)<div class="source-name">(.*?)</div>`).FindStringSubmatch(header)
	if len(source) != 2 || !strings.Contains(source[1], html.EscapeString(filepath.Base(in.Input))) || strings.Contains(source[1], html.EscapeString(in.Input)) {
		t.Fatal("分析对象应常显完整名称，完整路径仅放在详情中")
	}
	if strings.Contains(header, `class="stat"`) || strings.Contains(header, `id="device-info-title"`) {
		t.Fatal("报告抬头仍有独立设备标题或统计卡片")
	}
}

func TestReportSourceAction(t *testing.T) {
	output := filepath.Join(t.TempDir(), "日志, 解压")
	source := output + ".tgz"
	wantLink := "ugreen-nasdiag-report://locate-source/" + base64.RawURLEncoding.EncodeToString([]byte(output)) + "/" + base64.RawURLEncoding.EncodeToString([]byte(source))
	for _, test := range []struct {
		name, source string
		installed    bool
		locate, copy bool
	}{
		{"安装版压缩包", source, true, true, false},
		{"安装版目录", "", true, false, false},
		{"旧版压缩包", source, false, false, true},
	} {
		t.Run(test.name, func(t *testing.T) {
			var header strings.Builder
			writeReportHeader(&header, reportHTMLInput{Input: source, Root: output, ReportFolderLink: test.installed, ReportSource: test.source}, 0, 0)
			text := header.String()
			if strings.Contains(text, "定位日志包") != test.locate || strings.Contains(text, wantLink) != test.locate || strings.Contains(text, "复制路径") != test.copy || !strings.Contains(text, "打开日志目录") {
				t.Fatal("报告抬头未显示对应的来源操作")
			}
		})
	}
}

func reportDeviceOverview(t *testing.T, report string) string {
	t.Helper()
	parts := regexp.MustCompile(`(?s)<section id="device-info"[^>]*>(.*?)</section>`).FindStringSubmatch(report)
	if len(parts) != 2 || strings.Count(report, `id="device-info"`) != 1 {
		t.Fatal("报告应包含唯一的顶部设备概览")
	}
	return parts[1]
}

func reportDeviceField(t *testing.T, overview, label string) string {
	t.Helper()
	parts := regexp.MustCompile(`<dt>` + regexp.QuoteMeta(label) + `</dt>\s*<dd[^>]*>(.*?)</dd>`).FindStringSubmatch(overview)
	if len(parts) != 2 {
		t.Fatalf("顶部设备概览缺少字段 %s", label)
	}
	return html.UnescapeString(parts[1])
}
