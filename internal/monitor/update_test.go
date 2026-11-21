package monitor

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"
)

func TestFolderScanDeduplicatesAndWaitsForStability(t *testing.T) {
	store := testStore(t)
	root := t.TempDir()
	one, two := filepath.Join(root, "done.tgz"), filepath.Join(root, "new.tar.gz")
	putArchive(t, one, "done")
	putArchive(t, two, "new")
	info, _ := os.Stat(one)
	if err := store.Record(keyFor(one), Record{Status: "ok", Size: info.Size(), Modified: info.ModTime().UnixNano()}); err != nil {
		t.Fatal(err)
	}
	e := NewEngine(store, nil)
	defer e.Stop()
	clock := time.Now()
	e.now = func() time.Time { return clock }
	e.readable = func(string) bool { return true }
	result, err := e.EnqueueUnprocessed([]string{one, two})
	if err != nil || result.Queued != 1 || result.Skipped != 1 || len(e.jobs) != 0 {
		t.Fatal(result, err)
	}
	repeat, err := e.EnqueueUnprocessed([]string{one, two})
	if err != nil || repeat.Queued != 0 || repeat.Skipped != 2 {
		t.Fatal(repeat, err)
	}
	clock = clock.Add(5 * time.Second)
	e.checkPending()
	if len(e.jobs) != 0 {
		t.Fatal("未稳定六秒就开始处理")
	}
	clock = clock.Add(time.Second)
	e.checkPending()
	if len(e.jobs) != 1 {
		t.Fatal("稳定任务未入队")
	}
	if !e.jobs[0].suppressAutoOpen {
		t.Fatal("更新后多包补扫不能自动打开，即使提交时部分包已处理")
	}
	changed := info.ModTime().Add(time.Minute)
	if err := os.Chtimes(one, changed, changed); err != nil {
		t.Fatal(err)
	}
	result, err = e.EnqueueUnprocessed([]string{one})
	if err != nil || result.Queued != 1 {
		t.Fatal("同大小但已变化的包未补分析", result, err)
	}
	if e.pending[keyFor(one)].job.suppressAutoOpen {
		t.Fatal("单包补扫应沿用完成后设置")
	}
}

// 旧成功记录没有 mtime_ns，输出清理后也不能被自动补扫当作新包。
func TestLegacySuccessWithoutOutputDoesNotRequeue(t *testing.T) {
	store := testStore(t)
	path := filepath.Join(t.TempDir(), "diag_legacy.tgz.temp")
	putArchive(t, path, "old source")
	info, _ := os.Stat(path)
	store.Record(keyFor(path), Record{Status: "ok", Size: info.Size(), Time: 1700000000})
	e := NewEngine(store, nil)
	defer e.Stop()
	result, err := e.EnqueueUnprocessed([]string{path})
	if err != nil || result.Queued != 0 || result.Skipped != 1 {
		t.Fatal("旧成功签名缺省不能触发重新解压", result, err)
	}
}

// 持久成功状态与输出生命期分离；重启不恢复任何旧队列，真正新输入仍可进入。
func TestRestartAfterCleanupKeepsProcessedState(t *testing.T) {
	for _, legacy := range []bool{false, true} {
		t.Run(fmt.Sprintf("legacy_%t", legacy), func(t *testing.T) {
			store := testStore(t)
			root := t.TempDir()
			old := filepath.Join(root, "diag_old.tgz.temp")
			putArchive(t, old, "old source")
			output := makeOldOutput(t, root, "diag_old")
			info, _ := os.Stat(old)
			rec := Record{Status: "ok", Size: info.Size(), Modified: info.ModTime().UnixNano(), Time: 1700000000, OutputDir: output}
			if legacy {
				rec.Modified = 0
			}
			if err := store.Record(keyFor(old), rec); err != nil {
				t.Fatal(err)
			}
			if err := store.Update(func(c *Config) { c.WatchDirs = []string{root}; c.CleanEnabled = true; c.CleanDays = 1 }); err != nil {
				t.Fatal(err)
			}
			events := make(chan Event, 100)
			e := NewEngine(store, func(ev Event) { events <- ev })
			e.RefreshWatchFolders()
			if !e.Clean(true, nil) {
				t.Fatal("自动清理未启动")
			}
			awaitEvent(t, events, "clean_done")
			e.Stop()
			if _, err := os.Stat(output); !os.IsNotExist(err) {
				t.Fatal("隔离输出未清理", err)
			}
			next, err := NewStore(store.Dir)
			if err != nil {
				t.Fatal(err)
			}
			defer next.Close()
			engine := NewEngine(next, nil)
			defer engine.Stop()
			clock := time.Now()
			engine.now = func() time.Time { return clock }
			engine.RefreshWatchFolders()
			clock = clock.Add(stableDuration)
			engine.scan()
			if len(engine.queued) != 0 || len(engine.retries) != 0 {
				t.Fatal("重启恢复了历史队列")
			}
			if result, err := engine.EnqueueUnprocessed([]string{old}); err != nil || result.Queued != 0 {
				t.Fatal("清理后补扫重跑", result, err)
			}
			if engine.EnqueueNewInputs([]string{old}) != 0 {
				t.Fatal("new 模式重跑旧成功包")
			}
			if got := next.Records()[keyFor(old)]; !reflect.DeepEqual(got, rec) {
				t.Fatal("基线或清理覆写成功记录", got)
			}
			fresh := filepath.Join(root, "diag_new.tgz")
			putArchive(t, fresh, "new source")
			engine.scan()
			clock = clock.Add(stableDuration)
			engine.scan()
			if len(engine.jobs) != 1 || engine.jobs[0].path != fresh {
				t.Fatal("新进入包未正常入队", engine.jobs)
			}
			if engine.EnqueueManual([]string{old}) != 1 {
				t.Fatal("明确重新分析入口被阻止")
			}
		})
	}
}

