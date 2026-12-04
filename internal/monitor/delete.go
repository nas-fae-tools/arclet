package monitor

import (
	"context"
	"fmt"
	"os"
	"path/filepath"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

// DeleteFiles 删除已知日志包及旁边的解压目录，源包不存在时仍可独立删除结果。
func (e *Engine) DeleteFiles(input string, source, output bool) error {
	return e.deleteFiles(input, source, output, false)
}

// DeleteDirectory 仅供已知目录任务的手动删除；调用方先按任务 ID 核对资格。
// 两种输入共享操作锁和路径保护，不通过伪造源包路径绕过目录输入保护。
func (e *Engine) DeleteDirectory(input string) error {
	return e.deleteFiles(input, false, true, true)
}

func (e *Engine) deleteFiles(input string, source, output, directory bool) error {
	input, err := filepath.Abs(input)
	if err != nil {
		return err
	}
	if directory && !IsOutputDirectoryName(input) {
		return fmt.Errorf("只允许手动删除本工具生成的解压文件夹（名称含 diag_，或同目录下有同名日志包），其它日志文件夹输入会保留")
	}
	if !directory && !IsArchive(input) {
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
	if rec, ok := e.store.Records()[keyFor(input)]; ok && rec.Archive != nil && rec.OutputDir != "" {
		out = rec.OutputDir
	}
	if directory {
		out = input
	}
	e.mu.Lock()
	if e.updatePreparing {
		e.mu.Unlock()
		return fmt.Errorf("正在准备更新，请取消更新后再删除文件")
	}
	if _, rec, ok := e.store.ArchiveRecord(input); ok && !rec.Archive.Completed {
		e.mu.Unlock()
		return fmt.Errorf("原包归档尚未完成，请先继续归档后再删除")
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
	if e.watchDirectory(out) {
		return fmt.Errorf("解压文件夹是监控根目录或包含监控根目录，不能删除")
	}
	if e.sourceDirectoryProtected(out, true) {
		return fmt.Errorf("解压文件夹包含日志文件夹输入，不能删除")
	}
	targets := []string{}
	if source {
		targets = append(targets, input)
	}
	if output {
		targets = append(targets, out)
	}
	existing := []string{}
	for _, p := range targets {
		fi, statErr := os.Lstat(p)
		if os.IsNotExist(statErr) {
			e.store.Logger.Print("待删除路径已不存在：" + p)
			continue
		}
		if statErr != nil {
			return statErr
		}
		if checkPathWithoutLinks(p) != nil {
			return fmt.Errorf("路径涉及链接，已保留：%s", p)
		}
		if !directory && p == input && fi.IsDir() {
			return fmt.Errorf("源路径已变为日志文件夹，已保留：%s", p)
		}
		if p == out && !fi.IsDir() {
			return fmt.Errorf("解压路径已变为文件，已保留：%s", p)
		}
		existing = append(existing, p)
	}
	for _, p := range existing {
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
	return e.cleanupCandidatesIn(e.ctx, root, all)
}

func (e *Engine) cleanupCandidatesIn(ctx context.Context, root string, all bool) ([]string, error) {
	c := e.store.Config()
	roots, err := e.cleanupRoots(root)
	if err != nil {
		return nil, err
	}
	paths, err := findOutputs(ctx, roots, c.CleanDays, all)
	if err != nil {
		return nil, err
	}
	result := []string{}
	paths = append(paths, e.clientOutputs(root, all)...)
	seen := map[string]bool{}
	for _, p := range paths {
		if !seen[keyFor(p)] && e.clientOutputEligible(p) && !e.protected(p) && !e.sourceDirectoryProtected(p, all) && !e.watchDirectory(p) {
			seen[keyFor(p)] = true
			result = append(result, p)
		}
	}
	// 重叠监控范围只删除最外层候选，避免重复删除与计数。
	outer := []string{}
	for _, p := range result {
		nested := false
		for _, q := range result {
			if keyFor(p) != keyFor(q) && isWithin(q, p) {
				nested = true
				break
			}
		}
		if !nested {
			outer = append(outer, p)
		}
	}
	return outer, nil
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
	if all {
		if err := e.validateCleanupPreview(root, selected); err != nil {
			return false, err
		}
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
		count := len(paths)
		if all && e.store.Config().CleanSources {
			sources, err := e.cleanupSources(paths, root)
			if err != nil {
				e.event(Event{Kind: "clean_done", Message: err.Error()})
				return false
			}
			count += len(sources)
			for _, source := range sources {
				if !allow[keyFor(source)] {
					e.event(Event{Kind: "clean_done", Message: "源包清理范围已变化，请重新确认清单"})
					return false
				}
			}
		}
		return count > 0
	}), nil
}

// CleanupPlan 分别列出文件与文件夹，具体候选范围由清理模式决定。
type CleanupPlan struct {
	Outputs []string `json:"outputs"`
	Sources []string `json:"sources"`
}

// CleanupPlan 保留旧入口语义：源包须有处理记录确认，不扩大到未分析包。
func (e *Engine) CleanupPlan(root string) (CleanupPlan, error) {
	outputs, err := e.CleanupCandidatesIn(root, true)
	if err != nil {
		return CleanupPlan{}, err
	}
	// 未开启「同时删除源日志包」时只列解压文件夹，源包保持不动。
	// WinUI 按 JSON 数组枚举清单，空源包列表也必须返回 []，不能序列化为 null。
	if !e.store.Config().CleanSources {
		return CleanupPlan{Outputs: outputs, Sources: []string{}}, e.rememberCleanupPreview(root, outputs)
	}
	sources, err := e.cleanupSources(outputs, root)
	if err == nil {
		err = e.rememberCleanupPreview(root, append(append([]string{}, outputs...), sources...))
	}
	return CleanupPlan{Outputs: outputs, Sources: sources}, err
}

func (e *Engine) cleanupSources(outputs []string, root string) ([]string, error) {
	sources := e.clientSources(root)
	seen := map[string]bool{}
	for _, p := range sources {
		seen[keyFor(p)] = true
	}
	records := e.store.Records()
	// 结果目录可能先被自动清理。把仍位于监控范围内的缺失输出加入核对，
	// 再从真实目录项恢复源包路径（不能把处理记录的大小写归一化键当作文件名）。
	roots, err := e.cleanupRoots(root)
	if err != nil {
		return nil, err
	}
	outputs = append([]string{}, outputs...)
	for source, record := range records {
		if !IsArchive(source) || record.Modified == 0 {
			continue
		}
		output := record.OutputDir
		if output == "" {
			output = analyzer.OutputDirectory(source, "")
		}
		if _, err := os.Lstat(output); !os.IsNotExist(err) {
			continue
		}
		for _, scope := range roots {
			if isWithin(scope, source) && isWithin(scope, output) &&
				!isWithin(filepath.Join(scope, "Temp"), source) &&
				!e.protected(output) && !e.sourceDirectoryProtected(output, false) {
				outputs = append(outputs, output)
				break
			}
		}
	}
	for _, output := range outputs {
		inside := false
		for _, scope := range roots {
			if keyFor(scope) != keyFor(output) && isWithin(scope, output) &&
				!isWithin(filepath.Join(scope, "Temp"), output) {
				inside = true
				break
			}
		}
		if !inside {
			continue
		}
		entries, err := os.ReadDir(filepath.Dir(output))
		if os.IsNotExist(err) {
			continue
		}
		if err != nil {
			return nil, fmt.Errorf("无法核对源日志包：%s：%w", output, err)
		}
		for _, entry := range entries {
			source := filepath.Join(filepath.Dir(output), entry.Name())
			if entry.IsDir() || !IsArchive(source) || keyFor(analyzer.OutputDirectory(source, "")) != keyFor(output) || seen[keyFor(source)] {
				continue
			}
			fi, statErr := os.Lstat(source)
			if statErr != nil || !fi.Mode().IsRegular() || checkPathWithoutLinks(source) != nil ||
				e.protected(source) || e.sourceDirectoryProtected(source, false) {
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
