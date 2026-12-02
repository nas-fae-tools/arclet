package bridge

import (
	"archive/zip"
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

func TestClientZipCoreHandoffAndRestore(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, root := t.TempDir(), t.TempDir()
	config, _ := json.Marshal(map[string]any{"watch_dirs": []string{root}, "monitor_enabled": false, "open_mode": "none"})
	os.WriteFile(filepath.Join(dir, "config.json"), config, 0600)
	source := filepath.Join(root, "mac.zip")
	f, err := os.Create(source)
	if err != nil {
		t.Fatal(err)
	}
	z := zip.NewWriter(f)
	w, _ := z.Create("MainProcess_darwin_80330.log")
	w.Write([]byte("UGREEN NAS original"))
	z.Close()
	f.Close()
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	if m := c.request(t, "enqueue", map[string]any{"paths": []string{source}, "mode": "new", "platform": "macOS"}); m.Error != "" || string(m.Data) != "1" {
		t.Fatal(m)
	}
	var completed Task
	c.wait(t, func(m wireMessage) bool {
		return m.Event == "task" && json.Unmarshal(m.Data, &completed) == nil && completed.Source == source && completed.State == "succeeded"
	})
	if completed.ProcessingKind != "client_extract" || completed.LogTypeLabel != "macOS" || completed.ReportState != "none" || completed.CanDelete || completed.CanArchive {
		t.Fatal(completed)
	}
	if _, err := os.Stat(filepath.Join(completed.Output, "report", "report.html")); !os.IsNotExist(err) {
		t.Fatal("客户端不能生成 NAS 报告", err)
	}
	if m := c.request(t, "enqueue", map[string]any{"paths": []string{source}, "mode": "new"}); m.Error != "" || string(m.Data) != "0" {
		t.Fatal("监控和云端重复入队", m)
	}
	completed.ID = "restored-client"
	completed.ProcessingKind, completed.LogTypeLabel, completed.ReportState = "fake", "fake", "available"
	var restored Task
	m := c.request(t, "restore", map[string]any{"task": completed})
	if m.Error != "" || json.Unmarshal(m.Data, &restored) != nil || restored.ProcessingKind != "client_extract" || restored.LogTypeLabel != "macOS" || restored.ReportState != "none" {
		t.Fatal("恢复应重新核验核心记录", m)
	}
	plan := c.request(t, "cleanup_list", map[string]any{"root": root, "mode": "all"})
	var paths struct{ Outputs, Sources []string }
	if plan.Error != "" || json.Unmarshal(plan.Data, &paths) != nil || len(paths.Outputs) != 1 || len(paths.Sources) != 0 {
		t.Fatal(plan)
	}
	if m := c.request(t, "cleanup", map[string]any{"root": root, "mode": "all", "paths": paths.Outputs}); m.Error != "" {
		t.Fatal(m)
	}
	c.wait(t, func(m wireMessage) bool { return m.Event == "client_artifacts_removed" })
	c.wait(t, func(m wireMessage) bool { return m.Event == "clean_done" })
	if tasks := historyTasks(t, c.request(t, "snapshot", nil)); len(tasks) != 0 {
		t.Fatal("清理后主列表仍有旧客户端记录", tasks)
	}
	if _, err := os.Stat(source); err != nil {
		t.Fatal("默认清理误删原包", err)
	}
}

func TestMobileBeginProtocol(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, root := t.TempDir(), t.TempDir()
	config, _ := json.Marshal(map[string]any{"watch_dirs": []string{root}, "monitor_enabled": false})
	os.WriteFile(filepath.Join(dir, "config.json"), config, 0600)
	source := filepath.Join(root, "ios.zip")
	os.WriteFile(source, []byte("complete source identity fixture"), 0600)
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	if m := c.request(t, "client_artifacts", map[string]any{"source": source, "platform": "iOS", "pending": true}); m.Error != "" || string(m.Data) != "true" {
		t.Fatal("旧登记协议应保持兼容", m)
	}
	if m := c.request(t, "client_activity", map[string]any{"root": root, "enabled": true}); m.Error != "" {
		t.Fatal(m)
	}
	m := c.request(t, "client_artifacts", map[string]any{"mode": "begin", "source": source, "platform": "iOS"})
	var begin struct {
		Reset   bool   `json:"reset_decode"`
		Archive string `json:"result_archive"`
		Output  string `json:"output"`
	}
	if m.Error != "" || json.Unmarshal(m.Data, &begin) != nil || begin.Reset || begin.Archive != "" || begin.Output != "" {
		t.Fatal("同一原包应保留服务编号，回复有效产物清单", m)
	}
	if m := c.request(t, "client_artifacts", map[string]any{"mode": "invalid", "source": source, "platform": "iOS"}); m.Error == "" {
		t.Fatal("未知模式应拒绝")
	}
}
