package monitor

import (
	"archive/tar"
	"compress/gzip"
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

// Event 传递任务阶段、日志和结果；clean_done 的 Paths 保持目录语义，client_artifacts_removed 另发实际删除路径。
// 接收方必须在 UI 线程处理窗口及托盘操作。
type Event struct {
	Kind, Message, Path string
	Paths               []string
	ClientType          string
	ProcessingKind      string
	TaskID              string
	Result              analyzer.Result
	Elapsed             time.Duration
	Attempt             int
	Started             time.Time
	ExtractedAt         time.Time
	Monitor             *MonitorStatus
	SuppressAutoOpen    bool
	Output              string
	WaitingRetry        bool
	Archive             *ArchiveProgress
}
type job struct {
	path, key, output string
	clientType        string
	id                string
	manual            bool
	stableWait        bool
	signature         fileSignature
	directory         bool
	attempt           int
	elapsed           time.Duration
	runs              int
	extractedAt       time.Time
	suppressAutoOpen  bool // 仅多包扫描批次使用；不改变用户配置，随稳定等待和重试传递。
}

// taskEvent 一并携带本次任务的累计处理时间和实际处理次数，避免失败/写入等待漏计。
// 重试预算 attempt 与处理次数 runs 分开：文件变化可重置预算，已经花费的时间仍保留。
func (j job) taskEvent(kind, message string) Event {
	kindOfWork := ""
	if !j.directory && IsClientZip(j.path) {
		kindOfWork = "client_extract"
	}
	return Event{ProcessingKind: kindOfWork, ClientType: j.clientType, Kind: kind, Message: message, Path: j.path, Output: j.output, TaskID: j.id, Elapsed: j.elapsed, Attempt: j.runs, ExtractedAt: j.extractedAt, SuppressAutoOpen: j.suppressAutoOpen}
}

type retry struct {
	job job
	at  time.Time
}

// Engine 只有一个分析 worker；扫描与 UI 始终可响应。opMu 把删除和分析互斥，
// queued 中的输出路径也受保护，防止清理删除尚未开始的任务输入或输出。
type Engine struct {
	cleanupPreviews           map[string]map[string]cleanupIdentity
	store                     *Store
	emit                      func(Event)
	ctx                       context.Context
	cancel                    context.CancelFunc
	started                   time.Time
	paused                    bool
	updatePreparing           bool
	sequence                  uint64
	mu                        sync.Mutex
	queued                    map[string]job
	retries                   map[string]retry
	jobs                      []job
	deleting                  string
	archivePaths              []string           // 复制期间同时保护原包与目标，禁止新的父子路径任务进入。
	archiveCancel             context.CancelFunc // 与 cleanMu 共用退出注册锁，取消后等待工作结束。
	wake, scanWake            chan struct{}
	wg                        sync.WaitGroup
	opMu                      sync.Mutex
	scanMu                    sync.Mutex
	roots                     map[string]*watchRoot
	candidates                map[string]string
	notices                   chan watchNotice
	scanResults               chan watchScan
	notifyWake                chan struct{}
	watchAsync, watchStopping bool
	lastMonitor               MonitorStatus
	monitorPublished          bool
	listen                    func(string, func(watchNotice) bool) (*directoryListener, error)
	walk                      func(string, filepath.WalkFunc) error
	observed                  map[string]observation
	pending                   map[string]pendingFile
	sourceDirs                map[string]string
	now                       func() time.Time
	readable                  func(string) bool
	cleanMu                   sync.Mutex
	cleaning                  bool
	clientControls            map[string]*clientControl
	clientRoots               map[string]bool
	lastClean                 time.Time
	analyze                   func(context.Context, analyzer.Options) (analyzer.Result, error)
	timeout                   time.Duration
	reportFolderLink          bool
}

func NewEngine(s *Store, emit func(Event)) *Engine {
	ctx, cancel := context.WithCancel(context.Background())
	e := &Engine{store: s, emit: emit, ctx: ctx, cancel: cancel, started: time.Now(), queued: map[string]job{}, retries: map[string]retry{}, roots: map[string]*watchRoot{}, observed: map[string]observation{}, pending: map[string]pendingFile{}, sourceDirs: map[string]string{}, now: time.Now, readable: fileReadable, wake: make(chan struct{}, 1), scanWake: make(chan struct{}, 1), analyze: analyzer.Analyze, timeout: 30 * time.Minute}
	e.clientControls = map[string]*clientControl{}
	e.clientRoots = map[string]bool{}
	e.candidates = map[string]string{}
	e.notices = make(chan watchNotice, 1024)
	e.scanResults = make(chan watchScan, 32)
	e.notifyWake = make(chan struct{}, 1)
	e.listen, e.walk = newDirectoryListener, filepath.Walk
	return e
}

// EnableReportFolderLink 由 WinUI 管道入口在启动队列前调用。旧窗口仍生成浏览器目录链接。
func (e *Engine) EnableReportFolderLink() { e.reportFolderLink = true }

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
	e.scanMu.Lock()
	e.watchAsync = true
	e.scanMu.Unlock()
	e.RefreshWatchFolders()
	e.wg.Add(2)
	go e.worker()
	go e.poll()
	e.store.Logger.Print("监控初始化：登记已有日志包，仅分析后续新增或变化的日志包")
}
func (e *Engine) Stop() {
	// 与 Clean 的注册共用锁，取消之后不会再有新的清理任务加入 WaitGroup。
	e.cleanMu.Lock()
	e.cancel()
	e.cleanMu.Unlock()
	e.scanMu.Lock()
	e.watchStopping = true
	for _, root := range e.roots {
		root.cancel()
		if root.listener != nil {
			root.listener.Close()
		}
	}
	e.scanMu.Unlock()
	e.signal(e.wake)
	e.signal(e.scanWake)
	e.signal(e.notifyWake)
	e.wg.Wait()
}
func (e *Engine) signal(ch chan struct{}) {
	select {
	case ch <- struct{}{}:
	default:
	}
}
func (e *Engine) ScanNow() { e.signal(e.scanWake) }

