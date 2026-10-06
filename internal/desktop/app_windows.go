package desktop

import (
	"bufio"
	"context"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"time"
	"unsafe"

	"github.com/rodrigocfd/windigo/co"
	"github.com/rodrigocfd/windigo/ui"
	"github.com/rodrigocfd/windigo/win"
	"github.com/rodrigocfd/windigo/x/winsh"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/buildinfo"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

type control interface{ Hwnd() win.HWND }
type placement struct {
	ctrl                        control
	x, y, w, h                  int
	right, bottom, growX, growY bool
}

// App 只在固定的 Windows UI 线程上操作控件、托盘和 COM。
// 后台任务通过 events 投递值；退出时先取消投递和分析，再释放窗口资源。
type App struct {
	wnd                         *ui.Main
	store                       *monitor.Store
	engine                      *monitor.Engine
	events                      chan monitor.Event
	ctx                         context.Context
	cancel                      context.CancelFunc
	listener                    net.Listener
	tray                        tray
	dirs                        *ui.ListView
	logBox                      *ui.Edit
	status                      *ui.Static
	auto, hotkey, clean         *ui.CheckBox
	mods                        []*ui.CheckBox
	key, action, sort, openMode *ui.ComboBox
	count, days                 *ui.Edit
	placements                  []placement
	overlay                     *ui.Control
	overlayLabel                *ui.Static
	drop                        *win.IDropTarget
	rel                         *win.OleReleaser
	hoverPaths                  []string
	hover, hoverPhase, quitting bool
	hoverHide, alertUntil       time.Time
	dpi                         int
	fontDPI                     int
	font                        win.HFONT
	cleanReplies                chan bool
	hoverBrush                  win.HBRUSH
}

func Run(s *monitor.Store, listener net.Listener, silent bool) (code int, err error) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	if err := win.OleInitialize(); err != nil {
		return 1, fmt.Errorf("初始化 Windows 拖放失败：%w", err)
	}
	defer win.OleUninitialize()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	a := &App{store: s, events: make(chan monitor.Event, 1024), cleanReplies: make(chan bool, 1), ctx: ctx, cancel: cancel, listener: listener, rel: win.NewOleReleaser()}
	defer a.rel.Release()
	// 创建时不设置 WS_VISIBLE，静默启动不会在 ShowWindow(SW_HIDE) 前短暂弹窗。
	opts := ui.OptsMain().ClassName("UGREEN_NAS_Diag_Main").Title(buildinfo.Name + " v" + buildinfo.Version + " — NAS 诊断助手").Style(co.WS_OVERLAPPEDWINDOW | co.WS_CLIPCHILDREN).Size(ui.Dpi(760, 600)).Center(true)
	if silent {
		opts.CmdShow(co.SW_HIDE)
	}
	a.wnd = ui.NewMain(opts)
	a.engine = monitor.NewEngine(s, a.push)
	a.buildUI()
	a.wnd.On().WmCreate(func(_ ui.WmCreate) int {
		a.dpi = a.wnd.Hwnd().GetDpiForWindow()
		a.relayout()
		a.overlay.Hwnd().ShowWindow(co.SW_HIDE)
		for _, dir := range s.Config().WatchDirs {
			a.dirs.AddItem(dir)
		}
		if err := a.tray.init(a.wnd.Hwnd()); err != nil {
			a.log("托盘初始化失败：" + err.Error())
		}
		if err := a.tray.show(); err != nil {
			a.log("托盘启动失败：" + err.Error())
		}
		a.registerDrop()
		a.applyHotkey()
		a.wnd.Hwnd().SetTimer(1, 100)
		a.engine.Start()
		a.setStatus("空闲，等待新文件…")
		go a.acceptInstances()
		s.Logger.Printf("%s v%s 启动（silent=%t，PID=%d）", buildinfo.Name, buildinfo.Version, silent, os.Getpid())
		return 0
	})
	a.wnd.On().WmTimer(1, a.drain)
	a.wnd.On().WmClose(func() {
		if a.quitting {
			return
		}
		if a.store.Config().CloseToTray {
			a.hide()
		} else {
			a.quit()
		}
	})
	a.wnd.On().Wm(co.WM_HOTKEY, func(_ ui.Wm) uintptr {
		if a.store.Config().HotkeyAction == "list" {
			a.showRecent()
		} else {
			a.openRecent()
		}
		return 0
	})
	a.wnd.On().Wm(trayMessage, a.trayCallback)
	// WM_DROPFILES 与 OLE 共用筛选和入队逻辑；HDROP 所有权仅在降级消息中归本程序。
	a.wnd.On().WmDropFiles(func(p ui.WmDropFiles) {
		h := p.HDrop()
		defer h.DragFinish()
		paths, err := h.DragQueryFile()
		if err != nil {
			a.log("读取拖入文件失败：" + err.Error())
			return
		}
		a.dropFiles(paths)
	})
	a.wnd.On().WmGetMinMaxInfo(func(p ui.WmGetMinMaxInfo) {
		info := p.Info()
		dpi := a.dpi
		if dpi == 0 {
			dpi = win.GetDpiForSystem()
		}
		info.PtMinTrackSize = win.POINT{X: int32(720 * dpi / 96), Y: int32(540 * dpi / 96)}
	})
	a.wnd.On().WmSize(func(_ ui.WmSize) {
		if a.wnd.Hwnd() != 0 {
			a.relayout()
		}
	})
	a.wnd.On().Wm(co.WM(0x02e0), func(p ui.Wm) uintptr {
		a.dpi = int(p.WParam & 0xffff)
		// WM_DPICHANGED 在回调期间提供有效的原生 RECT 指针；按 LPARAM 的 ABI 解读。
		rc := *(**win.RECT)(unsafe.Pointer(&p.LParam))
		a.wnd.Hwnd().SetWindowPos(0, win.POINT{X: rc.Left, Y: rc.Top}, win.SIZE{Cx: rc.Right - rc.Left, Cy: rc.Bottom - rc.Top}, co.SWP_NOZORDER|co.SWP_NOACTIVATE)
		a.relayout()
		return 0
	})
	taskbarCreated, _, _ := userDLL.NewProc("RegisterWindowMessageW").Call(uintptr(unsafe.Pointer(utf16("TaskbarCreated"))))
	a.wnd.On().Wm(co.WM(taskbarCreated), func(_ ui.Wm) uintptr {
		a.tray.visible = false
		if err := a.tray.show(); err != nil {
			a.log("恢复托盘失败：" + err.Error())
		}
		return 0
	})
	defer func() {
		cancel()
		if listener != nil {
			listener.Close()
		}
		a.engine.Stop()
		a.tray.close()
		if a.font != 0 {
			a.font.DeleteObject()
		}
		if a.hoverBrush != 0 {
			a.hoverBrush.DeleteObject()
		}
		if p := recover(); p != nil {
			err = fmt.Errorf("窗口异常：%v", p)
			code = 1
		}
	}()
	return a.wnd.RunAsMain(), nil
}

