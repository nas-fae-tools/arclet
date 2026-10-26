package analyzer

import (
	"bytes"
	"fmt"
	"os"
	"regexp"
	"strings"
	"testing"
)

func memoryTestDIMM(handle, size, brand, model, serial, memoryType string) string {
	return fmt.Sprintf("Handle %s, DMI type 17, 92 bytes\nMemory Device\n\tSize: %s\n\tManufacturer: %s\n\tPart Number: %s\n\tSerial Number: %s\n\tType: %s\n", handle, size, brand, model, serial, memoryType)
}

func TestMemoryStructuredCurrentSnapshotReport(t *testing.T) {
	for _, tc := range []struct {
		name    string
		devices int
		empty   bool
	}{
		{"one", 1, false},
		{"one_with_empty_slot", 1, true},
		{"two_same_serial", 2, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			file := installDiagnosticRules(t, `{"memory":{"category":"用户旧分类","result":"内存信息"}}`)
			before, _ := os.ReadFile(file)
			text := "# dmidecode 3.6\nHandle 0x01, DMI type 16, 23 bytes\nPhysical Memory Array\n\tMaximum Capacity: 64 GB\n"
			for i := 0; i < tc.devices; i++ {
				text += memoryTestDIMM(fmt.Sprintf("0x%02x", i+2), "16 GB", "Samsung", "M425R2GA3BB0-CQKOL", "DEMO-SAME", "DDR5")
			}
			if tc.empty {
				text += memoryTestDIMM("0x09", "No Module Installed", "", "", "", "Unknown")
			}
			root := diagnosticFixture(t, "DXP4800 Plus", map[string]string{"bundle/cmd/dmidecode.log": text, "syslog": "custom\n"})
			report := diagnosticReport(t, root, Options{})
			table := regexp.MustCompile(`(?s)<table[^>]*id="memory-table".*?<tbody>(.*?)</tbody>`).FindStringSubmatch(report)
			if len(table) != 2 || strings.Count(table[1], "<tr") != tc.devices {
				t.Fatalf("内存表格行数错误，期望 %d 行", tc.devices)
			}
			overview := reportDeviceOverview(t, report)
			if strings.Count(report, `id="memory-info"`) != 1 || strings.Contains(overview, `id="memory-info"`) || strings.Index(report, `id="memory-info"`) < strings.Index(report, `id="sysinfo"`) || strings.Contains(report, "用户旧分类") {
				t.Fatal("内存应只在系统信息中展示，不进入顶部设备概览")
			}
			if !strings.Contains(report, `<details class="fold-disk" id="memory-info">`) {
				t.Fatal("内存应默认折叠，且独立于问题搜索和诊断手风琴")
			}
			for _, want := range []string{"品牌", "型号", "序列号", "大小", "类型", "官方兼容列表", "Samsung", "DEMO-SAME", "已列入", "Maximum Capacity: 64 GB", "bundle/cmd/dmidecode.log : 2", "系统日志（1）"} {
				if !strings.Contains(report, want) {
					t.Fatalf("内存字段、原文或异常计数缺失：%s", want)
				}
			}
			if strings.Contains(table[1], "No Module Installed") || strings.Contains(report, "首次 <b>") {
				t.Fatal("空槽进入表格或静态信息生成了时间")
			}
			after, _ := os.ReadFile(file)
			if !bytes.Equal(before, after) {
				t.Fatal("分析改写外部规则文件")
			}
		})
	}
}

