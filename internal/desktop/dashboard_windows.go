package desktop

import (
	"fmt"
	"os"
	"path/filepath"
	"time"

	"github.com/rodrigocfd/windigo/co"
	"github.com/rodrigocfd/windigo/ui"
	"github.com/rodrigocfd/windigo/win"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
	"golang.org/x/sys/windows"
)

type layoutRect struct{ x, y, w, h int }

func (r layoutRect) pixels(dpi int) win.RECT {
	return win.RECT{Left: int32(r.x * dpi / 96), Top: int32(r.y * dpi / 96), Right: int32((r.x + r.w) * dpi / 96), Bottom: int32((r.y + r.h) * dpi / 96)}
}

// dashboardLayout 使用窗口的逻辑尺寸计算控件位置，DPI 仅在提交坐标时换算。
// 小屏幕展开日志时压缩状态卡片和列表，避免底部按钮被日志区域覆盖。
type dashboardLayout struct {
	areas map[string]layoutRect
	cards []layoutRect
}

func computeDashboard(width, height int, logs, notice bool) dashboardLayout {
	margin := 24
	compact := height < 560
	if width < 800 {
		margin = 20
	}
	content := width - 2*margin
	top, statusHeight := 24, 116
	if compact {
		statusHeight = 104
	}
	if notice {
		statusHeight += 32
	}
	logHeight := 0
	if logs {
		available := height - margin - 34 - 50 - 16 - (top + statusHeight + 16) - 128 - 12
		logHeight = min(min(140, max(72, height-510)), max(24, available))
	}
	footer := height - margin - 34
	if logs {
		footer -= logHeight + 12
	}
	manual := footer - 50
	cardTop := top + statusHeight + 16
	cardHeight := manual - 16 - cardTop
	areas := map[string]layoutRect{
		"settings":        {width - margin - 180, top + 14, 72, 34},
		"help":            {width - margin - 100, top + 14, 72, 34},
		"monitorTitle":    {margin + 20, top + 16, 150, 24},
		"badge":           {margin + 152, top + 16, 110, 24},
		"status":          {margin + 20, top + 54, content - 296, 30},
		"detail":          {margin + 20, top + 90, content - 40, 22},
		"monitorSettings": {width - margin - 246, top + 60, 114, 34},
		"scan":            {width - margin - 124, top + 60, 104, 34},
		"recentTitle":     {margin + 20, cardTop + 18, content - 40, 24},
		"recent":          {margin + 20, cardTop + 54, content - 40, max(20, cardHeight-110)},
		"recentEmpty":     {margin + 20, cardTop + 58, content - 40, max(22, cardHeight-116)},
		"report":          {margin + 20, cardTop + cardHeight - 46, 108, 34},
		"folder":          {margin + 136, cardTop + cardHeight - 46, 120, 34},
		"manualFile":      {margin, manual, 130, 34},
		"manualDir":       {margin + 138, manual, 114, 34},
		"dropHint":        {margin + 272, manual + 7, content - 272, 24},
		"logToggle":       {margin, footer, 112, 34},
		"tray":            {width - margin - 124, footer, 124, 34},
		"log":             {margin, footer + 46, content, logHeight},
		"notice":          {margin + 20, top + statusHeight - 30, content - 144, 22},
		"noticeLog":       {width - margin - 110, top + statusHeight - 34, 90, 28},
	}
	if compact {
		areas["detail"] = layoutRect{}
	}
	if notice {
		// 异常作为独立一行保留；压缩模式也不会与当前任务进度重叠。
		areas["detail"] = layoutRect{}
	}
	return dashboardLayout{areas: areas, cards: []layoutRect{
		{margin, top, content, statusHeight},
		{margin, cardTop, content, cardHeight},
	}}
}

func (a *App) bind(c control, slot string) {
	a.placements = append(a.placements, placement{c, slot})
}

