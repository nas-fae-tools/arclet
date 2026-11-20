package analyzer

import (
	"fmt"
	"regexp"
	"strings"
	"testing"
)

func memoryTestDIMM(handle, size, brand, model, serial, memoryType string) string {
	return fmt.Sprintf("Handle %s, DMI type 17, 92 bytes\nMemory Device\n\tSize: %s\n\tManufacturer: %s\n\tPart Number: %s\n\tSerial Number: %s\n\tType: %s\n", handle, size, brand, model, serial, memoryType)
}

func TestMemoryStructuredCurrentSnapshotReport(t *testing.T) {
	// 一份混合报告覆盖重复序列号、空槽及四种兼容状态，其余格式边界不再重复完整分析。
	text := "# dmidecode 3.6\nHandle 0x01, DMI type 16, 23 bytes\nPhysical Memory Array\n\tMaximum Capacity: 64 GB\n"
	for _, handle := range []string{"0x02", "0x03"} {
		text += memoryTestDIMM(handle, "16 GB", "Samsung <test> &", "M425R2GA3BB0-CQKOL", "DEMO <serial>", "DDR5")
	}
	text += memoryTestDIMM("0x04", "8 GB", "Test", "M425R2GA3BB0-CQKOL", "CONFLICT", "DDR5")
	text += memoryTestDIMM("0x05", "16 GB", "Test", "M425R2GA3BB0-CQKOL-OTHER", "UNLISTED", "DDR5")
	text += memoryTestDIMM("0x06", "16 GB", "Test", "Not Specified", "NO-MODEL", "DDR5")
	text += memoryTestDIMM("0x09", "No Module Installed", "", "", "", "Unknown")
	root := diagnosticFixture(t, "DXP4800 Plus", map[string]string{"bundle/cmd/dmidecode.log": text, "syslog": "2026-10-10T15:00:00+08:00 kernel: mcu_ver:13\n"})
	var warnings []string
	report := diagnosticReport(t, root, Options{OnWarning: func(w string) { warnings = append(warnings, w) }})
	table := regexp.MustCompile(`(?s)<table[^>]*id="memory-table".*?<tbody>(.*?)</tbody>`).FindStringSubmatch(report)
	if len(table) != 2 || strings.Count(table[1], "<tr") != 5 {
		t.Fatal("五条内存不能按序列号去重，空槽不能进入表格")
	}
	for status, count := range map[string]int{"已列入": 2, "规格待核对": 1, "未列入": 1, "无法核对": 1} {
		if got := strings.Count(table[1], ">"+status+"</td>"); got != count {
			t.Errorf("%s 状态行数 = %d，期望 %d", status, got, count)
		}
	}
	if len(warnings) != 0 || strings.Count(report, `class="memory-notice"`) != 2 || !strings.Contains(report, `<strong class="num">1</strong><span>规则命中记录</span>`) {
		t.Fatal("兼容提示应展示，不能增加界面告警或故障计数", warnings)
	}
	overview := reportDeviceOverview(t, report)
	if strings.Count(report, `id="memory-info"`) != 1 || strings.Contains(overview, `id="memory-info"`) || strings.Index(report, `id="memory-info"`) < strings.Index(report, `id="sysinfo"`) || strings.Contains(report, "用户旧分类") {
		t.Fatal("内存应只在系统信息中展示，不进入顶部设备概览")
	}
	if !strings.Contains(report, `<details class="fold-disk" id="memory-info">`) {
		t.Fatal("内存应默认折叠，且独立于问题搜索和诊断手风琴")
	}
	for _, want := range []string{"品牌", "型号", "序列号", "大小", "类型", "官方兼容列表", "Samsung &lt;test&gt; &amp;", "DEMO &lt;serial&gt;", "Maximum Capacity: 64 GB", "bundle/cmd/dmidecode.log : 2", "系统日志（1）"} {
		if !strings.Contains(report, want) {
			t.Fatalf("内存字段、转义、原文或异常计数缺失：%s", want)
		}
	}
	memorySection := strings.SplitN(strings.SplitN(report, `<details class="fold-disk" id="memory-info">`, 2)[1], "</details>", 2)[0]
	if strings.Contains(table[1], "No Module Installed") || strings.Contains(memorySection, "首次 <b>") {
		t.Fatal("空槽进入表格或静态信息生成了时间")
	}
}

func TestMemoryCompatibilityDetails(t *testing.T) {
	cfg := builtinRulesForTest(t)
	for _, tc := range []struct {
		name, nas, model, size, memoryType, status, advice string
		warn                                               bool
	}{
		{name: "preserve_suffix", nas: "DXP4800 Plus", model: "M425R2GA3BB0-CQKOL-OTHER", size: "16 GB", memoryType: "DDR5", status: "未列入", advice: "官方兼容列表可能更新滞后，未列入不代表不兼容，请结合实际使用情况判断。", warn: true},
		{name: "capacity_conflict", nas: "DXP4800 Plus", model: "M425R2GA3BB0-CQKOL", size: "8 GB", memoryType: "DDR5", status: "规格待核对", advice: "容量或类型与认证条目不一致", warn: true},
		{name: "type_conflict", nas: "DXP4800 Plus", model: "M425R2GA3BB0-CQKOL", size: "16 GB", memoryType: "DDR4", status: "规格待核对", warn: true},
		{name: "unknown_type", nas: "DXP4800 Plus", model: "M425R2GA3BB0-CQKOL", size: "16 GB", memoryType: "Unknown", status: "已列入"},
		{name: "ecc_empty_catalog_type", nas: "DXP4800 GT", model: "M474A2K43DB1-CTDQ", size: "16 GB", memoryType: "DDR4", status: "已列入"},
		{name: "unknown_nas", nas: "NEW-UNLISTED-NAS", model: "M425R2GA3BB0-CQKOL", size: "16 GB", memoryType: "DDR5", status: "无法核对", advice: "未包含该机型"},
		{name: "missing_nas", nas: "", model: "M425R2GA3BB0-CQKOL", size: "16 GB", memoryType: "DDR5", status: "无法核对", advice: "未提供 NAS 硬件型号"},
		{name: "empty_official_list", nas: "DH4300 Plus", model: "TEST-MODULE", size: "16 GB", memoryType: "DDR4", status: "无法核对", advice: "官网该机型暂无"},
		{name: "missing_memory_model", nas: "DXP4800 Plus", model: "Not Specified", size: "16 GB", memoryType: "DDR5", status: "无法核对", advice: "内存型号未提供"},
		{name: "page_two_model_normalized", nas: "UGREEN DXP4800PLUS", model: "  ad5s560032g-b  ", size: "32768 MB", memoryType: "ddr5", status: "已列入"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			blocks := memoryBlocks(memoryTestDIMM("0x01", tc.size, "Test", tc.model, "DEMO", tc.memoryType), "cmd/dmidecode.log", cfg.diagnostics.Memory)
			report := buildMemoryInfo(blocks, tc.nas, cfg.diagnostics.Memory, cfg.diagnostics.MemoryCompatibility)
			if !strings.Contains(report, ">"+tc.status+"</td>") || !strings.Contains(report, tc.advice) || strings.Contains(report, `class="memory-notice"`) != tc.warn {
				t.Fatalf("兼容状态或黄色提示错误：期望 %s / warn=%v", tc.status, tc.warn)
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
