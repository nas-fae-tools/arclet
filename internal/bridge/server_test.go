package bridge

import (
	"archive/tar"
	"compress/gzip"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

// 真实管道和分析器验证请求/事件交错、任务归属及输出路径，不以假分析结果替代集成行为。
type testClient struct {
	writer   *io.PipeWriter
	messages chan wireMessage
	seen     []wireMessage
	sequence int
}
type wireMessage struct {
	ID    string          `json:"id"`
	Event string          `json:"event"`
	Data  json.RawMessage `json:"data"`
	Error string          `json:"error"`
}

func startClient(t *testing.T, dir string) *testClient {
	t.Helper()
	in, writer := io.Pipe()
	out, output := io.Pipe()
	c := &testClient{writer: writer, messages: make(chan wireMessage, 2048)}
	done := make(chan error, 1)
	go func() { done <- Run(dir, in, output); output.Close() }()
	go func() {
		defer close(c.messages)
		decoder := json.NewDecoder(out)
		for {
			var m wireMessage
			if decoder.Decode(&m) != nil {
				return
			}
			c.messages <- m
		}
	}()
	t.Cleanup(func() {
		writer.Close()
		select {
		case err := <-done:
			if err != nil {
				t.Error(err)
			}
		case <-time.After(10 * time.Second):
			t.Error("核心未停止")
		}
		out.Close()
	})
	return c
}
func (c *testClient) wait(t *testing.T, match func(wireMessage) bool) wireMessage {
	t.Helper()
	timer := time.NewTimer(15 * time.Second)
	defer timer.Stop()
	for {
		select {
		case m, ok := <-c.messages:
			if !ok {
				t.Fatal("核心提前退出")
			}
			c.seen = append(c.seen, m)
			if match(m) {
				return m
			}
		case <-timer.C:
			t.Fatal("核心请求或任务超时")
		}
	}
}
func (c *testClient) request(t *testing.T, method string, args map[string]any) wireMessage {
	t.Helper()
	c.sequence++
	if args == nil {
		args = map[string]any{}
	}
	args["id"] = fmt.Sprint(c.sequence)
	args["method"] = method
	if err := json.NewEncoder(c.writer).Encode(args); err != nil {
		t.Fatal(err)
	}
	return c.wait(t, func(m wireMessage) bool { return m.ID == fmt.Sprint(c.sequence) })
}
func packageFile(t *testing.T, root, name string) string {
	t.Helper()
	p := filepath.Join(root, name)
	f, err := os.Create(p)
	if err != nil {
		t.Fatal(err)
	}
	gz := gzip.NewWriter(f)
	tw := tar.NewWriter(gz)
	data := []byte("2026-10-06 12:00:00 ordinary diagnostic log\n")
	if err := tw.WriteHeader(&tar.Header{Name: "var/log/messages", Mode: 0644, Size: int64(len(data))}); err != nil {
		t.Fatal(err)
	}
	if _, err := tw.Write(data); err != nil {
		t.Fatal(err)
	}
	for _, err := range []error{tw.Close(), gz.Close(), f.Close()} {
		if err != nil {
			t.Fatal(err)
		}
	}
	return p
}
func TestProtocolRealAnalysisAndSession(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, root := t.TempDir(), t.TempDir()
	good := packageFile(t, root, "diag_EC661JJ36230BF38_2609141322.tgz")
	bad := filepath.Join(root, "broken.tgz")
	if err := os.WriteFile(bad, []byte("broken gzip"), 0644); err != nil {
		t.Fatal(err)
	}
	ordinary := packageFile(t, root, "ordinary.tgz")
	if err := os.WriteFile(analyzer.OutputDirectory(ordinary, ""), []byte("阻止创建解压文件夹"), 0644); err != nil {
		t.Fatal(err)
	}
	input := filepath.Join(root, "日志文件夹")
	if err := os.MkdirAll(input, 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(input, "messages"), []byte("ordinary log\n"), 0644); err != nil {
		t.Fatal(err)
	}
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" || !strings.Contains(string(m.Data), `"tasks":[]`) {
		t.Fatal(m)
	}
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"open_mode": "none"}}); m.Error != "" {
		t.Fatal(m)
	}
	if m := c.request(t, "enqueue", map[string]any{"paths": []string{good, bad, ordinary, input}}); m.Error != "" || string(m.Data) != "4" {
		t.Fatal(m)
	}
	terminal := map[string]Task{}
	collect := func(m wireMessage) bool {
		if m.Event == "task" {
			var task Task
			if json.Unmarshal(m.Data, &task) != nil {
				t.Fatal("任务 JSON 无效")
			}
			if task.State == "failed" || task.State == "succeeded" {
				terminal[task.Source] = task
			}
		}
		return len(terminal) == 4
	}
	for _, m := range c.seen {
		collect(m)
	}
	if len(terminal) != 4 {
		c.wait(t, collect)
	}
	for _, p := range []string{good, input} {
		task := terminal[p]
		if task.State != "succeeded" || !strings.Contains(task.Summary, "未命中规则") {
			t.Fatal(task)
		}
		if _, err := os.Stat(filepath.Join(task.Output, "report", "report.html")); err != nil {
			t.Fatal(err)
		}
	}
	if terminal[input].Output != input || !terminal[input].Directory {
		t.Fatal("目录输入输出设计被改变")
	}
	if task := terminal[bad]; task.State != "failed" || !strings.Contains(task.Error, "重新下载") {
		t.Fatal(task)
	}
	if task := terminal[ordinary]; task.State != "failed" || !strings.Contains(task.Error, "60 秒后重试") {
		t.Fatal("普通失败没有保留自动重试", task)
	}
	// 快照请求同时排空此前的事件：坏包保留失败任务，再单独提醒；普通失败和成功不提醒。
	c.request(t, "snapshot", nil)
	alerts, failedSeen := 0, false
	for _, m := range c.seen {
		if m.Event != "task" && m.Event != "alert" {
			continue
		}
		var task Task
		if err := json.Unmarshal(m.Data, &task); err != nil {
			t.Fatal(err)
		}
		if m.Event == "task" && task.ID == terminal[bad].ID && task.State == "failed" {
			failedSeen = true
		}
		if m.Event == "alert" {
			alerts++
			if !failedSeen || task.ID != terminal[bad].ID || task.Source != bad || task.Error != terminal[bad].Error {
				t.Fatal("告警未复用坏包失败任务，或早于任务更新", task)
			}
		}
	}
	if alerts != 1 {
		t.Fatalf("损坏包应提醒一次，实际 %d 次", alerts)
	}
	for _, task := range terminal {
		states := []string{}
		for _, m := range c.seen {
			if m.Event == "task" {
				var ev Task
				json.Unmarshal(m.Data, &ev)
				if ev.ID == task.ID {
					states = append(states, ev.State)
				}
			}
		}
		if len(states) < 3 || states[0] != "waiting" || states[1] != "running" {
			t.Fatal(states)
		}
	}
	if m := c.request(t, "delete", map[string]any{"task_ids": []string{terminal[input].ID}, "scope": 2}); m.Error == "" {
		t.Fatal("目录输入未被保护")
	}
	if m := c.request(t, "delete", map[string]any{"task_ids": []string{terminal[bad].ID}, "scope": 2}); m.Error != "" {
		t.Fatal(m)
	}
	if _, err := os.Stat(bad); !os.IsNotExist(err) {
		t.Fatal("损坏源日志包未删除")
	}
	if m := c.request(t, "remove", map[string]any{"task_ids": []string{terminal[good].ID}}); m.Error != "" {
		t.Fatal(m)
	}
	if _, err := os.Stat(good); err != nil {
		t.Fatal("移除任务删除了源文件")
	}
	if m := c.request(t, "shutdown", nil); m.Error != "" {
		t.Fatal(m)
	}
	// 下一进程恢复仍存在的目录结果；手动隐藏和已经删除的结果不再出现。
	next := startClient(t, dir)
	if m := next.request(t, "initialize", nil); m.Error != "" || !strings.Contains(string(m.Data), `"historical":true`) || !strings.Contains(string(m.Data), `"open_mode":"none"`) {
		t.Fatal(m)
	}
	if m := next.request(t, "restore", map[string]any{"task": terminal[bad]}); m.Error != "" {
		t.Fatal(m)
	}
	next.request(t, "snapshot", nil)
	for _, m := range next.seen {
		if m.Event == "alert" {
			t.Fatal("启动、恢复或快照重放了旧告警")
		}
	}
}
func TestConfigFailureAndOfflineExistingFolder(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "config.json"), []byte(`{"watch_dirs":["Z:\\offline-folder"],"open_mode":"both"}`), 0644); err != nil {
		t.Fatal(err)
	}
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	for _, mode := range []string{"none", "report", "folder", "both"} {
		m := c.request(t, "config", map[string]any{"config": map[string]any{"open_mode": mode}})
		if m.Error != "" || !strings.Contains(string(m.Data), `"open_mode":"`+mode+`"`) {
			t.Fatal(m)
		}
	}
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"watch_dirs": []string{"Z:\\new-missing-folder"}}}); m.Error == "" {
		t.Fatal("新增无效目录被保存")
	}
	if err := os.Remove(filepath.Join(dir, "config.json")); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(dir, "config.json"), 0755); err != nil {
		t.Fatal(err)
	}
	if m := c.request(t, "config", map[string]any{"config": map[string]any{"open_mode": "none"}}); m.Error == "" {
		t.Fatal("保存失败未报告")
	}
	if m := c.request(t, "snapshot", nil); !strings.Contains(string(m.Data), `"open_mode":"both"`) {
		t.Fatal("保存失败改变了内存配置")
	}
}
