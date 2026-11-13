package monitor

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// 已移除的布局字段按普通未知 JSON 字段忽略，不能影响其它设置及记录。
func TestStoreIgnoresLegacyReportLayout(t *testing.T) {
	for _, layout := range []string{`"sidebar"`, `"single"`, `"unknown"`, `1`, `null`} {
		t.Run(layout, func(t *testing.T) {
			dir := t.TempDir()
			path := filepath.Join(dir, "config.json")
			original := []byte(`{"report_layout":` + layout + `,"open_mode":"none","recent_count":9,"monitor_enabled":false}`)
			if err := os.WriteFile(path, original, 0600); err != nil {
				t.Fatal(err)
			}
			s, err := NewStore(dir)
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { s.Close() })
			if c := s.Config(); c.OpenMode != "none" || c.RecentCount != 9 || c.MonitorEnabled {
				t.Fatalf("旧布局字段影响了其它设置：%+v", c)
			}
			if data, err := os.ReadFile(path); err != nil || string(data) != string(original) {
				t.Fatalf("加载旧配置不应改写原文件：%s, %v", data, err)
			}
			if err := s.Update(func(c *Config) { c.RecentCount = 7 }); err != nil {
				t.Fatal(err)
			}
			if data, err := os.ReadFile(path); err != nil || strings.Contains(string(data), "report_layout") {
				t.Fatalf("保存设置仍写入已移除字段：%s, %v", data, err)
			}
			reopened, err := NewStore(dir)
			if err != nil {
				t.Fatal(err)
			}
			defer reopened.Close()
			if c := reopened.Config(); c.OpenMode != "none" || c.RecentCount != 7 || c.MonitorEnabled {
				t.Fatalf("保存并重开后设置丢失：%+v", c)
			}
		})
	}
}
