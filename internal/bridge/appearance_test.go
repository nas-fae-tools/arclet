package bridge

import (
	"encoding/json"
	"strings"
	"testing"
)

// 外观使用现有配置事务；错误输入和保存失败不得改变已保存的主题及其它设置。
func TestAppearanceConfig(t *testing.T) {
	c := startClient(t, t.TempDir())
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	for _, theme := range []string{"system", "obsidian", "softlight", "starry"} {
		m := c.request(t, "config", map[string]any{"config": map[string]any{"ui_theme": theme, "ui_background": "backgrounds/background-example.png"}})
		if m.Error != "" || !strings.Contains(string(m.Data), `"ui_theme":"`+theme+`"`) || !strings.Contains(string(m.Data), `"ui_background":"backgrounds/background-example.png"`) {
			t.Fatal(m)
		}
	}
	for _, candidate := range []map[string]any{
		{"ui_theme": "unknown"}, {"ui_background": "../outside.png"},
		{"ui_background": "backgrounds/../outside.png"}, {"ui_background": "backgrounds/pic.png:stream"},
		{"ui_background": `backgrounds\pic.png`}, {"ui_background": "backgrounds/pic.gif"},
		{"ui_background_transparency": -1}, {"ui_background_transparency": 101}, {"ui_background_transparency": 0.5},
		{"ui_theme": "package:../outside"}, {"ui_theme": "package:0123456789ABCDEF0123456789ABCDEF"},
		{"ui_theme": "package:0123456789abcdef0123456789abcdeg"},
	} {
		if m := c.request(t, "config", map[string]any{"config": candidate}); m.Error == "" {
			t.Fatalf("无效外观被保存：%v", candidate)
		}
	}
	m := c.request(t, "snapshot", nil)
	var state struct {
		Config struct {
			Theme      string `json:"ui_theme"`
			Background string `json:"ui_background"`
			OpenMode   string `json:"open_mode"`
		} `json:"config"`
	}
	if err := json.Unmarshal(m.Data, &state); err != nil {
		t.Fatal(err)
	}
	if state.Config.Theme != "starry" || state.Config.Background != "backgrounds/background-example.png" || state.Config.OpenMode != "report" {
		t.Fatalf("失败输入影响了已保存配置：%+v", state.Config)
	}
}

func TestImportedThemeAndTransparency(t *testing.T) {
	c := startClient(t, t.TempDir())
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	// 管道只检查可接受的两端；中间值、缺省及跨重启由 Store 的兼容测试覆盖。
	for _, transparency := range []int{0, 100} {
		m := c.request(t, "config", map[string]any{"config": map[string]any{"ui_theme": "package:0123456789abcdef0123456789abcdef", "ui_background_transparency": transparency}})
		if m.Error != "" {
			t.Fatal(m)
		}
		var saved struct {
			Transparency int    `json:"ui_background_transparency"`
			Theme        string `json:"ui_theme"`
		}
		if err := json.Unmarshal(m.Data, &saved); err != nil {
			t.Fatal(err)
		}
		if saved.Transparency != transparency || saved.Theme != "package:0123456789abcdef0123456789abcdef" {
			t.Fatal(saved)
		}
	}
}
