package monitor

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"reflect"
	"testing"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

// 注入时间只驱动扫描和重试，不启动后台 goroutine；验证真实文件变化而不等待墙钟。
func watchEngine(t *testing.T, root string) (*Engine, *time.Time) {
	t.Helper()
	s := testStore(t)
	if err := s.Update(func(c *Config) { c.WatchDirs = []string{root} }); err != nil {
		t.Fatal(err)
	}
	e := NewEngine(s, nil)
	now := time.Now()
	e.now = func() time.Time { return now }
	e.RefreshWatchFolders()
	t.Cleanup(e.Stop)
	return e, &now
}
func putArchive(t *testing.T, path, content string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(content), 0644); err != nil {
		t.Fatal(err)
	}
}
func takeJob(t *testing.T, e *Engine) job {
	t.Helper()
	if len(e.jobs) == 0 {
		t.Fatal("未入队")
	}
	j := e.jobs[0]
	e.jobs = e.jobs[1:]
	return j
}
func advance(now *time.Time, duration time.Duration) { *now = now.Add(duration) }

// 使用真实文件和候选队列复现普通安装包误入队；父目录的 diag_ 不能代替文件名标记。
func TestWatchIgnoresOrdinaryArchives(t *testing.T) {
	for _, discovery := range []string{"tree", "notices"} {
		t.Run(discovery, func(t *testing.T) {
			root := filepath.Join(t.TempDir(), "diag_下载目录")
			if err := os.Mkdir(root, 0755); err != nil {
				t.Fatal(err)
			}
			e, now := watchEngine(t, root)
			accepted := []string{"diag_EC661JJ36230BF38_2609141322.tgz", "zymmdiag_EC752JJ41240480D_202610042300.tar.gz", "客户_DIAG_TEST.TGZ（1）.TEMP", "diag_broken.tgz"}
			ignored := []string{"ugos-heif-fix.tar.gz", "heif_modern_x86_64.tar.gz", "renamed.tgz", "diag_notes.zip", "diag_notes.temp"}
			for _, name := range append(accepted, ignored...) {
				path := filepath.Join(root, name)
				putArchive(t, path, "broken gzip")
				if discovery == "notices" {
					for _, action := range []uint32{1, 3, 5} {
						e.applyNotice(watchNotice{root: e.roots[keyFor(root)], path: path, action: action}, false)
					}
				}
			}
			if discovery == "tree" {
				e.scan()
			}
			advance(now, stableDuration)
			e.checkCandidates()
			if len(e.jobs) != len(accepted) {
				t.Fatal("日志包漏检或普通压缩包误入队", e.jobs)
			}
			for _, name := range accepted {
				if _, ok := e.queued[keyFor(filepath.Join(root, name))]; !ok {
					t.Fatal("日志包未入队", name)
				}
			}
			for _, name := range ignored {
				path := filepath.Join(root, name)
				if _, ok := e.observed[keyFor(path)]; ok {
					t.Fatal("普通压缩包进入监控候选", name)
				}
				if IsArchive(path) {
					if _, err := os.Stat(analyzer.OutputDirectory(path, "")); !os.IsNotExist(err) {
						t.Fatal("普通压缩包产生解压结果", name, err)
					}
				}
			}
			var alerted bool
			e.emit = func(ev Event) { alerted = alerted || ev.Kind == "alert" }
			e.execute(e.queued[keyFor(filepath.Join(root, "diag_broken.tgz"))])
			if !alerted || len(e.retries) != 0 {
				t.Fatal("符合名称规则的损坏包未告警或自动重试")
			}
		})
	}
}

// 冷启动/升级启动旧包只建基线，不伪造成功记录；停机期间新增也不补扫。
func TestLegacySuccessIgnoresInitializationNotification(t *testing.T) {
	root := t.TempDir()
	path := filepath.Join(root, "diag_legacy.tgz")
	putArchive(t, path, "old")
	e, now := watchEngine(t, root)
	fi, _ := os.Stat(path)
	e.store.Record(keyFor(path), Record{Status: "ok", Size: fi.Size()})
	e.applyNotice(watchNotice{root: e.roots[keyFor(root)], path: path, action: 3, duringInit: true}, false)
	advance(now, stableDuration)
	e.checkCandidates()
	if len(e.jobs) != 0 {
		t.Fatal("初始化延迟通知重新分析缺mtime的旧成功包")
	}
	changed := fi.ModTime().Add(time.Minute)
	if err := os.Chtimes(path, changed, changed); err != nil {
		t.Fatal(err)
	}
	e.scan()
	advance(now, stableDuration)
	e.scan()
	if len(e.jobs) != 1 {
		t.Fatal("本会话实际观察到的旧包签名变化被兼容逻辑吞掉")
	}
}