func (a *App) bind(c control, x, y, w, h int, right, bottom, growX, growY bool) {
	a.placements = append(a.placements, placement{c, x, y, w, h, right, bottom, growX, growY})
}
func (a *App) label(parent ui.Parent, text string, x, y, w int) *ui.Static {
	c := ui.NewStatic(parent, ui.OptsStatic().Text(text).Position(ui.Dpi(x, y)).Size(ui.Dpi(w, 22)))
	if parent == a.wnd {
		a.bind(c, x, y, w, 22, false, false, false, false)
	}
	return c
}
func (a *App) button(text string, x, y, w int, fn func()) *ui.Button {
	c := ui.NewButton(a.wnd, ui.OptsButton().Text(text).Position(ui.Dpi(x, y)).Width(ui.DpiX(w)).Height(ui.DpiY(28)))
	a.bind(c, x, y, w, 28, false, false, false, false)
	c.On().BnClicked(fn)
	return c
}
func (a *App) check(text string, x, y, w int, checked bool) *ui.CheckBox {
	state := co.BST_UNCHECKED
	if checked {
		state = co.BST_CHECKED
	}
	c := ui.NewCheckBox(a.wnd, ui.OptsCheckBox().Text(text).Position(ui.Dpi(x, y)).Size(ui.Dpi(w, 24)).State(state))
	a.bind(c, x, y, w, 24, false, false, false, false)
	return c
}
func (a *App) combo(x, y, w int, texts []string, index int) *ui.ComboBox {
	c := ui.NewComboBox(a.wnd, ui.OptsComboBox().Position(ui.Dpi(x, y)).Width(ui.DpiX(w)).Texts(texts...).Select(index))
	a.bind(c, x, y, w, 25, false, false, false, false)
	return c
}
func (a *App) number(x, y, w, value int) *ui.Edit {
	c := ui.NewEdit(a.wnd, ui.OptsEdit().Text(strconv.Itoa(value)).Position(ui.Dpi(x, y)).Width(ui.DpiX(w)).Height(ui.DpiY(24)).CtrlStyle(co.ES_NUMBER|co.ES_AUTOHSCROLL))
	a.bind(c, x, y, w, 24, false, false, false, false)
	return c
}
func indexOf(s string, values []string) int {
	for i, v := range values {
		if s == v {
			return i
		}
	}
	return 0
}
func (a *App) buildUI() {
	cfg := a.store.Config()
	a.button("选择日志包…", 12, 12, 145, func() { a.pick(false, false) })
	a.button("选择已解压目录…", 170, 12, 160, func() { a.pick(true, false) })
	a.label(a.wnd, "支持拖入 .tgz / .tgz.temp 日志包", 346, 16, 392)
	a.label(a.wnd, "1. 监控文件夹（递归包含子目录）", 12, 52, 510)
	a.dirs = ui.NewListView(a.wnd, ui.OptsListView().Position(ui.Dpi(12, 76)).Size(ui.Dpi(602, 104)).CtrlStyle(co.LVS_REPORT|co.LVS_NOCOLUMNHEADER|co.LVS_SHOWSELALWAYS).CtrlExStyle(co.LVS_EX_FULLROWSELECT|co.LVS_EX_DOUBLEBUFFER).Column("监控目录", ui.DpiX(580)))
	a.bind(a.dirs, 12, 76, 602, 104, false, false, true, false)
	a.button("添加文件夹", 626, 76, 120, func() { a.pick(true, true) })
	a.placements[len(a.placements)-1].right = true
	a.button("移除选中", 626, 112, 120, a.removeDirs)
	a.placements[len(a.placements)-1].right = true
	a.button("立即扫描", 626, 148, 120, a.engine.ScanNow)
	a.placements[len(a.placements)-1].right = true
	a.label(a.wnd, "2. 选项", 12, 196, 450)
	a.button("?", 712, 188, 34, a.showHelp)
	a.placements[len(a.placements)-1].right = true
	a.auto = a.check("开机自启（后台静默运行，仅托盘显示）", 12, 226, 365, autostartEnabled())
	a.auto.On().BnClicked(a.toggleStartup)
	a.button("更新自启到本程序", 400, 222, 170, func() { a.auto.SetCheck(true); a.toggleStartup() })
	a.label(a.wnd, "分析后打开：", 12, 262, 112)
	a.openMode = a.combo(126, 258, 174, []string{"仅 HTML 报告", "仅文件夹", "报告和文件夹"}, indexOf(cfg.OpenMode, []string{"report", "folder", "both"}))
	a.openMode.On().CbnSelChange(func() {
		a.update(func(c *monitor.Config) { c.OpenMode = []string{"report", "folder", "both"}[a.openMode.SelectedIndex()] })
	})
	a.hotkey = a.check("全局快捷键", 12, 296, 126, cfg.HotkeyEnabled)
	for i, item := range []struct {
		text    string
		checked bool
	}{{"Ctrl", cfg.HotkeyCtrl}, {"Alt", cfg.HotkeyAlt}, {"Shift", cfg.HotkeyShift}, {"Win", cfg.HotkeyWin}} {
		a.mods = append(a.mods, a.check(item.text, 146+i*69, 296, 67, item.checked))
	}
	keys := []string{}
	for ch := 'A'; ch <= 'Z'; ch++ {
		keys = append(keys, string(ch))
	}
	for ch := '0'; ch <= '9'; ch++ {
		keys = append(keys, string(ch))
	}
	for i := 1; i <= 12; i++ {
		keys = append(keys, fmt.Sprintf("F%d", i))
	}
	a.key = a.combo(426, 294, 92, keys, indexOf(cfg.HotkeyKey, keys))
	a.button("应用快捷键", 532, 291, 140, a.saveHotkey)
	a.hotkey.On().BnClicked(a.saveHotkey)
	for _, mod := range a.mods {
		mod.On().BnClicked(a.saveHotkey)
	}
	a.key.On().CbnSelChange(a.saveHotkey)
	a.label(a.wnd, "快捷键动作：", 12, 333, 112)
	a.action = a.combo(126, 329, 184, []string{"直接打开最近文件夹", "弹出最近列表"}, indexOf(cfg.HotkeyAction, []string{"open", "list"}))
	a.label(a.wnd, "最近条数：", 328, 333, 88)
	a.count = a.number(416, 329, 48, cfg.RecentCount)
	a.label(a.wnd, "排序：", 482, 333, 56)
	a.sort = a.combo(540, 329, 154, []string{"最新在最后", "最新在最前"}, indexOf(cfg.RecentSort, []string{"old", "new"}))
	saveRecent := func() {
		n, _ := strconv.Atoi(a.count.Text())
		if n < 1 {
			n = 1
		}
		if n > 20 {
			n = 20
		}
		a.count.SetText(strconv.Itoa(n))
		a.update(func(c *monitor.Config) {
			c.RecentCount = n
			c.HotkeyAction = []string{"open", "list"}[a.action.SelectedIndex()]
			c.RecentSort = []string{"old", "new"}[a.sort.SelectedIndex()]
		})
	}
	a.action.On().CbnSelChange(saveRecent)
	a.sort.On().CbnSelChange(saveRecent)
	a.count.On().EnKillFocus(saveRecent)
	a.clean = a.check("自动清理解压输出文件夹", 12, 369, 230, cfg.CleanEnabled)
	a.days = a.number(250, 367, 48, cfg.CleanDays)
	a.label(a.wnd, "天后清理（源包保留）", 306, 372, 205)
	saveClean := func() {
		days, _ := strconv.Atoi(a.days.Text())
		if days < 1 {
			days = 1
		}
		if days > 90 {
			days = 90
		}
		a.days.SetText(strconv.Itoa(days))
		a.update(func(c *monitor.Config) { c.CleanDays = days; c.CleanEnabled = a.clean.IsChecked() })
	}
	a.clean.On().BnClicked(saveClean)
	a.days.On().EnKillFocus(saveClean)
	a.button("立即清理…", 532, 365, 140, a.cleanManual)
	a.button("最近分析…", 12, 406, 126, a.showRecent)
	a.button("打开最近文件夹", 152, 406, 154, a.openRecent)
	a.button("隐藏到托盘", 320, 406, 140, a.hide)
	a.button("退出", 474, 406, 84, a.quit)
	a.status = a.label(a.wnd, "初始化…", 12, 444, 732)
	a.placements[len(a.placements)-1].growX = true
	a.logBox = ui.NewEdit(a.wnd, ui.OptsEdit().Position(ui.Dpi(12, 470)).Width(ui.DpiX(734)).Height(ui.DpiY(116)).CtrlStyle(co.ES_MULTILINE|co.ES_READONLY|co.ES_AUTOVSCROLL).WndStyle(co.WS_CHILD|co.WS_VISIBLE|co.WS_VSCROLL|co.WS_TABSTOP))
	a.bind(a.logBox, 12, 470, 734, 116, false, false, true, true)
	a.overlay = ui.NewControl(a.wnd, ui.OptsControl().Size(ui.Dpi(760, 600)).ExStyle(co.WS_EX_LEFT).Style(co.WS_CHILD|co.WS_CLIPCHILDREN))
	a.overlayLabel = ui.NewStatic(a.overlay, ui.OptsStatic().Text("松开鼠标即可分析日志包").Position(ui.Dpi(32, 240)).Size(ui.Dpi(696, 100)).CtrlStyle(co.SS_CENTER|co.SS_NOPREFIX))
	a.overlay.On().Wm(co.WM_ERASEBKGND, func(p ui.Wm) uintptr {
		rc, _ := a.overlay.Hwnd().GetClientRect()
		win.HDC(p.WParam).FillRect(&rc, a.hoverBrush)
		return 1
	})
	a.overlay.On().WmCtlColorStatic(func(p ui.WmCtlColor) win.HBRUSH {
		p.Hdc().SetTextColor(win.COLORREF(0xffffff))
		p.Hdc().SetBkMode(co.BKMODE_TRANSPARENT)
		return a.hoverBrush
	})
}