func TestNewDirectoryInputRequiresExplicitReanalysis(t *testing.T) {
	store := testStore(t)
	root := t.TempDir()
	output := makeOldOutput(t, root, "diag_done")
	source := filepath.Join(root, "diag_done.tgz")
	store.Record(keyFor(source), Record{Status: "ok", OutputDir: output, Time: 1700000000})
	e := NewEngine(store, nil)
	defer e.Stop()
	if e.EnqueueNewInputs([]string{output}) != 0 {
		t.Fatal("new 模式未跳过已分析输出目录")
	}
	if e.EnqueueManual([]string{output}) != 1 {
		t.Fatal("明确目录重新分析受阻")
	}
}

func TestNewInputsScopeAndChangedSignature(t *testing.T) {
	store, root := testStore(t), t.TempDir()
	old, fresh, unrelated := filepath.Join(root, "diag_old.tgz"), filepath.Join(root, "new.tgz"), filepath.Join(root, "diag_unrelated.tgz")
	for _, path := range []string{old, fresh, unrelated} {
		putArchive(t, path, "source")
	}
	fi, _ := os.Stat(old)
	store.Record(keyFor(old), Record{Status: "ok", Size: fi.Size(), Modified: fi.ModTime().UnixNano()})
	e := NewEngine(store, nil)
	defer e.Stop()
	if e.EnqueueNewInputs([]string{old, fresh, fresh}) != 1 || len(e.jobs) != 1 || e.jobs[0].path != fresh {
		t.Fatal("new 模式扩大范围或重复排队", e.jobs)
	}
	if _, ok := e.queued[keyFor(unrelated)]; ok {
		t.Fatal("无关监控文件被扫入")
	}
	changed := fi.ModTime().Add(time.Minute)
	if err := os.Chtimes(old, changed, changed); err != nil {
		t.Fatal(err)
	}
	if e.EnqueueNewInputs([]string{old}) != 1 {
		t.Fatal("已知签名变化未允许处理")
	}
}

func TestUpdatePreparationDrainsRetryAndDoesNotPersistPause(t *testing.T) {
	store := testStore(t)
	path := filepath.Join(t.TempDir(), "one.tgz")
	putArchive(t, path, "source")
	e := NewEngine(store, nil)
	defer e.Stop()
	e.EnqueueManual([]string{path})
	j := e.jobs[0]
	e.jobs = nil
	delete(e.queued, j.key)
	e.retries[j.key] = retry{job: j, at: time.Now().Add(-time.Second)}
	status := e.PrepareUpdate(true)
	if status.Ready || status.Pending != 1 || !store.Config().MonitorEnabled {
		t.Fatal(status)
	}
	if _, err := e.EnqueueUnprocessed([]string{path}); err == nil {
		t.Fatal("准备更新仍接受扫描")
	}
	if e.EnqueueManual([]string{path}) != 0 || e.Clean(true, nil) {
		t.Fatal("准备更新仍接受新任务或清理")
	}
	e.checkRetries()
	if len(e.jobs) != 1 {
		t.Fatal("已有重试被丢弃")
	}
	delete(e.queued, j.key)
	e.jobs = nil
	if !e.UpdateStatus().Ready {
		t.Fatal("已有任务完成后未就绪")
	}
	e.PrepareUpdate(false)
	if e.EnqueueManual([]string{path}) != 1 {
		t.Fatal("取消更新未恢复准入")
	}
}

