package monitor

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync/atomic"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

const stableDuration = 6 * time.Second // 临时包保留较长的稳定窗口。
const reconcileInterval = 60 * time.Second
const fallbackInterval = 10 * time.Second

func stabilityDeadline(path string, now time.Time) time.Time {
	if strings.HasSuffix(strings.ToLower(path), ".temp") {
		return now.Add(stableDuration)
	}
	return now.Add(2 * time.Second)
}

// 去重只使用路径、大小和修改时间，不读取整个包，也不使用创建时间。
type fileSignature struct{ Size, Modified int64 }

func signatureOf(fi os.FileInfo) fileSignature {
	return fileSignature{fi.Size(), fi.ModTime().UnixNano()}
}

type observation struct {
	signature        fileSignature
	checkAt          time.Time
	handled, present bool
}
type pendingFile struct {
	job     job
	checkAt time.Time
}

// watchRoot 的状态只在 scanMu 下修改。原生读取线程只向 notices 发送消息，
// 核对线程只发送不可变结果；较慢的遍历不持锁，也不阻塞其它根的稳定检查。
type watchRoot struct {
	path                                 string
	ctx                                  context.Context
	cancel                               context.CancelFunc
	ready, scanning, dirty, initOverflow bool
	initialized                          atomic.Bool
	resumePending                        bool
	state, mode, lastError               string
	listener                             *directoryListener
	lastScan, lastListen                 time.Time
	blocked                              map[string]string
	touched                              map[string]watchNotice
	scopes                               map[string]string
}

type WatchFolderStatus struct {
	Path  string `json:"path"`
	State string `json:"state"`
	Mode  string `json:"mode"`
	Error string `json:"error"`
}
type MonitorStatus struct {
	Enabled bool                `json:"enabled"`
	Folders []WatchFolderStatus `json:"folders"`
}
type watchNotice struct {
	root       *watchRoot
	path       string
	action     uint32
	overflow   bool
	duringInit bool
	err        error
}
type watchScan struct {
	root           *watchRoot
	scope          string
	initial, force bool
	files          map[string]os.FileInfo
	blocked        map[string]string
	err            error
}

// MonitorStatus 的复制不依赖桥接任务锁；调用者应在获取任务锁之前读取，避免反向锁序。
func (e *Engine) MonitorStatus() MonitorStatus {
	e.scanMu.Lock()
	defer e.scanMu.Unlock()
	return e.monitorStatusLocked()
}
func (e *Engine) monitorStatusLocked() MonitorStatus {
	e.mu.Lock()
	enabled := !e.paused
	e.mu.Unlock()
	status := MonitorStatus{Enabled: enabled, Folders: []WatchFolderStatus{}}
	for _, root := range e.roots {
		status.Folders = append(status.Folders, WatchFolderStatus{root.path, root.state, root.mode, root.lastError})
	}
	sort.Slice(status.Folders, func(i, j int) bool { return keyFor(status.Folders[i].Path) < keyFor(status.Folders[j].Path) })
	return status
}
func (e *Engine) publishMonitor() {
	next := e.monitorStatusLocked()
	same := e.monitorPublished && next.Enabled == e.lastMonitor.Enabled && len(next.Folders) == len(e.lastMonitor.Folders)
	if same {
		for i := range next.Folders {
			if next.Folders[i] != e.lastMonitor.Folders[i] {
				same = false
				break
			}
		}
	}
	if same {
		return
	}
	if e.monitorPublished && next.Enabled != e.lastMonitor.Enabled {
		if next.Enabled {
			e.message("监控已启用。")
		} else {
			e.message("监控已暂停；已入队任务继续处理。")
		}
	}
	for _, previous := range e.lastMonitor.Folders {
		retained := false
		for _, folder := range next.Folders {
			retained = retained || keyFor(previous.Path) == keyFor(folder.Path)
		}
		if !retained {
			e.message("已停止监控：" + previous.Path + "；文件保留。")
		}
	}
	for _, folder := range next.Folders {
		var previous *WatchFolderStatus
		for i := range e.lastMonitor.Folders {
			if keyFor(e.lastMonitor.Folders[i].Path) == keyFor(folder.Path) {
				previous = &e.lastMonitor.Folders[i]
				break
			}
		}
		if folder.State == "unavailable" || folder.State == "partial" {
			if previous == nil || previous.Error != folder.Error || previous.State != folder.State {
				e.message(folder.Error)
			}
		} else if folder.State == "ready" && (previous == nil || previous.State != "ready" || previous.Mode != folder.Mode) {
			message := "监控已就绪：" + folder.Path
			if folder.Mode == "polling" {
				message += "（兼容轮询）"
			}
			e.message(message)
		}
	}
	e.lastMonitor, e.monitorPublished = next, true
	e.event(Event{Kind: "monitor_status", Monitor: &next})
}

