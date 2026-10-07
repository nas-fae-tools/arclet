package monitor

import (
	"fmt"
	"os"
	"path/filepath"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

// ScanResult 表示本次完整目录扫描的结果；入队包含等待文件稳定的任务，不表示已经分析完成。
type ScanResult struct {
	Found   int `json:"found"`
	Queued  int `json:"queued"`
	Skipped int `json:"skipped"`
}

// EnqueueUnprocessed 与自动监控共用队列去重，但允许显式补扫启动前已有日志包。
// 先读取全部输入，再在同一准入锁下提交，防止准备更新时只接收一半批次。
func (e *Engine) EnqueueUnprocessed(paths []string) (ScanResult, error) {
	result := ScanResult{Found: len(paths)}
	jobs := make([]job, 0, len(paths))
	for _, path := range paths {
		path, err := filepath.Abs(path)
		if err != nil {
			return result, err
		}
		fi, err := os.Lstat(path)
		if err != nil || !fi.Mode().IsRegular() || !IsArchive(path) {
			return result, fmt.Errorf("日志包已变化或无法读取，请重新扫描：%s", path)
		}
		jobs = append(jobs, job{path: path, key: keyFor(path), output: analyzer.OutputDirectory(path, ""), signature: signatureOf(fi), stableWait: true})
	}
	e.mu.Lock()
	defer e.mu.Unlock()
	if e.updatePreparing || e.ctx.Err() != nil {
		return result, fmt.Errorf("服务正在准备更新或已停止，请稍后扫描")
	}
	records := e.store.Records()
	for _, j := range jobs {
		rec, processed := records[j.key]
		_, queued := e.queued[j.key]
		_, retrying := e.retries[j.key]
		if queued || retrying || processed && rec.Status == "ok" && rec.Size == j.signature.Size && rec.Modified == j.signature.Modified {
			result.Skipped++
			continue
		}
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
	cleaning := e.cleaning || e.deleting != ""
	return UpdateStatus{Preparing: e.updatePreparing, Ready: e.updatePreparing && len(keys) == 0 && !cleaning, Pending: len(keys), Cleaning: cleaning}
}
