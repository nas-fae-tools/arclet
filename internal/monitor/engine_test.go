package monitor

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

func testStore(t *testing.T) *Store {
	t.Helper()
	s, err := NewStore(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { s.Close() })
	return s
}
func awaitEvent(t *testing.T, ch <-chan Event, kind string) Event {
	t.Helper()
	timer := time.NewTimer(3 * time.Second)
	defer timer.Stop()
	for {
		select {
		case ev := <-ch:
			if ev.Kind == kind {
				return ev
			}
		case <-timer.C:
			t.Fatalf("未收到 %s 事件", kind)
			return Event{}
		}
	}
}
func makeOldOutput(t *testing.T, root, name string) string {
	t.Helper()
	path := filepath.Join(root, name)
	if err := os.MkdirAll(filepath.Join(path, "report"), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(path, "report", "report.html"), []byte("report"), 0644); err != nil {
		t.Fatal(err)
	}
	old := time.Now().Add(-96 * time.Hour)
	if err := os.Chtimes(path, old, old); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestStoreReadsLegacyConfigAndRecords(t *testing.T) {
	dir := t.TempDir()
	config := `{"extractor":"D:\\old\\analyzer.exe","watch_dirs":["D:\\诊断 包"],"hotkey_enabled":true,"hotkey_key":"F9","clean_days":7,"recent_sort":"new","open_mode":"both","report_layout":"sidebar","recent_count":7,"monitor_enabled":false}`
	if err := os.WriteFile(filepath.Join(dir, "config.json"), []byte(config), 0644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "processed.json"), []byte(`{"d:\\old.tgz":{"size":2048,"time":1700000000.5,"status":"ok"}}`), 0644); err != nil {
		t.Fatal(err)
	}
	s, err := NewStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	c := s.Config()
	if c.Extractor != `D:\old\analyzer.exe` || !c.HotkeyEnabled || c.HotkeyKey != "F9" || !c.CloseToTray || c.CleanEnabled || c.Autostart || c.CleanDays != 7 || c.RecentCount != 7 || c.MonitorEnabled || c.LANUpdateSource != DefaultConfig().LANUpdateSource {
		t.Fatalf("旧配置未保留: %+v", c)
	}
	if data, err := os.ReadFile(filepath.Join(dir, "config.json")); err != nil || string(data) != config {
		t.Fatalf("读取旧配置不应改写文件：%s, %v", data, err)
	}
	if rec := s.Records()[`d:\old.tgz`]; rec.Status != "ok" || rec.Time != 1700000000.5 || rec.Size != 2048 {
		t.Fatal(rec)
	}
	c.WatchDirs[0] = "changed"
	if s.Config().WatchDirs[0] == "changed" {
		t.Fatal("调用者改写了共享配置")
	}
	if err := s.Update(func(c *Config) { c.RecentCount = 9 }); err != nil {
		t.Fatal(err)
	}
	if data, err := os.ReadFile(filepath.Join(dir, "config.json")); err != nil || strings.Contains(string(data), "report_layout") {
		t.Fatalf("保存后仍包含已移除的布局字段：%s, %v", data, err)
	}
	s.Logger.Print("兼容日志")
	data, err := os.ReadFile(filepath.Join(dir, "monitor.log"))
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(data), " [INFO] 兼容日志") || string(data)[4] != '-' {
		t.Fatal(string(data))
	}
	reopened, err := NewStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer reopened.Close()
	if c := reopened.Config(); c.OpenMode != "both" || c.RecentCount != 9 || c.MonitorEnabled || c.WatchDirs[0] != `D:\诊断 包` {
		t.Fatalf("保存并重开后旧配置丢失：%+v", c)
	}
}

