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

func TestCloudDownloadDirectoryPinsLegacyLocation(t *testing.T) {
	dir, first, second := t.TempDir(), t.TempDir(), t.TempDir()
	input, _ := json.Marshal(map[string]any{"watch_dirs": []string{first, second}, "open_mode": "none"})
	if err := os.WriteFile(filepath.Join(dir, "config.json"), input, 0600); err != nil {
		t.Fatal(err)
	}
	c := startClient(t, dir)
	read := func() string {
		var state struct {
			Config struct {
				Directory string `json:"cloud_download_dir"`
			} `json:"config"`
		}
		if err := json.Unmarshal(c.request(t, "snapshot", nil).Data, &state); err != nil {
			t.Fatal(err)
		}
		return state.Config.Directory
	}
	if read() != first {
		t.Fatal("旧配置未固定原第一个监控目录为默认下载位置")
	}
	if reply := c.request(t, "config", map[string]any{"config": map[string]any{"watch_dirs": []string{second, first}}}); reply.Error != "" {
		t.Fatal(reply.Error)
	}
	if read() != first {
		t.Fatal("调整监控目录顺序改变了默认下载位置")
	}
	store, err := monitor.NewStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	saved, _ := json.Marshal(store.Config())
	var restored struct {
		Directory string `json:"cloud_download_dir"`
	}
	if err := json.Unmarshal(saved, &restored); err != nil || restored.Directory != first {
		t.Fatal("重启未恢复固定的默认下载位置", err)
	}
}

func TestCloudDownloadDirectorySelectionAndRollback(t *testing.T) {
	dir, first, second, outside := t.TempDir(), t.TempDir(), t.TempDir(), t.TempDir()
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
	patch := func(config map[string]any) string {
		return c.request(t, "config", map[string]any{"config": config}).Error
	}
	if read().CloudDownloadDir != "" {
		t.Fatal("未配置监控目录时不应生成下载位置")
	}
	if err := patch(map[string]any{"watch_dirs": []string{first}}); err != "" || read().CloudDownloadDir != first {
		t.Fatal("首次添加目录未固定默认下载位置", err)
	}
	if err := patch(map[string]any{"watch_dirs": []string{first, second}, "cloud_download_dir": second}); err != "" || read().CloudDownloadDir != second {
		t.Fatal("添加监控目录与设置下载位置未原子生效", err)
	}
	for _, value := range []any{"", "relative", outside, 123} {
		if err := patch(map[string]any{"cloud_download_dir": value}); err == "" || read().CloudDownloadDir != second {
			t.Fatal("无效位置污染了已保存设置", value, err)
		}
	}
	if err := patch(map[string]any{"watch_dirs": []string{first}}); err != "" || read().CloudDownloadDir != second {
		t.Fatal("移除默认目录时应保留路径供用户修复，不静默切换", err)
	}
	if err := os.Remove(second); err != nil {
		t.Fatal(err)
	}
	if err := patch(map[string]any{"cloud_query_days": 3}); err != "" || read().CloudDownloadDir != second {
		t.Fatal("已有下载目录失效不应阻止修改其它设置", err)
	}
	missing := filepath.Join(outside, "missing")
	if err := patch(map[string]any{"watch_dirs": []string{first, missing}, "cloud_download_dir": missing}); err == "" || len(read().WatchDirs) != 1 {
		t.Fatal("不存在的新目录应拒绝且不能留在监控清单中", err)
	}
	path := filepath.Join(dir, "config.json")
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(path, 0700); err != nil {
		t.Fatal(err)
	}
	if err := patch(map[string]any{"watch_dirs": []string{first, outside}, "cloud_download_dir": outside}); err == "" {
		t.Fatal("保存失败没有报告")
	}
	if cfg := read(); cfg.CloudDownloadDir != second || len(cfg.WatchDirs) != 1 {
		t.Fatal("保存失败后下载位置和监控清单未一起回滚", cfg)
	}
}