// 到期重试从重试表转到队列时必须持续计入活动任务，否则更新会在中间误报就绪。
func TestUpdateRetryTransferRemainsFullyCounted(t *testing.T) {
	store := testStore(t)
	root := t.TempDir()
	paths := []string{filepath.Join(root, "one.tgz"), filepath.Join(root, "two.tgz")}
	for _, path := range paths {
		putArchive(t, path, "source")
	}
	var e *Engine
	var transfers []UpdateStatus
	e = NewEngine(store, func(ev Event) {
		if ev.Kind == "log" && strings.HasPrefix(ev.Message, "重试分析：") {
			transfers = append(transfers, e.UpdateStatus())
		}
	})
	defer e.Stop()
	e.EnqueueManual(paths)
	for _, j := range e.jobs {
		delete(e.queued, j.key)
		e.retries[j.key] = retry{job: j, at: time.Now().Add(-time.Second)}
	}
	e.jobs = nil
	e.PrepareUpdate(true)
	e.checkRetries()
	if len(transfers) != 2 || transfers[0].Ready || transfers[0].Pending != 2 {
		t.Fatal("重试交接时活动任务计数丢失", transfers)
	}
}

func TestManualFolderCleanupDeletesOnlyKnownSources(t *testing.T) {
	store := testStore(t)
	root, other := t.TempDir(), t.TempDir()
	out := makeOldOutput(t, root, "one")
	otherOut := makeOldOutput(t, other, "two")
	paired, untouched := filepath.Join(root, "one.tgz"), filepath.Join(root, "one.tar.gz")
	putArchive(t, paired, "source")
	putArchive(t, untouched, "source")
	recordProcessedSource(t, store, paired, out)
	orphan := filepath.Join(root, "diag_without_output.tgz")
	putArchive(t, orphan, "source")
	recordProcessedSource(t, store, orphan, filepath.Join(root, "diag_without_output"))
	now := time.Now()
	os.Chtimes(out, now, now)
	// 只有显式开启「同时删除源日志包」时手动清理才会带上源包。
	store.Update(func(c *Config) { c.WatchDirs = []string{root, other}; c.CleanSources = true })
	events := make(chan Event, 100)
	e := NewEngine(store, func(ev Event) { events <- ev })
	defer e.Stop()
	plan, err := e.CleanupPlan(root)
	if err != nil || len(plan.Outputs) != 1 || len(plan.Sources) != 2 {
		t.Fatal(plan, err)
	}
	if accepted, err := e.CleanSelectedIn(root, true, append(plan.Outputs, plan.Sources...)); !accepted || err != nil {
		t.Fatal(accepted, err)
	}
	awaitEvent(t, events, "clean_done")
	for _, p := range []string{out, paired, orphan} {
		if _, err := os.Stat(p); !os.IsNotExist(err) {
			t.Fatal("应清理但仍存在", p, err)
		}
	}
	for _, p := range []string{root, untouched, otherOut} {
		if _, err := os.Stat(p); err != nil {
			t.Fatal("超出范围删除", p, err)
		}
	}
}

func TestManualCleanupProtectsChangedSourcesAndNestedMonitorRoot(t *testing.T) {
	store := testStore(t)
	root := t.TempDir()
	changedOut := makeOldOutput(t, root, "changed")
	nested := makeOldOutput(t, root, "nested")
	source := filepath.Join(root, "changed.tar.gz")
	putArchive(t, source, "new")
	store.Record(keyFor(source), Record{Size: 3, Modified: 1, Status: "ok"})
	store.Update(func(c *Config) { c.WatchDirs = []string{root, nested}; c.CleanSources = true })
	e := NewEngine(store, nil)
	defer e.Stop()
	plan, err := e.CleanupPlan(root)
	if err != nil || len(plan.Outputs) != 1 || plan.Outputs[0] != changedOut || len(plan.Sources) != 0 {
		t.Fatal(plan, err)
	}
	if _, err := e.CleanupPlan(t.TempDir()); err == nil {
		t.Fatal("允许未配置目录清理")
	}
}

