package analyzer

import (
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
)

// 关键词未命中和独立硬盘诊断可能同时出现，报告不能由命中数量推断设备健康。
func TestReportNoRuleMatchesDoesNotClaimHealthy(t *testing.T) {
	for _, test := range []struct {
		name     string
		input    reportHTMLInput
		noMatch  bool
		evidence string
	}{
		{name: "no_matches", noMatch: true},
		{
			name: "disk_fault_without_rule_matches", noMatch: true,
			input: reportHTMLInput{DiskDiag: []ReportKeyword{{
				Name: "完整SMART记录", RichHTML: `<p class="bad">SMART 检测失败：读取错误</p>`,
			}}},
			evidence: "SMART 检测失败：读取错误",
		},
		{
			name: "rule_matches",
			input: reportHTMLInput{Cats: []*CategoryResult{{
				Category: "系统日志", Total: 1,
				Rules: []*RuleResult{{Term: "error", Result: "读取错误", Total: 1, Major: true}},
			}}},
			evidence: "读取错误",
		},
	} {
		t.Run(test.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "report.html")
			if err := generateReport(path, test.input); err != nil {
				t.Fatal(err)
			}
			data, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			report := string(data)
			if strings.Contains(report, "日志看起来一切正常") {
				t.Fatal("报告把关键词未命中误写成设备正常")
			}
			if got := strings.Contains(report, "未命中规则，不代表设备无故障。"); got != test.noMatch {
				t.Fatalf("未命中提醒显示错误：got %v, want %v", got, test.noMatch)
			}
			if notice := regexp.MustCompile(`<p class="empty">([^<]*)</p>`).FindStringSubmatch(report); len(notice) > 1 && strings.Contains(notice[1], "✅") {
				t.Fatal("未命中提醒不应使用健康勾号")
			}
			if test.evidence != "" && !strings.Contains(report, test.evidence) {
				t.Fatal("报告丢失原有故障证据")
			}
		})
	}
}
