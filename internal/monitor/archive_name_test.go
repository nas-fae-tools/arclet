package monitor

import (
	"archive/tar"
	"compress/gzip"
	"context"
	"os"
	"path/filepath"
	"testing"
)

// writeDiagArchive 生成顶层目录为 innerName 的真实 .tgz，用于核对按包内目录识别。
func writeDiagArchive(t *testing.T, path, innerName string, entries map[string]string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		t.Fatal(err)
	}
	file, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	compressed := gzip.NewWriter(file)
	writer := tar.NewWriter(compressed)
	for name, body := range entries {
		content := []byte(body)
		if err := writer.WriteHeader(&tar.Header{Name: innerName + "/" + name, Mode: 0644, Size: int64(len(content))}); err != nil {
			t.Fatal(err)
		}
		if _, err := writer.Write(content); err != nil {
			t.Fatal(err)
		}
	}
	if err := writer.Close(); err != nil {
		t.Fatal(err)
	}
	if err := compressed.Close(); err != nil {
		t.Fatal(err)
	}
}

// 传输工具会把日志包改名成哈希（657cb8360cc8.tgz 里其实是 diag_X68004J…/）。
// 文件名不含 diag_ 时按包内顶层目录识别，否则这些包永远不会被自动扫描到。
func TestLogArchiveAcceptsRenamedSource(t *testing.T) {
	root := t.TempDir()
	renamed := filepath.Join(root, "657cb8360cc8.tgz")
	writeDiagArchive(t, renamed, "diag_X68004J667008048_2610011123", map[string]string{"log/kern.log": "x"})
	if !IsLogArchive(renamed) {
		t.Fatal("改名成哈希的日志包未被识别")
	}
	// 解压目录同名但不含 diag_，靠同目录下同名源包确认归属，否则无法删除或清理。
	output := filepath.Join(root, "657cb8360cc8")
	if err := os.MkdirAll(filepath.Join(output, "report"), 0755); err != nil {
		t.Fatal(err)
	}
	if !IsOutputDirectoryName(output) {
		t.Fatal("哈希名解压目录未被识别")
	}
}

// 归档移走哈希名源包后，报告仍确认结果目录，目录扫描与文件通知不能穿透。
func TestWatchSkipsRenamedOutputAfterSourceArchived(t *testing.T) {
	root := t.TempDir()
	e, now := watchEngine(t, root)
	output := filepath.Join(root, "657cb8360cc8")
	if err := os.MkdirAll(filepath.Join(output, "report"), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(output, "report", "report.html"), []byte("report"), 0644); err != nil {
		t.Fatal(err)
	}
	inner := filepath.Join(output, "appLog", "diag_inner.tgz")
	writeDiagArchive(t, inner, "diag_inner", map[string]string{"log/kern.log": "x"})
	if !IsOutputDirectoryForScan(output) || !insideOutputDirectory(root, inner) {
		t.Fatal("归档后哈希名结果失去扫描或通知路径保护")
	}
	if IsOutputDirectoryName(output) {
		t.Fatal("只有报告的目录不能获得手动删除目录输入的资格")
	}
	e.scan()
	advance(now, stableDuration)
	e.checkCandidates()
	if len(e.jobs) != 0 {
		t.Fatal("源包归档后的输出子树仍被扫描入队", len(e.jobs))
	}
	rootState := e.roots[keyFor(root)]
	rootState.ready = true
	e.applyNotice(watchNotice{root: rootState, path: filepath.Dir(inner), action: 1}, false)
	if len(rootState.scopes) != 0 {
		t.Fatal("输出内部目录通知绕过外层保护启动局部扫描")
	}
	if _, err := e.EnqueueSelected(context.Background(), root, []string{inner}); err == nil {
		t.Fatal("旧候选清单提交不能重新入队输出内层包")
	}
}

// 只按扩展名匹配是不够的：监控目录里还躺着固件/补丁包和解压出来的内层包，
// 它们同样以 .tgz/.tar.gz 结尾，误判会产生大量垃圾报告（用户提报）。
func TestLogArchiveRejectsOrdinaryArchive(t *testing.T) {
	root := t.TempDir()
	for _, name := range []string{"ugos-heif-fix.tar.gz", "heif_modern_x86_64.tar.gz", "renamed.tgz", "BaiduKernel_20260501143831_128_1.log.tar.gz"} {
		path := filepath.Join(root, name)
		writeDiagArchive(t, path, "payload", map[string]string{"a.bin": "x"})
		if IsLogArchive(path) {
			t.Errorf("%s 被误认为日志包", name)
		}
	}
	// 还没写完的临时包读不到包头：按「不是日志包」处理，等写完再扫描。
	partial := filepath.Join(root, "half.tgz.temp")
	putArchive(t, partial, "not gzip yet")
	if IsLogArchive(partial) {
		t.Fatal("未写完的临时包被当成日志包")
	}
	// 非压缩包同样不参与扫描。
	for _, name := range []string{"report.html", "archive.zip", "log.txt"} {
		path := filepath.Join(root, name)
		putArchive(t, path, "x")
		if IsLogArchive(path) {
			t.Errorf("%s 被误认为日志包", name)
		}
	}
}

// 解压目录是本工具自己的产物：解压过程会写出内层压缩包，扫描必须整棵子树跳过，
// 否则刚解压出来的内层包会被当成日志包重新分析（用户提报）。
func TestWatchSkipsArchivesInsideOutputDirectories(t *testing.T) {
	root := filepath.Join(t.TempDir(), "diag_下载目录")
	if err := os.Mkdir(root, 0755); err != nil {
		t.Fatal(err)
	}
	e, now := watchEngine(t, root)
	// 解压目录里放一个「看起来完全像日志包」的内层包：不跳过子树就会被误扫。
	output := filepath.Join(root, "diag_EC661JJ36230BF38_2609141322")
	nested := filepath.Join(output, "diag_EC661JJ36230BF38_2609141322", "appLog", "RLog")
	writeDiagArchive(t, filepath.Join(nested, "BaiduKernel_20260501143831_128_1.log.tar.gz"), "diag_inner", map[string]string{"log/kern.log": "x"})
	// 顶层真正的日志包必须照常识别。
	top := filepath.Join(root, "diag_EC752JJ41240480D_202610042300.tgz")
	writeDiagArchive(t, top, "diag_EC752JJ41240480D_202610042300", map[string]string{"log/kern.log": "x"})

	e.scan()
	advance(now, stableDuration)
	e.checkCandidates()
	if len(e.jobs) != 1 {
		t.Fatalf("应只入队顶层日志包，实际 %d 个", len(e.jobs))
	}
	if _, ok := e.queued[keyFor(top)]; !ok {
		t.Fatal("顶层日志包未入队")
	}
}
