package bridge

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

func waitArchiveBatch(t *testing.T, c *testClient) {
	t.Helper()
	for _, m := range c.seen {
		if m.Event == "archive_batch_done" {
			return
		}
	}
	c.wait(t, func(m wireMessage) bool { return m.Event == "archive_batch_done" })
}
func TestProtocolArchiveAndRestore(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, root, archivedRoot := t.TempDir(), t.TempDir(), t.TempDir()
	source := packageFile(t, root, "diag_DEVICE123_1700000000.tgz")
	c := startClient(t, dir)
	c.request(t, "initialize", nil)
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"archive_dir": archivedRoot, "open_mode": "none"}}); m.Error != "" {
		t.Fatal(m.Error)
	}
	c.request(t, "enqueue", map[string]any{"paths": []string{source}})
	var original Task
	c.wait(t, func(m wireMessage) bool {
		if m.Event != "task" {
			return false
		}
		json.Unmarshal(m.Data, &original)
		return original.State == "succeeded"
	})
	before, err := monitor.ReadReportInfo(filepath.Join(original.Output, "report", "report.html"))
	if err != nil {
		t.Fatal(err)
	}
	preview := c.request(t, "archive_preview", map[string]any{"task_ids": []string{original.ID}})
	if preview.Error != "" {
		t.Fatal(preview.Error)
	}
	var plan struct {
		ID    string                `json:"id"`
		Items []monitor.ArchiveItem `json:"items"`
	}
	json.Unmarshal(preview.Data, &plan)
	if len(plan.Items) != 1 || plan.Items[0].Reason != "" {
		t.Fatal(string(preview.Data))
	}
	if m := c.request(t, "archive", map[string]any{"preview_id": "unconfirmed", "paths": []string{source}}); m.Error == "" {
		t.Fatal("未确认的归档被接受")
	}
	if m := c.request(t, "archive", map[string]any{"preview_id": plan.ID}); m.Error != "" {
		t.Fatal(m.Error)
	}
	waitArchiveBatch(t, c)
	after, err := monitor.ReadReportInfo(filepath.Join(original.Output, "report", "report.html"))
	if err != nil || after != before {
		t.Fatal("归档改写报告", err)
	}
	var state struct {
		Tasks []Task `json:"tasks"`
	}
	json.Unmarshal(c.request(t, "snapshot", nil).Data, &state)
	if len(state.Tasks) != 1 {
		t.Fatal(state.Tasks)
	}
	task := state.Tasks[0]
	if task.Source != plan.Items[0].Destination || task.Output != original.Output || task.State != original.State || !task.Time.Equal(original.Time) || task.ArchiveState != "completed" || task.CanArchive || !task.CanDelete {
		t.Fatalf("归档改写分析状态或丢失映射：%+v", task)
	}
	c.request(t, "shutdown", nil)
	c2 := startClient(t, dir)
	c2.request(t, "initialize", nil)
	// 前端可能在最后一次源路径事件前失联；恢复必须由持久记录修正旧路径及资格。
	original.CanArchive, original.CanDelete, original.ArchiveState = true, true, "copying"
	m := c2.request(t, "restore", map[string]any{"task": original})
	if m.Error != "" {
		t.Fatal(m.Error)
	}
	json.Unmarshal(m.Data, &task)
	if task.Source != plan.Items[0].Destination || task.Output != original.Output || task.ArchiveState != "completed" || task.CanArchive {
		t.Fatal(task)
	}
	c2.request(t, "enqueue", map[string]any{"paths": []string{task.Source}})
	c2.wait(t, func(m wireMessage) bool {
		if m.Event != "task" {
			return false
		}
		var newTask Task
		json.Unmarshal(m.Data, &newTask)
		return newTask.ID != original.ID && newTask.State == "succeeded" && newTask.Output == original.Output
	})
	json.Unmarshal(c2.request(t, "snapshot", nil).Data, &state)
	if len(state.Tasks) != 1 {
		t.Fatal(state.Tasks)
	}
	if m := c2.request(t, "delete", map[string]any{"task_ids": []string{state.Tasks[0].ID}, "scope": 2}); m.Error != "" {
		t.Fatal(m.Error)
	}
	if _, err := os.Stat(original.Output); !os.IsNotExist(err) {
		t.Fatal("归档后删除未使用原结果目录")
	}
}

func TestProtocolUnanalysedArchiveDoesNotCreateAnalysisTask(t *testing.T) {
	dir, root := t.TempDir(), t.TempDir()
	source := packageFile(t, root, "diag_DEVICE_1700000000.tgz")
	c := startClient(t, dir)
	c.request(t, "initialize", nil)
	c.request(t, "config", map[string]any{"config": map[string]any{"archive_dir": t.TempDir()}})
	m := c.request(t, "archive_preview", map[string]any{"paths": []string{source}})
	if m.Error != "" {
		t.Fatal(m.Error)
	}
	var plan struct {
		ID string `json:"id"`
	}
	json.Unmarshal(m.Data, &plan)
	if m := c.request(t, "archive", map[string]any{"preview_id": plan.ID}); m.Error != "" {
		t.Fatal(m.Error)
	}
	waitArchiveBatch(t, c)
	var state struct {
		Tasks []Task `json:"tasks"`
	}
	json.Unmarshal(c.request(t, "snapshot", nil).Data, &state)
	if len(state.Tasks) != 0 {
		t.Fatal("未分析原包归档产生分析任务", state.Tasks)
	}
}

func TestProtocolFailedPackageCannotArchive(t *testing.T) {
	c := startClient(t, t.TempDir())
	c.request(t, "initialize", nil)
	c.request(t, "config", map[string]any{"config": map[string]any{"archive_dir": t.TempDir(), "open_mode": "none"}})
	source := filepath.Join(t.TempDir(), "diag_BROKEN_1700000000.tgz")
	if err := os.WriteFile(source, []byte("broken"), 0644); err != nil {
		t.Fatal(err)
	}
	c.request(t, "enqueue", map[string]any{"paths": []string{source}})
	var failed Task
	c.wait(t, func(m wireMessage) bool {
		return m.Event == "task" && json.Unmarshal(m.Data, &failed) == nil && failed.State == "failed"
	})
	if failed.CanArchive || !failed.CanDelete || !strings.Contains(failed.ArchiveHint, "分析失败") {
		t.Fatalf("失败任务应只保留删除资格：%+v", failed)
	}
	if m := c.request(t, "archive_preview", map[string]any{"task_ids": []string{failed.ID}}); !strings.Contains(m.Error, "分析失败") {
		t.Fatal("任务入口未拒绝失败包", m.Error)
	}
	m := c.request(t, "archive_preview", map[string]any{"paths": []string{source}})
	if m.Error != "" {
		t.Fatal(m.Error)
	}
	var plan struct {
		Items []monitor.ArchiveItem `json:"items"`
	}
	if err := json.Unmarshal(m.Data, &plan); err != nil || len(plan.Items) != 1 || !strings.Contains(plan.Items[0].Reason, "分析失败") {
		t.Fatal("路径入口未跳过失败包", string(m.Data), err)
	}
	if m := c.request(t, "delete", map[string]any{"task_ids": []string{failed.ID}, "scope": 0}); m.Error != "" {
		t.Fatal("失败包删除被阻止", m.Error)
	}
	if _, err := os.Stat(source); !os.IsNotExist(err) {
		t.Fatal("失败包未删除", err)
	}
}
