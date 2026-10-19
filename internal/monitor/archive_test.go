package monitor

import (
	"archive/tar"
	"compress/gzip"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
	"golang.org/x/sys/windows"
)

func archiveFixture(t *testing.T, name, serial string) string {
	t.Helper()
	source := filepath.Join(t.TempDir(), name)
	f, err := os.Create(source)
	if err != nil {
		t.Fatal(err)
	}
	gz := gzip.NewWriter(f)
	tr := tar.NewWriter(gz)
	data, _ := json.Marshal(map[string]string{"sn": serial})
	if err := tr.WriteHeader(&tar.Header{Name: "logs/sysinfo.json", Mode: 0644, Size: int64(len(data))}); err != nil {
		t.Fatal(err)
	}
	tr.Write(data)
	tr.Close()
	gz.Close()
	f.Close()
	return source
}
func archiveEngine(t *testing.T) *Engine {
	t.Helper()
	s := testStore(t)
	if err := s.Update(func(c *Config) { c.ArchiveDir = t.TempDir() }); err != nil {
		t.Fatal(err)
	}
	e := NewEngine(s, nil)
	e.now = func() time.Time { return time.Date(2026, 10, 11, 15, 30, 45, 0, time.Local) }
	t.Cleanup(e.Stop)
	return e
}
func archivePlan(t *testing.T, e *Engine, source string) ArchiveItem {
	t.Helper()
	items, err := e.PreviewArchive([]string{source})
	if err != nil || len(items) != 1 || items[0].Reason != "" {
		t.Fatalf("无法预览：%+v %v", items, err)
	}
	return items[0]
}

func TestArchiveSkipsFailedPackages(t *testing.T) {
	for _, failedRecord := range []Record{{Status: "failed"}, {Status: "incomplete"}, {Fails: 1}, {Time: 1700000000}} {
		t.Run(fmt.Sprintf("status=%s,fails=%d,time=%.0f", failedRecord.Status, failedRecord.Fails, failedRecord.Time), func(t *testing.T) {
			e := archiveEngine(t)
			failed := archiveFixture(t, "diag_FAILED_1700000000.tgz", "FAILED")
			output := makeOldOutput(t, filepath.Dir(failed), "diag_FAILED_1700000000")
			fi, _ := os.Stat(failed)
			failedRecord.Size, failedRecord.Modified, failedRecord.OutputDir = fi.Size(), fi.ModTime().UnixNano(), output
			if err := e.store.Record(keyFor(failed), failedRecord); err != nil {
				t.Fatal(err)
			}
			eligible := archiveFixture(t, "diag_READY_1700000000.tgz", "READY")
			items, err := e.PreviewArchive([]string{failed, output, eligible})
			if err != nil || len(items) != 2 || !strings.Contains(items[0].Reason, "分析失败") || items[1].Reason != "" {
				t.Fatalf("混选未跳过失败包或影响了正常包：%+v %v", items, err)
			}
			if err := e.StartArchive(items); err != nil {
				t.Fatal(err)
			}
			e.wg.Wait()
			if _, err := os.Stat(failed); err != nil {
				t.Fatal("失败包被移动", err)
			}
			if _, err := os.Stat(eligible); !os.IsNotExist(err) {
				t.Fatal("正常包未归档", err)
			}
		})
	}
}

func TestArchiveRechecksAnalysisFailureAfterPreview(t *testing.T) {
	e := archiveEngine(t)
	source := archiveFixture(t, "diag_DEVICE_1700000000.tgz", "DEVICE")
	item := archivePlan(t, e, source)
	if err := e.store.Record(keyFor(source), Record{Status: "failed"}); err != nil {
		t.Fatal(err)
	}
	if err := e.StartArchive([]ArchiveItem{item}); err == nil || !strings.Contains(err.Error(), "分析失败") {
		t.Fatal("预览后分析失败仍允许归档", err)
	}
	if _, err := os.Stat(source); err != nil {
		t.Fatal("拒绝归档后原包未保留", err)
	}
}