// SetMonitoring 只控制发现新文件，已经排队的任务及重试继续执行。
func (e *Engine) SetMonitoring(enabled bool) {
	e.mu.Lock()
	wasPaused := e.paused
	e.paused = !enabled
	e.mu.Unlock()
	e.scanMu.Lock()
	if enabled && wasPaused {
		for _, root := range e.roots {
			root.resumePending, root.dirty = true, true
		}
	}
	e.publishMonitor()
	e.scanMu.Unlock()
	e.signal(e.notifyWake)
	if enabled {
		e.ScanNow()
	}
}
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

// IsLogArchive 仅用于目录发现：文件名含 diag_，或包内顶层目录是 diag_ 时视为日志包。
// 只按扩展名匹配是不够的——监控目录里还躺着固件/补丁包（ugos-heif-fix.tar.gz）和解压
// 目录里的内层包（appLog/…/xxx.log.tar.gz），它们同样以 .tgz/.tar.gz 结尾。
// 文件名命中是快路径；不命中时只解压到首个 tar 头读顶层目录名，能认下被传输工具
// 改名成哈希的日志包（657cb8360cc8.tgz 里其实是 diag_X68004J…/）。
func IsLogArchive(path string) bool {
	name := filepath.Base(path)
	if IsClientZip(path) {
		return ClientZipType(path) != ""
	}
	if !IsArchive(name) {
		return false
	}
	if strings.Contains(strings.ToLower(name), "diag_") {
		return true
	}
	root, err := archiveRootDirectory(path)
	return err == nil && strings.Contains(strings.ToLower(root), "diag_")
}

