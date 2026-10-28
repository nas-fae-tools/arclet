package analyzer

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/buildinfo"
)

// ErrIncompleteArchive 保留原分析器退出码 3 的语义；窗口模式只结束当前任务。
var ErrIncompleteArchive = errors.New("日志包不完整或已损坏，请重新下载")

// Options 仅描述本次分析，不读取或更改监控器的配置。
type Options struct {
	Target       string
	OutputDir    string
	MaxPerRule   int
	CleanGz      bool
	ReportLayout string // single / sidebar；仅影响本次生成的报告。
	Logger       *log.Logger
	OnProgress   func(string)
	OnWarning    func(string) // 可恢复的问题单独通知界面；详细日志仍完整写入 Logger。
	// 只在外层日志包完整解压后调用；保存失败立即返回，避免重启后误认旧结果。
	OnExtracted func(string, time.Time) error
}

// Result 使用实际路径通知调用方，避免打开前一次任务留下的报告。
type Result struct {
	OutputDir   string
	ReportPath  string
	Files       int
	Issues      int
	Elapsed     time.Duration
	ExtractedAt time.Time
}

// session 的所有可变数据属于一次分析。内部并行扫描、解压共享此状态，
// 不同日志包之间既不共享清理清单，也不共享计数或同步对象。
type session struct {
	ctx             context.Context
	cancel          context.CancelFunc
	logger          *log.Logger
	onWarning       func(string)
	ignoredTotal    int64
	createdGzCopies []string
	createdGzMu     sync.Mutex
	workers         sync.WaitGroup
	decompSem       chan struct{}
	errMu           sync.Mutex
	workerErr       error
}

// 私有辅助函数的可选 session 保持既有单元测试调用方式；正式入口始终传入当前任务。
func taskSession(runs []*session) *session {
	if len(runs) > 0 {
		return runs[0]
	}
	return &session{ctx: context.Background(), logger: log.New(io.Discard, "", log.LstdFlags), decompSem: make(chan struct{}, maxInt(8, minInt(runtime.NumCPU(), 16)))}
}

// OutputDirectory 沿用原分析器的目录/压缩包输出路径约定。
func OutputDirectory(target, output string) string {
	if output != "" {
		return output
	}
	if fi, err := os.Stat(target); err == nil && fi.IsDir() {
		return target
	}
	return ArchiveOutputDirectory(target)
}

// ArchiveOutputDirectory 只按日志包名称推导输出位置，源包缺失或被替换时也不会改变历史路径。
func ArchiveOutputDirectory(target string) string {
	base := filepath.Base(target)
	for _, suffix := range []string{".temp", ".tgz", ".tar.gz"} {
		if strings.HasSuffix(strings.ToLower(base), suffix) {
			base = base[:len(base)-len(suffix)]
		}
	}
	return filepath.Join(filepath.Dir(target), base)
}

