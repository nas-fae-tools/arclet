package monitor

import (
	"archive/zip"
	"context"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"time"
)

// ClientArtifacts 仅保存本地文件身份，复用处理记录；不保存凭据、不伪造分析报告资格。
type ClientArtifacts struct {
	Kind            string         `json:"kind"`
	Platform        string         `json:"platform,omitempty"`
	SourceInfo      *ReportInfo    `json:"source_info,omitempty"`
	ResultArchive   string         `json:"result_archive,omitempty"`
	ResultInfo      *ReportInfo    `json:"result_info,omitempty"`
	OutputIdentity  string         `json:"output_identity,omitempty"`
	Pending         bool           `json:"pending,omitempty"`
	PreviousOutputs []ClientOutput `json:"previous_outputs,omitempty"`
}

type ClientOutput struct {
	Path     string `json:"path"`
	Identity string `json:"identity"`
}

// 确认窗只传已有路径清单；核心记住预览时的身份，封住预览回复到用户点击确认之间的替换窗口。
type cleanupIdentity struct {
	Directory string
	File      *ReportInfo
}

func readCleanupIdentity(path string) (cleanupIdentity, error) {
	info, err := os.Lstat(path)
	if err != nil {
		return cleanupIdentity{}, err
	}
	if info.IsDir() {
		id, err := directoryIdentity(path)
		return cleanupIdentity{Directory: id}, err
	}
	file, err := clientFileInfo(path)
	return cleanupIdentity{File: file}, err
}

func (e *Engine) rememberCleanupPreview(root string, paths []string) error {
	return e.rememberCleanupPreviewContext(e.ctx, root, paths)
}

func (e *Engine) rememberCleanupPreviewContext(ctx context.Context, root string, paths []string) error {
	preview := map[string]cleanupIdentity{}
	for _, path := range paths {
		if err := ctx.Err(); err != nil {
			return err
		}
		identity, err := readCleanupIdentity(path)
		if err != nil {
			return fmt.Errorf("清理范围已变化，请重新确认清单")
		}
		preview[keyFor(path)] = identity
	}
	e.mu.Lock()
	defer e.mu.Unlock()
	if err := ctx.Err(); err != nil {
		return err
	}
	if e.cleanupPreviews == nil {
		e.cleanupPreviews = map[string]map[string]cleanupIdentity{}
	}
	e.cleanupPreviews[keyFor(root)] = preview
	return nil
}

func (e *Engine) validateCleanupPreview(root string, paths []string) error {
	e.mu.Lock()
	preview, known := e.cleanupPreviews[keyFor(root)]
	e.mu.Unlock()
	if !known {
		return nil
	} // 兼容旧入口直接传路径；执行阶段仍重新发现和校验。
	for _, path := range paths {
		expected, known := preview[keyFor(path)]
		actual, err := readCleanupIdentity(path)
		if os.IsNotExist(err) {
			continue
		} // 已消失的项目只缩小范围，不替用户加入其它路径。
		if !known || err != nil || actual.Directory != expected.Directory || (actual.File == nil) != (expected.File == nil) || actual.File != nil && *actual.File != *expected.File {
			return fmt.Errorf("清理目标的身份已变化，文件已保留，请重新确认清单")
		}
	}
	return nil
}

func clientDirectories(rec Record) []ClientOutput {
	if rec.Client == nil {
		return nil
	}
	return append(append([]ClientOutput{}, rec.Client.PreviousOutputs...), ClientOutput{rec.OutputDir, rec.Client.OutputIdentity})
}

func clientFileInfo(path string) (*ReportInfo, error) {
	info, err := ReadReportInfo(path)
	if err != nil {
		return nil, err
	}
	return &info, nil
}