func TestManualCleanupRequiresSourceConfirmation(t *testing.T) {
	store := testStore(t)
	root := t.TempDir()
	out := makeOldOutput(t, root, "one")
	source := filepath.Join(root, "one.tgz")
	putArchive(t, source, "data")
	recordProcessedSource(t, store, source, out)
	store.Update(func(c *Config) { c.WatchDirs = []string{root}; c.CleanSources = true })
	events := make(chan Event, 100)
	e := NewEngine(store, func(ev Event) { events <- ev })
	defer e.Stop()
	e.CleanSelectedIn(root, true, []string{out})
	awaitEvent(t, events, "clean_done")
	for _, p := range []string{source, out} {
		if _, err := os.Stat(p); err != nil {
			t.Fatal("未确认源包时删除了文件", p, err)
		}
	}
}

// 清理预览通过 JSON 管道供 WinUI 枚举；空清单必须为数组，不能用 len(nil)==0 掩盖 null。
func TestCleanupPlanJSONUsesArrays(t *testing.T) {
	for _, cleanSources := range []bool{false, true} {
		for _, withOutput := range []bool{false, true} {
			name := "keep_sources"
			if cleanSources {
				name = "clean_sources"
			}
			if withOutput {
				name += "/with_output"
			} else {
				name += "/empty"
			}
			t.Run(name, func(t *testing.T) {
				store := testStore(t)
				root := t.TempDir()
				if withOutput {
					out := makeOldOutput(t, root, "one")
					source := filepath.Join(root, "one.tgz")
					putArchive(t, source, "data")
					recordProcessedSource(t, store, source, out)
				}
				if err := store.Update(func(c *Config) {
					c.WatchDirs = []string{root}
					c.CleanSources = cleanSources
				}); err != nil {
					t.Fatal(err)
				}
				e := NewEngine(store, nil)
				defer e.Stop()
				plan, err := e.CleanupPlan(root)
				if err != nil {
					t.Fatal(err)
				}
				data, err := json.Marshal(plan)
				if err != nil {
					t.Fatal(err)
				}
				var fields map[string]json.RawMessage
				if err := json.Unmarshal(data, &fields); err != nil {
					t.Fatal(err)
				}
				for _, field := range []string{"outputs", "sources"} {
					value := fields[field]
					if len(value) == 0 || value[0] != '[' {
						t.Fatalf("%s 应为 JSON 数组，实际回复：%s", field, data)
					}
					var paths []string
					if err := json.Unmarshal(value, &paths); err != nil {
						t.Fatal(err)
					}
					want := 0
					if withOutput && (field == "outputs" || cleanSources) {
						want = 1
					}
					if len(paths) != want {
						t.Fatalf("%s 路径数量应为 %d，实际回复：%s", field, want, data)
					}
				}
			})
		}
	}
}

// 默认保留源日志包：手动清理只删解压文件夹，源包既不进计划也不被删除（用户提报：
// 清理把源包一起删了，但源包是原始证据，应当默认保留）。
func TestManualCleanupKeepsSourcesByDefault(t *testing.T) {
	store := testStore(t)
	root := t.TempDir()
	out := makeOldOutput(t, root, "one")
	source := filepath.Join(root, "one.tgz")
	putArchive(t, source, "data")
	recordProcessedSource(t, store, source, out)
	store.Update(func(c *Config) { c.WatchDirs = []string{root} })
	events := make(chan Event, 100)
	e := NewEngine(store, func(ev Event) { events <- ev })
	defer e.Stop()
	plan, err := e.CleanupPlan(root)
	if err != nil || len(plan.Outputs) != 1 || len(plan.Sources) != 0 {
		t.Fatal("默认应只列解压文件夹", plan, err)
	}
	if accepted, err := e.CleanSelectedIn(root, true, plan.Outputs); !accepted || err != nil {
		t.Fatal(accepted, err)
	}
	awaitEvent(t, events, "clean_done")
	if _, err := os.Stat(out); !os.IsNotExist(err) {
		t.Fatal("解压文件夹应被清理", err)
	}
	if _, err := os.Stat(source); err != nil {
		t.Fatal("默认不应删除源包", err)
	}
}

// 原始包按真实大小及修改时间登记；测试不能仅靠同名目录假定一个新包已被分析。
func recordProcessedSource(t *testing.T, store *Store, source, output string) {
	t.Helper()
	fi, err := os.Stat(source)
	if err != nil {
		t.Fatal(err)
	}
	if err := store.Record(keyFor(source), Record{Size: fi.Size(), Modified: fi.ModTime().UnixNano(), Status: "ok", OutputDir: output}); err != nil {
		t.Fatal(err)
	}
}

