package monitor

import (
	"os"
	"path/filepath"
	"testing"
)

// 缺省值与显式 0 必须区分；复用兼容加载和重开流程核对主题、背景及其它设置。
func TestBackgroundTransparencyCompatibility(t *testing.T) {
	for _, tc := range []struct {
		json string
		want int
	}{
		{`{}`, 80},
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
		if c := s.Config(); c.UITheme != "" || c.UIBackground != "" || c.UIBackgroundTransparency != tc.want {
			t.Fatalf("%s: %+v", tc.json, c)
		}
		if err := s.Update(func(c *Config) {
			c.UITheme = "package:0123456789abcdef0123456789abcdef"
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
		if c := s.Config(); c.UIBackgroundTransparency != tc.want || c.UITheme != "package:0123456789abcdef0123456789abcdef" || c.UIBackground != "backgrounds/background-example.png" || c.OpenMode != "none" {
			t.Fatalf("%s: %+v", tc.json, c)
		}
		s.Close()
	}
}
