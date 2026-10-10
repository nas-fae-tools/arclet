package analyzer

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const sataPCIHost = "00:00.0 Host bridge [0600]: Intel Corporation [8086:4619] (rev 04)"
const sataPCIController = "04:00.0 SATA controller [0106]: ASMedia Technology Inc. ASM1164 Serial ATA AHCI Controller [1b21:1164] (rev 02)"

func sataSnapshot(ts, devices string) string {
	return "===================SYS INFO START:" + ts + "=================\n-------------------lspci:\n" + devices + "\n-------------------lsusb:\n"
}

func TestSATAControllerMissingAndRecovery(t *testing.T) {
	rule := builtinRulesForTest(t).diagnostics.SATAController
	oldMissing := sataSnapshot("20261005151347", sataPCIHost)
	newMissing := sataSnapshot("20261007151353", sataPCIHost)
	oldPresent := sataSnapshot("20261005151347", sataPCIHost+"\n"+sataPCIController)
	newPresent := sataSnapshot("20261007151353", sataPCIHost+"\n"+sataPCIController)
	for _, tc := range []struct {
		name, model, current, rotated string
		want                          bool
	}{
		{"missing", "DXP4800 Plus", newMissing, "", true},
		{"model_alias", "UGREEN DXP4800PLUS", newMissing, "", true},
		{"present", "DXP4800 Plus", newPresent, "", false},
		{"changed_pci_address", "DXP4800 Plus", strings.ReplaceAll(newPresent, "04:00.0", "0000:0a:00.0"), "", false},
		{"numeric_class", "DXP4800 Plus", sataSnapshot("20261007151353", sataPCIHost+"\n05:00.0 Device [0106]: Device [abcd:1234]"), "", false},
		{"numeric_id", "DXP4800 Plus", sataSnapshot("20261007151353", sataPCIHost+"\n05:00.0 Device [1B21:1164]"), "", false},
		{"controller_name", "DXP4800 Plus", sataSnapshot("20261007151353", sataPCIHost+"\n05:00.0 SATA controller: Device"), "", false},
		{"old_normal_latest_missing", "DXP4800 Plus", oldPresent + newMissing, "", true},
		{"recovered", "DXP4800 Plus", oldMissing + newPresent, "", false},
		{"rotated_normal", "DXP4800 Plus", newMissing, oldPresent, true},
		{"rotated_newer_missing", "DXP4800 Plus", oldPresent, newMissing, true},
		{"rotated_newer_recovered", "DXP4800 Plus", oldMissing, newPresent, false},
		{"empty", "DXP4800 Plus", sataSnapshot("20261007151353", ""), "", false},
		{"collection_failed", "DXP4800 Plus", sataSnapshot("20261007151353", "lspci: command not found"), "", false},
		{"partial_failure", "DXP4800 Plus", sataSnapshot("20261007151353", sataPCIHost+"\nlspci: Unable to load libkmod resources: error -2"), "", false},
		{"truncated", "DXP4800 Plus", strings.TrimSuffix(newMissing, "-------------------lsusb:\n"), "", false},
		{"latest_truncated", "DXP4800 Plus", oldMissing + strings.TrimSuffix(newMissing, "-------------------lsusb:\n"), "", false},
		{"latest_empty", "DXP4800 Plus", oldMissing + sataSnapshot("20261007151353", ""), "", false},
		{"latest_failed", "DXP4800 Plus", oldMissing + sataSnapshot("20261007151353", "lspci: permission denied"), "", false},
		{"latest_no_lspci", "DXP4800 Plus", oldMissing + "===================SYS INFO START:20261007151353=================\n-------------------lsusb:\n===================SYS INFO END=================\n", "", false},
		{"rotated_latest_no_lspci", "DXP4800 Plus", "===================SYS INFO START:20261007151353=================\n-------------------lsusb:\n===================SYS INFO END=================\n", oldMissing, false},
		{"no_lspci", "DXP4800 Plus", "2026-10-07T15:13:53+08:00 kernel: started\n", "", false},
		{"unknown_model", "", newMissing, "", false},
		{"dxp4800", "DXP4800", newMissing, "", false},
		{"dxp4800pro", "DXP4800 Pro", newMissing, "", false},
		{"dh4300plus", "DH4300 Plus", newMissing, "", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			root := t.TempDir()
			for name, content := range map[string]string{"syslog": tc.current, "syslog.1": tc.rotated} {
				if content != "" {
					if err := os.WriteFile(filepath.Join(root, name), []byte(content), 0600); err != nil {
						t.Fatal(err)
					}
				}
			}
			result := collectSATAControllerInfo(root, tc.model, rule, taskSession(nil))
			if (result != nil) != tc.want {
				t.Fatalf("缺失告警 = %+v，期望告警 = %v", result, tc.want)
			}
			if result != nil {
				hit := result.Groups["lspci"].First
				if result.Total != 1 || !result.Major || hit.Time != "2026-10-07T15:13:53" || hit.Context[0] != sataPCIHost {
					t.Fatalf("未保留最新快照的原文/时间/唯一故障计数: %+v", result)
				}
			}
		})
	}
}

