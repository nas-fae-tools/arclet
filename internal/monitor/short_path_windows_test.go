package monitor

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"golang.org/x/sys/windows"
)

// 使用真实 8.3 别名重现 CI 的 RUNNER~1 路径，不能通过改 TEMP 或跳过清理掩盖问题。
func TestShortPathAllowsDeletionAndReport(t *testing.T) {
	root := t.TempDir()
	name, err := windows.UTF16PtrFromString(root)
	if err != nil {
		t.Fatal(err)
	}
	buffer := make([]uint16, 32768)
	n, err := windows.GetShortPathName(name, &buffer[0], uint32(len(buffer)))
	if err != nil {
		t.Fatal(err)
	}
	short := windows.UTF16ToString(buffer[:n])
	if strings.EqualFold(root, short) {
		t.Skip("测试卷未提供 8.3 短路径；普通路径及真实目录联接保护由其它测试覆盖")
	}
	input, output := filepath.Join(short, "sample.tgz"), filepath.Join(short, "sample")
	if err := os.WriteFile(input, []byte("source"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(output, 0700); err != nil {
		t.Fatal(err)
	}
	report := filepath.Join(output, "report.html")
	if err := os.WriteFile(report, []byte("report"), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := ReadReportInfo(report); err != nil {
		t.Fatal("短路径报告被误判为链接", err)
	}
	e := NewEngine(testStore(t), nil)
	defer e.Stop()
	if err := e.DeleteFiles(input, true, true); err != nil {
		t.Fatal("短路径删除被误判为链接", err)
	}
	for _, path := range []string{input, output} {
		if _, err := os.Stat(path); !os.IsNotExist(err) {
			t.Fatal("短路径对应文件未删除", path, err)
		}
	}
}
