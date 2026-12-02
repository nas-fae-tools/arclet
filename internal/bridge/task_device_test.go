package bridge

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

func TestTaskDeviceReadsOldRecordWithoutReanalysis(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, root := t.TempDir(), t.TempDir()
	output := filepath.Join(root, "diag_old")
	if err := os.MkdirAll(output, 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(output, "sysinfo.json"), []byte(`{"disk":{"sn":"DISK"},"sn":"NAS-OLD"}`), 0600); err != nil {
		t.Fatal(err)
	}
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	if m := c.request(t, "restore", map[string]any{"task": Task{ID: "old", Source: output, Output: output, Directory: true, State: "succeeded", DeviceSerial: "UNTRUSTED"}}); m.Error != "" {
		t.Fatal(m)
	}
	m := c.request(t, "task_device", map[string]any{"task_ids": []string{"old"}})
	if m.Error != "" || !strings.Contains(string(m.Data), "NAS-OLD") || strings.Contains(string(m.Data), "UNTRUSTED") {
		t.Fatal(m)
	}
	if m := c.request(t, "task_device", map[string]any{"task_ids": []string{"unknown"}, "paths": []string{output}}); m.Error == "" {
		t.Fatal("接受了未登记的任务", m)
	}
	if m := c.request(t, "task_device", map[string]any{"task_ids": []string{"old", "old"}}); m.Error == "" {
		t.Fatal("接受了多任务身份查询", m)
	}
	for _, m := range c.seen {
		var task Task
		if m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.State == "running" {
			t.Fatal("只读查询触发分析", task)
		}
	}
	source := packageFile(t, root, "failed.tgz")
	staleOutput := analyzer.ArchiveOutputDirectory(source)
	if err := os.MkdirAll(staleOutput, 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(staleOutput, "sysinfo.json"), []byte(`{"sn":"STALE-DEVICE"}`), 0600); err != nil {
		t.Fatal(err)
	}
	if m := c.request(t, "restore", map[string]any{"task": Task{ID: "failed", Source: source, Output: staleOutput, State: "failed"}}); m.Error != "" {
		t.Fatal(m)
	}
	if m := c.request(t, "task_device", map[string]any{"task_ids": []string{"failed"}}); m.Error != "" || strings.Contains(string(m.Data), "STALE-DEVICE") {
		t.Fatal("失败原包借用了旧输出身份", m)
	}
}

func TestTaskDeviceAnalysisPersistenceAndHistory(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, root := t.TempDir(), t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "sysinfo.json"), []byte(`{"sn":"NAS-PERSISTED"}`), 0600); err != nil {
		t.Fatal(err)
	}
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	if m := c.request(t, "enqueue", map[string]any{"paths": []string{root}, "mode": "new"}); m.Error != "" {
		t.Fatal(m)
	}
	var completed Task
	c.wait(t, func(m wireMessage) bool {
		return m.Event == "task" && json.Unmarshal(m.Data, &completed) == nil && completed.State == "succeeded"
	})
	if completed.DeviceSerial != "NAS-PERSISTED" {
		t.Fatal("完成事件缺少设备身份", completed)
	}
	if m := c.request(t, "task_device", map[string]any{"task_ids": []string{completed.ID}}); m.Error != "" || !strings.Contains(string(m.Data), "NAS-PERSISTED") {
		t.Fatal(m)
	}
	// 直接重新打开磁盘记录核对实际持久化，不能只验证进程内的任务字段。
	store, err := monitor.NewStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	if rec := store.Records()[outputKey(root)]; rec.DeviceSerial != "NAS-PERSISTED" {
		t.Fatal("处理记录没有保存设备身份", rec)
	}
	if m := c.request(t, "shutdown", nil); m.Error != "" {
		t.Fatal(m)
	}
	restarted := startClient(t, dir)
	tasks := historyTasks(t, restarted.request(t, "initialize", nil))
	if len(tasks) != 1 || tasks[0].DeviceSerial != "NAS-PERSISTED" {
		t.Fatal("重启历史丢失设备序列号", tasks)
	}
}