// Analyze 在调用进程内完成全部工作。错误、超时和取消通过返回值传递，
// 绝不退出主程序；任务结束之前等待所有内部解压/扫描协程退出。
func Analyze(ctx context.Context, opts Options) (result Result, err error) {
	if opts.ReportLayout != "" && opts.ReportLayout != "single" && opts.ReportLayout != "sidebar" {
		return result, fmt.Errorf("报告布局无效，请选择 single（单页）或 sidebar（左右）")
	}
	started := time.Now()
	if ctx == nil {
		ctx = context.Background()
	}
	parent := ctx
	ctx, cancel := context.WithCancel(ctx)
	task := taskSession(nil)
	task.ctx = ctx
	task.cancel = cancel
	if opts.Logger != nil {
		task.logger = opts.Logger
	}
	task.onWarning = opts.OnWarning
	defer func() {
		if p := recover(); p != nil {
			err = fmt.Errorf("分析任务异常：%v", p)
		}
		cancel()
		task.workers.Wait()
		if task.workerErr != nil {
			err = task.workerErr
		}
		if parent.Err() != nil {
			err = parent.Err()
		}
		// 失败、取消也返回真实处理耗时，包含等待本次工作协程完全停止。
		result.Elapsed = time.Since(started)
	}()
	if err = ctx.Err(); err != nil {
		return
	}
	target := strings.TrimSpace(opts.Target)
	if target == "" || strings.HasPrefix(target, "-") {
		return result, errors.New("请提供日志文件夹或日志包路径")
	}
	fi, err := os.Stat(target)
	if err != nil {
		return result, fmt.Errorf("路径访问错误：%w", err)
	}
	if !fi.IsDir() && !isArchive(target) {
		return result, errors.New("不支持的文件类型，请选择日志文件夹或 .tgz/.tgz*.temp/.tar.gz 日志包")
	}
	maxPer := opts.MaxPerRule
	if maxPer == 0 {
		maxPer = 500
	}
	if maxPer < 1 {
		return result, errors.New("每个规则的条目上限必须大于 0")
	}
	stage := func(name string) {
		task.logger.Print(name)
		if opts.OnProgress != nil {
			opts.OnProgress(name)
		}
	}
	result.OutputDir, err = filepath.Abs(OutputDirectory(target, opts.OutputDir))
	if err != nil {
		return result, fmt.Errorf("输出路径无效：%w", err)
	}
	root := target
	phaseStarted := time.Now()
	if !fi.IsDir() {
		root = result.OutputDir
		if err = os.MkdirAll(root, 0755); err != nil {
			return result, fmt.Errorf("创建解压文件夹失败：%w", err)
		}
		stage("正在解压：" + filepath.Base(target))
		_, incomplete, extractErr := extractArchive(target, root, task)
		if ctx.Err() != nil {
			return result, ctx.Err()
		}
		if extractErr != nil {
			return result, fmt.Errorf("解压失败：%w", extractErr)
		}
		if incomplete {
			return result, ErrIncompleteArchive
		}
		result.ExtractedAt = time.Now()
		if opts.OnExtracted != nil {
			if err = opts.OnExtracted(root, result.ExtractedAt); err != nil {
				return result, fmt.Errorf("保存解压记录失败：%w", err)
			}
		}
	}
	decompressGzInDir(root, task)
	if ctx.Err() != nil {
		return result, ctx.Err()
	}
	task.logger.Printf("解压阶段耗时：%.2f 秒", time.Since(phaseStarted).Seconds())
	phaseStarted = time.Now()
	cfg, source, err := loadRules(task)
	if err != nil {
		return result, fmt.Errorf("规则加载失败：%w", err)
	}
	task.logger.Printf("规则库加载完成（来源：%s，%d 个文件分组，%d 条规则）", source, len(cfg.Files), countRules(cfg))
	// 必须先建立历史映射，再逐条归并；只回查首末记录会吞掉中途换盘、换位的故障。
	stage("正在定位硬盘和卷组")
	si := findSysInfo(root, task)
	var disks []DiskRow
	if si != nil && len(si.Disk.Devices) > 0 {
		disks = buildDiskRows(si)
	}
	devMap := buildDevMap(root, disks, task)
	if si != nil && (strings.Contains(strings.ToLower(si.Platform), "arm") || strings.Contains(strings.ToLower(si.Platform), "aarch64")) {
		devMap.arch = "arm"
	}
	devMap.bayCount = bayCountForReport(extractNASModel(root, task), disks)
	stage("正在扫描日志")
	cats, files, err := scanWithDevMap(root, cfg, maxPer, devMap, task)
	if err != nil {
		return result, fmt.Errorf("扫描失败：%w", err)
	}
	if ctx.Err() != nil {
		return result, ctx.Err()
	}
	task.logger.Printf("扫描阶段耗时：%.2f 秒", time.Since(phaseStarted).Seconds())
	stage("正在整理诊断信息")
	phaseStarted = time.Now()
	var raids []RAIDArray
	var model, basic, afterSales, appRows, appDesc string
	var device deviceInfo
	var memory *RuleResult
	var sataController *RuleResult
	var factorySpace []*RuleResult
	var boots []BootEvent
	var shutdown shutdownEvidence
	var appMain int
	var diskDiag []ReportKeyword
	// 信息采集只写各自结果，最多四路并行；设备快照先读取，供盘位映射使用。
	// 机型与环境信息共用一次采集，最终仍按原顺序组装 HTML，不并行处理日志包。
	collectors := []struct {
		name string
		run  func()
	}{
		{"设备信息", func() {
			raids = parseMdstat(root, task)
			model = extractNASModel(root, task)
			device = extractDeviceInfo(root, model, task)
			basic, afterSales = device.reportTemplates()
			memory = collectMemoryInfo(root, cfg.diagnostics.Memory, task)
			sataController = collectSATAControllerInfo(root, model, cfg.diagnostics.SATAController, task)
			factorySpace = collectFactorySpaceInfo(root, cfg.diagnostics.FactorySpace, task)
		}},
		{"开关机记录", func() {
			shutdown = collectShutdownEvidence(root, task)
			boots = extractBootEventsWithNotifications(root, shutdown.notifications, task)
		}},
		{"应用版本", func() { appRows, appDesc, _, appMain, _ = buildAppVersionRows(root, cfg, task) }},
		{"磁盘诊断", func() { diskDiag = buildDiskDiag(root, task) }},
	}
	sem := make(chan struct{}, maxInt(1, minInt(4, runtime.GOMAXPROCS(0))))
	var collected sync.WaitGroup
collect:
	for _, collector := range collectors {
		select {
		case sem <- struct{}{}:
		case <-ctx.Done():
			break collect
		}
		collected.Add(1)
		task.workers.Add(1)
		go func() {
			defer collected.Done()
			defer task.workers.Done()
			defer func() { <-sem }()
			defer task.recoverWorker()
			begin := time.Now()
			collector.run()
			task.logger.Printf("%s整理耗时：%.2f 秒", collector.name, time.Since(begin).Seconds())
		}()
	}
	collected.Wait()
	if sataController != nil {
		sataController.Informational = true
		cats = addDiagnosticInfo(cats, sataController, cfg.diagnostics.SATAController.Category)
	}
	for _, result := range factorySpace {
		cats = addDiagnosticInfo(cats, result, cfg.diagnostics.FactorySpace.Category)
	}
	// v2.3.86（用户定规则，2026-10-12）：删除「系统报告异常关机」独立卡片——通知证据已并入
	// 开关机记录的异常标记（AbnormalEvidence 保留通知时间与来源），不再单独刷一条大项。
	// 内核崩溃（pstore Kernel panic）不再单列「内核崩溃日志」大项，并入「内核服务」子项。
	cats = addDiagnosticInfo(cats, shutdown.panic, "内核服务")
	applyMCUVersionAdvice(cats, model, cfg.diagnostics.MCU)
	if ctx.Err() != nil {
		return result, ctx.Err()
	}
	for i := range disks {
		disks[i].PCI = devMap.pciOfRow(disks[i])
	}
	if ctx.Err() != nil {
		return result, ctx.Err()
	}
	task.logger.Printf("信息整理阶段耗时：%.2f 秒", time.Since(phaseStarted).Seconds())
	stage("正在生成诊断报告")
	phaseStarted = time.Now()
	reportDir := filepath.Join(result.OutputDir, "report")
	if err = os.MkdirAll(reportDir, 0755); err != nil {
		return result, fmt.Errorf("创建报告文件夹失败：%w", err)
	}
	reportPath := filepath.Join(reportDir, "report.html")
	absRoot, _ := filepath.Abs(root)
	memoryHTML, memoryNotices := buildMemoryInfo(memory, model, cfg.diagnostics.Memory, cfg.diagnostics.MemoryCompatibility)
	err = generateReport(reportPath, reportHTMLInput{ReportLayout: opts.ReportLayout, Version: "v" + buildinfo.Version, BuildDate: buildinfo.BuildDate, Input: target, Root: absRoot, Files: files, Elapsed: time.Since(started), Cats: cats, Disks: disks, SysInfo: si, RAIDs: raids, NASModel: model, DeviceInfo: device, Boots: boots, Ignored: atomic.LoadInt64(&task.ignoredTotal), BasicInfo: basic, AfterSalesInfo: afterSales, MemoryInfo: memoryHTML, MemoryNotices: memoryNotices, AppVerRows: appRows, AppVerDesc: appDesc, AppVerCount: appMain, DiskDiag: diskDiag, DevMap: devMap}, task)
	if err != nil {
		return result, fmt.Errorf("生成报告失败：%w", err)
	}
	task.logger.Printf("报告生成阶段耗时：%.2f 秒", time.Since(phaseStarted).Seconds())
	if opts.CleanGz {
		task.logger.Printf("已清理本次生成的 .gz 明文副本：%d 个", cleanCreatedGz(root, task))
	}
	result.ReportPath = reportPath
	result.Files = files
	result.Elapsed = time.Since(started)
	for _, cat := range cats {
		result.Issues += cat.Total
		task.logger.Printf("[%s] 命中规则 %d 条，问题记录 %d 条", cat.Category, len(cat.Rules), cat.Total)
	}
	task.logger.Printf("报告已生成至：%s；分析耗时 %.2f 秒", reportPath, result.Elapsed.Seconds())
	return result, nil
}

