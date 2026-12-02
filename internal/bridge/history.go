package bridge

import (
	"fmt"
	"path/filepath"
	"strings"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

func outputKey(path string) string { return strings.ToLower(filepath.Clean(path)) }

// forgetCleanedOutputs 只在实际删除范围内核对已结束任务。被折叠的失败和中断也需移除，
// 否则最新行消失后旧行会重新出现；源包、去重记录、活动任务及待重试任务仍保留。
func (s *Server) forgetCleanedOutputs(outputs []string) {
	var removed []string
	s.mu.Lock()
	for id, task := range s.tasks {
		if task.State == "waiting" || task.State == "running" || task.waitingRetry {
			continue
		}
		for _, output := range outputs {
			rel, err := filepath.Rel(outputKey(output), outputKey(task.Output))
			if err == nil && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator)) && monitor.OutputState(task.Output) == "missing" {
				delete(s.tasks, id)
				removed = append(removed, id)
				break
			}
		}
	}
	s.mu.Unlock()
	for _, id := range removed {
		s.send(message{Event: "removed", Data: id})
	}
}

// refreshHistory 合并已登记结果与本次任务，只移除确认缺失或被隐藏的历史结果，保留去重记录。
// 失败、等待和处理中任务在核心保持独立，由前端按输出目录聚合展示；历史事件不触发自动打开。
func (s *Server) refreshHistory() {
	if !s.initialized {
		return
	}
	s.historyMu.Lock()
	defer s.historyMu.Unlock()
	items := s.engine.History()
	byOutput := make(map[string]monitor.HistoryItem, len(items))
	states := map[string]string{}
	for _, item := range items {
		key := outputKey(item.Output)
		byOutput[key], states[key] = item, item.OutputState
	}
	s.mu.Lock()
	outputs := []string{}
	for _, task := range s.tasks {
		if _, known := states[outputKey(task.Output)]; !known && (task.Historical || task.State == "succeeded") {
			outputs = append(outputs, task.Output)
		}
	}
	s.mu.Unlock()
	for _, output := range outputs {
		states[outputKey(output)] = monitor.OutputState(output)
	}
	var removed []string
	var changed []Task
	s.mu.Lock()
	latest := map[string]*Task{}
	for _, task := range s.tasks {
		if task.State != "succeeded" {
			continue
		}
		key := outputKey(task.Output)
		previous := latest[key]
		if previous == nil || task.Time.After(previous.Time) || task.Time.Equal(previous.Time) && task.ID > previous.ID {
			latest[key] = task
		}
	}
	represented := map[string]bool{}
	for id, task := range s.tasks {
		key := outputKey(task.Output)
		item := byOutput[key]
		result := task.Historical || task.State == "succeeded"
		if result && (states[key] == "missing" || item.Record.Hidden || task.State == "succeeded" && latest[key] != task) {
			delete(s.tasks, id)
			removed = append(removed, id)
			continue
		}
		represented[key] = true
		if state := states[key]; state != "" && state != task.OutputState {
			task.OutputState = state
			changed = append(changed, task.snapshot())
		}
	}
	for _, item := range items {
		if represented[outputKey(item.Output)] || item.Record.Hidden || item.OutputState == "missing" {
			continue
		}
		s.historySeq++
		task := &Task{ID: fmt.Sprintf("history-%d-%d", time.Now().UnixNano(), s.historySeq), Source: item.Source,
			DeviceSerial: item.Record.DeviceSerial,
			Output:       item.Output, Directory: item.Directory, Historical: true, OutputState: item.OutputState,
			Time: time.Unix(0, int64(item.Record.Time*1e9)), State: "succeeded", ReportState: "uncertain", ReportInfo: item.Record.ReportInfo, store: s.store}
		if item.Record.Client != nil {
			task.ProcessingKind = "client_extract"
			task.LogTypeLabel = item.Record.Client.Platform
			task.ReportState = "none"
			task.Stage = "已解压"
		}
		if item.Record.ExtractedAt > 0 {
			at := time.Unix(0, int64(item.Record.ExtractedAt*1e9))
			task.ExtractedAt = &at
		}
		if item.Record.Status == "ok" {
			if task.ReportInfo != nil {
				task.ReportState = "available"
			}
		} else if item.Record.Status == "running" {
			task.State, task.Error = "interrupted", "此前分析未完成，可重新分析。"
		} else {
			task.State, task.Error = "failed", "此前分析失败，详细原因请查看运行日志。"
		}
		s.tasks[task.ID] = task
		changed = append(changed, task.snapshot())
	}
	s.mu.Unlock()
	for _, id := range removed {
		s.send(message{Event: "removed", Data: id})
	}
	for _, task := range changed {
		s.send(message{Event: "task", Data: task})
	}
}