func TestMemoryCompatibilityReport(t *testing.T) {
	for _, tc := range []struct {
		name, nas, model, size, memoryType, diagnostics, status, advice string
		warn                                                            bool
	}{
		{name: "listed", nas: "DXP4800 Plus", model: "M425R2GA3BB0-CQKOL", size: "16 GB", memoryType: "DDR5", status: "已列入"},
		{name: "case_and_spaces", nas: "UGREEN DXP4800PLUS", model: "  m425r2ga3bb0-cqkol  ", size: "16384 MB", memoryType: "ddr5", status: "已列入"},
		{name: "preserve_suffix", nas: "DXP4800 Plus", model: "M425R2GA3BB0-CQKOL-OTHER", size: "16 GB", memoryType: "DDR5", status: "未列入", advice: "官方兼容列表可能更新滞后，未列入不代表不兼容，请结合实际使用情况判断。", warn: true},
		{name: "capacity_conflict", nas: "DXP4800 Plus", model: "M425R2GA3BB0-CQKOL", size: "8 GB", memoryType: "DDR5", status: "规格待核对", advice: "容量或类型与认证条目不一致", warn: true},
		{name: "type_conflict", nas: "DXP4800 Plus", model: "M425R2GA3BB0-CQKOL", size: "16 GB", memoryType: "DDR4", status: "规格待核对", warn: true},
		{name: "unknown_type", nas: "DXP4800 Plus", model: "M425R2GA3BB0-CQKOL", size: "16 GB", memoryType: "Unknown", status: "已列入"},
		{name: "ecc_empty_catalog_type", nas: "DXP4800 GT", model: "M474A2K43DB1-CTDQ", size: "16 GB", memoryType: "DDR4", status: "已列入"},
		{name: "unknown_nas", nas: "NEW-UNLISTED-NAS", model: "M425R2GA3BB0-CQKOL", size: "16 GB", memoryType: "DDR5", status: "无法核对", advice: "未包含该机型"},
		{name: "missing_nas", nas: "", model: "M425R2GA3BB0-CQKOL", size: "16 GB", memoryType: "DDR5", status: "无法核对", advice: "未提供 NAS 硬件型号"},
		{name: "empty_official_list", nas: "DH4300 Plus", model: "TEST-MODULE", size: "16 GB", memoryType: "DDR4", status: "无法核对", advice: "官网该机型暂无"},
		{name: "missing_memory_model", nas: "DXP4800 Plus", model: "Not Specified", size: "16 GB", memoryType: "DDR5", status: "无法核对", advice: "内存型号未提供"},
		{name: "external_replaces_models", nas: "DXP4800 Plus", model: "M425R2GA3BB0-CQKOL", size: "16 GB", memoryType: "DDR5", diagnostics: `{"memory_compatibility":{"models":{"DXP4800":[]}}}`, status: "无法核对", advice: "未包含该机型"},
		{name: "page_two_model", nas: "DXP4800 Plus", model: "AD5S560032G-B", size: "32 GB", memoryType: "DDR5", status: "已列入"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			diagnostics := tc.diagnostics
			if diagnostics == "" {
				diagnostics = `{}`
			}
			file := installDiagnosticRules(t, diagnostics)
			before, _ := os.ReadFile(file)
			files := map[string]string{"cmd/dmidecode.log": memoryTestDIMM("0x01", tc.size, "英文品牌 <test> &", tc.model, "DEMO <serial>", tc.memoryType)}
			if tc.nas != "" {
				files["kern.log"] = "2026-10-13T12:00:00+08:00 kernel: DMI: " + tc.nas + "/Test\n"
			}
			root := diagnosticFixture(t, tc.nas, files)
			var warnings []string
			report := diagnosticReport(t, root, Options{OnWarning: func(w string) { warnings = append(warnings, w) }})
			if !strings.Contains(report, ">"+tc.status+"</td>") || !strings.Contains(report, tc.advice) || strings.Contains(report, `class="memory-notice"`) != tc.warn {
				t.Fatalf("兼容状态或黄色提示错误：期望 %s / warn=%v", tc.status, tc.warn)
			}
			if len(warnings) != 0 || !strings.Contains(report, `问题记录 <strong class="num">0</strong>`) {
				t.Fatal("兼容提示被当作界面告警或故障记录", warnings)
			}
			for _, escaped := range []string{"英文品牌 &lt;test&gt; &amp;", "DEMO &lt;serial&gt;"} {
				if !strings.Contains(report, escaped) {
					t.Fatalf("结构化字段未转义：%s", escaped)
				}
			}
			after, _ := os.ReadFile(file)
			if !bytes.Equal(before, after) {
				t.Fatal("兼容判定改写了规则文件")
			}
		})
	}
}

