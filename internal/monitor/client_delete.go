package monitor

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

// 预览只公开路径和角色。执行使用核心保留的身份，当前输出与同一原包的历次输出分开。
type ClientDeleteTarget struct {
	Path      string `json:"path"`
	Role      string `json:"role"`
	file      ReportInfo
	directory string
}

type ClientDeletePlan struct {
	Source  string               `json:"-"`
	Output  string               `json:"-"`
	Targets []ClientDeleteTarget `json:"targets"`
}

func (target ClientDeleteTarget) verify() error {
	if target.directory != "" {
		actual, err := directoryIdentity(target.Path)
		if err != nil {
			return fmt.Errorf("目录暂不可访问或包含链接：%s：%w", target.Path, err)
		}
		if actual == target.directory {
			return nil
		}
	} else if actual, err := ReadReportInfo(target.Path); err != nil {
		return fmt.Errorf("文件暂不可访问或包含链接：%s：%w", target.Path, err)
	} else if actual == target.file {
		return nil
	}
	return fmt.Errorf("文件身份已变化或暂不可访问，请重新核对：%s", target.Path)
}

func (e *Engine) PreviewClientDelete(source string) (ClientDeletePlan, error) {
	plan := ClientDeletePlan{Source: source, Targets: []ClientDeleteTarget{}}
	records := e.store.Records()
	record := records[keyFor(source)]
	plan.Output = record.OutputDir
	client := record.Client
	if !filepath.IsAbs(source) || client == nil || client.Pending || client.SourceInfo == nil || (!IsClientZip(source) && !strings.HasSuffix(strings.ToLower(source), ".xlog")) {
		return plan, fmt.Errorf("当前客户端文件尚未完成登记或等待重试，请完成处理后再删除")
	}
	base := clientOutput(source)
	switch client.Kind {
	case "mobile":
		base += "-decoded"
	case "extract", "download":
	default:
		return plan, fmt.Errorf("客户端处理类型无法核验")
	}
	candidates := []ClientDeleteTarget{{Path: source, Role: "source", file: *client.SourceInfo}}
	if client.ResultArchive != "" {
		if client.Kind != "mobile" || client.ResultInfo == nil || !IsClientZip(client.ResultArchive) || !mobileArtifactName(source, clientOutput(client.ResultArchive), base) {
			return plan, fmt.Errorf("解密结果包归属无法核验")
		}
		candidates = append(candidates, ClientDeleteTarget{Path: client.ResultArchive, Role: "archive", file: *client.ResultInfo})
		base = clientOutput(client.ResultArchive)
	}
	if record.OutputDir != "" {
		if client.OutputIdentity == "" || !mobileArtifactName(source, record.OutputDir, base) {
			return plan, fmt.Errorf("处理结果目录归属无法核验")
		}
		candidates = append(candidates, ClientDeleteTarget{Path: record.OutputDir, Role: "output", directory: client.OutputIdentity})
	}
	for _, target := range candidates {
		if _, err := os.Lstat(target.Path); os.IsNotExist(err) {
			continue
		} else if err != nil {
			return plan, err
		}
		if err := target.verify(); err != nil {
			return plan, err
		}
		if e.protected(target.Path) || e.watchDirectory(target.Path) || e.sourceDirectoryProtected(target.Path, false) {
			return plan, fmt.Errorf("文件正在使用或属于受保护目录：%s", target.Path)
		}
		for other, rec := range records {
			owned := []string{}
			if other != keyFor(source) {
				owned = append(owned, other, rec.OutputDir)
				if rec.Archive != nil {
					owned = append(owned, rec.Archive.Path, rec.Archive.Original)
				}
				if rec.Client != nil {
					owned = append(owned, rec.Client.ResultArchive)
				}
			}
			if rec.Client != nil {
				for _, previous := range rec.Client.PreviousOutputs {
					owned = append(owned, previous.Path)
				}
			}
			for _, path := range owned {
				if path != "" && (isWithin(path, target.Path) || isWithin(target.Path, path)) {
					return plan, fmt.Errorf("文件范围与其它处理记录重叠：%s", target.Path)
				}
			}
		}
		plan.Targets = append(plan.Targets, target)
	}
	return plan, nil
}

func (p ClientDeletePlan) selected(scope int) []ClientDeleteTarget {
	return slices.DeleteFunc(slices.Clone(p.Targets), func(target ClientDeleteTarget) bool {
		return scope == 0 && target.Role != "source" || scope == 1 && target.Role == "source"
	})
}

func (e *Engine) DeleteClientSelection(plan ClientDeletePlan, scope int) ([]string, error) {
	if scope < 0 || scope > 2 || len(plan.selected(scope)) == 0 {
		return nil, fmt.Errorf("请选择有效的客户端文件范围")
	}
	if !e.opMu.TryLock() {
		return nil, fmt.Errorf("正在分析或清理，请稍后重试")
	}
	defer e.opMu.Unlock()
	if !e.cleanMu.TryLock() {
		return nil, fmt.Errorf("文件操作正在进行，请稍后重试")
	}
	defer e.cleanMu.Unlock()
	e.mu.Lock()
	busy := e.cleaning || e.updatePreparing || len(e.archivePaths) > 0 || e.ctx.Err() != nil
	e.mu.Unlock()
	if busy {
		return nil, fmt.Errorf("正在清理、归档、更新或停止服务，请稍后重试")
	}
	current, err := e.PreviewClientDelete(plan.Source)
	if err != nil {
		return nil, err
	}
	selected := plan.selected(scope)
	if !slices.Equal(selected, current.selected(scope)) {
		return nil, fmt.Errorf("删除清单已变化，请重新确认")
	}
	for _, target := range selected {
		if target.directory == "" {
			continue
		}
		// 在删除整组任何一项前检查目录内容。WalkDir 不跟随链接，目录联接也必须保留。
		err := filepath.WalkDir(target.Path, func(path string, entry os.DirEntry, err error) error {
			if err != nil {
				return err
			}
			if entry.Type()&(os.ModeSymlink|os.ModeIrregular) != 0 {
				return fmt.Errorf("目录内含链接或特殊文件，已保留：%s", path)
			}
			return e.ctx.Err()
		})
		if err != nil {
			return nil, err
		}
	}
	removed := []string{}
	// 先删解压目录，再删解密 ZIP，最后删原包。遇到文件占用时优先保留可重新处理的输入。
	slices.Reverse(selected)
	for index, target := range selected {
		e.mu.Lock()
		if e.protectedLocked(target.Path) {
			err = fmt.Errorf("文件正在使用")
		} else {
			e.deleting = target.Path
		}
		e.mu.Unlock()
		if err == nil {
			err = target.verify()
		}
		if err == nil {
			if target.directory != "" {
				err = os.RemoveAll(target.Path)
			} else {
				err = os.Remove(target.Path)
			}
		}
		e.mu.Lock()
		e.deleting = ""
		e.mu.Unlock()
		if err != nil {
			if target.directory != "" {
				err = fmt.Errorf("目录未完整移除，部分内容可能已删除：%w", err)
			}
			remaining := []string{}
			for _, pending := range selected[index:] {
				remaining = append(remaining, pending.Path)
			}
			return removed, fmt.Errorf("删除未完成（%w）。已删除 %d 项：%s。请核对剩余路径：%s", err, len(removed), strings.Join(removed, "、"), strings.Join(remaining, "、"))
		}
		removed = append(removed, target.Path)
		e.store.Logger.Print("已删除客户端文件：" + target.Path)
	}
	return removed, nil
}
