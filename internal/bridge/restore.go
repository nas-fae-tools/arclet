package bridge

import (
	"fmt"
	"path/filepath"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

// 新核心只接收当前前端内存中的任务，重新登记受保护的输入和删除资格。
// 输出继续核对来源；活动任务降为中断，不恢复队列，按目录合并初始化恢复的历史。
func (s *Server) restoreTask(previous *Task) (*Task, error) {
	if !s.initialized || previous == nil || previous.ID == "" || !filepath.IsAbs(previous.Source) ||
		(!previous.Directory && !monitor.IsInputArchive(previous.Source)) {
		return nil, fmt.Errorf("恢复任务信息无效，请重新选择输入")
	}
	task := *previous
	// 设备身份由核心处理记录或本地设备信息提供，不信任前端恢复的值。
	task.DeviceSerial = ""
	task.ProcessingKind = ""
	task.LogTypeLabel = ""
	if !task.Directory && monitor.IsClientZip(task.Source) {
		task.ProcessingKind = "client_extract"
		task.LogTypeLabel = monitor.ClientZipType(task.Source)
	}
	if rec, exists := s.store.Records()[outputKey(task.Source)]; exists {
		task.DeviceSerial = rec.DeviceSerial
		if rec.Client != nil && rec.Client.Kind == "extract" {
			task.ProcessingKind = "client_extract"
			task.LogTypeLabel = rec.Client.Platform
		}
	}
	task.store = s.store
	task.waitingRetry, task.archiveBlocked = false, false
	task.ArchiveState, task.ArchiveHint, task.CanArchive = "", "", false
	task.started = time.Time{}
	task.retained = true
	expected := task.Source
	if !task.Directory {
		expected = analyzer.ArchiveOutputDirectory(task.Source)
		if current, rec, ok := s.store.ArchiveRecord(task.Source); ok {
			task.Source = current
			expected = monitor.RecordOutput(current, rec)
		}
	}
	if task.ProcessingKind == "client_extract" {
		expected = task.Source[:len(task.Source)-4]
		if rec, exists := s.store.Records()[outputKey(task.Source)]; exists && rec.Client != nil && rec.Client.Kind == "extract" {
			expected = monitor.RecordOutput(task.Source, rec)
		}
		task.ReportState = "none"
		task.ReportInfo = nil
	}
	if task.Historical {
		if rec, exists := s.store.Records()[outputKey(task.Source)]; exists {
			expected = monitor.RecordOutput(task.Source, rec)
		}
	}
	if !contains([]string{expected}, task.Output) {
		return nil, fmt.Errorf("恢复任务的输出路径不匹配，已保留文件")
	}
	switch task.State {
	case "waiting", "running", "interrupted":
		task.State, task.Stage = "interrupted", ""
	case "succeeded", "failed":
	default:
		return nil, fmt.Errorf("恢复任务状态无效")
	}
	s.mu.Lock()
	if _, exists := s.tasks[task.ID]; exists {
		s.mu.Unlock()
		return nil, fmt.Errorf("恢复任务编号重复")
	}
	s.tasks[task.ID] = &task
	var replaced []string
	for id, existing := range s.tasks {
		if existing != &task && existing.Historical && !existing.retained && contains([]string{task.Output}, existing.Output) {
			delete(s.tasks, id)
			replaced = append(replaced, id)
		}
	}
	s.mu.Unlock()
	for _, id := range replaced {
		s.send(message{Event: "removed", Data: id})
	}
	if task.Directory {
		s.engine.ProtectSourceDirectory(task.Source)
	}
	s.refreshReports(nil)
	s.mu.Lock()
	copy := s.tasks[task.ID].snapshot()
	s.mu.Unlock()
	return &copy, nil
}
