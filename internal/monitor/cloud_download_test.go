package monitor

import (
	"os"
	"path/filepath"
	"testing"
)

func TestCloudDownloadUsesExistingNewInputDedup(t *testing.T) {
	store := testStore(t)
	root := t.TempDir()
	path := filepath.Join(root, "diag_cloud.tgz")
	putArchive(t, path, "source")
	e := NewEngine(store, nil)
	defer e.Stop()
	if e.EnqueueInputs([]string{path}, false, true) != 1 || !e.jobs[0].suppressAutoOpen {
		t.Fatal("逐份下载提交没有保留批次完成策略", e.jobs)
	}
	if e.EnqueueNewInputs([]string{path}) != 0 || len(e.jobs) != 1 {
		t.Fatal("监控与下载提交重复排队", e.jobs)
	}
	fi, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	store.Record(keyFor(path), Record{Status: "ok", Size: fi.Size(), Modified: fi.ModTime().UnixNano()})
	next := NewEngine(store, nil)
	defer next.Stop()
	if next.EnqueueInputs([]string{path}, false, true) != 0 {
		t.Fatal("监控先完成后，云端提交重做成功包")
	}
	if next.EnqueueManual([]string{path}) != 1 || next.jobs[0].suppressAutoOpen {
		t.Fatal("原有明确重新分析行为发生变化")
	}
}