func (a *App) relayout() {
	if a.wnd.Hwnd() == 0 {
		return
	}
	dpi := a.dpi
	if dpi == 0 {
		dpi = a.wnd.Hwnd().GetDpiForWindow()
		a.dpi = dpi
	}
	rc, _ := a.wnd.Hwnd().GetClientRect()
	dw, dh := int(rc.Right)*96/dpi-760, int(rc.Bottom)*96/dpi-600
	if a.font == 0 || a.fontDPI != dpi {
		if a.font != 0 {
			a.font.DeleteObject()
		}
		a.font = createFont(dpi)
		a.fontDPI = dpi
	}
	for _, p := range a.placements {
		if p.ctrl.Hwnd() == 0 {
			continue
		}
		x, y, w, h := p.x, p.y, p.w, p.h
		if p.right {
			x += dw
		}
		if p.bottom {
			y += dh
		}
		if p.growX {
			w += dw
		}
		if p.growY {
			h += dh
		}
		if h < 30 && p.growY {
			h = 30
		}
		p.ctrl.Hwnd().SetWindowPos(0, win.POINT{X: int32(x * dpi / 96), Y: int32(y * dpi / 96)}, win.SIZE{Cx: int32(w * dpi / 96), Cy: int32(h * dpi / 96)}, co.SWP_NOZORDER|co.SWP_NOACTIVATE)
		p.ctrl.Hwnd().SendMessage(co.WM_SETFONT, win.WPARAM(a.font), 1)
	}
	if a.overlay.Hwnd() != 0 {
		a.overlay.Hwnd().SetWindowPos(0, win.POINT{}, win.SIZE{Cx: rc.Right, Cy: rc.Bottom}, co.SWP_NOZORDER|co.SWP_NOACTIVATE)
		a.overlayLabel.Hwnd().SetWindowPos(0, win.POINT{X: int32(32 * dpi / 96), Y: (rc.Bottom - int32(100*dpi/96)) / 2}, win.SIZE{Cx: rc.Right - int32(64*dpi/96), Cy: int32(100 * dpi / 96)}, co.SWP_NOZORDER|co.SWP_NOACTIVATE)
		a.overlayLabel.Hwnd().SendMessage(co.WM_SETFONT, win.WPARAM(a.font), 1)
	}
	if a.dirs.Hwnd() != 0 {
		a.dirs.Hwnd().SendMessage(co.LVM_SETCOLUMNWIDTH, 0, win.LPARAM((602+dw-24)*dpi/96))
	}
}
func (a *App) push(ev monitor.Event) {
	select {
	case a.events <- ev:
	case <-a.ctx.Done():
	}
}
func (a *App) drain() {
	for i := 0; i < 100; i++ {
		select {
		case ev := <-a.events:
			switch ev.Kind {
			case "log":
				a.appendLog(ev.Message)
			case "status":
				a.setStatus(ev.Message)
			case "alert":
				a.alert(ev.Path, ev.Message)
			case "done":
				a.openResult(ev)
			case "show":
				a.show()
			case "clean_done":
				a.log(ev.Message)
				if ev.Path != "auto" {
					a.message(ev.Message, false)
				}
			case "confirm":
				a.confirmClean(ev)
			}
		default:
			i = 100
		}
	}
	if !a.alertUntil.IsZero() && time.Now().After(a.alertUntil) {
		a.clearAlert()
	}
	if a.hover {
		phase := time.Now().UnixMilli()/380%2 == 0
		if phase != a.hoverPhase {
			a.hoverPhase = phase
			a.updateHoverBrush()
			a.overlay.Hwnd().InvalidateRect(nil, true)
			a.overlayLabel.Hwnd().InvalidateRect(nil, true)
		}
	}
	if !a.hoverHide.IsZero() && time.Now().After(a.hoverHide) {
		a.hideHover()
	}
}
func (a *App) appendLog(msg string) {
	if a.logBox.Hwnd() == 0 {
		return
	}
	line := "[" + time.Now().Format("15:04:05") + "] " + msg + "\r\n"
	a.logBox.Hwnd().SendMessage(co.EM_SETSEL, ^win.WPARAM(0), ^win.LPARAM(0))
	a.logBox.Hwnd().SendMessage(co.EM_REPLACESEL, 0, win.LPARAM(unsafe.Pointer(utf16(line))))
	a.logBox.Hwnd().SendMessage(co.EM_SCROLLCARET, 0, 0)
}
func (a *App) log(msg string)       { a.store.Logger.Print(msg); a.appendLog(msg) }
func (a *App) setStatus(msg string) { a.status.Hwnd().SetWindowText(msg) }
func (a *App) message(msg string, errorStyle bool) {
	style := co.MB_ICONINFORMATION
	if errorStyle {
		style = co.MB_ICONWARNING
	}
	a.wnd.Hwnd().MessageBox(msg, buildinfo.Name, style)
}
func (a *App) update(fn func(*monitor.Config)) {
	if err := a.store.Update(fn); err != nil {
		a.log("保存配置失败：" + err.Error())
		a.message("保存配置失败，详见运行日志", true)
	}
}
func (a *App) pick(folder, watch bool) {
	paths, err := choosePaths(a.wnd.Hwnd(), folder)
	if err != nil {
		a.message("选择失败："+err.Error(), true)
		return
	}
	if len(paths) == 0 {
		return
	}
	if watch {
		cfg := a.store.Config()
		for _, p := range paths {
			exists := false
			for _, d := range cfg.WatchDirs {
				if strings.EqualFold(p, d) {
					exists = true
				}
			}
			if !exists {
				cfg.WatchDirs = append(cfg.WatchDirs, p)
				a.dirs.AddItem(p)
			}
		}
		a.update(func(c *monitor.Config) { c.WatchDirs = cfg.WatchDirs })
		a.engine.ScanNow()
	} else {
		if a.engine.EnqueueManual(paths) == 0 {
			a.message("未加入任务，请选择日志包或已解压的日志目录", true)
		}
	}
}
func (a *App) removeDirs() {
	a.dirs.DeleteSelectedItems()
	var dirs []string
	for _, item := range a.dirs.Items() {
		dirs = append(dirs, item.Text(0))
	}
	a.update(func(c *monitor.Config) { c.WatchDirs = dirs })
	a.log("监控目录列表已更新")
}
func (a *App) hide() {
	if err := a.tray.show(); err != nil {
		a.message("托盘不可用，窗口保持显示："+err.Error(), true)
		return
	}
	a.wnd.Hwnd().ShowWindow(co.SW_HIDE)
	a.log("已隐藏到托盘，后台继续监控")
}
func (a *App) show() {
	a.wnd.Hwnd().ShowWindow(co.SW_RESTORE)
	a.wnd.Hwnd().SetForegroundWindow()
	a.clearAlert()
}
func (a *App) quit() {
	if a.quitting {
		return
	}
	a.quitting = true
	a.log("收到退出指令，正在取消任务并释放资源")
	a.setStatus("正在退出，请等待当前任务释放资源…")
	a.cancel()
	if a.listener != nil {
		a.listener.Close()
	}
	go func() {
		a.engine.Stop()
		a.wnd.UiThread(func() {
			unregisterHotkey(a.wnd.Hwnd())
			a.clearAlert()
			for _, h := range a.dropWindows() {
				h.RevokeDragDrop()
			}
			a.tray.close()
			a.wnd.Hwnd().KillTimer(1)
			a.wnd.Hwnd().DestroyWindow()
		})
	}()
}
func (a *App) acceptInstances() {
	if a.listener == nil {
		return
	}
	for {
		conn, err := a.listener.Accept()
		if err != nil {
			return
		}
		conn.SetDeadline(time.Now().Add(2 * time.Second))
		command, _ := bufio.NewReader(conn).ReadString('\n')
		switch strings.TrimSpace(command) {
		case "HELLO":
			fmt.Fprintln(conn, instanceReply)
		case "SHOW":
			a.push(monitor.Event{Kind: "show"})
		}
		conn.Close()
	}
}
func (a *App) toggleStartup() {
	exe, err := os.Executable()
	if err == nil {
		err = setStartup(defaultStartup(), exe, a.auto.IsChecked())
	}
	if err != nil {
		a.auto.SetCheck(autostartEnabled())
		a.log(err.Error())
		a.message(err.Error(), true)
		return
	}
	a.update(func(c *monitor.Config) { c.Autostart = a.auto.IsChecked() })
	a.log("自启设置已更新")
}
func (a *App) saveHotkey() {
	a.update(func(c *monitor.Config) {
		c.HotkeyEnabled = a.hotkey.IsChecked()
		c.HotkeyCtrl = a.mods[0].IsChecked()
		c.HotkeyAlt = a.mods[1].IsChecked()
		c.HotkeyShift = a.mods[2].IsChecked()
		c.HotkeyWin = a.mods[3].IsChecked()
		c.HotkeyKey = a.key.CurrentText()
	})
	a.applyHotkey()
}
func (a *App) applyHotkey() {
	unregisterHotkey(a.wnd.Hwnd())
	cfg := a.store.Config()
	if !cfg.HotkeyEnabled {
		return
	}
	mods := uintptr(0)
	if cfg.HotkeyAlt {
		mods |= 1
	}
	if cfg.HotkeyCtrl {
		mods |= 2
	}
	if cfg.HotkeyShift {
		mods |= 4
	}
	if cfg.HotkeyWin {
		mods |= 8
	}
	vk := virtualKey(cfg.HotkeyKey)
	if mods == 0 || vk == 0 {
		a.log("快捷键配置不完整，至少需要一个修饰键和有效主键")
		a.setStatus("快捷键未启用：配置不完整")
		return
	}
	if err := registerHotkey(a.wnd.Hwnd(), mods, vk); err != nil {
		a.log(err.Error())
		a.setStatus("快捷键注册失败，请换一个组合")
	} else {
		a.log("全局快捷键已启用：" + cfg.HotkeyKey)
	}
}
func (a *App) alert(path, reason string) {
	a.log(reason + "\n日志包：" + path)
	flash(a.wnd.Hwnd(), false)
	if err := a.tray.notify(path, reason); err != nil {
		a.log("气泡通知失败：" + err.Error())
	}
	a.alertUntil = time.Now().Add(120 * time.Second)
	a.setStatus("解包失败：压缩包不完整")
}
func (a *App) clearAlert() {
	if !a.tray.active {
		return
	}
	a.alertUntil = time.Time{}
	flash(a.wnd.Hwnd(), true)
	if err := a.tray.setAlert(false); err != nil {
		a.log("恢复托盘图标失败：" + err.Error())
	}
}
func (a *App) openResult(ev monitor.Event) {
	mode := a.store.Config().OpenMode
	reportOK := false
	if mode == "report" || mode == "both" {
		if err := Open(ev.Result.ReportPath); err != nil {
			a.log("打开报告失败：" + err.Error())
		} else {
			reportOK = true
		}
	}
	if mode == "folder" || mode == "both" || !reportOK {
		if err := Open(ev.Result.OutputDir); err != nil {
			a.log("打开文件夹失败：" + err.Error())
		}
	}
}
func (a *App) openRecent() {
	items := a.engine.Recent()
	if len(items) == 0 {
		a.message("暂无可打开的分析结果", false)
		return
	}
	if err := Open(items[0].Path); err != nil {
		a.message(err.Error(), true)
	}
}

