//go:build windows

package monitor

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// NAS 日志可能保留 Linux 的末尾点文件名；普通 Windows 路径会把 log. 当成 log。
// 使用扩展路径在隔离目录重现，清理扫描不能因无关日志文件而中止或删除原始目录。
func TestManualCleanupWithTrailingDotLog(t *testing.T) {
	store := testStore(t)
	root := t.TempDir()
	samba := filepath.Join(root, "原始日志", "diag", "samba")
	if err := os.MkdirAll(samba, 0755); err != nil {
		t.Fatal(err)
	}
	logPath := `\\?\` + filepath.Join(samba, "log.")
	if err := os.WriteFile(logPath, []byte("log"), 0600); err != nil {
		t.Fatal(err)
	}
	// 测试结束仍用扩展路径移除特殊文件名，避免依赖普通路径的归一化行为。
	t.Cleanup(func() {
		if err := os.Remove(logPath); err != nil {
			t.Error(err)
		}
	})
	out := makeOldOutput(t, root, "已分析结果")
	if err := store.Update(func(c *Config) { c.WatchDirs = []string{root} }); err != nil {
		t.Fatal(err)
	}
	events := make(chan Event, 100)
	e := NewEngine(store, func(ev Event) { events <- ev })
	defer e.Stop()
	plan, err := e.CleanupPlan(root)
	if err != nil || len(plan.Outputs) != 1 || plan.Outputs[0] != out || len(plan.Sources) != 0 {
		t.Fatal("特殊日志文件名不应阻断清理或扩大范围：", plan, err)
	}
	if accepted, err := e.CleanSelectedIn(root, true, plan.Outputs); !accepted || err != nil {
		t.Fatal(accepted, err)
	}
	if ev := awaitEvent(t, events, "clean_done"); strings.Contains(ev.Message, "失败") || len(ev.Paths) != 1 || ev.Paths[0] != out {
		t.Fatal(ev)
	}
	if _, err := os.Stat(out); !os.IsNotExist(err) {
		t.Fatal("已确认的解压结果未删除：", err)
	}
	if data, err := os.ReadFile(logPath); err != nil || string(data) != "log" {
		t.Fatal("原始日志应保留：", err)
	}
}
