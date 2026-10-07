package bridge

import (
	"os"
	"path/filepath"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

// 报告信息只在本次任务成功时记录。清理/外部替换不会让旧任务重新取得归属。
func (s *Server) refreshReports(cleaned []string) {
	var changed []Task
	s.mu.Lock()
	for _, task := range s.tasks {
		if task.State != "succeeded" {
			continue
		}
		previous := task.ReportState
		path := filepath.Join(task.Output, "report", "report.html")
		info, err := monitor.ReadReportInfo(path)
		if os.IsNotExist(err) {
			if contains(cleaned, task.Output) {
				task.ReportState = "cleaned"
			} else if task.ReportState != "cleaned" {
				task.ReportState = "missing"
			}
		} else if task.ReportState != "updated" && (err != nil || task.ReportInfo == nil || info != *task.ReportInfo) {
			task.ReportState = "uncertain"
		}
		if previous != task.ReportState {
			changed = append(changed, *task)
		}
	}
	s.mu.Unlock()
	for _, task := range changed {
		s.send(message{Event: "task", Data: task})
	}
}
