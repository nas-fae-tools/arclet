package monitor

import (
	"os"
	"path/filepath"
	"testing"
)

func TestClientDeleteScopes(t *testing.T) {
	for _, platform := range []string{"Windows", "iOS"} {
		for _, scope := range []int{0, 1, 2} {
			root := t.TempDir()
			store := testStore(t)
			store.Update(func(config *Config) { config.WatchDirs = []string{root} })
			engine := NewEngine(store, func(Event) {})
			source := filepath.Join(root, "sample.zip")
			clientZipFixture(t, source, map[string]string{"sample.log": "sample"})
			archive, output := "", ""
			if platform == "iOS" {
				archive, output = filepath.Join(root, "sample-decoded.zip"), filepath.Join(root, "sample-decoded")
				clientZipFixture(t, archive, map[string]string{"decoded.log": "decoded"})
				if err := os.Mkdir(output, 0700); err != nil {
					t.Fatal(err)
				}
				if err := engine.RegisterClientArtifacts(source, archive, output, platform, false); err != nil {
					t.Fatal(err)
				}
			} else {
				engine.EnqueueManual([]string{source})
				engine.execute(takeJob(t, engine))
				output = store.Records()[keyFor(source)].OutputDir
			}
			plan, err := engine.PreviewClientDelete(source)
			if err != nil {
				t.Fatal(platform, err)
			}
			if _, err = engine.DeleteClientSelection(plan, scope); err != nil {
				t.Fatal(platform, scope, err)
			}
			for path, keep := range map[string]bool{source: scope == 1, output: scope == 0, archive: scope == 0} {
				if path == "" {
					continue
				}
				_, err := os.Stat(path)
				if (err == nil) != keep {
					t.Fatal(platform, scope, path, err)
				}
			}
			engine.Stop()
		}
	}
}

func TestClientDeleteRechecksOwnership(t *testing.T) {
	root := t.TempDir()
	store := testStore(t)
	store.Update(func(config *Config) { config.WatchDirs = []string{root} })
	engine := NewEngine(store, nil)
	defer engine.Stop()
	source := filepath.Join(root, "client.zip")
	clientZipFixture(t, source, map[string]string{"sample.log": "sample"})
	engine.EnqueueManual([]string{source})
	engine.execute(takeJob(t, engine))
	previous := store.Records()[keyFor(source)].OutputDir
	engine.EnqueueManual([]string{source})
	engine.execute(takeJob(t, engine))
	current := store.Records()[keyFor(source)].OutputDir
	if current == previous {
		t.Fatal("重复解压应保留两个不同目录")
	}
	plan, err := engine.PreviewClientDelete(source)
	if err != nil || len(plan.Targets) != 2 {
		t.Fatal(plan, err)
	}
	if err = engine.ClientActivity(root, true); err != nil {
		t.Fatal(err)
	}
	if _, err = engine.DeleteClientSelection(plan, 2); err == nil {
		t.Fatal("预览后有活动，必须保留文件")
	}
	if err = engine.ClientActivity(root, false); err != nil {
		t.Fatal(err)
	}
	if err = os.Rename(current, current+".saved"); err != nil {
		t.Fatal(err)
	}
	if err = os.Mkdir(current, 0700); err != nil {
		t.Fatal(err)
	}
	if _, err = engine.DeleteClientSelection(plan, 2); err == nil {
		t.Fatal("替换目录后不能删除旧清单中的任何文件")
	}
	if err = os.Remove(current); err != nil {
		t.Fatal(err)
	}
	if err = os.Rename(current+".saved", current); err != nil {
		t.Fatal(err)
	}
	if _, err = engine.DeleteClientSelection(plan, 2); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(previous); err != nil {
		t.Fatal("误删历史输出", err)
	}
}
