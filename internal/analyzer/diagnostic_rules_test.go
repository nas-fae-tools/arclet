package analyzer

import (
	"bytes"
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func builtinRulesForTest(t *testing.T) *Config {
	t.Helper()
	cfg, err := loadEmbeddedRules()
	if err != nil {
		t.Fatal(err)
	}
	return cfg
}

// 使用独立 APPDATA 覆盖规则，走真实 Analyze 入口核对报告行为和用户文件保护。
func installDiagnosticRules(t *testing.T, diagnostics string) string {
	t.Helper()
	t.Setenv("APPDATA", t.TempDir())
	dir := filepath.Join(os.Getenv("APPDATA"), "ugreen-Log-Analyzer")
	if err := os.MkdirAll(dir, 0700); err != nil {
		t.Fatal(err)
	}
	file := filepath.Join(dir, "rules.json")
	text := `{"files":[{"name":"syslog","category":"系统日志","keywords":[{"term":"custom","result":"用户关键词"},{"term":"mcu_ver","result":"用户MCU","advice":"用户建议"}]}],"diagnostics":` + diagnostics + `}`
	if err := os.WriteFile(file, []byte(text), 0600); err != nil {
		t.Fatal(err)
	}
	return file
}

func diagnosticFixture(t *testing.T, model string, files map[string]string) string {
	t.Helper()
	root := t.TempDir()
	files["discovery_serv.log"] = `{"type":"` + model + `"}`
	for name, text := range files {
		path := filepath.Join(root, filepath.FromSlash(name))
		if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(text), 0600); err != nil {
			t.Fatal(err)
		}
	}
	return root
}

