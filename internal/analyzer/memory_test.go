package analyzer

import (
	"bytes"
	"context"
	"encoding/json"
	"log"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
)

func TestMemoryBlocksPreserveDMIAndRealLines(t *testing.T) {
	rule := builtinRulesForTest(t).diagnostics.Memory
	for _, version := range []string{"2.12", "3.4", "3.6"} {
		text := "# dmidecode " + version + "\n\nHandle 0x0001, DMI type 16, 23 bytes\nPhysical Memory Array\n\tMaximum Capacity: 64 GB\n\tNumber Of Devices: 2\n\n" +
			"Handle 0x0002, DMI type 17, 92 bytes\nMemory Device\n\tSize: 16 GB\n" + strings.Repeat("\tExtended detail\n", 100) +
			"\tLocator: DIMM 0\n\nHandle 0x0003, DMI type 17, 92 bytes\nMemory Device\n\tSize: No Module Installed\n\tLocator: DIMM 1\n\n" +
			"Handle 0x0004, DMI type 19, 31 bytes\nMemory Array Mapped Address\n"
		result := memoryBlocks(strings.ReplaceAll(text, "\n", "\r\n"), "cmd/dmidecode.log", rule)
		if result == nil || result.Total != 3 {
			t.Fatalf("版本 %s 未完整识别 type 16/17: %+v", version, result)
		}
		lines := strings.Split(text, "\n")
		var raw strings.Builder
		for _, group := range result.Groups {
			hit := group.First
			if hit.File != "cmd/dmidecode.log" || hit.Line != lines[hit.LineNo-1] || hit.Time != "" || group.Last.Time != "" || group.Date != "未知日期" {
				t.Fatalf("来源/真实行号/时间不正确: %+v", group)
			}
			if !reflect.DeepEqual(hit, group.Last) {
				t.Fatal("静态 DMI 伪造了末次记录")
			}
			for i, line := range hit.Context {
				if line != lines[hit.LineNo+i] {
					t.Fatal("原文被截断或修改")
				}
			}
			raw.WriteString(hit.Line + "\n" + strings.Join(hit.Context, "\n"))
		}
		for _, value := range []string{"Maximum Capacity: 64 GB", "Size: 16 GB", "Size: No Module Installed", "Locator: DIMM 0", "Locator: DIMM 1"} {
			if !strings.Contains(raw.String(), value) {
				t.Fatal("内存容量或空槽丢失", value)
			}
		}
		if strings.Contains(raw.String(), "Mapped Address") {
			t.Fatal("混入非内存设备块")
		}
	}
	for _, text := range []string{"", "# dmidecode 3.5\nThis platform is not supported", "Handle 0x00, DMI type 17, 92 bytes\n"} {
		if memoryBlocks(text, "cmd/dmidecode.log", rule) != nil {
			t.Fatal("空/不支持/截断文件生成了内存信息")
		}
	}
}

func TestLegacyMemoryReplacementKeepsCustomRulesAndFile(t *testing.T) {
	legacy := Keyword{Term: "dmidecode 3.4", Result: "内存信息", ContextLines: 81, ContextDirection: "down", SearchDirection: "up"}
	custom := legacy
	custom.ContextLines = 120
	withAdvice := legacy
	withAdvice.Advice = "用户处理建议"
	cfg := Config{Files: []FileGroup{{Name: "syslog", Keywords: []Keyword{legacy, custom, withAdvice, {Term: "custom", Result: "用户规则"}}}}}
	appData := t.TempDir()
	t.Setenv("APPDATA", appData)
	rulesDir := filepath.Join(appData, "ugreen-Log-Analyzer")
	if err := os.MkdirAll(rulesDir, 0700); err != nil {
		t.Fatal(err)
	}
	file := filepath.Join(rulesDir, "rules.json")
	original, _ := json.Marshal(cfg)
	if err := os.WriteFile(file, original, 0600); err != nil {
		t.Fatal(err)
	}
	loaded, source, err := loadRules()
	if err != nil || source != file || len(loaded.Files[0].Keywords) != 3 || loaded.Files[0].Keywords[0].ContextLines != 120 || loaded.Files[0].Keywords[1].Advice != withAdvice.Advice || loaded.Files[0].Keywords[2].Term != "custom" {
		t.Fatal("来源优先级或自定义规则被改写", source, loaded, err)
	}
	data, _ := os.ReadFile(file)
	if !bytes.Equal(original, data) {
		t.Fatal("磁盘上的用户规则被改写")
	}
}

func TestMemoryAbsenceIsOneRecoverableWarning(t *testing.T) {
	rule := builtinRulesForTest(t).diagnostics.Memory
	for _, value := range []string{"missing", "", "# dmidecode 3.6\nUnsupported platform"} {
		root := t.TempDir()
		if value != "missing" {
			if err := os.MkdirAll(filepath.Join(root, "cmd"), 0700); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(filepath.Join(root, "cmd", "dmidecode.log"), []byte(value), 0600); err != nil {
				t.Fatal(err)
			}
		}
		var warnings []string
		var detail bytes.Buffer
		s := taskSession(nil)
		s.logger = log.New(&detail, "", 0)
		s.onWarning = func(text string) { warnings = append(warnings, text) }
		if collectMemoryInfo(root, rule, s) != nil || len(warnings) != 1 || !strings.Contains(detail.String(), warnings[0]) {
			t.Fatal("缺失信息未省略/提示重复", warnings, detail.String())
		}
		result, err := Analyze(context.Background(), Options{Target: root, Logger: log.New(&detail, "", 0)})
		if err != nil || result.ReportPath == "" {
			t.Fatal("缺少内存信息阻断分析", err)
		}
	}
}
