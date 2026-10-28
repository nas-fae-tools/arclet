package analyzer

import (
	"bytes"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"golang.org/x/net/html"
)

const factoryTestTitle = "/mnt/factory 空间或升级写入异常"

func factoryTestSnapshot(ts, row, end string) string {
	return "===================SYS INFO START:" + ts + "=================\n" +
		"-------------------df -lh:\n" +
		"Filesystem Size Used Avail Use% Mounted on\n" + row + "\n" + end
}

func factoryTestError(ts, path string) string {
	return ts + " ERROR Exception raised: [Errno 28] No space left on device: '" + path + "'\n"
}

func TestFactorySpaceReportFromRealLogFormat(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	const full = "/dev/mmcblk0p3 8.3M 8.1M 0 100% /mnt/factory"
	var errors strings.Builder
	for i := 0; i < 7; i++ {
		errors.WriteString(factoryTestError(fmt.Sprintf("2026-10-28 18:%02d:24.054", i+15), "/mnt/factory/ota_success"))
		errors.WriteString("Traceback (most recent call last):\nOSError: [Errno 28] No space left on device: '/mnt/factory/ota_success'\n")
	}
	root := diagnosticFixture(t, "", map[string]string{
		"diag/log/syslog":              factoryTestSnapshot("20261028181040", full, "-------------------mount:\n"),
		"diag/log/ugpt.log":            errors.String(),
		"diag/cmd/mntFactoryFiles.log": "total 8.1M\n-rw-r--r-- 1 root root 8.0M Mar 12 2025 formats.log\n",
	})
	for _, layout := range []string{"single", "sidebar"} {
		t.Run(layout, func(t *testing.T) {
			report := diagnosticReport(t, root, Options{ReportLayout: layout})
			for _, want := range []string{factoryTestTitle, "8.3M 8.1M 0 100% /mnt/factory", "8.0M Mar 12 2025 formats.log", "2026-10-28 18:10:40", "2026-10-28 18:15:24", "2026-10-28 18:21:24", "7 条", "diag/log/syslog", "diag/log/ugpt.log", "diag/cmd/mntFactoryFiles.log", "不要清空整个分区"} {
				if !strings.Contains(report, want) {
					t.Errorf("%s 报告缺少 %q", layout, want)
				}
			}
			if strings.Contains(report, "14 条") {
				t.Error("traceback 被重复计数")
			}
			if layout == "sidebar" {
				doc, err := html.Parse(strings.NewReader(report))
				if err != nil {
					t.Fatal(err)
				}
				var panel *html.Node
				for _, p := range reportElements(doc, "section", "report-panel") {
					if reportAttr(p, "data-title") == factoryTestTitle {
						panel = p
					}
				}
				if panel == nil {
					t.Fatal("诊断面板缺失")
				}
				for _, source := range []string{"diag/log/syslog", "diag/log/ugpt.log", "diag/cmd/mntFactoryFiles.log"} {
					found := false
					for _, leaf := range reportElements(doc, "button", "nav-file") {
						if reportAttr(leaf, "data-report-file") == source && reportAttr(leaf, "aria-controls") == reportAttr(panel, "id") {
							for _, target := range reportElements(panel, "", "") {
								found = found || reportAttr(target, "data-report-file") == source
							}
						}
					}
					if !found {
						t.Errorf("缺少来源导航或对应目标：%s", source)
					}
				}
				major := false
				for _, entry := range reportElements(doc, "button", "overview-entry") {
					if strings.Contains(reportNodeText(entry), factoryTestTitle) && overviewGroup(entry) != nil && strings.Contains(reportAttr(overviewGroup(entry), "class"), "overview-group-major") {
						major = true
					}
				}
				if !major {
					t.Error("异常未进入重点关注")
				}
			}
		})
	}
}