func (e *Engine) RefreshWatchFolders() {
	e.scanMu.Lock()
	defer e.scanMu.Unlock()
	e.refreshRoots()
	e.publishMonitor()
	e.signal(e.notifyWake)
}
func (e *Engine) refreshRoots() {
	if e.watchStopping || e.ctx.Err() != nil {
		return
	}
	keep := map[string]bool{}
	for _, path := range e.store.Config().WatchDirs {
		if strings.TrimSpace(path) == "" {
			continue
		}
		path, err := filepath.Abs(path)
		if err != nil {
			continue
		}
		key := keyFor(path)
		keep[key] = true
		if _, exists := e.roots[key]; !exists {
			ctx, cancel := context.WithCancel(e.ctx)
			root := &watchRoot{path: path, ctx: ctx, cancel: cancel, state: "initializing", mode: "polling", blocked: map[string]string{}, touched: map[string]watchNotice{}, scopes: map[string]string{}, dirty: true}
			e.roots[key] = root
			if e.watchAsync {
				e.tryListener(root)
				e.scheduleScan(root)
			} else {
				e.applyScan(e.readTree(root, root.path, true, false))
			}
		}
	}
	for key, root := range e.roots {
		if !keep[key] {
			root.cancel()
			if root.listener != nil {
				root.listener.Close()
			}
			delete(e.roots, key)
		}
	}
	for key := range e.observed {
		retained := false
		for _, root := range e.roots {
			if isWithin(root.path, key) {
				retained = true
				break
			}
		}
		if !retained {
			delete(e.observed, key)
			delete(e.candidates, key)
		}
	}
}
func (e *Engine) tryListener(root *watchRoot) {
	root.lastListen = e.now()
	listener, err := e.listen(root.path, func(notice watchNotice) bool {
		notice.root = root
		// 通知可能在初始化结果入队之后才到达控制线程，记录发现时的初始化状态，
		// 不能因清单恰好看到了同一签名就把这次新增/变化误判为启动前已有文件。
		notice.duringInit = !root.initialized.Load()
		select {
		case e.notices <- notice:
			e.signal(e.notifyWake)
			return true
		default:
			e.signal(e.notifyWake)
			return false
		}
	})
	// 读取线程可能早于字段赋值发送通知；容量不足还会被原生 listener 自己标记。
	if err != nil {
		root.mode = "polling"
		e.store.Logger.Printf("原生监听不可用，使用兼容轮询：%s；%v", root.path, err)
		return
	}
	root.listener, root.mode, root.dirty = listener, "events", true
}