// 云端本地工作与自动清理共享核心准入锁。先登记根保护，再下载/上传/解压，finally 等待工作结束后释放。
func (e *Engine) ClientActivity(root string, enabled bool) error {
	if !enabled {
		e.mu.Lock()
		delete(e.clientRoots, keyFor(root))
		e.mu.Unlock()
		return nil
	}
	if _, err := e.cleanupRoots(root); err != nil || root == "" {
		return fmt.Errorf("客户端处理目录不在监控清单中")
	}
	if err := checkPathWithoutLinks(root); err != nil {
		return err
	}
	e.cleanMu.Lock()
	defer e.cleanMu.Unlock()
	e.mu.Lock()
	defer e.mu.Unlock()
	if enabled && (e.cleaning || e.updatePreparing || e.ctx.Err() != nil) {
		return fmt.Errorf("正在清理、更新或停止服务，请完成后重试下载")
	}
	e.clientRoots[keyFor(root)] = true
	return nil
}

func (e *Engine) validateClientSource(source, platform string) error {
	if !filepath.IsAbs(source) || (!IsClientZip(source) && !strings.HasSuffix(strings.ToLower(source), ".xlog")) ||
		!slices.Contains([]string{"iOS", "安卓", "鸿蒙", "Windows", "macOS", "Linux", "PC"}, platform) {
		return fmt.Errorf("客户端产物信息无效")
	}
	inside := false
	for _, root := range e.store.Config().WatchDirs {
		if isWithin(root, source) && !isWithin(filepath.Join(root, "Temp"), source) && keyFor(root) != keyFor(source) {
			inside = true
			break
		}
	}
	if !inside {
		return fmt.Errorf("客户端产物不在监控目录中，已保留")
	}
	return nil
}

// ClientArtifactBegin 是本次明确处理的核验结果；旧记录本身不能为新同名文件授予产物资格。
type ClientArtifactBegin struct {
	ResetDecode   bool   `json:"reset_decode"`
	ResultArchive string `json:"result_archive"`
	Output        string `json:"output"`
}

func mobileArtifactName(source, path, base string) bool {
	return filepath.IsAbs(path) && keyFor(filepath.Dir(path)) == keyFor(filepath.Dir(source)) &&
		regexp.MustCompile(`^`+regexp.QuoteMeta(keyFor(base))+`(?: \([1-9][0-9]*\))?$`).MatchString(keyFor(path))
}