func TestArchiveSerialAndPreview(t *testing.T) {
	e := archiveEngine(t)
	paths := []string{
		archiveFixture(t, "改名 原包.tgz", "DEVICE123"),
		archiveFixture(t, "diag_WRONG_1700000000.tgz.temp", "DEVICE123"),
		archiveFixture(t, "diag_FALLBACK_1700000000.tar.gz", ""),
		archiveFixture(t, "无序列号.tgz", ""),
		archiveFixture(t, "diag_NAME_1700000000.tgz", "../../bad"),
	}
	paths = append(paths, paths[0])
	items, err := e.PreviewArchive(paths)
	if err != nil {
		t.Fatal(err)
	}
	if len(items) != 5 || items[0].Serial != "DEVICE123" || items[1].Serial != "DEVICE123" || items[2].Serial != "FALLBACK" || items[3].Reason == "" || items[4].Reason == "" {
		t.Fatalf("元信息优先/回退/跳过错误：%+v", items)
	}
	if filepath.Base(filepath.Dir(items[0].Destination)) != "DEVICE123_20261011_153045" || filepath.Base(filepath.Dir(items[1].Destination)) != "DEVICE123_20261011_153045_2" {
		t.Fatal(items)
	}
	for _, source := range paths {
		if _, err := os.Stat(source); err != nil {
			t.Fatal("预览改写了原包", err)
		}
	}
}

func TestArchiveRegisteredDirectoryCompatibility(t *testing.T) {
	for _, state := range []string{"legacy", "interrupted", "changed", "unregistered"} {
		t.Run(state, func(t *testing.T) {
			e := archiveEngine(t)
			source := archiveFixture(t, "diag_DEVICE_1700000000.tgz", "DEVICE")
			fi, _ := os.Stat(source)
			output := makeOldOutput(t, filepath.Dir(source), "diag_DEVICE_1700000000")
			rec := Record{Size: fi.Size(), Time: 1700000000, Status: "ok"}
			switch state {
			case "interrupted":
				rec.Time, rec.Status, rec.OutputDir = 0, "running", output
				rec.Modified = fi.ModTime().UnixNano()
			case "changed":
				rec.Modified = fi.ModTime().UnixNano() - 1
			case "unregistered":
				rec.Time, rec.Status = 0, ""
			}
			if err := e.store.Record(keyFor(source), rec); err != nil {
				t.Fatal(err)
			}
			items, err := e.PreviewArchive([]string{output})
			if err != nil || len(items) != 1 {
				t.Fatal(items, err)
			}
			if state == "changed" || state == "unregistered" {
				if items[0].Reason == "" {
					t.Fatal("变化或未登记目录未拒绝", items)
				}
				return
			}
			if items[0].Reason != "" || keyFor(items[0].Source) != keyFor(source) || filepath.Base(items[0].Destination) != filepath.Base(source) || items[0].originalInfo == nil {
				t.Fatal("旧记录或中断目录不能定位原包", items)
			}
			other := archiveFixture(t, "另一个原包.tgz", "DEVICE")
			otherInfo, _ := os.Stat(other)
			if err := e.store.Record(keyFor(other), Record{Size: otherInfo.Size(), Time: 1700000000, OutputDir: output}); err != nil {
				t.Fatal(err)
			}
			if _, err := e.store.ArchiveSource(output); err == nil {
				t.Fatal("同一目录对应两个原包时未拒绝")
			}
		})
	}
}