func TestManualCleanupPreservesSourceWithoutSignature(t *testing.T) {
	store := testStore(t)
	root := t.TempDir()
	out := makeOldOutput(t, root, "legacy")
	source := filepath.Join(root, "legacy.tgz")
	putArchive(t, source, "data")
	store.Record(keyFor(source), Record{Size: 4, Status: "ok", OutputDir: out})
	store.Update(func(c *Config) { c.WatchDirs = []string{root}; c.CleanSources = true })
	events := make(chan Event, 100)
	e := NewEngine(store, func(ev Event) { events <- ev })
	defer e.Stop()
	plan, err := e.CleanupPlan(root)
	if err != nil || len(plan.Outputs) != 1 || len(plan.Sources) != 0 {
		t.Fatal(plan, err)
	}
	e.CleanSelectedIn(root, true, plan.Outputs)
	awaitEvent(t, events, "clean_done")
	if _, err := os.Stat(source); err != nil {
		t.Fatal("无法确认原始包身份时应保留源包", err)
	}
	if _, err := os.Stat(out); !os.IsNotExist(err) {
		t.Fatal("可以独立清理旧结果", err)
	}
}

func TestManualCleanupRejectsUnavailableRoot(t *testing.T) {
	store := testStore(t)
	root := filepath.Join(t.TempDir(), "已移走目录")
	store.Update(func(c *Config) { c.WatchDirs = []string{root} })
	e := NewEngine(store, nil)
	defer e.Stop()
	if _, err := e.CleanupPlan(root); err == nil {
		t.Fatal("目录不可读时不能把不完整清单显示为没有结果")
	}
	if _, err := e.CleanupCandidates(); err != nil {
		t.Fatal("旧全局过期清理仍应跳过不可用目录", err)
	}
}

func TestManualCleanupOfSourcesWithoutOutputs(t *testing.T) {
	store := testStore(t)
	root := t.TempDir()
	source := filepath.Join(root, "diag_only_source.tgz")
	putArchive(t, source, "original")
	recordProcessedSource(t, store, source, filepath.Join(root, "diag_only_source"))
	unknown := filepath.Join(root, "diag_unprocessed.tgz")
	putArchive(t, unknown, "unprocessed")
	store.Update(func(c *Config) { c.WatchDirs = []string{root} })
	events := make(chan Event, 100)
	e := NewEngine(store, func(ev Event) { events <- ev })
	defer e.Stop()
	plan, err := e.CleanupPlan(root)
	if err != nil || len(plan.Outputs)+len(plan.Sources) != 0 {
		t.Fatal("默认不能列入源包", plan, err)
	}
	store.Update(func(c *Config) { c.CleanSources = true })
	e.queued[keyFor(source)] = job{path: source, output: filepath.Join(root, "diag_only_source")}
	plan, err = e.CleanupPlan(root)
	if err != nil || len(plan.Sources) != 0 {
		t.Fatal("活动源包必须保留", plan, err)
	}
	delete(e.queued, keyFor(source))
	plan, err = e.CleanupPlan(root)
	if err != nil || len(plan.Outputs) != 0 || len(plan.Sources) != 1 || plan.Sources[0] != source {
		t.Fatal("缺少已分析的独立源包，或扩大到了未分析文件", plan, err)
	}
	store.Update(func(c *Config) { c.WatchDirs = nil })
	if paths, err := e.cleanupSources([]string{filepath.Join(root, "diag_only_source")}, ""); err != nil || len(paths) != 0 {
		t.Fatal("移除监控范围后不能沿用旧输出清理源包", paths, err)
	}
	store.Update(func(c *Config) { c.WatchDirs = []string{root} })
	if accepted, err := e.CleanSelectedIn(root, true, nil); !accepted || err != nil {
		t.Fatal(accepted, err)
	}
	awaitEvent(t, events, "clean_done")
	e.Stop()
	if _, err := os.Stat(source); err != nil {
		t.Fatal("未确认源包时不能删除", err)
	}
	next := NewEngine(store, func(ev Event) { events <- ev })
	defer next.Stop()
	if accepted, err := next.CleanSelectedIn(root, true, plan.Sources); !accepted || err != nil {
		t.Fatal(accepted, err)
	}
	ev := awaitEvent(t, events, "clean_done")
	if !strings.Contains(ev.Message, "1 个源包") || len(ev.Paths) != 0 {
		t.Fatal(ev)
	}
	if _, err := os.Stat(source); !os.IsNotExist(err) {
		t.Fatal("确认后未清理源包", err)
	}
	if _, err := os.Stat(unknown); err != nil {
		t.Fatal("未分析源包应保留", err)
	}
}
