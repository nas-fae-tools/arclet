package monitor

import (
	"context"
	"encoding/binary"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
	"unicode/utf16"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
	"golang.org/x/sys/windows"
)

// 使用真正的 Windows 通知和后台核对；测试控制时间，不启动分析 worker，
// 验证的是文件发现与入队，而不是用遍历模拟原生监听成功。
func eventEngine(t *testing.T, root string, configure func(*Engine)) (*Engine, *atomic.Int64) {
	t.Helper()
	s := testStore(t)
	if err := s.Update(func(c *Config) { c.WatchDirs = []string{root} }); err != nil {
		t.Fatal(err)
	}
	e := NewEngine(s, nil)
	clock := &atomic.Int64{}
	base := time.Now()
	e.now = func() time.Time { return base.Add(time.Duration(clock.Load())) }
	e.watchAsync = true
	if configure != nil {
		configure(e)
	}
	e.RefreshWatchFolders()
	t.Cleanup(e.Stop)
	return e, clock
}
func waitWatch(t *testing.T, e *Engine, condition func() bool) {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		e.watchTick(false)
		if condition() {
			return
		}
		time.Sleep(10 * time.Millisecond)
	}
	t.Fatal("监控状态/通知等待超时", e.MonitorStatus())
}
func rootReady(e *Engine) bool {
	for _, root := range e.roots {
		if !root.ready || root.scanning {
			return false
		}
	}
	return true
}

func TestFileDeadlinesAndWriteHandle(t *testing.T) {
	root := t.TempDir()
	e, clock := watchEngine(t, root)
	locked := filepath.Join(root, "diag_locked.tgz")
	temporary := filepath.Join(root, "diag_download.tgz（1）.TEMP")
	for _, path := range []string{locked, temporary} {
		putArchive(t, path, "ready")
		fi, _ := os.Stat(path)
		e.observe(path, fi, false)
	}
	// 写入者允许共享读取；普通 os.Open 能成功，但稳定检查必须拒绝这个活跃写句柄。
	name, _ := windows.UTF16PtrFromString(locked)
	handle, err := windows.CreateFile(name, windows.GENERIC_WRITE, windows.FILE_SHARE_READ|windows.FILE_SHARE_WRITE|windows.FILE_SHARE_DELETE, nil, windows.OPEN_EXISTING, windows.FILE_ATTRIBUTE_NORMAL, 0)
	if err != nil {
		t.Fatal(err)
	}
	defer func() {
		if handle != windows.InvalidHandle {
			windows.CloseHandle(handle)
		}
	}()
	if fileReadable(locked) {
		t.Fatal("活跃写句柄未被识别")
	}
	probes := 0
	e.readable = func(path string) bool { probes++; return fileReadable(path) }
	advance(clock, time.Second)
	later := filepath.Join(root, "diag_later.tar.gz")
	putArchive(t, later, "ready")
	fi, _ := os.Stat(later)
	e.observe(later, fi, false)
	e.checkCandidates()
	if probes != 0 || !e.nextFileCheck().Equal(clock.Add(time.Second)) {
		t.Fatal("未到期文件被探测或最近截止时间不正确")
	}
	advance(clock, time.Second)
	e.checkCandidates()
	for i := 0; i < 10; i++ {
		e.checkCandidates()
	}
	if probes != 1 || len(e.jobs) != 0 || !e.nextFileCheck().Equal(clock.Add(time.Second)) {
		t.Fatal("写入占用未等待1秒重试，或发生忙循环", probes, e.jobs)
	}
	windows.CloseHandle(handle)
	handle = windows.InvalidHandle
	advance(clock, time.Second)
	e.checkCandidates()
	if probes != 3 || len(e.jobs) != 2 || !e.nextFileCheck().Equal(clock.Add(3*time.Second)) {
		t.Fatal("多文件截止时间或释放写句柄后入队异常", probes, e.jobs)
	}
	e.SetMonitoring(false)
	if !e.nextFileCheck().IsZero() {
		t.Fatal("暂停后仍调度未入队候选")
	}
	j := takeJob(t, e)
	// 排空旧唤醒，再确认 deferFile 自身会唤醒循环。
	for len(e.notifyWake) > 0 {
		<-e.notifyWake
	}
	e.deferFile(j, j.signature)
	select {
	case <-e.notifyWake:
	default:
		t.Fatal("新增等待任务未唤醒监控循环")
	}
	if !e.nextFileCheck().Equal(clock.Add(2 * time.Second)) {
		t.Fatal("暂停阻止了已有等待任务的截止时间")
	}
	advance(clock, time.Second)
	putArchive(t, j.path, "changed while pending")
	fi, _ = os.Stat(j.path)
	e.observe(j.path, fi, false)
	if !e.nextFileCheck().Equal(clock.Add(2*time.Second)) || len(e.candidates) != 1 {
		t.Fatal("等待任务未按变化通知重新计时，或重复建立候选")
	}
	name, _ = windows.UTF16PtrFromString(j.path)
	handle, err = windows.CreateFile(name, windows.GENERIC_WRITE, windows.FILE_SHARE_READ|windows.FILE_SHARE_WRITE|windows.FILE_SHARE_DELETE, nil, windows.OPEN_EXISTING, windows.FILE_ATTRIBUTE_NORMAL, 0)
	if err != nil {
		t.Fatal(err)
	}
	advance(clock, 2*time.Second)
	e.checkPending()
	if len(e.pending) != 1 || !e.nextFileCheck().Equal(clock.Add(time.Second)) {
		t.Fatal("等待任务的写入占用未按1秒重试")
	}
	windows.CloseHandle(handle)
	handle = windows.InvalidHandle
	advance(clock, time.Second)
	e.checkPending()
	if len(e.pending) != 0 || len(e.jobs) != 2 || !e.nextFileCheck().IsZero() {
		t.Fatal("暂停时等待任务未继续或空闲后仍有截止时间")
	}
	if err := os.Remove(temporary); err != nil {
		t.Fatal(err)
	}
	e.applyNotice(watchNotice{root: e.roots[keyFor(root)], path: temporary, action: 2}, false)
	e.SetMonitoring(true)
	e.scan()
	if !e.nextFileCheck().IsZero() {
		t.Fatal("删除最后候选后未取消调度")
	}
}

