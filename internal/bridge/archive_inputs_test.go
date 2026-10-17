package bridge

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

func TestArchiveInputsIgnoresOrdinaryArchives(t *testing.T) {
	root := filepath.Join(t.TempDir(), "diag_下载目录")
	if err := os.Mkdir(root, 0755); err != nil {
		t.Fatal(err)
	}
	good := packageFile(t, root, "zymmdiag_EC752JJ41240480D_202610042300.tgz")
	ignored := []string{}
	for _, name := range []string{"ugos-heif-fix.tar.gz", "heif_modern_x86_64.tar.gz", "改名日志.tgz"} {
		ignored = append(ignored, packageFile(t, root, name))
	}
	found, err := archiveInputs(context.Background(), []string{root})
	if err != nil || !reflect.DeepEqual(found, []string{good}) {
		t.Fatal("目录扫描没有过滤普通压缩包或误用了父目录名称", found, err)
	}
	// 直接选择任意名称的日志包仍可分析，不能复用目录发现的名称限制。
	if found, err := archiveInputs(context.Background(), ignored); err != nil || !reflect.DeepEqual(found, ignored) {
		t.Fatal("直接选择文件受到名称限制", found, err)
	}
}

// 真实桥接、稳定等待和分析器验证扫描统计及副作用，普通压缩包不能留下任务或报告。
func TestFolderScanIgnoresOrdinaryArchives(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, root := t.TempDir(), t.TempDir()
	good := packageFile(t, root, "diag_TEST_2610080900.tgz")
	ignored := []string{}
	for _, name := range []string{"ugos-heif-fix.tar.gz", "heif_modern_x86_64.tar.gz", "改名日志.tgz"} {
		ignored = append(ignored, packageFile(t, root, name))
	}
	config, err := json.Marshal(map[string]any{"watch_dirs": []string{root}, "monitor_enabled": false, "open_mode": "none"})
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "config.json"), config, 0600); err != nil {
		t.Fatal(err)
	}
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	var result monitor.ScanResult
	if m := c.request(t, "scan_folder", map[string]any{"root": root}); m.Error != "" || json.Unmarshal(m.Data, &result) != nil || result != (monitor.ScanResult{Found: 1, Queued: 1}) {
		t.Fatal("目录扫描统计包含普通压缩包", m)
	}
	c.wait(t, func(m wireMessage) bool {
		var task Task
		return m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.Source == good && task.State == "succeeded"
	})
	if m := c.request(t, "scan_folder", map[string]any{"root": root}); m.Error != "" || json.Unmarshal(m.Data, &result) != nil || result != (monitor.ScanResult{Found: 1, Skipped: 1}) {
		t.Fatal("重复扫描统计或去重错误", m)
	}
	for _, path := range ignored {
		for _, m := range c.seen {
			var task Task
			if m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.Source == path {
				t.Fatal("普通压缩包产生任务", task)
			}
		}
		if _, err := os.Stat(analyzer.OutputDirectory(path, "")); !os.IsNotExist(err) {
			t.Fatal("普通压缩包产生解压结果或报告", path, err)
		}
	}
	if m := c.request(t, "enqueue", map[string]any{"paths": []string{ignored[2]}}); m.Error != "" || string(m.Data) != "1" {
		t.Fatal("任意名称日志包不能手动分析", m)
	}
	c.wait(t, func(m wireMessage) bool {
		var task Task
		return m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.Source == ignored[2] && task.State == "succeeded"
	})
}

// new 保留成功去重；拖入等手动入口使用 reanalyze，成功后重复提交仍可重做。
func TestNewInputProtocolDeduplicationAndExplicitReanalysis(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, root := t.TempDir(), t.TempDir()
	chosen := packageFile(t, root, "diag_chosen.tgz")
	unrelated := packageFile(t, root, "diag_unrelated.tgz")
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	if m := c.request(t, "enqueue", map[string]any{"paths": []string{chosen}, "mode": "new"}); m.Error != "" || string(m.Data) != "1" {
		t.Fatal(m)
	}
	c.wait(t, func(m wireMessage) bool {
		var task Task
		return m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.Source == chosen && task.State == "succeeded"
	})
	if m := c.request(t, "enqueue", map[string]any{"paths": []string{chosen}, "mode": "new"}); m.Error != "" || string(m.Data) != "0" {
		t.Fatal("new 模式未保留成功去重", m)
	}
	if _, err := os.Stat(analyzer.OutputDirectory(unrelated, "")); !os.IsNotExist(err) {
		t.Fatal("未选择包产生输出", err)
	}
	if m := c.request(t, "enqueue", map[string]any{"paths": []string{chosen}, "mode": "unknown"}); m.Error == "" {
		t.Fatal("无效模式意外变为重新分析", m)
	}
	if m := c.request(t, "enqueue", map[string]any{"paths": []string{chosen}, "mode": "reanalyze"}); m.Error != "" || string(m.Data) != "1" {
		t.Fatal("明确重新分析受阻", m)
	}
	c.wait(t, func(m wireMessage) bool {
		var task Task
		return m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.Source == chosen && task.State == "succeeded"
	})
}

