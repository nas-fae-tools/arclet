package monitor

import (
	"os"
	"path/filepath"
	"testing"
)

// 扫描按扩展名匹配：.tgz / .tgz*.temp / .tar.gz 都算日志包，不要求文件名含 diag_。
// 传输工具会把日志包改名成哈希（657cb8360cc8.tgz），按名字过滤会整包漏扫（用户提报）。
func TestLogArchiveMatchesByExtension(t *testing.T) {
	root := t.TempDir()
	for _, name := range []string{"657cb8360cc8.tgz", "diag_X68004J667008048.tgz", "带中文备注的包.tgz", "half.tgz.temp", "backup.tar.gz"} {
		path := filepath.Join(root, name)
		putArchive(t, path, "x")
		if !IsLogArchive(path) {
			t.Errorf("%s 未被识别为日志包", name)
		}
	}
	// 非压缩包不参与扫描。
	for _, name := range []string{"report.html", "archive.zip", "diag_x.7z", "log.txt"} {
		path := filepath.Join(root, name)
		putArchive(t, path, "x")
		if IsLogArchive(path) {
			t.Errorf("%s 被误认为日志包", name)
		}
	}
}

// 解压目录按源包名派生。哈希名目录不含 diag_，靠同目录下同名源包确认归属，
// 否则这类结果无法在应用内删除或清理。
func TestOutputDirectoryNamePairsRenamedSource(t *testing.T) {
	root := t.TempDir()
	putArchive(t, filepath.Join(root, "657cb8360cc8.tgz"), "x")
	output := filepath.Join(root, "657cb8360cc8")
	if err := os.MkdirAll(filepath.Join(output, "report"), 0755); err != nil {
		t.Fatal(err)
	}
	if !IsOutputDirectoryName(output) {
		t.Fatal("哈希名解压目录未被识别")
	}
	// 目录名含 diag_ 时直接按名字识别，不依赖源包。
	named := filepath.Join(root, "diag_X68004J667008048")
	if err := os.MkdirAll(named, 0755); err != nil {
		t.Fatal(err)
	}
	if !IsOutputDirectoryName(named) {
		t.Fatal("diag_ 目录未被识别")
	}
	// 没有对应源包的同名目录不能凭名字放行。
	orphan := filepath.Join(root, "noarchive")
	if err := os.MkdirAll(orphan, 0755); err != nil {
		t.Fatal(err)
	}
	if IsOutputDirectoryName(orphan) {
		t.Fatal("无源包的目录被误认")
	}
}
