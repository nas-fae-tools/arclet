package monitor

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

// Event 只传递任务结果，接收方必须在 UI 线程处理窗口及托盘操作。
type Event struct {
	Kind, Message, Path string
	Result              analyzer.Result
}
type job struct {
	path, key, output string
	manual            bool
}
type retry struct {
	job job
	at  time.Time
}

// Engine 只有一个分析 worker；扫描与 UI 始终可响应。opMu 把删除和分析互斥，
// queued 中的输出路径也受保护，防止清理删除尚未开始的任务输入或输出。
type Engine struct {
	store          *Store
	emit           func(Event)
	ctx            context.Context
	cancel         context.CancelFunc
	started        time.Time
	mu             sync.Mutex
	queued         map[string]job
	retries        map[string]retry
	jobs           []job
	deleting       string
	wake, scanWake chan struct{}
	wg             sync.WaitGroup
	opMu           sync.Mutex
	cleanMu        sync.Mutex
	cleaning       bool
	lastClean      time.Time
	analyze        func(context.Context, analyzer.Options) (analyzer.Result, error)
	timeout        time.Duration
}

func NewEngine(s *Store, emit func(Event)) *Engine {
	ctx, cancel := context.WithCancel(context.Background())
	return &Engine{store: s, emit: emit, ctx: ctx, cancel: cancel, started: time.Now(), queued: map[string]job{}, retries: map[string]retry{}, wake: make(chan struct{}, 1), scanWake: make(chan struct{}, 1), analyze: analyzer.Analyze, timeout: 30 * time.Minute}
}
func (e *Engine) event(ev Event) {
	if e.emit != nil {
		e.emit(ev)
	}
}
func (e *Engine) message(msg string) {
	e.store.Logger.Print(msg)
	e.event(Event{Kind: "log", Message: msg})
}
func (e *Engine) Start() {
	e.wg.Add(2)
	go e.worker()
	go e.poll()
	e.message("监控已启动（仅处理 " + e.started.Format("2006-01-02 15:04:05") + " 之后新进入的文件）")
}
func (e *Engine) Stop() {
	// 与 Clean 的注册共用锁，取消之后不会再有新的清理任务加入 WaitGroup。
	e.cleanMu.Lock()
	e.cancel()
	e.cleanMu.Unlock()
	e.signal(e.wake)
	e.signal(e.scanWake)
	e.wg.Wait()
}
func (e *Engine) signal(ch chan struct{}) {
	select {
	case ch <- struct{}{}:
	default:
	}
}
func (e *Engine) ScanNow() { e.signal(e.scanWake) }
func keyFor(path string) string {
	p, err := filepath.Abs(path)
	if err != nil {
		p = path
	}
	return strings.ToLower(filepath.Clean(p))
}
func IsTarget(name string) bool {
	n := strings.ToLower(name)
	return strings.HasSuffix(n, ".tgz") || (strings.Contains(n, ".tgz") && strings.HasSuffix(n, ".temp"))
}
func IsArchive(name string) bool {
	return IsTarget(name) || strings.HasSuffix(strings.ToLower(name), ".tar.gz")
}