func TestNativeInitializationAndDelayedNotifications(t *testing.T) {
	root := t.TempDir()
	old := filepath.Join(root, "diag_before-start.tgz")
	putArchive(t, old, "old")
	entered, release := make(chan struct{}), make(chan struct{})
	var once sync.Once
	e, clock := eventEngine(t, root, func(e *Engine) {
		e.walk = func(path string, fn filepath.WalkFunc) error {
			once.Do(func() { close(entered); <-release })
			return filepath.Walk(path, fn)
		}
	})
	select {
	case <-entered:
	case <-time.After(time.Second):
		t.Fatal("后台清单未启动")
	}
	path := filepath.Join(root, "diag_初始化期间新增.tgz")
	putArchive(t, path, "new")
	past := time.Date(2000, 1, 1, 0, 0, 0, 0, time.UTC)
	if err := os.Chtimes(path, past, past); err != nil {
		t.Fatal(err)
	}
	name, err := windows.UTF16PtrFromString(path)
	if err != nil {
		t.Fatal(err)
	}
	handle, err := windows.CreateFile(name, windows.FILE_WRITE_ATTRIBUTES, windows.FILE_SHARE_READ|windows.FILE_SHARE_WRITE|windows.FILE_SHARE_DELETE, nil, windows.OPEN_EXISTING, windows.FILE_ATTRIBUTE_NORMAL, 0)
	if err != nil {
		t.Fatal(err)
	}
	creation := windows.NsecToFiletime(past.UnixNano())
	err = windows.SetFileTime(handle, &creation, nil, nil)
	windows.CloseHandle(handle)
	if err != nil {
		t.Fatal(err)
	}
	fi, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if !creationTime(fi).Equal(past) {
		t.Fatal("测试包未保留旧创建时间")
	}
	close(release)
	waitWatch(t, e, func() bool { return rootReady(e) && len(e.candidates) == 1 })
	if e.MonitorStatus().Folders[0].Mode != "events" {
		t.Fatal("未使用真实原生监听")
	}
	// 模拟已提交的初始化通知在清单完成后才到达；同一候选不应重置稳定时间。
	r := e.roots[keyFor(root)]
	checkAt := e.observed[keyFor(path)].checkAt
	clock.Add(int64(2 * time.Second))
	e.notices <- watchNotice{root: r, path: path, action: 3, duringInit: true}
	e.watchTick(false)
	if !e.observed[keyFor(path)].checkAt.Equal(checkAt) {
		t.Fatal("重复通知重置稳定时间")
	}
	clock.Add(int64(4 * time.Second))
	e.watchTick(false)
	if len(e.jobs) != 1 || e.jobs[0].path != path {
		t.Fatal("初始化新增或旧时间戳包漏检", e.jobs)
	}
	if !e.observed[keyFor(old)].handled {
		t.Fatal("启动时补扫已有日志包")
	}
}

