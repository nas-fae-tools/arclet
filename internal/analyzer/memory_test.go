package analyzer

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"html"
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

func TestMemoryMultiDIMMEndToEnd(t *testing.T) {
	arrayBlock := func(handle string) string {
		return fmt.Sprintf("Handle %s, DMI type 16, 23 bytes\nPhysical Memory Array\n\tLocation: System Board Or Motherboard\n\tUse: System Memory\n\tError Correction Type: None\n\tMaximum Capacity: 64 GB\n\tError Information Handle: Not Provided\n\tNumber Of Devices: 2", handle)
	}
	dimmBlock := func(handle, array, locator, serial string, extended bool) string {
		block := fmt.Sprintf("Handle %s, DMI type 17, 92 bytes\nMemory Device\n\tArray Handle: %s\n\tError Information Handle: Not Provided\n\tTotal Width: 64 bits\n\tData Width: 64 bits\n\tSize: 16 GB\n\tForm Factor: SODIMM\n\tSet: None\n\tLocator: %s\n\tBank Locator: BANK 0\n\tType: DDR4\n\tType Detail: Synchronous\n\tSpeed: 3200 MT/s\n\tManufacturer: Synthetic <DIMM> & Test\n", handle, array, locator)
		if serial != "missing" {
			block += "\tSerial Number: " + serial + "\n"
		}
		block += "\tAsset Tag: Not Specified\n\tPart Number: TEST-DDR4-16GB\n\tRank: 2\n"
		if extended {
			// 首个 DIMM 超过旧规则的 81 行，末尾字段仍须完整保留。
			block += strings.Repeat("\tExtended Detail: synthetic <detail> & value\n", 90)
		}
		return block + "\tConfigured Memory Speed: 3200 MT/s\n\tMinimum Voltage: 1.2 V\n\tMaximum Voltage: 1.2 V\n\tConfigured Voltage: 1.2 V"
	}
	for _, tc := range []struct {
		name   string
		serial string
		arrays int
	}{
		{"same_serial", "SYNTHETIC-SAME", 1},
		{"empty_serial", "", 1},
		{"missing_serial", "missing", 1},
		{"multiple_arrays_same_locators", "SYNTHETIC-SAME", 2},
	} {
		t.Run(tc.name, func(t *testing.T) {
			rulesFile := installDiagnosticRules(t, `{}`)
			before, err := os.ReadFile(rulesFile)
			if err != nil {
				t.Fatal(err)
			}
			cfg, source, err := loadRules()
			if err != nil || source != rulesFile || cfg.diagnostics.Memory == nil {
				t.Fatalf("外部规则环境未加载内存规则: source=%q err=%v", source, err)
			}
			const memorySource = "cmd/dmidecode.log"
			text := "# dmidecode 3.4\n# synthetic multi-DIMM fixture\n\n"
			expected := make(map[string]Match)
			for i := 0; i < tc.arrays; i++ {
				array := fmt.Sprintf("0x%04X", 0x1000+i*0x10)
				blocks := []string{
					arrayBlock(array),
					dimmBlock(fmt.Sprintf("0x%04X", 0x1001+i*0x10), array, "DIMM_A", tc.serial, i == 0),
					dimmBlock(fmt.Sprintf("0x%04X", 0x1002+i*0x10), array, "DIMM_B", tc.serial, false),
				}
				for _, block := range blocks {
					lineNo := strings.Count(text, "\n") + 1
					lines := strings.Split(block, "\n")
					expected[fmt.Sprintf("%s:%d", memorySource, lineNo)] = Match{
						File: memorySource, LineNo: lineNo, Line: lines[0], Context: lines[1:],
					}
					text += block + "\n\n"
				}
			}
			text += "Handle 0x2000, DMI type 19, 31 bytes\nMemory Array Mapped Address\n\tStarting Address: 0x00000000000\n"
			root := diagnosticFixture(t, "DH4300 Plus", map[string]string{
				memorySource: strings.ReplaceAll(text, "\n", "\r\n"),
			})
			var detail bytes.Buffer
			s := taskSession(nil)
			s.logger = log.New(&detail, "", 0)
			result := collectMemoryInfo(root, cfg.diagnostics.Memory, s)
			// 总块数包括每个 type 16 和各自的两个 type 17。
			if result == nil || result.Total != tc.arrays*3 || len(result.Groups) != len(expected) {
				t.Fatalf("内存块被合并或丢失: 期望 %d 块，实际 %+v", len(expected), result)
			}
			for key, want := range expected {
				group, ok := result.Groups[key]
				if !ok || group == nil {
					t.Fatalf("缺少独立来源组 %s", key)
				}
				if group.Count != 1 || group.Norm != want.Line || group.Date != "未知日期" || !reflect.DeepEqual(group.First, want) || !reflect.DeepEqual(group.Last, want) {
					t.Fatalf("来源组 %s 的完整块/行号不匹配:\n期望 %+v\n实际 %+v", key, want, group)
				}
			}
			report := diagnosticReport(t, root, Options{Logger: log.New(&detail, "", 0)})
			for key, want := range expected {
				// 连同来源和完整 pre 比对，不能只检查标题或零散字段。
				record := fmt.Sprintf(`<div class="match"><div class="loc">1 次 ｜ 首现 %s : %d ｜ 日期 未知日期</div><pre><span class="hl">%s</span>`, html.EscapeString(want.File), want.LineNo, html.EscapeString(want.Line))
				for _, line := range want.Context {
					record += "\n" + html.EscapeString(line)
				}
				record += `</pre></div>`
				if count := strings.Count(report, record); count != 1 {
					t.Fatalf("HTML 未独立完整保留 %s (%s): 完整记录出现 %d 次，期望 1 次", key, want.Line, count)
				}
			}
			if count := strings.Count(report, "首现 "+memorySource+" : "); count != len(expected) {
				t.Fatalf("HTML 来源记录数量不符: 实际 %d，期望 %d", count, len(expected))
			}
			if strings.Contains(report, "Memory Array Mapped Address") || strings.Contains(report, "Handle 0x2000") {
				t.Fatal("HTML 混入非内存 type 19 块")
			}
			after, err := os.ReadFile(rulesFile)
			if err != nil {
				t.Fatal(err)
			}
			if !bytes.Equal(before, after) {
				t.Fatal("分析改写了外部规则文件")
			}
		})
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
