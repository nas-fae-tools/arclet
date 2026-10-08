package bridge

import (
	"fmt"
	"path/filepath"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

// 新核心只接收当前前端内存中的任务，重新登记受保护的输入和删除资格。
// 输出必须由源路径推导；活动任务降为中断，不恢复队列，也不从磁盘恢复历史。
func (s *Server) restoreTask(previous *Task) (*Task, error) {
	if !s.initialized || previous == nil || previous.ID == "" || !filepath.IsAbs(previous.Source) ||
		(!previous.Directory && !monitor.IsArchive(previous.Source)) {
		return nil, fmt.Errorf("恢复任务信息无效，请重新选择输入")
	}
	task := *previous
	task.started = time.Time{}
	expected := task.Source
	if !task.Directory {
		expected = analyzer.OutputDirectory(task.Source, "")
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
	s.mu.Unlock()
	if task.Directory {
		s.engine.ProtectSourceDirectory(task.Source)
	}
	s.refreshReports(nil)
	s.mu.Lock()
	copy := s.tasks[task.ID].snapshot()
	s.mu.Unlock()
	return &copy, nil
}
