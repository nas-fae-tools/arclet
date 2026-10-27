package monitor

import (
	"os"
	"path/filepath"
	"testing"
)

func TestStoreReportLayoutCompatibility(t *testing.T) {
	for _, test := range []struct{ config, want string }{
		{`{}`, "single"}, {`{"report_layout":""}`, "single"},
		{`{"report_layout":"unknown"}`, "single"},
		{`{"report_layout":"sidebar"}`, "sidebar"}, {`{"report_layout":"single"}`, "single"},
	} {
		dir := t.TempDir()
		if err := os.WriteFile(filepath.Join(dir, "config.json"), []byte(test.config), 0600); err != nil {
			t.Fatal(err)
		}
		s, err := NewStore(dir)
		if err != nil {
			t.Fatal(err)
		}
		if s.Config().ReportLayout != test.want {
			t.Fatalf("布局兼容错误：%s -> %s", test.config, s.Config().ReportLayout)
		}
		if err := s.Update(func(c *Config) { c.ReportLayout = "sidebar" }); err != nil {
			t.Fatal(err)
		}
		s.Close()
		reopened, err := NewStore(dir)
		if err != nil {
			t.Fatal(err)
		}
		if reopened.Config().ReportLayout != "sidebar" {
			t.Fatal("布局设置重启后丢失")
		}
		reopened.Close()
	}
}
