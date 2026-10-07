package bridge

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
)

func TestArchiveInputsMixedRecursiveAndReadOnly(t *testing.T) {
	root := t.TempDir()
	for _, dir := range []string{"日志 目录/子目录", "日志 目录/Temp", "日志 目录/子目录/Temp", "第二个目录", "空目录"} {
		if err := os.MkdirAll(filepath.Join(root, dir), 0700); err != nil {
			t.Fatal(err)
		}
	}
	paths := []string{}
	for _, name := range []string{"独立.TGZ", "日志 目录/a.tgz", "日志 目录/子目录/b.tar.gz", "日志 目录/子目录/c.tgz.1.temp", "日志 目录/子目录/Temp/d.tgz", "第二个目录/e.tgz"} {
		p := filepath.Join(root, name)
		if err := os.WriteFile(p, []byte("source"), 0600); err != nil {
			t.Fatal(err)
		}
		paths = append(paths, p)
	}
	for _, name := range []string{"日志 目录/Temp/excluded.tgz", "日志 目录/not-a-package.gz", "日志 目录/not-a-package.temp"} {
		if err := os.WriteFile(filepath.Join(root, name), []byte("excluded"), 0600); err != nil {
			t.Fatal(err)
		}
	}
	inputs := []string{paths[0], filepath.Join(root, "日志 目录"), paths[1], filepath.Join(root, "第二个目录"), filepath.Join(root, "日志 目录"), filepath.Join(root, "空目录")}
	found, err := archiveInputs(context.Background(), inputs)
	if err != nil || len(found) != len(paths) {
		t.Fatal("混选、递归或去重失败", found, err)
	}
	for _, path := range paths {
		if !contains(found, path) {
			t.Fatal("漏扫支持格式", path)
		}
		data, err := os.ReadFile(path)
		if err != nil || string(data) != "source" {
			t.Fatal("只读扫描改写源文件", path, err)
		}
		if _, err := os.Stat(strings.TrimSuffix(path, filepath.Ext(path))); err == nil {
			t.Fatal("扫描创建了解压目录", path)
		}
	}
	found, err = archiveInputs(context.Background(), []string{filepath.Join(root, "空目录")})
	if err != nil || found == nil || len(found) != 0 {
		t.Fatal("空目录未返回空清单", found, err)
	}
	for _, input := range []string{filepath.Join(root, "missing"), filepath.Join(root, "日志 目录/not-a-package.gz")} {
		found, err = archiveInputs(context.Background(), []string{paths[0], input})
		if err == nil || found != nil || !strings.Contains(err.Error(), input) {
			t.Fatal("失败批次返回了部分清单或丢失错误路径", found, err)
		}
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if found, err := archiveInputs(ctx, inputs); err == nil || found != nil {
		t.Fatal("取消后仍返回批次", found, err)
	}
}

func TestArchiveInputsSkipLinks(t *testing.T) {
	root, outside := t.TempDir(), t.TempDir()
	path := packageFile(t, outside, "outside.tgz")
	link := filepath.Join(root, "linked.tgz")
	if err := os.Symlink(path, link); err != nil {
		t.Skip("当前账户不能创建测试链接：", err)
	}
	found, err := archiveInputs(context.Background(), []string{root})
	if err != nil || len(found) != 0 {
		t.Fatal("扫描包含文件链接", found, err)
	}
	if found, err := archiveInputs(context.Background(), []string{link}); err == nil || found != nil {
		t.Fatal("显式链接未被拒绝", found, err)
	}
	if err := os.Symlink(outside, filepath.Join(root, "directory-link")); err != nil {
		t.Fatal(err)
	}
	if found, err := archiveInputs(context.Background(), []string{root}); err != nil || len(found) != 0 {
		t.Fatal("扫描跟随目录链接", found, err)
	}
}

func TestArchiveInputsProtocolWithoutMonitor(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := t.TempDir()
	a, b := packageFile(t, root, "a.tgz"), packageFile(t, root, "b.tar.gz")
	c := startClient(t, t.TempDir())
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	if m := c.request(t, "existing", map[string]any{"paths": []string{root}}); m.Error == "" {
		t.Fatal("监控清单限制被取消")
	}
	m := c.request(t, "archive_inputs", map[string]any{"paths": []string{a, root, b}})
	var found []string
	if m.Error != "" || json.Unmarshal(m.Data, &found) != nil || !reflect.DeepEqual(found, []string{a, b}) {
		t.Fatal("手动扫描不支持未监控目录或混选去重", m)
	}
	if m := c.request(t, "snapshot", nil); !strings.Contains(string(m.Data), `"tasks":[]`) || !strings.Contains(string(m.Data), `"watch_dirs":[]`) {
		t.Fatal("只读扫描修改任务或监控配置", m)
	}
	if m := c.request(t, "enqueue", map[string]any{"paths": found}); m.Error != "" || string(m.Data) != "2" {
		t.Fatal("日志包未分别入队", m)
	}
	terminal := map[string]bool{}
	for _, m := range c.seen {
		var task Task
		if m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.State == "succeeded" {
			terminal[task.Source] = true
		}
	}
	for len(terminal) < 2 {
		m := c.wait(t, func(m wireMessage) bool {
			var task Task
			return m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.State == "succeeded"
		})
		var task Task
		_ = json.Unmarshal(m.Data, &task)
		terminal[task.Source] = true
	}
	if !terminal[a] || !terminal[b] {
		t.Fatal("批量扫描未生成独立任务", terminal)
	}
}