func (e *Engine) readTree(root *watchRoot, scope string, initial, force bool) watchScan {
	result := watchScan{root: root, scope: scope, initial: initial, force: force, files: map[string]os.FileInfo{}, blocked: map[string]string{}}
	err := e.walk(scope, func(path string, fi os.FileInfo, err error) error {
		if root.ctx.Err() != nil {
			return root.ctx.Err()
		}
		if err != nil {
			if keyFor(path) == keyFor(root.path) {
				result.err = err
				return err
			}
			if !os.IsNotExist(err) {
				result.blocked[keyFor(path)] = err.Error()
			}
			return nil
		}
		if fi.Mode()&os.ModeSymlink != 0 {
			if keyFor(path) == keyFor(root.path) {
				result.err = fmt.Errorf("不能监控链接路径，请选择实际文件夹")
				return result.err
			}
			if fi.IsDir() {
				return filepath.SkipDir
			}
			return nil
		}
		if keyFor(path) == keyFor(root.path) && !fi.IsDir() {
			result.err = fmt.Errorf("路径已变为文件，请重新选择监控文件夹")
			return result.err
		}
		if fi.IsDir() {
			if strings.EqualFold(filepath.Dir(path), root.path) && strings.EqualFold(fi.Name(), "Temp") {
				return filepath.SkipDir
			}
			// 解压目录是本工具自己的产物，里面可能有大量内层压缩包
			// （appLog/…/BaiduKernel_xxx.log.tar.gz 之类）。扫描按扩展名识别日志包后，
			// 必须在这里挡住，否则这些内层包会被当成日志包重新分析（用户提报）。
			if keyFor(path) != keyFor(root.path) && (IsOutputDirectoryForScan(path) || e.IsClientArtifactPath(path)) {
				return filepath.SkipDir
			}
		} else if fi.Mode().IsRegular() && IsInputArchive(path) && !e.IsClientArtifactPath(path) && IsLogArchive(path) {
			result.files[path] = fi
		}
		return nil
	})
	if err != nil && result.err == nil && root.ctx.Err() == nil {
		result.blocked[keyFor(scope)] = err.Error()
	}
	return result
}
func underAny(path string, scopes map[string]string) bool {
	for scope := range scopes {
		if isWithin(scope, path) {
			return true
		}
	}
	return false
}
func (e *Engine) observe(path string, fi os.FileInfo, force bool) {
	key, sig := keyFor(path), signatureOf(fi)
	seen, exists := e.observed[key]
	if force && seen.handled && seen.present && seen.signature == sig {
		// 初始化延迟通知不能重放旧成功包；但本会话实际观察到签名变化仍按原规则处理。
		force = !successfulSignature(e.store.Records()[key], sig)
	}
	if !exists || seen.signature != sig || !seen.present || force && seen.handled {
		seen = observation{signature: sig, checkAt: stabilityDeadline(path, e.now())}
	}
	seen.present = true
	// 已入队的等待任务也利用通知更新截止时间，避免到旧截止时间才发现变化并再等一轮。
	e.mu.Lock()
	if item, ok := e.pending[key]; ok {
		if item.job.signature != sig {
			item.job.signature = sig
			item.checkAt = stabilityDeadline(path, e.now())
			e.pending[key] = item
			e.queued[key] = item.job
		}
		seen.handled = true // 等待任务已负责此签名，不再建立一份自动发现候选。
	}
	e.mu.Unlock()
	e.observed[key] = seen
	if seen.handled {
		delete(e.candidates, key)
	} else {
		e.candidates[key] = path
	}
}
func (e *Engine) applyScan(result watchScan) {
	root := result.root
	if root.ctx.Err() != nil || e.roots[keyFor(root.path)] != root {
		return
	}
	root.scanning = false
	if keyFor(result.scope) == keyFor(root.path) {
		root.lastScan = e.now()
	}
	if result.err != nil {
		root.state = "unavailable"
		root.lastError = "监控文件夹无法读取，请检查路径和权限：" + root.path + "；" + result.err.Error()
		return
	}
	if result.initial && root.listener != nil && root.listener.lost.Swap(false) {
		root.initOverflow = true
	}
	if result.initial && root.initOverflow {
		root.initOverflow = false
		root.dirty = true
		root.touched = map[string]watchNotice{}
		root.state = "initializing"
		root.lastError = "初始化通知过多，正在重新核对；期间的日志包可通过“分析已有日志包…”加入。"
		e.message(root.lastError)
		return
	}
	previousBlocked := root.blocked
	if keyFor(result.scope) == keyFor(root.path) {
		root.blocked = result.blocked
	} else {
		root.blocked = map[string]string{}
		for path, reason := range previousBlocked {
			if !isWithin(result.scope, path) {
				root.blocked[path] = reason
			}
		}
		for path, reason := range result.blocked {
			root.blocked[path] = reason
		}
	}
	seen := map[string]bool{}
	for path, fi := range result.files {
		key := keyFor(path)
		seen[key] = true
		_, exists := e.observed[key]
		if !exists && (result.initial || underAny(key, previousBlocked)) && !result.force {
			e.observed[key] = observation{signature: signatureOf(fi), handled: true, present: true}
		} else {
			e.observe(path, fi, result.force)
		}
	}
	for key, item := range e.observed {
		if isWithin(result.scope, key) && !seen[key] && !underAny(key, result.blocked) {
			item.present = false
			e.observed[key] = item
			delete(e.candidates, key)
		}
	}
	root.ready = true
	root.initialized.Store(true)
	if keyFor(result.scope) == keyFor(root.path) {
		root.resumePending = false
	}
	root.state = "ready"
	root.lastError = ""
	if len(root.blocked) > 0 {
		paths := []string{}
		for path := range root.blocked {
			paths = append(paths, path)
		}
		sort.Strings(paths)
		root.state = "partial"
		root.lastError = "部分监控路径无法读取，请检查权限：" + paths[0] + "；" + root.blocked[paths[0]]
	}
	if result.initial {
		pending := root.touched
		root.touched = map[string]watchNotice{}
		for _, notice := range pending {
			e.applyNotice(notice, true)
		}
	}
}
func (e *Engine) scheduleScan(root *watchRoot) {
	if root.scanning || e.watchStopping || root.ctx.Err() != nil {
		return
	}
	scope, force := root.path, false
	if !root.dirty && root.ready {
		for key, path := range root.scopes {
			scope = path
			force = true
			delete(root.scopes, key)
			break
		}
		if !force {
			return
		}
	} else {
		root.dirty = false
	}
	initial := !root.ready
	root.scanning = true
	e.wg.Add(1)
	go func() {
		defer e.wg.Done()
		result := e.readTree(root, scope, initial, force)
		select {
		case e.scanResults <- result:
			e.signal(e.notifyWake)
		case <-root.ctx.Done():
		}
	}()
}
func (e *Engine) allowed(root *watchRoot, path string) bool {
	if e.IsClientArtifactPath(path) {
		return false
	}
	rel, err := filepath.Rel(root.path, path)
	if err != nil || !filepath.IsLocal(rel) {
		return false
	}
	parts := strings.Split(rel, string(filepath.Separator))
	if len(parts) > 0 && strings.EqualFold(parts[0], "Temp") {
		return false
	}
	current := root.path
	for i := 0; i < len(parts)-1; i++ {
		current = filepath.Join(current, parts[i])
		if fi, err := os.Lstat(current); err == nil && fi.Mode()&os.ModeSymlink != 0 {
			return false
		}
	}
	return true
}

