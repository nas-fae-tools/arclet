package monitor

import (
	"os"
	"path/filepath"
	"testing"
)

// 新外观字段缺省不影响旧配置；重开 Store 必须保留用户的主题和相对背景路径。
func TestAppearanceSettingsRoundTrip(t *testing.T) {
	dir := t.TempDir()
	s, err := NewStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	if c := s.Config(); c.UITheme != "" || c.UIBackground != "" || c.UIBackgroundTransparency != 80 {
		t.Fatal(c)
	}
	if err := s.Update(func(c *Config) {
		c.UITheme = "starry"
		c.UIBackground = "backgrounds/background-example.png"
		c.OpenMode = "none"
	}); err != nil {
		t.Fatal(err)
	}
	s.Close()
	s, err = NewStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	if c := s.Config(); c.UITheme != "starry" || c.UIBackground != "backgrounds/background-example.png" || c.OpenMode != "none" {
		t.Fatal(c)
	}
}

// 缺省值与显式 0 必须区分；非法旧值回到默认，合法值原样跨重启保留。
func TestBackgroundTransparencyCompatibility(t *testing.T) {
	for _, tc := range []struct {
		json string
		want int
	}{
		{`{"ui_theme":"softlight"}`, 80},
		{`{"ui_background_transparency":0}`, 0},
		{`{"ui_background_transparency":100}`, 100},
		{`{"ui_background_transparency":37}`, 37},
		{`{"ui_background_transparency":-1}`, 80},
		{`{"ui_background_transparency":101}`, 80},
	} {
		dir := t.TempDir()
		if err := os.WriteFile(filepath.Join(dir, "config.json"), []byte(tc.json), 0600); err != nil {
			t.Fatal(err)
		}
		s, err := NewStore(dir)
		if err != nil {
			t.Fatal(err)
		}
		if s.Config().UIBackgroundTransparency != tc.want {
			t.Fatalf("%s: %+v", tc.json, s.Config())
		}
		if err := s.Update(func(c *Config) { c.UITheme = "package:0123456789abcdef0123456789abcdef" }); err != nil {
			t.Fatal(err)
		}
		s.Close()
		s, err = NewStore(dir)
		if err != nil {
			t.Fatal(err)
		}
		if s.Config().UIBackgroundTransparency != tc.want || s.Config().UITheme != "package:0123456789abcdef0123456789abcdef" {
			t.Fatal(s.Config())
		}
		s.Close()
	}
}
