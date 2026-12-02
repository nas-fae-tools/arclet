package monitor

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestDeviceSerialReadsNASIdentityAndConflicts(t *testing.T) {
	root := t.TempDir()
	file := filepath.Join(root, "sysinfo.json")
	write := func(body string) {
		t.Helper()
		if err := os.WriteFile(file, []byte(body), 0600); err != nil {
			t.Fatal(err)
		}
	}
	write(`{"disk":{"sn":"DISK-WRONG"},"sn":"NAS-123"}`)
	if got, err := directoryDeviceSerial(t.Context(), root); err != nil || got != "NAS-123" {
		t.Fatal(got, err)
	}
	other := filepath.Join(root, "sysinfo-old.json")
	if err := os.WriteFile(other, []byte(`{"sn":"OTHER-NAS"}`), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := directoryDeviceSerial(t.Context(), root); err == nil || !strings.Contains(err.Error(), "不同设备") {
		t.Fatal(err)
	}
	if err := os.Remove(other); err != nil {
		t.Fatal(err)
	}
	write(`{"disk":{"sn":"DISK-ONLY"}}`)
	if got, err := directoryDeviceSerial(t.Context(), root); err != nil || got != "" {
		t.Fatal(got, err)
	}
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if _, err := directoryDeviceSerial(ctx, root); err != context.Canceled {
		t.Fatal(err)
	}
	write(strings.Repeat(" ", deviceInfoLimit+1))
	if _, err := directoryDeviceSerial(t.Context(), root); err == nil {
		t.Fatal("未限制身份文件大小")
	}
}

func TestDeviceSerialArchiveFallbackAndLinks(t *testing.T) {
	root := t.TempDir()
	store, err := NewStore(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	e := NewEngine(store, nil)
	archive := filepath.Join(root, "renamed.tgz")
	writeDiagArchive(t, archive, "diag_device", map[string]string{
		"sysinfo.json":        `{"sn":"NAS-ARCHIVE"}`,
		"report/sysinfo.json": `{"sn":"IGNORE-REPORT"}`,
	})
	serial, err := e.ResolveDeviceSerial(t.Context(), archive, filepath.Join(root, "missing"))
	if err != nil || serial != "NAS-ARCHIVE" {
		t.Fatal(serial, err)
	}
	e.opMu.Lock()
	_, err = e.ResolveDeviceSerial(t.Context(), archive, "")
	e.opMu.Unlock()
	if err == nil {
		t.Fatal("未保护正在写入的任务")
	}
	link := filepath.Join(root, "linked.tgz")
	if err := os.Symlink(archive, link); err != nil {
		t.Skip("当前环境不能创建测试链接", err)
	}
	if _, err := e.ResolveDeviceSerial(t.Context(), link, ""); err == nil {
		t.Fatal("穿透了日志包链接")
	}
}