// 已成功包再次拖入允许重做；排队和运行期间重复拖入不能生成第二个任务。
func TestManualDropDeduplicatesQueuedAndRunningSuccess(t *testing.T) {
	s := testStore(t)
	path := filepath.Join(t.TempDir(), "diag_manual.tgz")
	putArchive(t, path, "source")
	fi, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.Record(keyFor(path), Record{Status: "ok", Size: fi.Size(), Modified: fi.ModTime().UnixNano()}); err != nil {
		t.Fatal(err)
	}
	started, release := make(chan struct{}), make(chan struct{})
	var calls atomic.Int32
	e := NewEngine(s, nil)
	e.analyze = func(ctx context.Context, o analyzer.Options) (analyzer.Result, error) {
		calls.Add(1)
		close(started)
		select {
		case <-release:
			return analyzer.Result{OutputDir: analyzer.OutputDirectory(o.Target, "")}, nil
		case <-ctx.Done():
			return analyzer.Result{}, ctx.Err()
		}
	}
	defer e.Stop()
	if n := e.EnqueueManual([]string{path, path}); n != 1 {
		t.Fatal("成功历史阻止手动重做或同批产生重复任务", n)
	}
	if n := e.EnqueueManual([]string{path}); n != 0 || len(e.jobs) != 1 || len(e.queued) != 1 {
		t.Fatal("排队时重复拖入生成了第二个任务", n)
	}
	e.Start()
	select {
	case <-started:
	case <-time.After(3 * time.Second):
		t.Fatal("手动重做未开始")
	}
	if n := e.EnqueueManual([]string{path}); n != 0 {
		t.Fatal("运行时重复拖入生成了第二个任务", n)
	}
	close(release)
	e.Stop()
	if calls.Load() != 1 {
		t.Fatal("同包同时重复分析", calls.Load())
	}
}

// 普通失败重试三次，坏包不重试；超时任务返回之后才能执行下一个。
func TestQueueSerialBadTimeoutAndManualRepeat(t *testing.T) {
	s := testStore(t)
	root := t.TempDir()
	paths := []string{}
	for _, name := range []string{"one.tgz", "bad.tgz", "cancel.tgz", "next.tgz"} {
		p := filepath.Join(root, name)
		if err := os.WriteFile(p, []byte("package"), 0644); err != nil {
			t.Fatal(err)
		}
		paths = append(paths, p)
	}
	ch := make(chan Event, 100)
	e := NewEngine(s, func(ev Event) { ch <- ev })
	e.timeout = 15 * time.Millisecond
	var active, maximum atomic.Int32
	e.analyze = func(ctx context.Context, o analyzer.Options) (analyzer.Result, error) {
		n := active.Add(1)
		if n > maximum.Load() {
			maximum.Store(n)
		}
		defer active.Add(-1)
		switch filepath.Base(o.Target) {
		case "bad.tgz":
			return analyzer.Result{}, analyzer.ErrIncompleteArchive
		case "cancel.tgz":
			<-ctx.Done()
			return analyzer.Result{}, ctx.Err()
		}
		return analyzer.Result{OutputDir: analyzer.OutputDirectory(o.Target, "")}, nil
	}
	e.Start()
	defer e.Stop()
	if n := e.EnqueueManual(paths); n != 4 {
		t.Fatal(n)
	}
	awaitEvent(t, ch, "done")
	awaitEvent(t, ch, "alert")
	last := awaitEvent(t, ch, "done")
	if last.Path != paths[3] || maximum.Load() != 1 || active.Load() != 0 {
		t.Fatalf("任务重叠或队列停止: %+v %d", last, maximum.Load())
	}
	deadline := time.Now().Add(time.Second)
	for s.Records()[keyFor(paths[3])].Status != "ok" && time.Now().Before(deadline) {
		time.Sleep(time.Millisecond)
	}
	if s.Records()[keyFor(paths[1])].Status != "incomplete" {
		t.Fatal("坏包没有标记")
	}
	e.mu.Lock()
	_, badRetry := e.retries[keyFor(paths[1])]
	_, timeoutRetry := e.retries[keyFor(paths[2])]
	e.mu.Unlock()
	if badRetry || !timeoutRetry {
		t.Fatal("坏包和超时重试规则错误")
	}
	if n := e.EnqueueManual(paths[:1]); n != 1 {
		t.Fatal("手动分析被处理记录阻止", n)
	}
	awaitEvent(t, ch, "done")
}

func TestFailureRetryLimit(t *testing.T) {
	s := testStore(t)
	e := NewEngine(s, nil)
	defer e.Stop()
	p := filepath.Join(t.TempDir(), "fail.tgz")
	if err := os.WriteFile(p, []byte("x"), 0644); err != nil {
		t.Fatal(err)
	}
	e.analyze = func(context.Context, analyzer.Options) (analyzer.Result, error) {
		return analyzer.Result{}, errors.New("临时占用")
	}
	j := job{path: p, key: keyFor(p), output: analyzer.OutputDirectory(p, "")}
	for i := 1; i <= 4; i++ {
		e.enqueue(j)
		j = e.queued[j.key]
		e.mu.Lock()
		e.jobs = nil
		e.mu.Unlock()
		e.execute(j)
		rec := s.Records()[j.key]
		if rec.Fails != i {
			t.Fatal(rec)
		}
		e.mu.Lock()
		r, ok := e.retries[j.key]
		e.mu.Unlock()
		if i <= 3 {
			if !ok || time.Until(r.at) < 59*time.Second {
				t.Fatal("重试间隔错误")
			}
			j = r.job
		} else if ok || rec.Status != "failed" {
			t.Fatal("未在三次重试后停止")
		}
	}
}

