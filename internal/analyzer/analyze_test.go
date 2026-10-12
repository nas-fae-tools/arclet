package analyzer

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"context"
	"errors"
	"fmt"
	"log"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

const sampleLog = "2026-10-05 10:00:00 kernel: BUG: kernel NULL pointer dereference\n"

func writeGzip(t *testing.T, path string, data []byte) {
	t.Helper()
	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	z := gzip.NewWriter(f)
	if _, err := z.Write(data); err != nil {
		t.Fatal(err)
	}
	if err := z.Close(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
}

func archiveBytes(t *testing.T, members map[string][]byte) []byte {
	t.Helper()
	var b bytes.Buffer
	gz := gzip.NewWriter(&b)
	tr := tar.NewWriter(gz)
	for name, data := range members {
		if err := tr.WriteHeader(&tar.Header{Name: name, Mode: 0644, Size: int64(len(data))}); err != nil {
			t.Fatal(err)
		}
		if _, err := tr.Write(data); err != nil {
			t.Fatal(err)
		}
	}
	if err := tr.Close(); err != nil {
		t.Fatal(err)
	}
	if err := gz.Close(); err != nil {
		t.Fatal(err)
	}
	return b.Bytes()
}

func analyzeWithin(t *testing.T, ctx context.Context, opts Options) (Result, error) {
	t.Helper()
	type response struct {
		result Result
		err    error
	}
	ch := make(chan response, 1)
	go func() { r, err := Analyze(ctx, opts); ch <- response{r, err} }()
	select {
	case r := <-ch:
		return r.result, r.err
	case <-time.After(5 * time.Second):
		t.Fatal("取消后分析未退出，工作队列可能阻塞")
		return Result{}, nil
	}
}

// 连续分析使用真实引擎，验证本次清理清单不会删除前一个包的副本或已有明文。
func TestAnalyzeSequentialIsolation(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := t.TempDir()
	a, b := filepath.Join(root, "第一个 包"), filepath.Join(root, "第二个 包")
	for _, dir := range []string{a, b} {
		if err := os.MkdirAll(dir, 0755); err != nil {
			t.Fatal(err)
		}
		writeGzip(t, filepath.Join(dir, "dmesg.txt.gz"), []byte(sampleLog))
	}
	r1, err := Analyze(context.Background(), Options{Target: a})
	if err != nil || r1.Issues == 0 {
		t.Fatalf("首包: %+v %v", r1, err)
	}
	r2, err := Analyze(context.Background(), Options{Target: b, CleanGz: true})
	if err != nil || r2.Issues != r1.Issues {
		t.Fatalf("次包状态串用: %+v %v", r2, err)
	}
	if _, err := os.Stat(filepath.Join(a, "dmesg.txt")); err != nil {
		t.Fatal("清理删除了前一个任务的副本", err)
	}
	if _, err := os.Stat(filepath.Join(b, "dmesg.txt")); !os.IsNotExist(err) {
		t.Fatal("本次副本未清理", err)
	}
	if _, err := os.Stat(filepath.Join(b, "dmesg.txt.gz")); err != nil {
		t.Fatal("原始压缩日志被删除", err)
	}
	// 已存在的明文文件不能进入本次清理清单。
	plain := filepath.Join(b, "dmesg.txt")
	if err := os.WriteFile(plain, []byte(sampleLog), 0644); err != nil {
		t.Fatal(err)
	}
	if _, err := Analyze(context.Background(), Options{Target: b, CleanGz: true}); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(plain); err != nil {
		t.Fatal("删除了已有明文", err)
	}
}

func TestAnalyzeArchiveCompatibility(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	for _, name := range []string{"诊断 包.tgz", "NAS.TGZ", "重复.tgz（1）.temp", "嵌套.tar.gz"} {
		t.Run(name, func(t *testing.T) {
			root := t.TempDir()
			path := filepath.Join(root, name)
			if err := os.WriteFile(path, archiveBytes(t, map[string][]byte{"nested/logs/dmesg.txt": []byte(sampleLog)}), 0644); err != nil {
				t.Fatal(err)
			}
			r, err := Analyze(context.Background(), Options{Target: path})
			if err != nil || r.Issues == 0 {
				t.Fatalf("%+v %v", r, err)
			}
			if !filepath.IsAbs(r.ReportPath) || !strings.HasSuffix(r.ReportPath, filepath.Join("report", "report.html")) {
				t.Fatal(r.ReportPath)
			}
			if filepath.Clean(r.OutputDir) == filepath.Clean(path) {
				t.Fatal("输出目录错误地使用源包路径")
			}
			data, err := os.ReadFile(r.ReportPath)
			if err != nil || !bytes.Contains(data, []byte("空指针引用")) {
				t.Fatalf("报告缺少诊断结果: %v", err)
			}
		})
	}
}

func TestAnalyzeBadArchiveThenSuccess(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	valid := archiveBytes(t, map[string][]byte{"dmesg.txt": []byte(sampleLog)})
	checksum := append([]byte{}, valid...)
	checksum[len(checksum)-8] ^= 0xff
	for name, data := range map[string][]byte{"坏包.tgz": []byte("bad gzip"), "截断.tgz": valid[:len(valid)/2], "校验错.tgz": checksum} {
		p := filepath.Join(t.TempDir(), name)
		if err := os.WriteFile(p, data, 0644); err != nil {
			t.Fatal(err)
		}
		r, err := Analyze(context.Background(), Options{Target: p})
		if !errors.Is(err, ErrIncompleteArchive) {
			t.Fatalf("%s: %+v %v", name, r, err)
		}
		if r.ReportPath != "" {
			t.Fatal("坏包返回了成功报告")
		}
	}
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "dmesg.txt"), []byte(sampleLog), 0644); err != nil {
		t.Fatal(err)
	}
	if r, err := Analyze(context.Background(), Options{Target: dir}); err != nil || r.Issues == 0 {
		t.Fatalf("坏包后未恢复: %+v %v", r, err)
	}
}

