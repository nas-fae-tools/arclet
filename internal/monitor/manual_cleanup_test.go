package monitor

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"golang.org/x/sys/windows"
)

func manualFixture(t *testing.T) (*Engine, string, string, string, chan Event) {
	t.Helper()
	s := testStore(t)
	root := t.TempDir()
	c := s.Config()
	c.WatchDirs = []string{root}
	c.CleanSources = false
	if err := s.Update(func(cfg *Config) { *cfg = c }); err != nil {
		t.Fatal(err)
	}
	source := filepath.Join(root, "diag_source.tgz")
	putArchive(t, source, "source")
	out := orphanOutput(t, root, "diag_source")
	events := make(chan Event, 100)
	e := NewEngine(s, func(ev Event) { events <- ev })
	t.Cleanup(e.Stop)
	return e, root, source, out, events
}

func manualPreview(t *testing.T, e *Engine, root string, sources ...string) CleanupPlan {
	t.Helper()
	plan, err := e.ManualCleanupPlan(context.Background(), root, sources)
	if err != nil {
		t.Fatal(err)
	}
	return plan
}

func TestManualCleanupCategorySubsets(t *testing.T) {
	for _, category := range []string{"packages", "results", "both"} {
		t.Run(category, func(t *testing.T) {
			e, root, source, out, events := manualFixture(t)
			plan := manualPreview(t, e, root, source)
			if len(plan.Sources) != 1 || len(plan.Outputs) != 1 {
				t.Fatal(plan)
			}
			paths := []string{}
			if category != "results" {
				paths = append(paths, plan.Sources...)
			}
			if category != "packages" {
				paths = append(paths, plan.Outputs...)
			}
			// 重复路径不扩大计数；取消预览无需调用执行。
			if ok, err := e.CleanManual(root, append(paths, paths...)); !ok || err != nil {
				t.Fatal(ok, err)
			}
			ev := awaitEvent(t, events, "clean_done")
			if len(ev.Paths) != len(plan.Outputs) && category != "packages" || category == "packages" && len(ev.Paths) != 0 {
				t.Fatal(ev)
			}
			_, sourceErr := os.Stat(source)
			_, outErr := os.Stat(out)
			if os.IsNotExist(sourceErr) != (category != "results") || os.IsNotExist(outErr) != (category != "packages") {
				t.Fatal(category, sourceErr, outErr)
			}
			if len(e.store.Records()) != 0 || e.store.Config().CleanSources {
				t.Fatal("清理改写了处理记录或旧配置")
			}
		})
	}
}

func TestManualCleanupRejectsUnconfirmedAndChangedTargets(t *testing.T) {
	for _, change := range []string{"no-preview", "empty", "unlisted", "modified", "replaced", "directory-replaced", "root-removed", "active", "input", "archive"} {
		t.Run(change, func(t *testing.T) {
			e, root, source, out, _ := manualFixture(t)
			if change != "no-preview" {
				manualPreview(t, e, root, source)
			}
			paths := []string{source, out}
			switch change {
			case "empty":
				paths = nil
			case "unlisted":
				paths = append(paths, filepath.Join(root, "ordinary.txt"))
			case "modified":
				putArchive(t, source, "changed contents")
			case "replaced":
				info, _ := os.Stat(source)
				replacement := filepath.Join(root, "replacement")
				putArchive(t, replacement, "source")
				os.Chtimes(replacement, info.ModTime(), info.ModTime())
				if err := os.Remove(source); err != nil {
					t.Fatal(err)
				}
				if err := os.Rename(replacement, source); err != nil {
					t.Fatal(err)
				}
			case "directory-replaced":
				if err := os.Rename(out, out+"-saved"); err != nil {
					t.Fatal(err)
				}
				orphanOutput(t, root, "diag_source")
			case "root-removed":
				c := e.store.Config()
				c.WatchDirs = nil
				e.store.Update(func(cfg *Config) { *cfg = c })
			case "active":
				if err := e.ClientActivity(root, true); err != nil {
					t.Fatal(err)
				}
			case "input":
				e.ProtectSourceDirectory(root)
			case "archive":
				e.store.Record(keyFor(source), Record{Archive: &ArchiveInfo{Original: source, Path: source + ".copy"}})
			}
			if ok, err := e.CleanManual(root, paths); ok || err == nil {
				t.Fatal("应拒绝整批", ok, err)
			}
			if _, err := os.Stat(source); err != nil {
				t.Fatal("拒绝时删除了源包", err)
			}
			if _, err := os.Stat(out); err != nil {
				t.Fatal("拒绝时删除了结果", err)
			}
		})
	}
}