// archiveRootDirectory 返回压缩包第一个条目的顶层目录名。下载中的 .temp 包可能还没有
// 完整包头，解析失败即按「不是日志包」处理，等写完再被扫描到。
func archiveRootDirectory(path string) (string, error) {
	file, err := os.Open(path)
	if err != nil {
		return "", err
	}
	defer file.Close()
	reader, err := gzip.NewReader(file)
	if err != nil {
		return "", err
	}
	defer reader.Close()
	header, err := tar.NewReader(reader).Next()
	if err != nil {
		return "", err
	}
	name := strings.TrimPrefix(header.Name, "./")
	if i := strings.IndexAny(name, `/\`); i >= 0 {
		name = name[:i]
	}
	return name, nil
}

// IsOutputDirectoryName 按用户选定的名称规则识别解压目录，不依赖源包、报告或处理记录。
// 这只是候选资格；删除前仍需核对实际类型、链接、活动任务和监控根目录保护。
// 源包被改名成哈希时解压目录同名而不含 diag_，用同目录下同名日志包确认归属。
func IsOutputDirectoryName(path string) bool {
	path = filepath.Clean(path)
	if strings.Contains(strings.ToLower(filepath.Base(path)), "diag_") {
		return true
	}
	entries, err := os.ReadDir(filepath.Dir(path))
	if err != nil {
		return false
	}
	for _, entry := range entries {
		if entry.IsDir() || !IsArchive(entry.Name()) {
			continue
		}
		source := filepath.Join(filepath.Dir(path), entry.Name())
		if strings.EqualFold(analyzer.OutputDirectory(source, ""), path) && IsLogArchive(source) {
			return true
		}
	}
	return false
}

// IsOutputDirectoryForScan 只决定是否跳过扫描子树，不授予删除或清理资格。
// 原包归档后，哈希目录中的报告仍可作为跳过依据；普通目录输入也可能有报告，
// 因此不能将这条证据混入 IsOutputDirectoryName 的手动删除资格。
func IsOutputDirectoryForScan(path string) bool {
	if clientOutputForScan(path) {
		return true
	}
	if IsOutputDirectoryName(path) {
		return true
	}
	report := filepath.Join(path, "report", "report.html")
	fi, err := os.Lstat(report)
	return err == nil && fi.Mode().IsRegular() && checkPathWithoutLinks(report) == nil
}

func (e *Engine) enqueue(j job) bool {
	if !j.directory && IsClientZip(j.path) {
		j.clientType = ClientZipType(j.path)
	}
	e.mu.Lock()
	defer e.mu.Unlock()
	return e.enqueueLocked(j)
}

// enqueueLocked 统一新任务与已有重试的准入。准备更新只阻止新任务，已有任务仍可完成。
func (e *Engine) enqueueLocked(j job) bool {
	if e.ctx.Err() != nil || e.updatePreparing && j.id == "" {
		return false
	}
	if _, ok := e.queued[j.key]; ok {
		return false
	}
	if e.deleting != "" && (isWithin(e.deleting, j.path) || isWithin(e.deleting, j.output) || isWithin(j.output, e.deleting)) {
		return false
	}
	for _, path := range e.archivePaths {
		if isWithin(path, j.path) || isWithin(j.path, path) || isWithin(path, j.output) || isWithin(j.output, path) {
			return false
		}
	}
	if _, rec, ok := e.store.ArchiveRecord(j.path); ok && !rec.Archive.Completed {
		return false
	}
	delete(e.retries, j.key)
	if j.id == "" {
		e.sequence++
		j.id = strconv.FormatInt(e.started.UnixNano(), 36) + "-" + strconv.FormatUint(e.sequence, 10)
	}
	if j.directory {
		// 目录输入先写入已有 output_dir 保护信息，避免分析期间退出后被当成解压副本清理。
		// 不写成功状态或任务历史；保护记录不能保存时不开始可能产生报告的分析。
		rec := e.store.Records()[j.key]
		rec.OutputDir = j.path
		if err := e.store.Record(j.key, rec); err != nil {
			e.message("无法保存日志文件夹保护信息，请检查用户数据文件夹权限后重试：" + err.Error())
			return false
		}
		e.sourceDirs[j.key] = j.path
	}
	if !j.directory && IsClientZip(j.path) {
		j.output = clientOutput(j.path)
		ctx, cancel := context.WithCancel(e.ctx)
		e.clientControls[j.id] = &clientControl{ctx: ctx, cancel: cancel, done: make(chan struct{})}
	}
	waitStable := j.stableWait
	j.stableWait = false
	e.queued[j.key] = j
	if waitStable {
		e.pending[j.key] = pendingFile{job: j, checkAt: stabilityDeadline(j.path, e.now())}
		e.event(j.taskEvent("deferred", "等待文件写入"))
		e.signal(e.notifyWake)
		return true
	}
	e.jobs = append(e.jobs, j)
	// 先通知排队，再唤醒 worker；前端不会先收到开始事件而漏建任务。
	e.event(j.taskEvent("queued", ""))
	e.signal(e.wake)
	return true
}

// EnqueueManual 接收拖入、文件选择、Shell 及“重新分析/重试”的明确手动意图，允许重做成功包，仍去重活动任务。
func (e *Engine) EnqueueManual(paths []string) int { return e.EnqueueInputs(paths, true, false) }

// EnqueueNewInputs 保留仅接收未成功输入的协议语义，不用于明确手动拖入或选择。
func (e *Engine) EnqueueNewInputs(paths []string) int { return e.EnqueueInputs(paths, false, false) }

// EnqueueInputs 允许云端批次逐包提交且保留批次完成策略；new 模式同时去重监控已接收或已完成的同一文件。
func (e *Engine) EnqueueInputs(paths []string, reanalyze, suppressAutoOpen bool, platform ...string) int {
	n := 0
	for _, p := range paths {
		p, err := filepath.Abs(p)
		if err != nil {
			continue
		}
		fi, err := os.Stat(p)
		if err != nil || (!fi.IsDir() && !IsInputArchive(p)) {
			continue
		}
		j := job{path: p, key: keyFor(p), output: analyzer.OutputDirectory(p, ""), manual: true, signature: signatureOf(fi), directory: fi.IsDir(), suppressAutoOpen: suppressAutoOpen}
		if !fi.IsDir() && IsClientZip(p) {
			j.clientType = ClientZipType(p)
			if j.clientType == "" && len(platform) > 0 {
				switch platform[0] {
				case "Windows", "macOS", "Linux", "PC":
					j.clientType = platform[0]
				}
			}
			j.output = clientOutput(p)
		}
		if rec, ok := e.store.Records()[j.key]; ok {
			if rec.Archive != nil && rec.OutputDir != "" {
				j.output = rec.OutputDir
			}
			if !fi.IsDir() && IsClientZip(p) && j.clientType == "" && rec.Client != nil && rec.Client.SourceInfo != nil {
				if info, err := clientFileInfo(p); err == nil && *info == *rec.Client.SourceInfo {
					switch rec.Client.Platform {
					case "Windows", "macOS", "Linux", "PC":
						j.clientType = rec.Client.Platform
					}
				}
			}
		}
		e.mu.Lock()
		skip := false
		if !reanalyze {
			records := e.store.Records()
			if j.directory {
				// 目录自身的 mtime 会随报告生成而改变，只根据已有成功归属去重。
				for source, rec := range records {
					if rec.Status == "ok" && keyFor(RecordOutput(source, rec)) == j.key {
						skip = true
						break
					}
				}
			} else {
				skip = e.skipScanned(j, records)
			}
		}
		accepted := !skip && e.enqueueLocked(j)
		e.mu.Unlock()
		if accepted {
			n++
			e.store.Logger.Print("手动排队分析：" + p)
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
	// 一个可重置定时器同时服务全部文件；空闲时停止，不产生候选检查唤醒。
	timer := time.NewTimer(time.Hour)
	timer.Stop()
	defer timer.Stop()
	force := false
	for e.ctx.Err() == nil {
		e.watchTick(force)
		force = false
		e.checkPending()
		e.checkRetries()
		cfg := e.store.Config()
		e.mu.Lock()
		preparing := e.updatePreparing
		e.mu.Unlock()
		if !preparing && cfg.CleanEnabled && (e.lastClean.IsZero() || time.Since(e.lastClean) >= 24*time.Hour) {
			if e.Clean(true, nil) {
				e.lastClean = time.Now()
			}
		}
		timer.Stop()
		var deadline <-chan time.Time
		if next := e.nextFileCheck(); !next.IsZero() {
			timer.Reset(next.Sub(e.now()))
			deadline = timer.C
		}
		select {
		case <-e.ctx.Done():
			return
		case <-ticker.C:
		case <-deadline:
		case <-e.notifyWake:
		case <-e.scanWake:
			force = true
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
func (e *Engine) checkRetries() {
	e.mu.Lock()
	var due []job
	for k, r := range e.retries {
		if !e.now().Before(r.at) {
			delete(e.retries, k)
			// 重试表到队列的交接在同一锁下完成，更新空闲检查不能看到任务暂时消失。
			if e.enqueueLocked(r.job) {
				due = append(due, r.job)
			}
		}
	}
	e.mu.Unlock()
	for _, j := range due {
		e.taskMessage(j, "重试分析："+filepath.Base(j.path))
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
			if control := e.clientControls[j.id]; control != nil {
				control.started = true
			}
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

// taskMessage 为界面提供短摘要，文件日志额外保留完整输入路径，便于排查。
func (e *Engine) taskMessage(j job, msg string) {
	e.store.Logger.Printf("%s；来源：%s", msg, j.path)
	e.event(Event{Kind: "log", Message: msg, TaskID: j.id, Path: j.path})
}

// 输入消失等分析器之外的失败也走同一摘要入口，避免列表报错而运行日志没有原因。
func (e *Engine) failTask(j job, reason string) {
	e.taskMessage(j, filepath.Base(j.path)+"："+reason)
	e.event(j.taskEvent("failed", reason))
}
func (e *Engine) execute(j job) {
	if !j.directory && IsClientZip(j.path) {
		e.executeClient(j)
		return
	}
	e.opMu.Lock()
	defer e.opMu.Unlock()
	keepQueued := false
	var processingStarted time.Time
	finishTiming := func() {
		if !processingStarted.IsZero() {
			j.elapsed += e.now().Sub(processingStarted)
			processingStarted = time.Time{}
		}
	}
	defer func() {
		e.mu.Lock()
		if current, exists := e.queued[j.key]; exists && current.id == j.id && !keepQueued {
			delete(e.queued, j.key)
		}
		e.mu.Unlock()
		if p := recover(); p != nil {
			finishTiming()
			e.taskMessage(j, fmt.Sprintf("%s：分析任务异常，请重试；%v", filepath.Base(j.path), p))
			e.event(j.taskEvent("skipped", "分析任务异常，已跳过，请查看运行日志"))
		}
	}()
	// 手动输入允许立即分析；排队期间发生变化或无法读取时，转为稳定等待。
	if !j.directory {
		fi, statErr := os.Stat(j.path)
		if statErr != nil {
			if !os.IsNotExist(statErr) {
				keepQueued = true
				e.deferFile(j, j.signature)
				return
			}
			e.failTask(j, "源日志包不存在或无法读取，请检查文件后重试")
			return
		}
		if j.signature == (fileSignature{}) {
			j.signature = signatureOf(fi)
		}
		if fi.IsDir() {
			e.failTask(j, "源日志包已被替换为文件夹，请重新选择输入")
			return
		}
		if signatureOf(fi) != j.signature || !e.readable(j.path) {
			keepQueued = true
			e.deferFile(j, signatureOf(fi))
			return
		}
	}
	ctx, cancel := context.WithTimeout(e.ctx, e.timeout)
	defer cancel()
	// 在改写输出之前持久化旧报告失效状态；崩溃或取消后不能把残留报告恢复为可用。
	var knownExtraction float64
	if err := e.store.UpdateRecords(func(records map[string]Record) {
		for source, rec := range records {
			if keyFor(RecordOutput(source, rec)) == keyFor(j.output) {
				knownExtraction = max(knownExtraction, rec.ExtractedAt)
				rec.Hidden, rec.ReportInfo = false, nil
				records[source] = rec
			}
		}
		rec := records[j.key]
		rec.Time, rec.Status, rec.OutputDir = timestamp(), "running", j.output
		rec.DeviceSerial = ""
		rec.Size, rec.Modified = j.signature.Size, j.signature.Modified
		if j.directory {
			rec.ExtractedAt = knownExtraction
		}
		records[j.key] = rec
	}); err != nil {
		e.failTask(j, "无法保存任务记录，已停止分析，请检查用户数据文件夹权限："+err.Error())
		return
	}
	if j.directory && knownExtraction > 0 {
		j.extractedAt = time.Unix(0, int64(knownExtraction*1e9))
	}
	logger := newLogger(e.store.writer)
	e.taskMessage(j, "开始分析："+filepath.Base(j.path))
	// 只在真正开始处理后计时；e.now 默认 time.Now，保留 Go 单调时钟。
	// 排队、稳定等待、60 秒重试间隔和处理记录写入均不加入分析耗时。
	processingStarted = e.now()
	j.runs++
	startedEvent := j.taskEvent("started", "")
	startedEvent.Started = processingStarted
	e.event(startedEvent)
	result, err := e.analyze(ctx, analyzer.Options{Target: j.path, OutputDir: j.output, MaxPerRule: 500, ReportFolderLink: e.reportFolderLink, Logger: logger, OnWarning: func(msg string) { e.event(j.taskEvent("log", filepath.Base(j.path)+"："+msg)) }, OnProgress: func(msg string) { e.event(j.taskEvent("status", msg)) }, OnExtracted: func(output string, at time.Time) error {
		j.extractedAt = at
		err := e.store.UpdateRecords(func(records map[string]Record) {
			rec := records[j.key]
			rec.OutputDir, rec.ExtractedAt = output, float64(at.UnixNano())/1e9
			records[j.key] = rec
		})
		if err == nil {
			e.event(j.taskEvent("extracted", ""))
		}
		return err
	}})
	finishTiming()
	if e.ctx.Err() != nil {
		e.event(j.taskEvent("interrupted", "分析已停止，恢复服务后可重试"))
		return
	}
	if !j.directory {
		fi, statErr := os.Stat(j.path)
		if os.IsNotExist(statErr) || statErr == nil && fi.IsDir() {
			e.failTask(j, "分析期间源日志包被删除或替换，请重新选择输入")
			return
		}
		if statErr != nil {
			keepQueued = true
			e.deferFile(j, j.signature)
			return
		}
		if signatureOf(fi) != j.signature {
			keepQueued = true
			e.deferFile(j, signatureOf(fi))
			return
		}
	}
	rec := e.store.Records()[j.key]
	rec.Time = timestamp()
	rec.Modified = j.signature.Modified
	if fi, statErr := os.Stat(j.path); statErr == nil {
		rec.Size = fi.Size()
		if fi.IsDir() {
			// 目录输入的日志就是源数据，失败时也保留这个识别信息，供清理保护。
			rec.OutputDir = j.path
		}
	}
	var terminal Event
	switch {
	case errors.Is(err, analyzer.ErrIncompleteArchive):
		rec.Status = "incomplete"
		e.taskMessage(j, filepath.Base(j.path)+"：日志包不完整或已损坏，请重新下载。")
		terminal = j.taskEvent("alert", "解压失败：日志包不完整或已损坏，请重新下载后再分析")
	case err != nil:
		rec.Fails = j.attempt + 1
		rec.Status = ""
		if rec.Fails <= 3 {
			e.mu.Lock()
			j.attempt++
			e.retries[j.key] = retry{job: j, at: e.now().Add(time.Minute)}
			e.mu.Unlock()
			e.taskMessage(j, fmt.Sprintf("%s：分析失败，60 秒后重试（第 %d 次）；%v", filepath.Base(j.path), rec.Fails, err))
			terminal = j.taskEvent("failed", "分析失败，60 秒后重试："+err.Error())
			terminal.WaitingRetry = true
		} else {
			rec.Status = "failed"
			e.taskMessage(j, filepath.Base(j.path)+"：重试后仍无法分析；"+err.Error())
			terminal = j.taskEvent("failed", "重试后仍无法分析，请查看运行日志："+err.Error())
		}
	default:
		rec.Status = "ok"
		rec.DeviceSerial = result.DeviceSerial
		rec.Fails = 0
		if result.OutputDir != "" {
			rec.OutputDir = result.OutputDir
		}
		if !result.ExtractedAt.IsZero() {
			rec.ExtractedAt = float64(result.ExtractedAt.UnixNano()) / 1e9
			j.extractedAt = result.ExtractedAt
		}
		if info, infoErr := ReadReportInfo(filepath.Join(rec.OutputDir, "report", "report.html")); infoErr == nil {
			rec.ReportInfo = &info
		}
	}
	if err := e.store.Record(j.key, rec); err != nil {
		e.message("保存处理记录失败：" + err.Error())
	}
	if terminal.Kind != "" {
		e.event(terminal)
	}
	// 界面收到完成事件后会立即读取最近结果，因此必须先更新处理记录。
	if err == nil {
		e.mu.Lock()
		if current, exists := e.queued[j.key]; exists && current.id == j.id {
			delete(e.queued, j.key)
		}
		e.mu.Unlock()
		done := j.taskEvent("done", "")
		done.Result = result
		summary := fmt.Sprintf("命中 %d 条记录", result.Issues)
		if result.Issues == 0 {
			summary = "未命中规则"
		}
		e.taskMessage(j, fmt.Sprintf("%s：已完成，%s，耗时 %.1f 秒。", filepath.Base(j.path), summary, j.elapsed.Seconds()))
		e.event(done)
	}
}

type Recent struct {
	Time          float64
	Path, Archive string
}

func (e *Engine) Recent() []Recent {
	var items []Recent
	for _, item := range e.History() {
		if item.Record.Status == "ok" && !item.Record.Hidden && item.OutputState == "available" {
			items = append(items, Recent{Time: item.SortTime(), Path: item.Output, Archive: filepath.Base(item.Source)})
		}
	}
	n := e.store.Config().RecentCount
	if n < 1 {
		n = 5
	}
	if n > 20 {
		n = 20
	}
	if len(items) > n {
		items = items[:n]
	}
	return items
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
	for root := range e.clientRoots {
		if isWithin(root, path) || isWithin(path, root) {
			return true
		}
	}
	for source, rec := range e.store.Records() {
		if rec.Client == nil || !rec.Client.Pending {
			continue
		}
		if rec.Client.Kind == "mobile" && pendingMobileDerived(source, path) {
			return true
		}
		paths := []string{source, rec.OutputDir, rec.Client.ResultArchive}
		for _, out := range rec.Client.PreviousOutputs {
			paths = append(paths, out.Path)
		}
		for _, p := range paths {
			if p != "" && (isWithin(path, p) || isWithin(p, path)) {
				return true
			}
		}
	}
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
	return e.sourceDirectoryProtected(path, false)
}

// 手动操作仅能解除名称符合规则的目标自身保护，父子目录中的其它输入仍然保留。
// 自动清理始终传 false，不能因目录名称而解除已登记的原始输入保护。
func (e *Engine) sourceDirectoryProtected(path string, manual bool) bool {
	protects := func(input string) bool {
		if manual && IsOutputDirectoryName(path) && keyFor(path) == keyFor(input) {
			return false
		}
		return isWithin(path, input) || isWithin(input, path)
	}
	e.mu.Lock()
	for _, input := range e.sourceDirs {
		if protects(input) {
			e.mu.Unlock()
			return true
		}
	}
	e.mu.Unlock()
	for input, rec := range e.store.Records() {
		if rec.OutputDir != "" && keyFor(input) == keyFor(rec.OutputDir) && protects(input) {
			return true
		}
	}
	return false
}

// 核心恢复只登记前端保留的目录输入保护，不恢复其队列或把任务写入处理记录。
func (e *Engine) ProtectSourceDirectory(path string) {
	e.mu.Lock()
	e.sourceDirs[keyFor(path)] = path
	e.mu.Unlock()
}

// FindOldOutputs 返回过期解压候选，兼容旧版源包/报告识别及无源包的 diag_ 目录。
func FindOldOutputs(ctx context.Context, roots []string, days int) ([]string, error) {
	return findOutputs(ctx, roots, days, false)
}

// findOutputs 共用解压结果识别规则；全部清理只省略年龄限制，路径和来源保护仍由引擎检查。
func findOutputs(ctx context.Context, roots []string, days int, all bool) ([]string, error) {
	if days < 1 {
		days = 3
	}
	cutoff := time.Now().Add(-time.Duration(days) * 24 * time.Hour)
	var out []string
	seen := map[string]bool{}
	for _, root := range roots {
		if strings.TrimSpace(root) == "" {
			continue
		}
		root, _ = filepath.Abs(root)
		// 重叠范围只遍历外层根，防止内层根再次进入已跳过的解压候选。
		nested := false
		for _, other := range roots {
			if strings.TrimSpace(other) != "" && keyFor(other) != keyFor(root) && isWithin(other, root) {
				nested = true
				break
			}
		}
		if nested {
			continue
		}
		// 先用目录项判断类型，避免对普通日志文件逐个 Lstat：Windows 会归一化
		// NAS 日志中的末尾点文件名（如 samba/log.），导致文件存在却报找不到。
		err := filepath.WalkDir(root, func(p string, entry os.DirEntry, err error) error {
			if ctx.Err() != nil {
				return ctx.Err()
			}
			if err != nil {
				if all {
					return fmt.Errorf("无法读取清理目录：%s；%w", p, err)
				}
				return nil
			}
			if entry == nil {
				return nil
			}
			if !entry.IsDir() {
				return nil
			}
			if entry.Type()&os.ModeSymlink != 0 {
				return filepath.SkipDir
			}
			if strings.EqualFold(p, root) {
				return nil
			}
			if strings.EqualFold(filepath.Dir(p), root) && strings.EqualFold(entry.Name(), "Temp") {
				return filepath.SkipDir
			}
			if !isWithin(root, p) {
				return nil
			}
			paired := IsOutputDirectoryName(p)
			if !paired {
				entries, _ := os.ReadDir(filepath.Dir(p))
				for _, entry := range entries {
					if !entry.IsDir() && IsArchive(entry.Name()) && strings.EqualFold(analyzer.OutputDirectory(filepath.Join(filepath.Dir(p), entry.Name()), ""), p) {
						paired = true
						break
					}
				}
			}
			if !paired {
				_, err := os.Stat(filepath.Join(p, "report", "report.html"))
				paired = err == nil
			}
			if paired {
				// 先识别最外层候选再判断年龄，防止新目录中的旧嵌套日志被单独清理。
				if !all {
					fi, statErr := entry.Info()
					if statErr != nil || !fi.ModTime().Before(cutoff) {
						return filepath.SkipDir
					}
				}
				if !seen[keyFor(p)] {
					out = append(out, p)
					seen[keyFor(p)] = true
				}
				return filepath.SkipDir
			}
			return nil
		})
		if err != nil && (all || !os.IsNotExist(err)) {
			return nil, err
		}
	}
	return out, nil
}

// Clean 的确认回调由界面转发到 UI 线程；操作锁确保删除不会和分析重叠。
func (e *Engine) Clean(auto bool, confirm func([]string) bool) bool {
	return e.clean("", false, auto, confirm)
}

func (e *Engine) clean(root string, all, auto bool, confirm func([]string) bool) bool {
	e.cleanMu.Lock()
	e.mu.Lock()
	preparing := e.updatePreparing
	e.mu.Unlock()
	if e.cleaning || preparing || e.ctx.Err() != nil {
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
		_, err := e.cleanupRoots(root)
		if err != nil {
			e.event(Event{Kind: "clean_done", Message: err.Error()})
			return
		}
		targets, err := e.CleanupCandidatesIn(root, all)
		if err != nil {
			e.event(Event{Kind: "clean_done", Message: "清理扫描失败：" + err.Error()})
			return
		}
		filtered := targets[:0]
		for _, p := range targets {
			if !e.protected(p) && !e.sourceDirectoryProtected(p, all && !auto) && !e.watchDirectory(p) {
				filtered = append(filtered, p)
			}
		}
		targets = filtered
		confirmedSources := map[string]bool{}
		confirmedFiles := map[string]ReportInfo{}
		confirmedDirs := map[string]string{}
		for _, p := range targets {
			if identity, err := directoryIdentity(p); err == nil {
				confirmedDirs[keyFor(p)] = identity
			}
		}
		// 源日志包只在用户显式开启「同时删除源日志包」时才纳入清理，默认保留。
		if all && cfg.CleanSources {
			sources, sourceErr := e.cleanupSources(targets, root)
			if sourceErr != nil {
				e.event(Event{Kind: "clean_done", Message: sourceErr.Error()})
				return
			}
			for _, p := range sources {
				confirmedSources[keyFor(p)] = true
				if identity, err := ReadReportInfo(p); err == nil {
					confirmedFiles[keyFor(p)] = identity
				}
			}
		}
		if len(targets)+len(confirmedSources) == 0 {
			e.event(Event{Kind: "clean_done", Path: marker, Message: "没有可清理的解压结果或已确认源包"})
			return
		}
		if !auto && (confirm == nil || !confirm(targets)) {
			return
		}
		e.opMu.Lock()
		defer e.opMu.Unlock()
		// 分析或其它操作结束后重新发现。新增结果不能悄悄扩大用户确认过的清单。
		if !auto {
			current, scanErr := e.CleanupCandidatesIn(root, all)
			if scanErr != nil {
				e.event(Event{Kind: "clean_done", Message: scanErr.Error()})
				return
			}
			allowed := map[string]bool{}
			for _, p := range targets {
				allowed[keyFor(p)] = true
			}
			for _, p := range current {
				if !allowed[keyFor(p)] {
					e.event(Event{Kind: "clean_done", Message: "清理范围已变化，请重新确认目录清单"})
					return
				}
			}
			targets = current
			if all && cfg.CleanSources {
				sources, sourceErr := e.cleanupSources(targets, root)
				if sourceErr != nil {
					e.event(Event{Kind: "clean_done", Message: sourceErr.Error()})
					return
				}
				for _, p := range sources {
					if !confirmedSources[keyFor(p)] {
						e.event(Event{Kind: "clean_done", Message: "源包清理范围已变化，请重新确认清单"})
						return
					}
				}
			}
		}
		n := 0
		sourceRemoved, failures := 0, 0
		var removed []string
		var removedFiles []string
		for _, p := range targets {
			if e.ctx.Err() != nil {
				return
			}
			identity, idErr := directoryIdentity(p)
			if idErr != nil || identity != confirmedDirs[keyFor(p)] {
				e.message("结果目录身份已变化，请重新确认：" + p)
				continue
			}
			valid := false
			currentRoots, rootErr := e.cleanupRoots(root)
			if rootErr != nil {
				break
			}
			for _, scope := range currentRoots {
				if isWithin(scope, p) && keyFor(scope) != keyFor(p) {
					valid = true
					break
				}
			}
			if !valid || e.sourceDirectoryProtected(p, all && !auto) || e.watchDirectory(p) {
				continue
			}
			// 等待分析结束期间目录可能被替换为链接或变为较新输出，删除前重新核对。
			fi, statErr := os.Lstat(p)
			if statErr != nil || !fi.IsDir() || checkPathWithoutLinks(p) != nil ||
				!all && !fi.ModTime().Before(time.Now().Add(-time.Duration(cfg.CleanDays)*24*time.Hour)) || !e.clientOutputEligible(p) {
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
				failures++
			} else {
				n++
				removed = append(removed, p)
				e.store.Logger.Print("已清理解压文件夹：" + p)
			}
			e.mu.Lock()
			e.deleting = ""
			e.mu.Unlock()
		}
		if all && cfg.CleanSources && e.store.Config().CleanSources {
			// 输出和源包分别执行：输出已不存在时，也能清理用户确认的独立源包。
			// 重新扫描核对当前范围与文件签名；仅删除初始确认过的包，新增文件保留。
			sources, sourceErr := e.cleanupSources(targets, root)
			if sourceErr != nil {
				e.message(sourceErr.Error())
				failures++
			}
			for _, source := range sources {
				if e.ctx.Err() != nil {
					return
				}
				if !confirmedSources[keyFor(source)] {
					continue
				}
				actual, idErr := ReadReportInfo(source)
				if idErr != nil || actual != confirmedFiles[keyFor(source)] {
					e.message("日志包身份已变化，请重新确认：" + source)
					continue
				}
				e.mu.Lock()
				if e.protectedLocked(source) {
					e.mu.Unlock()
					continue
				}
				e.deleting = source
				e.mu.Unlock()
				if err := os.Remove(source); err != nil {
					e.message("源包清理失败：" + source + " | " + err.Error())
					failures++
				} else {
					sourceRemoved++
					removedFiles = append(removedFiles, source)
					e.store.Logger.Print("已清理源日志包：" + source)
				}
				e.mu.Lock()
				e.deleting = ""
				e.mu.Unlock()
			}
		}
		summary := fmt.Sprintf("清理完成：%d 个解压文件夹", n)
		if all {
			summary = fmt.Sprintf("清理完成：%d 个解压文件夹、%d 个源包", n, sourceRemoved)
		}
		if failures > 0 {
			summary += fmt.Sprintf("；%d 项失败，请查看运行日志", failures)
		}
		e.message(summary)
		e.event(Event{Kind: "client_artifacts_removed", Paths: append(append([]string{}, removed...), removedFiles...)})
		e.event(Event{Kind: "clean_done", Path: marker, Paths: removed, Message: summary})
	}()
	return true
}
