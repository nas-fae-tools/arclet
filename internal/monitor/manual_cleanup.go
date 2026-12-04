package monitor

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"sort"
)

// ManualCleanupPlan 复用扫描发现的日志包，不依赖成功记录或旧 clean_sources 开关。
// 预览身份只存在于会话；执行仍重新核对资格，不能把路径清单作为删除授权。
func (e *Engine) ManualCleanupPlan(ctx context.Context, root string, archives []string) (CleanupPlan, error) {
	if err := e.manualCleanupRoot(root); err != nil {
		return CleanupPlan{}, err
	}
	outputs, err := e.cleanupCandidatesIn(ctx, root, true)
	if err != nil {
		return CleanupPlan{}, err
	}
	plan := CleanupPlan{Outputs: []string{}, Sources: []string{}}
	for _, path := range outputs {
		if err := ctx.Err(); err != nil {
			return CleanupPlan{}, err
		}
		if e.manualCleanupEligible(root, path, true) {
			plan.Outputs = append(plan.Outputs, path)
		}
	}
	clients := e.clientSources(root)
	clientSet := map[string]bool{}
	for _, path := range clients {
		clientSet[keyFor(path)] = true
	}
	registered := e.store.Records()
	seen := map[string]bool{}
	for _, path := range append(append([]string{}, archives...), clients...) {
		if err := ctx.Err(); err != nil {
			return CleanupPlan{}, err
		}
		if !seen[keyFor(path)] && e.manualCleanupEligible(root, path, false) &&
			(clientSet[keyFor(path)] || registered[keyFor(path)].Client == nil && !e.IsClientArtifactPath(path) &&
				!insideOutputDirectory(root, path) && IsLogArchive(path)) {
			seen[keyFor(path)] = true
			plan.Sources = append(plan.Sources, path)
		}
	}
	if err := ctx.Err(); err != nil {
		return CleanupPlan{}, err
	}
	if err := e.manualCleanupRoot(root); err != nil {
		return CleanupPlan{}, err
	}
	err = e.rememberCleanupPreviewContext(ctx, root, append(append([]string{}, plan.Outputs...), plan.Sources...))
	return plan, err
}

func (e *Engine) manualCleanupRoot(root string) error {
	if root == "" {
		return fmt.Errorf("请选择一个监控文件夹后重新确认清理")
	}
	if _, err := e.cleanupRoots(root); err != nil {
		return err
	}
	info, err := os.Lstat(root)
	if err != nil || !info.IsDir() || checkPathWithoutLinks(root) != nil {
		return fmt.Errorf("监控文件夹不可访问或涉及链接，请恢复后重新确认清理")
	}
	return nil
}

func (e *Engine) manualCleanupEligible(root, path string, directory bool) bool {
	if !e.clientWithinRoots(path, root) || checkPathWithoutLinks(path) != nil ||
		e.watchDirectory(path) || e.sourceDirectoryProtected(path, directory) || e.protected(path) {
		return false
	}
	info, err := os.Lstat(path)
	if err != nil || directory != info.IsDir() || !directory && !info.Mode().IsRegular() {
		return false
	}
	e.mu.Lock()
	archiving := false
	for _, active := range e.archivePaths {
		if isWithin(active, path) || isWithin(path, active) {
			archiving = true
			break
		}
	}
	e.mu.Unlock()
	if archiving {
		return false
	}
	// 未完成归档的原包、副本和包含它们的目录，均须通过归档恢复流程处理。
	for _, rec := range e.store.Records() {
		if a := rec.Archive; a != nil && !a.Completed {
			for _, archived := range []string{a.Original, a.Path} {
				if archived != "" && (isWithin(path, archived) || isWithin(archived, path)) {
					return false
				}
			}
		}
	}
	return !directory || e.clientOutputEligible(path)
}

func sameCleanupIdentity(actual, expected cleanupIdentity) bool {
	return actual.Directory == expected.Directory && (actual.File == nil) == (expected.File == nil) &&
		(actual.File == nil || *actual.File == *expected.File)
}