// insideOutputDirectory 判断路径是否位于本工具的解压目录内。解压过程会写出内层压缩包
// （appLog/…/BaiduKernel_xxx.log.tar.gz），扫描按包内目录识别日志包后，这些文件通知
// 也必须被挡住，否则刚解压出来的内层包会被当成日志包重新分析（用户提报）。
// 回退到监控根目录即停——根目录自己的名字可能就含 diag_，它不是解压产物。
func insideOutputDirectory(root, path string) bool {
	for directory := filepath.Dir(filepath.Clean(path)); ; {
		parent := filepath.Dir(directory)
		if parent == directory || keyFor(directory) == keyFor(root) {
			return false
		}
		if IsOutputDirectoryForScan(directory) {
			return true
		}
		directory = parent
	}
}

func (e *Engine) applyNotice(notice watchNotice, initial bool) {
	root := notice.root
	if e.roots[keyFor(root.path)] != root || root.ctx.Err() != nil {
		return
	}
	if notice.overflow {
		root.dirty = true
		if !root.ready {
			root.initOverflow = true
		}
		return
	}
	if notice.err != nil {
		e.store.Logger.Printf("监听中断，使用兼容轮询：%s；%v", root.path, notice.err)
		if root.listener != nil {
			root.listener.Close()
			root.listener = nil
		}
		root.mode = "polling"
		root.dirty = true
		return
	}
	if notice.action == 3 && !IsLogArchive(notice.path) {
		return
	}
	if !e.allowed(root, notice.path) {
		return
	}
	if underAny(keyFor(notice.path), root.blocked) {
		return
	}
	if !root.ready && !initial {
		if len(root.touched) >= 1024 {
			root.initOverflow = true
			root.dirty = true
		} else {
			previous := root.touched[keyFor(notice.path)]
			notice.duringInit = notice.duringInit || previous.duringInit
			if notice.action == 3 && (previous.action == 1 || previous.action == 5) {
				notice.action = previous.action
			}
			root.touched[keyFor(notice.path)] = notice
		}
		return
	}
	if notice.action == 2 || notice.action == 4 {
		for key, scope := range root.scopes {
			if isWithin(notice.path, scope) {
				delete(root.scopes, key)
			}
		}
		for key, item := range e.observed {
			if isWithin(notice.path, key) {
				item.present = false
				e.observed[key] = item
				delete(e.candidates, key)
			}
		}
		return
	}
	fi, err := os.Lstat(notice.path)
	if err != nil || fi.Mode()&os.ModeSymlink != 0 {
		return
	}
	if fi.IsDir() {
		if keyFor(notice.path) != keyFor(root.path) &&
			(IsOutputDirectoryForScan(notice.path) || insideOutputDirectory(root.path, notice.path)) {
			return // 输出内部的目录通知不能绕过最外层保护启动局部扫描。
		}
		if notice.action == 1 || notice.action == 5 {
			for key, scope := range root.scopes {
				if isWithin(scope, notice.path) {
					return
				}
				if isWithin(notice.path, scope) {
					delete(root.scopes, key)
				}
			}
			root.scopes[keyFor(notice.path)] = notice.path
		}
	} else if fi.Mode().IsRegular() && IsLogArchive(notice.path) && !insideOutputDirectory(notice.root.path, notice.path) {
		e.observe(notice.path, fi, initial || notice.duringInit)
	}
}

