package monitor

import (
	"archive/zip"
	"context"
	"os"
	"path/filepath"
	"testing"
)

func clientZipFixture(t *testing.T, path string, files map[string]string) {
	t.Helper()
	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	z := zip.NewWriter(f)
	for name, text := range files {
		w, err := z.Create(name)
		if err != nil {
			t.Fatal(err)
		}
		if _, err = w.Write([]byte(text)); err != nil {
			t.Fatal(err)
		}
	}
	if err := z.Close(); err != nil {
		t.Fatal(err)
	}
	f.Close()
}

func TestDirectoryNamedZipKeepsDirectoryAnalysis(t *testing.T) {
	source := filepath.Join(t.TempDir(), "logs.zip")
	if err := os.Mkdir(source, 0755); err != nil {
		t.Fatal(err)
	}
	store := testStore(t)
	events := make(chan Event, 30)
	e := NewEngine(store, func(ev Event) { events <- ev })
	defer e.Stop()
	if e.EnqueueManual([]string{source}) != 1 {
		t.Fatal("目录输入未接收")
	}
	queued := awaitEvent(t, events, "queued")
	if queued.ProcessingKind != "" || len(e.clientControls) != 0 {
		t.Fatal("不能仅因目录名后缀 ZIP 改为客户端任务")
	}
	e.execute(takeJob(t, e))
	done := awaitEvent(t, events, "done")
	if done.Result.ReportPath == "" {
		t.Fatal("目录输入应保留原有分析行为")
	}
}

func TestClientZipDetectionAndExtraction(t *testing.T) {
	root := t.TempDir()
	source := filepath.Join(root, "renamed.zip")
	clientZipFixture(t, source, map[string]string{
		"wrapper/MainProcess_win32_80330.log":  "UGREEN NAS 1.21.0.80330",
		"wrapper/UgreenNasPro_win32_80330.log": "UGREEN NAS 1.21.0.80330",
		"wrapper/player/log.txt":               "original text",
	})
	if !IsLogArchive(source) {
		t.Fatal("改名的 Windows ZIP 应被目录发现")
	}
	store := testStore(t)
	events := make(chan Event, 30)
	e := NewEngine(store, func(ev Event) { events <- ev })
	defer e.Stop()
	e.Start()
	if e.EnqueueManual([]string{source}) != 1 {
		t.Fatal("显式 ZIP 未入队")
	}
	done := awaitEvent(t, events, "done")
	if done.ClientType != "Windows" || done.Result.ReportPath != "" {
		t.Fatal("客户端不得生成 NAS 报告", done)
	}
	text, err := os.ReadFile(filepath.Join(done.Result.OutputDir, "wrapper/player/log.txt"))
	if err != nil || string(text) != "original text" {
		t.Fatal(err, string(text))
	}
	if !IsOutputDirectoryForScan(done.Result.OutputDir) {
		t.Fatal("结果目录应从扫描中排除")
	}
	plain := filepath.Join(root, "plain.zip")
	clientZipFixture(t, plain, map[string]string{"photo.txt": "data"})
	if IsLogArchive(plain) {
		t.Fatal("普通 ZIP 不得自动入队")
	}
	if e.EnqueueManual([]string{plain}) != 1 {
		t.Fatal("显式 ZIP 应允许仅解压")
	}
	awaitEvent(t, events, "done")
	if e.EnqueueNewInputs([]string{source}) != 0 {
		t.Fatal("未变化的源包应去重")
	}
	for _, bad := range []string{"../escape.log", "C:/outside.log", "CON.txt", "a:stream", "folder\\file.log", "folder./log", "folder /log", "NUL", "/absolute"} {
		p := filepath.Join(root, "bad.zip")
		clientZipFixture(t, p, map[string]string{bad: "x"})
		if _, err := extractClientZip(context.Background(), p, filepath.Join(root, "bad")); err == nil {
			t.Fatal("不安全条目被接受", bad)
		}
	}
	duplicate := filepath.Join(root, "duplicate.zip")
	clientZipFixture(t, duplicate, map[string]string{"A.log": "a", "a.log": "b"})
	if _, err := extractClientZip(context.Background(), duplicate, filepath.Join(root, "duplicate")); err == nil {
		t.Fatal("Windows 大小写重名未拒绝")
	}
	link := filepath.Join(root, "link.zip")
	f, err := os.Create(link)
	if err != nil {
		t.Fatal(err)
	}
	z := zip.NewWriter(f)
	header := &zip.FileHeader{Name: "link"}
	header.SetMode(os.ModeSymlink | 0777)
	w, err := z.CreateHeader(header)
	if err != nil {
		t.Fatal(err)
	}
	w.Write([]byte("../outside"))
	z.Close()
	f.Close()
	if _, err := extractClientZip(context.Background(), link, filepath.Join(root, "link")); err == nil {
		t.Fatal("ZIP 链接未拒绝")
	}
	// 篡改存储条目的内容但不更新 CRC，完整输出发布前必须发现损坏。
	corrupt := filepath.Join(root, "crc.zip")
	clientZipFixture(t, corrupt, map[string]string{"log.txt": "original"})
	reader, err := zip.OpenReader(corrupt)
	if err != nil {
		t.Fatal(err)
	}
	offset, err := reader.File[0].DataOffset()
	reader.Close()
	if err != nil {
		t.Fatal(err)
	}
	bytes, err := os.ReadFile(corrupt)
	if err != nil {
		t.Fatal(err)
	}
	bytes[offset] ^= 0xff
	os.WriteFile(corrupt, bytes, 0644)
	if _, err := extractClientZip(context.Background(), corrupt, filepath.Join(root, "crc")); err == nil {
		t.Fatal("CRC 损坏未拒绝")
	}
	if _, err := os.Stat(filepath.Join(root, "crc")); !os.IsNotExist(err) {
		t.Fatal("损坏输出被发布")
	}
}
