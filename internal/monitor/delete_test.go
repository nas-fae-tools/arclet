package monitor

import (
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestDeleteScopesAndProtection(t *testing.T) {
	for _, scope := range []int{0, 1, 2} {
		t.Run(string(rune('0'+scope)), func(t *testing.T) {
			s := testStore(t)
			e := NewEngine(s, nil)
			defer e.Stop()
			root := t.TempDir()
			input := filepath.Join(root, "sample.tgz")
			out := filepath.Join(root, "sample")
			if err := os.WriteFile(input, []byte("source"), 0644); err != nil {
				t.Fatal(err)
			}
			if err := os.Mkdir(out, 0755); err != nil {
				t.Fatal(err)
			}
			if err := e.DeleteFiles(input, scope != 1, scope != 0); err != nil {
				t.Fatal(err)
			}
			_, sourceErr := os.Stat(input)
			_, outputErr := os.Stat(out)
			if os.IsNotExist(sourceErr) != (scope != 1) || os.IsNotExist(outputErr) != (scope != 0) {
				t.Fatal("删除范围错误")
			}
		})
	}
	s := testStore(t)
	e := NewEngine(s, nil)
	defer e.Stop()
	root := t.TempDir()
	input := filepath.Join(root, "protected.tgz")
	out := filepath.Join(root, "protected")
	os.WriteFile(input, []byte("source"), 0644)
	os.Mkdir(out, 0755)
	e.opMu.Lock()
	err := e.DeleteFiles(input, true, true)
	e.opMu.Unlock()
	if err == nil {
		t.Fatal("活动分析没有立即拒绝删除")
	}
	e.queued[keyFor(input)] = job{path: input, output: out}
	if e.DeleteFiles(input, true, true) == nil {
		t.Fatal("等待任务没有保护")
	}
	delete(e.queued, keyFor(input))
	if err := s.Record(keyFor(out), Record{OutputDir: out}); err != nil {
		t.Fatal(err)
	}
	if e.DeleteFiles(input, true, true) == nil {
		t.Fatal("目录输入没有保护")
	}
	if _, err := os.Stat(input); err != nil {
		t.Fatal("保护失败，源文件丢失")
	}
}
func TestDeleteRejectsAncestorLink(t *testing.T) {
	s := testStore(t)
	e := NewEngine(s, nil)
	defer e.Stop()
	root, target := t.TempDir(), t.TempDir()
	link := filepath.Join(root, "link")
	if err := os.Symlink(target, link); err != nil {
		if runtime.GOOS != "windows" {
			t.Skipf("系统不允许创建链接：%v", err)
		}
		// 普通 Windows 账户通常不能创建符号链接，目录联接不需该权限，同样必须被保护。
		if output, junctionErr := exec.Command("cmd", "/c", "mklink", "/J", link, target).CombinedOutput(); junctionErr != nil {
			t.Fatalf("无法创建目录联接验收保护：%v；%s", junctionErr, output)
		}
	}
	input := filepath.Join(target, "sample.tgz")
	os.WriteFile(input, []byte("source"), 0644)
	if e.DeleteFiles(filepath.Join(link, "sample.tgz"), true, true) == nil {
		t.Fatal("祖先链接未保护")
	}
	if _, err := os.Stat(input); err != nil {
		t.Fatal(err)
	}
	out := orphanOutput(t, target, "diag_linked")
	if e.DeleteDirectory(filepath.Join(link, "diag_linked")) == nil {
		t.Fatal("目录删除的祖先链接未保护")
	}
	if _, err := os.Stat(out); err != nil {
		t.Fatal("链接保护失败，实际目录被删除", err)
	}
}

func TestConfirmedCleanupDoesNotExpandScope(t *testing.T) {
	s := testStore(t)
	root := t.TempDir()
	if err := s.Update(func(c *Config) { c.WatchDirs = []string{root} }); err != nil {
		t.Fatal(err)
	}
	one, two := makeOldOutput(t, root, "one"), makeOldOutput(t, root, "two")
	ch := make(chan Event, 20)
	e := NewEngine(s, func(ev Event) { ch <- ev })
	defer e.Stop()
	if !e.CleanSelected([]string{one}) {
		t.Fatal("未接受清理请求")
	}
	if ev := awaitEvent(t, ch, "clean_done"); !strings.Contains(ev.Message, "范围已变化") {
		t.Fatal(ev)
	}
	for _, path := range []string{one, two} {
		if _, err := os.Stat(path); err != nil {
			t.Fatal("扩大清单时不应删除", err)
		}
	}
	// 完成通知早于 goroutine 释放清理标志，先 Stop 等待本次操作结束，再验证完整确认范围。
	e.Stop()
	next := NewEngine(s, func(ev Event) { ch <- ev })
	defer next.Stop()
	if !next.CleanSelected([]string{one, two}) {
		t.Fatal("未接受完整清单")
	}
	awaitEvent(t, ch, "clean_done")
	for _, path := range []string{one, two} {
		if _, err := os.Stat(path); !os.IsNotExist(err) {
			t.Fatal("已确认过期输出未清理", err)
		}
	}
}
