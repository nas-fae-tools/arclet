package desktop

import (
	"unsafe"

	"github.com/rodrigocfd/windigo/co"
	"github.com/rodrigocfd/windigo/ui"
	"github.com/rodrigocfd/windigo/win"
	"golang.org/x/sys/windows"
)

type fontRole int

const (
	bodyFont fontRole = iota
	headingFont
	titleFont
)

type textTone int

const (
	normalText textTone = iota
	mutedText
	accentText
	warningText
)

type themedControl struct {
	ctrl    control
	font    fontRole
	tone    textTone
	surface bool
}

// windowTheme 只负责原生控件的字体、颜色与绘制，不接管键盘、焦点或业务状态。
// 每个窗口独立持有 GDI 资源；先为所有控件换字体，再释放旧资源，避免悬空句柄。
type windowTheme struct {
	parent                                                    ui.Parent
	plain                                                     bool
	dpi                                                       int
	fonts                                                     [3]win.HFONT
	background, surface, border, text, muted, accent, warning win.COLORREF
	bgBrush, surfaceBrush                                     win.HBRUSH
	highContrast                                              bool
	controls                                                  []themedControl
	cards                                                     func() []win.RECT
}

func rgb(value uint32) win.COLORREF {
	return win.COLORREF((value&0xff)<<16 | value&0xff00 | value>>16)
}

func newWindowTheme(parent ui.Parent, plain bool) *windowTheme {
	t := &windowTheme{parent: parent, plain: plain}
	parent.On().Wm(co.WM_ERASEBKGND, func(p ui.Wm) uintptr {
		if t.bgBrush != 0 {
			rc, _ := parent.Hwnd().GetClientRect()
			win.HDC(p.WParam).FillRect(&rc, t.bgBrush)
		}
		return 1
	})
	parent.On().WmPaint(func() {
		var ps win.PAINTSTRUCT
		hdc, err := parent.Hwnd().BeginPaint(&ps)
		if err != nil {
			return
		}
		defer parent.Hwnd().EndPaint(&ps)
		rc, _ := parent.Hwnd().GetClientRect()
		if t.bgBrush != 0 {
			hdc.FillRect(&rc, t.bgBrush)
		}
		if t.cards != nil {
			for _, card := range t.cards() {
				t.rounded(hdc, card, t.surface, t.border, 8)
			}
		}
	})
	colorStatic := func(p ui.WmCtlColor) win.HBRUSH {
		surface, tone := t.plain, normalText
		for _, item := range t.controls {
			if item.ctrl.Hwnd() == p.HwndControl() {
				surface, tone = item.surface, item.tone
				break
			}
		}
		color := t.text
		switch tone {
		case mutedText:
			color = t.muted
		case accentText:
			color = t.accent
		case warningText:
			color = t.warning
		}
		p.Hdc().SetTextColor(color)
		p.Hdc().SetBkMode(co.BKMODE_TRANSPARENT)
		if surface {
			return t.surfaceBrush
		}
		return t.bgBrush
	}
	parent.On().WmCtlColorStatic(colorStatic)
	parent.On().WmCtlColorBtn(colorStatic)
	parent.On().WmCtlColorEdit(func(p ui.WmCtlColor) win.HBRUSH {
		p.Hdc().SetTextColor(t.text)
		p.Hdc().SetBkColor(t.surface)
		return t.surfaceBrush
	})
	parent.On().Wm(co.WM(0x001a), func(_ ui.Wm) uintptr {
		t.initialize(t.parent.Hwnd().GetDpiForWindow())
		t.parent.Hwnd().InvalidateRect(nil, true)
		return 0
	})
	return t
}

