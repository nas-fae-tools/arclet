package bridge

import (
	"context"
	"fmt"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

func (s *Server) taskLogDirectory(ctx context.Context, ids []string) (any, error) {
	if len(ids) != 1 {
		return nil, fmt.Errorf("请选择一项已完成的固件日志")
	}
	s.mu.Lock()
	task := s.tasks[ids[0]]
	if task == nil || task.State != "succeeded" || task.waitingRetry || task.ProcessingKind == "client_extract" {
		s.mu.Unlock()
		return nil, fmt.Errorf("任务尚无可用的固件日志目录")
	}
	output := task.Output
	s.mu.Unlock()
	path, err := monitor.ResolveLogDirectory(ctx, output)
	if err != nil {
		return nil, err
	}
	return map[string]string{"path": path}, nil
}