func (a *App) buildUI() {
	a.theme = newWindowTheme(a.wnd, false)
	a.scroll = newWindowScroll(a.wnd, func(_ int) { a.relayout() })
	a.theme.cards = func() []win.RECT {
		var cards []win.RECT
		for _, card := range a.layout.cards {
			card.y -= a.scroll.offset
			cards = append(cards, card.pixels(a.dpi))
		}
		return cards
	}
	label := func(slot, text string, role fontRole, tone textTone, surface bool) *ui.Static {
		c := a.theme.label(text, 0, 0, 300, 24, role, tone, surface)
		a.bind(c, slot)
		return c
	}
	button := func(slot, text string, primary bool, fn func()) *ui.Button {
		c := a.theme.button(text, 0, 0, 100, primary, fn)
		a.bind(c, slot)
		return c
	}
	button("settings", "设置", false, func() { a.showSettings(0) })
	button("help", "帮助", false, a.showHelp)
	label("monitorTitle", "自动监控", headingFont, normalText, true)
	a.badge = label("badge", "未配置", bodyFont, accentText, true)
	a.status = label("status", "正在初始化…", titleFont, normalText, true)
	a.detail = label("detail", "", bodyFont, mutedText, true)
	a.notice = label("notice", "", bodyFont, warningText, true)
	a.noticeLog = button("noticeLog", "查看日志", false, func() { a.logExpanded = true; a.relayout() })
	button("monitorSettings", "监控设置", false, func() { a.showSettings(1) })
	a.scan = button("scan", "立即扫描", false, func() { a.engine.ScanNow(); a.log("已请求扫描监控文件夹") })
	label("recentTitle", "最近结果", headingFont, normalText, true)
	a.recent = ui.NewListView(a.wnd, ui.OptsListView().Position(ui.Dpi(0, 0)).Size(ui.Dpi(400, 100)).
		CtrlStyle(co.LVS_REPORT|co.LVS_SINGLESEL|co.LVS_SHOWSELALWAYS).
		CtrlExStyle(co.LVS_EX_FULLROWSELECT|co.LVS_EX_DOUBLEBUFFER|co.LVS_EX_INFOTIP).
		WndExStyle(co.WS_EX_LEFT).Column("名称", ui.DpiX(240)).Column("时间", ui.DpiX(136)))
	a.theme.add(a.recent, bodyFont, normalText, true)
	a.bind(a.recent, "recent")
	a.recent.On().LvnItemChanged(func(_ *win.NMLISTVIEW) { a.refreshActions() })
	a.recent.On().NmDblClk(func(_ *win.NMITEMACTIVATE) { a.openSelectedResult(true) })
	a.recent.On().LvnKeyDown(func(p *win.NMLVKEYDOWN) {
		if p.WVKey == co.VK_RETURN {
			a.openSelectedResult(true)
		}
	})
	a.recent.On().LvnGetInfoTip(func(p *win.NMLVGETINFOTIP) {
		if p.IItem >= 0 && int(p.IItem) < len(a.recentItems) {
			setInfoTip(p, a.recentItems[p.IItem].Path)
		}
	})
	a.recentEmpty = label("recentEmpty", "暂无分析结果", bodyFont, mutedText, true)
	a.report = button("report", "打开报告", true, func() { a.openSelectedResult(true) })
	a.folder = button("folder", "打开文件夹", false, func() { a.openSelectedResult(false) })
	button("manualFile", "分析日志包…", false, func() { a.pick(false, false) })
	button("manualDir", "分析文件夹…", false, func() { a.pick(true, false) })
	label("dropHint", "支持拖入 TGZ 文件", bodyFont, mutedText, false)
	a.logToggle = button("logToggle", "运行日志", false, func() { a.logExpanded = !a.logExpanded; a.relayout() })
	button("tray", "隐藏到托盘", false, a.hide)
	a.logBox = ui.NewEdit(a.wnd, ui.OptsEdit().Position(ui.Dpi(0, 0)).Width(ui.DpiX(800)).Height(ui.DpiY(100)).
		CtrlStyle(co.ES_MULTILINE|co.ES_READONLY|co.ES_AUTOVSCROLL).
		WndStyle(co.WS_CHILD|co.WS_VISIBLE|co.WS_VSCROLL|co.WS_TABSTOP))
	a.theme.add(a.logBox, bodyFont, normalText, true)
	a.bind(a.logBox, "log")
	a.overlay = ui.NewControl(a.wnd, ui.OptsControl().Size(ui.Dpi(900, 620)).ExStyle(co.WS_EX_LEFT).Style(co.WS_CHILD|co.WS_CLIPCHILDREN))
	a.overlayLabel = ui.NewStatic(a.overlay, ui.OptsStatic().Text("松开鼠标，开始分析").Position(ui.Dpi(32, 240)).Size(ui.Dpi(800, 100)).CtrlStyle(co.SS_CENTER|co.SS_NOPREFIX))
	a.overlay.On().Wm(co.WM_ERASEBKGND, func(p ui.Wm) uintptr {
		rc, _ := a.overlay.Hwnd().GetClientRect()
		if a.hoverBrush != 0 {
			win.HDC(p.WParam).FillRect(&rc, a.hoverBrush)
		}
		return 1
	})
	a.overlay.On().WmCtlColorStatic(func(p ui.WmCtlColor) win.HBRUSH {
		color := a.theme.accent
		if a.dropEffect(a.hoverPaths) == co.DROPEFFECT_NONE {
			color = a.theme.warning
		}
		p.Hdc().SetTextColor(color)
		p.Hdc().SetBkMode(co.BKMODE_TRANSPARENT)
		return a.hoverBrush
	})
}

