package bridge

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// 通过真实配置请求和队列生成报告，覆盖从持久化配置到分析器选项的完整链路。
func TestReportLayoutConfigurationAndGeneration(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, input := t.TempDir(), t.TempDir()
	if err := os.WriteFile(filepath.Join(input, "sysinfo.json"), []byte(`{"sn":"LAYOUT-TEST"}`), 0600); err != nil {
		t.Fatal(err)
	}
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" || !strings.Contains(string(m.Data), `"report_layout":"single"`) {
		t.Fatal("新配置布局不是单页", m)
	}
	lastTaskID := ""
	for _, layout := range []string{"sidebar", "single"} {
		if m := c.request(t, "config", map[string]any{"config": map[string]any{"report_layout": layout}}); m.Error != "" {
			t.Fatal(m)
		}
		path := filepath.Join(input, "report", "report.html")
		previous, _ := os.ReadFile(path)
		for _, invalid := range []any{"invalid", "", 1} {
			if m := c.request(t, "config", map[string]any{"config": map[string]any{"report_layout": invalid}}); m.Error == "" {
				t.Fatal("无效布局被接受", invalid)
			}
		}
		if m := c.request(t, "snapshot", nil); !strings.Contains(string(m.Data), `"report_layout":"`+layout+`"`) {
			t.Fatal("无效布局更改了配置", m)
		}
		current, _ := os.ReadFile(path)
		if !bytes.Equal(previous, current) {
			t.Fatal("修改设置直接重写了旧报告")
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
			if task.ID == lastTaskID {
				return false
			}
			if task.State == "failed" {
				t.Fatal(task)
			}
			if task.Source == input && task.State == "succeeded" {
				lastTaskID = task.ID
				return true
			}
			return false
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
		if strings.Contains(string(data), `<aside class="report-sidebar">`) != (layout == "sidebar") {
			t.Fatal("队列未使用当前保存的布局", layout)
		}
		if !strings.Contains(string(data), "LAYOUT-TEST") {
			t.Fatal("布局切换丢失设备身份")
		}
	}
}
