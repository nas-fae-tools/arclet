package analyzer

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestMCUVersionEvidenceAndUpgradeAdvice(t *testing.T) {
	root := t.TempDir()
	sample := "2026-10-02T18:25:13.446701+08:00 DH4300PLUS-6839 kernel: [    5.664723] mcu_dhx300plus 4-0015: mcu_ver:13"
	older := strings.Replace(sample, "2026-10-02", "2026-10-01", 1)
	lines := []string{
		sample,
		strings.Replace(older, "mcu_ver:13", "mcu_ver : 14", 1),
		strings.Replace(older, "mcu_ver:13", "mcu_ver:15", 1),
		strings.Replace(older, "mcu_ver:13", "MCU_VER:16", 1),
		strings.Replace(sample, "mcu_ver:13", "mcu_ver:", 1),
	}
	if err := os.WriteFile(filepath.Join(root, "syslog.1"), []byte(strings.Join(lines, "\n")+"\n"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "syslog.2"), []byte(older+"\n"), 0600); err != nil {
		t.Fatal(err)
	}
	defaults := builtinRulesForTest(t)
	cats, _, err := scan(root, defaults, 500)
	if err != nil || len(cats) != 1 || cats[0].Category != "系统日志" || len(cats[0].Rules) != 1 {
		t.Fatal("MCU 分类识别失败", cats, err)
	}
	rule := cats[0].Rules[0]
	if rule.Result != "MCU版本" || rule.Major || rule.Total != 1 || len(rule.Groups) != 1 || cats[0].Total != 1 {
		t.Fatalf("MCU 未仅保留最新一条记录：%+v", rule)
	}
	for _, group := range rule.Groups {
		if group.First.Time != "2026-10-02T18:25:13.446701+08:00" || group.First.Line != sample || group.First.LineNo != 1 || group.First.File != "syslog.1" {
			t.Fatalf("版本来源或时间被改写：%+v", group.First)
		}
	}
	report := filepath.Join(root, "report.html")
	applyMCUVersionAdvice(cats, "DH4300 Plus", defaults.diagnostics.MCU)
	if err := generateReport(report, reportHTMLInput{Version: "1.0.0", Input: root, Root: root, Cats: cats, NASModel: "DH4300 Plus"}); err != nil {
		t.Fatal(err)
	}
	html, err := os.ReadFile(report)
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{sample, "syslog.1 : 1", "MCU 版本过低（当前 13，建议升级至 15）", "旧版 MCU 可能触发内核空指针，导致系统卡死、需断电恢复，并存在硬盘损坏风险。升级系统至 1.17 前，正常关机并取出硬盘后再升级。", "系统日志（1）", `<span class="cnt">1 条</span>`, `class="fold-disk fault mcu-version"`, `class="fic">⚠`, `<span>重大规则命中</span> <strong>1</strong>`} {
		if !strings.Contains(string(html), want) {
			t.Fatal("报告缺少原始证据或升级提示", want)
		}
	}
	if strings.Count(string(html), sample) != 1 || strings.Contains(string(html), older) || strings.Contains(string(html), "mcu_ver : 14") || strings.Contains(string(html), "mcu_ver:15") || strings.Contains(string(html), "MCU_VER:16") || strings.Contains(string(html), "末次") {
		t.Fatal("报告仍重复展示 MCU 历史记录或首末时间")
	}
	for _, model := range []string{"DXP4800", "DH2300", "DH4300", ""} {
		applyMCUVersionAdvice(cats, model, defaults.diagnostics.MCU)
		if err := generateReport(report, reportHTMLInput{Version: "1.0.0", Input: root, Root: root, Cats: cats, NASModel: model}); err != nil {
			t.Fatal(err)
		}
		html, _ := os.ReadFile(report)
		if !strings.Contains(string(html), "MCU版本") || strings.Contains(string(html), "建议升级至 15") || strings.Contains(string(html), "当前最新版本：15") || strings.Contains(string(html), "内核空指针") || strings.Contains(string(html), `class="fold-disk fault`) || strings.Contains(string(html), "重大规则命中") {
			t.Fatal("其它或未知型号错误使用 DH4300 Plus 升级提示", model)
		}
	}
}