// taskFile 在每次实际读取前检查取消，覆盖 Scanner、gzip、tar 及 ReadAll 的读取路径。
type taskFile struct {
	*os.File
	ctx context.Context
}

func (f *taskFile) Read(p []byte) (int, error) {
	if err := f.ctx.Err(); err != nil {
		return 0, err
	}
	return f.File.Read(p)
}

// contextReader 同时检查缓冲/解压后的读操作，避免输入已经缓冲时取消被延后。
type contextReader struct {
	ctx context.Context
	io.Reader
}

func (r contextReader) Read(p []byte) (int, error) {
	if err := r.ctx.Err(); err != nil {
		return 0, err
	}
	return r.Reader.Read(p)
}

// recoverWorker 在工作协程内部恢复异常并取消同一任务，防止单个坏包结束整个应用。
// 由调用者配合 defer 释放 semaphore/WaitGroup；Analyze 等全部工作结束后返回错误。
func (s *session) recoverWorker() {
	if p := recover(); p != nil {
		s.errMu.Lock()
		if s.workerErr == nil {
			s.workerErr = fmt.Errorf("分析工作协程异常：%v", p)
		}
		s.errMu.Unlock()
		if s.cancel != nil {
			s.cancel()
		}
	}
}
func (s *session) open(path string) (*taskFile, error) {
	if err := s.ctx.Err(); err != nil {
		return nil, err
	}
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	return &taskFile{f, s.ctx}, nil
}
func (s *session) readFile(path string) ([]byte, error) {
	f, err := s.open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	return io.ReadAll(f)
}
func (s *session) readDir(path string) ([]os.DirEntry, error) {
	if err := s.ctx.Err(); err != nil {
		return nil, err
	}
	return os.ReadDir(path)
}
func (s *session) walk(root string, fn filepath.WalkFunc) error {
	return filepath.Walk(root, func(p string, fi os.FileInfo, err error) error {
		if e := s.ctx.Err(); e != nil {
			return e
		}
		return fn(p, fi, err)
	})
}
func (s *session) writeFile(path string, data []byte, mode os.FileMode) error {
	if err := s.ctx.Err(); err != nil {
		return err
	}
	f, err := os.CreateTemp(filepath.Dir(path), ".report-*.tmp")
	if err != nil {
		return err
	}
	tmp := f.Name()
	defer os.Remove(tmp)
	for len(data) > 0 {
		if err = s.ctx.Err(); err != nil {
			f.Close()
			return err
		}
		n := minInt(len(data), 1<<20)
		if _, err = f.Write(data[:n]); err != nil {
			f.Close()
			return err
		}
		data = data[n:]
	}
	if err = f.Close(); err != nil {
		return err
	}
	if err = s.ctx.Err(); err != nil {
		return err
	}
	if err = os.Chmod(tmp, mode); err != nil {
		return err
	}
	return os.Rename(tmp, path)
}
