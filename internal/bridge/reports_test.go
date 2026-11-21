package bridge

import (
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

func reportServer(t *testing.T) (*Server, string) {
	t.Helper()
	root := t.TempDir()
	path := filepath.Join(root, "report", "report.html")
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("first report"), 0644); err != nil {
		t.Fatal(err)
	}
	return &Server{tasks: map[string]*Task{}, writer: json.NewEncoder(io.Discard)}, root
}
func finishReport(s *Server, id, root string) {
	s.event(monitor.Event{Kind: "done", TaskID: id, Path: root + ".tgz", Result: analyzer.Result{OutputDir: root}})
}

func TestReportOverwriteFailureAndMissing(t *testing.T) {
	s, root := reportServer(t)
	finishReport(s, "old", root)
	old := s.tasks["old"]
	if old.ReportState != "available" || old.ReportInfo == nil {
		t.Fatal(old)
	}
	s.event(monitor.Event{Kind: "started", TaskID: "new", Path: root + ".tgz"})
	if old.ReportState != "uncertain" {
		t.Fatal("写入期间旧报告仍可打开")
	}
	s.event(monitor.Event{Kind: "failed", TaskID: "new", Path: root + ".tgz", Message: "解压失败"})
	s.refreshReports(nil)
	if old.ReportState != "uncertain" {
		t.Fatal("失败重做把报告误归属旧任务")
	}
	finishReport(s, "new", root)
	if old.ReportState != "updated" || s.tasks["new"].ReportState != "available" {
		t.Fatal("成功覆盖未转移归属")
	}
	if err := os.Remove(filepath.Join(root, "report", "report.html")); err != nil {
		t.Fatal(err)
	}
	s.refreshReports(nil)
	if old.ReportState != "missing" || s.tasks["new"].ReportState != "missing" {
		t.Fatal("已更新的旧任务未识别报告缺失")
	}
}

func TestReportReplacementAndActualCleanupScope(t *testing.T) {
	s, root := reportServer(t)
	finishReport(s, "one", root)
	p := filepath.Join(root, "report", "report.html")
	fi, _ := os.Stat(p)
	replacement := p + ".replacement"
	if err := os.WriteFile(replacement, []byte("other report"), 0644); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(replacement, fi.ModTime(), fi.ModTime()); err != nil {
		t.Fatal(err)
	}
	before := *s.tasks["one"].ReportInfo
	if err := os.Remove(p); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(replacement, p); err != nil {
		t.Fatal(err)
	}
	after, err := monitor.ReadReportInfo(p)
	if err != nil || before.Size != after.Size || before.WriteTime != after.WriteTime || before.Identity == after.Identity {
		t.Fatal(before, after, err)
	}
	s.refreshReports(nil)
	if s.tasks["one"].ReportState != "uncertain" {
		t.Fatal("同时间同大小替换未识别")
	}
	finishReport(s, "two", root)
	other, otherRoot := reportServer(t)
	finishReport(other, "external", otherRoot)
	s.tasks["external"] = other.tasks["external"]
	os.Remove(p)
	os.Remove(filepath.Join(otherRoot, "report", "report.html"))
	s.refreshReports([]string{root})
	if s.tasks["one"].ReportState != "cleaned" || s.tasks["two"].ReportState != "cleaned" || s.tasks["external"].ReportState != "missing" {
		t.Fatal("清理提示越过真实删除范围")
	}
	s.refreshReports(nil)
	if s.tasks["two"].ReportState != "cleaned" {
		t.Fatal("快照丢失清理原因")
	}
}

func TestMissingNewReportCannotClaimOverwrite(t *testing.T) {
	s, root := reportServer(t)
	finishReport(s, "old", root)
	os.Remove(filepath.Join(root, "report", "report.html"))
	finishReport(s, "new", root)
	if s.tasks["old"].ReportState != "uncertain" || s.tasks["new"].ReportInfo != nil {
		t.Fatal("缺失的新报告被宣称成功覆盖")
	}
}

func TestRealProtocolRepeatedReportOwnership(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	c := startClient(t, t.TempDir())
	p := packageFile(t, t.TempDir(), "repeat.tgz")
	c.request(t, "initialize", nil)
	complete := func(previousID string) Task {
		start := len(c.seen)
		c.request(t, "enqueue", map[string]any{"paths": []string{p}})
		var done Task
		match := func(m wireMessage) bool {
			if m.Event != "task" {
				return false
			}
			var task Task
			json.Unmarshal(m.Data, &task)
			// 旧行也会收到归档资格刷新；只把新任务的成功事件当作本次重做完成。
			if task.ID != previousID && task.Source == p && task.State == "succeeded" && task.ReportState == "available" {
				done = task
				return true
			}
			return false
		}
		for _, m := range c.seen[start:] {
			if match(m) {
				return done
			}
		}
		c.wait(t, match)
		return done
	}
	old := complete("")
	next := complete(old.ID)
	if next.ID == old.ID || next.ReportInfo == nil {
		t.Fatal("手动重做未生成新会话任务/报告信息")
	}
	var snapshot struct {
		Tasks []Task `json:"tasks"`
	}
	m := c.request(t, "snapshot", nil)
	if err := json.Unmarshal(m.Data, &snapshot); err != nil {
		t.Fatal(err)
	}
	if len(snapshot.Tasks) != 1 || snapshot.Tasks[0].ID != next.ID || snapshot.Tasks[0].ReportState != "available" {
		t.Fatal("同目录没有保留最新成功结果", string(m.Data))
	}
	// 成功事件先于 execute 的操作锁释放；只重试明确的忙碌拒绝，不掩盖删除失败。
	deadline := time.Now().Add(5 * time.Second)
	for {
		m := c.request(t, "delete", map[string]any{"task_ids": []string{next.ID}, "scope": 1})
		if m.Error == "" {
			break
		}
		if m.Error != "正在分析或清理，请任务结束后再删除" || !time.Now().Before(deadline) {
			t.Fatal(m)
		}
		time.Sleep(time.Millisecond)
	}
	m = c.request(t, "snapshot", nil)
	json.Unmarshal(m.Data, &snapshot)
	if len(snapshot.Tasks) != 0 {
		t.Fatal("删除输出后重新恢复了成功历史", string(m.Data))
	}
	if _, err := os.Stat(p); err != nil {
		t.Fatal("仅删除解压文件夹误删源包", err)
	}
}