// 手动入口发送相同 reanalyze 意图；重复成功包每次生成新任务，不扩大到未选择包。
func TestManualDropReanalyzesSuccessfulPackage(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	dir, root := t.TempDir(), t.TempDir()
	chosen := packageFile(t, root, "diag_manual.tgz")
	unrelated := packageFile(t, root, "diag_unrelated.tgz")
	c := startClient(t, dir)
	if m := c.request(t, "initialize", nil); m.Error != "" {
		t.Fatal(m)
	}
	ids := map[string]bool{}
	for attempt := 0; attempt < 3; attempt++ {
		first := len(c.seen)
		if m := c.request(t, "enqueue", map[string]any{"paths": []string{chosen, chosen}, "mode": "reanalyze"}); m.Error != "" || string(m.Data) != "1" {
			t.Fatal("手动重复成功包未入队或同批重复产生多个任务", attempt, m)
		}
		var queued Task
		for _, m := range c.seen[first:] {
			var task Task
			if m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.Source == chosen && task.State == "waiting" {
				queued = task
				break
			}
		}
		if queued.ID == "" || ids[queued.ID] {
			t.Fatal("重新分析没有生成独立任务", queued)
		}
		// 重做会同时刷新旧成功任务的报告归属，且事件可能早于响应；只等待本次入队 ID。
		succeeded := func(m wireMessage) bool {
			var task Task
			return m.Event == "task" && json.Unmarshal(m.Data, &task) == nil && task.ID == queued.ID && task.State == "succeeded"
		}
		completed := false
		for _, m := range c.seen[first:] {
			completed = completed || succeeded(m)
		}
		if !completed {
			c.wait(t, succeeded)
		}
		ids[queued.ID] = true
		if m := c.request(t, "enqueue", map[string]any{"paths": []string{chosen}, "mode": "new"}); m.Error != "" || string(m.Data) != "0" {
			t.Fatal("手动重做破坏了 new 模式的成功去重", m)
		}
	}
	if _, err := os.Stat(analyzer.OutputDirectory(unrelated, "")); !os.IsNotExist(err) {
		t.Fatal("手动重做扩大到未选择包", err)
	}
}

func TestArchiveInputsMixedRecursiveAndReadOnly(t *testing.T) {
	root := t.TempDir()
	for _, dir := range []string{"日志 目录/子目录", "日志 目录/Temp", "日志 目录/子目录/Temp", "第二个目录", "空目录"} {
		if err := os.MkdirAll(filepath.Join(root, dir), 0700); err != nil {
			t.Fatal(err)
		}
	}
	paths := []string{}
	for _, name := range []string{"独立.TGZ", "日志 目录/diag_a.tgz", "日志 目录/子目录/zymmdiag_b.tar.gz", "日志 目录/子目录/DIAG_c.tgz.1.temp", "日志 目录/子目录/Temp/diag_d.tgz", "第二个目录/diag_e.tgz"} {
		p := filepath.Join(root, name)
		if err := os.WriteFile(p, []byte("source"), 0600); err != nil {
			t.Fatal(err)
		}
		paths = append(paths, p)
	}
	for _, name := range []string{"日志 目录/Temp/diag_excluded.tgz", "日志 目录/not-a-package.gz", "日志 目录/not-a-package.temp"} {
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
	path := packageFile(t, outside, "diag_outside.tgz")
	link := filepath.Join(root, "diag_linked.tgz")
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
	a, b := packageFile(t, root, "a.tgz"), packageFile(t, root, "diag_b.tar.gz")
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
