package monitor

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"sort"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

// ScanResult 表示本次完整目录扫描的结果；入队包含等待文件稳定的任务，不表示已经分析完成。
type ScanResult struct {
	Found   int `json:"found"`
	Queued  int `json:"queued"`
	Skipped int `json:"skipped"`
}

// ScanCandidate 只携带选包所需的当前文件信息，不保存清单，也不授予之后的入队资格。
type ScanCandidate struct {
	Path     string `json:"path"`
	Size     int64  `json:"size"`
	Modified int64  `json:"mtime_ns"`
}

// ScanCandidateResult 区分发现总数、已成功或活动中的包，以及当前可供选择的包；不持久化清单。
type ScanCandidateResult struct {
	Found      int             `json:"found"`
	Skipped    int             `json:"skipped"`
	Candidates []ScanCandidate `json:"candidates"`
}

// ScanCandidates 与提交共用当前签名和活动任务去重；只读检查不能创建任务、输出或处理记录。
// 文件信息在准入锁之外读取，排序也在锁外完成，避免大目录妨碍已有任务和监控。
func (e *Engine) ScanCandidates(ctx context.Context, paths []string) (ScanCandidateResult, error) {
	result := ScanCandidateResult{Candidates: []ScanCandidate{}}
	jobs, err := scanJobs(ctx, paths)
	if err != nil {
		return result, err
	}
	result.Found = len(jobs)
	e.mu.Lock()
	records := e.store.Records()
	for _, j := range jobs {
		if e.skipScanned(j, records) {
			result.Skipped++
		} else {
			result.Candidates = append(result.Candidates, ScanCandidate{Path: j.path, Size: j.signature.Size, Modified: j.signature.Modified})
		}
	}
	e.mu.Unlock()
	if err := ctx.Err(); err != nil {
		return ScanCandidateResult{}, fmt.Errorf("扫描已取消或超时，请重新扫描：%w", err)
	}
	sort.Slice(result.Candidates, func(i, j int) bool {
		one, two := result.Candidates[i], result.Candidates[j]
		if one.Modified != two.Modified {
			return one.Modified > two.Modified
		}
		return keyFor(one.Path) < keyFor(two.Path)
	})
	return result, nil
}

// EnqueueUnprocessed 与自动监控共用队列去重，但允许显式补扫启动前已有日志包。
// 先读取全部输入，再在同一准入锁下提交，防止准备更新时只接收一半批次；多包补扫也只更新列表。
func (e *Engine) EnqueueUnprocessed(paths []string) (ScanResult, error) {
	jobs, err := scanJobs(context.Background(), paths)
	if err != nil {
		return ScanResult{}, err
	}
	return e.enqueueScanned(context.Background(), jobs, "", len(jobs) > 1)
}

// EnqueueSelected 仅接收用户明确选中的包；空选择不能回退为整个目录。
// 每次提交重新验证根目录、路径和签名，不信任前端清单；批量策略归属于任务，重试不丢失。
func (e *Engine) EnqueueSelected(ctx context.Context, root string, paths []string) (ScanResult, error) {
	if root == "" || len(paths) == 0 {
		return ScanResult{}, fmt.Errorf("请先选择需要分析的日志包")
	}
	if _, err := e.cleanupRoots(root); err != nil {
		return ScanResult{}, err
	}
	fi, err := os.Lstat(root)
	if err != nil || !fi.IsDir() || checkPathWithoutLinks(root) != nil {
		return ScanResult{}, fmt.Errorf("监控文件夹无法读取或已变为链接，请重新扫描：%s", root)
	}
	jobs, err := scanJobs(ctx, paths)
	if err != nil {
		return ScanResult{}, err
	}
	for _, j := range jobs {
		if !IsLogArchive(j.path) || !e.allowed(&watchRoot{path: root}, j.path) ||
			insideOutputDirectory(root, j.path) || checkPathWithoutLinks(j.path) != nil {
			return ScanResult{}, fmt.Errorf("所选日志包不在可扫描范围内，请重新扫描：%s", j.path)
		}
	}
	return e.enqueueScanned(ctx, jobs, root, len(jobs) > 1)
}