// 仅用户发起处理时调用。清理留下的旧身份可在所有旧产物确已消失后退役，
// 不能把不可访问当作不存在，也不能通过重复登记洗白仍存在的替换文件。
func (e *Engine) BeginClientArtifacts(source, platform string) (ClientArtifactBegin, error) {
	result := ClientArtifactBegin{}
	if err := e.validateClientSource(source, platform); err != nil {
		return result, err
	}
	if !slices.Contains([]string{"iOS", "安卓", "鸿蒙"}, platform) {
		return result, fmt.Errorf("仅移动端日志需要解密登记")
	}
	if err := checkPathWithoutLinks(source); err != nil {
		return result, fmt.Errorf("原包路径无法核验，文件已保留：%w", err)
	}
	e.cleanMu.Lock()
	defer e.cleanMu.Unlock()
	e.mu.Lock()
	active := false
	for root := range e.clientRoots {
		if isWithin(root, source) {
			active = true
			break
		}
	}
	unavailable := e.cleaning || e.updatePreparing || e.ctx.Err() != nil
	e.mu.Unlock()
	if !active || unavailable {
		return result, fmt.Errorf("客户端处理尚未就绪，请完成清理或恢复服务后重试")
	}
	info, err := clientFileInfo(source)
	if err != nil {
		return result, fmt.Errorf("原包不存在或身份无法确认，文件已保留：%w", err)
	}
	old := e.store.Records()[keyFor(source)]
	if old.Client != nil && old.Client.Kind != "mobile" {
		return result, fmt.Errorf("该原包已属于其它核心任务")
	}
	artifacts := &ClientArtifacts{Kind: "mobile", Platform: platform, SourceInfo: info, Pending: true}
	result.ResetDecode = old.Client == nil || old.Client.SourceInfo == nil || *old.Client.SourceInfo != *info
	if old.Client != nil {
		stem := clientOutput(source) + "-decoded"
		if len(old.Client.PreviousOutputs) > 0 || old.Client.ResultArchive != "" &&
			(!IsClientZip(old.Client.ResultArchive) || !mobileArtifactName(source, clientOutput(old.Client.ResultArchive), stem)) {
			return result, fmt.Errorf("旧解密结果记录无法核验，文件已保留")
		}
		outputBase := stem
		if old.Client.ResultArchive != "" {
			outputBase = clientOutput(old.Client.ResultArchive)
		}
		if old.OutputDir != "" && !mobileArtifactName(source, old.OutputDir, outputBase) {
			return result, fmt.Errorf("旧解密目录记录无法核验，文件已保留")
		}
		for _, path := range []string{old.Client.ResultArchive, old.OutputDir} {
			if path == "" {
				continue
			}
			if _, err := os.Lstat(path); os.IsNotExist(err) {
				continue
			} else if err != nil {
				return result, fmt.Errorf("旧解密产物暂不可访问，文件已保留：%w", err)
			}
			if err := checkPathWithoutLinks(path); err != nil {
				return result, fmt.Errorf("旧解密产物涉及链接，文件已保留")
			}
			if result.ResetDecode {
				return result, fmt.Errorf("原包已变化，旧解密产物仍存在；请保留旧文件并重新下载日志")
			}
			if path == old.Client.ResultArchive {
				actual, err := clientFileInfo(path)
				if err != nil {
					return result, fmt.Errorf("解密结果包暂不可访问，文件已保留：%w", err)
				}
				if old.Client.ResultInfo == nil || *actual != *old.Client.ResultInfo {
					return result, fmt.Errorf("解密结果包身份已变化，文件已保留")
				}
				result.ResultArchive, artifacts.ResultArchive, artifacts.ResultInfo = path, path, actual
			} else {
				identity, err := directoryIdentity(path)
				if err != nil {
					return result, fmt.Errorf("解密结果目录暂不可访问，文件已保留：%w", err)
				}
				if old.Client.OutputIdentity == "" || identity != old.Client.OutputIdentity {
					return result, fmt.Errorf("解密结果目录身份已变化，文件已保留")
				}
				result.Output, artifacts.OutputIdentity = path, identity
			}
		}
	}
	rec := Record{Time: timestamp(), Size: info.Size, Status: "client", OutputDir: result.Output, Client: artifacts}
	if result.Output != "" {
		rec.ExtractedAt = old.ExtractedAt
	}
	return result, e.store.Record(keyFor(source), rec)
}

