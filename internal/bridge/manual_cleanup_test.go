package bridge

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

// 重现真实反馈的数量，但所有发现和删除都只发生在测试临时目录。
func TestManualCleanup469UnprocessedPackages(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, root := t.TempDir(), t.TempDir()
	for i := range 469 {
		if err := os.WriteFile(filepath.Join(root, fmt.Sprintf("diag_%03d.tgz", i)), []byte("fixture"), 0600); err != nil {
			t.Fatal(err)
		}
	}
	config, _ := json.Marshal(map[string]any{"watch_dirs": []string{root}, "monitor_enabled": false, "clean_sources": false})
	if err := os.WriteFile(filepath.Join(dir, "config.json"), config, 0600); err != nil {
		t.Fatal(err)
	}
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	var scan monitor.ScanCandidateResult
	m := c.request(t, "scan_candidates", map[string]any{"root": root})
	if m.Error != "" || json.Unmarshal(m.Data, &scan) != nil || scan.Found != 469 {
		t.Fatal(m)
	}
	var plan monitor.CleanupPlan
	m = c.request(t, "cleanup_list", map[string]any{"root": root, "mode": "all"})
	if m.Error != "" || json.Unmarshal(m.Data, &plan) != nil || len(plan.Sources) != 0 {
		t.Fatal(m)
	}
	m = c.request(t, "cleanup_list", map[string]any{"root": root, "mode": "manual"})
	if m.Error != "" || json.Unmarshal(m.Data, &plan) != nil || len(plan.Sources) != 469 || len(plan.Outputs) != 0 {
		t.Fatal("手动清理没有发现扫描中的未分析包", m)
	}
	// 预览后取消就是不发送执行请求，磁盘和处理记录都不发生变化。
	if entries, err := os.ReadDir(root); err != nil || len(entries) != 469 {
		t.Fatal(err, len(entries))
	}
	if m := c.request(t, "snapshot", nil); m.Error != "" {
		t.Fatal(m)
	}
	m = c.request(t, "cleanup", map[string]any{"root": root, "mode": "manual", "paths": plan.Sources})
	if m.Error != "" || string(m.Data) != "true" {
		t.Fatal(m)
	}
	deadline := time.Now().Add(8 * time.Second)
	for {
		entries, err := os.ReadDir(root)
		if err != nil {
			t.Fatal(err)
		}
		if len(entries) == 0 {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("仍有 %d 个包", len(entries))
		}
		time.Sleep(10 * time.Millisecond)
	}
	if data, err := os.ReadFile(filepath.Join(dir, "processed.json")); err == nil && string(data) != "{}" {
		t.Fatalf("未分析包不应产生处理记录：%s", data)
	}
}
