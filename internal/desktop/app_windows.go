package desktop

import (
	"bufio"
	"context"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"runtime"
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
	ctrl control
	slot string
}

// App 只在固定的 Windows UI 线程上操作控件、托盘和 COM。
// 后台任务通过 events 投递值；退出时先取消投递和分析，再释放窗口资源。
type App struct {
	wnd                                                *ui.Main
	settings                                           *ui.Modal
	store                                              *monitor.Store
	engine                                             *monitor.Engine
	events                                             chan monitor.Event
	ctx                                                context.Context
	cancel                                             context.CancelFunc
	listener                                           net.Listener
	tray                                               tray
	dirs, recent                                       *ui.ListView
	recentItems                                        []monitor.Recent
	logBox                                             *ui.Edit
	status, detail, badge                              *ui.Static
	notice, dirsEmpty, recentEmpty                     *ui.Static
	remove, scan, report, folder, logToggle, noticeLog *ui.Button
	theme                                              *windowTheme
	scroll                                             *windowScroll
	layoutBusy                                         bool
	layout                                             dashboardLayout
	noticePath, noticeText                             string
	busy, logExpanded                                  bool
	hotkeyID                                           int
	placements                                         []placement
	overlay                                            *ui.Control
	overlayLabel                                       *ui.Static
	drop                                               *win.IDropTarget
	rel                                                *win.OleReleaser
	hoverPaths                                         []string
	hover, quitting                                    bool
	hoverHide, alertUntil                              time.Time
	dpi                                                int
	cleanReplies                                       chan bool
	hoverBrush                                         win.HBRUSH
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
	opts := ui.OptsMain().ClassName("UGREEN_NAS_Diag_Main").Title("NAS诊断助手 v" + buildinfo.Version).Style(co.WS_OVERLAPPEDWINDOW | co.WS_CLIPCHILDREN | co.WS_VSCROLL).Size(ui.Dpi(900, 620)).Center(true)
	if silent {
		opts.CmdShow(co.SW_HIDE)
	}
	a.wnd = ui.NewMain(opts)
	a.engine = monitor.NewEngine(s, a.push)
	a.buildUI()
	a.wnd.On().WmCreate(func(_ ui.WmCreate) int {
		a.dpi = a.wnd.Hwnd().GetDpiForWindow()
		fitToWorkArea(a.wnd.Hwnd())
		a.relayout()
		a.overlay.Hwnd().ShowWindow(co.SW_HIDE)
		a.refreshDirs()
		a.refreshRecent()
		if err := a.tray.init(a.wnd.Hwnd()); err != nil {
			a.log("托盘初始化失败：" + err.Error())
		}
		if err := a.tray.show(); err != nil {
			a.log("托盘启动失败：" + err.Error())
		}
		a.registerDrop()
		styleList(a.recent)
		a.applyHotkey()
		a.wnd.Hwnd().SetTimer(1, 100)
		a.engine.Start()
		a.idleStatus()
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
		work := windowWorkArea(a.wnd.Hwnd())
		info.PtMinTrackSize = win.POINT{X: min(int32(760*dpi/96), work.Right-work.Left), Y: min(int32(500*dpi/96), work.Bottom-work.Top)}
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
		fitToWorkArea(a.wnd.Hwnd())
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
		a.theme.close()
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
				// 手动入队通知不能覆盖正在执行任务的真实阶段。
				if ev.Path != "" || !a.busy {
					a.setStatus(ev.Message)
				}
			case "started":
				a.busy = true
				a.badge.Hwnd().SetWindowText("分析中")
				a.setStatus("正在分析")
				a.detail.Hwnd().SetWindowText(filepath.Base(ev.Path))
			case "deferred":
				a.busy = false
				a.idleStatus()
				a.setStatus(ev.Message)
				a.detail.Hwnd().SetWindowText(filepath.Base(ev.Path))
			case "failed", "skipped":
				a.busy = false
				a.idleStatus()
				a.showNotice(ev.Path, ev.Message)
			case "alert":
				a.busy = false
				a.alert(ev.Path, ev.Message)
			case "done":
				a.busy = false
				// 同一任务重试成功后撤下旧错误，避免继续提示即将重试。
				if strings.EqualFold(filepath.Clean(a.noticePath), filepath.Clean(ev.Path)) {
					a.noticePath, a.noticeText = "", ""
				}
				a.refreshRecent()
				a.idleStatus()
				a.openResult(ev)
			case "show":
				a.show()
			case "clean_done":
				a.log(ev.Message)
				a.refreshRecent()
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
	if !a.hoverHide.IsZero() && time.Now().After(a.hoverHide) {
		a.hideHover()
	}
	a.scroll.followFocus()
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
	a.ownerHwnd().MessageBox(msg, "NAS诊断助手", style)
}
func (a *App) update(fn func(*monitor.Config)) {
	if err := a.store.Update(fn); err != nil {
		a.log("保存配置失败：" + err.Error())
		a.message("保存配置失败，详见运行日志", true)
	}
}
func (a *App) pick(folder, watch bool) {
	paths, err := choosePaths(a.ownerHwnd(), folder)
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
		a.refreshDirs()
		a.engine.ScanNow()
	} else {
		if a.engine.EnqueueManual(paths) == 0 {
			a.message("未加入任务，请选择日志包或已解压的日志文件夹", true)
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
	a.refreshDirs()
	a.log("监控文件夹列表已更新")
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
			unregisterHotkeyID(a.wnd.Hwnd(), a.hotkeyID)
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
func (a *App) alert(path, reason string) {
	a.log(reason + "\n日志包：" + path)
	flash(a.wnd.Hwnd(), false)
	if err := a.tray.notify(path, reason); err != nil {
		a.log("气泡通知失败：" + err.Error())
	}
	a.alertUntil = time.Now().Add(120 * time.Second)
	a.idleStatus()
	a.showNotice(path, "日志包不完整或已损坏，请重新下载")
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
	if err := openCompletedResult(a.store.Config().OpenMode, ev, Open); err != nil {
		a.log(err.Error())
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
	count := len(strings.Split(ev.Message, "\n"))
	id, _ := a.ownerHwnd().MessageBox(fmt.Sprintf("将清理 %d 个过期解压文件夹及其中的报告：\n\n%s\n\n源日志包和日志文件夹保留。确定清理吗？", count, ev.Message), "清理确认", co.MB_YESNO|co.MB_ICONQUESTION|co.MB_DEFBUTTON2)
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
	text := "松开鼠标，开始分析"
	if a.dropEffect(paths) == co.DROPEFFECT_NONE {
		text = "请拖入 TGZ 日志包\n日志文件夹请使用“分析文件夹…”"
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
	// 静态浅色反馈替代整屏闪烁，拖放效果仍由实际文件类型决定。
	color := uintptr(rgb(0xEEF4FF))
	if a.dropEffect(a.hoverPaths) == co.DROPEFFECT_NONE {
		color = uintptr(rgb(0xFFF4E8))
	}
	if a.theme.highContrast {
		color = uintptr(a.theme.surface)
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
		a.message("拖入内容不支持分析，请拖入 .tgz / .tgz*.temp 日志包；日志文件夹请使用“分析文件夹…”", true)
	}
}
