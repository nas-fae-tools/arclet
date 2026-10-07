package monitor

import "testing"

// 新外观字段缺省不影响旧配置；重开 Store 必须保留用户的主题和相对背景路径。
func TestAppearanceSettingsRoundTrip(t *testing.T) {
	dir := t.TempDir()
	s, err := NewStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	if c := s.Config(); c.UITheme != "" || c.UIBackground != "" {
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
