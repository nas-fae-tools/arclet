package monitor

import (
	"context"
	"os"
	"path/filepath"
	"testing"
	"time"
)

// 所有删除验收只操作临时目录，直接重现源包、报告和处理记录均不存在的情形。
func orphanOutput(t *testing.T, root, name string) string {
	t.Helper()
	out := filepath.Join(root, name)
	if err := os.MkdirAll(filepath.Join(out, "log"), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(out, "log", "syslog"), []byte("original log"), 0644); err != nil {
		t.Fatal(err)
	}
	old := time.Now().Add(-96 * time.Hour)
	if err := os.Chtimes(out, old, old); err != nil {
		t.Fatal(err)
	}
	return out
}

func TestFindOrphanOutputsKeepsOutermostAndDeduplicates(t *testing.T) {
	root := t.TempDir()
	out := orphanOutput(t, root, "备注_DIAG_orphan")
	orphanOutput(t, out, "diag_nested")
	old := time.Now().Add(-96 * time.Hour)
	os.Chtimes(out, old, old)
	legacy := makeOldOutput(t, root, "legacy-report")
	empty := filepath.Join(root, "diag_empty")
	if err := os.Mkdir(empty, 0755); err != nil {
		t.Fatal(err)
	}
	os.Chtimes(empty, old, old)
	fresh := orphanOutput(t, root, "diag_fresh")
	orphanOutput(t, fresh, "diag_old-child")
	now := time.Now()
	os.Chtimes(fresh, now, now)
	orphanOutput(t, filepath.Join(root, "Temp"), "diag_excluded")
	orphanOutput(t, filepath.Join(root, "diag-in-parent-only"), "ordinary")
	// 两个重叠监控范围发现同一路径时，确认清单与完成计数不能重复。
	paths, err := findOutputs(context.Background(), []string{root, root}, 3, false)
	if err != nil || len(paths) != 3 {
		t.Fatal(paths, err)
	}
	seen := map[string]bool{}
	for _, p := range paths {
		seen[p] = true
	}
	if !seen[out] || !seen[legacy] || !seen[empty] {
		t.Fatal("漏掉无源包目录或破坏原有报告识别", paths)
	}
}

func TestCleanupOrphanOutputs(t *testing.T) {
	for _, auto := range []bool{false, true} {
		for _, kind := range []string{"report", "record", "neither"} {
			t.Run(kind+map[bool]string{false: "-manual", true: "-auto"}[auto], func(t *testing.T) {
				s := testStore(t)
				root := t.TempDir()
				out := orphanOutput(t, root, "diag_orphan")
				if kind == "report" {
					out = makeOldOutput(t, root, "diag_orphan")
				}
				if kind == "record" {
					if err := s.Record(keyFor(out+".tgz"), Record{OutputDir: out, Status: "ok"}); err != nil {
						t.Fatal(err)
					}
				}
				fresh := orphanOutput(t, root, "diag_fresh")
				now := time.Now()
				os.Chtimes(fresh, now, now)
				ordinary := orphanOutput(t, root, "ordinary")
				if err := s.Update(func(c *Config) { c.WatchDirs = []string{root}; c.CleanDays = 3 }); err != nil {
					t.Fatal(err)
				}
				events := make(chan Event, 30)
				e := NewEngine(s, func(ev Event) { events <- ev })
				defer e.Stop()
				if auto {
					if !e.Clean(true, nil) {
						t.Fatal("自动清理未启动")
					}
				} else {
					plan, err := e.CleanupPlan(root)
					if err != nil || len(plan.Outputs) != 2 || len(plan.Sources) != 0 {
						t.Fatal("无源包目录未列入手动确认", plan, err)
					}
					if accepted, err := e.CleanSelectedIn(root, true, plan.Outputs); !accepted || err != nil {
						t.Fatal(accepted, err)
					}
				}
				ev := awaitEvent(t, events, "clean_done")
				want := 2
				if auto {
					want = 1
				}
				if len(ev.Paths) != want {
					t.Fatal("完成事件必须只包含实际删除目录", ev)
				}
				if _, err := os.Stat(out); !os.IsNotExist(err) {
					t.Fatal("只有解压目录时仍然遗漏", err)
				}
				if _, err := os.Stat(fresh); os.IsNotExist(err) == auto {
					t.Fatal("保留天数范围错误", err)
				}
				if _, err := os.Stat(ordinary); err != nil {
					t.Fatal("普通文件夹被删除", err)
				}
			})
		}
	}
}

