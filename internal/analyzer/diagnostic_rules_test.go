package analyzer

import (
	"context"
	"encoding/json"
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

func TestEmbeddedDiagnosticRulesValidation(t *testing.T) {
	for _, tc := range []struct{ name, field, value string }{
		{"memory", "source", `"../outside.log"`},
		{"memory", "source", `"C:/outside.log"`},
		{"memory", "dmi_types", `[]`},
		{"memory", "dmi_types", `[256]`},
		{"mcu", "latest_versions", `{"DH4300 Plus":"16"}`},
		{"mcu", "latest_versions", `{"DH4300 Plus":0}`},
		{"mcu", "latest_versions", `{"DH4300 Plus":16,"UGREEN DH4300PLUS":17}`},
		{"mcu", "below_template", `"升级到 {last}"`},
		{"sata_controller", "present_terms", `[]`},
		{"sata_controller", "major", `"yes"`},
		{"factory_space", "major", `"yes"`},
		{"memory_compatibility", "models", `[]`},
		{"memory_compatibility", "models", `{"DXP4800":null}`},
		{"memory_compatibility", "source_url", `"javascript:alert(1)"`},
		{"memory_compatibility", "collected_on", `"not-a-date"`},
		{"memory_compatibility", "models", `{"DXP4800":[{"model":"TEST","capacity":"bad"}]}`},
		{"memory_compatibility", "models", `{"DXP4800":[],"UGREEN DXP4800":[]}`},
	} {
		t.Run(tc.name+"/"+tc.field+"/"+tc.value, func(t *testing.T) {
			var sections map[string]json.RawMessage
			if err := json.Unmarshal(builtinRulesForTest(t).Diagnostics, &sections); err != nil {
				t.Fatal(err)
			}
			var fields map[string]json.RawMessage
			if err := json.Unmarshal(sections[tc.name], &fields); err != nil {
				t.Fatal(err)
			}
			fields[tc.field] = json.RawMessage(tc.value)
			sections[tc.name], _ = json.Marshal(fields)
			raw, _ := json.Marshal(sections)
			_, warnings := parseDiagnosticRules(raw)
			if len(warnings) != 1 || !strings.Contains(warnings[0], "diagnostics."+tc.name) {
				t.Fatalf("内置参数错误未准确校验：%v", warnings)
			}
		})
	}
	for _, raw := range []string{`null`, `[]`, `{}`} {
		_, warnings := parseDiagnosticRules(json.RawMessage(raw))
		if len(warnings) == 0 {
			t.Errorf("无效内置参数未被拒绝：%s", raw)
		}
	}
}

func TestEmbeddedRulesAreIndependent(t *testing.T) {
	first := builtinRulesForTest(t)
	first.Files[0].Keywords[0].Result = "changed"
	first.diagnostics.MCU.LatestVersions[modelKey("DH4300 Plus")] = 99
	second := builtinRulesForTest(t)
	if second.Files[0].Keywords[0].Result == "changed" || second.diagnostics.MCU.LatestVersions[modelKey("DH4300 Plus")] != 15 {
		t.Fatal("不同分析任务共享了可变规则")
	}
}
