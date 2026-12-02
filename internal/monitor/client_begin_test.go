package monitor

import (
	"os"
	"path/filepath"
	"testing"
)

func TestMobileBeginAfterCleanupAndReplacement(t *testing.T) {
	root := t.TempDir()
	s := testStore(t)
	s.Update(func(c *Config) { c.WatchDirs = []string{root} })
	e := NewEngine(s, nil)
	defer e.Stop()
	source, archive, output := filepath.Join(root, "ios.zip"), filepath.Join(root, "ios-decoded.zip"), filepath.Join(root, "ios-decoded")
	clientZipFixture(t, source, map[string]string{"encrypted": "old source"})
	clientZipFixture(t, archive, map[string]string{"decoded": "old result"})
	os.Mkdir(output, 0755)
	if err := e.RegisterClientArtifacts(source, archive, output, "iOS", false); err != nil {
		t.Fatal(err)
	}
	if _, err := e.BeginClientArtifacts(source, "iOS"); err == nil {
		t.Fatal("未登记活动保护也开始处理")
	}
	if err := e.ClientActivity(root, true); err != nil {
		t.Fatal(err)
	}
	// 保留旧源的副本以防 NTFS 立即复用文件 ID；所有删除只作用于本测试临时目录。
	os.Rename(source, source+".old")
	clientZipFixture(t, source, map[string]string{"encrypted": "new source"})
	if _, err := e.BeginClientArtifacts(source, "iOS"); err == nil {
		t.Fatal("旧产物仍存在时错误重新绑定")
	}
	if err := e.RegisterClientArtifacts(source, archive, output, "iOS", false); err == nil {
		t.Fatal("严格登记放过原包替换")
	}
	os.Remove(archive)
	os.Remove(output)
	begin, err := e.BeginClientArtifacts(source, "iOS")
	if err != nil || !begin.ResetDecode || begin.ResultArchive != "" || begin.Output != "" {
		t.Fatal(begin, err)
	}
	info, _ := clientFileInfo(source)
	rec := s.Records()[keyFor(source)]
	if rec.Client == nil || *rec.Client.SourceInfo != *info || rec.Client.ResultInfo != nil || rec.Client.OutputIdentity != "" || !rec.Client.Pending {
		t.Fatal("同名新包仍沿用旧身份或旧产物", rec)
	}
	clientZipFixture(t, archive, map[string]string{"decoded": "new result"})
	os.Mkdir(output, 0755)
	if err := e.RegisterClientArtifacts(source, archive, output, "iOS", false); err != nil {
		t.Fatal(err)
	}
	begin, err = e.BeginClientArtifacts(source, "iOS")
	if err != nil || begin.ResetDecode || begin.ResultArchive != archive || begin.Output != output {
		t.Fatal(begin, err)
	}
	os.Remove(output)
	begin, err = e.BeginClientArtifacts(source, "iOS")
	if err != nil || begin.Output != "" || begin.ResultArchive != archive || begin.ResetDecode {
		t.Fatal(begin, err)
	}
	os.Remove(archive)
	begin, err = e.BeginClientArtifacts(source, "iOS")
	if err != nil || begin.ResultArchive != "" || begin.ResetDecode {
		t.Fatal(begin, err)
	}
	clientZipFixture(t, archive, map[string]string{"decoded": "regenerated result"})
	os.Mkdir(output, 0755)
	if err := e.RegisterClientArtifacts(source, archive, output, "iOS", false); err != nil {
		t.Fatal("清理后同名结果应可重新登记", err)
	}
	os.Rename(archive, archive+".old")
	clientZipFixture(t, archive, map[string]string{"other": "external replacement"})
	if _, err := e.BeginClientArtifacts(source, "iOS"); err == nil {
		t.Fatal("结果包被替换也复用")
	}
}
