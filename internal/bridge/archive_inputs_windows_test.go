//go:build windows

package bridge

import (
	"context"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"golang.org/x/sys/windows"
)

// 目录联接无需符号链接权限，验证 Windows 实际 reparse point 不会绕过扫描排除。
func TestArchiveInputsSkipJunctions(t *testing.T) {
	root, outside := t.TempDir(), t.TempDir()
	archive := packageFile(t, root, "diag_inside.tgz")
	outsideArchive := packageFile(t, outside, "diag_outside.tgz")
	link := filepath.Join(root, "目录联接")
	command := "New-Item -ItemType Junction -Path '" + strings.ReplaceAll(link, "'", "''") +
		"' -Value '" + strings.ReplaceAll(outside, "'", "''") + "' -ErrorAction Stop | Out-Null"
	if output, err := exec.Command("powershell.exe", "-NoProfile", "-NonInteractive", "-Command", command).CombinedOutput(); err != nil {
		t.Fatalf("创建隔离目录联接失败：%v %s", err, output)
	}
	t.Cleanup(func() {
		if err := os.Remove(link); err != nil {
			t.Error("移除测试目录联接失败：", err)
		}
	})
	if found, err := archiveInputs(context.Background(), []string{root}); err != nil || len(found) != 1 || found[0] != archive {
		t.Fatal("扫描不应跟随目录联接：", found, err)
	}
	if found, err := archiveInputs(context.Background(), []string{link}); err == nil || found != nil || !strings.Contains(err.Error(), link) {
		t.Fatal("显式选择目录联接应整批拒绝：", found, err)
	}
	if _, err := os.Stat(outsideArchive); err != nil {
		t.Fatal("扫描不应改变联接目标：", err)
	}
	// selected 直接接收文件路径，必须重新检查祖先联接，不能依赖先前的只读目录遍历。
	dir := t.TempDir()
	config, _ := json.Marshal(map[string]any{"watch_dirs": []string{root}, "monitor_enabled": false})
	if err := os.WriteFile(filepath.Join(dir, "config.json"), config, 0600); err != nil {
		t.Fatal(err)
	}
	c := startClient(t, dir)
	c.request(t, "initialize", nil)
	if m := c.request(t, "scan_folder", map[string]any{"root": root, "mode": "selected", "paths": []string{archive, filepath.Join(link, filepath.Base(outsideArchive))}}); m.Error == "" {
		t.Fatal("所选日志包通过祖先联接绕过范围限制", m)
	}
	if m := c.request(t, "snapshot", nil); !strings.Contains(string(m.Data), `"tasks":[]`) {
		t.Fatal("联接批次失败却留下部分任务", m)
	}
}

// 使用 TEMP 中的真实 NTFS 访问限制，验证权限错误不会把之前扫描的包部分入队。
// 只修改本测试新建目录的 ACL，并在临时目录清理前恢复原权限。
func TestArchiveInputsPermissionFailure(t *testing.T) {
	root := t.TempDir()
	archive := packageFile(t, root, "a.tgz")
	denied := filepath.Join(root, "无读取权限")
	if err := os.Mkdir(denied, 0700); err != nil {
		t.Fatal(err)
	}
	original, err := windows.GetNamedSecurityInfo(denied, windows.SE_FILE_OBJECT, windows.DACL_SECURITY_INFORMATION)
	if err != nil {
		t.Fatal(err)
	}
	dacl, _, err := original.DACL()
	if err != nil {
		t.Fatal(err)
	}
	control, _, err := original.Control()
	if err != nil {
		t.Fatal(err)
	}
	restoreFlags := windows.SECURITY_INFORMATION(windows.DACL_SECURITY_INFORMATION | windows.UNPROTECTED_DACL_SECURITY_INFORMATION)
	if control&windows.SE_DACL_PROTECTED != 0 {
		restoreFlags = windows.DACL_SECURITY_INFORMATION | windows.PROTECTED_DACL_SECURITY_INFORMATION
	}
	t.Cleanup(func() {
		if err := windows.SetNamedSecurityInfo(denied, windows.SE_FILE_OBJECT, restoreFlags, nil, nil, dacl, nil); err != nil {
			t.Error("恢复测试目录权限失败：", err)
		}
	})
	blocked, err := windows.SecurityDescriptorFromString("D:P(D;;FR;;;WD)")
	if err != nil {
		t.Fatal(err)
	}
	blockedACL, _, err := blocked.DACL()
	if err != nil {
		t.Fatal(err)
	}
	if err := windows.SetNamedSecurityInfo(denied, windows.SE_FILE_OBJECT,
		windows.DACL_SECURITY_INFORMATION|windows.PROTECTED_DACL_SECURITY_INFORMATION, nil, nil, blockedACL, nil); err != nil {
		t.Fatal(err)
	}
	found, err := archiveInputs(context.Background(), []string{archive, denied})
	if err == nil || found != nil || !strings.Contains(err.Error(), denied) || !strings.Contains(err.Error(), "没有读取权限") {
		t.Fatal("权限错误应返回路径、中文原因且不返回部分批次：", found, err)
	}
}