func (e *Engine) enqueue(j job) bool {
	e.mu.Lock()
	defer e.mu.Unlock()
	if e.ctx.Err() != nil {
		return false
	}
	if _, ok := e.queued[j.key]; ok {
		return false
	}
	if e.deleting != "" && (isWithin(e.deleting, j.path) || isWithin(e.deleting, j.output) || isWithin(j.output, e.deleting)) {
		return false
	}
	delete(e.retries, j.key)
	e.queued[j.key] = j
	e.jobs = append(e.jobs, j)
	e.signal(e.wake)
	return true
}
func (e *Engine) EnqueueManual(paths []string) int {
	n := 0
	for _, p := range paths {
		p, err := filepath.Abs(p)
		if err != nil {
			continue
		}
		fi, err := os.Stat(p)
		if err != nil || (!fi.IsDir() && !IsArchive(p)) {
			continue
		}
		j := job{path: p, key: keyFor(p), output: analyzer.OutputDirectory(p, ""), manual: true}
		if e.enqueue(j) {
			n++
			e.message("手动排队分析：" + p)
		}
	}
	if n > 0 {
		e.event(Event{Kind: "status", Message: fmt.Sprintf("已排队 %d 个手动分析任务", n)})
	}
	return n
}
func (e *Engine) poll() {
	defer e.wg.Done()
	ticker := time.NewTicker(2 * time.Second)
	defer ticker.Stop()
	for {
		if e.ctx.Err() != nil {
			return
		}
		e.scan()
		e.checkRetries()
		cfg := e.store.Config()
		if cfg.CleanEnabled && (e.lastClean.IsZero() || time.Since(e.lastClean) >= 24*time.Hour) {
			e.lastClean = time.Now()
			e.Clean(true, nil)
		}
		select {
		case <-e.ctx.Done():
			return
		case <-ticker.C:
		case <-e.scanWake:
		}
	}
}
func walkWatch(ctx context.Context, root string, fn func(string, os.FileInfo)) {
	filepath.Walk(root, func(p string, fi os.FileInfo, err error) error {
		if ctx.Err() != nil {
			return ctx.Err()
		}
		if err != nil || fi == nil {
			return nil
		}
		if fi.IsDir() {
			if strings.EqualFold(filepath.Dir(p), root) && strings.EqualFold(fi.Name(), "Temp") {
				return filepath.SkipDir
			}
			return nil
		}
		fn(p, fi)
		return nil
	})
}
func (e *Engine) scan() {
	records := e.store.Records()
	for _, root := range e.store.Config().WatchDirs {
		root, _ = filepath.Abs(root)
		walkWatch(e.ctx, root, func(p string, fi os.FileInfo) {
			if !IsTarget(fi.Name()) || fi.Size() < 1024 || !creationTime(fi).After(e.started) {
				return
			}
			k := keyFor(p)
			if _, ok := records[k]; ok {
				return
			}
			e.mu.Lock()
			_, retrying := e.retries[k]
			e.mu.Unlock()
			if retrying {
				return
			}
			if e.enqueue(job{path: p, key: k, output: analyzer.OutputDirectory(p, "")}) {
				e.message("发现新文件，排队分析：" + p)
			}
		})
	}
}
func (e *Engine) checkRetries() {
	e.mu.Lock()
	var due []job
	for k, r := range e.retries {
		if !time.Now().Before(r.at) {
			due = append(due, r.job)
			delete(e.retries, k)
		}
	}
	e.mu.Unlock()
	for _, j := range due {
		if e.enqueue(j) {
			e.message("重试分析：" + j.path)
		}
	}
}
func (e *Engine) worker() {
	defer e.wg.Done()
	for {
		if e.ctx.Err() != nil {
			return
		}
		e.mu.Lock()
		var j job
		if len(e.jobs) > 0 {
			j = e.jobs[0]
			e.jobs = e.jobs[1:]
		}
		e.mu.Unlock()
		if j.path == "" {
			select {
			case <-e.ctx.Done():
				return
			case <-e.wake:
			}
			continue
		}
		e.execute(j)
	}
}

type eventWriter struct{ engine *Engine }

// routineNoise 是分析器的例行输出（逐文件明细、规则库统计、分类统计、清理统计），
// 只写 monitor.log；界面保持旧版监控器的任务级关键行：开始分析、解压完成汇总、
// 报告已生成、失败与告警。注意 formattedWriter 会先拼时间戳和 [INFO] 前缀，
// 因此这里用 Contains 匹配而不是 HasPrefix。
func routineNoise(msg string) bool {
	if strings.Contains(msg, "解压完成: ") && strings.Contains(msg, " -> ") {
		return true // 逐文件明文副本明细
	}
	for _, noise := range []string{"规则库加载完成", "命中规则 ", "已清理本次生成的"} {
		if strings.Contains(msg, noise) {
			return true
		}
	}
	return false
}