// 旧 PC 只核验原包；移动端产物必须在监控根内、与原包同级且名称匹配。前端路径不授予删除资格。
func (e *Engine) RegisterClientArtifacts(source, archive, output, platform string, pending bool) error {
	if err := e.validateClientSource(source, platform); err != nil {
		return err
	}
	if slices.Contains([]string{"Windows", "macOS", "Linux", "PC"}, platform) {
		if archive != "" || output != "" || !IsClientZip(source) {
			return fmt.Errorf("PC 结果只能由核心解压任务登记")
		}
		e.cleanMu.Lock()
		defer e.cleanMu.Unlock()
		e.mu.Lock()
		defer e.mu.Unlock()
		if _, active := e.queued[keyFor(source)]; active {
			return nil
		}
		info, err := clientFileInfo(source)
		if err != nil {
			return fmt.Errorf("PC 原包不存在或身份无法确认，已保留")
		}
		old := e.store.Records()[keyFor(source)]
		if old.Client != nil && old.Client.SourceInfo != nil && *info != *old.Client.SourceInfo {
			return fmt.Errorf("PC 原包已替换，已保留")
		}
		if old.Client != nil && old.Client.Kind == "extract" {
			return nil
		}
		z, err := zip.OpenReader(source)
		if err != nil {
			return fmt.Errorf("PC 原包不是完整 ZIP，已保留")
		}
		z.Close()
		return e.store.Record(keyFor(source), Record{Time: timestamp(), Status: "client_download", Size: info.Size, Hidden: old.Hidden, Client: &ClientArtifacts{Kind: "download", Platform: platform, SourceInfo: info, Pending: pending}})
	}
	stem := clientOutput(source) + "-decoded"
	matchName := func(path, base string) bool {
		return mobileArtifactName(source, path, base)
	}
	if archive != "" && (!IsClientZip(archive) || !matchName(clientOutput(archive), stem)) {
		return fmt.Errorf("解密结果包路径与原包不匹配，已保留")
	}
	outputBase := stem
	if archive != "" {
		outputBase = clientOutput(archive)
	}
	if output != "" && !matchName(output, outputBase) {
		return fmt.Errorf("客户端结果目录与原包不匹配，已保留")
	}
	for _, path := range []string{source, archive, output} {
		if path == "" {
			continue
		}
		if _, err := os.Lstat(path); err == nil && checkPathWithoutLinks(path) != nil {
			return fmt.Errorf("客户端产物涉及链接，已保留")
		}
	}
	e.cleanMu.Lock()
	defer e.cleanMu.Unlock()

	e.mu.Lock()
	preparing := e.updatePreparing
	e.mu.Unlock()
	if preparing || e.ctx.Err() != nil {
		return fmt.Errorf("服务正在停止或更新，稍后重新核验客户端产物")
	}
	old := e.store.Records()[keyFor(source)]
	if old.Client != nil && old.Client.Kind != "mobile" {
		return fmt.Errorf("该原包已属于其它核心任务")
	}
	sourceInfo, err := clientFileInfo(source)
	if err != nil {
		if old.Client == nil || old.Client.SourceInfo == nil {
			return fmt.Errorf("原包不存在或身份无法确认，已保留客户端产物")
		}
		sourceInfo = old.Client.SourceInfo
	} else if old.Client != nil && old.Client.SourceInfo != nil && *sourceInfo != *old.Client.SourceInfo {
		return fmt.Errorf("客户端原包已替换，已保留旧产物")
	}
	artifacts := &ClientArtifacts{Kind: "mobile", Platform: platform, SourceInfo: sourceInfo, ResultArchive: archive, Pending: pending}
	if archive != "" {
		artifacts.ResultInfo, _ = clientFileInfo(archive)
	}
	if output != "" {
		artifacts.OutputIdentity, _ = directoryIdentity(output)
	}
	if old.Client != nil {
		if old.Client.ResultInfo != nil && keyFor(old.Client.ResultArchive) == keyFor(archive) && artifacts.ResultInfo != nil && *old.Client.ResultInfo != *artifacts.ResultInfo {
			return fmt.Errorf("解密结果包已替换，已保留")
		}
		if old.Client.OutputIdentity != "" && keyFor(old.OutputDir) == keyFor(output) && artifacts.OutputIdentity != "" && old.Client.OutputIdentity != artifacts.OutputIdentity {
			return fmt.Errorf("结果目录已替换，已保留")
		}
		if artifacts.ResultInfo == nil {
			artifacts.ResultInfo = old.Client.ResultInfo
		}
		if artifacts.OutputIdentity == "" {
			artifacts.OutputIdentity = old.Client.OutputIdentity
		}
	}
	rec := Record{Time: timestamp(), Status: "client", Size: sourceInfo.Size, OutputDir: output, Client: artifacts, Hidden: old.Hidden}
	if old.Client != nil {
		rec.ExtractedAt = old.ExtractedAt
	}
	if output != "" && artifacts.OutputIdentity != "" && rec.ExtractedAt == 0 {
		rec.ExtractedAt = timestamp()
	}
	return e.store.Record(keyFor(source), rec)
}

func (e *Engine) clientWithinRoots(path, root string) bool {
	roots, err := e.cleanupRoots(root)
	if err != nil || !filepath.IsAbs(path) {
		return false
	}
	for _, scope := range roots {
		if keyFor(path) != keyFor(scope) && isWithin(scope, path) && !isWithin(filepath.Join(scope, "Temp"), path) {
			return true
		}
	}
	return false
}