// CleanManual 只执行预览中的所选类别，不重新扩大清单；新到达的包和结果始终保留。
// 与旧清理共用生命周期和操作锁，停止服务会等待删除结束，队列准入也继续保护删除中的路径。
func (e *Engine) CleanManual(root string, selected []string) (bool, error) {
	if err := e.manualCleanupRoot(root); err != nil {
		return false, err
	}
	e.mu.Lock()
	preview, known := e.cleanupPreviews[keyFor(root)]
	confirmed := map[string]cleanupIdentity{}
	paths := []string{}
	for _, path := range selected {
		id, ok := preview[keyFor(path)]
		if !ok {
			e.mu.Unlock()
			return false, fmt.Errorf("清理清单无效，请重新预览确认")
		}
		if _, duplicate := confirmed[keyFor(path)]; !duplicate {
			confirmed[keyFor(path)] = id
			paths = append(paths, filepath.Clean(path))
		}
	}
	e.mu.Unlock()
	if !known || len(paths) == 0 {
		return false, fmt.Errorf("请先预览并选择需要清理的类别")
	}
	// 先清结果再清旁边源包，保留依赖同名包识别结果目录的既有资格。
	sort.SliceStable(paths, func(i, j int) bool {
		return confirmed[keyFor(paths[i])].Directory != "" && confirmed[keyFor(paths[j])].Directory == ""
	})
	// 在接受请求前拒绝已经变化的目标；锁内执行时仍会再次核对整个批次。
	if err := e.checkManualCleanup(root, paths, confirmed, false); err != nil {
		return false, err
	}
	e.cleanMu.Lock()
	e.mu.Lock()
	preparing := e.updatePreparing
	e.mu.Unlock()
	if e.cleaning || preparing || e.ctx.Err() != nil {
		e.cleanMu.Unlock()
		return false, nil
	}
	e.cleaning = true
	e.wg.Add(1)
	e.cleanMu.Unlock()
	go func() {
		defer e.wg.Done()
		defer func() { e.cleanMu.Lock(); e.cleaning = false; e.cleanMu.Unlock() }()
		e.opMu.Lock()
		defer e.opMu.Unlock()
		if err := e.checkManualCleanup(root, paths, confirmed, true); err != nil {
			e.event(Event{Kind: "clean_done", Message: err.Error()})
			return
		}
		outputs, removed := []string{}, []string{}
		retained, failures := 0, 0
		for _, path := range paths {
			expected := confirmed[keyFor(path)]
			actual, err := readCleanupIdentity(path)
			if e.ctx.Err() != nil || e.manualCleanupRoot(root) != nil || err != nil ||
				!sameCleanupIdentity(actual, expected) || !e.manualCleanupEligible(root, path, expected.Directory != "") {
				retained++
				continue
			}
			e.mu.Lock()
			if e.protectedLocked(path) {
				e.mu.Unlock()
				retained++
				continue
			}
			e.deleting = path
			e.mu.Unlock()
			if expected.Directory != "" {
				err = os.RemoveAll(path)
			} else {
				err = os.Remove(path)
			}
			e.mu.Lock()
			e.deleting = ""
			e.mu.Unlock()
			if err != nil {
				failures++
				e.message("清理失败，请检查占用或权限：" + path + "；" + err.Error())
				continue
			}
			removed = append(removed, path)
			if expected.Directory != "" {
				outputs = append(outputs, path)
			}
			e.store.Logger.Print("已手动清理：" + path)
		}
		summary := fmt.Sprintf("清理完成：%d 个日志包、%d 个解压结果；%d 项保留或已不存在，%d 项失败", len(removed)-len(outputs), len(outputs), retained, failures)
		e.message(summary)
		e.event(Event{Kind: "client_artifacts_removed", Paths: removed})
		e.event(Event{Kind: "clean_done", Paths: outputs, Message: summary})
	}()
	return true, nil
}

func (e *Engine) checkManualCleanup(root string, paths []string, confirmed map[string]cleanupIdentity, inspectContents bool) error {
	if err := e.manualCleanupRoot(root); err != nil {
		return err
	}
	for _, path := range paths {
		expected := confirmed[keyFor(path)]
		actual, err := readCleanupIdentity(path)
		if os.IsNotExist(err) {
			continue
		}
		if err != nil || !sameCleanupIdentity(actual, expected) || !e.manualCleanupEligible(root, path, expected.Directory != "") {
			return fmt.Errorf("清理目标的身份或使用状态已变化，文件已保留，请重新确认清单")
		}
		if inspectContents && expected.Directory != "" {
			// 不递归穿透结果中的链接或特殊文件；发现异常时首项删除前就拒绝整批。
			if err := filepath.WalkDir(path, func(p string, entry os.DirEntry, err error) error {
				if err != nil {
					return err
				}
				if entry.Type()&(os.ModeSymlink|os.ModeIrregular) != 0 {
					return fmt.Errorf("目录内含链接或特殊文件：%s", p)
				}
				return e.ctx.Err()
			}); err != nil {
				return fmt.Errorf("清理目录无法安全核对，已保留，请重新确认：%w", err)
			}
		}
	}
	return nil
}