func (t *windowTheme) initialize(dpi int) {
	if dpi == 0 {
		dpi = 96
	}
	var old [3]win.HFONT
	if t.dpi != dpi {
		previousDpi := t.dpi
		if previousDpi == 0 {
			previousDpi = ui.DpiX(96)
		}
		if previousDpi != dpi {
			for _, item := range t.controls {
				if item.ctrl.Hwnd() == 0 {
					continue
				}
				rc, _ := item.ctrl.Hwnd().GetWindowRect()
				t.parent.Hwnd().ScreenToClientRc(&rc)
				item.ctrl.Hwnd().SetWindowPos(0,
					win.POINT{X: rc.Left * int32(dpi) / int32(previousDpi), Y: rc.Top * int32(dpi) / int32(previousDpi)},
					win.SIZE{Cx: (rc.Right - rc.Left) * int32(dpi) / int32(previousDpi), Cy: (rc.Bottom - rc.Top) * int32(dpi) / int32(previousDpi)},
					co.SWP_NOZORDER|co.SWP_NOACTIVATE)
			}
		}
		old = t.fonts
		t.fonts = [3]win.HFONT{createFont(dpi, 105, 400), createFont(dpi, 110, 600), createFont(dpi, 140, 600)}
		t.dpi = dpi
	}
	for _, item := range t.controls {
		if item.ctrl.Hwnd() != 0 {
			item.ctrl.Hwnd().SendMessage(co.WM_SETFONT, win.WPARAM(t.fonts[item.font]), 1)
		}
	}
	for _, font := range old {
		if font != 0 {
			font.DeleteObject()
		}
	}
	// 高对比度遵循 Windows 系统配色，不用品牌色覆盖用户的可访问性选择。
	var hc struct {
		Size, Flags uint32
		Scheme      *uint16
	}
	hc.Size = uint32(unsafe.Sizeof(hc))
	win.SystemParametersInfo(co.SPI_GETHIGHCONTRAST, hc.Size, unsafe.Pointer(&hc), 0)
	t.highContrast = hc.Flags&1 != 0
	t.background, t.surface, t.border = rgb(0xF5F6F8), rgb(0xFFFFFF), rgb(0xE3E6EB)
	t.text, t.muted, t.accent, t.warning = rgb(0x202631), rgb(0x626C7B), rgb(0x0B5ED7), rgb(0xA54A0A)
	if t.highContrast {
		t.background = win.GetSysColor(co.COLOR_BTNFACE)
		t.surface = win.GetSysColor(co.COLOR_WINDOW)
		t.border, t.text = win.GetSysColor(co.COLOR_WINDOWTEXT), win.GetSysColor(co.COLOR_WINDOWTEXT)
		t.muted, t.warning = t.text, t.text
		t.accent = win.GetSysColor(co.COLOR_HIGHLIGHT)
	}
	if t.plain {
		t.background = t.surface
	}
	if t.bgBrush != 0 {
		t.bgBrush.DeleteObject()
	}
	if t.surfaceBrush != 0 {
		t.surfaceBrush.DeleteObject()
	}
	t.bgBrush = solidBrush(t.background)
	t.surfaceBrush = solidBrush(t.surface)
	for _, item := range t.controls {
		if list, ok := item.ctrl.(*ui.ListView); ok && list.Hwnd() != 0 {
			list.Hwnd().SendMessage(co.LVM_SETBKCOLOR, 0, win.LPARAM(t.surface))
			list.Hwnd().SendMessage(co.LVM_SETTEXTBKCOLOR, 0, win.LPARAM(t.surface))
			list.Hwnd().SendMessage(co.LVM_SETTEXTCOLOR, 0, win.LPARAM(t.text))
		}
	}
}

func (t *windowTheme) close() {
	for _, font := range t.fonts {
		if font != 0 {
			font.DeleteObject()
		}
	}
	if t.bgBrush != 0 {
		t.bgBrush.DeleteObject()
	}
	if t.surfaceBrush != 0 {
		t.surfaceBrush.DeleteObject()
	}
}

func (t *windowTheme) add(c control, role fontRole, tone textTone, surface bool) {
	t.controls = append(t.controls, themedControl{c, role, tone, surface})
}

func (t *windowTheme) label(text string, x, y, w, h int, role fontRole, tone textTone, surface bool) *ui.Static {
	c := ui.NewStatic(t.parent, ui.OptsStatic().Text(text).Position(ui.Dpi(x, y)).Size(ui.Dpi(w, h)).CtrlStyle(co.SS_NOPREFIX))
	t.add(c, role, tone, surface)
	return c
}

func (t *windowTheme) button(text string, x, y, w int, primary bool, fn func()) *ui.Button {
	opts := ui.OptsButton().Text(text).Position(ui.Dpi(x, y)).Width(ui.DpiX(w)).Height(ui.DpiY(34))
	return t.makeButton(opts, primary, nil, fn)
}

// navigation 保留原生单选按钮的键盘和高对比度行为，只把常规外观改为文字与下划线。
func (t *windowTheme) navigation(text string, x, y, w int, first bool, selected func() bool, fn func()) *ui.Button {
	style := co.WS_CHILD | co.WS_VISIBLE | co.WS_TABSTOP
	if first {
		style |= co.WS_GROUP
	}
	opts := ui.OptsButton().Text(text).Position(ui.Dpi(x, y)).Width(ui.DpiX(w)).Height(ui.DpiY(34)).
		CtrlStyle(co.BS_AUTORADIOBUTTON | co.BS_PUSHLIKE).WndStyle(style)
	return t.makeButton(opts, false, selected, fn)
}