func (a *App) trayCallback(p ui.Wm) uintptr {
	switch co.WM(p.LParam) {
	case co.WM_LBUTTONUP, co.WM_LBUTTONDBLCLK:
		a.show()
	case co.WM_RBUTTONUP:
		menu, err := win.CreatePopupMenu()
		if err != nil {
			a.log("创建托盘菜单失败：" + err.Error())
			return 0
		}
		defer menu.DestroyMenu()
		for i, text := range []string{"显示主界面", "立即扫描", "打开最近文件夹", "退出"} {
			userDLL.NewProc("AppendMenuW").Call(uintptr(menu), 0, uintptr(i+1), uintptr(unsafe.Pointer(utf16(text))))
		}
		point, _ := win.GetCursorPos()
		a.wnd.Hwnd().SetForegroundWindow()
		result, _, _ := userDLL.NewProc("TrackPopupMenu").Call(uintptr(menu), 0x100|0x2, uintptr(point.X), uintptr(point.Y), 0, uintptr(a.wnd.Hwnd()), 0)
		switch result {
		case 1:
			a.show()
		case 2:
			a.engine.ScanNow()
		case 3:
			a.openRecent()
		case 4:
			a.quit()
		}
		a.wnd.Hwnd().PostMessage(co.WM_NULL, 0, 0)
	case co.WM(0x0402): // NIN_BALLOONSHOW：由 Windows 确认通知已呈现。
		a.log("Windows 已显示异常气泡通知")
	}
	return 0
}