func scanJobs(ctx context.Context, paths []string) ([]job, error) {
	jobs := make([]job, 0, len(paths))
	seen := map[string]bool{}
	for _, path := range paths {
		if err := ctx.Err(); err != nil {
			return nil, fmt.Errorf("扫描已取消或超时，请重新扫描：%w", err)
		}
		path, err := filepath.Abs(path)
		if err != nil {
			return nil, err
		}
		key := keyFor(path)
		if seen[key] {
			continue
		}
		fi, err := os.Lstat(path)
		if err != nil || !fi.Mode().IsRegular() || !IsInputArchive(path) {
			return nil, fmt.Errorf("日志包已变化或无法读取，请重新扫描：%s", path)
		}
		seen[key] = true
		label := ""
		if IsClientZip(path) {
			label = ClientZipType(path)
		}
		jobs = append(jobs, job{clientType: label, path: path, key: key, output: analyzer.OutputDirectory(path, ""), signature: signatureOf(fi), stableWait: true})
	}
	return jobs, nil
}

// successfulSignature 不依赖输出是否存在或程序版本。旧成功记录缺少修改时间时，
// 同大小保守视为已处理；不能把升级补字段变成重新解压，明确重新分析仍可绕过。
func successfulSignature(rec Record, sig fileSignature) bool {
	return rec.Status == "ok" && rec.Size == sig.Size && (rec.Modified == 0 || rec.Modified == sig.Modified)
}

// skipScanned 仅在 mu 下读取活动任务；扫描与 new 协议沿用成功去重，明确手动 reanalyze 不走此过滤。
func (e *Engine) skipScanned(j job, records map[string]Record) bool {
	rec, processed := records[j.key]
	_, queued := e.queued[j.key]
	_, retrying := e.retries[j.key]
	return queued || retrying || processed && successfulSignature(rec, j.signature)
}

func (e *Engine) enqueueScanned(ctx context.Context, jobs []job, root string, suppressAutoOpen bool) (ScanResult, error) {
	result := ScanResult{Found: len(jobs)}
	e.mu.Lock()
	defer e.mu.Unlock()
	if err := ctx.Err(); err != nil {
		return result, fmt.Errorf("扫描已取消或超时，请重新扫描：%w", err)
	}
	if e.updatePreparing || e.ctx.Err() != nil {
		return result, fmt.Errorf("服务正在准备更新或已停止，请稍后扫描")
	}
	if root != "" {
		if _, err := e.cleanupRoots(root); err != nil {
			return result, err
		}
	}
	records := e.store.Records()
	for _, j := range jobs {
		if e.skipScanned(j, records) {
			result.Skipped++
			continue
		}
		j.suppressAutoOpen = suppressAutoOpen
		if e.enqueueLocked(j) {
			result.Queued++
		} else {
			result.Skipped++
		}
	}
	return result, nil
}

// UpdateStatus 来自引擎的实际队列和清理状态，不根据界面中失败任务的显示状态推断空闲。
type UpdateStatus struct {
	Preparing bool `json:"preparing"`
	Ready     bool `json:"ready"`
	Pending   int  `json:"pending"`
	Cleaning  bool `json:"cleaning"`
}

func (e *Engine) PrepareUpdate(preparing bool) UpdateStatus {
	e.cleanMu.Lock()
	e.mu.Lock()
	e.updatePreparing = preparing
	e.mu.Unlock()
	e.cleanMu.Unlock()
	e.signal(e.notifyWake)
	return e.UpdateStatus()
}

func (e *Engine) UpdateStatus() UpdateStatus {
	e.cleanMu.Lock()
	defer e.cleanMu.Unlock()
	e.mu.Lock()
	defer e.mu.Unlock()
	keys := map[string]bool{}
	for key := range e.queued {
		keys[key] = true
	}
	for key := range e.retries {
		keys[key] = true
	}
	cleaning := e.cleaning || e.deleting != "" || len(e.archivePaths) > 0 || len(e.clientRoots) > 0
	return UpdateStatus{Preparing: e.updatePreparing, Ready: e.updatePreparing && len(keys) == 0 && !cleaning, Pending: len(keys), Cleaning: cleaning}
}
