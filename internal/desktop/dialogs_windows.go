package desktop

import (
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"time"
	"unsafe"

	"github.com/rodrigocfd/windigo/co"
	"github.com/rodrigocfd/windigo/ui"
	"github.com/rodrigocfd/windigo/win"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/buildinfo"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

func indexOf(s string, values []string) int {
	for i, v := range values {
		if s == v {
			return i
		}
	}
	return 0
}

func dialogCombo(t *windowTheme, x, y, w int, texts []string, index int) *ui.ComboBox {
	c := ui.NewComboBox(t.parent, ui.OptsComboBox().Position(ui.Dpi(x, y)).Width(ui.DpiX(w)).Texts(texts...).Select(index))
	t.add(c, bodyFont, normalText, true)
	return c
}
func dialogNumber(t *windowTheme, x, y, w, value int) *ui.Edit {
	c := ui.NewEdit(t.parent, ui.OptsEdit().Text(strconv.Itoa(value)).Position(ui.Dpi(x, y)).Width(ui.DpiX(w)).Height(ui.DpiY(28)).CtrlStyle(co.ES_NUMBER|co.ES_AUTOHSCROLL))
	t.add(c, bodyFont, normalText, true)
	return c
}
func dialogCheck(t *windowTheme, text string, x, y, w int, checked bool) *ui.CheckBox {
	state := co.BST_UNCHECKED
	if checked {
		state = co.BST_CHECKED
	}
	c := ui.NewCheckBox(t.parent, ui.OptsCheckBox().Text(text).Position(ui.Dpi(x, y)).Size(ui.Dpi(w, 26)).State(state))
	t.add(c, bodyFont, normalText, true)
	return c
}

// IDCANCEL 使关闭按钮同时响应 Esc，仍通过 WM_CLOSE 恢复父窗口及原焦点。
func dialogClose(t *windowTheme, dlg *ui.Modal, x, y int) {
	opts := ui.OptsButton().CtrlId(2).Text("关闭").Position(ui.Dpi(x, y)).Width(ui.DpiX(108)).Height(ui.DpiY(34))
	t.makeButton(opts, false, nil, func() { dlg.Hwnd().PostMessage(co.WM_CLOSE, 0, 0) })
}

// 适配工作区缩窄后的内容宽度；字段仍由原生控件处理输入与滚动。
func fitDialogContents(t *windowTheme) {
	viewport, _ := t.parent.Hwnd().GetClientRect()
	margin := int32(24 * t.dpi / 96)
	for _, item := range t.controls {
		h := item.ctrl.Hwnd()
		rc, _ := h.GetWindowRect()
		t.parent.Hwnd().ScreenToClientRc(&rc)
		switch c := item.ctrl.(type) {
		case *ui.Control, *ui.Edit, *ui.Static, *ui.ListView:
			width := viewport.Right - margin - rc.Left
			h.SetWindowPos(0, win.POINT{}, win.SIZE{Cx: width, Cy: rc.Bottom - rc.Top}, co.SWP_NOMOVE|co.SWP_NOZORDER|co.SWP_NOACTIVATE)
			if list, ok := c.(*ui.ListView); ok {
				timeWidth := min(int32(206*t.dpi/96), width/3)
				list.Hwnd().SendMessage(co.LVM_SETCOLUMNWIDTH, 0, win.LPARAM(width-timeWidth-int32(24*t.dpi/96)))
				list.Hwnd().SendMessage(co.LVM_SETCOLUMNWIDTH, 1, win.LPARAM(timeWidth))
			}
		case *ui.Button:
			if c.Text() == "关闭" {
				h.SetWindowPos(0, win.POINT{X: viewport.Right - margin - (rc.Right - rc.Left), Y: rc.Top}, win.SIZE{}, co.SWP_NOSIZE|co.SWP_NOZORDER|co.SWP_NOACTIVATE)
			}
		}
	}
}

// prepareDialog 统一原生弹窗的字体和 DPI 处理；控件与 GDI 资源始终属于 UI 线程。
func prepareDialog(dlg *ui.Modal, themes []*windowTheme, contentWidth, contentHeight int, created func()) {
	scroll := newWindowScroll(dlg, func(delta int) {
		for _, item := range themes[0].controls {
			rc, _ := item.ctrl.Hwnd().GetWindowRect()
			dlg.Hwnd().ScreenToClientRc(&rc)
			item.ctrl.Hwnd().SetWindowPos(0, win.POINT{X: rc.Left, Y: rc.Top - int32(delta*themes[0].dpi/96)}, win.SIZE{}, co.SWP_NOSIZE|co.SWP_NOZORDER|co.SWP_NOACTIVATE)
		}
		dlg.Hwnd().InvalidateRect(nil, true)
	})
	// 系统配色变化须同时刷新内容页，避免只有导航进入高对比度模式。
	dlg.On().Wm(co.WM(0x001a), func(_ ui.Wm) uintptr {
		for _, t := range themes {
			t.initialize(t.dpi)
			t.parent.Hwnd().InvalidateRect(nil, true)
		}
		return 0
	})
	dlg.On().WmCreate(func(_ ui.WmCreate) int {
		dpi := dlg.Hwnd().GetDpiForWindow()
		// Windigo 的创建坐标基于系统 DPI，弹窗应跟随父窗口所在显示器。
		if dpi != ui.DpiX(96) {
			rc, _ := dlg.Hwnd().GetWindowRect()
			client, _ := dlg.Hwnd().GetClientRect()
			dlg.Hwnd().SetWindowPos(0, win.POINT{}, win.SIZE{Cx: int32(contentWidth*dpi/96) + rc.Right - rc.Left - client.Right, Cy: int32(contentHeight*dpi/96) + rc.Bottom - rc.Top - client.Bottom}, co.SWP_NOMOVE|co.SWP_NOZORDER|co.SWP_NOACTIVATE)
		}
		fitToWorkArea(dlg.Hwnd())
		for _, t := range themes {
			t.initialize(dpi)
		}
		if created != nil {
			created()
		}
		scroll.update(themes[0].dpi, contentHeight)
		fitDialogContents(themes[0])
		dlg.Hwnd().SetTimer(2, 100)
		return 0
	})
	dlg.On().Wm(co.WM(0x02e0), func(p ui.Wm) uintptr {
		dpi := int(p.WParam & 0xffff)
		rc := *(**win.RECT)(unsafe.Pointer(&p.LParam))
		dlg.Hwnd().SetWindowPos(0, win.POINT{X: rc.Left, Y: rc.Top}, win.SIZE{Cx: rc.Right - rc.Left, Cy: rc.Bottom - rc.Top}, co.SWP_NOZORDER|co.SWP_NOACTIVATE)
		fitToWorkArea(dlg.Hwnd())
		for _, t := range themes {
			t.initialize(dpi)
			t.parent.Hwnd().InvalidateRect(nil, true)
		}
		scroll.update(dpi, contentHeight)
		fitDialogContents(themes[0])
		return 0
	})
	dlg.On().WmTimer(2, scroll.followFocus)
}

func hotkeyValues(c monitor.Config) (uintptr, uintptr, error) {
	mods := uintptr(0)
	if c.HotkeyAlt {
		mods |= 1
	}
	if c.HotkeyCtrl {
		mods |= 2
	}
	if c.HotkeyShift {
		mods |= 4
	}
	if c.HotkeyWin {
		mods |= 8
	}
	key := virtualKey(c.HotkeyKey)
	if mods == 0 || key == 0 {
		return 0, 0, fmt.Errorf("请选择至少一个修饰键和有效按键")
	}
	return mods, key, nil
}

func saveHotkeyConfig(dst *monitor.Config, src monitor.Config) {
	dst.HotkeyEnabled = src.HotkeyEnabled
	dst.HotkeyCtrl, dst.HotkeyAlt, dst.HotkeyShift, dst.HotkeyWin = src.HotkeyCtrl, src.HotkeyAlt, src.HotkeyShift, src.HotkeyWin
	dst.HotkeyKey = src.HotkeyKey
}

// replaceHotkey 先用另一个注册 ID 验证新组合，再保存并释放旧组合。
// 注册冲突或保存失败时原快捷键始终有效，不会把编辑中的草稿写入配置。
func (a *App) replaceHotkey(candidate monitor.Config) error {
	old := a.store.Config()
	if !candidate.HotkeyEnabled {
		if err := a.store.Update(func(c *monitor.Config) { saveHotkeyConfig(c, candidate) }); err != nil {
			return err
		}
		unregisterHotkeyID(a.wnd.Hwnd(), a.hotkeyID)
		a.hotkeyID = 0
		return nil
	}
	mods, key, err := hotkeyValues(candidate)
	if err != nil {
		return err
	}
	oldMods, oldKey, _ := hotkeyValues(old)
	if a.hotkeyID != 0 && mods == oldMods && key == oldKey {
		return a.store.Update(func(c *monitor.Config) { saveHotkeyConfig(c, candidate) })
	}
	id := 1
	if a.hotkeyID == 1 {
		id = 2
	}
	if err = registerHotkeyID(a.wnd.Hwnd(), id, mods, key); err != nil {
		return fmt.Errorf("这个组合已被占用，请换一个快捷键")
	}
	if err = a.store.Update(func(c *monitor.Config) { saveHotkeyConfig(c, candidate) }); err != nil {
		unregisterHotkeyID(a.wnd.Hwnd(), id)
		return fmt.Errorf("快捷键未保存，请查看运行日志：%w", err)
	}
	unregisterHotkeyID(a.wnd.Hwnd(), a.hotkeyID)
	a.hotkeyID = id
	return nil
}

func (a *App) applyHotkey() {
	c := a.store.Config()
	if !c.HotkeyEnabled {
		return
	}
	mods, key, err := hotkeyValues(c)
	if err == nil {
		err = registerHotkey(a.wnd.Hwnd(), mods, key)
	}
	if err != nil {
		a.log("快捷键未启用：" + err.Error())
		a.showNotice("快捷键", "未能启用，请在设置中更换组合")
		return
	}
	a.hotkeyID = 1
}

func (a *App) ownerHwnd() win.HWND {
	if a.settings != nil && a.settings.Hwnd() != 0 {
		return a.settings.Hwnd()
	}
	return a.wnd.Hwnd()
}

func (a *App) showSettings(selectedTab int) {
	cfg := a.store.Config()
	dlg := ui.NewModal(a.wnd, ui.OptsModal().Title("设置 — NAS诊断助手").Size(ui.Dpi(640, 460)).
		Style(co.WS_CAPTION|co.WS_SYSMENU|co.WS_CLIPCHILDREN|co.WS_BORDER|co.WS_VISIBLE|co.WS_VSCROLL))
	a.settings = dlg
	defer func() { a.settings = nil; a.dirs = nil; a.dirsEmpty = nil; a.remove = nil; a.refreshRecent() }()
	root := newWindowTheme(dlg, true)
	defer root.close()
	themes := []*windowTheme{root}
	pages := make([]*ui.Control, 4)
	navigation := make([]*ui.Button, 4)
	// 设置只有一层内容：导航与字段直接铺在同一个窗口，不绘制页签外框或嵌套卡片。
	for i := 0; i < 4; i++ {
		pages[i] = ui.NewControl(dlg, ui.OptsControl().Position(ui.Dpi(24, 74)).Size(ui.Dpi(592, 306)).
			ExStyle(co.WS_EX_LEFT|co.WS_EX_CONTROLPARENT).
			Style(co.WS_CHILD|co.WS_VISIBLE|co.WS_CLIPCHILDREN|co.WS_CLIPSIBLINGS))
		root.add(pages[i], bodyFont, normalText, true)
		t := newWindowTheme(pages[i], true)
		themes = append(themes, t)
		defer t.close()
	}
	selectPage := func(index int) {
		selectedTab = index
		for i, page := range pages {
			show, state := co.SW_HIDE, co.BST_UNCHECKED
			if i == index {
				show, state = co.SW_SHOW, co.BST_CHECKED
			}
			page.Hwnd().ShowWindow(show)
			navigation[i].Hwnd().SendMessage(co.BM_SETCHECK, win.WPARAM(state), 0)
			navigation[i].Hwnd().InvalidateRect(nil, true)
		}
	}
	for i, name := range []string{"常规", "自动监控", "快捷键", "清理"} {
		navigation[i] = root.navigation(name, 24+i*108, 24, 100, i == 0, func() bool { return selectedTab == i }, func() { selectPage(i) })
	}
	common, watch, keys, clean := themes[1], themes[2], themes[3], themes[4]
	auto := dialogCheck(common, "开机启动", 12, 22, 150, autostartEnabled())
	common.label("开机启动时仅显示托盘", 12, 54, 280, 22, bodyFont, mutedText, true)
	startupError := common.label("", 296, 54, 264, 22, bodyFont, warningText, true)
	toggleStartup := func() {
		exe, err := os.Executable()
		if err == nil {
			err = setStartup(defaultStartup(), exe, auto.IsChecked())
		}
		if err == nil {
			err = a.store.Update(func(c *monitor.Config) { c.Autostart = auto.IsChecked() })
		}
		if err != nil {
			auto.SetCheck(autostartEnabled())
			startupError.Hwnd().SetWindowText("启动设置失败，请查看日志")
			a.log("保存启动设置失败：" + err.Error())
		} else {
			startupError.Hwnd().SetWindowText("")
			a.log("启动设置已更新")
		}
	}
	auto.On().BnClicked(toggleStartup)
	common.button("更新启动项", 420, 18, 140, false, func() { auto.SetCheck(true); toggleStartup() })
	common.label("完成后", 12, 104, 92, 24, bodyFont, normalText, true)
	modes := []string{"none", "report", "folder", "both"}
	openMode := dialogCombo(common, 124, 100, 310, []string{"不自动打开", "打开报告", "打开文件夹", "打开报告和文件夹"}, indexOf(cfg.OpenMode, modes))
	openMode.On().CbnSelChange(func() {
		if i := openMode.SelectedIndex(); i >= 0 {
			a.update(func(c *monitor.Config) { c.OpenMode = modes[i] })
		}
	})
	common.label("最近结果", 12, 164, 100, 24, bodyFont, normalText, true)
	count := dialogNumber(common, 124, 160, 68, cfg.RecentCount)
	common.label("1–20 条", 204, 164, 88, 24, bodyFont, mutedText, true)
	common.label("顺序", 310, 164, 56, 24, bodyFont, normalText, true)
	sort := dialogCombo(common, 374, 160, 186, []string{"最新在前", "最新在后"}, indexOf(cfg.RecentSort, []string{"new", "old"}))
	numberError := common.label("", 124, 192, 436, 22, bodyFont, warningText, true)
	count.On().EnKillFocus(func() {
		n, err := strconv.Atoi(count.Text())
		if err != nil || n < 1 || n > 20 {
			numberError.Hwnd().SetWindowText("显示条数需为 1–20 的整数")
			return
		}
		numberError.Hwnd().SetWindowText("")
		a.update(func(c *monitor.Config) { c.RecentCount = n })
		a.refreshRecent()
	})
	sort.On().CbnSelChange(func() {
		if i := sort.SelectedIndex(); i >= 0 {
			a.update(func(c *monitor.Config) { c.RecentSort = []string{"new", "old"}[i] })
			a.refreshRecent()
		}
	})

	watch.label("监控文件夹", 20, 16, 300, 24, headingFont, normalText, true)
	watch.button("添加文件夹…", 404, 10, 140, true, func() { a.pick(true, true) })
	a.dirs = ui.NewListView(watch.parent, ui.OptsListView().Position(ui.Dpi(20, 58)).Size(ui.Dpi(524, 124)).
		CtrlStyle(co.LVS_REPORT|co.LVS_NOCOLUMNHEADER|co.LVS_SHOWSELALWAYS).
		CtrlExStyle(co.LVS_EX_FULLROWSELECT|co.LVS_EX_DOUBLEBUFFER|co.LVS_EX_INFOTIP).
		WndExStyle(co.WS_EX_LEFT).Column("监控文件夹", ui.DpiX(504)))
	watch.add(a.dirs, bodyFont, normalText, true)
	a.dirsEmpty = watch.label("尚未添加文件夹", 32, 94, 490, 28, bodyFont, mutedText, true)
	a.remove = watch.button("移除", 20, 192, 92, false, a.removeDirs)
	watch.label("只处理监控期间新增或变化的日志包，包含子目录。\n移除只停止监控，不删除文件。", 128, 194, 416, 48, bodyFont, mutedText, true)
	a.dirs.On().LvnItemChanged(func(_ *win.NMLISTVIEW) {
		if a.remove.Hwnd() != 0 {
			a.remove.Hwnd().EnableWindow(len(a.dirs.SelectedItems()) > 0)
		}
	})
	a.dirs.On().LvnGetInfoTip(func(p *win.NMLVGETINFOTIP) {
		if p.IItem >= 0 && int(p.IItem) < a.dirs.ItemCount() {
			setInfoTip(p, a.dirs.Item(int(p.IItem)).Text(0))
		}
	})

	enabled := dialogCheck(keys, "启用全局快捷键", 20, 22, 240, cfg.HotkeyEnabled)
	keys.label("按键组合", 20, 98, 100, 24, bodyFont, normalText, true)
	mods := []*ui.CheckBox{
		dialogCheck(keys, "Ctrl", 124, 94, 64, cfg.HotkeyCtrl),
		dialogCheck(keys, "Alt", 196, 94, 60, cfg.HotkeyAlt),
		dialogCheck(keys, "Shift", 264, 94, 66, cfg.HotkeyShift),
		dialogCheck(keys, "Win", 338, 94, 62, cfg.HotkeyWin),
	}
	keyNames := []string{}
	for ch := 'A'; ch <= 'Z'; ch++ {
		keyNames = append(keyNames, string(ch))
	}
	for ch := '0'; ch <= '9'; ch++ {
		keyNames = append(keyNames, string(ch))
	}
	for i := 1; i <= 12; i++ {
		keyNames = append(keyNames, fmt.Sprintf("F%d", i))
	}
	key := dialogCombo(keys, 414, 94, 130, keyNames, indexOf(cfg.HotkeyKey, keyNames))
	keys.label("触发后", 20, 146, 100, 24, bodyFont, normalText, true)
	action := dialogCombo(keys, 124, 142, 276, []string{"打开最新文件夹", "显示最近结果"}, indexOf(cfg.HotkeyAction, []string{"open", "list"}))
	keyError := keys.label("", 20, 190, 524, 40, bodyFont, warningText, true)
	draft := func() monitor.Config {
		c := a.store.Config()
		c.HotkeyEnabled = enabled.IsChecked()
		c.HotkeyCtrl, c.HotkeyAlt, c.HotkeyShift, c.HotkeyWin = mods[0].IsChecked(), mods[1].IsChecked(), mods[2].IsChecked(), mods[3].IsChecked()
		c.HotkeyKey = key.CurrentText()
		return c
	}
	apply := keys.button("应用", 414, 140, 130, true, func() {
		if err := a.replaceHotkey(draft()); err != nil {
			keyError.Hwnd().SetWindowText(err.Error())
			a.log(err.Error())
		} else {
			keyError.Hwnd().SetWindowText("快捷键已应用")
		}
	})
	enableKeyFields := func() {
		for _, m := range mods {
			m.Hwnd().EnableWindow(enabled.IsChecked())
		}
		key.Hwnd().EnableWindow(enabled.IsChecked())
		action.Hwnd().EnableWindow(enabled.IsChecked())
		apply.Hwnd().EnableWindow(enabled.IsChecked())
	}
	enabled.On().BnClicked(func() {
		if err := a.replaceHotkey(draft()); err != nil {
			enabled.SetCheck(a.store.Config().HotkeyEnabled)
			keyError.Hwnd().SetWindowText(err.Error())
			a.log(err.Error())
		} else {
			keyError.Hwnd().SetWindowText("")
		}
		enableKeyFields()
	})
	action.On().CbnSelChange(func() {
		if i := action.SelectedIndex(); i >= 0 {
			a.update(func(c *monitor.Config) { c.HotkeyAction = []string{"open", "list"}[i] })
		}
	})

	cleanEnabled := dialogCheck(clean, "自动清理", 20, 22, 240, cfg.CleanEnabled)
	clean.label("保留天数", 20, 80, 100, 24, bodyFont, normalText, true)
	days := dialogNumber(clean, 124, 76, 84, cfg.CleanDays)
	clean.label("天（1–90）", 220, 80, 240, 24, bodyFont, mutedText, true)
	cleanError := clean.label("", 124, 108, 420, 24, bodyFont, warningText, true)
	clean.label("清理过期解压文件夹及其中的报告，\n保留源日志包和日志文件夹。", 20, 148, 524, 52, bodyFont, mutedText, true)
	saveDays := func() bool {
		n, err := strconv.Atoi(days.Text())
		if err != nil || n < 1 || n > 90 {
			cleanError.Hwnd().SetWindowText("保留天数需为 1–90 的整数")
			return false
		}
		cleanError.Hwnd().SetWindowText("")
		a.update(func(c *monitor.Config) { c.CleanDays = n })
		return true
	}
	days.On().EnKillFocus(func() { saveDays() })
	cleanEnabled.On().BnClicked(func() {
		if cleanEnabled.IsChecked() && !saveDays() {
			cleanEnabled.SetCheck(false)
			return
		}
		a.update(func(c *monitor.Config) { c.CleanEnabled = cleanEnabled.IsChecked() })
		days.Hwnd().EnableWindow(cleanEnabled.IsChecked())
	})
	clean.button("立即清理…", 20, 208, 140, false, a.cleanManual)
	dialogClose(root, dlg, 508, 402)
	prepareDialog(dlg, themes, 640, 460, func() {
		selectPage(selectedTab)
		enableKeyFields()
		days.Hwnd().EnableWindow(cleanEnabled.IsChecked())
		styleList(a.dirs)
		for _, dir := range a.store.Config().WatchDirs {
			a.dirs.AddItem(dir)
		}
		a.refreshDirs()
	})
	dlg.ShowModal()
}

func (a *App) showRecent() {
	items := orderedRecent(a.engine.Recent(), a.store.Config().RecentSort)
	dlg := ui.NewModal(a.wnd, ui.OptsModal().Title("最近结果").Size(ui.Dpi(760, 440)).
		Style(co.WS_CAPTION|co.WS_SYSMENU|co.WS_CLIPCHILDREN|co.WS_BORDER|co.WS_VISIBLE|co.WS_VSCROLL))
	t := newWindowTheme(dlg, true)
	defer t.close()
	list := ui.NewListView(dlg, ui.OptsListView().Position(ui.Dpi(24, 24)).Size(ui.Dpi(712, 336)).
		CtrlStyle(co.LVS_REPORT|co.LVS_SINGLESEL|co.LVS_SHOWSELALWAYS).
		CtrlExStyle(co.LVS_EX_FULLROWSELECT|co.LVS_EX_DOUBLEBUFFER|co.LVS_EX_INFOTIP).
		WndExStyle(co.WS_EX_LEFT).Column("名称", ui.DpiX(486)).Column("时间", ui.DpiX(206)))
	t.add(list, bodyFont, normalText, true)
	hint := t.label("", 24, 364, 712, 22, bodyFont, warningText, true)
	open := func(report bool) {
		selected := list.SelectedItems()
		if len(selected) == 0 {
			return
		}
		path, err := resultPath(items[selected[0].Index()], report)
		if err == nil {
			err = Open(path)
		}
		if err != nil {
			hint.Hwnd().SetWindowText(err.Error())
			a.log(err.Error())
		}
	}
	report := t.button("打开报告", 24, 390, 120, false, func() { open(true) })
	folder := t.button("打开文件夹", 152, 390, 132, false, func() { open(false) })
	dialogClose(t, dlg, 628, 390)
	list.On().NmDblClk(func(_ *win.NMITEMACTIVATE) { open(true) })
	list.On().LvnKeyDown(func(p *win.NMLVKEYDOWN) {
		if p.WVKey == co.VK_RETURN {
			open(true)
		}
	})
	list.On().LvnItemChanged(func(_ *win.NMLISTVIEW) {
		if report.Hwnd() != 0 {
			enabled := len(list.SelectedItems()) > 0
			report.Hwnd().EnableWindow(enabled)
			folder.Hwnd().EnableWindow(enabled)
		}
	})
	list.On().LvnGetInfoTip(func(p *win.NMLVGETINFOTIP) {
		if p.IItem >= 0 && int(p.IItem) < len(items) {
			setInfoTip(p, items[p.IItem].Path)
		}
	})
	prepareDialog(dlg, []*windowTheme{t}, 760, 440, func() {
		styleList(list)
		for _, item := range items {
			list.AddItem(item.Archive, time.Unix(0, int64(item.Time*1e9)).Format("2006-01-02 15:04"))
		}
		if len(items) > 0 {
			index := 0
			if a.store.Config().RecentSort == "old" {
				index = len(items) - 1
			}
			list.Item(index).Select(true)
		} else {
			hint.Hwnd().SetWindowText("暂无分析结果")
			report.Hwnd().EnableWindow(false)
			folder.Hwnd().EnableWindow(false)
		}
	})
	dlg.ShowModal()
}

func (a *App) showHelp() {
	dlg := ui.NewModal(a.wnd, ui.OptsModal().Title("使用说明 — NAS诊断助手").Size(ui.Dpi(640, 480)).
		Style(co.WS_CAPTION|co.WS_SYSMENU|co.WS_CLIPCHILDREN|co.WS_BORDER|co.WS_VISIBLE|co.WS_VSCROLL))
	t := newWindowTheme(dlg, true)
	defer t.close()
	text := "自动监控\r\n在设置的“自动监控”页添加监控文件夹，启动及添加文件夹先记录已有日志包，只自动分析后续新增或变化的 .tgz、.tgz*.temp、.tar.gz；每 2 秒检查，连续至少 6 秒大小与修改时间不变且可读取后入队。跳过根文件夹下的 Temp；停机新增包不补扫，已有文件请手动分析。\r\n\r\n手动分析\r\n选择日志包或已解压的日志文件夹即可分析。选择文件支持 .tgz、.tgz*.temp、.tar.gz；拖入支持 .tgz 和 .tgz*.temp，可重复分析。\r\n\r\n结果与异常\r\n新安装默认完成后打开报告，也可在常规设置中修改；已有选择保留。最近结果可打开报告或文件夹。普通失败每 60 秒重试，最多重试 3 次；不完整日志包跳过并提醒，请重新下载。异常提醒不会唤起主窗口。\r\n\r\n后台与清理\r\n关闭窗口默认隐藏到托盘；在托盘菜单中退出。清理过期解压文件夹及其中的报告，保留源日志包和日志文件夹；手动清理先确认文件夹清单。\r\n\r\n运行日志\r\n" + filepath.Join(a.store.Dir, "monitor.log") + "\r\n\r\n命令行\r\nUGREEN-NasDiag.exe -d <日志文件夹或日志包> [-o 输出文件夹] [-n 500] [-clean-gz] [-open]\r\n\r\n版本 " + buildinfo.Version + " · " + buildinfo.BuildDate
	edit := ui.NewEdit(dlg, ui.OptsEdit().Text(text).Position(ui.Dpi(24, 24)).Width(ui.DpiX(592)).Height(ui.DpiY(376)).
		CtrlStyle(co.ES_MULTILINE|co.ES_READONLY|co.ES_AUTOVSCROLL).WndStyle(co.WS_CHILD|co.WS_VISIBLE|co.WS_VSCROLL|co.WS_TABSTOP))
	t.add(edit, bodyFont, normalText, true)
	dialogClose(t, dlg, 508, 422)
	prepareDialog(dlg, []*windowTheme{t}, 640, 480, nil)
	dlg.ShowModal()
}