type callbackWriter func([]byte)

func (w callbackWriter) Write(p []byte) (int, error) { w(p); return len(p), nil }

// 在遍历结束后取消，覆盖无缓冲任务通道的发送方和全部扫描 worker。
func TestAnalyzeCancelScanThenSuccess(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := t.TempDir()
	for i := 0; i < 40; i++ {
		if err := os.WriteFile(filepath.Join(root, fmt.Sprintf("dmesg.txt.%d", i)), []byte(sampleLog), 0644); err != nil {
			t.Fatal(err)
		}
	}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	logger := log.New(callbackWriter(func(p []byte) {
		if bytes.Contains(p, []byte("文件遍历完成")) {
			cancel()
		}
	}), "", 0)
	_, err := analyzeWithin(t, ctx, Options{Target: root, Logger: logger})
	if !errors.Is(err, context.Canceled) {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(root, "report", "report.html")); !os.IsNotExist(err) {
		t.Fatal("取消任务留下了完整报告", err)
	}
	if r, err := Analyze(context.Background(), Options{Target: root}); err != nil || r.Issues == 0 {
		t.Fatalf("取消后未恢复: %+v %v", r, err)
	}
}

func TestAnalyzeCancelReportPreservesPreviousReport(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := t.TempDir()
	if err := os.MkdirAll(filepath.Join(root, "report"), 0755); err != nil {
		t.Fatal(err)
	}
	report := filepath.Join(root, "report", "report.html")
	if err := os.WriteFile(report, []byte("previous report"), 0644); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	_, err := analyzeWithin(t, ctx, Options{Target: root, OnProgress: func(s string) {
		if s == "正在生成诊断报告" {
			cancel()
		}
	}})
	if !errors.Is(err, context.Canceled) {
		t.Fatal(err)
	}
	data, err := os.ReadFile(report)
	if err != nil || string(data) != "previous report" {
		t.Fatalf("取消覆盖了旧报告: %q %v", data, err)
	}
}

