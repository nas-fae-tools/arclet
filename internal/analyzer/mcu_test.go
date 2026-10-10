package analyzer

import (
	"bytes"
	"context"
	"encoding/json"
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
	cfg := &Config{}
	defaults := builtinRulesForTest(t)
	ensureMCUVersionRule(cfg, defaults)
	cats, _, err := scan(root, cfg, 500)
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
	for _, want := range []string{sample, "syslog.1 : 1", "MCU版本：13；当前最新版本：15。需要升级至15。", "系统日志（1）", `<span class="cnt">1 条</span>`} {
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
		if !strings.Contains(string(html), "MCU版本") || strings.Contains(string(html), "需要升级至15") || strings.Contains(string(html), "当前最新版本：15") {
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
			cfg := &Config{}
			ensureMCUVersionRule(cfg, builtinRulesForTest(t))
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
	rule := builtinRulesForTest(t).diagnostics.MCU
	for _, tc := range []struct {
		line string
		want string
	}{
		{"mcu_ver:13", "需要升级至15。"},
		{"mcu_ver : 14", "需要升级至15。"},
		{"mcu_ver:15", "已是最新版本。"},
		{"MCU_VER:16", "日志版本高于当前已知最新版本"},
	} {
		if advice := mcuVersionAdvice("DH4300 Plus", tc.line, rule); !strings.Contains(advice, tc.want) {
			t.Fatalf("%s 的升级提示错误：%s", tc.line, advice)
		}
	}
}

func TestMCURuleUpgradePreservesExternalFileAndCustomRule(t *testing.T) {
	for _, custom := range []bool{false, true} {
		t.Run(map[bool]string{false: "old", true: "custom"}[custom], func(t *testing.T) {
			t.Setenv("APPDATA", t.TempDir())
			cfg := Config{Files: []FileGroup{{Name: "syslog", Category: "系统日志", Keywords: []Keyword{{Term: "existing", Result: "用户规则"}}}}}
			if custom {
				cfg.Files[0].Keywords = append(cfg.Files[0].Keywords, Keyword{Term: "mcu_ver:", Result: "自定义 MCU", Advice: "用户建议", ContextLines: 2})
			}
			dir := filepath.Join(os.Getenv("APPDATA"), "ugreen-Log-Analyzer")
			if err := os.MkdirAll(dir, 0700); err != nil {
				t.Fatal(err)
			}
			file := filepath.Join(dir, "rules.json")
			before, _ := json.Marshal(cfg)
			if err := os.WriteFile(file, before, 0600); err != nil {
				t.Fatal(err)
			}
			loaded, source, err := loadRules()
			if err != nil || source != file || len(loaded.Files[0].Keywords) != 2 {
				t.Fatal("规则未补齐或重复", loaded, source, err)
			}
			ensureMCUVersionRule(loaded, builtinRulesForTest(t))
			if len(loaded.Files[0].Keywords) != 2 {
				t.Fatal("重复加载产生重复规则")
			}
			if custom && loaded.Files[0].Keywords[1] != cfg.Files[0].Keywords[1] {
				t.Fatal("用户 MCU 规则被覆盖")
			}
			after, _ := os.ReadFile(file)
			if !bytes.Equal(before, after) {
				t.Fatal("磁盘上的外部规则被改写")
			}
		})
	}
}

func TestMCUVersionAnalysisGeneratesReport(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "discovery_serv.log"), []byte(`{"type":"DH4300 Plus"}`), 0600); err != nil {
		t.Fatal(err)
	}
	latest := "2026-10-03T18:25:13.446701+08:00 kernel: mcu_ver:13"
	writeGzip(t, filepath.Join(root, "syslog.gz"), []byte(latest+"\n2026-10-02T18:25:13.446701+08:00 kernel: mcu_ver:15\n"))
	result, err := Analyze(context.Background(), Options{Target: root})
	if err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(result.ReportPath)
	if err != nil || !strings.Contains(string(data), "需要升级至15") || strings.Count(string(data), latest) != 1 || strings.Contains(string(data), "mcu_ver:15") {
		t.Fatal("真实分析未生成版本提示", err)
	}
}