// 根目录尚未核对完或暂不可访问时，由维护/扫描结果唤醒，不反复调度过期截止时间。
func (e *Engine) candidateBlocked(key, path string) bool {
	for _, root := range e.roots {
		if isWithin(root.path, path) && (!root.ready || root.resumePending || root.state == "unavailable" || underAny(key, root.blocked)) {
			return true
		}
	}
	return false
}

// 候选和已入队等待共用 poll 的一个定时器；这里只查最近截止时间，不读取文件。
func (e *Engine) nextFileCheck() time.Time {
	e.scanMu.Lock()
	defer e.scanMu.Unlock()
	e.mu.Lock()
	defer e.mu.Unlock()
	var next time.Time
	include := func(at time.Time) {
		if next.IsZero() || at.Before(next) {
			next = at
		}
	}
	if !e.paused && !e.updatePreparing {
		for key, path := range e.candidates {
			if !e.candidateBlocked(key, path) {
				include(e.observed[key].checkAt)
			}
		}
	}
	for _, item := range e.pending {
		include(item.checkAt)
	}
	return next
}

func (e *Engine) checkCandidates() {
	e.mu.Lock()
	paused, preparing := e.paused, e.updatePreparing
	e.mu.Unlock()
	if paused || preparing || len(e.candidates) == 0 {
		return
	}
	var records map[string]Record
	for key, path := range e.candidates {
		item := e.observed[key]
		if e.now().Before(item.checkAt) || e.candidateBlocked(key, path) {
			continue
		}
		fi, err := os.Lstat(path)
		if os.IsNotExist(err) {
			item := e.observed[key]
			item.present = false
			e.observed[key] = item
			delete(e.candidates, key)
			continue
		}
		if err != nil {
			item.checkAt = e.now().Add(time.Second)
			e.observed[key] = item
			continue
		}
		if !fi.Mode().IsRegular() {
			delete(e.candidates, key)
			continue
		}
		sig := signatureOf(fi)
		if item.signature != sig {
			item = observation{signature: sig, checkAt: stabilityDeadline(path, e.now()), present: true}
		}
		if records == nil {
			records = e.store.Records()
		}
		if rec, ok := records[key]; ok && rec.Size == sig.Size && rec.Modified == sig.Modified {
			item.handled = true
		}
		if !item.handled && !e.now().Before(item.checkAt) {
			if e.readable(path) && e.enqueue(job{path: path, key: key, output: analyzer.OutputDirectory(path, ""), signature: sig}) {
				item.handled = true
				e.store.Logger.Print("日志包稳定，已入队：" + path)
			} else {
				// 共享写入冲突或暂时不能入队时延后重试，避免过期定时器忙循环。
				item.checkAt = e.now().Add(time.Second)
			}
		}
		e.observed[key] = item
		if item.handled {
			delete(e.candidates, key)
		}
	}
}

