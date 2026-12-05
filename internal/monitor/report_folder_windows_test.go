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

func TestResolveReportSource(t *testing.T) {
	data, workspace := t.TempDir(), t.TempDir()
	output := filepath.Join(workspace, "解压目录")
	report := filepath.Join(output, "report", "report.html")
	source := filepath.Join(workspace, "原包, 日志.tgz")
	archived := filepath.Join(workspace, "归档, 日志.tgz")
	if err := os.MkdirAll(filepath.Dir(report), 0755); err != nil {
		t.Fatal(err)
	}
	for _, file := range []string{report, source, archived} {
		if err := os.WriteFile(file, []byte("test file"), 0644); err != nil {
			t.Fatal(err)
		}
	}
	info, err := ReadReportInfo(report)
	if err != nil {
		t.Fatal(err)
	}
	sourceInfo, err := os.Stat(source)
	if err != nil {
		t.Fatal(err)
	}
	record := Record{Time: 1, Status: "ok", OutputDir: output, ReportInfo: &info, Size: sourceInfo.Size(), Modified: sourceInfo.ModTime().UnixNano()}
	save := func(key string, value Record) {
		t.Helper()
		if err := saveJSON(filepath.Join(data, "processed.json"), map[string]Record{key: value}); err != nil {
			t.Fatal(err)
		}
	}
	uri := func(path string) string {
		return "ugreen-nasdiag-report://locate-source/" + base64.RawURLEncoding.EncodeToString([]byte(output)) + "/" + base64.RawURLEncoding.EncodeToString([]byte(path))
	}
	check := func(link, want, message string) {
		t.Helper()
		got, err := ResolveReportSource(data, link)
		if got != want || message == "" && err != nil || message != "" && (err == nil || !strings.Contains(err.Error(), message)) {
			t.Fatalf("定位结果应为 %q / %q，得到 %q / %v", want, message, got, err)
		}
	}
	save(source, record)
	check(uri(source), source, "")
	check(uri(archived), "", "来源不匹配")
	check(uri("relative"), "", "链接无效")
	check(uri(source)+"/extra", "", "链接无效")
	if err := os.Remove(source); err != nil {
		t.Fatal(err)
	}
	check(uri(source), "", "原包不存在")
	copyInfo, err := ReadReportInfo(archived)
	if err != nil {
		t.Fatal(err)
	}
	copyStat, err := os.Stat(archived)
	if err != nil {
		t.Fatal(err)
	}
	record.Archive = &ArchiveInfo{Path: archived, Original: source, Completed: true, Size: copyStat.Size(), Modified: copyStat.ModTime().UnixNano(), CopyInfo: &copyInfo}
	save(archived, record)
	check(uri(source), archived, "")
	check(uri(archived), archived, "")
	if err := os.WriteFile(archived, []byte("changed archive content"), 0644); err != nil {
		t.Fatal(err)
	}
	check(uri(source), "", "归档副本")
	if err := os.WriteFile(report, []byte("changed report content"), 0644); err != nil {
		t.Fatal(err)
	}
	check(uri(source), "", "报告已更新或被替换")
}