func (a *App) showRecent() {
	items := a.engine.Recent()
	if len(items) == 0 {
		a.message("暂无最近分析结果", false)
		return
	}
	if a.store.Config().RecentSort == "old" {
		for i, j := 0, len(items)-1; i < j; i, j = i+1, j-1 {
			items[i], items[j] = items[j], items[i]
		}
	}
	dlg := ui.NewModal(a.wnd, ui.OptsModal().Title("最近分析结果").Size(ui.Dpi(680, 380)))
	list := ui.NewListView(dlg, ui.OptsListView().Position(ui.Dpi(12, 12)).Size(ui.Dpi(656, 290)).CtrlStyle(co.LVS_REPORT|co.LVS_SINGLESEL|co.LVS_SHOWSELALWAYS).CtrlExStyle(co.LVS_EX_FULLROWSELECT).Column("分析时间", ui.DpiX(158)).Column("日志包", ui.DpiX(180)).Column("位置", ui.DpiX(298)))
	open := func() {
		selected := list.SelectedItems()
		if len(selected) > 0 {
			if err := Open(items[selected[0].Index()].Path); err != nil {
				a.message(err.Error(), true)
			}
		}
	}
	dlg.On().WmCreate(func(_ ui.WmCreate) int {
		for _, item := range items {
			list.AddItem(time.Unix(0, int64(item.Time*1e9)).Format("2006-01-02 15:04:05"), item.Archive, item.Path)
		}
		selected := 0
		if a.store.Config().RecentSort == "old" {
			selected = len(items) - 1
		}
		list.Item(selected).Select(true)
		return 0
	})
	list.On().NmDblClk(func(_ *win.NMITEMACTIVATE) { open() })
	btn := ui.NewButton(dlg, ui.OptsButton().Text("打开文件夹").Position(ui.Dpi(12, 320)).Width(ui.DpiX(140)).Height(ui.DpiY(30)))
	btn.On().BnClicked(open)
	close := ui.NewButton(dlg, ui.OptsButton().Text("关闭").Position(ui.Dpi(530, 320)).Width(ui.DpiX(138)).Height(ui.DpiY(30)))
	// 必须走 WM_CLOSE 让 windigo 的默认处理器恢复父窗口可用状态；
	// 直接 DestroyWindow 会跳过 EnableWindow(true)，主窗口关闭后永久点不动。
	close.On().BnClicked(func() { dlg.Hwnd().PostMessage(co.WM_CLOSE, 0, 0) })
	dlg.ShowModal()
}
func (a *App) showHelp() {
	text := "【手动分析】\r\n选择日志包或已解压目录；包支持 .tgz、.tgz.temp 和 .tar.gz。把 .tgz/.tgz.temp 拖入窗口可重复分析。\r\n\r\n【自动监控】\r\n递归监控所选目录，仅处理启动后新建且不小于 1KB 的包；跳过根目录下 Temp。普通失败每 60 秒重试，最多重试 3 次。\r\n\r\n【异常通知】\r\n不完整包停止分析、不重试；气泡、橙色托盘和任务栏闪烁提醒，不唤起窗口。\r\n\r\n【清理】\r\n仅清理过期解压输出目录，保留源包；分析中的目录和排队任务目录不会清理。手动清理先列出目录供确认。\r\n\r\n【自启与快捷键】\r\n自启指向当前程序并以 --silent 启动；至少选择一个修饰键。最近列表可设条数、排序和打开方式。\r\n\r\n【运行日志】\r\n" + filepath.Join(a.store.Dir, "monitor.log") + "\r\n\r\n【命令行】\r\nugreen-NAS-Diag-Tools.exe -d <目录或压缩包> [-o 输出目录] [-n 500] [-clean-gz] [-open]"
	dlg := ui.NewModal(a.wnd, ui.OptsModal().Title("使用说明 — "+buildinfo.Name).Size(ui.Dpi(640, 480)))
	ui.NewEdit(dlg, ui.OptsEdit().Text(text).Position(ui.Dpi(12, 12)).Width(ui.DpiX(616)).Height(ui.DpiY(404)).CtrlStyle(co.ES_MULTILINE|co.ES_READONLY|co.ES_AUTOVSCROLL).WndStyle(co.WS_CHILD|co.WS_VISIBLE|co.WS_VSCROLL|co.WS_TABSTOP))
	btn := ui.NewButton(dlg, ui.OptsButton().Text("关闭").Position(ui.Dpi(250, 434)).Width(ui.DpiX(140)).Height(ui.DpiY(30)))
	btn.On().BnClicked(func() { dlg.Hwnd().PostMessage(co.WM_CLOSE, 0, 0) })
	dlg.ShowModal()
}

