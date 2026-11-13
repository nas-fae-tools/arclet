package analyzer

import (
	"strings"
	"testing"
)

func TestRTNLAssertionWarningRetainsEvidenceAndDeduplicates(t *testing.T) {
	root := t.TempDir()
	line := "2026-10-02T23:28:56.933455+08:00 NAS kernel: [793045.429376] RTNL: assertion failed at net/core/dev.c (9443)"
	next := "2026-10-02T23:28:56.933456+08:00 NAS kernel: WARNING: CPU: 2 at net/core/dev.c:9443 __dev_set_promiscuity"
	for _, name := range []string{"log/kern.log", "log/syslog"} {
		writeDiskDiagFixture(t, root, name, line+"\n"+next+"\n2026-10-02T23:29:00+08:00 NAS kernel: RTNL lock acquired\n")
	}
	cats, _, err := scan(root, builtinRulesForTest(t), 500)
	if err != nil {
		t.Fatal(err)
	}
	var found *RuleResult
	for _, cat := range cats {
		for _, rule := range cat.Rules {
			if rule.Term == "RTNL: assertion failed at net/core/dev.c" {
				found = rule
			}
		}
	}
	if found == nil || found.Total != 1 || len(found.Groups) != 1 {
		t.Fatalf("RTNL 警告缺失、误报或重复计数：%+v", found)
	}
	for _, group := range found.Groups {
		if group.First.File == "" || group.First.LineNo != 1 || group.First.Line != line || !strings.Contains(strings.Join(group.First.Context, "\n"), "WARNING: CPU:") {
			t.Fatalf("RTNL 警告丢失日志来源或后续内核警告上下文：%+v", group)
		}
	}
}