func TestArchivePreservesResultAndReanalysisOutput(t *testing.T) {
	e := archiveEngine(t)
	source := archiveFixture(t, "diag_DEVICE_1700000000.tgz", "DEVICE")
	output := makeOldOutput(t, filepath.Dir(source), "diag_DEVICE_1700000000")
	report := filepath.Join(output, "report", "report.html")
	info, err := ReadReportInfo(report)
	if err != nil {
		t.Fatal(err)
	}
	fi, _ := os.Stat(source)
	rec := Record{Size: fi.Size(), Modified: fi.ModTime().UnixNano(), Time: 1700000000, Status: "ok", OutputDir: output, ExtractedAt: 1600000000, ReportInfo: &info}
	e.store.Record(keyFor(source), rec)
	item := archivePlan(t, e, source)
	if err := e.archiveOne(context.Background(), item, func(int64) {}); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(source); !os.IsNotExist(err) {
		t.Fatal("成功后原包仍存在")
	}
	if after, err := ReadReportInfo(report); err != nil || after != info {
		t.Fatal("报告身份发生变化", after, err)
	}
	archived := e.store.Records()[keyFor(item.Destination)]
	if archived.Archive == nil || !archived.Archive.Completed || archived.Time != rec.Time || archived.ExtractedAt != rec.ExtractedAt || archived.OutputDir != output {
		t.Fatal(archived)
	}
	if history := e.History(); len(history) != 1 || history[0].Source != item.Destination || history[0].Output != output {
		t.Fatal(history)
	}
	if resolved, err := e.store.ArchiveSource(output); err != nil || resolved != item.Destination {
		t.Fatal(resolved, err)
	}
	if again, _ := e.PreviewArchive([]string{item.Destination}); len(again) != 1 || again[0].Reason == "" {
		t.Fatal("重复归档未拒绝")
	}
	if n := e.EnqueueManual([]string{item.Destination}); n != 1 || e.jobs[0].output != output {
		t.Fatal("重新分析丢失原输出位置")
	}
	e.analyze = func(ctx context.Context, options analyzer.Options) (analyzer.Result, error) {
		if options.OutputDir != output {
			t.Fatal("分析器未接收原输出位置")
		}
		return analyzer.Result{OutputDir: output}, nil
	}
	e.execute(e.jobs[0])
	if err := e.DeleteFiles(item.Destination, true, true); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(output); !os.IsNotExist(err) {
		t.Fatal("删除未使用归档记录映射")
	}
}

func TestArchiveUnanalysedAndSaveFailure(t *testing.T) {
	for _, fail := range []bool{false, true} {
		t.Run(map[bool]string{false: "unanalysed", true: "save-failure"}[fail], func(t *testing.T) {
			e := archiveEngine(t)
			source := archiveFixture(t, "原包.tgz", "DEVICE")
			item := archivePlan(t, e, source)
			if fail {
				if err := os.Mkdir(filepath.Join(e.store.Dir, "processed.json"), 0755); err != nil {
					t.Fatal(err)
				}
			}
			err := e.archiveOne(context.Background(), item, func(int64) {})
			if fail {
				if err == nil {
					t.Fatal("记录保存失败未停止")
				}
				if _, err := os.Stat(source); err != nil {
					t.Fatal("保存失败删除了原包")
				}
				if _, err := os.Stat(item.Destination); !os.IsNotExist(err) {
					t.Fatal("保存失败残留无记录副本")
				}
			} else if err != nil || len(e.History()) != 0 {
				t.Fatal("未分析归档伪造了分析历史", err)
			}
		})
	}
}

func TestArchiveCopyCancellationAndSourceChange(t *testing.T) {
	for _, change := range []bool{false, true} {
		t.Run(map[bool]string{false: "cancel", true: "changed"}[change], func(t *testing.T) {
			e := archiveEngine(t)
			source := filepath.Join(t.TempDir(), "diag_DEVICE_1700000000.tgz")
			os.WriteFile(source, []byte(strings.Repeat("raw", 1024*1024)), 0644)
			item := archivePlan(t, e, source)
			ctx, cancel := context.WithCancel(context.Background())
			defer cancel()
			once := false
			err := e.archiveOne(ctx, item, func(int64) {
				if once {
					return
				}
				once = true
				if change {
					at := time.Now().Add(time.Hour)
					os.Chtimes(source, at, at)
				} else {
					cancel()
				}
			})
			if err == nil {
				t.Fatal("取消或源变化仍归档成功")
			}
			if _, err := os.Stat(source); err != nil {
				t.Fatal("源包被删除")
			}
			if _, err := os.Stat(item.Destination); !os.IsNotExist(err) {
				t.Fatal("残留不完整副本")
			}
		})
	}
}

