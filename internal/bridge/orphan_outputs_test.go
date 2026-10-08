package bridge

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestOrphanDirectoryTaskDeletionAndRestore(t *testing.T) {
	root, data := t.TempDir(), t.TempDir()
	input := filepath.Join(root, "备注_DIAG_directory")
	if err := os.MkdirAll(input, 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(input, "syslog"), []byte("2026-10-08 ordinary log\n"), 0644); err != nil {
		t.Fatal(err)
	}
	c := startClient(t, data)
	c.request(t, "initialize", nil)
	c.request(t, "config", map[string]any{"config": map[string]any{"open_mode": "none", "watch_dirs": []string{root}}})
	if m := c.request(t, "enqueue", map[string]any{"paths": []string{input}}); m.Error != "" {
		t.Fatal(m)
	}
	var task Task
	completed := func(m wireMessage) bool {
		if m.Event != "task" {
			return false
		}
		if err := json.Unmarshal(m.Data, &task); err != nil {
			t.Fatal(err)
		}
		if task.State == "waiting" || task.State == "running" {
			if task.CanDelete {
				t.Fatal("活动任务获得删除资格", task)
			}
		}
		return task.Source == input && task.State == "succeeded"
	}
	found := false
	for _, m := range c.seen {
		if completed(m) {
			found = true
			break
		}
	}
	if !found {
		c.wait(t, completed)
	}
	if !task.Directory || !task.CanDelete {
		t.Fatal("目录事件遗漏核心删除资格", task)
	}
	if m := c.request(t, "snapshot", nil); m.Error != "" || !strings.Contains(string(m.Data), `"can_delete":true`) {
		t.Fatal("快照未重新计算删除资格", m)
	}
	// 源包从未存在；报告消失也不能让明确选中的解压目录丢失删除资格。
	if err := os.Remove(filepath.Join(input, "report", "report.html")); err != nil {
		t.Fatal(err)
	}
	if m := c.request(t, "delete", map[string]any{"task_ids": []string{task.ID}, "scope": 0}); m.Error == "" {
		t.Fatal("目录任务接受了仅源包删除")
	}
	c.request(t, "shutdown", nil)
	next := startClient(t, data)
	next.request(t, "initialize", nil)
	task.CanDelete = false
	m := next.request(t, "restore", map[string]any{"task": task})
	var restored Task
	if err := json.Unmarshal(m.Data, &restored); m.Error != "" || err != nil || !restored.CanDelete {
		t.Fatal("恢复必须重算删除资格，不信任前端能力字段", m, err)
	}
	if m := next.request(t, "cleanup_list", map[string]any{"root": root, "mode": "all"}); m.Error != "" || !strings.Contains(string(m.Data), "DIAG_directory") {
		t.Fatal("目录输入自身未列入手动清理", m)
	}
	if m := next.request(t, "delete", map[string]any{"task_ids": []string{task.ID}, "scope": 2}); m.Error != "" {
		t.Fatal(m)
	}
	if _, err := os.Stat(input); !os.IsNotExist(err) {
		t.Fatal("无源包和报告的目录任务未删除", err)
	}
}

func TestRestoreCannotGrantOrdinaryDirectoryDeletion(t *testing.T) {
	input := t.TempDir()
	c := startClient(t, t.TempDir())
	c.request(t, "initialize", nil)
	m := c.request(t, "restore", map[string]any{"task": Task{ID: "ordinary", Source: input, Output: input, Directory: true, CanDelete: true, State: "interrupted", Time: time.Now()}})
	var task Task
	if err := json.Unmarshal(m.Data, &task); m.Error != "" || err != nil || task.CanDelete {
		t.Fatal("普通目录恢复时信任了伪造删除资格", m, err)
	}
	if m := c.request(t, "delete", map[string]any{"task_ids": []string{task.ID}, "scope": 2}); m.Error == "" {
		t.Fatal("普通目录删除保护失效")
	}
}

func TestOuterCleanupUpdatesNestedReportState(t *testing.T) {
	s, root := reportServer(t)
	outer := filepath.Join(root, "diag_outer")
	nested := filepath.Join(outer, "diag_nested")
	sibling := outer + "-sibling"
	for _, path := range []string{nested, sibling} {
		if err := os.MkdirAll(filepath.Join(path, "report"), 0755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(path, "report", "report.html"), []byte("report"), 0644); err != nil {
			t.Fatal(err)
		}
	}
	finishReport(s, "nested", nested)
	finishReport(s, "sibling", sibling)
	if err := os.RemoveAll(outer); err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(filepath.Join(sibling, "report", "report.html")); err != nil {
		t.Fatal(err)
	}
	s.refreshReports([]string{outer})
	if s.tasks["nested"].ReportState != "cleaned" || s.tasks["sibling"].ReportState != "missing" {
		t.Fatal("外层删除应更新内部报告，但不能影响同前缀目录", s.tasks)
	}
}

func TestMixedTasksDeleteSharedDirectoryOnce(t *testing.T) {
	for _, scope := range []int{1, 2} {
		t.Run(map[int]string{1: "output", 2: "both"}[scope], func(t *testing.T) {
			root, data := t.TempDir(), t.TempDir()
			output := filepath.Join(root, "diag_shared")
			source := output + ".tgz"
			if err := os.Mkdir(output, 0755); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(source, []byte("source"), 0644); err != nil {
				t.Fatal(err)
			}
			c := startClient(t, data)
			c.request(t, "initialize", nil)
			for _, task := range []Task{
				{ID: "archive", Source: source, Output: output, State: "succeeded", Time: time.Now()},
				{ID: "directory", Source: output, Output: output, Directory: true, State: "succeeded", Time: time.Now()},
			} {
				if m := c.request(t, "restore", map[string]any{"task": task}); m.Error != "" {
					t.Fatal(m)
				}
			}
			if m := c.request(t, "delete", map[string]any{"task_ids": []string{"archive", "directory"}, "scope": scope}); m.Error != "" {
				t.Fatal(m)
			}
			if _, err := os.Stat(output); !os.IsNotExist(err) {
				t.Fatal("混合删除遗漏解压目录", err)
			}
			if _, err := os.Stat(source); os.IsNotExist(err) != (scope == 2) {
				t.Fatal("混合删除源包范围错误", err)
			}
			log, err := os.ReadFile(filepath.Join(data, "monitor.log"))
			if err != nil || strings.Count(string(log), "已删除："+output+"\n") != 1 {
				t.Fatal("共享目录应仅执行一次删除", string(log), err)
			}
		})
	}
}
