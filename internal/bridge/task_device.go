package bridge

import (
	"context"
	"fmt"
)

// taskDevice 只读核心登记的任务，不接受前端指定任意本地路径。
func (s *Server) taskDevice(ctx context.Context, ids []string) (any, error) {
	if len(ids) != 1 {
		return nil, fmt.Errorf("请选择一条日志查询云端日志")
	}
	s.mu.Lock()
	t := s.tasks[ids[0]]
	if t == nil {
		s.mu.Unlock()
		return nil, fmt.Errorf("任务不存在，请刷新日志列表后重试")
	}
	task := *t
	s.mu.Unlock()
	serial := task.DeviceSerial
	if serial == "" {
		if task.State == "running" || task.State == "waiting" || task.waitingRetry {
			return nil, fmt.Errorf("日志正在处理，暂时无法读取设备序列号，请输入后查询")
		}
		var err error
		output := task.Output
		if task.State != "succeeded" && !task.Directory {
			// 失败原包可能尚未解压；旧输出不能证明本次原包的设备身份。
			output = ""
		}
		serial, err = s.engine.ResolveDeviceSerial(ctx, task.Source, output)
		if err != nil {
			return nil, err
		}
	}
	return struct {
		Serial string `json:"device_serial"`
	}{serial}, nil
}