func TestArchiveDeletionFailureResume(t *testing.T) {
	e := archiveEngine(t)
	source := archiveFixture(t, "原包.tgz", "DEVICE")
	item := archivePlan(t, e, source)
	// 模拟旧版已经开始归档的失败包；新规则不能阻止其核对完整副本并完成收尾。
	if err := e.store.Record(keyFor(source), Record{Status: "failed"}); err != nil {
		t.Fatal(err)
	}
	name, _ := windows.UTF16PtrFromString(source)
	h, err := windows.CreateFile(name, windows.GENERIC_READ, windows.FILE_SHARE_READ, nil, windows.OPEN_EXISTING, 0, 0)
	if err != nil {
		t.Fatal(err)
	}
	err = e.archiveOne(context.Background(), item, func(int64) {})
	windows.CloseHandle(h)
	if err == nil {
		t.Fatal("被占用的原包应删除失败")
	}
	if rec := e.store.Records()[keyFor(item.Destination)]; rec.Archive == nil || rec.Archive.Completed {
		t.Fatal("未保存恢复记录")
	}
	if e.EnqueueManual([]string{source, item.Destination}) != 0 {
		t.Fatal("未完成归档仍接受重新分析")
	}
	resume := archivePlan(t, e, source)
	if !resume.Resume || resume.Destination != item.Destination {
		t.Fatal("重试创建了第二份副本")
	}
	if err := e.archiveOne(context.Background(), resume, func(int64) { t.Fatal("恢复不应重新复制") }); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(source); !os.IsNotExist(err) {
		t.Fatal("恢复未删除原包")
	}
}

func TestArchiveProtectsBusyInputsAndRoots(t *testing.T) {
	e := archiveEngine(t)
	source := archiveFixture(t, "原包.tgz", "DEVICE")
	e.EnqueueManual([]string{source})
	if items, err := e.PreviewArchive([]string{source}); err != nil || items[0].Reason == "" {
		t.Fatal("排队包未保护", err)
	}
	e.mu.Lock()
	e.queued = map[string]job{}
	e.retries[keyFor(source)] = retry{job: job{path: source, output: source + "-output"}}
	e.mu.Unlock()
	if items, err := e.PreviewArchive([]string{source}); err != nil || items[0].Reason == "" {
		t.Fatal("重试包未保护", err)
	}
	root := t.TempDir()
	for _, dir := range []string{root, filepath.Join(root, "archive"), filepath.Dir(root)} {
		if ValidateArchiveDir(Config{WatchDirs: []string{root}, ArchiveDir: dir}) == nil {
			t.Fatal("允许重叠目录", dir)
		}
	}
	if ValidateArchiveDir(Config{WatchDirs: []string{root}, ArchiveDir: root + "-sibling"}) != nil {
		t.Fatal("误伤相同前缀的相邻目录")
	}
}