func TestFactorySpaceLatestSnapshotAndInvalidEvidence(t *testing.T) {
	const full = "/dev/mmcblk0p3 8.3M 8.1M 0 100% /mnt/factory"
	const normal = "/dev/mmcblk0p3 8.3M 153K 7.4M 2% /mnt/factory"
	end := "-------------------mount:\n"
	olderFull := factoryTestSnapshot("20261028162107", full, end)
	for _, tc := range []struct {
		name, syslog, ugpt string
		want               bool
	}{
		{"full", factoryTestSnapshot("20261028181040", full, end), "", true},
		{"complete_end_marker", factoryTestSnapshot("20261028181040", full, "SYS INFO END\n"), "", true},
		{"normal", factoryTestSnapshot("20261028181040", normal, end), "", false},
		{"recovered", olderFull + factoryTestSnapshot("20261028181040", normal, end), "", false},
		{"latest_missing", olderFull + "===================SYS INFO START:20261028181040=================\n-------------------lspci:\n", "", false},
		{"latest_truncated", olderFull + factoryTestSnapshot("20261028181040", full, ""), "", false},
		{"df_outside_capture", olderFull + "===================SYS INFO START:20261028181040=================\nSYS INFO END\n-------------------df -lh:\nFilesystem Size Used Avail Use% Mounted on\n" + full + "\n" + end, "", false},
		{"duplicate_df_truncated", olderFull + factoryTestSnapshot("20261028181040", full, end) + "-------------------df -lh:\n", "", false},
		{"different_mount", factoryTestSnapshot("20261028181040", strings.ReplaceAll(full, "/mnt/factory", "/volume1"), end), "", false},
		{"rounded_100_percent", factoryTestSnapshot("20261028181040", strings.Replace(full, " 0 100% ", " 1K 100% ", 1), end), "", false},
		{"invalid_df_row", factoryTestSnapshot("20261028181040", strings.Replace(full, " 100% ", " invalid ", 1), end), "", false},
		{"conflicting_same_time", factoryTestSnapshot("20261028181040", full, end) + factoryTestSnapshot("20261028181040", normal, end), "", false},
		{"other_path", "", factoryTestError("2026-10-28 18:21:24.054", "/volume1/ota_success"), false},
		{"similar_path", "", factoryTestError("2026-10-28 18:21:24.054", "/mnt/factory/ota_success.bak"), false},
		{"traceback_only", "", "OSError: [Errno 28] No space left on device: '/mnt/factory/ota_success'\n", false},
		{"upgrade_error_only", "", factoryTestError("2026-10-28 18:21:24.054", "/mnt/factory/ota_success"), true},
		{"old_error_and_recovered", olderFull + factoryTestSnapshot("20261028181040", normal, end), factoryTestError("2026-10-28 18:21:24.054", "/mnt/factory/ota_success"), true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Setenv("APPDATA", t.TempDir())
			root := diagnosticFixture(t, "", map[string]string{"log/syslog": tc.syslog, "log/ugpt.log": tc.ugpt})
			report := diagnosticReport(t, root, Options{})
			if got := strings.Contains(report, factoryTestTitle); got != tc.want {
				t.Fatalf("异常展示 = %v，期望 %v", got, tc.want)
			}
			if tc.name == "old_error_and_recovered" && (!strings.Contains(report, normal) || strings.Contains(report, full)) {
				t.Error("历史升级报错应保留最近正常快照，不应使用旧的满分区快照")
			}
			if tc.name == "upgrade_error_only" && strings.Contains(report, "8.3M") {
				t.Error("没有快照时不能猜测分区容量")
			}
		})
	}
}

func TestFactorySpaceDoesNotCombineDifferentRoots(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := diagnosticFixture(t, "", map[string]string{
		"device-a/log/ugpt.log":            factoryTestError("2026-10-28 18:21:24.054", "/mnt/factory/ota_success"),
		"device-b/log/syslog":              factoryTestSnapshot("20261028181040", "/dev/mmcblk0p3 8.3M 8.1M 0 100% /mnt/factory", "-------------------mount:\n"),
		"device-b/cmd/mntFactoryFiles.log": "-rw-r--r-- 1 root root 8.0M Mar 12 2025 formats.log\n",
	})
	report := diagnosticReport(t, root, Options{ReportLayout: "sidebar"})
	doc, err := html.Parse(strings.NewReader(report))
	if err != nil {
		t.Fatal(err)
	}
	var panels []*html.Node
	for _, panel := range reportElements(doc, "section", "report-panel") {
		if reportAttr(panel, "data-title") == factoryTestTitle {
			panels = append(panels, panel)
		}
	}
	if len(panels) != 2 {
		t.Fatalf("不同采集根应有独立诊断，得到 %d 项", len(panels))
	}
	for _, panel := range panels {
		text := reportNodeText(panel)
		if strings.Contains(text, "device-a/") && strings.Contains(text, "device-b/") {
			t.Fatal("不同设备的证据被合并", text)
		}
	}
}

