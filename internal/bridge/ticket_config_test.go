package bridge

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

func TestTicketReminderConfig(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "config.json"), []byte(`{"open_mode":"none"}`), 0600); err != nil {
		t.Fatal(err)
	}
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
	if cfg := read(); cfg.TicketReminderGap != 2 || cfg.TicketResumeReminderEnabled || cfg.OpenMode != "none" || cfg.TicketComparisonMode != "same_shift" || len(cfg.TicketExcludedShifts) != 0 {
		t.Fatal("旧配置缺省值错误", cfg)
	}
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"ticket_reminder_gap": 3}}); m.Error != "" {
		t.Fatal(m)
	}
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"ticket_resume_reminder_enabled": true}}); m.Error != "" || !read().TicketResumeReminderEnabled {
		t.Fatal("上线提醒开关保存失败", m)
	}
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"ticket_resume_reminder_enabled": "false"}}); m.Error == "" || !read().TicketResumeReminderEnabled {
		t.Fatal("非布尔开关更新未拒绝或污染原配置", m)
	}
	for _, value := range []any{0, -1, 1.5, 2147483648} {
		if m := c.request(t, "config", map[string]any{"config": map[string]any{"ticket_reminder_gap": value}}); m.Error == "" {
			t.Fatal("非法阈值被接受", value)
		}
		if cfg := read(); cfg.TicketReminderGap != 3 || !cfg.TicketResumeReminderEnabled || cfg.OpenMode != "none" {
			t.Fatal("非法更新污染配置", cfg)
		}
	}
	path := filepath.Join(dir, "config.json")
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"ticket_comparison_mode": "exclude_shifts", "ticket_excluded_shifts": []string{"A1", "A"}}}); m.Error != "" {
		t.Fatal(m)
	}
	for _, patch := range []map[string]any{
		{"ticket_comparison_mode": "unknown"}, {"ticket_comparison_mode": 1},
		{"ticket_excluded_shifts": []string{"C3"}}, {"ticket_excluded_shifts": []string{"A", "A"}}, {"ticket_excluded_shifts": "A"},
	} {
		if m := c.request(t, "config", map[string]any{"config": patch}); m.Error == "" {
			t.Fatal("非法比较配置未拒绝", patch)
		}
		if cfg := read(); cfg.TicketComparisonMode != "exclude_shifts" || len(cfg.TicketExcludedShifts) != 2 {
			t.Fatal("非法配置污染已保存选择", cfg)
		}
	}
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(path, 0700); err != nil {
		t.Fatal(err)
	}
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"ticket_reminder_gap": 4, "ticket_resume_reminder_enabled": false, "ticket_comparison_mode": "all_online", "ticket_excluded_shifts": []string{}}}); m.Error == "" {
		t.Fatal("未报告保存失败")
	}
	if cfg := read(); cfg.TicketReminderGap != 3 || !cfg.TicketResumeReminderEnabled || cfg.TicketComparisonMode != "exclude_shifts" || len(cfg.TicketExcludedShifts) != 2 {
		t.Fatal("保存失败未保留原阈值和开关")
	}
}