// 后台解压出现异常时必须等待所有句柄释放，随后仍能分析下一包。
func TestAnalyzeWorkerPanicAndCancelExtraction(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := t.TempDir()
	for i := 0; i < 20; i++ {
		writeGzip(t, filepath.Join(root, fmt.Sprintf("dmesg.txt.%d.gz", i)), []byte(sampleLog))
	}
	var once sync.Once
	logger := log.New(callbackWriter(func(p []byte) {
		if bytes.Contains(p, []byte("解压完成")) {
			once.Do(func() { panic("模拟工作协程异常") })
		}
	}), "", 0)
	_, err := analyzeWithin(t, context.Background(), Options{Target: root, Logger: logger})
	if err == nil || !strings.Contains(err.Error(), "工作协程异常") {
		t.Fatal(err)
	}
	if _, err := Analyze(context.Background(), Options{Target: root}); err != nil {
		t.Fatal(err)
	}
	// 再从真实压缩包解压，在首个解压完成时取消，保证返回后可以立即移除整个输出。
	members := map[string][]byte{}
	data, err := os.ReadFile(filepath.Join(root, "dmesg.txt.0.gz"))
	if err != nil {
		t.Fatal(err)
	}
	for i := 0; i < 25; i++ {
		members[fmt.Sprintf("logs/dmesg.txt.%d.gz", i)] = data
	}
	arc := filepath.Join(t.TempDir(), "cancel.tgz")
	if err := os.WriteFile(arc, archiveBytes(t, members), 0644); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	logger = log.New(callbackWriter(func(p []byte) {
		if bytes.Contains(p, []byte("解压完成")) {
			cancel()
		}
	}), "", 0)
	r, err := analyzeWithin(t, ctx, Options{Target: arc, Logger: logger})
	if !errors.Is(err, context.Canceled) {
		t.Fatal(err)
	}
	if err := os.RemoveAll(r.OutputDir); err != nil {
		t.Fatal("取消返回后文件仍被工作协程占用", err)
	}
}

func TestExtractArchiveBytesAndInnerGzip(t *testing.T) {
	payload := bytes.Repeat([]byte("日志\x00\xff\r\n"), (1<<20)/10+37)
	gzPath := filepath.Join(t.TempDir(), "source.gz")
	writeGzip(t, gzPath, payload)
	compressed, err := os.ReadFile(gzPath)
	if err != nil {
		t.Fatal(err)
	}
	members := map[string][]byte{
		"logs/plain.bin": payload,
		"logs/inner.gz":  compressed,
		"small.txt":      []byte("短文件\n"),
		"empty.txt":      {},
	}
	arc := filepath.Join(t.TempDir(), "bytes.tgz")
	if err := os.WriteFile(arc, archiveBytes(t, members), 0644); err != nil {
		t.Fatal(err)
	}
	out := t.TempDir()
	if err := os.MkdirAll(filepath.Join(out, "logs"), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(out, "logs", "inner"), []byte("旧截断副本"), 0644); err != nil {
		t.Fatal(err)
	}
	task := taskSession(nil)
	n, incomplete, err := extractArchive(arc, out, task)
	if err != nil || incomplete || n != len(members) {
		t.Fatalf("解包结果: n=%d incomplete=%v err=%v", n, incomplete, err)
	}
	for name, want := range members {
		got, err := os.ReadFile(filepath.Join(out, filepath.FromSlash(name)))
		if err != nil || !bytes.Equal(got, want) {
			t.Fatalf("成员字节不一致 %s: len=%d want=%d err=%v", name, len(got), len(want), err)
		}
	}
	plain := filepath.Join(out, "logs", "inner")
	got, err := os.ReadFile(plain)
	if err != nil || !bytes.Equal(got, payload) {
		t.Fatalf("内层明文未完整重建: len=%d want=%d err=%v", len(got), len(payload), err)
	}
	if len(task.createdGzCopies) != 1 || task.createdGzCopies[0] != plain {
		t.Fatalf("明文清单错误: %v", task.createdGzCopies)
	}
}