func TestManualCleanupPreservesNewTargetsAndCountsMissing(t *testing.T) {
	e, root, source, out, events := manualFixture(t)
	plan := manualPreview(t, e, root, source)
	newSource := filepath.Join(root, "diag_new.tgz")
	putArchive(t, newSource, "new")
	newOut := orphanOutput(t, root, "diag_new")
	if err := os.Remove(source); err != nil {
		t.Fatal(err)
	}
	if ok, err := e.CleanManual(root, append(plan.Outputs, plan.Sources...)); !ok || err != nil {
		t.Fatal(ok, err)
	}
	ev := awaitEvent(t, events, "clean_done")
	if !strings.Contains(ev.Message, "1 项保留或已不存在") || !slices.Equal(ev.Paths, []string{out}) {
		t.Fatal(ev)
	}
	for _, path := range []string{newSource, newOut} {
		if _, err := os.Stat(path); err != nil {
			t.Fatal(err)
		}
	}
}

func TestManualCleanupRechecksAfterOperationLock(t *testing.T) {
	e, root, source, out, events := manualFixture(t)
	plan := manualPreview(t, e, root, source)
	e.opMu.Lock()
	if ok, err := e.CleanManual(root, append(plan.Sources, plan.Outputs...)); !ok || err != nil {
		e.opMu.Unlock()
		t.Fatal(ok, err)
	}
	putArchive(t, source, "changed while waiting")
	e.opMu.Unlock()
	ev := awaitEvent(t, events, "clean_done")
	if !strings.Contains(ev.Message, "重新确认") {
		t.Fatal(ev)
	}
	if _, err := os.Stat(out); err != nil {
		t.Fatal("未在首项删除前核对整批", err)
	}
}

func TestManualCleanupEmptyCancelledAndProtectedDiscovery(t *testing.T) {
	e, root, source, out, _ := manualFixture(t)
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := e.ManualCleanupPlan(ctx, root, []string{source}); err == nil {
		t.Fatal("忽略取消")
	}
	e.ProtectSourceDirectory(root)
	plan := manualPreview(t, e, root, source)
	if len(plan.Outputs)+len(plan.Sources) != 0 {
		t.Fatal(plan)
	}
	if _, err := os.Stat(out); err != nil {
		t.Fatal(err)
	}
	if _, err := e.ManualCleanupPlan(context.Background(), "", nil); err == nil {
		t.Fatal("允许全部根目录")
	}
}

func TestManualCleanupQueuedRetriesAndNestedRoots(t *testing.T) {
	for _, protection := range []string{"queued", "retry", "nested-root"} {
		t.Run(protection, func(t *testing.T) {
			e, root, source, out, _ := manualFixture(t)
			manualPreview(t, e, root, source)
			switch protection {
			case "queued":
				e.queued[keyFor(source)] = job{path: source, output: out}
			case "retry":
				e.retries[keyFor(source)] = retry{job: job{path: source, output: out}}
			case "nested-root":
				c := e.store.Config()
				c.WatchDirs = append(c.WatchDirs, filepath.Join(out, "log"))
				e.store.Update(func(cfg *Config) { *cfg = c })
			}
			if ok, err := e.CleanManual(root, []string{source, out}); ok || err == nil {
				t.Fatal(ok, err)
			}
			plan := manualPreview(t, e, root, source)
			if slices.Contains(plan.Outputs, out) || protection != "nested-root" && len(plan.Sources) != 0 {
				t.Fatal(plan)
			}
		})
	}
}

func TestManualCleanupLockedPackageRetained(t *testing.T) {
	e, root, source, _, events := manualFixture(t)
	manualPreview(t, e, root, source)
	// 允许读取身份但禁止共享删除，模拟真实外部程序占用。
	name, _ := windows.UTF16PtrFromString(source)
	h, err := windows.CreateFile(name, windows.GENERIC_READ, windows.FILE_SHARE_READ|windows.FILE_SHARE_WRITE, nil, windows.OPEN_EXISTING, 0, 0)
	if err != nil {
		t.Fatal(err)
	}
	defer windows.CloseHandle(h)
	if ok, err := e.CleanManual(root, []string{source}); !ok || err != nil {
		t.Fatal(ok, err)
	}
	ev := awaitEvent(t, events, "clean_done")
	if !strings.Contains(ev.Message, "1 项失败") {
		t.Fatal(ev)
	}
	if _, err := os.Stat(source); err != nil {
		t.Fatal(err)
	}
}