func diagnosticReport(t *testing.T, root string, opts Options) string {
	t.Helper()
	opts.Target = root
	result, err := Analyze(context.Background(), opts)
	if err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(result.ReportPath)
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

func TestDiagnosticRulesMCUOverrides(t *testing.T) {
	for _, tc := range []struct{ version, want string }{
		{"15", "可升级 15 → 16"}, {"16", "当前 16 等于 16"}, {"17", "请核对 17 与 16"},
	} {
		t.Run(tc.version, func(t *testing.T) {
			file := installDiagnosticRules(t, `{"mcu":{"latest_versions":{"UGREEN DH4300PLUS":16},"below_template":"可升级 {version} → {latest}","equal_template":"当前 {version} 等于 {latest}","above_template":"请核对 {version} 与 {latest}"}}`)
			before, _ := os.ReadFile(file)
			latest := "2026-10-11T18:25:13+08:00 kernel: mcu_ver:" + tc.version
			root := diagnosticFixture(t, "DH4300 Plus", map[string]string{
				"syslog":   latest + "\ncustom\n",
				"syslog.1": "2026-10-10T18:25:13+08:00 kernel: mcu_ver:99\n",
			})
			report := diagnosticReport(t, root, Options{})
			for _, want := range []string{tc.want, latest, "用户关键词", "用户MCU", "用户建议"} {
				if !strings.Contains(report, want) {
					t.Fatal("外部 MCU 参数或用户规则未生效", want)
				}
			}
			if strings.Contains(report, "mcu_ver:99") || strings.Contains(report, "当前最新版本：15") {
				t.Fatal("MCU 仍使用历史证据或写死的版本基准")
			}
			after, _ := os.ReadFile(file)
			if !bytes.Equal(before, after) {
				t.Fatal("分析改写了用户规则")
			}
		})
	}
	// 显式机型集合整体替换默认值，不应继续为未配置的 DH4300 Plus 给出建议。
	installDiagnosticRules(t, `{"mcu":{"latest_versions":{"DXP4800":16}}}`)
	root := diagnosticFixture(t, "DH4300 Plus", map[string]string{"syslog": "2026-10-11T18:25:13+08:00 kernel: mcu_ver:13\n"})
	report := diagnosticReport(t, root, Options{})
	if !strings.Contains(report, "mcu_ver:13") || strings.Contains(report, "当前最新版本") {
		t.Fatal("未配置的型号仍套用默认 MCU 建议")
	}
}

func TestDiagnosticRulesMemoryOverrides(t *testing.T) {
	installDiagnosticRules(t, `{"memory":{"source":"hardware/memory.txt","dmi_types":[17],"category":"硬件信息","result":"内存插槽"}}`)
	root := diagnosticFixture(t, "DH4300 Plus", map[string]string{
		"bundle/hardware/memory.txt": "# dmidecode 3.6\nHandle 0x01, DMI type 16, 23 bytes\nPhysical Memory Array\nMaximum Capacity: 64 GB\nHandle 0x02, DMI type 17, 92 bytes\nMemory Device\nSize: 16 GB\nHandle 0x03, DMI type 19, 31 bytes\nMemory Array Mapped Address\n",
		"cmd/dmidecode.log":          "Handle 0x04, DMI type 17, 92 bytes\nMemory Device\nSize: 4 GB\n",
	})
	report := diagnosticReport(t, root, Options{})
	for _, want := range []string{`id="sysinfo"`, `id="memory-info"`, "内存插槽", "bundle/hardware/memory.txt : 5", "Size: 16 GB"} {
		if !strings.Contains(report, want) {
			t.Fatal("内存参数未生效或真实行号丢失", want)
		}
	}
	for _, unwanted := range []string{"硬件信息（1）", "Maximum Capacity: 64 GB", "Mapped Address", "Size: 4 GB"} {
		if strings.Contains(report, unwanted) {
			t.Fatal("混入未配置的来源或 DMI 类型", unwanted)
		}
	}
}

func TestDiagnosticRulesSATAOverrides(t *testing.T) {
	for _, tc := range []struct {
		name, model, devices string
		want                 bool
	}{
		{"missing", "DXP4800", sataPCIHost, true},
		{"custom_present", "DXP4800", sataPCIHost + "\n05:00.0 CUSTOM Controller [0400]: Device", false},
		{"old_identifier", "DXP4800", sataPCIHost + "\n" + sataPCIController, true},
		{"models_replace", "DXP4800 Plus", sataPCIHost, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			installDiagnosticRules(t, `{"sata_controller":{"models":["DXP4800"],"present_terms":["custom controller"],"reference":"自定义控制器参考","category":"硬件信息","result":"自定义控制器缺失","major":false,"advice":"用户排查建议"}}`)
			root := diagnosticFixture(t, tc.model, map[string]string{"syslog": sataSnapshot("20261011151353", tc.devices)})
			report := diagnosticReport(t, root, Options{})
			if strings.Contains(report, "自定义控制器缺失") != tc.want {
				t.Fatal("SATA 配置型号或识别词未生效")
			}
			if tc.want {
				for _, want := range []string{"硬件信息（1）", "用户排查建议", "自定义控制器参考", `<details class="fold-disk" data-t="lspci / 自定义控制器参考 自定义控制器缺失"`} {
					if !strings.Contains(report, want) {
						t.Fatal("SATA 报告元数据未使用配置", want)
					}
				}
			}
		})
	}
}