func TestOverlappingCleanupRootsKeepOutermost(t *testing.T) {
	root := t.TempDir()
	out := orphanOutput(t, root, "diag_outer")
	nestedRoot := filepath.Join(out, "log")
	orphanOutput(t, nestedRoot, "diag_nested")
	for _, fresh := range []bool{false, true} {
		stamp := time.Now().Add(-96 * time.Hour)
		if fresh {
			stamp = time.Now()
		}
		if err := os.Chtimes(out, stamp, stamp); err != nil {
			t.Fatal(err)
		}
		for _, roots := range [][]string{{root, nestedRoot}, {nestedRoot, root}} {
			for _, all := range []bool{false, true} {
				paths, err := findOutputs(context.Background(), roots, 3, all)
				if err != nil {
					t.Fatal(err)
				}
				if fresh && !all {
					if len(paths) != 0 {
						t.Fatal("重叠监控范围不能绕过未过期外层目录", paths)
					}
				} else if len(paths) != 1 || paths[0] != out {
					t.Fatal("重叠监控范围只能识别最外层候选", paths)
				}
			}
		}
	}
	// 外层候选包含另一个监控根时，手动与自动都不能连带删除它。
	old := time.Now().Add(-96 * time.Hour)
	if err := os.Chtimes(out, old, old); err != nil {
		t.Fatal(err)
	}
	s := testStore(t)
	if err := s.Update(func(c *Config) { c.WatchDirs = []string{root, nestedRoot} }); err != nil {
		t.Fatal(err)
	}
	e := NewEngine(s, nil)
	defer e.Stop()
	for _, all := range []bool{false, true} {
		if paths, err := e.CleanupCandidatesIn("", all); err != nil || len(paths) != 0 {
			t.Fatal("重叠监控根保护失效", paths, err)
		}
	}
}

func TestManualDiagInputCleanupKeepsAutomaticProtection(t *testing.T) {
	s := testStore(t)
	root := t.TempDir()
	out := orphanOutput(t, root, "diag_directory-input")
	s.Update(func(c *Config) { c.WatchDirs = []string{root} })
	if err := s.Record(keyFor(out), Record{OutputDir: out}); err != nil {
		t.Fatal(err)
	}
	events := make(chan Event, 20)
	e := NewEngine(s, func(ev Event) { events <- ev })
	defer e.Stop()
	e.ProtectSourceDirectory(out)
	if paths, err := e.CleanupCandidates(); err != nil || len(paths) != 0 {
		t.Fatal("名称识别不应解除自动清理的目录输入保护", paths, err)
	}
	plan, err := e.CleanupPlan(root)
	if err != nil || len(plan.Outputs) != 1 || plan.Outputs[0] != out {
		t.Fatal("手动清理不能删除明确选定的 diag_ 目录自身", plan, err)
	}
	if accepted, err := e.CleanSelectedIn(root, true, plan.Outputs); !accepted || err != nil {
		t.Fatal(accepted, err)
	}
	awaitEvent(t, events, "clean_done")
	if _, err := os.Stat(out); !os.IsNotExist(err) {
		t.Fatal(err)
	}
}

func TestDeleteOrphanArchiveOutput(t *testing.T) {
	for _, suffix := range []string{".tgz", ".tar.gz", ".tgz.temp"} {
		for _, scope := range []int{0, 1, 2} {
			t.Run(suffix+string(rune('0'+scope)), func(t *testing.T) {
				e := NewEngine(testStore(t), nil)
				defer e.Stop()
				out := orphanOutput(t, t.TempDir(), "diag_missing-source")
				if err := e.DeleteFiles(out+suffix, scope != 1, scope != 0); err != nil {
					t.Fatal(err)
				}
				if _, err := os.Stat(out); os.IsNotExist(err) != (scope != 0) {
					t.Fatal("源包消失后删除范围错误", err)
				}
			})
		}
	}
}

func TestDeleteDiagDirectoryProtection(t *testing.T) {
	for _, guard := range []string{"self", "queued", "retry", "parent-input", "child-input", "watch-root", "nested-watch", "update", "operation", "file"} {
		t.Run(guard, func(t *testing.T) {
			s := testStore(t)
			root := t.TempDir()
			out := orphanOutput(t, root, "diag_input")
			e := NewEngine(s, nil)
			defer e.Stop()
			e.ProtectSourceDirectory(out)
			s.Record(keyFor(out), Record{OutputDir: out})
			switch guard {
			case "queued":
				e.queued[keyFor(out)] = job{path: out, output: out}
			case "retry":
				e.retries["other"] = retry{job: job{path: filepath.Join(out, "other.tgz"), output: filepath.Join(out, "other")}}
			case "parent-input":
				e.ProtectSourceDirectory(root)
			case "child-input":
				e.ProtectSourceDirectory(filepath.Join(out, "original"))
			case "watch-root":
				s.Update(func(c *Config) { c.WatchDirs = []string{out} })
			case "nested-watch":
				s.Update(func(c *Config) { c.WatchDirs = []string{filepath.Join(out, "log")} })
			case "update":
				e.updatePreparing = true
			case "operation":
				e.opMu.Lock()
				defer e.opMu.Unlock()
			case "file":
				os.RemoveAll(out)
				os.WriteFile(out, []byte("replacement"), 0644)
			}
			err := e.DeleteDirectory(out)
			if guard == "self" {
				if err != nil {
					t.Fatal("目标自身保护未按手动规则解除", err)
				}
				if _, err := os.Stat(out); !os.IsNotExist(err) {
					t.Fatal(err)
				}
			} else if err == nil {
				t.Fatal("删除保护失效", guard)
			} else if _, err := os.Stat(out); err != nil {
				t.Fatal("拒绝删除时目标必须保留", err)
			}
		})
	}
}
