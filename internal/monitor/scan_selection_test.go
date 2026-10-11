package monitor

import (
	"context"
	"os"
	"path/filepath"
	"reflect"
	"testing"
	"time"
)

// 已有成功记录、旧记录和变化包必须在只读扫描中区分；用户关闭清单不能留下任务或文件。
func TestScanCandidatesReadOnlyAndSelectedRecheck(t *testing.T) {
	store := testStore(t)
	root := t.TempDir()
	if err := store.Update(func(c *Config) { c.WatchDirs = []string{root} }); err != nil {
		t.Fatal(err)
	}
	paths := []string{}
	for i, name := range []string{"diag_done.tgz", "diag_legacy.tgz", "diag_changed.tgz", "diag_new.tgz"} {
		path := filepath.Join(root, name)
		putArchive(t, path, "source")
		at := time.Unix(1700000000+int64(i), 0)
		if err := os.Chtimes(path, at, at); err != nil {
			t.Fatal(err)
		}
		paths = append(paths, path)
	}
	info, _ := os.Stat(paths[0])
	store.Record(keyFor(paths[0]), Record{Status: "ok", Size: info.Size(), Modified: info.ModTime().UnixNano()})
	store.Record(keyFor(paths[1]), Record{Status: "ok", Size: info.Size()})
	store.Record(keyFor(paths[2]), Record{Status: "ok", Size: info.Size(), Modified: 1})
	before := store.Records()
	e := NewEngine(store, nil)
	defer e.Stop()
	result, err := e.ScanCandidates(context.Background(), paths)
	if err != nil || result.Found != 4 || result.Skipped != 1 || len(result.Candidates) != 3 {
		t.Fatal(result, err)
	}
	for i, candidate := range result.Candidates {
		if candidate.Path != paths[3-i] || candidate.Size != info.Size() || candidate.Modified == 0 {
			t.Fatal("候选应按真实修改时间从新到旧排列", result)
		}
	}
	if len(e.queued) != 0 || len(e.pending) != 0 || len(e.jobs) != 0 || !reflect.DeepEqual(before, store.Records()) {
		t.Fatal("扫描产生了任务或修改处理记录")
	}
	// 预览后成功处理的包在提交时再次去重；另一个包即使已变化，也仅按当前内容进入稳定等待。
	changedInfo, _ := os.Stat(paths[2])
	store.Record(keyFor(paths[2]), Record{Status: "ok", Size: changedInfo.Size(), Modified: changedInfo.ModTime().UnixNano()})
	putArchive(t, paths[3], "changed source")
	selected, err := e.EnqueueSelected(context.Background(), root, paths[2:])
	if err != nil || selected != (ScanResult{Found: 2, Queued: 1, Skipped: 1}) {
		t.Fatal("提交没有重新核对实际记录", selected, err)
	}
	if !e.pending[keyFor(paths[3])].job.suppressAutoOpen {
		t.Fatal("选择多个包后，即使只有一个仍可入队，也不能意外自动打开")
	}
	if repeat, err := e.EnqueueSelected(context.Background(), root, []string{paths[3]}); err != nil || repeat.Queued != 0 || repeat.Skipped != 1 {
		t.Fatal("活动任务未跳过", repeat, err)
	}
	if _, exists := e.queued[keyFor(paths[1])]; exists {
		t.Fatal("未选中的旧记录被自动入队")
	}
}

func TestSelectedScanRejectsInvalidBatchAndRemovedRoot(t *testing.T) {
	store, root := testStore(t), t.TempDir()
	store.Update(func(c *Config) { c.WatchDirs = []string{root} })
	good := filepath.Join(root, "diag_good.tgz")
	outside := filepath.Join(t.TempDir(), "diag_outside.tgz")
	ordinary := filepath.Join(root, "ordinary.tgz")
	temporary := filepath.Join(root, "Temp", "diag_temp.tgz")
	os.Mkdir(filepath.Dir(temporary), 0700)
	for _, path := range []string{good, outside, ordinary, temporary} {
		putArchive(t, path, "source")
	}
	e := NewEngine(store, nil)
	defer e.Stop()
	for _, paths := range [][]string{nil, {}, {good, outside}, {good, ordinary}, {good, temporary}, {good, root}, {good, filepath.Join(root, "diag_missing.tgz")}} {
		if _, err := e.EnqueueSelected(context.Background(), root, paths); err == nil || len(e.queued) != 0 {
			t.Fatal("无效或空选择不能产生部分任务，更不能回退全部扫描", paths, err)
		}
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := e.ScanCandidates(ctx, []string{good}); err == nil {
		t.Fatal("取消扫描仍返回清单")
	}
	if _, err := e.EnqueueSelected(ctx, root, []string{good}); err == nil || len(e.queued) != 0 {
		t.Fatal("取消提交仍入队")
	}
	store.Update(func(c *Config) { c.WatchDirs = nil })
	if _, err := e.EnqueueSelected(context.Background(), root, []string{good}); err == nil || len(e.queued) != 0 {
		t.Fatal("目录移除后仍接受所选任务")
	}
}

func TestSelectedScanSingleAndBatchStableRetryFlags(t *testing.T) {
	store, root := testStore(t), t.TempDir()
	store.Update(func(c *Config) { c.WatchDirs = []string{root} })
	paths := []string{filepath.Join(root, "diag_one.tgz"), filepath.Join(root, "diag_two.tgz")}
	for _, path := range paths {
		putArchive(t, path, "source")
	}
	var events []Event
	e := NewEngine(store, func(ev Event) { events = append(events, ev) })
	defer e.Stop()
	clock := time.Now()
	e.now = func() time.Time { return clock }
	e.readable = func(string) bool { return true }
	if result, err := e.EnqueueSelected(context.Background(), root, []string{paths[0], paths[0]}); err != nil || result.Queued != 1 {
		t.Fatal(result, err)
	}
	if events[0].SuppressAutoOpen {
		t.Fatal("重复路径仍属于单包选择，不能禁止沿用完成后设置")
	}
	delete(e.queued, keyFor(paths[0]))
	delete(e.pending, keyFor(paths[0]))
	if _, err := e.EnqueueSelected(context.Background(), root, paths); err != nil {
		t.Fatal(err)
	}
	clock = clock.Add(stableDuration)
	e.checkPending()
	if len(e.jobs) != 2 || !e.jobs[0].suppressAutoOpen || !e.jobs[1].suppressAutoOpen {
		t.Fatal("稳定等待没有保留批量完成策略")
	}
	j := e.jobs[0]
	e.jobs = nil
	delete(e.queued, j.key)
	e.retries[j.key] = retry{job: j, at: clock}
	e.checkRetries()
	if len(e.jobs) != 1 || !e.jobs[0].taskEvent("done", "").SuppressAutoOpen {
		t.Fatal("自动重试丢失批量完成策略")
	}
}