func TestDiagnosticRulesInvalidSectionIsolated(t *testing.T) {
	for _, tc := range []struct{ name, diagnostics, model, omitted, retained, warning string }{
		{"memory_path", `{"memory":{"source":"../outside.log"}}`, "DH4300 Plus", "内存信息", "需要升级至15", "diagnostics.memory"},
		{"memory_types", `{"memory":{"dmi_types":[]}}`, "DH4300 Plus", "内存信息", "需要升级至15", "diagnostics.memory"},
		{"memory_absolute", `{"memory":{"source":"C:/outside.log"}}`, "DH4300 Plus", "内存信息", "需要升级至15", "diagnostics.memory"},
		{"memory_type_range", `{"memory":{"dmi_types":[256]}}`, "DH4300 Plus", "内存信息", "需要升级至15", "diagnostics.memory"},
		{"mcu_type", `{"mcu":{"latest_versions":{"DH4300 Plus":"16"}}}`, "DH4300 Plus", "当前最新版本", "内存信息", "diagnostics.mcu"},
		{"mcu_value", `{"mcu":{"latest_versions":{"DH4300 Plus":0}}}`, "DH4300 Plus", "当前最新版本", "内存信息", "diagnostics.mcu"},
		{"mcu_null", `{"mcu":null}`, "DH4300 Plus", "当前最新版本", "内存信息", "diagnostics.mcu"},
		{"mcu_duplicate_model", `{"mcu":{"latest_versions":{"DH4300 Plus":16,"UGREEN DH4300PLUS":17}}}`, "DH4300 Plus", "当前最新版本", "内存信息", "diagnostics.mcu"},
		{"mcu_template", `{"mcu":{"below_template":"升级到 {last}"}}`, "DH4300 Plus", "当前最新版本", "内存信息", "diagnostics.mcu"},
		{"sata_terms", `{"sata_controller":{"present_terms":[]}}`, "DXP4800 Plus", "SATA控制器未识别", "内存信息", "diagnostics.sata_controller"},
		{"sata_type", `{"sata_controller":{"major":"yes"}}`, "DXP4800 Plus", "SATA控制器未识别", "内存信息", "diagnostics.sata_controller"},
		{"root_type", `[]`, "DH4300 Plus", "当前最新版本", "用户MCU", "diagnostics"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			file := installDiagnosticRules(t, tc.diagnostics)
			before, _ := os.ReadFile(file)
			root := diagnosticFixture(t, tc.model, map[string]string{
				"syslog":            "2026-10-11T15:00:00+08:00 kernel: mcu_ver:13\ncustom\n" + sataSnapshot("20261011151353", sataPCIHost),
				"cmd/dmidecode.log": "Handle 0x01, DMI type 17, 92 bytes\nMemory Device\nSize: 16 GB\n",
			})
			var warnings []string
			report := diagnosticReport(t, root, Options{OnWarning: func(w string) { warnings = append(warnings, w) }})
			if strings.Contains(report, tc.omitted) || !strings.Contains(report, tc.retained) || !strings.Contains(report, "用户关键词") || !strings.Contains(report, "mcu_ver:13") {
				t.Fatal("非法单项影响其它规则或生成了不可信结论")
			}
			if len(warnings) != 1 || !strings.Contains(warnings[0], tc.warning) {
				t.Fatal("非法参数未明确提示或产生重复提示", warnings)
			}
			after, _ := os.ReadFile(file)
			if !bytes.Equal(before, after) {
				t.Fatal("非法参数导致规则文件被改写")
			}
		})
	}
}

func TestDiagnosticRulesTaskSnapshot(t *testing.T) {
	file := installDiagnosticRules(t, `{"mcu":{"latest_versions":{"DH4300 Plus":16}}}`)
	before, _ := os.ReadFile(file)
	root := diagnosticFixture(t, "DH4300 Plus", map[string]string{"syslog": "2026-10-11T18:25:13+08:00 kernel: mcu_ver:15\n"})
	report := diagnosticReport(t, root, Options{OnProgress: func(stage string) {
		if stage == "正在整理诊断信息" {
			if err := os.WriteFile(file, bytes.ReplaceAll(before, []byte(":16"), []byte(":17")), 0600); err != nil {
				t.Fatal(err)
			}
		}
	}})
	if !strings.Contains(report, "需要升级至16") || strings.Contains(report, "需要升级至17") {
		t.Fatal("正在运行的任务重新读取了规则")
	}
	if next := diagnosticReport(t, root, Options{}); !strings.Contains(next, "需要升级至17") {
		t.Fatal("下一任务没有重新加载规则")
	}
}

func TestDiagnosticRulesMalformedFileFallback(t *testing.T) {
	file := installDiagnosticRules(t, `{}`)
	before, err := os.ReadFile(file)
	if err != nil {
		t.Fatal(err)
	}
	broken := before[:len(before)-1]
	if err := os.WriteFile(file, broken, 0600); err != nil {
		t.Fatal(err)
	}
	task := taskSession(nil)
	var warnings []string
	task.onWarning = func(w string) { warnings = append(warnings, w) }
	cfg, source, err := loadRules(task)
	if err != nil || source != "内置" || cfg.diagnostics.Memory == nil || cfg.diagnostics.MCU == nil || cfg.diagnostics.SATAController == nil {
		t.Fatal("损坏的整份 JSON 没有沿用内置回退", source, err)
	}
	if len(warnings) != 1 || !strings.Contains(warnings[0], file) {
		t.Fatal("整份 JSON 损坏时未明确提示来源", warnings)
	}
	after, _ := os.ReadFile(file)
	if !bytes.Equal(broken, after) {
		t.Fatal("回退时改写了用户文件")
	}
}
