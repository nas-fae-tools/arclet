package monitor

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

func TestUpdateSourcePersistence(t *testing.T) {
	s := testStore(t)
	if got := s.Config().ToolStoreURL; got != "http://192.168.101.104:9863" {
		t.Fatalf("新配置默认更新源错误：%q", got)
	}
	// 同一条保存链路先设置自定义地址，再清空，核对其他设置保存与重启均不恢复默认值。
	for _, source := range []string{"https://nas.example.test/updates/", ""} {
		if err := s.Update(func(c *Config) { c.ToolStoreURL = source }); err != nil {
			t.Fatal(err)
		}
		if err := s.Update(func(c *Config) { c.RecentCount = 8 }); err != nil {
			t.Fatal(err)
		}
		data, err := os.ReadFile(filepath.Join(s.Dir, "config.json"))
		if err != nil {
			t.Fatal(err)
		}
		var fields map[string]json.RawMessage
		if err := json.Unmarshal(data, &fields); err != nil || fields["tool_store_url"] == nil {
			t.Fatalf("更新源字段被省略：%s, %v", data, err)
		}
		reopened, err := NewStore(s.Dir)
		if err != nil {
			t.Fatal(err)
		}
		got := reopened.Config()
		reopened.Close()
		if got.ToolStoreURL != source || got.RecentCount != 8 {
			t.Fatalf("重启后更新源或其他设置丢失：%+v", got)
		}
	}
}

func TestLegacyUpdateSourceIsIgnored(t *testing.T) {
	dir := t.TempDir()
	data := []byte(`{"lan_update_source":"http://old-lan.invalid/nasdiag/","watch_dirs":["D:/logs"],"recent_count":8,"open_mode":"folder","monitor_enabled":false}`)
	if err := os.WriteFile(filepath.Join(dir, "config.json"), data, 0600); err != nil {
		t.Fatal(err)
	}
	store, err := NewStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	config := store.Config()
	if config.ToolStoreURL != "http://192.168.101.104:9863" || len(config.WatchDirs) != 1 || config.WatchDirs[0] != "D:/logs" || config.RecentCount != 8 || config.OpenMode != "folder" || config.MonitorEnabled {
		t.Fatalf("旧配置迁移错误：%+v", config)
	}
}