func (w eventWriter) Write(p []byte) (int, error) {
	msg := strings.TrimSpace(string(p))
	if routineNoise(msg) {
		return len(p), nil
	}
	w.engine.event(Event{Kind: "log", Message: msg})
	return len(p), nil
}
func (e *Engine) execute(j job) {
	e.opMu.Lock()
	defer e.opMu.Unlock()
	defer func() {
		e.mu.Lock()
		delete(e.queued, j.key)
		e.mu.Unlock()
		if p := recover(); p != nil {
			e.message(fmt.Sprintf("分析任务异常：%s | %v", j.path, p))
			e.event(Event{Kind: "status", Message: "分析任务异常，已跳过"})
		}
	}()
	ctx, cancel := context.WithTimeout(e.ctx, e.timeout)
	defer cancel()
	logger := newLogger(io.MultiWriter(e.store.writer, eventWriter{e}))
	e.message("开始分析：" + j.path)
	result, err := e.analyze(ctx, analyzer.Options{Target: j.path, MaxPerRule: 500, Logger: logger, OnProgress: func(msg string) { e.event(Event{Kind: "status", Message: msg}) }})
	if e.ctx.Err() != nil {
		return
	}
	rec := e.store.Records()[j.key]
	rec.Time = timestamp()
	if fi, statErr := os.Stat(j.path); statErr == nil {
		rec.Size = fi.Size()
		if fi.IsDir() {
			// 目录输入的日志就是源数据，失败时也保留这个识别信息，供清理保护。
			rec.OutputDir = j.path
		}
	}
	switch {
	case errors.Is(err, analyzer.ErrIncompleteArchive):
		rec.Status = "incomplete"
		e.message("解包失败：压缩包不完整或已损坏，已跳过：" + j.path)
		e.event(Event{Kind: "alert", Path: j.path, Message: "解包失败：压缩包不完整或已损坏（可能传输中断），已跳过处理"})
	case err != nil:
		rec.Fails++
		rec.Status = ""
		if rec.Fails <= 3 {
			e.mu.Lock()
			e.retries[j.key] = retry{job: j, at: time.Now().Add(time.Minute)}
			e.mu.Unlock()
			e.message(fmt.Sprintf("分析失败（第 %d 次，60 秒后重试）：%s | %v", rec.Fails, j.path, err))
		} else {
			rec.Status = "failed"
			e.message("分析失败超过 3 次，已放弃：" + j.path)
		}
	default:
		rec.Status = "ok"
		rec.Fails = 0
		rec.OutputDir = result.OutputDir
		e.event(Event{Kind: "done", Path: j.path, Result: result})
		e.event(Event{Kind: "status", Message: "空闲，等待新文件…"})
	}
	if err := e.store.Record(j.key, rec); err != nil {
		e.message("保存处理记录失败：" + err.Error())
	}
}

type Recent struct {
	Time          float64
	Path, Archive string
}

func (e *Engine) Recent() []Recent {
	var items []Recent
	for key, rec := range e.store.Records() {
		if rec.Status != "ok" {
			continue
		}
		out := rec.OutputDir
		if out == "" {
			out = analyzer.OutputDirectory(key, "")
		}
		if fi, err := os.Stat(out); err == nil && fi.IsDir() {
			items = append(items, Recent{Time: rec.Time, Path: out, Archive: filepath.Base(key)})
		}
	}
	sort.Slice(items, func(i, j int) bool { return items[i].Time > items[j].Time })
	seen := map[string]bool{}
	var unique []Recent
	for _, item := range items {
		k := keyFor(item.Path)
		if !seen[k] {
			seen[k] = true
			unique = append(unique, item)
		}
	}
	n := e.store.Config().RecentCount
	if n < 1 {
		n = 5
	}
	if n > 20 {
		n = 20
	}
	if len(unique) > n {
		unique = unique[:n]
	}
	return unique
}

func isWithin(parent, child string) bool {
	p, c := keyFor(parent), keyFor(child)
	rel, err := filepath.Rel(p, c)
	return err == nil && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator))
}
func (e *Engine) protected(path string) bool {
	e.mu.Lock()
	defer e.mu.Unlock()
	return e.protectedLocked(path)
}
func (e *Engine) protectedLocked(path string) bool {
	for _, j := range e.queued {
		if isWithin(path, j.output) || isWithin(j.output, path) || isWithin(path, j.path) {
			return true
		}
	}
	for _, r := range e.retries {
		if isWithin(path, r.job.output) || isWithin(r.job.output, path) || isWithin(path, r.job.path) {
			return true
		}
	}
	return false
}

// 目录分析把 report 写回输入目录；不能把其中的原始日志当成可删除的解压副本。
// 同时保护它的父目录，避免父目录过期时连带删除源数据。
func (e *Engine) sourceDirectory(path string) bool {
	for input, rec := range e.store.Records() {
		if rec.OutputDir != "" && keyFor(input) == keyFor(rec.OutputDir) && isWithin(path, input) {
			return true
		}
	}
	return false
}