func TestMCUVersionLatestByTime(t *testing.T) {
	syslogTime := time.Now().Format("Jan _2")
	for _, tc := range []struct {
		name   string
		files  map[string][]string
		want   string
		file   string
		lineNo int
	}{
		{
			name: "same-version-out-of-order",
			files: map[string][]string{"syslog": {
				"2026-10-02T18:25:13+08:00 kernel: mcu_ver:13",
				"2026-10-02T18:27:13+08:00 kernel: mcu_ver:13",
				"2026-10-02T18:26:13+08:00 kernel: mcu_ver:13",
			}},
			want: "2026-10-02T18:27:13+08:00 kernel: mcu_ver:13", file: "syslog", lineNo: 2,
		},
		{
			name: "rotated-file-and-lower-version",
			files: map[string][]string{
				"syslog":   {"2026-10-02T18:25:13+08:00 kernel: mcu_ver:16"},
				"syslog.2": {"2026-10-03T18:25:13+08:00 kernel: mcu_ver : 14", "2026-10-01T18:25:13+08:00 kernel: mcu_ver:15"},
			},
			want: "2026-10-03T18:25:13+08:00 kernel: mcu_ver : 14", file: "syslog.2", lineNo: 1,
		},
		{
			name: "timezone-offset",
			files: map[string][]string{
				"syslog":   {"2026-10-02T18:25:13+08:00 kernel: mcu_ver:13"},
				"syslog.1": {"2026-10-02T11:25:13+0000 kernel: MCU_VER:15"},
			},
			want: "2026-10-02T11:25:13+0000 kernel: MCU_VER:15", file: "syslog.1", lineNo: 1,
		},
		{
			name: "fractional-seconds",
			files: map[string][]string{"syslog": {
				"2026-10-02T18:25:13.100001+08:00 kernel: mcu_ver:13",
				"2026-10-02T18:25:13.100002+08:00 kernel: mcu_ver:15",
				"2026-10-02T18:25:13.1+08:00 kernel: mcu_ver:16",
			}},
			want: "2026-10-02T18:25:13.100002+08:00 kernel: mcu_ver:15", file: "syslog", lineNo: 2,
		},
		{
			name: "timestamp-without-zone",
			files: map[string][]string{"syslog": {
				"2026-10-02T18:27:13 kernel: mcu_ver:13",
				"2026-10-02T18:25:13 kernel: mcu_ver:16",
			}},
			want: "2026-10-02T18:27:13 kernel: mcu_ver:13", file: "syslog", lineNo: 1,
		},
		{
			name: "syslog-timestamp",
			files: map[string][]string{"syslog": {
				syslogTime + " 18:27:13 kernel: mcu_ver:13",
				syslogTime + " 18:25:13 kernel: mcu_ver:16",
			}},
			want: syslogTime + " 18:27:13 kernel: mcu_ver:13", file: "syslog", lineNo: 1,
		},
		{
			name: "undated-record-does-not-replace-dated-record",
			files: map[string][]string{
				"syslog":   {"kernel: mcu_ver:16"},
				"syslog.1": {"2026-10-02T18:25:13+08:00 kernel: mcu_ver:13"},
			},
			want: "2026-10-02T18:25:13+08:00 kernel: mcu_ver:13", file: "syslog.1", lineNo: 1,
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			root := t.TempDir()
			for file, lines := range tc.files {
				if err := os.WriteFile(filepath.Join(root, file), []byte(strings.Join(lines, "\n")+"\n"), 0600); err != nil {
					t.Fatal(err)
				}
			}
			cfg := builtinRulesForTest(t)
			// 上限为 1 时也必须比较全部命中，不能让较新的版本落进溢出桶。
			cats, _, err := scan(root, cfg, 1)
			if err != nil || len(cats) != 1 || len(cats[0].Rules) != 1 {
				t.Fatal("MCU 扫描失败", cats, err)
			}
			rule := cats[0].Rules[0]
			if rule.Total != 1 || cats[0].Total != 1 || len(rule.Groups) != 1 || rule.Exceeded {
				t.Fatalf("MCU 记录未收敛为一条：%+v", rule)
			}
			for _, group := range rule.Groups {
				if group.Count != 1 || group.First.Line != tc.want || group.First.File != tc.file || group.First.LineNo != tc.lineNo {
					t.Fatalf("未保留最新日志及其来源：%+v，期望 %s : %d %s", group, tc.file, tc.lineNo, tc.want)
				}
			}
		})
	}
}

