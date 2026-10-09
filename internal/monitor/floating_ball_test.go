package monitor

import (
	"os"
	"path/filepath"
	"testing"
)

// 旧配置没有新增字段时启用；显式关闭及位置必须跨进程保存，不能被默认值覆盖。
func TestFloatingBallSettingsRoundTrip(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "config.json"), []byte(`{"open_mode":"none","recent_sort":"old"}`), 0600); err != nil {
		t.Fatal(err)
	}
	s, err := NewStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	if c := s.Config(); !c.FloatingBallEnabled || c.FloatingBallPosition != nil || c.OpenMode != "none" {
		t.Fatal(c)
	}
	position := FloatingBallPosition{Monitor: `\\.\DISPLAY2`, X: .25, Y: .75}
	if err := s.Update(func(c *Config) { c.FloatingBallEnabled = false; c.FloatingBallPosition = &position }); err != nil {
		t.Fatal(err)
	}
	s.Close()
	s, err = NewStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	if c := s.Config(); c.FloatingBallEnabled || c.FloatingBallPosition == nil || *c.FloatingBallPosition != position || c.OpenMode != "none" || c.RecentSort != "old" {
		t.Fatal(c)
	}
}

// 指针字段不能泄漏 Store 的内部状态；保存失败时不能提前改变内存中的位置和开关。
func TestFloatingBallPositionSaveFailure(t *testing.T) {
	s, err := NewStore(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	if err := s.Update(func(c *Config) { c.FloatingBallPosition = &FloatingBallPosition{Monitor: "display", X: .2, Y: .8} }); err != nil {
		t.Fatal(err)
	}
	copy := s.Config()
	copy.FloatingBallPosition.X = .9
	if s.Config().FloatingBallPosition.X != .2 {
		t.Fatal("读取配置泄漏了可修改的位置指针")
	}
	path := filepath.Join(s.Dir, "config.json")
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(path, 0700); err != nil {
		t.Fatal(err)
	}
	if err := s.Update(func(c *Config) { c.FloatingBallPosition.X = .6; c.FloatingBallEnabled = false }); err == nil {
		t.Fatal("目录占用配置路径时应保存失败")
	}
	if c := s.Config(); c.FloatingBallPosition.X != .2 || !c.FloatingBallEnabled {
		t.Fatal("保存失败改变了已保存的位置或开关", c)
	}
}
