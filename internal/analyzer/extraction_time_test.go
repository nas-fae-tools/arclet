package analyzer

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestExtractionCallbackRunsOnlyForCompleteArchive(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := t.TempDir()
	path := filepath.Join(root, "diag_sample.tgz")
	if err := os.WriteFile(path, archiveBytes(t, map[string][]byte{"messages": []byte(sampleLog)}), 0644); err != nil {
		t.Fatal(err)
	}
	var extracted time.Time
	calls := 0
	result, err := Analyze(context.Background(), Options{Target: path, OnExtracted: func(output string, at time.Time) error {
		calls++
		extracted = at
		if output != ArchiveOutputDirectory(path) {
			t.Fatal(output)
		}
		if _, err := os.Stat(filepath.Join(output, "messages")); err != nil {
			t.Fatal(err)
		}
		if _, err := os.Stat(filepath.Join(output, "report", "report.html")); !os.IsNotExist(err) {
			t.Fatal("时间记录发生在报告生成之后", err)
		}
		return nil
	}})
	if err != nil || calls != 1 || extracted.IsZero() || !result.ExtractedAt.Equal(extracted) {
		t.Fatal(result, calls, err)
	}
	for _, target := range []string{ArchiveOutputDirectory(path), filepath.Join(root, "broken.tgz")} {
		if isArchive(target) {
			if err := os.WriteFile(target, []byte("broken"), 0644); err != nil {
				t.Fatal(err)
			}
		}
		calls = 0
		Analyze(context.Background(), Options{Target: target, OnExtracted: func(string, time.Time) error { calls++; return nil }})
		if calls != 0 {
			t.Fatal("目录分析或损坏包虚构解压完成时间")
		}
	}
	_, err = Analyze(context.Background(), Options{Target: path, OnExtracted: func(string, time.Time) error { return errors.New("无法保存记录") }})
	if err == nil {
		t.Fatal("解压时间保存失败后继续宣称成功")
	}
}
