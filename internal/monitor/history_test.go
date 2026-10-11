package monitor

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

func TestHistoryMergesPathsAndSortsByExtraction(t *testing.T) {
	s := testStore(t)
	root := t.TempDir()
	for i := 0; i < 7; i++ {
		source := filepath.Join(root, fmt.Sprintf("diag_%d.tgz", i))
		output := analyzer.ArchiveOutputDirectory(source)
		if err := os.Mkdir(output, 0755); err != nil {
			t.Fatal(err)
		}
		if err := s.Record(keyFor(source), Record{Time: float64(100 - i), Status: "ok", ExtractedAt: float64(10 + i)}); err != nil {
			t.Fatal(err)
		}
	}
	first := filepath.Join(root, "diag_0")
	if err := s.Record(keyFor(first), Record{Time: 200, Status: "ok", OutputDir: first}); err != nil {
		t.Fatal(err)
	}
	if err := s.Record(keyFor(filepath.Join(root, "protected")), Record{OutputDir: filepath.Join(root, "protected")}); err != nil {
		t.Fatal(err)
	}
	e := NewEngine(s, nil)
	defer e.Stop()
	items := e.History()
	if len(items) != 7 || keyFor(items[0].Output) != keyFor(filepath.Join(root, "diag_6")) || keyFor(items[6].Output) != keyFor(first) || items[6].Record.ExtractedAt != 10 || !items[6].Directory {
		t.Fatalf("历史未按目录合并或误用处理时间排序：%+v", items)
	}
	if recent := e.Recent(); len(recent) != 5 || keyFor(recent[0].Path) != keyFor(filepath.Join(root, "diag_6")) {
		t.Fatal(recent)
	}
}

func TestOutputStateDistinguishesMissingAndUnavailable(t *testing.T) {
	path := filepath.Join(t.TempDir(), "missing")
	if OutputState(path) != "missing" {
		t.Fatal("可访问卷中的缺失目录没有移除")
	}
	if err := os.WriteFile(path, []byte("file"), 0644); err != nil {
		t.Fatal(err)
	}
	if OutputState(path) != "missing" {
		t.Fatal("普通文件被当作解压目录")
	}
	root := filepath.VolumeName(path) + string(filepath.Separator)
	info, err := os.Stat(root)
	if err != nil {
		t.Fatal(err)
	}
	for _, offline := range []bool{false, true} {
		stat := func(p string) (os.FileInfo, error) {
			if p == root && !offline {
				return info, nil
			}
			failure := os.ErrPermission
			if offline {
				failure = os.ErrNotExist
			}
			return nil, &os.PathError{Op: "stat", Path: p, Err: failure}
		}
		if outputState(path, stat) != "unavailable" {
			t.Fatal("权限错误或断盘被当作目录删除")
		}
	}
}

func TestHiddenRecordsPersistWithoutLosingDedupAndSaveFailureKeepsMemory(t *testing.T) {
	s := testStore(t)
	output := filepath.Join(t.TempDir(), "diag_shared")
	archive := output + ".tgz"
	rec := Record{Time: 100, Status: "ok", Size: 42, Modified: 77, OutputDir: output}
	for _, source := range []string{archive, output} {
		if err := s.Record(keyFor(source), rec); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.HideOutputs([]string{output}); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(filepath.Join(s.Dir, "processed.json"))
	if err != nil {
		t.Fatal(err)
	}
	var records map[string]Record
	if err := json.Unmarshal(data, &records); err != nil {
		t.Fatal(err)
	}
	for _, source := range []string{archive, output} {
		stored := records[keyFor(source)]
		if !stored.Hidden || stored.Status != "ok" || stored.Size != 42 || stored.Modified != 77 {
			t.Fatal(stored)
		}
	}
	if err := os.Remove(filepath.Join(s.Dir, "processed.json")); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(s.Dir, "processed.json"), 0755); err != nil {
		t.Fatal(err)
	}
	rec.Status = "failed"
	if err := s.Record(keyFor(archive), rec); err == nil {
		t.Fatal("保存失败没有报错")
	}
	if stored := s.Records()[keyFor(archive)]; stored.Status != "ok" || !stored.Hidden {
		t.Fatal("保存失败更改了内存记录", stored)
	}
}

func TestExtractionIsSavedBeforeAnalysisFailureAndDirectoryKeepsTime(t *testing.T) {
	s := testStore(t)
	e := NewEngine(s, nil)
	defer e.Stop()
	source := filepath.Join(t.TempDir(), "diag_sample.tgz")
	if err := os.WriteFile(source, []byte("fixture"), 0644); err != nil {
		t.Fatal(err)
	}
	output := analyzer.ArchiveOutputDirectory(source)
	at := time.Unix(1700000000, 0)
	e.analyze = func(_ context.Context, opts analyzer.Options) (analyzer.Result, error) {
		if err := os.Mkdir(output, 0755); err != nil {
			t.Fatal(err)
		}
		if err := opts.OnExtracted(output, at); err != nil {
			t.Fatal(err)
		}
		data, err := os.ReadFile(filepath.Join(s.Dir, "processed.json"))
		if err != nil {
			t.Fatal(err)
		}
		var records map[string]Record
		if err := json.Unmarshal(data, &records); err != nil {
			t.Fatal(err)
		}
		if records[keyFor(source)].ExtractedAt != float64(at.Unix()) {
			t.Fatal("分析结束前没有保存解压时间")
		}
		return analyzer.Result{OutputDir: output, ExtractedAt: at}, errors.New("规则加载失败")
	}
	e.execute(job{path: source, key: keyFor(source), output: output, id: "archive"})
	if rec := s.Records()[keyFor(source)]; rec.ExtractedAt != float64(at.Unix()) || rec.ReportInfo != nil {
		t.Fatal(rec)
	}
	e.analyze = func(context.Context, analyzer.Options) (analyzer.Result, error) {
		return analyzer.Result{OutputDir: output}, nil
	}
	e.execute(job{path: output, key: keyFor(output), output: output, directory: true, id: "directory"})
	if rec := s.Records()[keyFor(output)]; rec.ExtractedAt != float64(at.Unix()) {
		t.Fatal("目录重分析改写了解压时间", rec)
	}
}