func (a *App) relayout() {
	if a.wnd.Hwnd() == 0 || a.layoutBusy {
		return
	}
	a.layoutBusy = true
	defer func() { a.layoutBusy = false }()
	if a.dpi == 0 {
		a.dpi = a.wnd.Hwnd().GetDpiForWindow()
	}
	a.scroll.update(a.dpi, 460)
	rc, _ := a.wnd.Hwnd().GetClientRect()
	a.theme.initialize(a.dpi)
	a.layout = computeDashboard(int(rc.Right)*96/a.dpi, max(460, int(rc.Bottom)*96/a.dpi), a.logExpanded, a.noticeText != "")
	for _, p := range a.placements {
		h := p.ctrl.Hwnd()
		if h == 0 {
			continue
		}
		r := a.layout.areas[p.slot]
		visible := r.w > 0 && r.h > 0
		if p.slot == "notice" || p.slot == "noticeLog" {
			visible = visible && a.noticeText != ""
		}
		if p.slot == "recentEmpty" {
			visible = visible && len(a.recentItems) == 0
		}
		if p.slot == "recent" {
			visible = visible && len(a.recentItems) > 0
		}
		if visible {
			r.y -= a.scroll.offset
			pos := r.pixels(a.dpi)
			h.SetWindowPos(0, win.POINT{X: pos.Left, Y: pos.Top}, win.SIZE{Cx: pos.Right - pos.Left, Cy: pos.Bottom - pos.Top}, co.SWP_NOZORDER|co.SWP_NOACTIVATE)
			h.ShowWindow(co.SW_SHOW)
		} else {
			h.ShowWindow(co.SW_HIDE)
		}
	}
	a.logToggle.SetText("运行日志")
	if a.logExpanded {
		a.logToggle.SetText("收起日志")
		// 收起期间原生 Edit 不滚动；展开后跟随当前日志末尾。
		a.logBox.Hwnd().SendMessage(co.EM_SCROLLCARET, 0, 0)
	}
	if a.recent.Hwnd() != 0 {
		w := a.layout.areas["recent"].w
		timeWidth := min(136, w/3)
		// 预留原生垂直滚动条，避免结果较多或展开日志后额外出现水平滚动条。
		scrollWidth := int(win.GetSystemMetrics(co.SM_CXVSCROLL)) * a.dpi / win.GetDpiForSystem()
		a.recent.Hwnd().SendMessage(co.LVM_SETCOLUMNWIDTH, 0, win.LPARAM((w-timeWidth-4)*a.dpi/96-scrollWidth))
		a.recent.Hwnd().SendMessage(co.LVM_SETCOLUMNWIDTH, 1, win.LPARAM(timeWidth*a.dpi/96))
	}
	if a.overlay.Hwnd() != 0 {
		a.overlay.Hwnd().SetWindowPos(0, win.POINT{}, win.SIZE{Cx: rc.Right, Cy: rc.Bottom}, co.SWP_NOZORDER|co.SWP_NOACTIVATE)
		a.overlayLabel.Hwnd().SetWindowPos(0, win.POINT{X: int32(32 * a.dpi / 96), Y: (rc.Bottom - int32(100*a.dpi/96)) / 2}, win.SIZE{Cx: rc.Right - int32(64*a.dpi/96), Cy: int32(100 * a.dpi / 96)}, co.SWP_NOZORDER|co.SWP_NOACTIVATE)
		a.overlayLabel.Hwnd().SendMessage(co.WM_SETFONT, win.WPARAM(a.theme.fonts[headingFont]), 1)
	}
	a.wnd.Hwnd().InvalidateRect(nil, true)
}