// scan 保留同步核对入口用于确定性的文件系统单元测试；正式运行使用后台作业。
func (e *Engine) scan() {
	e.scanMu.Lock()
	defer e.scanMu.Unlock()
	e.refreshRoots()
	e.mu.Lock()
	paused := e.paused
	e.mu.Unlock()
	if paused {
		return
	}
	for _, root := range e.roots {
		e.applyScan(e.readTree(root, root.path, !root.ready, false))
	}
	e.checkCandidates()
	e.publishMonitor()
}
func (e *Engine) watchTick(force bool) {
	e.scanMu.Lock()
	defer e.scanMu.Unlock()
	if e.watchStopping || e.ctx.Err() != nil {
		return
	}
	// 合并同一轮重复文件通知，目录移入只核对局部树，不把每次写入变成全量扫描。
	notices := map[*watchRoot]map[string]watchNotice{}
DrainNotices:
	for {
		select {
		case notice := <-e.notices:
			if notice.err != nil || notice.overflow {
				e.applyNotice(notice, false)
			} else {
				if notices[notice.root] == nil {
					notices[notice.root] = map[string]watchNotice{}
				}
				previous := notices[notice.root][keyFor(notice.path)]
				notice.duringInit = notice.duringInit || previous.duringInit
				if notice.action == 3 && (previous.action == 1 || previous.action == 5) {
					notice.action = previous.action
				}
				notices[notice.root][keyFor(notice.path)] = notice
			}
		default:
			break DrainNotices
		}
	}
	for _, paths := range notices {
		for _, notice := range paths {
			e.applyNotice(notice, false)
		}
	}
DrainScans:
	for {
		select {
		case result := <-e.scanResults:
			e.applyScan(result)
		default:
			break DrainScans
		}
	}
	for _, root := range e.roots {
		if root.listener != nil && root.listener.failure.Load() != nil {
			e.applyNotice(watchNotice{root: root, err: root.listener.failure.Load().err}, false)
		}
		if root.listener != nil && root.listener.lost.Swap(false) {
			e.applyNotice(watchNotice{root: root, overflow: true}, false)
		}
		if root.listener == nil && e.now().Sub(root.lastListen) >= reconcileInterval {
			e.tryListener(root)
		}
		interval := reconcileInterval
		if root.mode == "polling" {
			interval = fallbackInterval
		}
		if force || !root.scanning && (root.lastScan.IsZero() || e.now().Sub(root.lastScan) >= interval) {
			root.dirty = true
		}
		e.scheduleScan(root)
	}
	e.checkCandidates()
	e.publishMonitor()
}

// 已入队文件再次变化后仍属于同一任务。暂停或移除监控文件夹不取消它，
// pending 与 queued 共用保护；最终包稳定 2 秒、临时包稳定 6 秒且无写入占用才交给 worker。
func (e *Engine) deferFile(j job, signature fileSignature) {
	j.signature, j.attempt = signature, 0
	e.mu.Lock()
	e.pending[j.key] = pendingFile{job: j, checkAt: stabilityDeadline(j.path, e.now())}
	e.queued[j.key] = j
	e.mu.Unlock()
	e.signal(e.notifyWake)
	e.event(j.taskEvent("deferred", "等待文件写入"))
	e.taskMessage(j, filepath.Base(j.path)+"：等待文件写入完成。")
}
func (e *Engine) checkPending() {
	e.mu.Lock()
	var pending []pendingFile
	for _, item := range e.pending {
		if !e.now().Before(item.checkAt) {
			pending = append(pending, item)
		}
	}
	e.mu.Unlock()
	for _, item := range pending {
		j := item.job
		fi, err := os.Stat(j.path)
		if err != nil && !os.IsNotExist(err) {
			// 临时权限/共享锁问题继续等待，不把仍在写入的任务误判为消失。
			e.mu.Lock()
			if IsClientZip(j.path) && e.clientControls[j.id] == nil {
				e.mu.Unlock()
				continue
			}
			item.checkAt = e.now().Add(time.Second)
			e.pending[j.key] = item
			e.mu.Unlock()
			continue
		}
		if err != nil || fi.IsDir() {
			e.mu.Lock()
			if IsClientZip(j.path) && e.clientControls[j.id] == nil {
				e.mu.Unlock()
				continue
			}
			delete(e.pending, j.key)
			delete(e.queued, j.key)
			if control := e.clientControls[j.id]; control != nil {
				control.cancel()
				close(control.done)
				delete(e.clientControls, j.id)
			}
			e.mu.Unlock()
			e.failTask(j, "源日志包不存在或已变为文件夹，请重新选择输入")
			continue
		}
		if signatureOf(fi) != j.signature {
			j.signature = signatureOf(fi)
			e.mu.Lock()
			if IsClientZip(j.path) && e.clientControls[j.id] == nil {
				e.mu.Unlock()
				continue
			}
			e.pending[j.key] = pendingFile{job: j, checkAt: stabilityDeadline(j.path, e.now())}
			e.queued[j.key] = j
			e.mu.Unlock()
			continue
		}
		if !e.readable(j.path) {
			e.mu.Lock()
			if IsClientZip(j.path) && e.clientControls[j.id] == nil {
				e.mu.Unlock()
				continue
			}
			item.checkAt = e.now().Add(time.Second)
			e.pending[j.key] = item
			e.mu.Unlock()
			continue
		}
		e.mu.Lock()
		if IsClientZip(j.path) && e.clientControls[j.id] == nil {
			e.mu.Unlock()
			continue
		}
		delete(e.pending, j.key)
		e.queued[j.key] = j
		e.jobs = append(e.jobs, j)
		e.event(j.taskEvent("queued", ""))
		e.mu.Unlock()
		e.signal(e.wake)
	}
}