// 清理确认不在后台线程直接显示窗口；退出时取消等待，避免挂起主程序。
func (a *App) cleanManual() {
	if !a.engine.Clean(false, func(paths []string) bool {
		for {
			select {
			case <-a.cleanReplies:
			default:
				goto ready
			}
		}
	ready:
		a.push(monitor.Event{Kind: "confirm", Message: strings.Join(paths, "\n")})
		select {
		case ok := <-a.cleanReplies:
			return ok
		case <-a.ctx.Done():
			return false
		}
	}) {
		a.message("已有清理任务在进行中，请稍候", false)
	}
}
func (a *App) confirmClean(ev monitor.Event) {
	id, _ := a.wnd.Hwnd().MessageBox("将删除以下过期解压输出目录，源包保留：\n\n"+ev.Message+"\n\n确定删除吗？", "清理确认", co.MB_YESNO|co.MB_ICONQUESTION)
	select {
	case a.cleanReplies <- id == co.ID_YES:
	default:
	}
}

func (a *App) dropWindows() []win.HWND {
	handles := []win.HWND{a.wnd.Hwnd()}
	for _, p := range a.placements {
		handles = append(handles, p.ctrl.Hwnd())
	}
	handles = append(handles, a.overlay.Hwnd(), a.overlayLabel.Hwnd())
	return handles
}
func (a *App) registerDrop() {
	a.drop = win.NewIDropTargetImpl(a.rel)
	enableDropMarshalling(a.drop)
	a.drop.DragEnter(func(obj *win.IDataObject, _ co.MK, _ win.POINT, effect *co.DROPEFFECT) co.HRESULT {
		paths, err := readDropPaths(obj)
		if err != nil {
			a.log("读取拖拽悬停内容失败：" + err.Error())
			*effect = co.DROPEFFECT_NONE
			return co.HRESULT_S_OK
		}
		a.hoverPaths = paths
		a.store.Logger.Printf("拖拽进入窗口：%v", paths)
		a.showHover(paths)
		*effect = a.dropEffect(paths)
		return co.HRESULT_S_OK
	})
	a.drop.DragOver(func(_ co.MK, _ win.POINT, effect *co.DROPEFFECT) co.HRESULT {
		a.hoverHide = time.Time{}
		*effect = a.dropEffect(a.hoverPaths)
		return co.HRESULT_S_OK
	})
	a.drop.DragLeave(func() co.HRESULT { a.hoverHide = time.Now().Add(150 * time.Millisecond); return co.HRESULT_S_OK })
	a.drop.Drop(func(obj *win.IDataObject, _ co.MK, _ win.POINT, effect *co.DROPEFFECT) co.HRESULT {
		paths, err := readDropPaths(obj)
		a.hideHover()
		if err == nil {
			a.dropFiles(paths)
			*effect = a.dropEffect(paths)
		} else {
			a.log("读取拖入文件失败：" + err.Error())
			*effect = co.DROPEFFECT_NONE
		}
		return co.HRESULT_S_OK
	})
	registered := 0
	for _, h := range a.dropWindows() {
		if err := h.RegisterDragDrop(a.drop); err == nil {
			registered++
		} else {
			a.store.Logger.Printf("窗口 %d 拖拽注册失败：%v", h, err)
		}
	}
	if registered == 0 {
		a.log("OLE 拖拽注册失败，回退 WM_DROPFILES")
		winsh.DragAcceptFiles(a.wnd.Hwnd(), true)
	} else {
		a.log(fmt.Sprintf("OLE 拖拽已注册（%d 个窗口）", registered))
	}
}
func (a *App) dropEffect(paths []string) co.DROPEFFECT {
	for _, p := range paths {
		if fi, err := os.Stat(p); err == nil && !fi.IsDir() && monitor.IsTarget(p) {
			return co.DROPEFFECT_COPY
		}
	}
	return co.DROPEFFECT_NONE
}
func (a *App) showHover(paths []string) {
	a.hover = true
	a.hoverHide = time.Time{}
	text := "松开鼠标即可分析日志包"
	if a.dropEffect(paths) == co.DROPEFFECT_NONE {
		text = "不支持拖入此类型，请拖入 .tgz / .tgz.temp 日志包"
	}
	if len(paths) > 0 {
		text += "\n" + filepath.Base(paths[0])
	}
	a.overlayLabel.Hwnd().SetWindowText(text)
	a.updateHoverBrush()
	a.overlay.Hwnd().SetWindowPos(0, win.POINT{}, win.SIZE{}, co.SWP_NOMOVE|co.SWP_NOSIZE|co.SWP_NOACTIVATE|co.SWP_SHOWWINDOW)
	a.overlay.Hwnd().InvalidateRect(nil, true)
}