func (a *App) idleStatus() {
	if a.busy {
		return
	}
	n := len(a.store.Config().WatchDirs)
	if n == 0 {
		a.badge.Hwnd().SetWindowText("")
		a.setStatus("尚未添加监控文件夹")
		a.detail.Hwnd().SetWindowText("")
	} else {
		a.badge.Hwnd().SetWindowText(fmt.Sprintf("%d 个文件夹", n))
		a.setStatus("等待新日志包")
		a.detail.Hwnd().SetWindowText("")
	}
}

func (a *App) refreshDirs() {
	if a.dirs != nil && a.dirs.Hwnd() != 0 {
		empty := a.dirs.ItemCount() == 0
		if empty {
			a.dirs.Hwnd().ShowWindow(co.SW_HIDE)
			a.dirsEmpty.Hwnd().ShowWindow(co.SW_SHOW)
		} else {
			a.dirs.Hwnd().ShowWindow(co.SW_SHOW)
			a.dirsEmpty.Hwnd().ShowWindow(co.SW_HIDE)
		}
		a.remove.Hwnd().EnableWindow(len(a.dirs.SelectedItems()) > 0)
	}
	a.refreshActions()
	a.idleStatus()
	a.relayout()
}

func orderedRecent(items []monitor.Recent, order string) []monitor.Recent {
	if order == "old" {
		for i, j := 0, len(items)-1; i < j; i, j = i+1, j-1 {
			items[i], items[j] = items[j], items[i]
		}
	}
	return items
}

func (a *App) refreshRecent() {
	if a.recent.Hwnd() == 0 {
		return
	}
	selectedPath := ""
	if selected := a.recent.SelectedItems(); len(selected) > 0 && selected[0].Index() < len(a.recentItems) {
		selectedPath = a.recentItems[selected[0].Index()].Path
	}
	a.recentItems = orderedRecent(a.engine.Recent(), a.store.Config().RecentSort)
	a.recent.DeleteAllItems()
	selected := 0
	if a.store.Config().RecentSort == "old" {
		selected = len(a.recentItems) - 1
	}
	for i, item := range a.recentItems {
		a.recent.AddItem(item.Archive, time.Unix(0, int64(item.Time*1e9)).Format("01-02 15:04"))
		if item.Path == selectedPath {
			selected = i
		}
	}
	if len(a.recentItems) > 0 {
		a.recent.Item(selected).Select(true)
	}
	a.refreshActions()
	a.relayout()
}

func (a *App) refreshActions() {
	if a.report == nil || a.report.Hwnd() == 0 {
		return
	}
	a.scan.Hwnd().EnableWindow(len(a.store.Config().WatchDirs) > 0)
	enabled := len(a.recent.SelectedItems()) > 0
	a.report.Hwnd().EnableWindow(enabled)
	a.folder.Hwnd().EnableWindow(enabled)
}

func setInfoTip(p *win.NMLVGETINFOTIP, text string) {
	buffer := p.PszText()
	if len(buffer) == 0 {
		return
	}
	units, _ := windows.UTF16FromString(text)
	n := min(len(buffer)-1, len(units)-1)
	copy(buffer[:n], units[:n])
	buffer[n] = 0
}

func resultPath(item monitor.Recent, report bool) (string, error) {
	path := item.Path
	if report {
		path = filepath.Join(path, "report", "report.html")
	}
	fi, err := os.Stat(path)
	if err != nil || (report && fi.IsDir()) || (!report && !fi.IsDir()) {
		if report {
			if err != nil && !os.IsNotExist(err) {
				return "", fmt.Errorf("报告无法访问，请检查文件权限或重新分析")
			}
			return "", fmt.Errorf("报告已不存在，可重新分析或打开文件夹查看")
		}
		return "", fmt.Errorf("结果文件夹无法访问，请重新选择日志包或日志文件夹分析")
	}
	return path, nil
}

func (a *App) openSelectedResult(report bool) {
	selected := a.recent.SelectedItems()
	if len(selected) == 0 || selected[0].Index() >= len(a.recentItems) {
		return
	}
	a.openRecentItem(a.recentItems[selected[0].Index()], report)
}

func (a *App) openRecentItem(item monitor.Recent, report bool) {
	path, err := resultPath(item, report)
	if err == nil {
		err = Open(path)
	}
	if err != nil {
		a.showNotice(item.Archive, err.Error())
		a.log(err.Error())
	}
}

func (a *App) showNotice(path, message string) {
	a.noticePath = path
	a.noticeText = filepath.Base(path) + " · " + message
	a.notice.Hwnd().SetWindowText(a.noticeText)
	a.relayout()
}
