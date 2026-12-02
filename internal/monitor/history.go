package monitor

import (
	"os"
	"path/filepath"
	"sort"
	"strings"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

// HistoryItem 是处理记录对应的最新目录结果。历史不恢复队列，也不删除去重记录；
// 输出是否可访问与分析状态独立，断盘和权限错误不能当作目录已经删除。
type HistoryItem struct {
	Source, Output, OutputState string
	Directory                   bool
	Record                      Record
}

func RecordOutput(source string, rec Record) string {
	if rec.OutputDir != "" {
		return filepath.Clean(rec.OutputDir)
	}
	if IsArchive(source) {
		return analyzer.ArchiveOutputDirectory(source)
	}
	return ""
}

// OutputState 直接核验已登记路径，不递归扫描日志；根卷不可访问时保留历史。
func OutputState(path string) string { return outputState(path, os.Stat) }

func outputState(path string, stat func(string) (os.FileInfo, error)) string {
	info, err := stat(path)
	if err == nil {
		if info.IsDir() {
			return "available"
		}
		return "missing"
	}
	if !os.IsNotExist(err) {
		return "unavailable"
	}
	root := filepath.VolumeName(path) + string(filepath.Separator)
	if info, rootErr := stat(root); rootErr != nil || !info.IsDir() {
		return "unavailable"
	}
	return "missing"
}

func (item HistoryItem) SortTime() float64 {
	if item.Record.ExtractedAt > 0 {
		return item.Record.ExtractedAt
	}
	return item.Record.Time
}

// History 按实际输出路径合并记录，最新处理状态和最后一次真实解压时间分别保留。
// 保护目录用的未处理记录不算历史；数量截断交给各展示入口，才能随时展开全部。
func (e *Engine) History() []HistoryItem {
	byOutput := map[string]HistoryItem{}
	for source, rec := range e.store.Records() {
		if rec.Client != nil && rec.Client.Kind != "extract" {
			continue
		}
		output := RecordOutput(source, rec)
		if !filepath.IsAbs(source) || !filepath.IsAbs(output) || rec.Time <= 0 {
			continue
		}
		key := keyFor(output)
		previous, exists := byOutput[key]
		extracted := max(previous.Record.ExtractedAt, rec.ExtractedAt)
		if !exists || rec.Time > previous.Record.Time || rec.Time == previous.Record.Time && keyFor(source) < keyFor(previous.Source) {
			actualSource := source
			if rec.Archive != nil {
				actualSource = rec.Archive.Path
			}
			if keyFor(source) == key {
				actualSource = output
			} else if derived := analyzer.ArchiveOutputDirectory(source); strings.EqualFold(derived, output) {
				// 记录的主键忽略大小写；实际输出保存原文件名，可据此还原历史显示名称。
				actualSource = output + source[len(derived):]
			}
			previous = HistoryItem{Source: actualSource, Output: output, Directory: keyFor(source) == key, Record: rec}
		}
		previous.Record.ExtractedAt = extracted
		byOutput[key] = previous
	}
	items := make([]HistoryItem, 0, len(byOutput))
	for _, item := range byOutput {
		item.OutputState = OutputState(item.Output)
		// 旧版本的处理记录没有报告归属字段，历史条目会一直停在「报告归属无法确认」，
		// 明明报告还在却打不开。这里用磁盘上的报告补回归属：合并时只保留该目录 Time
		// 最大的一条记录，所以补上的必定是该目录最新的成功结果，不会把被后续分析
		// 覆盖的报告算到旧记录头上；重新分析未完成时会有更新的记录占位，也不会命中。
		if item.Record.Client == nil && item.Record.Status == "ok" && item.Record.ReportInfo == nil && item.OutputState == "available" {
			if info, err := ReadReportInfo(filepath.Join(item.Output, "report", "report.html")); err == nil {
				item.Record.ReportInfo = &info
			}
		}
		items = append(items, item)
	}
	sort.Slice(items, func(i, j int) bool {
		if items[i].SortTime() == items[j].SortTime() {
			return keyFor(items[i].Output) < keyFor(items[j].Output)
		}
		return items[i].SortTime() > items[j].SortTime()
	})
	return items
}

// HideOutputs 对共享同一目录的所有来源一起保存隐藏标记，文件与清理保护信息保持原样。
func (s *Store) HideOutputs(outputs []string) error {
	wanted := map[string]bool{}
	for _, output := range outputs {
		wanted[keyFor(output)] = true
	}
	return s.UpdateRecords(func(records map[string]Record) {
		for source, rec := range records {
			if wanted[keyFor(RecordOutput(source, rec))] {
				rec.Hidden = true
				records[source] = rec
			}
		}
	})
}
