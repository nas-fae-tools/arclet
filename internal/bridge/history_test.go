package bridge

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

// 同一目录只展示一行后，移除或删除这一行必须连带移除被折叠的旧终态，不能让它们重新出现。
func TestResultRemovalDoesNotRevealEarlierFailures(t *testing.T) {
	for _, operation := range []string{"remove", "delete", "clean_done"} {
		t.Run(operation, func(t *testing.T) {
			data, source := seedHistory(t)
			store, err := monitor.NewStore(data)
			if err != nil {
				t.Fatal(err)
			}
			defer store.Close()
			engine := monitor.NewEngine(store, func(monitor.Event) {})
			defer engine.Stop()
			output := analyzer.ArchiveOutputDirectory(source)
			s := &Server{initialized: true, store: store, engine: engine, writer: json.NewEncoder(io.Discard), tasks: map[string]*Task{
				"earlier-failure": {ID: "earlier-failure", Source: source, Output: output, State: "failed", store: store},
				"latest":          {ID: "latest", Source: source, Output: output, State: "interrupted", store: store},
				"sibling":         {ID: "sibling", Source: source + ".other.tgz", Output: output + "-other", State: "failed", store: store},
			}}
			if operation == "clean_done" {
				if err := os.RemoveAll(output); err != nil {
					t.Fatal(err)
				}
				s.event(monitor.Event{Kind: "clean_done", Paths: []string{output}})
			} else if _, err := s.handle(request{Method: operation, TaskIDs: []string{"latest"}, Scope: new(1)}); err != nil {
				t.Fatal(err)
			}
			for _, task := range s.tasks {
				if outputKey(task.Output) == outputKey(output) {
					t.Fatal("移除或清理后又恢复了同目录的旧任务", task)
				}
			}
			if s.tasks["sibling"] == nil {
				t.Fatal("误移除了同前缀的相邻结果")
			}
			_, sourceErr := os.Stat(source)
			if sourceErr != nil {
				t.Fatal("移除记录或删除解压目录误删源包", sourceErr)
			}
		})
	}
}

func TestResultRemovalPreservesPendingRetry(t *testing.T) {
	data, source := seedHistory(t)
	store, err := monitor.NewStore(data)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	output := analyzer.ArchiveOutputDirectory(source)
	s := &Server{store: store, writer: json.NewEncoder(io.Discard), tasks: map[string]*Task{
		"latest": {ID: "latest", Source: source, Output: output, State: "succeeded"},
		"retry":  {ID: "retry", Source: output + ".tar.gz", Output: output, State: "failed", waitingRetry: true},
	}}
	if _, err := s.handle(request{Method: "remove", TaskIDs: []string{"latest"}}); err == nil {
		t.Fatal("仍有自动重试时允许移除整个结果")
	}
	if len(s.tasks) != 2 || store.Records()[outputKey(source)].Hidden {
		t.Fatal("拒绝移除仍改变了任务或隐藏记录")
	}
}

func historyTasks(t *testing.T, m wireMessage) []Task {
	t.Helper()
	if m.Error != "" {
		t.Fatal(m.Error)
	}
	var state struct {
		Tasks []Task `json:"tasks"`
	}
	if err := json.Unmarshal(m.Data, &state); err != nil {
		t.Fatal(err)
	}
	return state.Tasks
}

