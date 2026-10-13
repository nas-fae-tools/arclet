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
		// v2.3.86：同一次 dmidecode 打印里的内存块合成一个子项（用户定规则，2026-10-12）。
		if result == nil || result.Total != 1 || len(result.Groups) != 1 {
			t.Fatalf("版本 %s 未把同一次打印的内存块合成一个子项: %+v", version, result)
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
		prints int
	}{
		{"same_serial", "SYNTHETIC-SAME", 1, 1},
		{"empty_serial", "", 1, 1},
		{"missing_serial", "missing", 1, 1},
		{"multiple_arrays_same_locators", "SYNTHETIC-SAME", 2, 1},
		// 多次打印（采集脚本重复执行）分别保留原始证据，展示仍只有一个内存子项。
		{"repeated_print", "SYNTHETIC-SAME", 1, 2},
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
			text := ""
			// 每次打印一段证据：该次打印的全部块原文连续保留（从首个块到最后一个块结束）。
			type printExpect struct {
				key     string
				lineNo  int
				line    string
				context []string
			}
			var expects []printExpect
			var blocks []string
			for p := 0; p < tc.prints; p++ {
				text += "# dmidecode 3.4\n# synthetic multi-DIMM fixture\n\n"
				var printBlocks []string
				for i := 0; i < tc.arrays; i++ {
					array := fmt.Sprintf("0x%04X", 0x1000+i*0x10)
					printBlocks = append(printBlocks,
						arrayBlock(array),
						dimmBlock(fmt.Sprintf("0x%04X", 0x1001+i*0x10), array, "DIMM_A", tc.serial, i == 0),
						dimmBlock(fmt.Sprintf("0x%04X", 0x1002+i*0x10), array, "DIMM_B", tc.serial, false),
					)
				}
				firstLineNo := strings.Count(text, "\n") + 1
				for _, block := range printBlocks {
					text += block + "\n\n"
					blocks = append(blocks, block)
				}
				content := strings.Split(strings.Join(printBlocks, "\n\n"), "\n")
				expects = append(expects, printExpect{
					key:     fmt.Sprintf("%s:%d", memorySource, firstLineNo),
					lineNo:  firstLineNo,
					line:    content[0],
					context: content[1:],
				})
			}
			text += "Handle 0x2000, DMI type 19, 31 bytes\nMemory Array Mapped Address\n\tStarting Address: 0x00000000000\n"
			root := diagnosticFixture(t, "DH4300 Plus", map[string]string{
				memorySource: strings.ReplaceAll(text, "\n", "\r\n"),
			})
			var detail bytes.Buffer
			s := taskSession(nil)
			s.logger = log.New(&detail, "", 0)
			result := collectMemoryInfo(root, cfg.diagnostics.Memory, s)
			// 一次打印一个子项；同一次打印里的多个 type 16/17 必须合在同一个子项内。
			if result == nil || result.Total != tc.prints || len(result.Groups) != tc.prints {
				t.Fatalf("内存打印被拆开或合并错误: 期望 %d 个子项，实际 %+v", tc.prints, result)
			}
			for _, want := range expects {
				group, ok := result.Groups[want.key]
				if !ok || group == nil {
					t.Fatalf("缺少独立来源组 %s", want.key)
				}
				if group.Count != 1 || group.Norm != want.line || group.Date != "未知日期" || !reflect.DeepEqual(group.First, group.Last) {
					t.Fatalf("来源组 %s 的完整块/行号不匹配: %+v", want.key, group)
				}
				if group.First.File != memorySource || group.First.LineNo != want.lineNo || group.First.Line != want.line {
					t.Fatalf("来源组 %s 定位错误: %+v", want.key, group.First)
				}
				if !reflect.DeepEqual(group.First.Context, want.context) {
					t.Fatalf("来源组 %s 未保留同一次打印的完整原文:\n期望 %d 行\n实际 %d 行", want.key, len(want.context), len(group.First.Context))
				}
			}
			report := diagnosticReport(t, root, Options{Logger: log.New(&detail, "", 0)})
			// 每个打印只应有一条定位记录；同一次打印的其余块必须落在同一记录里。
			if count := strings.Count(report, "来源 "+memorySource+" : "); count != tc.prints {
				t.Fatalf("HTML 来源记录数量不符: 实际 %d，期望 %d", count, tc.prints)
			}
			for _, block := range blocks {
				for _, line := range strings.Split(block, "\n") {
					if strings.TrimSpace(line) == "" {
						continue
					}
					if !strings.Contains(report, html.EscapeString(line)) {
						t.Fatalf("同一次打印的内存块丢失 %q", line)
					}
				}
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
