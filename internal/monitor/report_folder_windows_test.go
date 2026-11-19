package monitor

import (
	"encoding/base64"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

func TestResolveReportFolder(t *testing.T) {
	data := t.TempDir()
	output := filepath.Join(t.TempDir(), "日志 解压 % #")
	report := filepath.Join(output, "report", "report.html")
	if err := os.MkdirAll(filepath.Dir(report), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(report, []byte("original report"), 0644); err != nil {
		t.Fatal(err)
	}
	info, err := ReadReportInfo(report)
	if err != nil {
		t.Fatal(err)
	}
	source := output + ".tgz"
	records := map[string]Record{source: {Time: 1, Status: "ok", OutputDir: output, ReportInfo: &info}}
	if err := saveJSON(filepath.Join(data, "processed.json"), records); err != nil {
		t.Fatal(err)
	}
	uri := func(path string) string {
		return analyzer.ReportFolderURLPrefix + base64.RawURLEncoding.EncodeToString([]byte(path))
	}
	if path, err := ResolveReportFolder(data, uri(strings.ToLower(output))); err != nil || path != output {
		t.Fatalf("应打开记录中的日志目录：%q, %v", path, err)
	}
	reject := func(link, message string) {
		t.Helper()
		if path, err := ResolveReportFolder(data, link); path != "" || err == nil || !strings.Contains(err.Error(), message) {
			t.Errorf("应拒绝并提示 %q：%q, %v", message, path, err)
		}
	}
	reject(analyzer.ReportFolderURLPrefix+"??", "链接无效")
	reject(uri("relative"), "链接无效")
	reject(uri(filepath.Dir(output)), "未找到对应")
	reject(uri(report), "未找到对应")
	if err := os.WriteFile(report, []byte("changed report with different size"), 0644); err != nil {
		t.Fatal(err)
	}
	reject(uri(output), "报告已更新或被替换")
	if err := os.Rename(output, output+" 已移除"); err != nil {
		t.Fatal(err)
	}
	reject(uri(output), "无法访问")
}