func TestSATAControllerSnapshotUsesLogTime(t *testing.T) {
	root := t.TempDir()
	text := "2026-10-07T07:15:00+00:00 kernel: collecting hardware\n-------------------lspci:\n" + sataPCIHost + "\n-------------------lsusb:\n" +
		"2026-10-07T15:14:00+08:00 kernel: collecting hardware\n-------------------lspci:\n" + sataPCIController + "\n-------------------lsusb:\n"
	file := filepath.Join(root, "syslog")
	if err := os.WriteFile(file, []byte(text), 0600); err != nil {
		t.Fatal(err)
	}
	result := collectSATAControllerInfo(root, "DXP4800 Plus", builtinRulesForTest(t).diagnostics.SATAController, taskSession(nil))
	if result == nil || result.Groups["lspci"].First.LineNo != 2 || result.Groups["lspci"].First.Time != "2026-10-07T07:15:00+00:00" {
		t.Fatalf("没有按实际时刻选择最新快照: %+v", result)
	}
}

// 按真实日志格式重现：历史正常快照不能掩盖最新快照中的控制器缺失。
func TestSATAControllerAnalysisGeneratesReport(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "kern.log"), []byte("2026-10-07T15:12:57+08:00 kernel: DMI: UGREEN DXP4800 Plus/Default string, BIOS 5.27\n"), 0600); err != nil {
		t.Fatal(err)
	}
	old := "===================SYS INFO START:20261005151347=================\n-------------------lspci:\n" + sataPCIHost + "\n" + sataPCIController + "\n-------------------lsusb:\n"
	writeGzip(t, filepath.Join(root, "syslog.2.gz"), []byte(old))
	latest := "===================SYS INFO START:20261007151353=================\n-------------------lspci:\n" + sataPCIHost + "\n04:00.0 Ethernet controller [0200]: Intel Corporation [8086:125c]\n-------------------lsusb:\n"
	if err := os.WriteFile(filepath.Join(root, "syslog"), []byte(latest), 0600); err != nil {
		t.Fatal(err)
	}
	// 用户沿用旧外部规则时也应得到此项诊断，且不改写规则文件。
	rulesDir := filepath.Join(os.Getenv("APPDATA"), "ugreen-Log-Analyzer")
	if err := os.MkdirAll(rulesDir, 0700); err != nil {
		t.Fatal(err)
	}
	ruleFile := filepath.Join(rulesDir, "rules.json")
	rules := `{"files":[{"name":"syslog","category":"系统日志","keywords":[{"term":"custom","result":"用户规则"}]}]}`
	if err := os.WriteFile(ruleFile, []byte(rules), 0600); err != nil {
		t.Fatal(err)
	}
	result, err := Analyze(context.Background(), Options{Target: root})
	if err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(result.ReportPath)
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"DXP4800 Plus SATA控制器未识别", "机械硬盘无法识别", "ASM1164", "1b21:1164", "2026-10-07T15:13:53", "syslog : 2", sataPCIHost, "Ethernet controller", `<details class="fold-disk fault"`, "系统日志（1）"} {
		if !strings.Contains(string(data), want) {
			t.Errorf("报告缺少 %q", want)
		}
	}
	if strings.Contains(string(data), sataPCIController) {
		t.Error("历史正常快照不应成为当前缺失告警的证据")
	}
	unchanged, err := os.ReadFile(ruleFile)
	if err != nil || string(unchanged) != rules {
		t.Fatal("分析改写了用户规则", err)
	}
}