func seedHistory(t *testing.T) (string, string) {
	t.Helper()
	data, root := t.TempDir(), t.TempDir()
	source := packageFile(t, root, "diag_previous.tgz")
	output := analyzer.ArchiveOutputDirectory(source)
	report := filepath.Join(output, "report", "report.html")
	if err := os.MkdirAll(filepath.Dir(report), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(report, []byte("first report"), 0644); err != nil {
		t.Fatal(err)
	}
	info, err := monitor.ReadReportInfo(report)
	if err != nil {
		t.Fatal(err)
	}
	s, err := monitor.NewStore(data)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	if err := s.Update(func(c *monitor.Config) { c.MonitorEnabled = false; c.OpenMode = "none" }); err != nil {
		t.Fatal(err)
	}
	if err := s.Record(outputKey(source), monitor.Record{Time: 1700000020, ExtractedAt: 1700000000, Status: "ok", OutputDir: output, ReportInfo: &info}); err != nil {
		t.Fatal(err)
	}
	return data, source
}

// 升级只恢复仍有输出目录的历史；已清理记录继续去重，重复启动不改写旧记录或恢复队列。
func TestUpgradeRestoresExistingHistoriesWithoutReanalysis(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	data, root := t.TempDir(), t.TempDir()
	records := map[string]monitor.Record{}
	var sources []string
	for i := 0; i < 28; i++ {
		source := packageFile(t, root, fmt.Sprintf("diag_old_%02d.tgz", i))
		info, err := os.Stat(source)
		if err != nil {
			t.Fatal(err)
		}
		output := analyzer.ArchiveOutputDirectory(source)
		if i >= 7 {
			if err := os.Mkdir(output, 0755); err != nil {
				t.Fatal(err)
			}
		}
		// 同时覆盖缺 mtime/output_dir 的旧记录和现代记录，前七项模拟输出已清理。
		rec := monitor.Record{Size: info.Size(), Time: float64(1700000000 + i), Status: "ok"}
		if i%2 != 0 {
			rec.Modified, rec.OutputDir = info.ModTime().UnixNano(), output
		}
		records[outputKey(source)] = rec
		sources = append(sources, source)
	}
	raw, err := json.Marshal(records)
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(data, "processed.json")
	if err := os.WriteFile(path, raw, 0644); err != nil {
		t.Fatal(err)
	}
	store, err := monitor.NewStore(data)
	if err != nil {
		t.Fatal(err)
	}
	if err := store.Update(func(c *monitor.Config) { c.WatchDirs = []string{root}; c.OpenMode = "none"; c.CleanEnabled = false }); err != nil {
		t.Fatal(err)
	}
	store.Close()
	for restart := 0; restart < 3; restart++ {
		c := startClient(t, data)
		for _, method := range []string{"initialize", "snapshot"} {
			tasks := historyTasks(t, c.request(t, method, nil))
			if len(tasks) != 21 {
				t.Fatalf("第%d次启动/%s应只恢复21条现有结果，实际%d条", restart, method, len(tasks))
			}
			for _, task := range tasks {
				if !task.Historical || task.State != "succeeded" {
					t.Fatal("历史被恢复为待办", task)
				}
				if task.OutputState != "available" {
					t.Fatal("已清理结果重新进入历史列表", task)
				}
			}
		}
		if m := c.request(t, "enqueue", map[string]any{"paths": sources, "mode": "new"}); m.Error != "" || string(m.Data) != "0" {
			t.Fatal("旧包重复拖入重跑", m)
		}
		c.request(t, "shutdown", nil)
		got, err := os.ReadFile(path)
		if err != nil || !bytes.Equal(raw, got) {
			t.Fatal("启动或去重覆写了旧记录", err)
		}
		for _, event := range c.seen {
			if event.Event == "alert" {
				t.Fatal("历史恢复重放告警")
			}
			if event.Event == "task" {
				var task Task
				if json.Unmarshal(event.Data, &task) != nil || !task.Historical {
					t.Fatal("出现历史分析任务", event)
				}
			}
		}
	}
}

func TestHistoryRestoresAndSourceOnlyDeleteKeepsResult(t *testing.T) {
	data, source := seedHistory(t)
	c := startClient(t, data)
	tasks := historyTasks(t, c.request(t, "initialize", nil))
	if len(tasks) != 1 || !tasks[0].Historical || tasks[0].ExtractedAt == nil || tasks[0].ExtractedAt.Unix() != 1700000000 || tasks[0].ReportState != "available" {
		t.Fatal(tasks)
	}
	id := tasks[0].ID
	if m := c.request(t, "delete", map[string]any{"task_ids": []string{id}, "scope": 0}); m.Error != "" {
		t.Fatal(m)
	}
	if _, err := os.Stat(source); !os.IsNotExist(err) {
		t.Fatal("仅源包没有删除", err)
	}
	tasks = historyTasks(t, c.request(t, "snapshot", nil))
	if len(tasks) != 1 || tasks[0].ID != id || tasks[0].ReportState != "available" {
		t.Fatal("源包缺失时目录结果消失", tasks)
	}
	if m := c.request(t, "delete", map[string]any{"task_ids": []string{id}, "scope": 1}); m.Error != "" {
		t.Fatal(m)
	}
	if tasks := historyTasks(t, c.request(t, "snapshot", nil)); len(tasks) != 0 {
		t.Fatal("删除输出后重新恢复了成功历史", tasks)
	}
	var records map[string]monitor.Record
	bytes, err := os.ReadFile(filepath.Join(data, "processed.json"))
	if err != nil || json.Unmarshal(bytes, &records) != nil || records[outputKey(source)].Status != "ok" {
		t.Fatal("目录删除丢失了去重记录", err)
	}
	for _, m := range c.seen {
		if m.Event == "alert" {
			t.Fatal("历史恢复重放了告警")
		}
	}
}

// 外部删除及目录变为普通文件都按确认缺失处理；刷新、冷启动和恢复前端旧任务不能使其重现。
func TestMissingHistoryStaysRemovedAfterRefreshAndCoreRecovery(t *testing.T) {
	for _, replacement := range []bool{false, true} {
		t.Run(fmt.Sprintf("replacement=%t", replacement), func(t *testing.T) {
			data, source := seedHistory(t)
			path := filepath.Join(data, "processed.json")
			original, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			c := startClient(t, data)
			previous := historyTasks(t, c.request(t, "initialize", nil))[0]
			if err := os.RemoveAll(previous.Output); err != nil {
				t.Fatal(err)
			}
			if replacement {
				if err := os.WriteFile(previous.Output, []byte("ordinary file"), 0644); err != nil {
					t.Fatal(err)
				}
			}
			for refresh := 0; refresh < 2; refresh++ {
				if tasks := historyTasks(t, c.request(t, "snapshot", nil)); len(tasks) != 0 {
					t.Fatal("刷新恢复了已缺失结果", tasks)
				}
			}
			c.request(t, "shutdown", nil)
			next := startClient(t, data)
			if tasks := historyTasks(t, next.request(t, "initialize", nil)); len(tasks) != 0 {
				t.Fatal("冷启动恢复了已缺失结果", tasks)
			}
			if m := next.request(t, "restore", map[string]any{"task": previous}); m.Error != "" {
				t.Fatal(m)
			}
			if tasks := historyTasks(t, next.request(t, "snapshot", nil)); len(tasks) != 0 {
				t.Fatal("核心恢复后旧前端任务重新进入列表", tasks)
			}
			if got, err := os.ReadFile(path); err != nil || !bytes.Equal(original, got) {
				t.Fatal("历史核验改写了原处理记录", err)
			}
			if _, err := os.Stat(source); err != nil {
				t.Fatal("历史核验改变了源包", err)
			}
		})
	}
}

// 旧版本的处理记录没有报告归属字段。只要该目录最新的成功结果还在，历史条目就应当
// 直接可用，而不是提示「报告归属无法确认」（用户提报：明明报告还在却打不开）。
func TestHistoryAdoptsReportForLegacyRecord(t *testing.T) {
	data, root := t.TempDir(), t.TempDir()
	source := packageFile(t, root, "diag_legacy.tgz")
	output := analyzer.ArchiveOutputDirectory(source)
	report := filepath.Join(output, "report", "report.html")
	if err := os.MkdirAll(filepath.Dir(report), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(report, []byte("legacy report"), 0644); err != nil {
		t.Fatal(err)
	}
	s, err := monitor.NewStore(data)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.Update(func(c *monitor.Config) { c.MonitorEnabled = false; c.OpenMode = "none" }); err != nil {
		t.Fatal(err)
	}
	// 旧记录：有输出目录和成功状态，但没有 ReportInfo。
	if err := s.Record(outputKey(source), monitor.Record{Time: 1700000020, ExtractedAt: 1700000000, Status: "ok", OutputDir: output}); err != nil {
		t.Fatal(err)
	}
	s.Close()

	c := startClient(t, data)
	tasks := historyTasks(t, c.request(t, "initialize", nil))
	if len(tasks) != 1 || tasks[0].ReportState != "available" {
		t.Fatalf("旧记录未补回报告归属：%+v", tasks)
	}
	// 报告文件被清理后不能继续当作可用结果。
	if err := os.Remove(report); err != nil {
		t.Fatal(err)
	}
	if tasks = historyTasks(t, c.request(t, "snapshot", nil)); len(tasks) != 1 || tasks[0].ReportState == "available" {
		t.Fatalf("报告缺失仍标记为可用：%+v", tasks)
	}
}

func TestManualHideSurvivesRestartAndNewAnalysisUnhides(t *testing.T) {
	data, source := seedHistory(t)
	c := startClient(t, data)
	previous := historyTasks(t, c.request(t, "initialize", nil))[0]
	if m := c.request(t, "remove", map[string]any{"task_ids": []string{previous.ID}}); m.Error != "" {
		t.Fatal(m)
	}
	if tasks := historyTasks(t, c.request(t, "snapshot", nil)); len(tasks) != 0 {
		t.Fatal(tasks)
	}
	c.request(t, "shutdown", nil)
	next := startClient(t, data)
	if tasks := historyTasks(t, next.request(t, "initialize", nil)); len(tasks) != 0 {
		t.Fatal("重启恢复了隐藏结果", tasks)
	}
	next.request(t, "enqueue", map[string]any{"paths": []string{source}})
	next.wait(t, func(m wireMessage) bool {
		var task Task
		return m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.State == "succeeded" && !task.Historical
	})
	tasks := historyTasks(t, next.request(t, "snapshot", nil))
	if len(tasks) != 1 || tasks[0].Historical || tasks[0].ReportInfo == nil || tasks[0].ExtractedAt == nil || tasks[0].ExtractedAt.Unix() <= 1700000000 {
		t.Fatal(tasks)
	}
	if _, err := os.Stat(source); err != nil {
		t.Fatal("隐藏误删文件", err)
	}
}

func TestFailedHistoryCanBeHiddenWithoutDeletingFiles(t *testing.T) {
	data, source := seedHistory(t)
	store, err := monitor.NewStore(data)
	if err != nil {
		t.Fatal(err)
	}
	rec := store.Records()[outputKey(source)]
	rec.Status, rec.ReportInfo = "failed", nil
	if err := store.Record(outputKey(source), rec); err != nil {
		t.Fatal(err)
	}
	store.Close()
	c := startClient(t, data)
	tasks := historyTasks(t, c.request(t, "initialize", nil))
	if len(tasks) != 1 || tasks[0].State != "failed" || !tasks[0].Historical {
		t.Fatal(tasks)
	}
	if m := c.request(t, "remove", map[string]any{"task_ids": []string{tasks[0].ID}}); m.Error != "" {
		t.Fatal(m)
	}
	if tasks := historyTasks(t, c.request(t, "snapshot", nil)); len(tasks) != 0 {
		t.Fatal(tasks)
	}
	if _, err := os.Stat(analyzer.ArchiveOutputDirectory(source)); err != nil {
		t.Fatal("隐藏历史删除了日志目录", err)
	}
	for _, m := range c.seen {
		if m.Event == "alert" {
			t.Fatal("恢复失败历史重放了告警")
		}
	}
}

func TestCoreRestoreMergesHistoryAndReportReplacementRemainsUncertain(t *testing.T) {
	data, source := seedHistory(t)
	c := startClient(t, data)
	previous := historyTasks(t, c.request(t, "initialize", nil))[0]
	previous.ID, previous.Historical = "retained-memory-task", false
	if m := c.request(t, "restore", map[string]any{"task": previous}); m.Error != "" {
		t.Fatal(m)
	}
	tasks := historyTasks(t, c.request(t, "snapshot", nil))
	if len(tasks) != 1 || tasks[0].ID != previous.ID {
		t.Fatal("恢复产生重复目录", tasks)
	}
	report := filepath.Join(analyzer.ArchiveOutputDirectory(source), "report", "report.html")
	info, err := os.Stat(report)
	if err != nil {
		t.Fatal(err)
	}
	replacement := report + ".replacement"
	if err := os.WriteFile(replacement, []byte("other report"), 0644); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(replacement, time.Now(), info.ModTime()); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(replacement, report); err != nil {
		t.Fatal(err)
	}
	tasks = historyTasks(t, c.request(t, "snapshot", nil))
	if len(tasks) != 1 || tasks[0].ReportState != "uncertain" {
		t.Fatal("历史报告同时间同大小替换仍可打开", tasks)
	}
	for _, count := range []int{0, 21} {
		if m := c.request(t, "config", map[string]any{"config": map[string]any{"recent_count": count}}); m.Error == "" {
			t.Fatal("接受无效记录数量", count)
		}
	}
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"recent_count": 3}}); m.Error != "" {
		t.Fatal(m)
	}
}