func TestFactorySpaceExternalRulesAndInvalidOverride(t *testing.T) {
	root := diagnosticFixture(t, "", map[string]string{"log/ugpt.log": factoryTestError("2026-10-28 18:21:24.054", "/mnt/factory/ota_success")})
	t.Run("old_rules", func(t *testing.T) {
		file := installDiagnosticRules(t, `{}`)
		before, _ := os.ReadFile(file)
		if report := diagnosticReport(t, root, Options{}); !strings.Contains(report, factoryTestTitle) {
			t.Error("旧外部规则没有补齐 factory 诊断")
		}
		after, _ := os.ReadFile(file)
		if !bytes.Equal(before, after) {
			t.Error("分析改写了旧外部规则")
		}
	})
	t.Run("override", func(t *testing.T) {
		file := installDiagnosticRules(t, `{"factory_space":{"category":"自定义分类","result":"自定义 factory 诊断","major":false,"advice":"自定义建议"}}`)
		before, _ := os.ReadFile(file)
		report := diagnosticReport(t, root, Options{})
		for _, want := range []string{"自定义分类（1）", "自定义 factory 诊断", "自定义建议"} {
			if !strings.Contains(report, want) {
				t.Errorf("外部规则未生效：%s", want)
			}
		}
		sidebar := diagnosticReport(t, root, Options{ReportLayout: "sidebar"})
		doc, err := html.Parse(strings.NewReader(sidebar))
		if err != nil {
			t.Fatal(err)
		}
		found := false
		for _, entry := range reportElements(doc, "button", "overview-entry") {
			if strings.Contains(reportNodeText(entry), "自定义 factory 诊断") {
				found = true
				if group := overviewGroup(entry); group == nil || strings.Contains(reportAttr(group, "class"), "overview-group-major") {
					t.Error("外部规则的普通级别未在概览生效")
				}
			}
		}
		if !found {
			t.Error("左右布局缺少自定义诊断概览")
		}
		after, _ := os.ReadFile(file)
		if !bytes.Equal(before, after) {
			t.Error("分析改写了外部规则")
		}
	})
	t.Run("invalid", func(t *testing.T) {
		installDiagnosticRules(t, `{"factory_space":{"major":"yes"}}`)
		var warnings []string
		report := diagnosticReport(t, root, Options{OnWarning: func(w string) { warnings = append(warnings, w) }})
		factoryWarnings := 0
		for _, warning := range warnings {
			if strings.Contains(warning, "diagnostics.factory_space") {
				factoryWarnings++
			}
		}
		if strings.Contains(report, factoryTestTitle) || factoryWarnings != 1 {
			t.Fatalf("无效诊断参数未隔离或未提示：%v", warnings)
		}
	})
}

func TestFactorySpaceRotatedSnapshot(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := diagnosticFixture(t, "", map[string]string{
		"log/syslog": factoryTestSnapshot("20261028162107", "/dev/mmcblk0p3 8.3M 153K 7.4M 2% /mnt/factory", "-------------------mount:\n"),
	})
	writeGzip(t, filepath.Join(root, "log", "syslog.1.gz"), []byte(factoryTestSnapshot("20261028181040", "/dev/mmcblk0p3 8.3M 8.1M 0 100% /mnt/factory", "-------------------mount:\n")))
	report := diagnosticReport(t, root, Options{})
	if !strings.Contains(report, factoryTestTitle) || !strings.Contains(report, "syslog.1.gz") || !strings.Contains(report, "2026-10-28 18:10:40") {
		t.Fatal("未按采集时间识别轮转日志的最新快照")
	}
}

