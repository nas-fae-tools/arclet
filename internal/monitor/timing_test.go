package monitor

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

// 使用引擎现有时钟注入，证明排队和真实的 60 秒重试间隔不会进入累计值。
func TestProcessingTimeAccumulatesAcrossRetries(t *testing.T) {
	var events []Event
	e := NewEngine(testStore(t), func(ev Event) { events = append(events, ev) })
	defer e.Stop()
	now := time.Now()
	e.now = func() time.Time { return now }
	path := filepath.Join(t.TempDir(), "sample.tgz")
	if err := os.WriteFile(path, []byte("fixture"), 0600); err != nil {
		t.Fatal(err)
	}
	runs := 0
	e.analyze = func(context.Context, analyzer.Options) (analyzer.Result, error) {
		runs++
		now = now.Add(150 * time.Millisecond)
		if runs < 3 {
			return analyzer.Result{}, errors.New("临时占用")
		}
		return analyzer.Result{OutputDir: analyzer.OutputDirectory(path, "")}, nil
	}
	j := job{path: path, key: keyFor(path), output: analyzer.OutputDirectory(path, "")}
	for attempt := 1; attempt <= 3; attempt++ {
		if !e.enqueue(j) {
			t.Fatal("未能入队")
		}
		j = e.queued[j.key]
		e.jobs = nil
		now = now.Add(17 * time.Second)
		e.execute(j)
		var final Event
		for _, ev := range events {
			if ev.TaskID == j.id && (ev.Kind == "failed" || ev.Kind == "done") {
				final = ev
			}
		}
		if final.Elapsed != time.Duration(attempt)*150*time.Millisecond || final.Attempt != attempt {
			t.Fatalf("实际处理耗时错误：%+v", final)
		}
		if attempt < 3 {
			j = e.retries[j.key].job
			now = now.Add(time.Minute)
		}
	}
	previousID := j.id
	if e.EnqueueManual([]string{path}) != 1 {
		t.Fatal("重新分析未能入队")
	}
	j = e.queued[j.key]
	e.jobs = nil
	if j.id == previousID {
		t.Fatal("手动重新分析复用了旧任务")
	}
	e.execute(j)
	last := events[len(events)-1]
	if last.Kind != "done" || last.Elapsed != 150*time.Millisecond || last.Attempt != 1 {
		t.Fatalf("新任务未重置计时：%+v", last)
	}
}