func TestMemoryCompatibilityInvalidDoesNotHideDMI(t *testing.T) {
	for _, diagnostics := range []string{
		`{"memory_compatibility":null}`,
		`{"memory_compatibility":{"models":[]}}`,
		`{"memory_compatibility":{"models":{"DXP4800":null}}}`,
		`{"memory_compatibility":{"source_url":"javascript:alert(1)"}}`,
		`{"memory_compatibility":{"collected_on":"not-a-date"}}`,
		`{"memory_compatibility":{"models":{"DXP4800":[{"model":"TEST","capacity":"bad"}]}}}`,
		`{"memory_compatibility":{"models":{"DXP4800":[],"UGREEN DXP4800":[]}}}`,
	} {
		t.Run(diagnostics, func(t *testing.T) {
			installDiagnosticRules(t, diagnostics)
			root := diagnosticFixture(t, "DXP4800", map[string]string{"cmd/dmidecode.log": memoryTestDIMM("0x01", "16 GB", "Samsung", "TEST", "DEMO-01", "DDR5")})
			var warnings []string
			report := diagnosticReport(t, root, Options{OnWarning: func(w string) { warnings = append(warnings, w) }})
			if !strings.Contains(report, `id="memory-table"`) || !strings.Contains(report, ">Samsung</td>") || !strings.Contains(report, ">无法核对</td>") || strings.Contains(report, `class="memory-notice"`) {
				t.Fatal("无效兼容规则隐藏了内存信息或产生故障提示")
			}
			if len(warnings) != 1 || !strings.Contains(warnings[0], "diagnostics.memory_compatibility") {
				t.Fatal("无效兼容规则未独立提示", warnings)
			}
		})
	}
}

func TestMemorySelectsOnlyOneSource(t *testing.T) {
	for _, tc := range []struct {
		name     string
		files    map[string]string
		want     string
		warnings int
	}{
		{"exact_over_nested", map[string]string{"cmd/dmidecode.log": memoryTestDIMM("0x01", "16 GB", "Exact", "EXACT", "", "DDR5"), "bundle/cmd/dmidecode.log": memoryTestDIMM("0x02", "8 GB", "Nested", "NESTED", "", "DDR4")}, "EXACT", 0},
		{"unique_wrapper", map[string]string{"bundle/cmd/dmidecode.log": memoryTestDIMM("0x01", "16 GB", "Nested", "NESTED", "", "DDR5")}, "NESTED", 0},
		{"ambiguous_wrappers", map[string]string{"one/cmd/dmidecode.log": memoryTestDIMM("0x01", "16 GB", "One", "ONE", "", "DDR5"), "two/cmd/dmidecode.log": memoryTestDIMM("0x02", "8 GB", "Two", "TWO", "", "DDR4")}, "", 1},
	} {
		t.Run(tc.name, func(t *testing.T) {
			rule := builtinRulesForTest(t).diagnostics.Memory
			root := diagnosticFixture(t, "DXP4800", tc.files)
			s := taskSession(nil)
			var warnings []string
			s.onWarning = func(w string) { warnings = append(warnings, w) }
			result := collectMemoryInfo(root, rule, s)
			if len(warnings) != tc.warnings || (result == nil) != (tc.want == "") {
				t.Fatal("单文件来源选择错误", warnings)
			}
			if result != nil {
				if result.Total != 1 || len(result.Groups) != 1 {
					t.Fatal("混入了多个来源")
				}
				for _, group := range result.Groups {
					if !strings.Contains(strings.Join(group.First.Context, "\n"), tc.want) {
						t.Fatal("未采用指定来源")
					}
				}
			}
		})
	}
}