func TestColdRestartBaselinesWithoutReplayingOldStates(t *testing.T) {
	// 各历史状态按文件独立处理，一次混合启动即可检查全部状态，无需反复重建引擎。
	root := t.TempDir()
	statuses := []string{"", "ok", "running", "failed", "incomplete"}
	for _, status := range statuses {
		putArchive(t, filepath.Join(root, "diag_old_"+status+".tgz"), "old")
	}
	e, now := watchEngine(t, root)
	for _, status := range statuses[1:] {
		path := filepath.Join(root, "diag_old_"+status+".tgz")
		fi, err := os.Stat(path)
		if err != nil {
			t.Fatal(err)
		}
		if err := e.store.Record(keyFor(path), Record{Status: status, Size: fi.Size(), Modified: fi.ModTime().UnixNano()}); err != nil {
			t.Fatal(err)
		}
	}
	before := e.store.Records()
	e.Stop()
	offline := filepath.Join(root, "diag_offline.tgz")
	putArchive(t, offline, "offline new")
	next := NewEngine(e.store, nil)
	defer next.Stop()
	next.now = func() time.Time { return *now }
	next.RefreshWatchFolders()
	advance(now, stableDuration)
	next.scan()
	if len(next.jobs) != 0 || len(next.pending) != 0 || len(next.retries) != 0 {
		t.Fatal("旧成功或中断记录恢复为待办")
	}
	if !reflect.DeepEqual(before, e.store.Records()) {
		t.Fatal("登记已有包改写了处理状态")
	}
	if next.EnqueueNewInputs([]string{offline}) != 1 {
		t.Fatal("基线旧包无法通过明确拖入处理")
	}
}

func TestWatchSessionRecursionFormatsAndDeduplication(t *testing.T) {
	root := t.TempDir()
	old := filepath.Join(root, "diag_old.tgz")
	putArchive(t, old, "old")
	e, now := watchEngine(t, root)
	paths := []string{filepath.Join(root, "nested", "diag_新日志.tgz（1）.temp"), filepath.Join(root, "diag_small.tgz"), filepath.Join(root, "diag_gzip.tar.gz")}
	for _, p := range paths {
		putArchive(t, p, "x")
	}
	putArchive(t, filepath.Join(root, "Temp", "diag_skip.tgz"), "x")
	e.scan()
	advance(now, 2*time.Second-time.Nanosecond)
	e.scan()
	if len(e.jobs) != 0 {
		t.Fatal("最终文件稳定不足2秒提前入队")
	}
	advance(now, time.Nanosecond)
	e.scan()
	if len(e.jobs) != 2 {
		t.Fatal("最终文件未在稳定2秒后入队，或临时文件提前入队", e.jobs)
	}
	advance(now, 4*time.Second-time.Nanosecond)
	e.scan()
	if len(e.jobs) != 2 {
		t.Fatal("临时文件稳定不足6秒提前入队")
	}
	advance(now, time.Nanosecond)
	e.scan()
	if len(e.jobs) != len(paths) {
		t.Fatalf("格式/递归/旧包过滤错误: %+v", e.jobs)
	}
	for _, j := range e.jobs {
		if j.path == old {
			t.Fatal("补扫旧包")
		}
	}
	e.scan()
	if len(e.jobs) != len(paths) {
		t.Fatal("重复入队")
	}
	if e.EnqueueManual([]string{old}) != 1 {
		t.Fatal("旧包不能手动分析")
	}
}

func TestWatchWritesReadabilityAndSameSizeChange(t *testing.T) {
	root := t.TempDir()
	e, now := watchEngine(t, root)
	p := filepath.Join(root, "diag_writing.tgz")
	putArchive(t, p, "a")
	e.scan()
	advance(now, time.Second)
	putArchive(t, p, "ab")
	e.scan()
	advance(now, time.Second)
	e.scan()
	if len(e.jobs) != 0 {
		t.Fatal("写入变化未重新计时")
	}
	e.readable = func(string) bool { return false }
	advance(now, time.Second)
	e.scan()
	if len(e.jobs) != 0 {
		t.Fatal("不可读输入入队")
	}
	e.readable = fileReadable
	advance(now, time.Second)
	e.scan()
	j := takeJob(t, e)
	e.analyze = func(context.Context, analyzer.Options) (analyzer.Result, error) {
		return analyzer.Result{}, analyzer.ErrIncompleteArchive
	}
	e.execute(j)
	e.scan()
	if len(e.jobs) != 0 {
		t.Fatal("同签名失败输入重复自动处理")
	}
	fi, _ := os.Stat(p)
	changed := fi.ModTime().Add(time.Second)
	if err := os.Chtimes(p, changed, changed); err != nil {
		t.Fatal(err)
	}
	e.scan()
	advance(now, 6*time.Second)
	e.scan()
	if len(e.jobs) != 1 || e.jobs[0].id == j.id {
		t.Fatal("同大小修改时间变化未形成新任务")
	}
}

