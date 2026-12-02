package bridge

import (
	"context"
	"fmt"
	"os"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

// archiveStatus 只形成展示快照；执行资格仍由引擎重新核对活动队列与持久记录。
// 不在任务锁内获取引擎锁，避免排队事件持有引擎锁时产生反向锁序。
func (t *Task) archiveStatus() (bool, string, string) {
	if t.ProcessingKind == "client_extract" {
		return false, "", "客户端原包不提供 NAS 归档"
	}
	if t.ArchiveState == "copying" {
		return false, "copying", "正在归档原包"
	}
	if t.State == "failed" {
		return false, "", "分析失败，无法归档"
	}
	if t.State == "waiting" || t.State == "running" || t.waitingRetry || t.archiveBlocked {
		return false, "", "任务正在排队、处理或等待重试"
	}
	if t.store == nil {
		return false, "", "归档服务尚未就绪"
	}
	source, err := t.store.ArchiveSource(t.Source)
	if err != nil {
		return false, "", err.Error()
	}
	if _, rec, ok := t.store.ArchiveRecord(source); ok {
		if rec.Archive.Completed {
			return false, "completed", "原包已归档到：" + rec.Archive.Path
		}
		return true, "pending", "完整副本已保存，可继续归档并清理剩余原包"
	}
	if fi, err := os.Lstat(source); err != nil || !fi.Mode().IsRegular() {
		return false, "", "原包不存在或无法读取"
	}
	return true, "", "仅归档原包，解压目录和报告保留原位置"
}

func (s *Server) previewArchive(ctx context.Context, r request) (any, error) {
	paths := append([]string{}, r.Paths...)
	s.mu.Lock()
	for _, id := range r.TaskIDs {
		t := s.tasks[id]
		if t == nil {
			s.mu.Unlock()
			return nil, fmt.Errorf("任务不存在，请刷新列表")
		}
		if t.State == "failed" {
			s.mu.Unlock()
			return nil, fmt.Errorf("分析失败，无法归档")
		}
		paths = append(paths, t.Source)
	}
	s.mu.Unlock()
	if len(paths) == 0 {
		return nil, fmt.Errorf("请选择需要归档的原包")
	}
	items, err := s.engine.PreviewArchiveContext(ctx, paths)
	if err != nil {
		return nil, err
	}
	s.mu.Lock()
	s.archivePreviewID, s.archivePreview = r.ID, items
	s.mu.Unlock()
	return struct {
		ID    string                `json:"id"`
		Items []monitor.ArchiveItem `json:"items"`
	}{r.ID, items}, nil
}

func (s *Server) archiveEvent(ev monitor.Event) {
	p := ev.Archive
	s.mu.Lock()
	changed := []Task{}
	for _, task := range s.tasks {
		match := contains([]string{p.Source, p.Destination}, task.Source)
		if task.Directory {
			if source, err := s.store.ArchiveSource(task.Source); err == nil {
				match = contains([]string{p.Source, p.Destination}, source)
			}
		}
		if !match {
			continue
		}
		if current, _, ok := s.store.ArchiveRecord(p.Source); ok && !task.Directory {
			task.Source = current
		}
		task.ArchiveState = p.State
		if p.State == "failed" {
			task.ArchiveState = ""
		}
		changed = append(changed, task.snapshot())
	}
	s.mu.Unlock()
	for _, task := range changed {
		s.send(message{Event: "task", Data: task})
	}
	s.send(message{Event: ev.Kind, Data: p})
}
