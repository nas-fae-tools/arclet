package monitor

import (
	"archive/tar"
	"compress/gzip"
	"os"
	"path/filepath"
	"testing"
)

// writeDiagArchive 生成顶层目录为 innerName 的真实 .tgz，用于核对按包内目录识别。
func writeDiagArchive(t *testing.T, path, innerName string, entries map[string]string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		t.Fatal(err)
	}
	file, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	compressed := gzip.NewWriter(file)
	writer := tar.NewWriter(compressed)
	for name, body := range entries {
		content := []byte(body)
		if err := writer.WriteHeader(&tar.Header{Name: innerName + "/" + name, Mode: 0644, Size: int64(len(content))}); err != nil {
			t.Fatal(err)
		}
		if _, err := writer.Write(content); err != nil {
			t.Fatal(err)
		}
	}
	if err := writer.Close(); err != nil {
		t.Fatal(err)
	}
	if err := compressed.Close(); err != nil {
		t.Fatal(err)
	}
}

// 传输工具会把日志包改名成哈希（657cb8360cc8.tgz 里其实是 diag_X68004J…/）。
// 文件名不含 diag_ 时按包内顶层目录识别，否则这些包永远不会被自动扫描到。
func TestLogArchiveAcceptsRenamedSource(t *testing.T) {
	root := t.TempDir()
	renamed := filepath.Join(root, "657cb8360cc8.tgz")
	writeDiagArchive(t, renamed, "diag_X68004J667008048_2610011123", map[string]string{"log/kern.log": "x"})
	if !IsLogArchive(renamed) {
		t.Fatal("改名成哈希的日志包未被识别")
	}
	// 解压目录同名但不含 diag_，靠同目录下同名源包确认归属，否则无法删除或清理。
	output := filepath.Join(root, "657cb8360cc8")
	if err := os.MkdirAll(filepath.Join(output, "report"), 0755); err != nil {
		t.Fatal(err)
	}
	if !IsOutputDirectoryName(output) {
		t.Fatal("哈希名解压目录未被识别")
	}
}

// 普通压缩包和还没写完的临时包都不能进自动扫描。
func TestLogArchiveRejectsUnrelatedArchive(t *testing.T) {
	root := t.TempDir()
	plain := filepath.Join(root, "backup.tgz")
	writeDiagArchive(t, plain, "photos", map[string]string{"a.jpg": "x"})
	if IsLogArchive(plain) {
		t.Fatal("普通压缩包被当成日志包")
	}
	// 同名目录没有对应的日志包，不能凭名字放行。
	if err := os.MkdirAll(filepath.Join(root, "backup"), 0755); err != nil {
		t.Fatal(err)
	}
	if IsOutputDirectoryName(filepath.Join(root, "backup")) {
		t.Fatal("非日志包的同名目录被误认")
	}
	// 下载中的临时包读不到包头：按「不是日志包」处理，等写完再扫描。
	partial := filepath.Join(root, "half.tgz.temp")
	putArchive(t, partial, "not gzip yet")
	if IsLogArchive(partial) {
		t.Fatal("未写完的临时包被当成日志包")
	}
}
