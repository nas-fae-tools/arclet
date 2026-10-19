package analyzer

import (
	"html"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestReportLastMatchContext(t *testing.T) {
	for _, tc := range []struct {
		name, lastLine, lastContext string
		wantLast                    bool
	}{
		{"上下文变化", "snapshot", "末次信息 <SYNTH-LAST>&", true},
		{"命中行变化", "updated snapshot", "首次信息 <SYNTH-FIRST>&", true},
		{"完全相同", "snapshot", "首次信息 <SYNTH-FIRST>&", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			group := &MatchGroup{
				Count: 2,
				First: Match{File: "syslog", LineNo: 1, Line: "snapshot", Context: []string{"首次信息 <SYNTH-FIRST>&"}},
				Last:  Match{File: "syslog", LineNo: 9, Line: tc.lastLine, Context: []string{tc.lastContext}},
			}
			path := filepath.Join(t.TempDir(), "report.html")
			if err := generateReport(path, reportHTMLInput{Cats: []*CategoryResult{{
				Category: "上下文回归", Total: 2,
				Rules: []*RuleResult{{Term: "snapshot", Result: "快照", Total: 2, Groups: map[string]*MatchGroup{"snapshot": group}}},
			}}}); err != nil {
				t.Fatal(err)
			}
			body, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			report := string(body)
			start := strings.Index(report, `<pre><span class="hl">snapshot</span>`)
			if start < 0 {
				t.Fatal("未找到首次命中块")
			}
			block := strings.SplitN(report[start:], "</pre>", 2)[0]
			last := strings.Index(block, "【最后一次")
			if (last >= 0) != tc.wantLast {
				t.Fatalf("末次展示=%v，期望%v：%s", last >= 0, tc.wantLast, block)
			}
			if tc.wantLast && !strings.Contains(block[last:], html.EscapeString(tc.lastContext)) {
				t.Errorf("末次上下文丢失或未转义：%s", block)
			}
			if strings.Count(block, html.EscapeString(group.First.Context[0])) != 1 && !tc.wantLast {
				t.Error("完全相同的信息块不应重复输出")
			}
		})
	}
}
