package bridge

import (
	"os"
	"path/filepath"
	"strings"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

// 报告信息只在分析成功时捕获，并随历史保存。清理/外部替换不会让旧任务重新取得归属。
func (s *Server) refreshReports(cleaned []string) {
	var changed []Task
	s.mu.Lock()
	for _, task := range s.tasks {
		if task.ProcessingKind == "client_extract" || task.State != "succeeded" || task.OutputState == "unavailable" {
			continue
		}
		previous := task.ReportState
		path := filepath.Join(task.Output, "report", "report.html")
		info, err := monitor.ReadReportInfo(path)
		if os.IsNotExist(err) {
			if task.ReportState != "cleaned" {
				task.ReportState = "missing"
			}
			// 只清理最外层候选时，它包含的任务报告也随之删除。
			for _, output := range cleaned {
				rel, err := filepath.Rel(strings.ToLower(filepath.Clean(output)), strings.ToLower(filepath.Clean(task.Output)))
				if err == nil && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
					task.ReportState = "cleaned"
					break
				}
			}
		} else if task.ReportState != "updated" && (err != nil || task.ReportInfo == nil || info != *task.ReportInfo) {
			task.ReportState = "uncertain"
		}
		if previous != task.ReportState {
			changed = append(changed, task.snapshot())
		}
	}
	s.mu.Unlock()
	for _, task := range changed {
		s.send(message{Event: "task", Data: task})
	}
}
