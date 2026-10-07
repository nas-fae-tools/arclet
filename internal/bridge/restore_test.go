package bridge

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

func TestRestoreRegistersOnlyMemoryTasksWithoutQueue(t *testing.T) {
	dir, root := t.TempDir(), t.TempDir()
	p := packageFile(t, root, "retained.tgz")
	c := startClient(t, dir)
	active := Task{ID: "previous-id", Source: p, Output: analyzer.OutputDirectory(p, ""), State: "running", Time: time.Now()}
	if m := c.request(t, "restore", map[string]any{"task": active}); m.Error == "" {
		t.Fatal("未初始化即可恢复任务")
	}
	c.request(t, "initialize", nil)
	m := c.request(t, "restore", map[string]any{"task": active})
	var restored Task
	if err := json.Unmarshal(m.Data, &restored); err != nil || m.Error != "" || restored.State != "interrupted" {
		t.Fatal(m, err)
	}
	if m := c.request(t, "restore", map[string]any{"task": active}); m.Error == "" {
		t.Fatal("重复编号覆盖已有任务")
	}
	if _, err := os.Stat(filepath.Join(active.Output, "report", "report.html")); !os.IsNotExist(err) {
		t.Fatal("恢复登记偷偷分析输入", err)
	}
	if m := c.request(t, "delete", map[string]any{"task_ids": []string{active.ID}, "scope": 2}); m.Error != "" {
		t.Fatal(m)
	}
	if _, err := os.Stat(p); !os.IsNotExist(err) {
		t.Fatal("恢复任务无法删除源包", err)
	}
	active.ID = "bad-output"
	active.Output = t.TempDir()
	if m := c.request(t, "restore", map[string]any{"task": active}); m.Error == "" {
		t.Fatal("恢复时接受任意输出路径")
	}
}

func TestRestoreDirectoryProtectsCleanupWithoutProcessedRecord(t *testing.T) {
	dir, root := t.TempDir(), t.TempDir()
	input := filepath.Join(root, "source")
	if err := os.MkdirAll(filepath.Join(input, "report"), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(input, "report", "report.html"), []byte("report"), 0644); err != nil {
		t.Fatal(err)
	}
	old := time.Now().Add(-96 * time.Hour)
	os.Chtimes(input, old, old)
	c := startClient(t, dir)
	c.request(t, "initialize", nil)
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"watch_dirs": []string{root}}}); m.Error != "" {
		t.Fatal(m)
	}
	m := c.request(t, "restore", map[string]any{"task": Task{ID: "directory", Source: input, Output: input, Directory: true, State: "interrupted", Time: time.Now()}})
	if m.Error != "" {
		t.Fatal(m)
	}
	if m := c.request(t, "cleanup_list", nil); m.Error != "" || string(m.Data) != "[]" {
		t.Fatal("未完成的目录输入没有清理保护", m)
	}
	if m := c.request(t, "delete", map[string]any{"task_ids": []string{"directory"}, "scope": 2}); m.Error == "" {
		t.Fatal("恢复后目录输入允许删除")
	}
	if _, err := os.Stat(filepath.Join(dir, "processed.json")); !os.IsNotExist(err) {
		t.Fatal("恢复登记写入了持久记录", err)
	}
}
