package bridge

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

// 通过真实管道验证部分配置更新、非法位置和写入失败不会污染旧配置。
func TestFloatingBallConfig(t *testing.T) {
	dir := t.TempDir()
	c := startClient(t, dir)
	read := func() monitor.Config {
		m := c.request(t, "snapshot", nil)
		var state struct {
			Config monitor.Config `json:"config"`
		}
		if err := json.Unmarshal(m.Data, &state); err != nil {
			t.Fatal(err)
		}
		return state.Config
	}
	if cfg := read(); !cfg.FloatingBallEnabled || cfg.FloatingBallPosition != nil {
		t.Fatal(cfg)
	}
	position := monitor.FloatingBallPosition{Monitor: `\\.\DISPLAY1`, X: .2, Y: .7}
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"floating_ball_enabled": false, "floating_ball_position": position, "open_mode": "none"}}); m.Error != "" {
		t.Fatal(m)
	}
	for _, invalid := range []map[string]any{{"x": -1}, {"y": 2}, {"monitor": ""}, {"x": "outside"}} {
		if m := c.request(t, "config", map[string]any{"config": map[string]any{"floating_ball_position": invalid}}); m.Error == "" {
			t.Fatal("非法位置被保存", invalid)
		}
		if cfg := read(); cfg.FloatingBallEnabled || *cfg.FloatingBallPosition != position || cfg.OpenMode != "none" {
			t.Fatal("非法输入污染了已保存配置", cfg)
		}
	}
	path := filepath.Join(dir, "config.json")
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(path, 0700); err != nil {
		t.Fatal(err)
	}
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"floating_ball_enabled": true, "floating_ball_position": map[string]any{"x": .9}}}); m.Error == "" {
		t.Fatal("写入失败未返回错误")
	}
	if cfg := read(); cfg.FloatingBallEnabled || *cfg.FloatingBallPosition != position || cfg.OpenMode != "none" {
		t.Fatal("保存失败污染了配置", cfg)
	}
}