func TestArchiveRejectsReplacementWithSameSignature(t *testing.T) {
	for _, stage := range []string{"preview-source", "resume-source", "resume-copy"} {
		t.Run(stage, func(t *testing.T) {
			e := archiveEngine(t)
			source := archiveFixture(t, "原包.tgz", "DEVICE_WITH_UNDERSCORE")
			item := archivePlan(t, e, source)
			path := source
			if stage != "preview-source" {
				name, _ := windows.UTF16PtrFromString(source)
				h, err := windows.CreateFile(name, windows.GENERIC_READ, windows.FILE_SHARE_READ, nil, windows.OPEN_EXISTING, 0, 0)
				if err != nil {
					t.Fatal(err)
				}
				err = e.archiveOne(context.Background(), item, func(int64) {})
				windows.CloseHandle(h)
				if err == nil {
					t.Fatal("未触发删除失败")
				}
				item = archivePlan(t, e, source)
				if item.Serial != "DEVICE_WITH_UNDERSCORE" {
					t.Fatal("恢复截断了序列号", item)
				}
				if stage == "resume-copy" {
					path = item.Destination
				}
			}
			before, err := os.Stat(path)
			if err != nil {
				t.Fatal(err)
			}
			bytes, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			// 保留旧文件，确保替换文件得到另一身份；大小和时间完全相同。
			if err := os.Rename(path, path+".old"); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(path, bytes, 0644); err != nil {
				t.Fatal(err)
			}
			if err := os.Chtimes(path, before.ModTime(), before.ModTime()); err != nil {
				t.Fatal(err)
			}
			if err := e.archiveOne(context.Background(), item, func(int64) {}); err == nil {
				t.Fatal("同签名替换未阻止归档删除")
			}
			if _, err := os.Stat(source); err != nil {
				t.Fatal("替换后误删原包", err)
			}
			if _, err := os.Stat(path); err != nil {
				t.Fatal("替换后误删文件", err)
			}
		})
	}
}

func TestArchivePreservesInterruptedOutputAndDestinationCollision(t *testing.T) {
	for _, collision := range []bool{false, true} {
		t.Run(map[bool]string{false: "interrupted", true: "collision"}[collision], func(t *testing.T) {
			e := archiveEngine(t)
			source := archiveFixture(t, "原包.tgz", "DEVICE")
			item := archivePlan(t, e, source)
			if collision {
				if err := os.Mkdir(filepath.Dir(item.Destination), 0755); err != nil {
					t.Fatal(err)
				}
				if err := os.WriteFile(item.Destination, []byte("外来文件"), 0644); err != nil {
					t.Fatal(err)
				}
				if err := e.archiveOne(context.Background(), item, func(int64) {}); err == nil {
					t.Fatal("未拒绝目标冲突")
				}
				content, _ := os.ReadFile(item.Destination)
				if string(content) != "外来文件" {
					t.Fatal("冲突时改写或删除了外来文件")
				}
			} else {
				output := analyzer.OutputDirectory(source, "")
				if err := e.archiveOne(context.Background(), item, func(int64) {}); err != nil {
					t.Fatal(err)
				}
				rec := e.store.Records()[keyFor(item.Destination)]
				if rec.OutputDir != output || rec.Time != 0 {
					t.Fatal("中断/未分析归档丢失原结果位置或生成假历史", rec)
				}
			}
		})
	}
}

func TestArchiveRejectsLinksAndReservedNames(t *testing.T) {
	e := archiveEngine(t)
	source := archiveFixture(t, "diag_SAFE_1700000000.tgz", "CON.raw")
	if items, err := e.PreviewArchive([]string{source}); err != nil || items[0].Reason == "" {
		t.Fatal("不安全设备名未跳过", items, err)
	}
	link := filepath.Join(t.TempDir(), "junction")
	if output, err := exec.Command("cmd", "/c", "mklink", "/J", link, filepath.Dir(source)).CombinedOutput(); err != nil {
		t.Fatalf("创建测试目录联接失败：%v %s", err, output)
	}
	linked := filepath.Join(link, filepath.Base(source))
	if items, err := e.PreviewArchive([]string{linked}); err != nil || items[0].Reason == "" {
		t.Fatal("链接原包未保护", items, err)
	}
	if ValidateArchiveDir(Config{WatchDirs: []string{link}, ArchiveDir: e.store.Config().ArchiveDir}) == nil {
		t.Fatal("目录联接监控根未拒绝归档配置")
	}
}
