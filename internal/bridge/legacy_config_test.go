package bridge

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// 真实旧配置经过管道保存和队列分析后统一生成单页，已有报告只在重新分析时更新。
func TestLegacySidebarConfigGeneratesSinglePageReport(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, input := t.TempDir(), t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "config.json"), []byte(`{"report_layout":"sidebar","open_mode":"none","recent_count":9,"monitor_enabled":false}`), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(input, "sysinfo.json"), []byte(`{"sn":"REPORT-TEST"}`), 0600); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(input, "report", "report.html")
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		t.Fatal(err)
	}
	previous := []byte(`<aside class="report-sidebar">旧报告</aside>`)
	if err := os.WriteFile(path, previous, 0600); err != nil {
		t.Fatal(err)
	}
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" || strings.Contains(string(m.Data), "report_layout") {
		t.Fatal("初始化仍返回已移除布局设置", m)
	}
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"report_layout": "sidebar", "recent_count": 7}}); m.Error != "" {
		t.Fatal(m)
	}
	if m := c.request(t, "snapshot", nil); strings.Contains(string(m.Data), "report_layout") || !strings.Contains(string(m.Data), `"recent_count":7`) || !strings.Contains(string(m.Data), `"open_mode":"none"`) {
		t.Fatal("旧字段影响了其它设置", m)
	}
	if current, err := os.ReadFile(path); err != nil || !bytes.Equal(previous, current) {
		t.Fatal("读取或保存设置重写了旧报告", err)
	}
	start := len(c.seen)
	if m := c.request(t, "enqueue", map[string]any{"paths": []string{input}}); m.Error != "" || string(m.Data) != "1" {
		t.Fatal(m)
	}
	finished := func(m wireMessage) bool {
		if m.Event != "task" {
			return false
		}
		var task Task
		if err := json.Unmarshal(m.Data, &task); err != nil {
			t.Fatal(err)
		}
		if task.State == "failed" {
			t.Fatal(task)
		}
		return task.Source == input && task.State == "succeeded"
	}
	done := false
	for _, m := range c.seen[start:] {
		done = finished(m) || done
	}
	if !done {
		c.wait(t, finished)
	}
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	report := string(data)
	if strings.Contains(report, `class="report-sidebar"`) || strings.Contains(report, `id="report-overview"`) || !strings.Contains(report, `<input id="q" type="search"`) || !strings.Contains(report, "REPORT-TEST") {
		t.Fatal("旧布局配置未生成完整单页报告")
	}
}