func (a *App) updateHoverBrush() {
	color := uintptr(0xd75e0b) // 支持的包：蓝色；不支持的内容：橙色。
	if a.hoverPhase {
		color = 0xf57b1f
	}
	if a.dropEffect(a.hoverPaths) == co.DROPEFFECT_NONE {
		color = 0x0953b4
		if a.hoverPhase {
			color = 0x0677d9
		}
	}
	brush, _, _ := windowsGDI.NewProc("CreateSolidBrush").Call(color)
	previous := a.hoverBrush
	a.hoverBrush = win.HBRUSH(brush)
	if previous != 0 {
		previous.DeleteObject()
	}
}
func (a *App) hideHover() {
	a.hover = false
	a.hoverHide = time.Time{}
	a.overlay.Hwnd().ShowWindow(co.SW_HIDE)
}
func (a *App) dropFiles(paths []string) {
	var accepted []string
	for _, p := range paths {
		if fi, err := os.Stat(p); err == nil && !fi.IsDir() && monitor.IsTarget(p) {
			accepted = append(accepted, p)
		}
	}
	if len(accepted) > 0 {
		a.engine.EnqueueManual(accepted)
		if len(accepted) < len(paths) {
			a.log("已忽略拖入的不支持内容（仅 .tgz / .tgz.temp）")
		}
	} else {
		a.message("拖入内容不支持分析，请拖入 .tgz / .tgz.temp 日志包；分析目录请使用上方按钮", true)
	}
}