func TestAddedAndOfflineFoldersEstablishExistingFiles(t *testing.T) {
	root := filepath.Join(t.TempDir(), "offline")
	e, now := watchEngine(t, root)
	old := filepath.Join(root, "diag_offline-added.tgz")
	putArchive(t, old, "old")
	e.scan()
	advance(now, 8*time.Second)
	e.scan()
	if len(e.jobs) != 0 {
		t.Fatal("离线恢复补扫旧包")
	}
	added := t.TempDir()
	existing := filepath.Join(added, "diag_existing.tgz")
	putArchive(t, existing, "old")
	e.SetMonitoring(false)
	if err := e.store.Update(func(c *Config) { c.WatchDirs = append(c.WatchDirs, added) }); err != nil {
		t.Fatal(err)
	}
	e.RefreshWatchFolders()
	e.SetMonitoring(true)
	e.scan()
	advance(now, 8*time.Second)
	e.scan()
	if len(e.jobs) != 0 {
		t.Fatal("添加目录补扫旧包")
	}
	putArchive(t, filepath.Join(added, "diag_new.tgz"), "new")
	e.scan()
	advance(now, 6*time.Second)
	e.scan()
	if len(e.jobs) != 1 {
		t.Fatal("新增文件未发现")
	}
	if e.EnqueueManual([]string{existing, old}) != 2 {
		t.Fatal("已有包手动入口受限")
	}
}

func TestPausedAndRemovedDiscoveryKeepsQueuedPending(t *testing.T) {
	root := t.TempDir()
	e, now := watchEngine(t, root)
	p := filepath.Join(root, "pending.tgz")
	putArchive(t, p, "initial")
	e.EnqueueManual([]string{p})
	j := takeJob(t, e)
	putArchive(t, p, "still writing")
	e.execute(j)
	if len(e.pending) != 1 || !e.protected(j.output) {
		t.Fatal("等待写入未保护输出")
	}
	e.SetMonitoring(false)
	putArchive(t, filepath.Join(root, "diag_paused.tgz"), "x")
	e.scan()
	if len(e.jobs) != 0 {
		t.Fatal("暂停仍发现新任务")
	}
	e.store.Update(func(c *Config) { c.WatchDirs = nil })
	e.RefreshWatchFolders()
	advance(now, 6*time.Second)
	e.checkPending()
	if len(e.jobs) != 1 || e.jobs[0].id != j.id {
		t.Fatal("暂停/移除取消已有等待任务")
	}
	e.analyze = func(context.Context, analyzer.Options) (analyzer.Result, error) {
		return analyzer.Result{OutputDir: j.output}, nil
	}
	e.execute(takeJob(t, e))
	if e.store.Records()[j.key].Status != "ok" || e.protected(j.output) {
		t.Fatal("队列未继续完成或未释放保护")
	}
}

func TestAnalysisInputChangesAndPendingDisappears(t *testing.T) {
	root := t.TempDir()
	e, now := watchEngine(t, root)
	p := filepath.Join(root, "changing.tgz")
	putArchive(t, p, "initial")
	e.EnqueueManual([]string{p})
	j := takeJob(t, e)
	var calls int
	e.analyze = func(context.Context, analyzer.Options) (analyzer.Result, error) {
		calls++
		if calls == 1 {
			putArchive(t, p, "during analysis")
		}
		return analyzer.Result{OutputDir: j.output}, nil
	}
	e.execute(j)
	if len(e.pending) != 1 || e.store.Records()[j.key].Status == "ok" {
		t.Fatal("变化中的输入被宣告成功")
	}
	advance(now, 6*time.Second)
	e.checkPending()
	e.execute(takeJob(t, e))
	if calls != 2 || e.store.Records()[j.key].Status != "ok" {
		t.Fatal("变化后未稳定重做")
	}
	if e.EnqueueManual([]string{p}) != 1 {
		t.Fatal("手动重新分析被去重")
	}
	j = takeJob(t, e)
	putArchive(t, p, "change")
	e.execute(j)
	var failure Event
	e.emit = func(ev Event) {
		if ev.Kind == "failed" {
			failure = ev
		}
	}
	if err := os.Remove(p); err != nil {
		t.Fatal(err)
	}
	advance(now, 2*time.Second)
	e.checkPending()
	if failure.TaskID != j.id || len(e.pending) != 0 || e.protected(j.output) {
		t.Fatal("消失的输入未失败并释放保护")
	}
}

