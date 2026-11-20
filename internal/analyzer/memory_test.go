package analyzer

import (
	"bytes"
	"context"
	"fmt"
	"html"
	"log"
	"os"
	"path/filepath"
	"reflect"
	"regexp"
	"strings"
	"testing"
)

func TestMemoryBlocksPreserveDMIAndRealLines(t *testing.T) {
	rule := builtinRulesForTest(t).diagnostics.Memory
	text := "# dmidecode 3.6\n\nHandle 0x0001, DMI type 16, 23 bytes\nPhysical Memory Array\n\tMaximum Capacity: 64 GB\n\tNumber Of Devices: 2\n\n" +
		"Handle 0x0002, DMI type 17, 92 bytes\nMemory Device\n\tSize: 16 GB\n" + strings.Repeat("\tExtended detail\n", 100) +
		"\tLocator: DIMM 0\n\nHandle 0x0003, DMI type 17, 92 bytes\nMemory Device\n\tSize: No Module Installed\n\tLocator: DIMM 1\n\n" +
		"Handle 0x0004, DMI type 19, 31 bytes\nMemory Array Mapped Address\n"
	result := memoryBlocks(strings.ReplaceAll(text, "\n", "\r\n"), "cmd/dmidecode.log", rule)
	// v2.3.86：同一次 dmidecode 打印里的内存块合成一个子项（用户定规则，2026-10-12）。
	if result == nil || result.Total != 1 || len(result.Groups) != 1 {
		t.Fatalf("未把同一次打印的内存块合成一个子项: %+v", result)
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
		{"missing_serial", "missing", 1, 1},
		{"multiple_arrays_same_locators", "SYNTHETIC-SAME", 2, 1},
		// 多次打印（采集脚本重复执行）分别保留原始证据，展示仍只有一个内存子项。
		{"repeated_print", "SYNTHETIC-SAME", 1, 2},
	} {
		t.Run(tc.name, func(t *testing.T) {
			cfg := builtinRulesForTest(t)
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
					serialB := tc.serial
					if tc.serial == "missing" {
						serialB = "" // 同一份采集同时覆盖缺失与空序列号，均须保留独立内存条。
					}
					printBlocks = append(printBlocks,
						arrayBlock(array),
						dimmBlock(fmt.Sprintf("0x%04X", 0x1001+i*0x10), array, "DIMM_A", tc.serial, i == 0),
						dimmBlock(fmt.Sprintf("0x%04X", 0x1002+i*0x10), array, "DIMM_B", serialB, false),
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
			table := regexp.MustCompile(`(?s)<table[^>]*id="memory-table".*?<tbody>(.*?)</tbody>`).FindStringSubmatch(report)
			if len(table) != 2 || strings.Count(table[1], "<tr") != 2*tc.arrays {
				t.Fatal("表格应保留最后一次打印的全部内存条，不按序列号去重或累加旧快照")
			}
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
		})
	}
}

func TestMemoryAbsenceIsOneRecoverableWarning(t *testing.T) {
	rule := builtinRulesForTest(t).diagnostics.Memory
	var root string
	var detail bytes.Buffer
	for _, value := range []string{"missing", "", "# dmidecode 3.6\nUnsupported platform"} {
		root = t.TempDir()
		if value != "missing" {
			if err := os.MkdirAll(filepath.Join(root, "cmd"), 0700); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(filepath.Join(root, "cmd", "dmidecode.log"), []byte(value), 0600); err != nil {
				t.Fatal(err)
			}
		}
		var warnings []string
		detail.Reset()
		s := taskSession(nil)
		s.logger = log.New(&detail, "", 0)
		s.onWarning = func(text string) { warnings = append(warnings, text) }
		if collectMemoryInfo(root, rule, s) != nil || len(warnings) != 1 || !strings.Contains(detail.String(), warnings[0]) {
			t.Fatal("缺失信息未省略/提示重复", warnings, detail.String())
		}
	}
	// 三种输入已验证同一可恢复结果，完整分析只需检查一次继续生成报告。
	result, err := Analyze(context.Background(), Options{Target: root, Logger: log.New(&detail, "", 0)})
	if err != nil || result.ReportPath == "" {
		t.Fatal("缺少内存信息阻断分析", err)
	}
}
