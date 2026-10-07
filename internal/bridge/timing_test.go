package bridge

import (
	"bytes"
	"encoding/json"
	"testing"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

func TestTaskTimingSnapshotsStopAndResume(t *testing.T) {
	var output bytes.Buffer
	s := &Server{writer: json.NewEncoder(&output), tasks: map[string]*Task{}}
	s.event(monitor.Event{Kind: "started", TaskID: "task", Path: "sample.tgz", Elapsed: 150 * time.Millisecond, Attempt: 2, Started: time.Now().Add(-2 * time.Second)})
	task := s.tasks["task"]
	if task.snapshot().ElapsedMS < 2150 || task.Attempt != 2 {
		t.Fatal("处理中快照没有补齐耗时")
	}
	s.event(monitor.Event{Kind: "failed", TaskID: "task", Elapsed: 2300 * time.Millisecond, Attempt: 2})
	if task.snapshot().ElapsedMS != 2300 || !task.started.IsZero() {
		t.Fatal("失败后仍在计时")
	}
	s.event(monitor.Event{Kind: "queued", TaskID: "task", Elapsed: 2300 * time.Millisecond, Attempt: 2})
	if task.snapshot().ElapsedMS != 2300 {
		t.Fatal("排队期间累计了时间")
	}
	s.event(monitor.Event{Kind: "started", TaskID: "task", Elapsed: 2300 * time.Millisecond, Attempt: 3, Started: time.Now()})
	if task.snapshot().ElapsedMS < 2300 || task.Attempt != 3 {
		t.Fatal("重试丢失累计耗时")
	}
	s.event(monitor.Event{Kind: "interrupted", TaskID: "task", Elapsed: 2500 * time.Millisecond, Attempt: 3})
	if task.snapshot().ElapsedMS != 2500 || task.State != "interrupted" {
		t.Fatal("中断没有冻结耗时")
	}
	var last struct {
		Event string
		Data  Task
	}
	decoder := json.NewDecoder(&output)
	for decoder.Decode(&last) == nil {
	}
	if last.Data.ElapsedMS != 2500 || last.Data.Attempt != 3 {
		t.Fatalf("协议漏传计时字段：%+v", last)
	}
}