func TestManualCleanupDoesNotExpandAutomaticRules(t *testing.T) {
	e, root, source, _, events := manualFixture(t)
	// 自动清理即使配置旧开关，也只删除过期结果。
	c := e.store.Config()
	c.CleanSources = true
	e.store.Update(func(cfg *Config) { *cfg = c })
	if !e.Clean(true, nil) {
		t.Fatal("未开始自动清理")
	}
	awaitEvent(t, events, "clean_done")
	if _, err := os.Stat(source); err != nil {
		t.Fatal(err)
	}
	plan := manualPreview(t, e, root, source)
	if len(plan.Sources) != 1 || len(plan.Outputs) != 0 {
		t.Fatal(plan)
	}
	// 同时覆盖已分析但签名过时的源包，手动明确确认后可以独立删除。
	e.store.Record(keyFor(source), Record{Status: "ok", Size: 999, Modified: time.Now().UnixNano()})
	if ok, err := e.CleanManual(root, plan.Sources); !ok || err != nil {
		t.Fatal(ok, err)
	}
	awaitEvent(t, events, "clean_done")
	if len(e.store.Records()) != 1 {
		t.Fatal("清理改写去重记录")
	}
}

func TestManualCleanupRegisteredClientArtifacts(t *testing.T) {
	for _, state := range []string{"ready", "changed", "pending"} {
		t.Run(state, func(t *testing.T) {
			e, root, _, _, events := manualFixture(t)
			source, result, out := filepath.Join(root, "ios.zip"), filepath.Join(root, "ios-decoded.zip"), filepath.Join(root, "ios-decoded")
			clientZipFixture(t, source, map[string]string{"encrypted.xlog": "source"})
			clientZipFixture(t, result, map[string]string{"decoded.log": "decoded"})
			if err := os.Mkdir(out, 0755); err != nil {
				t.Fatal(err)
			}
			if err := e.RegisterClientArtifacts(source, result, out, "iOS", false); err != nil {
				t.Fatal(err)
			}
			if state == "changed" {
				putArchive(t, source, "replacement")
			}
			if state == "pending" {
				rec := e.store.Records()[keyFor(source)]
				rec.Client.Pending = true
				if err := e.store.Record(keyFor(source), rec); err != nil {
					t.Fatal(err)
				}
			}
			plan := manualPreview(t, e, root, source, result)
			if state == "pending" {
				if len(plan.Sources) != 0 || slices.Contains(plan.Outputs, out) {
					t.Fatal(plan)
				}
				return
			}
			if len(plan.Sources) != map[string]int{"ready": 2, "changed": 1}[state] || !slices.Contains(plan.Sources, result) {
				t.Fatal(plan)
			}
			if ok, err := e.CleanManual(root, plan.Sources); !ok || err != nil {
				t.Fatal(ok, err)
			}
			awaitEvent(t, events, "clean_done")
			if _, err := os.Stat(out); err != nil {
				t.Fatal("包类别删除了客户端解压目录", err)
			}
			if _, err := os.Stat(source); os.IsNotExist(err) != (state == "ready") {
				t.Fatal(state, err)
			}
		})
	}
}

func TestManualCleanupLinksAndDiscoveryBoundaries(t *testing.T) {
	e, root, source, out, events := manualFixture(t)
	outside := t.TempDir()
	linked := filepath.Join(out, "linked")
	if output, err := exec.Command("cmd", "/c", "mklink", "/J", linked, outside).CombinedOutput(); err != nil {
		t.Fatalf("无法准备隔离联接：%s；%v", output, err)
	}
	inside := filepath.Join(out, "diag_inner.tgz")
	putArchive(t, inside, "inner")
	temp := filepath.Join(root, "Temp", "diag_temp.tgz")
	if err := os.MkdirAll(filepath.Dir(temp), 0755); err != nil {
		t.Fatal(err)
	}
	putArchive(t, temp, "temp")
	unknown := filepath.Join(root, "ordinary.txt")
	putArchive(t, unknown, "ordinary")
	plan := manualPreview(t, e, root, source, inside, temp, unknown)
	if !slices.Equal(plan.Sources, []string{source}) {
		t.Fatal(plan)
	}
	if ok, err := e.CleanManual(root, append(plan.Sources, plan.Outputs...)); !ok || err != nil {
		t.Fatal(ok, err)
	}
	ev := awaitEvent(t, events, "clean_done")
	if !strings.Contains(ev.Message, "链接") {
		t.Fatal(ev)
	}
	if _, err := os.Stat(source); err != nil {
		t.Fatal("未在删除前拒绝含联接的整批", err)
	}
	// 清除测试联接自身，不递归进入目标。
	if err := os.Remove(linked); err != nil {
		t.Fatal(err)
	}
	if entries, err := os.ReadDir(outside); err != nil || len(entries) != 0 {
		t.Fatal(entries, err)
	}
}