func TestFactorySpaceIgnoresStaleDecompressedCopy(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	const normal = "/dev/mmcblk0p3 8.3M 153K 7.4M 2% /mnt/factory"
	const full = "/dev/mmcblk0p3 8.3M 8.1M 0 100% /mnt/factory"
	end := "-------------------mount:\n"
	root := diagnosticFixture(t, "", map[string]string{
		"log/syslog":   factoryTestSnapshot("20261028183000", normal, end),
		"log/syslog.1": factoryTestSnapshot("20261028184000", full, end),
	})
	writeGzip(t, filepath.Join(root, "log", "syslog.1.gz"), []byte(factoryTestSnapshot("20261028182000", normal, end)))
	if report := diagnosticReport(t, root, Options{}); strings.Contains(report, factoryTestTitle) {
		t.Fatal("过期明文副本不能替代原始轮转压缩日志")
	}
}

func TestFactorySpaceCorruptRotationKeepsIndependentUpgradeError(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := diagnosticFixture(t, "", map[string]string{
		"log/syslog":      factoryTestSnapshot("20261028181040", "/dev/mmcblk0p3 8.3M 8.1M 0 100% /mnt/factory", "-------------------mount:\n"),
		"log/ugpt.log":    factoryTestError("2026-10-28 18:21:24.054", "/mnt/factory/ota_success"),
		"log/syslog.1.gz": "not gzip",
	})
	var warnings []string
	report := diagnosticReport(t, root, Options{OnWarning: func(w string) { warnings = append(warnings, w) }})
	if !strings.Contains(report, factoryTestTitle) || !strings.Contains(report, "18:21:24") || strings.Contains(report, "8.3M 8.1M 0 100%") {
		t.Fatal("损坏的轮转日志应保留独立升级报错，但不能确认分区快照")
	}
	found := false
	for _, warning := range warnings {
		found = found || strings.Contains(warning, "factory 分区快照读取失败")
	}
	if !found {
		t.Error("压缩快照读取失败时缺少提示")
	}
}

func TestFactorySpaceCountsRepeatedErrorLines(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	line := factoryTestError("2026-10-28 18:21:24.054", "/mnt/factory/ota_success")
	root := diagnosticFixture(t, "", map[string]string{
		"log/ugpt.log": line + "OSError: [Errno 28] No space left on device: '/mnt/factory/ota_success'\n" + line,
	})
	results := collectFactorySpaceInfo(root, builtinRulesForTest(t).diagnostics.FactorySpace, taskSession(nil))
	if len(results) != 1 || results[0].Total != 2 {
		t.Fatalf("相同的 ERROR 日志行应分别计数，traceback 不应计数：%+v", results)
	}
}

func TestFactorySpaceKeepsKnownErrorsWhenAnotherLogFails(t *testing.T) {
	root := diagnosticFixture(t, "", map[string]string{
		"log/ugpt.log": factoryTestError("2026-10-28 18:21:24.054", "/mnt/factory/ota_success"),
	})
	task := taskSession(nil)
	var warnings []string
	task.onWarning = func(w string) { warnings = append(warnings, w) }
	files := &factorySources{ugpt: []string{filepath.Join(root, "log", "ugpt.log"), filepath.Join(root, "log", "missing.log")}}
	result := factorySpaceResult(root, files, builtinRulesForTest(t).diagnostics.FactorySpace, task)
	if result == nil || result.Total != 1 {
		t.Fatalf("其他日志读取失败时不能丢弃已有报错：%+v", result)
	}
	if !strings.Contains(strings.Join(result.Groups["factory"].First.Context, "\n"), "统计不完整") || len(warnings) == 0 {
		t.Fatalf("不完整的错误统计缺少说明或警告：%+v, %v", result, warnings)
	}
}

func TestFactorySpaceEscapesUntrustedEvidence(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	line := strings.TrimSpace(factoryTestError("2026-10-28 18:21:24.054", "/mnt/factory/ota_success")) + " <script>alert(1)</script>\n"
	root := diagnosticFixture(t, "", map[string]string{"log/ugpt.log": line})
	for _, layout := range []string{"single", "sidebar"} {
		report := diagnosticReport(t, root, Options{ReportLayout: layout})
		if strings.Contains(report, "<script>alert(1)</script>") || !strings.Contains(report, "&lt;script&gt;alert(1)&lt;/script&gt;") {
			t.Errorf("%s 未安全转义诊断原文", layout)
		}
	}
}
