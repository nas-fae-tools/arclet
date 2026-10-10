package bridge

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

// 真正通过管道扫描 1,000 个旧包：请求只读、取消清单无需核心写操作，只有所选包形成任务。
func TestScanCandidatesThousandReadOnlyAndSelectedSubset(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, root := t.TempDir(), t.TempDir()
	paths := make([]string, 1000)
	for i := range paths {
		paths[i] = packageFile(t, root, fmt.Sprintf("diag_%04d.tgz", i))
		at := time.Unix(1700000000+int64(i), 0)
		if err := os.Chtimes(paths[i], at, at); err != nil {
			t.Fatal(err)
		}
	}
	config, _ := json.Marshal(map[string]any{"watch_dirs": []string{root}, "monitor_enabled": false, "open_mode": "report"})
	os.WriteFile(filepath.Join(dir, "config.json"), config, 0600)
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	var list monitor.ScanCandidateResult
	if m := c.request(t, "scan_candidates", map[string]any{"root": root}); m.Error != "" || json.Unmarshal(m.Data, &list) != nil || list.Found != 1000 || len(list.Candidates) != 1000 || list.Candidates[0].Path != paths[999] {
		t.Fatal("只读扫描或候选排序错误", m.Error, len(list.Candidates))
	}
	if m := c.request(t, "snapshot", nil); !strings.Contains(string(m.Data), `"tasks":[]`) {
		t.Fatal("候选扫描产生了任务", m)
	}
	for _, selected := range [][]string{nil, {}, {paths[0], filepath.Join(t.TempDir(), "diag_outside.tgz")}} {
		if m := c.request(t, "scan_folder", map[string]any{"root": root, "mode": "selected", "paths": selected}); m.Error == "" {
			t.Fatal("无效选择回退到全部分析", m)
		}
	}
	if m := c.request(t, "scan_folder", map[string]any{"root": root, "mode": "unknown"}); m.Error == "" {
		t.Fatal("无效扫描模式被接受", m)
	}
	var selected monitor.ScanResult
	if m := c.request(t, "scan_folder", map[string]any{"root": root, "mode": "selected", "paths": paths[:2]}); m.Error != "" || json.Unmarshal(m.Data, &selected) != nil || selected != (monitor.ScanResult{Found: 2, Queued: 2}) {
		t.Fatal("没有只分析所选日志包", m)
	}
	done := map[string]bool{}
	for len(done) != 2 {
		m := c.wait(t, func(m wireMessage) bool {
			var task Task
			return m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.State == "succeeded"
		})
		var task Task
		json.Unmarshal(m.Data, &task)
		if !task.SuppressAutoOpen || task.Source != paths[0] && task.Source != paths[1] {
			t.Fatal("批量标记丢失或未选包被分析", task)
		}
		done[task.Source] = true
	}
	for _, m := range c.seen {
		var task Task
		if m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.Source != paths[0] && task.Source != paths[1] {
			t.Fatal("未选包产生任务", task)
		}
	}
	if m := c.request(t, "scan_candidates", map[string]any{"root": root}); m.Error != "" || json.Unmarshal(m.Data, &list) != nil || list.Skipped != 2 || len(list.Candidates) != 998 {
		t.Fatal("重复扫描没有跳过已完成包", m.Error, list.Skipped)
	}
	if m := c.request(t, "scan_folder", map[string]any{"root": root, "mode": "selected", "paths": paths[2:3]}); m.Error != "" {
		t.Fatal(m)
	}
	m := c.wait(t, func(m wireMessage) bool {
		var task Task
		return m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.Source == paths[2] && task.State == "succeeded"
	})
	var single Task
	json.Unmarshal(m.Data, &single)
	if single.SuppressAutoOpen {
		t.Fatal("单包没有沿用原完成后设置")
	}
	if _, err := os.Stat(filepath.Join(dir, "processed.json")); err != nil {
		t.Fatal(err)
	}
}