func TestCoalescedInitializationNoticeKeepsDiscovery(t *testing.T) {
	root := t.TempDir()
	path := filepath.Join(root, "diag_during-init.tgz")
	putArchive(t, path, "x")
	e, clock := watchEngine(t, root)
	r := e.roots[keyFor(root)]
	// 清单看到了文件，但初始化时的新增通知延迟到 ready 后才被消费。
	// 随后的修改通知合并时必须保留这个来源，不能继续标成启动前已有文件。
	e.notices <- watchNotice{root: r, path: path, action: 1, duringInit: true}
	e.notices <- watchNotice{root: r, path: path, action: 3}
	e.watchTick(false)
	if len(e.candidates) != 1 {
		t.Fatal("通知合并丢失初始化期间的新增")
	}
	advance(clock, 6*time.Second)
	e.watchTick(false)
	if len(e.jobs) != 1 {
		t.Fatal("合并候选未稳定入队")
	}
}

func TestSlowReconcileDoesNotBlockCandidateChecks(t *testing.T) {
	root := t.TempDir()
	var slow atomic.Bool
	entered, release := make(chan struct{}), make(chan struct{})
	var once sync.Once
	e, clock := eventEngine(t, root, func(e *Engine) {
		e.walk = func(path string, fn filepath.WalkFunc) error {
			if slow.Load() {
				once.Do(func() { close(entered); <-release })
			}
			return filepath.Walk(path, fn)
		}
	})
	// 即使断言失败也先释放模拟的慢遍历，再由引擎清理后台作业。
	t.Cleanup(func() {
		select {
		case <-release:
		default:
			close(release)
		}
	})
	waitWatch(t, e, func() bool { return rootReady(e) })
	putArchive(t, filepath.Join(root, "diag_stable.tgz"), "x")
	waitWatch(t, e, func() bool { return len(e.candidates) == 1 })
	slow.Store(true)
	e.watchTick(true)
	select {
	case <-entered:
	case <-time.After(time.Second):
		t.Fatal("未在后台核对")
	}
	clock.Add(int64(6 * time.Second))
	e.watchTick(false)
	if len(e.jobs) != 1 {
		t.Fatal("候选稳定检查等待了全目录核对")
	}
	close(release)
	waitWatch(t, e, func() bool { return rootReady(e) })
}

func TestNativeRenameSubtreeWritesAndIdleEfficiency(t *testing.T) {
	root := t.TempDir()
	var fullScans atomic.Int32
	e, clock := eventEngine(t, root, func(e *Engine) {
		e.walk = func(path string, fn filepath.WalkFunc) error {
			if keyFor(path) == keyFor(root) {
				fullScans.Add(1)
			}
			return filepath.Walk(path, fn)
		}
	})
	waitWatch(t, e, func() bool { return rootReady(e) })
	staging := filepath.Join(root, "download.part")
	putArchive(t, staging, "a")
	path := filepath.Join(root, "diag_renamed.tgz")
	if err := os.Rename(staging, path); err != nil {
		t.Fatal(err)
	}
	waitWatch(t, e, func() bool { return len(e.candidates) == 1 })
	clock.Add(int64(time.Second))
	putArchive(t, path, "still writing")
	waitWatch(t, e, func() bool { return e.observed[keyFor(path)].signature.Size == int64(len("still writing")) })
	clock.Add(int64(time.Second))
	e.watchTick(false)
	if len(e.jobs) != 0 {
		t.Fatal("持续写入提前入队")
	}
	clock.Add(int64(time.Second))
	e.watchTick(false)
	if len(e.jobs) != 1 {
		t.Fatal("重命名包未稳定入队")
	}
	outside := t.TempDir()
	putArchive(t, filepath.Join(outside, "nested", "diag_moved.tgz"), "moved")
	moved := filepath.Join(root, "移入文件夹")
	if err := os.Rename(outside, moved); err != nil {
		t.Fatal(err)
	}
	waitWatch(t, e, func() bool { return len(e.candidates) == 1 && rootReady(e) })
	clock.Add(int64(6 * time.Second))
	e.watchTick(false)
	if len(e.jobs) != 2 {
		t.Fatal("移入子树漏检", e.jobs)
	}
	putArchive(t, filepath.Join(root, "Temp", "diag_skip.tgz"), "skip")
	vanishing := filepath.Join(root, "diag_deleted-before-queue.tgz")
	putArchive(t, vanishing, "x")
	waitWatch(t, e, func() bool { return len(e.candidates) == 1 })
	if err := os.Remove(vanishing); err != nil {
		t.Fatal(err)
	}
	waitWatch(t, e, func() bool { return len(e.candidates) == 0 })
	for i := 0; i < 10; i++ {
		clock.Add(int64(2 * time.Second))
		e.watchTick(false)
	}
	if fullScans.Load() != 1 || len(e.jobs) != 2 {
		t.Fatal("空闲重复全目录遍历或 Temp/删除文件入队", fullScans.Load(), e.jobs)
	}
}

