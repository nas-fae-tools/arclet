package monitor

import (
	"fmt"
	"os"
	"path/filepath"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

// DeleteFiles 只允许删除已知日志包及旁边的解压目录。调用方先按任务 ID 核对资格，
// 此处再次保护队列、目录输入和链接路径，并与分析/自动清理使用同一操作锁。
func (e *Engine) DeleteFiles(input string, source, output bool) error {
	input, err := filepath.Abs(input)
	if err != nil {
		return err
	}
	if !IsArchive(input) {
		return fmt.Errorf("只允许删除源日志包，日志文件夹输入会保留")
	}
	if !e.opMu.TryLock() {
		return fmt.Errorf("正在分析或清理，请任务结束后再删除")
	}
	defer e.opMu.Unlock()
	if e.ctx.Err() != nil {
		return fmt.Errorf("分析服务已停止，请恢复后重试")
	}
	out := analyzer.OutputDirectory(input, "")
	e.mu.Lock()
	if e.updatePreparing {
		e.mu.Unlock()
		return fmt.Errorf("正在准备更新，请取消更新后再删除文件")
	}
	if _, active := e.queued[keyFor(input)]; active {
		e.mu.Unlock()
		return fmt.Errorf("任务仍在等待或处理，不能删除")
	}
	// 用户删除失败项时取消它尚未执行的自动重试。
	delete(e.retries, keyFor(input))
	if e.protectedLocked(out) {
		e.mu.Unlock()
		return fmt.Errorf("解压文件夹正在被其它任务使用，不能删除")
	}
	e.deleting = out
	e.mu.Unlock()
	defer func() { e.mu.Lock(); e.deleting = ""; e.mu.Unlock() }()
	if e.sourceDirectory(out) {
		return fmt.Errorf("解压文件夹包含日志文件夹输入，不能删除")
	}
	targets := []string{}
	if source {
		targets = append(targets, input)
	}
	if output {
		targets = append(targets, out)
	}
	for _, p := range targets {
		fi, statErr := os.Lstat(p)
		if os.IsNotExist(statErr) {
			continue
		}
		if statErr != nil {
			return statErr
		}
		resolved, resolveErr := filepath.EvalSymlinks(p)
		if resolveErr != nil || keyFor(resolved) != keyFor(p) || fi.Mode()&os.ModeSymlink != 0 {
			return fmt.Errorf("路径涉及链接，已保留：%s", p)
		}
		if p == input && fi.IsDir() {
			return fmt.Errorf("源路径已变为日志文件夹，已保留：%s", p)
		}
		if p == out && !fi.IsDir() {
			return fmt.Errorf("解压路径已变为文件，已保留：%s", p)
		}
	}
	for _, p := range targets {
		if err = os.RemoveAll(p); err != nil {
			return fmt.Errorf("删除失败：%s；%w", p, err)
		}
		e.store.Logger.Print("已删除：" + p)
	}
	if len(targets) > 0 {
		scope := "源日志包和解压文件夹"
		if !source {
			scope = "解压文件夹"
		} else if !output {
			scope = "源日志包"
		}
		e.message("删除完成：" + filepath.Base(input) + "（" + scope + "）。")
	}
	return nil
}

// CleanupCandidates 与自动清理使用相同范围和保护，用于前端显示真实确认清单。
func (e *Engine) CleanupCandidates() ([]string, error) {
	return e.CleanupCandidatesIn("", false)
}

// CleanupCandidatesIn 将预览严格限定到当前监控清单中的根目录，全部模式仅供手动清理。
func (e *Engine) CleanupCandidatesIn(root string, all bool) ([]string, error) {
	c := e.store.Config()
	roots, err := e.cleanupRoots(root)
	if err != nil {
		return nil, err
	}
	paths, err := findOutputs(e.ctx, roots, c.CleanDays, all)
	if err != nil {
		return nil, err
	}
	result := []string{}
	for _, p := range paths {
		if !e.protected(p) && !e.sourceDirectory(p) && !e.watchDirectory(p) {
			result = append(result, p)
		}
	}
	return result, nil
}

// CleanSelected 再次发现候选，只清理用户确认过的路径；期间新增候选不纳入删除。
func (e *Engine) CleanSelected(selected []string) bool {
	accepted, _ := e.CleanSelectedIn("", false, selected)
	return accepted
}

func (e *Engine) CleanSelectedIn(root string, all bool, selected []string) (bool, error) {
	if _, err := e.cleanupRoots(root); err != nil {
		return false, err
	}
	allow := map[string]bool{}
	for _, p := range selected {
		allow[keyFor(p)] = true
	}
	return e.clean(root, all, false, func(paths []string) bool {
		// Clean 会在回调之后删除原候选切片；原地筛选只能缩短局部切片，因此要求清单未扩大。
		for _, p := range paths {
			if !allow[keyFor(p)] {
				e.event(Event{Kind: "clean_done", Message: "清理范围已变化，请重新确认目录清单"})
				return false
			}
		}
		if all {
			sources, err := e.cleanupSources(paths)
			if err != nil {
				e.event(Event{Kind: "clean_done", Message: err.Error()})
				return false
			}
			for _, source := range sources {
				if !allow[keyFor(source)] {
					e.event(Event{Kind: "clean_done", Message: "源包清理范围已变化，请重新确认清单"})
					return false
				}
			}
		}
		return len(paths) > 0
	}), nil
}

// CleanupPlan 分别列出文件与文件夹。手动全部清理仅删除这些结果对应的源包，不扩大到未分析包。
type CleanupPlan struct {
	Outputs []string `json:"outputs"`
	Sources []string `json:"sources"`
}

func (e *Engine) CleanupPlan(root string) (CleanupPlan, error) {
	outputs, err := e.CleanupCandidatesIn(root, true)
	if err != nil {
		return CleanupPlan{}, err
	}
	sources, err := e.cleanupSources(outputs)
	return CleanupPlan{Outputs: outputs, Sources: sources}, err
}

func (e *Engine) cleanupSources(outputs []string) ([]string, error) {
	sources := []string{}
	seen := map[string]bool{}
	records := e.store.Records()
	for _, output := range outputs {
		entries, err := os.ReadDir(filepath.Dir(output))
		if err != nil {
			return nil, fmt.Errorf("无法核对源日志包：%s：%w", output, err)
		}
		for _, entry := range entries {
			source := filepath.Join(filepath.Dir(output), entry.Name())
			if entry.IsDir() || !IsArchive(source) || keyFor(analyzer.OutputDirectory(source, "")) != keyFor(output) || seen[keyFor(source)] {
				continue
			}
			fi, statErr := os.Lstat(source)
			resolved, resolveErr := filepath.EvalSymlinks(source)
			if statErr != nil || resolveErr != nil || !fi.Mode().IsRegular() || keyFor(resolved) != keyFor(source) {
				continue
			}
			// 只有处理记录能确认这个源包对应当前结果；同名的新包或其它格式包不能借旧目录被删除。
			// 旧记录没有修改时间时无法识别同大小替换，因此保留源包，仍可清理解压结果。
			record, known := records[keyFor(source)]
			if !known || record.Modified == 0 || record.Size != fi.Size() || record.Modified != fi.ModTime().UnixNano() ||
				record.OutputDir != "" && keyFor(record.OutputDir) != keyFor(output) {
				continue
			}
			sources = append(sources, source)
			seen[keyFor(source)] = true
		}
	}
	return sources, nil
}

func (e *Engine) cleanupRoots(root string) ([]string, error) {
	roots := e.store.Config().WatchDirs
	if root == "" {
		return roots, nil
	}
	for _, configured := range roots {
		if keyFor(configured) == keyFor(root) {
			return []string{configured}, nil
		}
	}
	return nil, fmt.Errorf("文件夹不在监控清单中：%s", root)
}

// 保护监控根目录及包含它的父目录，避免重叠监控目录被当作解压结果删除。
func (e *Engine) watchDirectory(path string) bool {
	for _, root := range e.store.Config().WatchDirs {
		if isWithin(path, root) {
			return true
		}
	}
	return false
}
