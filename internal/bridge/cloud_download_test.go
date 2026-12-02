package bridge

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

// 完整文件发布到既有目录后，使用真实核心和分析器核对云端逐包提交、报告及重复提交。
func TestCloudDownloadHandoffUsesExistingQueue(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, root := t.TempDir(), t.TempDir()
	config, _ := json.Marshal(map[string]any{"watch_dirs": []string{root}, "monitor_enabled": false, "open_mode": "none"})
	if err := os.WriteFile(filepath.Join(dir, "config.json"), config, 0600); err != nil {
		t.Fatal(err)
	}
	path := packageFile(t, root, "diag_CLOUD_2612011000.tgz")
	partial := filepath.Join(root, ".download.part")
	if err := os.Rename(path, partial); err != nil {
		t.Fatal(err)
	}
	if found, err := archiveInputs(t.Context(), []string{root}); err != nil || len(found) != 0 {
		t.Fatal("下载中的半包被扫描", found, err)
	}
	if err := os.Rename(partial, path); err != nil {
		t.Fatal(err)
	}
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	request := map[string]any{"paths": []string{path}, "mode": "new", "suppress_auto_open": true}
	if m := c.request(t, "enqueue", request); m.Error != "" || string(m.Data) != "1" {
		t.Fatal("暂停监控时完整下载包无法提交", m)
	}
	var completed Task
	c.wait(t, func(m wireMessage) bool {
		return m.Event == "task" && json.Unmarshal(m.Data, &completed) == nil && completed.Source == path && completed.State == "succeeded"
	})
	if !completed.SuppressAutoOpen || completed.ReportState != "available" {
		t.Fatal("逐包提交丢失批次策略或未生成报告", completed)
	}
	if _, err := os.Stat(filepath.Join(completed.Output, "report", "report.html")); err != nil {
		t.Fatal("实际报告不存在", err)
	}
	if m := c.request(t, "enqueue", request); m.Error != "" || string(m.Data) != "0" {
		t.Fatal("已完成文件重复分析", m)
	}
	if tasks := historyTasks(t, c.request(t, "snapshot", nil)); len(tasks) != 1 || !tasks[0].SuppressAutoOpen {
		t.Fatal("重试产生重复任务或快照丢失批次策略", tasks)
	}
}