func (e *Engine) clientOutputs(root string, all bool) []string {
	result := []string{}
	cutoff := time.Now().Add(-time.Duration(e.store.Config().CleanDays) * 24 * time.Hour)
	for _, rec := range e.store.Records() {
		if rec.Client == nil || rec.Client.Pending {
			continue
		}
		for _, output := range clientDirectories(rec) {
			if output.Identity == "" || !e.clientWithinRoots(output.Path, root) {
				continue
			}
			identity, err := directoryIdentity(output.Path)
			if err != nil || identity != output.Identity || e.protected(output.Path) || e.sourceDirectoryProtected(output.Path, all) || e.watchDirectory(output.Path) {
				continue
			}
			fi, err := os.Stat(output.Path)
			if err == nil && (all || fi.ModTime().Before(cutoff)) {
				result = append(result, output.Path)
			}
		}
	}
	return result
}

func (e *Engine) clientSources(root string) []string {
	result := []string{}
	for source, rec := range e.store.Records() {
		if rec.Client == nil || rec.Client.Pending {
			continue
		}
		for _, item := range []struct {
			path string
			info *ReportInfo
		}{{source, rec.Client.SourceInfo}, {rec.Client.ResultArchive, rec.Client.ResultInfo}} {
			if item.info == nil || !e.clientWithinRoots(item.path, root) || e.protected(item.path) || e.sourceDirectoryProtected(item.path, false) {
				continue
			}
			actual, err := clientFileInfo(item.path)
			if err == nil && *actual == *item.info {
				result = append(result, item.path)
			}
		}
	}
	return result
}

// 返回已登记客户端路径的当前身份资格，避免被同名的新目录或文件借用旧记录。
func (e *Engine) clientOutputEligible(path string) bool {
	known := false
	identity, err := directoryIdentity(path)
	for _, rec := range e.store.Records() {
		for _, output := range clientDirectories(rec) {
			if keyFor(output.Path) != keyFor(path) {
				continue
			}
			known = true
			if !rec.Client.Pending && output.Identity != "" && err == nil && identity == output.Identity {
				return true
			}
		}
	}
	return !known // NAS 目标继续由既有发现规则核定。
}

// 处理记录也用于排除结果目录与解密结果包；原包被清理后，内层压缩包仍不能自动入队。
func (e *Engine) IsClientArtifactPath(path string) bool {
	for source, rec := range e.store.Records() {
		if rec.Client == nil {
			continue
		}
		// 移动端在上传前已登记原包；解密 ZIP 发布和登记之间也不能被监控当成新的 PC 输入。
		if rec.Client.Kind == "mobile" {
			if keyFor(source) == keyFor(path) {
				return true
			}
			if IsClientZip(path) && keyFor(filepath.Dir(source)) == keyFor(filepath.Dir(path)) && regexp.MustCompile(`^`+regexp.QuoteMeta(keyFor(clientOutput(source)+"-decoded"))+`(?: \([1-9][0-9]*\))?\.zip$`).MatchString(keyFor(path)) {
				return true
			}
		}
		if rec.Client.ResultArchive != "" && keyFor(rec.Client.ResultArchive) == keyFor(path) {
			return true
		}
		for _, out := range clientDirectories(rec) {
			if out.Path != "" && isWithin(out.Path, path) {
				return true
			}
		}
	}
	return false
}

// 崩溃可能发生在结果发布后、登记前。待继续的移动端记录也保护严格派生的结果名，不能扩大到整个监控目录。
func pendingMobileDerived(source, path string) bool {
	base := clientOutput(source) + "-decoded"
	if isWithin(path, base) {
		return true
	}
	relative, err := filepath.Rel(filepath.Dir(source), path)
	if err != nil || !filepath.IsLocal(relative) {
		return false
	}
	name := strings.Split(relative, string(filepath.Separator))[0]
	return regexp.MustCompile(`^` + regexp.QuoteMeta(strings.ToLower(filepath.Base(base))) + `(?: \([1-9][0-9]*\)){0,2}(?:\.zip)?$`).MatchString(strings.ToLower(name))
}