func (t *windowTheme) makeButton(opts *ui.VarOptsButton, primary bool, selected func() bool, fn func()) *ui.Button {
	c := ui.NewButton(t.parent, opts)
	t.add(c, bodyFont, normalText, t.plain)
	c.On().BnClicked(fn)
	c.On().NmCustomDraw(func(p *win.NMCUSTOMDRAW) co.CDRF {
		if t.highContrast || p.DwDrawStage != co.CDDS_PREPAINT {
			return co.CDRF_DODEFAULT
		}
		background, border, textColor := t.surface, t.border, t.text
		if selected != nil {
			border = t.surface
			if selected() {
				textColor = t.accent
			}
		}
		if primary {
			background, border, textColor = t.accent, t.accent, rgb(0xFFFFFF)
		}
		if p.UItemState&co.CDIS_HOT != 0 {
			background = rgb(0xEDF3FD)
			if primary {
				background = rgb(0x0952BE)
			}
		}
		if p.UItemState&co.CDIS_SELECTED != 0 {
			background = rgb(0xDFE9F9)
			if primary {
				background = rgb(0x07449F)
			}
		}
		if p.UItemState&co.CDIS_DISABLED != 0 {
			background, border, textColor = rgb(0xF5F6F8), t.border, rgb(0x8C95A2)
		}
		t.rounded(p.Hdc, p.Rc, background, border, 6)
		if selected != nil && selected() {
			rc := p.Rc
			rc.Left += int32(12 * t.dpi / 96)
			rc.Right -= int32(12 * t.dpi / 96)
			rc.Top = rc.Bottom - int32(max(2, 2*t.dpi/96))
			brush := solidBrush(t.accent)
			p.Hdc.FillRect(&rc, brush)
			brush.DeleteObject()
		}
		old, _ := p.Hdc.SelectObjectFont(t.fonts[bodyFont])
		defer p.Hdc.SelectObjectFont(old)
		p.Hdc.SetBkMode(co.BKMODE_TRANSPARENT)
		p.Hdc.SetTextColor(textColor)
		rc := p.Rc
		// Windigo 的 DrawText 把 UTF-8 字节数当作 UTF-16 长度，中文会被错误居中。
		// 使用原生的 -1 长度，由 Windows 读取字符串终止符。
		userDLL.NewProc("DrawTextW").Call(uintptr(p.Hdc), uintptr(unsafe.Pointer(utf16(c.Text()))), ^uintptr(0), uintptr(unsafe.Pointer(&rc)), uintptr(co.DT_CENTER|co.DT_VCENTER|co.DT_SINGLELINE|co.DT_NOPREFIX))
		if p.UItemState&co.CDIS_FOCUS != 0 {
			rc.Left += 4
			rc.Top += 4
			rc.Right -= 4
			rc.Bottom -= 4
			userDLL.NewProc("DrawFocusRect").Call(uintptr(p.Hdc), uintptr(unsafe.Pointer(&rc)))
		}
		return co.CDRF_SKIPDEFAULT
	})
	return c
}

func (t *windowTheme) rounded(hdc win.HDC, rect win.RECT, fill, stroke win.COLORREF, radius int) {
	brush := solidBrush(fill)
	pen, _ := win.CreatePen(co.PS_SOLID, max(1, t.dpi/96), stroke)
	oldBrush, _ := hdc.SelectObjectBrush(brush)
	oldPen, _ := hdc.SelectObjectPen(pen)
	hdc.RoundRect(rect, win.SIZE{Cx: int32(radius * 2 * t.dpi / 96), Cy: int32(radius * 2 * t.dpi / 96)})
	hdc.SelectObjectPen(oldPen)
	hdc.SelectObjectBrush(oldBrush)
	pen.DeleteObject()
	brush.DeleteObject()
}

func windowWorkArea(hwnd win.HWND) win.RECT {
	if info, err := hwnd.MonitorFromWindow(co.MONITOR_DEFAULTTONEAREST).GetMonitorInfo(); err == nil {
		return info.RcWork
	}
	var rc win.RECT
	win.SystemParametersInfo(co.SPI_GETWORKAREA, 0, unsafe.Pointer(&rc), 0)
	return rc
}

func fitToWorkArea(hwnd win.HWND) {
	work := windowWorkArea(hwnd)
	rc, _ := hwnd.GetWindowRect()
	w, h := min(rc.Right-rc.Left, work.Right-work.Left), min(rc.Bottom-rc.Top, work.Bottom-work.Top)
	x, y := max(work.Left, min(rc.Left, work.Right-w)), max(work.Top, min(rc.Top, work.Bottom-h))
	if x != rc.Left || y != rc.Top || w != rc.Right-rc.Left || h != rc.Bottom-rc.Top {
		hwnd.SetWindowPos(0, win.POINT{X: x, Y: y}, win.SIZE{Cx: w, Cy: h}, co.SWP_NOZORDER|co.SWP_NOACTIVATE)
	}
}

var uxTheme = windows.NewLazySystemDLL("uxtheme.dll")

func solidBrush(color win.COLORREF) win.HBRUSH {
	h, _, _ := windowsGDI.NewProc("CreateSolidBrush").Call(uintptr(color))
	return win.HBRUSH(h)
}

func styleList(list *ui.ListView) {
	uxTheme.NewProc("SetWindowTheme").Call(uintptr(list.Hwnd()), uintptr(unsafe.Pointer(utf16("Explorer"))), 0)
}
