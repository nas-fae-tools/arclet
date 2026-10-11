package analyzer

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// 报告标题必须带上解压目录名：浏览器里多个报告标签才能一眼区分；桌面端也才能只按标题
// 唯一定位目标标签——标题全都相同时只能逐个切换标签读地址确认，会来回翻标签（用户提报）。
func TestReportTitleCarriesSourceName(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "kern.log"), []byte("nothing"), 0600); err != nil {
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
	want := "<title>系统日志分析报告 · " + filepath.Base(root) + "</title>"
	if !strings.Contains(string(data), want) {
		t.Fatalf("报告标题未带上目录名，期望包含 %q", want)
	}
}
