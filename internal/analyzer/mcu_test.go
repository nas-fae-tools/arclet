package analyzer

import (
	"bytes"
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestMCUVersionEvidenceAndUpgradeAdvice(t *testing.T) {
	root := t.TempDir()
	sample := "2026-10-02T18:25:13.446701+08:00 DH4300PLUS-6839 kernel: [    5.664723] mcu_dhx300plus 4-0015: mcu_ver:13"
	lines := []string{
		sample,
		strings.Replace(sample, "mcu_ver:13", "mcu_ver : 14", 1),
		strings.Replace(sample, "mcu_ver:13", "mcu_ver:15", 1),
		strings.Replace(sample, "mcu_ver:13", "MCU_VER:16", 1),
		strings.Replace(sample, "mcu_ver:13", "mcu_ver:", 1),
	}
	if err := os.WriteFile(filepath.Join(root, "syslog.1"), []byte(strings.Join(lines, "\n")+"\n"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "syslog.2"), []byte(sample+"\n"), 0600); err != nil {
		t.Fatal(err)
	}
	cfg := &Config{}
	ensureMCUVersionRule(cfg)
	cats, _, err := scan(root, cfg, 500)
	if err != nil || len(cats) != 1 || cats[0].Category != "系统日志" || len(cats[0].Rules) != 1 {
		t.Fatal("MCU 分类识别失败", cats, err)
	}
	rule := cats[0].Rules[0]
	if rule.Result != "MCU版本" || rule.Major || rule.Total != 5 || len(rule.Groups) != 4 {
		t.Fatalf("不同版本被合并或缺失：%+v", rule)
	}
	for _, group := range rule.Groups {
		if group.First.Time != "2026-10-02T18:25:13.446701+08:00" || group.First.LineNo < 1 || group.First.File == "" {
			t.Fatalf("版本来源或时间被改写：%+v", group.First)
		}
	}
	report := filepath.Join(root, "report.html")
	if err := generateReport(report, reportHTMLInput{Version: "1.0.0", Input: root, Root: root, Cats: cats, NASModel: "DH4300 Plus"}); err != nil {
		t.Fatal(err)
	}
	html, err := os.ReadFile(report)
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{sample, "syslog.1 : 2", "MCU版本：13；当前最新版本：15。需要升级至15。", "MCU版本：15；当前最新版本：15。已是最新版本。", "MCU版本：16；当前最新版本：15。日志版本高于当前已知最新版本"} {
		if !strings.Contains(string(html), want) {
			t.Fatal("报告缺少原始证据或升级提示", want)
		}
	}
	if strings.Contains(string(html), "MCU版本：15；当前最新版本：15。需要升级") {
		t.Fatal("最新版本被错误要求升级")
	}
	for _, model := range []string{"DXP4800", "DH2300", "DH4300", ""} {
		if err := generateReport(report, reportHTMLInput{Version: "1.0.0", Input: root, Root: root, Cats: cats, NASModel: model}); err != nil {
			t.Fatal(err)
		}
		html, _ := os.ReadFile(report)
		if !strings.Contains(string(html), "MCU版本") || strings.Contains(string(html), "需要升级至15") || strings.Contains(string(html), "当前最新版本：15") {
			t.Fatal("其它或未知型号错误使用 DH4300 Plus 升级提示", model)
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
			ensureMCUVersionRule(loaded)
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
	writeGzip(t, filepath.Join(root, "syslog.gz"), []byte("2026-10-02T18:25:13.446701+08:00 kernel: mcu_ver:13\n"))
	result, err := Analyze(context.Background(), Options{Target: root})
	if err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(result.ReportPath)
	if err != nil || !strings.Contains(string(data), "需要升级至15") {
		t.Fatal("真实分析未生成版本提示", err)
	}
}