func TestPollingFallbackRecoveryAndRemoval(t *testing.T) {
	root := t.TempDir()
	var attempts atomic.Int32
	e, clock := eventEngine(t, root, func(e *Engine) {
		e.listen = func(path string, notify func(watchNotice) bool) (*directoryListener, error) {
			if attempts.Add(1) == 1 {
				return nil, errors.New("测试目录不支持通知")
			}
			return newDirectoryListener(path, notify)
		}
	})
	waitWatch(t, e, func() bool { return rootReady(e) })
	if e.MonitorStatus().Folders[0].Mode != "polling" {
		t.Fatal("未降级")
	}
	path := filepath.Join(root, "diag_fallback.tgz")
	putArchive(t, path, "x")
	clock.Add(int64(9 * time.Second))
	e.watchTick(false)
	if len(e.candidates) != 0 {
		t.Fatal("降级轮询过于频繁")
	}
	clock.Add(int64(time.Second))
	e.watchTick(false)
	waitWatch(t, e, func() bool { return len(e.candidates) == 1 })
	clock.Add(int64(6 * time.Second))
	e.watchTick(false)
	if len(e.jobs) != 1 {
		t.Fatal("轮询未入队")
	}
	clock.Store(int64(60 * time.Second))
	e.watchTick(false)
	waitWatch(t, e, func() bool { return e.MonitorStatus().Folders[0].Mode == "events" && rootReady(e) })
	listener := e.roots[keyFor(root)].listener
	if err := e.store.Update(func(c *Config) { c.WatchDirs = nil }); err != nil {
		t.Fatal(err)
	}
	e.RefreshWatchFolders()
	select {
	case <-listener.done:
	default:
		t.Fatal("移除目录后仍有监听线程/句柄")
	}
	if len(e.roots) != 0 || len(e.candidates) != 0 || len(e.jobs) != 1 {
		t.Fatal("移除取消已有队列或保留发现状态")
	}
}

func TestUnreadableSubtreeRecoveryAndPause(t *testing.T) {
	root := t.TempDir()
	bad := filepath.Join(root, "blocked")
	known := filepath.Join(bad, "diag_known.tgz")
	putArchive(t, known, "old")
	var blocked atomic.Bool
	e, clock := eventEngine(t, root, func(e *Engine) {
		e.walk = func(scope string, fn filepath.WalkFunc) error {
			return filepath.Walk(scope, func(path string, fi os.FileInfo, err error) error {
				if blocked.Load() && keyFor(path) == keyFor(bad) {
					fn(path, fi, os.ErrPermission)
					return filepath.SkipDir
				}
				return fn(path, fi, err)
			})
		}
	})
	waitWatch(t, e, func() bool { return rootReady(e) })
	blocked.Store(true)
	e.watchTick(true)
	waitWatch(t, e, func() bool { return rootReady(e) && e.MonitorStatus().Folders[0].State == "partial" })
	if !e.observed[keyFor(known)].present {
		t.Fatal("子目录错误误判已有文件消失")
	}
	unknown := filepath.Join(bad, "diag_while-inaccessible.tgz")
	putArchive(t, unknown, "unknown")
	healthy := filepath.Join(root, "diag_healthy.tgz")
	putArchive(t, healthy, "new")
	waitWatch(t, e, func() bool { return len(e.candidates) == 1 })
	e.SetMonitoring(false)
	clock.Add(int64(8 * time.Second))
	e.watchTick(false)
	if len(e.jobs) != 0 {
		t.Fatal("暂停新增入队")
	}
	blocked.Store(false)
	e.SetMonitoring(true)
	e.watchTick(true)
	if len(e.jobs) != 0 {
		t.Fatal("恢复核对之前入队")
	}
	waitWatch(t, e, func() bool { return rootReady(e) && e.MonitorStatus().Folders[0].State == "ready" })
	clock.Add(int64(2 * time.Second))
	e.watchTick(false)
	if len(e.jobs) != 1 || e.jobs[0].path != healthy || !e.observed[keyFor(unknown)].handled {
		t.Fatal("首次恢复区域补扫已有包或健康区域漏检", e.jobs)
	}
}

