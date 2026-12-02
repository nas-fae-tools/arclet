package bridge

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

func TestCloudDefaultsConfig(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "config.json")
	if err := os.WriteFile(path, []byte(`{"open_mode":"none"}`), 0600); err != nil {
		t.Fatal(err)
	}
	c := startClient(t, dir)
	read := func() monitor.Config {
		var state struct {
			Config monitor.Config `json:"config"`
		}
		if err := json.Unmarshal(c.request(t, "snapshot", nil).Data, &state); err != nil {
			t.Fatal(err)
		}
		return state.Config
	}
	if cfg := read(); cfg.CloudQueryDays != 1 || cfg.CloudListType != "firmware" || cfg.CloudExpandList || cfg.OpenMode != "none" || cfg.CloudSerialHistoryLimit != 5 {
		t.Fatal("旧配置默认值错误", cfg)
	}
	for _, days := range []int{1, 3, 7} {
		limit := map[int]int{1: 0, 3: 1, 7: 10}[days]
		if m := c.request(t, "config", map[string]any{"config": map[string]any{"cloud_query_days": days, "cloud_list_type": "", "cloud_expand_list": true, "cloud_serial_history_limit": limit}}); m.Error != "" {
			t.Fatal(m)
		}
		if cfg := read(); cfg.CloudQueryDays != days || cfg.CloudListType != "" || !cfg.CloudExpandList || cfg.CloudSerialHistoryLimit != limit {
			t.Fatal("合法设置未生效", cfg)
		}
	}
	for _, patch := range []map[string]any{
		{"cloud_query_days": 0}, {"cloud_query_days": 2}, {"cloud_query_days": 8}, {"cloud_query_days": 1.5},
		{"cloud_list_type": "unknown"}, {"cloud_expand_list": "true"},
		{"cloud_serial_history_limit": -1}, {"cloud_serial_history_limit": 11}, {"cloud_serial_history_limit": 100}, {"cloud_serial_history_limit": 1.5},
	} {
		if m := c.request(t, "config", map[string]any{"config": patch}); m.Error == "" {
			t.Fatal("非法设置被接受", patch)
		}
		if cfg := read(); cfg.CloudQueryDays != 7 || cfg.CloudListType != "" || !cfg.CloudExpandList || cfg.CloudSerialHistoryLimit != 10 {
			t.Fatal("非法更新污染配置", cfg)
		}
	}
	store, err := monitor.NewStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	if cfg := store.Config(); cfg.CloudQueryDays != 7 || cfg.CloudListType != "" || !cfg.CloudExpandList || cfg.CloudSerialHistoryLimit != 10 {
		t.Fatal("重启未恢复偏好", cfg)
	}
	store.Close()
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(path, 0700); err != nil {
		t.Fatal(err)
	}
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"cloud_query_days": 1, "cloud_list_type": "client", "cloud_expand_list": false, "cloud_serial_history_limit": 2}}); m.Error == "" {
		t.Fatal("未报告保存失败")
	}
	if cfg := read(); cfg.CloudQueryDays != 7 || cfg.CloudListType != "" || !cfg.CloudExpandList || cfg.CloudSerialHistoryLimit != 10 {
		t.Fatal("保存失败未回滚", cfg)
	}
}

func TestCloudStoredDefaults(t *testing.T) {
	for _, tc := range []struct {
		input string
		limit int
	}{
		{`{}`, 5},
		{`{"cloud_query_days":99,"cloud_list_type":"unknown","cloud_serial_history_limit":0}`, 0},
		{`{"cloud_serial_history_limit":100}`, 10},
		{`{"cloud_serial_history_limit":101}`, 5},
		{`{"cloud_serial_history_limit":-1}`, 5},
	} {
		dir := t.TempDir()
		if err := os.WriteFile(filepath.Join(dir, "config.json"), []byte(tc.input), 0600); err != nil {
			t.Fatal(err)
		}
		store, err := monitor.NewStore(dir)
		if err != nil {
			t.Fatal(err)
		}
		cfg := store.Config()
		store.Close()
		if cfg.CloudQueryDays != 1 || cfg.CloudListType != "firmware" || cfg.CloudExpandList || cfg.CloudSerialHistoryLimit != tc.limit {
			t.Fatal("缺省或无效历史偏好未恢复默认", cfg)
		}
	}
}