// FindOldOutputs 沿用旧版识别规则；只返回监控根目录内部的输出目录，跳过 Temp 和链接。
func FindOldOutputs(ctx context.Context, roots []string, days int) ([]string, error) {
	if days < 1 {
		days = 3
	}
	cutoff := time.Now().Add(-time.Duration(days) * 24 * time.Hour)
	var out []string
	for _, root := range roots {
		if strings.TrimSpace(root) == "" {
			continue
		}
		root, _ = filepath.Abs(root)
		err := filepath.Walk(root, func(p string, fi os.FileInfo, err error) error {
			if ctx.Err() != nil {
				return ctx.Err()
			}
			if err != nil || fi == nil {
				return nil
			}
			if !fi.IsDir() {
				return nil
			}
			if fi.Mode()&os.ModeSymlink != 0 {
				return filepath.SkipDir
			}
			if strings.EqualFold(p, root) {
				return nil
			}
			if strings.EqualFold(filepath.Dir(p), root) && strings.EqualFold(fi.Name(), "Temp") {
				return filepath.SkipDir
			}
			if !isWithin(root, p) || !fi.ModTime().Before(cutoff) {
				return nil
			}
			paired := false
			entries, _ := os.ReadDir(filepath.Dir(p))
			for _, entry := range entries {
				if !entry.IsDir() && IsTarget(entry.Name()) && strings.EqualFold(analyzer.OutputDirectory(filepath.Join(filepath.Dir(p), entry.Name()), ""), p) {
					paired = true
					break
				}
			}
			if !paired {
				_, err := os.Stat(filepath.Join(p, "report", "report.html"))
				paired = err == nil
			}
			if paired {
				out = append(out, p)
				return filepath.SkipDir
			}
			return nil
		})
		if err != nil && !os.IsNotExist(err) {
			return nil, err
		}
	}
	return out, nil
}

// Clean 的确认回调由界面转发到 UI 线程；操作锁确保删除不会和分析重叠。
func (e *Engine) Clean(auto bool, confirm func([]string) bool) bool {
	e.cleanMu.Lock()
	if e.cleaning || e.ctx.Err() != nil {
		e.cleanMu.Unlock()
		return false
	}
	e.cleaning = true
	e.wg.Add(1)
	e.cleanMu.Unlock()
	go func() {
		defer e.wg.Done()
		defer func() { e.cleanMu.Lock(); e.cleaning = false; e.cleanMu.Unlock() }()
		cfg := e.store.Config()
		marker := ""
		if auto {
			marker = "auto"
		}
		targets, err := FindOldOutputs(e.ctx, cfg.WatchDirs, cfg.CleanDays)
		if err != nil {
			e.message("清理扫描失败：" + err.Error())
			return
		}
		filtered := targets[:0]
		for _, p := range targets {
			if !e.protected(p) && !e.sourceDirectory(p) {
				filtered = append(filtered, p)
			}
		}
		targets = filtered
		if len(targets) == 0 {
			e.event(Event{Kind: "clean_done", Path: marker, Message: "没有发现需要清理的过期解压目录"})
			return
		}
		if !auto && (confirm == nil || !confirm(targets)) {
			return
		}
		e.opMu.Lock()
		defer e.opMu.Unlock()
		n := 0
		for _, p := range targets {
			if e.ctx.Err() != nil {
				return
			}
			valid := false
			for _, root := range cfg.WatchDirs {
				if isWithin(root, p) && keyFor(root) != keyFor(p) {
					valid = true
					break
				}
			}
			if !valid || e.sourceDirectory(p) {
				continue
			}
			// 同一锁下检查队列并声明删除路径；删除期间拒绝新入队，封住检查后的竞态。
			e.mu.Lock()
			if e.protectedLocked(p) {
				e.mu.Unlock()
				continue
			}
			e.deleting = p
			e.mu.Unlock()
			if err := os.RemoveAll(p); err != nil {
				e.message("清理失败：" + p + " | " + err.Error())
			} else {
				n++
				e.message("已清理过期解压目录：" + p)
			}
			e.mu.Lock()
			e.deleting = ""
			e.mu.Unlock()
		}
		e.event(Event{Kind: "clean_done", Path: marker, Message: fmt.Sprintf("清理完成：删除 %d 个过期解压目录，源压缩包已保留", n)})
	}()
	return true
}