func TestNotificationOverflowAndListenerShutdown(t *testing.T) {
	root := t.TempDir()
	e, clock := eventEngine(t, root, nil)
	waitWatch(t, e, func() bool { return rootReady(e) })
	r := e.roots[keyFor(root)]
	// 模拟通知丢失，但文件确实存在；核对必须补回候选。
	path := filepath.Join(root, "diag_lost-notice.tgz")
	putArchive(t, path, "x")
	r.listener.lost.Store(true)
	e.watchTick(false)
	waitWatch(t, e, func() bool { return rootReady(e) && len(e.candidates) == 1 })
	clock.Add(int64(6 * time.Second))
	e.watchTick(false)
	if len(e.jobs) != 1 {
		t.Fatal("溢出后未补偿通知")
	}
	listener := r.listener
	e.Stop()
	select {
	case <-listener.done:
	default:
		t.Fatal("退出后残留原生监听")
	}
	listener.Close() // 重复关闭不得取消已释放句柄或阻塞。
}

func TestInitializationOverflowReestablishesList(t *testing.T) {
	root := t.TempDir()
	e, _ := watchEngine(t, root)
	r := e.roots[keyFor(root)]
	r.ready = false
	r.initialized.Store(false)
	r.initOverflow = true
	putArchive(t, filepath.Join(root, "diag_ambiguous.tgz"), "x")
	e.scan()
	if r.ready || r.state != "initializing" || !strings.Contains(r.lastError, "初始化通知") {
		t.Fatal("初始化溢出仍宣称监控正常")
	}
	e.scan()
	if !r.ready || len(e.candidates) != 0 {
		t.Fatal("初始化溢出未重建已有清单")
	}
}

func TestNotificationUTF16AndInvalidRecords(t *testing.T) {
	root := t.TempDir()
	name := "中文\\新日志🧰.tgz"
	units := utf16.Encode([]rune(name))
	record := make([]byte, 12+len(units)*2)
	binary.LittleEndian.PutUint32(record[4:8], 5)
	binary.LittleEndian.PutUint32(record[8:12], uint32(len(units)*2))
	for i, unit := range units {
		binary.LittleEndian.PutUint16(record[12+i*2:], unit)
	}
	var got watchNotice
	if !decodeNotifications(record, root, func(n watchNotice) { got = n }) || got.path != filepath.Join(root, name) || got.action != 5 {
		t.Fatal("UTF-16 通知损坏", got)
	}
	binary.LittleEndian.PutUint32(record[8:12], 3)
	if decodeNotifications(record, root, func(watchNotice) {}) {
		t.Fatal("异常记录未触发补偿")
	}
}

func TestDetailedAnalyzerLogsStayOutOfUI(t *testing.T) {
	e, _ := watchEngine(t, t.TempDir())
	input := filepath.Join(t.TempDir(), "logs.tgz")
	putArchive(t, input, "x")
	var ui []string
	e.emit = func(event Event) {
		if event.Kind == "log" {
			ui = append(ui, event.Message)
		}
	}
	e.analyze = func(_ context.Context, o analyzer.Options) (analyzer.Result, error) {
		o.Logger.Print("逐文件解压细节")
		o.Logger.Print("扫描统计及阶段性能细节")
		o.Logger.Print("测试重要警告")
		o.OnWarning("测试重要警告")
		o.OnProgress("正在扫描日志")
		return analyzer.Result{OutputDir: analyzer.OutputDirectory(input, ""), Issues: 12}, nil
	}
	e.EnqueueManual([]string{input})
	e.execute(takeJob(t, e))
	joined := strings.Join(ui, "\n")
	if len(ui) != 3 || strings.Contains(joined, "细节") || !strings.Contains(joined, "12 条") || !strings.Contains(joined, "耗时") || !strings.Contains(joined, "logs.tgz") {
		t.Fatal("界面日志不够简洁/丢失摘要或警告", ui)
	}
	data, err := os.ReadFile(filepath.Join(e.store.Dir, "monitor.log"))
	if err != nil || !strings.Contains(string(data), "逐文件解压细节") || strings.Count(string(data), "测试重要警告") != 1 {
		t.Fatal("详细日志丢失/警告重复", string(data), err)
	}
}
