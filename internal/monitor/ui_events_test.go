package monitor

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

func TestNewDefaultsAndLegacyOpenPreferences(t *testing.T) {
	if c := DefaultConfig(); c.OpenMode != "report" || c.RecentSort != "new" {
		t.Fatal(c)
	}
	for _, preference := range []struct{ mode, sort string }{
		{"none", "new"}, {"report", "old"}, {"folder", "old"}, {"both", "new"},
	} {
		config := "{\"open_mode\":\"" + preference.mode + "\",\"recent_sort\":\"" + preference.sort + "\"}"
		dir := t.TempDir()
		file := filepath.Join(dir, "config.json")
		if err := os.WriteFile(file, []byte(config), 0644); err != nil {
			t.Fatal(err)
		}
		s, err := NewStore(dir)
		if err != nil {
			t.Fatal(err)
		}
		if c := s.Config(); c.OpenMode != preference.mode || c.RecentSort != preference.sort {
			t.Fatal("已有打开方式或排序被更改", c)
		}
		data, _ := os.ReadFile(file)
		if string(data) != config {
			t.Fatal("启动改写了已有配置")
		}
		s.Close()
	}
}

func TestFailedConfigSaveKeepsAppliedValues(t *testing.T) {
	s := testStore(t)
	original := s.Config()
	if err := os.Mkdir(filepath.Join(s.Dir, "config.json"), 0755); err != nil {
		t.Fatal(err)
	}
	if err := s.Update(func(c *Config) { c.OpenMode = "report"; c.WatchDirs = append(c.WatchDirs, "new") }); err == nil {
		t.Fatal("预期保存失败")
	}
	if c := s.Config(); c.OpenMode != original.OpenMode || len(c.WatchDirs) != 0 {
		t.Fatal("未保存的修改成为当前配置", c)
	}
}

func TestDoneEventCanImmediatelyReadPersistedRecentResult(t *testing.T) {
	s := testStore(t)
	output := t.TempDir()
	input := filepath.Join(t.TempDir(), "new.tgz")
	os.WriteFile(input, []byte("archive"), 0644)
	var e *Engine
	visible := false
	e = NewEngine(s, func(ev Event) {
		if ev.Kind == "done" {
			items := e.Recent()
			visible = len(items) == 1 && items[0].Path == output && s.Records()[keyFor(input)].Status == "ok"
			disk, err := os.ReadFile(filepath.Join(s.Dir, "processed.json"))
			if err != nil || len(disk) == 0 {
				t.Error("通知时记录尚未持久化")
			}
		}
	})
	defer e.Stop()
	e.analyze = func(context.Context, analyzer.Options) (analyzer.Result, error) {
		return analyzer.Result{OutputDir: output}, nil
	}
	e.execute(job{path: input, key: keyFor(input), output: output})
	if !visible {
		t.Fatal("完成通知读取到旧列表")
	}
}

func TestTaskEventsDescribeFailureSkipAndProgress(t *testing.T) {
	for _, tc := range []struct {
		name, want string
		failure    error
		panicTask  bool
	}{
		{"ordinary", "failed", errors.New("临时占用"), false},
		{"incomplete", "alert", analyzer.ErrIncompleteArchive, false},
		{"panic", "skipped", nil, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var events []Event
			e := NewEngine(testStore(t), func(ev Event) { events = append(events, ev) })
			defer e.Stop()
			path := filepath.Join(t.TempDir(), "sample.tgz")
			os.WriteFile(path, []byte("archive"), 0644)
			e.analyze = func(_ context.Context, o analyzer.Options) (analyzer.Result, error) {
				o.OnProgress("正在扫描日志")
				if tc.panicTask {
					panic("任务异常")
				}
				return analyzer.Result{}, tc.failure
			}
			e.execute(job{path: path, key: keyFor(path)})
			started, progress, finished := false, false, false
			for _, ev := range events {
				if ev.Path != path {
					continue
				}
				switch ev.Kind {
				case "started":
					started = true
				case "status":
					progress = ev.Message == "正在扫描日志"
				case tc.want:
					finished = true
				}
			}
			if !started || !progress || !finished {
				t.Fatalf("任务状态不完整：%+v", events)
			}
		})
	}
}