func TestRetryBudgetAndChangedInputReset(t *testing.T) {
	root := t.TempDir()
	e, now := watchEngine(t, root)
	p := filepath.Join(root, "retry.tgz")
	putArchive(t, p, "initial")
	e.analyze = func(context.Context, analyzer.Options) (analyzer.Result, error) {
		return analyzer.Result{}, errors.New("暂时占用，请关闭占用程序")
	}
	e.EnqueueManual([]string{p})
	j := takeJob(t, e)
	e.execute(j)
	e.SetMonitoring(false)
	advance(now, 59*time.Second)
	e.checkRetries()
	if len(e.jobs) != 0 {
		t.Fatal("不足60秒重试")
	}
	advance(now, time.Second)
	e.checkRetries()
	if len(e.jobs) != 1 || e.jobs[0].id != j.id || e.jobs[0].attempt != 1 {
		t.Fatal("暂停后已有重试未继续")
	}
	putArchive(t, p, "new version")
	e.execute(takeJob(t, e))
	if e.pending[j.key].job.attempt != 0 {
		t.Fatal("输入变化未重置重试预算")
	}
	advance(now, 6*time.Second)
	e.checkPending()
	e.execute(takeJob(t, e))
	if e.store.Records()[j.key].Fails != 1 {
		t.Fatal("新输入继承旧失败次数")
	}
	if e.EnqueueManual([]string{p}) != 1 {
		t.Fatal("手动重做未替代重试")
	}
	manual := takeJob(t, e)
	if manual.id == j.id || manual.attempt != 0 || len(e.retries) != 0 {
		t.Fatal("手动分析未独立重新计数")
	}
}

func TestPersistentSignatureAndReappearance(t *testing.T) {
	root := t.TempDir()
	e, now := watchEngine(t, root)
	p := filepath.Join(root, "diag_processed.tgz")
	putArchive(t, p, "x")
	fi, _ := os.Stat(p)
	e.store.Record(keyFor(p), Record{Size: fi.Size(), Modified: fi.ModTime().UnixNano(), Status: "ok"})
	e.scan()
	advance(now, 6*time.Second)
	e.scan()
	if len(e.jobs) != 0 {
		t.Fatal("已处理签名重复自动入队")
	}
	backup := p + ".bak"
	os.Rename(p, backup)
	e.scan()
	os.Rename(backup, p)
	e.scan()
	advance(now, 6*time.Second)
	e.scan()
	if len(e.jobs) != 0 {
		t.Fatal("相同已处理包重现被重复处理")
	}
	fi, _ = os.Stat(p)
	changed := fi.ModTime().Add(time.Second)
	os.Chtimes(p, changed, changed)
	e.scan()
	advance(now, 6*time.Second)
	e.scan()
	if len(e.jobs) != 1 {
		t.Fatal("不同签名未入队")
	}
}

func TestInputDeletedDuringAnalysisIsNotSuccessful(t *testing.T) {
	root := t.TempDir()
	e, _ := watchEngine(t, root)
	p := filepath.Join(root, "deleted.tgz")
	putArchive(t, p, "input")
	e.EnqueueManual([]string{p})
	var failure Event
	e.emit = func(ev Event) {
		if ev.Kind == "done" {
			t.Error("源文件消失仍被宣告成功")
		}
		if ev.Kind == "failed" {
			failure = ev
		}
	}
	e.analyze = func(context.Context, analyzer.Options) (analyzer.Result, error) {
		if err := os.Remove(p); err != nil {
			t.Fatal(err)
		}
		return analyzer.Result{OutputDir: analyzer.OutputDirectory(p, "")}, nil
	}
	j := takeJob(t, e)
	e.execute(j)
	if failure.TaskID != j.id || e.protected(j.output) {
		t.Fatal("未标记失败或保护未释放")
	}
}

func TestDirectoryProtectionIsSavedBeforeAnalysis(t *testing.T) {
	root := t.TempDir()
	e, _ := watchEngine(t, root)
	input := makeOldOutput(t, root, "original-logs")
	if e.EnqueueManual([]string{input}) != 1 {
		t.Fatal("目录输入未入队")
	}
	data, err := os.ReadFile(filepath.Join(e.store.Dir, "processed.json"))
	if err != nil {
		t.Fatal(err)
	}
	var records map[string]Record
	if err := json.Unmarshal(data, &records); err != nil {
		t.Fatal(err)
	}
	if rec := records[keyFor(input)]; rec.OutputDir != input || rec.Status != "" {
		t.Fatal("分析前未保存保护或伪造成功记录", rec)
	}
	e.Stop()
	next := NewEngine(e.store, nil)
	defer next.Stop()
	if !next.sourceDirectory(input) {
		t.Fatal("核心退出后丢失未完成目录输入的保护")
	}
	paths, err := next.CleanupCandidates()
	if err != nil || len(paths) != 0 {
		t.Fatal("未完成的源目录可被自动清理", paths, err)
	}
}
