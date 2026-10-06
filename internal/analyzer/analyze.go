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
var ErrIncompleteArchive = errors.New("压缩包不完整或已损坏，请重新下载完整诊断包")

// Options 仅描述本次分析，不读取或更改监控器的配置。
type Options struct {
	Target     string
	OutputDir  string
	MaxPerRule int
	CleanGz    bool
	Logger     *log.Logger
	OnProgress func(string)
}

// Result 使用实际路径通知调用方，避免打开前一次任务留下的报告。
type Result struct {
	OutputDir  string
	ReportPath string
	Files      int
	Issues     int
	Elapsed    time.Duration
}

// session 的所有可变数据属于一次分析。内部并行扫描、解压共享此状态，
// 不同日志包之间既不共享清理清单，也不共享计数或同步对象。
type session struct {
	ctx             context.Context
	cancel          context.CancelFunc
	logger          *log.Logger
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
	}()
	if err = ctx.Err(); err != nil {
		return
	}
	target := strings.TrimSpace(opts.Target)
	if target == "" || strings.HasPrefix(target, "-") {
		return result, errors.New("必须提供日志目录或诊断包路径")
	}
	fi, err := os.Stat(target)
	if err != nil {
		return result, fmt.Errorf("路径访问错误：%w", err)
	}
	if !fi.IsDir() && !isArchive(target) {
		return result, errors.New("不支持的文件类型，支持目录或 .tgz/.tgz.temp/.tar.gz")
	}
	maxPer := opts.MaxPerRule
	if maxPer == 0 {
		maxPer = 500
	}
	if maxPer < 1 {
		return result, errors.New("每个规则的条目上限必须大于 0")
	}
	started := time.Now()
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
	if !fi.IsDir() {
		root = result.OutputDir
		if err = os.MkdirAll(root, 0755); err != nil {
			return result, fmt.Errorf("目录创建失败：%w", err)
		}
		stage("正在解包：" + filepath.Base(target))
		_, incomplete, extractErr := extractArchive(target, root, task)
		if ctx.Err() != nil {
			return result, ctx.Err()
		}
		if extractErr != nil {
			return result, fmt.Errorf("解包失败：%w", extractErr)
		}
		if incomplete {
			return result, ErrIncompleteArchive
		}
	}
	decompressGzInDir(root, task)
	if ctx.Err() != nil {
		return result, ctx.Err()
	}
	cfg, source, err := loadRules(task)
	if err != nil {
		return result, fmt.Errorf("规则加载失败：%w", err)
	}
	task.logger.Printf("规则库加载完成（来源：%s，%d 个文件分组，%d 条规则）", source, len(cfg.Files), countRules(cfg))
	stage("正在扫描日志")
	cats, files, err := scan(root, cfg, maxPer, task)
	if err != nil {
		return result, fmt.Errorf("扫描失败：%w", err)
	}
	if ctx.Err() != nil {
		return result, ctx.Err()
	}
	stage("正在生成诊断报告")
	si := findSysInfo(root, task)
	var disks []DiskRow
	if si != nil && len(si.Disk.Devices) > 0 {
		disks = buildDiskRows(si)
	}
	raids := parseMdstat(root, task)
	model := extractNASModel(root, task)
	boots := extractBootEvents(root, task)
	basic := extractBasicInfo(root, task)
	appRows, appDesc, _, appMain, _ := buildAppVersionRows(root, cfg, task)
	diskDiag := buildDiskDiag(root, task)
	devMap := buildDevMap(root, disks, task)
	for i := range disks {
		disks[i].PCI = devMap.pciOfRow(disks[i])
	}
	if ctx.Err() != nil {
		return result, ctx.Err()
	}
	reportDir := filepath.Join(result.OutputDir, "report")
	if err = os.MkdirAll(reportDir, 0755); err != nil {
		return result, fmt.Errorf("创建报告目录失败：%w", err)
	}
	reportPath := filepath.Join(reportDir, "report.html")
	absRoot, _ := filepath.Abs(root)
	err = generateReport(reportPath, reportHTMLInput{Version: "v" + buildinfo.Version, BuildDate: buildinfo.BuildDate, Input: target, Root: absRoot, Files: files, Elapsed: time.Since(started), Cats: cats, Disks: disks, SysInfo: si, RAIDs: raids, NASModel: model, Boots: boots, Ignored: atomic.LoadInt64(&task.ignoredTotal), BasicInfo: basic, AppVerRows: appRows, AppVerDesc: appDesc, AppVerCount: appMain, DiskDiag: diskDiag, DevMap: devMap}, task)
	if err != nil {
		return result, fmt.Errorf("生成报告失败：%w", err)
	}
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