func TestMCUVersionAdvice(t *testing.T) {
	config := builtinRulesForTest(t).diagnostics.MCU
	group := &MatchGroup{}
	result := &RuleResult{Term: mcuVersionTerm, Result: "MCU版本", Total: 1, Groups: map[string]*MatchGroup{mcuVersionTerm: group}}
	cats := []*CategoryResult{{Category: "系统日志", Rules: []*RuleResult{result}, Total: 1}}
	for _, tc := range []struct {
		model string
		line  string
		major bool
		want  string
	}{
		{"DH4300 Plus", "mcu_ver:13", true, "内核空指针"},
		{"dh4300plus", "mcu_ver : 14", true, "正常关机并取出硬盘后再升级。"},
		{"UGREEN DH4300PLUS", "mcu_ver:15", false, "已是最新版本。"},
		{"DH4300+", "MCU_VER:16", false, "日志版本高于当前已知最新版本"},
		{"DH4300 Plus", "mcu_ver:14", true, "硬盘损坏风险"},
		{"DXP4800", "mcu_ver:13", false, ""},
		{"DH2300", "mcu_ver:13", false, ""},
		{"DH4300", "mcu_ver:13", false, ""},
		{"", "mcu_ver:13", false, ""},
		{"DH4300 Plus", "mcu_ver:", false, ""},
		{"DH4300 Plus", "mcu_ver:-1", false, ""},
		{"DH4300 Plus", "mcu_ver:999999999999999999999999999999", false, ""},
	} {
		t.Run(tc.model+"/"+tc.line, func(t *testing.T) {
			group.First.Line = tc.line
			applyMCUVersionAdvice(cats, tc.model, config)
			if result.Major != tc.major || catHasMajor(cats[0]) != tc.major {
				t.Fatalf("重大异常状态错误：%+v", result)
			}
			if tc.want == "" && group.Advice != "" || !strings.Contains(group.Advice, tc.want) {
				t.Fatalf("升级提示错误：%s", group.Advice)
			}
			if tc.major {
				if !strings.HasPrefix(result.Result, "MCU 版本过低（当前 ") || !strings.HasSuffix(result.Result, "，建议升级至 15）") {
					t.Fatalf("低版本标题错误：%s", result.Result)
				}
			} else if result.Result != "MCU版本" {
				t.Fatalf("旧告警标题未清除：%s", result.Result)
			}
		})
	}
	group.First.Line = "mcu_ver:13"
	applyMCUVersionAdvice(cats, "DH4300 Plus", config)
	applyMCUVersionAdvice(cats, "DH4300 Plus", nil)
	if result.Major || result.Result != "MCU版本" || group.Advice != "" {
		t.Fatalf("规则缺失时旧告警未清除：%+v，%s", result, group.Advice)
	}
}

func TestMCUVersionAnalysisGeneratesReport(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	for _, tc := range []struct {
		latest int
		older  int
		major  bool
	}{
		{13, 15, true},
		{14, 16, true},
		{15, 13, false},
		{16, 14, false},
	} {
		t.Run(fmt.Sprintf("latest-%d", tc.latest), func(t *testing.T) {
			root := t.TempDir()
			if err := os.WriteFile(filepath.Join(root, "discovery_serv.log"), []byte(`{"type":"DH4300 Plus"}`), 0600); err != nil {
				t.Fatal(err)
			}
			latest := fmt.Sprintf("2026-10-03T18:25:13.446701+08:00 kernel: mcu_ver:%d", tc.latest)
			older := fmt.Sprintf("2026-10-02T18:25:13.446701+08:00 kernel: mcu_ver:%d", tc.older)
			writeGzip(t, filepath.Join(root, "syslog.gz"), []byte(latest+"\n"+older+"\n"))
			result, err := Analyze(context.Background(), Options{Target: root})
			if err != nil {
				t.Fatal(err)
			}
			data, err := os.ReadFile(result.ReportPath)
			if err != nil {
				t.Fatal(err)
			}
			report := string(data)
			if strings.Count(report, latest) != 1 || strings.Contains(report, older) || strings.Contains(report, "重大规则命中") != tc.major || strings.Contains(report, "内核空指针") != tc.major || strings.Contains(report, `class="fold-disk fault mcu-version"`) != tc.major {
				t.Fatal("压缩日志分析未按最新版本展示证据及告警")
			}
		})
	}
}