func TestDecompressOneIntegrityAndForce(t *testing.T) {
	payload := bytes.Repeat([]byte("完整日志\r\n"), (1<<20)/10+37)
	gzPath := filepath.Join(t.TempDir(), "source.gz")
	writeGzip(t, gzPath, payload)
	valid, err := os.ReadFile(gzPath)
	if err != nil {
		t.Fatal(err)
	}
	badCRC := bytes.Clone(valid)
	badCRC[len(badCRC)-8] ^= 0xff
	for _, tc := range []struct {
		name string
		data []byte
		ok   bool
	}{
		{"success", valid, true},
		{"bad_crc", badCRC, false},
		{"truncated_body", valid[:len(valid)/2], false},
		{"truncated_tail", valid[:len(valid)-4], false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			p := filepath.Join(t.TempDir(), "inner.gz")
			if err := os.WriteFile(p, tc.data, 0644); err != nil {
				t.Fatal(err)
			}
			plain := strings.TrimSuffix(p, ".gz")
			old := []byte("旧截断副本")
			if err := os.WriteFile(plain, old, 0644); err != nil {
				t.Fatal(err)
			}
			task := taskSession(nil)
			if decompressOne(p, false, task) {
				t.Fatal("非 force 覆盖了已有明文")
			}
			got, err := os.ReadFile(plain)
			if err != nil || !bytes.Equal(got, old) || len(task.createdGzCopies) != 0 {
				t.Fatalf("已有副本被修改或登记: %q %v %v", got, err, task.createdGzCopies)
			}
			if ok := decompressOne(p, true, task); ok != tc.ok {
				t.Fatalf("force 返回 %v，期望 %v", ok, tc.ok)
			}
			if tc.ok {
				got, err := os.ReadFile(plain)
				if err != nil || !bytes.Equal(got, payload) {
					t.Fatalf("明文字节不一致: len=%d want=%d err=%v", len(got), len(payload), err)
				}
				if len(task.createdGzCopies) != 1 || task.createdGzCopies[0] != plain {
					t.Fatalf("成功明文未登记: %v", task.createdGzCopies)
				}
			} else {
				if _, err := os.Stat(plain); !os.IsNotExist(err) {
					t.Fatalf("失败留下不完整明文: %v", err)
				}
				if len(task.createdGzCopies) != 0 {
					t.Fatalf("失败明文被登记: %v", task.createdGzCopies)
				}
			}
			got, err = os.ReadFile(p)
			if err != nil || !bytes.Equal(got, tc.data) {
				t.Fatalf("原始内层 gz 被修改: %v", err)
			}
		})
	}
}

// 按读检查次数取消，避免依赖调度或计时；仅用于同步解压测试。
type cancelReadContext struct {
	context.Context
	cancel context.CancelFunc
	checks int
}

func (c *cancelReadContext) Err() error {
	c.checks++
	if c.checks == 6 {
		c.cancel()
	}
	return c.Context.Err()
}

func TestDecompressOneCancelDuringCopy(t *testing.T) {
	p := filepath.Join(t.TempDir(), "cancel.gz")
	writeGzip(t, p, bytes.Repeat([]byte(sampleLog), (2<<20)/len(sampleLog)+1))
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	task := taskSession(nil)
	task.ctx = &cancelReadContext{Context: ctx, cancel: cancel}
	if decompressOne(p, true, task) || !errors.Is(ctx.Err(), context.Canceled) {
		t.Fatal("读中取消未中止解压")
	}
	if _, err := os.Stat(strings.TrimSuffix(p, ".gz")); !os.IsNotExist(err) {
		t.Fatalf("取消留下不完整明文: %v", err)
	}
	if len(task.createdGzCopies) != 0 {
		t.Fatalf("取消明文被登记: %v", task.createdGzCopies)
	}
	if err := os.Remove(p); err != nil {
		t.Fatalf("取消后输入句柄未释放: %v", err)
	}
}

func TestArchiveMembersStayInsideOutput(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := t.TempDir()
	arc := filepath.Join(root, "safe.tgz")
	if err := os.WriteFile(arc, archiveBytes(t, map[string][]byte{"logs/../../outside.txt": []byte("escape"), "logs/dmesg.txt": []byte(sampleLog)}), 0644); err != nil {
		t.Fatal(err)
	}
	if _, err := Analyze(context.Background(), Options{Target: arc}); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(root, "outside.txt")); !os.IsNotExist(err) {
		t.Fatal("解包越过了目标目录", err)
	}
}
