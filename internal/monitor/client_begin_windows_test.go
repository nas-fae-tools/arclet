package monitor

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"golang.org/x/sys/windows"
)

func TestMobileBeginInaccessibleResult(t *testing.T) {
	root := t.TempDir()
	s := testStore(t)
	s.Update(func(c *Config) { c.WatchDirs = []string{root} })
	e := NewEngine(s, nil)
	defer e.Stop()
	source, archive := filepath.Join(root, "ios.zip"), filepath.Join(root, "ios-decoded.zip")
	clientZipFixture(t, source, map[string]string{"encrypted": "source"})
	clientZipFixture(t, archive, map[string]string{"decoded": "result"})
	if err := e.RegisterClientArtifacts(source, archive, "", "iOS", false); err != nil {
		t.Fatal(err)
	}
	if err := e.ClientActivity(root, true); err != nil {
		t.Fatal(err)
	}
	// 独占打开模拟真实的权限/占用读取失败，不修改 ACL，也不触及用户目录。
	name, _ := windows.UTF16PtrFromString(archive)
	handle, err := windows.CreateFile(name, windows.GENERIC_READ, 0, nil, windows.OPEN_EXISTING, 0, 0)
	if err != nil {
		t.Fatal(err)
	}
	_, beginErr := e.BeginClientArtifacts(source, "iOS")
	windows.CloseHandle(handle)
	if beginErr == nil || !strings.Contains(beginErr.Error(), "暂不可访问") {
		t.Fatal("读取失败应保留原始原因，不能误报身份已变化", beginErr)
	}
	if s.Records()[keyFor(source)].Client.Pending {
		t.Fatal("核验失败也修改了旧登记")
	}
	if _, err := os.Stat(archive); err != nil {
		t.Fatal("读取失败后原文件应保留", err)
	}
	if begin, err := e.BeginClientArtifacts(source, "iOS"); err != nil || begin.ResultArchive != archive || begin.ResetDecode {
		t.Fatal("解除占用后应继续核验原结果", begin, err)
	}
}

func TestMobileBeginRejectsSourceLink(t *testing.T) {
	root := t.TempDir()
	s := testStore(t)
	s.Update(func(c *Config) { c.WatchDirs = []string{root} })
	e := NewEngine(s, nil)
	defer e.Stop()
	target, source := filepath.Join(root, "target.zip"), filepath.Join(root, "ios.zip")
	clientZipFixture(t, target, map[string]string{"encrypted": "source"})
	if err := os.Symlink(target, source); err != nil {
		t.Skipf("当前账户不允许创建隔离测试链接：%v", err)
	}
	if err := e.ClientActivity(root, true); err != nil {
		t.Fatal(err)
	}
	if _, err := e.BeginClientArtifacts(source, "iOS"); err == nil || !strings.Contains(err.Error(), "链接") {
		t.Fatal("不能对链接原包重新绑定", err)
	}
}

func TestDeleteClientLockedOutputKeepsOriginal(t *testing.T) {
	root := t.TempDir()
	engine := NewEngine(testStore(t), nil)
	defer engine.Stop()
	source := filepath.Join(root, "windows.zip")
	clientZipFixture(t, source, map[string]string{"active.log": "occupied"})
	engine.EnqueueManual([]string{source})
	engine.execute(takeJob(t, engine))
	plan, err := engine.PreviewClientDelete(source)
	if err != nil {
		t.Fatal(err)
	}
	name, err := windows.UTF16PtrFromString(filepath.Join(plan.Output, "active.log"))
	if err != nil {
		t.Fatal(err)
	}
	handle, err := windows.CreateFile(name, windows.GENERIC_READ, windows.FILE_SHARE_READ, nil, windows.OPEN_EXISTING, 0, 0)
	if err != nil {
		t.Fatal(err)
	}
	defer windows.CloseHandle(handle)
	removed, err := engine.DeleteClientSelection(plan, 2)
	if err == nil || len(removed) != 0 || !strings.Contains(err.Error(), plan.Output) || !strings.Contains(err.Error(), source) {
		t.Fatal(removed, err)
	}
	if _, err = os.Stat(source); err != nil {
		t.Fatal("占用结果目录时须保留原包", err)
	}
}