// 清理仅作用于独立测试目录，保护正在分析、排队、重试的输入与输出。
func TestCleanupProtectsJobsAndKeepsArchives(t *testing.T) {
	s := testStore(t)
	root := t.TempDir()
	deletePath := makeOldOutput(t, root, "expired")
	protectedPath := makeOldOutput(t, root, "active")
	retryPath := makeOldOutput(t, root, "retry")
	tempPath := makeOldOutput(t, filepath.Join(root, "Temp"), "skip")
	ordinary := filepath.Join(root, "普通 文件夹")
	if err := os.MkdirAll(ordinary, 0755); err != nil {
		t.Fatal(err)
	}
	arc := filepath.Join(root, "expired.tgz")
	if err := os.WriteFile(arc, []byte("source"), 0644); err != nil {
		t.Fatal(err)
	}
	if err := s.Update(func(c *Config) { c.WatchDirs = []string{root}; c.CleanDays = 3 }); err != nil {
		t.Fatal(err)
	}
	ch := make(chan Event, 100)
	e := NewEngine(s, func(ev Event) { ch <- ev })
	defer e.Stop()
	e.queued["active"] = job{path: protectedPath, output: protectedPath}
	e.retries["retry"] = retry{job: job{path: retryPath, output: retryPath}}
	if !e.Clean(true, nil) {
		t.Fatal("未启动清理")
	}
	ev := awaitEvent(t, ch, "clean_done")
	if ev.Path != "auto" {
		t.Fatal("自动清理会弹模态窗口")
	}
	if _, err := os.Stat(deletePath); !os.IsNotExist(err) {
		t.Fatal("过期输出未删除", err)
	}
	for _, p := range []string{root, protectedPath, retryPath, tempPath, ordinary, arc} {
		if _, err := os.Stat(p); err != nil {
			t.Fatal("错误删除", p, err)
		}
	}
}

func TestManualCleanupRequiresConfirmation(t *testing.T) {
	s := testStore(t)
	root := t.TempDir()
	out := makeOldOutput(t, root, "old")
	if err := s.Update(func(c *Config) { c.WatchDirs = []string{root} }); err != nil {
		t.Fatal(err)
	}
	e := NewEngine(s, nil)
	if !e.Clean(false, func(paths []string) bool {
		if len(paths) != 1 || paths[0] != out {
			t.Errorf("确认目录错误: %v", paths)
		}
		return false
	}) {
		t.Fatal("未启动清理")
	}
	e.wg.Wait()
	if _, err := os.Stat(out); err != nil {
		t.Fatal("未确认就删除", err)
	}
	e.Stop()
}

func TestCleanupPreservesAnalyzedSourceDirectory(t *testing.T) {
	s := testStore(t)
	root := t.TempDir()
	parent := makeOldOutput(t, root, "源日志")
	source := makeOldOutput(t, parent, "已解压目录")
	remove := makeOldOutput(t, root, "可删除输出")
	old := time.Now().Add(-96 * time.Hour)
	if err := os.Chtimes(parent, old, old); err != nil {
		t.Fatal(err)
	}
	if err := s.Record(keyFor(source), Record{Status: "ok", OutputDir: source}); err != nil {
		t.Fatal(err)
	}
	if err := s.Update(func(c *Config) { c.WatchDirs = []string{root} }); err != nil {
		t.Fatal(err)
	}
	e := NewEngine(s, nil)
	defer e.Stop()
	if !e.Clean(true, nil) {
		t.Fatal("未启动清理")
	}
	e.wg.Wait()
	if _, err := os.Stat(source); err != nil {
		t.Fatal("原始日志目录被清理", err)
	}
	if _, err := os.Stat(remove); !os.IsNotExist(err) {
		t.Fatal("解压输出未清理", err)
	}
}