func TestRestoreRetainsHistoricalResultAlongsideCurrentFailure(t *testing.T) {
	data, source := seedHistory(t)
	first := startClient(t, data)
	historical := historyTasks(t, first.request(t, "initialize", nil))[0]
	first.request(t, "shutdown", nil)
	historical.ID = "retained-historical-result"
	historical.ReportState = "uncertain"
	store, err := monitor.NewStore(data)
	if err != nil {
		t.Fatal(err)
	}
	rec := store.Records()[outputKey(source)]
	rec.Time, rec.Status, rec.ReportInfo = float64(time.Now().Unix()), "failed", nil
	if err := store.Record(outputKey(source), rec); err != nil {
		t.Fatal(err)
	}
	store.Close()
	next := startClient(t, data)
	next.request(t, "initialize", nil)
	failed := Task{ID: "retained-current-failure", Source: source, Output: historical.Output, Time: time.Now(), State: "failed"}
	for _, task := range []Task{historical, failed} {
		if m := next.request(t, "restore", map[string]any{"task": task}); m.Error != "" {
			t.Fatal(m)
		}
	}
	tasks := historyTasks(t, next.request(t, "snapshot", nil))
	if len(tasks) != 2 {
		t.Fatal("核心恢复丢失了历史结果或重复加载处理记录", tasks)
	}
	seen := map[string]bool{}
	for _, task := range tasks {
		seen[task.ID] = true
	}
	if !seen[historical.ID] || !seen[failed.ID] {
		t.Fatal(tasks)
	}
}
