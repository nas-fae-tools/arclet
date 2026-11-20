package bridge

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

// 真正通过管道扫描 1,000 个旧包：请求只读、取消清单无需核心写操作，只有所选包形成任务。
func TestScanCandidatesThousandReadOnlyAndSelectedSubset(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, root := t.TempDir(), t.TempDir()
	paths := make([]string, 1000)
	for i := range paths {
		name := fmt.Sprintf("diag_%04d.tgz", i)
		// 候选发现按名称识别；只有被选中的三份需要可供分析的压缩包。
		if i < 3 {
			paths[i] = packageFile(t, root, name)
		} else {
			paths[i] = filepath.Join(root, name)
			if err := os.WriteFile(paths[i], []byte("candidate"), 0600); err != nil {
				t.Fatal(err)
			}
		}
		at := time.Unix(1700000000+int64(i), 0)
		if err := os.Chtimes(paths[i], at, at); err != nil {
			t.Fatal(err)
		}
	}
	config, _ := json.Marshal(map[string]any{"watch_dirs": []string{root}, "monitor_enabled": false, "open_mode": "report"})
	if err := os.WriteFile(filepath.Join(dir, "config.json"), config, 0600); err != nil {
		t.Fatal(err)
	}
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
	if entries, err := os.ReadDir(root); err != nil || len(entries) != len(paths) {
		t.Fatal("候选扫描创建了输出", err)
	}
	if _, err := os.Stat(filepath.Join(dir, "processed.json")); !os.IsNotExist(err) {
		t.Fatal("候选扫描写入了处理记录", err)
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
	// 协议层核对准入和事件；稳定时限由 monitor 的模拟时钟测试验证，避免每批实等六秒。
	if m := c.request(t, "scan_candidates", map[string]any{"root": root}); m.Error != "" || json.Unmarshal(m.Data, &list) != nil || list.Skipped != 2 || len(list.Candidates) != 998 {
		t.Fatal("重复扫描没有跳过已入队包", m.Error, list.Skipped)
	}
	if m := c.request(t, "scan_folder", map[string]any{"root": root, "mode": "selected", "paths": paths[2:3]}); m.Error != "" {
		t.Fatal(m)
	}
	tasks := historyTasks(t, c.request(t, "snapshot", nil))
	if len(tasks) != 3 {
		t.Fatal("所选包没有各自生成任务，或未选包产生任务", tasks)
	}
	for _, task := range tasks {
		if task.Source != paths[0] && task.Source != paths[1] && task.Source != paths[2] || task.SuppressAutoOpen != (task.Source != paths[2]) {
			t.Fatal("任务范围或单包/批量完成策略错误", task)
		}
	}
	seen := map[string]bool{}
	for _, m := range c.seen {
		var task Task
		if m.Event == "task" && json.Unmarshal(m.Data, &task) == nil {
			if task.Source != paths[0] && task.Source != paths[1] && task.Source != paths[2] || task.SuppressAutoOpen != (task.Source != paths[2]) {
				t.Fatal("任务事件的范围或完成策略错误", task)
			}
			seen[task.Source] = true
		}
	}
	if len(seen) != 3 {
		t.Fatal("所选任务没有各自发送管道事件", seen)
	}
	for _, path := range paths[3:] {
		if _, err := os.Stat(analyzer.OutputDirectory(path, "")); !os.IsNotExist(err) {
			t.Fatal("未选包产生输出", path, err)
		}
	}
}
