package desktop

import (
	"errors"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"testing"

	"github.com/rodrigocfd/windigo/ui"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

func TestCompletionModeDoesNotOpenAnythingInBackground(t *testing.T) {
	ev := monitor.Event{Result: analyzer.Result{ReportPath: "report.html", OutputDir: "output"}}
	for _, tc := range []struct {
		mode        string
		reportFails bool
		want        []string
	}{
		{"none", false, nil}, {"none", true, nil}, {"", false, nil}, {"unknown", false, nil}, {"report", false, []string{"report.html"}},
		{"report", true, []string{"report.html", "output"}}, {"folder", false, []string{"output"}},
		{"both", false, []string{"report.html", "output"}},
	} {
		t.Run(tc.mode+map[bool]string{true: "-fail", false: ""}[tc.reportFails], func(t *testing.T) {
			var opened []string
			openCompletedResult(tc.mode, ev, func(path string) error {
				opened = append(opened, path)
				if tc.reportFails && path == "report.html" {
					return errors.New("报告无法打开")
				}
				return nil
			})
			if !reflect.DeepEqual(opened, tc.want) {
				t.Fatalf("实际打开 %v，期望 %v", opened, tc.want)
			}
		})
	}
}

func TestDashboardCompactLogsAndNoticeDoNotOverlapActions(t *testing.T) {
	for _, size := range [][2]int{{900, 620}, {744, 460}, {944, 500}, {1200, 800}} {
		for _, logs := range []bool{false, true} {
			for _, notice := range []bool{false, true} {
				layout := computeDashboard(size[0], size[1], logs, notice)
				for slot, r := range layout.areas {
					if r.h == 0 || r.w == 0 || ((slot == "notice" || slot == "noticeLog") && !notice) {
						continue
					}
					if r.x < 0 || r.y < 0 || r.x+r.w > size[0] || r.y+r.h > size[1] {
						t.Errorf("尺寸 %v logs=%t notice=%t：%s 越界 %+v", size, logs, notice, slot, r)
					}
				}
				table, button := layout.areas["recent"], layout.areas["report"]
				if table.y+table.h > button.y {
					t.Errorf("尺寸 %v logs=%t notice=%t：列表遮挡操作按钮", size, logs, notice)
				}
				empty := layout.areas["recentEmpty"]
				if empty.y+empty.h > button.y {
					t.Errorf("尺寸 %v logs=%t notice=%t：空结果提示遮挡操作按钮", size, logs, notice)
				}
				if notice {
					status, banner := layout.areas["status"], layout.areas["notice"]
					if status.y+status.h > banner.y {
						t.Errorf("任务状态遮挡异常提示")
					}
				}
			}
		}
	}
}

func TestMissingReportDoesNotOpenUnrelatedResult(t *testing.T) {
	dir := t.TempDir()
	item := monitor.Recent{Path: dir}
	if _, err := resultPath(item, true); err == nil {
		t.Fatal("不存在的报告没有提示")
	}
	if got, err := resultPath(item, false); err != nil || got != dir {
		t.Fatalf("仍存在的文件夹不可打开：%s %v", got, err)
	}
	path := filepath.Join(dir, "report", "report.html")
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("report"), 0644); err != nil {
		t.Fatal(err)
	}
	if got, err := resultPath(item, true); err != nil || got != path {
		t.Fatalf("%s %v", got, err)
	}
	file := filepath.Join(t.TempDir(), "former-output")
	if err := os.WriteFile(file, []byte("output directory replaced by a file"), 0644); err != nil {
		t.Fatal(err)
	}
	if _, err := resultPath(monitor.Recent{Path: file}, false); err == nil {
		t.Fatal("打开文件夹错误地接受了普通文件")
	}
}

// 用另一条 Windows 线程占用新组合，验证真实注册失败不会释放旧组合或保存草稿。
func TestConflictingHotkeyKeepsPreviousRegistrationAndConfig(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	store, err := monitor.NewStore(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	app := &App{wnd: ui.NewMain(ui.OptsMain()), store: store}
	first := store.Config()
	first.HotkeyEnabled = true
	first.HotkeyCtrl, first.HotkeyAlt, first.HotkeyShift, first.HotkeyWin = true, true, true, true
	first.HotkeyKey = "F10"
	if err = app.replaceHotkey(first); err != nil {
		t.Fatal(err)
	}
	defer func() { unregisterHotkeyID(0, app.hotkeyID) }()
	bound, release, done := make(chan error, 1), make(chan struct{}), make(chan struct{})
	go func() {
		runtime.LockOSThread()
		defer runtime.UnlockOSThread()
		defer close(done)
		err := registerHotkeyID(0, 99, 15, virtualKey("F11"))
		bound <- err
		<-release
		if err == nil {
			unregisterHotkeyID(0, 99)
		}
	}()
	defer func() { close(release); <-done }()
	if err = <-bound; err != nil {
		t.Fatal(err)
	}
	candidate := first
	candidate.HotkeyKey = "F11"
	if err = app.replaceHotkey(candidate); err == nil {
		t.Fatal("占用的组合被应用")
	}
	if store.Config().HotkeyKey != "F10" || app.hotkeyID != 1 {
		t.Fatal("旧组合或配置被改写")
	}
	probe := make(chan error, 1)
	go func() {
		runtime.LockOSThread()
		defer runtime.UnlockOSThread()
		err := registerHotkeyID(0, 98, 15, virtualKey("F10"))
		if err == nil {
			unregisterHotkeyID(0, 98)
		}
		probe <- err
	}()
	if err = <-probe; err == nil {
		t.Fatal("原快捷键已被释放")
	}
}
